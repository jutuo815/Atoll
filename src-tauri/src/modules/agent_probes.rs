// Layer 1：零配置本机被动探针（只读本地库 / JSONL 尾块，不猜 CPU、不改任何文件）
//
// 覆盖 5 大主流 Agent：
//   1. OpenCode    — ~/.local/share/opencode/opencode.db（多会话 + 最新 tool / error）
//   2. Antigravity — ~/.gemini/antigravity/conversations/*.db + brain/.../transcript.jsonl + annotations
//   3. Claude Code — ~/.claude/projects/*/*.jsonl（只读最新文件最后 4KB，提取 cwd/branch/tool）
//   4. Codex CLI   — ~/.codex/sessions/**/*.jsonl（只读最新文件最后 4KB，提取 cwd/tool）
//   5. Gemini CLI  — ~/.gemini/tmp/*/chats/*.json（8 秒写入窗口）
//
// 统一判忙原则：8 秒内真实文件写入（mtime / size 递增）才算 run，否则回落待命。

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::modules::agent_store::{project_from_cwd, read_git_branch};

/// 会话文件写入检测窗口：只有 8 秒内真的发生过写入，才算「正在干活」
pub const WRITE_WINDOW_MS: i64 = 8_000;

pub type FileSig = (u64, u64);

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ProbeSession {
    pub app: &'static str,
    pub session_id: String,
    pub project: Option<String>,
    pub branch: Option<String>,
    /// 完整细态：Some("run" | "thinking" | "wait_approval" | "wait_input" | "done" | "err") | None（待命）
    pub state: Option<&'static str>,
    pub tool_name: Option<String>,
    pub activity: String,
    pub when: String,
    pub started_at: Option<i64>,
    pub duration_ms: Option<u64>,
    pub need_id: Option<String>,
    pub last_write_ms: i64,
}

/// 本地会话/数据库文件的「真实写入」跟踪器
#[derive(Clone, Debug, Default)]
pub struct WriteWatch {
    last_sig: Option<FileSig>,
    last_change_ms: Option<i64>,
}

impl WriteWatch {
    pub fn observe(&mut self, sig: FileSig, mtime_ms: i64, now_ms: i64) -> bool {
        let changed = match self.last_sig {
            Some(prev) => prev != sig,
            None => true,
        };
        self.last_sig = Some(sig);
        if changed {
            self.last_change_ms = Some(mtime_ms.min(now_ms));
        }
        self.is_fresh(now_ms)
    }

    pub fn is_fresh(&self, now_ms: i64) -> bool {
        self.last_change_ms
            .map(|t| now_ms >= t && now_ms - t <= WRITE_WINDOW_MS)
            .unwrap_or(false)
    }
}

pub fn file_sig(p: &Path) -> FileSig {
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

pub fn human_ago(ms: i64) -> String {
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

fn clip(s: &str, max_chars: usize) -> String {
    let n = s.chars().count();
    if n <= max_chars {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{head}…")
}

fn home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .map(PathBuf::from)
}

/// 读取文件最后 `max_bytes` 字节（避免全盘读大 JSONL）
fn read_tail(p: &Path, max_bytes: u64) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    if start > 0 {
        f.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut buf = Vec::with_capacity((len - start).min(max_bytes) as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).to_string())
}

// ── 1. OpenCode（多会话 + 工具态）─────────────────────────────────────────────

type OcKey = (FileSig, FileSig, FileSig);
type OcCache = Mutex<Option<(OcKey, Vec<OcSessionRow>)>>;

#[derive(Clone, Debug)]
struct OcSessionRow {
    id: String,
    title: String,
    directory: String,
    tb: i64,
    ti: i64,
    outcome: String,
    last_write_ms: i64,
    tool_name: Option<String>,
    tool_status: String,
}

pub fn opencode_sessions() -> Vec<ProbeSession> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let db = home
        .join(".local")
        .join("share")
        .join("opencode")
        .join("opencode.db");
    if !db.is_file() {
        return Vec::new();
    }
    let key: OcKey = (
        file_sig(&db),
        file_sig(&db.with_file_name("opencode.db-wal")),
        file_sig(&db.with_file_name("opencode.db-shm")),
    );
    static CACHE: OnceLock<OcCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut rows_opt = None;
    if let Ok(g) = cache.lock() {
        if let Some((k, r)) = g.as_ref() {
            if *k == key {
                rows_opt = Some(r.clone());
            }
        }
    }
    let raw_rows = match rows_opt {
        Some(r) => r,
        None => {
            let r = opencode_query_multi(&db).unwrap_or_default();
            if let Ok(mut g) = cache.lock() {
                *g = Some((key, r.clone()));
            }
            r
        }
    };

    let now = crate::engine::clock::unix_ms();
    let db_ms = key.0 .1 as i64;
    let wal_ms = key.1 .1 as i64;
    let file_latest = db_ms.max(wal_ms);

    let mut out = Vec::new();
    for (idx, row) in raw_rows.into_iter().enumerate() {
        let last_write = if idx == 0 {
            row.last_write_ms.max(file_latest)
        } else {
            row.last_write_ms
        };
        let write_recent =
            last_write > 0 && now >= last_write && now - last_write <= WRITE_WINDOW_MS;
        let recently_updated = now.saturating_sub(last_write.max(row.ti).max(row.tb)) < 15 * 60_000;
        // 超过第 1 条的会话，只在最近 15 分钟活跃或正在写时才并列展示
        if idx > 0 && !write_recent && !recently_updated {
            continue;
        }
        let project = project_from_cwd(&row.directory);
        let branch = if !row.directory.is_empty() {
            read_git_branch(&row.directory)
        } else {
            None
        };

        if write_recent {
            let (st, act) = if row.tool_status == "error" {
                (
                    Some("err"),
                    row.tool_name
                        .as_deref()
                        .map(|t| format!("工具 {t} 出错"))
                        .unwrap_or_else(|| "工具出错".into()),
                )
            } else if row.tool_status == "running" {
                (
                    Some("run"),
                    row.tool_name
                        .as_deref()
                        .map(|t| format!("正在用 {t}"))
                        .unwrap_or_else(|| {
                            if row.title.is_empty() {
                                "正在跑".into()
                            } else {
                                clip(&row.title, 28)
                            }
                        }),
                )
            } else {
                (
                    Some("run"),
                    if row.title.is_empty() {
                        "正在跑".into()
                    } else {
                        clip(&row.title, 28)
                    },
                )
            };
            out.push(ProbeSession {
                app: "OpenCode",
                session_id: row.id,
                project,
                branch,
                state: st,
                tool_name: row.tool_name,
                activity: act,
                when: human_ago(last_write),
                started_at: if row.tb > 0 { Some(row.tb) } else { Some(last_write) },
                duration_ms: None,
                need_id: None,
                last_write_ms: last_write,
            });
        } else if row.outcome == "succeeded"
            && row.ti > 0
            && now.saturating_sub(row.ti) < 15 * 60_000
        {
            let dur = if row.tb > 0 && row.ti > row.tb {
                Some((row.ti - row.tb) as u64)
            } else {
                None
            };
            out.push(ProbeSession {
                app: "OpenCode",
                session_id: row.id,
                project,
                branch,
                state: Some("done"),
                tool_name: None,
                activity: if row.title.is_empty() {
                    "做完了".into()
                } else {
                    format!("做完了 · {}", clip(&row.title, 24))
                },
                when: human_ago(row.ti),
                started_at: None,
                duration_ms: dur,
                need_id: None,
                last_write_ms: row.ti,
            });
        } else if idx == 0 && (row.ti > 0 || row.tb > 0 || row.last_write_ms > 0) {
            let last_t = row.ti.max(row.tb).max(row.last_write_ms);
            out.push(ProbeSession {
                app: "OpenCode",
                session_id: row.id,
                project,
                branch,
                state: None,
                tool_name: None,
                activity: if row.title.is_empty() {
                    "OpenCode".into()
                } else {
                    clip(&row.title, 28)
                },
                when: format!("最近活动 {}", human_ago(last_t)),
                started_at: None,
                duration_ms: None,
                need_id: None,
                last_write_ms: last_t,
            });
        }
    }
    out
}

