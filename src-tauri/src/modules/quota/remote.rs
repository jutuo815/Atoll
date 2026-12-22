// Layer 2 & 本地凭证远程采集（3 分钟 OAuth/会话缓存、30 分钟 API Key 缓存、429 指数退避 + 陈旧快照兜底）。
//
// 覆盖：
//   · API Key 余额：OpenRouter / DeepSeek / SiliconFlow / Moonshot / 智谱 / MiniMax
//   · Claude Code：OAuth / Cookie（5h + 7d + 分模型周限 Sonnet/Opus + Extra Usage 超额）
//   · Codex：修复嵌套 `~/.codex/auth.json` + `wham/usage`（primary/secondary 窗口 + code_review + credits）
//   · Cursor：免登 `state.vscdb` JWT / Cookie（套餐总/Auto/API 百分比 + On-Demand 超额美元）
//   · Antigravity：`agy usage --json`（分组 5h/周 + AI Credits）
//   · Kiro：只读本地令牌调 `AmazonCodeWhispererService.GetUsageLimits`（套餐/赠送/超额积分）
//   · Gemini：独立 `~/.gemini/oauth_creds.json` 查 24h Pro / Flash / Flash Lite 配额
//   · Trae / Trae CN：登录会话查月度额度/积分

use serde_json::{json, Value};
use std::time::Duration;

use super::accounts;
use super::schema::{level_of, CreditQuota, SubBalance};

const HTTP_TIMEOUT: Duration = Duration::from_millis(6_000);

fn http_get(
    url: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build();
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

fn http_post_json(
    url: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
    payload: &Value,
) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT).build();
    let mut req = agent.post(url).set("Content-Type", "application/json");
    if let Some(b) = bearer {
        req = req.set("Authorization", &format!("Bearer {b}"));
    }
    if let Some(c) = cookie {
        req = req.set("Cookie", c);
    }
    for (k, v) in extra {
        req = req.set(k, v);
    }
    match req.send_string(&payload.to_string()) {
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

pub fn format_countdown_secs(diff_s: i64) -> String {
    let diff_s = diff_s.max(0);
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
    if rem_h > 0 {
        format!("{days}d {rem_h}h")
    } else {
        format!("{days}d")
    }
}

/// 将 resets_at 格式化成精准倒计时（如 "2h 18m" / "42m" / "3d 4h"），解析失败退回短日期
pub fn format_countdown(resets_at: &str, now_ms: i64) -> String {
    if let Some(target) = parse_rfc3339_ms(resets_at) {
        return format_countdown_secs((target - now_ms) / 1000);
    }
    short_day(resets_at)
}

fn f64_at(v: &Value, ptr: &str) -> Option<f64> {
    let node = v.pointer(ptr)?;
    node.as_f64().or_else(|| node.as_str()?.parse::<f64>().ok())
}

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
        "freshness": "live",
    })
}

fn stats_row(items: Vec<Value>, note: &str, source: &str) -> Value {
    json!({
        "app": "", "name": "", "kind": "stats",
        "pct": 0, "level": "", "reset": "",
        "note": note, "items": items, "source": source,
        "freshness": "live",
    })
}

// ── API Key 余额解析（纯函数，测试直接喂 JSON 字符串）───────────────────────

fn openrouter_row(v: &Value) -> Option<Value> {
    let total = f64_at(v, "/data/total_credits")?;
    let usage = f64_at(v, "/data/total_usage").unwrap_or(0.0);
    let remaining = (total - usage).max(0.0);
    let credit = CreditQuota {
        unit: "USD".into(),
        label: "OpenRouter 余额".into(),
        used: usage,
        limit: if total > 0.0 { Some(total) } else { None },
        remaining: Some(remaining),
        ..Default::default()
    };
    if total > 0.0 {
        let pct = (remaining / total * 100.0).clamp(0.0, 100.0);
        let mut row = percent_row(
            pct.round() as i64,
            String::new(),
            &format!("剩余 ${remaining:.2} · 已用 ${usage:.2}"),
            "API Key",
        );
        row["credits"] = credit.to_json();
        Some(row)
    } else {
        let mut row = stats_row(
            vec![
                item("剩余", &format!("${remaining:.2}")),
                item("总额", &format!("${total:.2}")),
            ],
            &format!("剩余 ${remaining:.2}"),
            "API Key",
        );
        row["credits"] = credit.to_json();
        Some(row)
    }
}

fn currency_symbol(currency: &str) -> &'static str {
    if currency.eq_ignore_ascii_case("USD") {
        "$"
    } else {
        "¥"
    }
}

