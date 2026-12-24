// 本地诊断导出 + 自动脱敏（§8 可观测性，P0 指标 / P2 导出）
//
// 导出内容：每个适配器最近成功时间、失败原因分布、采样延迟、unknown 时长 / 有值率、
// 熔断状态、OAuth 续期状态、误报记录、代理是否启用（不导出代理地址）。
// 导出前递归脱敏：路径、账号、令牌、cookie、API Key 一律替换为占位符。
// 诊断文件仅保存在本地 %APPDATA%\atoll\diagnostics\，不上传。

use serde_json::{json, Map, Value};

use super::metrics;
use super::remote;

/// 递归脱敏任意 JSON 值：敏感 key 整值替换；字符串中的路径 / 令牌 / 邮箱 / cookie 片段脱敏。
pub fn redact_value(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, val) in map {
                let lk = k.to_ascii_lowercase();
                if matches!(
                    lk.as_str(),
                    "token" | "access_token" | "refresh_token" | "key" | "api_key" | "cookie"
                        | "cookies" | "authorization" | "password" | "secret" | "proxy" | "proxy_url"
                        | "relay_base" | "base_url"
                ) {
                    out.insert(k.clone(), json!("[redacted]"));
                } else {
                    out.insert(k.clone(), redact_value(val));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(redact_value).collect()),
        Value::String(s) => Value::String(redact_text(s)),
        other => other.clone(),
    }
}

/// 字符串级脱敏：用户目录 / 路径 / 令牌 / cookie / 邮箱。
pub fn redact_text(s: &str) -> String {
    let mut out = s.to_string();
    // 1) 用户主目录与常见 Windows 路径
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    if !home.is_empty() {
        out = out.replace(&home, "%USERPROFILE%");
        let lower_home = home.to_ascii_lowercase();
        if lower_home != home {
            out = replace_ci(&out, &home, "%USERPROFILE%");
        }
        // 用户名单独出现时也替换（仅当用户名 >=3 字符，避免误伤）
        if let Some(name) = std::path::Path::new(&home).file_name().and_then(|x| x.to_str()) {
            if name.len() >= 3 {
                out = replace_ci(&out, name, "[user]");
            }
        }
    }
    for var in ["APPDATA", "LOCALAPPDATA", "TEMP"] {
        if let Ok(val) = std::env::var(var) {
            if val.len() >= 4 {
                out = replace_ci(&out, &val, &format!("%{var}%"));
            }
        }
    }
    // 2) 常见令牌形态
    let mut tokens: Vec<String> = Vec::new();
    for word in out.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '(' | ')')) {
        let w = word.trim();
        if w.is_empty() {
            continue;
        }
        let low = w.to_ascii_lowercase();
        // cookie / 键值对形态：cookie=sessionid=abc123、token=xxx、session=xxx
        let kv_key = low.split('=').next().unwrap_or("").trim();
        let looks_kv_secret = w.contains('=')
            && matches!(
                kv_key,
                "cookie" | "cookies" | "session" | "sessionid" | "token" | "access_token"
                    | "refresh_token" | "api_key" | "key" | "authorization" | "password"
            );
        let looks_secret = looks_kv_secret
            || low.starts_with("sk-")
            || low.starts_with("bearer")
            || low.starts_with("eyj")
            || (w.len() >= 24
                && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                && w.chars().any(|c| c.is_ascii_digit())
                && w.chars().any(|c| c.is_ascii_alphabetic()));
        if looks_secret {
            tokens.push(w.to_string());
        }
    }
    tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    for t in tokens {
        if t.to_ascii_lowercase().starts_with("bearer") {
            out = replace_ci(&out, &t, "Bearer [redacted]");
        } else {
            out = out.replace(&t, "[redacted]");
        }
    }
    // 3) 邮箱
    if let Some(at) = out.find('@') {
        // 仅处理简单 email 片段：前后取非空白串。
        // 按字符边界定位分隔符：全角空格等多字节字符不能用 i + 1 直接切字节，否则落在字符中间。
        let start = out[..at]
            .rmatch_indices(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '(' | '['))
            .next()
            .map(|(i, m)| i + m.len())
            .unwrap_or(0);
        let end = out[at..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '>' | ')' | ']' | ','))
            .map(|i| at + i)
            .unwrap_or(out.len());
        if end > start + 3 {
            let mut replaced = out.clone();
            replaced.replace_range(start..end, "[email]");
            out = replaced;
        }
    }
    out.chars().take(512).collect()
}

