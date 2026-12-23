//! 额度引擎命令域：provider 列表 / Key 保存 / 登录收割 / 断开 / 刷新。

use tauri::State;

use crate::host::{AtollState, MODULE_QUOTA};

/// 设置页：列出本机已装 / 上岛的 Agent 及其可接入方式（Key / 登录）
#[tauri::command]
pub fn quota_providers(state: State<'_, AtollState>) -> serde_json::Value {
    let added = state
        .cfg
        .lock()
        .map(|c| c.agents.added.clone())
        .unwrap_or_default();
    crate::modules::quota::providers_value(&added)
}

/// 保存 / 删除 API Key（provider 仅 openrouter / deepseek / siliconflow；空串删除）
#[tauri::command]
pub fn quota_set_key(
    state: State<'_, AtollState>,
    provider: String,
    key: String,
) -> Result<serde_json::Value, String> {
    crate::modules::quota::set_key_command(&provider, &key)?;
    state.registry.refresh(MODULE_QUOTA);
    Ok(serde_json::json!({ "ok": true }))
}

/// 打开官方登录窗（Claude / ChatGPT / Cursor），收割 cookie 前由用户在页内登录
#[tauri::command]
pub async fn quota_connect(
    handle: tauri::AppHandle,
    app: String,
) -> Result<serde_json::Value, String> {
    // 建登录窗必须离开命令线程，否则 WebView2 会停在 about:blank（仿 clip_pin 做法）
    tauri::async_runtime::spawn_blocking(move || crate::modules::quota::connect(&handle, &app))
        .await
        .map_err(|e| e.to_string())?
}

/// 收割登录窗 cookie 落盘、关窗、刷新额度
#[tauri::command]
pub async fn quota_finish_connect(
    handle: tauri::AppHandle,
    state: State<'_, AtollState>,
    app: String,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::quota::finish_connect(&handle, &app))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh(MODULE_QUOTA);
    Ok(serde_json::json!({ "ok": true }))
}

/// 断开某个 provider：清 Key 或清登录会话
#[tauri::command]
pub fn quota_disconnect(
    state: State<'_, AtollState>,
    provider: String,
) -> Result<serde_json::Value, String> {
    crate::modules::quota::disconnect(&provider)?;
    state.registry.refresh(MODULE_QUOTA);
    Ok(serde_json::json!({ "ok": true }))
}

#[tauri::command]
pub fn quota_refresh(state: State<'_, AtollState>) -> Result<(), String> {
    crate::modules::quota::accounts::cache_clear();
    state.registry.refresh(MODULE_QUOTA);
    Ok(())
}

/// 保存 / 清除 One-API / New-API 中转站 Base URL
#[tauri::command]
pub fn quota_set_relay_base(
    state: State<'_, AtollState>,
    base: String,
) -> Result<serde_json::Value, String> {
    crate::modules::quota::set_relay_base_command(&base)?;
    state.registry.refresh(MODULE_QUOTA);
    Ok(serde_json::json!({ "ok": true }))
}

/// 设置页「测试连接」：实时请求余额接口，回显具体余额或报错（不走缓存）
#[tauri::command]
pub fn quota_test_key(provider: String, key: Option<String>) -> serde_json::Value {
    crate::modules::quota::test_key_command(&provider, key.as_deref())
}

/// 设置页网络诊断：回显当前代理与一次连通性探测
#[tauri::command]
pub fn quota_network_probe(url: Option<String>) -> serde_json::Value {
    crate::modules::quota::network_probe_command(url.as_deref().unwrap_or(""))
}

/// 导出脱敏诊断 JSON 到本地（指标 / 熔断 / 续期状态 / 误报记录，自动脱敏）
#[tauri::command]
pub fn quota_export_diagnostics() -> Result<serde_json::Value, String> {
    crate::modules::quota::export_diagnostics_command()
}

/// 「标为误报」一键记录（状态误报，本地留痕用于统计）
#[tauri::command]
pub fn quota_mark_false_positive(
    app: String,
    state: Option<String>,
    text: Option<String>,
) -> serde_json::Value {
    crate::modules::quota::mark_false_positive_command(
        &app,
        state.as_deref().unwrap_or(""),
        text.as_deref().unwrap_or(""),
    )
}
