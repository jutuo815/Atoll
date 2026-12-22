// Agent 状态（模块 id: agents · v2 多会话 + 原生 Hook + 岛内直批 + 全主流探针）
//
// 四层事实源（由准到兜底）：
//   Layer 0：agent_store 内存多会话（原生 HTTP Hook / CLI Hook / 岛内审批挂起）
//   Layer 1：agent_probes 零配置本地只读探针（OpenCode / Antigravity / Claude Code / Codex / Gemini）
//   Layer 2：进程与窗口事实（activate::probe_apps）
//   Layer 3：文件信号通道（%APPDATA%\atoll\signals\*.json + ATOLL_DEMO_NEED）
//
// 硬规则：只写读得到的事实，不用 CPU 占用猜运行态；多会话按 App 聚合，支持自定义 Agent 动态上岛。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::headline::Arbiter;
use crate::engine::module::{Cost, Module};
use crate::modules::agent_adapters;
use crate::modules::agent_probes::{self, ProbeSession};
#[cfg(test)]
use crate::modules::agent_probes::WriteWatch;
use crate::modules::agent_store::{self, SessionRecord};
use crate::modules::CfgHandle;

/// 状态 → 优先级（越小越优先）。§3.3：等你决定 > 出错 > 刚做完 > 正在跑
#[allow(dead_code)]
fn prio_of(state: &str) -> Option<u8> {
    match state {
        "wait" => Some(1),
        "err" => Some(2),
        "" => Some(3),
        "run" => Some(4),
        _ => None,
    }
}

/// 长条上那一行字：短、完整、不带推测
#[allow(dead_code)]
fn text_of(app: &str, state: &str, activity: &str) -> String {
    match state {
        "wait" => format!("{app} 等你点头"),
        "err" => format!("{app} 出错了"),
        "run" => format!("{app} 正在跑"),
        "" if activity.contains("做完了") => format!("{app} 做完了"),
        _ => format!("{app} · {activity}"),
    }
}

pub struct Agents {
    arb: Mutex<Arbiter>,
    base: Instant,
    cfg: CfgHandle,
}

fn acked_set() -> &'static Mutex<HashSet<String>> {
    static ACKED: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();
    ACKED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn needs_now() -> Vec<(String, String)> {
    match std::env::var("ATOLL_DEMO_NEED") {
        Ok(raw) => parse_needs(&raw),
        Err(_) => Vec::new(),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Signal {
    app: String,
    state: String,
    text: String,
    need_id: String,
    elapsed_ms: Option<u64>,
    age_secs: u64,
}

const SIGNAL_TTL_DEFAULT: u64 = 300;
const SIGNAL_RETAIN_SECS: u64 = 300;

fn format_elapsed(ms: u64) -> Option<String> {
    if ms < 1000 {
        return None;
    }
    let sec = ms / 1000;
    Some(if sec < 60 {
        format!("{sec} 秒")
    } else if sec < 3600 {
        format!("{} 分 {} 秒", sec / 60, sec % 60)
    } else {
        format!("{} 小时 {} 分", sec / 3600, (sec % 3600) / 60)
    })
}

fn parse_signal(app_hint: &str, v: &Value, age_secs: u64) -> Option<Signal> {
    let app = v
        .get("app")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| app_hint.trim().to_string());
    if app.is_empty() {
        return None;
    }
    let ttl = v
        .get("ttl")
        .and_then(|x| x.as_u64())
        .unwrap_or(SIGNAL_TTL_DEFAULT)
        .clamp(5, 86_400);
    if age_secs > ttl {
        return None;
    }
    let raw_state = v
        .get("state")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let mut elapsed_ms: Option<u64> = v
        .get("duration_ms")
        .and_then(|x| x.as_u64())
        .or_else(|| v.get("elapsed_ms").and_then(|x| x.as_u64()));
    if elapsed_ms.is_none() {
        if let Some(st) = v.get("started_at").and_then(|x| x.as_u64()) {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if now_ms > st {
                elapsed_ms = Some(now_ms - st);
            }
        }
    }
    let elapsed_text = elapsed_ms.and_then(format_elapsed);
    let finished = matches!(
        raw_state.as_str(),
        "done" | "complete" | "completed" | "finish" | "finished" | "idle"
    );
    let mut text = v
        .get("text")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if matches!(
        raw_state.as_str(),
        "done" | "complete" | "completed" | "finish" | "finished"
    ) && !text.starts_with("做完了")
    {
        if text.is_empty() {
            text = "做完了".to_string();
        } else {
            text = format!("做完了 · {text}");
        }
    }
    if finished {
        if let Some(et) = &elapsed_text {
            if !text.contains("用时") {
                text = if text.is_empty() {
                    format!("用时 {et}")
                } else {
                    format!("{text} · 用时 {et}")
                };
            }
        }
    }
    let state = match raw_state.as_str() {
        "wait" | "waiting" | "need" | "approval" | "approve" | "wait_approval" | "ask" => "wait",
        "run" | "running" | "busy" | "thinking" | "think" | "planning" | "plan" => "run",
        "err" | "error" | "failed" | "fail" => "err",
        "idle" | "done" | "complete" | "completed" | "finish" | "finished" => "idle",
        "" if !text.is_empty() => "wait",
        _ => return None,
    }
    .to_string();
    if state == "run"
        && text.is_empty()
        && matches!(raw_state.as_str(), "thinking" | "think" | "planning" | "plan")
    {
        text = "思考中…".to_string();
    }
    let need_id = v
        .get("need_id")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("sig:{}:{}", app, text));
    Some(Signal {
        app,
        state,
        text,
        need_id,
        elapsed_ms,
        age_secs,
    })
}

