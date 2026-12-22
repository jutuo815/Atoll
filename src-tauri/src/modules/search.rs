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
//     （早期版本是把整个目录重新排队，结果同一个目录被扫很多遍，文件数虚高、索引翻倍。）
//   · 索引格式：目录写一行 `#完整路径`，底下是它的文件 `mtime<TAB>size<TAB>名字`。
//     路径只写一遍，几百万文件也不会把索引写成几百 MB。
//   · 启动复用（P1-1）：上次建完会写 `meta.json`；下次启动若 meta 完整且各盘 .idx 都在，
//     直接以**已完成**状态启动并续写（append），不再全盘重扫 40 秒。
//   · 建完后轮询间隔自动从 500ms 降到 60s。
//   · 搜索查询进单线程队列串行执行 + 合并（只算最新的那条），杜绝并发读同一批索引文件。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::engine::clock;
use crate::engine::module::{Cost, Module};

/// 每次 fetch 最多扫这么久（模块默认硬超时 800ms，留足余量）
const CHUNK: Duration = Duration::from_millis(300);
/// 最近改动只留这么多条
const RECENT: usize = 8;
const META_VERSION: u32 = 2;
/// 应用索引多久重建一次（秒）
const APPS_TTL_SECS: u64 = 600;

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

struct Search {
    state: Mutex<State>,
    /// 建完后让调度器降频
    done: AtomicBool,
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
                if skip_dir(&name, &full_s) {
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

impl Module for Search {
    fn id(&self) -> &'static str {
        "search"
    }
    fn title(&self) -> &'static str {
        "本地搜索"
    }
    fn interval(&self) -> Duration {
        // 边建边报：500ms 一次；扫完以后降到 60s（只是读内存，不需要高频）
        if self.done.load(Ordering::Relaxed) {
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
        let mut st = self
            .state
            .lock()
            .map_err(|_| "索引状态锁坏了".to_string())?;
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

pub fn module() -> Box<dyn Module> {
    Box::new(Search {
        state: Mutex::new(State::new()),
        done: AtomicBool::new(false),
    })
}

// ── 可激活搜索小窗要用的东西 ────────────────────────────────────────────────
//
// 岛本体是 NOACTIVATE（正确：点它不抢焦点），代价是收不到键盘。
// 所以「能打字搜」这件事只能另开一个**可激活**的窗口（ui/search.html）：
// 它只做一件事——把索引里按文件名找到的东西列出来，回车打开。

/// 上一次让搜索窗打开时带的词（窗口刚建好时用它做初始值；
/// 已经开着就让前端接 `atoll://search-fill` 事件改字）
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
        .shadow(true)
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

/// 搜索结果里不该出现的路径特征——和「最近改动」同一套思路，另外加上浏览器缓存
///
/// 实测不滤的话，搜 `README` 前 80 条全是 WebView2 缓存里那种同名小文件，
/// 真正要打开的文档一条都挤不进来。搜不到比搜到一堆垃圾好。
const HIT_NOISE: &[&str] = &[
    "\\ebwebview\\",
    "\\webcache",
    "\\gpucache\\",
    "\\code cache\\",
    "\\service worker\\",
    "\\cache\\",
    "\\node_modules\\",
    "\\.git\\",
    "\\windows\\winsxs",
    "\\appdata\\local\\temp\\",
    "\\appdata\\local\\packages\\",
    "\\appdata\\local\\microsoft\\windows\\inetcache",
    // 系统盘里没人会拿这个名字去找东西，但量极大，会成片盖掉真结果
    "\\program files",
    "\\windows\\",
    "\\programdata\\",
    "\\$recycle.bin\\",
    "\\.cargo\\",
    "\\.rustup\\",
    "\\appdata\\local\\microsoft\\",
    // AppData 底下同名文件极多（各家客户端的缓存目录里都放一个 README），且几乎没人去那儿找文件
    "\\appdata\\",
];

fn noisy(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    HIT_NOISE.iter().any(|n| low.contains(n))
}

/// 写应用索引（开始菜单 / 桌面的快捷方式 + exe）：`名字<TAB>路径<TAB>首字母`
#[cfg(windows)]
fn scan_app_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(roaming) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(roaming).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(pd) = std::env::var("PROGRAMDATA") {
        dirs.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(home).join("Desktop"));
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    dirs
}

#[cfg(not(windows))]
fn scan_app_dirs() -> Vec<PathBuf> {
    Vec::new()
}

fn walk_apps(dir: &Path, depth: usize, out: &mut Vec<(String, String)>) {
    if depth > 5 || out.len() > 600 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            walk_apps(&p, depth + 1, out);
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "lnk" | "exe" | "bat" | "cmd" | "url") {
            continue;
        }
        let name = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let low = name.to_ascii_lowercase();
        // 开始菜单里大量卸载 / 帮助 / 说明文档快捷方式，不是「应用」
        const JUNK: &[&str] = &[
            "uninstall",
            "卸载",
            "readme",
            "read me",
            "license",
            "release notes",
            "更新日志",
            "帮助",
            "help",
            "website",
            "官方网站",
        ];
        if name.trim().is_empty() || JUNK.iter().any(|j| low.contains(j)) {
            continue;
        }
        out.push((name, p.display().to_string()));
    }
}

