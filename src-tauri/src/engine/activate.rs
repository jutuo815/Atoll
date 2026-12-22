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

/// CPU 判忙的滞回：连续 2 轮超阈值才进入 run；进入后至少再保持 1 个冷却周期才退回待命。
#[derive(Clone, Debug, Default)]
pub struct Hysteresis {
    hot_streak: u8,
    active: bool,
    cool_left: u8,
}

impl Hysteresis {
    pub fn observe(&mut self, pct: f32, threshold: f32) -> bool {
        if pct >= threshold {
            self.hot_streak = self.hot_streak.saturating_add(1).min(2);
            if self.hot_streak >= 2 {
                self.active = true;
                self.cool_left = 1;
            }
        } else {
            self.hot_streak = 0;
            if self.active {
                if self.cool_left > 0 {
                    self.cool_left -= 1;
                } else {
                    self.active = false;
                }
            }
        }
        self.active
    }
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

    /// 在一份进程快照里找匹配的 pid（进程名整等于 key 或以 key 开头）
    pub fn matching_pids(procs: &[(u32, String)], key: &str) -> Vec<u32> {
        let key = key.to_ascii_lowercase();
        procs
            .iter()
            .filter(|(_, name)| {
                let stem = name.trim_end_matches(".exe");
                stem == key || stem.starts_with(&key)
            })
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

    pub fn focus(key: &str) -> Result<String, String> {
        let (hwnd, title) = find_window(key)?;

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

        Ok(format!("{key} 已提到前台（{title}）"))
    }
}

/// 一次探测的结论（给 Agent 状态行用）
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub running: bool,
    pub window: Option<String>,
    pub busy_pct: f32,
}