fn deepseek_row(v: &Value) -> Option<Value> {
    let info = v.pointer("/balance_infos/0")?;
    let balance = info
        .get("total_balance")
        .and_then(|x| x.as_f64())
        .or_else(|| info.get("total_balance").and_then(|x| x.as_str()?.parse::<f64>().ok()))?;
    let currency = info.get("currency").and_then(|x| x.as_str()).unwrap_or("CNY");
    let sym = currency_symbol(currency);
    Some(stats_row(
        vec![item("DeepSeek 余额", &format!("{sym}{balance:.2}"))],
        &format!("DeepSeek 余额 {sym}{balance:.2}"),
        "API Key",
    ))
}

fn siliconflow_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance").or_else(|| f64_at(v, "/data/totalBalance"))?;
    Some(stats_row(
        vec![item("硅基流动余额", &format!("¥{balance:.2}"))],
        &format!("硅基流动余额 ¥{balance:.2}"),
        "API Key",
    ))
}

fn moonshot_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/available_balance").or_else(|| f64_at(v, "/data/cash_balance"))?;
    Some(stats_row(
        vec![item("Moonshot 余额", &format!("¥{balance:.2}"))],
        &format!("Moonshot 余额 ¥{balance:.2}"),
        "API Key",
    ))
}

fn zhipu_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance")
        .or_else(|| f64_at(v, "/balance"))
        .or_else(|| f64_at(v, "/data/available_balance"))?;
    Some(stats_row(
        vec![item("智谱余额", &format!("¥{balance:.2}"))],
        &format!("智谱余额 ¥{balance:.2}"),
        "API Key",
    ))
}

fn minimax_row(v: &Value) -> Option<Value> {
    let balance = f64_at(v, "/data/balance")
        .or_else(|| f64_at(v, "/balance"))
        .or_else(|| f64_at(v, "/data/available_balance"))?;
    Some(stats_row(
        vec![item("MiniMax 余额", &format!("¥{balance:.2}"))],
        &format!("MiniMax 余额 ¥{balance:.2}"),
        "API Key",
    ))
}

pub fn key_row(provider: &str, key: &str) -> Option<Value> {
    let cache_key = format!("key:{provider}");
    if let Some(cached) = accounts::cache_get(&cache_key) {
        return Some(cached);
    }
    let row = match provider {
        "openrouter" => http_get("https://openrouter.ai/api/v1/credits", Some(key), None, &[])
            .ok()
            .and_then(|v| openrouter_row(&v)),
        "deepseek" => http_get("https://api.deepseek.com/user/balance", Some(key), None, &[])
            .ok()
            .and_then(|v| deepseek_row(&v)),
        "siliconflow" => http_get("https://api.siliconflow.cn/v1/user/info", Some(key), None, &[])
            .ok()
            .and_then(|v| siliconflow_row(&v)),
        "moonshot" => http_get("https://api.moonshot.cn/v1/users/me/balance", Some(key), None, &[])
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
        "minimax" => http_get(
            "https://api.minimax.chat/v1/user/balance",
            Some(key),
            None,
            &[],
        )
        .ok()
        .and_then(|v| minimax_row(&v)),
        _ => None,
    };
    if let Some(ref r) = row {
        accounts::cache_put(&cache_key, r.clone());
    }
    row
}

pub fn key_sub_balance(provider: &str, key: &str) -> Option<SubBalance> {
    let row = key_row(provider, key)?;
    let label = match provider {
        "openrouter" => "OpenRouter",
        "deepseek" => "DeepSeek",
        "siliconflow" => "SiliconFlow",
        "moonshot" => "Moonshot",
        "zhipu" => "智谱 GLM",
        "minimax" => "MiniMax",
        _ => provider,
    }
    .to_string();
    let pct = if row["kind"] == "percent" {
        row["pct"].as_i64()
    } else {
        None
    };
    let value = row
        .pointer("/items/0/value")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            row.pointer("/credits/remaining")
                .and_then(|x| x.as_f64())
                .map(|r| format!("${r:.2}"))
        })
        .unwrap_or_else(|| row["note"].as_str().unwrap_or("").to_string());
    let detail = row["note"].as_str().unwrap_or("").to_string();
    Some(SubBalance {
        provider: provider.to_string(),
        label,
        value,
        pct,
        detail,
    })
}

// ── 节奏标尺（Pacing）辅助 ─────────────────────────────────────────────────

