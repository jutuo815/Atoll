// 跳到某个 Agent 的窗口（§3.2 命中区：长条 headline / 面板里的 Agent 行）
//
// 为什么不能只调 SetForegroundWindow：岛的窗口是 WS_EX_NOACTIVATE，自己不是前台，
// 系统会拒绝一个「非前台进程」把别的窗口提到前台（只会任务栏闪一下）。
// 通用做法是临时把输入队列挂到自己身上（AttachThreadInput），把前台身份骗过来，
// 提完再摘掉。这是 Win32 的老办法，不需要模拟按键。

use std::ffi::c_void;

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::AttachThreadInput;
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, EnumWindows, GetForegroundWindow, GetWindowTextLengthW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
        SW_RESTORE,
    };

    /// 进程名（小写前缀）→ 进程 id 列表
    pub fn pids_of(key: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let key = key.to_ascii_lowercase();
        let snap = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
            Ok(h) => h,
            Err(_) => return out,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
        while more {
            let name: String = entry
                .szExeFile
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| *c as u8 as char)
                .collect::<String>()
                .to_ascii_lowercase();
            let stem = name.trim_end_matches(".exe");
            if stem == key || stem.starts_with(&key) {
                out.push(entry.th32ProcessID);
            }
            more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
        }
        unsafe {
            let _ = CloseHandle(snap);
        }
        out
    }

    struct Search {
        pids: Vec<u32>,
        best: Option<(HWND, i32)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let s = &mut *(lparam.0 as *mut Search);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        // 没有标题的多半是隐藏的辅助窗口，跳过
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len == 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !s.pids.contains(&pid) {
            return BOOL(1);
        }
        // 同进程可能有多个窗口（Electron 的副窗口），留标题最长的那个当主窗口
        if s.best.map_or(true, |(_, len)| title_len > len) {
            s.best = Some((hwnd, title_len));
        }
        BOOL(1)
    }

    /// 找主窗口：可见、有标题、属于这些 pid、标题最长
    pub fn find_window(key: &str) -> Result<(HWND, String), String> {
        let pids = pids_of(key);
        if pids.is_empty() {
            return Err(format!("{key} 没在跑"));
        }
        let mut s = Search { pids, best: None };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut s as *mut _ as isize));
        }
        let (hwnd, _) = s.best.ok_or_else(|| format!("{key} 没有可显示的窗口"))?;

        // 标题取出来给日志/探测用
        let mut buf = [0u16; 512];
        let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowTextW(hwnd, &mut buf) };
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        Ok((hwnd, title))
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

/// 这个应用现在有没有在跑（同一套进程扫描，别处复用）
pub fn is_running(app: &str) -> bool {
    #[cfg(windows)]
    {
        !win::pids_of(app).is_empty()
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        false
    }
}

/// 进程名（小写前缀）→ 所有匹配的 pid（图标/窗口都用同一套定位）
pub fn pids(app: &str) -> Vec<u32> {
    #[cfg(windows)]
    {
        win::pids_of(app)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Vec::new()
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
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    struct Sample {
        ticks: u64,
        at: Instant,
        pct: f32,
    }

    fn table() -> &'static Mutex<HashMap<String, Sample>> {
        static T: OnceLock<Mutex<HashMap<String, Sample>>> = OnceLock::new();
        T.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn to_u64(f: FILETIME) -> u64 {
        ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
    }

    /// 某应用所有进程累计消耗的 CPU 时间（单位 100ns）
    fn raw_ticks(key: &str) -> u64 {
        let mut sum = 0u64;
        for pid in super::win::pids_of(key) {
            unsafe {
                let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    continue;
                };
                let (mut c, mut e, mut k, mut u) = (
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                );
                if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).is_ok() {
                    sum += to_u64(k) + to_u64(u);
                }
                let _ = CloseHandle(h);
            }
        }
        sum
    }

    /// 占用率（%）。100ns 计数 / 1e7 = 秒；单核打满 = 100，多核会超过 100。
    pub fn pct(delta_ticks: u64, secs: f64) -> f32 {
        if secs <= 0.0 {
            return 0.0;
        }
        (delta_ticks as f64 / (secs * 1e7) * 100.0) as f32
    }

    pub fn busy_pct(key: &str) -> f32 {
        let ticks = raw_ticks(key);
        let now = Instant::now();
        let mut g = table().lock().unwrap_or_else(|e| e.into_inner());
        let prev = g.get(key).map(|s| (s.ticks, s.at, s.pct));
        let Some((pt, pat, ppct)) = prev else {
            g.insert(
                key.to_string(),
                Sample {
                    ticks,
                    at: now,
                    pct: 0.0,
                },
            );
            return 0.0;
        };
        let secs = now.duration_since(pat).as_secs_f64();
        // 采得太密（同一轮里多次问）或隔得太久（平均没意义）都不算数：
        // 前者直接复用上次结果，后者现采一个 300ms 的窗口。
        if secs < 0.5 {
            return ppct;
        }
        let pct = if secs > 5.0 {
            std::thread::sleep(Duration::from_millis(300));
            let t2 = raw_ticks(key);
            let s2 = now.elapsed().as_secs_f64();
            pct(delta(t2, ticks), s2)
        } else {
            pct(delta(ticks, pt), secs)
        };
        g.insert(
            key.to_string(),
            Sample {
                ticks,
                at: Instant::now(),
                pct,
            },
        );
        pct
    }

    fn delta(a: u64, b: u64) -> u64 {
        a.saturating_sub(b)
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

/// 这个应用最近在不在真干活：返回 CPU 占用率（%），读不到就 0
pub fn busy_pct(app: &str) -> f32 {
    #[cfg(windows)]
    {
        cpu::busy_pct(app)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        0.0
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
    #[ignore]
    fn focus_smoke() {
        for app in ["antigravity", "opencode", "gemini", "muse"] {
            println!("{app} running={} → {:?}", is_running(app), focus_app(app));
        }
    }
}
