// 各在岛 Agent 的额度行构建（按 Agent 拆文件：一个适配器出问题好定位、好回滚）。
//
// 本文件只放共享工具、分发、并行调度（适配器级并行 + 独立超时 + 独立熔断在 remote 层）、
// 统一 reading 标注、sanity 校验与指标埋点。

use serde_json::{json, Value};

use crate::modules::quota::local::{self, LocalStats};
use crate::modules::quota::metrics;
use crate::modules::quota::pricing;
use crate::modules::quota::remote::{self, error_hint};
use crate::modules::quota::sanity;
use crate::modules::quota::schema::{self, attach_reading, set_reading_confidence, Confidence, Source};
use crate::modules::quota::accounts;

mod antigravity;
mod claude;
mod codex;
mod cursor;
mod gemini;
mod kiro;
mod opencode;
mod trae;
mod windsurf;

use antigravity::antigravity_row;
use claude::claude_row;
use codex::codex_row;
use cursor::cursor_row;
use gemini::gemini_row;
use kiro::kiro_row;
use opencode::opencode_row;
use trae::trae_row;
use windsurf::windsurf_row;

/// 适配器级并行时的整体等待上限：单个 HTTP 6s / CLI 5s，留 2s 余量。
/// 超过上限的适配器单独回一条「取数超时」行，不拖累其他适配器上屏。
const ADAPTER_JOIN_TIMEOUT_MS: u64 = 8_000;

pub(crate) fn stat_item(label: &str, value: String) -> Value {
    json!({ "label": label, "value": value })
}

pub(crate) fn none_row(app: &str, note: &str) -> Value {
    json!({
        "app": app, "name": app, "kind": "none",
        "pct": 0, "level": "", "reset": "",
        "note": note, "items": [], "source": "",
    })
}

pub(crate) fn fill_app(mut row: Value, app: &str) -> Value {
    row["app"] = json!(app);
    row["name"] = json!(app);
    row
}

pub(crate) fn attach_tokens(row: &mut Value, st: &LocalStats) {
    let summary = st.to_token_summary();
    row["tokens"] = summary.to_json();
    let brief = local_brief(st);
    if !brief.is_empty() {
        row["local_summary"] = json!(brief);
    }
}

pub(crate) fn local_brief(st: &LocalStats) -> String {
    if st.today_tokens > 0 {
        let mut parts = vec![format!("今日 {} 词元", schema::fmt_tokens(st.today_tokens))];
        if st.today_cost >= 0.01 {
            parts.push(format!("约 ${:.2}", st.today_cost));
        }
        if let Some(hit) = st.cache_hit_pct() {
            parts.push(format!("缓存 {hit}%"));
        }
        return parts.join(" · ");
    }
    if st.today_msgs > 0 || st.today_rounds > 0 {
        let mut parts = Vec::new();
        if st.today_msgs > 0 {
            parts.push(format!("今日 {} 会话", st.today_msgs));
        }
        if st.today_rounds > 0 {
            parts.push(format!("{} 轮对话", st.today_rounds));
        }
        if st.week_sessions > 0 {
            parts.push(format!("本周 {} 会话", st.week_sessions));
        }
        return parts.join(" · ");
    }
    String::new()
}

pub(crate) fn local_note(all_zero: bool) -> &'static str {
    if all_zero {
        "暂无本地用量数据"
    } else {
        "本地用量"
    }
}

// ── Layer 1 本地用量项 ─────────────────────────────────────────────────────

pub(crate) fn opencode_items(st: &LocalStats) -> Vec<Value> {
    let mut out = vec![
        stat_item("今日词元", schema::fmt_tokens(st.today_tokens)),
        stat_item("本月词元", schema::fmt_tokens(st.month_tokens)),
        stat_item("今日费用", format!("${:.2}", st.today_cost)),
        stat_item("本月费用", format!("${:.2}", st.month_cost)),
    ];
    if let Some(hit) = st.cache_hit_pct() {
        out.push(stat_item("缓存命中", format!("{hit}%")));
    }
    out
}

pub(crate) fn jsonl_items(st: &LocalStats) -> Vec<Value> {
    let mut out = vec![
        stat_item("今日词元", schema::fmt_tokens(st.today_tokens)),
        stat_item("今日估算", format!("~${:.2}", st.today_cost)),
        stat_item("近 7 天", schema::fmt_tokens(st.week_tokens)),
    ];
    if let Some(hit) = st.cache_hit_pct() {
        out.push(stat_item("缓存命中", format!("{hit}%")));
    } else if st.week_cost > 0.0 {
        out.push(stat_item("7 天估算", format!("~${:.2}", st.week_cost)));
    }
    out
}

