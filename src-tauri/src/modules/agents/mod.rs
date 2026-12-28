// Agent 状态（模块 id: agents · v3 统一注册表 + 五层信号融合 + 统一状态机）
//
// 事实源（由准到兜底），全部归一化后写进 `agent_store` 的统一状态机
// （置信度仲裁 + 滞回防抖 + 实时计时 + 完成历史）：
//   Layer 0：原生 Hook / Bridge HTTP / CLI（`agent_store` 内存多会话）
//   Layer 1：零配置本地只读探针（OpenCode / Antigravity / Claude Code / Codex / Gemini）
//   Layer 2：声明式适配器（uia_v2 + io_stream + watch + title，注册表 `%APPDATA%\atoll\agents\*.json`）
//   Layer 3：进程与窗口事实（`activate::probe_apps`）
//   Layer 4：文件信号通道（`%APPDATA%\atoll\signals\*.json` + ATOLL_DEMO_NEED）
//
// 硬规则：只写读得到的事实，不用 CPU 占用猜运行态；重探针（UIA / I/O / 图标抽取）
// 全部在后台 worker 里跑并写内存缓存，`fetch()` 只做纯内存聚合（目标 < 50ms）。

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
use crate::engine::icon::{self, IconRequest};
use crate::engine::module::{Cost, Module};
use crate::modules::agent_adapters::{self, AgentAdapterSpec};
use crate::modules::agent_probes::{self, ProbeSession};
use crate::modules::agent_registry;
use crate::modules::agent_store::{self, SessionRecord, SignalEvent};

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

