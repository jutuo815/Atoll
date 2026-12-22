// Agent 状态桥接协议 v2（多线程本地 HTTP + 原生多端 Hook + 岛内零焦点直批 + 极速 CLI 转发）
//
// 监听：http://127.0.0.1:17850（可在 config.json 的 agents.bridge_port 调整）
//
// 路由：
//   GET  /health                     → 服务状态与在线会话数
//   POST /signal | /hook             → 通用精简协议（完全向下兼容 v1，支持 session_id / cwd / tool / pid）
//   POST /hook/claude                → Claude Code 原生 HTTP Hook（type:"http"，零进程启动；含 PermissionRequest 阻塞审批）
//   POST /hook/cursor                → Cursor hooks.json 原始 JSON
//   POST /hook/codex                 → Codex CLI hooks.json / legacy notify 原始 JSON
//   POST /hook/gemini                → Gemini CLI hooks 原始 JSON
//   POST /hook/windsurf              → Windsurf Cascade hooks 原始 JSON
//
// 极速 CLI 短路（替代 PowerShell 冷启动）：
//   `atoll.exe --hook <claude|cursor|codex|gemini|windsurf>`
//   从 stdin 读 JSON，直连 127.0.0.1:<port>/hook/<agent>，有决策 JSON 时写回 stdout；
//   Atoll 没开时 300ms 内静默 exit 0，绝不卡住 Agent。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use crate::modules::agent_store::{
    self, ApprovalDecision, SessionRecord, DEFAULT_TTL_SECS,
};

pub const PORT: u16 = 17850;
const MAX_BODY: usize = 64 * 1024;
const MAX_CONNS: usize = 32;
const APPROVAL_WAIT_SECS: u64 = 115;

static ACTIVE_CONNS: AtomicUsize = AtomicUsize::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);
static BOUND_PORT: AtomicU16 = AtomicU16::new(PORT);

pub fn is_listening() -> bool {
    LISTENING.load(Ordering::Relaxed)
}

pub fn current_port() -> u16 {
    BOUND_PORT.load(Ordering::Relaxed)
}

fn inline_approval_enabled() -> bool {
    crate::config_snapshot()
        .map(|c| c.agents.inline_approval)
        .unwrap_or(false)
}

fn trigger_refresh(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(st) = app.try_state::<crate::AtollState>() {
        st.registry.refresh("agents");
    }
}

fn str_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t);
            }
        }
    }
    None
}

fn extract_tool_preview(v: &Value) -> String {
    let input = v.get("tool_input").or_else(|| v.get("input")).or_else(|| v.get("arguments"));
    if let Some(obj) = input.and_then(|x| x.as_object()) {
        for k in [
            "command",
            "cmd",
            "file_path",
            "path",
            "target_file",
            "pattern",
            "query",
            "url",
            "description",
        ] {
            if let Some(s) = obj.get(k).and_then(|x| x.as_str()) {
                let t = s.trim();
                if !t.is_empty() {
                    return t.chars().take(160).collect();
                }
            }
        }
    }
    if let Some(s) = str_field(v, &["command", "file_path", "path", "message", "prompt"]) {
        return s.chars().take(160).collect();
    }
    String::new()
}

fn make_record(app: &str, session_id: &str, state: &str, text: String, source: &str) -> SessionRecord {
    SessionRecord {
        app: app.to_string(),
        session_id: if session_id.is_empty() {
            "default".into()
        } else {
            session_id.to_string()
        },
        state: state.to_string(),
        text,
        tool_name: None,
        tool_preview: None,
        cwd: None,
        project: None,
        branch: None,
        subagent_count: 0,
        started_at: None,
        duration_ms: None,
        pid: None,
        need_id: String::new(),
        approval_id: None,
        danger: false,
        source: source.to_string(),
        updated_at: crate::engine::clock::unix_ms(),
        ttl_secs: DEFAULT_TTL_SECS,
    }
}