fn opencode_query_multi(db: &Path) -> Option<Vec<OcSessionRow>> {
    let conn = rusqlite::Connection::open_with_flags(
        db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(300));
    let mut stmt = conn
        .prepare(
            "SELECT id, COALESCE(title,''), COALESCE(directory,''), COALESCE(time_busy,0), \
             COALESCE(time_idle,0), COALESCE(idle_outcome,'') \
             FROM session_v2 ORDER BY time_updated DESC LIMIT 4",
        )
        .ok()?;

    let base_rows: Vec<(String, String, String, i64, i64, String)> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })
        .ok()?
        .flatten()
        .collect();

    let mut out = Vec::new();
    for (id, title, directory, tb, ti, outcome) in base_rows {
        let last_msg_ms: i64 = conn
            .query_row(
                "SELECT MAX(COALESCE(time_updated, time_created, 0)) FROM session_message WHERE session_id = ?1",
                rusqlite::params![&id],
                |r| r.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten()
            .unwrap_or(0);

        // 顺带查最新 tool part（表不存在时静默忽略）
        let (tool_name, tool_status) = conn
            .query_row(
                "SELECT data FROM session_part WHERE session_id = ?1 AND type = 'tool' \
                 ORDER BY time_updated DESC LIMIT 1",
                rusqlite::params![&id],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .map(|v| {
                let name = v
                    .get("tool")
                    .or_else(|| v.get("name"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
                let st = v
                    .get("state")
                    .and_then(|s| s.get("status"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                (name, st)
            })
            .unwrap_or((None, String::new()));

        out.push(OcSessionRow {
            id,
            title: title.trim().trim_end_matches([' ', '-']).to_string(),
            directory,
            tb,
            ti,
            outcome,
            last_write_ms: last_msg_ms,
            tool_name,
            tool_status,
        });
    }
    Some(out)
}

// ── 2. Antigravity（Desktop + CLI：SQLite + Protobuf 精确语义探针 + 写入兜底）──

const AG_STEP_FINISH: i64 = 2;
const AG_STATUS_DONE: i64 = 3;
const AG_STATUS_WAITING: i64 = 9;

#[derive(Debug)]
enum AgProtoValue<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    Other,
}

fn ag_read_varint(data: &[u8], offset: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..70).step_by(7) {
        let byte = *data.get(*offset)?;
        *offset += 1;
        if shift == 63 && byte > 1 {
            return None;
        }
        value |= u64::from(byte & 127) << shift;
        if byte & 128 == 0 {
            return Some(value);
        }
    }
    None
}

fn ag_proto_fields(data: &[u8]) -> Option<Vec<(u32, AgProtoValue<'_>)>> {
    let mut offset = 0;
    let mut fields = Vec::new();
    while offset < data.len() {
        let key = ag_read_varint(data, &mut offset)?;
        let number = u32::try_from(key >> 3).ok()?;
        if number == 0 {
            return None;
        }
        let value = match key & 7 {
            0 => AgProtoValue::Number(ag_read_varint(data, &mut offset)?),
            2 => {
                let len = usize::try_from(ag_read_varint(data, &mut offset)?).ok()?;
                let end = offset.checked_add(len)?;
                let bytes = data.get(offset..end)?;
                offset = end;
                AgProtoValue::Bytes(bytes)
            }
            wire @ (1 | 5) => {
                offset = offset.checked_add(if wire == 1 { 8 } else { 4 })?;
                if offset > data.len() {
                    return None;
                }
                AgProtoValue::Other
            }
            _ => return None,
        };
        fields.push((number, value));
    }
    Some(fields)
}

#[derive(Default, Debug, Clone)]
struct AgStepInfo {
    idx: i64,
    kind: i64,
    status: i64,
    final_response: bool,
    waiting_state: Option<&'static str>,
}

/// 解析 Antigravity `steps` 表的 protobuf 载荷：
/// - status == 9 且 field 56 含 field 21 → wait_approval，含 field 22 → wait_input
/// - kind == 15 && status == 3 && field 20 含 STOP_PATTERN(12=2) + 非空文本(1) + 无工具调用(7) → final_response
fn ag_parse_step(idx: i64, kind: i64, status: i64, payload: &[u8]) -> AgStepInfo {
    let mut info = AgStepInfo {
        idx,
        kind,
        status,
        ..Default::default()
    };
    let Some(fields) = ag_proto_fields(payload) else {
        return info;
    };
    for (number, value) in fields {
        let AgProtoValue::Bytes(bytes) = value else {
            continue;
        };
        if kind == 15 && status == AG_STATUS_DONE && number == 20 {
            if let Some(resp) = ag_proto_fields(bytes) {
                let stop = resp
                    .iter()
                    .any(|(n, v)| matches!((n, v), (12, AgProtoValue::Number(2))));
                let text = resp
                    .iter()
                    .any(|(n, v)| matches!((n, v), (1, AgProtoValue::Bytes(b)) if !b.is_empty()));
                let tools = resp.iter().any(|(n, _)| *n == 7);
                info.final_response = stop && text && !tools;
            }
        }
        if status == AG_STATUS_WAITING && number == 56 {
            if let Some(req) = ag_proto_fields(bytes) {
                for (n, v) in req {
                    if matches!(v, AgProtoValue::Bytes(_)) {
                        match n {
                            21 => info.waiting_state = Some("wait_approval"),
                            22 => info.waiting_state = Some("wait_input"),
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    info
}

fn ag_open_ro(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let encoded = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    let mode = if wal.exists() {
        "mode=ro"
    } else {
        "mode=ro&immutable=1"
    };
    let conn = rusqlite::Connection::open_with_flags(
        format!("file:{encoded}?{mode}"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_URI
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let _ = conn.busy_timeout(Duration::from_millis(200));
    Ok(conn)
}

fn ag_latest_step(conv_db: &Path) -> Option<AgStepInfo> {
    if !conv_db.is_file() {
        return None;
    }
    ag_open_ro(conv_db)
        .ok()?
        .query_row(
            "SELECT idx, step_type, status, \
             CASE WHEN length(step_payload) <= 8388608 THEN step_payload ELSE NULL END \
             FROM steps ORDER BY idx DESC LIMIT 1",
            [],
            |r| {
                let payload: Option<Vec<u8>> = r.get(3)?;
                Ok(ag_parse_step(
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    payload.as_deref().unwrap_or_default(),
                ))
            },
        )
        .ok()
}

fn ag_workspace_path(uris: &str) -> Option<String> {
    for raw in uris.split([',', '\n', ';']) {
        let s = raw.trim().trim_matches(['"', '\'', '[', ']']);
        if s.is_empty() {
            continue;
        }
        let stripped = s
            .strip_prefix("file:///")
            .or_else(|| s.strip_prefix("file://"))
            .unwrap_or(s);
        let decoded = stripped.replace("%20", " ").replace("%3A", ":").replace("%3a", ":");
        if !decoded.is_empty() {
            return Some(decoded);
        }
    }
    None
}

/// 扫描单个 Antigravity 数据目录（`~/.gemini/antigravity` 或 `~/.gemini/antigravity-cli`）的 SQLite 索引
fn antigravity_scan_sqlite(root: &Path, now_ms: i64) -> Option<Vec<ProbeSession>> {
    let index = root.join("conversation_summaries.db");
    if !index.is_file() {
        return None;
    }
    let conn = ag_open_ro(&index).ok()?;
    let mut stmt = conn
        .prepare(
            "SELECT conversation_id, COALESCE(title,''), COALESCE(workspace_uris,''), \
             COALESCE(status,''), \
             max(coalesce(unixepoch(last_modified_time),0), coalesce(unixepoch(last_user_input_time),0), 0), \
             COALESCE(killed, 0) \
             FROM conversation_summaries \
             WHERE step_count > 0 AND COALESCE(parent_conversation_id, '') = '' \
             ORDER BY last_modified_time DESC LIMIT 6",
        )
        .ok()?;
    let rows: Vec<(String, String, String, String, i64, bool)> = stmt
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get::<_, i64>(4)?.max(0),
                r.get::<_, i64>(5).unwrap_or(0) != 0,
            ))
        })
        .ok()?
        .flatten()
        .collect();

    let mut out = Vec::new();
    for (idx, (id, title, uris, status, mod_secs, killed)) in rows.into_iter().enumerate() {
        let mod_ms = mod_secs.saturating_mul(1000);
        let recent_15m = mod_ms > 0 && now_ms.saturating_sub(mod_ms) <= 15 * 60_000;
        let is_running_status = matches!(
            status.as_str(),
            "CASCADE_RUN_STATUS_RUNNING"
                | "CASCADE_RUN_STATUS_BUSY"
                | "CASCADE_RUN_STATUS_CANCELING"
        );
        // 超过第 1 条的会话仅在运行中或 15 分钟内活跃时展示
        if idx > 0 && !is_running_status && !recent_15m {
            continue;
        }
        let conv_db = root.join("conversations").join(format!("{id}.db"));
        let step = ag_latest_step(&conv_db);
        let ws = ag_workspace_path(&uris);
        let project = ws.as_deref().and_then(project_from_cwd);
        let branch = ws.as_deref().and_then(read_git_branch);
        let title_clean = title.trim();

        let (state, activity, need_id): (Option<&'static str>, String, Option<String>) = if killed {
            (
                Some("err"),
                if title_clean.is_empty() {
                    "任务已取消".into()
                } else {
                    format!("已取消 · {}", clip(title_clean, 24))
                },
                None,
            )
        } else if let Some(w) = step.as_ref().and_then(|s| s.waiting_state) {
            let step_idx = step.as_ref().map(|s| s.idx).unwrap_or(0);
            let label = if w == "wait_approval" {
                "等你审批"
            } else {
                "等你回答"
            };
            let act = if title_clean.is_empty() {
                label.into()
            } else {
                format!("{label} · {}", clip(title_clean, 24))
            };
            (Some(w), act, Some(format!("ag:{id}:{w}:{step_idx}")))
        } else if is_running_status {
            (
                Some("run"),
                if title_clean.is_empty() {
                    "正在跑".into()
                } else {
                    clip(title_clean, 30)
                },
                None,
            )
        } else if status == "CASCADE_RUN_STATUS_IDLE" {
            let is_done = step
                .as_ref()
                .map(|s| {
                    (s.kind == AG_STEP_FINISH && s.status == AG_STATUS_DONE) || s.final_response
                })
                .unwrap_or(false);
            let is_err = step
                .as_ref()
                .map(|s| matches!(s.status, 6 | 7 | 12))
                .unwrap_or(false);
            if is_err && recent_15m {
                (
                    Some("err"),
                    if title_clean.is_empty() {
                        "执行出错".into()
                    } else {
                        format!("出错 · {}", clip(title_clean, 24))
                    },
                    None,
                )
            } else if is_done && recent_15m {
                (
                    Some("done"),
                    if title_clean.is_empty() {
                        "做完了".into()
                    } else {
                        format!("做完了 · {}", clip(title_clean, 24))
                    },
                    None,
                )
            } else {
                (
                    None,
                    if title_clean.is_empty() {
                        "Antigravity".into()
                    } else {
                        clip(title_clean, 30)
                    },
                    None,
                )
            }
        } else {
            (
                None,
                if title_clean.is_empty() {
                    "Antigravity".into()
                } else {
                    clip(title_clean, 30)
                },
                None,
            )
        };

        out.push(ProbeSession {
            app: "Antigravity",
            session_id: id,
            project,
            branch,
            state,
            tool_name: None,
            activity,
            when: if matches!(state, Some("run" | "wait_approval" | "wait_input")) {
                "刚刚".into()
            } else if mod_ms > 0 {
                human_ago(mod_ms)
            } else {
                String::new()
            },
            started_at: if state == Some("run") && mod_ms > 0 {
                Some(mod_ms)
            } else {
                None
            },
            duration_ms: None,
            need_id,
            last_write_ms: mod_ms,
        });
    }
    Some(out)
}

fn antigravity_scan(base: &Path) -> Option<(String, i64, FileSig, i64)> {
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

pub fn antigravity_sessions() -> Vec<ProbeSession> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let now = crate::engine::clock::unix_ms();
    let base = home.join(".gemini").join("antigravity");
    let cli_base = home.join(".gemini").join("antigravity-cli");

    // 优先走 SQLite + Protobuf 精确语义探针（覆盖 Desktop + CLI，识别等审批/等输入/完成/出错）
    let mut sql_out = Vec::new();
    if let Some(list) = antigravity_scan_sqlite(&base, now) {
        sql_out.extend(list);
    }
    if let Some(list) = antigravity_scan_sqlite(&cli_base, now) {
        sql_out.extend(list);
    }
    if !sql_out.is_empty() {
        return sql_out;
    }

    // 兜底：旧版无 conversation_summaries.db 时退回 conversations/*.db 写入窗口探针
    let Some((id, latest_ms, sig, mtime_ms)) = antigravity_scan(&base) else {
        return Vec::new();
    };

    static WATCH: OnceLock<Mutex<WriteWatch>> = OnceLock::new();
    let writing = WATCH
        .get_or_init(|| Mutex::new(WriteWatch::default()))
        .lock()
        .map(|mut w| w.observe(sig, mtime_ms, now))
        .unwrap_or(false);

    let ann = base.join("annotations").join(format!("{id}.pbtxt"));
    type AgKey = (String, i64, FileSig);
    static CACHE: OnceLock<Mutex<Option<(AgKey, String)>>> = OnceLock::new();
    let key: AgKey = (id.clone(), latest_ms, file_sig(&ann));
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
        vec![ProbeSession {
            app: "Antigravity",
            session_id: id,
            project: None,
            branch: None,
            state: Some("run"),
            tool_name: None,
            activity: if title.is_empty() {
                "正在跑".into()
            } else {
                clip(&title, 30)
            },
            when: "刚刚".into(),
            started_at: Some(mtime_ms),
            duration_ms: None,
            need_id: None,
            last_write_ms: mtime_ms,
        }]
    } else {
        vec![ProbeSession {
            app: "Antigravity",
            session_id: id,
            project: None,
            branch: None,
            state: None,
            tool_name: None,
            activity: if title.is_empty() {
                "Antigravity".into()
            } else {
                clip(&title, 30)
            },
            when: format!("最近活动 {}", human_ago(latest_ms)),
            started_at: None,
            duration_ms: None,
            need_id: None,
            last_write_ms: latest_ms,
        }]
    }
}

// ── 3. Claude Code（~/.claude/projects/*/*.jsonl）──────────────────────────────

fn watch_map() -> &'static Mutex<HashMap<String, WriteWatch>> {
    static MAP: OnceLock<Mutex<HashMap<String, WriteWatch>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn observe_path(watch_key: &str, p: &Path, now_ms: i64) -> (bool, i64) {
    let sig = file_sig(p);
    let mtime_ms = sig.1 as i64;
    let writing = watch_map()
        .lock()
        .map(|mut m| {
            m.entry(watch_key.to_string())
                .or_default()
                .observe(sig, mtime_ms, now_ms)
        })
        .unwrap_or(false);
    (writing, mtime_ms)
}

/// 解析 JSONL 尾块提取 (cwd, branch, latest_tool_name)
pub fn parse_jsonl_tail_meta(tail: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut cwd = None;
    let mut branch = None;
    let mut tool = None;
    for line in tail.lines().rev() {
        let l = line.trim();
        if !l.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        if cwd.is_none() {
            cwd = v
                .get("cwd")
                .or_else(|| v.get("payload").and_then(|p| p.get("cwd")))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
        }
        if branch.is_none() {
            branch = v
                .get("gitBranch")
                .or_else(|| v.get("git_branch"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
        }
        if tool.is_none() {
            // Claude Code: message.content[].type == "tool_use" -> .name
            if let Some(arr) = v
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
            {
                for item in arr.iter().rev() {
                    if item.get("type").and_then(|x| x.as_str()) == Some("tool_use") {
                        if let Some(n) = item.get("name").and_then(|x| x.as_str()) {
                            tool = Some(n.to_string());
                            break;
                        }
                    }
                }
            }
            // Codex: payload.type == "function_call" -> payload.name
            if tool.is_none() {
                if let Some(p) = v.get("payload") {
                    if p.get("type").and_then(|x| x.as_str()) == Some("function_call") {
                        tool = p.get("name").and_then(|x| x.as_str()).map(|s| s.to_string());
                    }
                }
            }
        }
        if cwd.is_some() && branch.is_some() && tool.is_some() {
            break;
        }
    }
    (cwd, branch, tool)
}

/// 解析 JSONL 尾块提取语义状态：Some("wait_input" | "done" | "err") | None
pub fn parse_jsonl_tail_state(tail: &str) -> Option<&'static str> {
    let mut saw_tool_result = false;
    let mut saw_codex_output = false;
    for line in tail.lines().rev() {
        let l = line.trim();
        if !l.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        // Claude Code 语义事件
        if let Some(msg) = v.get("message") {
            let role = msg.get("role").and_then(|x| x.as_str()).unwrap_or("");
            if let Some(arr) = msg.get("content").and_then(|c| c.as_array()) {
                let mut has_tool_use = false;
                let mut has_ask = false;
                for item in arr {
                    match item.get("type").and_then(|x| x.as_str()) {
                        Some("tool_result") => saw_tool_result = true,
                        Some("tool_use") => {
                            has_tool_use = true;
                            if item.get("name").and_then(|x| x.as_str()) == Some("AskUserQuestion") {
                                has_ask = true;
                            }
                        }
                        _ => {}
                    }
                }
                if role == "assistant" {
                    if has_ask && !saw_tool_result {
                        return Some("wait_input");
                    }
                    let stop = msg.get("stop_reason").and_then(|x| x.as_str());
                    if stop == Some("end_turn") && !has_tool_use {
                        return Some("done");
                    }
                    return None;
                }
            }
        }
        // Codex CLI 语义事件
        if let Some(p) = v.get("payload") {
            match p.get("type").and_then(|x| x.as_str()) {
                Some("function_call_output") => saw_codex_output = true,
                Some("function_call") => {
                    let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    if matches!(name, "request_user_input" | "request_user_input_async")
                        && !saw_codex_output
                    {
                        return Some("wait_input");
                    }
                    return None;
                }
                Some("task_complete") => return Some("done"),
                Some("turn_aborted") => return Some("err"),
                Some("task_started") => return None,
                _ => {}
            }
        }
    }
    None
}

pub fn claude_code_sessions_in(root: &Path, now_ms: i64) -> Vec<ProbeSession> {
    let projects = root.join(".claude").join("projects");
    let Ok(rd) = std::fs::read_dir(&projects) else {
        return Vec::new();
    };
    let mut files: Vec<(PathBuf, u64)> = Vec::new();
    for dir in rd.flatten() {
        let dp = dir.path();
        if !dp.is_dir() {
            continue;
        }
        if let Ok(sub) = std::fs::read_dir(&dp) {
            for f in sub.flatten() {
                let fp = f.path();
                if fp.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                    let (_, mtime) = file_sig(&fp);
                    if mtime > 0 {
                        files.push((fp, mtime));
                    }
                }
            }
        }
    }
    files.sort_by_key(|(_, mtime)| std::cmp::Reverse(*mtime));
    let mut out = Vec::new();
    for (idx, (fp, _)) in files.into_iter().take(3).enumerate() {
        let key = format!("claude:{}", fp.display());
        let (writing, mtime_ms) = observe_path(&key, &fp, now_ms);
        // 只保留正在写的，或者最新的 1 个 30 分钟内活跃的会话
        if !writing && (idx > 0 || now_ms.saturating_sub(mtime_ms) > 30 * 60_000) {
            continue;
        }
        let sid = fp
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("claude-{idx}"));
        let tail = read_tail(&fp, 8192).unwrap_or_default();
        let (cwd, mut branch, tool) = parse_jsonl_tail_meta(&tail);
        let sem_state = parse_jsonl_tail_state(&tail);
        let project = cwd.as_deref().and_then(project_from_cwd);
        if branch.is_none() {
            branch = cwd.as_deref().and_then(read_git_branch);
        }
        let recent_15m = now_ms.saturating_sub(mtime_ms) <= 15 * 60_000;
        let (state, activity, need_id) = if sem_state == Some("wait_input") {
            (
                Some("wait_input"),
                "等你回答问题".into(),
                Some(format!("claude:{sid}:ask:{mtime_ms}")),
            )
        } else if writing {
            (
                Some("run"),
                tool.as_deref()
                    .map(|t| format!("正在用 {t}"))
                    .unwrap_or_else(|| "正在跑".into()),
                None,
            )
        } else if sem_state == Some("done") && recent_15m {
            (
                Some("done"),
                project
                    .as_deref()
                    .map(|p| format!("做完了 · {p}"))
                    .unwrap_or_else(|| "做完了".into()),
                None,
            )
        } else {
            (
                None,
                project
                    .as_deref()
                    .map(|p| format!("{p} · 待命"))
                    .unwrap_or_else(|| "在线 · 待命".into()),
                None,
            )
        };
        out.push(ProbeSession {
            app: "Claude Code",
            session_id: sid,
            project,
            branch,
            state,
            tool_name: if state == Some("run") { tool } else { None },
            activity,
            when: if matches!(state, Some("run" | "wait_input")) {
                "刚刚".into()
            } else {
                format!("最近活动 {}", human_ago(mtime_ms))
            },
            started_at: if state == Some("run") { Some(mtime_ms) } else { None },
            duration_ms: None,
            need_id,
            last_write_ms: mtime_ms,
        });
    }
    out
}

pub fn claude_code_sessions() -> Vec<ProbeSession> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    claude_code_sessions_in(&home, crate::engine::clock::unix_ms())
}

// ── 4. Codex CLI（~/.codex/sessions/**/*.jsonl）──────────────────────────────

fn collect_recent_jsonl(dir: &Path, depth: u8, out: &mut Vec<(PathBuf, u64)>) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_recent_jsonl(&p, depth - 1, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            let (_, mtime) = file_sig(&p);
            if mtime > 0 {
                out.push((p, mtime));
            }
        }
    }
}

pub fn codex_sessions_in(root: &Path, now_ms: i64) -> Vec<ProbeSession> {
    let dir = root.join(".codex").join("sessions");
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut files = Vec::new();
    collect_recent_jsonl(&dir, 4, &mut files);
    files.sort_by_key(|(_, mtime)| std::cmp::Reverse(*mtime));

    let mut out = Vec::new();
    for (idx, (fp, _)) in files.into_iter().take(2).enumerate() {
        let key = format!("codex:{}", fp.display());
        let (writing, mtime_ms) = observe_path(&key, &fp, now_ms);
        if !writing && (idx > 0 || now_ms.saturating_sub(mtime_ms) > 30 * 60_000) {
            continue;
        }
        let sid = fp
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("codex-{idx}"));
        let tail = read_tail(&fp, 8192).unwrap_or_default();
        let (cwd, mut branch, tool) = parse_jsonl_tail_meta(&tail);
        let sem_state = parse_jsonl_tail_state(&tail);
        let project = cwd.as_deref().and_then(project_from_cwd);
        if branch.is_none() {
            branch = cwd.as_deref().and_then(read_git_branch);
        }
        let recent_15m = now_ms.saturating_sub(mtime_ms) <= 15 * 60_000;
        let (state, activity, need_id) = if sem_state == Some("wait_input") {
            (
                Some("wait_input"),
                "等你回答问题".into(),
                Some(format!("codex:{sid}:ask:{mtime_ms}")),
            )
        } else if sem_state == Some("err") && recent_15m {
            (Some("err"), "执行中断".into(), None)
        } else if writing {
            (
                Some("run"),
                tool.as_deref()
                    .map(|t| format!("正在用 {t}"))
                    .unwrap_or_else(|| "正在跑".into()),
                None,
            )
        } else if sem_state == Some("done") && recent_15m {
            (
                Some("done"),
                project
                    .as_deref()
                    .map(|p| format!("做完了 · {p}"))
                    .unwrap_or_else(|| "做完了".into()),
                None,
            )
        } else {
            (
                None,
                project
                    .as_deref()
                    .map(|p| format!("{p} · 待命"))
                    .unwrap_or_else(|| "在线 · 待命".into()),
                None,
            )
        };
        out.push(ProbeSession {
            app: "Codex",
            session_id: sid,
            project,
            branch,
            state,
            tool_name: if state == Some("run") { tool } else { None },
            activity,
            when: if matches!(state, Some("run" | "wait_input")) {
                "刚刚".into()
            } else {
                format!("最近活动 {}", human_ago(mtime_ms))
            },
            started_at: if state == Some("run") { Some(mtime_ms) } else { None },
            duration_ms: None,
            need_id,
            last_write_ms: mtime_ms,
        });
    }
    out
}

pub fn codex_sessions() -> Vec<ProbeSession> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    codex_sessions_in(&home, crate::engine::clock::unix_ms())
}

