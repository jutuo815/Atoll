// 模块框架（§11 第 4 步）
//
// 加一个模块要动的地方只有两处：
//   1. `modules/<名字>.rs`：实现 `Module`，在 `modules::build()` 里 push 进去；
//   2. `ui/js/modules/<名字>.js`：`defineModule({ id, title, icon, render })`。
// 其余（后台刷新线程、快照缓存、失败降级、资源登记、量高、翻页、徽章）都由框架接管。
//
// 资源登记：每个模块声明自己要几个线程/句柄/监听；框架在启停时加减，
// `catalog()` 报的是**实时存活数**，所以「禁用后归零」是可核对的，不是口头的。
//
// 线程模型（P1-1 改造）：每个启用模块固定两条长驻线程：
//   · 调度线程（atoll-<id>）：按 interval 发取数任务、等预算、落快照、推送；
//   · 取数线程（atoll-<id>-fetch）：串行执行 fetch，绝不每次 poll 新建 OS 线程。
// 取数带 in-flight guard：上一次超时还没回来时本轮直接跳过，不会堆叠线程。

use serde::Serialize;
use serde_json::Value;
use std::any::Any;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::clock;
use super::snapshot::{Snapshot, Status, Store};

/// 模块声明要占的资源。声明与实际必须一致，否则「归零」就是假话。
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Cost {
    pub threads: u8,
    pub handles: u8,
    pub watchers: u8,
}

impl Cost {
    pub const NONE: Self = Self {
        threads: 0,
        handles: 0,
        watchers: 0,
    };
    /// 每个启用模块固定「调度 + 取数」两条常驻线程，这里必须如实报 2。
    pub const THREAD: Self = Self {
        threads: 2,
        handles: 0,
        watchers: 0,
    };
    /// 一次性 refresh 临时线程的并发上限（已禁用模块临时起的取数线程不打爆线程池）。
    pub const MAX_TEMP_REFRESH: usize = 8;
}

pub trait Module: Send + Sync + 'static {
    /// 稳定 id：前端 descriptor 必须同名，否则面板是空的（框架会报错）
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;

    /// 后台刷新周期。Todo 模块给 0，框架不会为它起线程。
    /// 每轮取数之后都会重新问一次，所以支持动态间隔（例如索引建完就降频）。
    fn interval(&self) -> Duration {
        Duration::from_secs(60)
    }

    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    /// 还没接的模块返回 Todo：框架只跑一次 fetch 存下提示，不起循环。
    fn status(&self) -> Status {
        Status::Ok
    }

    /// 取数。失败就返回 Err：框架负责保留上一次好数据并标记异常。
    /// 注意：这里跑在模块自己的线程里，允许阻塞，绝不能碰 UI。
    fn fetch(&self) -> Result<Value, String>;

    /// 单次取数的硬预算（毫秒）。超过就走「超时降级」，**不再等它**。
    /// 网络类模块自己放大（见 weather），本地读文件用默认值就够。
    fn budget(&self) -> Duration {
        Duration::from_millis(800)
    }

    fn enabled_by_default(&self) -> bool {
        true
    }
}

pub type Notify = Arc<dyn Fn(Snapshot) + Send + Sync>;

/// 一个模块的取数执行器：单线程串行 + in-flight 标志。
#[derive(Clone)]
struct Fetcher {
    tx: Sender<Sender<Result<Value, String>>>,
    busy: Arc<AtomicBool>,
}

impl Fetcher {
    fn spawn(m: &Arc<dyn Module>) -> Result<(Self, JoinHandle<()>), String> {
        let (tx, rx) = mpsc::channel::<Sender<Result<Value, String>>>();
        let busy = Arc::new(AtomicBool::new(false));
        let busy_w = busy.clone();
        let module = m.clone();
        let join = thread::Builder::new()
            .name(format!("atoll-{}-fetch", m.id()))
            .spawn(move || {
                while let Ok(reply) = rx.recv() {
                    let res = catch_unwind(AssertUnwindSafe(|| module.fetch()))
                        .map_err(|p| format!("模块 panic：{}", panic_message(p)))
                        .and_then(|r| r);
                    busy_w.store(false, Ordering::SeqCst);
                    let _ = reply.send(res);
                }
            })
            .map_err(|e| format!("起取数线程失败：{e}"))?;
        Ok((Self { tx, busy }, join))
    }
}