/// 通用 `/signal` 解析并写入内存 SessionStore
pub fn ingest_generic_signal(raw: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("不是合法 JSON：{e}"))?;
    let obj = v
        .as_object()
        .ok_or_else(|| "上报内容必须是 JSON 对象".to_string())?;
    let app = obj
        .get("app")
        .or_else(|| obj.get("agent"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if app.is_empty() {
        return Err("缺少 app 字段（例如 Claude Code / Cursor / Codex / OpenCode）".into());
    }
    let raw_state = obj
        .get("state")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim();
    if raw_state.is_empty() {
        return Err("缺少 state 字段（thinking / wait / done / err / run / idle）".into());
    }
    let norm = agent_store::normalize_state(raw_state)
        .ok_or_else(|| format!("未知 state：{raw_state}"))?;

    let session_id = str_field(&v, &["session_id", "session", "thread_id"]).unwrap_or("default");
    let mut text = str_field(&v, &["text", "message", "summary"])
        .unwrap_or("")
        .to_string();
    if norm == "thinking" && text.is_empty() {
        text = "思考中…".into();
    }
    let mut rec = make_record(&app, session_id, norm, text, "signal");
    rec.tool_name = str_field(&v, &["tool", "tool_name"]).map(|s| s.to_string());
    rec.tool_preview = str_field(&v, &["tool_preview", "command"]).map(|s| s.to_string());
    rec.cwd = str_field(&v, &["cwd", "workspace", "project_dir"]).map(|s| s.to_string());
    rec.project = str_field(&v, &["project"]).map(|s| s.to_string());
    rec.branch = str_field(&v, &["branch", "git_branch"]).map(|s| s.to_string());
    rec.started_at = v.get("started_at").and_then(|x| x.as_i64());
    rec.duration_ms = v
        .get("duration_ms")
        .or_else(|| v.get("elapsed_ms"))
        .and_then(|x| x.as_u64());
    rec.pid = v.get("pid").and_then(|x| x.as_u64()).map(|n| n as u32);
    rec.ttl_secs = v
        .get("ttl")
        .and_then(|x| x.as_u64())
        .unwrap_or(DEFAULT_TTL_SECS)
        .clamp(5, 86_400);
    rec.need_id = str_field(&v, &["need_id"])
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("sig:{}:{}:{}", app, session_id, rec.text));

    let label = format!("{app}({session_id}) → {norm}");
    agent_store::upsert_session(rec);
    Ok(label)
}

