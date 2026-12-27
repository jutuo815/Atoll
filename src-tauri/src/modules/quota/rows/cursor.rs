// Cursor：账号 cookie → 本机 state.vscdb JWT 免登 → 本地工作区统计。

use serde_json::{json, Value};

use super::*;

pub(crate) fn cursor_row() -> Value {
    // 1) 已连接账号 Cookie
    if let Some(c) = accounts::login_cookie("cursor") {
        if let Some(r) = remote::login_row("cursor", &c) {
            return fill_app(r, "Cursor");
        }
    }
    // 2) Layer 1 免登直读 state.vscdb 本地 JWT 令牌
    if let Some(appdata) = local::appdata_dir() {
        if let Some(tok) = local::cursor_local_token(&appdata) {
            if let Some(r) = remote::cursor_bearer_row(&tok) {
                return fill_app(r, "Cursor");
            }
        }
    }
    // 3) 兜底：本地工作区活跃统计
    match local::cursor_stats() {
        Some(st) => {
            let all_zero = st.today_msgs == 0 && st.week_msgs == 0;
            let mut row = json!({
                "app": "Cursor", "name": "Cursor", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": cursor_items(&st), "source": "本地统计",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => {
            let mut row = none_row("Cursor", "暂无本地用量数据 · 可连接 Cursor 账号读取额度");
            row["can_connect"] = json!(true);
            row
        }
    }
}