fn read_signals() -> Vec<Signal> {
    let dir = crate::engine::paths::signals_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let now = std::time::SystemTime::now();
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let age_secs = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| now.duration_since(m).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let stem = p
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_string();
        if let Some(sig) = parse_signal(&stem, &v, age_secs) {
            out.push(sig);
        }
    }
    out
}

fn parse_needs(raw: &str) -> Vec<(String, String)> {
    raw.split('|')
        .filter_map(|one| {
            let (app, text) = one.split_once(':')?;
            let (app, text) = (app.trim(), text.trim());
            if app.is_empty() || text.is_empty() {
                return None;
            }
            Some((app.to_string(), text.to_string()))
        })
        .collect()
}

fn active_store() -> &'static std::sync::RwLock<Vec<String>> {
    static ACTIVE: std::sync::OnceLock<std::sync::RwLock<Vec<String>>> = std::sync::OnceLock::new();
    ACTIVE.get_or_init(|| std::sync::RwLock::new(Vec::new()))
}

pub fn active_agents() -> Vec<String> {
    active_store()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn on_active_change_slot() -> &'static Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>> {
    static CB: std::sync::OnceLock<Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>>> =
        std::sync::OnceLock::new();
    CB.get_or_init(|| Mutex::new(None))
}

/// 注册在岛 Agent 集合变化时的回调（用于秒级触发 quota 模块刷新）
pub fn set_on_active_change(cb: std::sync::Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut g) = on_active_change_slot().lock() {
        *g = Some(cb);
    }
}

fn set_active_agents(apps: &[String]) {
    let changed = if let Ok(mut g) = active_store().write() {
        let mut prev: Vec<String> = g.iter().map(|s| s.to_ascii_lowercase()).collect();
        let mut next: Vec<String> = apps.iter().map(|s| s.to_ascii_lowercase()).collect();
        prev.sort();
        next.sort();
        let diff = prev != next;
        *g = apps.to_vec();
        diff
    } else {
        false
    };
    if changed {
        if let Some(cb) = on_active_change_slot().lock().ok().and_then(|g| g.clone()) {
            cb();
        }
    }
}

#[allow(dead_code)]
pub fn clear_active_agents() {
    if let Ok(mut g) = active_store().write() {
        g.clear();
    }
}

fn should_show(is_up: bool, sig: Option<&Signal>) -> bool {
    if is_up {
        return true;
    }
    matches!(
        sig,
        Some(s) if matches!(s.state.as_str(), "wait" | "err") && s.age_secs <= SIGNAL_RETAIN_SECS
    )
}

fn desktop_is_up(main_up: bool, window: Option<&str>) -> bool {
    main_up || window.is_some()
}

fn is_busy(is_up: bool, sig_run: bool, adapter_run: bool) -> bool {
    is_up && (sig_run || adapter_run)
}

fn rank_state(st: &str) -> u8 {
    match st {
        "wait_approval" => 0,
        "wait" | "wait_input" => 1,
        "err" => 2,
        "run" | "thinking" | "compacting" => 3,
        "done" => 4,
        _ => 5,
    }
}

