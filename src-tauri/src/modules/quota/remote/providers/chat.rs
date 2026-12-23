use serde_json::{json, Value};
use super::super::common::*;
use crate::modules::quota::schema::{level_of, CreditQuota};
pub fn parse_dual_windows(v: &Value, now_ms: i64) -> Option<(i64, String, Vec<Value>, Option<i64>)> {
    let specs = [
        ("five_hour", "5h", 5 * 3_600_000i64),
        ("seven_day", "7d", 7 * 86_400_000i64),
        ("seven_day_sonnet", "Sonnet", 7 * 86_400_000i64),
        ("seven_day_opus", "Opus", 7 * 86_400_000i64),
    ];
    let mut windows = Vec::new();
    let mut worst: Option<(f64, String, Option<i64>)> = None;

    for (key, label, span_ms) in specs {
        let Some(w) = v.pointer(&format!("/{key}")) else {
            continue;
        };
        if w.is_null() {
            continue;
        }
        let util = w
            .get("utilization")
            .and_then(|x| x.as_f64())
            .map(|x| if x > 1.0 { x / 100.0 } else { x })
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

        let (time_pct, pace, eta) = if let Some(target) = parse_rfc3339_ms(resets_raw) {
            compute_pace(util, pct, target - now_ms, span_ms)
        } else {
            (None, "ok", String::new())
        };
        let reset_at_ms = parse_rfc3339_ms(resets_raw);

        if worst.as_ref().map(|(b, _, _)| pct_f < *b).unwrap_or(true) {
            worst = Some((pct_f, reset.clone(), reset_at_ms));
        }
        windows.push(json!({
            "label": label,
            "pct": pct,
            "level": level_of(pct_f),
            "reset": reset,
            "reset_at": reset_at_ms,
            "time_pct": time_pct,
            "pace": pace,
            "eta": eta,
        }));
    }

    let (best_pct, best_reset, best_reset_at) = worst?;
    Some((best_pct.round() as i64, best_reset, windows, best_reset_at))
}

pub(crate) fn parse_claude_usage(v: &Value, note: &str, source: &str) -> Option<Value> {
    let now = crate::engine::clock::unix_ms();
    let (pct, reset, windows, reset_at) = parse_dual_windows(v, now)?;
    let mut row = percent_row(pct, reset, note, source);
    row["windows"] = json!(windows);
    row["reset_at"] = json!(reset_at);

    // 解析 extra_usage（Claude Extra Usage / Overage 封顶）
    if let Some(ex) = v.get("extra_usage").filter(|x| x.is_object()) {
        let enabled = ex.get("is_enabled").and_then(|x| x.as_bool()).unwrap_or(true);
        let used = ex
            .get("used_credits")
            .and_then(|x| x.as_f64())
            .map(|c| c / 100.0)
            .unwrap_or(0.0);
        let lim = ex
            .get("monthly_limit")
            .and_then(|x| x.as_f64())
            .map(|c| c / 100.0)
            .filter(|&l| l > 0.0);
        if enabled && (used > 0.0 || lim.is_some()) {
            let rem = lim.map(|l| (l - used).max(0.0));
            let credit = CreditQuota {
                unit: "USD".into(),
                label: "Extra Usage".into(),
                used,
                limit: lim,
                remaining: rem,
                ..Default::default()
            };
            row["credits"] = credit.to_json();
        }
    }
    Some(row)
}
fn parse_codex_window(w: &Value, default_label: &str, now_ms: i64) -> Option<(f64, String, Value, Option<i64>)> {
    if !w.is_object() {
        return None;
    }
    let used_pct = w
        .get("used_percent")
        .and_then(|x| x.as_f64())
        .or_else(|| w.get("utilization").and_then(|x| x.as_f64()).map(|u| if u <= 1.0 { u * 100.0 } else { u }))?;
    let util = (used_pct / 100.0).clamp(0.0, 1.0);
    let pct_f = ((1.0 - util) * 100.0).clamp(0.0, 100.0);
    let pct = pct_f.round() as i64;

    let window_secs = w
        .get("limit_window_seconds")
        .and_then(|x| x.as_i64())
        .unwrap_or(if default_label == "7d" { 7 * 86_400 } else { 5 * 3_600 });
    let label = if window_secs >= 6 * 86_400 {
        "7d"
    } else if window_secs >= 20 * 3_600 {
        "24h"
    } else if window_secs > 0 {
        let hrs = (window_secs + 1800) / 3600;
        if hrs == 5 { "5h" } else { default_label }
    } else {
        default_label
    };

    let rem_secs = w
        .get("reset_after_seconds")
        .and_then(|x| x.as_i64())
        .or_else(|| {
            w.get("reset_at")
                .and_then(|x| x.as_i64())
                .map(|ep| ep - (now_ms / 1000))
        })
        .or_else(|| {
            w.get("resets_at")
                .and_then(|x| x.as_str())
                .and_then(parse_rfc3339_ms)
                .map(|ms| (ms - now_ms) / 1000)
        });
    let reset = rem_secs
        .map(format_countdown_secs)
        .unwrap_or_default();
    let (time_pct, pace, eta) = match rem_secs {
        Some(rs) => compute_pace(util, pct, rs * 1000, window_secs * 1000),
        None => (None, "ok", String::new()),
    };

    let reset_at_ms = rem_secs.map(|rs| now_ms + rs * 1000);
    let obj = json!({
        "label": label,
        "pct": pct,
        "level": level_of(pct_f),
        "reset": reset,
        "reset_at": reset_at_ms,
        "time_pct": time_pct,
        "pace": pace,
        "eta": eta,
    });
    Some((pct_f, reset, obj, reset_at_ms))
}

