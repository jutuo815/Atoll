// OAuth 令牌自动续期 + JWT 解析（Cursor / Claude Code / Codex / Gemini CLI）
//
// 这些 CLI 的 access token 有效期很短；只要当天没先用 CLI 刷过，Atoll 直接拿旧 token 请求必返 401。
// 这里在读取本地凭据时判断是否临近过期（或已被 401 拒绝），用对应 CLI 的公开 refresh_token 流程续期，
// 并安全写回原凭据文件（只更新 token 相关字段，保留其余内容；写回失败忽略，内存里照常使用新 token）。

use base64::Engine;
use serde_json::{json, Value};
use std::path::Path;

use super::common::*;

/// 提前 5 分钟视为过期，留出请求与时钟偏差余量。
pub const REFRESH_SKEW_MS: i64 = 5 * 60_000;

const CLAUDE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
// Gemini CLI 内置的公开 OAuth 桌面客户端凭据（开源客户端通用，非用户私密凭据）
const GEMINI_CLIENT_ID: &str = "681255809395-oo8ft2oprdrnp9e3aqf6av3hmdib135j.apps.googleusercontent.com";
const GEMINI_CLIENT_SECRET: &str = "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";

/// 解码 JWT 的 payload（不校验签名，仅读取 sub / exp 等声明）。
pub fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// 从 Cursor 本地 JWT 的 `sub`（格式 `auth0|user_xxx` 或 `user_xxx`）解析用户 ID。
pub fn cursor_user_id_from_jwt(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    let sub = payload.get("sub")?.as_str()?;
    let ident = sub.rsplit('|').next().unwrap_or(sub);
    let ident = ident.strip_prefix("user_").unwrap_or(ident);
    if ident.is_empty() {
        None
    } else {
        Some(ident.to_string())
    }
}

/// Cursor Web 接口所需的 Cookie：`WorkosCursorSessionToken=<user_id>::<jwt>`。
pub fn cursor_session_cookie(token: &str) -> Option<String> {
    let uid = cursor_user_id_from_jwt(token)?;
    Some(format!("WorkosCursorSessionToken={uid}::{token}"))
}

pub fn needs_refresh(expires_at_ms: Option<i64>, now_ms: i64) -> bool {
    match expires_at_ms {
        Some(exp) if exp > 0 => exp - now_ms <= REFRESH_SKEW_MS,
        _ => false,
    }
}

fn write_json_pretty(path: &Path, v: &Value) {
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    if text.is_empty() {
        return;
    }
    // 原子写：同目录临时文件 + rename；失败时保留原文件不动
    let tmp = path.with_extension("atoll-tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

// ── Claude Code：~/.claude/.credentials.json ────────────────────────────────

pub fn claude_credentials_path(home: &Path) -> std::path::PathBuf {
    home.join(".claude/.credentials.json")
}

struct ClaudeCred {
    access: String,
    refresh: Option<String>,
    expires_at: Option<i64>,
}

fn read_claude_cred(text: &str) -> Option<ClaudeCred> {
    let v: Value = serde_json::from_str(text).ok()?;
    let oauth = v.get("claudeAiOauth").or_else(|| v.get("oauth")).unwrap_or(&v);
    let access = oauth
        .get("accessToken")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("accessToken").and_then(|x| x.as_str()))?
        .to_string();
    let refresh = oauth
        .get("refreshToken")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let expires_at = oauth.get("expiresAt").and_then(|x| x.as_i64());
    Some(ClaudeCred { access, refresh, expires_at })
}

fn claude_refresh(refresh_token: &str) -> Result<(String, Option<String>, Option<i64>), String> {
    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
        "client_id": CLAUDE_CLIENT_ID,
    });
    // 显式走系统代理（通过 http_post_json 的统一 Agent）
    let v = http_post_json(
        "https://console.anthropic.com/v1/oauth/token",
        None,
        None,
        &[],
        &body,
    )?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "刷新响应缺 access_token".to_string())?
        .to_string();
    let new_refresh = v
        .get("refresh_token")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64());
    Ok((access, new_refresh, expires_in))
}

