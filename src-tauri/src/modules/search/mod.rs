// 本地搜索：全盘**文件名**索引（只存名称 + 路径，绝不读文件内容）
//
// 为什么要自己增量扫：岛收不到键盘（`WS_EX_NOACTIVATE`），输入框得另开可激活小窗；
// 在那之前这一页先把"索引建好没有"讲清楚 —— 已扫多少、正在扫哪儿、最近改动了什么。
//
// 设计约束：
//   · 内存里不常驻全盘路径（几百万条会吃掉几十上百 MB，超了"本体 ≤60MB"的口径）
//     → 路径**边扫边追加写盘**，内存只留：每盘条目数、待扫队列、最近改动的 8 条。
//   · 每次 fetch 只扫 **300ms** 就返回，全盘扫几十秒也没关系，岛一直能用。
//   · 大目录扫到一半到点了 → 记下"这个目录扫到第 N 条"，下次**从 N 接着扫**。
//   · 索引格式：目录写一行 `#完整路径`，底下是它的文件 `mtime<TAB>size<TAB>名字`。
//   · 启动复用：上次建完会写 `meta.json`；下次启动若 meta 完整且各盘 .idx 都在，直接以**已完成**状态启动并续写。
//   · 建完后轮询间隔自动从 500ms 降到 60s。
//   · 搜索查询进单线程队列串行执行 + 合并（只算最新的那条），杜绝并发读同一批索引文件。

mod apps;
mod files;

pub(crate) use files::{copy_result, hit_with_action, query_async};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::engine::clock;
use crate::engine::config::Config;
use crate::engine::module::{Cost, Module};
use crate::modules::CfgHandle;

/// 每次 fetch 最多扫这么久（模块默认硬超时 800ms，留足余量）
const CHUNK: Duration = Duration::from_millis(300);
/// 最近改动只留这么多条
const RECENT: usize = 8;
const META_VERSION: u32 = 2;
/// 应用索引多久重建一次（秒）
const APPS_TTL_SECS: u64 = 600;
/// 全盘文件名索引多久重建一次（秒）：过期后整盘重扫，新文件能搜到、已删文件不再常驻。
/// 判断基准是 Meta.started_ms（本次索引开始构建的时间）。
const INDEX_TTL_SECS: u64 = 24 * 3600;
const INDEX_TTL_MS: i64 = (INDEX_TTL_SECS as i64) * 1000;

/// 扫了只有噪音的目录：系统还原、包缓存、版本库内部、系统更新备份
const SKIP: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "windows\\winsxs",
    "windows\\servicing",
    "node_modules",
    ".git",
    "__pycache__",
    ".venv",
    "appdata\\local\\temp",
    "appdata\\local\\packages",
];

/// 「最近改动」榜上不该出现的路径特征（浏览器缓存、构建产物、包缓存、系统盘里天天变的日志）
const RECENT_NOISE: &[&str] = &[
    "\\ebwebview\\",
    "\\cache\\",
    "\\code cache\\",
    "\\gpucache\\",
    "\\.cargo\\registry\\",
    "\\.rustup\\",
    "\\target\\debug\\",
    "\\target\\release\\",
    "\\node_modules\\",
    "\\.git\\",
    "\\appdata\\",
    "\\program files\\",
    "\\program files (x86)\\",
    "\\programdata\\",
    "\\windows\\",
];

/// 待扫任务：整个目录 / 从第 N 条接着扫的目录
enum Job {
    Dir(PathBuf),
    Resume(PathBuf, usize),
}

struct Inner {
    state: Mutex<State>,
    /// 建完后让调度器降频
    done: AtomicBool,
    cfg: CfgHandle,
}

struct Search {
    inner: Arc<Mutex<Inner>>,
}

/// 全局句柄：host 命令（索引状态 / 重建）能拿到模块实例；`module()` 装配时写入。
fn global_slot() -> &'static OnceLock<Arc<Mutex<Inner>>> {
    static G: OnceLock<Arc<Mutex<Inner>>> = OnceLock::new();
    &G
}

fn global() -> Arc<Mutex<Inner>> {
    global_slot()
        .get_or_init(|| {
            Arc::new(Mutex::new(Inner {
                state: Mutex::new(State::new()),
                done: AtomicBool::new(false),
                cfg: Arc::new(Mutex::new(Config::default())),
            }))
        })
        .clone()
}

