// Layer 1：零登录直读本机 Agent 原生文件（只读，不碰 DPAPI，不弹系统密钥框）。
//
// 每个采集函数都接受一个可注入的根目录（测试用临时目录），生产环境传 home_dir()。
// 读不到数据就返回 None，由上层降级为 kind=none，绝不编数字。

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Default, Clone, Debug)]
#[allow(dead_code)]
pub struct LocalStats {
    pub today_tokens: u64,
    pub month_tokens: u64,
    pub week_tokens: u64,
    pub today_cost: f64,
    pub month_cost: f64,
    pub week_cost: f64,
    /// 今日细分 Token（用于计算缓存命中率）
    pub today_input: u64,
    pub today_output: u64,
    pub today_cache_read: u64,
    pub today_cache_write: u64,
    /// 今日会话 / 活跃条目数
    pub today_msgs: u64,
    /// 近 7 天条目数
    pub week_msgs: u64,
    /// 今日活跃轮次（Antigravity transcript 行数）
    pub today_rounds: u64,
    /// 本周会话数
    pub week_sessions: u64,
}

impl LocalStats {
    /// Prompt Cache 命中率（0..=100），无缓存数据时返回 None
    pub fn cache_hit_pct(&self) -> Option<u64> {
        let denom = self.today_input + self.today_cache_read + self.today_cache_write;
        if denom == 0 || self.today_cache_read == 0 {
            return None;
        }
        Some(((self.today_cache_read as f64 / denom as f64) * 100.0).round() as u64)
    }
}

/// 离线主流模型单价估算（美元 / 1M tokens：input, output, cache_read, cache_write）
pub fn estimate_cost_usd(
    model: &str,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
) -> f64 {
    let m = model.to_ascii_lowercase();
    let (pi, po, pcr, pcw) = if m.contains("opus") {
        (15.0, 75.0, 1.5, 18.75)
    } else if m.contains("haiku") {
        (0.8, 4.0, 0.08, 1.0)
    } else if m.contains("sonnet") || m.contains("claude") {
        (3.0, 15.0, 0.3, 3.75)
    } else if m.contains("o3") || m.contains("gpt-5") || m.contains("codex") {
        (2.5, 10.0, 0.625, 2.5)
    } else if m.contains("gpt-4o-mini") || m.contains("mini") {
        (0.15, 0.6, 0.075, 0.15)
    } else if m.contains("gpt-4") {
        (2.5, 10.0, 1.25, 2.5)
    } else if m.contains("deepseek") {
        (0.55, 2.19, 0.14, 0.55)
    } else if m.contains("gemini") {
        (1.25, 10.0, 0.31, 1.25)
    } else {
        (3.0, 15.0, 0.3, 3.75)
    };
    (input as f64 * pi
        + output as f64 * po
        + cache_read as f64 * pcr
        + cache_write as f64 * pcw)
        / 1_000_000.0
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
            let inp: i64 = r.get(1).unwrap_or(0);
            let out: i64 = r.get(2).unwrap_or(0);
            let reas: i64 = r.get(3).unwrap_or(0);
            let cr: i64 = r.get(4).unwrap_or(0);
            let cw: i64 = r.get(5).unwrap_or(0);
            let cost: f64 = r.get(6).unwrap_or(0.0);
            Ok((created, inp, out, reas, cr, cw, cost))
        })
        .ok()?;

    let mut st = LocalStats::default();
    for row in rows.flatten() {
        let (created, inp, out, reas, cr, cw, cost) = row;
        let created = normalize_ms(created);
        let toks = (inp + out + reas + cr + cw).max(0) as u64;
        if in_today(created) {
            st.today_tokens += toks;
            st.today_input += inp.max(0) as u64;
            st.today_output += (out + reas).max(0) as u64;
            st.today_cache_read += cr.max(0) as u64;
            st.today_cache_write += cw.max(0) as u64;
            st.today_cost += cost;
        }
        if in_month(created) {
            st.month_tokens += toks;
            st.month_cost += cost;
        }
    }
    Some(st)
}

// ── Claude Code / Codex：jsonl usage 字段（增量缓存 + 离线单价估算）─────────

#[derive(Clone, Debug)]
struct UsageRec {
    ms: i64,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cost: f64,
}

fn jsonl_cache() -> &'static Mutex<HashMap<PathBuf, (u64, i64, Vec<UsageRec>)>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, (u64, i64, Vec<UsageRec>)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn usage_record(v: &Value, fallback_ms: i64) -> Option<UsageRec> {
    let usage = v
        .pointer("/message/usage")
        .or_else(|| v.get("usage"))
        .or_else(|| v.pointer("/payload/info/last_token_usage"))?;
    let n = |k: &str| usage.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0).max(0.0) as u64;
    let input = n("input_tokens");
    let output = n("output_tokens");
    let cache_read = n("cache_read_input_tokens") + n("cached_input_tokens");
    let cache_write = n("cache_creation_input_tokens");
    if input + output + cache_read + cache_write == 0 {
        return None;
    }
    let model = v
        .pointer("/message/model")
        .or_else(|| v.get("model"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let cost = v
        .get("costUSD")
        .and_then(|x| x.as_f64())
        .unwrap_or_else(|| estimate_cost_usd(model, input, output, cache_read, cache_write));
    let ts = v
        .pointer("/message/timestamp")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("timestamp").and_then(|x| x.as_str()))
        .and_then(parse_ts_ms)
        .unwrap_or(fallback_ms);
    Some(UsageRec {
        ms: ts,
        input,
        output,
        cache_read,
        cache_write,
        cost,
    })
}

fn scan_jsonl_file(p: &Path, st: &mut LocalStats) {
    let Ok(meta) = p.metadata() else { return };
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    // 7 天前未修改的旧日志直接跳过，不打开文件
    if mtime > 0 && !in_week(mtime) {
        return;
    }

    let cached = jsonl_cache()
        .lock()
        .ok()
        .and_then(|g| {
            g.get(p)
                .filter(|(cl, cm, _)| *cl == len && *cm == mtime)
                .map(|(_, _, recs)| recs.clone())
        });

    let recs = match cached {
        Some(r) => r,
        None => {
            let Ok(text) = std::fs::read_to_string(p) else { return };
            let mut parsed = Vec::new();
            for line in text.lines() {
                let l = line.trim();
                if l.is_empty() || !l.starts_with('{') {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(l) {
                    if let Some(rec) = usage_record(&v, mtime) {
                        parsed.push(rec);
                    }
                }
            }
            if let Ok(mut g) = jsonl_cache().lock() {
                if g.len() > 512 {
                    g.clear();
                }
                g.insert(p.to_path_buf(), (len, mtime, parsed.clone()));
            }
            parsed
        }
    };

    for rec in recs {
        let tokens = rec.input + rec.output + rec.cache_read + rec.cache_write;
        if in_today(rec.ms) {
            st.today_tokens += tokens;
            st.today_input += rec.input;
            st.today_output += rec.output;
            st.today_cache_read += rec.cache_read;
            st.today_cache_write += rec.cache_write;
            st.today_cost += rec.cost;
            st.today_msgs += 1;
        }
        if in_week(rec.ms) {
            st.week_msgs += 1;
            st.week_tokens += tokens;
            st.week_cost += rec.cost;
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

#[allow(dead_code)]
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

#[allow(dead_code)]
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
