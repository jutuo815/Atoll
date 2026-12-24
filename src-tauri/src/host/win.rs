//! 岛窗口几何 / 显隐 / 全屏避让域：落位、拖拽、吸附、显隐、缩放、全屏监听线程。

use serde::Serialize;

use tauri::{Emitter, LogicalPosition, LogicalSize, Manager, State};

use crate::engine::config::normalize_edge;
use crate::engine::window_pos::{dock_position, rail_position, Work};
#[cfg(windows)]
use crate::host::debug_enabled;
use crate::host::{
    config_snapshot, is_fullscreen_now, log_emit_err, log_line, set_fullscreen, AtollState,
};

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
        // 有意忽略：取不到光标坐标时退回原点，几何计算仍可完成。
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
pub(crate) fn reposition_atoll_window(
    window: &tauri::WebviewWindow,
    cfg: &crate::engine::config::Config,
) -> Result<RectOut, String> {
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
    {
        // 有意忽略：样式重钉失败不影响本次落位，下一次落位还会再试。
        let _ = apply_no_activate(window);
    }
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
pub fn set_atoll_size(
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
        {
            // 有意忽略：样式重钉失败不影响本次落位。
            let _ = apply_no_activate(&window);
        }
        return current_rect(&window, &e, a);
    }
    let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?.clone();
    reposition_atoll_window(&window, &cfg)
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DragOut {
    x: f64,
    y: f64,
    edge: String,
    anchor: f64,
}

/// 拖拽中：每一帧都走滑轨（贴着最近的一条边滑动，绝不悬空）。
/// 光标位置 → pick_edge（带迟滞）→ 沿边归一化 anchor → dock_position → set_position。
/// 不落盘；松手时由 `snap_atoll` 写回配置。
#[tauri::command]
pub fn drag_atoll(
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
pub fn snap_atoll(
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
    log_emit_err(
        "snap cfg-changed",
        window.app_handle().emit("atoll://cfg-changed", ()),
    );
    Ok(out)
}

/// 设置里「停靠位置」：直接切边（top 时锚点回正到 0.5，竖排边时上下居中）
#[tauri::command]
pub fn set_dock(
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
    log_emit_err(
        "set_dock cfg-changed",
        window.app_handle().emit("atoll://cfg-changed", ()),
    );
    Ok(out)
}

/// 一键复位：回到主屏顶边正中
#[tauri::command]
pub fn recenter_atoll(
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
    log_emit_err(
        "recenter cfg-changed",
        window.app_handle().emit("atoll://cfg-changed", ()),
    );
    Ok(out)
}

/// 岛当前在哪（逻辑像素）+ 当前尺寸 + 停靠边/锚点。拖拽用它当原点。
#[tauri::command]
pub fn atoll_rect(window: tauri::WebviewWindow, state: State<'_, AtollState>) -> Result<RectOut, String> {
    let (edge, anchor) = {
        let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (normalize_edge(&cfg.window.edge), cfg.window.anchor)
    };
    current_rect(&window, &edge, anchor)
}

#[tauri::command]
pub fn show_atoll(window: tauri::WebviewWindow, state: State<'_, AtollState>) -> Result<(), String> {
    if is_fullscreen_now()
        && state
            .cfg
            .lock()
            .map(|c| c.ui.fullscreen_avoid.blocks_hover())
            .unwrap_or(true)
    {
        return Ok(());
    }
    window.show().map_err(|e| e.to_string())?;
    window
        .set_always_on_top(true)
        .map_err(|e| e.to_string())?;
    if let Err(e) = reposition_atoll_window(&window, &config_snapshot().unwrap_or_default()) {
        log_line(&format!("[window] 落位失败：{e}"));
    }
    Ok(())
}

#[tauri::command]
pub fn set_window_zoom(window: tauri::WebviewWindow, scale: f64) -> Result<(), String> {
    let s = if scale.is_finite() {
        scale.clamp(0.7, 1.5)
    } else {
        1.0
    };
    window.set_zoom(s).map_err(|e| e.to_string())
}

/// 光标是否还在岛里（屏幕坐标判定，不信 DOM 的 pointerleave）
#[tauri::command]
pub fn cursor_inside(window: tauri::WebviewWindow) -> bool {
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
        // 有意忽略：非 Windows 平台没有光标坐标判定，恒为 false。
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
            // 有意忽略：样式刷新失败不影响窗口本身，下次落位会再钉。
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

#[cfg(not(windows))]
pub(crate) fn apply_no_activate(_win: &tauri::WebviewWindow) -> Result<(), String> {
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
pub fn spawn_fullscreen_watcher(app: tauri::AppHandle, cfg: crate::modules::CfgHandle) {
    std::thread::Builder::new()
        .name("atoll-fullscreen-watch".into())
        .spawn(move || {
            let mut hidden_by_us = false;
            let mut last_fs = false;
            let mut last_avoid = crate::engine::config::FullscreenMode::Hide;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(700));
                let avoid = cfg
                    .lock()
                    .map(|c| c.ui.fullscreen_avoid)
                    .unwrap_or(crate::engine::config::FullscreenMode::Hide);
                let fs = detect_fullscreen();
                let dropped = fs && avoid.enabled();
                // 只有 hide 档才停用悬停 / 托盘唤出；off 档连信号都不发
                set_fullscreen(fs && avoid.blocks_hover());

                if fs != last_fs || avoid != last_avoid {
                    last_fs = fs;
                    last_avoid = avoid;
                    if avoid.enabled() {
                        log_emit_err(
                            "fullscreen",
                            app.emit(
                                "atoll://fullscreen",
                                serde_json::json!({ "on": fs, "avoided": fs && avoid.blocks_hover() }),
                            ),
                        );
                    }
                    if fs && avoid.blocks_hover() {
                        log_line("[fullscreen] 检测到全屏应用/游戏 → 自动隐藏岛、停用边缘悬停");
                    } else if !fs {
                        log_line("[fullscreen] 已退出全屏 → 恢复岛");
                    }
                }

                let Some(win) = app.get_webview_window("atoll") else {
                    continue;
                };
                if dropped && avoid.blocks_hover() {
                    if !hidden_by_us && win.is_visible().unwrap_or(false) {
                        if let Err(e) = win.hide() {
                            log_line(&format!("[fullscreen] 隐藏岛失败：{e}"));
                        }
                        hidden_by_us = true;
                    }
                } else if hidden_by_us {
                    if let Err(e) = win.show() {
                        log_line(&format!("[fullscreen] 恢复岛失败：{e}"));
                    }
                    if let Err(e) = win.set_always_on_top(true) {
                        log_line(&format!("[fullscreen] 置顶失败：{e}"));
                    }
                    if let Err(e) = reposition_atoll(&app) {
                        log_line(&format!("[fullscreen] 落位失败：{e}"));
                    }
                    hidden_by_us = false;
                }
            }
        })
        .ok();
}