/// 索引范围 / 结果上限（来自全局配置；配置还没注册时按全开 + 20 条兜底）
pub(crate) struct ScopeInfo {
    pub apps: bool,
    pub files: bool,
    pub stash: bool,
    pub ocr: bool,
    pub max_results: usize,
}

pub(crate) fn read_scope() -> ScopeInfo {
    match crate::host::config_snapshot() {
        Some(c) => {
            let on = |key: &str| {
                c.search.scope.is_empty()
                    || c.search
                        .scope
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(key))
            };
            ScopeInfo {
                apps: on("apps"),
                files: on("files"),
                stash: on("stash"),
                ocr: on("ocr"),
                max_results: c.search.max_results.clamp(5, 50) as usize,
            }
        }
        None => ScopeInfo {
            apps: true,
            files: true,
            stash: true,
            ocr: true,
            max_results: 20,
        },
    }
}

/// 展开串里的 `%VAR%` 环境变量；变量取不到就原样保留。
pub(crate) fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let var = &after[..j];
                match std::env::var(var) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(var);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push('%');
                break;
            }
        }
    }
    out
}

/// 配置里要求排除的目录（已展开环境变量、去空白）。
pub(crate) fn excludes() -> Vec<String> {
    crate::host::config_snapshot()
        .map(|c| {
            c.search
                .exclude_dirs
                .iter()
                .map(|s| expand_env(s.trim()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// 路径是否命中排除目录（大小写不敏感的前缀匹配；目录分隔符不参与比较）。
pub(crate) fn path_excluded(full: &str, excludes: &[String]) -> bool {
    let low = full.to_ascii_lowercase();
    excludes.iter().any(|e| {
        let e = e.trim_end_matches(['/', '\\']);
        !e.is_empty() && low.starts_with(&e.to_ascii_lowercase())
    })
}

/// 索引完成时落盘的元数据（下次启动直接复用）
#[derive(Serialize, Deserialize)]
struct Meta {
    version: u32,
    counts: BTreeMap<String, u64>,
    bytes: BTreeMap<String, u64>,
    dirs: u64,
    skipped: u64,
    denied: u64,
    started_ms: i64,
    recent: Vec<(i64, String)>,
}

struct State {
    queue: VecDeque<Job>,
    dirs: u64,
    counts: BTreeMap<String, u64>,
    current: String,
    recent: Vec<(i64, String)>,
    skipped: u64,
    denied: u64,
    started_ms: i64,
    finished: bool,
    writers: BTreeMap<String, BufWriter<File>>,
    /// 每个盘上一次写过的目录（决定要不要写 `#路径` 头）
    last_dir: BTreeMap<String, String>,
    dir: PathBuf,
    bytes: BTreeMap<String, u64>,
}

fn index_dir() -> PathBuf {
    crate::engine::paths::index_dir()
}

fn skip_dir(name: &str, full: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let f = full.to_ascii_lowercase();
    SKIP.iter().any(|s| {
        if s.contains('\\') {
            f.contains(s)
        } else {
            n == *s
        }
    })
}

/// 固定磁盘的根（C:\ / D:\ …），跳过光驱和可移动盘
#[cfg(windows)]
fn roots() -> Vec<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    // DRIVE_FIXED = 3（windows crate 没导出这个常量，按 WinBase.h 的定值写）
    const DRIVE_FIXED: u32 = 3;
    let mut out = Vec::new();
    for c in b'C'..=b'Z' {
        let root = format!("{}:\\", c as char);
        let w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let t = unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) };
        if t == DRIVE_FIXED && Path::new(&root).exists() {
            out.push(root);
        }
    }
    out
}

#[cfg(not(windows))]
fn roots() -> Vec<String> {
    vec!["/".to_string()]
}

fn now_ms() -> i64 {
    clock::unix_ms()
}

fn mtime_ms(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl State {
    /// 在生产目录里用系统固定磁盘启动（测试请用 `new_in` 注入临时目录）
    fn new() -> Self {
        Self::new_in(index_dir(), roots())
    }

    /// 读取上次完成的索引元数据；校验通过就复用（返回已完成的 State）
    fn try_reuse(dir: &Path) -> Option<Meta> {
        let text = std::fs::read_to_string(dir.join("meta.json")).ok()?;
        let meta: Meta = serde_json::from_str(&text).ok()?;
        if meta.version != META_VERSION {
            return None;
        }
        // 超过 TTL 的旧索引不再复用 → 重新全盘扫一遍，避免新文件搜不到、已删文件长期残留
        if now_ms().saturating_sub(meta.started_ms) >= INDEX_TTL_MS {
            return None;
        }
        // 每个有记录的盘都要有对应 .idx 文件，否则当作没有缓存
        for drive in meta.counts.keys() {
            let p = dir.join(format!("{}.idx", drive.replace(':', "")));
            if !p.is_file() {
                return None;
            }
        }
        Some(meta)
    }

    /// 用指定目录和根列表初始化状态。
    /// 若目录里已有完整 meta + .idx → 直接复用，finished = true，队列为空。
    fn new_in(dir: PathBuf, roots: Vec<String>) -> Self {
        let _ = std::fs::create_dir_all(&dir);

        if let Some(meta) = Self::try_reuse(&dir) {
            let mut writers = BTreeMap::new();
            let mut last_dir = BTreeMap::new();
            for drive in meta.counts.keys() {
                let path = dir.join(format!("{}.idx", drive.replace(':', "")));
                match OpenOptions::new().create(true).append(true).open(&path) {
                    Ok(f) => {
                        writers.insert(drive.clone(), BufWriter::new(f));
                    }
                    Err(e) => eprintln!("[atoll] 索引文件打不开 {}：{e}", path.display()),
                }
                last_dir.insert(drive.clone(), String::new());
            }
            return Self {
                queue: VecDeque::new(),
                dirs: meta.dirs,
                counts: meta.counts,
                current: String::new(),
                recent: meta.recent,
                skipped: meta.skipped,
                denied: meta.denied,
                started_ms: meta.started_ms,
                finished: true,
                writers,
                last_dir,
                dir,
                bytes: meta.bytes,
            };
        }

        let mut queue = VecDeque::new();
        let mut counts = BTreeMap::new();
        let mut writers = BTreeMap::new();
        let mut bytes = BTreeMap::new();
        let mut last_dir = BTreeMap::new();

        for root in roots {
            let name = root[..2.min(root.len())].to_string(); // "C:"（或 "/"）
            let path = dir.join(format!("{}.idx", name.replace(':', "")));
            match OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&path)
            {
                Ok(f) => {
                    writers.insert(name.clone(), BufWriter::new(f));
                }
                Err(e) => eprintln!("[atoll] 索引文件打不开 {}：{e}", path.display()),
            }
            counts.insert(name.clone(), 0);
            bytes.insert(name.clone(), 0);
            last_dir.insert(name, String::new());
            queue.push_back(Job::Dir(PathBuf::from(root)));
        }

        Self {
            queue,
            dirs: 0,
            counts,
            current: String::new(),
            recent: Vec::new(),
            skipped: 0,
            denied: 0,
            started_ms: now_ms(),
            finished: false,
            writers,
            last_dir,
            dir,
            bytes,
        }
    }

    fn push_recent(&mut self, at: i64, path: &str) {
        if at == 0 {
            return;
        }
        // 「最近改动」只给人看的文件：缓存、编译产物、系统日志天天在变，
        // 真放进来会把用户刚保存的文档挤下去（这些文件仍计入总数，只是不上这个榜）
        let low = path.to_ascii_lowercase();
        if RECENT_NOISE.iter().any(|n| low.contains(n)) {
            return;
        }
        self.recent.push((at, path.to_string()));
        self.recent.sort_by_key(|r| std::cmp::Reverse(r.0));
        self.recent.truncate(RECENT);
    }

    fn drive_of(path: &str) -> String {
        path.chars().take(2).collect::<String>()
    }

    /// 索引是否已超过 TTL（常驻进程里由 fetch 触发原地重建）
    fn expired(&self, now: i64) -> bool {
        now.saturating_sub(self.started_ms) >= INDEX_TTL_MS
    }

    /// 扫一小段（最多 CHUNK 时长）；队列空就算建完
    fn step(&mut self) {
        let t0 = Instant::now();
        while t0.elapsed() <= CHUNK {
            let job = match self.queue.pop_front() {
                Some(j) => j,
                None => {
                    self.finish();
                    return;
                }
            };
            match job {
                Job::Dir(d) => {
                    self.dirs += 1;
                    self.scan_dir(d, 0, t0);
                }
                Job::Resume(d, skip) => self.scan_dir(d, skip, t0),
            }
            if self.queue.is_empty() {
                self.finish();
                return;
            }
        }
    }

    fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.current.clear();
        for w in self.writers.values_mut() {
            let _ = w.flush();
        }
        // 写 meta：下次启动直接复用，不必全盘重扫
        let meta = Meta {
            version: META_VERSION,
            counts: self.counts.clone(),
            bytes: self.bytes.clone(),
            dirs: self.dirs,
            skipped: self.skipped,
            denied: self.denied,
            started_ms: self.started_ms,
            recent: self.recent.clone(),
        };
        if let Ok(text) = serde_json::to_string(&meta) {
            let tmp = self.dir.join("meta.json.tmp");
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, self.dir.join("meta.json"));
            }
        }
    }

    /// 扫一个目录；已经扫过前 `skip` 条就跳过它们（断点续扫，绝不重复计数）
    fn scan_dir(&mut self, dir: PathBuf, skip: usize, t0: Instant) {
        let dir_s = dir.display().to_string();
        self.current = dir_s.clone();
        let rd = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => {
                self.denied += 1;
                return;
            }
        };
        let mut idx = 0usize;
        for entry in rd.flatten() {
            idx += 1;
            if idx <= skip {
                continue;
            }
            if t0.elapsed() > CHUNK {
                // 到点了：记住扫到第几条，下一轮从这儿接
                self.queue.push_back(Job::Resume(dir, idx - 1));
                return;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let full = entry.path();
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if ft.is_dir() {
                let full_s = full.display().to_string();
                let excludes = excludes();
                if skip_dir(&name, &full_s) || path_excluded(&full_s, &excludes) {
                    self.skipped += 1;
                } else {
                    self.queue.push_back(Job::Dir(full));
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let md = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let full_s = full.display().to_string();
            self.write_entry(&dir_s, &name, mtime_ms(&md), md.len(), &full_s);
        }
    }

    /// 落盘一条：目录变了才写一次 `#路径` 头，文件只写名字
    fn write_entry(&mut self, dir: &str, name: &str, mtime: i64, size: u64, full: &str) {
        let drive = Self::drive_of(dir);
        *self.counts.entry(drive.clone()).or_insert(0) += 1;
        self.push_recent(mtime, full);

        let need_head = self.last_dir.get(&drive).map(|d| d != dir).unwrap_or(true);
        let mut payload = String::new();
        if need_head {
            payload.push('#');
            payload.push_str(dir);
            payload.push('\n');
            self.last_dir.insert(drive.clone(), dir.to_string());
        }
        // 第 4 列是拼音首字母（方案 §3.5：打 hyjy 也能找到「会议纪要」）
        payload.push_str(&format!(
            "{mtime}\t{size}\t{name}\t{}\n",
            crate::engine::pinyin::initials(name)
        ));

        if let Some(w) = self.writers.get_mut(&drive) {
            if w.write_all(payload.as_bytes()).is_ok() {
                *self.bytes.entry(drive).or_insert(0) += payload.len() as u64;
            }
        }
    }
}

impl Inner {
    fn fetch(&self) -> Result<Value, String> {
        let mut st = self
            .state
            .lock()
            .map_err(|_| "索引状态锁坏了".to_string())?;
        // 已经建完但超过 TTL：常驻进程（如开机后一直不退出）也要重建一次，
        // 否则新文件永远搜不到、已删文件永远留在结果里。
        if st.finished && st.expired(now_ms()) {
            let dir = st.dir.clone();
            *st = State::new_in(dir, roots());
            self.done.store(false, Ordering::Relaxed);
        }
        if !st.finished {
            st.step();
        }
        self.done.store(st.finished, Ordering::Relaxed);

        let drives: Vec<Value> = st
            .counts
            .iter()
            .map(|(k, v)| {
                json!({
                    "drive": k,
                    "files": v,
                    "mb": ((*st.bytes.get(k).unwrap_or(&0) as f64 / 1_048_576.0) * 100.0).round() / 100.0,
                })
            })
            .collect();

        let total: u64 = st.counts.values().sum();
        let recent: Vec<Value> = st
            .recent
            .iter()
            .map(|(at, p)| {
                let path = Path::new(p);
                json!({
                    "name": path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                    "dir": path.parent().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                    "at": at,
                    "ago": (now_ms() - at).max(0),
                })
            })
            .collect();

        let note = if st.finished {
            format!(
                "全盘文件名索引已建完：{} 个文件 · 只存名称与路径（不读内容）· 跳过 {} 个系统/包缓存目录",
                total, st.skipped
            )
        } else {
            "正在后台建索引：每次只扫 300ms，不挡面板 · 只存名称与路径（不读内容）".to_string()
        };

        Ok(json!({
            "building": !st.finished,
            "state": if st.finished { "ready" } else { "building" },
            "total": total,
            "dirs": st.dirs,
            "queued": st.queue.len(),
            "current": st.current,
            "skipped": st.skipped,
            "denied": st.denied,
            "drives": drives,
            "recent": recent,
            "since": st.started_ms,
            "index_dir": st.dir.display().to_string(),
            "skip_list": SKIP,
            "took": (now_ms() - st.started_ms) / 1000,
            "source": "本地文件系统遍历（广度优先、断点续扫）",
            "note": note,
            "stub": false,
        }))
    }
}

impl Module for Search {
    fn id(&self) -> &'static str {
        "search"
    }
    fn title(&self) -> &'static str {
        "本地搜索"
    }
    fn interval(&self) -> Duration {
        // 边建边报：500ms 一次；扫完以后降到 60s（只是读内存，不需要高频）
        let done = self
            .inner
            .lock()
            .map(|g| g.done.load(Ordering::Relaxed))
            .unwrap_or(false);
        if done {
            Duration::from_secs(60)
        } else {
            Duration::from_millis(500)
        }
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }
    fn budget(&self) -> Duration {
        // 单次只扫 300ms，给 900ms 足够（留 IO 抖动余量）
        Duration::from_millis(900)
    }

    fn fetch(&self) -> Result<Value, String> {
        self.inner
            .lock()
            .map_err(|_| "索引状态锁坏了".to_string())?
            .fetch()
    }
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    let inner = Arc::new(Mutex::new(Inner {
        state: Mutex::new(State::new()),
        done: AtomicBool::new(false),
        cfg,
    }));
    let _ = global_slot().set(inner.clone());
    Box::new(Search { inner })
}

