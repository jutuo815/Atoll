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
    /// 单次任务耗时（毫秒）：来自上报的 duration_ms / started_at
    elapsed_ms: Option<u64>,
    /// 信号文件距今多少秒（未过期才解析出来；留岛判断还要求它在短 TTL 内）
    age_secs: u64,
}

const SIGNAL_TTL_DEFAULT: u64 = 300;
/// 进程已退出时，只有 wait / err 这类「真需要用户注意」的信号才允许短暂留岛；
/// 最多保留这么久（即使信号文件自己声明了更长的 ttl）。
const SIGNAL_RETAIN_SECS: u64 = 300;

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
    // 任务耗时：直接给 duration_ms，或给 started_at（毫秒时间戳）由这里算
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
    let elapsed_text = elapsed_ms.filter(|&ms| ms >= 1000).map(|ms| {
        let sec = ms / 1000;
        if sec < 60 {
            format!("{sec} 秒")
        } else if sec < 3600 {
            format!("{} 分 {} 秒", sec / 60, sec % 60)
        } else {
            format!("{} 小时 {} 分", sec / 3600, (sec % 3600) / 60)
        }
    });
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
    if matches!(raw_state.as_str(), "done" | "complete" | "completed" | "finish" | "finished")
        && !text.starts_with("做完了")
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
        _ => return None, // 未知状态不猜
    }
    .to_string();
    if state == "run" && text.is_empty() && matches!(raw_state.as_str(), "thinking" | "think" | "planning" | "plan") {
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

/// 真实数据源适配（方案 §3.1）：只读本地库 / 文件，不改它们，也不编状态
/// 当前上岛的 Agent 名单（本轮有运行进程或未过期活跃信号），供额度模块过滤。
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

fn set_active_agents(apps: &[String]) {
    if let Ok(mut g) = active_store().write() {
        *g = apps.to_vec();
    }
}

pub fn clear_active_agents() {
    if let Ok(mut g) = active_store().write() {
        g.clear();
    }
}

/// 上岛条件：
///   · 进程在跑（桌面型必须主进程在跑或有可见窗口）；
///   · 或者存在**真正需要用户注意**的未过期信号（wait / err），且在短 TTL 内。
///
/// `done` / `idle` 信号绝不能把已经退出的程序强行留在岛上；`run` 信号也要求进程在跑
/// （离线进程既不旋转也不占位）。
fn should_show(is_up: bool, sig: Option<&Signal>) -> bool {
    if is_up {
        return true;
    }
    matches!(
        sig,
        Some(s) if matches!(s.state.as_str(), "wait" | "err") && s.age_secs <= SIGNAL_RETAIN_SECS
    )
}

/// 桌面型 Agent 的上岛判定：主进程在跑，或者有可见窗口（例如终端里的 opencode）。
/// 纯后台 crashpad / helper / connector / CLI 服务既不算主进程也匹配不到窗口。
fn desktop_is_up(main_up: bool, window: Option<&str>) -> bool {
    main_up || window.is_some()
}

/// 会话文件写入检测窗口：只有 8 秒内真的发生过写入，才算「正在干活」。
const WRITE_WINDOW_MS: i64 = 8_000;

/// 本地会话/数据库文件的「真实写入」跟踪器。
///
/// 每一轮用文件的 (size, mtime_ms) 签名对比上一轮：
///   · 只有签名**变化**（真的写入了）才刷新 `last_change_ms`；
///   · 首次看到的文件以它自己的 mtime 为准（8 秒内刚写过的才算，几分钟前聊过天的不算）；
///   · 距离最后一次写入超过 8 秒没有任何新变化 → 立刻回落为待命（idle）。
///
/// 这是「8 秒内 mtime/size 是否递增」的事实判断，不是用 CPU 占用去猜。
#[derive(Clone, Debug, Default)]
struct WriteWatch {
    last_sig: Option<FileSig>,
    last_change_ms: Option<i64>,
}

impl WriteWatch {
    /// 观察一次签名；返回此刻是否仍在 8 秒写入窗口内。
    fn observe(&mut self, sig: FileSig, mtime_ms: i64, now_ms: i64) -> bool {
        let changed = match self.last_sig {
            Some(prev) => prev != sig,
            None => true,
        };
        self.last_sig = Some(sig);
        if changed {
            // mtime 是写入的真实时间；极端情况下 mtime 比当前钟快就夹到 now
            self.last_change_ms = Some(mtime_ms.min(now_ms));
        }
        self.is_fresh(now_ms)
    }

    /// 不改变状态地看当前是否仍处于 8 秒写入窗口内
    fn is_fresh(&self, now_ms: i64) -> bool {
        self.last_change_ms
            .map(|t| now_ms >= t && now_ms - t <= WRITE_WINDOW_MS)
            .unwrap_or(false)
    }
}

/// 只认事实的「正在干活」判定：
///   · 主动信号 `state == "run"` 且进程在跑；
///   · 或本地会话在 8 秒内真实写入且进程在跑（`adapter_run`）。
///
/// 高 CPU 占用、常驻后台、几分钟前聊过天都不是工作信号，一律回落为待命。
fn is_busy(is_up: bool, sig_run: bool, adapter_run: bool) -> bool {
    is_up && (sig_run || adapter_run)
}

#[derive(Clone, Debug)]
struct AdapterInfo {
    /// Some("run") = 库里明确显示在跑；None = 只换文案
    state: Option<&'static str>,
    activity: String,
    when: String,
}

type FileSig = (u64, u64);

fn file_sig(p: &std::path::Path) -> FileSig {
    match std::fs::metadata(p) {
        Ok(m) => (
            m.len(),
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        ),
        Err(_) => (0, 0),
    }
}

fn human_ago(ms: i64) -> String {
    let d = (crate::engine::clock::unix_ms() - ms).max(0);
    if d < 60_000 {
        "刚刚".into()
    } else if d < 3_600_000 {
        format!("{} 分钟前", d / 60_000)
    } else if d < 86_400_000 {
        format!("{} 小时前", d / 3_600_000)
    } else {
        format!("{} 天前", d / 86_400_000)
    }
}

type OcKey = (FileSig, FileSig, FileSig);

#[derive(Clone, Debug)]
struct OcBase {
    title: String,
    tb: i64,
    ti: i64,
    outcome: String,
    /// 最近一条消息的 time_updated / time_created（毫秒时间戳）
    last_write_ms: i64,
    last_t: i64,
}

/// OpenCode：只读打开 `~/.local/share/opencode/opencode.db`（WAL 库），看最近一个会话。
/// db / -wal / -shm 的 size+mtime 没变时直接复用上次查询，避免每轮全表扫描。
///
/// 「正在跑」只认事实：最近一条消息或 DB/WAL 的写入时间在 **8 秒内**。
/// 旧的 `time_busy > time_idle` 会被历史会话拖住 6 小时，早已废除。
fn opencode_info() -> Option<AdapterInfo> {
    let home = std::env::var("USERPROFILE").ok()?;
    let db = std::path::PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("opencode")
        .join("opencode.db");
    if !db.is_file() {
        return None;
    }
    let key: OcKey = (
        file_sig(&db),
        file_sig(&db.with_file_name("opencode.db-wal")),
        file_sig(&db.with_file_name("opencode.db-shm")),
    );
    type OcCache = std::sync::OnceLock<Mutex<Option<(OcKey, OcBase)>>>;
    static CACHE: OcCache = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut base = None;
    if let Ok(g) = cache.lock() {
        if let Some((k, b)) = g.as_ref() {
            if *k == key {
                base = Some(b.clone());
            }
        }
    }
    let base = match base {
        Some(b) => b,
        None => {
            let b = opencode_query(&db)?;
            if let Ok(mut g) = cache.lock() {
                *g = Some((key, b.clone()));
            }
            b
        }
    };

    let now = crate::engine::clock::unix_ms();
    // 最新写入时间：库内最近一条消息的时间，或 DB / WAL 文件 mtime（取最大）
    let db_ms = key.0 .1 as i64;
    let wal_ms = key.1 .1 as i64;
    let last_write = base.last_write_ms.max(db_ms).max(wal_ms);
    let write_recent = last_write > 0 && now >= last_write && now - last_write <= WRITE_WINDOW_MS;

    if write_recent {
        return Some(AdapterInfo {
            state: Some("run"),
            activity: if base.title.is_empty() {
                "正在跑".into()
            } else {
                clip(&base.title, 30)
            },
            when: human_ago(last_write),
        });
    }
    if base.outcome == "succeeded" && base.ti > 0 && now.saturating_sub(base.ti) < 15 * 60_000 {
        return Some(AdapterInfo {
            state: None,
            activity: if base.title.is_empty() {
                "做完了".into()
            } else {
                format!("做完了 · {}", clip(&base.title, 26))
            },
            when: human_ago(base.ti),
        });
    }
    // 不在跑也不算「刚做完」：能读到的只有最近活动时间
    if base.ti > 0 || base.tb > 0 {
        let last_t = base.ti.max(base.tb).max(base.last_t);
        return Some(AdapterInfo {
            state: None,
            activity: if base.title.is_empty() {
                "OpenCode".into()
            } else {
                clip(&base.title, 30)
            },
            when: format!("最近活动 {}", human_ago(last_t)),
        });
    }
    None
}

fn opencode_query(db: &std::path::Path) -> Option<OcBase> {
    let conn = rusqlite::Connection::open_with_flags(
        db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(300));
    let (id, title, tb, ti, outcome): (String, String, i64, i64, String) = conn
        .query_row(
            "SELECT id, COALESCE(title,''), COALESCE(time_busy,0), COALESCE(time_idle,0), COALESCE(idle_outcome,'')
             FROM session_v2 ORDER BY time_updated DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .ok()?;
    // 最近一条消息的类型与写入时间（time_updated 在流式产出期间会持续刷新）
    let last: Option<(String, i64, i64)> = conn
        .query_row(
            "SELECT COALESCE(type,''), COALESCE(time_created,0), COALESCE(time_updated,0) FROM session_message
             WHERE session_id = ?1 ORDER BY COALESCE(time_updated, time_created) DESC LIMIT 1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let (last_write_ms, last_t) = last
        .as_ref()
        .map(|x| (x.1.max(x.2), x.1.max(x.2)))
        .unwrap_or((0, 0));
    Some(OcBase {
        title: title.trim().trim_end_matches([' ', '-']).to_string(),
        tb,
        ti,
        outcome,
        last_write_ms,
        last_t,
    })
}

/// 扫描 Antigravity 的工作写入源，返回
/// `(最新会话 id, 最新会话 mtime 毫秒, 合并后的 (总字节数, 最新 mtime 毫秒), 合并最新 mtime 毫秒)`。
///
/// 写入源：`conversations/*.db` 与 `brain/<id>/.system_generated/logs/transcript.jsonl`。
/// 签名里同时包含总大小和最新 mtime，任何一处真实写入（mtime 或大小递增）都会改变签名。
fn antigravity_scan(base: &std::path::Path) -> Option<(String, i64, FileSig, i64)> {
    let conv = base.join("conversations");
    let rd = std::fs::read_dir(&conv).ok()?;
    let mut latest: Option<(String, i64)> = None;
    let mut sum_len: u64 = 0;
    let mut max_mtime: i64 = 0;
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("db") {
            continue;
        }
        let (len, mtime) = file_sig(&p);
        if len == 0 && mtime == 0 {
            continue;
        }
        sum_len = sum_len.wrapping_add(len);
        max_mtime = max_mtime.max(mtime as i64);
        let id = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if latest.as_ref().map(|(_, t)| mtime as i64 > *t).unwrap_or(true) {
            latest = Some((id, mtime as i64));
        }
    }
    let (id, latest_ms) = latest?;
    if let Ok(brain) = std::fs::read_dir(base.join("brain")) {
        for b in brain.flatten() {
            let t = b
                .path()
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            let (len, mtime) = file_sig(&t);
            if len == 0 && mtime == 0 {
                continue;
            }
            sum_len = sum_len.wrapping_add(len);
            max_mtime = max_mtime.max(mtime as i64);
        }
    }
    Some((id, latest_ms, (sum_len, max_mtime as u64), max_mtime))
}

/// Antigravity：看 `~/.gemini/antigravity/conversations/*.db` 与 `brain/.../transcript.jsonl`。
///
/// 「正在跑」只认事实：这些文件的 (size, mtime) 签名相对上一轮**真的递增**，且距离最后写入
/// 不超过 8 秒。几分钟前聊过天不会一直算 run；停写超过 8 秒立刻回落为待命。
fn antigravity_info() -> Option<AdapterInfo> {
    let home = std::env::var("USERPROFILE").ok()?;
    let base = std::path::PathBuf::from(home).join(".gemini").join("antigravity");
    let (id, latest_ms, sig, mtime_ms) = antigravity_scan(&base)?;
    let now = crate::engine::clock::unix_ms();

    static WATCH: std::sync::OnceLock<Mutex<WriteWatch>> = std::sync::OnceLock::new();
    let writing = WATCH
        .get_or_init(|| Mutex::new(WriteWatch::default()))
        .lock()
        .map(|mut w| w.observe(sig, mtime_ms, now))
        .unwrap_or(false);

    let ann = base.join("annotations").join(format!("{id}.pbtxt"));
    type AgKey = (String, i64, FileSig);
    type AgCache = std::sync::OnceLock<Mutex<Option<(AgKey, String)>>>;
    let key: AgKey = (id.clone(), latest_ms, file_sig(&ann));
    static CACHE: AgCache = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut title: Option<String> = None;
    if let Ok(g) = cache.lock() {
        if let Some((k, t)) = g.as_ref() {
            if *k == key {
                title = Some(t.clone());
            }
        }
    }
    let title = match title {
        Some(t) => t,
        None => {
            let mut t = String::new();
            if let Ok(txt) = std::fs::read_to_string(&ann) {
                if let Some(pos) = txt.find("title:\"") {
                    let rest = &txt[pos + 7..];
                    let mut out = String::new();
                    let mut esc = false;
                    for c in rest.chars() {
                        if esc {
                            out.push(c);
                            esc = false;
                        } else if c == '\\' {
                            esc = true;
                        } else if c == '"' {
                            break;
                        } else {
                            out.push(c);
                        }
                    }
                    t = out.trim().to_string();
                }
            }
            if let Ok(mut g) = cache.lock() {
                *g = Some((key, t.clone()));
            }
            t
        }
    };

    if writing {
        return Some(AdapterInfo {
            state: Some("run"),
            activity: if title.is_empty() {
                "正在跑".into()
            } else {
                clip(&title, 30)
            },
            when: "刚刚".into(),
        });
    }
    Some(AdapterInfo {
        state: None,
        activity: if title.is_empty() {
            "Antigravity".into()
        } else {
            clip(&title, 30)
        },
        when: format!("最近活动 {}", human_ago(latest_ms)),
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
    /// 这一项要枚举全机进程 + 逐窗口查标题，机器忙的时候 800ms 不够，
    /// 超时会导致 Agent 行报「取不到数据」，给 2.5s。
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
        // 一轮快照把所有应用一起采（进程表/窗口表各只扫一遍，不做 CPU 采样）。
        let mut keys: Vec<String> = Vec::new();
        for s in &srcs {
            for k in s.process_keys() {
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
        }
        let probes = crate::engine::activate::probe_apps(&keys);

        let mut running = 0usize;
        let mut rows: Vec<Value> = Vec::new();
        let mut shown_apps: Vec<String> = Vec::new();
        // 本地真实数据源（只读）：有 DB 才看，没有就退回进程/窗口
        let oc_info = opencode_info();
        let ag_info = antigravity_info();
        for s in srcs.iter() {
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
            // 桌面型 Agent（OpenCode / Antigravity / 豆包 / Cursor / Gemini / Muse）：
            // 只认主进程在跑，或有可见窗口（如终端里打开的 opencode）；纯后台 CLI 服务 / helper 不算。
            let is_up = if s.desktop {
                let main_up = s
                    .main_keys()
                    .iter()
                    .any(|k| probes.get(k).map(|p| p.running).unwrap_or(false));
                desktop_is_up(main_up, probe.window.as_deref())
            } else {
                probe.running
            };
            // 只保留正在运行、或存在需要用户注意的未过期信号（wait/err）的 Agent；
            // done / idle 信号不会把已退出的程序留在岛上。
            let sig = signals.iter().find(|sg| sg.app == s.app);
            if !should_show(is_up, sig) {
                continue;
            }
            let sig_run = sig.map(|x| x.state == "run").unwrap_or(false);
            let sig_err = sig.map(|x| x.state == "err").unwrap_or(false);
            // 离线时还能算「在线」的只有 wait / err 这类需要人看一眼的信号
            let sig_active = matches!(sig.map(|x| x.state.as_str()), Some("wait") | Some("err"));
            if is_up {
                running += 1;
            }
            shown_apps.push(s.app.to_string());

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
            let need = needs.iter().find(|(app, _)| app == s.app);
            let (need_id, need_text) = match (sig, need) {
                (Some(sg), _) if sg.state == "wait" => (sg.need_id.clone(), sg.text.clone()),
                (None, Some((_, text))) => (format!("{}:{}", s.app, text), text.clone()),
                _ => (String::new(), String::new()),
            };
            let is_acked = !need_id.is_empty() && acked.contains(&need_id);
            let needs_action = !need_id.is_empty() && !is_acked;

            // 「真在干活」只认事实：
            //   · 主动信号桥接上报 state == run，且进程在跑、信号未过期；
            //   · 或本地会话数据源在 8 秒内有真实写入（OpenCode DB / Antigravity 会话文件）。
            // CPU 占用不再参与判定——Electron 应用空闲挂机也会吃 CPU。

            // 外部信号优先；没有信号时用本地真实数据源（OpenCode 库 / Antigravity 会话）
            let adapter = match s.app {
                "OpenCode" => oc_info.as_ref(),
                "Antigravity" => ag_info.as_ref(),
                _ => None,
            };
            let mut adapter_state: Option<&'static str> = None;
            let mut when = String::new();
            if !is_acked && sig.is_none() {
                if let Some(a) = adapter {
                    if is_up || a.state.is_some() {
                        if !a.activity.is_empty() {
                            activity = clip(&a.activity, 34);
                        }
                        when = a.when.clone();
                        adapter_state = a.state;
                    }
                }
            }
            let adapter_run = adapter_state == Some("run");
            let busy = is_busy(is_up, sig_run, adapter_run);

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
                } else if busy {
                    "run"
                } else {
                    ""
                },
                "activity": activity,
                "when": when,
                "running": is_up,
                "online": is_up || sig_active,
                "window": window,
                "need_id": need_id,
                "need_text": need_text,
                "needs_action": needs_action,
                "acked": is_acked,
                "elapsed_ms": sig.and_then(|x| x.elapsed_ms),
                "icon": icons.get(s.app).cloned().map(Value::String).unwrap_or(Value::Null),
            }));
        }

        let total = rows.len();

// 模块异常不再伪装成「豆包」这个 Agent：作为独立的健康微状态给前端（长条小点 + 页脚提示）
        let broken = crate::engine::health::broken_ids();
        let health = json!({
            "broken": broken.iter().map(|(id, t)| json!({ "id": id, "title": t })).collect::<Vec<_>>(),
        });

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

        set_active_agents(&shown_apps);
        Ok(json!({
            "rows": rows,
            "headline": headline,
            "summary": { "running": running, "total": total },
            "hidden": others,
            "health": health,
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
        // wait / err 只有「短 TTL 内」才允许离线留岛
        sig.state = "wait".into();
        sig.age_secs = SIGNAL_RETAIN_SECS;
        assert!(should_show(false, Some(&sig)));
        sig.age_secs = SIGNAL_RETAIN_SECS + 1;
        assert!(!should_show(false, Some(&sig)), "超过短 TTL 的旧 wait 不许强留");
    }

    #[test]
    fn antigravity_write_watch_runs_only_while_writes_are_fresh() {
        let m = |x: i64| x as u64;
        // 几分钟前写过、现在早已停写：首次观察也不能判 run
        let mut old = WriteWatch::default();
        let t = 1_800_000_000_000i64;
        assert!(
            !old.observe((1000, m(t - 180_000)), t - 180_000, t),
            "3 分钟前的旧文件不算在写"
        );

        // mtime/size 刚递增 → run；保持 8 秒；停写超过 8 秒自动回落 idle
        let mut w = WriteWatch::default();
        assert!(w.observe((1000, m(t)), t, t), "8 秒内刚写入 → run");
        assert!(w.observe((1000, m(t)), t, t + 7_999), "未到 8 秒仍算在写");
        assert!(
            !w.observe((1000, m(t)), t, t + 8_001),
            "停写超过 8 秒自动回落"
        );
        // 再次真实写入（size 递增、mtime 递增）→ 重新进入 run
        assert!(w.observe((1400, m(t + 9_000)), t + 9_000, t + 9_000));

        // 仅在上一轮签名的 mtime/size 递增时刷新写入时间
        let mut w2 = WriteWatch::default();
        assert!(w2.observe((10, m(t)), t, t));
        assert!(
            !w2.observe((10, m(t)), t, t + 20_000),
            "签名没变 → 不刷新"
        );
        assert!(
            w2.observe((11, m(t + 20_000)), t + 20_000, t + 20_000),
            "size 递增 → 新写入"
        );
    }

    #[test]
    fn high_cpu_without_signal_or_write_is_idle() {
        // CPU 占用不再是判忙输入：进程在跑（哪怕 CPU 100%）、没有 run 信号、
        // 本地会话也没有 8 秒内写入 → 必须 idle（待命），不是 run。
        assert!(!is_busy(true, false, false));
        assert!(is_busy(true, false, true), "本地会话 8 秒内真实写入 → run");
        assert!(is_busy(true, true, false), "信号 run 且进程在跑 → run");
        assert!(!is_busy(false, true, true), "进程没跑，再强的信号/写入也不转");
    }

    #[test]
    fn desktop_up_requires_main_process_or_visible_window() {
        assert!(desktop_is_up(true, None));
        assert!(desktop_is_up(false, Some("opencode")));
        assert!(!desktop_is_up(false, None), "只有后台 CLI 服务在跑不算上岛");
    }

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
        // 未知状态不猜（thinking 已在 parse_signal 映射为 run）
        assert!(parse_signal("x", &json!({ "app": "Muse", "state": "weird" }), 0).is_none());
        // 状态桥接协议：thinking → run，wait_approval → wait，done + duration_ms 带出耗时
        let th = parse_signal("x", &json!({ "app": "Claude Code", "state": "thinking" }), 0).unwrap();
        assert_eq!(th.state, "run");
        assert!(th.text.contains("思考中"));
        let wa = parse_signal("x", &json!({ "app": "Cursor", "state": "wait_approval", "text": "改 3 个文件" }), 0).unwrap();
        assert_eq!(wa.state, "wait");
        let dn = parse_signal("x", &json!({ "app": "Codex", "state": "done", "duration_ms": 83_000 }), 0).unwrap();
        assert_eq!(dn.state, "idle");
        assert_eq!(dn.elapsed_ms, Some(83_000));
        assert!(dn.text.contains("用时 1 分 23 秒"), "{}", dn.text);
        assert!(parse_signal("", &json!({ "state": "wait", "text": "t" }), 0).is_none());
    }
}
