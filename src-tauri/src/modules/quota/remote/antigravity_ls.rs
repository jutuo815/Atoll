// Antigravity 本机 language_server 直连（免 CLI、免登录、毫秒级）
//
// Antigravity 桌面端运行时会在 %USERPROFILE%\.gemini\antigravity\daemon\hub_<port>.json
// 写入语言服务器的 HTTP 端口与 CSRF token；对其 gRPC 方法
//   exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary
// 发一个空请求即可拿到按模型分组（Gemini / Claude & GPT）的 5h 与周剩余配额及重置时间。
// 服务端同时兼容 HTTP/1.1 传输 gRPC 帧，因此直接用 ureq 发二进制帧即可，无需引入 h2/tonic。

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

use super::common::*;
use crate::modules::quota::schema::level_of;

const GRPC_PATH: &str =
    "/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary";

/// 拒绝含 CR / LF 的凭据 / 参数（防请求头换行注入）。
fn contains_crlf(s: &str) -> bool {
    s.contains('\r') || s.contains('\n')
}

fn reject_crlf(token: &str) -> Result<(), String> {
    if contains_crlf(token) {
        Err("csrf token 含非法换行字符".into())
    } else {
        Ok(())
    }
}

// ── 极简 protobuf 线格式解析 ────────────────────────────────────────────────

#[derive(Debug, Clone)]
enum Pb {
    Varint(u64),
    Fixed32([u8; 4]),
    Fixed64,
    Bytes(Vec<u8>),
}

fn read_varint(b: &[u8], mut i: usize) -> Option<(u64, usize)> {
    let mut r: u64 = 0;
    let mut shift = 0u32;
    loop {
        let c = *b.get(i)?;
        i += 1;
        r |= ((c & 0x7f) as u64) << shift;
        if c & 0x80 == 0 {
            return Some((r, i));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
}

/// 解析一层 protobuf 字段；遇到未知 wire type 时停止（返回已解析部分）。
fn pb_fields(b: &[u8]) -> Vec<(u32, Pb)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let Some((tag, ni)) = read_varint(b, i) else { break };
        i = ni;
        let field = (tag >> 3) as u32;
        match tag & 7 {
            0 => {
                let Some((v, ni)) = read_varint(b, i) else { break };
                i = ni;
                out.push((field, Pb::Varint(v)));
            }
            1 => {
                if i + 8 > b.len() {
                    break;
                }
                let _ = &b[i..i + 8];
                i += 8;
                out.push((field, Pb::Fixed64));
            }
            2 => {
                let Some((len, ni)) = read_varint(b, i) else { break };
                i = ni;
                let len = len as usize;
                if i + len > b.len() {
                    break;
                }
                out.push((field, Pb::Bytes(b[i..i + len].to_vec())));
                i += len;
            }
            5 => {
                if i + 4 > b.len() {
                    break;
                }
                let mut a = [0u8; 4];
                a.copy_from_slice(&b[i..i + 4]);
                i += 4;
                out.push((field, Pb::Fixed32(a)));
            }
            _ => break,
        }
    }
    out
}

fn pb_str(p: &Pb) -> Option<String> {
    match p {
        Pb::Bytes(b) => Some(String::from_utf8_lossy(b).to_string()),
        _ => None,
    }
}

fn pb_bytes(p: &Pb) -> Option<&[u8]> {
    match p {
        Pb::Bytes(b) => Some(b.as_slice()),
        _ => None,
    }
}

/// 从 gRPC 响应体（5 字节帧头 + protobuf）取出第一条消息体。
fn grpc_first_message(body: &[u8]) -> Option<&[u8]> {
    if body.len() < 5 {
        return None;
    }
    let len = u32::from_be_bytes([body[1], body[2], body[3], body[4]]) as usize;
    let end = (5 + len).min(body.len());
    body.get(5..end)
}

