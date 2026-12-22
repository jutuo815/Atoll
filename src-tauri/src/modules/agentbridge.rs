// Agent 状态桥接协议（本地端口 + 信号文件双通道）
//
// 协议（极简、零依赖、任何语言三行代码可接）：
//   1) 本地 HTTP：POST http://127.0.0.1:17850/signal   （/hook 等价）
//      Content-Type: application/json
//      {
//        "app": "Claude Code",          // 显示名，要和 Atoll 里的 Agent 行一致
//        "state": "thinking|wait|done|err|idle|run",
//        "text": "正在改登录页",          // 可选：一句话说明
//        "need_id": "可选：稳定 ID，用于点「去处理」不重复提醒",
//        "ttl": 300,                     // 可选：秒；超时自动作废
//        "started_at": 1766400000000,    // 可选：任务开始毫秒时间戳（或 duration_ms）
//        "duration_ms": 12345            // 可选：直接给本次任务耗时
//      }
//      GET /health → {"ok":true,...}
//   2) 文件：直接把同样的 JSON 写到 %APPDATA%\atoll\signals\<app>.json
//
// 收到后落成信号文件，通知 agents 模块立即刷新；无需重启 Atoll。
// 只监听 127.0.0.1，不对外网开放。

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use serde_json::Value;

pub const PORT: u16 = 17850;
const MAX_BODY: usize = 32 * 1024;

fn safe_name(app: &str) -> String {
    let mut out = String::new();
    for ch in app.trim().chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    let s = out.chars().take(48).collect::<String>();
    if s.is_empty() {
        "signal".into()
    } else {
        s
    }
}

/// 把一条上报正文写成信号文件；返回落盘路径
fn store_signal(raw: &str) -> Result<String, String> {
    let mut v: Value = serde_json::from_str(raw).map_err(|e| format!("不是合法 JSON：{e}"))?;
    let obj = v.as_object_mut().ok_or_else(|| "上报内容必须是 JSON 对象".to_string())?;
    // 兼容 agent 字段名
    if !obj.contains_key("app") {
        if let Some(a) = obj.get("agent").and_then(|x| x.as_str()).map(|x| x.to_string()) {
            obj.insert("app".into(), Value::String(a));
        }
    }
    let app = obj
        .get("app")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if app.is_empty() {
        return Err("缺少 app 字段（例如 Claude Code / Cursor / Codex / OpenCode）".into());
    }
    let state = obj
        .get("state")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if state.is_empty() {
        return Err("缺少 state 字段（thinking / wait / done / err / run / idle）".into());
    }
    let dir = crate::engine::paths::signals_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建信号目录失败：{e}"))?;
    let path = dir.join(format!("{}.json", safe_name(&app)));
    let tmp = dir.join(format!(".{}.tmp", safe_name(&app)));
    let out = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, out).map_err(|e| format!("写信号失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("落盘信号失败：{e}"))?;
    Ok(path.display().to_string())
}

fn respond(stream: &mut TcpStream, code: u16, body: &str) {
    let reason = match code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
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

fn handle(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1200)));
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    // 读到请求头结束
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
    let path = parts.next().unwrap_or("/");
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
        respond(
            &mut stream,
            200,
            &format!(
                r#"{{"ok":true,"service":"atoll-agent-bridge","port":{PORT},"hint":"POST /signal 或 /hook，JSON: {{app,state,text,started_at}}"}}"#
            ),
        );
        return;
    }
    if method != "POST" || !(path == "/signal" || path == "/hook" || path.starts_with("/signal?") || path.starts_with("/hook?")) {
        respond(&mut stream, 404, r#"{"ok":false,"error":"用 POST /signal 或 /hook"}"#);
        return;
    }
    // 读满 body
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
    match store_signal(&text) {
        Ok(p) => {
            crate::log_line(&format!("[agent-bridge] 收到信号 → {p}"));
            respond(&mut stream, 200, r#"{"ok":true}"#);
        }
        Err(e) => {
            let msg = e.replace('"', "'");
            respond(&mut stream, 400, &format!(r#"{{"ok":false,"error":"{msg}"}}"#));
        }
    }
}

/// 启动本地接收线程（端口被占用时只记日志，不影响主程序；文件通道仍可用）
pub fn spawn(app: tauri::AppHandle) {
    let _ = std::thread::Builder::new()
        .name("agent-bridge".into())
        .spawn(move || {
            let addr = format!("127.0.0.1:{PORT}");
            let listener = match TcpListener::bind(&addr) {
                Ok(l) => l,
                Err(e) => {
                    crate::log_line(&format!(
                        "[agent-bridge] 端口 {PORT} 绑定失败（{e}）：本地端口通道不可用，文件通道仍可用"
                    ));
                    return;
                }
            };
            crate::log_line(&format!("[agent-bridge] 已监听 http://{addr}/signal"));
            for stream in listener.incoming().flatten() {
                handle(stream);
                // 有新信号立刻让 Agent 页刷新，不等 15s 轮询
                use tauri::Manager;
                if let Some(st) = app.try_state::<crate::AtollState>() {
                    st.registry.refresh("agents");
                } else {
                    crate::log_line("[agent-bridge] 未取到 AtollState，跳过即时刷新（等下一轮轮询）");
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_name_strips_path_chars() {
        assert_eq!(safe_name("Claude Code"), "Claude-Code");
        assert_eq!(safe_name("../evil\\x"), "evilx");
        assert_eq!(safe_name("   "), "signal");
    }

    #[test]
    fn store_rejects_missing_fields() {
        assert!(store_signal("not json").is_err());
        assert!(store_signal(r#"{"state":"run"}"#).is_err(), "缺 app");
        assert!(store_signal(r#"{"app":"Cursor"}"#).is_err(), "缺 state");
    }
}