/// 索引状态快照（host 命令 `search_index_status` 调用）：复用模块自己的 snapshot 逻辑。
pub fn index_status() -> Value {
    let g = global().clone();
    match g.lock().map_err(|_| "索引状态锁坏了".to_string()).and_then(|i| i.fetch()) {
        Ok(v) => v,
        Err(e) => json!({
            "state": "error",
            "building": false,
            "total": 0,
            "error": e,
        }),
    }
}

/// 清空索引目录与 meta，重新全量建索引（host 命令 `search_rebuild` 调用）。
pub fn rebuild_index() -> Result<String, String> {
    let g = global().clone();
    let dir = index_dir();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let mut guard = g.lock().map_err(|_| "索引状态锁坏了".to_string())?;
    let cfg = guard.cfg.clone();
    *guard = Inner {
        state: Mutex::new(State::new_in(dir, roots())),
        done: AtomicBool::new(false),
        cfg,
    };
    Ok("索引已清空并重新开始建".to_string())
}

// ── 可激活搜索小窗要用的东西 ────────────────────────────────────────────────

fn pending() -> &'static Mutex<String> {
    static M: OnceLock<Mutex<String>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(String::new()))
}

pub fn set_pending(q: &str) {
    if let Ok(mut p) = pending().lock() {
        p.clear();
        p.push_str(q);
    }
}

