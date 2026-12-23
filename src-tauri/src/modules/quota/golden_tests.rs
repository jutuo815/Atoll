//! Golden tests for the quota parsers (P1 §5).
//!
//! 样本位于 `samples/` 目录，均为脱敏构造的合法响应结构；本模块通过 `include_str!`
//! 读取样本并逐个喂给对应 parser，断言窗口数量与 label、剩余比例、重置时间、
//! 积分/余额字段、套餐与分组等精确值。另外覆盖若干「宽容降级」场景：字段缺失、
//! 类型变化（数字变字符串 / 空对象）、截断 JSON —— parser 必须返回 None 或安全降级，
//! 不得 panic，也不得返回离谱假值。
//!
//! 对应 Agent 与版本标注见 `samples/manifest.json`。

use crate::modules::quota::local::parse_windsurf_cached_plan;
use crate::modules::quota::remote::{
    parse_agy_usage, parse_claude_usage, parse_codex_wham_usage, parse_cursor_usage,
    parse_gemini_quota, parse_kiro_usage_limits, deepseek_row_for_test,
    openrouter_row_for_test, siliconflow_row_for_test,
};
use serde_json::{json, Value};

/// 固定基准时间（ms），保证倒计时与 pace 断言确定性；样本中的重置时间均晚于该时刻。
const NOW_MS: i64 = 1_766_400_000_000;

/// 读取并解析脱敏样本（`include_str!` 要求路径为字面量，故用宏拼接）。
macro_rules! load_sample {
    ($name:literal) => {{
        let raw = include_str!(concat!("samples/", $name));
        serde_json::from_str::<Value>(raw)
            .unwrap_or_else(|e| panic!("样本 {} 不是合法 JSON：{e}", $name))
    }};
}

// ── Golden：Claude Code 2.x ────────────────────────────────────────────────

