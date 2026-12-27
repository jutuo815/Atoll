// Claude Code：账号 cookie → 本机 OAuth 凭证 → 本地 jsonl 词元（逐级降级）。

use serde_json::{json, Value};

use super::*;

pub(crate) fn claude_row() -> Value {
    let home = local::home_dir();
    let local_st = local::jsonl_stats(&home, &[".claude/projects"]);

    // 1) 已连接账号 cookie
    if let Some(c) = accounts::login_cookie("claude") {
        if let Some(mut r) = remote::login_row("claude", &c) {
            if let Some(ref st) = local_st {
                attach_tokens(&mut r, st);
            }
            return fill_app(r, "Claude Code");
        }
    }
    // 2) 本机已有 OAuth 凭证（临近过期时自动 refresh，写回保命）
    if let Some(token) = remote::claude_access_token(&home) {
        if let Some(mut r) = remote::claude_oauth_row(&token) {
            if let Some(ref st) = local_st {
                attach_tokens(&mut r, st);
            }
            return fill_app(r, "Claude Code");
        }
    }
    // 3) 兜底：本地 jsonl 词元与 5h 账单块
    match local_st {
        Some(st) => {
            let all_zero = st.today_tokens == 0 && st.week_tokens == 0;
            let mut row = json!({
                "app": "Claude Code", "name": "Claude Code", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": jsonl_items(&st), "source": "本地词元",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => {
            let mut row = none_row("Claude Code", "暂无本地用量数据 · 可连接官方账号读取 5h / 7d 额度");
            row["can_connect"] = json!(true);
            row
        }
    }
}