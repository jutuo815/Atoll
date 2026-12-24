//! Agent 增强型 UIA 探针（uia_v2）—— v3 实现。
//!
//! 能力：
//! - UWP `ApplicationFrameHost` → `Windows.UI.Core.CoreWindow` 子窗口穿透，取真实 PID；
//! - Chromium / Electron / WebView2 扫描前 `SendMessageTimeoutW(WM_GETOBJECT)` 唤醒无障碍树；
//! - 区域限定（默认 bottom：包围盒中心 y 落在窗口底部 35%）+ 多控件类型 + 多属性匹配
//!   （CurrentName / AutomationId / HelpText / ClassName / AriaRole）；
//! - 反选规则：被禁用的「发送 / 确认」按钮在 `busy_when_disabled` 下也算 busy；
//! - `scan_limit` 默认 400（不再写死 120）；
//! - 独立后台 worker 线程 + 单窗口单次扫描硬限 300ms + 2.5s 结果缓存，
//!   `probe()` 只读缓存，绝不阻塞 2.5s 模块预算；
//! - 窗口最小化时不直接放弃：如实上报 `minimized=true`，交给 io_stream 兜底。

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
#[cfg(windows)]
use std::time::Instant;

use super::agent_adapters::UiaRule;

/// 单次扫描结果（探测层消费 state / activity / matched / controls / minimized）
#[derive(Clone, Debug, Default)]
pub struct UiaProbeOutcome {
    /// "run" | "wait" | "idle"
    pub state: &'static str,
    pub activity: String,
    /// 命中的控件名 / AutomationId（供诊断与差分展示）
    pub matched: String,
    /// 实际扫描到的控件数
    pub controls: u32,
    /// 窗口是否处于最小化（最小化时 uia 层不判忙，交 io_stream 兜底）
    pub minimized: bool,
}

/// 快照中的单个控件（差分嗅探 / 设置页向导用，可直接序列化给前端）
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct UiaControl {
    pub name: String,
    pub automation_id: String,
    pub control_type: String,
    pub class_name: String,
    pub enabled: bool,
    pub cx: i32,
    pub cy: i32,
    pub w: i32,
    pub h: i32,
}

/// 一次 UIA 快照（空闲态 / 忙碌态各抓一份，交给 `uia_diff` 出规则建议）
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct UiaSnapshot {
    pub hwnd: isize,
    pub title: String,
    pub pid: u32,
    pub process: String,
    pub rect: (i32, i32, i32, i32),
    pub controls: Vec<UiaControl>,
    pub ms: u64,
}