pub(crate) fn cursor_items(st: &LocalStats) -> Vec<Value> {
    vec![
        stat_item("今日工作区", format!("{}", st.today_msgs)),
        stat_item("本周工作区", format!("{}", st.week_msgs)),
    ]
}

// ── 自定义适配器（adapters/*.json）额度源 ──────────────────────────────────

fn adapter_quota_row(app: &str) -> Option<Value> {
    let av = crate::modules::agent_adapters::load_all()
        .into_iter()
        .find(|a| a.spec.app.eq_ignore_ascii_case(app))?;
    let q = av.spec.quota?;
    match q.kind.trim().to_ascii_lowercase().as_str() {
        "none" => Some(none_row(app, "不计额")),
        "api_key" => {
            let prov = q.provider.trim().to_ascii_lowercase();
            let k = accounts::key(&prov)?;
            remote::key_row(&prov, &k).map(|r| fill_app(r, app))
        }
        "jsonl" => {
            let home = local::home_dir();
            let dirs: Vec<String> = q
                .paths
                .iter()
                .map(|p| crate::modules::agent_adapters::expand_env_path(p))
                .collect();
            let refs: Vec<&str> = dirs.iter().map(|s| s.as_str()).collect();
            local::jsonl_stats(&home, &refs).map(|st| {
                let mut row = json!({
                    "app": app, "name": app, "kind": "stats",
                    "pct": 0, "level": "", "reset": "",
                    "note": local_note(st.today_tokens == 0),
                    "items": jsonl_items(&st), "source": "本地词元",
                });
                attach_tokens(&mut row, &st);
                row
            })
        }
        _ => None,
    }
}

fn build_row_inner(app: &str) -> Value {
    if let Some(custom) = adapter_quota_row(app) {
        return custom;
    }
    match app {
        "豆包" | "Muse" => none_row(app, "不计额"),
        "OpenCode" => opencode_row(),
        "Claude Code" => claude_row(),
        "Codex" => codex_row(),
        "Cursor" => cursor_row(),
        "Windsurf" => windsurf_row(),
        "Kiro" => kiro_row(),
        "Trae" | "Trae CN" => trae_row(app),
        "Gemini" => gemini_row(),
        "Antigravity" => antigravity_row(app),
        _ => none_row(app, "不计额"),
    }
}

/// 每个 Agent 行对应的远端缓存键：用于把「本次为什么取不到」透传到该行。
fn error_keys_for(app: &str) -> Vec<String> {
    match app {
        "Claude Code" => vec!["login:claude".into(), "oauth:claude".into()],
        "Codex" => vec!["login:chatgpt".into(), "oauth:codex".into()],
        "Cursor" => vec![
            "login:cursor".into(),
            "oauth:cursor:jwt".into(),
            "oauth:cursor:bearer".into(),
        ],
        "Trae" => vec!["login:trae".into(), "login:trae_cn".into()],
        "Trae CN" => vec!["login:trae_cn".into(), "login:trae".into()],
        "Kiro" => vec!["oauth:kiro".into()],
        "Gemini" => vec!["oauth:gemini".into()],
        "Antigravity" => vec!["ls:antigravity".into(), "cli:antigravity".into()],
        "OpenCode" => accounts::KEY_PROVIDERS.iter().map(|p| format!("key:{p}")).collect(),
        other => {
            // 自定义适配器的 api_key 额度源
            let mut keys = vec![format!("key:{}", other.to_ascii_lowercase())];
            keys.push("key:relay".into());
            keys
        }
    }
}

/// 远端拉取失败且当前行不是实时成功状态时，把失败原因、可读提示与上次成功时间写进行数据（绝不静默空白）。
fn attach_remote_error(row: &mut Value, app: &str) {
    if row["freshness"].as_str() == Some("live") || row.get("error_kind").is_some() {
        return;
    }
    let keys = error_keys_for(app);
    let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
    if let Some(err) = remote::latest_remote_error(&refs) {
        let hint = err["hint"].as_str().unwrap_or("暂时无法获取").to_string();
        row["error"] = err["message"].clone();
        row["error_kind"] = err["kind"].clone();
        row["error_hint"] = json!(hint);
        if row["kind"] == "none" || row["kind"] == "stats" {
            row["note"] = json!(format!("{hint}（当前显示本地数据）"));
        }
    }
}

