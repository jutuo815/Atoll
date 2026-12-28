// Agent 多会话内存状态库 + 岛内审批挂起通道 + 完成历史环形缓冲
//
// 取代旧版「每个 App 覆写单个 JSON 文件」的做法：
//   · 按 (app, session_id) 独立维护状态，多终端/多窗口并发互不覆盖；
//   · 支持岛内零焦点直批（PendingApproval + SyncSender<ApprovalDecision>）；
//   · 保留最近 10 条 done/err 完成历史，避免长任务结束一闪而过；
//   · 向下兼容未传 session_id 的旧协议（自动落入 "default"）。
//
// v3 统一状态机：全来源信号先过置信度仲裁 + 滞回防抖，再写入会话；
// 落盘改为 2 秒节流异步守护线程，高频 Hook 不再每次同步刷盘占写锁。

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock, RwLock};
use std::thread;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const DEFAULT_TTL_SECS: u64 = 300;
pub const MAX_HISTORY: usize = 10;

// ── 全来源置信度常量（契约 §2.3）─────────────────────────────────────────────
// 数值越大越权威：低置信信号不得覆盖更高置信度的活跃状态。
// 常量表是契约的一部分：各探针层按名字取用，未取用的（Hook / Watch / IO / Title / Process）
// 仍要留着，否则调用方只能写魔法数字。
#[allow(dead_code)]
pub const CONF_HOOK: u8 = 100;
#[allow(dead_code)]
pub const CONF_WEB: u8 = 90;
pub const CONF_DB: u8 = 80;
pub const CONF_UIA: u8 = 70;
#[allow(dead_code)]
pub const CONF_WATCH: u8 = 60;
#[allow(dead_code)]
pub const CONF_IO: u8 = 50;
#[allow(dead_code)]
pub const CONF_TITLE: u8 = 40;
#[allow(dead_code)]
pub const CONF_PROCESS: u8 = 10;

/// 滞回窗口：≥80 高置信立即切换；<80 低置信进入需连续确认 1.5s、退出需连续 3s 静默。
const ENTER_MS: i64 = 1_500;
const EXIT_MS: i64 = 3_000;
/// 运行 ≥3s 才归档进历史（避免一闪而过的短任务刷历史）。
const ARCHIVE_MIN_MS: i64 = 3_000;

/// 单条会话的实时状态快照
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionRecord {
    pub app: String,
    pub session_id: String,
    /// wait_approval | wait_input | err | run | thinking | compacting | done | idle
    pub state: String,
    pub text: String,
    pub tool_name: Option<String>,
    pub tool_preview: Option<String>,
    pub cwd: Option<String>,
    pub project: Option<String>,
    pub branch: Option<String>,
    pub subagent_count: u16,
    pub started_at: Option<i64>,
    pub duration_ms: Option<u64>,
    pub pid: Option<u32>,
    /// 外部 /signal 上报的图标线索（exe 路径 / data URL 的 JSON 对象字符串）；
    /// Option 字段反序列化旧落盘 JSON 时自动缺省为 None，向后兼容。
    pub icon_hint: Option<String>,
    pub need_id: String,
    pub approval_id: Option<String>,
    pub danger: bool,
    /// hook | signal | file
    pub source: String,
    pub updated_at: i64,
    pub ttl_secs: u64,
}

impl SessionRecord {
    pub fn age_secs(&self, now_ms: i64) -> u64 {
        (now_ms.saturating_sub(self.updated_at).max(0) / 1000) as u64
    }

    pub fn is_expired(&self, now_ms: i64) -> bool {
        self.age_secs(now_ms) > self.ttl_secs
    }

    /// 归一化为前端/仲裁用的粗状态：wait | err | run | idle
    pub fn coarse_state(&self) -> &'static str {
        match self.state.as_str() {
            "wait" | "wait_approval" | "wait_input" => "wait",
            "err" => "err",
            "run" | "thinking" | "compacting" => "run",
            _ => "idle",
        }
    }
}

/// 最近完成 / 报错历史记录
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryItem {
    pub app: String,
    pub project: Option<String>,
    pub state: String, // "done" | "err"
    pub text: String,
    pub duration_ms: Option<u64>,
    pub finished_at: i64,
}

/// 后端会话级通知事件（跨所有探针层统一派发，供前端播报语音 / 提示音）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NotifyEvent {
    /// "wait" | "done" | "error"
    pub kind: String,
    pub app: String,
    pub session_id: String,
    pub text: String,
    pub duration_ms: Option<u64>,
    /// 是否由显式终态（Hook Stop / DB FINISH / Web SSE 结束）触发
    pub explicit_done: bool,
    pub at_ms: i64,
}

type NotifyCb = std::sync::Arc<dyn Fn(NotifyEvent) + Send + Sync>;

fn on_notify_slot() -> &'static Mutex<Option<NotifyCb>> {
    static CB: OnceLock<Mutex<Option<NotifyCb>>> = OnceLock::new();
    CB.get_or_init(|| Mutex::new(None))
}

/// 注册会话级通知回调（由 main.rs 接入，向前端广播 `atoll://agent-notify`）
pub fn set_on_notify(cb: NotifyCb) {
    if let Ok(mut g) = on_notify_slot().lock() {
        *g = Some(cb);
    }
}

fn should_emit_notify(dedup_key: &str, now_ms: i64) -> bool {
    static DEDUP: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    let map = DEDUP.get_or_init(|| Mutex::new(HashMap::new()));
    let Ok(mut g) = map.lock() else {
        return true;
    };
    if let Some(&prev) = g.get(dedup_key) {
        if now_ms.saturating_sub(prev) < 15_000 {
            return false;
        }
    }
    g.insert(dedup_key.to_string(), now_ms);
    if g.len() > 128 {
        g.retain(|_, &mut ts| now_ms.saturating_sub(ts) < 60_000);
    }
    true
}

fn fire_notify(ev: NotifyEvent, dedup_key: &str) {
    if !should_emit_notify(dedup_key, ev.at_ms) {
        return;
    }
    if let Some(cb) = on_notify_slot().lock().ok().and_then(|g| g.clone()) {
        cb(ev);
    }
}

/// 岛内审批决策
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    Allow,
    Deny(Option<String>),
    /// 交还给原终端弹窗（点击「去窗口」或超时）
    Fallback,
}

struct PendingApproval {
    app: String,
    session_id: String,
    tx: SyncSender<ApprovalDecision>,
    tool_name: String,
    /// 审批信号来源（仅显式实证信号允许触发岛内审批按钮）
    evidence: String,
}

/// 允许触发岛内审批的显式信号源：仅原生 hook / 桥接上报的实证事件。
/// 窗口标题、UIA、进程推断等推测状态一律不得进入此白名单。
pub const APPROVAL_EVIDENCE_SOURCES: &[&str] = &["hook", "bridge"];