struct Worker {
    stop: Arc<AtomicBool>,
    live: Arc<AtomicUsize>,
    join: Option<JoinHandle<()>>,
    fetcher: Fetcher,
    fetcher_join: Option<JoinHandle<()>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CatalogItem {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub status: Status,
    pub interval_ms: u64,
    pub cost: Cost,
    /// 实时存活的线程数（禁用后必须为 0）
    pub threads_live: usize,
}

/// 一次性 refresh 临时线程的并发信号量（见 Cost::MAX_TEMP_REFRESH）：剩余许可数 + 等待条件变量。
static REFRESH_PERMITS: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();

fn acquire_refresh_permit() {
    let pair = REFRESH_PERMITS.get_or_init(|| (Mutex::new(Cost::MAX_TEMP_REFRESH), Condvar::new()));
    let (lock, cvar) = pair;
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    while *guard == 0 {
        guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
    *guard -= 1;
}

fn release_refresh_permit() {
    if let Some(pair) = REFRESH_PERMITS.get() {
        let (lock, cvar) = pair;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard += 1;
        cvar.notify_one();
    }
}

/// 信号量许可 RAII：即使刷新或回调 panic，许可也一定归还，不会永久缩容。
struct RefreshPermitGuard;

impl RefreshPermitGuard {
    fn acquire() -> Self {
        acquire_refresh_permit();
        Self
    }
}

impl Drop for RefreshPermitGuard {
    fn drop(&mut self) {
        release_refresh_permit();
    }
}

pub struct Registry {
    mods: Vec<Arc<dyn Module>>,
    store: Arc<Store>,
    notify: Notify,
    workers: Mutex<HashMap<&'static str, Worker>>,
    enabled: Mutex<HashSet<&'static str>>,
    /// 串行化 enable / disable：防止一个启、一个停交错后留下不在 workers 表里的孤儿线程。
    lifecycle: Mutex<()>,
}

fn log_refresh_error(id: &str, err: &str) {
    crate::host::log_line(&format!("[module] 模块 {id} 手动刷新线程启动失败：{err}"));
}

/// 有界 join：最多等 `timeout`，超时后放手让后台线程自然退出，避免卡死配置保存或应用退出。
fn join_bounded(handle: thread::JoinHandle<()>, timeout: Duration) {
    let (tx, rx) = mpsc::channel::<()>();
    let _ = thread::Builder::new()
        .name("atoll-join-wait".into())
        .spawn(move || {
            let _ = handle.join();
            let _ = tx.send(());
        });
    let _ = rx.recv_timeout(timeout);
}

struct BusyFlagGuard(Arc<AtomicBool>);

impl Drop for BusyFlagGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn panic_message(p: Box<dyn Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "未知 panic".to_string()
    }
}

/// 带硬预算地跑一次 fetch（不新建线程：任务交给模块自己的长驻取数线程）。
///
/// 超时就当失败（保留旧快照 + 底部写明原因），**不等它回来**；被放弃的那次
/// 会在后台自然结束（结果被丢弃）。in-flight 标志保证同一模块最多只有一次取数在跑。
/// 返回 `None` 表示上一轮取数仍在跑、本轮直接跳过——这不是取数失败，绝不能写成 Error 快照。
fn fetch_with_budget(
    m: &Arc<dyn Module>,
    f: &Fetcher,
    stop: Option<&AtomicBool>,
) -> Option<(Result<Value, String>, u64)> {
    let budget = m.budget();
    let started = Instant::now();

    if f.busy.swap(true, Ordering::SeqCst) {
        return None;
    }

    let (tx, rx) = mpsc::channel::<Result<Value, String>>();
    if f.tx.send(tx).is_err() {
        f.busy.store(false, Ordering::SeqCst);
        return Some((Err("取数线程已经停了".to_string()), 0));
    }

    let deadline = started + budget;
    let out = loop {
        let now = Instant::now();
        if now >= deadline {
            break Err(format!(
                "超过 {}ms 没返回，已放弃等待（界面用上一次的好数据）",
                budget.as_millis()
            ));
        }
        let step = (deadline - now).min(Duration::from_millis(100));
        match rx.recv_timeout(step) {
            Ok(res) => break res,
            Err(RecvTimeoutError::Timeout) => {
                if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                    break Err("模块已停用".to_string());
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                break Err("取数线程没把结果送回来".to_string())
            }
        }
    };
    Some((out, started.elapsed().as_millis() as u64))
}

impl Registry {
    pub fn new(mods: Vec<Arc<dyn Module>>, store: Arc<Store>, notify: Notify) -> Self {
        // 先把 id → 中文名登记进健康表：快照落库时只带 id，翻成人话要用标题
        for m in &mods {
            crate::engine::health::register(m.id(), m.title());
        }
        Self {
            mods,
            store,
            notify,
            workers: Mutex::new(HashMap::new()),
            enabled: Mutex::new(HashSet::new()),
            lifecycle: Mutex::new(()),
        }
    }

