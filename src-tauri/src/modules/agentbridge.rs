// Agent 状态桥接协议 v3（本地 HTTP + 鉴权令牌 + 原生多端 Hook + 岛内零焦点直批 + 极速 CLI 转发）
//
// 监听：http://127.0.0.1:17850（可在 config.json 的 agents.bridge_port 调整）
//
// 鉴权（v3 新增）：
//   · 启动时生成 256bit 强随机 token，写入 %APPDATA%\atoll\bridge.json（{port, token, pid}），
//     文件 ACL 仅当前用户 + SYSTEM 可读；内存另留一份供 Rust 内 CLI 短路校验。
//   · 除 GET /health（不回显敏感信息）外，所有路由必须带：
//       Authorization: Bearer <token>   或   X-Atoll-Token: <token>
//     对无法设置请求头的客户端（Claude Code 原生 HTTP Hook），也接受查询参数 ?token=<token>。
//     鉴权失败返回 401，不透露 token 与内部状态。
//   · 不再下发任何 Access-Control-Allow-Origin / 预检通配头（本地回环、非浏览器跨域场景）。
//
// 路由：
//   GET  /health                     → 服务状态与在线会话数（免鉴权）
//   POST /signal | /hook             → 通用精简协议（兼容 v1，支持 session_id / cwd / tool / pid；
//                                      v3 另接受可选 exe（可执行文件路径）与 icon（data URL），
//                                      收敛进 SessionRecord.icon_hint 供图标引擎动态追图）
//   POST /hook/claude                → Claude Code 原生 HTTP Hook（含 PermissionRequest 阻塞审批）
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
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::modules::agent_store::{
    self, ApprovalDecision, SessionRecord, DEFAULT_TTL_SECS,
};

pub const PORT: u16 = 17850;
const MAX_BODY: usize = 64 * 1024;
/// 在忙连接数上限：审批类 Hook 会长时间占住连接，槽位满时有界排队，排队超时才拒 503。
const MAX_CONNS: usize = 64;
/// 槽位排队最长等待（毫秒）：超过仍无槽位则拒绝，避免审批挂起时信号静默丢失。
const QUEUE_WAIT: Duration = Duration::from_millis(1500);
const APPROVAL_WAIT_SECS: u64 = 115;

static ACTIVE_CONNS: AtomicUsize = AtomicUsize::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);
static BOUND_PORT: AtomicU16 = AtomicU16::new(PORT);

/// 内存内的桥接凭据（与 bridge.json 一致）；CLI 短路走本进程内存，外部脚本读磁盘文件。
struct BridgeAuth {
    port: u16,
    token: String,
}

fn auth() -> &'static Mutex<BridgeAuth> {
    static AUTH: OnceLock<Mutex<BridgeAuth>> = OnceLock::new();
    AUTH.get_or_init(|| {
        let (port, token) = read_bridge_file().unwrap_or((PORT, String::new()));
        Mutex::new(BridgeAuth { port, token })
    })
}

pub fn is_listening() -> bool {
    LISTENING.load(Ordering::Relaxed)
}

pub fn current_port() -> u16 {
    if is_listening() {
        BOUND_PORT.load(Ordering::Relaxed)
    } else {
        auth().lock().map(|a| a.port).unwrap_or(PORT)
    }
}

/// 当前进程内存里的桥接 token（未初始化或为空时返回 None）。
pub fn current_token() -> Option<String> {
    auth()
        .lock()
        .ok()
        .map(|a| a.token.clone())
        .filter(|t| !t.is_empty())
}

/// bridge.json 绝对路径（供安装器 / 排错脚本读取 port + token）。
pub fn bridge_file_path() -> PathBuf {
    crate::engine::paths::data_dir().join("bridge.json")
}

