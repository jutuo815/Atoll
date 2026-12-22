// Layer 1：零登录直读本机 Agent 原生文件（只读，不碰 DPAPI，不弹系统密钥框）。
//
// 每个采集函数都接受一个可注入的根目录（测试用临时目录），生产环境传 home_dir()。
// 读不到数据就返回 None，由上层降级为 kind=none，绝不编数字。

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Default, Clone, Debug)]
pub struct LocalStats {
    pub today_tokens: u64,
    pub month_tokens: u64,
    pub week_tokens: u64,
    pub today_cost: f64,
    pub month_cost: f64,
    /// 今日会话 / 活跃条目数
    pub today_msgs: u64,
    /// 近 7 天条目数
    pub week_msgs: u64,
    /// 今日活跃轮次（Antigravity transcript 行数）
    pub today_rounds: u64,
    /// 本周会话数
    pub week_sessions: u64,
}

pub fn home_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(PathBuf::from))
        .unwrap_or_else(|_| PathBuf::from("."))
}

// ── 时间桶（本地自然日 / 本月 / 近 7 天）────────────────────────────────────

fn now_ms() -> i64 {
    crate::engine::clock::unix_ms()
}

fn today_start_ms() -> i64 {
    let t = crate::engine::clock::now();
    let midnight = (t.hour as i64 * 3600 + t.minute as i64 * 60 + t.second as i64) * 1000;
    now_ms() - midnight
}

fn month_start_ms() -> i64 {
    let t = crate::engine::clock::now();
    today_start_ms() - (t.day as i64 - 1) * 86_400_000
}

fn week_ago_ms() -> i64 {
    now_ms() - 7 * 86_400_000
}

fn in_today(ms: i64) -> bool {
    ms >= today_start_ms()
}

fn in_month(ms: i64) -> bool {
    ms >= month_start_ms()
}

fn in_week(ms: i64) -> bool {
    ms >= week_ago_ms()
}

/// RFC3339（`2026-12-22T10:00:00Z`）→ epoch ms（UTC）。取不到返回 None。
fn parse_ts_ms(s: &str) -> Option<i64> {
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

fn file_mtime_ms(p: &Path) -> i64 {
    p.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// SQLite 时间戳可能是秒或毫秒，统一归一成 ms。
fn normalize_ms(ts: i64) -> i64 {
    if ts.abs() < 1_000_000_000_000 {
        ts * 1_000
    } else {
        ts
    }
}

// ── OpenCode：本机 SQLite ──────────────────────────────────────────────────

pub fn opencode_stats(base: &Path) -> Option<LocalStats> {
    let db = base.join(".local/share/opencode/opencode.db");
    if !db.is_file() {
        return None;
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = rusqlite::Connection::open_with_flags(&db, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(300));
    let mut stmt = conn
        .prepare(
            "SELECT time_created, tokens_input, tokens_output, tokens_reasoning, \
             tokens_cache_read, tokens_cache_write, cost FROM session_v2",
        )
        .ok()?;

    let rows = stmt
        .query_map([], |r| {
            let created: i64 = r.get(0).unwrap_or(0);
            let toks: i64 = (1..=5).map(|i| r.get::<_, i64>(i).unwrap_or(0)).sum();
            let cost: f64 = r.get(6).unwrap_or(0.0);
            Ok((created, toks, cost))
        })
        .ok()?;

    let mut st = LocalStats::default();
    for row in rows.flatten() {
        let (created, toks, cost) = row;
        let created = normalize_ms(created);
        let toks = toks.max(0) as u64;
        if in_today(created) {
            st.today_tokens += toks;
            st.today_cost += cost;
        }
        if in_month(created) {
            st.month_tokens += toks;
            st.month_cost += cost;
        }
    }
    Some(st)
}

// ── Claude Code / Codex：jsonl usage 字段 ──────────────────────────────────

fn usage_tokens(v: &Value) -> (u64, Option<i64>) {
    let usage = v
        .pointer("/message/usage")
        .or_else(|| v.get("usage"));
    let Some(u) = usage else { return (0, None) };
    let n = |k: &str| u.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0) as u64;
    let tokens = n("input_tokens")
        + n("output_tokens")
        + n("cache_creation_input_tokens")
        + n("cache_read_input_tokens");
    let ts = v
        .pointer("/message/timestamp")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("timestamp").and_then(|x| x.as_str()))
        .and_then(parse_ts_ms);
    (tokens, ts)
}

fn scan_jsonl_file(p: &Path, st: &mut LocalStats) {
    let Ok(text) = std::fs::read_to_string(p) else { return };
    let mtime = file_mtime_ms(p);
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let (tokens, ts) = usage_tokens(&v);
        let ms = ts.unwrap_or(mtime);
        if in_today(ms) {
            st.today_tokens += tokens;
            st.today_msgs += 1;
        }
        if in_week(ms) {
            st.week_msgs += 1;
            st.week_tokens += tokens;
        }
    }
}

