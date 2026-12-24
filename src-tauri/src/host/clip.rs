//! 截图 / 剪贴板命令域：框选、抓图、识图、译文、截图存中转、剪贴板读写。

use tauri::State;

use crate::host::{AtollState, MODULE_CLIP, MODULE_CLIPBOARD};

/// 截图「提取文字」：Windows.Media.Ocr，结果存索引（本地搜索能搜到）
#[tauri::command]
pub async fn clip_ocr(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let text = tauri::async_runtime::spawn_blocking(move || crate::modules::stash::ocr_shot(&name))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh(MODULE_CLIP);
    Ok(text)
}

/// 截图「存中转」：把 shots 目录里的 PNG 再抄一份进中转站
#[tauri::command]
pub fn clip_to_stash(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let id = crate::modules::stash::add_shot(&name)?;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(format!("已存入中转站（条目 #{id}）"))
}

#[tauri::command]
pub async fn clip_begin(app: tauri::AppHandle) -> Result<(), String> {
    // 建窗必须离开命令线程，否则 WebView2 会停在 about:blank（仿 clip_pin 做法）
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::begin(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn clipbar_close(app: tauri::AppHandle) {
    crate::modules::clip::close_bar(&app);
}

#[tauri::command]
pub fn clip_save_shot(name: String) -> Result<String, String> {
    crate::modules::clip::save_to_pictures(&name)
}

#[tauri::command]
pub fn clip_shot_path(name: String) -> Result<String, String> {
    crate::modules::clip::shot_path(&name)
}

#[tauri::command]
pub async fn clip_pin(app: tauri::AppHandle, name: String) -> Result<String, String> {
    // 建窗必须离开主线程/命令线程，否则 WebView2 会停在 about:blank
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::pin_image(&app, &name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn clip_pin_close(app: tauri::AppHandle) {
    crate::modules::clip::close_pin(&app);
}

#[tauri::command]
pub async fn clip_grab(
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
    state.registry.refresh(MODULE_CLIP);
    Ok(out)
}

#[tauri::command]
pub fn clip_cancel(app: tauri::AppHandle) {
    crate::modules::clip::cancel(&app);
}

#[tauri::command]
pub async fn clip_thumb(name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::thumb(&name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn clip_copy_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = tauri::async_runtime::spawn_blocking(move || crate::modules::clip::copy(&name))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh(MODULE_CLIP);
    Ok(msg)
}

#[tauri::command]
pub async fn clip_translate(name: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::translate(&name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn clip_open_shot(name: String) -> Result<String, String> {
    crate::modules::clip::open_shot(&name)
}

#[tauri::command]
pub fn clip_open_dir() -> Result<String, String> {
    // 优先打开配置的截图目录；未配置时回退模块默认 shots 目录
    let custom = crate::host::config_snapshot()
        .map(|c| c.clip.save_dir.trim().to_string())
        .unwrap_or_default();
    if custom.is_empty() {
        return crate::modules::clip::open_dir();
    }
    let dir = std::path::PathBuf::from(custom);
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    crate::modules::clip::open_path(&dir)
}

#[tauri::command]
pub fn clip_delete_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = crate::modules::clip::delete(&name)?;
    state.registry.refresh(MODULE_CLIP);
    Ok(msg)
}

#[tauri::command]
pub fn clip_set_text(text: String) -> Result<String, String> {
    let n = crate::modules::clipboard::set_text(&text)?;
    Ok(format!("译文已进剪贴板（{n} 字）"))
}

#[tauri::command]
pub fn clip_text() -> Result<String, String> {
    crate::modules::clipboard::current_text()
}

#[tauri::command]
pub fn tr_routes() -> serde_json::Value {
    crate::modules::clip::routes()
}