pub fn approval_evidence_allowed(source: &str) -> bool {
    APPROVAL_EVIDENCE_SOURCES
        .iter()
        .any(|s| s.eq_ignore_ascii_case(source.trim()))
}

pub fn approval_audit_path() -> std::path::PathBuf {
    crate::engine::paths::data_dir().join("approval-audit.jsonl")
}

/// 审批审计日志（本地 JSONL，追加写）：请求 / 允许 / 拒绝 / 交还 / 取消 全留痕。
fn append_approval_audit(rec: Value) {
    use std::io::Write;
    let path = approval_audit_path();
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
}

#[derive(Default)]
struct InnerStore {
    sessions: HashMap<(String, String), SessionRecord>,
    history: VecDeque<HistoryItem>,
    seq: u64,
    /// 脏标记：有未落盘变更时置位，守护线程/flush_now 负责写盘后清零。
    dirty: bool,
    /// 上一次落盘时间（毫秒），用于 2s 节流防抖。
    last_persist: i64,
}

/// 落盘 DTO：会话 + 完成历史 + 序号。审批通道（SyncSender）不可序列化，仅留内存。
#[derive(Default, Serialize, Deserialize)]
struct Persisted {
    sessions: Vec<SessionRecord>,
    history: Vec<HistoryItem>,
    seq: u64,
}

fn override_lock() -> &'static Mutex<Option<PathBuf>> {
    static O: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    O.get_or_init(|| Mutex::new(None))
}

#[cfg(test)]
thread_local! {
    /// 测试用落盘路径覆盖（**线程局部**）。
    ///
    /// 为什么不用全局锁：会话库是全局单例，但测试并行跑，谁先 `set_store_path` 谁的路径就被
    /// 后续所有测试共用——节流落盘后 flush 的时机变宽，跨测试串路径会直接写丢断言。
    /// 线程局部让每个测试各自写自己的临时文件。
    static TEST_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// 持久化文件路径：`%APPDATA%\atoll\agent_store.json`。测试可经 `set_store_path` 注入临时目录。
fn store_path() -> PathBuf {
    #[cfg(test)]
    if let Some(p) = TEST_PATH.with(|c| c.borrow().clone()) {
        return p;
    }
    if let Ok(g) = override_lock().lock() {
        if let Some(p) = g.as_ref() {
            return p.clone();
        }
    }
    crate::engine::paths::data_dir().join("agent_store.json")
}

#[cfg(test)]
fn set_store_path(path: Option<&Path>) {
    TEST_PATH.with(|c| *c.borrow_mut() = path.map(|p| p.to_path_buf()));
    if let Ok(mut g) = override_lock().lock() {
        *g = path.map(|p| p.to_path_buf());
    }
}

fn load_from(path: &Path) -> Persisted {
    let Ok(text) = fs::read_to_string(path) else {
        return Persisted::default();
    };
    match serde_json::from_str::<Persisted>(&text) {
        Ok(p) => p,
        Err(_) => {
            // 损坏的快照不阻塞启动：挪到 .broken 留痕，按空库重启。
            let broken = path.with_extension("json.broken");
            let _ = fs::rename(path, &broken);
            Persisted::default()
        }
    }
}

fn persist_to(path: &Path, g: &InnerStore) -> Result<(), String> {
    let persisted = Persisted {
        sessions: g.sessions.values().cloned().collect(),
        history: g.history.iter().cloned().collect(),
        seq: g.seq,
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let text = serde_json::to_string_pretty(&persisted).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| format!("写入快照失败：{e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("落盘快照失败：{e}"))?;
    Ok(())
}

fn store_lock() -> &'static RwLock<InnerStore> {
    static STORE: OnceLock<RwLock<InnerStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let p = load_from(&store_path());
        let sessions = p
            .sessions
            .into_iter()
            .map(|r| ((r.app.clone(), r.session_id.clone()), r))
            .collect();
        RwLock::new(InnerStore {
            sessions,
            history: VecDeque::from(p.history),
            seq: p.seq,
            dirty: false,
            last_persist: 0,
        })
    })
}

fn approvals_lock() -> &'static Mutex<HashMap<String, PendingApproval>> {
    static MAP: OnceLock<Mutex<HashMap<String, PendingApproval>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

// ── 节流落盘守护线程 ────────────────────────────────────────────────────────

/// 标记会话库有未落盘变更（不立刻写盘，交给守护线程防抖）。
///
/// ⚠️ **只能在没有持有 `store_lock()` 写守卫时调用**：`std::sync::RwLock` 不可重入，
/// 已持有写守卫再 `write()` 会自死锁（曾导致整批会话测试挂死）。
/// 会话写路径（`upsert_session` / `end_session` / `bump_subagent` / 审批）已经拿着守卫，
/// 一律直接 `g.dirty = true;`，不要走这里。
#[allow(dead_code)]
fn mark_dirty() {
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.dirty = true;
}

/// 节流落盘主循环：1s 一拍，脏数据至少隔 2s 才原子写一次；线程只做落盘，不 panic 主进程。
/// 测试里不跑后台落盘：会话落盘由 `flush_now()` 显式验证，
/// 而且守护线程没有测试的临时路径覆盖，绝不能去写用户真实的 agent_store.json。
#[cfg(test)]
fn persist_loop() {}

#[cfg(not(test))]
fn persist_loop() {
    // 守护线程：1s 一拍，脏数据至少隔 2s 才写一次。
    const PERSIST_TICK_MS: u64 = 1_000;
    const PERSIST_INTERVAL_MS: i64 = 2_000;
    loop {
        thread::sleep(std::time::Duration::from_millis(PERSIST_TICK_MS));
        let now = crate::engine::clock::unix_ms();
        let mut g = match store_lock().write() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if g.dirty && now.saturating_sub(g.last_persist) >= PERSIST_INTERVAL_MS {
            // 仅落盘成功才清脏标记；失败保留脏标记，下一拍重试，不在这里抛错打断后台线程。
            match persist_to(&store_path(), &g) {
                Ok(()) => {
                    g.dirty = false;
                    g.last_persist = now;
                }
                Err(e) => {
                    crate::log_line(&format!("[agent-store] 落盘失败，保留脏标记下一拍重试：{e}"));
                }
            }
        }
    }
}

/// 启动 2 秒节流防抖落盘守护线程（幂等：重复调用不会重复起线程）。
pub fn start_persist_worker() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = thread::Builder::new()
            .name("atoll-agent-store-persist".into())
            .spawn(persist_loop);
    });
}

/// 立即落盘（进程优雅退出 / 测试 / 强刷盘用）。
pub fn flush_now() {
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if g.dirty {
        // 仅落盘成功才清脏标记；失败保留脏标记，避免内存状态被误判为已落盘。
        match persist_to(&store_path(), &g) {
            Ok(()) => {
                g.dirty = false;
                g.last_persist = crate::engine::clock::unix_ms();
            }
            Err(e) => {
                crate::log_line(&format!("[agent-store] 即时落盘失败：{e}"));
            }
        }
    }
}