/// Agent: Claude Code 2.x · 接口: /api/organizations/{uuid}/usage（或 OAuth /api/oauth/usage）
#[test]
fn golden_claude_usage_windows_and_extra_usage() {
    let v = load_sample!("claude_usage.v1.json");
    let row = parse_claude_usage(&v, "Claude 官方用量", "本地 OAuth").unwrap();

    assert_eq!(row["kind"], "percent");
    // 三个窗口：5h 60%、7d 75%、Sonnet 50%（最紧）
    assert_eq!(row["pct"], 50);

    let windows = row["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 3);
    let labels: Vec<&str> = windows.iter().map(|w| w["label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["5h", "7d", "Sonnet"]);

    // 重置时间非空（顶层与每个窗口）
    assert!(!row["reset"].as_str().unwrap().is_empty());
    for w in windows {
        assert!(!w["reset"].as_str().unwrap().is_empty());
    }

    // Extra Usage 超额封顶：420 分 → 4.2 USD，月限 5000 分 → 50.0 USD，剩余 45.8
    let credits = &row["credits"];
    assert_eq!(credits["used"], 4.2);
    assert_eq!(credits["limit"], 50.0);
    assert_eq!(credits["remaining"], 45.8);
}

// ── Golden：codex-cli 0.5x ───────────────────────────────────────────────

/// Agent: codex-cli 0.5x · 接口: ChatGPT wham/usage
#[test]
fn golden_codex_wham_rate_limits_and_credits() {
    let v = load_sample!("codex_wham.v1.json");
    let row = parse_codex_wham_usage(&v, NOW_MS, "ChatGPT 官方用量", "本地 OAuth").unwrap();

    assert_eq!(row["kind"], "percent");
    // primary 65%、secondary 80%、Review 40%（最紧）
    assert_eq!(row["pct"], 40);
    assert_eq!(row["plan"], "plus");

    let windows = row["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 3);
    let labels: Vec<&str> = windows.iter().map(|w| w["label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["5h", "7d", "Review"]);

    assert!(!row["reset"].as_str().unwrap().is_empty());

    // Credits 余额 12.50
    assert_eq!(row["credits"]["remaining"], 12.5);
}

// ── Golden：Cursor 1.x（新版 usage-summary）────────────────────────────────

/// Agent: Cursor 1.x · 接口: /api/usage-summary
#[test]
fn golden_cursor_usage_summary_plan_and_ondemand() {
    let v = load_sample!("cursor_usage.v1.json");
    let row = parse_cursor_usage(&v, "本地令牌").unwrap();

    assert_eq!(row["kind"], "percent");
    // 套餐已用 32% → 剩余 68%
    assert_eq!(row["pct"], 68);
    assert_eq!(row["plan"], "pro");

    let windows = row["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 3);
    let labels: Vec<&str> = windows.iter().map(|w| w["label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["套餐", "Auto", "API"]);

    assert!(!row["reset"].as_str().unwrap().is_empty());

    // 套餐额度：640 分 → 6.4 USD，限额 2000 分 → 20.0 USD，剩余 13.6
    let credits = &row["credits"];
    assert_eq!(credits["used"], 6.4);
    assert_eq!(credits["limit"], 20.0);
    assert_eq!(credits["remaining"], 13.6);
    // On-Demand 超额：150 分 → 1.5 USD
    assert_eq!(credits["overage_used"], 1.5);
    assert_eq!(credits["overage_cost"], 1.5);
}

// ── Golden：Cursor 1.x（旧版 /api/usage）───────────────────────────────────

/// Agent: Cursor 1.x（旧版 /api/usage）· 兼容请求计数字段
#[test]
fn golden_cursor_legacy_usage_request_count() {
    let v = load_sample!("cursor_legacy_usage.v1.json");
    let row = parse_cursor_usage(&v, "账号连接").unwrap();

    assert_eq!(row["kind"], "percent");
    // 120 / 300 → 剩余 40%
    assert_eq!(row["pct"], 40);
    assert!(!row["reset"].as_str().unwrap().is_empty());
}

// ── Golden：Kiro CLI 1.x ───────────────────────────────────────────────────

/// Agent: Kiro CLI 1.x · 接口: GetUsageLimits
#[test]
fn golden_kiro_usage_limits_plan_bonus_and_overage() {
    let v = load_sample!("kiro_usage_limits.v1.json");
    let row = parse_kiro_usage_limits(&v, NOW_MS).unwrap();

    assert_eq!(row["kind"], "percent");
    // (500 - 120.5) / 500 → 76%
    assert_eq!(row["pct"], 76);
    assert_eq!(row["plan"], "Kiro Pro");

    let windows = row["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "积分");
    assert!(!row["reset"].as_str().unwrap().is_empty());

    let credits = &row["credits"];
    assert_eq!(credits["used"], 120.5);
    assert_eq!(credits["limit"], 500.0);
    assert_eq!(credits["remaining"], 379.5);
    // 赠送积分：已用 10.0 / 总额 50.0
    assert_eq!(credits["bonus_used"], 10.0);
    assert_eq!(credits["bonus_total"], 50.0);
    // 超额：2.0
    assert_eq!(credits["overage_used"], 2.0);
}

// ── Golden：Gemini CLI 1.x ─────────────────────────────────────────────────

/// Agent: Gemini CLI 1.x · 接口: retrieveUserQuota
#[test]
fn golden_gemini_quota_groups_pro_flash_lite() {
    let v = load_sample!("gemini_quota.v1.json");
    let row = parse_gemini_quota(&v, NOW_MS).unwrap();

    assert_eq!(row["kind"], "percent");
    // Pro 60%（最紧）、Flash 90%、Lite 100%
    assert_eq!(row["pct"], 60);

    let windows = row["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 3);
    let labels: Vec<&str> = windows.iter().map(|w| w["label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["Pro", "Flash", "Lite"]);

    for w in windows {
        assert!(!w["reset"].as_str().unwrap().is_empty());
    }
}

// ── Golden：agy 1.x（Antigravity）───────────────────────────────────────────

/// Agent: agy 1.x · 接口: agy usage --json
#[test]
fn golden_agy_usage_groups_windows_and_credits() {
    let v = load_sample!("agy_usage.v1.json");
    let row = parse_agy_usage(&v, NOW_MS).unwrap();

    assert_eq!(row["kind"], "percent");
    // 5h 55%（最紧）、周 70%
    assert_eq!(row["pct"], 55);

    let groups = row["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["name"], "Models");

    let windows = row["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 2);
    let labels: Vec<&str> = windows.iter().map(|w| w["label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["5h", "周"]);

    for w in windows {
        assert!(!w["reset"].as_str().unwrap().is_empty());
    }

    // AI Credits：剩余 80.0 / 总额 100.0，已用 20.0
    let credits = &row["credits"];
    assert_eq!(credits["remaining"], 80.0);
    assert_eq!(credits["limit"], 100.0);
    assert_eq!(credits["used"], 20.0);
}

// ── Golden：Windsurf 1.x（本地缓存）─────────────────────────────────────────

/// Agent: Windsurf 1.x · 本地缓存: state.vscdb cachedPlanInfo
#[test]
fn golden_windsurf_cached_plan_prompt_and_flow() {
    let raw = include_str!("samples/windsurf_cached_plan.v1.json");
    let plan = parse_windsurf_cached_plan(raw).unwrap();

    assert_eq!(plan.plan_name, "Pro");

    // Prompt：已用 120 / 500，剩余 380 → 76%
    let prompt = plan.prompt.unwrap();
    assert_eq!(prompt.used, 120.0);
    assert_eq!(prompt.limit, Some(500.0));
    assert_eq!(prompt.remaining, Some(380.0));
    assert_eq!(prompt.remaining_pct(), Some(76));
    assert!(!prompt.reset.is_empty());

    // Flow：已用 300 / 1500，剩余 1200 → 80%
    let flow = plan.flow.unwrap();
    assert_eq!(flow.used, 300.0);
    assert_eq!(flow.limit, Some(1500.0));
    assert_eq!(flow.remaining, Some(1200.0));
    assert_eq!(flow.remaining_pct(), Some(80));
    assert!(!flow.reset.is_empty());
}

// ── Golden：OpenRouter / DeepSeek / SiliconFlow 余额行 ─────────────────────

/// Agent: OpenCode · 接口: OpenRouter /api/v1/credits
#[test]
fn golden_openrouter_credits_percent_and_balance() {
    let v = load_sample!("openrouter_credits.v1.json");
    let row = openrouter_row_for_test(&v).unwrap();

    assert_eq!(row["kind"], "percent");
    // (10 - 3) / 10 → 70%
    assert_eq!(row["pct"], 70);
    assert_eq!(row["credits"]["used"], 3.0);
    assert_eq!(row["credits"]["limit"], 10.0);
    assert_eq!(row["credits"]["remaining"], 7.0);
}

/// Agent: OpenCode · 接口: DeepSeek /user/balance
#[test]
fn golden_deepseek_balance_row() {
    let v = load_sample!("deepseek_balance.v1.json");
    let row = deepseek_row_for_test(&v).unwrap();

    assert_eq!(row["kind"], "stats");
    let value = row["items"][0]["value"].as_str().unwrap();
    assert!(value.contains("12.34"), "余额展示应包含 12.34，实际：{value}");
}

/// Agent: OpenCode · 接口: SiliconFlow /v1/user/info
#[test]
fn golden_siliconflow_user_info_row() {
    let v = load_sample!("siliconflow_user_info.v1.json");
    let row = siliconflow_row_for_test(&v).unwrap();

    assert_eq!(row["kind"], "stats");
    let value = row["items"][0]["value"].as_str().unwrap();
    assert!(value.contains("8.5"), "余额展示应包含 8.5，实际：{value}");
}

// ── 宽容降级：字段缺失 / 类型变化 / 截断 JSON ───────────────────────────────

/// 空对象（必需字段全部缺失）时，各 parser 返回 None，不得 panic。
#[test]
fn degraded_empty_object_returns_none() {
    let empty = json!({});

    assert!(parse_claude_usage(&empty, "", "").is_none());
    assert!(parse_codex_wham_usage(&empty, NOW_MS, "", "").is_none());
    assert!(parse_kiro_usage_limits(&empty, NOW_MS).is_none());
    assert!(parse_gemini_quota(&empty, NOW_MS).is_none());
    assert!(parse_agy_usage(&empty, NOW_MS).is_none());

    // 本地缓存解析：空对象同样返回 None
    assert!(parse_windsurf_cached_plan("{}").is_none());

    // 余额行：缺字段 / 空数组返回 None
    assert!(openrouter_row_for_test(&json!({ "data": {} })).is_none());
    assert!(deepseek_row_for_test(&json!({ "balance_infos": [] })).is_none());
    assert!(siliconflow_row_for_test(&json!({ "data": {} })).is_none());
}

/// 类型变化：数字字段被序列化成字符串时，parser 安全跳过或降级，不返回离谱假值。
#[test]
fn degraded_number_as_string_is_safe() {
    // Claude：utilization 变成字符串 "0.40"，解析不到则按 0.0 处理，剩余比例应落在 [0, 100]
    let claude = json!({
        "five_hour": { "utilization": "0.40", "resets_at": "2026-12-24T05:00:00Z" }
    });
    let row = parse_claude_usage(&claude, "", "").unwrap();
    let pct = row["pct"].as_i64().unwrap();
    assert!((0..=100).contains(&pct), "pct 越界：{pct}");

    // agy：remaining_fraction 变成字符串，桶被跳过；分组为空 → None
    let agy = json!({
        "command": { "data": {
            "groups": [{ "title": "Models", "buckets": [
                { "label": "5h", "remaining_fraction": "0.55" }
            ] }]
        } }
    });
    assert!(parse_agy_usage(&agy, NOW_MS).is_none());

    // SiliconFlow：余额以数字给出时也应正常解析（兼容数字 / 字符串两种形态）
    let sf = json!({ "data": { "balance": 8.5 } });
    let row = siliconflow_row_for_test(&sf).unwrap();
    assert_eq!(row["kind"], "stats");
}

/// 截断 / 非法 JSON：parser 不 panic，返回 None 或安全降级。
#[test]
fn degraded_truncated_json_returns_none() {
    // Windsurf 缓存解析内部直接做 JSON 反序列化，截断内容必须返回 None
    let truncated = r#"{ "planInfo": { "planName": "Pro", "planStatus": {"usedPromptCredits": 120"#;
    assert!(parse_windsurf_cached_plan(truncated).is_none());
    assert!(parse_windsurf_cached_plan("not-json").is_none());
}

/// 空桶 / 空分组：结构合法但没有可用额度数据时返回 None。
#[test]
fn degraded_empty_buckets_and_groups_return_none() {
    let gemini = json!({ "buckets": [] });
    assert!(parse_gemini_quota(&gemini, NOW_MS).is_none());

    let agy = json!({
        "command": { "data": { "groups": [] } }
    });
    assert!(parse_agy_usage(&agy, NOW_MS).is_none());

    let cursor = json!({});
    assert!(parse_cursor_usage(&cursor, "").is_none());
}
