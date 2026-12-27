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

/// 线性外推预测：按「已用百分比 / 已过时间」的燃尽率，判断剩余额度在重置前是否会耗尽。
/// 缺字段（pct / reset_at / fetched_at）或窗口不完整时安全跳过（返回 false）。
fn forecast_hit(row: &Value, now_ms: i64) -> bool {
    let Some(pct) = row["pct"].as_i64() else { return false };
    let Some(reset_at) = row["reset_at"].as_i64().filter(|t| *t > 0) else { return false };
    let Some(fetched) = row
        .pointer("/reading/fetched_at")
        .and_then(|x| x.as_i64())
        .filter(|t| *t > 0)
    else {
        return false;
    };
    if !(0..=100).contains(&pct) {
        return false;
    }
    let remaining = pct as f64;
    let used = 100.0 - remaining;
    if used <= 0.0 {
        return false;
    }
    let elapsed = now_ms - fetched;
    let window = reset_at - fetched;
    if elapsed <= 0 || window <= 0 {
        return false;
    }
    // 剩余额度按当前燃尽率能撑的时长 = remaining / (used / elapsed)；
    // 小于距重置的剩余窗口 → 重置前耗尽。
    let remaining_last = remaining * elapsed as f64 / used;
    remaining_last < window as f64
}


pub mod diagnostics;
pub mod metrics;
pub mod sanity;
mod rows;

#[cfg(test)]
mod golden_tests;

#[cfg(test)]
pub(crate) use rows::build_row;
use rows::build_rows;

// ── Module 实现 ────────────────────────────────────────────────────────────

