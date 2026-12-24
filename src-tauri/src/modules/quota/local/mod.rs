// Layer 1：零登录直读本机 Agent 原生文件（只读，不碰 DPAPI，不弹系统密钥框）。
//
// 按 Agent 拆分子模块：opencode / jsonl(Claude·Codex) / antigravity / cursor / windsurf / kiro / gemini / trae；
// 本文件只放共享工具（路径 / 时间桶 / 只读 SQLite）与本地自动探测描述。

mod antigravity;
mod cursor;
mod gemini;
mod jsonl;
mod kiro;
mod opencode;
mod trae;
mod windsurf;

pub use antigravity::*;
pub use cursor::*;
pub use gemini::*;
pub use jsonl::*;
pub use kiro::*;
pub use opencode::*;
pub use trae::*;
pub use windsurf::*;

use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::pricing;
use super::schema::{CreditQuota, TokenSummary};

#[derive(Default, Clone, Debug)]
#[allow(dead_code)]
pub struct LocalStats {
    pub today_tokens: u64,
    pub month_tokens: u64,
    pub week_tokens: u64,
    pub today_cost: f64,
    pub month_cost: f64,
    pub week_cost: f64,
    /// 今日细分词元
    pub today_input: u64,
    pub today_output: u64,
    pub today_reasoning: u64,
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
    /// 当前 5 小时账单块内的词元、估算费用与燃尽速率（tok/min）
    pub block_tokens: u64,
    pub block_cost: f64,
    pub burn_rate_tpm: u64,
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

    pub fn to_token_summary(&self) -> TokenSummary {
        TokenSummary {
            today_total: self.today_tokens,
            today_input: self.today_input,
            today_output: self.today_output,
            today_reasoning: self.today_reasoning,
            today_cache_read: self.today_cache_read,
            today_cache_write: self.today_cache_write,
            cache_hit_pct: self.cache_hit_pct(),
            today_cost_usd: self.today_cost,
            week_total: self.week_tokens,
            week_cost_usd: self.week_cost,
            month_total: self.month_tokens,
            month_cost_usd: self.month_cost,
            today_msgs: self.today_msgs,
            week_msgs: self.week_msgs,
            today_rounds: self.today_rounds,
            week_sessions: self.week_sessions,
            block_tokens: self.block_tokens,
            block_cost_usd: self.block_cost,
            burn_rate_tpm: self.burn_rate_tpm,
        }
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(PathBuf::from))
        .unwrap_or_else(|_| PathBuf::from("."))
}

pub fn appdata_dir() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(PathBuf::from)
}

pub fn localappdata_dir() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA").ok().map(PathBuf::from)
}

// ── 时间桶（本地自然日 / 本月 / 近 7 天 / 5h 账单块）─────────────────────────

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