fn format_session_text(rec: &SessionRecord) -> String {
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

fn session_json_from_record(rec: &SessionRecord, acked: &HashSet<String>, is_up: bool) -> Value {
    let coarse = rec.coarse_state();
    let is_wait = coarse == "wait";
    let is_acked = is_wait && !rec.need_id.is_empty() && acked.contains(&rec.need_id);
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
        "need_id": rec.need_id,
        "needs_action": needs_action,
        "acked": is_acked,
    })
}

fn session_json_from_probe(p: &ProbeSession, is_up: bool) -> Value {
    let running = is_up && p.state == Some("run");
    let err = p.state == Some("err");
    json!({
        "session_id": p.session_id,
        "project": p.project,
        "branch": p.branch,
        "state": if err { "err" } else if running { "run" } else { "idle" },
        "coarse": if err { "err" } else if running { "run" } else { "" },
        "activity": p.activity,
        "when": p.when,
        "tool_name": p.tool_name,
        "tool_preview": Value::Null,
        "danger": false,
        "approval_id": Value::Null,
        "started_at": if running { p.started_at } else { None },
        "duration_ms": Value::Null,
        "subagent_count": 0,
        "pid": Value::Null,
        "source": "probe",
        "need_id": "",
        "needs_action": false,
        "acked": false,
    })
}

