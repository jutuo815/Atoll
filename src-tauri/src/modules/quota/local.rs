// Layer 1：零登录直读本机 Agent 原生文件（只读，不碰 DPAPI，不弹系统密钥框）。
//
// 覆盖：
//   · OpenCode：`~/.local/share/opencode/opencode.db`（session_v2 细分词元 + 费用）
//   · Claude Code / Codex：`~/.claude/projects` / `~/.codex/sessions` JSONL 增量解析 + 5h Billing Block 燃尽率
//   · Antigravity：`~/.gemini/antigravity` 本地会话与 transcript 轮次
//   · Windsurf：`%APPDATA%\Windsurf\User\globalStorage\state.vscdb`（`windsurf.settings.cachedPlanInfo` 积分）
//   · Cursor：`%APPDATA%\Cursor\User\globalStorage\state.vscdb`（`cursorAuth/accessToken` 免登 JWT + 会话统计）
//   · Kiro：`kiro-cli/data.sqlite3`（只读 `auth_kv` OAuth 令牌与 `state` profile ARN）
//   · Gemini：`~/.gemini/oauth_creds.json`
//   · Trae / Trae CN：探测 `%APPDATA%\Trae` / `Trae CN` 本地 `state.vscdb`
//
// 所有第三方 SQLite 均以 `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` + 250ms `busy_timeout` 打开，绝不写库。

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
            st.today_output += out.max(0) as u64;
            st.today_reasoning += reas.max(0) as u64;
            st.today_cache_read += cr.max(0) as u64;
            st.today_cache_write += cw.max(0) as u64;
            st.today_cost += cost;
            st.today_msgs += 1;
        }
        if in_week(created) {
            st.week_tokens += toks;
            st.week_cost += cost;
            st.week_msgs += 1;
        }
        if in_month(created) {
            st.month_tokens += toks;
            st.month_cost += cost;
        }
        if in_5h_block(created) {
            st.block_tokens += toks;
            st.block_cost += cost;
        }
    }
    Some(st)
}

// ── Claude Code / Codex：jsonl usage 字段（增量缓存 + 5h Billing Block）─────

#[derive(Clone, Debug)]
struct UsageRec {
    ms: i64,
    input: u64,
    output: u64,
    reasoning: u64,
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
        .or_else(|| v.pointer("/payload/info/last_token_usage"))
        .or_else(|| v.pointer("/payload/info/total_token_usage"))?;
    let n = |k: &str| usage.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0).max(0.0) as u64;
    let input = n("input_tokens");
    let output = n("output_tokens");
    let reasoning = n("reasoning_output_tokens") + n("reasoning_tokens");
    let cache_read = n("cache_read_input_tokens") + n("cached_input_tokens");
    let cache_write = n("cache_creation_input_tokens");
    if input + output + reasoning + cache_read + cache_write == 0 {
        return None;
    }
    let model = v
        .pointer("/message/model")
        .or_else(|| v.get("model"))
        .or_else(|| v.pointer("/payload/model"))
        .and_then(|x| x.as_str())
        .unwrap_or("");
    let cost = v
        .get("costUSD")
        .and_then(|x| x.as_f64())
        .unwrap_or_else(|| {
            pricing::estimate_cost_usd(model, input, output + reasoning, cache_read, cache_write)
        });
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
        reasoning,
        cache_read,
        cache_write,
        cost,
    })
}

fn scan_jsonl_file(p: &Path, st: &mut LocalStats, block_earliest: &mut Option<i64>) {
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
        let tokens = rec.input + rec.output + rec.reasoning + rec.cache_read + rec.cache_write;
        if in_today(rec.ms) {
            st.today_tokens += tokens;
            st.today_input += rec.input;
            st.today_output += rec.output;
            st.today_reasoning += rec.reasoning;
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
        if in_5h_block(rec.ms) {
            st.block_tokens += tokens;
            st.block_cost += rec.cost;
            *block_earliest = Some(match *block_earliest {
                Some(prev) => prev.min(rec.ms),
                None => rec.ms,
            });
        }
    }
}

fn scan_jsonl_dir(dir: &Path, st: &mut LocalStats, block_earliest: &mut Option<i64>) -> bool {
    let mut found = false;
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if scan_jsonl_dir(&p, st, block_earliest) {
                found = true;
            }
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            scan_jsonl_file(&p, st, block_earliest);
            found = true;
        }
    }
    found
}