fn gen_token() -> String {
    use rand_core::{OsRng, RngCore};
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn read_bridge_file() -> Option<(u16, String)> {
    let text = std::fs::read_to_string(bridge_file_path()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let port = v
        .get("port")
        .and_then(|x| x.as_u64())
        .filter(|&p| (1024..=65535).contains(&p))
        .map(|p| p as u16)
        .unwrap_or(PORT);
    let token = v
        .get("token")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if token.is_empty() {
        None
    } else {
        Some((port, token))
    }
}

/// 写出 bridge.json（临时文件 + rename 原子落盘），并在 Windows 上收紧文件 ACL。
fn write_bridge_file(port: u16, token: &str) -> Result<(), String> {
    let path = bridge_file_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let value = json!({
        "port": port,
        "token": token,
        "pid": std::process::id(),
    });
    let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    // 先收紧临时文件 ACL，再 rename 原子落盘（消除 rename 前后 ACL 宽松的时间窗）。
    #[cfg(any(windows, unix))]
    lock_down_file(&tmp);
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    #[cfg(any(windows, unix))]
    lock_down_file(&path);
    Ok(())
}

#[cfg(unix)]
fn lock_down_file(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(windows)]
fn current_user_sid_string() -> Result<String, String> {
    crate::engine::secret::current_user_sid_string()
}

#[cfg(windows)]
fn lock_down_file(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{BOOL, HLOCAL, LocalFree};
    use windows::Win32::Security::ACL;
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR,
    };

    let sid = match current_user_sid_string() {
        Ok(s) => s,
        Err(e) => {
            crate::log_line(&format!("[agent-bridge] 获取当前用户 SID 失败，bridge.json ACL 未收紧：{e}"));
            return;
        }
    };
    // D:P = 显式保护型 DACL（阻断继承）；每个 ACE 固定 5 个分号：
    // (A;ace_flags;rights;object_guid;inherit_object_guid;account_sid)
    // 仅允许当前用户 SID、SYSTEM（SY）与本地管理员组（BA）完全控制。
    let sddl = format!("D:P(A;;FA;;;{sid})(A;;FA;;;SY)(A;;FA;;;BA)");
    unsafe {
        let sddl_w: Vec<u16> = sddl.encode_utf16().chain([0u16]).collect();
        let mut sd = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
        if let Err(e) = ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            1,
            &mut sd,
            None,
        ) {
            crate::log_line(&format!("[agent-bridge] 解析 SDDL 失败：{e}"));
            return;
        }
        let mut present = BOOL(0);
        let mut defaulted = BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        if let Err(e) = GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) {
            let _ = LocalFree(HLOCAL(sd.0));
            crate::log_line(&format!("[agent-bridge] 提取 DACL 失败：{e}"));
            return;
        }
        let path_w: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain([0u16])
            .collect();
        let r = SetNamedSecurityInfoW(
            PCWSTR(path_w.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl as *const ACL),
            None,
        );
        let _ = LocalFree(HLOCAL(sd.0));
        if r.0 != 0 {
            crate::log_line(&format!(
                "[agent-bridge] bridge.json ACL 收紧失败（Win32 错误 {}）",
                r.0
            ));
        }
    }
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
        // 图标 / exe 提示由 /signal 上报时在 ingest_generic_signal 里回填；
        // 其它入口（原生 Hook 审批 / 会话跃迁）没有外部上报，兜底为 None。
        icon_hint: None,
    }
}

/// 把外部上报的 exe 路径 / 图标 data URL 收敛进单个 `icon_hint` 字段。
///
/// 为什么用 JSON 对象字符串：契约只给 SessionRecord 扩了一个可选字段，但下游图标引擎
/// （`engine/icon.rs` 的 `IconRequest`）需要分别拿到 exe 路径与图标 data URL 两个输入；
/// 序列化成小 JSON 对象既不丢信息，也不必再为 hint 拆两个结构字段。
fn build_icon_hint(exe: Option<&str>, icon: Option<&str>) -> Option<String> {
    let exe = exe.map(str::trim).filter(|s| !s.is_empty());
    let icon = icon.map(str::trim).filter(|s| !s.is_empty());
    match (exe, icon) {
        (Some(e), Some(i)) => Some(json!({ "exe": e, "icon": i }).to_string()),
        (Some(e), None) => Some(json!({ "exe": e }).to_string()),
        (None, Some(i)) => Some(json!({ "icon": i }).to_string()),
        (None, None) => None,
    }
}

