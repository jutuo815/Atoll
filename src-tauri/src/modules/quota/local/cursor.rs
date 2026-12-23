// Cursor：state.vscdb 免登 JWT + workspaceStorage 活跃统计。

use super::*;

// ── Cursor：state.vscdb 免登 JWT + workspaceStorage ────────────────────────

pub fn cursor_state_db(appdata: &Path) -> PathBuf {
    appdata.join("Cursor/User/globalStorage/state.vscdb")
}

/// 从 Cursor 的 `state.vscdb` 只读抽取 `cursorAuth/accessToken`（免登查官方套餐用量）。
pub fn cursor_local_token(appdata: &Path) -> Option<String> {
    let db = cursor_state_db(appdata);
    let raw = read_sqlite_kv(&db, "ItemTable", "key", "value", "cursorAuth/accessToken")?;
    let trimmed = raw.trim().trim_matches('"').to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn cursor_stats() -> Option<LocalStats> {
    let appdata = appdata_dir()?;
    let ws = appdata.join("Cursor/User/workspaceStorage");
    if !ws.is_dir() {
        return None;
    }
    let mut st = LocalStats::default();
    if let Ok(entries) = std::fs::read_dir(&ws) {
        for e in entries.flatten() {
            let f = e.path().join("workspace.json");
            if f.is_file() {
                let m = file_mtime_ms(&f);
                if in_today(m) {
                    st.today_msgs += 1;
                }
                if in_week(m) {
                    st.week_msgs += 1;
                }
            }
        }
    }
    Some(st)
}
