// Gemini CLI：本机 ~/.gemini/oauth_creds.json 直查官方 24h 分档配额。

use serde_json::Value;

use super::*;

pub(crate) fn gemini_row() -> Value {
    let home = local::home_dir();
    if let Some(tok) = remote::gemini_access_token(&home) {
        if let Some(r) = remote::gemini_oauth_row(&tok) {
            return fill_app(r, "Gemini");
        }
    }
    none_row("Gemini", "需登录 Gemini CLI 以读取 Pro / Flash 24h 配额")
}