fn scan_jsonl_dir(dir: &Path, st: &mut LocalStats) -> bool {
    let mut found = false;
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if scan_jsonl_dir(&p, st) {
                found = true;
            }
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            scan_jsonl_file(&p, st);
            found = true;
        }
    }
    found
}

/// 解析 `base/<dir>/**/*.jsonl` 的 usage；dirs 为候选子目录（projects / sessions 等）。
pub fn jsonl_stats(base: &Path, dirs: &[&str]) -> Option<LocalStats> {
    let mut st = LocalStats::default();
    let mut found = false;
    for d in dirs {
        let dir = base.join(d);
        if dir.is_dir() && scan_jsonl_dir(&dir, &mut st) {
            found = true;
        }
    }
    found.then_some(st)
}

// ── Antigravity / Gemini：本地会话目录 ──────────────────────────────────────

pub fn antigravity_stats(base: &Path) -> Option<LocalStats> {
    let root = base.join(".gemini/antigravity");
    if !root.is_dir() {
        return None;
    }
    let mut st = LocalStats::default();

    let conv = root.join("conversations");
    if let Ok(entries) = std::fs::read_dir(&conv) {
        for e in entries.flatten() {
            let mtime = file_mtime_ms(&e.path());
            if in_today(mtime) {
                st.today_msgs += 1;
            }
            if in_week(mtime) {
                st.week_sessions += 1;
            }
        }
    }

    // brain/<id>/.system_generated/logs/transcript.jsonl：行数 = 活跃轮次
    let brain = root.join("brain");
    if let Ok(ids) = std::fs::read_dir(&brain) {
        for id in ids.flatten() {
            let log = id.path().join(".system_generated/logs/transcript.jsonl");
            if log.is_file() && in_today(file_mtime_ms(&log)) {
                if let Ok(text) = std::fs::read_to_string(&log) {
                    st.today_rounds += text.lines().filter(|l| !l.trim().is_empty()).count() as u64;
                }
            }
        }
    }
    Some(st)
}

// ── Cursor：workspaceStorage 会话文件 ──────────────────────────────────────

pub fn cursor_stats() -> Option<LocalStats> {
    let appdata = std::env::var("APPDATA").ok()?;
    let ws = PathBuf::from(appdata).join("Cursor/User/workspaceStorage");
    if !ws.is_dir() {
        return None;
    }
    let mut st = LocalStats::default();
    if let Ok(entries) = std::fs::read_dir(&ws) {
        for e in entries.flatten() {
            let f = e.path().join("workspace.json");
            if f.is_file() {
                let m = file_mtime_ms(&f);
                if in_today(m) {
                    st.today_msgs += 1;
                }
                if in_week(m) {
                    st.week_msgs += 1;
                }
            }
        }
    }
    Some(st)
}

// ── 安装探测（设置页只列本机已装 / 上岛的 Agent）───────────────────────────

