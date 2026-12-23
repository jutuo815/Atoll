// 跳到某个 Agent 的窗口（§3.2 命中区：长条 headline / 面板里的 Agent 行）
//
// 为什么不能只调 SetForegroundWindow：岛的窗口是 WS_EX_NOACTIVATE，自己不是前台，
// 系统会拒绝一个「非前台进程」把别的窗口提到前台（只会任务栏闪一下）。
// 通用做法是临时把输入队列挂到自己身上（AttachThreadInput），把前台身份骗过来，
// 提完再摘掉。这是 Win32 的老办法，不需要模拟按键。

// 标题按整词匹配：`Gemini - Google Chrome` 命中，`Gemini API 文档` 里的 gemini 也命中，
// 但 `GeminiFoo` 不会误报（浏览器标签常见「Gemini - Google Chrome」这种分隔）。
pub(crate) fn title_matches(title: &str, key: &str) -> bool {
    let needle = key.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    title
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case(&needle))
}

/// 项目名边界包含匹配：允许项目名内部带 `-`/`_`（如 `my-proj` 命中 `my-proj - VS Code`），
/// 但要求匹配位置首尾两侧是非字母数字边界，避免 `gem` 误中 `Gemini`。
pub(crate) fn title_has_term(title: &str, term: &str) -> bool {
    let needle = term.trim().to_lowercase();
    if needle.is_empty() {
        return false;
    }
    let hay = title.to_lowercase();
    let mut from = 0;
    while let Some(rel) = hay[from..].find(&needle) {
        let start = from + rel;
        let end = start + needle.len();
        let left_ok = hay[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !c.is_alphanumeric());
        let right_ok = hay[end..]
            .chars()
            .next()
            .map_or(true, |c| !c.is_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        from = end;
    }
    false
}

/// 纯后台辅助进程：不能作为「这个 Agent 正在运行」的依据。
///
/// Electron / Chromium 架构的桌面应用会常驻 crashpad、connector、launcher、helper、
/// updater、daemon 等子进程；OpenCode 桌面端退出后 `opencode-cli.exe serve --service`
/// 也会继续留在后台。它们都不是用户正在用的那个主程序。
pub fn is_helper_process(name: &str) -> bool {
    let s = name.trim().to_ascii_lowercase();
    let s = s.trim_end_matches(".exe");
    if s.is_empty() {
        return false;
    }
    const WORDS: [&str; 8] = [
        "crashpad",
        "crashpadhandler",
        "connector",
        "launcher",
        "helper",
        "updater",
        "daemon",
        "service",
    ];
    if WORDS.iter().any(|w| s.contains(w)) {
        return true;
    }
    // 同名主程序的 CLI / 服务变体：opencode-cli、foo-service、bar-daemon …
    // （key 本身恰好以这些后缀结尾时由 `stem_matches` 的 `stem == key` 放行）
    s.ends_with("-cli") || s.ends_with("_cli") || s.ends_with("-daemon") || s.ends_with("-service")
}

/// 进程名（stem，小写、不带 .exe）是否匹配某个 key。
/// 规则：整名相等；或 key 后紧跟分隔符（`-` `_` `.` 空格）的前缀；
/// 纯后台辅助进程（`is_helper_process`）一律不匹配。
pub fn stem_matches(stem: &str, key: &str) -> bool {
    let stem = stem.trim().to_ascii_lowercase();
    let stem = stem.trim_end_matches(".exe");
    let key = key.trim().to_ascii_lowercase();
    let key = key.trim_end_matches(".exe");
    if key.is_empty() || stem.is_empty() {
        return false;
    }
    if stem == key {
        return true;
    }
    if is_helper_process(stem) {
        return false;
    }
    stem.strip_prefix(key)
        .map(|rest| {
            rest.starts_with('-') || rest.starts_with('_') || rest.starts_with('.') || rest.starts_with(' ')
        })
        .unwrap_or(false)
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::AttachThreadInput;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
        SW_RESTORE,
    };

    /// 进程快照：(pid, 小写 exe 文件名)。一次 Toolhelp 快照，所有应用共用。
    /// 进程名用 `from_utf16_lossy` 解码：以前按 `as u8` 截断，中文/非 ASCII 进程名会乱码。
    pub fn proc_list() -> Vec<(u32, String)> {
        let mut out = Vec::new();
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
        while more {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
            out.push((entry.th32ProcessID, name));
            more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
        }
        unsafe {
            let _ = CloseHandle(snap);
        }
        out
    }

    /// 在一份进程快照里找匹配的 pid（整名相等，或 key + 分隔符前缀；排除辅助进程）
    pub fn matching_pids(procs: &[(u32, String)], key: &str) -> Vec<u32> {
        procs
            .iter()
            .filter(|(_, name)| super::stem_matches(name, key))
            .map(|(pid, _)| *pid)
            .collect()
    }

    struct Titles {
        /// 只关心这些 pid；空表示不筛
        wanted: Vec<u32>,
        best: HashMap<u32, (HWND, i32, String)>,
    }

    unsafe extern "system" fn enum_titles(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let s = &mut *(lparam.0 as *mut Titles);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len == 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !s.wanted.is_empty() && !s.wanted.contains(&pid) {
            return BOOL(1);
        }
        // 同进程可能有多个窗口（Electron 的副窗口），留标题最长的那个当主窗口
        let longer = s.best.get(&pid).map_or(true, |(_, len, _)| title_len > *len);
        if longer {
            let mut buf = vec![0u16; (title_len as usize + 1).min(1024)];
            let n = GetWindowTextW(hwnd, &mut buf);
            let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if !title.trim().is_empty() {
                s.best.insert(pid, (hwnd, title_len, title));
            }
        }
        BOOL(1)
    }

    /// 一次 EnumWindows 拿到 pid → 主窗口 (hwnd, 标题)
    pub fn windows_of(pids: &[u32]) -> HashMap<u32, (HWND, String)> {
        if pids.is_empty() {
            return HashMap::new();
        }
        let mut s = Titles {
            wanted: pids.to_vec(),
            best: HashMap::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(enum_titles), LPARAM(&mut s as *mut _ as isize));
        }
        s.best
            .into_iter()
            .map(|(pid, (hwnd, _, title))| (pid, (hwnd, title)))
            .collect()
    }

    /// 浏览器标题精确词匹配（Gemini 等只开网页、没有独立进程的 Agent）
    struct TitleHit {
        wanted: Vec<u32>,
        needle: String,
        hit: Option<(HWND, String)>,
    }

    unsafe extern "system" fn enum_title_hit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let s = &mut *(lparam.0 as *mut TitleHit);
        if s.hit.is_some() || !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len == 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !s.wanted.contains(&pid) {
            return BOOL(1);
        }
        let mut buf = vec![0u16; (title_len as usize + 1).min(1024)];
        let n = GetWindowTextW(hwnd, &mut buf);
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if !title.trim().is_empty() && super::title_matches(&title, &s.needle) {
            s.hit = Some((hwnd, title));
        }
        BOOL(1)
    }

    /// 在浏览器进程里找标题含指定整词的可见窗口
    pub fn find_browser_title(procs: &[(u32, String)], needle: &str) -> Option<(HWND, String)> {
        const BROWSERS: [&str; 9] = [
            "chrome",
            "msedge",
            "firefox",
            "brave",
            "opera",
            "vivaldi",
            "arc",
            "chromium",
            "360se",
        ];
        let wanted: Vec<u32> = procs
            .iter()
            .filter(|(_, name)| {
                let stem = name.trim_end_matches(".exe");
                BROWSERS.iter().any(|b| stem == *b || stem.starts_with(&format!("{b}.")))
            })
            .map(|(pid, _)| *pid)
            .collect();
        if wanted.is_empty() {
            return None;
        }
        let mut s = TitleHit {
            wanted,
            needle: needle.to_ascii_lowercase(),
            hit: None,
        };
        unsafe {
            let _ = EnumWindows(Some(enum_title_hit), LPARAM(&mut s as *mut _ as isize));
        }
        s.hit
    }

    /// 找主窗口：可见、有标题、属于这些 pid、标题最长；没有独立进程时退回浏览器标题
    pub fn find_window(key: &str) -> Result<(HWND, String), String> {
        let procs = proc_list();
        let pids = matching_pids(&procs, key);
        if !pids.is_empty() {
            let mut wins = windows_of(&pids);
            if let Some((hwnd, title)) = wins.drain().next().map(|(_, v)| v) {
                return Ok((hwnd, title));
            }
            drop(wins);
        }
        if let Some((hwnd, title)) = find_browser_title(&procs, key) {
            return Ok((hwnd, title));
        }
        if pids.is_empty() {
            return Err(format!("{key} 没在跑"));
        }
        Err(format!("{key} 没有可显示的窗口"))
    }

    /// 只探测「会跳到哪个窗口」，不提前台（避免打断用户正在干的事）
    pub fn peek(key: &str) -> Result<String, String> {
        find_window(key).map(|(_, title)| title)
    }

    fn bring_to_front(hwnd: HWND) {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }

            // 前台身份借一下：把自己挂到当前前台线程的输入队列上
            let fg = GetForegroundWindow();
            let mut fg_tid = 0u32;
            if !fg.0.is_null() {
                fg_tid = GetWindowThreadProcessId(fg, None);
            }
            let me = windows::Win32::System::Threading::GetCurrentThreadId();
            let attached =
                fg_tid != 0 && fg_tid != me && AttachThreadInput(fg_tid, me, true).as_bool();
            let _ = SetForegroundWindow(hwnd);
            let _ = BringWindowToTop(hwnd);
            if attached {
                let _ = AttachThreadInput(fg_tid, me, false);
            }
        }
    }

    pub fn focus(key: &str) -> Result<String, String> {
        let (hwnd, title) = find_window(key)?;
        bring_to_front(hwnd);
        Ok(format!("{key} 已提到前台（{title}）"))
    }

    /// 精准跳窗：优先匹配 pid 窗口，其次匹配标题包含项目名的可见窗口，最后回退按应用名找
    pub fn focus_precise(key: &str, pid: Option<u32>, project: Option<&str>) -> Result<String, String> {
        if let Some(p) = pid {
            let wins = windows_of(&[p]);
            if let Some((hwnd, title)) = wins.get(&p) {
                bring_to_front(*hwnd);
                return Ok(format!("{key} 已精准切到 PID {p}（{title}）"));
            }
        }
        if let Some(proj) = project.map(str::trim).filter(|s| !s.is_empty()) {
            let mut s = Titles {
                wanted: Vec::new(),
                best: HashMap::new(),
            };
            unsafe {
                let _ = EnumWindows(Some(enum_titles), LPARAM(&mut s as *mut _ as isize));
            }
            let mut matched: Option<(HWND, String)> = None;
            for (_, (hwnd, _, title)) in s.best {
                if super::title_has_term(&title, proj) {
                    matched = Some((hwnd, title));
                    break;
                }
            }
            if let Some((hwnd, title)) = matched {
                bring_to_front(hwnd);
                return Ok(format!("{key} 已按项目「{proj}」切到窗口（{title}）"));
            }
        }
        focus(key)
    }
}

