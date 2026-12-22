// Atoll · 主进程（V3「贴边形态」）
//
// 职责：
//   1. 一个常驻窗口（NOACTIVATE + 透明 + 置顶 + 永不悬空：永远贴顶/左/右三条边之一）；
//   2. 跑模块框架：每个模块一个后台线程，写快照缓存，把变化推给前端；
//   3. 提供少量命令（读快照、读目录、启停模块、手动刷新、读写配置、停靠/拖拽/吸附）；
//   4. 桌面常驻加固：单实例互斥锁、全屏应用/游戏自动避让、系统主题联动托盘、开机自启。
// 界面永远不直接调模块（ADR-002）。
#![cfg_attr(not(any(debug_assertions, feature = "console")), windows_subsystem = "windows")]

mod engine;
mod modules;
mod tray;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;
use tauri::State;
use tauri::{Emitter, LogicalPosition, LogicalSize, Manager};

use crate::engine::config::{normalize_edge, Config};
use crate::engine::module::{CatalogItem, Registry};
use crate::engine::snapshot::{Snapshot, Store};
use crate::engine::window_pos::{dock_position, rail_position, Work};

struct AtollState {
    registry: Arc<Registry>,
    store: Arc<Store>,
    cfg: modules::CfgHandle,
}

#[derive(serde::Serialize)]
struct SnapshotBundle {
    modules: Vec<Snapshot>,
    catalog: Vec<CatalogItem>,
}

/// 当前是否处于全屏应用 / 游戏前台（全屏避让线程维护）
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// 进程内唯一一份配置句柄（托盘等没有 State 的地方用）
static CFG_GLOBAL: OnceLock<modules::CfgHandle> = OnceLock::new();

pub fn config_snapshot() -> Option<Config> {
    CFG_GLOBAL
        .get()
        .and_then(|h| h.lock().ok().map(|c| c.clone()))
}

pub fn is_fullscreen_now() -> bool {
    FULLSCREEN.load(Ordering::Relaxed)
}

// ───────────────────────────── 单实例 ─────────────────────────────

/// 命名互斥锁：同一会话里只允许一个 Atoll。第二个实例直接静默退出。
/// 优先 `Global\AtollSingleInstance`（跨会话唯一），无权限时退到 `Local\`。
#[cfg(windows)]
fn acquire_single_instance() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    fn try_name(name: &str) -> Option<bool> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            match CreateMutexW(None, false, PCWSTR(wide.as_ptr())) {
                Ok(handle) => {
                    let err = GetLastError();
                    if err == ERROR_ALREADY_EXISTS {
                        let _ = CloseHandle(handle);
                        Some(false)
                    } else {
                        // 不关闭句柄：进程活多久锁就持有多久
                        Some(true)
                    }
                }
                Err(_) => None,
            }
        }
    }

    if let Some(ok) = try_name("Global\\AtollSingleInstance") {
        return ok;
    }
    // Global\ 在受限账户下可能无权创建 → 退回会话内命名
    let _ = try_name("Local\\AtollSingleInstance").unwrap_or(true);
    true
}

#[cfg(not(windows))]
fn acquire_single_instance() -> bool {
    true
}

// ───────────────────────────── 工作区（WorkArea）─────────────────────────────

#[cfg(windows)]
fn work_at_physical(window: &tauri::WebviewWindow, phys: (i32, i32)) -> Work {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };

    unsafe {
        let hm = MonitorFromPoint(
            POINT {
                x: phys.0,
                y: phys.1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hm, &mut mi).as_bool() {
            let mut scale = window.scale_factor().unwrap_or(1.0);
            let mut base = (
                mi.rcMonitor.left as f64 / scale,
                mi.rcMonitor.top as f64 / scale,
            );
            if let Ok(ms) = window.available_monitors() {
                for m in ms {
                    if m.position().x == mi.rcMonitor.left && m.position().y == mi.rcMonitor.top {
                        scale = m.scale_factor();
                        let lp = m.position().to_logical::<f64>(scale);
                        base = (lp.x, lp.y);
                        break;
                    }
                }
            }
            let x = base.0 + (mi.rcWork.left - mi.rcMonitor.left) as f64 / scale;
            let y = base.1 + (mi.rcWork.top - mi.rcMonitor.top) as f64 / scale;
            let w = (mi.rcWork.right - mi.rcWork.left) as f64 / scale;
            let h = (mi.rcWork.bottom - mi.rcWork.top) as f64 / scale;
            if w > 100.0 && h > 100.0 {
                return Work { x, y, w, h };
            }
        }
    }
    // 兜底：用 Tauri 的整屏矩形
    fallback_work(window)
}

fn fallback_work(window: &tauri::WebviewWindow) -> Work {
    if let Ok(Some(m)) = window.primary_monitor() {
        let s = m.scale_factor();
        let p = m.position().to_logical::<f64>(s);
        let sz = m.size().to_logical::<f64>(s);
        return Work {
            x: p.x,
            y: p.y,
            w: sz.width,
            h: sz.height,
        };
    }
    Work {
        x: 0.0,
        y: 0.0,
        w: 1920.0,
        h: 1080.0,
    }
}

#[cfg(not(windows))]
fn work_at_physical(window: &tauri::WebviewWindow, _phys: (i32, i32)) -> Work {
    fallback_work(window)
}

#[cfg(windows)]
fn cursor_physical() -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

#[cfg(not(windows))]
fn cursor_physical() -> (i32, i32) {
    (0, 0)
}

#[cfg(windows)]
fn window_center_physical(window: &tauri::WebviewWindow) -> Option<(i32, i32)> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let raw = window.hwnd().ok()?;
    let hwnd = HWND(raw.0 as isize as *mut core::ffi::c_void);
    let mut rc = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rc).ok()?;
    }
    Some(((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2))
}

#[cfg(not(windows))]
fn window_center_physical(_window: &tauri::WebviewWindow) -> Option<(i32, i32)> {
    None
}

/// 找配置里指定的显示器（按名字）；找不到就返回 None
fn monitor_center_physical_by_name(
    window: &tauri::WebviewWindow,
    name: &str,
) -> Option<(i32, i32)> {
    let ms = window.available_monitors().ok()?;
    for m in ms {
        if m.name().map(|n| n == name).unwrap_or(false) {
            return Some((
                m.position().x + m.size().width as i32 / 2,
                m.position().y + m.size().height as i32 / 2,
            ));
        }
    }
    None
}

/// 在配置指定的显示器上算工作区；没指定 / 找不到 → 用窗口所在屏（或光标所在屏）
fn work_for_window(window: &tauri::WebviewWindow, monitor_name: Option<&str>) -> Work {
    if let Some(name) = monitor_name {
        if let Some(center) = monitor_center_physical_by_name(window, name) {
            return work_at_physical(window, center);
        }
    }
    let phys = window_center_physical(window).unwrap_or_else(cursor_physical);
    work_at_physical(window, phys)
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RectOut {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    edge: String,
    anchor: f64,
}

fn current_rect(window: &tauri::WebviewWindow, edge: &str, anchor: f64) -> Result<RectOut, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let pos = window
        .outer_position()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    Ok(RectOut {
        x: pos.x,
        y: pos.y,
        w: size.width,
        h: size.height,
        edge: edge.to_string(),
        anchor,
    })
}

