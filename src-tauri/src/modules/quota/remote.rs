// Layer 2：按需轻量接入。
//
// · API Key：OpenRouter / DeepSeek / SiliconFlow 余额接口（30 分钟内存缓存）；
// · 登录会话：Claude / ChatGPT(Codex) / Cursor，用收割到的 cookie 请求官方用量接口；
// · 所有网络失败一律返回 None，由上层静默回退 Layer 1，不报错、不伪造。

use serde_json::{json, Value};
use std::time::Duration;

use super::accounts;

const HTTP_TIMEOUT: Duration = Duration::from_millis(6_000);

fn http_get(
    url: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(HTTP_TIMEOUT)
        .build();
    let mut req = agent.get(url);
    if let Some(b) = bearer {
        req = req.set("Authorization", &format!("Bearer {b}"));
    }
    if let Some(c) = cookie {
        req = req.set("Cookie", c);
    }
    for (k, v) in extra {
        req = req.set(k, v);
    }
    match req.call() {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| e.to_string())?;
            serde_json::from_str(&body).map_err(|e| e.to_string())
        }
        Err(ureq::Error::Status(code, resp)) => {
            let _ = resp.into_string();
            Err(format!("HTTP {code}"))
        }
        Err(e) => Err(e.to_string()),
    }
}

fn f64_at(v: &Value, ptr: &str) -> Option<f64> {
    let node = v.pointer(ptr)?;
    node.as_f64().or_else(|| node.as_str()?.parse::<f64>().ok())
}

fn level_of(pct: f64) -> &'static str {
    if pct <= 10.0 {
        "bad"
    } else if pct <= 25.0 {
        "warn"
    } else {
        ""
    }
}

/// "2026-12-24T19:30:27Z" → "12/24"，取不出就空串
fn short_day(s: &str) -> String {
    let b = s.as_bytes();
    if b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        let m = &s[5..7];
        let d = &s[8..10];
        let mi: u32 = m.parse().unwrap_or(0);
        let di: u32 = d.parse().unwrap_or(0);
        if mi > 0 && di > 0 {
            return format!("{m}/{d}");
        }
    }
    String::new()
}

fn item(label: &str, value: &str) -> Value {
    json!({ "label": label, "value": value })
}

fn percent_row(pct: i64, reset: String, note: &str, source: &str) -> Value {
    let level = level_of(pct as f64).to_string();
    json!({
        "app": "", "name": "", "kind": "percent",
        "pct": pct, "level": level, "reset": reset,
        "note": note, "items": [], "source": source,
    })
}

fn stats_row(items: Vec<Value>, note: &str, source: &str) -> Value {
    json!({
        "app": "", "name": "", "kind": "stats",
        "pct": 0, "level": "", "reset": "",
        "note": note, "items": items, "source": source,
    })
}

// ── API Key 余额解析（纯函数，测试直接喂 JSON 字符串）───────────────────────

/// OpenRouter：data.total_credits / data.total_usage → 剩余百分比 + 余额项。
fn openrouter_row(v: &Value) -> Option<Value> {
    let total = f64_at(v, "/data/total_credits")?;
    let usage = f64_at(v, "/data/total_usage").unwrap_or(0.0);
    let remaining = (total - usage).max(0.0);
    if total > 0.0 {
        let pct = (remaining / total * 100.0).clamp(0.0, 100.0);
        let row = percent_row(
            pct.round() as i64,
            String::new(),
            &format!("剩余 ${remaining:.2} · 已用 ${usage:.2}"),
            "API Key",
        );
        Some(row)
    } else {
        Some(stats_row(
            vec![
                item("剩余", &format!("${remaining:.2}")),
                item("总额", &format!("${total:.2}")),
            ],
            &format!("剩余 ${remaining:.2}"),
            "API Key",
        ))
    }
}

fn currency_symbol(currency: &str) -> &'static str {
    if currency.eq_ignore_ascii_case("USD") {
        "$"
    } else {
        "¥"
    }
}