// ── 统一状态机：置信度仲裁 + 滞回防抖 ──────────────────────────────────────

/// 全来源归一化信号（Hook / Web / DB / UIA / Watch / IO / Title / Process）。
#[derive(Clone, Debug)]
pub struct SignalEvent {
    pub app: String,
    /// 空 → "probe"
    pub session_id: String,
    /// "hook" | "web" | "db" | "uia" | "watch" | "io_stream" | "title"
    pub source: &'static str,
    pub confidence: u8,
    /// 归一化后的 8 细态：thinking|run|wait_approval|wait_input|compacting|done|err|idle
    pub state: String,
    pub text: String,
    pub pid: Option<u32>,
    pub now_ms: i64,
}

/// 每个会话的仲裁记忆：当前承诺态的置信度、低置信候选与确认窗口、最后活跃时刻。
#[derive(Clone, Debug, Default)]
struct ArbState {
    confidence: u8,
    pending_target: Option<&'static str>,
    pending_since: i64,
    last_active_seen: i64,
}

fn arb_lock() -> &'static Mutex<HashMap<(String, String), ArbState>> {
    static MAP: OnceLock<Mutex<HashMap<(String, String), ArbState>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 活跃态集合：进入/退出计时与历史归档都按这套口径判断。
fn is_active(state: &str) -> bool {
    matches!(
        state,
        "run" | "thinking" | "compacting" | "wait_approval" | "wait_input"
    )
}

/// 仲裁出本信号应承诺的状态。
///
/// 规则（契约 §2.3）：
///   · 高置信（≥80，Hook/Web/DB）立即切换；
///   · 低置信（<80）进入需连续确认 1.5s，退出需连续 3s 静默；
///   · 低置信信号不得覆盖更高置信度的活跃状态。
fn decide_state(
    prev: &Option<SessionRecord>,
    arb: &mut ArbState,
    desired: &'static str,
    confidence: u8,
    now: i64,
) -> String {
    let committed = prev
        .as_ref()
        .map(|p| p.state.as_str())
        .unwrap_or("idle")
        .to_string();
    let prev_active = prev.as_ref().map(|p| is_active(&p.state)).unwrap_or(false);

    // 高置信活跃态不会被低置信信号顶掉（例如 Hook 的 run 不被 IO 脉冲的 idle 覆盖）。
    if prev_active && arb.confidence > confidence {
        return committed;
    }

    // 高置信来源立即切换，不进滞回窗口。
    if confidence >= CONF_DB {
        arb.pending_target = None;
        return desired.to_string();
    }

    if desired == committed {
        arb.pending_target = None;
        return committed;
    }

    if desired == "idle" {
        // 退出需连续 3s 静默：从最后一次活跃信号时刻算起，窗口内保持原态。
        if now.saturating_sub(arb.last_active_seen) >= EXIT_MS {
            arb.pending_target = None;
            return "idle".to_string();
        }
        return committed;
    }

    // 进入非活跃态需连续确认 1.5s（1s 采样即 2 次命中），窗口内反复命中才提交。
    match arb.pending_target {
        Some(t) if t == desired => {
            if now.saturating_sub(arb.pending_since) >= ENTER_MS {
                arb.pending_target = None;
                return desired.to_string();
            }
            committed
        }
        _ => {
            arb.pending_target = Some(desired);
            arb.pending_since = now;
            committed
        }
    }
}

/// 全来源统一入口：置信度仲裁 + 滞回防抖 + 自动计时 + 终态归档历史。
pub fn ingest_signal(ev: SignalEvent) {
    let now = if ev.now_ms > 0 {
        ev.now_ms
    } else {
        crate::engine::clock::unix_ms()
    };
    let sid = ev.session_id.trim().to_string();
    // 契约：session_id 为空 → "probe"（旧协议缺省才落 "default"，见 upsert_session）。
    let sid = if sid.is_empty() {
        "probe".to_string()
    } else {
        sid
    };
    let Some(norm) = normalize_state(&ev.state) else {
        return;
    };
    let key = (ev.app.clone(), sid.clone());

    let prev = store_lock()
        .read()
        .ok()
        .and_then(|g| g.sessions.get(&key).cloned());
    let mut arb = arb_lock()
        .lock()
        .ok()
        .map(|mut m| m.remove(&key).unwrap_or_default())
        .unwrap_or_default();
    // 进程重启后从磁盘恢复的活跃会话：用 prev.updated_at 补齐 last_active_seen，避免永远卡在 run
    if arb.last_active_seen == 0 {
        if let Some(ref p) = prev {
            if is_active(&p.state) {
                arb.last_active_seen = p.updated_at;
            }
        }
    }

    let committed = decide_state(&prev, &mut arb, norm, ev.confidence, now);
    // 退出滞回窗口内仍保持旧活跃态时，保留旧文案，避免显示成「正在生成 · 本轮完成」
    let text = if norm == "idle" && is_active(&committed) {
        prev.as_ref()
            .map(|p| p.text.clone())
            .unwrap_or_else(|| ev.text.clone())
    } else {
        ev.text.clone()
    };

    let rec = SessionRecord {
        app: ev.app.clone(),
        session_id: sid,
        state: committed.to_string(),
        text,
        tool_name: None,
        tool_preview: None,
        cwd: None,
        project: None,
        branch: None,
        subagent_count: 0,
        started_at: None,
        duration_ms: None,
        pid: ev.pid,
        icon_hint: None,
        need_id: String::new(),
        approval_id: None,
        danger: false,
        source: ev.source.to_string(),
        updated_at: now,
        ttl_secs: DEFAULT_TTL_SECS,
    };
    upsert_session(rec);

    arb.confidence = ev.confidence;
    // 仅在「输入信号本身是活跃态」时刷新 last_active_seen；
    // 否则 2.5s 轮询发送 idle 时会反复重置计时器，导致永远跨不过 3s 退出滞回窗！
    if is_active(norm) {
        arb.last_active_seen = now;
    }
    if let Ok(mut m) = arb_lock().lock() {
        m.insert(key, arb);
    }
}

/// 从工作目录提取简短项目名（末级目录名）
pub fn project_from_cwd(cwd: &str) -> Option<String> {
    let trimmed = cwd.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let name = Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())?;
    Some(name)
}