/// 处理 Claude Code 原生 HTTP Hook（返回需要回给 Claude Code 的 JSON 字符串）
fn handle_claude_hook(v: &Value, app_handle: &tauri::AppHandle) -> Result<String, String> {
    let event = str_field(v, &["hook_event_name", "event", "hook"]).unwrap_or("");
    let sid = str_field(v, &["session_id", "session"]).unwrap_or("default");
    let cwd = str_field(v, &["cwd"]).map(|s| s.to_string());
    let pid = v.get("pid").and_then(|x| x.as_u64()).map(|n| n as u32);
    let tool = str_field(v, &["tool_name"]).unwrap_or("");
    let preview = extract_tool_preview(v);

    match event {
        "SessionEnd" => {
            agent_store::end_session("Claude Code", sid);
            trigger_refresh(app_handle);
            Ok("{}".into())
        }
        "SubagentStart" => {
            agent_store::bump_subagent("Claude Code", sid, 1);
            trigger_refresh(app_handle);
            Ok("{}".into())
        }
        "SubagentStop" => {
            agent_store::bump_subagent("Claude Code", sid, -1);
            trigger_refresh(app_handle);
            Ok("{}".into())
        }
        "PermissionRequest" => {
            if !inline_approval_enabled() {
                let mut rec = make_record(
                    "Claude Code",
                    sid,
                    "wait_input",
                    if tool.is_empty() {
                        "等你确认".into()
                    } else {
                        format!("等你确认 · {tool}")
                    },
                    "hook",
                );
                rec.cwd = cwd;
                rec.pid = pid;
                rec.tool_name = if tool.is_empty() { None } else { Some(tool.into()) };
                rec.tool_preview = if preview.is_empty() { None } else { Some(preview) };
                rec.need_id = format!("claude:perm:{sid}:{tool}");
                agent_store::upsert_session(rec);
                trigger_refresh(app_handle);
                return Ok("{}".into());
            }

            // 岛内零焦点直批：挂起 HTTP 连接等待用户点击 Allow / Deny / 去窗口
            let tool_label = if tool.is_empty() { "工具调用" } else { tool };
            let (aid, rx) =
                agent_store::register_approval("Claude Code", sid, tool_label, &preview, cwd, pid);
            trigger_refresh(app_handle);

            let resp = match rx.recv_timeout(Duration::from_secs(APPROVAL_WAIT_SECS)) {
                Ok(ApprovalDecision::Allow) => json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PermissionRequest",
                        "decision": { "behavior": "allow" }
                    }
                })
                .to_string(),
                Ok(ApprovalDecision::Deny(reason)) => json!({
                    "hookSpecificOutput": {
                        "hookEventName": "PermissionRequest",
                        "decision": {
                            "behavior": "deny",
                            "message": reason.unwrap_or_else(|| "用户在 Atoll 岛内拒绝了该操作".into())
                        }
                    }
                })
                .to_string(),
                Ok(ApprovalDecision::Fallback) | Err(_) => {
                    agent_store::cancel_approval(&aid);
                    "{}".into()
                }
            };
            trigger_refresh(app_handle);
            Ok(resp)
        }
        _ => {
            let (state, text) = match event {
                "SessionStart" => ("idle", "会话已就绪".to_string()),
                "UserPromptSubmit" => {
                    let prompt = str_field(v, &["prompt"])
                        .map(|p| p.chars().take(48).collect::<String>())
                        .unwrap_or_else(|| "思考中…".into());
                    ("thinking", prompt)
                }
                "PreToolUse" => (
                    "run",
                    if tool.is_empty() {
                        "执行工具中".into()
                    } else {
                        format!("正在用 {tool}")
                    },
                ),
                "PostToolUse" => ("thinking", "思考中…".into()),
                "PostToolUseFailure" => {
                    let err = str_field(v, &["error"]).unwrap_or("执行失败");
                    (
                        "err",
                        if tool.is_empty() {
                            err.chars().take(60).collect()
                        } else {
                            format!("{tool} 失败：{}", err.chars().take(40).collect::<String>())
                        },
                    )
                }
                "PreCompact" => ("compacting", "整理上下文中…".into()),
                "Notification" => {
                    let msg = str_field(v, &["message", "title"]).unwrap_or("等你确认");
                    ("wait_input", msg.chars().take(60).collect())
                }
                "Stop" => ("done", "本轮完成".into()),
                _ => ("run", "正在跑".into()),
            };
            let mut rec = make_record("Claude Code", sid, state, text, "hook");
            rec.cwd = cwd;
            rec.pid = pid;
            rec.tool_name = if tool.is_empty() { None } else { Some(tool.into()) };
            rec.tool_preview = if preview.is_empty() { None } else { Some(preview) };
            rec.need_id = format!("claude:{sid}:{event}:{}", rec.text);
            agent_store::upsert_session(rec);
            trigger_refresh(app_handle);
            Ok("{}".into())
        }
    }
}

