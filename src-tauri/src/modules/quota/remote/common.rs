// remote/common.rs - shared helpers: CLI/HTTP, time formatting, row builders, pace, remote cache wrapper.
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use crate::modules::quota::accounts;
use crate::modules::quota::schema::level_of;
pub(crate) const HTTP_TIMEOUT: Duration = Duration::from_millis(6_000);
/// 本地 CLI（agy usage 等）单次执行截止时间，超时 kill + wait 回收，避免子进程挂死拖住额度刷新。
pub const CLI_TIMEOUT: Duration = Duration::from_secs(5);

/// 带超时的子进程执行：spawn 后轮询 try_wait，到期 kill 并 wait 回收退出码。
/// stdout/stderr 各起一个读取线程兜底，防止子进程写满管道后双向阻塞。
pub(crate) fn run_cli_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<Output, String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动命令失败：{e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut v: Vec<u8> = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut v);
        }
        v
    });
    let err_reader = std::thread::spawn(move || {
        let mut v: Vec<u8> = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut v);
        }
        v
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out_reader.join().unwrap_or_default();
                let stderr = err_reader.join().unwrap_or_default();
                return Ok(Output { status, stdout, stderr });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_reader.join();
                    let _ = err_reader.join();
                    return Err(format!("命令执行超时（{}s）", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("等待命令进程失败：{e}")),
        }
    }
}

pub(crate) fn http_get(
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

pub(crate) fn http_post_json(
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

pub(crate) fn parse_rfc3339_ms(s: &str) -> Option<i64> {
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

pub(crate) fn f64_at(v: &Value, ptr: &str) -> Option<f64> {
    let node = v.pointer(ptr)?;
    node.as_f64().or_else(|| node.as_str()?.parse::<f64>().ok())
}

pub(crate) fn short_day(s: &str) -> String {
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

pub(crate) fn item(label: &str, value: &str) -> Value {
    json!({ "label": label, "value": value })
}

pub(crate) fn percent_row(pct: i64, reset: String, note: &str, source: &str) -> Value {
    let level = level_of(pct as f64).to_string();
    json!({
        "app": "", "name": "", "kind": "percent",
        "pct": pct, "level": level, "reset": reset,
        "note": note, "items": [], "source": source,
        "freshness": "live",
    })
}

pub(crate) fn stats_row(items: Vec<Value>, note: &str, source: &str) -> Value {
    json!({
        "app": "", "name": "", "kind": "stats",
        "pct": 0, "level": "", "reset": "",
        "note": note, "items": items, "source": source,
        "freshness": "live",
    })
}

pub(crate) fn compute_pace(util: f64, pct: i64, rem_ms: i64, span_ms: i64) -> (Option<i64>, &'static str, String) {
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

pub(crate) fn cached_remote<F>(cache_key: &str, fetch: F) -> Option<Value>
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
