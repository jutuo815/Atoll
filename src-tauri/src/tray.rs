// 托盘：岛没有任务栏按钮（skipTaskbar + WS_EX_TOOLWINDOW），所以「怎么退出」「怎么叫回来」
// 只能挂在托盘上。左键点托盘 = 显示/隐藏，右键 = 菜单（设置 / 退出）。
//
// 图标用 Atoll 图标包里的**细环版**（不带方块底，托盘上只有 16~32px，
// 方块底会糊成一坨）。包给了白环和深环两套：任务栏是深色就上白环，
// 浅色任务栏上深环；启动时挑一份，运行中系统深浅色切换也会实时换。

use std::sync::{Mutex, OnceLock};

use tauri::menu::{MenuBuilder, MenuItem, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Listener, Manager};

use crate::engine::resample::resize_rgba;

/// 编译期嵌进来的两套托盘图（256px 透明 RGBA PNG，交给 tray 前用 Lanczos 缩到 32px）
const TRAY_DARK_PNG: &[u8] = include_bytes!("../icons/tray-dark.png");
const TRAY_WHITE_PNG: &[u8] = include_bytes!("../icons/tray-white.png");

/// 当前系统任务栏是不是深色（HKCU\...\Themes\Personalize\SystemUsesLightTheme）。
/// 读不到就当深色——Windows 默认就是深色任务栏。
#[cfg(windows)]
pub fn taskbar_is_dark() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let val: Vec<u16> = "SystemUsesLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if rc != ERROR_SUCCESS {
        return true;
    }
    data == 0
}

#[cfg(target_os = "macos")]
pub fn taskbar_is_dark() -> bool {
    std::process::Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_ascii_lowercase().contains("dark"))
        .unwrap_or(false)
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn taskbar_is_dark() -> bool {
    true
}

fn decode_png(png: &'static [u8]) -> tauri::Result<(Vec<u8>, u32, u32)> {
    let decoder = png::Decoder::new(png);
    let mut reader = decoder
        .read_info()
        .map_err(|e| tauri::Error::AssetNotFound(format!("内嵌图标解不开：{e}")))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| tauri::Error::AssetNotFound(format!("内嵌图标读不出像素：{e}")))?;
    buf.truncate(info.buffer_size());
    Ok((buf, info.width, info.height))
}

/// 把包里的图用 Lanczos3 缩到托盘尺寸（32px），边缘不再锯齿发糊
pub fn tray_image(png: &'static [u8]) -> tauri::Result<tauri::image::Image<'static>> {
    let (buf, w, h) = decode_png(png)?;
    let side = 32u32;
    let small = resize_rgba(&buf, w, h, side, side);
    Ok(tauri::image::Image::new_owned(small, side, side))
}

/// 按当前系统深浅色刷新托盘图标（系统主题切换线程会反复调它）
pub fn refresh_icon(app: &AppHandle) -> bool {
    let Some(tray) = app.tray_by_id("atoll-tray") else {
        return false;
    };
    let png = if taskbar_is_dark() {
        TRAY_WHITE_PNG
    } else {
        TRAY_DARK_PNG
    };
    match tray_image(png) {
        Ok(img) => tray.set_icon(Some(img)).is_ok(),
        Err(_) => false,
    }
}

/// 暂停 / 恢复菜单项句柄：文案随暂停状态刷新（热键 / 托盘 / cfg-changed 都会走 refresh_pause_item）。
static PAUSE_ITEM: OnceLock<MenuItem<tauri::Wry>> = OnceLock::new();

fn pause_label(paused: bool) -> &'static str {
    if paused {
        "恢复 Island"
    } else {
        "暂停 Island"
    }
}

/// 按当前暂停状态刷新暂停菜单项文案（未绑定句柄时静默忽略）。
pub fn refresh_pause_item(_app: &AppHandle) {
    let Some(item) = PAUSE_ITEM.get() else {
        return;
    };
    if let Err(e) = item.set_text(pause_label(crate::host::paused_now())) {
        crate::log_line(&format!("[tray] 刷新暂停菜单项失败：{e}"));
    }
}