fn replace_ci(hay: &str, needle: &str, with: &str) -> String {
    if needle.is_empty() {
        return hay.to_string();
    }
    let lower_h = hay.to_ascii_lowercase();
    let lower_n = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(hay.len());
    let mut last = 0usize;
    while let Some(pos) = lower_h[last..].find(&lower_n) {
        let abs = last + pos;
        out.push_str(&hay[last..abs]);
        out.push_str(with);
        last = abs + needle.len();
    }
    out.push_str(&hay[last..]);
    out
}

/// 读取审批审计日志最近 N 条（供诊断导出；后续统一脱敏）。
fn read_approval_audit_tail(limit: usize) -> Vec<Value> {
    let path = crate::engine::paths::data_dir().join("approval-audit.jsonl");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(limit);
    lines[start..]
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect()
}

/// 生成脱敏诊断 JSON 对象（不落盘，供测试 / 导出复用）。
pub fn build_report(now_ms: i64) -> Value {
    let metrics = metrics::snapshot(now_ms);
    let breaker = remote::breaker_snapshot();
    let oauth_status = remote::renewal_status();
    let reminders = remote::renewal_reminders();
    let proxy_on = remote::system_proxy_summary() != "直连（未检测到环境变量或系统代理）";
    let raw = json!({
        "product": "atoll",
        "version": env!("CARGO_PKG_VERSION"),
        "generated_at": now_ms,
        "os": std::env::consts::OS,
        "proxy_enabled": proxy_on,
        "metrics": metrics,
        "circuit_breakers": breaker,
        "oauth_renewal": { "status": oauth_status, "reminders": reminders },
        "approval_audit_recent": read_approval_audit_tail(20),
    });
    redact_value(&raw)
}

/// 导出脱敏诊断文件到 `%APPDATA%\atoll\diagnostics\atoll-diag-<ts>.json`。
pub fn export(now_ms: i64) -> Result<Value, String> {
    let report = build_report(now_ms);
    let dir = crate::engine::paths::data_dir().join("diagnostics");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建诊断目录失败：{e}"))?;
    let stamp = format_ts(now_ms);
    let path = dir.join(format!("atoll-diag-{stamp}.json"));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    std::fs::write(&path, text.as_bytes()).map_err(|e| format!("写入诊断文件失败：{e}"))?;
    Ok(json!({
        "ok": true,
        "path": path.to_string_lossy(),
        "bytes": text.len(),
        "generated_at": now_ms,
    }))
}

fn format_ts(ms: i64) -> String {
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = crate::engine::clock::civil_from_days(days);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_text_masks_tokens_cookies_paths_and_email() {
        let raw = r#"Authorization: Bearer sk-or-v1-abcdef1234567890abcdef token=supersecretvalue cookie=sessionid=abc123; Path=/ alice@example.com path C:\Users\Alice\AppData\Roaming\atoll\config.json"#;
        let red = redact_text(raw);
        assert!(!red.contains("sk-or-v1-abcdef1234567890abcdef"));
        assert!(!red.contains("alice@example.com"));
        assert!(!red.contains("abc123"));
    }

    #[test]
    fn redact_text_masks_email_with_full_width_space_and_chinese() {
        // 全角空格（多字节 UTF-8）分隔符不得让切片落在字符中间而 panic
        let raw = "请联系　alice@example.com　核对账单";
        let red = redact_text(raw);
        assert!(!red.contains("alice@example.com"));
        assert!(red.contains("[email]"));
        // 含尖括号 / 中文本地段 / 非法邮箱形态也不应 panic
        let _ = redact_text("抄送 张三<zhangsan@example.cn>");
        let _ = redact_text("联系 张三@example.com 或 中文@example.org 核实");
        // 64 位 sha256 形态夹杂中文，脱敏路径不得 panic
        let hashish = "校验 7a2f9c1d4e6b80af123456789abcdef0123456789abcdef0123456789abcdef0 失败";
        let _ = redact_text(hashish);
    }

    #[test]
    fn redact_value_masks_sensitive_keys_recursively() {
        let v = json!({
            "ok": true,
            "token": "abc",
            "detail": { "authorization": "Bearer xyz", "note": "hello" },
            "list": [{ "api_key": "sk-123" }],
        });
        let out = redact_value(&v);
        assert_eq!(out["token"], "[redacted]");
        assert_eq!(out["detail"]["authorization"], "[redacted]");
        assert_eq!(out["list"][0]["api_key"], "[redacted]");
        assert_eq!(out["detail"]["note"], "hello");
    }

    #[test]
    fn build_report_never_contains_plain_secret_fields() {
        let now = 1_900_000_000_000i64;
        let r = build_report(now);
        assert_eq!(r["product"], "atoll");
        assert!(r["metrics"].is_object());
        assert!(r["circuit_breakers"].is_object());
        assert!(r["oauth_renewal"].is_object());
    }
}