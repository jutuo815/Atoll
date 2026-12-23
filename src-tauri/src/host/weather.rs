//! 日历 / 天气命令域。

use tauri::State;

use crate::host::{AtollState, MODULE_CALENDAR, MODULE_WEATHER};

#[tauri::command]
pub fn calendar_shift(state: State<'_, AtollState>, delta: i32) -> Result<(), String> {
    crate::modules::calendar::shift(delta);
    state.registry.refresh(MODULE_CALENDAR);
    Ok(())
}

#[tauri::command]
pub fn calendar_reset(state: State<'_, AtollState>) -> Result<(), String> {
    crate::modules::calendar::reset();
    state.registry.refresh(MODULE_CALENDAR);
    Ok(())
}

/// 和风天气：测试连接（用当前已保存的配置 + 本机私钥，私钥不过前端）
#[tauri::command]
pub async fn qweather_test(state: State<'_, AtollState>) -> Result<serde_json::Value, String> {
    let wx = state
        .cfg
        .lock()
        .map_err(|_| "配置锁坏了".to_string())?
        .weather
        .clone();
    tauri::async_runtime::spawn_blocking(move || crate::modules::weather::test_connection(&wx))
        .await
        .map_err(|e| e.to_string())?
}

/// 和风天气：今日调用量 / 限流保护状态（设置页展示）
#[tauri::command]
pub fn weather_quota() -> serde_json::Value {
    crate::modules::weather::quota_info()
}

/// 设置页手动刷新天气：60 秒防抖冷却，避免误连点白耗额度
#[tauri::command]
pub fn weather_refresh(state: State<'_, AtollState>) -> Result<String, String> {
    crate::modules::weather::manual_refresh_guard()?;
    state.registry.refresh(MODULE_WEATHER);
    Ok("已触发天气刷新（缓存未过期不会重复请求）".into())
}

/// 和风天气：GeoAPI 城市搜索
#[tauri::command]
pub async fn qweather_search(
    state: State<'_, AtollState>,
    q: String,
) -> Result<serde_json::Value, String> {
    let wx = state
        .cfg
        .lock()
        .map_err(|_| "配置锁坏了".to_string())?
        .weather
        .clone();
    tauri::async_runtime::spawn_blocking(move || crate::modules::weather::geo_search(&wx, &q))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn qweather_key_status() -> serde_json::Value {
    let p = crate::engine::paths::qweather_key_file();
    serde_json::json!({ "exists": p.exists(), "path": p.display().to_string() })
}