// ── 5. Gemini CLI（~/.gemini/tmp/*/chats/*.json）────────────────────────────

pub fn gemini_cli_sessions() -> Vec<ProbeSession> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let tmp = home.join(".gemini").join("tmp");
    let Ok(rd) = std::fs::read_dir(&tmp) else {
        return Vec::new();
    };
    let now_ms = crate::engine::clock::unix_ms();
    let mut files: Vec<(PathBuf, u64)> = Vec::new();
    for dir in rd.flatten() {
        let chats = dir.path().join("chats");
        if let Ok(sub) = std::fs::read_dir(&chats) {
            for f in sub.flatten() {
                let fp = f.path();
                if fp.extension().and_then(|x| x.to_str()) == Some("json") {
                    let (_, mtime) = file_sig(&fp);
                    if mtime > 0 {
                        files.push((fp, mtime));
                    }
                }
            }
        }
    }
    files.sort_by_key(|(_, mtime)| std::cmp::Reverse(*mtime));
    let Some((fp, _)) = files.into_iter().next() else {
        return Vec::new();
    };
    let key = format!("gemini:{}", fp.display());
    let (writing, mtime_ms) = observe_path(&key, &fp, now_ms);
    if !writing && now_ms.saturating_sub(mtime_ms) > 30 * 60_000 {
        return Vec::new();
    }
    // 语义解析 Gemini CLI chat JSON：末条消息为 gemini/model 且已停写（15 分钟内）→ done
    let recent_15m = now_ms.saturating_sub(mtime_ms) <= 15 * 60_000;
    let tail_done = if !writing && recent_15m {
        read_tail(&fp, 8192)
            .map(|t| t.contains("\"type\": \"gemini\"") || t.contains("\"type\":\"gemini\"") || t.contains("\"role\": \"model\"") || t.contains("\"role\":\"model\""))
            .unwrap_or(false)
    } else {
        false
    };
    let state = if writing {
        Some("run")
    } else if tail_done {
        Some("done")
    } else {
        None
    };
    vec![ProbeSession {
        app: "Gemini",
        session_id: fp
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "gemini".into()),
        project: None,
        branch: None,
        state,
        tool_name: None,
        activity: if writing {
            "正在跑".into()
        } else if tail_done {
            "做完了".into()
        } else {
            "Gemini".into()
        },
        when: if writing {
            "刚刚".into()
        } else {
            format!("最近活动 {}", human_ago(mtime_ms))
        },
        started_at: if writing { Some(mtime_ms) } else { None },
        duration_ms: None,
        need_id: None,
        last_write_ms: mtime_ms,
    }]
}

