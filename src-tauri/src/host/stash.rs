//! 中转站（剪贴板历史）命令域：取回复制 / 钉删 / 清理 / 搜索 / 浮层开关。

use tauri::State;

use crate::host::{AtollState, MODULE_CLIPBOARD};

#[tauri::command]
pub fn stash_copy(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    let msg = crate::modules::clipboard::copy_item(id)?;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(msg)
}

/// 一键纯文本粘贴：文字条目取其正文，图片条目取已识别出的文字，写进剪贴板（只写 CF_UNICODETEXT，不带格式）
#[tauri::command]
pub fn stash_copy_plain(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    let text = crate::modules::stash::plain_text(id)?;
    let n = crate::modules::clipboard::set_text(&text)?;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(format!("已复制纯文本（{n} 字），Ctrl+V 直接粘"))
}

/// 文件条目在本机的副本路径（前端据此通过 asset 协议生成可拖出到其它窗口的 URL）
#[tauri::command]
pub fn stash_stored_files(id: i64) -> Result<Vec<String>, String> {
    crate::modules::stash::stored_file_paths(id)
}

#[tauri::command]
pub fn stash_pin(state: State<'_, AtollState>, id: i64, pinned: bool) -> Result<String, String> {
    crate::modules::stash::pin(id, pinned)?;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(if pinned { "已钉住".into() } else { "已取消钉住".into() })
}

#[tauri::command]
pub fn stash_delete(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    crate::modules::stash::remove(id)?;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok("已删除".into())
}

#[tauri::command]
pub fn stash_clear(state: State<'_, AtollState>, keep_pinned: bool) -> Result<String, String> {
    let n = crate::modules::stash::clear_all(keep_pinned)?;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(format!("已清空 {n} 条"))
}

/// 拖到长条上的文件 / 图片 → 复制一份进中转站
#[tauri::command]
pub fn stash_add_files(
    state: State<'_, AtollState>,
    paths: Vec<String>,
    source: Option<String>,
) -> Result<String, String> {
    let src = source.unwrap_or_else(|| "拖入".into());
    // 文件复制与大小上限校验在全局锁外完成；返回值已带「已存入 / 已跳过」说明
    let msg = crate::modules::stash::insert_into(&paths, &src)?;
    let (max_items, max_days) = {
        let c = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (c.stash.max_items.max(1), c.stash.max_days.max(1))
    };
    crate::modules::stash::prune_limits(max_items, max_days);
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(msg)
}

#[tauri::command]
pub async fn stash_ocr(state: State<'_, AtollState>, id: i64) -> Result<String, String> {
    let text = tauri::async_runtime::spawn_blocking(move || crate::modules::stash::ocr_item(id))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh(MODULE_CLIPBOARD);
    Ok(text)
}

#[tauri::command]
pub async fn stash_thumb(id: i64) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::stash::thumb_url(id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn stash_open_image(id: i64) -> Result<String, String> {
    crate::modules::stash::open_image(id)
}

#[tauri::command]
pub async fn stash_query(q: String, limit: Option<usize>) -> Result<Vec<serde_json::Value>, String> {
    let lim = limit.unwrap_or(60).min(200);
    tauri::async_runtime::spawn_blocking(move || crate::modules::stash::search_find(&q, lim))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn stash_open(app: tauri::AppHandle) -> Result<(), String> {
    // 建窗必须离开命令线程，否则 WebView2 会停在 about:blank（仿 clip_pin 做法）
    tauri::async_runtime::spawn_blocking(move || crate::modules::stash::open(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn stash_close(app: tauri::AppHandle) {
    crate::modules::stash::close(&app)
}