/// 通用 `/signal` 解析并写入内存 SessionStore；返回 `(日志摘要, 是否本次新登记到注册表)`
pub fn ingest_generic_signal(raw: &str) -> Result<(String, bool), String> {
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
    // v3 可选图标线索：exe 路径（动态追图）与 icon data URL（外部直接给图）。
    // 缺省两者都没有时 icon_hint 保持 None，旧客户端不上报不影响既有行为。
    let exe = str_field(&v, &["exe", "executable", "exe_path"]);
    let icon = str_field(&v, &["icon", "icon_data_url", "data_url"]);
    rec.icon_hint = build_icon_hint(exe, icon);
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
    // 真实信号自动登记到注册表（跳过设置页临时测试信号 atoll-test），
    // 确保接入后「设置 → 我的 Agent」立刻显示该 Agent。
    let auto_registered = if session_id != "atoll-test" {
        crate::modules::agent_registry::ensure_registered_signal(&app, exe, icon)
    } else {
        false
    };
    Ok((label, auto_registered))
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
                agent_store::register_approval("Claude Code", sid, tool_label, &preview, cwd, pid, "hook");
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
            agent_store::register_approval(app_name, sid, tool_label, &preview, cwd, pid, "hook");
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
        401 => "Unauthorized",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Error",
    };
    // 本地回环桥接，不下发任何 CORS 头；Connection: close 逐连接复用由调用方线程承担。
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