impl Module for Quota {
    fn id(&self) -> &'static str {
        "quota"
    }

    fn title(&self) -> &'static str {
        "额度"
    }

    fn interval(&self) -> Duration {
        // 刷新节奏用配置的 refresh_secs（30 / 60 / 300 / 900）；取不到或越界兜底 30 秒
        let secs = self
            .cfg
            .lock()
            .ok()
            .map(|c| c.quota.refresh_secs)
            .unwrap_or(30);
        let secs = match secs {
            30 | 60 | 300 | 900 => secs,
            _ => 30,
        };
        Duration::from_secs(secs as u64)
    }

    fn cost(&self) -> Cost {
        Cost::THREAD
    }

    fn budget(&self) -> Duration {
        Duration::from_secs(10)
    }

    fn fetch(&self) -> Result<Value, String> {
        let (hidden, added, show_all, proxy_url, quota_cfg) = self
            .cfg
            .lock()
            .map(|c| {
                (
                    c.agents.hidden.clone(),
                    c.agents.added.clone(),
                    c.agents.quota_show_all,
                    c.proxy_url.clone(),
                    c.quota.clone(),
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
        // 统一合并注册表（agents/*.json）与兼容名单 config.agents.added，避免两者脱节；
        // 关闭后回到严格的「仅显示运行中」。
        let mut active: Vec<String> = running.clone();
        if show_all {
            let mut push_if_allowed = |name: &str| {
                let name = name.trim();
                if !name.is_empty()
                    && !hidden.iter().any(|h| h.eq_ignore_ascii_case(name))
                    && !active.iter().any(|x| x.eq_ignore_ascii_case(name))
                {
                    active.push(name.to_string());
                }
            };
            for entry in crate::modules::agent_registry::list() {
                if entry.spec.enabled {
                    push_if_allowed(&entry.spec.app);
                }
            }
            for a in &added {
                push_if_allowed(a);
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

        let now_ms = crate::engine::clock::unix_ms();
        // 运行中的 Agent 排前面并亮标（active/running），其余保持原排序稳定
        for r in all_rows.iter_mut() {
            let app = r["app"].as_str().unwrap_or("").to_string();
            r["running"] = json!(running.iter().any(|x| x.eq_ignore_ascii_case(&app)));
            // 低额度预警：剩余百分比 <= 阈值时标 low
            if quota_cfg.alert_enabled {
                if let Some(pct) = r["pct"].as_i64() {
                    if pct <= quota_cfg.alert_percent as i64 {
                        r["low"] = json!(true);
                    }
                }
            }
            // 耗尽预测：按当前消耗速度线性外推，重置前会耗尽则标 forecast_hit
            if quota_cfg.forecast_warn && forecast_hit(r, now_ms) {
                r["forecast_hit"] = json!(true);
            }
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
            "display_mode": quota_cfg.display_mode,
            "refresh_secs": quota_cfg.refresh_secs,
            "alert_enabled": quota_cfg.alert_enabled,
            "alert_percent": quota_cfg.alert_percent,
            "forecast_warn": quota_cfg.forecast_warn,
            "proxy": remote::system_proxy_summary(),
            "summary": {
                "active_count": active.len(),
                "running_count": running.len(),
                "today_tokens": total_today_tokens,
                "today_cost_usd": (total_today_cost * 100.0).round() / 100.0,
            },
            "note": "",
            // 增量字段（P0 可观测性）：每适配器最近成功时间 / 失败原因分布 / unknown 时长 / 有值率
            "metrics": metrics::snapshot(crate::engine::clock::unix_ms()),
            // 增量字段：OAuth 续期状态与只读 / 停用提醒（写回保命）
            "oauth_renewal": {
                "status": remote::renewal_status(),
                "reminders": remote::renewal_reminders(),
            },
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
        _ => {
            // 自定义适配器若声明了 api_key 额度源，也在额度页暴露对应 Key 输入框
            if let Some(entry) = crate::modules::agent_registry::get(app) {
                if let Some(q) = entry.spec.quota {
                    if q.kind.trim().eq_ignore_ascii_case("api_key") {
                        let prov = q.provider.trim().to_ascii_lowercase();
                        if !prov.is_empty() {
                            return json!([{
                                "id": prov,
                                "label": format!("{} API Key", q.provider.trim()),
                                "type": if prov == "relay" { "relay" } else { "key" },
                                "configured": accounts::has_key(&prov),
                                "base_url": if prov == "relay" { accounts::relay_base().unwrap_or_default() } else { String::new() },
                                "placeholder": "sk-…",
                                "hint": "自定义适配器声明的余额查询 Key",
                            }]);
                        }
                    }
                }
            }
            json!([])
        }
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

/// 「标为误报」一键记录（Agent 状态误报，写入本地指标与 JSONL，不上传）。
pub fn mark_false_positive_command(app: &str, state: &str, text: &str) -> Value {
    metrics::mark_false_positive(app, state, text, crate::engine::clock::unix_ms())
}

/// 导出脱敏诊断文件到本地 %APPDATA%\atoll\diagnostics\（路径 / 账号 / 令牌自动脱敏）。
pub fn export_diagnostics_command() -> Result<Value, String> {
    diagnostics::export(crate::engine::clock::unix_ms())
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

    let picked: Vec<(&str, &str)> = cookies
        .iter()
        .filter_map(|c| {
            let domain = c
                .domain()
                .unwrap_or_default()
                .trim_start_matches('.')
                .to_ascii_lowercase();
            if domain.is_empty() {
                return None;
            }
            let matched = hosts.iter().any(|h| {
                let h = h.trim_start_matches('.').to_ascii_lowercase();
                domain == h || domain.ends_with(&format!(".{h}"))
            });
            if matched {
                Some((c.name(), c.value()))
            } else {
                None
            }
        })
        .collect();
    if picked.is_empty() {
        return Err("未取到该平台的登录会话（请确认已在对应官方域名完成登录）".into());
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
        let dir = std::env::temp_dir().join(format!("atoll-quota-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::modules::agent_registry::set_dir(Some(&dir));
        let q = Quota {
            cfg: Arc::new(Mutex::new(Config::default())),
        };
        let out = q.fetch().unwrap();
        crate::modules::agent_registry::set_dir(None);
        let _ = std::fs::remove_dir_all(&dir);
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
            // 增量 Reading 字段：旧字段不变，新增 reading / sanity 兼容
            assert_eq!(row["reading"]["source"], "inference");
            assert_eq!(row["reading"]["confidence"], "inferred");
            assert!(row["reading"]["fetched_at"].as_i64().unwrap_or(0) > 0);
        }
    }

    #[test]
    fn reading_contract_is_additive_and_invalid_values_marked() {
        let mut row = json!({
            "app": "X", "name": "X", "kind": "percent", "pct": 150,
            "level": "bad", "reset": "", "note": "", "items": [],
            "source": "API Key", "freshness": "live",
        });
        schema::attach_reading(&mut row, schema::Source::OfficialApi, schema::Confidence::Exact, 123);
        assert_eq!(row["reading"]["source"], "official_api");
        assert_eq!(row["reading"]["confidence"], "exact");
        let out = sanity::apply("ReadingContractTest", row, 1_900_000_000_000);
        assert_eq!(out["sanity"]["ok"], false);
        assert_eq!(out["pct"], 100);
        // 异常值必须降级可信度，不能冒充精确值
        assert_ne!(out["reading"]["confidence"], "exact");
        // 旧字段保留
        assert_eq!(out["source"], "API Key");
        assert_eq!(out["kind"], "percent");
    }

    #[test]
    fn pricing_meta_attached_to_rows_with_tokens() {
        let meta = pricing::meta_at(crate::engine::clock::unix_ms());
        assert_eq!(meta["estimated"], true);
        assert_eq!(meta["effective_from"], "2026-01-01");
        assert_eq!(meta["effective_until"], "2026-12-31");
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
        let dir = std::env::temp_dir().join(format!("atoll-quota-prov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::modules::agent_registry::set_dir(Some(&dir));
        let v = providers_value(&[]);
        crate::modules::agent_registry::set_dir(None);
        let _ = std::fs::remove_dir_all(&dir);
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
    fn forecast_hit_flags_exhaustion_before_reset() {
        let now = 4_000;
        // 已用 80%、已过一半窗口：按速度撑不到重置 → 命中
        let mut row = json!({
            "pct": 20, "reset_at": 7_000,
            "reading": { "fetched_at": 1_000 }
        });
        assert!(forecast_hit(&row, now));
        // 剩余 80%：同样节奏能撑过重置 → 不命中
        row["pct"] = json!(80);
        assert!(!forecast_hit(&row, now));
        // 缺 reset_at / fetched_at：安全跳过
        let no_reset = json!({ "pct": 20, "reading": { "fetched_at": 1_000 } });
        assert!(!forecast_hit(&no_reset, now));
        let no_fetch = json!({ "pct": 20, "reset_at": 7_000 });
        assert!(!forecast_hit(&no_fetch, now));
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