/// 处理 Cursor / Codex / Gemini / Windsurf 原生 Hook JSON
fn handle_agent_hook(
    agent_kind: &str,
    v: &Value,
    app_handle: &tauri::AppHandle,
) -> Result<String, String> {
    let app_name = match agent_kind {
        "cursor" => "Cursor",
        "codex" => "Codex",
        "gemini" => "Gemini",
        "windsurf" => "Windsurf",
        _ => return ingest_generic_signal(&v.to_string()).map(|_| r#"{"ok":true}"#.into()),
    };

    let event = str_field(v, &["hook_event_name", "event", "type", "hook"]).unwrap_or("");
    let sid = str_field(
        v,
        &[
            "session_id",
            "conversation_id",
            "thread_id",
            "thread-id",
            "generation_id",
        ],
    )
    .unwrap_or("default");
    let cwd = str_field(v, &["cwd", "workspace_roots", "workspace"]).map(|s| s.to_string());
    let pid = v.get("pid").and_then(|x| x.as_u64()).map(|n| n as u32);
    let tool = str_field(v, &["tool_name", "tool", "mcp_tool_name"]).unwrap_or("");
    let preview = extract_tool_preview(v);

    // 拦截类权限审批（Codex PermissionRequest / Cursor beforeShellExecution / Windsurf pre_run_command）
    let is_perm = matches!(
        event,
        "PermissionRequest" | "beforeShellExecution" | "beforeMCPExecution" | "pre_run_command"
    );
    if is_perm && inline_approval_enabled() {
        let tool_label = if !tool.is_empty() {
            tool
        } else if event.contains("Shell") || event.contains("command") {
            "Shell"
        } else {
            "MCP"
        };
        let (aid, rx) =
            agent_store::register_approval(app_name, sid, tool_label, &preview, cwd, pid);
        trigger_refresh(app_handle);

        let resp = match rx.recv_timeout(Duration::from_secs(APPROVAL_WAIT_SECS)) {
            Ok(ApprovalDecision::Allow) => match agent_kind {
                "cursor" => json!({ "permission": "allow" }).to_string(),
                "gemini" => json!({ "decision": "allow" }).to_string(),
                _ => json!({ "decision": "allow" }).to_string(),
            },
            Ok(ApprovalDecision::Deny(reason)) => {
                let msg = reason.unwrap_or_else(|| "用户在 Atoll 岛内拒绝了该操作".into());
                match agent_kind {
                    "cursor" => json!({ "permission": "deny", "userMessage": msg }).to_string(),
                    _ => json!({ "decision": "deny", "reason": msg }).to_string(),
                }
            }
            Ok(ApprovalDecision::Fallback) | Err(_) => {
                agent_store::cancel_approval(&aid);
                "{}".into()
            }
        };
        trigger_refresh(app_handle);
        return Ok(resp);
    }

    let (state, text) = match event {
        "SessionStart" => ("idle", "会话已就绪".into()),
        "SessionEnd" => {
            agent_store::end_session(app_name, sid);
            trigger_refresh(app_handle);
            return Ok("{}".into());
        }
        "beforeSubmitPrompt" | "UserPromptSubmit" => ("thinking", "思考中…".into()),
        "PreToolUse" | "BeforeTool" | "beforeShellExecution" | "beforeMCPExecution"
        | "beforeReadFile" | "pre_run_command" | "pre_write_code" | "pre_mcp_tool_use" => (
            "run",
            if tool.is_empty() {
                "执行工具中".into()
            } else {
                format!("正在用 {tool}")
            },
        ),
        "PostToolUse" | "AfterTool" | "afterFileEdit" | "post_write_code" => {
            ("thinking", "思考中…".into())
        }
        "PermissionRequest" | "Notification" => {
            let msg = str_field(v, &["message", "title"]).unwrap_or("等你确认");
            ("wait_input", msg.chars().take(60).collect())
        }
        "Stop" | "stop" | "agent-turn-complete" => {
            let msg = str_field(v, &["last_assistant_message", "last-assistant-message"])
                .map(|m| m.chars().take(40).collect::<String>())
                .unwrap_or_else(|| "本轮完成".into());
            ("done", msg)
        }
        _ => ("run", "正在跑".into()),
    };

    let mut rec = make_record(app_name, sid, state, text, "hook");
    rec.cwd = cwd;
    rec.pid = pid;
    rec.tool_name = if tool.is_empty() { None } else { Some(tool.into()) };
    rec.tool_preview = if preview.is_empty() { None } else { Some(preview) };
    rec.need_id = format!("{agent_kind}:{sid}:{event}:{}", rec.text);
    agent_store::upsert_session(rec);
    trigger_refresh(app_handle);
    Ok("{}".into())
}

fn respond(stream: &mut TcpStream, code: u16, body: &str) {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Content-Type\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn handle(mut stream: TcpStream, app: &tauri::AppHandle) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(2000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(2000)));
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > MAX_BODY {
                    respond(&mut stream, 400, r#"{"ok":false,"error":"请求头过大"}"#);
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");
    let mut content_len = 0usize;
    for l in lines {
        let low = l.to_lowercase();
        if let Some(rest) = low.strip_prefix("content-length:") {
            content_len = rest.trim().parse().unwrap_or(0);
        }
    }
    if content_len > MAX_BODY {
        respond(&mut stream, 400, r#"{"ok":false,"error":"内容过大"}"#);
        return;
    }
    if method == "OPTIONS" {
        respond(&mut stream, 204, "");
        return;
    }
    if method == "GET" && (path == "/health" || path == "/") {
        let sessions = agent_store::snapshot_sessions(crate::engine::clock::unix_ms()).len();
        let body = json!({
            "ok": true,
            "service": "atoll-agent-bridge",
            "version": 2,
            "port": current_port(),
            "inline_approval": inline_approval_enabled(),
            "sessions": sessions,
        })
        .to_string();
        respond(&mut stream, 200, &body);
        return;
    }
    if method != "POST" {
        respond(&mut stream, 404, r#"{"ok":false,"error":"仅支持 GET /health 与 POST /signal /hook/*"}"#);
        return;
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(_) => break,
        }
    }
    body.truncate(content_len);
    let text = String::from_utf8_lossy(&body).to_string();

    let result = match path {
        "/signal" | "/hook" => ingest_generic_signal(&text).map(|label| {
            crate::log_line(&format!("[agent-bridge] {label}"));
            trigger_refresh(app);
            r#"{"ok":true}"#.to_string()
        }),
        "/hook/claude" | "/hook/claude/permission" => {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("JSON 解析失败：{e}"))
                .and_then(|v| handle_claude_hook(&v, app))
        }
        "/hook/cursor" | "/hook/cursor/permission" => {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("JSON 解析失败：{e}"))
                .and_then(|v| handle_agent_hook("cursor", &v, app))
        }
        "/hook/codex" | "/hook/codex/permission" => {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("JSON 解析失败：{e}"))
                .and_then(|v| handle_agent_hook("codex", &v, app))
        }
        "/hook/gemini" | "/hook/gemini/permission" => {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("JSON 解析失败：{e}"))
                .and_then(|v| handle_agent_hook("gemini", &v, app))
        }
        "/hook/windsurf" | "/hook/windsurf/permission" => {
            serde_json::from_str::<Value>(&text)
                .map_err(|e| format!("JSON 解析失败：{e}"))
                .and_then(|v| handle_agent_hook("windsurf", &v, app))
        }
        _ => {
            respond(&mut stream, 404, r#"{"ok":false,"error":"未知路由"}"#);
            return;
        }
    };

    match result {
        Ok(resp_body) => respond(&mut stream, 200, &resp_body),
        Err(e) => {
            let msg = e.replace('"', "'");
            respond(&mut stream, 400, &format!(r#"{{"ok":false,"error":"{msg}"}}"#));
        }
    }
}

/// 启动本地多线程接收服务（端口被占用时只记日志，不影响主程序）
pub fn spawn(app: tauri::AppHandle) {
    let port = crate::config_snapshot()
        .map(|c| c.agents.bridge_port)
        .filter(|&p| p >= 1024)
        .unwrap_or(PORT);
    BOUND_PORT.store(port, Ordering::Relaxed);

    let _ = std::thread::Builder::new()
        .name("agent-bridge".into())
        .spawn(move || {
            let addr = format!("127.0.0.1:{port}");
            let listener = match TcpListener::bind(&addr) {
                Ok(l) => l,
                Err(e) => {
                    LISTENING.store(false, Ordering::Relaxed);
                    crate::log_line(&format!(
                        "[agent-bridge] 端口 {port} 绑定失败（{e}）：本地端口通道不可用，文件通道仍可用"
                    ));
                    return;
                }
            };
            LISTENING.store(true, Ordering::Relaxed);
            crate::log_line(&format!("[agent-bridge] v2 已监听 http://{addr}（多线程）"));
            for stream in listener.incoming().flatten() {
                if ACTIVE_CONNS.load(Ordering::Relaxed) >= MAX_CONNS {
                    let mut s = stream;
                    respond(&mut s, 503, r#"{"ok":false,"error":"busy"}"#);
                    continue;
                }
                let app_clone = app.clone();
                ACTIVE_CONNS.fetch_add(1, Ordering::Relaxed);
                let _ = std::thread::Builder::new()
                    .name("agent-bridge-req".into())
                    .spawn(move || {
                        handle(stream, &app_clone);
                        ACTIVE_CONNS.fetch_sub(1, Ordering::Relaxed);
                    });
            }
        });
}

/// 极速 CLI 短路转发：`atoll.exe --hook <agent>`（零 GUI 初始化，<15ms 完成转发）
/// 返回 `Some(exit_code)` 表示已作为 CLI 子命令处理完毕，main() 应直接退出。
pub fn maybe_run_cli_hook() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return None;
    }
    let route = if args[0] == "--hook" {
        let kind = args.get(1).map(|s| s.as_str()).unwrap_or("signal");
        format!("/hook/{kind}")
    } else if args[0] == "--signal" {
        "/signal".to_string()
    } else {
        return None;
    };

    // 读 stdin（Codex legacy notify 可能是最后一个命令行参数）
    let mut payload = String::new();
    if args.len() >= 3 && args[2].trim_start().starts_with('{') {
        payload = args[2].clone();
    } else {
        let _ = std::io::stdin().read_to_string(&mut payload);
    }
    let payload = payload.trim();
    if payload.is_empty() {
        return Some(0);
    }

    let port = std::env::var("ATOLL_SIGNAL_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(PORT);
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();

    // 300ms 快速建连：Atoll 没开时毫秒级静默退出，绝不卡住 Agent
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return Some(0);
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));
    // 审批类 Hook 可能需要等待用户在岛上点击，给 120s 读超时
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));

    let req = format!(
        "POST {route} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return Some(0);
    }
    let _ = stream.flush();

    let mut resp = Vec::new();
    let _ = stream.read_to_end(&mut resp);
    if let Some(pos) = resp.windows(4).position(|w| w == b"\r\n\r\n") {
        let body = String::from_utf8_lossy(&resp[pos + 4..]).trim().to_string();
        if !body.is_empty() && body != "{}" && body != r#"{"ok":true}"# {
            println!("{body}");
        }
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingest_rejects_missing_fields() {
        assert!(ingest_generic_signal("not json").is_err());
        assert!(ingest_generic_signal(r#"{"state":"run"}"#).is_err());
        assert!(ingest_generic_signal(r#"{"app":"Cursor"}"#).is_err());
    }

    #[test]
    fn ingest_accepts_session_and_cwd() {
        let ok = ingest_generic_signal(
            r#"{"app":"BridgeTestApp","session_id":"s99","state":"thinking","cwd":"C:\\Work\\Demo","text":"分析中"}"#,
        );
        assert!(ok.is_ok());
        let list = agent_store::snapshot_sessions(crate::engine::clock::unix_ms());
        assert!(list
            .iter()
            .any(|s| s.app == "BridgeTestApp" && s.session_id == "s99" && s.project.as_deref() == Some("Demo")));
        agent_store::end_session("BridgeTestApp", "s99");
    }
}