/// 极速读取 Git 当前分支（直接读 `.git/HEAD`，不 spawn `git.exe`，最多向上查 5 层）
pub fn read_git_branch(cwd: &str) -> Option<String> {
    let mut cur = Path::new(cwd.trim());
    for _ in 0..5 {
        let git_path = cur.join(".git");
        let head_path = if git_path.is_dir() {
            Some(git_path.join("HEAD"))
        } else if git_path.is_file() {
            // worktree / 旧版: `gitdir: ...`
            std::fs::read_to_string(&git_path)
                .ok()
                .and_then(|s| s.strip_prefix("gitdir:").map(|r| r.trim().to_string()))
                .map(|rel| {
                    let p = Path::new(&rel);
                    if p.is_absolute() {
                        p.join("HEAD")
                    } else {
                        cur.join(p).join("HEAD")
                    }
                })
        } else {
            None
        };
        if let Some(hp) = head_path {
            if let Ok(content) = std::fs::read_to_string(&hp) {
                let line = content.trim();
                if let Some(branch) = line.strip_prefix("ref: refs/heads/") {
                    let b = branch.trim();
                    if !b.is_empty() {
                        return Some(b.to_string());
                    }
                } else if line.len() >= 7 {
                    return Some(line[..7].to_string());
                }
            }
            return None;
        }
        cur = cur.parent()?;
    }
    None
}

/// 高危命令识别：命中时岛内审批卡片高亮红色警示
pub fn is_dangerous_command(tool_name: &str, preview: &str) -> bool {
    let p = preview.to_ascii_lowercase();
    let t = tool_name.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "rm -rf", "rm -fr", "rm -r ", "del /s", "del /f", "rd /s", "rmdir /s",
        "remove-item", "format ", "diskpart", "git push --force", "git push -f",
        "git reset --hard", "git clean -fd", "drop table", "drop database", "truncate table",
        "shutdown", "reg delete", "chmod -r 777", "mkfs.", "dd if=",
    ];
    if PATTERNS.iter().any(|pat| p.contains(pat)) {
        return true;
    }
    if t.contains("delete") || t.contains("destroy") {
        return true;
    }
    false
}

/// 归一化原始状态字符串
pub fn normalize_state(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "wait_approval" | "approval" | "approve" | "permission" => Some("wait_approval"),
        "wait" | "waiting" | "need" | "ask" | "wait_input" => Some("wait_input"),
        "thinking" | "think" | "planning" | "plan" => Some("thinking"),
        "compacting" | "compact" => Some("compacting"),
        "run" | "running" | "busy" | "tool" => Some("run"),
        "err" | "error" | "failed" | "fail" => Some("err"),
        "done" | "complete" | "completed" | "finish" | "finished" => Some("done"),
        "idle" => Some("idle"),
        _ => None,
    }
}

/// 写入或更新一条会话状态（签名与既有语义不变；落盘改为节流，不再每次同步刷盘）。
pub fn upsert_session(mut rec: SessionRecord) {
    let now = if rec.updated_at > 0 {
        rec.updated_at
    } else {
        crate::engine::clock::unix_ms()
    };
    rec.updated_at = now;
    if rec.session_id.trim().is_empty() {
        rec.session_id = "default".into();
    }
    if rec.project.is_none() {
        if let Some(ref cwd) = rec.cwd {
            rec.project = project_from_cwd(cwd);
        }
    }
    if rec.branch.is_none() {
        if let Some(ref cwd) = rec.cwd {
            rec.branch = read_git_branch(cwd);
        }
    }
    if rec.ttl_secs == 0 {
        rec.ttl_secs = DEFAULT_TTL_SECS;
    }

    let key = (rec.app.clone(), rec.session_id.clone());
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };

    let prev = g.sessions.get(&key).cloned();
    if let Some(ref p) = prev {
        // 同一轮干活期间保留最早的 started_at，让实时计时连续不归零
        if rec.started_at.is_none()
            && is_active(&rec.state)
            && is_active(&p.state)
        {
            rec.started_at = p.started_at;
        }
        // 继承项目 / 分支 / pid / 子 Agent 数
        if rec.cwd.is_none() {
            rec.cwd = p.cwd.clone();
        }
        if rec.project.is_none() {
            rec.project = p.project.clone();
        }
        if rec.branch.is_none() {
            rec.branch = p.branch.clone();
        }
        if rec.pid.is_none() {
            rec.pid = p.pid;
        }
        if rec.subagent_count == 0 && rec.coarse_state() == "run" {
            rec.subagent_count = p.subagent_count;
        }
        // 完成/报错时自动计算耗时
        if matches!(rec.state.as_str(), "done" | "err") && rec.duration_ms.is_none() {
            if let Some(st) = rec.started_at.or(p.started_at) {
                if now > st {
                    rec.duration_ms = Some((now - st) as u64);
                }
            }
        }

        // 终态归档：本轮从活跃态退出（→ idle / done / err）且持续 ≥3s，
        // 自动写一条 done 进历史（带 duration_ms），避免长任务结束一闪而过。
        let leaving = is_active(&p.state)
            && matches!(rec.state.as_str(), "idle" | "done" | "err");
        if leaving {
            let started = rec.started_at.or(p.started_at);
            if let Some(st) = started {
                let elapsed = now.saturating_sub(st) as u64;
                if elapsed >= ARCHIVE_MIN_MS as u64 {
                    let item = HistoryItem {
                        app: rec.app.clone(),
                        project: rec.project.clone(),
                        state: if rec.state == "err" { "err" } else { "done" }.into(),
                        text: if rec.text.is_empty() {
                            if rec.state == "err" {
                                "出错了".into()
                            } else {
                                "本轮完成".into()
                            }
                        } else {
                            rec.text.clone()
                        },
                        duration_ms: Some(elapsed),
                        finished_at: now,
                    };
                    g.history.push_front(item);
                    while g.history.len() > MAX_HISTORY {
                        g.history.pop_back();
                    }
                }
            }
        }
    }

    // 刚开始运行且没有 started_at 时补当前时间（自动计时）
    if is_active(&rec.state) && rec.started_at.is_none() {
        rec.started_at = Some(now);
    }

    // 终态记入最近历史（避免重复写入同一条）
    if matches!(rec.state.as_str(), "done" | "err") {
        let should_push = match prev.as_ref() {
            Some(p) => p.state != rec.state || p.text != rec.text || now - p.updated_at > 5_000,
            None => true,
        };
        if should_push {
            let item = HistoryItem {
                app: rec.app.clone(),
                project: rec.project.clone(),
                state: rec.state.clone(),
                text: if rec.text.is_empty() {
                    if rec.state == "err" {
                        "出错了".into()
                    } else {
                        "本轮完成".into()
                    }
                } else {
                    rec.text.clone()
                },
                duration_ms: rec.duration_ms,
                finished_at: now,
            };
            g.history.push_front(item);
            while g.history.len() > MAX_HISTORY {
                g.history.pop_back();
            }
        }
        // 终态清零子 Agent 计数
        rec.subagent_count = 0;
    }

    let mut pending_notify: Option<(NotifyEvent, String)> = None;

    // 1. 进入等待审批 / 等待输入
    if rec.coarse_state() == "wait" {
        let changed = match prev.as_ref() {
            Some(p) => {
                p.coarse_state() != "wait"
                    || (!rec.need_id.is_empty() && p.need_id != rec.need_id)
                    || (rec.need_id.is_empty() && p.text != rec.text)
            }
            None => true,
        };
        if changed {
            let dk = format!(
                "wait:{}:{}:{}",
                rec.app,
                rec.session_id,
                if rec.need_id.is_empty() { &rec.text } else { &rec.need_id }
            );
            pending_notify = Some((
                NotifyEvent {
                    kind: "wait".into(),
                    app: rec.app.clone(),
                    session_id: rec.session_id.clone(),
                    text: rec.text.clone(),
                    duration_ms: None,
                    explicit_done: false,
                    at_ms: now,
                },
                dk,
            ));
        }
    } else if rec.state == "err" {
        // 2. 进入出错
        let changed = match prev.as_ref() {
            Some(p) => p.state != "err" || p.text != rec.text,
            None => true,
        };
        if changed {
            let dk = format!("err:{}:{}:{}", rec.app, rec.session_id, rec.text);
            pending_notify = Some((
                NotifyEvent {
                    kind: "error".into(),
                    app: rec.app.clone(),
                    session_id: rec.session_id.clone(),
                    text: rec.text.clone(),
                    duration_ms: rec.duration_ms,
                    explicit_done: false,
                    at_ms: now,
                },
                dk,
            ));
        }
    } else if rec.state == "done" {
        // 3. 显式完成（Hook Stop / DB FINISH / Web SSE 结束）
        let changed = match prev.as_ref() {
            Some(p) => p.state != "done" || p.text != rec.text || now - p.updated_at > 5_000,
            None => false,
        };
        if changed {
            let dk = format!("done:{}:{}:{}", rec.app, rec.session_id, rec.text);
            pending_notify = Some((
                NotifyEvent {
                    kind: "done".into(),
                    app: rec.app.clone(),
                    session_id: rec.session_id.clone(),
                    text: rec.text.clone(),
                    duration_ms: rec.duration_ms,
                    explicit_done: true,
                    at_ms: now,
                },
                dk,
            ));
        }
    } else if rec.state == "idle" {
        // 4. 活跃态退出到空闲（UIA / IO 脉冲如豆包、Muse、DeepSeek 桌面端生成结束）
        if let Some(ref p) = prev {
            if matches!(p.state.as_str(), "run" | "thinking" | "compacting") {
                if let Some(st) = rec.started_at.or(p.started_at) {
                    let elapsed = now.saturating_sub(st) as u64;
                    if elapsed >= ARCHIVE_MIN_MS as u64 {
                        let dk = format!("done:{}:{}:{}", rec.app, rec.session_id, st);
                        pending_notify = Some((
                            NotifyEvent {
                                kind: "done".into(),
                                app: rec.app.clone(),
                                session_id: rec.session_id.clone(),
                                text: rec.text.clone(),
                                duration_ms: Some(elapsed),
                                explicit_done: false,
                                at_ms: now,
                            },
                            dk,
                        ));
                    }
                }
            }
        }
    }

    g.sessions.insert(key, rec);
    g.dirty = true;
    drop(g);

    if let Some((ev, dk)) = pending_notify {
        fire_notify(ev, &dk);
    }
}