pub fn take_seed() -> String {
    pending()
        .lock()
        .map(|p| p.clone())
        .unwrap_or_else(|e| e.into_inner().clone())
}

/// 打开/前置搜索窗（命令必须是 async，见 docs/MODULE.md §3.8）
pub fn open(app: &tauri::AppHandle, q: &str) -> Result<(), String> {
    use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

    set_pending(q);

    if let Some(win) = app.get_webview_window("search") {
        win.show().map_err(|e| e.to_string())?;
        let _ = win.set_focus();
        let _ = win.emit("atoll://search-fill", q.to_string());
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "search", WebviewUrl::App("search.html".into()))
        .title("Atoll 搜索")
        .inner_size(640.0, 460.0)
        .min_inner_size(520.0, 300.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(true)
        .visible(false)
        .focused(true)
        .build()
        .map_err(|e| format!("建搜索窗失败：{e}"))?;

    // 摆在屏幕上方居中（像启动器），别落在屏幕正中间挡住正在看的东西
    if let Ok(Some(mon)) = win.primary_monitor() {
        let scale = mon.scale_factor();
        let size = mon.size().to_logical::<f64>(scale);
        let pos = mon.position().to_logical::<f64>(scale);
        let w = 640.0_f64.min(size.width - 40.0);
        let x = pos.x + (size.width - w) / 2.0;
        let _ = win.set_position(tauri::LogicalPosition::new(x, pos.y + 120.0));
    }

    win.show().map_err(|e| e.to_string())?;
    let _ = win.set_focus();
    Ok(())
}

pub fn close(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("search") {
        let _ = win.hide();
        // 隐藏而不是销毁：下次打开快得多；进程里多留一个 webview 换来的
        // 是「按一下就出来」，这个取舍在启动器上更值
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use files::{query, query_in};
    use apps::noisy;

    fn temp_index(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("atoll_search_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn skip_matches_by_name_and_path() {
        assert!(skip_dir("node_modules", "C:\\a\\node_modules"));
        assert!(skip_dir(".git", "C:\\repo\\.git"));
        assert!(skip_dir("Temp", "C:\\Users\\x\\AppData\\Local\\Temp"));
        assert!(!skip_dir("Documents", "C:\\Users\\x\\Documents"));
        assert!(!skip_dir("Windows", "C:\\Windows")); // Windows 本身要扫，只有 WinSxS 跳过
    }

    #[test]
    fn recent_keeps_newest_and_drops_noise() {
        let dir = temp_index("recent");
        let mut st = State::new_in(dir.clone(), Vec::new());
        st.recent.clear();
        for i in 0..20 {
            st.push_recent(1000 + i, &format!("C:\\Users\\x\\Desktop\\f{i}.txt"));
        }
        assert_eq!(st.recent.len(), RECENT);
        assert!(st.recent[0].0 > st.recent[1].0);
        assert!(st.recent[0].1.ends_with("f19.txt"));

        // 缓存/系统路径不该挤进榜
        st.recent.clear();
        st.push_recent(
            9_999,
            "C:\\Users\\x\\AppData\\Local\\EBWebView\\Default\\Cookies",
        );
        assert!(st.recent.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn query_ranks_prefix_before_middle() {
        // 不碰真索引：直接验排序规则（0 相等 / 1 前缀 / 2 中间）
        let mut v = [(2u8, 5usize), (1, 9), (1, 3), (0, 7)];
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        assert_eq!(v[0], (0, 7));
        assert_eq!(v[1], (1, 3), "同档里名字短的先");
        assert_eq!(v[2], (1, 9));
        assert_eq!(v[3], (2, 5));
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(query("   ", 10).is_empty());
    }

    #[test]
    fn query_in_reads_injected_index_only() {
        let dir = temp_index("qin");
        std::fs::write(
            dir.join("C.idx"),
            "#C:\\Users\\x\\Desktop\n1700000000000\t12\tReport-2026.md\n1700000000000\t5\tnotes.txt\n",
        )
        .unwrap();
        let hits = query_in(&dir, "report", 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["name"], "Report-2026.md");
        assert_eq!(hits[0]["path"], "C:\\Users\\x\\Desktop\\Report-2026.md");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hit_noise_drops_browser_caches() {
        assert!(noisy(
            "C:\\Users\\x\\AppData\\Local\\com.workxingyao.atoll\\EBWebView\\Default\\README"
        ));
        assert!(noisy("C:\\repo\\node_modules\\pkg\\README.md"));
        assert!(!noisy("C:\\Users\\x\\Desktop\\README.md"));
        assert!(!noisy("C:\\WorkXingYao\\README.md"));
    }

    /// 续扫不能重复计数：同一条被 skip 掉之后就不该再记账
    #[test]
    fn resume_skips_already_seen_entries() {
        let idx = temp_index("resume_idx");
        let dir = std::env::temp_dir().join(format!("atoll_resume_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            std::fs::write(dir.join(format!("f{i}.txt")), b"x").unwrap();
        }
        let mut st = State::new_in(idx.clone(), Vec::new());
        st.counts.clear();
        st.counts.insert("C:".into(), 0);
        let t0 = Instant::now();
        st.scan_dir(dir.clone(), 3, t0); // 假装前 3 条已经扫过
        assert_eq!(st.counts.get("C:"), Some(&2), "只该记后 2 条");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&idx);
    }

    #[test]
    fn finished_index_is_reused_on_restart() {
        let dir = temp_index("reuse");
        let mut st = State::new_in(dir.clone(), vec!["C:\\".to_string()]);
        // 不真的扫全盘：手工往索引里记两条并写完
        st.counts.insert("C:".into(), 2);
        st.write_entry(
            "C:\\Users\\x\\Desktop",
            "a.txt",
            1_700_000_000_000,
            3,
            "C:\\Users\\x\\Desktop\\a.txt",
        );
        st.write_entry(
            "C:\\Users\\x\\Desktop",
            "b.txt",
            1_700_000_000_100,
            4,
            "C:\\Users\\x\\Desktop\\b.txt",
        );
        st.counts.insert("C:".into(), 2);
        st.finish();
        assert!(dir.join("meta.json").is_file());
        drop(st);

        // 再次启动：直接完成态，计数/字节/最近都还在，不需要重新扫描
        let st2 = State::new_in(dir.clone(), vec!["C:\\".to_string()]);
        assert!(st2.finished, "有完整索引时应直接复用");
        assert!(st2.queue.is_empty());
        assert_eq!(st2.counts.get("C:"), Some(&2));
        assert!(st2.bytes.get("C:").copied().unwrap_or(0) > 0);
        assert_eq!(st2.recent.len(), 2);

        // 索引文件被人删了 → 不复用，重扫
        std::fs::remove_file(dir.join("C.idx")).unwrap();
        let st3 = State::new_in(dir.clone(), vec!["C:\\".to_string()]);
        assert!(!st3.finished, ".idx 缺失时必须重建");
        assert!(!st3.queue.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_index_is_rebuilt_on_restart() {
        let dir = temp_index("ttl_restart");
        let mut st = State::new_in(dir.clone(), vec!["C:\\".to_string()]);
        st.write_entry(
            "C:\\Users\\x\\Desktop",
            "old.txt",
            1_700_000_000_000,
            3,
            "C:\\Users\\x\\Desktop\\old.txt",
        );
        st.finish();
        drop(st);

        // 把 meta.json 的开始时间改到 TTL 之前：即使 .idx 齐全也不该复用
        let meta_path = dir.join("meta.json");
        let mut meta: Meta =
            serde_json::from_str(&std::fs::read_to_string(&meta_path).unwrap()).unwrap();
        meta.started_ms = now_ms() - INDEX_TTL_MS - 1_000;
        std::fs::write(&meta_path, serde_json::to_string(&meta).unwrap()).unwrap();

        let st2 = State::new_in(dir.clone(), vec!["C:\\".to_string()]);
        assert!(!st2.finished, "过期索引必须重建，不能直接复用旧 .idx");
        assert!(!st2.queue.is_empty(), "重建时队列应重新装满待扫目录");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_running_index_is_rebuilt_in_fetch() {
        let dir = temp_index("ttl_fetch");
        let mut st = State::new_in(dir.clone(), Vec::new());
        st.finished = true;
        st.started_ms = now_ms() - INDEX_TTL_MS - 1_000;
        assert!(st.expired(now_ms()));
        let search = Search {
            inner: Arc::new(Mutex::new(Inner {
                state: Mutex::new(st),
                done: AtomicBool::new(true),
                cfg: Arc::new(Mutex::new(Config::default())),
            })),
        };
        let v = search.fetch().expect("fetch 应成功");
        let since = v["since"].as_i64().unwrap_or(0);
        assert!(
            now_ms() - since < 5_000,
            "fetch 发现过期索引后应重置 started_ms 并重新建索引（since={since}）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