/// 增量标注 Reading（source / fetched_at / confidence）：只新增字段，不动旧字段与前端契约。
fn ensure_reading(row: &mut Value, now_ms: i64) {
    if row.get("reading").is_some() {
        if row["freshness"].as_str() == Some("stale") {
            let conf = row.pointer("/reading/confidence").and_then(|x| x.as_str()).unwrap_or("");
            if conf != "stale" {
                set_reading_confidence(row, Confidence::Stale, None);
            }
        }
        return;
    }
    let src = row["source"].as_str().unwrap_or("");
    let source = if src.contains("agy CLI") || src.contains("Language Server") {
        Source::LocalDaemon
    } else if src.contains("本地")
        && !src.contains("本地令牌")
        && !src.contains("本地 OAuth")
        && !src.contains("本地 + API")
    {
        Source::LocalFile
    } else if src.is_empty() {
        Source::Inference
    } else {
        Source::OfficialApi
    };
    let confidence = if row["freshness"].as_str() == Some("stale") {
        Confidence::Stale
    } else if row["kind"].as_str() == Some("none") {
        Confidence::Inferred
    } else {
        Confidence::Exact
    };
    attach_reading(row, source, confidence, now_ms);
}

/// 单适配器完整构建：取数 → 错误透传 → Reading 标注 → sanity 校验 → 指标埋点。
pub(crate) fn build_row(app: &str) -> Value {
    let started = std::time::Instant::now();
    let now = crate::engine::clock::unix_ms();
    let prev_success = metrics::last_success_at(app);
    let mut row = build_row_inner(app);
    attach_remote_error(&mut row, app);
    ensure_reading(&mut row, now);
    // 含词元 / 费用估算的行：挂单价表生效日期；过期自动降级为「估算」口径
    if row.get("tokens").is_some() {
        let expired = pricing::is_expired_at(now);
        row["pricing"] = pricing::meta_at(now);
        if expired {
            set_reading_confidence(&mut row, Confidence::Estimated, None);
        }
    }
    row = sanity::apply(app, row, now);

    let is_applicable = !(row["kind"] == "none" && row["note"] == "不计额");
    let fresh = is_applicable
        && row["freshness"].as_str() == Some("live")
        && row["error_kind"].is_null()
        && row.get("sanity").and_then(|s| s.get("ok")).and_then(|o| o.as_bool()) != Some(false);
    let failure_kind = row["error_kind"].as_str().map(|s| s.to_string());
    if is_applicable {
        if !fresh && row["last_success_at"].is_null() {
            if let Some(t) = prev_success {
                row["last_success_at"] = json!(t);
            }
        }
        metrics::observe(
            app,
            now,
            fresh,
            failure_kind.as_deref(),
            started.elapsed().as_millis() as u64,
        );
    }
    row
}

/// 并行等待超时的兜底行：单独标「取数超时」，不拖累其他适配器。
fn timeout_row(app: &str) -> Value {
    let now = crate::engine::clock::unix_ms();
    let mut row = none_row(app, "取数超时（其他适配器不受影响）");
    row["error_kind"] = json!("proxy_or_timeout");
    row["error_hint"] = json!(error_hint("proxy_or_timeout"));
    row["error"] = json!("适配器整体取数超时（>8s）");
    row["freshness"] = json!("stale");
    attach_reading(&mut row, Source::Inference, Confidence::Stale, now);
    if let Some(t) = metrics::last_success_at(app) {
        row["last_success_at"] = json!(t);
    }
    metrics::observe(
        app,
        now,
        false,
        Some("proxy_or_timeout"),
        ADAPTER_JOIN_TIMEOUT_MS,
    );
    row
}

/// 适配器级并行构建：每个 Agent 独立线程、独立超时；收集 deadline 后未返回的行单独兜底。
pub(crate) fn build_rows(active: &[String]) -> Vec<Value> {
    let mut rows: Vec<Value> = if active.len() <= 1 {
        active.iter().map(|a| build_row(a)).collect()
    } else {
        let (tx, rx) = std::sync::mpsc::channel::<(String, Value)>();
        for app in active {
            let app = app.clone();
            let tx = tx.clone();
            // 独立线程：超时后不阻塞主流程，结果晚到也只会发往已丢弃的 channel
            std::thread::spawn(move || {
                let row = build_row(&app);
                let _ = tx.send((app, row));
            });
        }
        drop(tx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(ADAPTER_JOIN_TIMEOUT_MS);
        let mut got: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        while got.len() < active.len() {
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            match rx.recv_timeout(rem) {
                Ok((app, row)) => {
                    got.insert(app, row);
                }
                Err(_) => break,
            }
        }
        active
            .iter()
            .map(|a| got.remove(a).unwrap_or_else(|| timeout_row(a)))
            .collect()
    };
    // 排序：percent（最紧在前）> stats（有积分/词元在前）> none
    rows.sort_by_key(|r| match r["kind"].as_str().unwrap_or("") {
        "percent" => (0u8, r["pct"].as_i64().unwrap_or(100)),
        "stats" => {
            let has_credits = r.get("credits").is_some();
            (1u8, if has_credits { 0 } else { 1 })
        }
        _ => (2u8, 0),
    });
    rows
}