// ── 6. DeepSeek Harness（~/.dsh/storages/session_projcache/sessions/*.json）──

fn parse_dsh_session(fp: &Path, mtime_ms: i64, now_ms: i64) -> Option<ProbeSession> {
    let raw = std::fs::read_to_string(fp).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let record = v.get("record")?;
    let rows = record.get("rows")?;
    let sid = fp.file_stem()?.to_string_lossy().to_string();
    if sid.is_empty() {
        return None;
    }
    let cwd = record
        .get("identity")
        .and_then(|i| i.get("cwd"))
        .and_then(|c| c.as_str())
        .unwrap_or("");
    let project = project_from_cwd(cwd);
    let branch = if !cwd.is_empty() {
        read_git_branch(cwd)
    } else {
        None
    };
    let title = rows
        .get("title")
        .and_then(|t| t.get("val"))
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .trim()
        .trim_start_matches('#')
        .trim()
        .to_string();
    let boundary = rows.get("turnBoundary").and_then(|b| b.get("val"));
    let open_turn = boundary
        .and_then(|b| b.get("openTurnStartSeq"))
        .map(|s| !s.is_null())
        .unwrap_or(false);
    let last_step_kind = boundary
        .and_then(|b| b.get("lastStepBoundary"))
        .and_then(|b| b.get("kind"))
        .and_then(|k| k.as_str())
        .unwrap_or("");
    let active_questions = rows
        .get("userQuestions")
        .and_then(|q| q.get("val"))
        .and_then(|q| q.get("questions"))
        .and_then(|q| q.get("active"))
        .and_then(|a| a.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let last_ms = rows
        .get("timeContext")
        .and_then(|t| t.get("val"))
        .and_then(|t| t.get("lastMessageTime"))
        .and_then(|t| t.as_i64())
        .unwrap_or(mtime_ms);
    let recent_15m = last_ms > 0 && now_ms.saturating_sub(last_ms) <= 15 * 60_000;
    let stale_running = last_ms > 0 && now_ms.saturating_sub(last_ms) > 30 * 60_000;

    let (state, activity, need_id) = if active_questions > 0 {
        let act = if title.is_empty() {
            "等你回答问题".into()
        } else {
            format!("等你回答 · {}", clip(&title, 24))
        };
        (Some("wait_input"), act, Some(format!("dsh:{sid}:ask:{last_ms}")))
    } else if open_turn && !stale_running {
        (
            Some("run"),
            if title.is_empty() {
                "正在跑".into()
            } else {
                clip(&title, 30)
            },
            None,
        )
    } else if last_step_kind == "end" && recent_15m {
        (
            Some("done"),
            if title.is_empty() {
                "做完了".into()
            } else {
                format!("做完了 · {}", clip(&title, 24))
            },
            None,
        )
    } else {
        (
            None,
            if title.is_empty() {
                "DeepSeek Harness".into()
            } else {
                clip(&title, 30)
            },
            None,
        )
    };

    Some(ProbeSession {
        app: "DeepSeek Harness",
        session_id: sid,
        project,
        branch,
        state,
        tool_name: None,
        activity,
        when: if matches!(state, Some("run" | "wait_input")) {
            "刚刚".into()
        } else if last_ms > 0 {
            human_ago(last_ms)
        } else {
            String::new()
        },
        started_at: if state == Some("run") && last_ms > 0 {
            Some(last_ms)
        } else {
            None
        },
        duration_ms: None,
        need_id,
        last_write_ms: last_ms,
    })
}

pub fn deepseek_harness_sessions() -> Vec<ProbeSession> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let dir = home
        .join(".dsh")
        .join("storages")
        .join("session_projcache")
        .join("sessions");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let now_ms = crate::engine::clock::unix_ms();
    let mut files: Vec<(PathBuf, u64)> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) == Some("json") {
            let (_, mt) = file_sig(&p);
            if mt > 0 {
                files.push((p, mt));
            }
        }
    }
    files.sort_by_key(|(_, mt)| std::cmp::Reverse(*mt));
    let mut out = Vec::new();
    for (idx, (fp, mt)) in files.into_iter().take(4).enumerate() {
        let mtime_ms = mt as i64;
        if idx > 0 && now_ms.saturating_sub(mtime_ms) > 15 * 60_000 {
            continue;
        }
        if let Some(ps) = parse_dsh_session(&fp, mtime_ms, now_ms) {
            out.push(ps);
        }
    }
    out
}

