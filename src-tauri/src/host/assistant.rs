//! 个人助手命令域（今日待办 / 长期记忆 / 对话 / 独立小窗）。

use serde_json::Value;
use tauri::State;

use crate::host::{AtollState, MODULE_ASSISTANT};
use crate::modules::assistant;

#[tauri::command]
pub async fn assistant_open(app: tauri::AppHandle, seed: Option<String>) -> Result<(), String> {
    let s = seed.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || assistant::open(&app, &s))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn assistant_close(app: tauri::AppHandle) {
    assistant::close(&app);
}

#[tauri::command]
pub fn assistant_seed() -> String {
    assistant::take_seed()
}

#[tauri::command]
pub fn assistant_state(state: State<'_, AtollState>) -> Result<Value, String> {
    let cfg = state
        .cfg
        .lock()
        .map(|c| c.clone())
        .map_err(|_| "配置锁坏了".to_string())?;
    Ok(assistant::state_json(&cfg))
}

#[tauri::command]
pub fn assistant_add_todo(
    state: State<'_, AtollState>,
    title: String,
    due_at: Option<i64>,
) -> Result<Value, String> {
    let item = assistant::add_todo(&title, due_at)?;
    state.registry.refresh(MODULE_ASSISTANT);
    serde_json::to_value(item).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_toggle_todo(state: State<'_, AtollState>, id: i64) -> Result<bool, String> {
    let done = assistant::toggle_todo(id)?;
    state.registry.refresh(MODULE_ASSISTANT);
    Ok(done)
}

#[tauri::command]
pub fn assistant_delete_todo(state: State<'_, AtollState>, id: i64) -> Result<(), String> {
    assistant::delete_todo(id)?;
    state.registry.refresh(MODULE_ASSISTANT);
    Ok(())
}

#[tauri::command]
pub fn assistant_add_memory(
    state: State<'_, AtollState>,
    content: String,
    category: Option<String>,
) -> Result<Value, String> {
    let item = assistant::add_memory(&content, category.as_deref())?;
    state.registry.refresh(MODULE_ASSISTANT);
    serde_json::to_value(item).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn assistant_delete_memory(state: State<'_, AtollState>, id: i64) -> Result<(), String> {
    assistant::delete_memory(id)?;
    state.registry.refresh(MODULE_ASSISTANT);
    Ok(())
}

#[tauri::command]
pub fn assistant_clear_messages() -> Result<(), String> {
    assistant::clear_messages()
}

#[tauri::command]
pub fn assistant_ack_reminder(state: State<'_, AtollState>, id: i64) -> Result<(), String> {
    assistant::ack_reminder(id)?;
    state.registry.refresh(MODULE_ASSISTANT);
    Ok(())
}

#[tauri::command]
pub async fn assistant_chat(
    state: State<'_, AtollState>,
    text: String,
    include_clipboard: Option<bool>,
) -> Result<Value, String> {
    let cfg = state
        .cfg
        .lock()
        .map(|c| c.clone())
        .map_err(|_| "配置锁坏了".to_string())?;
    let clip_text = if include_clipboard.unwrap_or(false) {
        crate::modules::clipboard::current_text().ok()
    } else {
        None
    };
    let island_ctx = assistant::build_island_context(&state.store, &cfg);
    let reg = state.registry.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        assistant::chat(&cfg, &text, clip_text.as_deref(), Some(&island_ctx))
    })
    .await
    .map_err(|e| format!("助手线程异常：{e}"))??;
    reg.refresh(MODULE_ASSISTANT);
    Ok(out)
}
