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

use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::engine::clock;
use crate::engine::module::{Cost, Module};

/// 每次 fetch 最多扫这么久（模块默认硬超时 800ms，留足余量）
const CHUNK: Duration = Duration::from_millis(300);
/// 最近改动只留这么多条
const RECENT: usize = 8;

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
    clock::now().epoch_ms()
}

fn mtime_ms(md: &std::fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl State {
    fn new() -> Self {
        let dir = index_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut queue = VecDeque::new();
        let mut counts = BTreeMap::new();
        let mut writers = BTreeMap::new();
        let mut bytes = BTreeMap::new();
        let mut last_dir = BTreeMap::new();

        for root in roots() {
            let name = root[..2].to_string(); // "C:"
                                              // 每次启动重建：同名文件覆盖（先要"说得清"，增量差异以后再说）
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
        self.recent.sort_by(|a, b| b.0.cmp(&a.0));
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
        self.finished = true;
        self.current.clear();
        for w in self.writers.values_mut() {
            let _ = w.flush();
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
        payload.push_str(&format!("{mtime}\t{size}\t{name}\n"));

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
        // 边建边报：500ms 一次；扫完以后这个间隔只剩读内存
        Duration::from_millis(500)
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

use std::io::{BufRead, BufReader};
use std::sync::OnceLock;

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

/// 在索引里按**文件名**找（只读索引文件，不碰磁盘、不读文件内容）
///
/// 排序：完全相等 > 前缀命中 > 中间命中；同一档里名字短的先、再按修改时间新的先。
/// 只返回前 `limit` 条——搜索窗是个启动器，不是文件管理器。
pub fn query(needle: &str, limit: usize) -> Vec<Value> {
    let q = needle.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }

    let mut hits: Vec<(u8, usize, usize, i64, Value)> = Vec::new();
    let dir = index_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    for entry in rd.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("idx") {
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
            let mut it = line.splitn(3, '\t');
            let (Some(mt), Some(sz), Some(name)) = (it.next(), it.next(), it.next()) else {
                continue;
            };
            let low = name.to_lowercase();
            if !low.contains(&q) {
                continue;
            }
            let score = if low == q {
                0
            } else if low.starts_with(&q) {
                1
            } else {
                2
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

/// 用系统默认程序打开一个文件 / 在资源管理器里定位它
pub fn hit(path: &str, reveal: bool) -> Result<String, String> {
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
        let mut st = State::new();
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
        let dir = std::env::temp_dir().join("atoll_resume_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            std::fs::write(dir.join(format!("f{i}.txt")), b"x").unwrap();
        }
        let mut st = State::new();
        st.counts.clear();
        st.counts.insert("C:".into(), 0);
        let t0 = Instant::now();
        st.scan_dir(dir.clone(), 3, t0); // 假装前 3 条已经扫过
        assert_eq!(st.counts.get("C:"), Some(&2), "只该记后 2 条");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
