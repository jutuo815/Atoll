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

fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    let days = crate::engine::clock::days_from_civil(y, m, d)
        - crate::engine::clock::days_from_civil(1970, 1, 1);
    Some(days * 86_400_000 + hh * 3_600_000 + mm * 60_000 + ss * 1_000)
}

/// 将 resets_at 格式化成精准倒计时（如 "2h 18m" / "42m" / "3d 4h"），解析失败退回短日期
pub fn format_countdown(resets_at: &str, now_ms: i64) -> String {
    if let Some(target) = parse_rfc3339_ms(resets_at) {
        let diff_s = ((target - now_ms) / 1000).max(0);
        if diff_s < 60 {
            return "即将重置".into();
        }
        let mins = diff_s / 60;
        if mins < 60 {
            return format!("{mins}m");
        }
        let hrs = mins / 60;
        let rem_m = mins % 60;
        if hrs < 24 {
            return if rem_m > 0 {
                format!("{hrs}h {rem_m}m")
            } else {
                format!("{hrs}h")
            };
        }
        let days = hrs / 24;
        let rem_h = hrs % 24;
        return if rem_h > 0 {
            format!("{days}d {rem_h}h")
        } else {
            format!("{days}d")
        };
    }
    short_day(resets_at)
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

/// Moonshot (Kimi)：data.available_balance
fn moonshot_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/available_balance").or_else(|| f64_at(v, "/data/cash_balance"))?;
    Some(stats_row(
        vec![item("可用余额", &format!("¥{balance:.2}"))],
        &format!("Moonshot 余额 ¥{balance:.2}"),
        "API Key",
    ))
}

/// 智谱 GLM：兼容通用余额字段
fn zhipu_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance")
        .or_else(|| f64_at(v, "/balance"))
        .or_else(|| f64_at(v, "/data/available_balance"))?;
    Some(stats_row(
        vec![item("账户余额", &format!("¥{balance:.2}"))],
        &format!("智谱余额 ¥{balance:.2}"),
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
        "moonshot" => http_get(
            "https://api.moonshot.cn/v1/users/me/balance",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| moonshot_row(&v)),
        "zhipu" => http_get(
            "https://open.bigmodel.cn/api/paas/v4/account/balance",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| zhipu_row(&v)),
        _ => None,
    };
    if let Some(ref r) = row {
        accounts::cache_put(&cache_key, r.clone());
    }
    row
}

// ── 官方双窗口（5h + 7d）+ 消耗节奏标尺（Pacing）解析 ──────────────────────