/// 结束并移除某条会话（SessionEnd）
pub fn end_session(app: &str, session_id: &str) {
    let sid = if session_id.trim().is_empty() {
        "default"
    } else {
        session_id.trim()
    };
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.sessions.remove(&(app.to_string(), sid.to_string()));
    g.dirty = true;
}

/// 调整某会话的子 Agent 并发数（SubagentStart +1 / SubagentStop -1）
pub fn bump_subagent(app: &str, session_id: &str, delta: i32) {
    let sid = if session_id.trim().is_empty() {
        "default"
    } else {
        session_id.trim()
    };
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let key = (app.to_string(), sid.to_string());
    if let Some(rec) = g.sessions.get_mut(&key) {
        let next = (rec.subagent_count as i32 + delta).clamp(0, 99) as u16;
        rec.subagent_count = next;
        rec.updated_at = crate::engine::clock::unix_ms();
    }
    g.dirty = true;
}

/// 登记一个挂起的岛内审批请求，返回 `(approval_id, Receiver<ApprovalDecision>)`
/// `evidence_source` 必须是显式实证信号（hook / bridge），推断来源将被拒绝并降级为普通等待输入。
pub fn register_approval(
    app: &str,
    session_id: &str,
    tool_name: &str,
    tool_preview: &str,
    cwd: Option<String>,
    pid: Option<u32>,
    evidence_source: &str,
) -> (String, Receiver<ApprovalDecision>) {
    let now = crate::engine::clock::unix_ms();
    let sid = if session_id.trim().is_empty() {
        "default".to_string()
    } else {
        session_id.trim().to_string()
    };
    let evidence = evidence_source.trim().to_ascii_lowercase();
    let allowed = approval_evidence_allowed(&evidence);
    if !allowed {
        // 非实证信号：只记一条普通等待输入，不产生 approval_id，岛内不会出现审批按钮
        let mut rec = SessionRecord {
            app: app.to_string(),
            session_id: sid.clone(),
            state: "wait_input".into(),
            text: format!("等你确认 · {tool_name}"),
            tool_name: if tool_name.is_empty() { None } else { Some(tool_name.to_string()) },
            tool_preview: if tool_preview.is_empty() {
                None
            } else {
                Some(tool_preview.chars().take(160).collect())
            },
            cwd,
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: None,
            duration_ms: None,
            pid,
            icon_hint: None,
            need_id: String::new(),
            approval_id: None,
            danger: false,
            source: evidence.clone(),
            updated_at: now,
            ttl_secs: 120,
        };
        rec.approval_id = None;
        upsert_session(rec);
        let (_tx, rx) = mpsc::sync_channel(1);
        append_approval_audit(json!({
            "ts": now, "event": "rejected_non_evidence", "app": app, "session_id": sid,
            "tool_name": tool_name, "evidence": evidence,
        }));
        return (String::new(), rx);
    }

    let approval_id = {
        let mut g = match store_lock().write() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        g.seq = g.seq.wrapping_add(1);
        format!("apr_{}_{}", now % 100_000, g.seq)
    };

    let danger = is_dangerous_command(tool_name, tool_preview);
    let text = format!("等你审批 · {tool_name}");

    let (tx, rx) = mpsc::sync_channel(1);
    {
        let mut map = match approvals_lock().lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        map.insert(
            approval_id.clone(),
            PendingApproval {
                app: app.to_string(),
                session_id: sid.clone(),
                tx,
                tool_name: tool_name.to_string(),
                evidence: evidence.clone(),
            },
        );
    }

    append_approval_audit(json!({
        "ts": now, "event": "requested", "approval_id": approval_id, "app": app,
        "session_id": sid, "tool_name": tool_name, "danger": danger,
        "tool_preview": tool_preview.chars().take(120).collect::<String>(),
        "evidence": evidence, "pid": pid,
    }));

    upsert_session(SessionRecord {
        app: app.to_string(),
        session_id: sid,
        state: "wait_approval".into(),
        text,
        tool_name: if tool_name.is_empty() {
            None
        } else {
            Some(tool_name.to_string())
        },
        tool_preview: if tool_preview.is_empty() {
            None
        } else {
            Some(tool_preview.chars().take(160).collect())
        },
        cwd,
        project: None,
        branch: None,
        subagent_count: 0,
        started_at: None,
        duration_ms: None,
        pid,
        icon_hint: None,
        need_id: format!("apr:{approval_id}"),
        approval_id: Some(approval_id.clone()),
        danger,
        source: evidence,
        updated_at: now,
        ttl_secs: 180,
    });

    (approval_id, rx)
}