/// 常量时间比较，避免 token 校验走普通 == 带来的时序侧信道。
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// 从查询串里取 token 参数（供不能设请求头的客户端使用）。
fn query_token(raw_path: &str) -> Option<String> {
    let query = raw_path.split('?').nth(1)?;
    for pair in query.split('&') {
        if let Some(rest) = pair.strip_prefix("token=") {
            let rest = rest.split('#').next().unwrap_or(rest);
            if !rest.is_empty() && !contains_crlf(rest) {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// 拒绝含 CR / LF 的字符串（防请求头 / 查询参数 / 命令行参数换行注入）。
fn contains_crlf(s: &str) -> bool {
    s.contains('\r') || s.contains('\n')
}

/// Host 头白名单：仅允许本机回环地址，防 DNS Rebinding 探测 /health。
/// 接受 `127.0.0.1` / `localhost` / `[::1]` 及其可选 `:port` 形式。
fn host_allowed(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.is_empty() || contains_crlf(&h) {
        return false;
    }
    // IPv6：`[::1]` 或 `[::1]:port`
    if let Some(rest) = h.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
            return false;
        };
        let v6 = &rest[..close];
        let tail = &rest[close + 1..];
        let port_ok = tail.is_empty()
            || tail
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .is_some();
        return v6 == "::1" && port_ok;
    }
    // IPv4 / localhost：剥离末尾 `:port`
    let name = match h.rfind(':') {
        Some(i) => match h[i + 1..].parse::<u16>() {
            Ok(_) => &h[..i],
            Err(_) => return false,
        },
        None => h.as_str(),
    };
    matches!(name, "127.0.0.1" | "localhost")
}

/// CLI Hook kind 白名单：未知 kind 直接拒绝，防止把路径 / 换行注入请求行。
fn cli_hook_route(kind: &str) -> Option<&'static str> {
    if contains_crlf(kind) {
        return None;
    }
    match kind {
        "claude" => Some("/hook/claude"),
        "cursor" => Some("/hook/cursor"),
        "codex" => Some("/hook/codex"),
        "gemini" => Some("/hook/gemini"),
        "windsurf" => Some("/hook/windsurf"),
        _ => None,
    }
}

/// 校验请求头 / 查询参数里的 token 是否与内存凭据一致。
fn authorized(headers: &[(String, String)], raw_path: &str, token: &str) -> bool {
    if token.is_empty() {
        return false;
    }
    let mut candidates: Vec<String> = headers
        .iter()
        .filter(|(k, _)| k == "authorization" || k == "x-atoll-token")
        .map(|(_, v)| v.clone())
        .collect();
    if let Some(q) = query_token(raw_path) {
        candidates.push(q);
    }
    candidates.iter().any(|c| {
        if contains_crlf(c) {
            return false;
        }
        let bearer = c
            .strip_prefix("Bearer ")
            .or_else(|| c.strip_prefix("bearer "))
            .unwrap_or(c);
        ct_eq(bearer.as_bytes(), token.as_bytes())
    })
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

    let mut headers: Vec<(String, String)> = Vec::new();
    let mut content_len = 0usize;
    for l in lines {
        let Some(col) = l.find(':') else { continue };
        let k = l[..col].trim().to_lowercase();
        let v = l[col + 1..].trim().to_string();
        if k == "content-length" {
            content_len = v.parse().unwrap_or(0);
        }
        headers.push((k, v));
    }
    if content_len > MAX_BODY {
        respond(&mut stream, 400, r#"{"ok":false,"error":"内容过大"}"#);
        return;
    }

    // Host 头白名单：仅允许本机回环，防 DNS Rebinding 探测 /health 等路由。
    let host = headers
        .iter()
        .find(|(k, _)| k == "host")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    if !host_allowed(host) {
        respond(&mut stream, 400, r#"{"ok":false,"error":"invalid host"}"#);
        return;
    }

    // 预检：本地回环桥接不需要 CORS 协商，直接 204 且不下发任何跨域头。
    if method == "OPTIONS" {
        respond(&mut stream, 204, "");
        return;
    }

    // 健康检查免鉴权；响应体不含 token / 凭据 / 会话明细。
    if method == "GET" && (path == "/health" || path == "/") {
        let sessions = agent_store::snapshot_sessions(crate::engine::clock::unix_ms()).len();
        let body = json!({
            "ok": true,
            "service": "atoll-agent-bridge",
            "version": 3,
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

    // 所有写路由必须鉴权
    let token = auth().lock().ok().map(|a| a.token.clone()).unwrap_or_default();
    if !authorized(&headers, raw_path, &token) {
        respond(&mut stream, 401, r#"{"ok":false,"error":"unauthorized"}"#);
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
        "/signal" | "/hook" => ingest_generic_signal(&text).map(|(label, auto_registered)| {
            crate::log_line(&format!("[agent-bridge] {label}"));
            trigger_refresh(app);
            if auto_registered {
                use tauri::Emitter;
                let _ = app.emit("atoll://cfg-changed", ());
            }
            r#"{"ok":true}"#.to_string()
        }),
        "/agents/reload" => {
            trigger_refresh(app);
            {
                use tauri::Emitter;
                let _ = app.emit("atoll://cfg-changed", ());
            }
            Ok(r#"{"ok":true}"#.to_string())
        }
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
            // 错误体统一走 serde_json 序列化，避免手写拼接时引号 / 换行破坏 JSON。
            let body = json!({ "ok": false, "error": e }).to_string();
            respond(&mut stream, 400, &body);
        }
    }
}

/// 连接槽位 RAII 守卫：Drop 时归还计数；spawn 失败或处理线程 panic 都不会泄漏槽位。
struct ConnGuard;

impl Drop for ConnGuard {
    fn drop(&mut self) {
        ACTIVE_CONNS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 槽位获取：有界排队。槽位满时最多等 `QUEUE_WAIT`，超时仍满返回 None（调用方回 503）。
fn try_acquire_conn() -> Option<ConnGuard> {
    let start = Instant::now();
    loop {
        let cur = ACTIVE_CONNS.load(Ordering::Relaxed);
        if cur >= MAX_CONNS {
            if start.elapsed() >= QUEUE_WAIT {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        if ACTIVE_CONNS
            .compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
        {
            return Some(ConnGuard);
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

    // 端口只以配置为准；bridge.json 只复用 token（已装 Hook 不必重配鉴权）。
    // 旧逻辑监听配置 port 却把 BOUND_PORT/bridge.json 写成文件里的旧端口，改端口后 Hook 会全连错端口。
    let token = read_bridge_file()
        .map(|(_, t)| t)
        .unwrap_or_else(gen_token);
    if let Ok(mut auth) = auth().lock() {
        auth.port = port;
        auth.token = token.clone();
    }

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
            // 端口确实绑定成功后再写 bridge.json，绝不把没监听的端口广告给 Hook / 外部脚本。
            if write_bridge_file(port, &token).is_err() {
                crate::log_line("[agent-bridge] bridge.json 写入失败：外部脚本将拿不到 token");
            }
            LISTENING.store(true, Ordering::Relaxed);
            crate::log_line(&format!("[agent-bridge] v3 已监听 http://{addr}（鉴权 + 有界排队）"));
            for stream in listener.incoming().flatten() {
                // 有界排队：审批挂起占住连接时，新信号先排队等槽位；排队超时才 503，避免静默丢信号。
                let Some(guard) = try_acquire_conn() else {
                    let mut s = stream;
                    respond(&mut s, 503, r#"{"ok":false,"error":"bridge busy"}"#);
                    continue;
                };
                let app_clone = app.clone();
                let _ = std::thread::Builder::new()
                    .name("agent-bridge-req".into())
                    .spawn(move || {
                        handle(stream, &app_clone);
                        // guard move 进闭包：线程正常结束 / panic 都会 Drop 归还槽位；
                        // spawn 失败时 guard 在本线程 Drop，同样归还。
                        drop(guard);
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
    let route = match args[0].as_str() {
        "--signal" => "/signal".to_string(),
        "--hook" => {
            let kind = args.get(1).map(|s| s.as_str()).unwrap_or("");
            let Some(route) = cli_hook_route(kind) else {
                // 未知 kind / 含换行：拒绝转发，静默退出，不卡住 Agent。
                return Some(0);
            };
            route.to_string()
        }
        _ => return None,
    };

    // 读 stdin（Codex legacy notify 可能是最后一个命令行参数）
    let mut payload = String::new();
    if args.len() >= 3 && args[2].trim_start().starts_with('{') {
        if contains_crlf(&args[2]) {
            return Some(0);
        }
        payload = args[2].clone();
    } else {
        let _ = std::io::stdin().read_to_string(&mut payload);
    }
    let payload = payload.trim();
    if payload.is_empty() {
        return Some(0);
    }

    // 端口优先级：环境变量 ATOLL_SIGNAL_PORT > bridge.json 记录端口 > 默认 17850。
    // token 优先级：环境变量 ATOLL_SIGNAL_TOKEN > bridge.json 记录 token；都没有则不带鉴权头。
    let (file_port, file_token) = read_bridge_file().unwrap_or((PORT, String::new()));
    // 文件 / 环境 token 若含换行（手工篡改或注入），按空凭据处理，拒绝拼进请求头。
    let file_token = if contains_crlf(&file_token) {
        String::new()
    } else {
        file_token
    };
    let port = std::env::var("ATOLL_SIGNAL_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(file_port);
    let token = std::env::var("ATOLL_SIGNAL_TOKEN")
        .ok()
        .filter(|t| !t.is_empty() && !contains_crlf(t))
        .unwrap_or(file_token);

    let addr: SocketAddr = ([127, 0, 0, 1], port).into();

    // 300ms 快速建连：Atoll 没开时毫秒级静默退出，绝不卡住 Agent
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return Some(0);
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));
    // 审批类 Hook 可能需要等待用户在岛上点击，给 120s 读超时
    let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));

    let auth_header = if token.is_empty() {
        String::new()
    } else {
        format!("Authorization: Bearer {token}\r\n")
    };
    let req = format!(
        "POST {route} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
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

/// 通知正在运行的 Atoll GUI 进程热刷新 Agent 注册表（设置页 + 灵动岛）。
/// Atoll 未运行时 300ms 内静默返回 false。
pub fn notify_reload() -> bool {
    let (file_port, file_token) = read_bridge_file().unwrap_or((PORT, String::new()));
    if file_token.is_empty() || contains_crlf(&file_token) {
        return false;
    }
    let addr: SocketAddr = ([127, 0, 0, 1], file_port).into();
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let req = format!(
        "POST /agents/reload HTTP/1.1\r\nHost: 127.0.0.1:{file_port}\r\nAuthorization: Bearer {file_token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut resp = [0u8; 64];
    let n = stream.read(&mut resp).unwrap_or(0);
    String::from_utf8_lossy(&resp[..n]).contains("200 OK")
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

    #[test]
    fn token_accepts_bearer_and_x_header_and_query() {
        let token = gen_token();
        assert_eq!(token.len(), 64);
        let bearer = vec![("authorization".to_string(), format!("Bearer {token}"))];
        assert!(authorized(&bearer, "/hook/cursor", &token));
        let x = vec![("x-atoll-token".to_string(), token.clone())];
        assert!(authorized(&x, "/signal", &token));
        assert!(authorized(&[], &format!("/hook/codex?token={token}"), &token));
    }

    #[test]
    fn token_rejects_missing_and_wrong() {
        let token = gen_token();
        let wrong = gen_token();
        assert!(!authorized(&[], "/signal", &token));
        let bad = vec![("authorization".to_string(), format!("Bearer {wrong}"))];
        assert!(!authorized(&bad, "/signal", &token));
        let malformed = vec![("authorization".to_string(), "Bearer ".to_string())];
        assert!(!authorized(&malformed, "/signal", &token));
    }

    #[test]
    fn ct_eq_is_length_sensitive_and_constant_time() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert!(!ct_eq(b"abc", b"abd"));
    }

    #[test]
    fn signal_parses_exe_icon_and_pid_into_record() {
        let ok = ingest_generic_signal(
            r#"{"app":"HintApp","session_id":"h1","state":"run","pid":4321,"exe":"C:\\Tools\\hintapp.exe","icon":"data:image/png;base64,AAAA","text":"生成中"}"#,
        );
        assert!(ok.is_ok());
        let list = agent_store::snapshot_sessions(crate::engine::clock::unix_ms());
        let rec = list
            .iter()
            .find(|s| s.app == "HintApp")
            .expect("记录必须落库");
        assert_eq!(rec.pid, Some(4321));
        let hint = rec.icon_hint.as_deref().expect("icon_hint 必须回填");
        assert!(hint.contains("hintapp.exe"));
        assert!(hint.contains("data:image/png;base64,AAAA"));
        agent_store::end_session("HintApp", "h1");
    }

    #[test]
    fn signal_without_hint_fields_keeps_icon_hint_none() {
        let ok = ingest_generic_signal(
            r#"{"app":"PlainApp","session_id":"p1","state":"thinking","text":"思考中"}"#,
        );
        assert!(ok.is_ok());
        let list = agent_store::snapshot_sessions(crate::engine::clock::unix_ms());
        let rec = list
            .iter()
            .find(|s| s.app == "PlainApp")
            .expect("记录必须落库");
        // 旧客户端不上报 exe/icon 时保持缺省 None，向后兼容
        assert!(rec.icon_hint.is_none());
        agent_store::end_session("PlainApp", "p1");
    }

    #[test]
    fn build_icon_hint_omits_empty_and_returns_none_when_absent() {
        assert!(build_icon_hint(None, None).is_none());
        assert!(build_icon_hint(Some("  "), None).is_none());
        let only_exe = build_icon_hint(Some("C:\\a.exe"), None).unwrap();
        // icon_hint 是 JSON 对象字符串：反斜杠会被转义，不能用裸子串断言
        let v: serde_json::Value =
            serde_json::from_str(&only_exe).expect("icon_hint 必须是合法 JSON 对象");
        assert_eq!(v.get("exe").and_then(|x| x.as_str()), Some("C:\\a.exe"));
        assert!(v.get("icon").is_none(), "没给图标就不能出现 icon 字段");
    }

    #[test]
    fn host_header_whitelist_allows_loopback_only() {
        // 放行：回环 IPv4 / localhost / IPv6 及其可选端口
        for ok in [
            "127.0.0.1",
            "127.0.0.1:17850",
            "localhost",
            "localhost:8080",
            "[::1]",
            "[::1]:8080",
            "LOCALHOST:17850",
        ] {
            assert!(host_allowed(ok), "应放行 Host: {ok}");
        }
        // 拒绝：DNS Rebinding / 后缀拼接 / 凭据混入 / 换行注入 / 空值
        for bad in [
            "",
            "evil.com",
            "127.0.0.1.evil.com",
            "localhost.evil.com",
            "[::1].evil.com",
            "127.0.0.1:80@evil.com",
            "localhost:80@evil.com",
            "127.0.0.1\r\nX-Forwarded: y",
            "example.com",
        ] {
            assert!(!host_allowed(bad), "必须拒绝 Host: {bad}");
        }
    }

    #[test]
    fn conn_guard_releases_slot_on_drop() {
        let before = ACTIVE_CONNS.load(Ordering::Relaxed);
        let guard = try_acquire_conn().expect("槽位未耗尽时必须获取成功");
        assert_eq!(ACTIVE_CONNS.load(Ordering::Relaxed), before + 1);
        drop(guard);
        assert_eq!(ACTIVE_CONNS.load(Ordering::Relaxed), before);
    }

    #[test]
    fn cli_hook_route_whitelist_rejects_unknown_and_crlf() {
        assert_eq!(cli_hook_route("claude"), Some("/hook/claude"));
        assert_eq!(cli_hook_route("cursor"), Some("/hook/cursor"));
        assert_eq!(cli_hook_route("codex"), Some("/hook/codex"));
        assert_eq!(cli_hook_route("gemini"), Some("/hook/gemini"));
        assert_eq!(cli_hook_route("windsurf"), Some("/hook/windsurf"));
        for bad in ["signal", "../admin", "claude\r", "claude\n", "", "hook/claude"] {
            assert!(cli_hook_route(bad).is_none(), "必须拒绝 kind: {bad}");
        }
    }

    #[test]
    fn authorized_rejects_token_with_crlf() {
        let token = gen_token();
        let bad = vec![("authorization".to_string(), format!("Bearer {token}\r\nX: 1"))];
        assert!(!authorized(&bad, "/hook/cursor", &token));
        let bad_query = format!("/hook/cursor?token={token}\r\n");
        assert!(!authorized(&[], &bad_query, &token));
    }

    #[test]
    fn error_body_is_valid_json_object() {
        // 模拟错误序列化：错误消息里带引号 / 换行也必须产出合法 JSON
        let e = r#"JSON 解析失败：unexpected char: '"'
line 1"#;
        let body = json!({ "ok": false, "error": e }).to_string();
        let v: Value = serde_json::from_str(&body).expect("错误体必须是合法 JSON");
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("unexpected char"));
    }
}