/// 一次探测的结论（给 Agent 状态行用）
///
/// 只有事实：进程在不在、有没有可见窗口。「它是不是在干活」不再用 CPU 占用去猜——
/// Electron / Chromium 架构的应用空闲挂机也会吃掉 5%–15% 单核 CPU，根本不是工作信号。
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub running: bool,
    pub window: Option<String>,
}

/// 一轮快照同时探测多个应用：进程表/窗口表各只扫一遍，不做 CPU 采样。
pub fn probe_apps(keys: &[String]) -> std::collections::HashMap<String, Probe> {
    #[cfg(windows)]
    {
        probe_win::probe_apps(keys)
    }
    #[cfg(target_os = "macos")]
    {
        probe_mac::probe_apps(keys)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = keys;
        std::collections::HashMap::new()
    }
}

/// 把某个应用的主窗口提到前台。`app` 用进程名前缀（Antigravity / opencode / gemini / muse）
pub fn focus_app(app: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        win::focus(app)
    }
    #[cfg(target_os = "macos")]
    {
        probe_mac::focus(app)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Err(format!("{app}：当前平台不支持跳窗口"))
    }
}

/// 精准跳窗：优先匹配 pid，其次匹配窗口标题里的项目名，最后退回按应用名查找
pub fn focus_agent(app: &str, pid: Option<u32>, project: Option<&str>) -> Result<String, String> {
    #[cfg(windows)]
    {
        win::focus_precise(app, pid, project)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (pid, project);
        probe_mac::focus(app)
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = (pid, project);
        Err(format!("{app}：当前平台不支持跳窗口"))
    }
}