/// DeepSeek：balance_infos[0].total_balance / currency。
fn deepseek_row(v: &Value) -> Option<Value> {
    let info = v.pointer("/balance_infos/0")?;
    let balance = info
        .get("total_balance")
        .and_then(|x| x.as_f64())
        .or_else(|| info.get("total_balance").and_then(|x| x.as_str()?.parse::<f64>().ok()))?;
    let currency = info.get("currency").and_then(|x| x.as_str()).unwrap_or("CNY");
    let sym = currency_symbol(currency);
    Some(stats_row(
        vec![item("账户余额", &format!("{sym}{balance:.2}"))],
        &format!("账户余额 {sym}{balance:.2}"),
        "API Key",
    ))
}

/// SiliconFlow：data.balance / data.totalBalance。
fn siliconflow_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance").or_else(|| f64_at(v, "/data/totalBalance"))?;
    Some(stats_row(
        vec![item("账户余额", &format!("¥{balance:.2}"))],
        &format!("账户余额 ¥{balance:.2}"),
        "API Key",
    ))
}

/// 按 provider 查 Key 余额；带 30 分钟缓存。失败 / 解析不出返回 None。
pub fn key_row(provider: &str, key: &str) -> Option<Value> {
    let cache_key = format!("key:{provider}");
    if let Some(cached) = accounts::cache_get(&cache_key) {
        return Some(cached);
    }
    let row = match provider {
        "openrouter" => http_get(
            "https://openrouter.ai/api/v1/credits",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| openrouter_row(&v)),
        "deepseek" => http_get(
            "https://api.deepseek.com/user/balance",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| deepseek_row(&v)),
        "siliconflow" => http_get(
            "https://api.siliconflow.cn/v1/user/info",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| siliconflow_row(&v)),
        _ => None,
    };
    if let Some(ref r) = row {
        accounts::cache_put(&cache_key, r.clone());
    }
    row
}

// ── 官方用量窗口（5h / 7d）解析 ────────────────────────────────────────────

/// 取 5h / 7d 两个窗口里更紧的那个（剩余百分比更低）。返回 (pct, reset 短文本)。
fn usage_windows(v: &Value) -> Option<(i64, String)> {
    let mut best: Option<(f64, String)> = None;
    for win in ["five_hour", "seven_day"] {
        let Some(w) = v.pointer(&format!("/{win}")) else {
            continue;
        };
        let util = w
            .get("utilization")
            .and_then(|x| x.as_f64())
            .or_else(|| {
                w.get("used_percent")
                    .and_then(|x| x.as_f64())
                    .map(|x| x / 100.0)
            })
            .unwrap_or(0.0);
        let pct = ((1.0 - util) * 100.0).clamp(0.0, 100.0);
        let reset = w
            .get("resets_at")
            .and_then(|x| x.as_str())
            .map(short_day)
            .unwrap_or_default();
        if best.as_ref().map(|(b, _)| pct < *b).unwrap_or(true) {
            best = Some((pct, reset));
        }
    }
    let (pct, reset) = best?;
    Some((pct.round() as i64, reset))
}

// ── 登录会话查询（cookie 已存本地）──────────────────────────────────────────

fn claude_login_row(cookies: &str) -> Option<Value> {
    let orgs = http_get("https://claude.ai/api/organizations", None, Some(cookies), &[]).ok()?;
    let arr = orgs
        .get("data")
        .and_then(|x| x.as_array())
        .or_else(|| orgs.as_array())?;
    let org = arr.first()?;
    let uuid = org.get("uuid").and_then(|x| x.as_str())?;
    let usage = http_get(
        &format!("https://claude.ai/api/organizations/{uuid}/usage"),
        None,
        Some(cookies),
        &[],
    )
    .ok()?;
    let (pct, reset) = usage_windows(&usage)?;
    Some(percent_row(pct, reset, "Claude 官方用量", "账号连接"))
}

fn chatgpt_login_row(cookies: &str) -> Option<Value> {
    let usage = http_get(
        "https://chatgpt.com/backend-api/wham/usage",
        None,
        Some(cookies),
        &[],
    )
    .ok()?;
    let (pct, reset) = usage_windows(&usage)?;
    Some(percent_row(pct, reset, "ChatGPT 官方用量", "账号连接"))
}

