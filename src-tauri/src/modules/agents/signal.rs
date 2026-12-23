// 文件信号通道（%APPDATA%\atoll\signals\*.json + ATOLL_DEMO_NEED）解析与读取。

use serde_json::Value;

pub const SIGNAL_TTL_DEFAULT: u64 = 300;
pub const SIGNAL_RETAIN_SECS: u64 = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub app: String,
    pub state: String,
    pub text: String,
    pub need_id: String,
    pub elapsed_ms: Option<u64>,
    pub age_secs: u64,
}

pub fn format_elapsed(ms: u64) -> Option<String> {
    if ms < 1000 {
        return None;
    }
    let sec = ms / 1000;
    Some(if sec < 60 {
        format!("{sec} 秒")
    } else if sec < 3600 {
        format!("{} 分 {} 秒", sec / 60, sec % 60)
    } else {
        format!("{} 小时 {} 分", sec / 3600, (sec % 3600) / 60)
    })
}

pub fn parse_signal(app_hint: &str, v: &Value, age_secs: u64) -> Option<Signal> {
    let app = v
        .get("app")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| app_hint.trim().to_string());
    if app.is_empty() {
        return None;
    }
    let ttl = v
        .get("ttl")
        .and_then(|x| x.as_u64())
        .unwrap_or(SIGNAL_TTL_DEFAULT)
        .clamp(5, 86_400);
    if age_secs > ttl {
        return None;
    }
    let raw_state = v
        .get("state")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let mut elapsed_ms: Option<u64> = v
        .get("duration_ms")
        .and_then(|x| x.as_u64())
        .or_else(|| v.get("elapsed_ms").and_then(|x| x.as_u64()));
    if elapsed_ms.is_none() {
        if let Some(st) = v.get("started_at").and_then(|x| x.as_u64()) {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if now_ms > st {
                elapsed_ms = Some(now_ms - st);
            }
        }
    }
    let elapsed_text = elapsed_ms.and_then(format_elapsed);
    let finished = matches!(
        raw_state.as_str(),
        "done" | "complete" | "completed" | "finish" | "finished" | "idle"
    );
    let mut text = v
        .get("text")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if matches!(
        raw_state.as_str(),
        "done" | "complete" | "completed" | "finish" | "finished"
    ) && !text.starts_with("做完了")
    {
        if text.is_empty() {
            text = "做完了".to_string();
        } else {
            text = format!("做完了 · {text}");
        }
    }
    if finished {
        if let Some(et) = &elapsed_text {
            if !text.contains("用时") {
                text = if text.is_empty() {
                    format!("用时 {et}")
                } else {
                    format!("{text} · 用时 {et}")
                };
            }
        }
    }
    let state = match raw_state.as_str() {
        "wait" | "waiting" | "need" | "approval" | "approve" | "wait_approval" | "ask" => "wait",
        "run" | "running" | "busy" | "thinking" | "think" | "planning" | "plan" => "run",
        "err" | "error" | "failed" | "fail" => "err",
        "idle" | "done" | "complete" | "completed" | "finish" | "finished" => "idle",
        "" if !text.is_empty() => "wait",
        _ => return None,
    }
    .to_string();
    if state == "run"
        && text.is_empty()
        && matches!(raw_state.as_str(), "thinking" | "think" | "planning" | "plan")
    {
        text = "思考中…".to_string();
    }
    let need_id = v
        .get("need_id")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("sig:{}:{}", app, text));
    Some(Signal {
        app,
        state,
        text,
        need_id,
        elapsed_ms,
        age_secs,
    })
}

pub fn read_signals() -> Vec<Signal> {
    let dir = crate::engine::paths::signals_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let now = std::time::SystemTime::now();
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let age_secs = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| now.duration_since(m).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let stem = p
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        if let Some(sig) = parse_signal(&stem, &v, age_secs) {
            out.push(sig);
        }
    }
    out
}

pub fn parse_needs(raw: &str) -> Vec<(String, String)> {
    raw.split('|')
        .filter_map(|one| {
            let (app, text) = one.split_once(':')?;
            let (app, text) = (app.trim(), text.trim());
            if app.is_empty() || text.is_empty() {
                return None;
            }
            Some((app.to_string(), text.to_string()))
        })
        .collect()
}

pub fn needs_now() -> Vec<(String, String)> {
    match std::env::var("ATOLL_DEMO_NEED") {
        Ok(raw) => parse_needs(&raw),
        Err(_) => Vec::new(),
    }
}
