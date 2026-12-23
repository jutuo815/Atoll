// 数值 Sanity Check（§7，P2）
//
// 目标：异常值不上屏，但也不能只手一 clamp 了事。
// 规则：
//   · 额度为负数或超过已知上限；
//   · 重置时间在过去（>1 分钟）或远得离谱（>400 天）；
//   · 两次采样跳变过大且无合理解释（剩余量瞬间大幅上涨但未到重置点 / 未换窗口）；
//   · 百分比与绝对值互相矛盾（单窗口场景下差异 > 20 个百分点）。
//
// 命中任一规则：标 `sanity.ok=false` + reasons，保留上次可信值（kept_last_trusted=true）；
// 若没有历史可信值，则对明显越界字段做最小夹取并保留异常标记（kept_last_trusted=false）。

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::schema::{set_reading_confidence, Confidence};

const MAX_FUTURE_RESET_MS: i64 = 400 * 86_400_000;
const PAST_RESET_TOLERANCE_MS: i64 = 60_000;
const JUMP_UP_POINTS: i64 = 50;
const CONTRADICTION_GAP: f64 = 20.0;

#[derive(Clone)]
struct Trusted {
    at: i64,
    pct: Option<i64>,
    reset_at: Option<i64>,
    row: Value,
}

fn trusted_map() -> &'static Mutex<HashMap<String, Trusted>> {
    static T: OnceLock<Mutex<HashMap<String, Trusted>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(HashMap::new()))
}

fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