pub fn installed(app: &str) -> bool {
    let home = home_dir();
    let appdata = std::env::var("APPDATA").ok().map(PathBuf::from);
    match app {
        "OpenCode" => home.join(".local/share/opencode/opencode.db").is_file(),
        "Claude Code" => {
            home.join(".claude/.credentials.json").is_file() || home.join(".claude/projects").is_dir()
        }
        "Codex" => {
            home.join(".codex/auth.json").is_file() || home.join(".codex/sessions").is_dir()
        }
        "Cursor" => {
            appdata
                .as_ref()
                .map(|a| a.join("Cursor/User/workspaceStorage").is_dir())
                .unwrap_or(false)
                || home.join(".cursor").is_dir()
        }
        "Antigravity" | "Gemini" => home.join(".gemini/antigravity").is_dir(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut p = std::env::temp_dir();
        p.push(format!(
            "atoll-quota-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn opencode_sqlite_aggregates_today_and_month() {
        let root = tmp_dir("opencode");
        let db_dir = root.join(".local/share/opencode");
        std::fs::create_dir_all(&db_dir).unwrap();
        let db = db_dir.join("opencode.db");

        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_v2 (
                id TEXT, cost REAL,
                tokens_input INTEGER, tokens_output INTEGER, tokens_reasoning INTEGER,
                tokens_cache_read INTEGER, tokens_cache_write INTEGER, time_created INTEGER
            )",
        )
        .unwrap();
        let now = crate::engine::clock::unix_ms();
        // 今日：input 100 + output 50 + reasoning 10 + cache_read 5 + cache_write 5 = 170，费用 0.42
        conn.execute(
            "INSERT INTO session_v2 (cost, tokens_input, tokens_output, tokens_reasoning, \
             tokens_cache_read, tokens_cache_write, time_created) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            (0.42, 100, 50, 10, 5, 5, now),
        )
        .unwrap();
        // 60 天前：9999 Token，不应计入今日 / 本月
        conn.execute(
            "INSERT INTO session_v2 (cost, tokens_input, tokens_output, tokens_reasoning, \
             tokens_cache_read, tokens_cache_write, time_created) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            (1.0, 9999, 0, 0, 0, 0, now - 60 * 86_400_000),
        )
        .unwrap();
        drop(conn);

        let st = opencode_stats(&root).unwrap();
        assert_eq!(st.today_tokens, 170);
        assert_eq!(st.month_tokens, 170);
        assert!((st.today_cost - 0.42).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn jsonl_parses_usage_tokens() {
        let root = tmp_dir("jsonl");
        let proj = root.join(".claude/projects/hash");
        std::fs::create_dir_all(&proj).unwrap();
        let line = serde_json::json!({
            "message": {
                "usage": {
                    "input_tokens": 100,
                    "output_tokens": 40,
                    "cache_read_input_tokens": 10
                }
            }
        })
        .to_string();
        std::fs::write(proj.join("a.jsonl"), line).unwrap();

        let st = jsonl_stats(&root, &[".claude/projects"]).unwrap();
        assert_eq!(st.today_tokens, 150);
        assert_eq!(st.week_tokens, 150);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn antigravity_counts_today_conversations_and_rounds() {
        let root = tmp_dir("antigravity");
        let conv = root.join(".gemini/antigravity/conversations");
        std::fs::create_dir_all(&conv).unwrap();
        std::fs::write(conv.join("a.db"), b"x").unwrap();

        let brain = root.join(".gemini/antigravity/brain/id1/.system_generated/logs");
        std::fs::create_dir_all(&brain).unwrap();
        std::fs::write(brain.join("transcript.jsonl"), "line1\nline2\nline3\n").unwrap();

        let st = antigravity_stats(&root).unwrap();
        assert_eq!(st.today_msgs, 1, "今日会话数");
        assert_eq!(st.today_rounds, 3, "今日活跃轮次 = transcript 行数");
        assert_eq!(st.week_sessions, 1, "本周会话数");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_data_returns_none() {
        let root = tmp_dir("missing");
        assert!(opencode_stats(&root).is_none());
        assert!(jsonl_stats(&root, &[".claude/projects"]).is_none());
        assert!(antigravity_stats(&root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
