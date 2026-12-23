// Windsurf：零登录只读 state.vscdb cachedPlanInfo 积分缓存。

use super::*;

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
        .map(|s| super::super::remote::format_countdown(s, now_ms()))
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