/// 解析 5h / 7d 双窗口，返回 `(最紧剩余 pct, 最紧重置倒计时, windows 数组)`。
pub fn parse_dual_windows(v: &Value, now_ms: i64) -> Option<(i64, String, Vec<Value>)> {
    let specs = [
        ("five_hour", "5h", 5 * 3_600_000i64),
        ("seven_day", "7d", 7 * 86_400_000i64),
    ];
    let mut windows = Vec::new();
    let mut worst: Option<(f64, String)> = None;

    for (key, label, span_ms) in specs {
        let Some(w) = v.pointer(&format!("/{key}")) else {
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
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let pct_f = ((1.0 - util) * 100.0).clamp(0.0, 100.0);
        let pct = pct_f.round() as i64;
        let resets_raw = w.get("resets_at").and_then(|x| x.as_str()).unwrap_or("");
        let reset = if resets_raw.is_empty() {
            String::new()
        } else {
            format_countdown(resets_raw, now_ms)
        };

        // 节奏标尺：用 resets_at 反推窗口已流逝比例，判断消耗是否超速
        let (time_pct, pace, eta) = if let Some(target) = parse_rfc3339_ms(resets_raw) {
            let rem_ms = (target - now_ms).clamp(0, span_ms);
            let elapsed_ms = (span_ms - rem_ms).max(0);
            let time_ratio = elapsed_ms as f64 / span_ms as f64;
            let tp = (time_ratio * 100.0).round() as i64;
            if util - time_ratio > 0.15 && pct < 85 {
                let eta_str = if util > 0.05 && time_ratio > 0.02 {
                    let rate = util / (elapsed_ms as f64 / 60_000.0); // per minute
                    let rem_util = (1.0 - util).max(0.0);
                    let eta_min = (rem_util / rate).round() as i64;
                    if eta_min > 0 && eta_min < 24 * 60 {
                        if eta_min >= 60 {
                            format!("约 {}h{}m 触顶", eta_min / 60, eta_min % 60)
                        } else {
                            format!("约 {eta_min}m 触顶")
                        }
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                (Some(tp), "fast", eta_str)
            } else {
                (Some(tp), "ok", String::new())
            }
        } else {
            (None, "ok", String::new())
        };

        if worst.as_ref().map(|(b, _)| pct_f < *b).unwrap_or(true) {
            worst = Some((pct_f, reset.clone()));
        }
        windows.push(json!({
            "label": label,
            "pct": pct,
            "level": level_of(pct_f),
            "reset": reset,
            "time_pct": time_pct,
            "pace": pace,
            "eta": eta,
        }));
    }

    let (best_pct, best_reset) = worst?;
    Some((best_pct.round() as i64, best_reset, windows))
}

fn dual_percent_row(v: &Value, note: &str, source: &str) -> Option<Value> {
    let now = crate::engine::clock::unix_ms();
    let (pct, reset, windows) = parse_dual_windows(v, now)?;
    let mut row = percent_row(pct, reset, note, source);
    row["windows"] = json!(windows);
    Some(row)
}

/// 带 3 分钟缓存 + 429 指数退避 + 陈旧兜底的远程查询包装器
fn cached_remote<F>(cache_key: &str, fetch: F) -> Option<Value>
where
    F: FnOnce() -> Result<Value, String>,
{
    if let Some(hit) = accounts::cache_get_ttl(cache_key, accounts::OAUTH_CACHE_TTL) {
        return Some(hit);
    }
    if accounts::is_backed_off(cache_key) {
        if let Some((mut stale, age_s)) = accounts::cache_get_stale(cache_key) {
            stale["note"] = json!(format!("缓存 · {} 分钟前", (age_s / 60).max(1)));
            return Some(stale);
        }
        return None;
    }
    match fetch() {
        Ok(row) => {
            accounts::cache_put(cache_key, row.clone());
            Some(row)
        }
        Err(e) => {
            if e.contains("HTTP 429") {
                accounts::record_rate_limit(cache_key);
            }
            if let Some((mut stale, age_s)) = accounts::cache_get_stale(cache_key) {
                stale["note"] = json!(format!("缓存 · {} 分钟前", (age_s / 60).max(1)));
                return Some(stale);
            }
            None
        }
    }
}

// ── 登录会话查询（cookie 已存本地，3 分钟缓存防 429）────────────────────────

fn claude_login_row(cookies: &str) -> Option<Value> {
    cached_remote("login:claude", || {
        let orgs = http_get("https://claude.ai/api/organizations", None, Some(cookies), &[])?;
        let arr = orgs
            .get("data")
            .and_then(|x| x.as_array())
            .or_else(|| orgs.as_array())
            .ok_or_else(|| "无组织列表".to_string())?;
        let uuid = arr
            .first()
            .and_then(|o| o.get("uuid"))
            .and_then(|x| x.as_str())
            .ok_or_else(|| "无组织 uuid".to_string())?;
        let usage = http_get(
            &format!("https://claude.ai/api/organizations/{uuid}/usage"),
            None,
            Some(cookies),
            &[],
        )?;
        dual_percent_row(&usage, "Claude 官方用量", "账号连接")
            .ok_or_else(|| "用量解析失败".to_string())
    })
}

fn chatgpt_login_row(cookies: &str) -> Option<Value> {
    cached_remote("login:chatgpt", || {
        let usage = http_get(
            "https://chatgpt.com/backend-api/wham/usage",
            None,
            Some(cookies),
            &[],
        )?;
        dual_percent_row(&usage, "ChatGPT 官方用量", "账号连接")
            .ok_or_else(|| "用量解析失败".to_string())
    })
}

fn parse_cursor_usage(usage: &Value) -> Option<Value> {
    // 2025-2026 新版 usage-summary：individualUsage.plan.{used, limit}
    if let (Some(used), Some(lim)) = (
        f64_at(usage, "/individualUsage/plan/used"),
        f64_at(usage, "/individualUsage/plan/limit"),
    ) {
        if lim > 0.0 {
            let rem = (lim - used).max(0.0);
            let pct = (rem / lim * 100.0).clamp(0.0, 100.0);
            let reset = usage
                .get("billingCycleEnd")
                .and_then(|x| x.as_str())
                .map(|s| format_countdown(s, crate::engine::clock::unix_ms()))
                .unwrap_or_default();
            return Some(percent_row(
                pct.round() as i64,
                reset,
                "Cursor 官方套餐",
                "账号连接",
            ));
        }
    }
    // 兼容旧版 /api/usage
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

fn cursor_login_row(cookies: &str) -> Option<Value> {
    cached_remote("login:cursor", || {
        // 优先尝试 2025-2026 新版 usage-summary
        if let Ok(summary) = http_get("https://cursor.com/api/usage-summary", None, Some(cookies), &[]) {
            if let Some(row) = parse_cursor_usage(&summary) {
                return Ok(row);
            }
        }
        let token = cookies
            .split(';')
            .find_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                if k.trim() == "WorkosCursorSessionToken" {
                    Some(v.trim().to_string())
                } else {
                    None
                }
            })
            .ok_or_else(|| "缺 WorkosCursorSessionToken".to_string())?;
        let ident = token.split("::").next().unwrap_or("");
        let user = ident.strip_prefix("user_").unwrap_or(ident);
        let usage = http_get(
            &format!("https://cursor.com/api/usage?user={user}"),
            None,
            Some(cookies),
            &[],
        )?;
        parse_cursor_usage(&usage).ok_or_else(|| "Cursor 用量解析失败".to_string())
    })
}

pub fn login_row(provider: &str, cookies: &str) -> Option<Value> {
    match provider {
        "claude" => claude_login_row(cookies),
        "chatgpt" => chatgpt_login_row(cookies),
        "cursor" => cursor_login_row(cookies),
        _ => None,
    }
}

// ── 本机已有 OAuth 凭证（~/.claude、~/.codex，3 分钟缓存防 429）────────────

pub fn claude_oauth_row(token: &str) -> Option<Value> {
    cached_remote("oauth:claude", || {
        let v = http_get(
            "https://api.anthropic.com/api/oauth/usage",
            Some(token),
            None,
            &[("anthropic-beta", "oauth-2025-04-20")],
        )?;
        dual_percent_row(&v, "Claude 官方用量", "本地会话")
            .ok_or_else(|| "Claude OAuth 解析失败".to_string())
    })
}

pub fn codex_oauth_row(token: &str, account_id: Option<&str>) -> Option<Value> {
    cached_remote("oauth:codex", || {
        let extra: Vec<(&str, &str)> = account_id
            .map(|a| ("ChatGPT-Account-Id", a))
            .into_iter()
            .collect();
        let v = http_get(
            "https://chatgpt.com/backend-api/wham/usage",
            Some(token),
            None,
            extra.as_slice(),
        )?;
        dual_percent_row(&v, "ChatGPT 官方用量", "本地会话")
            .ok_or_else(|| "Codex OAuth 解析失败".to_string())
    })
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