/// 解析 RetrieveUserQuotaSummary 响应 → 与 agy CLI 相同的 groups/windows 行结构。
fn parse_antigravity_ls_quota(proto: &[u8], now_ms: i64) -> Option<Value> {
    let outer = pb_fields(proto);
    let root = outer
        .iter()
        .find(|(f, _)| *f == 1)
        .and_then(|(_, p)| pb_bytes(p))?;
    let root_fields = pb_fields(root);

    let mut out_groups = Vec::new();
    let mut flat_windows = Vec::new();
    let mut worst: Option<(f64, String, Option<i64>)> = None;

    for (f, p) in &root_fields {
        if *f != 2 {
            continue;
        }
        let Some(group_bytes) = pb_bytes(p) else { continue };
        let gfields = pb_fields(group_bytes);
        let mut gname = String::new();
        let mut wins = Vec::new();
        for (gf, gp) in &gfields {
            match gf {
                2 => {
                    if let Some(s) = pb_str(gp) {
                        gname = s;
                    }
                }
                1 => {
                    let Some(bucket) = pb_bytes(gp) else { continue };
                    let bfields = pb_fields(bucket);
                    let mut id = String::new();
                    let mut window = String::new();
                    let mut frac: Option<f64> = None;
                    let mut reset_epoch: Option<i64> = None;
                    for (bf, bp) in &bfields {
                        match (bf, bp) {
                            (1, Pb::Bytes(_)) => id = pb_str(bp).unwrap_or_default(),
                            (3, Pb::Bytes(_)) => window = pb_str(bp).unwrap_or_default(),
                            (4, Pb::Fixed32(a)) => frac = Some(f32::from_le_bytes(*a) as f64),
                            (6, Pb::Bytes(_)) => {
                                // ResetTime { 1: epoch seconds }
                                if let Some(sub) = pb_bytes(bp) {
                                    for (rf, rp) in pb_fields(sub) {
                                        if rf == 1 {
                                            if let Pb::Varint(v) = rp {
                                                reset_epoch = Some(v as i64);
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    let frac = frac?.clamp(0.0, 1.0);
                    let pct_f = frac * 100.0;
                    let pct = pct_f.round() as i64;
                    let low_w = window.to_ascii_lowercase();
                    let low_id = id.to_ascii_lowercase();
                    let (label, span_ms) = if low_w.contains("week") || low_id.contains("week") {
                        ("周", 7 * 86_400_000i64)
                    } else if low_w.contains("5h") || low_id.contains("5h") {
                        ("5h", 5 * 3_600_000i64)
                    } else if !window.is_empty() {
                        (window.as_str(), 5 * 3_600_000i64)
                    } else {
                        ("额度", 5 * 3_600_000i64)
                    };
                    let reset_at_ms = reset_epoch.map(|e| e * 1000);
                    let reset = reset_epoch
                        .map(|e| format_countdown_secs(e - now_ms / 1000))
                        .unwrap_or_default();
                    let (time_pct, pace, eta) = match reset_epoch {
                        Some(e) => compute_pace(1.0 - frac, pct, e * 1000 - now_ms, span_ms),
                        None => (None, "ok", String::new()),
                    };
                    if worst.as_ref().map(|(w, _, _)| pct_f < *w).unwrap_or(true) {
                        worst = Some((pct_f, reset.clone(), reset_at_ms));
                    }
                    let w_obj = json!({
                        "label": label,
                        "pct": pct,
                        "level": level_of(pct_f),
                        "reset": reset,
                        "reset_at": reset_at_ms,
                        "time_pct": time_pct,
                        "pace": pace,
                        "eta": eta,
                    });
                    flat_windows.push(w_obj.clone());
                    wins.push(w_obj);
                }
                _ => {}
            }
        }
        if !wins.is_empty() {
            out_groups.push(json!({
                "name": if gname.is_empty() { "Models".to_string() } else { gname },
                "windows": wins,
            }));
        }
    }

    let (best_pct, best_reset, best_reset_at) = worst?;
    let mut row = percent_row(best_pct.round() as i64, best_reset, "", "Antigravity 本机");
    row["groups"] = json!(out_groups);
    row["windows"] = json!(flat_windows);
    row["reset_at"] = json!(best_reset_at);
    Some(row)
}

// ── 发现本机 language_server 守护进程 ───────────────────────────────────────

#[derive(Debug, Clone)]
pub struct LsEndpoint {
    pub port: u16,
    pub csrf_token: String,
}

fn daemon_dir(home: &Path) -> PathBuf {
    home.join(".gemini").join("antigravity").join("daemon")
}

/// 扫描 daemon/hub_*.json，按文件修改时间倒序返回可用端点（端口 > 0 且带 csrfToken）。
pub fn discover_endpoints(home: &Path) -> Vec<LsEndpoint> {
    let dir = daemon_dir(home);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.starts_with("hub_") && name.ends_with(".json")
        })
        .filter_map(|e| {
            let t = e.metadata().ok()?.modified().ok()?;
            Some((t, e.path()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));

    let mut out = Vec::new();
    for (_, path) in files {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
        let port = v
            .get("httpPort")
            .and_then(|x| x.as_u64())
            .or_else(|| v.get("httpsPort").and_then(|x| x.as_u64()))
            .unwrap_or(0) as u16;
        let token = v
            .get("csrfToken")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        if port > 0 && !token.is_empty() && !contains_crlf(&token) {
            out.push(LsEndpoint { port, csrf_token: token });
        }
    }
    out
}

/// 解码 chunked 传输体（容忍服务端省略结尾 0 长度块的非标准实现）。
fn decode_chunked(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = b.windows(2).position(|w| w == b"\r\n") {
        let line = String::from_utf8_lossy(&b[..pos]);
        let size_str = line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_str, 16) else { break };
        if size == 0 {
            break;
        }
        let start = pos + 2;
        // start + size 用 checked_add，避免超大分块长度溢出导致越界读。
        let Some(end) = start.checked_add(size) else {
            break;
        };
        if end > b.len() {
            out.extend_from_slice(&b[start..]);
            break;
        }
        out.extend_from_slice(&b[start..end]);
        b = &b[end..];
        if b.starts_with(b"\r\n") {
            b = &b[2..];
        }
    }
    out
}

/// 本机回环 raw HTTP/1.1 POST：不走 ureq（其 chunked 解码器对 language_server 的非标准分块响应会报错）。
fn raw_local_post(port: u16, token: &str) -> Result<Vec<u8>, String> {
    use std::io::{Read, Write};
    reject_crlf(token)?;
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(300))
        .map_err(|e| format!("端口 {port} 未监听：{e}"))?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(2500)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(1500)));
    let frame: [u8; 5] = [0, 0, 0, 0, 0]; // 空 protobuf 消息：压缩位 0 + 长度 0
    let req = format!(
        "POST {GRPC_PATH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/grpc\r\nTE: trailers\r\nx-codeium-csrf-token: {token}\r\nContent-Length: 5\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(&frame).map_err(|e| e.to_string())?;
    let _ = stream.flush();
    let mut buf = Vec::new();
    let _ = stream.read_to_end(&mut buf);
    let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("language_server 响应不完整".into());
    };
    let head = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
    let status_ok = head.starts_with("http/1.1 200") || head.starts_with("http/1.0 200");
    if !status_ok {
        return Err(format!(
            "language_server 返回异常状态：{}",
            head.lines().next().unwrap_or("")
        ));
    }
    let body = &buf[split + 4..];
    if head.contains("transfer-encoding: chunked") {
        Ok(decode_chunked(body))
    } else {
        Ok(body.to_vec())
    }
}

fn query_ls(ep: &LsEndpoint) -> Result<Vec<u8>, String> {
    let body = raw_local_post(ep.port, &ep.csrf_token)?;
    let msg = grpc_first_message(&body)
        .ok_or_else(|| "language_server 响应帧为空".to_string())?;
    Ok(msg.to_vec())
}

/// Antigravity 本机直连行：进程在跑就能拿到各模型分组的 5h / 周配额。
pub fn antigravity_ls_row() -> Option<Value> {
    let home = crate::modules::quota::local::home_dir();
    let endpoints = discover_endpoints(&home);
    if endpoints.is_empty() {
        return None;
    }
    cached_remote("ls:antigravity", || {
        let mut last_err = String::from("未发现可用的 language_server 端口");
        for ep in &endpoints {
            match query_ls(ep) {
                Ok(proto) => {
                    let now = crate::engine::clock::unix_ms();
                    if let Some(row) = parse_antigravity_ls_quota(&proto, now) {
                        return Ok(row);
                    }
                    last_err = "language_server 配额字段为空".to_string();
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    })
}

/// 桌面端是否正在运行（daemon 描述文件存在）。
#[allow(dead_code)]
pub fn ls_available() -> bool {
    let home = crate::modules::quota::local::home_dir();
    !discover_endpoints(&home).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用真实抓包得到的字段布局构造一个 3 字段的小响应，验证解析器。
    fn pb_bytes_field(field: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![((field << 3) | 2) as u8];
        let mut len = payload.len();
        while len >= 0x80 {
            out.push(((len & 0x7f) as u8) | 0x80);
            len >>= 7;
        }
        out.push(len as u8);
        out.extend_from_slice(payload);
        out
    }

    fn bucket(id: &str, window: &str, frac: f32, reset_epoch: Option<i64>) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(pb_bytes_field(1, id.as_bytes()));
        b.extend(pb_bytes_field(2, b"Weekly Limit Remaining"));
        b.extend(pb_bytes_field(3, window.as_bytes()));
        b.push((4 << 3) | 5);
        b.extend_from_slice(&frac.to_le_bytes());
        if let Some(ep) = reset_epoch {
            let mut rt = vec![1 << 3];
            let mut v = ep as u64;
            loop {
                let mut c = (v & 0x7f) as u8;
                v >>= 7;
                if v > 0 {
                    c |= 0x80;
                }
                rt.push(c);
                if v == 0 {
                    break;
                }
            }
            b.extend(pb_bytes_field(6, &rt));
        }
        b
    }

    #[test]
    fn parse_quota_summary_groups_and_windows() {
        let now_ms = 1_798_000_000_000i64;
        let mut g1 = Vec::new();
        g1.extend(pb_bytes_field(1, &bucket("gemini-weekly", "weekly", 0.5, Some(1_798_362_583))));
        g1.extend(pb_bytes_field(1, &bucket("gemini-5h", "5h", 1.0, Some(1_798_020_947))));
        g1.extend(pb_bytes_field(2, b"Gemini Models"));
        let mut g2 = Vec::new();
        g2.extend(pb_bytes_field(1, &bucket("3p-weekly", "weekly", 0.25, None)));
        g2.extend(pb_bytes_field(2, b"Claude and GPT models"));
        let mut root = Vec::new();
        root.extend(pb_bytes_field(2, &g1));
        root.extend(pb_bytes_field(2, &g2));
        root.extend(pb_bytes_field(3, b"note"));
        let proto = pb_bytes_field(1, &root);

        let row = parse_antigravity_ls_quota(&proto, now_ms).unwrap();
        assert_eq!(row["kind"], "percent");
        assert_eq!(row["pct"], 25);
        assert_eq!(row["source"], "Antigravity 本机");
        assert_eq!(row["groups"].as_array().unwrap().len(), 2);
        assert_eq!(row["groups"][0]["name"], "Gemini Models");
        assert_eq!(row["groups"][0]["windows"][0]["label"], "周");
        assert_eq!(row["groups"][0]["windows"][0]["pct"], 50);
        assert_eq!(row["groups"][0]["windows"][1]["label"], "5h");
        assert_eq!(row["groups"][1]["windows"][0]["label"], "周");
    }

    #[test]
    fn grpc_frame_extracts_message() {
        let body = vec![0, 0, 0, 0, 3, 10, 20, 30];
        assert_eq!(grpc_first_message(&body).unwrap(), &[10, 20, 30]);
        assert!(grpc_first_message(&[0, 0]).is_none());
    }

    #[test]
    fn chunked_decode_reassembles_blocks() {
        let body = b"3\r\nabc\r\n2\r\nde\r\n0\r\n";
        assert_eq!(decode_chunked(body), b"abcde");
    }

    #[test]
    fn chunked_decode_overflow_does_not_panic() {
        // 分块长度接近 usize::MAX：checked_add 溢出必须安全退出，不越界读。
        let body = b"ffffffffffffffff\r\nabc";
        assert!(decode_chunked(body).is_empty());
    }

    #[test]
    fn chunked_decode_truncates_when_size_exceeds_body() {
        let body = b"100\r\nab";
        let out = decode_chunked(body);
        assert_eq!(out, b"ab");
    }

    #[test]
    fn csrf_token_rejects_crlf() {
        assert!(reject_crlf("abc123").is_ok());
        assert!(reject_crlf("abc\r").is_err());
        assert!(reject_crlf("abc\ndef").is_err());
    }

    /// 本机若正在运行 Antigravity 桌面端，真实查询一次 language_server（未运行则跳过）。
    #[test]
    fn live_language_server_returns_quota_when_running() {
        let home = crate::modules::quota::local::home_dir();
        let eps = discover_endpoints(&home);
        // hub_*.json 可能是历史残留：先确认端口真的可连，不可连则视为未运行跳过
        let live = eps.iter().any(|e| {
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], e.port)),
                std::time::Duration::from_millis(200),
            )
            .is_ok()
        });
        if !live {
            return;
        }
        let row = antigravity_ls_row().expect("language_server 在线时应能取到配额");
        assert_eq!(row["source"], "Antigravity 本机");
        assert!(row["groups"].as_array().map(|g| !g.is_empty()).unwrap_or(false));
    }
}