fn compute_pace(util: f64, pct: i64, rem_ms: i64, span_ms: i64) -> (Option<i64>, &'static str, String) {
    if span_ms <= 0 {
        return (None, "ok", String::new());
    }
    let rem_ms = rem_ms.clamp(0, span_ms);
    let elapsed_ms = (span_ms - rem_ms).max(0);
    let time_ratio = elapsed_ms as f64 / span_ms as f64;
    let tp = (time_ratio * 100.0).round() as i64;
    if util - time_ratio > 0.15 && pct < 85 {
        let eta_str = if util > 0.05 && time_ratio > 0.02 {
            let rate = util / (elapsed_ms as f64 / 60_000.0);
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
}

// ── Claude 官方窗口（5h + 7d + 分模型周限 + Extra Usage 超额）──────────────

pub fn parse_dual_windows(v: &Value, now_ms: i64) -> Option<(i64, String, Vec<Value>)> {
    let specs = [
        ("five_hour", "5h", 5 * 3_600_000i64),
        ("seven_day", "7d", 7 * 86_400_000i64),
        ("seven_day_sonnet", "Sonnet", 7 * 86_400_000i64),
        ("seven_day_opus", "Opus", 7 * 86_400_000i64),
    ];
    let mut windows = Vec::new();
    let mut worst: Option<(f64, String)> = None;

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

fn parse_claude_usage(v: &Value, note: &str, source: &str) -> Option<Value> {
    let now = crate::engine::clock::unix_ms();
    let (pct, reset, windows) = parse_dual_windows(v, now)?;
    let mut row = percent_row(pct, reset, note, source);
    row["windows"] = json!(windows);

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

// ── Codex 官方 wham/usage 解析（修复 primary/secondary_window + credits）────

fn parse_codex_window(w: &Value, default_label: &str, now_ms: i64) -> Option<(f64, String, Value)> {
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

    let obj = json!({
        "label": label,
        "pct": pct,
        "level": level_of(pct_f),
        "reset": reset,
        "time_pct": time_pct,
        "pace": pace,
        "eta": eta,
    });
    Some((pct_f, reset, obj))
}

pub fn parse_codex_wham_usage(v: &Value, now_ms: i64, note: &str, source: &str) -> Option<Value> {
    let mut windows = Vec::new();
    let mut worst: Option<(f64, String)> = None;

    if let Some(rl) = v.get("rate_limit").filter(|x| x.is_object()) {
        for (k, lbl) in [("primary_window", "5h"), ("secondary_window", "7d")] {
            if let Some(w) = rl.get(k) {
                if let Some((pct_f, reset, obj)) = parse_codex_window(w, lbl, now_ms) {
                    if worst.as_ref().map(|(b, _)| pct_f < *b).unwrap_or(true) {
                        worst = Some((pct_f, reset));
                    }
                    windows.push(obj);
                }
            }
        }
    }
    if let Some(cr) = v.pointer("/code_review_rate_limit/primary_window") {
        if let Some((pct_f, reset, mut obj)) = parse_codex_window(cr, "Review", now_ms) {
            obj["label"] = json!("Review");
            if worst.as_ref().map(|(b, _)| pct_f < *b).unwrap_or(true) {
                worst = Some((pct_f, reset));
            }
            windows.push(obj);
        }
    }

    // 兜底兼容根路径 five_hour / seven_day
    if windows.is_empty() {
        if let Some((pct, reset, wins)) = parse_dual_windows(v, now_ms) {
            worst = Some((pct as f64, reset));
            windows = wins;
        }
    }

    let (best_pct, best_reset) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, note, source);
    row["windows"] = json!(windows);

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
            stale["freshness"] = json!("stale");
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
                stale["freshness"] = json!("stale");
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
        parse_claude_usage(&usage, "Claude 官方用量", "账号连接")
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
        let now = crate::engine::clock::unix_ms();
        parse_codex_wham_usage(&usage, now, "ChatGPT 官方用量", "账号连接")
            .ok_or_else(|| "用量解析失败".to_string())
    })
}

/// 解析 Cursor `usage-summary` 或旧版 `/api/usage`（支持套餐百分比、Auto/API 分项、On-Demand 超额美元）
pub fn parse_cursor_usage(usage: &Value, source: &str) -> Option<Value> {
    let now = crate::engine::clock::unix_ms();
    let reset = usage
        .get("billingCycleEnd")
        .and_then(|x| x.as_str())
        .map(|s| format_countdown(s, now))
        .unwrap_or_default();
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
            return Some(percent_row(pct.round() as i64, reset, "Cursor 官方用量", source));
        }
    }
    let rem = remaining?;
    Some(stats_row(
        vec![item("剩余请求", &format!("{rem:.0}"))],
        "Cursor 官方用量",
        source,
    ))
}

