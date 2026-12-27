// Codex：ChatGPT 账号 cookie → 本机 auth.json OAuth 令牌 → 本地 sessions jsonl。

use serde_json::{json, Value};

use super::*;

pub(crate) fn codex_row() -> Value {
    let home = local::home_dir();
    let local_st = local::jsonl_stats(&home, &[".codex/sessions"]);

    if let Some(c) = accounts::login_cookie("chatgpt") {
        if let Some(mut r) = remote::login_row("chatgpt", &c) {
            if let Some(ref st) = local_st {
                attach_tokens(&mut r, st);
            }
            return fill_app(r, "Codex");
        }
    }
    let auth = home.join(".codex/auth.json");
    if auth.is_file() {
        if let Some((token, account_id)) = remote::codex_tokens(&home) {
            if let Some(mut r) = remote::codex_oauth_row(&token, account_id.as_deref()) {
                if let Some(ref st) = local_st {
                    attach_tokens(&mut r, st);
                }
                return fill_app(r, "Codex");
            }
        }
    }
    match local_st {
        Some(st) => {
            let all_zero = st.today_tokens == 0 && st.week_tokens == 0;
            let mut row = json!({
                "app": "Codex", "name": "Codex", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": jsonl_items(&st), "source": "本地词元",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => {
            let mut row = none_row("Codex", "暂无本地用量数据 · 可连接 ChatGPT 账号读取额度");
            row["can_connect"] = json!(true);
            row
        }
    }
}