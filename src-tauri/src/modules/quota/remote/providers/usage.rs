use serde_json::{json, Value};
use super::super::common::*;
use super::chat::{claude_login_row, chatgpt_login_row};
use crate::modules::quota::remote::cursor_session_cookie;
use crate::modules::quota::schema::{level_of, CreditQuota};
/// 解析 Cursor `usage-summary` 或旧版 `/api/usage`（支持套餐百分比、Auto/API 分项、On-Demand 超额美元）
pub fn parse_cursor_usage(usage: &Value, source: &str) -> Option<Value> {
    let now = crate::engine::clock::unix_ms();
    let reset_raw = usage.get("billingCycleEnd").and_then(|x| x.as_str());
    let reset = reset_raw
        .map(|s| format_countdown(s, now))
        .unwrap_or_default();
    let reset_at = reset_raw.and_then(parse_rfc3339_ms);
    let plan_name = usage
        .get("membershipType")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    if let Some(plan) = usage.pointer("/individualUsage/plan").filter(|x| x.is_object()) {
        let used_cents = f64_at(usage, "/individualUsage/plan/used").unwrap_or(0.0);
        let lim_cents = f64_at(usage, "/individualUsage/plan/limit").unwrap_or(0.0);
        let total_used_pct = plan
            .get("totalPercentUsed")
            .and_then(|x| x.as_f64())
            .or_else(|| {
                if lim_cents > 0.0 {
                    Some((used_cents / lim_cents * 100.0).clamp(0.0, 100.0))
                } else {
                    None
                }
            });
        let auto_used = plan.get("autoPercentUsed").and_then(|x| x.as_f64());
        let api_used = plan.get("apiPercentUsed").and_then(|x| x.as_f64());

        if let Some(upct) = total_used_pct {
            let rem_pct = (100.0 - upct).clamp(0.0, 100.0);
            let mut wins = vec![json!({
                "label": "套餐",
                "pct": rem_pct.round() as i64,
                "level": level_of(rem_pct),
                "reset": reset,
                "reset_at": reset_at,
                "time_pct": Value::Null,
                "pace": "ok",
                "eta": "",
            })];
            if let Some(au) = auto_used {
                let ap = (100.0 - au).clamp(0.0, 100.0);
                wins.push(json!({
                    "label": "Auto",
                    "pct": ap.round() as i64,
                    "level": level_of(ap),
                    "reset": "",
                    "time_pct": Value::Null,
                    "pace": "ok",
                    "eta": "",
                }));
            }
            if let Some(pu) = api_used {
                let pp = (100.0 - pu).clamp(0.0, 100.0);
                wins.push(json!({
                    "label": "API",
                    "pct": pp.round() as i64,
                    "level": level_of(pp),
                    "reset": "",
                    "time_pct": Value::Null,
                    "pace": "ok",
                    "eta": "",
                }));
            }

            let mut row = percent_row(rem_pct.round() as i64, reset.clone(), "Cursor 官方套餐", source);
            row["windows"] = json!(wins);
            row["reset_at"] = json!(reset_at);
            if !plan_name.is_empty() {
                row["plan"] = json!(plan_name);
            }

            // 套餐美元额度 + On-Demand 超额费用
            let od_used = f64_at(usage, "/individualUsage/onDemand/used").map(|c| c / 100.0);
            let od_lim = f64_at(usage, "/individualUsage/onDemand/limit")
                .map(|c| c / 100.0)
                .filter(|&l| l > 0.0);
            if lim_cents > 0.0 || od_used.unwrap_or(0.0) > 0.0 {
                let used_usd = used_cents / 100.0;
                let lim_usd = if lim_cents > 0.0 { Some(lim_cents / 100.0) } else { None };
                let rem_usd = lim_usd.map(|l| (l - used_usd).max(0.0));
                let credit = CreditQuota {
                    unit: "USD".into(),
                    label: "套餐额度".into(),
                    used: used_usd,
                    limit: lim_usd,
                    remaining: rem_usd,
                    overage_used: od_used.filter(|&u| u > 0.0),
                    overage_limit: od_lim,
                    overage_cost: od_used.filter(|&u| u > 0.0),
                    reset,
                    ..Default::default()
                };
                row["credits"] = credit.to_json();
            }
            return Some(row);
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
            let mut row = percent_row(pct.round() as i64, reset, "Cursor 官方用量", source);
            row["reset_at"] = json!(reset_at);
            return Some(row);
        }
    }
    let rem = remaining?;
    Some(stats_row(
        vec![item("剩余请求", &format!("{rem:.0}"))],
        "Cursor 官方用量",
        source,
    ))
}
/// Cursor 本地 JWT：正确鉴权方式是 Cookie `WorkosCursorSessionToken=<user_id>::<jwt>`，
/// 其中 user_id 由 JWT payload 的 `sub`（`auth0|user_xxx`）解析而来；旧的 Bearer 方式仅作兜底。
pub fn cursor_bearer_row(token: &str) -> Option<Value> {
    if let Some(cookie) = cursor_session_cookie(token) {
        let via_cookie = cached_remote("oauth:cursor:jwt", || {
            let summary = http_get(
                "https://cursor.com/api/usage-summary",
                None,
                Some(&cookie),
                &[("Accept", "application/json"), ("Origin", "https://cursor.com")],
            )?;
            parse_cursor_usage(&summary, "本地令牌")
                .ok_or_else(|| "Cursor usage-summary 解析失败".to_string())
        });
        if via_cookie.is_some() {
            return via_cookie;
        }
    }
    // 兜底：部分旧版本/代理层接受 Authorization: Bearer
    cached_remote("oauth:cursor:bearer", || {
        let summary = http_get(
            "https://cursor.com/api/usage-summary",
            Some(token),
            None,
            &[],
        )?;
        parse_cursor_usage(&summary, "本地令牌")
            .ok_or_else(|| "Cursor usage-summary 解析失败".to_string())
    })
}
fn cursor_login_row(cookies: &str) -> Option<Value> {
    cached_remote("login:cursor", || {
        if let Ok(summary) = http_get("https://cursor.com/api/usage-summary", None, Some(cookies), &[]) {
            if let Some(row) = parse_cursor_usage(&summary, "账号连接") {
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
        parse_cursor_usage(&usage, "账号连接").ok_or_else(|| "Cursor 用量解析失败".to_string())
    })
}
fn trae_login_row(provider: &str, cookies: &str) -> Option<Value> {
    let cache_key = format!("login:{provider}");
    let url = if provider == "trae_cn" {
        "https://api.trae.cn/cloudide/api/v3/common/GetUserQuota"
    } else {
        "https://api.trae.ai/cloudide/api/v3/common/GetUserQuota"
    };
    cached_remote(&cache_key, || {
        let v = http_get(url, None, Some(cookies), &[])?;
        let used = f64_at(&v, "/data/used")
            .or_else(|| f64_at(&v, "/used"))
            .unwrap_or(0.0);
        let lim = f64_at(&v, "/data/limit")
            .or_else(|| f64_at(&v, "/data/total"))
            .or_else(|| f64_at(&v, "/limit"))
            .ok_or_else(|| "Trae 额度上限字段缺失".to_string())?;
        if lim <= 0.0 {
            return Err("Trae 额度上限为 0".into());
        }
        let rem = (lim - used).max(0.0);
        let pct = (rem / lim * 100.0).clamp(0.0, 100.0);
        let mut row = percent_row(pct.round() as i64, String::new(), "Trae 官方额度", "账号连接");
        let credit = CreditQuota {
            unit: "积分".into(),
            label: "月度额度".into(),
            used,
            limit: Some(lim),
            remaining: Some(rem),
            ..Default::default()
        };
        row["credits"] = credit.to_json();
        Ok(row)
    })
}
pub fn login_row(provider: &str, cookies: &str) -> Option<Value> {
    match provider {
        "claude" => claude_login_row(cookies),
        "chatgpt" => chatgpt_login_row(cookies),
        "cursor" => cursor_login_row(cookies),
        "trae" | "trae_cn" => trae_login_row(provider, cookies),
        _ => None,
    }
}
pub fn parse_kiro_usage_limits(v: &Value, now_ms: i64) -> Option<Value> {
    let list = v
        .get("usageBreakdownList")
        .and_then(|x| x.as_array())?;
    let first = list.first()?;
    let plan_used = first
        .get("currentUsageWithPrecision")
        .and_then(|x| x.as_f64())
        .or_else(|| first.get("currentUsage").and_then(|x| x.as_f64()))
        .unwrap_or(0.0);
    let plan_limit = first
        .get("usageLimitWithPrecision")
        .and_then(|x| x.as_f64())
        .or_else(|| first.get("usageLimit").and_then(|x| x.as_f64()))
        .unwrap_or(0.0);
    if plan_limit <= 0.0 {
        return None;
    }

    let rem = (plan_limit - plan_used).max(0.0);
    let pct_f = (rem / plan_limit * 100.0).clamp(0.0, 100.0);

    let reset_secs = v
        .get("nextDateReset")
        .and_then(|x| x.as_f64())
        .or_else(|| first.get("nextDateReset").and_then(|x| x.as_f64()));
    let reset = reset_secs
        .map(|sec| format_countdown_secs(sec as i64 - (now_ms / 1000)))
        .unwrap_or_default();
    let reset_at_ms = reset_secs.map(|sec| {
        let sec = sec as i64;
        if sec.abs() < 1_000_000_000_000 {
            sec * 1000
        } else {
            sec
        }
    });

    let mut bonus_used = 0.0;
    let mut bonus_total = 0.0;
    if let Some(bonuses) = first.get("bonuses").and_then(|x| x.as_array()) {
        for b in bonuses {
            bonus_used += b.get("currentUsage").and_then(|x| x.as_f64()).unwrap_or(0.0);
            bonus_total += b.get("usageLimit").and_then(|x| x.as_f64()).unwrap_or(0.0);
        }
    }

    let overage_used = first
        .get("currentOveragesWithPrecision")
        .and_then(|x| x.as_f64())
        .or_else(|| first.get("currentOverages").and_then(|x| x.as_f64()))
        .filter(|&u| u > 0.0);
    let overage_cap = first
        .get("overageCapWithPrecision")
        .and_then(|x| x.as_f64())
        .or_else(|| first.get("overageCap").and_then(|x| x.as_f64()))
        .filter(|&c| c > 0.0);
    let overage_rate = first.get("overageRate").and_then(|x| x.as_f64());
    let overage_cost = match (overage_used, overage_rate) {
        (Some(u), Some(r)) if r > 0.0 => Some(u * r),
        _ => None,
    };

    let plan_name = v
        .pointer("/subscriptionInfo/subscriptionTitle")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    let credit = CreditQuota {
        unit: "积分".into(),
        label: "Kiro 套餐积分".into(),
        used: plan_used,
        limit: Some(plan_limit),
        remaining: Some(rem),
        bonus_used: (bonus_total > 0.0).then_some(bonus_used),
        bonus_total: (bonus_total > 0.0).then_some(bonus_total),
        overage_used,
        overage_limit: overage_cap,
        overage_cost,
        reset: reset.clone(),
    };

    let mut row = percent_row(
        pct_f.round() as i64,
        reset.clone(),
        &format!("剩余 {:.0} / {:.0} 积分", rem, plan_limit),
        "Kiro API",
    );
    row["windows"] = json!([{
        "label": "积分",
        "pct": pct_f.round() as i64,
        "level": level_of(pct_f),
        "reset": reset,
        "reset_at": reset_at_ms,
        "time_pct": Value::Null,
        "pace": "ok",
        "eta": "",
    }]);
    row["reset_at"] = json!(reset_at_ms);
    row["credits"] = credit.to_json();
    if !plan_name.is_empty() {
        row["plan"] = json!(plan_name);
    }
    Some(row)
}
pub fn kiro_usage_limits_row(token: &str, profile_arn: Option<&str>) -> Option<Value> {
    cached_remote("oauth:kiro", || {
        let url = if profile_arn
            .map(|a| a.contains("eu-central-1"))
            .unwrap_or(false)
        {
            "https://q.eu-central-1.amazonaws.com/"
        } else {
            "https://codewhisperer.us-east-1.amazonaws.com/"
        };
        let body = match profile_arn {
            Some(arn) => json!({ "profileArn": arn, "origin": "AI_EDITOR", "resourceType": "AGENTIC_REQUEST" }),
            None => json!({ "origin": "AI_EDITOR", "resourceType": "AGENTIC_REQUEST" }),
        };
        let v = http_post_json(
            url,
            Some(token),
            None,
            &[("X-Amz-Target", "AmazonCodeWhispererService.GetUsageLimits")],
            &body,
        )?;
        let now = crate::engine::clock::unix_ms();
        parse_kiro_usage_limits(&v, now).ok_or_else(|| "Kiro GetUsageLimits 解析失败".to_string())
    })
}
pub fn parse_gemini_quota(v: &Value, now_ms: i64) -> Option<Value> {
    let buckets = v
        .get("buckets")
        .or_else(|| v.pointer("/data/buckets"))
        .and_then(|x| x.as_array())?;
    let mut best_pro: Option<(f64, String, Option<i64>)> = None;
    let mut best_flash: Option<(f64, String, Option<i64>)> = None;
    let mut best_lite: Option<(f64, String, Option<i64>)> = None;

    for b in buckets {
        let mid = b
            .get("modelId")
            .or_else(|| b.get("model_id"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let frac = b
            .get("remainingFraction")
            .or_else(|| b.get("remaining_fraction"))
            .and_then(|x| x.as_f64());
        let Some(frac) = frac else { continue };
        let pct_f = (frac * 100.0).clamp(0.0, 100.0);
        let reset_raw = b
            .get("resetTime")
            .or_else(|| b.get("reset_time"))
            .and_then(|x| x.as_str());
        let reset = reset_raw
            .map(|s| format_countdown(s, now_ms))
            .unwrap_or_default();
        let reset_at = reset_raw.and_then(parse_rfc3339_ms);

        let slot = if mid.contains("flash-lite") {
            &mut best_lite
        } else if mid.contains("flash") {
            &mut best_flash
        } else if mid.contains("pro") {
            &mut best_pro
        } else {
            continue;
        };
        if slot.as_ref().map(|(p, _, _)| pct_f < *p).unwrap_or(true) {
            *slot = Some((pct_f, reset, reset_at));
        }
    }

    let mut windows = Vec::new();
    let mut worst: Option<(f64, String, Option<i64>)> = None;
    for (label, slot) in [("Pro", best_pro), ("Flash", best_flash), ("Lite", best_lite)] {
        if let Some((pct_f, reset, reset_at)) = slot {
            if worst.as_ref().map(|(w, _, _)| pct_f < *w).unwrap_or(true) {
                worst = Some((pct_f, reset.clone(), reset_at));
            }
            windows.push(json!({
                "label": label,
                "pct": pct_f.round() as i64,
                "level": level_of(pct_f),
                "reset": reset,
                "reset_at": reset_at,
                "time_pct": Value::Null,
                "pace": "ok",
                "eta": "",
            }));
        }
    }

    let (best_pct, best_reset, best_reset_at) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, "Gemini 24h 配额", "Gemini OAuth");
    row["windows"] = json!(windows);
    row["reset_at"] = json!(best_reset_at);
    Some(row)
}
pub fn gemini_oauth_row(token: &str) -> Option<Value> {
    cached_remote("oauth:gemini", || {
        let v = http_post_json(
            "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota",
            Some(token),
            None,
            &[],
            &json!({}),
        )?;
        let now = crate::engine::clock::unix_ms();
        parse_gemini_quota(&v, now).ok_or_else(|| "Gemini 配额解析失败".to_string())
    })
}
pub fn parse_agy_usage(v: &Value, now_ms: i64) -> Option<Value> {
    let groups_arr = v
        .pointer("/command/data/groups")
        .or_else(|| v.pointer("/data/groups"))
        .or_else(|| v.get("groups"))
        .and_then(|x| x.as_array())?;

    let mut out_groups = Vec::new();
    let mut flat_windows = Vec::new();
    let mut worst: Option<(f64, String, Option<i64>)> = None;

    for g in groups_arr {
        let gname = g
            .get("title")
            .or_else(|| g.get("label"))
            .or_else(|| g.get("name"))
            .or_else(|| g.get("id"))
            .and_then(|x| x.as_str())
            .unwrap_or("Models")
            .trim()
            .to_string();
        let buckets = g
            .get("buckets")
            .or_else(|| g.get("limits"))
            .and_then(|x| x.as_array());
        let Some(buckets) = buckets else { continue };

        let mut wins = Vec::new();
        for b in buckets {
            let frac = b
                .get("remaining_fraction")
                .or_else(|| b.get("remainingFraction"))
                .and_then(|x| x.as_f64())
                .or_else(|| {
                    b.get("remaining_percent")
                        .and_then(|x| x.as_f64())
                        .map(|p| p / 100.0)
                });
            let Some(frac) = frac else { continue };
            let pct_f = (frac * 100.0).clamp(0.0, 100.0);
            let pct = pct_f.round() as i64;

            let raw_id = b
                .get("label")
                .or_else(|| b.get("id"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let low = raw_id.to_ascii_lowercase();
            let (label, span_ms) = if low.contains("week") || low.contains("7d") {
                ("周", 7 * 86_400_000i64)
            } else if low.contains("5h") || low.contains("five") || low.contains("hour") {
                ("5h", 5 * 3_600_000i64)
            } else if !raw_id.is_empty() {
                (raw_id, 5 * 3_600_000i64)
            } else {
                ("额度", 5 * 3_600_000i64)
            };

            let resets_raw = b
                .get("reset_time")
                .or_else(|| b.get("resetTime"))
                .or_else(|| b.get("resets_at"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let has_reset = !resets_raw.is_empty() && !resets_raw.starts_with("1970-01-01");
            let reset = if has_reset {
                format_countdown(resets_raw, now_ms)
            } else {
                String::new()
            };

            let (time_pct, pace, eta) = if has_reset {
                if let Some(target) = parse_rfc3339_ms(resets_raw) {
                    compute_pace(1.0 - frac.clamp(0.0, 1.0), pct, target - now_ms, span_ms)
                } else {
                    (None, "ok", String::new())
                }
            } else {
                (None, "ok", String::new())
            };

            let reset_at_ms = if has_reset { parse_rfc3339_ms(resets_raw) } else { None };

            if worst.as_ref().map(|(w, _, _)| pct_f < *w).unwrap_or(true) {
                worst = Some((pct_f, reset.clone(), reset_at_ms));
            }
            let w_obj = json!({
                "label": label,
                "pct": pct,
                "level": level_of(pct_f),
                "reset": reset,
                "reset_at": reset_at_ms,
                "time_pct": time_pct,
                "pace": pace,
                "eta": eta,
            });
            flat_windows.push(w_obj.clone());
            wins.push(w_obj);
        }

        if !wins.is_empty() {
            out_groups.push(json!({
                "name": gname,
                "windows": wins,
            }));
        }
    }

    let (best_pct, best_reset, best_reset_at) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, "", "agy CLI");
    row["groups"] = json!(out_groups);
    row["windows"] = json!(flat_windows);
    row["reset_at"] = json!(best_reset_at);

    // 若 agy 输出附带 AI Credits，则写入 credits 维度
    if let Some(rem) = f64_at(v, "/command/data/ai_credits/remaining")
        .or_else(|| f64_at(v, "/data/ai_credits/remaining"))
        .or_else(|| f64_at(v, "/ai_credits/remaining"))
        .or_else(|| f64_at(v, "/command/data/credits/remaining"))
    {
        let lim = f64_at(v, "/command/data/ai_credits/total")
            .or_else(|| f64_at(v, "/data/ai_credits/total"))
            .or_else(|| f64_at(v, "/ai_credits/total"));
        let credit = CreditQuota {
            unit: "积分".into(),
            label: "AI Credits".into(),
            used: lim.map(|l| (l - rem).max(0.0)).unwrap_or(0.0),
            limit: lim,
            remaining: Some(rem),
            ..Default::default()
        };
        row["credits"] = credit.to_json();
    }
    Some(row)
}
fn find_agy_binary() -> Option<std::path::PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["agy.exe", "agy.cmd", "agy"] {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE") {
        for rel in [
            ".local\\bin\\agy.exe",
            ".local\\bin\\agy.cmd",
            "AppData\\Roaming\\npm\\agy.cmd",
        ] {
            let p = std::path::PathBuf::from(&home).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}
pub fn has_agy_binary() -> bool {
    find_agy_binary().is_some()
}
pub fn antigravity_cli_row() -> Option<Value> {
    let bin = find_agy_binary()?;
    cached_remote("cli:antigravity", || {
        let mut cmd = if bin
            .extension()
            .and_then(|s| s.to_str())
            .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
            .unwrap_or(false)
        {
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", &bin.to_string_lossy(), "usage", "--json"]);
            c
        } else {
            let mut c = std::process::Command::new(&bin);
            c.args(["usage", "--json"]);
            c
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = run_cli_with_timeout(&mut cmd, CLI_TIMEOUT)
            .map_err(|e| format!("执行 agy 失败：{e}"))?;
        if !out.status.success() {
            return Err("agy usage 返回非零状态".into());
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let start = stdout.find('{').ok_or_else(|| "agy 输出不含 JSON".to_string())?;
        let v: Value =
            serde_json::from_str(&stdout[start..]).map_err(|e| format!("JSON 解析失败：{e}"))?;
        let now = crate::engine::clock::unix_ms();
        parse_agy_usage(&v, now).ok_or_else(|| "agy usage 字段为空".to_string())
    })
}