/// 按配置（edge/anchor/monitor）把岛放到贴边位置
pub(crate) fn reposition_atoll_window(window: &tauri::WebviewWindow, cfg: &Config) -> Result<RectOut, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let edge = normalize_edge(&cfg.window.edge);
    let anchor = cfg.window.anchor.clamp(0.0, 1.0);
    let work = work_for_window(window, cfg.window.monitor.as_deref());
    let (x, y) = dock_position(size.width, size.height, &edge, anchor, &work);
    window
        .set_position(LogicalPosition::new(x, y))
        .map_err(|e| e.to_string())?;
    // 任何时候 set_always_on_top / show 都可能把扩展样式冲回默认（任务栏又冒图标、点击抢焦点），
    // 所以每次重新落位都顺手把 NOACTIVATE + TOOLWINDOW 重新钉牢（样式没变时是空操作）。
    #[cfg(windows)]
    let _ = apply_no_activate(window);
    current_rect(window, &edge, anchor)
}

pub fn reposition_atoll(app: &tauri::AppHandle) -> Result<(), String> {
    let Some(win) = app.get_webview_window("atoll") else {
        return Ok(());
    };
    let cfg = config_snapshot().unwrap_or_default();
    reposition_atoll_window(&win, &cfg).map(|_| ())
}

/// 前端算好尺寸回传；位置永远按当前停靠边/锚点重新落到贴边处（不悬空）
#[tauri::command]
fn set_atoll_size(
    window: tauri::WebviewWindow,
    state: State<'_, AtollState>,
    width: f64,
    height: f64,
    edge: Option<String>,
    anchor: Option<f64>,
) -> Result<RectOut, String> {
    let width = width.max(40.0);
    let height = height.max(24.0);
    window
        .set_size(LogicalSize::new(width, height))
        .map_err(|e| e.to_string())?;
    // 拖拽切换停靠边时前端会带上临时 edge / anchor：按它们贴边落位，不读还没落盘的旧配置
    if let Some(e) = edge {
        let e = normalize_edge(&e);
        let a = anchor.unwrap_or(0.5).clamp(0.0, 1.0);
        let work = work_at_physical(&window, cursor_physical());
        let (x, y) = dock_position(width, height, &e, a, &work);
        window
            .set_position(LogicalPosition::new(x, y))
            .map_err(|err| err.to_string())?;
        #[cfg(windows)]
        let _ = apply_no_activate(&window);
        return current_rect(&window, &e, a);
    }
    let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?.clone();
    reposition_atoll_window(&window, &cfg)
}

#[derive(Clone, Debug, Serialize)]
struct DragOut {
    x: f64,
    y: f64,
    edge: String,
    anchor: f64,
}

/// 拖拽中：每一帧都走滑轨（贴着最近的一条边滑动，绝不悬空）。
/// 光标位置 → pick_edge（带迟滞）→ 沿边归一化 anchor → dock_position → set_position。
/// 不落盘；松手时由 `snap_atoll` 写回配置。
#[tauri::command]
fn drag_atoll(
    window: tauri::WebviewWindow,
    cursor_x: f64,
    cursor_y: f64,
    cur_edge: Option<String>,
) -> Result<DragOut, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let work = work_at_physical(&window, cursor_physical());
    let (edge, anchor, (nx, ny)) = rail_position(
        size.width,
        size.height,
        cursor_x,
        cursor_y,
        &work,
        cur_edge.as_deref(),
    );
    window
        .set_position(LogicalPosition::new(nx, ny))
        .map_err(|e| e.to_string())?;
    Ok(DragOut {
        x: nx,
        y: ny,
        edge,
        anchor,
    })
}

/// 松手：与最后一帧拖拽走同一套滑轨计算，写回配置并精确贴边（不跳一下）。
#[tauri::command]
fn snap_atoll(
    window: tauri::WebviewWindow,
    state: State<'_, AtollState>,
    cursor_x: f64,
    cursor_y: f64,
    cur_edge: Option<String>,
) -> Result<RectOut, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let phys = cursor_physical();
    let work = work_at_physical(&window, phys);
    let (edge, anchor, _) = rail_position(
        size.width,
        size.height,
        cursor_x,
        cursor_y,
        &work,
        cur_edge.as_deref(),
    );

    // 找一下光标所在显示器名（找不到就留空 = 自动）
    let monitor = window
        .available_monitors()
        .ok()
        .and_then(|ms| {
            ms.into_iter()
                .find(|m| {
                    let p = m.position();
                    let s = m.size();
                    phys.0 >= p.x
                        && phys.0 < p.x + s.width as i32
                        && phys.1 >= p.y
                        && phys.1 < p.y + s.height as i32
                })
                .and_then(|m| m.name().cloned())
        });

    {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        cfg.window.edge = edge.clone();
        cfg.window.anchor = anchor;
        cfg.window.monitor = monitor;
        cfg.save()?;
    }
    let out = reposition_atoll_window(&window, &config_snapshot().unwrap_or_default())?;
    let _ = window.app_handle().emit("atoll://cfg-changed", ());
    Ok(out)
}

/// 设置里「停靠位置」：直接切边（top 时锚点回正到 0.5，竖排边时上下居中）
#[tauri::command]
fn set_dock(
    window: tauri::WebviewWindow,
    state: State<'_, AtollState>,
    edge: String,
) -> Result<RectOut, String> {
    let edge = normalize_edge(&edge);
    {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        if cfg.window.edge != edge {
            cfg.window.anchor = 0.5;
        }
        cfg.window.edge = edge;
        cfg.save()?;
    }
    let out = reposition_atoll_window(&window, &config_snapshot().unwrap_or_default())?;
    let _ = window.app_handle().emit("atoll://cfg-changed", ());
    Ok(out)
}

/// 一键复位：回到主屏顶边正中
#[tauri::command]
fn recenter_atoll(
    window: tauri::WebviewWindow,
    state: State<'_, AtollState>,
) -> Result<RectOut, String> {
    {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        cfg.window.edge = "top".into();
        cfg.window.anchor = 0.5;
        cfg.window.monitor = None;
        cfg.save()?;
    }
    let out = reposition_atoll_window(&window, &config_snapshot().unwrap_or_default())?;
    let _ = window.app_handle().emit("atoll://cfg-changed", ());
    Ok(out)
}

/// 岛当前在哪（逻辑像素）+ 当前尺寸 + 停靠边/锚点。拖拽用它当原点。
#[tauri::command]
fn atoll_rect(window: tauri::WebviewWindow, state: State<'_, AtollState>) -> Result<RectOut, String> {
    let (edge, anchor) = {
        let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (normalize_edge(&cfg.window.edge), cfg.window.anchor)
    };
    current_rect(&window, &edge, anchor)
}

#[tauri::command]
fn show_atoll(window: tauri::WebviewWindow, state: State<'_, AtollState>) -> Result<(), String> {
    if is_fullscreen_now()
        && state
            .cfg
            .lock()
            .map(|c| c.ui.fullscreen_avoid)
            .unwrap_or(true)
    {
        return Ok(());
    }
    window.show().map_err(|e| e.to_string())?;
    window.set_always_on_top(true).map_err(|e| e.to_string())?;
    let _ = reposition_atoll_window(&window, &config_snapshot().unwrap_or_default());
    Ok(())
}

/// 优雅退出：停掉全部模块线程 → 注销全局热键 → 退出进程
pub fn shutdown(app: &tauri::AppHandle) {
    if let Some(st) = app.try_state::<AtollState>() {
        st.registry.stop_all();
    }
    engine::hotkey::unregister_all();
    app.exit(0);
}

#[tauri::command]
fn quit_atoll(app: tauri::AppHandle) {
    shutdown(&app);
}