fn block_5h_ago_ms() -> i64 {
    now_ms() - 5 * 3_600_000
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

fn in_5h_block(ms: i64) -> bool {
    ms >= block_5h_ago_ms()
}

/// RFC3339（`2026-12-22T10:00:00Z`）→ epoch ms（UTC）。取不到返回 None。
/// 入口强制 ASCII + 长度校验：含中文等多字节字符时直接返回 None，避免字节切片落在字符中间。
fn parse_ts_ms(s: &str) -> Option<i64> {
    if !s.is_ascii() || s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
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

/// 通用只读 SQLite 单值查询（绝不写库、短超时、锁冲突安全降级 None）
pub fn read_sqlite_kv(db: &Path, table: &str, key_col: &str, val_col: &str, key: &str) -> Option<String> {
    if !db.is_file() {
        return None;
    }
    // 表名与列名仅允许字母数字和下划线，防止拼接注入
    let valid_ident = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_ident(table) || !valid_ident(key_col) || !valid_ident(val_col) {
        return None;
    }
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = rusqlite::Connection::open_with_flags(db, flags).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(250));
    let sql = format!("SELECT {val_col} FROM {table} WHERE {key_col} = ?1 LIMIT 1");
    let mut stmt = conn.prepare(&sql).ok()?;
    let mut rows = stmt.query([key]).ok()?;
    let row = rows.next().ok()??;
    if let Ok(s) = row.get::<_, String>(0) {
        return Some(s);
    }
    if let Ok(bytes) = row.get::<_, Vec<u8>>(0) {
        return String::from_utf8(bytes).ok();
    }
    None
}

// ── 本地自动探测描述（供设置页展示状态灯）──────────────────────────────────

pub fn detect_hint(app: &str) -> (bool, String) {
    let home = home_dir();
    let appdata = appdata_dir();
    let localappdata = localappdata_dir();
    match app {
        "OpenCode" => {
            if home.join(".local/share/opencode/opencode.db").is_file() {
                (true, "已自动发现 opencode.db（词元与费用零配置直读）".into())
            } else {
                (false, "未检测到 opencode.db".into())
            }
        }
        "Claude Code" => {
            if home.join(".claude/.credentials.json").is_file() {
                (true, "已自动发现 ~/.claude/.credentials.json（免登查 5h/7d 官方额度）".into())
            } else if home.join(".claude/projects").is_dir() {
                (true, "已发现本地对话日志（可直读词元，连接账号后可看官方 5h/7d 额度）".into())
            } else {
                (false, "未检测到本地凭证或对话日志".into())
            }
        }
        "Codex" => {
            if home.join(".codex/auth.json").is_file() {
                (true, "已自动发现 ~/.codex/auth.json（免登查官方 5h/7d 与 Credits）".into())
            } else if home.join(".codex/sessions").is_dir() {
                (true, "已发现本地会话日志（可直读词元，连接账号后可看官方额度）".into())
            } else {
                (false, "未检测到 ~/.codex 凭证或会话".into())
            }
        }
        "Cursor" => {
            if appdata.as_deref().and_then(cursor_local_token).is_some() {
                (true, "已自动发现 state.vscdb 本地令牌（免登直查官方套餐与超额费）".into())
            } else {
                (false, "可点击「连接账号」读取 Cursor 官方套餐与超额费用".into())
            }
        }
        "Windsurf" => {
            if appdata.as_deref().and_then(windsurf_cached_plan).is_some() {
                (true, "已自动发现 state.vscdb（零登录直读 Prompt / Flow 积分）".into())
            } else {
                (false, "未检测到 Windsurf 本地缓存（登录后自动读取积分）".into())
            }
        }
        "Kiro" => {
            if kiro_local_creds(appdata.as_deref(), localappdata.as_deref(), &home).is_some() {
                (true, "已自动发现 kiro-cli 凭证（免登直查套餐/赠送/超额积分）".into())
            } else {
                (false, "需登录 kiro-cli 以自动读取积分与超额".into())
            }
        }
        "Trae" | "Trae CN" => {
            if let Some(t) = appdata.as_deref().and_then(trae_local_info) {
                let ver = if t.is_cn { "Trae CN" } else { "Trae 国际版" };
                (true, format!("已识别 {ver}，连接官网账号后可读取月度额度/积分"))
            } else {
                (false, "连接 Trae 官网账号后可读取月度额度/积分".into())
            }
        }
        "Antigravity" => {
            if super::remote::has_agy_binary() {
                (true, "已检测到 agy CLI（自动读取 5h / 周额度与 AI Credits）".into())
            } else if home.join(".gemini/antigravity").is_dir() {
                (true, "已检测到 Antigravity 本地目录（自动尝试本地 Language Server 与会话统计）".into())
            } else {
                (false, "安装并登录 Antigravity 或 agy CLI 后自动读取".into())
            }
        }
        "Gemini" => {
            if gemini_oauth_token(&home).is_some() {
                (true, "已自动发现 ~/.gemini/oauth_creds.json（自动查 24h 分档配额）".into())
            } else {
                (false, "登录 Gemini CLI 后自动读取 Pro / Flash 24h 配额".into())
            }
        }
        "豆包" | "Muse" => (false, "桌面端不计额（可在 adapters/*.json 自定义 quota 规则）".into()),
        _ => (false, String::new()),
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
        conn.execute(
            "INSERT INTO session_v2 (cost, tokens_input, tokens_output, tokens_reasoning, \
             tokens_cache_read, tokens_cache_write, time_created) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            (0.42, 100, 50, 10, 5, 5, now),
        )
        .unwrap();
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
        assert_eq!(st.today_reasoning, 10);
        assert_eq!(st.month_tokens, 170);
        assert!((st.today_cost - 0.42).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn jsonl_parses_usage_tokens_and_5h_block() {
        let root = tmp_dir("jsonl");
        let proj = root.join(".claude/projects/hash");
        std::fs::create_dir_all(&proj).unwrap();
        let line = serde_json::json!({
            "message": {
                "model": "claude-sonnet-4-5",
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
        assert_eq!(st.block_tokens, 150);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windsurf_cached_plan_parses_prompt_and_flow_credits() {
        let raw = r#"{
            "planInfo": { "planName": "Pro" },
            "planStatus": {
                "usedPromptCredits": 120,
                "availablePromptCredits": 500,
                "usedFlowCredits": 300,
                "availableFlowCredits": 1500
            }
        }"#;
        let plan = parse_windsurf_cached_plan(raw).unwrap();
        assert_eq!(plan.plan_name, "Pro");
        let p = plan.prompt.unwrap();
        assert_eq!(p.used, 120.0);
        assert_eq!(p.limit, Some(500.0));
        assert_eq!(p.remaining_pct(), Some(76));
        let f = plan.flow.unwrap();
        assert_eq!(f.remaining_pct(), Some(80));
    }

    #[test]
    fn cursor_sqlite_reads_access_token() {
        let root = tmp_dir("cursor");
        let dir = root.join("Cursor/User/globalStorage");
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.vscdb");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("CREATE TABLE ItemTable (key TEXT PRIMARY KEY, value TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            ("cursorAuth/accessToken", "eyJ.test.jwt"),
        )
        .unwrap();
        drop(conn);

        assert_eq!(cursor_local_token(&root).as_deref(), Some("eyJ.test.jwt"));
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
        assert_eq!(st.today_msgs, 1);
        assert_eq!(st.today_rounds, 3);
        assert_eq!(st.week_sessions, 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_ts_ms_rejects_non_ascii_and_short_inputs() {
        let ok = parse_ts_ms("2026-12-22T10:00:00Z").expect("合法 RFC3339 应解析成功");
        assert!(ok > 0);
        // 含中文的非法时间戳：返回 None，不得 panic
        assert!(parse_ts_ms("2026-12-22T10:00:00中文").is_none());
        assert!(parse_ts_ms("2026年12月22日 10:00").is_none());
        assert!(parse_ts_ms("2026-12-22").is_none());
        // 64 位哈希夹杂中文同样不得 panic
        assert!(parse_ts_ms("7a2f9c1d4e6b80af123456789abcdef0123456789abcdef0123456789abcdef0 中文").is_none());
    }

    #[test]
    fn missing_data_returns_none() {
        let root = tmp_dir("missing");
        assert!(opencode_stats(&root).is_none());
        assert!(jsonl_stats(&root, &[".claude/projects"]).is_none());
        assert!(antigravity_stats(&root).is_none());
        assert!(windsurf_cached_plan(&root).is_none());
        assert!(cursor_local_token(&root).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