/// Cursor 免登查询：使用本地 `state.vscdb` 中的 `cursorAuth/accessToken` (JWT)
pub fn cursor_bearer_row(token: &str) -> Option<Value> {
    cached_remote("oauth:cursor", || {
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

// ── 本机已有 OAuth 凭证（~/.claude、~/.codex、~/.gemini、kiro-cli）──────────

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

// ── Kiro：AmazonCodeWhispererService.GetUsageLimits ────────────────────────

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

    let reset = v
        .get("nextDateReset")
        .and_then(|x| x.as_f64())
        .map(|sec| format_countdown_secs(sec as i64 - (now_ms / 1000)))
        .or_else(|| {
            first
                .get("nextDateReset")
                .and_then(|x| x.as_f64())
                .map(|sec| format_countdown_secs(sec as i64 - (now_ms / 1000)))
        })
        .unwrap_or_default();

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
        "time_pct": Value::Null,
        "pace": "ok",
        "eta": "",
    }]);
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

// ── Gemini CLI：独立 24h 分档配额（Pro / Flash / Flash Lite）────────────────

pub fn parse_gemini_quota(v: &Value, now_ms: i64) -> Option<Value> {
    let buckets = v
        .get("buckets")
        .or_else(|| v.pointer("/data/buckets"))
        .and_then(|x| x.as_array())?;
    let mut best_pro: Option<(f64, String)> = None;
    let mut best_flash: Option<(f64, String)> = None;
    let mut best_lite: Option<(f64, String)> = None;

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
        let reset = b
            .get("resetTime")
            .or_else(|| b.get("reset_time"))
            .and_then(|x| x.as_str())
            .map(|s| format_countdown(s, now_ms))
            .unwrap_or_default();

        let slot = if mid.contains("flash-lite") {
            &mut best_lite
        } else if mid.contains("flash") {
            &mut best_flash
        } else if mid.contains("pro") {
            &mut best_pro
        } else {
            continue;
        };
        if slot.as_ref().map(|(p, _)| pct_f < *p).unwrap_or(true) {
            *slot = Some((pct_f, reset));
        }
    }

    let mut windows = Vec::new();
    let mut worst: Option<(f64, String)> = None;
    for (label, slot) in [("Pro", best_pro), ("Flash", best_flash), ("Lite", best_lite)] {
        if let Some((pct_f, reset)) = slot {
            if worst.as_ref().map(|(w, _)| pct_f < *w).unwrap_or(true) {
                worst = Some((pct_f, reset.clone()));
            }
            windows.push(json!({
                "label": label,
                "pct": pct_f.round() as i64,
                "level": level_of(pct_f),
                "reset": reset,
                "time_pct": Value::Null,
                "pace": "ok",
                "eta": "",
            }));
        }
    }

    let (best_pct, best_reset) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, "Gemini 24h 配额", "Gemini OAuth");
    row["windows"] = json!(windows);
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

// ── Antigravity 官方 CLI（`agy usage --json`，含 AI Credits）────────────────