#[tauri::command]
fn get_config(state: State<'_, AtollState>) -> Result<Config, String> {
    let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
    Ok(cfg.clone())
}

/// 前端改完整体回传，这里合并落盘，并立即应用模块开关 / 热键 / 开机自启 / 停靠位置。
#[tauri::command]
fn save_config(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    mut next: Config,
) -> Result<(), String> {
    // 配置值边界兜底（前端坏了也不会写出离谱的配置）
    next.window.edge = normalize_edge(&next.window.edge);
    next.window.anchor = if next.window.anchor.is_finite() {
        next.window.anchor.clamp(0.0, 1.0)
    } else {
        0.5
    };
    next.appearance.font_size = next.appearance.font_size.clamp(11.0, 18.0);
    next.appearance.scale = next.appearance.scale.clamp(0.8, 1.3);
    next.appearance.radius = match next.appearance.radius.as_str() {
        "square" => "square".into(),
        _ => "round".into(),
    };
    next.ui.hover_close_ms = next.ui.hover_close_ms.clamp(200, 10_000);
    next.ui.hover_expand_ms = next.ui.hover_expand_ms.clamp(0, 1000);
    next.ui.hover_switch_ms = next.ui.hover_switch_ms.clamp(0, 600);
    next.ui.lang = match next.ui.lang.as_str() {
        "en" | "system" => next.ui.lang.clone(),
        _ => "zh".into(),
    };

    let (hotkeys_changed, autostart_changed, layout_changed) = {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        let hk = cfg.clip.hotkey != next.clip.hotkey || cfg.search.hotkey != next.search.hotkey;
        let auto = cfg.ui.autostart != next.ui.autostart;
        let layout = cfg.window.edge != next.window.edge
            || (cfg.window.anchor - next.window.anchor).abs() > 1e-6
            || cfg.window.monitor != next.window.monitor;
        *cfg = next.clone();
        cfg.save()?;
        (hk, auto, layout)
    };

    if autostart_changed {
        if let Err(e) = autostart_set(next.ui.autostart) {
            log_line(&format!("[autostart] 写入注册表失败：{e}"));
        } else {
            log_line(&format!(
                "[autostart] 开机自启已{}",
                if next.ui.autostart { "开启" } else { "关闭" }
            ));
        }
    }

    // 配置里的模块开关立刻生效
    for (id, on) in next.modules.iter() {
        if state.registry.module(id).is_some() {
            state.registry.set_enabled(id, *on);
            if id == "agents" && !*on {
                crate::modules::agents::clear_active_agents();
            }
        }
    }

    if hotkeys_changed {
        engine::hotkey::unregister_all();
        setup_hotkeys(&app, &next);
    }

    if layout_changed {
        let _ = reposition_atoll(&app);
    }

    let _ = app.emit("atoll://cfg-changed", ());
    Ok(())
}

#[tauri::command]
fn config_path() -> String {
    engine::config::path().display().to_string()
}

/// 前端启动时拉一次全量：所有模块的最新快照 + 模块目录（含启用状态与实时线程数）。
#[tauri::command]
fn snapshot_all(state: State<'_, AtollState>) -> SnapshotBundle {
    SnapshotBundle {
        modules: state.store.all(),
        catalog: state.registry.catalog(),
    }
}

#[tauri::command]
fn module_catalog(state: State<'_, AtollState>) -> Vec<CatalogItem> {
    state.registry.catalog()
}

#[tauri::command]
fn set_module_enabled(
    state: State<'_, AtollState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    if state.registry.module(&id).is_none() {
        return Err(format!("没有这个模块：{id}"));
    }
    state.registry.set_enabled(&id, enabled);
    if id == "agents" && !enabled {
        crate::modules::agents::clear_active_agents();
    }
    Ok(())
}

#[tauri::command]
fn refresh_module(state: State<'_, AtollState>, id: String) -> Result<(), String> {
    if state.registry.module(&id).is_none() {
        return Err(format!("没有这个模块：{id}"));
    }
    state.registry.refresh(&id);
    Ok(())
}

fn agent_process_keys(app: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if let Some(s) = engine::icon::known()
        .into_iter()
        .find(|s| s.app.eq_ignore_ascii_case(app))
    {
        keys.extend(s.process_keys());
    }
    if keys.is_empty() {
        if let Some(av) = modules::agent_adapters::load_all()
            .into_iter()
            .find(|a| a.spec.app.eq_ignore_ascii_case(app))
        {
            keys.extend(av.spec.process_keys());
        }
    }
    if keys.is_empty() {
        keys.push(app.trim().to_ascii_lowercase());
    }
    keys
}

