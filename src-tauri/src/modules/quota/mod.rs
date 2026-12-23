// Atoll 独立额度引擎（Quota v3）：严守「只显示当前在岛 Agent」边界，统一四维数据模型。
//
// 四维模型：
//   1. 额度窗口（windows / groups）：5h / 24h / 7d / 分模型 / Pacing 节奏标尺
//   2. 积分与余额（credits / sub_balances）：官方积分（Kiro / Windsurf / Antigravity / Codex）、套餐美元、超额费、多 API 现金余额
//   3. 词元与用量（tokens）：今日/本周/本月词元 + 输入/输出/推理/缓存细分 + 缓存命中率 + 5h 燃尽率 + 估算费用
//   4. 元数据（plan / source / freshness）：数据来源、新鲜度与套餐等级
//
// 数据契约：fetch 返回 { rows, unmetered, active, summary, note }。

pub mod accounts;
pub mod local;
pub mod pricing;
pub mod remote;
pub mod schema;

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Manager;

use crate::engine::config::Config;
use crate::engine::module::{Cost, Module};
use schema::{fmt_tokens, level_of};

pub type CfgHandle = Arc<Mutex<Config>>;

/// 额度引擎认识的全部已知 Agent（用于「活跃为空但本机已安装」诊断，与设置页候选保持一致）。
const KNOWN_AGENTS: &[&str] = &[
    "OpenCode",
    "Claude Code",
    "Codex",
    "Cursor",
    "Windsurf",
    "Kiro",
    "Trae",
    "Trae CN",
    "Antigravity",
    "Gemini",
    "豆包",
    "Muse",
];

struct Quota {
    cfg: CfgHandle,
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Quota { cfg })
}

// ── 展示格式化 ─────────────────────────────────────────────────────────────

fn stat_item(label: &str, value: String) -> Value {
    json!({ "label": label, "value": value })
}

fn none_row(app: &str, note: &str) -> Value {
    json!({
        "app": app, "name": app, "kind": "none",
        "pct": 0, "level": "", "reset": "",
        "note": note, "items": [], "source": "",
    })
}

fn fill_app(mut row: Value, app: &str) -> Value {
    row["app"] = json!(app);
    row["name"] = json!(app);
    row
}

fn attach_tokens(row: &mut Value, st: &local::LocalStats) {
    let summary = st.to_token_summary();
    row["tokens"] = summary.to_json();
    let brief = local_brief(st);
    if !brief.is_empty() {
        row["local_summary"] = json!(brief);
    }
}

// ── Layer 1 本地用量项 ─────────────────────────────────────────────────────

fn opencode_items(st: &local::LocalStats) -> Vec<Value> {
    let mut out = vec![
        stat_item("今日词元", fmt_tokens(st.today_tokens)),
        stat_item("本月词元", fmt_tokens(st.month_tokens)),
        stat_item("今日费用", format!("${:.2}", st.today_cost)),
        stat_item("本月费用", format!("${:.2}", st.month_cost)),
    ];
    if let Some(hit) = st.cache_hit_pct() {
        out.push(stat_item("缓存命中", format!("{hit}%")));
    }
    out
}

fn jsonl_items(st: &local::LocalStats) -> Vec<Value> {
    let mut out = vec![
        stat_item("今日词元", fmt_tokens(st.today_tokens)),
        stat_item("今日估算", format!("~${:.2}", st.today_cost)),
        stat_item("近 7 天", fmt_tokens(st.week_tokens)),
    ];
    if let Some(hit) = st.cache_hit_pct() {
        out.push(stat_item("缓存命中", format!("{hit}%")));
    } else if st.week_cost > 0.0 {
        out.push(stat_item("7 天估算", format!("~${:.2}", st.week_cost)));
    }
    out
}

