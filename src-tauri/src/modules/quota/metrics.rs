// 额度 / 状态可靠性指标埋点（§1 验收指标 + §8 可观测性，P0）
//
// 每个适配器独立记录：
//   · 最近成功时间 last_success_at
//   · 失败原因分布 failure_reason_distribution（沿用 error_kind 口径）
//   · unknown 累计时长 / 有值率（按时间口径）
//   · 采样延迟（最近 / 最大 / 平均）
//   · 「标为误报」一键记录（内存 + 本地 JSONL，供 7 天验收统计误报率）
//
// 所有数据只存本地，不上传；诊断导出前统一脱敏（见 diagnostics.rs）。

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

const MAX_FALSE_POSITIVES: usize = 200;
/// 两次采样间隔最多计入 10 分钟，避免电脑休眠一夜把 unknown / known 时长灌爆。
const MAX_GAP_MS: i64 = 10 * 60_000;

#[derive(Default, Clone)]
struct AdapterMetric {
    first_seen_ms: i64,
    last_sample_ms: i64,
    last_known: Option<bool>,
    known_ms: u64,
    unknown_ms: u64,
    samples: u64,
    fresh_samples: u64,
    last_success_at: Option<i64>,
    failure_counts: HashMap<String, u64>,
    last_latency_ms: u64,
    max_latency_ms: u64,
    total_latency_ms: u64,
    latency_samples: u64,
}

fn map() -> &'static Mutex<HashMap<String, AdapterMetric>> {
    static M: OnceLock<Mutex<HashMap<String, AdapterMetric>>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

fn false_positive_list() -> &'static Mutex<VecDeque<Value>> {
    static FP: OnceLock<Mutex<VecDeque<Value>>> = OnceLock::new();
    FP.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// 每轮构建完适配器行后调用一次。
/// `fresh`: 是否拿到了新鲜的非缓存值（kind != none 且 freshness == live 且 sanity 通过）
/// `failure_kind`: 本次失败原因分类（None 表示无失败）
/// `latency_ms`: 本适配器本轮取数耗时
pub fn observe(app: &str, now_ms: i64, fresh: bool, failure_kind: Option<&str>, latency_ms: u64) {
    let app = app.trim();
    if app.is_empty() {
        return;
    }
    let mut g = map().lock().unwrap_or_else(|e| e.into_inner());
    let m = g.entry(app.to_string()).or_default();
    if m.first_seen_ms == 0 {
        m.first_seen_ms = now_ms;
    }
    // 时间口径：有值率 = known_ms / (known_ms + unknown_ms)
    if m.last_sample_ms > 0 {
        let delta = (now_ms - m.last_sample_ms).clamp(0, MAX_GAP_MS) as u64;
        match m.last_known {
            Some(true) => m.known_ms += delta,
            Some(false) => m.unknown_ms += delta,
            None => {}
        }
    }
    m.last_sample_ms = now_ms;
    m.last_known = Some(fresh);
    m.samples += 1;
    m.last_latency_ms = latency_ms;
    m.max_latency_ms = m.max_latency_ms.max(latency_ms);
    m.total_latency_ms = m.total_latency_ms.saturating_add(latency_ms);
    m.latency_samples += 1;
    if fresh {
        m.fresh_samples += 1;
        m.last_success_at = Some(now_ms);
    } else if let Some(kind) = failure_kind {
        *m.failure_counts.entry(kind.to_string()).or_insert(0) += 1;
    }
}

/// 某适配器最近一次成功拿到新鲜值的时间（epoch ms）。
pub fn last_success_at(app: &str) -> Option<i64> {
    let g = map().lock().ok()?;
    g.get(app.trim()).and_then(|m| m.last_success_at)
}