pub fn parse_agy_usage(v: &Value, now_ms: i64) -> Option<Value> {
    let groups_arr = v
        .pointer("/command/data/groups")
        .or_else(|| v.pointer("/data/groups"))
        .or_else(|| v.get("groups"))
        .and_then(|x| x.as_array())?;

    let mut out_groups = Vec::new();
    let mut flat_windows = Vec::new();
    let mut worst: Option<(f64, String)> = None;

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

            if worst.as_ref().map(|(w, _)| pct_f < *w).unwrap_or(true) {
                worst = Some((pct_f, reset.clone()));
            }
            let w_obj = json!({
                "label": label,
                "pct": pct,
                "level": level_of(pct_f),
                "reset": reset,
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

    let (best_pct, best_reset) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, "", "agy CLI");
    row["groups"] = json!(out_groups);
    row["windows"] = json!(flat_windows);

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
        let out = cmd.output().map_err(|e| format!("执行 agy 失败：{e}"))?;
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

// ── 本地 OAuth 凭证解析 ────────────────────────────────────────────────────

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

/// 从 `~/.codex/auth.json` 健壮取 access_token / account_id（优先嵌套 `/tokens/*`，兼容顶层字段）。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_auth_parses_nested_tokens_object() {
        let raw = r#"{
            "OPENAI_API_KEY": null,
            "tokens": {
                "access_token": "eyJ.nested.token",
                "account_id": "acct_123"
            }
        }"#;
        let (tok, acc) = parse_codex_auth(raw).unwrap();
        assert_eq!(tok, "eyJ.nested.token");
        assert_eq!(acc.as_deref(), Some("acct_123"));
    }

    #[test]
    fn codex_wham_usage_parses_rate_limits_and_credits() {
        let v: Value = serde_json::from_str(
            r#"{
                "plan_type": "plus",
                "rate_limit": {
                    "primary_window": { "used_percent": 35, "limit_window_seconds": 18000, "reset_after_seconds": 7200 },
                    "secondary_window": { "used_percent": 20, "limit_window_seconds": 604800, "reset_after_seconds": 259200 }
                },
                "credits": { "has_credits": true, "balance": "12.50" }
            }"#,
        )
        .unwrap();
        let row = parse_codex_wham_usage(&v, 1_766_400_000_000, "Codex", "本地 OAuth").unwrap();
        assert_eq!(row["pct"], 65);
        assert_eq!(row["plan"], "plus");
        assert_eq!(row["windows"].as_array().unwrap().len(), 2);
        assert_eq!(row["credits"]["remaining"], 12.5);
    }

    #[test]
    fn claude_usage_parses_model_windows_and_extra_usage() {
        let v: Value = serde_json::from_str(
            r#"{
                "five_hour": { "utilization": 0.4, "resets_at": "2026-12-23T05:00:00Z" },
                "seven_day": { "utilization": 0.25, "resets_at": "2026-12-28T00:00:00Z" },
                "seven_day_sonnet": { "utilization": 0.5, "resets_at": "2026-12-28T00:00:00Z" },
                "extra_usage": { "is_enabled": true, "used_credits": 420, "monthly_limit": 5000 }
            }"#,
        )
        .unwrap();
        let row = parse_claude_usage(&v, "Claude", "本地 OAuth").unwrap();
        assert_eq!(row["pct"], 50);
        assert_eq!(row["windows"].as_array().unwrap().len(), 3);
        assert_eq!(row["credits"]["used"], 4.2);
        assert_eq!(row["credits"]["limit"], 50.0);
    }

    #[test]
    fn cursor_usage_summary_parses_plan_and_ondemand() {
        let v: Value = serde_json::from_str(
            r#"{
                "membershipType": "pro",
                "billingCycleEnd": "2027-01-01T00:00:00Z",
                "individualUsage": {
                    "plan": { "used": 640, "limit": 2000, "totalPercentUsed": 32, "autoPercentUsed": 20, "apiPercentUsed": 44 },
                    "onDemand": { "used": 150, "limit": 5000 }
                }
            }"#,
        )
        .unwrap();
        let row = parse_cursor_usage(&v, "本地令牌").unwrap();
        assert_eq!(row["pct"], 68);
        assert_eq!(row["plan"], "pro");
        assert_eq!(row["windows"].as_array().unwrap().len(), 3);
        assert_eq!(row["credits"]["used"], 6.4);
        assert_eq!(row["credits"]["overage_cost"], 1.5);
    }

    #[test]
    fn kiro_usage_limits_parses_plan_bonus_and_overage() {
        let v: Value = serde_json::from_str(
            r#"{
                "nextDateReset": 1767225600,
                "subscriptionInfo": { "subscriptionTitle": "Kiro Pro" },
                "usageBreakdownList": [{
                    "currentUsageWithPrecision": 120.5,
                    "usageLimitWithPrecision": 500.0,
                    "bonuses": [{ "currentUsage": 10.0, "usageLimit": 50.0 }],
                    "currentOveragesWithPrecision": 2.0,
                    "overageCapWithPrecision": 100.0,
                    "overageRate": 0.04
                }]
            }"#,
        )
        .unwrap();
        let row = parse_kiro_usage_limits(&v, 1_766_400_000_000).unwrap();
        assert_eq!(row["pct"], 76);
        assert_eq!(row["plan"], "Kiro Pro");
        assert_eq!(row["credits"]["bonus_total"], 50.0);
        assert_eq!(row["credits"]["overage_used"], 2.0);
    }

    #[test]
    fn gemini_quota_groups_pro_and_flash() {
        let v: Value = serde_json::from_str(
            r#"{
                "buckets": [
                    { "modelId": "gemini-2.5-pro", "remainingFraction": 0.6 },
                    { "modelId": "gemini-2.5-flash", "remainingFraction": 0.9 },
                    { "modelId": "gemini-2.5-flash-lite", "remainingFraction": 1.0 }
                ]
            }"#,
        )
        .unwrap();
        let row = parse_gemini_quota(&v, 1_766_400_000_000).unwrap();
        assert_eq!(row["pct"], 60);
        assert_eq!(row["windows"].as_array().unwrap().len(), 3);
    }
}
