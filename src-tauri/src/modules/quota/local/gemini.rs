// Gemini CLI：~/.gemini/oauth_creds.json 访问令牌。

use super::*;

// ── Gemini CLI：~/.gemini/oauth_creds.json ─────────────────────────────────

pub fn gemini_oauth_token(home: &Path) -> Option<String> {
    let p = home.join(".gemini/oauth_creds.json");
    let text = std::fs::read_to_string(p).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("access_token")
        .or_else(|| v.get("accessToken"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}
