// Agent 状态（模块 id: agents）
//
// 契约（前端按这个画，不猜）：
//   rows[]: { app, letter, state, activity, when, running, window, icon }
//     state: "wait" 等你点头 / "run" 正在跑 / "err" 出错 / "" 只有进程信息
//     activity: 只写读得到的（窗口标题 / 没在运行 / 在跑（没有窗口））
//     when:     有真实时间才填，没时间就是空串
//     icon:     应用图标（data URL）或 null → 退字母
//   headline: { app, letter, state, text, prio, others, icon } 或 null
//              —— 只有出现「等你确认 / 出错」这类真信号才给；没有就是 null，
//                 长条改显示 summary（几个在跑），绝不编一条假的
//   summary: { running, total }
//   hidden:  被折叠的条数
//
// 硬规则：只写读得到的事实。「正在思考」「做完了」这类要猜的话一律不写。
//
// 本轮状态：行数据已经换成**真数据**（进程在不在、有没有窗口、窗口标题），
// 只是「等你确认 / 正在跑任务」这类要各 CLI 自己的信号，还没接（README 待办 6）。
// 仲裁器（engine/headline.rs）保持常驻：有信号的那天直接往里喂候选就行。

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::headline::Arbiter;
use crate::engine::module::{Cost, Module};
use crate::modules::CfgHandle;

/// 状态 → 优先级（越小越优先）。§3.3：等你决定 > 出错 > 刚做完 > 正在跑
///
/// 真信号（wait/err）接上之前，行里的 state 一律是空串，所以这两个函数现在是
/// 「等信号」的待用件；表本身是方案 §3.3 的原文，别改。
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

/// 已点过「去处理」的条目：key = app:need_id。同一件事不会反复跳出来。
/// 放模块级静态而不是结构体字段：命令层要能直接标记，而 Registry 手里的
/// `Arc<dyn Module>` 没法 downcast 回 Agents。
fn acked_set() -> &'static Mutex<std::collections::HashSet<String>> {
    static ACKED: std::sync::OnceLock<Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    ACKED.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// 某条「需要你处理」的信号（旧演示通道：环境变量 ATOLL_DEMO_NEED）。
///
/// 真信号走 `%APPDATA%\atoll\signals\*.json`（见下面的 read_signals），
/// 环境变量这条保留给验收/演示用。
fn needs_now() -> Vec<(String, String)> {
    match std::env::var("ATOLL_DEMO_NEED") {
        Ok(raw) => parse_needs(&raw),
        Err(_) => Vec::new(),
    }
}

/// 本地真实信号（Agent 信号协议，docs/MODULE.md）：
///   `%APPDATA%\atoll\signals\<任意名>.json`
///   { "app": "OpenCode", "state": "wait|run|err|idle", "text": "等你选模型",
///     "need_id": "可选，稳定标识", "ttl": 300 }
/// 超过 ttl 秒没更新的信号自动作废（防止三天前的"等你确认"一直亮着）。
#[derive(Clone, Debug, PartialEq)]
struct Signal {
    app: String,
    state: String,
    text: String,
    need_id: String,
}

const SIGNAL_TTL_DEFAULT: u64 = 300;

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
    let text = v
        .get("text")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let raw_state = v
        .get("state")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let state = match raw_state.as_str() {
        "wait" | "waiting" | "need" => "wait",
        "run" | "running" | "busy" => "run",
        "err" | "error" | "failed" => "err",
        "idle" | "done" => "idle",
        "" if !text.is_empty() => "wait",
        _ => return None, // 未知状态不猜
    }
    .to_string();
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

/// `"OpenCode:等你选模型|Muse:等你确认发布"` → [(app, text)]
/// 半截的（缺冒号、空串）直接丢掉：宁可少一条，也别显示一条读不懂的。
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