/// 对单行做 sanity 校验并返回最终上屏行。
pub fn apply(app: &str, mut row: Value, now_ms: i64) -> Value {
    let kind = row["kind"].as_str().unwrap_or("").to_string();
    // none 行（不计额 / 暂无数据）不做数值校验
    if kind == "none" {
        return row;
    }
    // 缓存 / 上次已知的旧数据：重置时间、跳变都天然可能变化，不按实时值判异常
    let is_stale = row["freshness"].as_str() == Some("stale");
    let mut reasons: Vec<String> = Vec::new();

    // 1) 百分比越界
    let raw_pct = row.get("pct").and_then(|x| x.as_i64());
    if let Some(p) = raw_pct {
        if !(0..=100).contains(&p) {
            reasons.push(format!("额度百分比越界（{p}%）"));
        }
    }

    // 2) 积分 / 余额：负数、超上限、百分比与绝对值矛盾
    let credits = row.get("credits").filter(|c| c.is_object());
    if let Some(c) = credits {
        for (label, key) in [
            ("已用", "used"),
            ("上限", "limit"),
            ("剩余", "remaining"),
            ("赠送已用", "bonus_used"),
            ("赠送总量", "bonus_total"),
            ("超额已用", "overage_used"),
            ("超额上限", "overage_limit"),
            ("超额费", "overage_cost"),
        ] {
            if let Some(x) = c.get(key).and_then(finite) {
                if x < 0.0 {
                    reasons.push(format!("{label}为负数（{x:.2}）"));
                }
            }
        }
        if let (Some(lim), Some(rem)) = (c.get("limit").and_then(finite), c.get("remaining").and_then(finite)) {
            if lim > 0.0 && rem > lim * 1.02 + 0.01 {
                reasons.push(format!("剩余（{rem:.2}）超过上限（{lim:.2}）"));
            }
        }
        let has_overage = c
            .get("overage_used")
            .and_then(finite)
            .map(|x| x > 0.0)
            .unwrap_or(false);
        let single_scope = row
            .get("windows")
            .and_then(|w| w.as_array())
            .map(|a| a.len() <= 1)
            .unwrap_or(true)
            && row.get("groups").and_then(|g| g.as_array()).map(|a| a.is_empty()).unwrap_or(true);
        if single_scope && !has_overage && !is_stale {
            if let (Some(row_pct), Some(cpct)) = (
                raw_pct,
                c.get("pct").and_then(|x| x.as_i64()),
            ) {
                if (row_pct as f64 - cpct as f64).abs() > CONTRADICTION_GAP {
                    reasons.push(format!(
                        "百分比与绝对值矛盾（行 {row_pct}% vs 积分 {cpct}%）"
                    ));
                }
            }
        }
    }

    // 3) 重置时间：过去（容忍 1 分钟）或远得离谱（>400 天）
    let reset_at = row.get("reset_at").and_then(|x| x.as_i64()).filter(|&t| t > 0);
    if !is_stale {
        if let Some(t) = reset_at {
            if t < now_ms - PAST_RESET_TOLERANCE_MS {
                reasons.push("重置时间已在过去".into());
            } else if t > now_ms + MAX_FUTURE_RESET_MS {
                reasons.push("重置时间远得离谱（超过 400 天）".into());
            }
        }
    }

    // 4) 跳变：剩余量瞬间大幅上涨但未到重置点 / 未换窗口
    let prev = trusted_map()
        .lock()
        .ok()
        .and_then(|g| g.get(app.trim()).cloned());
    if let (Some(prev), Some(cur_pct), false) = (prev.as_ref(), raw_pct, is_stale) {
        if let Some(prev_pct) = prev.pct {
            let jumped_up = cur_pct - prev_pct >= JUMP_UP_POINTS;
            if jumped_up {
                let reset_passed = prev.reset_at.map(|t| t <= now_ms).unwrap_or(false);
                let window_rotated = match (reset_at, prev.reset_at) {
                    (Some(n), Some(o)) => n > o + 60_000,
                    (Some(n), None) => n > now_ms,
                    _ => false,
                };
                let recent_unknown_reset =
                    prev.reset_at.is_none() && reset_at.is_none() && now_ms - prev.at < 10 * 60_000;
                let before_known_reset = prev.reset_at.map(|t| t > now_ms).unwrap_or(false);
                // 未到重置点、也没有换窗口，且仍在已知重置点前或两次采样间隔不超过 10 分钟 → 判为异常跳变
                if !reset_passed && !window_rotated && (recent_unknown_reset || before_known_reset) {
                    reasons.push(format!(
                        "剩余额度异常跳变（{prev_pct}% → {cur_pct}%）且未到重置点"
                    ));
                }
            }
        }
    }

    if !reasons.is_empty() {
        row["sanity"] = json!({ "ok": false, "reasons": reasons });
        if let Some(prev) = prev {
            // 保留上次可信值 + 标异常（freshness 降级为 stale）
            let mut kept = prev.row.clone();
            kept["sanity"] = json!({
                "ok": false,
                "reasons": row["sanity"]["reasons"].clone(),
                "kept_last_trusted": true,
            });
            kept["freshness"] = json!("stale");
            kept["sanity_kept_at"] = json!(prev.at);
            // 保留本次错误信息（若有），便于解释为什么没更新
            for k in ["error", "error_kind", "error_hint"] {
                if row.get(k).is_some() {
                    kept[k] = row[k].clone();
                }
            }
            let base_note = kept["note"].as_str().unwrap_or("").to_string();
            if !base_note.contains("数值异常") {
                kept["note"] = json!(format!(
                    "{}数值异常，显示上次可信值",
                    if base_note.is_empty() { String::new() } else { format!("{base_note} · ") }
                ));
            }
            set_reading_confidence(&mut kept, Confidence::Stale, prev.row.pointer("/reading/fetched_at").and_then(|x| x.as_i64()));
            kept["last_success_at"] = kept["last_success_at"]
                .as_i64()
                .or(Some(prev.at))
                .map(Value::from)
                .unwrap_or(Value::Null);
            return kept;
        }
        // 没有历史可信值：只做最小夹取并保留异常标记
        row["sanity"]["kept_last_trusted"] = json!(false);
        if let Some(p) = raw_pct {
            row["pct"] = json!(p.clamp(0, 100));
        }
        let base_note = row["note"].as_str().unwrap_or("").to_string();
        if !base_note.contains("数值异常") {
            row["note"] = json!(format!(
                "{}数值异常（已标记）",
                if base_note.is_empty() { String::new() } else { format!("{base_note} · ") }
            ));
        }
        set_reading_confidence(&mut row, Confidence::Inferred, None);
        return row;
    }

    // 通过校验且是实时数据 → 记为最新可信快照
    if row["freshness"].as_str() == Some("live") || row["freshness"].is_null() {
        let accepted = row["freshness"].as_str() == Some("live");
        if accepted {
            if let Ok(mut g) = trusted_map().lock() {
                g.insert(
                    app.trim().to_string(),
                    Trusted {
                        at: now_ms,
                        pct: raw_pct,
                        reset_at,
                        row: row.clone(),
                    },
                );
            }
        }
    }
    row
}

