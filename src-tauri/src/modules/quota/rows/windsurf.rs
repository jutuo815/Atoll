// Windsurf：零登录只读 state.vscdb 的 cachedPlanInfo 积分缓存。

use serde_json::{json, Value};

use super::*;

pub(crate) fn windsurf_row() -> Value {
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
                "level": schema::level_of(pct as f64),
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
                "level": schema::level_of(pct as f64),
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
        let now = crate::engine::clock::unix_ms();
        let mut row = json!({
            "app": "Windsurf", "name": "Windsurf", "kind": "percent",
            "pct": pct, "level": schema::level_of(pct as f64), "reset": reset,
            "windows": windows,
            "plan": plan.plan_name,
            "note": "Windsurf 积分", "items": [], "source": "本地缓存",
            "freshness": "live",
        });
        if let Some(c) = primary_credit {
            row["credits"] = c.to_json();
        }
        attach_reading(&mut row, Source::LocalFile, Confidence::Exact, now);
        return row;
    }

    none_row("Windsurf", "未读取到 Windsurf 积分明细")
}