/// 读取 Claude OAuth access token；临近过期时自动刷新并写回。
pub fn claude_access_token(home: &Path) -> Option<String> {
    let path = claude_credentials_path(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let cred = read_claude_cred(&text)?;
    let now = crate::engine::clock::unix_ms();
    if !needs_refresh(cred.expires_at, now) {
        return Some(cred.access);
    }
    let refresh = cred.refresh.clone()?;
    match claude_refresh(&refresh) {
        Ok((access, new_refresh, expires_in)) => {
            write_back_claude(&path, &text, &access, new_refresh.as_deref().unwrap_or(&refresh), expires_in, now);
            Some(access)
        }
        Err(e) => {
            crate::log_line(&format!("[quota] Claude OAuth 刷新失败，沿用旧令牌：{e}"));
            Some(cred.access)
        }
    }
}

fn write_back_claude(path: &Path, text: &str, access: &str, refresh: &str, expires_in: Option<i64>, now_ms: i64) {
    let Ok(mut v) = serde_json::from_str::<Value>(text) else { return };
    let target = if v.get("claudeAiOauth").is_some() {
        v.get_mut("claudeAiOauth")
    } else if v.get("oauth").is_some() {
        v.get_mut("oauth")
    } else {
        Some(&mut v)
    };
    if let Some(o) = target.and_then(|x| x.as_object_mut()) {
        o.insert("accessToken".into(), json!(access));
        o.insert("refreshToken".into(), json!(refresh));
        if let Some(sec) = expires_in {
            o.insert("expiresAt".into(), json!(now_ms + sec * 1000));
        }
        write_json_pretty(path, &v);
    }
}

// ── Codex / ChatGPT：~/.codex/auth.json ─────────────────────────────────────

pub fn codex_auth_path(home: &Path) -> std::path::PathBuf {
    home.join(".codex/auth.json")
}

fn codex_refresh(refresh_token: &str) -> Result<(String, Option<String>, Option<i64>), String> {
    let body = json!({
        "client_id": CODEX_CLIENT_ID,
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
        "scope": "openid profile email",
    });
    let v = http_post_json("https://auth.openai.com/oauth/token", None, None, &[], &body)?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Codex 刷新响应缺 access_token".to_string())?
        .to_string();
    let new_refresh = v.get("refresh_token").and_then(|x| x.as_str()).map(|s| s.to_string());
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64());
    Ok((access, new_refresh, expires_in))
}