#[cfg(test)]
pub fn reset_for_test() {
    trusted_map().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// trusted 快照是进程级单例：测试串行执行，避免 reset 互相污染。
    fn test_lock() -> &'static Mutex<()> {
        static L: OnceLock<Mutex<()>> = OnceLock::new();
        L.get_or_init(|| Mutex::new(()))
    }

    fn row_with(pct: i64, reset_at: Option<i64>) -> Value {
        json!({
            "kind": "percent",
            "pct": pct,
            "level": "",
            "reset": "",
            "note": "测试",
            "items": [],
            "source": "API Key",
            "freshness": "live",
            "reset_at": reset_at,
            "reading": { "source": "official_api", "fetched_at": 1_000, "confidence": "exact" },
        })
    }

    #[test]
    fn out_of_range_pct_is_flagged() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());        reset_for_test();
        let out = apply("SanityRange", row_with(140, None), 1_000);
        assert_eq!(out["sanity"]["ok"], false);
        assert_eq!(out["pct"], 100, "无历史可信值时至少夹取到合法范围");
        assert_eq!(out["sanity"]["kept_last_trusted"], false);
    }

    #[test]
    fn negative_credits_and_future_reset_are_flagged() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());        reset_for_test();
        let now = 1_900_000_000_000i64;
        let mut row = row_with(50, Some(now + MAX_FUTURE_RESET_MS + 1_000));
        row["credits"] = json!({ "used": -5.0, "limit": 100.0, "remaining": 140.0, "pct": 50 });
        let out = apply("SanityCredits", row, now);
        assert_eq!(out["sanity"]["ok"], false);
        let reasons = out["sanity"]["reasons"].to_string();
        assert!(reasons.contains("负数"));
        assert!(reasons.contains("超过上限"));
        assert!(reasons.contains("重置时间"));
    }

    #[test]
    fn suspicious_jump_keeps_last_trusted_value() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());        reset_for_test();
        let now = 1_900_000_000_000i64;
        let reset = now + 3_600_000;
        let first = apply("SanityJump", row_with(20, Some(reset)), now);
        assert!(first.get("sanity").is_none());
        let second = apply("SanityJump", row_with(90, Some(reset)), now + 30_000);
        assert_eq!(second["sanity"]["ok"], false);
        assert_eq!(second["sanity"]["kept_last_trusted"], true);
        assert_eq!(second["pct"], 20, "异常跳变必须保留上次可信值");
        assert_eq!(second["freshness"], "stale");
    }

    #[test]
    fn jump_after_reset_point_is_allowed() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());        reset_for_test();
        let now = 1_900_000_000_000i64;
        let old_reset = now - 1_000;
        let _ = apply("SanityResetOk", row_with(20, Some(old_reset)), now);
        let new_reset = now + 5 * 3_600_000;
        let next = apply("SanityResetOk", row_with(90, Some(new_reset)), now + 30_000);
        assert!(next.get("sanity").is_none(), "已到重置点/换窗口的上涨属于正常重置");
        assert_eq!(next["pct"], 90);
    }

    #[test]
    fn pct_and_absolute_contradiction_is_flagged() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());        reset_for_test();
        let now = 1_900_000_000_000i64;
        let mut row = row_with(80, None);
        row["credits"] = json!({ "used": 90.0, "limit": 100.0, "remaining": 10.0, "pct": 10 });
        let out = apply("SanityContra", row, now);
        assert_eq!(out["sanity"]["ok"], false);
        assert!(out["sanity"]["reasons"].to_string().contains("矛盾"));
    }
}