impl Module for Agents {
    fn id(&self) -> &'static str {
        "agents"
    }
    fn title(&self) -> &'static str {
        "Agent 状态"
    }
    fn interval(&self) -> Duration {
        Duration::from_millis(2500)
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }
    fn budget(&self) -> Duration {
        Duration::from_millis(2500)
    }

    fn fetch(&self) -> Result<Value, String> {
        let icons = crate::engine::icon::cached_map();
        let (added, hidden, order, sound_notify, sound_min_secs, inline_approval) = {
            let c = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            (
                c.agents.added.clone(),
                c.agents.hidden.clone(),
                c.agents.order.clone(),
                c.agents.sound_notify,
                c.agents.sound_min_secs,
                c.agents.inline_approval,
            )
        };

        // 开箱零 Agent：只扫描用户显式添加进 agents.added 的内置 Agent（且未被隐藏）
        let mut srcs = crate::engine::icon::known();
        srcs.retain(|s| {
            added.iter().any(|a| a.eq_ignore_ascii_case(s.app))
                && !hidden.iter().any(|h| h.eq_ignore_ascii_case(s.app))
        });
        srcs.sort_by_key(|s| {
            order
                .iter()
                .position(|o| o == s.app)
                .unwrap_or(usize::MAX / 2)
        });

        let now_ms = crate::engine::clock::unix_ms();
        let mem_sessions = agent_store::snapshot_sessions(now_ms);
        let needs = needs_now();
        let file_signals = read_signals();
        let acked = acked_set()
            .lock()
            .map_err(|_| "确认锁坏了".to_string())?
            .clone();

        // Layer 0 内存会话按 app 分组
        let mut mem_by_app: HashMap<String, Vec<SessionRecord>> = HashMap::new();
        for rec in mem_sessions {
            mem_by_app.entry(rec.app.clone()).or_default().push(rec);
        }

        // Layer 1 本地被动探针 + 声明式适配器（%APPDATA%\atoll\adapters\*.json）
        let probe_map = agent_probes::collect_all();
        let all_adapters = agent_adapters::load_all();

        // Layer 2 进程与窗口快照（含内置 + 用户自定义适配器进程）
        let mut keys: Vec<String> = Vec::new();
        for s in &srcs {
            for k in s.process_keys() {
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
        }
        for av in &all_adapters {
            if av.spec.enabled {
                for k in av.spec.process_keys() {
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
            }
        }
        let probes = crate::engine::activate::probe_apps(&keys);

        let mut running = 0usize;
        let mut waiting = 0usize;
        let mut active_session_total = 0usize;
        let mut rows: Vec<Value> = Vec::new();
        let mut shown_apps: Vec<String> = Vec::new();
        let mut known_names: HashSet<String> = HashSet::new();

        for s in srcs.iter() {
            known_names.insert(s.app.to_string());
            let probe = {
                let mut merged = crate::engine::activate::Probe::default();
                for key in s.process_keys() {
                    if let Some(p) = probes.get(&key) {
                        merged.running |= p.running;
                        if merged.window.is_none()
                            || p.window.as_ref().map(|w| w.chars().count()).unwrap_or(0)
                                > merged.window.as_ref().map(|w| w.chars().count()).unwrap_or(0)
                        {
                            merged.window = p.window.clone();
                        }
                    }
                }
                merged
            };
            let is_up = if s.desktop {
                let main_up = s
                    .main_keys()
                    .iter()
                    .any(|k| probes.get(k).map(|p| p.running).unwrap_or(false));
                desktop_is_up(main_up, probe.window.as_deref())
            } else {
                probe.running
            };

            let mem_list = mem_by_app.remove(s.app).unwrap_or_default();
            let file_sig = file_signals.iter().find(|sg| sg.app == s.app);
            let probe_list = probe_map.get(s.app).cloned().unwrap_or_default();

            // 内存多会话里只要有 wait/err（未超 300s）或进程在跑即可上岛
            let mem_attention = mem_list.iter().any(|m| {
                matches!(m.coarse_state(), "wait" | "err") && m.age_secs(now_ms) <= SIGNAL_RETAIN_SECS
            });
            let mem_live_hook = mem_list.iter().any(|m| {
                m.source == "hook"
                    && matches!(m.coarse_state(), "run" | "wait" | "err")
                    && m.age_secs(now_ms) <= 90
            });
            let effective_up = is_up || mem_live_hook;

            if !effective_up && !mem_attention && !should_show(false, file_sig) {
                continue;
            }
            if effective_up {
                running += 1;
            }
            shown_apps.push(s.app.to_string());

            // 组装子会话列表：优先内存 Hook/Signal 会话，其次本地探针会话
            let mut session_items: Vec<Value> = Vec::new();
            let mut seen_sids: HashSet<String> = HashSet::new();
            for rec in &mem_list {
                seen_sids.insert(rec.session_id.clone());
                session_items.push(session_json_from_record(rec, &acked, effective_up));
            }
            for ps in &probe_list {
                if !seen_sids.contains(&ps.session_id) && (mem_list.is_empty() || ps.state.is_some())
                {
                    session_items.push(session_json_from_probe(ps, effective_up));
                }
            }
            // 按紧急度排序（wait_approval > wait > err > run > done > idle）
            session_items.sort_by_key(|v| {
                rank_state(v["state"].as_str().unwrap_or("idle"))
            });

            // 汇总主行状态（兼容旧前端契约 + 扩展新字段）
            let top_sess = session_items.first().cloned();
            let mut activity = if !effective_up {
                "没在运行".to_string()
            } else {
                match probe.window.clone() {
                    Some(title) if !title.trim().is_empty() => clip(&title, 34),
                    _ => "在跑（没有窗口）".to_string(),
                }
            };
            let window = if effective_up {
                probe
                    .window
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };

            let need = needs.iter().find(|(app, _)| app == s.app);
            let mut need_id = String::new();
            let mut need_text = String::new();
            let mut needs_action;
            let mut is_acked;
            let mut row_state = String::new();
            let mut when = String::new();
            let mut started_at: Option<i64> = None;
            let elapsed_ms: Option<u64>;
            let mut approval_id: Option<String> = None;
            let mut tool_name: Option<String> = None;
            let mut tool_preview: Option<String> = None;
            let mut danger = false;
            let mut project: Option<String> = None;
            let mut branch: Option<String> = None;
            let subagent_count: u64 = session_items
                .iter()
                .filter_map(|v| v["subagent_count"].as_u64())
                .sum();

            if let Some(ref ts) = top_sess {
                let st = ts["coarse"].as_str().unwrap_or("");
                let act = ts["activity"].as_str().unwrap_or("");
                if !act.is_empty() {
                    activity = clip(act, 42);
                }
                when = ts["when"].as_str().unwrap_or("").to_string();
                started_at = ts["started_at"].as_i64();
                elapsed_ms = ts["duration_ms"].as_u64();
                approval_id = ts["approval_id"].as_str().map(|x| x.to_string());
                tool_name = ts["tool_name"].as_str().map(|x| x.to_string());
                tool_preview = ts["tool_preview"].as_str().map(|x| x.to_string());
                danger = ts["danger"].as_bool().unwrap_or(false);
                project = ts["project"].as_str().map(|x| x.to_string());
                branch = ts["branch"].as_str().map(|x| x.to_string());
                needs_action = ts["needs_action"].as_bool().unwrap_or(false);
                is_acked = ts["acked"].as_bool().unwrap_or(false);
                if needs_action {
                    need_id = ts["need_id"].as_str().unwrap_or("").to_string();
                    need_text = act.to_string();
                    row_state = "wait".into();
                } else if st == "err" {
                    row_state = "err".into();
                } else if st == "run" {
                    row_state = "run".into();
                }
            } else {
                // 回退到旧文件信号 + 环境变量演示信号
                let (nid, ntxt) = match (file_sig, need) {
                    (Some(sg), _) if sg.state == "wait" => (sg.need_id.clone(), sg.text.clone()),
                    (None, Some((_, text))) => (format!("{}:{}", s.app, text), text.clone()),
                    _ => (String::new(), String::new()),
                };
                need_id = nid;
                need_text = ntxt;
                is_acked = !need_id.is_empty() && acked.contains(&need_id);
                needs_action = !need_id.is_empty() && !is_acked;

                let sig_run = file_sig.map(|x| x.state == "run").unwrap_or(false);
                let sig_err = file_sig.map(|x| x.state == "err").unwrap_or(false);
                let busy = is_busy(effective_up, sig_run, false);
                elapsed_ms = file_sig.and_then(|x| x.elapsed_ms);

                if needs_action {
                    activity = need_text.clone();
                    row_state = "wait".into();
                } else if is_acked {
                    activity = format!("{need_text} · 已处理");
                } else if sig_err {
                    row_state = "err".into();
                    activity = file_sig
                        .map(|x| if x.text.is_empty() { "出错了".into() } else { x.text.clone() })
                        .unwrap_or_else(|| "出错了".into());
                } else if busy {
                    row_state = "run".into();
                    if let Some(sg) = file_sig {
                        if !sg.text.is_empty() {
                            activity = sg.text.clone();
                        }
                    }
                } else if let Some(sg) = file_sig {
                    if sg.state == "idle" && !sg.text.is_empty() {
                        activity = sg.text.clone();
                    }
                }
            }

            // 声明式适配器兜底（豆包 / Muse 等闭源 GUI：UIA 按钮 + Watch 写入）
            if effective_up && row_state.is_empty() && !needs_action {
                if let Some(av) = all_adapters
                    .iter()
                    .find(|a| a.spec.enabled && a.spec.app.eq_ignore_ascii_case(s.app))
                {
                    if let Some(hit) = agent_adapters::probe_adapter(&av.spec, now_ms) {
                        if hit.state == "wait" {
                            let nid = format!("uia:{}:{}", s.app, hit.activity);
                            if !acked.contains(&nid) {
                                row_state = "wait".into();
                                need_id = nid;
                                need_text = hit.activity.clone();
                                activity = hit.activity;
                                needs_action = true;
                                is_acked = false;
                            }
                        } else if hit.state == "run" {
                            row_state = "run".into();
                            activity = hit.activity;
                        }
                    }
                }
            }

            if needs_action {
                waiting += 1;
            }
            let session_count = session_items.len().max(1);
            active_session_total += session_count;

            rows.push(json!({
                "app": s.app,
                "letter": s.letter,
                "state": row_state,
                "activity": activity,
                "when": when,
                "running": effective_up,
                "online": effective_up || mem_attention || file_sig.map(|x| matches!(x.state.as_str(), "wait" | "err")).unwrap_or(false),
                "window": window,
                "need_id": need_id,
                "need_text": need_text,
                "needs_action": needs_action,
                "acked": is_acked,
                "elapsed_ms": elapsed_ms,
                "started_at": started_at,
                "project": project,
                "branch": branch,
                "subagent_count": subagent_count,
                "approval_id": approval_id,
                "tool_name": tool_name,
                "tool_preview": tool_preview,
                "danger": danger,
                "session_count": session_items.len(),
                "sessions": session_items,
                "icon": icons.get(s.app).cloned().map(Value::String).unwrap_or(Value::Null),
            }));
        }

        // 用户通过 %APPDATA%\atoll\adapters\*.json 新增的自定义 Agent
        for av in &all_adapters {
            let spec = &av.spec;
            if !spec.enabled
                || known_names.iter().any(|n| n.eq_ignore_ascii_case(&spec.app))
                || hidden.iter().any(|h| h.eq_ignore_ascii_case(&spec.app))
            {
                continue;
            }
            let pkeys = spec.process_keys();
            let mut merged = crate::engine::activate::Probe::default();
            for k in &pkeys {
                if let Some(p) = probes.get(k) {
                    merged.running |= p.running;
                    if merged.window.is_none()
                        || p.window.as_ref().map(|w| w.chars().count()).unwrap_or(0)
                            > merged.window.as_ref().map(|w| w.chars().count()).unwrap_or(0)
                    {
                        merged.window = p.window.clone();
                    }
                }
            }
            let is_up = if spec.desktop {
                desktop_is_up(merged.running, merged.window.as_deref())
            } else {
                merged.running
            };
            if !is_up {
                continue;
            }
            known_names.insert(spec.app.clone());
            running += 1;
            active_session_total += 1;
            shown_apps.push(spec.app.clone());

            let mut row_state = String::new();
            let mut activity = merged
                .window
                .clone()
                .filter(|t| !t.trim().is_empty())
                .map(|t| clip(&t, 34))
                .unwrap_or_else(|| "在线 · 待命".into());
            let mut need_id = String::new();
            let mut need_text = String::new();
            let mut needs_action = false;
            if let Some(hit) = agent_adapters::probe_adapter(spec, now_ms) {
                if hit.state == "wait" {
                    let nid = format!("uia:{}:{}", spec.app, hit.activity);
                    if !acked.contains(&nid) {
                        row_state = "wait".into();
                        need_id = nid;
                        need_text = hit.activity.clone();
                        activity = hit.activity;
                        needs_action = true;
                        waiting += 1;
                    }
                } else if hit.state == "run" {
                    row_state = "run".into();
                    activity = hit.activity;
                }
            }

            rows.push(json!({
                "app": spec.app,
                "letter": spec.display_letter(),
                "state": row_state,
                "activity": activity,
                "when": "",
                "running": true,
                "online": true,
                "window": merged.window.map(Value::String).unwrap_or(Value::Null),
                "need_id": need_id,
                "need_text": need_text,
                "needs_action": needs_action,
                "acked": false,
                "elapsed_ms": Value::Null,
                "started_at": Value::Null,
                "project": Value::Null,
                "branch": Value::Null,
                "subagent_count": 0,
                "approval_id": Value::Null,
                "tool_name": Value::Null,
                "tool_preview": Value::Null,
                "danger": false,
                "session_count": 1,
                "sessions": [],
                "icon": icons.get(&spec.app).cloned().map(Value::String).unwrap_or(Value::Null),
            }));
        }

        // 动态支持未在 icon::known() 注册的自定义 Agent（通过 /signal 或 Hook 上报）
        for (app_name, mem_list) in mem_by_app {
            if known_names.contains(&app_name) || hidden.iter().any(|h| h == &app_name) {
                continue;
            }
            let mut session_items: Vec<Value> = mem_list
                .iter()
                .map(|rec| session_json_from_record(rec, &acked, true))
                .collect();
            session_items.sort_by_key(|v| rank_state(v["state"].as_str().unwrap_or("idle")));
            let Some(ts) = session_items.first().cloned() else {
                continue;
            };
            let coarse = ts["coarse"].as_str().unwrap_or("");
            let needs_action = ts["needs_action"].as_bool().unwrap_or(false);
            if needs_action {
                waiting += 1;
            }
            running += 1;
            active_session_total += session_items.len();
            shown_apps.push(app_name.clone());
            let letter: String = app_name.chars().take(1).collect::<String>().to_uppercase();
            rows.push(json!({
                "app": app_name,
                "letter": if letter.is_empty() { "?" } else { &letter },
                "state": if needs_action { "wait" } else { coarse },
                "activity": ts["activity"],
                "when": ts["when"],
                "running": true,
                "online": true,
                "window": Value::Null,
                "need_id": ts["need_id"],
                "need_text": ts["activity"],
                "needs_action": needs_action,
                "acked": ts["acked"],
                "elapsed_ms": ts["duration_ms"],
                "started_at": ts["started_at"],
                "project": ts["project"],
                "branch": ts["branch"],
                "subagent_count": ts["subagent_count"],
                "approval_id": ts["approval_id"],
                "tool_name": ts["tool_name"],
                "tool_preview": ts["tool_preview"],
                "danger": ts["danger"],
                "session_count": session_items.len(),
                "sessions": session_items,
                "icon": Value::Null,
            }));
        }

        let total = rows.len();

        let broken = crate::engine::health::broken_ids();
        let health = json!({
            "broken": broken.iter().map(|(id, t)| json!({ "id": id, "title": t })).collect::<Vec<_>>(),
        });

        let cands: Vec<crate::engine::headline::Candidate> = rows
            .iter()
            .filter(|r| r["needs_action"].as_bool().unwrap_or(false))
            .map(|r| crate::engine::headline::Candidate {
                key: format!("agents:{}:wait", r["app"].as_str().unwrap_or("?")),
                prio: 1,
                app: r["app"].as_str().unwrap_or("?").to_string(),
                letter: r["letter"].as_str().unwrap_or("?").to_string(),
                text: format!(
                    "{} {}",
                    r["app"].as_str().unwrap_or("?"),
                    r["need_text"].as_str().unwrap_or("")
                ),
                ttl: Duration::from_secs(300),
            })
            .collect();

        let arb_now_ms = self.base.elapsed().as_millis() as u64;
        let (picked, others) = {
            let mut arb = self.arb.lock().map_err(|_| "仲裁锁坏了".to_string())?;
            arb.pick(cands, arb_now_ms)
        };

        let headline = match picked {
            Some(s) => json!({
                "app": s.app,
                "letter": s.letter,
                "state": "wait",
                "text": s.text,
                "prio": s.prio,
                "others": others,
                "icon": icons.get(&s.app).cloned().map(Value::String).unwrap_or(Value::Null),
            }),
            None => Value::Null,
        };

        let history: Vec<Value> = agent_store::snapshot_history()
            .into_iter()
            .map(|h| {
                json!({
                    "app": h.app,
                    "project": h.project,
                    "state": h.state,
                    "text": h.text,
                    "duration_ms": h.duration_ms,
                    "duration_text": h.duration_ms.and_then(format_elapsed),
                    "when": agent_probes::human_ago(h.finished_at),
                    "finished_at": h.finished_at,
                })
            })
            .collect();

        set_active_agents(&shown_apps);
        Ok(json!({
            "rows": rows,
            "history": history,
            "headline": headline,
            "summary": {
                "running": running,
                "total": total,
                "waiting": waiting,
                "active_sessions": active_session_total,
            },
            "prefs": {
                "inline_approval": inline_approval,
                "sound_notify": sound_notify,
                "sound_min_secs": sound_min_secs,
                "fullscreen": crate::is_fullscreen_now(),
            },
            "health": health,
            "source": "Hook + 本地探针 + 进程扫描",
        }))
    }
}

pub fn ack(app: &str, need_id: &str) -> bool {
    if need_id.is_empty() {
        return false;
    }
    let mut set = match acked_set().lock() {
        Ok(s) => s,
        Err(e) => e.into_inner(),
    };
    set.insert(need_id.to_string());
    crate::log_line(&format!("[agents] 已处理 {app} · {need_id}"));
    true
}

fn clip(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}…")
}

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Agents {
        arb: Mutex::new(Arbiter::new()),
        base: Instant::now(),
        cfg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_keeps_running_or_attention_signal_only() {
        assert!(should_show(true, None), "进程在跑要上岛");
        assert!(!should_show(false, None), "没进程没信号不上岛");
        let mut sig = Signal {
            app: "Muse".into(),
            state: "wait".into(),
            text: "等你确认".into(),
            need_id: "sig:1".into(),
            elapsed_ms: None,
            age_secs: 1,
        };
        assert!(should_show(false, Some(&sig)), "wait 信号上岛");
        sig.state = "run".into();
        assert!(!should_show(false, Some(&sig)), "run 信号不能把离线进程留在岛上");
        sig.state = "err".into();
        assert!(should_show(false, Some(&sig)), "err 信号上岛");
        sig.state = "idle".into();
        assert!(!should_show(false, Some(&sig)), "idle 不算活跃信号");
        sig.state = "done".into();
        assert!(!should_show(false, Some(&sig)), "done 绝不强留已退出的程序");
        assert!(should_show(true, Some(&sig)), "进程在跑仍要上岛");
        sig.state = "wait".into();
        sig.age_secs = SIGNAL_RETAIN_SECS;
        assert!(should_show(false, Some(&sig)));
        sig.age_secs = SIGNAL_RETAIN_SECS + 1;
        assert!(!should_show(false, Some(&sig)), "超过短 TTL 的旧 wait 不许强留");
    }

    #[test]
    fn antigravity_write_watch_runs_only_while_writes_are_fresh() {
        let m = |x: i64| x as u64;
        let mut old = WriteWatch::default();
        let t = 1_800_000_000_000i64;
        assert!(!old.observe((1000, m(t - 180_000)), t - 180_000, t));
        let mut w = WriteWatch::default();
        assert!(w.observe((1000, m(t)), t, t));
        assert!(w.observe((1000, m(t)), t, t + 7_999));
        assert!(!w.observe((1000, m(t)), t, t + 8_001));
        assert!(w.observe((1400, m(t + 9_000)), t + 9_000, t + 9_000));
    }

    #[test]
    fn high_cpu_without_signal_or_write_is_idle() {
        assert!(!is_busy(true, false, false));
        assert!(is_busy(true, false, true));
        assert!(is_busy(true, true, false));
        assert!(!is_busy(false, true, true));
    }

    #[test]
    fn desktop_up_requires_main_process_or_visible_window() {
        assert!(desktop_is_up(true, None));
        assert!(desktop_is_up(false, Some("opencode")));
        assert!(!desktop_is_up(false, None));
    }

    #[test]
    fn priority_table_matches_doc() {
        assert_eq!(prio_of("wait"), Some(1));
        assert_eq!(prio_of("err"), Some(2));
        assert_eq!(prio_of(""), Some(3));
        assert_eq!(prio_of("run"), Some(4));
        assert_eq!(prio_of("thinking"), None);
    }

    #[test]
    fn headline_text_is_short_and_factual() {
        assert_eq!(
            text_of("Antigravity", "wait", "等你点头"),
            "Antigravity 等你点头"
        );
        assert_eq!(
            text_of("OpenCode", "run", "正在跑 · 改登录页"),
            "OpenCode 正在跑"
        );
        assert_eq!(text_of("Muse", "", "做完了 · 星芽宣传片"), "Muse 做完了");
        assert_eq!(text_of("Gemini", "", "空闲"), "Gemini · 空闲");
    }

    #[test]
    fn window_title_is_clipped_not_dropped() {
        assert_eq!(clip("短标题", 10), "短标题");
        let long = "一个特别特别长的窗口标题，长到一行放不下还得截断才行";
        let out = clip(long, 12);
        assert_eq!(out.chars().count(), 12);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn needs_parse_keeps_only_complete_pairs() {
        let got = parse_needs("OpenCode:等你选模型| Muse : 等你确认发布 |半截|:空应用|Muse:");
        assert_eq!(
            got,
            vec![
                ("OpenCode".to_string(), "等你选模型".to_string()),
                ("Muse".to_string(), "等你确认发布".to_string()),
            ]
        );
        assert!(parse_needs("").is_empty());
    }

    #[test]
    fn ack_marks_the_exact_need_not_the_whole_app() {
        assert!(ack("OpenCode", "OpenCode:等你选模型"));
        let set = acked_set().lock().unwrap();
        assert!(set.contains("OpenCode:等你选模型"));
        assert!(!set.contains("OpenCode:等你选别的"));
        assert!(!ack("OpenCode", ""));
    }

    #[test]
    fn signals_parse_wait_run_err_and_expire() {
        let wait = json!({ "app": "OpenCode", "state": "wait", "text": "等你选模型", "ttl": 60 });
        let s = parse_signal("x", &wait, 10).expect("有效信号");
        assert_eq!(s.state, "wait");
        assert_eq!(s.text, "等你选模型");
        assert_eq!(s.need_id, "sig:OpenCode:等你选模型");
        assert!(parse_signal("x", &wait, 61).is_none());
        let th = parse_signal("x", &json!({ "app": "Claude Code", "state": "thinking" }), 0).unwrap();
        assert_eq!(th.state, "run");
        assert!(th.text.contains("思考中"));
        let wa = parse_signal("x", &json!({ "app": "Cursor", "state": "wait_approval", "text": "改 3 个文件" }), 0).unwrap();
        assert_eq!(wa.state, "wait");
        let dn = parse_signal("x", &json!({ "app": "Codex", "state": "done", "duration_ms": 83_000 }), 0).unwrap();
        assert_eq!(dn.state, "idle");
        assert_eq!(dn.elapsed_ms, Some(83_000));
        assert!(dn.text.contains("用时 1 分 23 秒"));
    }
}