/// 一次性采集所有本地被动探针会话
pub fn collect_all() -> HashMap<&'static str, Vec<ProbeSession>> {
    let mut map: HashMap<&'static str, Vec<ProbeSession>> = HashMap::new();
    let oc = opencode_sessions();
    if !oc.is_empty() {
        map.insert("OpenCode", oc);
    }
    let ag = antigravity_sessions();
    if !ag.is_empty() {
        map.insert("Antigravity", ag);
    }
    let cc = claude_code_sessions();
    if !cc.is_empty() {
        map.insert("Claude Code", cc);
    }
    let cx = codex_sessions();
    if !cx.is_empty() {
        map.insert("Codex", cx);
    }
    let gm = gemini_cli_sessions();
    if !gm.is_empty() {
        map.insert("Gemini", gm);
    }
    let dsh = deepseek_harness_sessions();
    if !dsh.is_empty() {
        map.insert("DeepSeek Harness", dsh);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonl_tail_extracts_claude_tool_cwd_branch() {
        let sample = r#"{"cwd":"C:\\WorkXingYao\\Atoll","gitBranch":"main","message":{"role":"assistant","content":[{"type":"tool_use","name":"Edit"}]}}"#;
        let (cwd, branch, tool) = parse_jsonl_tail_meta(sample);
        assert_eq!(cwd.as_deref(), Some("C:\\WorkXingYao\\Atoll"));
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(tool.as_deref(), Some("Edit"));
    }

    #[test]
    fn jsonl_tail_extracts_codex_function_call() {
        let sample = r#"{"payload":{"type":"function_call","name":"shell","cwd":"/tmp/demo"}}"#;
        let (cwd, _, tool) = parse_jsonl_tail_meta(sample);
        assert_eq!(cwd.as_deref(), Some("/tmp/demo"));
        assert_eq!(tool.as_deref(), Some("shell"));
    }

    #[test]
    fn jsonl_tail_state_detects_wait_and_done() {
        let claude_ask = r#"{"message":{"role":"assistant","content":[{"type":"tool_use","name":"AskUserQuestion"}]}}"#;
        assert_eq!(parse_jsonl_tail_state(claude_ask), Some("wait_input"));

        let claude_done = r#"{"message":{"role":"assistant","stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}"#;
        assert_eq!(parse_jsonl_tail_state(claude_done), Some("done"));

        let codex_ask = r#"{"payload":{"type":"function_call","name":"request_user_input"}}"#;
        assert_eq!(parse_jsonl_tail_state(codex_ask), Some("wait_input"));

        let codex_done = r#"{"payload":{"type":"task_complete"}}"#;
        assert_eq!(parse_jsonl_tail_state(codex_done), Some("done"));
    }

    #[test]
    fn ag_parse_step_detects_waiting_approval_and_final_response() {
        // field 56 (tag = (56 << 3) | 2 = 450 -> varint 0xC2, 0x03), inner field 21 (tag = (21 << 3) | 2 = 170 -> 0xAA, 0x01), len 1, byte 0x01
        let inner = [0xAAu8, 0x01, 0x01, 0x01];
        let mut payload = vec![0xC2u8, 0x03, inner.len() as u8];
        payload.extend_from_slice(&inner);
        let step = ag_parse_step(7, 10, AG_STATUS_WAITING, &payload);
        assert_eq!(step.waiting_state, Some("wait_approval"));

        // field 20 (tag = (20 << 3) | 2 = 162 -> 0xA2, 0x01): field 1 (text="ok") + field 12 (varint=2)
        let resp = [0x0Au8, 0x02, b'o', b'k', 0x60, 0x02];
        let mut payload2 = vec![0xA2u8, 0x01, resp.len() as u8];
        payload2.extend_from_slice(&resp);
        let step2 = ag_parse_step(8, 15, AG_STATUS_DONE, &payload2);
        assert!(step2.final_response);
    }
}