impl Module for Agents {
    fn id(&self) -> &'static str {
        "agents"
    }
    fn title(&self) -> &'static str {
        "Agent 状态"
    }
    fn interval(&self) -> Duration {
        Duration::from_secs(15)
    }
    fn cost(&self) -> Cost {
        Cost::THREAD
    }
    /// 这一项要枚举全机进程 + 逐窗口查标题，机器忙的时候 800ms 不够，
    /// 一超时「我自己」那行就报「取不到数据」，太吵；给 2.5s。
    fn budget(&self) -> Duration {
        Duration::from_millis(2500)
    }

    fn fetch(&self) -> Result<Value, String> {
        let icons = crate::engine::icon::cached_map();
        let (hidden, order) = {
            let c = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            (c.agents.hidden.clone(), c.agents.order.clone())
        };

        // 行 = 已知应用表；顺序按配置里点过的「上移/下移」，没排过的跟原序
        let mut srcs = crate::engine::icon::known();
        srcs.retain(|s| !hidden.iter().any(|h| h == s.app));
        srcs.sort_by_key(|s| {
            order
                .iter()
                .position(|o| o == s.app)
                .unwrap_or(usize::MAX / 2)
        });

        let needs = needs_now();
        let signals = read_signals();
        let acked = acked_set()
            .lock()
            .map_err(|_| "确认锁坏了".to_string())?
            .clone();

        // 只看读得到的事实：进程在不在、有没有窗口、窗口标题是什么。
        // 一轮快照把所有应用一起采（进程表/窗口表各只扫一遍，CPU 基线不 sleep）。
        let keys: Vec<String> = srcs
            .iter()
            .map(|s| s.process.unwrap_or(s.app).to_ascii_lowercase())
            .collect();
        let probes = crate::engine::activate::probe_apps(&keys);

        let mut running = 0usize;
        let mut rows: Vec<Value> = Vec::new();
        for s in srcs.iter() {
            let key = s.process.unwrap_or(s.app).to_ascii_lowercase();
            let probe = probes.get(&key).cloned().unwrap_or_default();
            let is_up = probe.running;
            if is_up {
                running += 1;
            }

            let (mut activity, window) = if !is_up {
                ("没在运行".to_string(), Value::Null)
            } else {
                match probe.window.clone() {
                    Some(title) if !title.trim().is_empty() => {
                        (clip(&title, 34), Value::String(title))
                    }
                    _ => ("在跑（没有窗口）".to_string(), Value::Null),
                }
            };

            // 这条应用有没有待处理的事（need_id 带文字，文案变了就算新事件，会重新冒出来）
            // 来源 1：环境变量演示信号；来源 2：%APPDATA%\atoll\signals\*.json 真信号
            let sig = signals.iter().find(|sg| sg.app == s.app);
            let need = needs.iter().find(|(app, _)| app == s.app);
            let (need_id, need_text) = match (sig, need) {
                (Some(sg), _) if sg.state == "wait" => (sg.need_id.clone(), sg.text.clone()),
                (None, Some((_, text))) => (format!("{}:{}", s.app, text), text.clone()),
                _ => (String::new(), String::new()),
            };
            let is_acked = !need_id.is_empty() && acked.contains(&need_id);
            let needs_action = !need_id.is_empty() && !is_acked;

            // 「真在干活」= 刚采到的 CPU 占用过了阈值（见 activate::probe_apps），或信号说 run
            let sig_run = sig.map(|x| x.state == "run").unwrap_or(false);
            let sig_err = sig.map(|x| x.state == "err").unwrap_or(false);
            let busy = is_up && (probe.busy_pct >= crate::engine::activate::BUSY_PCT || sig_run);

            if needs_action {
                activity = need_text.clone();
            } else if is_acked {
                activity = format!("{need_text} · 已处理");
            } else if let Some(sg) = sig {
                match sg.state.as_str() {
                    "run" => {
                        if !sg.text.is_empty() {
                            activity = sg.text.clone();
                        }
                    }
                    "err" => {
                        activity = if sg.text.is_empty() {
                            "出错了".to_string()
                        } else {
                            sg.text.clone()
                        };
                    }
                    "idle" if !sg.text.is_empty() => {
                        activity = sg.text.clone();
                    }
                    _ => {}
                }
            }

            rows.push(json!({
                "app": s.app,
                "letter": s.letter,
                "state": if needs_action {
                    "wait"
                } else if sig_err {
                    "err"
                } else if is_up && busy {
                    "run"
                } else {
                    ""
                },
                "activity": activity,
                "when": "",
                "running": is_up,
                "window": window,
                "need_id": need_id,
                "need_text": need_text,
                "needs_action": needs_action,
                "acked": is_acked,
                "icon": icons.get(s.app).cloned().map(Value::String).unwrap_or(Value::Null),
            }));
        }

        // ── 我自己这一行 ──────────────────────────────────────────────
        // 岛背后那个助手（豆包）也占一格：它确实是这套系统里在跑的一员。
        // 只写读得到的东西：进程在（就是本进程），以及"这套岛自己有没有异常"。
        // 不写"正在思考"这种要靠猜的话——那是编的。
        let broken = crate::engine::health::broken_modules();
        let broken_ids = crate::engine::health::broken_ids();
        // 模块挂了就变成"要你去看一眼"的事：红色环 + 「去处理」按钮，
        // 按钮把岛翻到那一页（need_id 用 mod:<id> 前缀，前端照这个前缀认）
        let self_need = broken_ids
            .first()
            .map(|(id, t)| (format!("mod:{id}"), format!("{t} 取不到数据 · 去看一眼")))
            .unwrap_or_default();
        let self_row = json!({
            "app": "豆包",
            "letter": "豆",
            "state": if broken.is_empty() { "" } else { "err" },
            "activity": if broken.is_empty() {
                "在线 · 待命".to_string()
            } else {
                format!("{} 取不到数据", broken.join("、"))
            },
            "when": "",
            "running": true,
            "window": Value::Null,
            "need_id": self_need.0.clone(),
            "need_text": self_need.1.clone(),
            "needs_action": !self_need.0.is_empty(),
            "acked": false,
            "self": true,
            "icon": Value::Null,   // 前端用 I.icons.me 画，不走应用图标那条路
        });
        rows.insert(0, self_row);

        let total = rows.len();
        running += 1; // 我自己总是在线

        // 仲裁：有待处理的事就是候选（优先级 1，和 §3.3 的「等你决定」同级）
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

        let now_ms = self.base.elapsed().as_millis() as u64;
        let (picked, others) = {
            let mut arb = self.arb.lock().map_err(|_| "仲裁锁坏了".to_string())?;
            arb.pick(cands, now_ms)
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

        Ok(json!({
            "rows": rows,
            "headline": headline,
            "summary": { "running": running, "total": total },
            "hidden": others,
            "source": "进程与窗口扫描",
        }))
    }
}