/// 确保 `apps.idx` 存在且不旧于 APPS_TTL_SECS 秒；过期就重扫一遍开始菜单 / 桌面
fn ensure_apps_index(dir: &Path) {
    let path = dir.join("apps.idx");
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_secs() < APPS_TTL_SECS)
        .unwrap_or(false);
    if fresh {
        return;
    }
    let mut found: Vec<(String, String)> = Vec::new();
    for d in scan_app_dirs() {
        walk_apps(&d, 0, &mut found);
    }
    // 同名去重（用户开始菜单 + 公共开始菜单里常有同一份）
    let mut seen = std::collections::HashSet::new();
    let mut lines = String::new();
    for (name, path) in found {
        let key = name.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let py = crate::engine::pinyin::initials(&name);
        lines.push_str(&format!("{name}\t{path}\t{py}\n"));
        if seen.len() >= 400 {
            break;
        }
    }
    let _ = std::fs::write(&path, lines);
}

fn query_apps(dir: &Path, q: &str, limit: usize) -> Vec<Value> {
    ensure_apps_index(dir);
    let Ok(text) = std::fs::read_to_string(dir.join("apps.idx")) else {
        return Vec::new();
    };
    let q_py = q.chars().all(|c| c.is_ascii_lowercase()) && q.chars().any(|c| c.is_ascii_alphabetic());
    let mut hits: Vec<(u8, usize, Value)> = Vec::new();
    for line in text.lines() {
        let mut it = line.splitn(3, '\t');
        let (Some(name), Some(path), Some(py)) = (it.next(), it.next(), it.next()) else {
            continue;
        };
        let low = name.to_lowercase();
        let score = if low == q {
            Some(0)
        } else if low.starts_with(q) {
            Some(1)
        } else if low.contains(q) {
            Some(2)
        } else if q_py && py == q {
            Some(3)
        } else if q_py && py.starts_with(q) {
            Some(4)
        } else if q_py && py.contains(q) {
            Some(5)
        } else {
            None
        };
        if let Some(score) = score {
            hits.push((
                score,
                name.chars().count(),
                json!({
                    "name": name,
                    "path": path,
                    "dir": "应用",
                    "size": 0,
                    "mtime": 0,
                    "kind": "app",
                }),
            ));
        }
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    hits.truncate(limit);
    hits.into_iter().map(|(_, _, v)| v).collect()
}

/// 在索引里按**文件名**找（只读索引文件，不碰磁盘、不读文件内容）
///
/// 排序：完全相等 > 前缀命中 > 中间命中；同一档里名字短的先、再按修改时间新的先。
/// 只返回前 `limit` 条——搜索窗是个启动器，不是文件管理器。
pub fn query_in(dir: &Path, needle: &str, limit: usize) -> Vec<Value> {
    let q = needle.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    // 纯英文字母的查询才走拼音首字母匹配（hyjy → 会议纪要）
    let q_py = q.chars().all(|c| c.is_ascii_lowercase()) && q.chars().any(|c| c.is_ascii_alphabetic());

    let mut hits: Vec<(u8, usize, usize, i64, Value)> = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("idx") {
            continue;
        }
        // 应用索引单独查（里面是绝对路径 + 首字母，不是 #目录 / 名字 格式）
        if path.file_name().and_then(|s| s.to_str()) == Some("apps.idx") {
            continue;
        }
        let Ok(f) = File::open(&path) else { continue };
        let mut cur = String::new();
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            if let Some(d) = line.strip_prefix('#') {
                cur.clear();
                cur.push_str(d);
                continue;
            }
            let mut it = line.splitn(4, '\t');
            let (Some(mt), Some(sz), Some(name)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let py_col = it.next();
            let low = name.to_lowercase();
            let mut score: Option<u8> = if low == q {
                Some(0)
            } else if low.starts_with(&q) {
                Some(1)
            } else if low.contains(&q) {
                Some(2)
            } else {
                None
            };
            if score.is_none() && q_py {
                let py_owned;
                let py = match py_col {
                    Some(p) => p,
                    None => {
                        // 老格式没第 4 列：现场算一次（够查就行）
                        py_owned = crate::engine::pinyin::initials(name);
                        &py_owned
                    }
                };
                if py == q {
                    score = Some(3);
                } else if py.starts_with(&q) {
                    score = Some(4);
                } else if py.contains(&q) {
                    score = Some(5);
                }
            }
            let Some(score) = score else {
                continue;
            };
            let full = if cur.is_empty() {
                name.to_string()
            } else {
                format!("{cur}\\{name}")
            };
            if noisy(&full) {
                continue;
            }
            hits.push((
                score,
                // 浅的先：`C:\WorkXingYao\README.md` 比 tk8.6/images/README 更可能是你要的
                full.matches('\\').count(),
                name.chars().count(),
                mt.parse::<i64>().unwrap_or(0),
                json!({
                    "name": name,
                    "path": full,
                    "dir": cur,
                    "size": sz.parse::<u64>().unwrap_or(0),
                    "mtime": mt.parse::<i64>().unwrap_or(0),
                    "kind": "file",
                }),
            ));
        }
    }

    hits.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(b.3.cmp(&a.3))
    });
    hits.truncate(limit);
    hits.into_iter().map(|(_, _, _, _, v)| v).collect()
}