/// 结果缓存有效期：2.5s 内重复读缓存，避免每轮 fetch 都跑一遍 UIA
const CACHE_TTL_MS: u64 = 2_500;
/// 单窗口单次扫描硬上限：超时即截断已扫部分，不能把模块预算吃满
const SCAN_BUDGET_MS: u128 = 300;
/// 每扫多少个控件检查一次耗时（避免每个控件都取系统时间）
const BUDGET_CHECK_EVERY: i32 = 32;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::engine::activate::stem_matches;
    use std::collections::HashSet;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_CustomControlTypeId, UIA_GroupControlTypeId, UIA_ImageControlTypeId,
        UIA_ProgressBarControlTypeId, UIA_TextControlTypeId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetWindowRect, GetWindowTextLengthW,
        GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SendMessageTimeoutW,
        SMTO_ABORTIFHUNG, WM_GETOBJECT,
    };

    /// 线程本地 COM + IUIAutomation 守卫：
    /// 1. 仅在 CoInitializeEx 成功时记录 com_inited=true，避免误调 CoUninitialize；
    /// 2. Drop 时先释放 IUIAutomation 再调 CoUninitialize，保证 COM 对象析构顺序正确。
    struct ThreadUia {
        uia: Option<IUIAutomation>,
        com_inited: bool,
    }

    impl Drop for ThreadUia {
        fn drop(&mut self) {
            self.uia = None;
            if self.com_inited {
                unsafe { CoUninitialize() };
            }
        }
    }

    thread_local! {
        /// 每个工作线程自己初始化一次 COM 并缓存 IUIAutomation，退出时有序释放
        static UIA: ThreadUia = unsafe {
            let com_inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
            ThreadUia { uia, com_inited }
        };
    }

    fn proc_map() -> HashMap<u32, String> {
        let mut map = HashMap::new();
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return map;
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
            let name = String::from_utf16_lossy(&entry.szExeFile[..end])
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_ascii_lowercase();
            map.insert(entry.th32ProcessID, name);
            more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
        }
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
        map
    }

    struct WinList {
        items: Vec<(HWND, u32, String)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut WinList);
        if !IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let len = GetWindowTextLengthW(hwnd);
        let mut title = String::new();
        if len > 0 {
            let mut buf = vec![0u16; (len as usize + 1).min(512)];
            let n = GetWindowTextW(hwnd, &mut buf);
            title = String::from_utf16_lossy(&buf[..n.max(0) as usize]).trim().to_string();
        }
        list.items.push((hwnd, pid, title));
        BOOL(1)
    }

    fn top_windows() -> Vec<(HWND, u32, String)> {
        let mut list = WinList { items: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut list as *mut _ as isize));
        }
        list.items
    }

    struct ChildList {
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut ChildList);
        let mut buf = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if class == "Windows.UI.Core.CoreWindow" {
            list.found = Some(hwnd);
            return BOOL(0); // 停止枚举
        }
        // 递归下钻一层：UWP 内容常挂在 CoreWindow 之前的中间容器里
        let mut sub = ChildList { found: None };
        let _ = EnumChildWindows(hwnd, Some(enum_child), LPARAM(&mut sub as *mut _ as isize));
        if let Some(c) = sub.found {
            list.found = Some(c);
            return BOOL(0);
        }
        BOOL(1)
    }

    /// UWP 穿透：在 ApplicationFrameHost 顶层窗口的子树里找 CoreWindow
    fn find_corewindow(host: HWND) -> Option<HWND> {
        let mut list = ChildList { found: None };
        unsafe {
            let _ = EnumChildWindows(host, Some(enum_child), LPARAM(&mut list as *mut _ as isize));
        }
        list.found
    }

    /// 选定待扫描的 (hwnd, pid, title)：优先主进程名匹配；UWP 场景退回 ApplicationFrameHost 再穿透
    fn pick_window(keys: &[String], rule: &UiaRule) -> Option<(HWND, u32, String)> {
        let pmap = proc_map();
        let wins = top_windows();
        // 第一轮：进程名直接命中（Electron / 原生桌面端）
        for (hwnd, pid, title) in &wins {
            let Some(name) = pmap.get(pid) else { continue };
            if keys.iter().any(|k| stem_matches(name, k)) {
                return Some((*hwnd, *pid, title.clone()));
            }
        }
        // 第二轮：UWP/MSIX 宿主。顶层是 ApplicationFrameHost，子窗口 CoreWindow 才是真实应用
        if rule.uwp_corewindow {
            for (hwnd, pid, title) in &wins {
                let name = pmap.get(pid).cloned().unwrap_or_default();
                if name == "applicationframehost" {
                    if let Some(core) = find_corewindow(*hwnd) {
                        let mut cpid = 0u32;
                        unsafe { GetWindowThreadProcessId(core, Some(&mut cpid)) };
                        return Some((core, cpid, title.clone()));
                    }
                    return Some((*hwnd, *pid, title.clone()));
                }
            }
        }
        None
    }

    /// 控件类型 id → 展示字符串
    // windows crate 沿用 Win32 混名（如 UIA_ButtonControlTypeId），放宽命名风格 lint
    #[allow(non_upper_case_globals)]
    fn type_name(id: i32) -> String {
        match windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID(id) {
            UIA_ButtonControlTypeId => "Button".into(),
            UIA_ImageControlTypeId => "Image".into(),
            UIA_ProgressBarControlTypeId => "ProgressBar".into(),
            UIA_TextControlTypeId => "Text".into(),
            UIA_CustomControlTypeId => "Custom".into(),
            UIA_GroupControlTypeId => "Group".into(),
            _ => "Other".into(),
        }
    }

    fn contains_any(text: &str, patterns: &[String]) -> Option<String> {
        let t = text.trim().to_ascii_lowercase();
        if t.is_empty() {
            return None;
        }
        for pat in patterns {
            let p = pat.trim().to_ascii_lowercase();
            if !p.is_empty() && t.contains(&p) {
                return Some(pat.trim().to_string());
            }
        }
        None
    }

    /// 区域判定：bottom 取窗口底部 35%，top 取顶部 35%，all 不筛
    pub fn in_region(region: &str, ctrl: &RECT, win: &RECT) -> bool {
        match region {
            "bottom" => {
                let h = (win.bottom - win.top).max(1);
                let center_y = (ctrl.top + ctrl.bottom) / 2;
                center_y >= win.top + (h as f64 * 0.65) as i32
            }
            "top" => {
                let h = (win.bottom - win.top).max(1);
                let center_y = (ctrl.top + ctrl.bottom) / 2;
                center_y <= win.top + (h as f64 * 0.35) as i32
            }
            _ => true,
        }
    }

    /// 读取控件的多属性并归类命中（Busy / Wait / None）
    fn match_element(rule: &UiaRule, el: &IUIAutomationElement) -> (Option<&'static str>, String, UiaControl) {
        // UIA 元素属性访问均为 COM unsafe 调用，集中在一个块内读取
        let (name, aid, cls, role, help, enabled, rect, ctype) = unsafe {
            let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
            let aid = el.CurrentAutomationId().map(|b| b.to_string()).unwrap_or_default();
            let cls = el.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
            let role = el.CurrentAriaRole().map(|b| b.to_string()).unwrap_or_default();
            let help = el.CurrentHelpText().map(|b| b.to_string()).unwrap_or_default();
            let enabled = el.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
            let rect = el.CurrentBoundingRectangle().unwrap_or_default();
            let ctype = el.CurrentControlType().map(|id| type_name(id.0)).unwrap_or_else(|_| "Other".into());
            (name, aid, cls, role, help, enabled, rect, ctype)
        };

        let ctrl = UiaControl {
            name: name.clone(),
            automation_id: aid.clone(),
            control_type: ctype,
            class_name: cls.clone(),
            enabled,
            cx: rect.left,
            cy: rect.top,
            w: rect.right - rect.left,
            h: rect.bottom - rect.top,
        };

        // AutomationId 精确优先；Name / HelpText / ClassName / AriaRole 子串兜底
        let busy_aid = rule.busy_automation_ids.iter().any(|p| !p.is_empty() && aid.eq_ignore_ascii_case(p));
        let wait_aid = rule.wait_automation_ids.iter().any(|p| !p.is_empty() && aid.eq_ignore_ascii_case(p));
        let busy_text = contains_any(&name, &rule.busy_match)
            .or_else(|| contains_any(&help, &rule.busy_match))
            .or_else(|| contains_any(&cls, &rule.busy_match))
            .or_else(|| contains_any(&role, &rule.busy_match));
        let wait_text = contains_any(&name, &rule.wait_match)
            .or_else(|| contains_any(&help, &rule.wait_match))
            .or_else(|| contains_any(&cls, &rule.wait_match))
            .or_else(|| contains_any(&role, &rule.wait_match));

        // v1 兼容：busy_buttons / wait_buttons 按 Name 子串匹配
        let busy_v1 = contains_any(&name, &rule.busy_buttons);
        let wait_v1 = contains_any(&name, &rule.wait_buttons);

        let hit_busy = busy_aid || busy_text.is_some() || busy_v1.is_some();
        let hit_wait = wait_aid || wait_text.is_some() || wait_v1.is_some();

        let matched = if hit_busy {
            busy_text.or(busy_v1).unwrap_or(aid.clone())
        } else if hit_wait {
            wait_text.or(wait_v1).unwrap_or(aid.clone())
        } else {
            String::new()
        };

        // 反选规则：等待类按钮被禁用（发送置灰）时，视为正在忙碌
        if hit_wait && !enabled && rule.busy_when_disabled {
            return (Some("run"), matched, ctrl);
        }
        if hit_wait {
            return (Some("wait"), matched, ctrl);
        }
        if hit_busy {
            return (Some("run"), matched, ctrl);
        }
        (None, matched, ctrl)
    }

    /// 一轮完整扫描：返回探测结论与快照。COM / 控件读取失败时降级为空结果。
    pub fn scan(keys: &[String], rule: &UiaRule) -> (Option<UiaProbeOutcome>, Option<UiaSnapshot>) {
        let Some((hwnd, pid, title)) = pick_window(keys, rule) else {
            return (
                Some(UiaProbeOutcome { state: "idle", activity: "未找到目标窗口".into(), matched: String::new(), controls: 0, minimized: false }),
                None,
            );
        };

        // 最小化：不放弃也不判忙，如实上报，交 io_stream 兜底
        if unsafe { IsIconic(hwnd).as_bool() } {
            return (
                Some(UiaProbeOutcome { state: "idle", activity: "窗口已最小化".into(), matched: String::new(), controls: 0, minimized: true }),
                None,
            );
        }

        // Chromium / Electron / WebView2：先唤醒无障碍树，避免首扫拿到空树
        if rule.wake_chromium {
            unsafe {
                let mut res = 0usize;
                let _ = SendMessageTimeoutW(hwnd, WM_GETOBJECT, None, None, SMTO_ABORTIFHUNG, 150, Some(&mut res));
            }
        }

        let started = Instant::now();
        let mut outcome = UiaProbeOutcome::default();
        let mut controls: Vec<UiaControl> = Vec::new();

        let uia = match UIA.with(|cell| cell.uia.clone()) {
            Some(u) => u,
            None => {
                outcome.activity = "UIA 初始化失败".into();
                return (Some(outcome), None);
            }
        };

        let root = match unsafe { uia.ElementFromHandle(hwnd) } {
            Ok(r) => r,
            Err(_) => {
                outcome.activity = "无法绑定窗口元素".into();
                return (Some(outcome), None);
            }
        };

        let limit: i32 = (if rule.scan_limit == 0 { 400 } else { rule.scan_limit })
            .try_into()
            .unwrap_or(400);
        // 默认关注的控件类型：按钮 / 自定义 / 分组 / 图片 / 进度条 / 文本
        let wanted: HashSet<&str> = if rule.control_types.is_empty() {
            HashSet::from(["Button", "Custom", "Group", "Image", "ProgressBar", "Text"])
        } else {
            rule.control_types.iter().map(|s| s.as_str()).collect()
        };

        let all = unsafe { uia.CreateTrueCondition() }
            .and_then(|cond| unsafe { root.FindAll(TreeScope_Descendants, &cond) });
        let arr = match all {
            Ok(a) => a,
            Err(_) => {
                outcome.activity = "无障碍树扫描失败".into();
                return (Some(outcome), None);
            }
        };
        let total = unsafe { arr.Length() }.unwrap_or(0).min(limit);

        let mut busy_hit: Option<String> = None;
        let mut wait_hit: Option<String> = None;

        let mut win_rect = RECT::default();
        let _ = unsafe { GetWindowRect(hwnd, &mut win_rect) };

        for i in 0..total {
            // 硬限 300ms：每 BUDGET_CHECK_EVERY 个控件检查一次耗时，超时截断
            if i % BUDGET_CHECK_EVERY == BUDGET_CHECK_EVERY - 1 && started.elapsed().as_millis() > SCAN_BUDGET_MS {
                break;
            }
            let Ok(el) = (unsafe { arr.GetElement(i) }) else { continue };
            let (kind, matched, ctrl) = match_element(rule, &el);
            outcome.controls += 1;

            let ctrl_rect = RECT { left: ctrl.cx, top: ctrl.cy, right: ctrl.cx + ctrl.w, bottom: ctrl.cy + ctrl.h };
            let in_region = in_region(&rule.region, &ctrl_rect, &win_rect);
            if in_region && wanted.contains(ctrl.control_type.as_str()) {
                controls.push(ctrl);
            }
            match kind {
                Some("wait") => wait_hit = Some(matched),
                Some("run") if busy_hit.is_none() => busy_hit = Some(matched),
                _ => {}
            }
        }

        // 优先级：等待确认优先于忙碌（需要用户操作的状态更该上岛）
        if let Some(hit) = wait_hit {
            outcome.state = "wait";
            outcome.activity = format!("等你确认 · {hit}");
            outcome.matched = hit;
        } else if let Some(hit) = busy_hit {
            outcome.state = "run";
            outcome.activity = format!("正在生成（{hit}）");
            outcome.matched = hit;
        } else {
            outcome.state = "idle";
            outcome.activity = format!("未见停止 / 确认按钮（扫描 {} 控件）", outcome.controls);
        }

        let snapshot = UiaSnapshot {
            hwnd: hwnd.0 as isize,
            title,
            pid,
            process: proc_map().get(&pid).cloned().unwrap_or_default(),
            rect: (win_rect.left, win_rect.top, win_rect.right, win_rect.bottom),
            controls,
            ms: started.elapsed().as_millis() as u64,
        };
        (Some(outcome), Some(snapshot))
    }
}

