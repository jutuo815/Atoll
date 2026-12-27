//! Atoll Web Bridge（浏览器扩展 ↔ 本机 Native Messaging 宿主）
//!
//! 覆盖网页版豆包 / Gemini / ChatGPT / Kimi / 元宝 / DeepSeek / Claude：
//! 扩展侧极简规则表 + SSE 生命周期，宿主侧把事件归一化后送进统一状态机。
//!
//! 协议（Chrome Native Messaging 规范）：
//!   · 每条消息 = 4 字节小端 uint32 长度 + UTF-8 JSON 报文；
//!   · 宿主进程由浏览器按清单 `path` 拉起，经 stdin/stdout 通信；
//!   · 非法 / 超长消息安全丢弃并写日志，绝不 panic、绝不阻塞主进程与 GUI。
//!
//! 隐私边界：宿主只接收状态枚举、站点标识、会话分组键与对话标题（≤60 字符），
//! 不接触对话正文；扩展侧同样不上报正文（见 extensions/web-bridge/README.md）。

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::modules::agent_store;

/// Native Messaging 宿主名称；与扩展 background.js、注册表子键保持一致，改动必须两边同步。
pub const HOST_NAME: &str = "com.atoll.webbridge";

/// 单条消息上限：状态 + 标题报文远小于此值；超限直接丢弃，防畸形报文撑爆内存。
const MAX_MSG: usize = 64 * 1024;
/// 标题截断长度（与扩展侧 content.js 一致）
const MAX_TITLE: usize = 60;

// ── 注册表位置（当前用户，无需管理员权限）────────────────────────────────

const CHROME_HOST_KEY: &str =
    r"Software\Google\Chrome\NativeMessagingHosts\com.atoll.webbridge";
const EDGE_HOST_KEY: &str =
    r"Software\Microsoft\Edge\NativeMessagingHosts\com.atoll.webbridge";

// ── 公开 API ────────────────────────────────────────────────────────────

/// 在独立守护线程里拉起本机宿主（自身 `--webbridge-host` 子进程）。
///
/// 为什么用线程 + 子进程而不是在主线程读 stdin：Native Messaging 宿主循环是
/// 阻塞读，挂到 GUI 线程会卡住界面；放到守护线程后，主进程与窗口交互不受影响。
/// 重复调用幂等：内部用原子开关保证只拉起一次。
#[allow(dead_code)]
pub fn spawn() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }

    let _ = std::thread::Builder::new()
        .name("webbridge-host".into())
        .spawn(|| {
            // 先幂等注册一次（清单 + 注册表）；失败只记日志，不拖垮主程序。
            if let Err(e) = register_host() {
                crate::log_line(&format!("[webbridge] 宿主注册失败：{e}"));
            }
            match std::env::current_exe() {
                Ok(exe) => {
                    // 子进程以 --webbridge-host 进入 stdio 宿主循环；
                    // stdin/stdout 接管道，stderr 丢弃，避免弹黑窗 / 污染日志。
                    let child = std::process::Command::new(exe)
                        .arg("--webbridge-host")
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    match child {
                        Ok(c) => {
                            *host_child().lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
                            crate::log_line("[webbridge] 宿主子进程已拉起");
                        }
                        Err(e) => {
                            crate::log_line(&format!("[webbridge] 拉起宿主子进程失败：{e}"));
                        }
                    }
                }
                Err(e) => crate::log_line(&format!("[webbridge] 取当前 exe 失败：{e}")),
            }
        });
}

/// 宿主清单落盘路径：`%APPDATA%\atoll\webbridge-host.json`。
///
/// 路径统一走 `paths::data_dir()`，不在本模块里自己拼 APPDATA（契约 §0 / paths.rs 约定）。
pub fn host_manifest_path() -> PathBuf {
    crate::engine::paths::data_dir().join("webbridge-host.json")
}

