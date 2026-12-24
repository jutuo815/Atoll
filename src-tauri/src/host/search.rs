//! 本地搜索小窗命令域。

#[tauri::command]
pub async fn search_open(app: tauri::AppHandle, q: String) -> Result<(), String> {
    // 建窗必须离开命令线程，否则 WebView2 会停在 about:blank（仿 clip_pin 做法）
    tauri::async_runtime::spawn_blocking(move || crate::modules::search::open(&app, &q))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn search_close(app: tauri::AppHandle) {
    crate::modules::search::close(&app);
}

#[tauri::command]
pub fn search_seed() -> String {
    crate::modules::search::take_seed()
}

#[tauri::command]
pub async fn search_query(q: String, limit: Option<usize>) -> Result<Vec<serde_json::Value>, String> {
    let lim = limit.unwrap_or(60).min(200);
    tauri::async_runtime::spawn_blocking(move || crate::modules::search::query_async(&q, lim))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn search_copy_path(path: String) -> Result<String, String> {
    crate::modules::search::copy_result(&path)
}

#[tauri::command]
pub fn search_hit(
    path: String,
    reveal: bool,
    action: Option<String>,
    new_instance: Option<bool>,
) -> Result<String, String> {
    // 兼容旧前端：老调用只传 path/reveal；新前端额外传 action / newInstance
    let act = if new_instance == Some(true) {
        Some("new".to_string())
    } else {
        action
    };
    crate::modules::search::hit_with_action(&path, reveal, act.as_deref())
}

/// 索引状态快照：是否在重建、已扫多少、当前目录、最近改动（复用模块 snapshot 逻辑）
#[tauri::command]
pub fn search_index_status() -> Result<serde_json::Value, String> {
    Ok(crate::modules::search::index_status())
}

/// 清空索引目录与 meta，重新全量建索引
#[tauri::command]
pub fn search_rebuild() -> Result<String, String> {
    crate::modules::search::rebuild_index()
}