fn focus_agent_app(app: &str) -> Result<String, String> {
    let mut last = String::new();
    for key in agent_process_keys(app) {
        match engine::activate::focus_app(&key) {
            Ok(msg) => return Ok(msg),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn peek_agent_app(app: &str) -> Result<String, String> {
    let mut last = String::new();
    for key in agent_process_keys(app) {
        match engine::activate::peek_app(&key) {
            Ok(msg) => return Ok(msg),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[tauri::command]
fn focus_app(app: String) -> Result<String, String> {
    focus_agent_app(&app)
}

#[tauri::command]
fn focus_agent_session(
    app: String,
    pid: Option<u32>,
    project: Option<String>,
) -> Result<String, String> {
    let mut last = String::new();
    for key in agent_process_keys(&app) {
        match engine::activate::focus_agent(&key, pid, project.as_deref()) {
            Ok(msg) => return Ok(msg),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[tauri::command]
fn resolve_agent_approval(
    state: State<'_, AtollState>,
    approval_id: String,
    decision: String,
    reason: Option<String>,
    app: Option<String>,
    pid: Option<u32>,
    project: Option<String>,
) -> Result<String, String> {
    let dec = match decision.trim().to_ascii_lowercase().as_str() {
        "allow" | "approve" => crate::modules::agent_store::ApprovalDecision::Allow,
        "deny" | "reject" => crate::modules::agent_store::ApprovalDecision::Deny(reason),
        _ => crate::modules::agent_store::ApprovalDecision::Fallback,
    };
    let is_fallback = matches!(dec, crate::modules::agent_store::ApprovalDecision::Fallback);
    let msg = crate::modules::agent_store::resolve_approval(&approval_id, dec)?;
    state.registry.refresh("agents");
    if is_fallback {
        if let Some(a) = app.as_deref().filter(|s| !s.is_empty()) {
            let _ = focus_agent_session(a.to_string(), pid, project);
        }
    }
    Ok(msg)
}

#[tauri::command]
fn agent_hooks_status() -> crate::modules::agent_install::AgentHooksStatus {
    crate::modules::agent_install::hooks_status()
}

#[tauri::command]
fn agent_hook_install(id: String) -> Result<String, String> {
    crate::modules::agent_install::install_hook(&id)
}

#[tauri::command]
fn agent_hook_uninstall(id: String) -> Result<String, String> {
    crate::modules::agent_install::uninstall_hook(&id)
}

#[tauri::command]
fn agent_hook_test(state: State<'_, AtollState>, app: Option<String>) -> Result<String, String> {
    let msg = crate::modules::agent_install::send_test_signal(app.as_deref().unwrap_or("Claude Code"));
    state.registry.refresh("agents");
    Ok(msg)
}

#[tauri::command]
fn agent_adapters_list() -> Vec<crate::modules::agent_adapters::AdapterView> {
    crate::modules::agent_adapters::load_all()
}

#[tauri::command]
fn agent_adapter_save(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    spec: crate::modules::agent_adapters::AgentAdapterSpec,
) -> Result<String, String> {
    let app_name = spec.app.clone();
    let msg = crate::modules::agent_adapters::save_adapter(spec)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        if !c.agents.added.iter().any(|a| a.eq_ignore_ascii_case(&app_name)) {
            c.agents.added.push(app_name.clone());
        }
        c.agents.hidden.retain(|h| !h.eq_ignore_ascii_case(&app_name));
        let _ = c.save();
    }
    let _ = app_handle.emit("atoll://cfg-changed", ());
    state.registry.refresh("agents");
    state.registry.refresh("quota");
    Ok(msg)
}

#[tauri::command]
fn agent_adapter_delete(state: State<'_, AtollState>, app: String) -> Result<String, String> {
    let msg = crate::modules::agent_adapters::delete_adapter(&app)?;
    state.registry.refresh("agents");
    Ok(msg)
}

#[tauri::command]
fn agent_adapter_test(spec: crate::modules::agent_adapters::AgentAdapterSpec) -> String {
    crate::modules::agent_adapters::test_adapter(&spec)
}

#[tauri::command]
fn agent_running_apps() -> Vec<crate::modules::agent_adapters::RunningAppOption> {
    crate::modules::agent_adapters::list_running_apps()
}

#[tauri::command]
fn agent_integration_prompt() -> String {
    crate::modules::agent_adapters::integration_prompt()
}

#[tauri::command]
fn agent_manage_state(state: State<'_, AtollState>) -> crate::modules::agent_install::AgentManageState {
    let (added, hidden) = state
        .cfg
        .lock()
        .map(|c| (c.agents.added.clone(), c.agents.hidden.clone()))
        .unwrap_or_default();
    crate::modules::agent_install::manage_state(&added, &hidden)
}

#[tauri::command]
fn agent_add_discovered(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    id: String,
) -> Result<String, String> {
    let (app_name, msg) = crate::modules::agent_install::add_discovered(&id)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        if !c.agents.added.iter().any(|a| a.eq_ignore_ascii_case(&app_name)) {
            c.agents.added.push(app_name.clone());
        }
        c.agents.hidden.retain(|h| !h.eq_ignore_ascii_case(&app_name));
        let _ = c.save();
    }
    let _ = app_handle.emit("atoll://cfg-changed", ());
    state.registry.refresh("agents");
    state.registry.refresh("quota");
    Ok(msg)
}

#[tauri::command]
fn agent_remove(
    app_handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    id: String,
    app: String,
) -> Result<String, String> {
    let msg = crate::modules::agent_install::remove_agent(&id, &app)?;
    {
        let mut c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        c.agents.added.retain(|a| !a.eq_ignore_ascii_case(&app));
        if !c.agents.hidden.iter().any(|h| h.eq_ignore_ascii_case(&app)) {
            c.agents.hidden.push(app);
        }
        let _ = c.save();
    }
    let _ = app_handle.emit("atoll://cfg-changed", ());
    state.registry.refresh("agents");
    state.registry.refresh("quota");
    Ok(msg)
}

#[tauri::command]
fn peek_app(app: String) -> Result<String, String> {
    peek_agent_app(&app)
}

#[tauri::command]
fn ack_agent(
    state: State<'_, AtollState>,
    app: String,
    need_id: String,
) -> Result<String, String> {
    if !crate::modules::agents::ack(&app, &need_id) {
        return Err("这条没有可处理的事（need_id 为空）".into());
    }
    state.registry.refresh("agents");
    match focus_agent_app(&app) {
        Ok(msg) => Ok(format!("已处理 · {msg}")),
        Err(e) => Ok(format!("已处理 · 窗口没提起来：{e}")),
    }
}

// ── 剪贴板中转站（§3.3）────────────────────────────────────────────────────

#[tauri::command]
fn stash_copy(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    let msg = crate::modules::clipboard::copy_item(id)?;
    state.registry.refresh("tray");
    Ok(msg)
}

/// 一键纯文本粘贴：文字条目取其正文，图片条目取已识别出的文字，写进剪贴板（只写 CF_UNICODETEXT，不带格式）
#[tauri::command]
fn stash_copy_plain(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    let text = crate::modules::stash::with_store(|s| {
        let v = s.get(id).ok_or_else(|| "这条已经不在了".to_string())?;
        match v["kind"].as_str().unwrap_or("") {
            "text" => Ok(v["body"].as_str().unwrap_or("").to_string()),
            "image" => {
                let ocr = v["ocr"].as_str().unwrap_or("").trim().to_string();
                if ocr.is_empty() {
                    Err("这张图还没识别文字：先点「识图」".to_string())
                } else {
                    Ok(ocr)
                }
            }
            _ => Err("文件条目没有纯文本可复制".to_string()),
        }
    })?;
    let n = crate::modules::clipboard::set_text(&text)?;
    state.registry.refresh("tray");
    Ok(format!("已复制纯文本（{n} 字），Ctrl+V 直接粘"))
}

/// 文件条目在本机的副本路径（前端据此通过 asset 协议生成可拖出到其它窗口的 URL）
#[tauri::command]
fn stash_stored_files(id: i64) -> Result<Vec<String>, String> {
    crate::modules::stash::with_store(|s| {
        Ok(s.stored_files(id)
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect())
    })
}

#[tauri::command]
fn stash_pin(state: State<'_, AtollState>, id: i64, pinned: bool) -> Result<String, String> {
    crate::modules::stash::with_store(|s| s.set_pinned(id, pinned))?;
    state.registry.refresh("tray");
    Ok(if pinned { "已钉住".into() } else { "已取消钉住".into() })
}

#[tauri::command]
fn stash_delete(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    crate::modules::stash::with_store(|s| s.delete(id))?;
    state.registry.refresh("tray");
    Ok("已删除".into())
}

#[tauri::command]
fn stash_clear(state: State<'_, AtollState>, keep_pinned: bool) -> Result<String, String> {
    let n = crate::modules::stash::with_store(|s| s.clear(keep_pinned))?;
    state.registry.refresh("tray");
    Ok(format!("已清空 {n} 条"))
}

/// 拖到长条上的文件 / 图片 → 复制一份进中转站
#[tauri::command]
fn stash_add_files(
    state: State<'_, AtollState>,
    paths: Vec<String>,
    source: Option<String>,
) -> Result<String, String> {
    let src = source.unwrap_or_else(|| "拖入".into());
    let id = crate::modules::stash::with_store(|s| s.insert_files(&paths, &src))?;
    let (max_items, max_days) = {
        let c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (c.stash.max_items.max(1), c.stash.max_days.max(1))
    };
    let _ = crate::modules::stash::with_store(|s| {
        s.prune(max_items, max_days);
        Ok(())
    });
    state.registry.refresh("tray");
    Ok(format!("已存入中转站（条目 #{id}）"))
}

#[tauri::command]
async fn stash_ocr(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    let text = tauri::async_runtime::spawn_blocking(move || crate::modules::stash::ocr_item(id))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh("tray");
    Ok(text)
}

#[tauri::command]
async fn stash_thumb(id: i64) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::modules::stash::with_store(|s| {
            let path = s.image_path(id).ok_or_else(|| "图片副本不在了".to_string())?;
            crate::engine::shot::thumb_data_url(&path, 120)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn stash_open_image(id: i64) -> Result<String, String> {
    crate::modules::stash::open_image(id)
}

#[tauri::command]
async fn stash_query(q: String, limit: Option<usize>) -> Result<Vec<serde_json::Value>, String> {
    let lim = limit.unwrap_or(60).min(200);
    tauri::async_runtime::spawn_blocking(move || {
        crate::modules::stash::with_store(|s| Ok(s.find(&q, lim)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn stash_open(app: tauri::AppHandle) -> Result<(), String> {
    crate::modules::stash::open(&app)
}

#[tauri::command]
fn stash_close(app: tauri::AppHandle) {
    crate::modules::stash::close(&app)
}

/// 截图「提取文字」：Windows.Media.Ocr，结果存索引（本地搜索能搜到）
#[tauri::command]
async fn clip_ocr(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let text = tauri::async_runtime::spawn_blocking(move || crate::modules::stash::ocr_shot(&name))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh("clip");
    Ok(text)
}

/// 截图「存中转」：把 shots 目录里的 PNG 再抄一份进中转站
#[tauri::command]
fn clip_to_stash(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let id = crate::modules::stash::add_shot(&name)?;
    state.registry.refresh("tray");
    Ok(format!("已存入中转站（条目 #{id}）"))
}

#[tauri::command]
async fn clip_begin(app: tauri::AppHandle) -> Result<(), String> {
    crate::modules::clip::begin(&app)
}

#[tauri::command]
fn clipbar_close(app: tauri::AppHandle) {
    crate::modules::clip::close_bar(&app);
}

#[tauri::command]
fn clip_save_shot(name: String) -> Result<String, String> {
    crate::modules::clip::save_to_pictures(&name)
}

#[tauri::command]
fn clip_shot_path(name: String) -> Result<String, String> {
    crate::modules::clip::shot_path(&name)
}

#[tauri::command]
async fn clip_pin(app: tauri::AppHandle, name: String) -> Result<String, String> {
    // 建窗必须离开主线程/命令线程，否则 WebView2 会停在 about:blank
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::pin_image(&app, &name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn clip_pin_close(app: tauri::AppHandle) {
    crate::modules::clip::close_pin(&app);
}

#[tauri::command]
async fn clip_grab(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
) -> Result<crate::modules::clip::ShotOut, String> {
    let app2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        crate::modules::clip::grab(&app2, x, y, w, h, scale)
    })
    .await
    .map_err(|e| e.to_string())??;
    state.registry.refresh("clip");
    Ok(out)
}

#[tauri::command]
fn clip_cancel(app: tauri::AppHandle) {
    crate::modules::clip::cancel(&app);
}

#[tauri::command]
async fn clip_thumb(name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::thumb(&name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn clip_copy_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = tauri::async_runtime::spawn_blocking(move || crate::modules::clip::copy(&name))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh("clip");
    Ok(msg)
}

#[tauri::command]
async fn clip_translate(name: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::translate(&name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn clip_open_shot(name: String) -> Result<String, String> {
    crate::modules::clip::open_shot(&name)
}

#[tauri::command]
fn clip_open_dir() -> Result<String, String> {
    crate::modules::clip::open_dir()
}

#[tauri::command]
fn clip_delete_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = crate::modules::clip::delete(&name)?;
    state.registry.refresh("clip");
    Ok(msg)
}

#[tauri::command]
fn clip_set_text(text: String) -> Result<String, String> {
    let n = crate::modules::clipboard::set_text(&text)?;
    Ok(format!("译文已进剪贴板（{n} 字）"))
}

// ── 搜索小窗 ────────────────────────────────────────────────────────────────

#[tauri::command]
async fn search_open(app: tauri::AppHandle, q: String) -> Result<(), String> {
    crate::modules::search::open(&app, &q)
}

#[tauri::command]
fn search_close(app: tauri::AppHandle) {
    crate::modules::search::close(&app);
}

#[tauri::command]
fn search_seed() -> String {
    crate::modules::search::take_seed()
}

#[tauri::command]
async fn search_query(q: String, limit: Option<usize>) -> Result<Vec<serde_json::Value>, String> {
    let lim = limit.unwrap_or(60).min(200);
    tauri::async_runtime::spawn_blocking(move || crate::modules::search::query_async(&q, lim))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn search_copy_path(path: String) -> Result<String, String> {
    crate::modules::search::copy_result(&path)
}

#[tauri::command]
fn search_hit(path: String, reveal: bool) -> Result<String, String> {
    crate::modules::search::hit(&path, reveal)
}

// ── 设置窗 ──────────────────────────────────────────────────────────────────

pub fn open_prefs(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    if let Some(win) = app.get_webview_window("prefs") {
        let _ = win.set_skip_taskbar(false);
        win.show().map_err(|e| e.to_string())?;
        let _ = win.set_focus();
        let _ = app.emit_to(
            tauri::EventTarget::webview_window("prefs"),
            "atoll://cfg-changed",
            (),
        );
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "prefs", WebviewUrl::App("prefs.html".into()))
        .title("Atoll 设置")
        .inner_size(680.0, 600.0)
        .min_inner_size(560.0, 480.0)
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(false)
        .skip_taskbar(false)
        .resizable(true)
        .visible(false)
        .focused(true)
        .build()
        .map_err(|e| format!("建设置窗失败：{e}"))?;

    // 摆在主屏中间偏上
    if let Ok(Some(mon)) = win.primary_monitor() {
        let scale = mon.scale_factor();
        let size = mon.size().to_logical::<f64>(scale);
        let pos = mon.position().to_logical::<f64>(scale);
        let w = 680.0_f64.min(size.width - 40.0);
        let h = 600.0_f64.min(size.height - 80.0);
        let x = pos.x + (size.width - w) / 2.0;
        let y = pos.y + ((size.height - h) / 2.0).max(50.0);
        let _ = win.set_position(LogicalPosition::new(x, y));
    }

    win.show().map_err(|e| e.to_string())?;
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
async fn prefs_open(app: tauri::AppHandle, page: Option<String>) -> Result<(), String> {
    open_prefs(&app)?;
    if let Some(p) = page.filter(|s| !s.trim().is_empty()) {
        let _ = app.emit_to(
            tauri::EventTarget::webview_window("prefs"),
            "atoll://prefs-goto",
            p,
        );
    }
    Ok(())
}

/// 关设置窗只 hide 不销毁：下次开秒出；hide 前把它从任务栏摘掉（任务栏 0 残留）
#[tauri::command]
fn prefs_close(app: tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("prefs") {
        let _ = win.set_skip_taskbar(true);
        let _ = win.hide();
    }
}

#[tauri::command]
fn clip_text() -> Result<String, String> {
    crate::modules::clipboard::current_text()
}

#[tauri::command]
async fn tr_routes() -> serde_json::Value {
    crate::modules::clip::routes()
}

#[tauri::command]
fn calendar_shift(state: State<'_, AtollState>, delta: i32) -> Result<(), String> {
    crate::modules::calendar::shift(delta);
    state.registry.refresh("calendar");
    Ok(())
}

#[tauri::command]
fn calendar_reset(state: State<'_, AtollState>) -> Result<(), String> {
    crate::modules::calendar::reset();
    state.registry.refresh("calendar");
    Ok(())
}

/// 和风天气：测试连接（用当前已保存的配置 + 本机私钥，私钥不过前端）
#[tauri::command]
async fn qweather_test(state: State<'_, AtollState>) -> Result<serde_json::Value, String> {
    let wx = state
        .cfg
        .lock()
        .map_err(|_| "配置锁坏了".to_string())?
        .weather
        .clone();
    tauri::async_runtime::spawn_blocking(move || crate::modules::weather::test_connection(&wx))
        .await
        .map_err(|e| e.to_string())?
}

/// 和风天气：今日调用量 / 限流保护状态（设置页展示）
#[tauri::command]
fn weather_quota() -> serde_json::Value {
    crate::modules::weather::quota_info()
}

/// 设置页手动刷新天气：60 秒防抖冷却，避免误连点白耗额度
#[tauri::command]
fn weather_refresh(state: State<'_, AtollState>) -> Result<String, String> {
    crate::modules::weather::manual_refresh_guard()?;
    state.registry.refresh("weather");
    Ok("已触发天气刷新（缓存未过期不会重复请求）".into())
}

// ── 额度引擎（§4）─────────────────────────────────────────────────────────────

/// 设置页：列出本机已装 / 上岛的 Agent 及其可接入方式（Key / 登录）
#[tauri::command]
fn quota_providers(state: State<'_, AtollState>) -> serde_json::Value {
    let added = state
        .cfg
        .lock()
        .map(|c| c.agents.added.clone())
        .unwrap_or_default();
    crate::modules::quota::providers_value(&added)
}

/// 保存 / 删除 API Key（provider 仅 openrouter / deepseek / siliconflow；空串删除）
#[tauri::command]
fn quota_set_key(
    state: State<'_, AtollState>,
    provider: String,
    key: String,
) -> Result<serde_json::Value, String> {
    crate::modules::quota::set_key_command(&provider, &key)?;
    state.registry.refresh("quota");
    Ok(serde_json::json!({ "ok": true }))
}

/// 打开官方登录窗（Claude / ChatGPT / Cursor），收割 cookie 前由用户在页内登录
#[tauri::command]
fn quota_connect(handle: tauri::AppHandle, app: String) -> Result<serde_json::Value, String> {
    crate::modules::quota::connect(&handle, &app)
}

/// 收割登录窗 cookie 落盘、关窗、刷新额度
#[tauri::command]
fn quota_finish_connect(
    handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    app: String,
) -> Result<serde_json::Value, String> {
    crate::modules::quota::finish_connect(&handle, &app)?;
    state.registry.refresh("quota");
    Ok(serde_json::json!({ "ok": true }))
}

/// 断开某个 provider：清 Key 或清登录会话
#[tauri::command]
fn quota_disconnect(
    state: State<'_, AtollState>,
    provider: String,
) -> Result<serde_json::Value, String> {
    crate::modules::quota::disconnect(&provider)?;
    state.registry.refresh("quota");
    Ok(serde_json::json!({ "ok": true }))
}

#[tauri::command]
fn quota_refresh(state: State<'_, AtollState>) -> Result<(), String> {
    crate::modules::quota::accounts::cache_clear();
    state.registry.refresh("quota");
    Ok(())
}

/// 和风天气：GeoAPI 城市搜索
#[tauri::command]
async fn qweather_search(
    state: State<'_, AtollState>,
    q: String,
) -> Result<serde_json::Value, String> {
    let wx = state
        .cfg
        .lock()
        .map_err(|_| "配置锁坏了".to_string())?
        .weather
        .clone();
    tauri::async_runtime::spawn_blocking(move || crate::modules::weather::geo_search(&wx, &q))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn set_window_zoom(window: tauri::WebviewWindow, scale: f64) -> Result<(), String> {
    let s = if scale.is_finite() {
        scale.clamp(0.7, 1.5)
    } else {
        1.0
    };
    window.set_zoom(s).map_err(|e| e.to_string())
}

#[tauri::command]
fn qweather_key_status() -> serde_json::Value {
    let p = engine::paths::qweather_key_file();
    serde_json::json!({ "exists": p.exists(), "path": p.display().to_string() })
}

#[tauri::command]
fn dbg_log(msg: String) {
    if debug_enabled() {
        log_line(&format!("[ui] {msg}"));
    }
}

fn debug_enabled() -> bool {
    cfg!(debug_assertions) || std::env::var_os("ATOLL_DEBUG").is_some()
}

static LOG_LOCK: Mutex<()> = Mutex::new(());
const LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;

pub fn log_line(msg: &str) {
    use std::io::Write;
    let _g = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = crate::engine::paths::log_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(m) = std::fs::metadata(&path) {
        if m.len() > LOG_MAX_BYTES {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
    }
    let t = crate::engine::clock::now();
    let ts = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.year, t.month, t.day, t.hour, t.minute, t.second, t.millis
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{ts} {msg}");
    }
}

/// 光标是否还在岛里（屏幕坐标判定，不信 DOM 的 pointerleave）
#[tauri::command]
fn cursor_inside(window: tauri::WebviewWindow) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

        let raw = match window.hwnd() {
            Ok(h) => h,
            Err(_) => return false,
        };
        let hwnd = windows::Win32::Foundation::HWND(raw.0 as isize as *mut core::ffi::c_void);

        let mut pt = POINT::default();
        let mut rc = RECT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rc).is_err() {
                log_line("[cursor] GetCursorPos/GetWindowRect 失败");
                return false;
            }
        }
        let inside = pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
        if debug_enabled() {
            log_line(&format!(
                "[cursor] pt=({},{}) rect=({},{})-({},{}) inside={inside}",
                pt.x, pt.y, rc.left, rc.top, rc.right, rc.bottom
            ));
        }
        inside
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}

#[cfg(windows)]
pub(crate) fn apply_no_activate(win: &tauri::WebviewWindow) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    let raw = win.hwnd().map_err(|e| e.to_string())?;
    let hwnd = HWND(raw.0 as isize as *mut core::ffi::c_void);

    unsafe {
        let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        // 去掉 APPWINDOW（否则任务栏仍会冒出图标），补上 TOOLWINDOW + NOACTIVATE
        let next = (cur & !(WS_EX_APPWINDOW.0 as isize))
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOOLWINDOW.0 as isize);
        if next != cur {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    Ok(())
}

// ───────────────────────────── 全屏避让 ─────────────────────────────

/// 前台窗口是否是一个"全屏应用/游戏"（覆盖了所在显示器的整个矩形）。
#[cfg(windows)]
fn detect_fullscreen() -> bool {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    if std::env::var_os("ATOLL_DISABLE_FULLSCREEN").is_some() {
        return false;
    }

    unsafe {
        let hwnd: HWND = match GetForegroundWindow() {
            h if h.0.is_null() => return false,
            h => h,
        };
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        // 自己进程的窗口不算
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        // 桌面 / 任务栏 / 开始菜单不算
        let mut cls = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut cls);
        let cls = String::from_utf16_lossy(&cls[..n as usize]);
        if matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow" | "ApplicationManager_DesktopShellWindow"
        ) {
            return false;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return false;
        }
        let hm = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let tol = 3;
        rc.left <= m.left + tol
            && rc.top <= m.top + tol
            && rc.right >= m.right - tol
            && rc.bottom >= m.bottom - tol
    }
}

#[cfg(not(windows))]
fn detect_fullscreen() -> bool {
    false
}

/// 全屏监听线程：进入全屏（游戏/放映）自动隐藏岛并停用悬停；退出后恢复。
fn spawn_fullscreen_watcher(app: tauri::AppHandle, cfg: modules::CfgHandle) {
    std::thread::Builder::new()
        .name("atoll-fullscreen-watch".into())
        .spawn(move || {
            let mut hidden_by_us = false;
            let mut last_fs = false;
            let mut last_avoid = true;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(700));
                let avoid = cfg
                    .lock()
                    .map(|c| c.ui.fullscreen_avoid)
                    .unwrap_or(true);
                let fs = detect_fullscreen();
                FULLSCREEN.store(fs, Ordering::Relaxed);

                if fs != last_fs || avoid != last_avoid {
                    last_fs = fs;
                    last_avoid = avoid;
                    let _ = app.emit(
                        "atoll://fullscreen",
                        serde_json::json!({ "on": fs, "avoided": fs && avoid }),
                    );
                    if fs && avoid {
                        log_line("[fullscreen] 检测到全屏应用/游戏 → 自动隐藏岛、停用边缘悬停");
                    } else if !fs {
                        log_line("[fullscreen] 已退出全屏 → 恢复岛");
                    }
                }

                let Some(win) = app.get_webview_window("atoll") else {
                    continue;
                };
                if fs && avoid {
                    if !hidden_by_us && win.is_visible().unwrap_or(false) {
                        let _ = win.hide();
                        hidden_by_us = true;
                    }
                } else if hidden_by_us {
                    let _ = win.show();
                    let _ = win.set_always_on_top(true);
                    let _ = reposition_atoll(&app);
                    hidden_by_us = false;
                }
            }
        })
        .ok();
}

// ───────────────────────────── 开机自启（HKCU Run）─────────────────────────────

#[cfg(windows)]
fn autostart_get() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val: Vec<u16> = "Atoll\0".encode_utf16().collect();
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    rc == ERROR_SUCCESS
}

#[cfg(windows)]
fn autostart_set(on: bool) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };

    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val: Vec<u16> = "Atoll\0".encode_utf16().collect();
    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("打开 Run 注册表项失败：{}", rc.0));
        }
        let result = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * 2;
            let rc = RegSetValueExW(
                hkey,
                PCWSTR(val.as_ptr()),
                0,
                REG_SZ,
                Some(std::slice::from_raw_parts(wide.as_ptr() as *const u8, bytes)),
            );
            if rc == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("写 Run 注册表失败：{}", rc.0))
            }
        } else {
            let rc = RegDeleteValueW(hkey, PCWSTR(val.as_ptr()));
            if rc == ERROR_SUCCESS || rc.0 == 2 {
                Ok(())
            } else {
                Err(format!("删 Run 注册表失败：{}", rc.0))
            }
        };
        let _ = RegCloseKey(hkey);
        result
    }
}

#[cfg(not(windows))]
fn autostart_get() -> bool {
    false
}

#[cfg(not(windows))]
fn autostart_set(_on: bool) -> Result<(), String> {
    Ok(())
}

// ───────────────────────────── 版本检查与一键热更新 ─────────────────────────────

#[tauri::command]
fn update_check(
    state: State<'_, AtollState>,
    url: Option<String>,
) -> Result<serde_json::Value, String> {
    let manifest = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => {
            let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            cfg.updates.manifest_url.clone()
        }
    };
    engine::update::check(&manifest)
}

#[tauri::command]
async fn update_apply(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    url: Option<String>,
) -> Result<String, String> {
    let manifest = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => {
            let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            cfg.updates.manifest_url.clone()
        }
    };
    let msg = tauri::async_runtime::spawn_blocking(move || engine::update::download_and_launch(&manifest))
        .await
        .map_err(|e| e.to_string())??;
    // 安装包已静默拉起：稍等片刻让安装进程接管，然后优雅退出自己
    if msg.starts_with("已下载并校验") {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            std::thread::sleep(std::time::Duration::from_millis(900));
            shutdown(&app2);
        });
    }
    Ok(msg)
}