/// 前端点击「允许 / 拒绝 / 去窗口」时调用，唤醒挂起的 HTTP 审批线程
pub fn resolve_approval(approval_id: &str, decision: ApprovalDecision) -> Result<String, String> {
    let pending = {
        let mut map = match approvals_lock().lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        map.remove(approval_id)
    };

    let Some(p) = pending else {
        return Err("审批请求已超时或已处理".into());
    };

    // 实证信号二次校验：非白名单来源（推断 / 窗口标题猜测等）不允许岛内裁决
    if !approval_evidence_allowed(&p.evidence) {
        append_approval_audit(json!({
            "ts": crate::engine::clock::unix_ms(), "event": "rejected_non_evidence_resolve",
            "approval_id": approval_id, "app": p.app, "session_id": p.session_id,
            "tool_name": p.tool_name, "evidence": p.evidence,
        }));
        return Err("该请求不是显式实证信号，已禁止岛内审批，请到原窗口处理".into());
    }

    let _ = p.tx.send(decision.clone());
    let now = crate::engine::clock::unix_ms();
    let (decision_label, reason) = match &decision {
        ApprovalDecision::Allow => ("allow", None),
        ApprovalDecision::Deny(r) => ("deny", r.clone()),
        ApprovalDecision::Fallback => ("fallback", None),
    };
    append_approval_audit(json!({
        "ts": now, "event": "resolved", "approval_id": approval_id, "app": p.app,
        "session_id": p.session_id, "tool_name": p.tool_name, "decision": decision_label,
        "reason": reason, "evidence": p.evidence,
    }));

    // 同步更新内存会话状态，避免界面继续停留在 wait_approval
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    if let Some(rec) = g.sessions.get_mut(&(p.app.clone(), p.session_id.clone())) {
        if rec.approval_id.as_deref() == Some(approval_id) {
            rec.approval_id = None;
            rec.danger = false;
            match decision {
                ApprovalDecision::Allow => {
                    rec.state = "run".into();
                    rec.text = rec
                        .tool_name
                        .as_deref()
                        .map(|t| format!("已允许 · 正在用 {t}"))
                        .unwrap_or_else(|| "已允许 · 继续执行".into());
                }
                ApprovalDecision::Deny(_) => {
                    rec.state = "thinking".into();
                    rec.text = "已拒绝 · 等待 Agent 调整".into();
                }
                ApprovalDecision::Fallback => {
                    rec.state = "wait_input".into();
                    rec.text = "已切到窗口处理".into();
                }
            }
            rec.updated_at = crate::engine::clock::unix_ms();
        }
    }
    g.dirty = true;

    let label = match decision {
        ApprovalDecision::Allow => "已允许",
        ApprovalDecision::Deny(_) => "已拒绝",
        ApprovalDecision::Fallback => "已交还终端",
    };
    Ok(format!("{} · {}", p.app, label))
}

/// 审批超时或连接断开时清理挂起状态
pub fn cancel_approval(approval_id: &str) {
    let pending = {
        let mut map = match approvals_lock().lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        map.remove(approval_id)
    };
    if let Some(p) = pending {
        append_approval_audit(json!({
            "ts": crate::engine::clock::unix_ms(), "event": "cancelled",
            "approval_id": approval_id, "app": p.app, "session_id": p.session_id,
            "tool_name": p.tool_name, "evidence": p.evidence, "reason": "timeout_or_disconnect",
        }));
        let mut g = match store_lock().write() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if let Some(rec) = g.sessions.get_mut(&(p.app, p.session_id)) {
            if rec.approval_id.as_deref() == Some(approval_id) {
                rec.approval_id = None;
                rec.state = "wait_input".into();
                rec.text = "已交还终端确认".into();
            }
        }
        g.dirty = true;
    }
}

/// 取出当前所有未过期会话（并顺手清理过期的）
pub fn snapshot_sessions(now_ms: i64) -> Vec<SessionRecord> {
    let mut g = match store_lock().write() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.sessions.retain(|_, v| !v.is_expired(now_ms));
    let mut out: Vec<SessionRecord> = g.sessions.values().cloned().collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.updated_at));
    out
}

