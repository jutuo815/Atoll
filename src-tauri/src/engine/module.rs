// 模块框架（§11 第 4 步）
//
// 加一个模块要动的地方只有两处：
//   1. `modules/<名字>.rs`：实现 `Module`，在 `modules::build()` 里 push 进去；
//   2. `ui/js/modules/<名字>.js`：`defineModule({ id, title, icon, render })`。
// 其余（后台刷新线程、快照缓存、失败降级、资源登记、量高、翻页、徽章）都由框架接管。
//
// 资源登记：每个模块声明自己要几个线程/句柄/监听；框架在启停时加减，
// `catalog()` 报的是**实时存活数**，所以「禁用后归零」是可核对的，不是口头的。

use serde::Serialize;
use serde_json::Value;
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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
    pub const THREAD: Self = Self {
        threads: 1,
        handles: 0,
        watchers: 0,
    };
}

pub trait Module: Send + Sync + 'static {
    /// 稳定 id：前端 descriptor 必须同名，否则面板是空的（框架会报错）
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;

    /// 后台刷新周期。Todo 模块给 0，框架不会为它起线程。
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

struct Worker {
    stop: Arc<AtomicBool>,
    live: Arc<AtomicUsize>,
    join: Option<JoinHandle<()>>,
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

pub struct Registry {
    mods: Vec<Arc<dyn Module>>,
    store: Arc<Store>,
    notify: Notify,
    workers: Mutex<HashMap<&'static str, Worker>>,
    enabled: Mutex<HashSet<&'static str>>,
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

/// 带硬预算地跑一次 fetch。
///
/// 为什么另起线程：`fetch` 是模块自定义代码，里面可能卡在网络/文件锁上，
/// 光靠 `Instant` 记 `took_ms` 只能事后知道慢，界面还是会被拖着不更新。
/// 这里把 fetch 丢到临时线程，主循环 `recv_timeout(budget)`：
/// 超时就当失败（保留旧快照 + 底部写明原因），**不等它回来**。
/// 被放弃的那次取数会在后台自然结束，结果被丢弃（channel 断开）。
fn fetch_with_budget(m: &Arc<dyn Module>) -> (Result<Value, String>, u64) {
    let budget = m.budget();
    let started = Instant::now();
    let (tx, rx) = std::sync::mpsc::channel::<Result<Value, String>>();
    let module = m.clone();

    let spawned = thread::Builder::new()
        .name(format!("atoll-{}-fetch", m.id()))
        .spawn(move || {
            let res = catch_unwind(AssertUnwindSafe(|| module.fetch()))
                .map_err(|p| format!("模块 panic：{}", panic_message(p)))
                .and_then(|r| r);
            let _ = tx.send(res);
        });

    if let Err(e) = spawned {
        let took = started.elapsed().as_millis() as u64;
        return (Err(format!("起取数线程失败：{e}")), took);
    }

    let out = match rx.recv_timeout(budget) {
        Ok(res) => res,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "超过 {}ms 没返回，已放弃等待（界面用上一次的好数据）",
            budget.as_millis()
        )),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err("取数线程没把结果送回来".to_string())
        }
    };
    (out, started.elapsed().as_millis() as u64)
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
        }
    }

    pub fn start_all(&self) {
        for m in &self.mods {
            if m.enabled_by_default() {
                self.enable(m.id());
            }
        }
    }

    pub fn module(&self, id: &str) -> Option<Arc<dyn Module>> {
        self.mods.iter().find(|m| m.id() == id).cloned()
    }

    /// 起一个模块：Todo 只写一次提示不建线程；其余一个模块一个线程。
    pub fn enable(&self, id: &str) {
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
            let snap = Snapshot::todo(m.id(), &hint);
            self.store.put(snap.clone());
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
        let name = format!("atoll-{}", m.id());

        let join = thread::Builder::new()
            .name(name)
            .spawn(move || {
                while !stop_t.load(Ordering::Relaxed) {
                    let now = clock::now();
                    let (res, took) = fetch_with_budget(&module);

                    let snap = match res {
                        Ok(v) => Snapshot::ok(module.id(), v, &now, took),
                        Err(e) => {
                            Snapshot::fail(module.id(), store.get(module.id()), e, &now, took)
                        }
                    };
                    store.put(snap.clone());
                    notify(snap);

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
            })
            .expect("起模块线程失败");

        self.workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                m.id(),
                Worker {
                    stop,
                    live,
                    join: Some(join),
                },
            );
    }

    /// 停一个模块：置停止位并 join，返回时线程已经真的结束（资源归零）。
    pub fn disable(&self, id: &str) -> bool {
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

        match worker {
            Some(w) => {
                w.stop.store(true, Ordering::SeqCst);
                if let Some(j) = w.join {
                    let _ = j.join();
                }
                w.live.load(Ordering::SeqCst) == 0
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

    /// 手动刷新一次（面板上的「重试」按钮走这里）。不阻塞 IPC。
    pub fn refresh(&self, id: &str) {
        let Some(m) = self.module(id) else { return };
        if m.status() == Status::Todo {
            return;
        }
        let store = self.store.clone();
        let notify = self.notify.clone();
        thread::spawn(move || {
            let now = clock::now();
            let (res, took) = fetch_with_budget(&m);
            let snap = match res {
                Ok(v) => Snapshot::ok(m.id(), v, &now, took),
                Err(e) => Snapshot::fail(m.id(), store.get(m.id()), e, &now, took),
            };
            store.put(snap.clone());
            notify(snap);
        });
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
        assert_eq!(r.catalog()[0].threads_live, 1);

        assert!(r.disable("fake"), "禁用后线程数必须归零");
        assert_eq!(r.catalog()[0].threads_live, 0);

        // 线程真的停了：等两轮周期后调用次数不再增长
        thread::sleep(Duration::from_millis(200));
        assert_eq!(calls.load(Ordering::SeqCst), before, "线程没停干净");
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

        // 换成会失败的模块：重新建一个 registry 同一 id 不行，这里直接验证 fail 路径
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
        assert_eq!(snap.took_ms >= 80, true, "耗时应该记下预算量级");

        r.disable("slow");
        let after = calls.load(Ordering::SeqCst);
        thread::sleep(Duration::from_millis(200));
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
}