/// 写宿主清单 + 注册 Chrome / Edge 注册表项。
///
/// 注册表默认值 = 清单 JSON 的绝对路径；清单内 `path` 指向当前 exe，`type: stdio`。
/// `allowed_origins` 不允许通配符（Chrome 硬性规定），从 `webbridge-ext-id.txt`
/// 读取确切的 `chrome-extension://<id>/`，每行一个；文件缺失时数组为空，
/// 扩展首次加载后需把 ID 补进该文件再重新注册（详见扩展 README）。
pub fn register_host() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| format!("取当前 exe 失败：{e}"))?;
    let exe_path = exe.to_string_lossy().to_string();
    let origins = read_allowed_origins();
    let manifest = build_manifest(&exe_path, &origins);

    let mpath = host_manifest_path();
    if let Some(dir) = mpath.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
    }
    std::fs::write(&mpath, manifest.as_bytes())
        .map_err(|e| format!("写宿主清单失败：{e}"))?;

    #[cfg(windows)]
    {
        register_registry(&mpath)?;
    }
    #[cfg(not(windows))]
    {
        let _ = &mpath;
    }

    Ok(format!("宿主清单已写入：{}", mpath.display()))
}

/// 对称卸载：删除 Chrome / Edge 注册表项。
///
/// 清单文件保留不删：浏览器可能仍持有句柄，强行删文件易报错；卸载清理可另行处理。
/// 由设置页「卸载宿主」命令（`agent_webbridge_unregister`）调用。
pub fn unregister_host() -> Result<(), String> {
    #[cfg(windows)]
    {
        unregister_registry()?;
    }
    Ok(())
}

/// CLI 短路：识别 `--webbridge-host`（或浏览器直接传入的宿主名）后进入 stdio 宿主循环。
///
/// 返回 `Some(exit_code)` 表示已作为宿主进程处理，调用方应直接退出；
/// `None` 表示普通启动流程，继续走 GUI。
/// 注意：本函数必须在单实例检查之前调用——浏览器拉起的宿主是独立进程，
/// 不能被「已有实例」逻辑挡掉。
pub fn maybe_run_host_cli() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let is_host = args.iter().any(|a| a == "--webbridge-host")
        || args.iter().any(|a| a == HOST_NAME);
    if !is_host {
        return None;
    }
    Some(run_host_loop())
}

// ── 内部实现 ─────────────────────────────────────────────────────────────

/// 子进程句柄留存（进程退出时随进程一起释放；不做跨进程保活）。
#[allow(dead_code)]
fn host_child() -> &'static Mutex<Option<std::process::Child>> {
    static CHILD: OnceLock<Mutex<Option<std::process::Child>>> = OnceLock::new();
    CHILD.get_or_init(|| Mutex::new(None))
}

/// 读取 `webbridge-ext-id.txt`，规整成 `chrome-extension://<id>/` origin 列表。
/// 每行一个；缺省补 `chrome-extension://` 前缀，结尾补 `/`；空行跳过。
fn read_allowed_origins() -> Vec<String> {
    let path = crate::engine::paths::data_dir().join("webbridge-ext-id.txt");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut origin = l.to_string();
            if !origin.starts_with("chrome-extension://") {
                origin = format!("chrome-extension://{origin}");
            }
            if !origin.ends_with('/') {
                origin.push('/');
            }
            origin
        })
        .collect()
}

/// 生成宿主清单 JSON（纯逻辑，便于单测）。
fn build_manifest(exe_path: &str, allowed_origins: &[String]) -> String {
    let value = serde_json::json!({
        "name": HOST_NAME,
        "description": "Atoll 网页 AI 状态上岛桥接（本机 Native Messaging 宿主）",
        "path": exe_path,
        "type": "stdio",
        "allowed_origins": allowed_origins,
    });
    // 清单内容由本函数拼装，序列化失败属于不可能路径；兜底空串不让进程 panic。
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| String::new())
}

/// 解析后的归一化事件（送到统一状态机前的中间结构）。
struct ParsedEvent {
    app: String,
    session_id: String,
    state: &'static str,
    title: String,
}

