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
use crate::engine::window_pos::{anchor_for, clamp_origin, dock_position, pick_edge, Work};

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
) -> Result<RectOut, String> {
    let width = width.max(40.0);
    let height = height.max(24.0);
    window
        .set_size(LogicalSize::new(width, height))
        .map_err(|e| e.to_string())?;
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

/// 拖拽中：每帧把光标位置换算成窗口位置（夹在工作区内），并按 48px 迟滞算"松手会吸到哪条边"。
/// 不落盘；松手时由 `snap_atoll` 落盘 + 精确吸附。
#[tauri::command]
fn drag_atoll(
    window: tauri::WebviewWindow,
    cursor_x: f64,
    cursor_y: f64,
    grab_dx: f64,
    grab_dy: f64,
    cur_edge: Option<String>,
) -> Result<DragOut, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let work = work_at_physical(&window, cursor_physical());
    let (nx, ny) = clamp_origin(
        cursor_x - grab_dx,
        cursor_y - grab_dy,
        size.width,
        size.height,
        &work,
    );
    window
        .set_position(LogicalPosition::new(nx, ny))
        .map_err(|e| e.to_string())?;
    let edge = pick_edge(cursor_x, cursor_y, &work, cur_edge.as_deref());
    let anchor = anchor_for(&edge, (nx, ny), size.width, size.height, &work);
    Ok(DragOut {
        x: nx,
        y: ny,
        edge,
        anchor,
    })
}

/// 松手：必然吸附到最近的一条边（带迟滞），写回配置并精确贴边。
#[tauri::command]
fn snap_atoll(
    window: tauri::WebviewWindow,
    state: State<'_, AtollState>,
    cursor_x: f64,
    cursor_y: f64,
    grab_dx: f64,
    grab_dy: f64,
    cur_edge: Option<String>,
) -> Result<RectOut, String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let phys = cursor_physical();
    let work = work_at_physical(&window, phys);
    let (ox, oy) = clamp_origin(
        cursor_x - grab_dx,
        cursor_y - grab_dy,
        size.width,
        size.height,
        &work,
    );
    let edge = pick_edge(cursor_x, cursor_y, &work, cur_edge.as_deref());
    let anchor = anchor_for(&edge, (ox, oy), size.width, size.height, &work);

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

#[tauri::command]
fn focus_app(app: String) -> Result<String, String> {
    crate::engine::activate::focus_app(&app)
}

#[tauri::command]
fn peek_app(app: String) -> Result<String, String> {
    crate::engine::activate::peek_app(&app)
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
    match crate::engine::activate::focus_app(&app) {
        Ok(msg) => Ok(format!("已处理 · {msg}")),
        Err(e) => Ok(format!("已处理 · 窗口没提起来：{e}")),
    }
}

#[tauri::command]
fn clip_copy(state: State<'_, AtollState>, seq: u32) -> Result<String, String> {
    let msg = crate::modules::clipboard::copy_back(seq)?;
    state.registry.refresh("tray");
    Ok(msg)
}

#[tauri::command]
async fn clip_begin(app: tauri::AppHandle) -> Result<(), String> {
    crate::modules::clip::begin(&app)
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
    crate::modules::clipboard::set_text(&path)?;
    Ok("路径已复制".into())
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
async fn prefs_open(app: tauri::AppHandle) -> Result<(), String> {
    open_prefs(&app)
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

    let search_key = cfg.search.hotkey.clone();
    let app_search = app.clone();
    match engine::hotkey::setup(&search_key, move || {
        let h = app_search.clone();
        if let Err(e) = crate::modules::search::open(&h, "") {
            log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
        }
    }) {
        Ok(b) => log_line(&format!(
            "[hotkey] 搜索窗 {}（mods={:#x} vk={:#x}）",
            search_key, b.modifiers, b.vk
        )),
        Err(e) => log_line(&format!("[hotkey] 搜索窗注册失败：{e}")),
    }
}

fn main() {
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
            peek_app,
            ack_agent,
            clip_copy,
            clip_begin,
            clip_grab,
            clip_cancel,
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
            spawn_fullscreen_watcher(app.handle().clone(), cfg.clone());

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