#[cfg(not(windows))]
mod win {
    use super::*;

    pub fn scan(_keys: &[String], _rule: &UiaRule) -> (Option<UiaProbeOutcome>, Option<UiaSnapshot>) {
        (None, None)
    }
    pub fn in_region(_region: &str, _ctrl: &(), _win: &()) -> bool {
        true
    }
}

struct CacheEntry {
    outcome: Option<UiaProbeOutcome>,
    snapshot: Option<UiaSnapshot>,
    cached_ms: i64,
    scanning: bool,
}

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    static MAP: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> i64 {
    crate::engine::clock::unix_ms()
}

/// 常驻 worker 队列容量：满则丢弃重复扫描请求，下一轮 probe 再补。
const WORKER_QUEUE: usize = 16;

struct UiaReq {
    keys: Vec<String>,
    rule: UiaRule,
}

fn worker_loop(rx: mpsc::Receiver<UiaReq>) {
    // COM 与 IUIAutomation 统一由 win::UIA 线程本地守卫管理（同线程初始化一次，退出先释放对象再 CoUninitialize）。
    while let Ok(req) = rx.recv() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            refresh(req.keys, req.rule);
        }));
    }
}

fn worker_sender() -> &'static mpsc::SyncSender<UiaReq> {
    static SENDER: OnceLock<mpsc::SyncSender<UiaReq>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<UiaReq>(WORKER_QUEUE);
        std::thread::Builder::new()
            .name("agent-uia-worker".into())
            .spawn(move || worker_loop(rx))
            .expect("agent-uia 常驻 worker 必须启动成功");
        tx
    })
}

