// Atoll 独立额度引擎（方案 §4）：彻底剥离 Magpie，只显示当前上岛的 Agent。
//
// 采集三层：
//   Layer 1 零登录：直读本机 Agent 原生文件（SQLite / jsonl / 会话目录），只读、不弹密钥框；
//   Layer 2 按需接入：设置页填 API Key 或内嵌登录窗收割 cookie，查官方余额 / 用量；
//   无额度概念（豆包 / Muse）标「不计额」，拿不到数据就标暂无，绝不造假。
//
// 数据契约见 docs/MODULE.md「quota」：fetch 返回 { rows, active, note }。

pub mod accounts;
pub mod local;
pub mod remote;

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Manager;

use crate::engine::module::{Cost, Module};
use crate::engine::config::Config;

pub type CfgHandle = Arc<Mutex<Config>>;

struct Quota {
    #[allow(dead_code)]
    cfg: CfgHandle,
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Quota { cfg })
}

// ── 展示格式化 ─────────────────────────────────────────────────────────────

fn fmt_tokens(n: u64) -> String {
    if n >= 10_000_000 {
        format!("{:.0}万", n as f64 / 10_000.0)
    } else if n >= 10_000 {
        format!("{:.1}万", n as f64 / 10_000.0)
    } else {
        format!("{n}")
    }
}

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

// ── Layer 1 本地用量行 ────────────────────────────────────────────────────

fn opencode_items(st: &local::LocalStats) -> Vec<Value> {
    let mut out = vec![
        stat_item("今日 Token", fmt_tokens(st.today_tokens)),
        stat_item("本月 Token", fmt_tokens(st.month_tokens)),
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
        stat_item("今日 Token", fmt_tokens(st.today_tokens)),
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
    if st.today_tokens == 0 {
        return String::new();
    }
    let mut parts = vec![format!("今日 {} tok", fmt_tokens(st.today_tokens))];
    if st.today_cost >= 0.01 {
        parts.push(format!("约 ${:.2}", st.today_cost));
    }
    if let Some(hit) = st.cache_hit_pct() {
        parts.push(format!("缓存 {hit}%"));
    }
    parts.join(" · ")
}

fn cursor_items(st: &local::LocalStats) -> Vec<Value> {
    vec![
        stat_item("今日活跃", format!("{}", st.today_msgs)),
        stat_item("本周活跃", format!("{}", st.week_msgs)),
    ]
}

fn local_note(all_zero: bool) -> &'static str {
    if all_zero {
        "暂无本地用量数据"
    } else {
        "本地用量"
    }
}

// ── 各行构建：按上岛 Agent 分流 ─────────────────────────────────────────────

fn opencode_row() -> Value {
    let home = local::home_dir();
    let local_stats = local::opencode_stats(&home);

    // Layer 2：已配置的 API Key（OpenRouter / DeepSeek / SiliconFlow / Moonshot / 智谱）
    let remote = accounts::key("openrouter")
        .and_then(|k| remote::key_row("openrouter", &k))
        .or_else(|| accounts::key("deepseek").and_then(|k| remote::key_row("deepseek", &k)))
        .or_else(|| accounts::key("siliconflow").and_then(|k| remote::key_row("siliconflow", &k)))
        .or_else(|| accounts::key("moonshot").and_then(|k| remote::key_row("moonshot", &k)))
        .or_else(|| accounts::key("zhipu").and_then(|k| remote::key_row("zhipu", &k)));

    match remote {
        Some(mut r) if r["kind"] == "percent" => {
            if let Some(ref st) = local_stats {
                let brief = local_brief(st);
                if !brief.is_empty() {
                    r["local_summary"] = json!(brief);
                }
            }
            fill_app(r, "OpenCode")
        }
        Some(mut r) => {
            let mut items = local_stats.as_ref().map(opencode_items).unwrap_or_default();
            if let Some(ri) = r.get("items").and_then(|x| x.as_array()) {
                items.extend(ri.iter().cloned());
            }
            r["items"] = json!(items);
            r["source"] = json!("API Key");
            fill_app(r, "OpenCode")
        }
        None => match local_stats {
            Some(st) => {
                let all_zero = st.today_tokens == 0 && st.month_tokens == 0;
                json!({
                    "app": "OpenCode", "name": "OpenCode", "kind": "stats",
                    "pct": 0, "level": "", "reset": "",
                    "note": local_note(all_zero),
                    "items": opencode_items(&st), "source": "本地用量",
                    "can_connect": true,
                })
            }
            None => none_row("OpenCode", "暂无本地用量数据"),
        },
    }
}