/// 一轮快照同时探测多个应用：进程表/窗口表各只扫一遍，CPU 采样则读上一次的基线。
/// 不再在 fetch 里 sleep，也不为每个应用重扫进程表。
pub fn probe_apps(keys: &[String]) -> std::collections::HashMap<String, Probe> {
    #[cfg(windows)]
    {
        cpu::probe_apps(keys)
    }
    #[cfg(not(windows))]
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
    #[cfg(not(windows))]
    {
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

// ── 「它是不是真在干活」 ────────────────────────────────────────────────
// 岛上的豆要区分「开着但闲着」（薄荷、呼吸闪）和「正在干活」（绿色、绕环转）。
// 进程在不在不足以说明这件事，能读到的唯一硬事实是 **CPU 时间**：
// 把该应用所有进程的 kernel+user 时间累加，隔一段时间再采一次，差值除以间隔就是占用率。
// 超过阈值就当它在干活。这不是猜——是两次采样的算术结果，误差只会来自采样间隔。
#[cfg(windows)]
mod cpu {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;

    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    use super::{win, Hysteresis, Probe};

    struct Sample {
        ticks: u64,
        at: Instant,
        pct: f32,
        h: Hysteresis,
    }

    fn table() -> &'static Mutex<HashMap<String, Sample>> {
        static T: OnceLock<Mutex<HashMap<String, Sample>>> = OnceLock::new();
        T.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn to_u64(f: FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    /// 单个进程累计消耗的 CPU 时间（单位 100ns）；打不开就 0
    fn proc_ticks(pid: u32) -> u64 {
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return 0;
            };
            let (mut c, mut e, mut k, mut u) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            let sum = if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok() {
                to_u64(k) + to_u64(u)
            } else {
                0
            };
            let _ = CloseHandle(h);
            sum
        }
    }

    /// 占用率（%）。100ns 计数 / 1e7 = 秒；单核打满 = 100，多核会超过 100。
    pub fn pct(delta_ticks: u64, secs: f64) -> f32 {
        if secs <= 0.0 {
            return 0.0;
        }
        (delta_ticks as f64 / (secs * 1e7) * 100.0) as f32
    }

    /// 用「本次 ticks − 上次 ticks」除以实际间隔更新该应用的占用率。
    /// 规则：
    ///   · 首次没有基线 → 0，并记下基线；
    ///   · 距上次不足 0.5s → 复用上次结果（不刷新基线，免得把间隔切碎）；
    ///   · 距上次超过 60s → 间隔太长平均没意义，重新当基线返回 0；
    ///   · 其余按实际间隔算。
    fn update(key: &str, ticks: u64, now: Instant) -> f32 {
        let mut g = table().lock().unwrap_or_else(|e| e.into_inner());
        let Some(prev) = g.get(key).map(|s| (s.ticks, s.at, s.h.clone(), s.pct)) else {
            g.insert(
                key.to_string(),
                Sample {
                    ticks,
                    at: now,
                    pct: 0.0,
                    h: Hysteresis::default(),
                },
            );
            return 0.0;
        };
        let (pt, pat, mut h, ppct) = prev;
        let secs = now.duration_since(pat).as_secs_f64();
        if secs < 0.5 {
            return ppct;
        }
        let raw = if secs > 60.0 {
            0.0
        } else {
            pct(ticks.saturating_sub(pt), secs)
        };
        let active = h.observe(raw, super::BUSY_PCT);
        let eff = if active { raw.max(super::BUSY_PCT) } else { 0.0 };
        let sample = Sample {
            ticks,
            at: now,
            pct: eff,
            h,
        };
        let out = sample.pct;
        g.insert(key.to_string(), sample);
        out
    }

    /// 应用退出时清掉基线，避免重启后沿用上一轮的 run 滞回
    fn reset(key: &str) {
        table()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    /// 一轮快照：进程表扫一次、窗口表扫一次、每个匹配 pi d只 OpenProcess 一次。
    pub fn probe_apps(keys: &[String]) -> HashMap<String, Probe> {
        let procs = win::proc_list();
        // key → 匹配到的 pid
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
        let now = Instant::now();

        let mut out = HashMap::new();
        for (key, pids) in by_key {
            // 窗口标题取该应用所有进程里最长的那条（已按 pid 选过主窗口）
            let mut window = pids
                .iter()
                .filter_map(|p| wins.get(p).map(|(_, t)| t.clone()))
                .max_by_key(|t| t.chars().count());
            // Gemini 可能只开在浏览器标签里：进程不存在时按浏览器标题找
            let title_hit = if key == "gemini" && window.is_none() {
                win::find_browser_title(&procs, "gemini").map(|(_, t)| t)
            } else {
                None
            };
            if window.is_none() {
                window = title_hit;
            }
            let running = !pids.is_empty() || window.is_some();
            let ticks: u64 = pids.iter().map(|p| proc_ticks(*p)).sum();
            let p = if running {
                update(&key, ticks, now)
            } else {
                reset(&key);
                0.0
            };
            out.insert(
                key,
                Probe {
                    running,
                    window,
                    busy_pct: p,
                },
            );
        }
        out
    }

    #[cfg(test)]
    mod tests {
        use super::pct;

        #[test]
        fn pct_math() {
            // 1 秒内用掉 1 秒 CPU（1e7 个 100ns）就是 100%
            assert!((pct(10_000_000, 1.0) - 100.0).abs() < 0.01);
            // 隔 2.5s（Agent 卡的刷新周期）用掉 0.25s CPU → 10%
            assert!((pct(2_500_000, 2.5) - 10.0).abs() < 0.01);
            // 没有间隔就没有占用率，不能除零
            assert_eq!(pct(123, 0.0), 0.0);
        }
    }
}

/// 低于这个占用率就当它闲着（光挂着窗口、渲染静止界面也会有零点几个百分点）
pub const BUSY_PCT: f32 = 5.0;

#[cfg(test)]
mod tests {
    use super::*;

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
    fn cpu_hysteresis_needs_two_hot_rounds_and_holds_one_cooling_round() {
        let mut h = Hysteresis::default();
        assert!(!h.observe(20.0, 5.0), "首轮超阈值只记连续");
        assert!(h.observe(20.0, 5.0), "连续 2 轮才进入 run");
        assert!(h.observe(1.0, 5.0), "进入后至少保持 1 个冷却周期");
        assert!(!h.observe(1.0, 5.0), "冷却结束才退回待命");
        assert!(!h.observe(20.0, 5.0), "退出后还要重新连续 2 轮");
    }

    #[test]
    fn probe_unknown_app_says_not_running() {
        let mut m = probe_apps(&["definitely-not-running-xyz".to_string()]);
        let p = m.remove("definitely-not-running-xyz").unwrap();
        assert!(!p.running);
        assert!(p.window.is_none());
        assert_eq!(p.busy_pct, 0.0);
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