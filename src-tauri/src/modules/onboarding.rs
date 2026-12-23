// 首次启动引导（Onboarding）：新机器 30 秒完成
//   · 自动扫描已安装 / 正在运行的 Agent
//   · 一步选城市（天气）与停靠边（顶边 / 左边 / 右边）
//   · 一键开开机自启
// 窗口只在 ui.onboarding_done=false 时首次自动弹出；设置里也可以重新打开。

pub fn open(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
    if let Some(w) = app.get_webview_window("onboarding") {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let win = WebviewWindowBuilder::new(app, "onboarding", WebviewUrl::App("onboarding.html".into()))
        .title("欢迎使用 Atoll · 30 秒完成设置")
        .inner_size(640.0, 580.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .center()
        .focused(true)
        .visible(true)
        .build()
        .map_err(|e| format!("开引导窗口失败：{e}"))?;
    let _ = win.set_focus();
    Ok(())
}

pub fn close(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("onboarding") {
        let _ = w.close();
    }
}