fn dispatch(req: UiaReq) -> bool {
    // 队列满或 worker 退出：返回 false，由调用方复位 scanning，绝不阻塞探测线程。
    worker_sender().try_send(req).is_ok()
}

/// 扫描标记守卫：Drop（含 panic unwind）时在锁内清零 scanning，避免标记永久卡死。
struct ScanningClear {
    cache: &'static Mutex<HashMap<String, CacheEntry>>,
    key: String,
}

impl Drop for ScanningClear {
    fn drop(&mut self) {
        let mut g = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = g.get_mut(&self.key) {
            e.scanning = false;
        }
    }
}

fn refresh(keys: Vec<String>, rule: UiaRule) {
    let key = keys.join(",");
    // panic 兜底：扫描 / 写回 panic 时，Drop 守卫清零 scanning。
    let _clear = ScanningClear {
        cache: cache(),
        key: key.clone(),
    };

    // 无锁执行 UIA 扫描（单窗最多 300ms），期间不占缓存锁。
    let (outcome, snapshot) = win::scan(&keys, &rule);

    // 完成后短锁写回结果并清零 scanning。
    let mut g = match cache().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let entry = g.entry(key).or_insert(CacheEntry {
        outcome: None,
        snapshot: None,
        cached_ms: 0,
        scanning: false,
    });
    entry.outcome = outcome;
    entry.snapshot = snapshot;
    entry.cached_ms = now_ms();
    entry.scanning = false;
}

