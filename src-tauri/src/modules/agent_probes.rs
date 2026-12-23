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
    /// Some("run") | Some("err") | None（待命/刚做完）
    pub state: Option<&'static str>,
    pub tool_name: Option<String>,
    pub activity: String,
    pub when: String,
    pub started_at: Option<i64>,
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
                last_write_ms: last_write,
            });
        } else if row.outcome == "succeeded"
            && row.ti > 0
            && now.saturating_sub(row.ti) < 15 * 60_000
        {
            out.push(ProbeSession {
                app: "OpenCode",
                session_id: row.id,
                project,
                branch,
                state: None,
                tool_name: None,
                activity: if row.title.is_empty() {
                    "做完了".into()
                } else {
                    format!("做完了 · {}", clip(&row.title, 24))
                },
                when: human_ago(row.ti),
                started_at: None,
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

// ── 2. Antigravity ───────────────────────────────────────────────────────────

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
    let base = home.join(".gemini").join("antigravity");
    let Some((id, latest_ms, sig, mtime_ms)) = antigravity_scan(&base) else {
        return Vec::new();
    };
    let now = crate::engine::clock::unix_ms();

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
        let tail = read_tail(&fp, 4096).unwrap_or_default();
        let (cwd, mut branch, tool) = parse_jsonl_tail_meta(&tail);
        let project = cwd.as_deref().and_then(project_from_cwd);
        if branch.is_none() {
            branch = cwd.as_deref().and_then(read_git_branch);
        }
        let activity = if writing {
            tool.as_deref()
                .map(|t| format!("正在用 {t}"))
                .unwrap_or_else(|| "正在跑".into())
        } else {
            project
                .as_deref()
                .map(|p| format!("{p} · 待命"))
                .unwrap_or_else(|| "在线 · 待命".into())
        };
        out.push(ProbeSession {
            app: "Claude Code",
            session_id: sid,
            project,
            branch,
            state: if writing { Some("run") } else { None },
            tool_name: if writing { tool } else { None },
            activity,
            when: if writing {
                "刚刚".into()
            } else {
                format!("最近活动 {}", human_ago(mtime_ms))
            },
            started_at: if writing { Some(mtime_ms) } else { None },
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
        let tail = read_tail(&fp, 4096).unwrap_or_default();
        let (cwd, mut branch, tool) = parse_jsonl_tail_meta(&tail);
        let project = cwd.as_deref().and_then(project_from_cwd);
        if branch.is_none() {
            branch = cwd.as_deref().and_then(read_git_branch);
        }
        let activity = if writing {
            tool.as_deref()
                .map(|t| format!("正在用 {t}"))
                .unwrap_or_else(|| "正在跑".into())
        } else {
            project
                .as_deref()
                .map(|p| format!("{p} · 待命"))
                .unwrap_or_else(|| "在线 · 待命".into())
        };
        out.push(ProbeSession {
            app: "Codex",
            session_id: sid,
            project,
            branch,
            state: if writing { Some("run") } else { None },
            tool_name: if writing { tool } else { None },
            activity,
            when: if writing {
                "刚刚".into()
            } else {
                format!("最近活动 {}", human_ago(mtime_ms))
            },
            started_at: if writing { Some(mtime_ms) } else { None },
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
    vec![ProbeSession {
        app: "Gemini",
        session_id: fp
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "gemini".into()),
        project: None,
        branch: None,
        state: if writing { Some("run") } else { None },
        tool_name: None,
        activity: if writing { "正在跑".into() } else { "Gemini".into() },
        when: if writing {
            "刚刚".into()
        } else {
            format!("最近活动 {}", human_ago(mtime_ms))
        },
        started_at: if writing { Some(mtime_ms) } else { None },
        last_write_ms: mtime_ms,
    }]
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
}