/// 当前全量指标快照（诊断导出 / 额度 fetch 增量字段用）。
pub fn snapshot(now_ms: i64) -> Value {
    let g = map().lock().unwrap_or_else(|e| e.into_inner());
    let mut adapters = serde_json::Map::new();
    for (app, m) in g.iter() {
        let gap = if m.last_known == Some(false) && m.last_sample_ms > 0 {
            (now_ms - m.last_sample_ms).clamp(0, MAX_GAP_MS) as u64
        } else {
            0
        };
        let unknown_ms = m.unknown_ms + gap;
        let total = m.known_ms + unknown_ms;
        let value_rate = if total > 0 {
            (m.known_ms as f64 * 100.0 / total as f64 * 10.0).round() / 10.0
        } else if m.samples > 0 {
            (m.fresh_samples as f64 * 100.0 / m.samples as f64 * 10.0).round() / 10.0
        } else {
            0.0
        };
        let fresh_rate = if m.samples > 0 {
            (m.fresh_samples as f64 * 100.0 / m.samples as f64 * 10.0).round() / 10.0
        } else {
            0.0
        };
        let avg_latency = m
            .total_latency_ms
            .checked_div(m.latency_samples)
            .unwrap_or(0);
        let failures_total: u64 = m.failure_counts.values().sum();
        adapters.insert(
            app.clone(),
            json!({
                "first_seen_at": m.first_seen_ms,
                "last_sample_at": m.last_sample_ms,
                "last_success_at": m.last_success_at,
                "samples": m.samples,
                "fresh_samples": m.fresh_samples,
                "fresh_sample_rate_pct": fresh_rate,
                "value_rate_pct": value_rate,
                "known_ms": m.known_ms,
                "unknown_ms": unknown_ms,
                "unknown_duration_ms": unknown_ms,
                "failure_reason_distribution": m.failure_counts,
                "failures_total": failures_total,
                "last_latency_ms": m.last_latency_ms,
                "max_latency_ms": m.max_latency_ms,
                "avg_latency_ms": avg_latency,
            }),
        );
    }
    let fp = false_positive_list()
        .lock()
        .map(|q| q.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    json!({
        "generated_at": now_ms,
        "definitions": {
            "value_rate_pct": "有值率：按时间口径统计拿到新鲜非缓存值的时间占比（目标 ≥95%）",
            "unknown_ms": "unknown / stale / 取数失败累计时长（目标 <5%）",
            "false_positive": "用户一键标记的误报记录（状态误报，目标 <1 次/天）",
        },
        "adapters": Value::Object(adapters),
        "false_positives": fp,
        "false_positive_count": fp.len(),
    })
}

/// 一键把某次状态标为误报：内存留痕 + 追加本地 JSONL（%APPDATA%\atoll\false_positives.jsonl）。
pub fn mark_false_positive(app: &str, state: &str, text: &str, now_ms: i64) -> Value {
    let rec = json!({
        "at": now_ms,
        "app": app.trim(),
        "state": state.trim(),
        "text": text.chars().take(120).collect::<String>(),
    });
    {
        let mut q = false_positive_list()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        q.push_back(rec.clone());
        while q.len() > MAX_FALSE_POSITIVES {
            q.pop_front();
        }
    }
    let path = crate::engine::paths::data_dir().join("false_positives.jsonl");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{}", rec);
    }
    rec
}

#[cfg(test)]
pub fn reset_for_test() {
    map().lock().unwrap_or_else(|e| e.into_inner()).clear();
    false_positive_list()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 全局指标是进程级单例：测试串行执行，避免 reset 互相污染。
    fn test_lock() -> &'static Mutex<()> {
        static L: OnceLock<Mutex<()>> = OnceLock::new();
        L.get_or_init(|| Mutex::new(()))
    }

    #[test]
    fn observe_tracks_success_rate_and_failure_distribution() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        let t0 = 1_900_000_000_000i64;
        observe("MetricTestA", t0, true, None, 12);
        observe("MetricTestA", t0 + 30_000, false, Some("proxy_or_timeout"), 6_000);
        observe("MetricTestA", t0 + 60_000, false, Some("proxy_or_timeout"), 6_000);
        observe("MetricTestA", t0 + 90_000, true, None, 20);
        let snap = snapshot(t0 + 90_000);
        let a = &snap["adapters"]["MetricTestA"];
        assert_eq!(a["samples"], 4);
        assert_eq!(a["fresh_samples"], 2);
        assert_eq!(a["last_success_at"], t0 + 90_000);
        assert_eq!(a["failure_reason_distribution"]["proxy_or_timeout"], 2);
        assert_eq!(a["unknown_duration_ms"], 60_000);
        // 已知 30s + 未知 60s → 33.3%
        assert!((a["value_rate_pct"].as_f64().unwrap() - 33.3).abs() < 0.2);
        assert_eq!(a["max_latency_ms"], 6_000);
    }

    #[test]
    fn false_positive_is_recorded_with_trimmed_text() {
        let _g = test_lock().lock().unwrap_or_else(|e| e.into_inner());
        reset_for_test();
        let long = "x".repeat(200);
        let rec = mark_false_positive("FpApp", "run", &long, 12345);
        assert_eq!(rec["app"], "FpApp");
        assert!(rec["text"].as_str().unwrap().chars().count() <= 120);
        let snap = snapshot(12345);
        assert_eq!(snap["false_positive_count"], 1);
    }
}