fn toggle_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window("atoll") else {
        return;
    };
    if crate::is_fullscreen_now()
        && crate::config_snapshot()
            .map(|c| c.ui.fullscreen_avoid.blocks_hover())
            .unwrap_or(true)
    {
        // 全屏应用 / 游戏里不打扰：托盘点了也不抢焦点
        crate::log_line("[tray] 全屏避让中，忽略显示/隐藏");
        return;
    }
    match win.is_visible() {
        Ok(true) => {
            if let Err(e) = win.hide() {
                crate::log_line(&format!("[tray] 隐藏窗口失败：{e}"));
            }
        }
        _ => {
            if let Err(e) = win.show() {
                crate::log_line(&format!("[tray] 显示窗口失败：{e}"));
            }
            if let Err(e) = win.set_always_on_top(true) {
                crate::log_line(&format!("[tray] 置顶失败：{e}"));
            }
            if let Err(e) = crate::reposition_atoll(app) {
                crate::log_line(&format!("[tray] 落位失败：{e}"));
            }
        }
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let toggle = MenuItemBuilder::with_id("toggle", "显示 / 隐藏").build(app)?;
    let pause = MenuItemBuilder::with_id("pause", pause_label(crate::host::paused_now())).build(app)?;
    let _ = PAUSE_ITEM.set(pause.clone());
    let prefs = MenuItemBuilder::with_id("prefs", "设置…").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "退出").build(app)?;
    let menu = MenuBuilder::new(app)
        .items(&[&toggle, &pause, &prefs, &quit])
        .build()?;

    // 配置变更（含热键暂停 / 导入重置）后同步刷新暂停菜单项文案
    let app_listen = app.clone();
    app.listen("atoll://cfg-changed", move |_| refresh_pause_item(&app_listen));

    TrayIconBuilder::with_id("atoll-tray")
        .icon(tray_image(if taskbar_is_dark() {
            TRAY_WHITE_PNG
        } else {
            TRAY_DARK_PNG
        })?)
        .tooltip("Atoll · 只展示不派活")
        .menu(&menu)
        // 左键自己处理（显示/隐藏），右键才弹菜单
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "quit" => crate::request_shutdown(app),
            "toggle" => toggle_window(app),
            "pause" => match crate::host::set_paused(!crate::host::paused_now()) {
                Ok(_) => refresh_pause_item(app),
                Err(e) => crate::log_line(&format!("[tray] 切换暂停失败：{e}")),
            },
            "prefs" => {
                // 设置是独立窗口（可激活、能打字），不再往面板里跳页
                if let Err(e) = crate::open_prefs(app) {
                    crate::log_line(&format!("[prefs] {e}"));
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_window(tray.app_handle());
            }
        })
        .build(app)?;

    crate::log_line("[tray] 已创建（左键显示/隐藏，右键菜单）");
    Ok(())
}

/// 系统深浅色监听线程：每 2 秒看一次 SystemUsesLightTheme，变了就换托盘图标 + 通知前端
pub fn spawn_theme_watcher(app: AppHandle) {
    static LAST: Mutex<Option<bool>> = Mutex::new(None);
    std::thread::Builder::new()
        .name("atoll-theme-watch".into())
        .spawn(move || {
            let mut last = taskbar_is_dark();
            if let Ok(mut slot) = LAST.lock() {
                *slot = Some(last);
            }
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let now = taskbar_is_dark();
                if now != last {
                    last = now;
                    refresh_icon(&app);
                    crate::log_line(&format!(
                        "[theme] 系统任务栏切到{}，托盘图标已联动",
                        if now { "深色" } else { "浅色" }
                    ));
                    crate::host::log_emit_err("system-theme", tauri::Emitter::emit(&app, "atoll://system-theme", now));
                }
            }
        })
        .ok();
}