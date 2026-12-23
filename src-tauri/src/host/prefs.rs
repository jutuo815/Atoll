//! 设置窗命令域：独立可激活窗口（ui/prefs.html + prefs.js）。

use tauri::{Emitter, LogicalPosition, Manager};

use crate::host::{log_emit_err, log_line};

pub fn open_prefs(app: &tauri::AppHandle) -> Result<(), String> {
    open_prefs_with_url(app, "prefs.html")
}

fn open_prefs_with_url(app: &tauri::AppHandle, url: &str) -> Result<(), String> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    if let Some(win) = app.get_webview_window("prefs") {
        if let Err(e) = win.set_skip_taskbar(false) {
            log_line(&format!("[prefs] 恢复任务栏图标失败：{e}"));
        }
        win.show().map_err(|e| e.to_string())?;
        if let Err(e) = win.set_focus() {
            log_line(&format!("[prefs] 聚焦失败：{e}"));
        }
        log_emit_err(
            "prefs cfg-changed",
            app.emit_to(tauri::EventTarget::webview_window("prefs"), "atoll://cfg-changed", ()),
        );
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "prefs", WebviewUrl::App(url.to_string().into()))
        .title("Atoll 设置")
        .inner_size(680.0, 600.0)
        .min_inner_size(560.0, 480.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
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
        if let Err(e) = win.set_position(LogicalPosition::new(x, y)) {
            log_line(&format!("[prefs] 摆位失败：{e}"));
        }
    }

    win.show().map_err(|e| e.to_string())?;
    if let Err(e) = win.set_focus() {
        log_line(&format!("[prefs] 聚焦失败：{e}"));
    }
    Ok(())
}

/// 页参数编码进 query：只放行 URL unreserved 字符，其余按 UTF-8 百分号编码。
fn encode_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[tauri::command]
pub async fn prefs_open(app: tauri::AppHandle, page: Option<String>) -> Result<(), String> {
    let page = page.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let url = match &page {
        Some(p) => format!("prefs.html?page={}", encode_query(p)),
        None => "prefs.html".to_string(),
    };
    // 建窗必须离开命令线程，否则 WebView2 会停在 about:blank（仿 clip_pin 做法）
    let app2 = app.clone();
    // 已存在的窗口 JS 监听已就绪，走事件；新建的窗口 JS 尚未加载，靠 URL ?page= 直达目标页。
    let existed = tauri::async_runtime::spawn_blocking(move || {
        let existed = app2.get_webview_window("prefs").is_some();
        open_prefs_with_url(&app2, &url).map(|_| existed)
    })
    .await
    .map_err(|e| e.to_string())??;
    if existed {
        if let Some(p) = page {
            log_emit_err(
                "prefs-goto",
                app.emit_to(tauri::EventTarget::webview_window("prefs"), "atoll://prefs-goto", p),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn encode_query_escapes_non_unreserved() {
        assert_eq!(super::encode_query("quota"), "quota");
        assert_eq!(super::encode_query("a b/c"), "a%20b%2Fc");
    }
}

/// 关设置窗只 hide 不销毁：下次开秒出；hide 前把它从任务栏摘掉（任务栏 0 残留）
#[tauri::command]
pub fn prefs_close(app: tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("prefs") {
        if let Err(e) = win.set_skip_taskbar(true) {
            log_line(&format!("[prefs] 摘任务栏失败：{e}"));
        }
        if let Err(e) = win.hide() {
            log_line(&format!("[prefs] 隐藏失败：{e}"));
        }
    }
}