fn cursor_login_row(cookies: &str) -> Option<Value> {
    let token = cookies.split(';').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        if k.trim() == "WorkosCursorSessionToken" {
            Some(v.trim().to_string())
        } else {
            None
        }
    })?;
    let ident = token.split("::").next()?;
    let user = ident.strip_prefix("user_").unwrap_or(ident);
    let usage = http_get(
        &format!("https://cursor.com/api/usage?user={user}"),
        None,
        Some(cookies),
        &[],
    )
    .ok()?;
    let remaining = usage
        .get("remaining_requests")
        .and_then(|x| x.as_f64())
        .or_else(|| usage.get("requests_left").and_then(|x| x.as_f64()));
    let limit = usage
        .get("requests_limit")
        .and_then(|x| x.as_f64())
        .or_else(|| usage.get("requests_total").and_then(|x| x.as_f64()));
    if let (Some(rem), Some(lim)) = (remaining, limit) {
        if lim > 0.0 {
            let pct = (rem / lim * 100.0).clamp(0.0, 100.0);
            return Some(percent_row(
                pct.round() as i64,
                String::new(),
                "Cursor 官方用量",
                "账号连接",
            ));
        }
    }
    let rem = remaining?;
    Some(stats_row(
        vec![item("剩余请求", &format!("{rem:.0}"))],
        "Cursor 官方用量",
        "账号连接",
    ))
}

pub fn login_row(provider: &str, cookies: &str) -> Option<Value> {
    match provider {
        "claude" => claude_login_row(cookies),
        "chatgpt" => chatgpt_login_row(cookies),
        "cursor" => cursor_login_row(cookies),
        _ => None,
    }
}

// ── 本机已有 OAuth 凭证（~/.claude、~/.codex）──────────────────────────────

pub fn claude_oauth_row(token: &str) -> Option<Value> {
    let v = http_get(
        "https://api.anthropic.com/api/oauth/usage",
        Some(token),
        None,
        &[("anthropic-beta", "oauth-2025-04-20")],
    )
    .ok()?;
    let (pct, reset) = usage_windows(&v)?;
    Some(percent_row(pct, reset, "Claude 官方用量", "本地会话"))
}

pub fn codex_oauth_row(token: &str, account_id: Option<&str>) -> Option<Value> {
    let extra: Vec<(&str, &str)> = account_id
        .map(|a| ("ChatGPT-Account-Id", a))
        .into_iter()
        .collect();
    let v = http_get(
        "https://chatgpt.com/backend-api/wham/usage",
        Some(token),
        None,
        extra.as_slice(),
    )
    .ok()?;
    let (pct, reset) = usage_windows(&v)?;
    Some(percent_row(pct, reset, "ChatGPT 官方用量", "本地会话"))
}

/// 从 `~/.claude/.credentials.json` 健壮取 OAuth accessToken（结构可能嵌套）。
pub fn parse_claude_credentials(text: &str) -> Option<(String, Option<String>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let oauth = v
        .get("claudeAiOauth")
        .or_else(|| v.get("oauth"))
        .unwrap_or(&v);
    let token = oauth
        .get("accessToken")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("accessToken").and_then(|x| x.as_str()))?;
    let account_id = oauth
        .get("accountId")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("accountId").and_then(|x| x.as_str()))
        .map(|s| s.to_string());
    Some((token.to_string(), account_id))
}

/// 从 `~/.codex/auth.json` 健壮取 access_token / account_id。
pub fn parse_codex_auth(text: &str) -> Option<(String, Option<String>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let token = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("accessToken").and_then(|x| x.as_str()))?;
    let account_id = v
        .get("account_id")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("accountId").and_then(|x| x.as_str()))
        .map(|s| s.to_string());
    Some((token.to_string(), account_id))
}

#[cfg(test)]
pub fn openrouter_row_for_test(v: &Value) -> Option<Value> {
    openrouter_row(v)
}

#[cfg(test)]
pub fn deepseek_row_for_test(v: &Value) -> Option<Value> {
    deepseek_row(v)
}

#[cfg(test)]
pub fn siliconflow_row_for_test(v: &Value) -> Option<Value> {
    siliconflow_row(v)
}
