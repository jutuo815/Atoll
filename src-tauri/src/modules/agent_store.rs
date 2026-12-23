// Agent 多会话内存状态库 + 岛内审批挂起通道 + 完成历史环形缓冲
//
// 取代旧版「每个 App 覆写单个 JSON 文件」的做法：
//   · 按 (app, session_id) 独立维护状态，多终端/多窗口并发互不覆盖；
//   · 支持岛内零焦点直批（PendingApproval + SyncSender<ApprovalDecision>）；
//   · 保留最近 10 条 done/err 完成历史，避免长任务结束一闪而过；
//   · 向下兼容未传 session_id 的旧协议（自动落入 "default"）。

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

pub const DEFAULT_TTL_SECS: u64 = 300;
pub const MAX_HISTORY: usize = 10;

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
}

#[derive(Default)]
struct InnerStore {
    sessions: HashMap<(String, String), SessionRecord>,
    history: VecDeque<HistoryItem>,
    seq: u64,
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

/// 持久化文件路径：`%APPDATA%\atoll\agent_store.json`。测试可经 `set_store_path` 注入临时目录。
fn store_path() -> PathBuf {
    if let Ok(g) = override_lock().lock() {
        if let Some(p) = g.as_ref() {
            return p.clone();
        }
    }
    crate::engine::paths::data_dir().join("agent_store.json")
}

#[cfg(test)]
fn set_store_path(path: Option<&Path>) {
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
        })
    })
}

fn approvals_lock() -> &'static Mutex<HashMap<String, PendingApproval>> {
    static MAP: OnceLock<Mutex<HashMap<String, PendingApproval>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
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
            // worktree / submodule: `gitdir: ...`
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
        "rm -rf",
        "rm -fr",
        "rm -r ",
        "del /s",
        "del /f",
        "rd /s",
        "rmdir /s",
        "remove-item",
        "format ",
        "diskpart",
        "git push --force",
        "git push -f",
        "git reset --hard",
        "git clean -fd",
        "drop table",
        "drop database",
        "truncate table",
        "shutdown",
        "reg delete",
        "chmod -r 777",
        "mkfs.",
        "dd if=",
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

/// 写入或更新一条会话状态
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
            && matches!(
                rec.state.as_str(),
                "run" | "thinking" | "compacting" | "wait_approval" | "wait_input"
            )
            && matches!(
                p.state.as_str(),
                "run" | "thinking" | "compacting" | "wait_approval" | "wait_input"
            )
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
    }

    // 刚开始运行且没有 started_at 时补当前时间
    if matches!(rec.state.as_str(), "run" | "thinking" | "compacting") && rec.started_at.is_none() {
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

    g.sessions.insert(key, rec);
    let _ = persist_to(&store_path(), &g);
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
    let _ = persist_to(&store_path(), &g);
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
    let _ = persist_to(&store_path(), &g);
}

/// 登记一个挂起的岛内审批请求，返回 `(approval_id, Receiver<ApprovalDecision>)`
pub fn register_approval(
    app: &str,
    session_id: &str,
    tool_name: &str,
    tool_preview: &str,
    cwd: Option<String>,
    pid: Option<u32>,
) -> (String, Receiver<ApprovalDecision>) {
    let now = crate::engine::clock::unix_ms();
    let sid = if session_id.trim().is_empty() {
        "default".to_string()
    } else {
        session_id.trim().to_string()
    };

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
            },
        );
    }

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
        need_id: format!("apr:{approval_id}"),
        approval_id: Some(approval_id.clone()),
        danger,
        source: "hook".into(),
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

    let _ = p.tx.send(decision.clone());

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
    let _ = persist_to(&store_path(), &g);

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
        let _ = persist_to(&store_path(), &g);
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
        );
        let msg = resolve_approval(&aid, ApprovalDecision::Allow).expect("审批应成功");
        assert!(msg.contains("已允许"));
        assert_eq!(rx.recv().unwrap(), ApprovalDecision::Allow);
        end_session("TestApproveApp", "sess-a");
    }

    #[test]
    fn persisted_sessions_history_round_trip() {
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
            need_id: "rt1".into(),
            approval_id: None,
            danger: false,
            source: "hook".into(),
            updated_at: now,
            ttl_secs: 60,
        });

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
}