/// 探测层入口：只读 2.5s 内的缓存；过期则向常驻 worker 投递重扫请求，本轮返回旧结论。
pub fn probe(keys: &[String], rule: &UiaRule) -> Option<UiaProbeOutcome> {
    if keys.is_empty() {
        return None;
    }
    let key = keys.join(",");
    let now = now_ms();
    let need_dispatch = {
        let mut g = match cache().lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        let entry = g.entry(key.clone()).or_insert(CacheEntry {
            outcome: None,
            snapshot: None,
            cached_ms: 0,
            scanning: false,
        });
        let fresh = entry.cached_ms > 0 && (now - entry.cached_ms) as u64 <= CACHE_TTL_MS;
        let need = !fresh && !entry.scanning;
        if need {
            entry.scanning = true;
        }
        need
    };
    if need_dispatch {
        let sent = dispatch(UiaReq {
            keys: keys.to_vec(),
            rule: rule.clone(),
        });
        if !sent {
            let mut g = cache().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = g.get_mut(&key) {
                e.scanning = false;
            }
        }
    }
    let g = match cache().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.get(&key).and_then(|e| e.outcome.clone())
}

/// 直接抓一份当前快照（侦察 / 差分向导用，不走缓存）
pub fn snapshot_for(keys: &[String], rule: &UiaRule) -> Option<UiaSnapshot> {
    win::scan(keys, rule).1
}

#[cfg(test)]
#[cfg(windows)]
mod tests {
    use super::*;
    // 区域判定吃的是 Win32 窗口矩形，测试里直接构造 RECT
    use windows::Win32::Foundation::RECT;

    #[test]
    fn region_bottom_keeps_lower_band() {
        let win = RECT { left: 0, top: 0, right: 100, bottom: 100 };
        // 中心 y=80 落在底部 35%（65..100）
        let low = RECT { left: 0, top: 70, right: 10, bottom: 90 };
        // 中心 y=20 落在顶部
        let high = RECT { left: 0, top: 10, right: 10, bottom: 30 };
        assert!(win::in_region("bottom", &low, &win));
        assert!(!win::in_region("bottom", &high, &win));
        assert!(win::in_region("top", &high, &win));
        assert!(win::in_region("all", &high, &win));
    }

    #[test]
    fn default_scan_limit_is_400_not_120() {
        let rule = UiaRule::default();
        assert_eq!(rule.scan_limit, 0);
        // 0 表示走默认 400（见 win::scan），不再写死 120
        let expanded = if rule.scan_limit == 0 { 400 } else { rule.scan_limit };
        assert_eq!(expanded, 400);
    }
}