/// 活跃态口径必须与 `agent_store` 的状态机一致（进入/退出计时与历史归档都按它判断）。
fn is_active_state(state: &str) -> bool {
    matches!(
        state,
        "run" | "thinking" | "compacting" | "wait_approval" | "wait_input"
    )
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
    static CB: std::sync::OnceLock<Mutex<Option<ActiveChangeCb>>> = std::sync::OnceLock::new();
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

/// 一条「已接入 Agent」的统一运行时条目：注册表规格 **或** 旧版内置 Coding Agent。
struct AgentEntry {
    app: String,
    letter: String,
    /// 全部进程匹配键（含别名）
    keys: Vec<String>,
    /// 主进程键（桌面型「算不算在跑」只看它）
    main_keys: Vec<String>,
    desktop: bool,
    /// 注册表规格（GUI / 自定义 Agent 才有；内置 Coding Agent 为 None）
    spec: Option<AgentAdapterSpec>,
    brand_color: Option<String>,
    icon_req: IconRequest,
    order: usize,
}

/// 组装本轮要上岛的 Agent 列表。
///
/// 单一事实来源是注册表（`%APPDATA%\atoll\agents\*.json`）；旧版内置 Coding Agent
/// （Claude Code / Codex / Cursor …）仍靠 `config.agents.added` + Hook 接入，
/// 这里按 app 名去重后并入，保证「能加就能删」且不会出现两张皮打架。
fn build_entries(added: &[String], hidden: &[String], order: &[String]) -> Vec<AgentEntry> {
    let mut out: Vec<AgentEntry> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let is_hidden = |app: &str| hidden.iter().any(|h| h.eq_ignore_ascii_case(app));
    let order_of = |app: &str| {
        order
            .iter()
            .position(|o| o.eq_ignore_ascii_case(app))
            .unwrap_or(usize::MAX / 2)
    };

    for e in agent_registry::list() {
        let spec = e.spec;
        if !spec.enabled || spec.app.trim().is_empty() || is_hidden(&spec.app) {
            continue;
        }
        let keys = spec.process_keys();
        if keys.is_empty() {
            continue;
        }
        let main_keys = if spec.desktop {
            let m = spec
                .process
                .trim()
                .trim_end_matches(".exe")
                .to_ascii_lowercase();
            if m.is_empty() {
                keys.clone()
            } else {
                vec![m]
            }
        } else {
            keys.clone()
        };
        let icon_req = IconRequest {
            app: spec.app.clone(),
            // 桌面型只认主进程抽图（避开 Electron 渲染子进程 / helper）；CLI 型才看别名
            process_keys: if spec.desktop {
                main_keys.clone()
            } else {
                keys.clone()
            },
            desktop: spec.desktop,
            exe: spec.icon.as_ref().and_then(|i| i.exe.clone()),
            package_family: spec.package_family.clone(),
            icon_path: spec.icon.as_ref().and_then(|i| i.path.clone()),
            icon_data_url: spec.icon.as_ref().and_then(|i| i.data_url.clone()),
            pid: None,
        };
        let app = spec.app.clone();
        let letter = spec.display_letter();
        let brand_color = spec.brand_color.clone();
        seen.insert(app.to_ascii_lowercase());
        out.push(AgentEntry {
            order: order_of(&app),
            app,
            letter,
            keys,
            main_keys,
            desktop: spec.desktop,
            spec: Some(spec),
            brand_color,
            icon_req,
        });
    }

    for s in icon::known() {
        if !added.iter().any(|a| a.eq_ignore_ascii_case(s.app)) || is_hidden(s.app) {
            continue;
        }
        if seen.contains(&s.app.to_ascii_lowercase()) {
            continue;
        }
        seen.insert(s.app.to_ascii_lowercase());
        out.push(AgentEntry {
            app: s.app.to_string(),
            letter: s.letter.to_string(),
            keys: s.process_keys(),
            main_keys: s.main_keys(),
            desktop: s.desktop,
            spec: None,
            brand_color: None,
            icon_req: icon::request_from_source(&s),
            order: order_of(s.app),
        });
    }

    out.sort_by_key(|e| e.order);
    out
}

/// 探针诊断快照缓存：诊断会顺带跑一次进程/窗口扫描，不能每 2.5s 都为每行重算。
fn diagnostics_cached(app: &str, spec: &AgentAdapterSpec) -> Value {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<String, (Instant, Value)>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(g) = cache.lock() {
        if let Some((at, v)) = g.get(app) {
            if at.elapsed() < Duration::from_millis(5_000) {
                return v.clone();
            }
        }
    }
    let v = serde_json::to_value(agent_adapters::diagnostics(spec)).unwrap_or(Value::Null);
    if let Ok(mut g) = cache.lock() {
        g.insert(app.to_string(), (Instant::now(), v.clone()));
    }
    v
}

/// 本地 DB / JSONL 探针会话 → 富字段 `SessionRecord`（保留 project / branch / tool）。
///
/// DB 探针是 80 分的高置信事实源，不需要滞回防抖，直接走 `upsert_session`：
/// 计时（`started_at` 继承）与「活跃态退出 ≥3s 归档 done」都由状态机统一处理。
fn probe_record(ps: &ProbeSession, state: &str, now_ms: i64) -> SessionRecord {
    SessionRecord {
        app: ps.app.to_string(),
        session_id: ps.session_id.clone(),
        state: state.to_string(),
        text: ps.activity.clone(),
        tool_name: ps.tool_name.clone(),
        tool_preview: None,
        cwd: None,
        project: ps.project.clone(),
        branch: ps.branch.clone(),
        subagent_count: 0,
        started_at: ps.started_at,
        duration_ms: ps.duration_ms,
        pid: None,
        icon_hint: None,
        need_id: ps.need_id.clone().unwrap_or_default(),
        approval_id: None,
        danger: false,
        source: "db".to_string(),
        updated_at: now_ms,
        ttl_secs: agent_store::DEFAULT_TTL_SECS,
    }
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
        let (added, hidden, order, sound_notify, sound_min_secs, inline_approval, notify_events, quiet_hours, quiet_start, quiet_end, paused) = {
            let c = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            (
                c.agents.added.clone(),
                c.agents.hidden.clone(),
                c.agents.order.clone(),
                c.agents.sound_notify,
                c.agents.sound_min_secs,
                c.agents.inline_approval,
                c.agents.notify_events.clone(),
                c.agents.quiet_hours,
                c.agents.quiet_start.clone(),
                c.agents.quiet_end.clone(),
                c.ui.paused,
            )
        };

        let entries = build_entries(&added, &hidden, &order);
        let now_ms = crate::engine::clock::unix_ms();

        // Layer 3 进程与窗口快照：所有 Agent 的键一次拿全（一次 Toolhelp 快照）
        let mut keys: Vec<String> = Vec::new();
        for e in &entries {
            for k in &e.keys {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
        }
        let probes = crate::engine::activate::probe_apps(&keys);

        // ── 状态机汇入：必须先写后读，行数据一律从统一状态机里取 ──────────────
        let probe_map = agent_probes::collect_all();
        let pre = agent_store::snapshot_sessions(now_ms);

        // Layer 1：本地 DB / JSONL 探针（有状态才写；待命会话不刷脏，避免无意义落盘）
        //
        // 本地探针能扫到本机**所有** Agent，但没添加过的不能自动上岛（开箱零 Agent 的既有约定），
        // 所以只把白名单里的 app 汇入状态机。
        let mut allowed: HashSet<String> =
            entries.iter().map(|e| e.app.to_ascii_lowercase()).collect();
        for a in &added {
            allowed.insert(a.to_ascii_lowercase());
        }
        for (app, list) in &probe_map {
            if !allowed.contains(&app.to_ascii_lowercase()) {
                continue;
            }
            let mut live: HashSet<String> = HashSet::new();
            for ps in list {
                live.insert(ps.session_id.clone());
                let state = match ps.state {
                    Some("run") => "run",
                    Some("thinking") => "thinking",
                    Some("wait_approval") => "wait_approval",
                    Some("wait_input") => "wait_input",
                    Some("done") => "done",
                    Some("err") => "err",
                    _ => "idle",
                };
                let was_active = pre.iter().any(|r| {
                    r.app == *app && r.session_id == ps.session_id && is_active_state(&r.state)
                });
                // 若已有同会话更高置信的 hook 活跃记录，不让 db 探针降级覆盖
                let hook_active = pre.iter().any(|r| {
                    r.app == *app
                        && r.session_id == ps.session_id
                        && r.source == "hook"
                        && r.age_secs(now_ms) <= 90
                        && is_active_state(&r.state)
                });
                if hook_active && !matches!(state, "wait_approval" | "wait_input" | "err") {
                    continue;
                }
                if state == "idle" && !was_active {
                    continue;
                }
                agent_store::upsert_session(probe_record(ps, state, now_ms));
            }
            // 上一轮活跃、这一轮探针里已经没有的会话：补一条 idle 让状态机收尾归档
            for r in pre.iter().filter(|r| {
                r.app == *app
                    && r.source == "db"
                    && is_active_state(&r.state)
                    && !live.contains(&r.session_id)
            }) {
                let mut rec = r.clone();
                rec.state = "idle".into();
                rec.text = "本轮完成".into();
                rec.updated_at = now_ms;
                agent_store::upsert_session(rec);
            }
        }

        // Layer 2：声明式适配器（uia_v2 / io_stream / watch / title）→ 统一状态机
        // 若该应用已有更高置信的 Layer 1 本地语义探针（如 Antigravity / DeepSeek Harness /
        // Claude Code / Codex / OpenCode / Gemini），则不再跑 Layer 2 启发式探针，避免 io_stream 误报顶掉真实状态。
        for e in &entries {
            let Some(ref spec) = e.spec else { continue };
            let was_active = pre
                .iter()
                .any(|r| r.app == e.app && r.session_id == "probe" && is_active_state(&r.state));
            let has_semantic_probe = probe_map
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&e.app));
            if has_semantic_probe {
                if was_active {
                    agent_store::end_session(&e.app, "probe");
                }
                continue;
            }
            let hit = agent_adapters::probe_adapter(spec, now_ms);
            match hit {
                Some(h) => {
                    agent_store::ingest_signal(SignalEvent {
                        app: e.app.clone(),
                        session_id: "probe".into(),
                        source: h.source,
                        confidence: h.confidence,
                        state: if h.state == "wait" { "wait_input" } else { "run" }.into(),
                        text: h.activity,
                        pid: None,
                        now_ms,
                    });
                }
                None if was_active => {
                    // 没有命中但上一轮在跑：发 idle，让状态机按 3s 滞回窗口收尾并归档历史
                    agent_store::ingest_signal(SignalEvent {
                        app: e.app.clone(),
                        session_id: "probe".into(),
                        source: "uia",
                        confidence: agent_store::CONF_UIA,
                        state: "idle".into(),
                        text: "本轮完成".into(),
                        pid: None,
                        now_ms,
                    });
                }
                None => {}
            }
        }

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

        let mut running = 0usize;
        let mut waiting = 0usize;
        let mut active_session_total = 0usize;
        let mut rows: Vec<Value> = Vec::new();
        let mut shown_apps: Vec<String> = Vec::new();
        let mut known_names: HashSet<String> = HashSet::new();

        for e in entries.iter() {
            known_names.insert(e.app.clone());
            let probe = {
                let mut merged = crate::engine::activate::Probe::default();
                for key in &e.keys {
                    if let Some(p) = probes.get(key) {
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
            let is_up = if e.desktop {
                let main_up = e
                    .main_keys
                    .iter()
                    .any(|k| probes.get(k).map(|p| p.running).unwrap_or(false));
                desktop_is_up(main_up, probe.window.as_deref())
            } else {
                probe.running
            };

            let mem_list = mem_by_app.remove(&e.app).unwrap_or_default();
            let file_sig = file_signals.iter().find(|sg| sg.app == e.app);
            let probe_list = probe_map.get(e.app.as_str()).cloned().unwrap_or_default();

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
            shown_apps.push(e.app.clone());

            // 组装子会话列表：统一状态机优先，其次本地探针会话（补 richness）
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
            session_items.sort_by_key(|v| rank_state(v["state"].as_str().unwrap_or("idle")));

            // 汇总主行状态（兼容旧前端契约 + v3 扩展字段）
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

            let need = needs.iter().find(|(app, _)| app == &e.app);
            let mut need_id = String::new();
            let mut need_text = String::new();
            let needs_action: bool;
            let is_acked: bool;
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
            let mut fine_state = "idle";
            let row_source: String;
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
                row_source = ts["source"].as_str().unwrap_or("hook").to_string();
                fine_state = ts["fine_state"].as_str().unwrap_or("idle");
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
                    (None, Some((_, text))) => (format!("{}:{}", e.app, text), text.clone()),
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
                row_source = "file".into();

                if needs_action {
                    activity = need_text.clone();
                    row_state = "wait".into();
                    fine_state = "wait";
                } else if is_acked {
                    activity = format!("{need_text} · 已处理");
                } else if sig_err {
                    row_state = "err".into();
                    fine_state = "err";
                    activity = file_sig
                        .map(|x| {
                            if x.text.is_empty() {
                                "出错了".into()
                            } else {
                                x.text.clone()
                            }
                        })
                        .unwrap_or_else(|| "出错了".into());
                } else if busy {
                    row_state = "run".into();
                    fine_state = "run";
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

            if needs_action {
                waiting += 1;
            }
            active_session_total += session_items.len().max(1);

            // 图标：统一图标引擎（自定义 → UWP 包 → 包族扫描 → 运行中 exe → pid 直抽）。
            // 抽图可能上百毫秒，绝不能在取数线程里同步做：缓存命中直接用，
            // 未命中起后台线程补抽，前端凭 icon_rev 变化在下一拍热更新徽章。
            let icon_hit = {
                let hit = icon::peek_cached(&e.app);
                if hit.is_none() {
                    icon::warm(e.icon_req.clone());
                }
                hit
            };
            let brand_color = icon::brand_color_for(&e.app, e.brand_color.as_deref());

            rows.push(json!({
                "app": e.app,
                "letter": e.letter,
                "state": row_state,
                "fine_state": fine_state,
                "activity": activity,
                "when": when,
                "running": effective_up,
                "online": effective_up
                    || mem_attention
                    || file_sig.map(|x| matches!(x.state.as_str(), "wait" | "err")).unwrap_or(false),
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
                "icon": icon_hit.as_ref().map(|r| Value::String(r.data_url.clone())).unwrap_or(Value::Null),
                "icon_rev": icon_hit.as_ref().map(|r| r.rev.clone()).unwrap_or_default(),
                "icon_source": icon_hit.as_ref().map(|r| r.source).unwrap_or("letter"),
                "brand_color": brand_color,
                "source": row_source,
                "diag": e.spec.as_ref().map(|sp| diagnostics_cached(&e.app, sp)).unwrap_or(Value::Null),
            }));
        }

        // 动态支持未注册的自定义 Agent（通过 /signal 或 Hook 上报）
        for (app_name, mem_list) in mem_by_app {
            if known_names.contains(&app_name) || hidden.iter().any(|h| h == &app_name) {
                continue;
            }
            // DB 探针来源的会话只在用户添加过该 Agent 时才允许上岛，
            // 否则本机装了 OpenCode 就会凭空多出一行（违反「开箱零 Agent」）。
            let mem_list: Vec<SessionRecord> = mem_list
                .into_iter()
                .filter(|r| {
                    r.source != "db" || allowed.contains(&app_name.to_ascii_lowercase())
                })
                .collect();
            if mem_list.is_empty() {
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
            let mut letter: String = app_name
                .chars()
                .take(1)
                .collect::<String>()
                .to_uppercase();
            if letter.is_empty() {
                letter = "?".into();
            }

            // 动态 Agent 追图：外部 /signal 带的 pid / exe / icon data URL 都用上
            let hint = mem_list.iter().find_map(|r| r.icon_hint.clone());
            let (hint_exe, hint_icon) = hint
                .as_deref()
                .and_then(|h| serde_json::from_str::<Value>(h).ok())
                .map(|v| {
                    (
                        v.get("exe").and_then(|x| x.as_str()).map(|s| s.to_string()),
                        v.get("icon").and_then(|x| x.as_str()).map(|s| s.to_string()),
                    )
                })
                .unwrap_or((None, None));
            let icon_req = IconRequest {
                app: app_name.clone(),
                process_keys: vec![app_name.trim().to_ascii_lowercase()],
                desktop: false,
                exe: hint_exe,
                package_family: None,
                icon_path: None,
                icon_data_url: hint_icon,
                pid: mem_list.iter().find_map(|r| r.pid),
            };
            let icon_hit = {
                let hit = icon::peek_cached(&app_name);
                if hit.is_none() {
                    icon::warm(icon_req);
                }
                hit
            };
            let brand_color = icon::brand_color_for(&app_name, None);

            rows.push(json!({
                "app": app_name,
                "letter": letter,
                "state": if needs_action { "wait" } else { coarse },
                "fine_state": ts["fine_state"],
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
                "icon": icon_hit.as_ref().map(|r| Value::String(r.data_url.clone())).unwrap_or(Value::Null),
                "icon_rev": icon_hit.as_ref().map(|r| r.rev.clone()).unwrap_or_default(),
                "icon_source": icon_hit.as_ref().map(|r| r.source).unwrap_or("letter"),
                "brand_color": brand_color,
                "source": ts["source"],
                "diag": Value::Null,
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
            Some(s) => {
                let icon_of_row = rows
                    .iter()
                    .find(|r| r["app"].as_str() == Some(s.app.as_str()))
                    .and_then(|r| r.get("icon").cloned());
                json!({
                    "app": s.app,
                    "letter": s.letter,
                    "state": "wait",
                    "text": s.text,
                    "prio": s.prio,
                    "others": others,
                    "icon": icon_of_row.unwrap_or(Value::Null),
                })
            }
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
                "configured": entries.len(),
                "waiting": waiting,
                "active_sessions": active_session_total,
            },
            "prefs": {
                "inline_approval": inline_approval,
                "sound_notify": sound_notify,
                "sound_min_secs": sound_min_secs,
                "notify_events": notify_events,
                "quiet_hours": quiet_hours,
                "quiet_start": quiet_start,
                "quiet_end": quiet_end,
                "paused": paused,
                "fullscreen": crate::is_fullscreen_now(),
            },
            "health": health,
            "source": "Hook + 本地探针 + 声明式适配器（UIA / IO 流 / 文件 / 标题）+ 进程扫描",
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
    // 一次性迁移旧配置（config.agents.added + adapters/*.json → agents/*.json），幂等
    agent_registry::migrate_once();
    // 状态机节流落盘守护线程（2 秒防抖），幂等
    agent_store::start_persist_worker();
    Box::new(Agents {
        arb: Mutex::new(Arbiter::new()),
        base: Instant::now(),
        cfg,
    })
}