/// 解析并归一化一条上报事件；非法 JSON / 缺字段 / 未知状态返回 `None`。
///
/// 状态复用 `agent_store::normalize_state` 统一口径，避免宿主侧再写一份状态表；
/// 标题截断到 60 字符，与会话键一起不携带任何正文内容。
fn parse_event(raw: &str) -> Option<ParsedEvent> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let obj = v.as_object()?;

    let app = obj
        .get("app")
        .or_else(|| obj.get("site_label"))?
        .as_str()?
        .trim()
        .to_string();
    if app.is_empty() {
        return None;
    }

    let raw_state = obj.get("state")?.as_str()?.trim();
    let state = agent_store::normalize_state(raw_state)?;

    let session_id = obj
        .get("session_id")
        .or_else(|| obj.get("thread_id"))
        .or_else(|| obj.get("conversation_id"))
        .and_then(|x| x.as_str())
        .unwrap_or("default")
        .trim()
        .to_string();

    let mut title = obj
        .get("title")
        .or_else(|| obj.get("text"))
        .or_else(|| obj.get("message"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    title = title.chars().take(MAX_TITLE).collect();

    Some(ParsedEvent {
        app,
        session_id,
        state,
        title,
    })
}

/// 从 Reader 读一条长度前缀消息；EOF 返回 `Ok(None)`，超限/损坏返回 `Err`。
fn read_message<R: Read>(reader: &mut R) -> Result<Option<String>, String> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        // 对端正常关闭（读到末尾）：结束宿主循环，不算错误。
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(format!("读长度前缀失败：{e}")),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_MSG {
        return Err(format!("消息过长（{len} 字节 > {MAX_MSG}），丢弃"));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).map_err(|e| format!("读消息体失败：{e}"))?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    Ok(Some(text))
}

/// 按长度前缀协议写一条消息；失败向上返回，调用方决定是否结束循环。
fn write_message<W: Write>(writer: &mut W, payload: &str) -> Result<(), String> {
    let bytes = payload.as_bytes();
    let len = bytes.len() as u32;
    writer
        .write_all(&len.to_le_bytes())
        .map_err(|e| format!("写长度前缀失败：{e}"))?;
    writer
        .write_all(bytes)
        .map_err(|e| format!("写消息体失败：{e}"))?;
    writer.flush().map_err(|e| format!("刷新输出失败：{e}"))?;
    Ok(())
}

/// stdio 宿主循环：逐条读扩展事件 → 归一化 → 送统一状态机 → 回一条 ack。
///
/// 任何一条坏消息都只丢弃并记日志，循环继续；只有 stdin 关闭 / 读失败才退出。
fn run_host_loop() -> i32 {
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();

    loop {
        match read_message(&mut stdin) {
            Ok(Some(raw)) => match parse_event(&raw) {
                Some(ev) => {
                    let app_name = ev.app.clone();
                    agent_store::ingest_signal(agent_store::SignalEvent {
                        app: ev.app,
                        session_id: ev.session_id,
                        source: "web",
                        confidence: agent_store::CONF_WEB,
                        state: ev.state.to_string(),
                        text: ev.title,
                        pid: None,
                        now_ms: crate::engine::clock::unix_ms(),
                    });
                    if crate::modules::agent_registry::ensure_registered_signal(&app_name, None, None) {
                        crate::modules::agentbridge::notify_reload();
                    }
                    // ack 只回固定 JSON，不回显事件内容，避免正文在管道里留痕。
                    let _ = write_message(&mut stdout, r#"{"ok":true}"#);
                }
                None => {
                    crate::log_line("[webbridge] 丢弃非法事件（缺字段 / 未知状态 / 非 JSON）");
                    let _ = write_message(&mut stdout, r#"{"ok":false,"error":"invalid event"}"#);
                }
            },
            Ok(None) => break, // 浏览器关闭连接
            Err(e) => {
                crate::log_line(&format!("[webbridge] 读取终止：{e}"));
                break;
            }
        }
    }
    0
}

// ── Windows 注册表读写 ───────────────────────────────────────────────────

#[cfg(windows)]
fn register_registry(manifest_path: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };

    let subkeys = [CHROME_HOST_KEY, EDGE_HOST_KEY];
    // 清单路径写成 REG_SZ（宽字符 + 结尾 NUL），字节数按 UTF-16 计。
    let wide_path: Vec<u16> = manifest_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    for sub in subkeys {
        let sub_w: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let mut hkey = HKEY::default();
            // 键不存在则创建；只需要写值权限，不开多余的子键权限。
            let rc = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                0,
                PCWSTR(std::ptr::null()),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            );
            if rc != ERROR_SUCCESS {
                return Err(format!("打开注册表项失败 {sub}：{}", rc.0));
            }
            // 默认值（value name 为 null）= 清单绝对路径。
            let data = std::slice::from_raw_parts(
                wide_path.as_ptr() as *const u8,
                wide_path.len() * 2,
            );
            let rc = RegSetValueExW(
                hkey,
                PCWSTR(std::ptr::null()),
                0,
                REG_SZ,
                Some(data),
            );
            let _ = RegCloseKey(hkey);
            if rc != ERROR_SUCCESS {
                return Err(format!("写注册表值失败 {sub}：{}", rc.0));
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn unregister_registry() -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegDeleteKeyExW, HKEY_CURRENT_USER, KEY_ALL_ACCESS};

    let subkeys = [CHROME_HOST_KEY, EDGE_HOST_KEY];
    for sub in subkeys {
        let sub_w: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let rc = RegDeleteKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                KEY_ALL_ACCESS.0,
                0,
            );
            // 2 = 键不存在，视为已卸载，不算失败。
            if rc != ERROR_SUCCESS && rc.0 != 2 {
                return Err(format!("删注册表项失败 {sub}：{}", rc.0));
            }
        }
    }
    Ok(())
}