fn claude_row() -> Value {
    let home = local::home_dir();
    let local_st = local::jsonl_stats(&home, &[".claude/projects"]);
    let brief = local_st.as_ref().map(local_brief).unwrap_or_default();

    // 1) 已连接账号 cookie
    if let Some(c) = accounts::login_cookie("claude") {
        if let Some(mut r) = remote::login_row("claude", &c) {
            if !brief.is_empty() {
                r["local_summary"] = json!(brief);
            }
            return fill_app(r, "Claude Code");
        }
    }
    // 2) 本机已有 OAuth 凭证
    let creds = home.join(".claude/.credentials.json");
    if let Ok(text) = std::fs::read_to_string(&creds) {
        if let Some((token, _)) = remote::parse_claude_credentials(&text) {
            if let Some(mut r) = remote::claude_oauth_row(&token) {
                if !brief.is_empty() {
                    r["local_summary"] = json!(brief);
                }
                return fill_app(r, "Claude Code");
            }
        }
    }
    // 3) 兜底：本地 jsonl 用量
    match local_st {
        Some(st) => {
            let all_zero = st.today_tokens == 0;
            json!({
                "app": "Claude Code", "name": "Claude Code", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": jsonl_items(&st), "source": "本地用量",
                "can_connect": true,
            })
        }
        None => none_row("Claude Code", "暂无本地用量数据"),
    }
}

fn codex_row() -> Value {
    let home = local::home_dir();
    let local_st = local::jsonl_stats(&home, &[".codex/sessions"]);
    let brief = local_st.as_ref().map(local_brief).unwrap_or_default();

    if let Some(c) = accounts::login_cookie("chatgpt") {
        if let Some(mut r) = remote::login_row("chatgpt", &c) {
            if !brief.is_empty() {
                r["local_summary"] = json!(brief);
            }
            return fill_app(r, "Codex");
        }
    }
    let auth = home.join(".codex/auth.json");
    if let Ok(text) = std::fs::read_to_string(&auth) {
        if let Some((token, account_id)) = remote::parse_codex_auth(&text) {
            if let Some(mut r) = remote::codex_oauth_row(&token, account_id.as_deref()) {
                if !brief.is_empty() {
                    r["local_summary"] = json!(brief);
                }
                return fill_app(r, "Codex");
            }
        }
    }
    match local_st {
        Some(st) => {
            let all_zero = st.today_tokens == 0;
            json!({
                "app": "Codex", "name": "Codex", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": jsonl_items(&st), "source": "本地用量",
                "can_connect": true,
            })
        }
        None => none_row("Codex", "暂无本地用量数据"),
    }
}

fn cursor_row() -> Value {
    if let Some(c) = accounts::login_cookie("cursor") {
        if let Some(r) = remote::login_row("cursor", &c) {
            return fill_app(r, "Cursor");
        }
    }
    match local::cursor_stats() {
        Some(st) => {
            let all_zero = st.today_msgs == 0;
            json!({
                "app": "Cursor", "name": "Cursor", "kind": "stats",
                "pct": 0, "level": "", "reset": "",
                "note": local_note(all_zero),
                "items": cursor_items(&st), "source": "本地用量",
                "can_connect": true,
            })
        }
        None => none_row("Cursor", "暂无本地用量数据"),
    }
}

fn antigravity_row(app: &str) -> Value {
    // 优先走官方 `agy usage --json`（精准展示 Gemini Models / Claude & GPT 的周额度与 5h 额度）
    if let Some(r) = remote::antigravity_cli_row() {
        return fill_app(r, app);
    }
    // 未装 agy CLI 时诚实提示，绝不拿「几个对话」冒充额度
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
                json!({
                    "app": app, "name": app, "kind": "stats",
                    "pct": 0, "level": "", "reset": "",
                    "note": local_note(st.today_tokens == 0),
                    "items": jsonl_items(&st), "source": "本地用量",
                })
            })
        }
        _ => None,
    }
}

fn build_row(app: &str) -> Value {
    if let Some(custom) = adapter_quota_row(app) {
        return custom;
    }
    match app {
        "豆包" | "Muse" => none_row(app, "不计额"),
        "OpenCode" => opencode_row(),
        "Claude Code" => claude_row(),
        "Codex" => codex_row(),
        "Cursor" => cursor_row(),
        "Antigravity" | "Gemini" => antigravity_row(app),
        _ => none_row(app, "不计额"),
    }
}

