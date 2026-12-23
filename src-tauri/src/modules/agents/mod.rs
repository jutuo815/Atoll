// Agent 状态（模块 id: agents · v2 多会话 + 原生 Hook + 岛内直批 + 全主流探针）
//
// 四层事实源（由准到兜底）：
//   Layer 0：agent_store 内存多会话（原生 HTTP Hook / CLI Hook / 岛内审批挂起）
//   Layer 1：agent_probes 零配置本地只读探针（OpenCode / Antigravity / Claude Code / Codex / Gemini）
//   Layer 2：进程与窗口事实（activate::probe_apps）
//   Layer 3：文件信号通道（%APPDATA%\atoll\signals\*.json + ATOLL_DEMO_NEED）
//
// 硬规则：只写读得到的事实，不用 CPU 占用猜运行态；多会话按 App 聚合，支持自定义 Agent 动态上岛。

mod session;
mod signal;

pub(crate) use session::{
    clip, desktop_is_up, is_busy, rank_state, session_json_from_probe, session_json_from_record,
    should_show,
};
pub(crate) use signal::{format_elapsed, needs_now, read_signals, SIGNAL_RETAIN_SECS};

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::headline::Arbiter;
use crate::engine::module::{Cost, Module};
use crate::modules::agent_adapters;
use crate::modules::agent_probes;

use crate::modules::agent_store::{self, SessionRecord};
use crate::modules::CfgHandle;

#[cfg(test)]
mod tests;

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

#[allow(dead_code)]
pub fn active_agents() -> Vec<String> {
    crate::modules::bus::read_active()
}

type ActiveChangeCb = std::sync::Arc<dyn Fn() + Send + Sync>;

fn on_active_change_slot() -> &'static Mutex<Option<ActiveChangeCb>> {
    static CB: std::sync::OnceLock<Mutex<Option<ActiveChangeCb>>> =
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
    let prev = crate::modules::bus::read_active();
    let mut prev_sorted: Vec<String> = prev.iter().map(|s| s.to_ascii_lowercase()).collect();
    let mut next_sorted: Vec<String> = apps.iter().map(|s| s.to_ascii_lowercase()).collect();
    prev_sorted.sort();
    next_sorted.sort();
    let changed = prev_sorted != next_sorted;
    crate::modules::bus::publish_active(apps);
    if changed {
        if let Some(cb) = on_active_change_slot().lock().ok().and_then(|g| g.clone()) {
            cb();
        }
    }
}

#[allow(dead_code)]
pub fn clear_active_agents() {
    crate::modules::bus::clear_active();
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

pub fn module(cfg: CfgHandle) -> Box<dyn Module> {
    Box::new(Agents {
        arb: Mutex::new(Arbiter::new()),
        base: Instant::now(),
        cfg,
    })
}