/// 结果行的「复制」：普通文件复制路径；中转站条目复制内容回剪贴板；截图复制文件名
pub fn copy_result(path: &str) -> Result<String, String> {
    if let Some(rest) = path.strip_prefix("atoll-clip://") {
        let id = rest.parse::<i64>().map_err(|_| "条目编号不对".to_string())?;
        return crate::modules::clipboard::copy_item(id);
    }
    if let Some(name) = path.strip_prefix("atoll-shot://") {
        crate::modules::clipboard::set_text(name)?;
        return Ok("截图文件名已复制".into());
    }
    crate::modules::clipboard::set_text(path)?;
    Ok("路径已复制".into())
}

/// 直接查（给定索引目录；测试用）
#[allow(dead_code)]
pub fn query(needle: &str, limit: usize) -> Vec<Value> {
    query_in(&index_dir(), needle, limit)
}

struct QJob {
    q: String,
    limit: usize,
    reply: Sender<Result<Vec<Value>, String>>,
}

fn query_tx() -> &'static Mutex<Sender<QJob>> {
    static TX: OnceLock<Mutex<Sender<QJob>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<QJob>();
        let _ = std::thread::Builder::new()
            .name("atoll-search-query".into())
            .spawn(move || {
                while let Ok(mut job) = rx.recv() {
                    // 合并：排队中的旧查询直接回"被取代"，只算最新一条
                    while let Ok(next) = rx.try_recv() {
                        let _ = job.reply.send(Err("superseded".into()));
                        job = next;
                    }
                    let res = query_all(&index_dir(), &job.q, job.limit);
                    let _ = job.reply.send(Ok(res));
                }
            });
        Mutex::new(tx)
    })
}