/// 取出最近完成/报错历史
pub fn snapshot_history() -> Vec<HistoryItem> {
    let g = match store_lock().read() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    g.history.iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn danger_detector_catches_destructive_commands() {
        assert!(is_dangerous_command("Bash", "rm -rf ./build"));
        assert!(is_dangerous_command("Bash", "git push --force origin main"));
        assert!(is_dangerous_command("Bash", "Remove-Item -Recurse -Force C:\\temp"));
        assert!(is_dangerous_command("delete_file", "foo.txt"));
        assert!(!is_dangerous_command("Bash", "cargo test --lib"));
        assert!(!is_dangerous_command("Edit", "src/main.rs"));
    }

    #[test]
    fn project_extracts_last_dir_segment() {
        assert_eq!(project_from_cwd("C:\\WorkXingYao\\Atoll\\"), Some("Atoll".into()));
        assert_eq!(project_from_cwd("/home/dev/my-app"), Some("my-app".into()));
        assert_eq!(project_from_cwd("   "), None);
    }

    #[test]
    fn multi_sessions_do_not_overwrite_each_other() {
        let now = crate::engine::clock::unix_ms();
        upsert_session(SessionRecord {
            app: "TestMultiApp".into(),
            session_id: "s1".into(),
            state: "wait_approval".into(),
            text: "等你审批".into(),
            tool_name: Some("Bash".into()),
            tool_preview: Some("npm test".into()),
            cwd: Some("C:\\repo\\alpha".into()),
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(now - 5000),
            duration_ms: None,
            pid: Some(1001),
            icon_hint: None,
            need_id: "n1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });
        upsert_session(SessionRecord {
            app: "TestMultiApp".into(),
            session_id: "s2".into(),
            state: "done".into(),
            text: "改完了".into(),
            tool_name: None,
            tool_preview: None,
            cwd: Some("C:\\repo\\beta".into()),
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(now - 12000),
            duration_ms: None,
            pid: Some(1002),
            icon_hint: None,
            need_id: "n2".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });

        let list: Vec<_> = snapshot_sessions(now)
            .into_iter()
            .filter(|r| r.app == "TestMultiApp")
            .collect();
        assert_eq!(list.len(), 2, "两个并发会话必须同时保留");
        assert!(list.iter().any(|r| r.session_id == "s1" && r.state == "wait_approval" && r.project.as_deref() == Some("alpha")));
        assert!(list.iter().any(|r| r.session_id == "s2" && r.state == "done" && r.project.as_deref() == Some("beta")));
        end_session("TestMultiApp", "s1");
        end_session("TestMultiApp", "s2");
    }

    #[test]
    fn approval_channel_round_trip() {
        let (aid, rx) = register_approval(
            "TestApproveApp",
            "sess-a",
            "Bash",
            "cargo test",
            Some("C:\\WorkXingYao\\Atoll".into()),
            None,
            "hook",
        );
        let msg = resolve_approval(&aid, ApprovalDecision::Allow).expect("审批应成功");
        assert!(msg.contains("已允许"));
        assert_eq!(rx.recv().unwrap(), ApprovalDecision::Allow);
        end_session("TestApproveApp", "sess-a");
    }

    #[test]
    fn non_evidence_signal_cannot_create_inline_approval() {
        let (aid, _rx) = register_approval(
            "TestInferApp",
            "sess-infer",
            "Bash",
            "rm -rf /",
            None,
            None,
            "uia",
        );
        assert!(aid.is_empty(), "推断来源不得生成 approval_id");
        let list: Vec<_> = snapshot_sessions(crate::engine::clock::unix_ms())
            .into_iter()
            .filter(|r| r.app == "TestInferApp")
            .collect();
        assert_eq!(list.len(), 1);
        assert!(list[0].approval_id.is_none());
        assert_eq!(list[0].state, "wait_input");
        end_session("TestInferApp", "sess-infer");
    }

    /// 三个改写全局 store 路径的测试共用一把锁：否则 cargo test 并行时会互相覆盖路径，
    /// 导致 flush_now 后 path.exists() 偶发失败（基线已存在的 flaky）。
    static STORE_PATH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn persisted_sessions_history_round_trip() {
        let _guard = STORE_PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("atoll-agent-store-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent_store.json");
        set_store_path(Some(&path));

        let now = crate::engine::clock::unix_ms();
        upsert_session(SessionRecord {
            app: "RtApp".into(),
            session_id: "s1".into(),
            state: "run".into(),
            text: "正在改登录页".into(),
            tool_name: Some("Bash".into()),
            tool_preview: Some("cargo test".into()),
            cwd: Some("C:\\repo\\rt".into()),
            project: None,
            branch: None,
            subagent_count: 2,
            started_at: Some(now - 5000),
            duration_ms: None,
            pid: Some(2001),
            icon_hint: None,
            need_id: "rt1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });
        // 终态进历史
        upsert_session(SessionRecord {
            app: "RtApp".into(),
            session_id: "s1".into(),
            state: "done".into(),
            text: "改完了".into(),
            tool_name: None,
            tool_preview: None,
            cwd: Some("C:\\repo\\rt".into()),
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(now - 12000),
            duration_ms: None,
            pid: Some(2001),
            icon_hint: None,
            need_id: "rt1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });
        // 节流模式下 upsert 不立刻刷盘，显式 flush 后再读快照验证落盘内容。
        flush_now();

        let loaded = load_from(&path);
        let rt = loaded
            .sessions
            .iter()
            .find(|r| r.app == "RtApp")
            .expect("RtApp 会话必须落盘");
        assert_eq!(rt.subagent_count, 0);
        assert!(
            loaded.history.iter().any(|h| h.app == "RtApp" && h.state == "done"),
            "终态必须进历史并落盘"
        );
        assert!(loaded.seq > 0);

        set_store_path(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_snapshot_falls_back_to_broken() {
        let dir = std::env::temp_dir().join(format!("atoll-agent-store-broken-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent_store.json");
        fs::write(&path, "{not valid json").unwrap();

        let loaded = load_from(&path);
        assert!(loaded.sessions.is_empty());
        assert!(loaded.history.is_empty());
        assert!(
            path.with_extension("json.broken").is_file(),
            "损坏快照应挪到 .broken 留痕"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    // ── v3 状态机新单测 ──────────────────────────────────────────────────────

    #[test]
    fn confidence_constants_match_contract() {
        assert_eq!(CONF_HOOK, 100);
        assert_eq!(CONF_WEB, 90);
        assert_eq!(CONF_DB, 80);
        assert_eq!(CONF_UIA, 70);
        assert_eq!(CONF_WATCH, 60);
        assert_eq!(CONF_IO, 50);
        assert_eq!(CONF_TITLE, 40);
        assert_eq!(CONF_PROCESS, 10);
    }

    #[test]
    fn high_confidence_signal_switches_immediately() {
        let now = crate::engine::clock::unix_ms();
        ingest_signal(SignalEvent {
            app: "ArbHigh1".into(),
            session_id: "".into(),
            source: "hook",
            confidence: CONF_HOOK,
            state: "run".into(),
            text: "正在生成".into(),
            pid: None,
            now_ms: now,
        });
        let rec = snapshot_sessions(now)
            .into_iter()
            .find(|r| r.app == "ArbHigh1")
            .expect("高置信信号必须落会话");
        assert_eq!(rec.state, "run");
        assert!(rec.started_at.is_some(), "进入活跃态必须自动补 started_at");
        end_session("ArbHigh1", "probe");
    }

    #[test]
    fn low_confidence_cannot_override_active_hook_state() {
        let now = crate::engine::clock::unix_ms();
        // Hook 高置信先上 run
        ingest_signal(SignalEvent {
            app: "ArbBlock1".into(),
            session_id: "".into(),
            source: "hook",
            confidence: CONF_HOOK,
            state: "run".into(),
            text: "正在生成".into(),
            pid: None,
            now_ms: now,
        });
        // IO 低置信 idle 信号不得把 Hook 的 run 顶掉
        ingest_signal(SignalEvent {
            app: "ArbBlock1".into(),
            session_id: "".into(),
            source: "io_stream",
            confidence: CONF_IO,
            state: "idle".into(),
            text: "空闲".into(),
            pid: None,
            now_ms: now + 100,
        });
        let rec = snapshot_sessions(now + 100)
            .into_iter()
            .find(|r| r.app == "ArbBlock1")
            .expect("会话必须保留");
        assert_eq!(rec.state, "run", "低置信 idle 不得覆盖高置信活跃态");
        end_session("ArbBlock1", "probe");
    }

    #[test]
    fn low_confidence_entry_requires_confirmation_window() {
        let now = crate::engine::clock::unix_ms();
        // 第一次低置信 run：仍停在 idle（确认窗口未达标）
        ingest_signal(SignalEvent {
            app: "ArbEntry1".into(),
            session_id: "".into(),
            source: "io_stream",
            confidence: CONF_IO,
            state: "run".into(),
            text: "生成中".into(),
            pid: None,
            now_ms: now,
        });
        let rec = snapshot_sessions(now)
            .into_iter()
            .find(|r| r.app == "ArbEntry1")
            .expect("会话必须保留");
        assert_eq!(rec.state, "idle", "单次低置信命中不能直接进入活跃态");

        // 1.6s 后再次命中：进入确认窗口达标 → run
        ingest_signal(SignalEvent {
            app: "ArbEntry1".into(),
            session_id: "".into(),
            source: "io_stream",
            confidence: CONF_IO,
            state: "run".into(),
            text: "生成中".into(),
            pid: None,
            now_ms: now + 1_600,
        });
        let rec = snapshot_sessions(now + 1_600)
            .into_iter()
            .find(|r| r.app == "ArbEntry1")
            .expect("会话必须保留");
        assert_eq!(rec.state, "run", "连续确认达标后应进入活跃态");
        end_session("ArbEntry1", "probe");
    }

    #[test]
    fn low_confidence_exit_needs_continuous_silence() {
        let now = crate::engine::clock::unix_ms();
        // 先两次低置信命中进入 run（last_active = now + 1600）
        ingest_signal(SignalEvent {
            app: "ArbExit1".into(),
            session_id: "".into(),
            source: "watch",
            confidence: CONF_WATCH,
            state: "run".into(),
            text: "写入中".into(),
            pid: None,
            now_ms: now,
        });
        ingest_signal(SignalEvent {
            app: "ArbExit1".into(),
            session_id: "".into(),
            source: "watch",
            confidence: CONF_WATCH,
            state: "run".into(),
            text: "写入中".into(),
            pid: None,
            now_ms: now + 1_600,
        });

        // 刚退 100ms 的 idle 信号：静默不足 3s，保持 run
        ingest_signal(SignalEvent {
            app: "ArbExit1".into(),
            session_id: "".into(),
            source: "watch",
            confidence: CONF_WATCH,
            state: "idle".into(),
            text: "空闲".into(),
            pid: None,
            now_ms: now + 1_700,
        });
        let rec = snapshot_sessions(now + 1_700)
            .into_iter()
            .find(|r| r.app == "ArbExit1")
            .expect("会话必须保留");
        assert_eq!(rec.state, "run", "静默不足 3s 不得退出活跃态");

        // 累计静默 ≥3s 后才提交 idle
        ingest_signal(SignalEvent {
            app: "ArbExit1".into(),
            session_id: "".into(),
            source: "watch",
            confidence: CONF_WATCH,
            state: "idle".into(),
            text: "空闲".into(),
            pid: None,
            now_ms: now + 4_700,
        });
        let rec = snapshot_sessions(now + 4_700)
            .into_iter()
            .find(|r| r.app == "ArbExit1")
            .expect("会话必须保留");
        assert_eq!(rec.state, "idle", "连续静默达标后应退出活跃态");
        end_session("ArbExit1", "probe");
    }

    #[test]
    fn archive_history_when_run_exits_after_three_seconds() {
        let t0 = crate::engine::clock::unix_ms() - 4_000;
        upsert_session(SessionRecord {
            app: "ArchApp".into(),
            session_id: "s1".into(),
            state: "run".into(),
            text: "正在改页面".into(),
            tool_name: None,
            tool_preview: None,
            cwd: None,
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(t0),
            duration_ms: None,
            pid: None,
            icon_hint: None,
            need_id: "a1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: t0,
            ttl_secs: 60,
        });
        // 4s 后结束 → idle，持续 ≥3s 应归档一条 done 历史
        upsert_session(SessionRecord {
            app: "ArchApp".into(),
            session_id: "s1".into(),
            state: "idle".into(),
            text: "空闲".into(),
            tool_name: None,
            tool_preview: None,
            cwd: None,
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(t0),
            duration_ms: None,
            pid: None,
            icon_hint: None,
            need_id: "a1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: t0 + 4_000,
            ttl_secs: 60,
        });
        let hist = snapshot_history();
        let h = hist
            .iter()
            .find(|h| h.app == "ArchApp")
            .expect("退出活跃态 ≥3s 必须归档进历史");
        assert_eq!(h.state, "done");
        assert!(h.duration_ms.unwrap() >= ARCHIVE_MIN_MS as u64);
        end_session("ArchApp", "s1");
    }

    #[test]
    fn throttled_upsert_persists_only_on_flush() {
        let _guard = STORE_PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("atoll-agent-store-throttle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent_store.json");
        set_store_path(Some(&path));

        let now = crate::engine::clock::unix_ms();
        upsert_session(SessionRecord {
            app: "ThrottleApp".into(),
            session_id: "default".into(),
            state: "run".into(),
            text: "节流验证".into(),
            tool_name: None,
            tool_preview: None,
            cwd: None,
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(now - 1_000),
            duration_ms: None,
            pid: None,
            icon_hint: None,
            need_id: "t1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });
        // 守护线程未启动：脏数据不应立刻落盘
        assert!(!path.exists(), "节流模式下 upsert 不能同步刷盘");

        flush_now();
        assert!(path.exists(), "flush_now 必须落盘");
        let loaded = load_from(&path);
        assert!(loaded.sessions.iter().any(|r| r.app == "ThrottleApp"));

        set_store_path(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_persist_keeps_dirty_flag() {
        let _guard = STORE_PATH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("atoll-agent-store-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // 用一个普通文件当作路径上的目录分量：父目录无法创建，写文件必然失败（模拟磁盘/权限故障）。
        let blocker = dir.join("blocker");
        fs::write(&blocker, b"x").unwrap();
        let bad = blocker.join("agent_store.json");
        set_store_path(Some(&bad));

        let now = crate::engine::clock::unix_ms();
        upsert_session(SessionRecord {
            app: "FailPersistApp".into(),
            session_id: "default".into(),
            state: "run".into(),
            text: "落盘故障验证".into(),
            tool_name: None,
            tool_preview: None,
            cwd: None,
            project: None,
            branch: None,
            subagent_count: 0,
            started_at: Some(now - 1_000),
            duration_ms: None,
            pid: None,
            icon_hint: None,
            need_id: "f1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });

        flush_now();

        let mut g = store_lock().write().unwrap();
        assert!(g.dirty, "落盘失败时脏标记必须保留，不能被误清");
        // 清理本测试在全局单例里留下的会话与脏标记，避免污染其他并行测试。
        g.sessions.remove(&("FailPersistApp".to_string(), "default".to_string()));
        g.dirty = false;
        drop(g);

        set_store_path(None);
        let _ = fs::remove_dir_all(&dir);
    }
}