/// 只探测会跳到哪个窗口（不提前台），调试和单测用
pub fn peek_app(app: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        win::peek(app)
    }
    #[cfg(not(windows))]
    {
        Err(format!("{app}：当前平台不支持"))
    }
}

#[cfg(target_os = "macos")]
mod probe_mac {
    use std::collections::HashMap;
    use std::path::Path;
    use std::process::Command;

    use super::{stem_matches, Probe};

    pub fn probe_apps(keys: &[String]) -> HashMap<String, Probe> {
        let mut out: HashMap<String, Probe> = keys
            .iter()
            .map(|k| (k.clone(), Probe { running: false, window: None }))
            .collect();
        let Ok(res) = Command::new("ps").args(["-ax", "-o", "comm="]).output() else {
            return out;
        };
        if !res.status.success() {
            return out;
        }
        let text = String::from_utf8_lossy(&res.stdout);
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let stem = Path::new(trimmed)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(trimmed);
            for key in keys {
                if let Some(p) = out.get_mut(key) {
                    if !p.running && stem_matches(stem, key) {
                        p.running = true;
                        p.window = Some(stem.to_string());
                    }
                }
            }
        }
        out
    }

    pub fn focus(app: &str) -> Result<String, String> {
        let safe = app.trim();
        if safe.is_empty() {
            return Err("应用名为空".into());
        }
        let st = Command::new("open")
            .args(["-a", safe])
            .status()
            .map_err(|e| format!("{safe}：调用 open 失败（{e}）"))?;
        if st.success() {
            Ok(safe.to_string())
        } else {
            Err(format!("未找到 macOS 应用：{safe}"))
        }
    }
}