/// 搜索查询的公开入口：进单线程队列串行执行，调用方（IPC 命令）在自己的线程里等结果。
/// 同一时刻只有一个查询在读索引文件，不会并发打同一批 .idx。
pub fn query_async(q: &str, limit: usize) -> Result<Vec<Value>, String> {
    let (tx, rx) = mpsc::channel();
    query_tx()
        .lock()
        .map_err(|_| "搜索队列锁坏了".to_string())?
        .send(QJob {
            q: q.to_string(),
            limit,
            reply: tx,
        })
        .map_err(|_| "搜索线程没起来".to_string())?;
    rx.recv().map_err(|_| "搜索线程没回话".to_string())?
}

/// 汇总搜索（方案 §3.5）：应用 + 文件（名称 / 拼音首字母）+ 剪贴板中转站 + 截图 OCR 文字
pub fn query_all(dir: &Path, needle: &str, limit: usize) -> Vec<Value> {
    let q = needle.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Value> = Vec::new();
    // 应用排最前：搜「chrome」「wx」时快捷方式最可能是要打开的东西
    let apps = query_apps(dir, &q, 6.min(limit));
    out.extend(apps);

    let files = query_in(dir, needle, limit);
    out.extend(files);

    // 剪贴板中转站历史（文字 / 文件名 / 图片 OCR 文字）
    if let Ok(store) = crate::modules::stash::StashStore::open() {
        let kind_label = |k: &str| match k {
            "text" => "文本",
            "image" => "图片",
            "files" => "文件",
            _ => "内容",
        };
        for it in store.find(&q, 8) {
            let id = it["id"].as_i64().unwrap_or(0);
            if id == 0 {
                continue;
            }
            let kind = it["kind"].as_str().unwrap_or("");
            let source = it["source"].as_str().unwrap_or("");
            let dir_s = if source.is_empty() {
                format!("剪贴板中转站 · {}", kind_label(kind))
            } else {
                format!("剪贴板中转站 · {} · 来自 {}", kind_label(kind), source)
            };
            out.push(json!({
                "name": it["preview"],
                "path": format!("atoll-clip://{id}"),
                "dir": dir_s,
                "size": 0,
                "mtime": it["at"],
                "kind": "clip",
                "clip_id": id,
            }));
        }
        // 截图里 OCR 认出来的文字
        for sh in store.shot_ocr_find(&q, 6) {
            let name = sh["name"].as_str().unwrap_or("");
            out.push(json!({
                "name": format!("截图文字：{}", sh["text"].as_str().unwrap_or("")),
                "path": format!("atoll-shot://{name}"),
                "dir": "截图 · OCR 识别出的文字",
                "size": 0,
                "mtime": sh["at"],
                "kind": "shot",
            }));
        }
    }
    out.truncate(limit);
    out
}

/// 用系统默认程序打开一个文件 / 在资源管理器里定位它
pub fn hit(path: &str, reveal: bool) -> Result<String, String> {
    // 搜索结果里的中转站条目 / 截图条目：不是文件系统路径
    if let Some(rest) = path.strip_prefix("atoll-clip://") {
        let id = rest.parse::<i64>().map_err(|_| "条目编号不对".to_string())?;
        return crate::modules::clipboard::copy_item(id);
    }
    if let Some(name) = path.strip_prefix("atoll-shot://") {
        return crate::modules::clip::open_shot(name);
    }
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let p = std::path::Path::new(path);
        if !p.exists() {
            return Err("这个文件已经不在了（索引是旧的，等一轮重建）".into());
        }
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

        let (file, params, verb) = if reveal {
            (
                "explorer.exe".to_string(),
                format!("/select,\"{}\"", p.display()),
                "open".to_string(),
            )
        } else {
            (p.display().to_string(), String::new(), "open".to_string())
        };

        let wf = wide(&file);
        let wp = wide(&params);
        let wv = wide(&verb);
        let h = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(wv.as_ptr()),
                PCWSTR(wf.as_ptr()),
                if params.is_empty() {
                    PCWSTR::null()
                } else {
                    PCWSTR(wp.as_ptr())
                },
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW 返回值 > 32 才算成功（历史约定）
        if h.0 as isize <= 32 {
            return Err(format!("系统没打开它（ShellExecute 返回 {}）", h.0 as isize));
        }
        Ok(if reveal {
            format!("已在资源管理器里定位：{}", p.display())
        } else {
            format!("已打开：{}", p.display())
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (path, reveal);
        Err("这个平台还没接打开文件".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}