// 托盘：岛没有任务栏按钮（WS_EX_TOOLWINDOW），所以「怎么退出」「怎么叫回来」
// 只能挂在托盘上。左键点托盘 = 显示/隐藏，右键 = 菜单（设置 / 退出）。
//
// 图标直接用构建里那份 icon-256.png（编译期 embed，不依赖运行目录）：
// 托盘只要 16/32，缩下去看没问题，颜色和安装包里一致。

use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

/// 编译期嵌进来的应用图标（RGBA，交给 tray 用）
fn tray_image() -> tauri::Result<tauri::image::Image<'static>> {
    const PNG: &[u8] = include_bytes!("../icons/icon-256.png");

    let decoder = png::Decoder::new(PNG);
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
        .icon(tray_image()?)
        .tooltip("纯展示岛 · 只展示不派活")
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