// ── 一轮进程 / 窗口快照（只采事实，不做 CPU 采样）────────────────────────
#[cfg(windows)]
mod probe_win {
    use std::collections::HashMap;

    use super::{win, Probe};

    /// 一轮快照：进程表扫一次、窗口表扫一次。
    pub fn probe_apps(keys: &[String]) -> HashMap<String, Probe> {
        let procs = win::proc_list();
        let mut by_key: Vec<(String, Vec<u32>)> = Vec::with_capacity(keys.len());
        let mut all_pids: Vec<u32> = Vec::new();
        for k in keys {
            let pids = win::matching_pids(&procs, k);
            for p in &pids {
                if !all_pids.contains(p) {
                    all_pids.push(*p);
                }
            }
            by_key.push((k.clone(), pids));
        }
        let wins = win::windows_of(&all_pids);

        let mut out = HashMap::new();
        for (key, pids) in by_key {
            // 窗口标题取该应用所有进程里最长的那条（已按 pid 选过主窗口）
            let mut window = pids
                .iter()
                .filter_map(|p| wins.get(p).map(|(_, t)| t.clone()))
                .max_by_key(|t| t.chars().count());
            // Gemini 可能只开在浏览器标签里：进程不存在时按浏览器标题找
            if key == "gemini" && window.is_none() {
                window = win::find_browser_title(&procs, "gemini").map(|(_, t)| t);
            }
            let running = !pids.is_empty() || window.is_some();
            out.insert(key, Probe { running, window });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_has_term_respects_boundaries() {
        assert!(!title_has_term("Gemini - Google Chrome", "gem"));
        assert!(!title_has_term("GeminiFoo - Chrome", "Gemini"));
        assert!(title_has_term("my-proj — Visual Studio Code", "my-proj"));
        assert!(title_has_term("Atoll - Cargo.toml", "atoll"));
        assert!(!title_has_term("任意标题", ""));
        assert!(!title_has_term("中文项目Atoll2标题", "Atoll"));
    }

    #[test]
    fn focus_unknown_app_is_an_error_not_a_panic() {
        let err = focus_app("definitely-not-running-xyz").unwrap_err();
        assert!(err.contains("没在跑"), "实际：{err}");
    }

    #[test]
    fn title_match_is_whole_word() {
        assert!(title_matches("Gemini - Google Chrome", "gemini"));
        assert!(title_matches("Gemini", "Gemini"));
        assert!(!title_matches("GeminiFoo - Chrome", "gemini"));
        assert!(!title_matches("", "gemini"));
    }

    #[test]
    fn helper_processes_never_count_as_the_agent() {
        // OpenCode 桌面端退出后常驻的 CLI 服务、Chromium 辅助进程、启动器 / 连接器
        assert!(is_helper_process("opencode-cli"));
        assert!(is_helper_process("chrome_crashpad_handler"));
        assert!(is_helper_process("CrashpadHandler"));
        assert!(is_helper_process("antigravity-connector"));
        assert!(is_helper_process("AntigravityLauncher"));
        assert!(is_helper_process("doubao-helper"));
        assert!(is_helper_process("muse-updater"));
        assert!(is_helper_process("opencode-daemon"));
        assert!(!is_helper_process("opencode-desktop"));
        assert!(!is_helper_process("claude"));
        assert!(!is_helper_process("doubao"));

        // 整名相等或 key + 分隔符前缀才算匹配；opencode-cli 不能借 "opencode" 别名上岛
        assert!(stem_matches("opencode-desktop.exe", "opencode-desktop"));
        assert!(stem_matches("opencode", "opencode"));
        assert!(!stem_matches("opencode-cli.exe", "opencode"));
        assert!(!stem_matches("opencode-cli.exe", "opencode-desktop"));
        assert!(stem_matches("claude-code.exe", "claude"));
        assert!(stem_matches("codex-cli.exe", "codex-cli"), "key 本身就是 -cli 时整名放行");
        assert!(!stem_matches("claudex", "claude"));
    }

    #[test]
    fn probe_unknown_app_says_not_running() {
        let mut m = probe_apps(&["definitely-not-running-xyz".to_string()]);
        let p = m.remove("definitely-not-running-xyz").unwrap();
        assert!(!p.running);
        assert!(p.window.is_none());
    }

    #[test]
    #[ignore]
    fn focus_smoke() {
        for app in ["antigravity", "opencode", "gemini", "muse"] {
            let running = probe_apps(&[app.to_string()])
                .get(app)
                .map(|p| p.running)
                .unwrap_or(false);
            println!("{app} running={running} → {:?}", focus_app(app));
        }
    }
}