pub fn parse_codex_wham_usage(v: &Value, now_ms: i64, note: &str, source: &str) -> Option<Value> {
    let mut windows = Vec::new();
    let mut worst: Option<(f64, String, Option<i64>)> = None;

    if let Some(rl) = v.get("rate_limit").filter(|x| x.is_object()) {
        for (k, lbl) in [("primary_window", "5h"), ("secondary_window", "7d")] {
            if let Some(w) = rl.get(k) {
                if let Some((pct_f, reset, obj, reset_at)) = parse_codex_window(w, lbl, now_ms) {
                    if worst.as_ref().map(|(b, _, _)| pct_f < *b).unwrap_or(true) {
                        worst = Some((pct_f, reset, reset_at));
                    }
                    windows.push(obj);
                }
            }
        }
    }
    if let Some(cr) = v.pointer("/code_review_rate_limit/primary_window") {
        if let Some((pct_f, reset, mut obj, reset_at)) = parse_codex_window(cr, "Review", now_ms) {
            obj["label"] = json!("Review");
            if worst.as_ref().map(|(b, _, _)| pct_f < *b).unwrap_or(true) {
                worst = Some((pct_f, reset, reset_at));
            }
            windows.push(obj);
        }
    }

    // 兜底兼容根路径 five_hour / seven_day
    if windows.is_empty() {
        if let Some((pct, reset, wins, reset_at)) = parse_dual_windows(v, now_ms) {
            worst = Some((pct as f64, reset, reset_at));
            windows = wins;
        }
    }

    let (best_pct, best_reset, best_reset_at) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, note, source);
    row["windows"] = json!(windows);
    row["reset_at"] = json!(best_reset_at);

    if let Some(plan) = v.get("plan_type").and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
        row["plan"] = json!(plan);
    }

    // 解析 credits.balance
    if let Some(cred) = v.get("credits").filter(|x| x.is_object()) {
        let has = cred.get("has_credits").and_then(|x| x.as_bool()).unwrap_or(false);
        let bal = cred
            .get("balance")
            .and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse::<f64>().ok()));
        if has || bal.is_some() {
            if let Some(b) = bal {
                let c = CreditQuota {
                    unit: "积分".into(),
                    label: "Codex Credits".into(),
                    used: 0.0,
                    limit: None,
                    remaining: Some(b),
                    ..Default::default()
                };
                row["credits"] = c.to_json();
            }
        }
    }
    Some(row)
}
pub(crate) fn claude_login_row(cookies: &str) -> Option<Value> {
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
        parse_claude_usage(&usage, "Claude 官方用量", "账号连接")
            .ok_or_else(|| "用量解析失败".to_string())
    })
}
pub(crate) fn chatgpt_login_row(cookies: &str) -> Option<Value> {
    cached_remote("login:chatgpt", || {
        let usage = http_get(
            "https://chatgpt.com/backend-api/wham/usage",
            None,
            Some(cookies),
            &[],
        )?;
        let now = crate::engine::clock::unix_ms();
        parse_codex_wham_usage(&usage, now, "ChatGPT 官方用量", "账号连接")
            .ok_or_else(|| "用量解析失败".to_string())
    })
}
pub fn claude_oauth_row(token: &str) -> Option<Value> {
    cached_remote("oauth:claude", || {
        let v = http_get(
            "https://api.anthropic.com/api/oauth/usage",
            Some(token),
            None,
            &[("anthropic-beta", "oauth-2025-04-20")],
        )?;
        parse_claude_usage(&v, "Claude 官方用量", "本地 OAuth")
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
        let now = crate::engine::clock::unix_ms();
        parse_codex_wham_usage(&v, now, "ChatGPT 官方用量", "本地 OAuth")
            .ok_or_else(|| "Codex OAuth 解析失败".to_string())
    })
}
#[allow(dead_code)]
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
#[allow(dead_code)]
pub fn parse_codex_auth(text: &str) -> Option<(String, Option<String>)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let tokens = v.get("tokens").unwrap_or(&v);
    let token = tokens
        .get("access_token")
        .and_then(|x| x.as_str())
        .or_else(|| tokens.get("accessToken").and_then(|x| x.as_str()))
        .or_else(|| v.get("access_token").and_then(|x| x.as_str()))
        .or_else(|| v.get("accessToken").and_then(|x| x.as_str()))?;
    if token.trim().is_empty() {
        return None;
    }
    let account_id = tokens
        .get("account_id")
        .and_then(|x| x.as_str())
        .or_else(|| tokens.get("accountId").and_then(|x| x.as_str()))
        .or_else(|| v.get("account_id").and_then(|x| x.as_str()))
        .or_else(|| v.get("accountId").and_then(|x| x.as_str()))
        .map(|s| s.to_string());
    Some((token.to_string(), account_id))
}