// ───────────────────────────── 首次启动引导 ─────────────────────────────

#[tauri::command]
async fn onboarding_open(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::onboarding::open(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn onboarding_close(app: tauri::AppHandle) {
    crate::modules::onboarding::close(&app);
}

/// 扫描本机已安装 / 正在运行的 Agent，给引导页第一步展示
#[tauri::command]
fn onboarding_scan() -> Vec<serde_json::Value> {
    let srcs = engine::icon::known();
    let mut keys: Vec<String> = Vec::new();
    for s in &srcs {
        for k in s.process_keys() {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    }
    let probes = engine::activate::probe_apps(&keys);
    srcs.iter()
        .map(|s| {
            let probe = {
                let mut merged = engine::activate::Probe::default();
                for key in s.process_keys() {
                    if let Some(p) = probes.get(&key) {
                        merged.running |= p.running;
                        if merged.window.is_none() {
                            merged.window = p.window.clone();
                        }
                    }
                }
                merged
            };
            let exe_ok = s
                .exe
                .as_ref()
                .map(|p| std::path::Path::new(p).is_file())
                .unwrap_or(false);
            let pkg_ok = s
                .package_dir
                .as_ref()
                .map(|p| std::path::Path::new(p).is_dir())
                .unwrap_or(false);
            let path = s.exe.clone().unwrap_or_default();
            serde_json::json!({
                "app": s.app,
                "letter": s.letter,
                "found": exe_ok || pkg_ok || probe.running,
                "running": probe.running,
                "path": path,
            })
        })
        .collect()
}

/// 完成引导：写城市坐标 / 停靠边 / 开机自启，标记 onboarding_done
#[tauri::command]
fn onboarding_finish(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    city: String,
    lat: f64,
    lon: f64,
    edge: String,
    autostart: bool,
) -> Result<(), String> {
    let edge = normalize_edge(&edge);
    {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        cfg.window.edge = edge;
        cfg.window.anchor = 0.5;
        cfg.window.monitor = None;
        if city.trim().is_empty() {
            return Err("请选择一个城市".into());
        }
        cfg.weather.place = city.trim().to_string();
        if lat.is_finite() && lon.is_finite() {
            cfg.weather.lat = lat;
            cfg.weather.lon = lon;
        }
        cfg.ui.autostart = autostart;
        if let Err(e) = autostart_set(autostart) {
            log_line(&format!("[onboarding] 开机自启设置失败：{e}"));
        }
        cfg.ui.autostart = autostart_get();
        cfg.ui.onboarding_done = true;
        cfg.save()?;
    }
    if let Some(win) = app.get_webview_window("atoll") {
        let _ = reposition_atoll_window(&win, &config_snapshot().unwrap_or_default());
    }
    state.registry.refresh("weather");
    state.registry.refresh("calendar");
    let _ = app.emit("atoll://cfg-changed", ());
    crate::modules::onboarding::close(&app);
    Ok(())
}

// ───────────────────────────── 热键 ─────────────────────────────

fn setup_hotkeys(app: &tauri::AppHandle, cfg: &Config) {
    let clip_key = cfg.clip.hotkey.clone();
    let app_clip = app.clone();
    match engine::hotkey::setup(&clip_key, move || {
        let h = app_clip.clone();
        let _ = h.emit_to(
            tauri::EventTarget::webview_window("atoll"),
            "atoll://hotkey",
            "clip",
        );
        if let Err(e) = crate::modules::clip::begin(&h) {
            log_line(&format!("[hotkey] 开框选失败 {e}"));
        }
    }) {
        Ok(b) => log_line(&format!(
            "[hotkey] 注册成功 {}（mods={:#x} vk={:#x}）",
            clip_key, b.modifiers, b.vk
        )),
        Err(e) => {
            log_line(&format!("[hotkey] 注册失败：{e}"));
            eprintln!("[atoll] 热键：{e}");
        }
    }

    let app_search = app.clone();
    let on_search = move || {
        let h = app_search.clone();
        if let Err(e) = crate::modules::search::open(&h, "") {
            log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
        }
    };
    let mut search_key = cfg.search.hotkey.clone();
    let mut search_res = engine::hotkey::setup(&search_key, on_search.clone());
    // Alt+Space 常被输入法 / 桌面助手占用：注册失败时临时回退老热键 Alt+S，保证搜索窗还能叫出来
    if search_res.is_err() && search_key == "Alt+Space" {
        log_line("[hotkey] 搜索窗 Alt+Space 被别的程序占用，临时回退 Alt+S（可在设置里改）");
        search_key = "Alt+S".into();
        search_res = engine::hotkey::setup(&search_key, on_search);
    }
    match search_res {
        Ok(b) => log_line(&format!(
            "[hotkey] 搜索窗 {}（mods={:#x} vk={:#x}）",
            search_key, b.modifiers, b.vk
        )),
        Err(e) => log_line(&format!("[hotkey] 搜索窗注册失败：{e}")),
    }

    // 剪贴板中转站浮层（Alt+V）：列表 + 搜索 + 数字键取前 9 条
    let stash_key = cfg.stash.hotkey.clone();
    let app_stash = app.clone();
    match engine::hotkey::setup(&stash_key, move || {
        let h = app_stash.clone();
        if let Err(e) = crate::modules::stash::open(&h) {
            log_line(&format!("[hotkey] 开中转站浮层失败 {e}"));
        }
    }) {
        Ok(b) => log_line(&format!(
            "[hotkey] 中转站 {}（mods={:#x} vk={:#x}）",
            stash_key, b.modifiers, b.vk
        )),
        Err(e) => log_line(&format!("[hotkey] 中转站注册失败：{e}")),
    }
}

fn main() {
    // 极速 CLI Hook 短路：atoll.exe --hook <agent> 不启 GUI，<15ms 转发完毕即退出
    if let Some(code) = modules::agentbridge::maybe_run_cli_hook() {
        std::process::exit(code);
    }

    // 单实例：第二次双击 exe / 开机自启与手动启动撞车 → 后来的直接退出
    if !acquire_single_instance() {
        return;
    }

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            set_atoll_size,
            drag_atoll,
            snap_atoll,
            set_dock,
            recenter_atoll,
            atoll_rect,
            show_atoll,
            quit_atoll,
            get_config,
            save_config,
            config_path,
            snapshot_all,
            module_catalog,
            set_module_enabled,
            refresh_module,
            cursor_inside,
            focus_app,
            focus_agent_session,
            resolve_agent_approval,
            agent_hooks_status,
            agent_hook_install,
            agent_hook_uninstall,
            agent_hook_test,
            agent_adapters_list,
            agent_adapter_save,
            agent_adapter_delete,
            agent_adapter_test,
            agent_running_apps,
            agent_integration_prompt,
            agent_manage_state,
            agent_add_discovered,
            agent_remove,
            peek_app,
            ack_agent,
            stash_copy,
            stash_copy_plain,
            stash_stored_files,
            stash_pin,
            stash_delete,
            stash_clear,
            stash_add_files,
            stash_ocr,
            stash_thumb,
            stash_open_image,
            stash_query,
            stash_open,
            stash_close,
            clip_ocr,
            clip_to_stash,
            clip_begin,
            clip_grab,
            clip_cancel,
            clipbar_close,
            clip_save_shot,
            clip_shot_path,
            clip_pin,
            clip_pin_close,
            clip_thumb,
            clip_copy_shot,
            clip_translate,
            clip_set_text,
            clip_open_shot,
            clip_open_dir,
            clip_delete_shot,
            calendar_shift,
            calendar_reset,
            search_open,
            search_close,
            search_seed,
            search_query,
            search_hit,
            search_copy_path,
            clip_text,
            prefs_open,
            prefs_close,
            tr_routes,
            set_window_zoom,
            qweather_key_status,
            qweather_test,
            qweather_search,
            weather_quota,
            weather_refresh,
            quota_providers,
            quota_set_key,
            quota_connect,
            quota_finish_connect,
            quota_disconnect,
            quota_refresh,
            onboarding_open,
            onboarding_close,
            onboarding_scan,
            onboarding_finish,
            update_check,
            update_apply,
            dbg_log
        ])
        .setup(|app| {
            let window = app
                .get_webview_window("atoll")
                .expect("window `atoll` 必须在 tauri.conf.json 里声明");

            #[cfg(windows)]
            if let Err(err) = apply_no_activate(&window) {
                eprintln!("[atoll] 设置 WS_EX_NOACTIVATE 失败：{err}");
            }

            let mut cfg_val = Config::load();
            // 注册表是开机自启的唯一事实来源：以系统里的实际值为准
            cfg_val.ui.autostart = autostart_get();
            let cfg = Arc::new(Mutex::new(cfg_val));
            let _ = CFG_GLOBAL.set(cfg.clone());

            let store = Arc::new(Store::new());
            let handle = app.handle().clone();
            let notify: crate::engine::module::Notify = Arc::new(move |snap: Snapshot| {
                if snap.status != crate::engine::snapshot::Status::Ok {
                    log_line(&format!(
                        "[module] {} → {:?} {}",
                        snap.id,
                        snap.status,
                        snap.error.clone().unwrap_or_default()
                    ));
                }
                if let Err(err) = handle.emit_to(
                    tauri::EventTarget::webview_window("atoll"),
                    "atoll://snapshot",
                    &snap,
                ) {
                    eprintln!("[atoll] 推送快照失败 {}：{err}", snap.id);
                }
            });

            let registry = Arc::new(Registry::new(
                modules::build(cfg.clone()),
                store.clone(),
                notify,
            ));
            let cfg_snapshot = {
                let c = cfg.lock().unwrap_or_else(|e| e.into_inner());
                c.clone()
            };
            let reg_for_quota = registry.clone();
            modules::agents::set_on_active_change(Arc::new(move || {
                reg_for_quota.refresh("quota");
            }));
            registry.start_configured(&cfg_snapshot.modules);

            app.manage(AtollState {
                registry,
                store,
                cfg: cfg.clone(),
            });

            // 按配置的停靠边/锚点精确落位（隐藏状态下先摆好，前端量完尺寸再细调）
            let _ = reposition_atoll_window(&window, &cfg_snapshot);

            if let Err(err) = tray::setup(app.handle()) {
                eprintln!("[atoll] 托盘创建失败：{err}");
                log_line(&format!("[tray] 创建失败 {err}"));
            }

            setup_hotkeys(app.handle(), &cfg_snapshot);

            // 后台加固线程
            tray::spawn_theme_watcher(app.handle().clone());
            // Agent 状态桥接本地端口（127.0.0.1:17850）
            modules::agentbridge::spawn(app.handle().clone());
            spawn_fullscreen_watcher(app.handle().clone(), cfg.clone());

            // 新机器首次启动自动弹出引导（完成过就不再弹）
            if !cfg_snapshot.ui.onboarding_done {
                if let Err(e) = modules::onboarding::open(app.handle()) {
                    log_line(&format!("[onboarding] 打开失败：{e}"));
                }
            }

            log_line(&format!(
                "[boot] Atoll v{} 启动 edge={} anchor={:.3}",
                env!("CARGO_PKG_VERSION"),
                cfg_snapshot.window.edge,
                cfg_snapshot.window.anchor
            ));

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Atoll 失败");
}