/// 读取 Codex OAuth (access_token, account_id)；带 refresh_token 且上次刷新已超过 8 天（或 token 过期）时自动续期。
pub fn codex_tokens(home: &Path) -> Option<(String, Option<String>)> {
    let path = codex_auth_path(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let mut v: Value = serde_json::from_str(&text).ok()?;
    let tokens = v.get("tokens").cloned().unwrap_or_else(|| v.clone());
    let access = tokens
        .get("access_token")
        .or_else(|| tokens.get("accessToken"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if access.is_empty() {
        return None;
    }
    let refresh = tokens
        .get("refresh_token")
        .or_else(|| tokens.get("refreshToken"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let account_id = tokens
        .get("account_id")
        .or_else(|| tokens.get("accountId"))
        .or_else(|| v.get("account_id"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());

    // 没有 expiresAt 字段时用 JWT exp 判断
    let exp_ms = decode_jwt_payload(&access)
        .and_then(|p| p.get("exp").and_then(|x| x.as_i64()))
        .map(|s| s * 1000);
    let now = crate::engine::clock::unix_ms();
    let last_refresh = v
        .get("last_refresh")
        .and_then(|x| x.as_str())
        .and_then(parse_rfc3339_ms);
    let stale_by_age = last_refresh.map(|t| now - t > 8 * 86_400_000).unwrap_or(false);

    if let Some(rt) = refresh {
        if needs_refresh(exp_ms, now) || stale_by_age {
            match codex_refresh(&rt) {
                Ok((new_access, new_refresh, expires_in)) => {
                    let _ = expires_in;
                    write_back_codex(&path, &mut v, &new_access, new_refresh.as_deref().unwrap_or(&rt), now);
                    let acc = account_id.or_else(|| account_id_from_jwt(&new_access));
                    return Some((new_access, acc));
                }
                Err(e) => {
                    crate::log_line(&format!("[quota] Codex OAuth 刷新失败，沿用旧令牌：{e}"));
                }
            }
        }
    }
    Some((access, account_id))
}

fn account_id_from_jwt(token: &str) -> Option<String> {
    let p = decode_jwt_payload(token)?;
    p.pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id")
        .or_else(|| p.get("chatgpt_account_id"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
}

fn write_back_codex(path: &Path, v: &mut Value, access: &str, refresh: &str, now_ms: i64) {
    let has_nested = v.get("tokens").map(|t| t.is_object()).unwrap_or(false);
    let target = if has_nested { v.get_mut("tokens") } else { Some(&mut *v) };
    if let Some(t) = target.and_then(|x| x.as_object_mut()) {
        t.insert("access_token".into(), json!(access));
        t.insert("refresh_token".into(), json!(refresh));
    }
    if let Some(o) = v.as_object_mut() {
        // 与 Codex CLI 一致的 last_refresh（RFC3339 UTC）
        o.insert("last_refresh".into(), json!(ms_to_rfc3339(now_ms)));
    }
    write_json_pretty(path, v);
}

fn ms_to_rfc3339(ms: i64) -> String {
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = crate::engine::clock::civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

// ── Gemini CLI：~/.gemini/oauth_creds.json ──────────────────────────────────

pub fn gemini_creds_path(home: &Path) -> std::path::PathBuf {
    home.join(".gemini/oauth_creds.json")
}

fn gemini_refresh(refresh_token: &str) -> Result<(String, Option<i64>), String> {
    let v = http_post_form(
        "https://oauth2.googleapis.com/token",
        &[
            ("client_id", GEMINI_CLIENT_ID),
            ("client_secret", GEMINI_CLIENT_SECRET),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ],
        &[],
    )?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Gemini 刷新响应缺 access_token".to_string())?
        .to_string();
    Ok((access, v.get("expires_in").and_then(|x| x.as_i64())))
}

pub fn gemini_access_token(home: &Path) -> Option<String> {
    let path = gemini_creds_path(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let mut v: Value = serde_json::from_str(&text).ok()?;
    let access = v
        .get("access_token")
        .or_else(|| v.get("accessToken"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let refresh = v
        .get("refresh_token")
        .or_else(|| v.get("refreshToken"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let expiry = v
        .get("expiry_date")
        .or_else(|| v.get("expiresAt"))
        .and_then(|x| x.as_i64());
    let now = crate::engine::clock::unix_ms();
    let exp_ms = expiry.or_else(|| {
        decode_jwt_payload(&access)
            .and_then(|p| p.get("exp").and_then(|x| x.as_i64()))
            .map(|s| s * 1000)
    });
    if let Some(rt) = refresh {
        if access.is_empty() || needs_refresh(exp_ms, now) {
            match gemini_refresh(&rt) {
                Ok((new_access, expires_in)) => {
                    if let Some(o) = v.as_object_mut() {
                        o.insert("access_token".into(), json!(new_access));
                        if let Some(sec) = expires_in {
                            o.insert("expiry_date".into(), json!(now + sec * 1000));
                        }
                    }
                    write_json_pretty(&path, &v);
                    return Some(new_access);
                }
                Err(e) => {
                    crate::log_line(&format!("[quota] Gemini OAuth 刷新失败，沿用旧令牌：{e}"));
                }
            }
        }
    }
    if access.is_empty() {
        None
    } else {
        Some(access)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64url(s: &str) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
    }

    #[test]
    fn cursor_user_id_comes_from_jwt_sub() {
        let jwt = format!(
            "{}.{}.{}",
            b64url(r#"{"alg":"RS256"}"#),
            b64url(r#"{"sub":"auth0|user_01abcXYZ","exp":1900000000}"#),
            "sig"
        );
        assert_eq!(cursor_user_id_from_jwt(&jwt).as_deref(), Some("01abcXYZ"));
        let cookie = cursor_session_cookie(&jwt).unwrap();
        assert!(cookie.starts_with("WorkosCursorSessionToken=01abcXYZ::"));
        assert!(cursor_user_id_from_jwt("not-a-jwt").is_none());
    }

    #[test]
    fn refresh_window_boundary() {
        let now = 1_000_000;
        assert!(!needs_refresh(None, now));
        assert!(needs_refresh(Some(now + REFRESH_SKEW_MS - 1), now));
        assert!(!needs_refresh(Some(now + REFRESH_SKEW_MS + 1), now));
    }

    #[test]
    fn claude_credentials_parse_refresh_fields() {
        let text = r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":123}}"#;
        let c = read_claude_cred(text).unwrap();
        assert_eq!(c.access, "a");
        assert_eq!(c.refresh.as_deref(), Some("r"));
        assert_eq!(c.expires_at, Some(123));
    }

    #[test]
    fn rfc3339_roundtrip() {
        let s = ms_to_rfc3339(1_798_000_000_000);
        assert_eq!(parse_rfc3339_ms(&s).unwrap(), 1_798_000_000_000);
    }
}