/// 解析 `base/<dir>/**/*.jsonl` 的 usage；dirs 为候选子目录（projects / sessions 等）。
pub fn jsonl_stats(base: &Path, dirs: &[&str]) -> Option<LocalStats> {
    let mut st = LocalStats::default();
    let mut found = false;
    let mut block_earliest: Option<i64> = None;
    for d in dirs {
        let dir = if Path::new(d).is_absolute() {
            PathBuf::from(d)
        } else {
            base.join(d)
        };
        if dir.is_dir() && scan_jsonl_dir(&dir, &mut st, &mut block_earliest) {
            found = true;
        }
    }
    if st.block_tokens > 0 {
        if let Some(first_ms) = block_earliest {
            let elapsed_mins = ((now_ms() - first_ms).max(60_000) as f64) / 60_000.0;
            st.burn_rate_tpm = (st.block_tokens as f64 / elapsed_mins).round() as u64;
        }
    }
    found.then_some(st)
}

// ── Antigravity：本地会话目录 ──────────────────────────────────────────────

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

// ── Cursor：state.vscdb 免登 JWT + workspaceStorage ────────────────────────

pub fn cursor_state_db(appdata: &Path) -> PathBuf {
    appdata.join("Cursor/User/globalStorage/state.vscdb")
}

/// 从 Cursor 的 `state.vscdb` 只读抽取 `cursorAuth/accessToken`（免登查官方套餐用量）。
pub fn cursor_local_token(appdata: &Path) -> Option<String> {
    let db = cursor_state_db(appdata);
    let raw = read_sqlite_kv(&db, "ItemTable", "key", "value", "cursorAuth/accessToken")?;
    let trimmed = raw.trim().trim_matches('"').to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn cursor_stats() -> Option<LocalStats> {
    let appdata = appdata_dir()?;
    let ws = appdata.join("Cursor/User/workspaceStorage");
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

// ── Windsurf：零登录只读 state.vscdb cachedPlanInfo ────────────────────────

#[derive(Clone, Debug)]
pub struct WindsurfPlan {
    pub plan_name: String,
    pub prompt: Option<CreditQuota>,
    pub flow: Option<CreditQuota>,
}

pub fn windsurf_state_db(appdata: &Path) -> PathBuf {
    appdata.join("Windsurf/User/globalStorage/state.vscdb")
}

fn num_at(v: &Value, ptrs: &[&str]) -> Option<f64> {
    for p in ptrs {
        if let Some(node) = v.pointer(p) {
            if let Some(n) = node.as_f64() {
                return Some(n);
            }
            if let Some(s) = node.as_str() {
                if let Ok(n) = s.parse::<f64>() {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 解析 Windsurf `windsurf.settings.cachedPlanInfo` JSON（兼容新旧两种结构）
pub fn parse_windsurf_cached_plan(raw: &str) -> Option<WindsurfPlan> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let plan_name = v
        .pointer("/planInfo/planName")
        .or_else(|| v.pointer("/plan/name"))
        .or_else(|| v.get("planName"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let reset = v
        .pointer("/planStatus/planEnd")
        .or_else(|| v.pointer("/planEnd"))
        .or_else(|| v.pointer("/resetDate"))
        .and_then(|x| x.as_str())
        .map(|s| super::remote::format_countdown(s, now_ms()))
        .unwrap_or_default();

    // Prompt Credits（旧版 quotaUsage / planStatus 或新版 usage.usedMessages/messages）
    let prompt_used = num_at(
        &v,
        &[
            "/planStatus/usedPromptCredits",
            "/quotaUsage/usedPromptCredits",
            "/usage/usedMessages",
        ],
    );
    let prompt_avail = num_at(
        &v,
        &[
            "/planStatus/availablePromptCredits",
            "/quotaUsage/availablePromptCredits",
            "/usage/messages",
            "/planInfo/monthlyPromptCredits",
        ],
    );
    let prompt = match (prompt_used, prompt_avail) {
        (Some(u), Some(lim)) if lim > 0.0 => {
            // 部分版本 availablePromptCredits 为总量、部分为剩余，统一按 used + remaining 校准
            let total = if u > lim { u + lim } else { lim };
            let rem = (total - u).max(0.0);
            Some(CreditQuota {
                unit: "积分".into(),
                label: "Prompt 积分".into(),
                used: u,
                limit: Some(total),
                remaining: Some(rem),
                reset: reset.clone(),
                ..Default::default()
            })
        }
        (None, Some(lim)) if lim > 0.0 => Some(CreditQuota {
            unit: "积分".into(),
            label: "Prompt 积分".into(),
            used: 0.0,
            limit: Some(lim),
            remaining: Some(lim),
            reset: reset.clone(),
            ..Default::default()
        }),
        _ => None,
    };

    // Flow Action Credits
    let flow_used = num_at(
        &v,
        &[
            "/planStatus/usedFlowCredits",
            "/quotaUsage/usedFlowCredits",
            "/usage/usedFlowActions",
        ],
    );
    let flow_avail = num_at(
        &v,
        &[
            "/planStatus/availableFlowCredits",
            "/quotaUsage/availableFlowCredits",
            "/usage/flowActions",
            "/planInfo/monthlyFlowCredits",
        ],
    );
    let flow = match (flow_used, flow_avail) {
        (Some(u), Some(lim)) if lim > 0.0 => {
            let total = if u > lim { u + lim } else { lim };
            let rem = (total - u).max(0.0);
            Some(CreditQuota {
                unit: "积分".into(),
                label: "Flow 积分".into(),
                used: u,
                limit: Some(total),
                remaining: Some(rem),
                reset,
                ..Default::default()
            })
        }
        _ => None,
    };

    if prompt.is_none() && flow.is_none() && plan_name.is_empty() {
        return None;
    }
    Some(WindsurfPlan {
        plan_name,
        prompt,
        flow,
    })
}

pub fn windsurf_cached_plan(appdata: &Path) -> Option<WindsurfPlan> {
    let db = windsurf_state_db(appdata);
    let raw = read_sqlite_kv(
        &db,
        "ItemTable",
        "key",
        "value",
        "windsurf.settings.cachedPlanInfo",
    )?;
    parse_windsurf_cached_plan(&raw)
}

// ── Kiro：只读 kiro-cli data.sqlite3 ───────────────────────────────────────

#[derive(Clone, Debug)]
pub struct KiroCreds {
    pub access_token: String,
    pub profile_arn: Option<String>,
}

pub fn kiro_local_creds(appdata: Option<&Path>, localappdata: Option<&Path>, home: &Path) -> Option<KiroCreds> {
    let mut candidates = Vec::new();
    if let Some(a) = appdata {
        candidates.push(a.join("kiro-cli/data.sqlite3"));
        candidates.push(a.join("Kiro/data.sqlite3"));
    }
    if let Some(la) = localappdata {
        candidates.push(la.join("kiro-cli/data.sqlite3"));
    }
    candidates.push(home.join(".local/share/kiro-cli/data.sqlite3"));
    candidates.push(home.join(".kiro/data.sqlite3"));

    for db in candidates {
        if !db.is_file() {
            continue;
        }
        let raw_tok = read_sqlite_kv(&db, "auth_kv", "key", "value", "kirocli:odic:token")
            .or_else(|| read_sqlite_kv(&db, "auth_kv", "key", "value", "kirocli:social:token"));
        let Some(raw_tok) = raw_tok else { continue };
        let token = serde_json::from_str::<Value>(&raw_tok)
            .ok()
            .and_then(|v| {
                v.get("access_token")
                    .or_else(|| v.get("accessToken"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
            })
            .filter(|s| !s.is_empty());
        let Some(access_token) = token else { continue };

        let profile_arn = read_sqlite_kv(&db, "state", "key", "value", "api.codewhisperer.profile")
            .and_then(|raw_p| serde_json::from_str::<Value>(&raw_p).ok())
            .and_then(|v| v.get("arn").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .filter(|s| !s.is_empty());

        return Some(KiroCreds {
            access_token,
            profile_arn,
        });
    }
    None
}

// ── Gemini CLI：~/.gemini/oauth_creds.json ─────────────────────────────────

pub fn gemini_oauth_token(home: &Path) -> Option<String> {
    let p = home.join(".gemini/oauth_creds.json");
    let text = std::fs::read_to_string(p).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v.get("access_token")
        .or_else(|| v.get("accessToken"))
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

// ── Trae / Trae CN：本地版本探测与会话统计 ─────────────────────────────────

#[derive(Clone, Debug)]
pub struct TraeLocal {
    pub is_cn: bool,
    pub today_msgs: u64,
    pub week_msgs: u64,
}

pub fn trae_local_info(appdata: &Path) -> Option<TraeLocal> {
    let cn_dir = appdata.join("Trae CN/User/workspaceStorage");
    let intl_dir = appdata.join("Trae/User/workspaceStorage");
    let (is_cn, ws) = if cn_dir.is_dir() {
        (true, cn_dir)
    } else if intl_dir.is_dir() {
        (false, intl_dir)
    } else {
        return None;
    };
    let mut today_msgs = 0u64;
    let mut week_msgs = 0u64;
    if let Ok(entries) = std::fs::read_dir(&ws) {
        for e in entries.flatten() {
            let f = e.path().join("workspace.json");
            if f.is_file() {
                let m = file_mtime_ms(&f);
                if in_today(m) {
                    today_msgs += 1;
                }
                if in_week(m) {
                    week_msgs += 1;
                }
            }
        }
    }
    Some(TraeLocal {
        is_cn,
        today_msgs,
        week_msgs,
    })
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
