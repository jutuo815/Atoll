// 托盘：岛没有任务栏按钮（WS_EX_TOOLWINDOW），所以「怎么退出」「怎么叫回来」
// 只能挂在托盘上。左键点托盘 = 显示/隐藏，右键 = 菜单（设置 / 退出）。
//
// 图标用 Atoll 图标包里的**细环版**（不带方块底，托盘上只有 16~32px，
// 方块底会糊成一坨）。包给了白环和深环两套：任务栏是深色就上白环，
// 浅色任务栏上深环，所以启动时按系统主题挑一份（编译期 embed，不依赖运行目录）。

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

/// 编译期嵌进来的两套托盘图（RGBA，交给 tray 用）
const TRAY_DARK_PNG: &[u8] = include_bytes!("../icons/tray-dark.png");
const TRAY_WHITE_PNG: &[u8] = include_bytes!("../icons/tray-white.png");

/// 系统任务栏是不是深色（HKCU\...\Themes\Personalize\SystemUsesLightTheme）。
/// 读不到就当深色——Windows 默认就是深色任务栏。
#[cfg(windows)]
fn taskbar_is_dark() -> bool {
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

#[cfg(not(windows))]
fn taskbar_is_dark() -> bool {
    true
}

/// 把包里的 64px 图按 32px 抽点（托盘只显示 16~32，直接给 64 会糊）
fn tray_image(png: &'static [u8]) -> tauri::Result<tauri::image::Image<'static>> {
    let decoder = png::Decoder::new(png);
    let mut reader = decoder
        .read_info()
        .map_err(|e| tauri::Error::AssetNotFound(format!("内嵌图标解不开：{e}")))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| tauri::Error::AssetNotFound(format!("内嵌图标读不出像素：{e}")))?;
    buf.truncate(info.buffer_size());

    // 托盘只显示 16~32px，直接给 256 会让 Windows 自己抽点，糊；先按 32 缩一次
    let (w, h) = (info.width, info.height);
    let side = 32u32;
    let mut small = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let sx = x * w / side;
            let sy = y * h / side;
            let i = ((sy * w + sx) * 4) as usize;
            small.extend_from_slice(&buf[i..i + 4]);
        }
    }

    Ok(tauri::image::Image::new_owned(small, side, side))
}

fn toggle_window(app: &AppHandle) {
    let Some(win) = app.get_webview_window("atoll") else {
        return;
    };
    match win.is_visible() {
        Ok(true) => {
            let _ = win.hide();
        }
        _ => {
            let _ = win.show();
            let _ = win.set_always_on_top(true);
        }
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let toggle = MenuItemBuilder::with_id("toggle", "显示 / 隐藏").build(app)?;
    let prefs = MenuItemBuilder::with_id("prefs", "设置…").build(app)?;
    let quit = MenuItemBuilder::with_id("quit", "退出").build(app)?;
    let menu = MenuBuilder::new(app)
        .items(&[&toggle, &prefs, &quit])
        .build()?;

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
            "quit" => app.exit(0),
            "toggle" => toggle_window(app),
            "prefs" => {
                let _ = app.emit_to(
                    tauri::EventTarget::webview_window("atoll"),
                    "atoll://goto",
                    "prefs",
                );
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
