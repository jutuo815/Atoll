// 会话记录 → 前端行/子会话 JSON 的组装与状态裁决。

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::modules::agent_probes::{self, ProbeSession};
use crate::modules::agent_store::SessionRecord;

use super::signal::{format_elapsed, Signal, SIGNAL_RETAIN_SECS};

pub fn should_show(is_up: bool, sig: Option<&Signal>) -> bool {
    if is_up {
        return true;
    }
    matches!(
        sig,
        Some(s) if matches!(s.state.as_str(), "wait" | "err") && s.age_secs <= SIGNAL_RETAIN_SECS
    )
}

pub fn desktop_is_up(main_up: bool, window: Option<&str>) -> bool {
    main_up || window.is_some()
}

pub fn is_busy(is_up: bool, sig_run: bool, adapter_run: bool) -> bool {
    is_up && (sig_run || adapter_run)
}

pub fn rank_state(st: &str) -> u8 {
    match st {
        "wait_approval" => 0,
        "wait" | "wait_input" => 1,
        "err" => 2,
        "run" | "thinking" | "compacting" => 3,
        "done" => 4,
        _ => 5,
    }
}

pub fn format_session_text(rec: &SessionRecord) -> String {
    let mut text = rec.text.trim().to_string();
    if rec.state == "done" {
        if !text.starts_with("做完了") {
            text = if text.is_empty() {
                "做完了".into()
            } else {
                format!("做完了 · {text}")
            };
        }
        if let Some(et) = rec.duration_ms.and_then(format_elapsed) {
            if !text.contains("用时") {
                text = format!("{text} · 用时 {et}");
            }
        }
    } else if rec.state == "thinking" && text.is_empty() {
        text = "思考中…".into();
    } else if rec.state == "compacting" && text.is_empty() {
        text = "整理上下文中…".into();
    }
    text
}

/// 细态 → 前端 8 细态（thinking / run / tool / compacting / wait / done / err / idle）。
///
/// 契约 §2.6：前端据此渲染文案，缺失时前端回退粗态；`tool` 态需要 tool_name 才有意义。
pub fn fine_state_of(state: &str, has_tool: bool) -> &'static str {
    match state {
        "thinking" => "thinking",
        "compacting" => "compacting",
        "run" => {
            if has_tool {
                "tool"
            } else {
                "run"
            }
        }
        "wait" | "wait_approval" | "wait_input" => "wait",
        "done" => "done",
        "err" => "err",
        _ => "idle",
    }
}

pub fn session_json_from_record(
    rec: &SessionRecord,
    acked: &HashSet<String>,
    is_up: bool,
) -> Value {
    let coarse = rec.coarse_state();
    let is_wait = coarse == "wait";
    // 探针层（UIA / IO 流 / 标题）产生的等待没有 need_id，
    // 但岛内「已处理」必须能稳定命中同一条，否则每次刷新都会重新弹审批卡。
    let need_id = if rec.need_id.is_empty() && is_wait {
        format!("probe:{}:{}", rec.app, rec.text.trim())
    } else {
        rec.need_id.clone()
    };
    let is_acked = is_wait && !need_id.is_empty() && acked.contains(&need_id);
    let needs_action = is_wait && !is_acked;
    let effective_state = if needs_action {
        if rec.approval_id.is_some() {
            "wait_approval"
        } else {
            "wait"
        }
    } else if coarse == "err" {
        "err"
    } else if coarse == "run" && is_up {
        rec.state.as_str()
    } else if rec.state == "done" {
        "done"
    } else {
        "idle"
    };
    let text = format_session_text(rec);
    json!({
        "session_id": rec.session_id,
        "project": rec.project,
        "branch": rec.branch,
        "state": effective_state,
        "fine_state": fine_state_of(effective_state, rec.tool_name.is_some()),
        "coarse": if needs_action { "wait" } else if coarse == "err" { "err" } else if coarse == "run" && is_up { "run" } else { "" },
        "activity": if is_acked { format!("{text} · 已处理") } else { text },
        "when": agent_probes::human_ago(rec.updated_at),
        "tool_name": rec.tool_name,
        "tool_preview": rec.tool_preview,
        "danger": rec.danger,
        "approval_id": if needs_action { rec.approval_id.clone() } else { None },
        "started_at": if coarse == "run" && is_up { rec.started_at } else { None },
        "duration_ms": rec.duration_ms,
        "subagent_count": rec.subagent_count,
        "pid": rec.pid,
        "source": rec.source,
        "need_id": need_id,
        "needs_action": needs_action,
        "acked": is_acked,
    })
}

pub fn session_json_from_probe(p: &ProbeSession, is_up: bool) -> Value {
    let raw = p.state.unwrap_or("idle");
    let wait = matches!(raw, "wait_approval" | "wait_input");
    let running = is_up && matches!(raw, "run" | "thinking");
    let err = raw == "err";
    let done = raw == "done";
    let state = if wait {
        raw
    } else if err {
        "err"
    } else if running {
        raw
    } else if done {
        "done"
    } else {
        "idle"
    };
    let coarse = if wait {
        "wait"
    } else if err {
        "err"
    } else if running {
        "run"
    } else {
        ""
    };
    let need_id = p.need_id.clone().unwrap_or_default();
    json!({
        "session_id": p.session_id,
        "project": p.project,
        "branch": p.branch,
        "state": state,
        "fine_state": fine_state_of(state, p.tool_name.is_some()),
        "coarse": coarse,
        "activity": p.activity,
        "when": p.when,
        "tool_name": p.tool_name,
        "tool_preview": Value::Null,
        "danger": false,
        "approval_id": Value::Null,
        "started_at": if running { p.started_at } else { None },
        "duration_ms": p.duration_ms,
        "subagent_count": 0,
        "pid": Value::Null,
        "source": "probe",
        "need_id": need_id,
        "needs_action": wait,
        "acked": false,
    })
}

pub fn clip(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}…")
}
