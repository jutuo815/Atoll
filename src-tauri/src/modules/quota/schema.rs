// Quota v3 统一四维数据模型（额度窗口 / 积分余额 / 词元用量 / 元数据）
//
// 兼容旧字段（kind / pct / level / reset / items / windows / groups / local_summary），
// 同时输出结构化的 `credits`、`tokens`、`sub_balances`、`plan`、`freshness`，
// 前端据此渲染「默认紧凑卡 + 点击展开四维明细」。

use serde_json::{json, Value};

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct WindowQuota {
    pub group: String,
    pub label: String,
    pub pct: i64,
    pub level: String,
    pub reset: String,
    pub time_pct: Option<i64>,
    pub pace: String,
    pub eta: String,
}

#[allow(dead_code)]
impl WindowQuota {
    pub fn to_json(&self) -> Value {
        json!({
            "group": self.group,
            "label": self.label,
            "pct": self.pct,
            "level": self.level,
            "reset": self.reset,
            "time_pct": self.time_pct,
            "pace": self.pace,
            "eta": self.eta,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct CreditQuota {
    /// "积分" | "USD" | "CNY" | "次"
    pub unit: String,
    pub label: String,
    pub used: f64,
    pub limit: Option<f64>,
    pub remaining: Option<f64>,
    pub bonus_used: Option<f64>,
    pub bonus_total: Option<f64>,
    pub overage_used: Option<f64>,
    pub overage_limit: Option<f64>,
    pub overage_cost: Option<f64>,
    pub reset: String,
}

impl CreditQuota {
    pub fn remaining_pct(&self) -> Option<i64> {
        let lim = self.limit?;
        if lim <= 0.0 {
            return None;
        }
        let rem = self.remaining.unwrap_or((lim - self.used).max(0.0));
        Some(((rem / lim) * 100.0).clamp(0.0, 100.0).round() as i64)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "unit": self.unit,
            "label": self.label,
            "used": self.used,
            "limit": self.limit,
            "remaining": self.remaining,
            "pct": self.remaining_pct(),
            "bonus_used": self.bonus_used,
            "bonus_total": self.bonus_total,
            "overage_used": self.overage_used,
            "overage_limit": self.overage_limit,
            "overage_cost": self.overage_cost,
            "reset": self.reset,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct TokenSummary {
    pub today_total: u64,
    pub today_input: u64,
    pub today_output: u64,
    pub today_reasoning: u64,
    pub today_cache_read: u64,
    pub today_cache_write: u64,
    pub cache_hit_pct: Option<u64>,
    pub today_cost_usd: f64,
    pub week_total: u64,
    pub week_cost_usd: f64,
    pub month_total: u64,
    pub month_cost_usd: f64,
    pub today_msgs: u64,
    pub week_msgs: u64,
    pub today_rounds: u64,
    pub week_sessions: u64,
    /// 当前 5 小时账单块内的词元数与燃尽速率（tok/min）
    pub block_tokens: u64,
    pub block_cost_usd: f64,
    pub burn_rate_tpm: u64,
}

impl TokenSummary {
    #[allow(dead_code)]
    pub fn has_tokens(&self) -> bool {
        self.today_total > 0 || self.week_total > 0 || self.month_total > 0
    }

    pub fn to_json(&self) -> Value {
        json!({
            "today_total": self.today_total,
            "today_input": self.today_input,
            "today_output": self.today_output,
            "today_reasoning": self.today_reasoning,
            "today_cache_read": self.today_cache_read,
            "today_cache_write": self.today_cache_write,
            "cache_hit_pct": self.cache_hit_pct,
            "today_cost_usd": (self.today_cost_usd * 1000.0).round() / 1000.0,
            "week_total": self.week_total,
            "week_cost_usd": (self.week_cost_usd * 1000.0).round() / 1000.0,
            "month_total": self.month_total,
            "month_cost_usd": (self.month_cost_usd * 1000.0).round() / 1000.0,
            "today_msgs": self.today_msgs,
            "week_msgs": self.week_msgs,
            "today_rounds": self.today_rounds,
            "week_sessions": self.week_sessions,
            "block_tokens": self.block_tokens,
            "block_cost_usd": (self.block_cost_usd * 1000.0).round() / 1000.0,
            "burn_rate_tpm": self.burn_rate_tpm,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct SubBalance {
    pub provider: String,
    pub label: String,
    pub value: String,
    pub pct: Option<i64>,
    pub detail: String,
}

impl SubBalance {
    pub fn to_json(&self) -> Value {
        json!({
            "provider": self.provider,
            "label": self.label,
            "value": self.value,
            "pct": self.pct,
            "detail": self.detail,
        })
    }
}

/// 数据来源分级（§2）：取数按级降级，前一级失败才用下一级。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// 官方 API（填了 Key / 连了官方账号）
    OfficialApi,
    /// 本地守护进程 / CLI 直连（Antigravity language_server、agy CLI）
    LocalDaemon,
    /// 本地文件解析（会话文件、用量日志、state 数据库）
    LocalFile,
    /// 进程 / 窗口推断（只能推断运行 / 待命，不许推断审批）
    Inference,
}

impl Source {
    pub fn as_str(&self) -> &'static str {
        match self {
            Source::OfficialApi => "official_api",
            Source::LocalDaemon => "local_daemon",
            Source::LocalFile => "local_file",
            Source::Inference => "inference",
        }
    }
}

/// 可信度（§2）：估算 / 推断 / 缓存必须在前端视觉降级，不许冒充精确值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    Exact,
    Estimated,
    Inferred,
    Stale,
}

impl Confidence {
    pub fn as_str(&self) -> &'static str {
        match self {
            Confidence::Exact => "exact",
            Confidence::Estimated => "estimated",
            Confidence::Inferred => "inferred",
            Confidence::Stale => "stale",
        }
    }
}

/// 所有状态 / 额度值内部统一结构（增量挂到现有 row JSON 的 `reading` 字段）。
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct Reading {
    pub source: Source,
    pub fetched_at: i64,
    pub confidence: Confidence,
}

impl Reading {
    pub fn new(source: Source, confidence: Confidence, fetched_at: i64) -> Self {
        Self { source, fetched_at, confidence }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "source": self.source.as_str(),
            "fetched_at": self.fetched_at,
            "confidence": self.confidence.as_str(),
        })
    }
}

/// 给现有 row JSON 增量挂 Reading（不动旧字段与前端契约）。
pub fn attach_reading(row: &mut Value, source: Source, confidence: Confidence, fetched_at: i64) {
    row["reading"] = Reading::new(source, confidence, fetched_at).to_json();
}

/// 更新已有 reading 的可信度（保留原 source / fetched_at；缺失时按兜底创建）。
pub fn set_reading_confidence(row: &mut Value, confidence: Confidence, fetched_at: Option<i64>) {
    let existing = row.get("reading").cloned();
    let source = existing
        .as_ref()
        .and_then(|r| r.get("source").and_then(|s| s.as_str()))
        .unwrap_or("inference")
        .to_string();
    let at = fetched_at
        .or_else(|| existing.as_ref().and_then(|r| r.get("fetched_at").and_then(|x| x.as_i64())))
        .unwrap_or_else(crate::engine::clock::unix_ms);
    row["reading"] = json!({
        "source": source,
        "fetched_at": at,
        "confidence": confidence.as_str(),
    });
}

pub fn level_of(pct: f64) -> &'static str {
    if pct <= 10.0 {
        "bad"
    } else if pct <= 25.0 {
        "warn"
    } else {
        ""
    }
}

pub fn fmt_tokens(n: u64) -> String {
    if n >= 100_000_000 {
        format!("{:.1}亿", n as f64 / 100_000_000.0)
    } else if n >= 10_000_000 {
        format!("{:.0}万", n as f64 / 10_000.0)
    } else if n >= 10_000 {
        format!("{:.1}万", n as f64 / 10_000.0)
    } else {
        format!("{n}")
    }
}