fn local_brief(st: &local::LocalStats) -> String {
    if st.today_tokens > 0 {
        let mut parts = vec![format!("今日 {} 词元", fmt_tokens(st.today_tokens))];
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

fn cursor_items(st: &local::LocalStats) -> Vec<Value> {
    vec![
        stat_item("今日工作区", format!("{}", st.today_msgs)),
        stat_item("本周工作区", format!("{}", st.week_msgs)),
    ]
}

fn local_note(all_zero: bool) -> &'static str {
    if all_zero {
        "暂无本地用量数据"
    } else {
        "本地用量"
    }
}

// ── 各在岛 Agent 行构建 ────────────────────────────────────────────────────

fn opencode_row() -> Value {
    let home = local::home_dir();
    let local_stats = local::opencode_stats(&home);

    // 收集全部已配置的 API Key 余额（不再 .or_else() 吞并其余供应商）
    let mut sub_balances: Vec<schema::SubBalance> = Vec::new();
    let mut primary_percent: Option<Value> = None;
    for prov in accounts::KEY_PROVIDERS {
        if let Some(k) = accounts::key(prov) {
            if prov == "openrouter" && primary_percent.is_none() {
                if let Some(r) = remote::key_row(prov, &k) {
                    if r["kind"] == "percent" {
                        primary_percent = Some(r);
                    }
                }
            }
            if let Some(sb) = remote::key_sub_balance(prov, &k) {
                sub_balances.push(sb);
            }
        }
    }

    if let Some(mut r) = primary_percent {
        if let Some(ref st) = local_stats {
            attach_tokens(&mut r, st);
        }
        if !sub_balances.is_empty() {
            r["sub_balances"] = json!(sub_balances.iter().map(|s| s.to_json()).collect::<Vec<_>>());
        }
        return fill_app(r, "OpenCode");
    }

    if !sub_balances.is_empty() {
        let mut items = local_stats.as_ref().map(opencode_items).unwrap_or_default();
        for sb in &sub_balances {
            items.push(stat_item(&format!("{} 余额", sb.label), sb.value.clone()));
        }
        let mut row = json!({
            "app": "OpenCode", "name": "OpenCode", "kind": "stats",
            "pct": 0, "level": "", "reset": "",
            "note": "本地词元 + API 余额",
            "items": items, "source": "本地 + API",
            "sub_balances": sub_balances.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
            "can_connect": true,
        });
        if let Some(ref st) = local_stats {
            attach_tokens(&mut row, st);
        }
        return row;
    }

    match local_stats {
        Some(st) => {
            let all_zero = st.today_tokens == 0 && st.month_tokens == 0;
            let mut row = json!({
                "app": "OpenCode", "name": "OpenCode", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": opencode_items(&st), "source": "本地词元",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => none_row("OpenCode", "暂无本地用量数据"),
    }
}

fn claude_row() -> Value {
    let home = local::home_dir();
    let local_st = local::jsonl_stats(&home, &[".claude/projects"]);

    // 1) 已连接账号 cookie
    if let Some(c) = accounts::login_cookie("claude") {
        if let Some(mut r) = remote::login_row("claude", &c) {
            if let Some(ref st) = local_st {
                attach_tokens(&mut r, st);
            }
            return fill_app(r, "Claude Code");
        }
    }
    // 2) 本机已有 OAuth 凭证（临近过期或 401 时自动 refresh）
    if let Some(token) = remote::claude_access_token(&home) {
        if let Some(mut r) = remote::claude_oauth_row(&token) {
            if let Some(ref st) = local_st {
                attach_tokens(&mut r, st);
            }
            return fill_app(r, "Claude Code");
        }
    }
    // 3) 兜底：本地 jsonl 词元与 5h 账单块
    match local_st {
        Some(st) => {
            let all_zero = st.today_tokens == 0 && st.week_tokens == 0;
            let mut row = json!({
                "app": "Claude Code", "name": "Claude Code", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": jsonl_items(&st), "source": "本地词元",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => none_row("Claude Code", "暂无本地用量数据"),
    }
}

fn codex_row() -> Value {
    let home = local::home_dir();
    let local_st = local::jsonl_stats(&home, &[".codex/sessions"]);

    if let Some(c) = accounts::login_cookie("chatgpt") {
        if let Some(mut r) = remote::login_row("chatgpt", &c) {
            if let Some(ref st) = local_st {
                attach_tokens(&mut r, st);
            }
            return fill_app(r, "Codex");
        }
    }
    let auth = home.join(".codex/auth.json");
    if auth.is_file() {
        if let Some((token, account_id)) = remote::codex_tokens(&home) {
            if let Some(mut r) = remote::codex_oauth_row(&token, account_id.as_deref()) {
                if let Some(ref st) = local_st {
                    attach_tokens(&mut r, st);
                }
                return fill_app(r, "Codex");
            }
        }
    }
    match local_st {
        Some(st) => {
            let all_zero = st.today_tokens == 0 && st.week_tokens == 0;
            let mut row = json!({
                "app": "Codex", "name": "Codex", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": jsonl_items(&st), "source": "本地词元",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => none_row("Codex", "暂无本地用量数据"),
    }
}

fn cursor_row() -> Value {
    // 1) 已连接账号 Cookie
    if let Some(c) = accounts::login_cookie("cursor") {
        if let Some(r) = remote::login_row("cursor", &c) {
            return fill_app(r, "Cursor");
        }
    }
    // 2) Layer 1 免登直读 state.vscdb 本地 JWT 令牌
    if let Some(appdata) = local::appdata_dir() {
        if let Some(tok) = local::cursor_local_token(&appdata) {
            if let Some(r) = remote::cursor_bearer_row(&tok) {
                return fill_app(r, "Cursor");
            }
        }
    }
    // 3) 兜底：本地工作区活跃统计
    match local::cursor_stats() {
        Some(st) => {
            let all_zero = st.today_msgs == 0 && st.week_msgs == 0;
            let mut row = json!({
                "app": "Cursor", "name": "Cursor", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": cursor_items(&st), "source": "本地统计",
                "can_connect": true,
            });
            attach_tokens(&mut row, &st);
            row
        }
        None => none_row("Cursor", "暂无本地用量数据"),
    }
}

fn windsurf_row() -> Value {
    let Some(appdata) = local::appdata_dir() else {
        return none_row("Windsurf", "未检测到 Windsurf 本地缓存");
    };
    let Some(plan) = local::windsurf_cached_plan(&appdata) else {
        return none_row("Windsurf", "未检测到 Windsurf 积分缓存（请先登录）");
    };

    let mut windows = Vec::new();
    let mut worst: Option<(i64, String)> = None;
    let mut primary_credit: Option<schema::CreditQuota> = None;

    if let Some(p) = plan.prompt {
        if let Some(pct) = p.remaining_pct() {
            worst = Some((pct, p.reset.clone()));
            windows.push(json!({
                "label": "Prompt",
                "pct": pct,
                "level": level_of(pct as f64),
                "reset": p.reset,
                "time_pct": Value::Null,
                "pace": "ok",
                "eta": "",
            }));
        }
        primary_credit = Some(p);
    }
    if let Some(f) = plan.flow {
        if let Some(pct) = f.remaining_pct() {
            if worst.as_ref().map(|(w, _)| pct < *w).unwrap_or(true) {
                worst = Some((pct, f.reset.clone()));
            }
            windows.push(json!({
                "label": "Flow",
                "pct": pct,
                "level": level_of(pct as f64),
                "reset": f.reset,
                "time_pct": Value::Null,
                "pace": "ok",
                "eta": "",
            }));
        }
        if primary_credit.is_none() {
            primary_credit = Some(f);
        }
    }

    if let Some((pct, reset)) = worst {
        let mut row = json!({
            "app": "Windsurf", "name": "Windsurf", "kind": "percent",
            "pct": pct, "level": level_of(pct as f64), "reset": reset,
            "windows": windows,
            "plan": plan.plan_name,
            "note": "Windsurf 积分", "items": [], "source": "本地缓存",
            "freshness": "live",
        });
        if let Some(c) = primary_credit {
            row["credits"] = c.to_json();
        }
        return row;
    }

    none_row("Windsurf", "未读取到 Windsurf 积分明细")
}

fn kiro_row() -> Value {
    let home = local::home_dir();
    let appdata = local::appdata_dir();
    let localappdata = local::localappdata_dir();
    if let Some(creds) = local::kiro_local_creds(appdata.as_deref(), localappdata.as_deref(), &home) {
        if let Some(r) = remote::kiro_usage_limits_row(&creds.access_token, creds.profile_arn.as_deref()) {
            return fill_app(r, "Kiro");
        }
    }
    none_row("Kiro", "需登录 kiro-cli 以读取套餐与赠送积分")
}

fn trae_row(app: &str) -> Value {
    let local_info = local::appdata_dir().and_then(|a| local::trae_local_info(&a));
    let pref_prov = if app.eq_ignore_ascii_case("Trae CN") || local_info.as_ref().map(|t| t.is_cn).unwrap_or(false) {
        "trae_cn"
    } else {
        "trae"
    };
    if let Some(c) = accounts::login_cookie(pref_prov)
        .or_else(|| accounts::login_cookie("trae"))
        .or_else(|| accounts::login_cookie("trae_cn"))
    {
        if let Some(r) = remote::login_row(pref_prov, &c) {
            return fill_app(r, app);
        }
    }
    if let Some(t) = local_info {
        let ver = if t.is_cn { "Trae CN" } else { "Trae" };
        return json!({
            "app": app, "name": app, "kind": "stats",
            "pct": 0, "level": "", "reset": "",
            "note": format!("{ver} · 连接账号查看月度积分"),
            "items": [
                stat_item("今日工作区", format!("{}", t.today_msgs)),
                stat_item("本周工作区", format!("{}", t.week_msgs)),
            ],
            "source": "本地统计",
            "can_connect": true,
        });
    }
    none_row(app, "连接 Trae 账号以查看月度额度与积分")
}

fn gemini_row() -> Value {
    let home = local::home_dir();
    if let Some(tok) = remote::gemini_access_token(&home) {
        if let Some(r) = remote::gemini_oauth_row(&tok) {
            return fill_app(r, "Gemini");
        }
    }
    none_row("Gemini", "需登录 Gemini CLI 以读取 Pro / Flash 24h 配额")
}

fn antigravity_row(app: &str) -> Value {
    let home = local::home_dir();
    let local_st = local::antigravity_stats(&home);

    // 1) 首选：直连本机 Antigravity language_server（桌面端在跑即可，免 CLI、毫秒级）
    if let Some(mut r) = remote::antigravity_ls_row() {
        if let Some(ref st) = local_st {
            attach_tokens(&mut r, st);
        }
        return fill_app(r, app);
    }
    // 2) 备用：官方 agy CLI
    if let Some(mut r) = remote::antigravity_cli_row() {
        if let Some(ref st) = local_st {
            attach_tokens(&mut r, st);
        }
        return fill_app(r, app);
    }
    // 兜底：保留诚实提示，若本机有会话轮次也一并附带说明
    if let Some(st) = local_st {
        if st.today_msgs > 0 || st.today_rounds > 0 || st.week_sessions > 0 {
            let mut row = json!({
                "app": app, "name": app, "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": "未检测到 agy CLI · 仅显示本地对话活跃度",
                "items": [
                    stat_item("今日会话", format!("{}", st.today_msgs)),
                    stat_item("今日轮次", format!("{}", st.today_rounds)),
                    stat_item("本周会话", format!("{}", st.week_sessions)),
                ],
                "source": "本地会话",
            });
            attach_tokens(&mut row, &st);
            return row;
        }
    }
    none_row(app, "需安装并登录官方 agy CLI 以读取 5h / 周额度")
}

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

fn build_row(app: &str) -> Value {
    let mut row = build_row_inner(app);
    attach_remote_error(&mut row, app);
    row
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

/// 远端拉取失败且当前行不是实时成功状态时，把失败原因与可读提示写进行数据（绝不静默空白）。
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

fn build_rows(active: &[String]) -> Vec<Value> {
    let mut rows: Vec<Value> = active.iter().map(|a| build_row(a)).collect();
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

// ── Module 实现 ────────────────────────────────────────────────────────────

impl Module for Quota {
    fn id(&self) -> &'static str {
        "quota"
    }

    fn title(&self) -> &'static str {
        "额度"
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(30)
    }

    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    fn budget(&self) -> Duration {
        Duration::from_secs(10)
    }

    fn fetch(&self) -> Result<Value, String> {
        let (hidden, added, show_all, proxy_url) = self
            .cfg
            .lock()
            .map(|c| {
                (
                    c.agents.hidden.clone(),
                    c.agents.added.clone(),
                    c.agents.quota_show_all,
                    c.proxy_url.clone(),
                )
            })
            .unwrap_or_default();
        // 自定义代理（留空自动跟随环境变量 / Windows 系统代理）
        remote::set_custom_proxy(&proxy_url);

        let running: Vec<String> = crate::modules::bus::read_active()
            .into_iter()
            .filter(|a| !hidden.iter().any(|h| h.eq_ignore_ascii_case(a)))
            .collect();
        // 展示策略：默认「显示所有已配置/已绑定的 Agent」，运行中的排前面并亮标；
        // 关闭后回到严格的「仅显示运行中」。
        let mut active: Vec<String> = running.clone();
        if show_all {
            for a in &added {
                if !hidden.iter().any(|h| h.eq_ignore_ascii_case(a))
                    && !active.iter().any(|x| x.eq_ignore_ascii_case(a))
                {
                    active.push(a.clone());
                }
            }
        }

        if active.is_empty() {
            // 可观察诊断：活跃列表为空时，列出本机已安装但未上岛的已知 Agent，
            // 便于排查「额度行整行消失」是因为没上岛还是没装。字段 additive，不动既有契约。
            let installed: Vec<Value> = KNOWN_AGENTS
                .iter()
                .map(|app| {
                    let (installed, note) = local::detect_hint(app);
                    json!({ "app": app, "installed": installed, "note": note })
                })
                .filter(|v| v["installed"].as_bool().unwrap_or(false))
                .collect();
            if !installed.is_empty() {
                let names: Vec<&str> = installed
                    .iter()
                    .filter_map(|v| v["app"].as_str())
                    .collect();
                crate::log_line(&format!(
                    "[quota] 活跃列表为空，但本机检测到 {} 个已安装 Agent：{}（额度行需在 Agent 上岛后出现）",
                    installed.len(),
                    names.join("、")
                ));
            }
            return Ok(json!({
                "rows": [],
                "unmetered": [],
                "active": [],
                "summary": { "active_count": 0, "today_tokens": 0, "today_cost_usd": 0.0 },
                "note": "暂无在岛 Agent · 启动后自动显示其额度、积分与词元",
                "diagnostics": { "installed_not_active": installed },
            }));
        }
        let mut all_rows: Vec<Value> = build_rows(&active);
        let mut unmetered: Vec<String> = Vec::new();
        let mut rows: Vec<Value> = Vec::new();
        let mut total_today_tokens = 0u64;
        let mut total_today_cost = 0.0f64;

        // 运行中的 Agent 排前面并亮标（active/running），其余保持原排序稳定
        for r in all_rows.iter_mut() {
            let app = r["app"].as_str().unwrap_or("").to_string();
            r["running"] = json!(running.iter().any(|x| x.eq_ignore_ascii_case(&app)));
        }
        all_rows.sort_by_key(|r| if r["running"].as_bool().unwrap_or(false) { 0u8 } else { 1u8 });

        for r in all_rows {
            if let Some(t) = r.pointer("/tokens/today_total").and_then(|x| x.as_u64()) {
                total_today_tokens += t;
            }
            if let Some(c) = r.pointer("/tokens/today_cost_usd").and_then(|x| x.as_f64()) {
                total_today_cost += c;
            }
            if r["kind"] == "none" && r["note"] == "不计额" {
                if let Some(name) = r["app"].as_str() {
                    unmetered.push(name.to_string());
                }
            } else {
                rows.push(r);
            }
        }
        Ok(json!({
            "rows": rows,
            "unmetered": unmetered,
            "active": active,
            "running": running,
            "show_all": show_all,
            "proxy": remote::system_proxy_summary(),
            "summary": {
                "active_count": active.len(),
                "running_count": running.len(),
                "today_tokens": total_today_tokens,
                "today_cost_usd": (total_today_cost * 100.0).round() / 100.0,
            },
            "note": "",
        }))
    }
}

// ── 设置页：可接入方式清单 ──────────────────────────────────────────────────

fn methods_for(app: &str) -> Value {
    match app {
        "OpenCode" => json!([
            {
                "id": "openrouter", "label": "OpenRouter API Key", "type": "key",
                "configured": accounts::has_key("openrouter"),
                "placeholder": "sk-or-…", "hint": "查询 OpenRouter 剩余额度（支持多供应商并列展示）",
            },
            {
                "id": "deepseek", "label": "DeepSeek API Key", "type": "key",
                "configured": accounts::has_key("deepseek"),
                "placeholder": "sk-…", "hint": "查询 DeepSeek 账户余额",
            },
            {
                "id": "siliconflow", "label": "SiliconFlow API Key", "type": "key",
                "configured": accounts::has_key("siliconflow"),
                "placeholder": "sk-…", "hint": "查询硅基流动账户余额",
            },
            {
                "id": "moonshot", "label": "Moonshot (Kimi) API Key", "type": "key",
                "configured": accounts::has_key("moonshot"),
                "placeholder": "sk-…", "hint": "查询 Moonshot 账户可用余额",
            },
            {
                "id": "zhipu", "label": "智谱 GLM API Key", "type": "key",
                "configured": accounts::has_key("zhipu"),
                "placeholder": "id.secret", "hint": "查询智谱账户余额",
            },
            {
                "id": "minimax", "label": "MiniMax API Key", "type": "key",
                "configured": accounts::has_key("minimax"),
                "placeholder": "eyJ…", "hint": "查询 MiniMax 账户余额",
            },
            {
                "id": "relay", "label": "One-API / New-API 中转站", "type": "relay",
                "configured": accounts::has_key("relay") && accounts::relay_base().is_some(),
                "base_url": accounts::relay_base().unwrap_or_default(),
                "placeholder": "sk-…", "hint": "填写中转站 Base URL 与令牌，查询站内剩余额度（兼容 One-API / New-API）",
            },
        ]),
        "Claude Code" => json!([
            {
                "id": "claude", "label": "连接 Claude 账号", "type": "login",
                "configured": accounts::has_login("claude"),
                "hint": "在官方页登录后自动读取 5h / 7d、分模型周限与 Extra Usage 超额",
            }
        ]),
        "Codex" => json!([
            {
                "id": "chatgpt", "label": "连接 ChatGPT 账号", "type": "login",
                "configured": accounts::has_login("chatgpt"),
                "hint": "在官方页登录后自动读取 5h / 7d、Code Review 与 Credits 积分",
            }
        ]),
        "Cursor" => json!([
            {
                "id": "cursor", "label": "连接 Cursor 账号", "type": "login",
                "configured": accounts::has_login("cursor"),
                "hint": "本机已登录 Cursor 时自动免登读取；亦可手动连接官网账号",
            }
        ]),
        "Trae" | "Trae CN" => {
            let is_cn = app.eq_ignore_ascii_case("Trae CN")
                || local::appdata_dir()
                    .and_then(|a| local::trae_local_info(&a))
                    .map(|t| t.is_cn)
                    .unwrap_or(false);
            let id = if is_cn { "trae_cn" } else { "trae" };
            json!([
                {
                    "id": id,
                    "label": if is_cn { "连接 Trae CN 账号" } else { "连接 Trae 账号" },
                    "type": "login",
                    "configured": accounts::has_login(id),
                    "hint": "在官方页登录后读取月度额度与积分余额",
                }
            ])
        }
        _ => json!([]),
    }
}

/// 设置页「额度」只同步用户已添加（我的 Agent）或当前在岛上的 Agent（开箱为空，不提前堆砌）。
pub fn providers_value(added_cfg: &[String]) -> Value {
    let active = crate::modules::bus::read_active();
    let user_adapters = crate::modules::agent_adapters::load_all();

    let mut pool: Vec<String> = Vec::new();
    let mut push_unique = |name: &str| {
        if !name.trim().is_empty() && !pool.iter().any(|x| x.eq_ignore_ascii_case(name)) {
            pool.push(name.to_string());
        }
    };
    for a in &active {
        push_unique(a);
    }
    for a in added_cfg {
        push_unique(a);
    }
    for av in &user_adapters {
        push_unique(&av.spec.app);
    }

    let mut agents_out = Vec::new();
    for app in pool {
        let is_active = active.iter().any(|a| a.eq_ignore_ascii_case(&app));
        let (auto_detected, note) = local::detect_hint(&app);
        agents_out.push(json!({
            "app": app,
            "installed": true,
            "active": is_active,
            "auto_detected": auto_detected,
            "note": note,
            "methods": methods_for(&app),
        }));
    }
    json!({ "agents": agents_out, "relay_base": accounts::relay_base().unwrap_or_default(), "proxy": remote::system_proxy_summary() })
}

// ── 命令胶水（main.rs 里注册）───────────────────────────────────────────────

pub fn set_key_command(provider: &str, key: &str) -> Result<(), String> {
    accounts::set_key(provider, key)?;
    Ok(())
}

/// 保存 / 清除 One-API / New-API 中转站 Base URL
pub fn set_relay_base_command(base: &str) -> Result<(), String> {
    accounts::set_relay_base(base)?;
    Ok(())
}

/// 设置页「测试连接」：实时请求某个 Key 提供商的余额接口（不走缓存）
pub fn test_key_command(provider: &str, draft_key: Option<&str>) -> Value {
    remote::test_key(provider, draft_key)
}

/// 设置页网络诊断：当前代理 + 连通性探测
pub fn network_probe_command(url: &str) -> Value {
    remote::probe_network(url)
}

pub fn connect(handle: &tauri::AppHandle, app: &str) -> Result<Value, String> {
    let Some((provider, url)) = accounts::app_to_login(app) else {
        return Err("该 Agent 本地即可统计用量，无需连接账号".into());
    };
    if let Some(win) = handle.get_webview_window("quota-login") {
        let _ = win.show();
        let _ = win.set_focus();
    } else {
        let url: tauri::Url = url.parse().map_err(|_| "登录页地址无效".to_string())?;
        tauri::WebviewWindowBuilder::new(
            handle,
            "quota-login",
            tauri::WebviewUrl::External(url),
        )
        .title("连接账号")
        .inner_size(1000.0, 700.0)
        .skip_taskbar(false)
        .build()
        .map_err(|e| format!("打开登录窗失败：{e}"))?;
    }
    Ok(json!({ "ok": true, "provider": provider }))
}

pub fn finish_connect(handle: &tauri::AppHandle, app: &str) -> Result<(), String> {
    let Some((provider, _)) = accounts::app_to_login(app) else {
        return Err("不支持连接的 Agent".into());
    };
    let win = handle
        .get_webview_window("quota-login")
        .ok_or("登录窗口已关闭")?;
    let cookies = win.cookies().map_err(|e| format!("读取 cookie 失败：{e}"))?;
    let hosts = accounts::login_hosts(provider);

    let mut picked: Vec<(&str, &str)> = cookies
        .iter()
        .filter_map(|c| {
            let domain = c.domain().unwrap_or_default();
            if hosts.iter().any(|h| domain.contains(h)) {
                Some((c.name(), c.value()))
            } else {
                None
            }
        })
        .collect();
    if picked.is_empty() {
        picked = cookies.iter().map(|c| (c.name(), c.value())).collect();
    }
    if picked.is_empty() {
        return Err("未取到该平台的登录会话".into());
    }
    let cookie_str = picked
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    accounts::set_login(provider, &cookie_str);
    let _ = win.close();
    Ok(())
}

pub fn disconnect(provider: &str) -> Result<(), String> {
    if !accounts::is_key_provider(provider) && !accounts::is_login_provider(provider) {
        return Err(format!("未知的提供商：{provider}"));
    }
    accounts::disconnect(provider);
    Ok(())
}

// ── 单测 ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn empty_active_returns_empty_rows() {
        let q = Quota {
            cfg: Arc::new(Mutex::new(Config::default())),
        };
        let out = q.fetch().unwrap();
        assert_eq!(out["rows"], json!([]));
        assert_eq!(out["active"], json!([]));
    }

    #[test]
    fn doubao_and_muse_are_none_without_pct() {
        for app in ["豆包", "Muse"] {
            let row = build_row(app);
            assert_eq!(row["kind"], "none");
            assert_eq!(row["pct"], 0);
            assert!(row["items"].as_array().unwrap().is_empty());
            assert_eq!(row["note"], "不计额");
        }
    }

    #[test]
    fn rows_follow_active_agents_only() {
        let active = vec!["OpenCode".to_string()];
        let rows = build_rows(&active);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["app"], "OpenCode");
        assert!(rows.iter().all(|r| r["app"] == "OpenCode"));

        let empty: Vec<String> = vec![];
        assert!(build_rows(&empty).is_empty());
    }

    #[test]
    fn providers_list_only_known_active_or_installed() {
        let v = providers_value(&[]);
        for agent in v["agents"].as_array().unwrap() {
            let app = agent["app"].as_str().unwrap();
            assert!(
                [
                    "OpenCode", "Claude Code", "Codex", "Cursor",
                    "Windsurf", "Kiro", "Trae", "Trae CN",
                    "Antigravity", "Gemini", "豆包", "Muse"
                ]
                .contains(&app),
                "出现未登记平台：{app}"
            );
        }
    }

    #[test]
    fn openrouter_parse_percent_and_balance() {
        let v: Value = serde_json::from_str(r#"{"data":{"total_credits":10,"total_usage":3}}"#).unwrap();
        let row = remote::openrouter_row_for_test(&v).unwrap();
        assert_eq!(row["kind"], "percent");
        assert_eq!(row["pct"], 70);
        assert_eq!(row["level"], "");
        assert_eq!(row["credits"]["remaining"], 7.0);
    }

    #[test]
    fn deepseek_parse_balance() {
        let v: Value = serde_json::from_str(
            r#"{"balance_infos":[{"currency":"CNY","total_balance":"12.34"}]}"#,
        )
        .unwrap();
        let row = remote::deepseek_row_for_test(&v).unwrap();
        assert_eq!(row["kind"], "stats");
        assert!(row["items"][0]["value"].as_str().unwrap().contains("12.34"));
    }

    #[test]
    fn siliconflow_parse_balance() {
        let v: Value = serde_json::from_str(r#"{"data":{"balance":"8.5"}}"#).unwrap();
        let row = remote::siliconflow_row_for_test(&v).unwrap();
        assert_eq!(row["kind"], "stats");
        assert!(row["items"][0]["value"].as_str().unwrap().contains("8.5"));
    }
}