    /// 按配置启动：配置里显式写 false（或默认关闭且没写 true）的模块不启线程，
    /// 避免先全启再逐个禁掉的线程抖动。
    pub fn start_configured(&self, cfg: &BTreeMap<String, bool>) {
        for m in &self.mods {
            let on = cfg.get(m.id()).copied().unwrap_or_else(|| m.enabled_by_default());
            if on {
                self.enable(m.id());
            }
        }
    }

    /// 优雅退出：先向所有 worker 广播停止信号，再按共享截止时间统一 join。
    pub fn stop_all(&self) {
        let ids: Vec<&'static str> = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .copied()
            .collect();
        let workers: Vec<Worker> = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, w)| w)
            .collect();
        if workers.is_empty() {
            return;
        }
        // 广播停止：所有 worker 先置停止位、丢掉取数 tx，再统一等待退出
        for w in &workers {
            w.stop.store(true, Ordering::SeqCst);
        }
        {
            let mut enabled = self.enabled.lock().unwrap_or_else(|e| e.into_inner());
            for id in &ids {
                enabled.remove(id);
            }
        }
        // 共享截止时间：全部线程共用同一个 500ms 预算，而不是每个线程串行各等 500ms
        let deadline = Instant::now() + Duration::from_millis(500);
        for mut w in workers {
            // 丢掉取数 tx，通知取数线程退出（所有权随循环取得，直接 drop）
            drop(w.fetcher);
            if let Some(j) = w.join.take() {
                join_bounded(j, deadline.saturating_duration_since(Instant::now()));
            }
            if let Some(j) = w.fetcher_join.take() {
                join_bounded(j, deadline.saturating_duration_since(Instant::now()));
            }
            w.live.store(0, Ordering::SeqCst);
        }
    }

    pub fn module(&self, id: &str) -> Option<Arc<dyn Module>> {
        self.mods.iter().find(|m| m.id() == id).cloned()
    }

    /// 起一个模块：Todo 只写一次提示不建线程；其余固定「调度 + 取数」两条长驻线程。
    pub fn enable(&self, id: &str) {
        let _life = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
        let Some(m) = self.module(id) else { return };

        {
            let mut enabled = self.enabled.lock().unwrap_or_else(|e| e.into_inner());
            if !enabled.insert(m.id()) {
                return; // 已经在跑
            }
        }

        if m.status() == Status::Todo {
            let hint = m
                .fetch()
                .ok()
                .and_then(|v| v.get("hint").and_then(|h| h.as_str()).map(str::to_string))
                .unwrap_or_else(|| "还没接".to_string());
            let snap = self.store.put(Snapshot::todo(m.id(), &hint));
            (self.notify)(snap);
            return;
        }

        let stop = Arc::new(AtomicBool::new(false));
        let live = Arc::new(AtomicUsize::new(m.cost().threads as usize));
        let store = self.store.clone();
        let notify = self.notify.clone();
        let module = m.clone();
        let stop_t = stop.clone();
        let live_t = live.clone();
        let (fetcher, fetcher_join) = match Fetcher::spawn(&m) {
            Ok(v) => v,
            Err(e) => {
                self.enabled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(m.id());
                crate::host::log_line(&format!("[module] 模块 {} 取数线程启动失败：{e}", m.id()));
                return;
            }
        };
        let fetcher_t = fetcher.clone();
        let name = format!("atoll-{}", m.id());

        let join = match thread::Builder::new()
            .name(name)
            .spawn(move || {
                while !stop_t.load(Ordering::Relaxed) {
                    let now = clock::now();
                    let out = fetch_with_budget(&module, &fetcher_t, Some(&stop_t));
                    if stop_t.load(Ordering::Relaxed) {
                        break;
                    }

                    if let Some((res, took)) = out {
                        let snap = match res {
                            Ok(v) => Snapshot::ok(module.id(), v, &now, took),
                            Err(e) => {
                                Snapshot::fail(module.id(), store.get(module.id()), e, &now, took)
                            }
                        };
                        // put 返回带正确 seq 的快照副本；广播它，前端才能判新旧
                        let snap = store.put(snap);
                        notify(snap);
                    }

                    // 分片睡眠：停用时最多 100ms 就能退出，不用等满一个周期
                    let until = Instant::now() + module.interval();
                    while !stop_t.load(Ordering::Relaxed) {
                        let left = until.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        thread::sleep(left.min(Duration::from_millis(100)));
                    }
                }
                live_t.store(0, Ordering::SeqCst);
            }) {
            Ok(j) => j,
            Err(e) => {
                // 调度线程没起来：停掉刚起的取数线程并回滚 enabled，不留孤儿线程
                stop.store(true, Ordering::SeqCst);
                drop(fetcher);
                let _ = fetcher_join.join();
                self.enabled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(m.id());
                crate::host::log_line(&format!("[module] 模块 {} 调度线程启动失败：{e}", m.id()));
                return;
            }
        };

        self.workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                m.id(),
                Worker {
                    stop,
                    live,
                    join: Some(join),
                    fetcher,
                    fetcher_join: Some(fetcher_join),
                },
            );
    }

    /// 停一个模块：置停止位并有界等待线程结束（不持 lifecycle 锁死等慢网络请求）。
    /// 同时清掉健康表里的故障标记，避免「禁用后豆包还一直报红」。
    pub fn disable(&self, id: &str) -> bool {
        let worker = {
            let _life = self.lifecycle.lock().unwrap_or_else(|e| e.into_inner());
            let key = self.mods.iter().find(|m| m.id() == id).map(|m| m.id());
            let Some(key) = key else { return false };

            {
                let mut enabled = self.enabled.lock().unwrap_or_else(|e| e.into_inner());
                enabled.remove(key);
            }

            let worker = self
                .workers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(key);

            crate::engine::health::note(key, true);
            worker
        };

        match worker {
            Some(mut w) => {
                w.stop.store(true, Ordering::SeqCst);
                // 先丢掉 fetcher 的 tx，通知取数线程退出
                drop(w.fetcher);
                // 有界等待：防止慢网络请求卡死配置保存或应用退出
                if let Some(j) = w.join.take() {
                    join_bounded(j, Duration::from_millis(500));
                }
                if let Some(j) = w.fetcher_join.take() {
                    join_bounded(j, Duration::from_millis(500));
                }
                w.live.store(0, Ordering::SeqCst);
                true
            }
            None => true,
        }
    }

    pub fn set_enabled(&self, id: &str, on: bool) {
        if on {
            self.enable(id)
        } else {
            self.disable(id);
        }
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        self.enabled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(id)
    }

    /// 手动刷新一次（面板上的「重试」按钮走这里）。不阻塞调用线程 / IPC。
    /// 使用独立短命 Fetcher + 模块 stop 取消位，既不阻塞 disable() 的 channel 回收，
    /// 也不会在模块已停用后把迟到快照写回面板。
    pub fn refresh(&self, id: &str) {
        let Some(m) = self.module(id) else { return };
        if m.status() == Status::Todo {
            return;
        }
        let (stop, shared_busy) = {
            let workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            match workers.get(m.id()) {
                Some(w) => (w.stop.clone(), Some(w.fetcher.busy.clone())),
                None => {
                    if !self.is_enabled(m.id()) {
                        return;
                    }
                    (Arc::new(AtomicBool::new(false)), None)
                }
            }
        };
        let store = self.store.clone();
        let notify = self.notify.clone();
        let mod_id = m.id();
        let spawn_res = thread::Builder::new()
            .name(format!("atoll-refresh-{mod_id}"))
            .spawn(move || {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                // 与常驻调度共享 busy 互斥位：已有取数在跑时直接跳过，不覆写快照也不持有常驻 tx
                let _busy_guard = if let Some(b) = shared_busy {
                    if b.swap(true, Ordering::SeqCst) {
                        return;
                    }
                    Some(BusyFlagGuard(b))
                } else {
                    None
                };
                // 信号量在后台线程里等待并自动归还：既不卡 IPC，也不会因 panic 永久漏许可。
                let _permit = RefreshPermitGuard::acquire();
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let (fetcher, _temp_handle) = match Fetcher::spawn(&m) {
                    Ok(v) => v,
                    Err(e) => {
                        log_refresh_error(mod_id, &e.to_string());
                        return;
                    }
                };
                let now = clock::now();
                if let Some((res, took)) = fetch_with_budget(&m, &fetcher, Some(&stop)) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let snap = match res {
                        Ok(v) => Snapshot::ok(m.id(), v, &now, took),
                        Err(e) => Snapshot::fail(m.id(), store.get(m.id()), e, &now, took),
                    };
                    let snap = store.put(snap);
                    notify(snap);
                }
            });
        if let Err(e) = spawn_res {
            log_refresh_error(mod_id, &e.to_string());
        }
    }

    pub fn catalog(&self) -> Vec<CatalogItem> {
        let workers = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        self.mods
            .iter()
            .map(|m| {
                let live = workers
                    .get(m.id())
                    .map(|w| w.live.load(Ordering::SeqCst))
                    .unwrap_or(0);
                CatalogItem {
                    id: m.id().to_string(),
                    title: m.title().to_string(),
                    enabled: self.is_enabled(m.id()),
                    status: self
                        .store
                        .get(m.id())
                        .map(|s| s.status)
                        .unwrap_or(Status::Todo),
                    interval_ms: m.interval().as_millis() as u64,
                    cost: m.cost(),
                    threads_live: live,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicU32;

    struct Fake {
        id: &'static str,
        calls: Arc<AtomicU32>,
        fail: bool,
        slow_ms: u64,
    }

    impl Module for Fake {
        fn id(&self) -> &'static str {
            self.id
        }
        fn title(&self) -> &'static str {
            "fake"
        }
        fn interval(&self) -> Duration {
            Duration::from_millis(60)
        }
        fn fetch(&self) -> Result<Value, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.slow_ms > 0 {
                thread::sleep(Duration::from_millis(self.slow_ms));
            }
            if self.fail {
                Err("数据源没连上".into())
            } else {
                Ok(json!({ "n": 1 }))
            }
        }
    }

    fn reg(mods: Vec<Arc<dyn Module>>) -> (Arc<Registry>, Arc<Store>) {
        let store = Arc::new(Store::new());
        let notify: Notify = Arc::new(|_| {});
        (Arc::new(Registry::new(mods, store.clone(), notify)), store)
    }

    #[test]
    fn disable_stops_thread_and_reports_zero() {
        let calls = Arc::new(AtomicU32::new(0));
        let m = Arc::new(Fake {
            id: "fake",
            calls: calls.clone(),
            fail: false,
            slow_ms: 0,
        });
        let (r, _store) = reg(vec![m]);
        r.enable("fake");

        thread::sleep(Duration::from_millis(200));
        let before = calls.load(Ordering::SeqCst);
        assert!(before >= 2, "应该已经刷了几轮，实际 {before}");
        assert_eq!(r.catalog()[0].threads_live, 2, "调度 + 取数两条线程都应计入");

        assert!(r.disable("fake"), "禁用后线程数必须归零");
        assert_eq!(r.catalog()[0].threads_live, 0);

        // 线程真的停了：等两轮周期后调用次数不再增长
        thread::sleep(Duration::from_millis(200));
        assert_eq!(calls.load(Ordering::SeqCst), before, "线程没停干净");
    }

    #[test]
    fn notified_snapshot_carries_monotonic_seq() {
        let calls = Arc::new(AtomicU32::new(0));
        let m = Arc::new(Fake {
            id: "seqfake",
            calls: calls.clone(),
            fail: false,
            slow_ms: 0,
        });
        let store = Arc::new(Store::new());
        let seqs = Arc::new(Mutex::new(Vec::new()));
        let seqs_c = seqs.clone();
        let notify: Notify = Arc::new(move |snap| seqs_c.lock().unwrap().push(snap.seq));
        let r = Arc::new(Registry::new(vec![m], store, notify));
        r.enable("seqfake");
        thread::sleep(Duration::from_millis(180));
        r.disable("seqfake");
        let got = seqs.lock().unwrap().clone();
        assert!(got.len() >= 2, "应该推送了多轮快照：{got:?}");
        assert!(got.iter().all(|&s| s > 0), "推送的快照 seq 不能是 0：{got:?}");
        assert!(got.windows(2).all(|w| w[0] < w[1]), "seq 必须递增：{got:?}");
    }

    #[test]
    fn failure_degrades_but_keeps_data() {
        let calls = Arc::new(AtomicU32::new(0));
        let ok = Arc::new(Fake {
            id: "f",
            calls: calls.clone(),
            fail: false,
            slow_ms: 0,
        });
        let (r, store) = reg(vec![ok]);
        r.enable("f");
        thread::sleep(Duration::from_millis(120));
        assert!(store.get("f").unwrap().has_data());
        r.disable("f");

        // 直接验证 fail 路径
        let snap = store.get("f").unwrap();
        let bad = Snapshot::fail("f", Some(snap), "超时 800ms".into(), &clock::now(), 800);
        store.put(bad);
        let after = store.get("f").unwrap();
        assert_eq!(after.status, Status::Error);
        assert!(after.has_data(), "降级时不能把好数据丢掉");
    }

    #[test]
    fn slow_fetch_times_out_and_keeps_last_good() {
        // 预算 80ms、fetch 睡 400ms：框架必须在预算到点时就放弃，而不是干等
        struct Slow {
            calls: Arc<AtomicU32>,
        }
        impl Module for Slow {
            fn id(&self) -> &'static str {
                "slow"
            }
            fn title(&self) -> &'static str {
                "slow"
            }
            fn interval(&self) -> Duration {
                Duration::from_millis(60)
            }
            fn budget(&self) -> Duration {
                Duration::from_millis(80)
            }
            fn fetch(&self) -> Result<Value, String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(400));
                Ok(json!({ "late": true }))
            }
        }

        let calls = Arc::new(AtomicU32::new(0));
        let m = Arc::new(Slow {
            calls: calls.clone(),
        });
        let (r, store) = reg(vec![m]);

        // 先塞一份好数据，模拟"上次成功"
        store.put(Snapshot::ok("slow", json!({ "n": 1 }), &clock::now(), 5));
        r.enable("slow");

        thread::sleep(Duration::from_millis(250));
        let snap = store.get("slow").unwrap();
        assert_eq!(snap.status, Status::Error, "超时应该是 Error 而不是无限等");
        assert!(
            snap.error.as_deref().unwrap_or("").contains("放弃等待"),
            "错误文案要说清是超时：{:?}",
            snap.error
        );
        assert!(snap.has_data(), "超时不能把上一次的好数据丢掉");

        // in-flight guard：400ms 的慢 fetch 还没回来，重复轮询不能堆叠多个线程
        let started_while_busy = calls.load(Ordering::SeqCst);
        assert_eq!(started_while_busy, 1, "超时后下一轮应跳过而不是再起一次");

        r.disable("slow");
        let after = calls.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            after,
            "禁用后不该再有新的取数"
        );
    }

    #[test]
    fn todo_module_costs_no_thread() {
        struct Todo;
        impl Module for Todo {
            fn id(&self) -> &'static str {
                "todo"
            }
            fn title(&self) -> &'static str {
                "todo"
            }
            fn interval(&self) -> Duration {
                Duration::ZERO
            }
            fn cost(&self) -> Cost {
                Cost::NONE
            }
            fn status(&self) -> Status {
                Status::Todo
            }
            fn fetch(&self) -> Result<Value, String> {
                Ok(json!({ "hint": "还没接" }))
            }
        }
        let (r, store) = reg(vec![Arc::new(Todo)]);
        r.enable("todo");
        assert_eq!(store.get("todo").unwrap().status, Status::Todo);
        assert_eq!(r.catalog()[0].threads_live, 0);
    }

    #[test]
    fn start_configured_skips_disabled_modules() {
        struct Off;
        impl Module for Off {
            fn id(&self) -> &'static str {
                "offmod"
            }
            fn title(&self) -> &'static str {
                "offmod"
            }
            fn fetch(&self) -> Result<Value, String> {
                Ok(json!({}))
            }
        }
        let calls = Arc::new(AtomicU32::new(0));
        let on = Arc::new(Fake {
            id: "onmod",
            calls: calls.clone(),
            fail: false,
            slow_ms: 0,
        });
        let (r, _store) = reg(vec![on, Arc::new(Off)]);
        let mut cfg = BTreeMap::new();
        cfg.insert("offmod".to_string(), false);
        r.start_configured(&cfg);
        assert!(r.is_enabled("onmod"));
        assert!(!r.is_enabled("offmod"), "配置里关掉的模块不该起线程");
        r.stop_all();
        assert!(!r.is_enabled("onmod"));
    }

    struct SlowNet;
    impl Module for SlowNet {
        fn id(&self) -> &'static str {
            "slownet"
        }
        fn title(&self) -> &'static str {
            "slownet"
        }
        fn interval(&self) -> Duration {
            Duration::from_secs(30)
        }
        fn budget(&self) -> Duration {
            Duration::from_secs(3)
        }
        fn fetch(&self) -> Result<Value, String> {
            thread::sleep(Duration::from_millis(250));
            Ok(json!({ "fresh": true }))
        }
    }

    #[test]
    fn manual_refresh_while_busy_does_not_write_fail_snapshot() {
        let (r, store) = reg(vec![Arc::new(SlowNet)]);
        r.enable("slownet");
        // 等首轮取数已经在 fetch 线程里跑起来
        thread::sleep(Duration::from_millis(60));
        assert!(store.get("slownet").is_none(), "首轮尚未返回时不应已有快照");
        // 手动刷新撞上进行中的取数：应跳过，而不是把模块标成 Error
        r.refresh("slownet");
        thread::sleep(Duration::from_millis(30));
        let mid = store.get("slownet");
        assert!(
            mid.is_none(),
            "busy 跳过的手动刷新不得写入快照，实际写入了 {:?}",
            mid.map(|s| (s.status, s.error))
        );
        thread::sleep(Duration::from_millis(320));
        let done = store.get("slownet").expect("首轮慢取数完成后应有快照");
        assert_eq!(done.status, Status::Ok, "慢取数成功后快照应健康：{:?}", done.error);
        r.disable("slownet");
    }

    #[test]
    fn concurrent_enable_disable_never_leaves_orphan_threads() {
        let calls = Arc::new(AtomicU32::new(0));
        let m = Arc::new(Fake {
            id: "tog",
            calls: calls.clone(),
            fail: false,
            slow_ms: 5,
        });
        let (r, _store) = reg(vec![m]);
        let mut hs = Vec::new();
        for i in 0..6 {
            let r2 = r.clone();
            hs.push(thread::spawn(move || {
                for _ in 0..20 {
                    if i % 2 == 0 {
                        r2.enable("tog");
                    } else {
                        r2.disable("tog");
                    }
                }
            }));
        }
        for h in hs {
            let _ = h.join();
        }
        r.disable("tog");
        assert!(!r.is_enabled("tog"));
        assert_eq!(r.catalog()[0].threads_live, 0, "并发启停结束后禁用模块不得残留线程");
    }

    #[test]
    fn disable_does_not_hang_during_slow_refresh() {
        let calls = Arc::new(AtomicU32::new(0));
        let m = Arc::new(Fake {
            id: "slowref",
            calls,
            fail: false,
            slow_ms: 2500,
        });
        let (r, _store) = reg(vec![m]);
        r.enable("slowref");
        thread::sleep(Duration::from_millis(30));
        r.refresh("slowref");
        let t0 = Instant::now();
        r.disable("slowref");
        assert!(
            t0.elapsed() < Duration::from_millis(1600),
            "慢刷新期间 disable 不应死等（实际耗时 {:?}）",
            t0.elapsed()
        );
        assert!(!r.is_enabled("slowref"));
    }
}