/// 点「去处理」= 把这条标记为已处理（不会替你去操作那个应用，只是别在岛上再喊你）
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

/// 窗口标题放进一行里：超长就截断加省略号（全文留在 title 属性里）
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
    fn priority_table_matches_doc() {
        assert_eq!(prio_of("wait"), Some(1));
        assert_eq!(prio_of("err"), Some(2));
        assert_eq!(prio_of(""), Some(3));
        assert_eq!(prio_of("run"), Some(4));
        assert_eq!(prio_of("thinking"), None, "未知状态不参与仲裁");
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
        // 没有状态也没有明确活动名：把读到的原文带上，不编
        assert_eq!(text_of("Gemini", "", "空闲"), "Gemini · 空闲");
    }

    #[test]
    fn window_title_is_clipped_not_dropped() {
        assert_eq!(clip("短标题", 10), "短标题");
        let long = "一个特别特别长的窗口标题，长到一行放不下还得截断才行";
        let out = clip(long, 12);
        assert_eq!(out.chars().count(), 12, "截断后长度要对：{out}");
        assert!(out.ends_with('…'), "截断要有省略号：{out}");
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
        // 同一应用换了文案 = 新事件，标记过的旧文案不该把新事件也吞掉
        assert!(ack("OpenCode", "OpenCode:等你选模型"));
        let set = acked_set().lock().unwrap();
        assert!(set.contains("OpenCode:等你选模型"));
        assert!(!set.contains("OpenCode:等你选别的"));
        assert!(!ack("OpenCode", ""), "空 need_id 不算处理任何事");
    }

    #[test]
    fn signals_parse_wait_run_err_and_expire() {
        let wait = json!({ "app": "OpenCode", "state": "wait", "text": "等你选模型", "ttl": 60 });
        let s = parse_signal("x", &wait, 10).expect("有效信号");
        assert_eq!(s.state, "wait");
        assert_eq!(s.text, "等你选模型");
        assert_eq!(s.need_id, "sig:OpenCode:等你选模型");

        let run = json!({ "app": "Muse", "state": "run", "text": "正在渲染宣传片" });
        assert_eq!(parse_signal("x", &run, 0).unwrap().state, "run");
        let err = json!({ "app": "Muse", "state": "err", "text": "导出失败" });
        assert_eq!(parse_signal("x", &err, 0).unwrap().state, "err");

        // 过期（超过 ttl）→ 当作没有信号
        assert!(parse_signal("x", &wait, 61).is_none());
        // 不写 app 时用文件名兜底
        let hinted = json!({ "state": "wait", "text": "等你确认" });
        assert_eq!(parse_signal("Gemini", &hinted, 0).unwrap().app, "Gemini");
        // 未知状态 / 空文件 → 丢弃，不猜
        assert!(parse_signal("x", &json!({ "app": "Muse", "state": "thinking" }), 0).is_none());
        assert!(parse_signal("", &json!({ "state": "wait", "text": "t" }), 0).is_none());
    }
}