// ── 单测（纯逻辑，不触碰真实注册表 / 状态机落盘）─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_prefix_roundtrip() {
        let payload = r#"{"app":"网页豆包","state":"run","title":"测试"}"#;
        let mut buf: Vec<u8> = Vec::new();
        write_message(&mut buf, payload).expect("写长度前缀消息应成功");

        let mut cursor = std::io::Cursor::new(buf);
        let decoded = read_message(&mut cursor)
            .expect("读回消息应成功")
            .expect("不应是 EOF");
        assert_eq!(decoded, payload);
    }

    #[test]
    fn oversized_message_is_rejected() {
        // 构造一条声明超长的消息：长度前缀 = MAX_MSG + 1，不分配对应正文。
        let mut buf = Vec::new();
        let len = (MAX_MSG as u32) + 1;
        buf.extend_from_slice(&len.to_le_bytes());

        let mut cursor = std::io::Cursor::new(buf);
        let err = read_message(&mut cursor).expect_err("超长消息必须拒绝");
        assert!(err.contains("过长"), "错误信息应说明超长：{err}");
    }

    #[test]
    fn manifest_json_keeps_required_fields() {
        let manifest = build_manifest(r"C:\Atoll\atoll.exe", &[
            "chrome-extension://abc123/".to_string(),
        ]);
        let v: serde_json::Value = serde_json::from_str(&manifest).expect("清单必须是合法 JSON");
        assert_eq!(v["name"].as_str(), Some(HOST_NAME));
        assert_eq!(v["type"].as_str(), Some("stdio"));
        assert_eq!(v["path"].as_str(), Some(r"C:\Atoll\atoll.exe"));
        assert_eq!(
            v["allowed_origins"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            v["allowed_origins"][0].as_str(),
            Some("chrome-extension://abc123/")
        );
    }

    #[test]
    fn parse_event_normalizes_state_and_truncates_title() {
        let long_title = "测".repeat(MAX_TITLE + 40);
        let raw = format!(
            r#"{{"app":"DeepSeek","session_id":"ds:/chat/1","state":"RUNNING","title":"{long_title}"}}"#
        );
        let ev = parse_event(&raw).expect("合法事件应解析成功");
        assert_eq!(ev.app, "DeepSeek");
        assert_eq!(ev.session_id, "ds:/chat/1");
        assert_eq!(ev.state, "run"); // 大写 / 近义词归一化到细态 run
        assert_eq!(ev.title.chars().count(), MAX_TITLE);
    }

    #[test]
    fn parse_event_rejects_unknown_state() {
        let raw = r#"{"app":"Kimi","state":"exploding","title":"x"}"#;
        assert!(parse_event(raw).is_none(), "未知状态必须丢弃");
    }

    #[test]
    fn parse_event_defaults_session_id_when_missing() {
        let raw = r#"{"app":"Claude","state":"done","title":"完成"}"#;
        let ev = parse_event(raw).expect("缺 session_id 不应报错");
        assert_eq!(ev.session_id, "default");
        assert_eq!(ev.state, "done");
        assert_eq!(ev.title, "完成");
    }
}
