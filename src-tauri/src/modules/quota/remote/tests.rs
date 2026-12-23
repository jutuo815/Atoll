use serde_json::Value;
use std::process::Command;
use std::time::Duration;
use super::common::run_cli_with_timeout;
use super::providers::{
    parse_claude_usage, parse_codex_auth, parse_codex_wham_usage, parse_cursor_usage,
    parse_gemini_quota, parse_kiro_usage_limits,
};

#[cfg(windows)]
#[test]
fn cli_timeout_kills_hung_process() {
let mut cmd = Command::new("powershell");
cmd.args(["-NoProfile", "-Command", "Start-Sleep -Seconds 10"]);
let res = run_cli_with_timeout(&mut cmd, Duration::from_millis(300));
assert!(res.is_err(), "挂起命令必须超时返回错误");
assert!(res.unwrap_err().contains("超时"));
}

#[cfg(windows)]
#[test]
fn cli_normal_command_captures_output() {
let mut cmd = Command::new("cmd");
cmd.args(["/C", "echo", "atoll-cli-ok"]);
let out = run_cli_with_timeout(&mut cmd, Duration::from_secs(3)).unwrap();
assert!(out.status.success());
let stdout = String::from_utf8_lossy(&out.stdout);
assert!(stdout.contains("atoll-cli-ok"));
}

#[test]
fn codex_auth_parses_nested_tokens_object() {
let raw = r#"{
"OPENAI_API_KEY": null,
"tokens": {
"access_token": "eyJ.nested.token",
"account_id": "acct_123"
}
}"#;
let (tok, acc) = parse_codex_auth(raw).unwrap();
assert_eq!(tok, "eyJ.nested.token");
assert_eq!(acc.as_deref(), Some("acct_123"));
}

#[test]
fn codex_wham_usage_parses_rate_limits_and_credits() {
let v: Value = serde_json::from_str(
r#"{
"plan_type": "plus",
"rate_limit": {
"primary_window": { "used_percent": 35, "limit_window_seconds": 18000, "reset_after_seconds": 7200 },
"secondary_window": { "used_percent": 20, "limit_window_seconds": 604800, "reset_after_seconds": 259200 }
},
"credits": { "has_credits": true, "balance": "12.50" }
}"#,
)
.unwrap();
let row = parse_codex_wham_usage(&v, 1_766_400_000_000, "Codex", "本地 OAuth").unwrap();
assert_eq!(row["pct"], 65);
assert_eq!(row["plan"], "plus");
assert_eq!(row["windows"].as_array().unwrap().len(), 2);
assert_eq!(row["credits"]["remaining"], 12.5);
}

#[test]
fn claude_usage_parses_model_windows_and_extra_usage() {
let v: Value = serde_json::from_str(
r#"{
"five_hour": { "utilization": 0.4, "resets_at": "2026-12-23T05:00:00Z" },
"seven_day": { "utilization": 0.25, "resets_at": "2026-12-28T00:00:00Z" },
"seven_day_sonnet": { "utilization": 0.5, "resets_at": "2026-12-28T00:00:00Z" },
"extra_usage": { "is_enabled": true, "used_credits": 420, "monthly_limit": 5000 }
}"#,
)
.unwrap();
let row = parse_claude_usage(&v, "Claude", "本地 OAuth").unwrap();
assert_eq!(row["pct"], 50);
assert_eq!(row["windows"].as_array().unwrap().len(), 3);
assert_eq!(row["credits"]["used"], 4.2);
assert_eq!(row["credits"]["limit"], 50.0);
}

#[test]
fn cursor_usage_summary_parses_plan_and_ondemand() {
let v: Value = serde_json::from_str(
r#"{
"membershipType": "pro",
"billingCycleEnd": "2027-01-01T00:00:00Z",
"individualUsage": {
"plan": { "used": 640, "limit": 2000, "totalPercentUsed": 32, "autoPercentUsed": 20, "apiPercentUsed": 44 },
"onDemand": { "used": 150, "limit": 5000 }
}
}"#,
)
.unwrap();
let row = parse_cursor_usage(&v, "本地令牌").unwrap();
assert_eq!(row["pct"], 68);
assert_eq!(row["plan"], "pro");
assert_eq!(row["windows"].as_array().unwrap().len(), 3);
assert_eq!(row["credits"]["used"], 6.4);
assert_eq!(row["credits"]["overage_cost"], 1.5);
}

#[test]
fn kiro_usage_limits_parses_plan_bonus_and_overage() {
let v: Value = serde_json::from_str(
r#"{
"nextDateReset": 1767225600,
"subscriptionInfo": { "subscriptionTitle": "Kiro Pro" },
"usageBreakdownList": [{
"currentUsageWithPrecision": 120.5,
"usageLimitWithPrecision": 500.0,
"bonuses": [{ "currentUsage": 10.0, "usageLimit": 50.0 }],
"currentOveragesWithPrecision": 2.0,
"overageCapWithPrecision": 100.0,
"overageRate": 0.04
}]
}"#,
)
.unwrap();
let row = parse_kiro_usage_limits(&v, 1_766_400_000_000).unwrap();
assert_eq!(row["pct"], 76);
assert_eq!(row["plan"], "Kiro Pro");
assert_eq!(row["credits"]["bonus_total"], 50.0);
assert_eq!(row["credits"]["overage_used"], 2.0);
}

#[test]
fn gemini_quota_groups_pro_and_flash() {
let v: Value = serde_json::from_str(
r#"{
"buckets": [
{ "modelId": "gemini-2.5-pro", "remainingFraction": 0.6 },
{ "modelId": "gemini-2.5-flash", "remainingFraction": 0.9 },
{ "modelId": "gemini-2.5-flash-lite", "remainingFraction": 1.0 }
]
}"#,
)
.unwrap();
let row = parse_gemini_quota(&v, 1_766_400_000_000).unwrap();
assert_eq!(row["pct"], 60);
assert_eq!(row["windows"].as_array().unwrap().len(), 3);
}