fn build_rows(active: &[String]) -> Vec<Value> {
    let mut rows: Vec<Value> = active.iter().map(|a| build_row(a)).collect();
    // 排序：percent（最紧在前）> stats > none
    rows.sort_by_key(|r| match r["kind"].as_str().unwrap_or("") {
        "percent" => (0u8, r["pct"].as_i64().unwrap_or(100)),
        "stats" => (1u8, 0),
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
        // Layer 2 走官方接口，给足网络预算（内部单次请求 6s 超时）
        Duration::from_secs(10)
    }

    fn fetch(&self) -> Result<Value, String> {
        let active = crate::modules::agents::active_agents();
        if active.is_empty() {
            return Ok(json!({
                "rows": [],
                "unmetered": [],
                "active": [],
                "note": "暂无在岛 Agent · 启动后自动显示其额度与用量",
            }));
        }
        let all_rows: Vec<Value> = build_rows(&active);
        let mut unmetered: Vec<String> = Vec::new();
        let mut rows: Vec<Value> = Vec::new();
        for r in all_rows {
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
                "placeholder": "sk-or-…", "hint": "填入 OpenRouter 控制台 API Key，查询剩余额度",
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
        ]),
        "Claude Code" => json!([
            {
                "id": "claude", "label": "连接 Claude 账号", "type": "login",
                "configured": accounts::has_login("claude"),
                "hint": "在官方页登录后自动读取 5 小时 / 7 天用量",
            }
        ]),
        "Codex" => json!([
            {
                "id": "chatgpt", "label": "连接 ChatGPT 账号", "type": "login",
                "configured": accounts::has_login("chatgpt"),
                "hint": "在官方页登录后自动读取官方用量",
            }
        ]),
        "Cursor" => json!([
            {
                "id": "cursor", "label": "连接 Cursor 账号", "type": "login",
                "configured": accounts::has_login("cursor"),
                "hint": "在官方页登录后自动读取剩余请求额度",
            }
        ]),
        _ => json!([]),
    }
}

/// 设置页「额度」只同步用户已添加（我的 Agent）或当前在岛上的 Agent（开箱为空，不提前堆砌）。
pub fn providers_value(added_cfg: &[String]) -> Value {
    let active = crate::modules::agents::active_agents();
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
        let note = match app.as_str() {
            "Antigravity" | "Gemini" => "通过官方 agy CLI 自动读取 5h / 周额度",
            "豆包" | "Muse" => "桌面端不计额（可在 adapters/*.json 自定义 quota 规则）",
            _ => "",
        };
        agents_out.push(json!({
            "app": app,
            "installed": true,
            "active": is_active,
            "note": note,
            "methods": methods_for(&app),
        }));
    }
    json!({ "agents": agents_out })
}

// ── 命令胶水（main.rs 里注册）───────────────────────────────────────────────

pub fn set_key_command(provider: &str, key: &str) -> Result<(), String> {
    accounts::set_key(provider, key)?;
    Ok(())
}

/// 打开受控官方登录窗；返回 provider。不支持的 Agent 返回中文说明。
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

/// 收割登录窗 cookie 落盘、关窗。没取到会话 cookie 返回 Err。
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
        // 域名缺失时兜底：保留全部会话 cookie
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
        // 直接走 fetch 契约：active 为空时 rows 必须为空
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
        // 只给 OpenCode 上岛：rows 里只能有 OpenCode，不能冒出其它平台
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
        // 不访问本机真实目录：installed 全为 false 时，未上岛 Agent 不应出现
        let v = providers_value(&[]);
        for agent in v["agents"].as_array().unwrap() {
            let app = agent["app"].as_str().unwrap();
            assert!(
                ["OpenCode", "Claude Code", "Codex", "Cursor", "Antigravity", "Gemini", "豆包", "Muse"]
                    .contains(&app),
                "出现未登记平台：{app}"
            );
        }
    }

    #[test]
    fn openrouter_parse_percent_and_balance() {
        let v: Value = serde_json::from_str(
            r#"{"data":{"total_credits":10,"total_usage":3}}"#,
        )
        .unwrap();
        let row = remote::openrouter_row_for_test(&v).unwrap();
        assert_eq!(row["kind"], "percent");
        assert_eq!(row["pct"], 70);
        assert_eq!(row["level"], "");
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
