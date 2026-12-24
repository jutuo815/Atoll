// remote/common.rs - shared helpers: CLI/HTTP, 系统代理继承, 错误透传, time formatting, row builders, pace, remote cache wrapper.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::modules::quota::accounts;
use crate::modules::quota::schema::level_of;
pub(crate) const HTTP_TIMEOUT: Duration = Duration::from_millis(6_000);
/// 本地 CLI（agy usage 等）单次执行截止时间，超时 kill + wait 回收，避免子进程挂死拖住额度刷新。
pub const CLI_TIMEOUT: Duration = Duration::from_secs(5);

/// 带超时的子进程执行：spawn 后轮询 try_wait，到期 kill 并 wait 回收退出码。
/// stdout/stderr 各起一个读取线程兜底，防止子进程写满管道后双向阻塞。
pub(crate) fn run_cli_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<Output, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("启动命令失败：{e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_reader = std::thread::spawn(move || {
        let mut v: Vec<u8> = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut v);
        }
        v
    });
    let err_reader = std::thread::spawn(move || {
        let mut v: Vec<u8> = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut v);
        }
        v
    });

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = out_reader.join().unwrap_or_default();
                let stderr = err_reader.join().unwrap_or_default();
                return Ok(Output { status, stdout, stderr });
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_reader.join();
                    let _ = err_reader.join();
                    return Err(format!("命令执行超时（{}s）", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("等待命令进程失败：{e}")),
        }
    }
}

// ── 系统代理继承 ────────────────────────────────────────────────────────────
//
// ureq 2 默认只认 HTTP_PROXY/HTTPS_PROXY 环境变量，不读 Windows「Internet 选项」里的
// 系统代理（注册表 HKCU\...\Internet Settings）。Clash / v2rayN 等绝大多数用户只开系统代理，
// 因此这里统一构造 Agent：环境变量 → 用户自定义 → 注册表系统代理。

static CUSTOM_PROXY: OnceLock<Mutex<String>> = OnceLock::new();

/// 设置页「自定义代理 URL」写入（留空表示自动跟随环境变量 / 系统代理）。
pub fn set_custom_proxy(url: &str) {
    let m = CUSTOM_PROXY.get_or_init(|| Mutex::new(String::new()));
    if let Ok(mut g) = m.lock() {
        *g = url.trim().to_string();
    }
}

fn custom_proxy() -> Option<String> {
    CUSTOM_PROXY
        .get_or_init(|| Mutex::new(String::new()))
        .lock()
        .ok()
        .map(|g| g.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProxyInfo {
    /// 完整代理 URL，例如 http://127.0.0.1:7890
    pub url: String,
    /// 绕过代理的主机片段（来自 ProxyOverride）
    pub bypass: Vec<String>,
}

fn normalize_proxy(raw: &str) -> Option<String> {
    let s = raw.trim().trim_matches('"');
    if s.is_empty() {
        return None;
    }
    if s.contains("://") {
        return Some(s.to_string());
    }
    Some(format!("http://{s}"))
}

/// 解析 Windows ProxyServer：可能是 `127.0.0.1:7890`，也可能是 `http=host:port;https=host:port;socks=...`
pub fn parse_proxy_server(raw: &str, is_https: bool) -> Option<String> {
    let raw = raw.trim().trim_matches('"');
    if raw.is_empty() {
        return None;
    }
    if !raw.contains('=') {
        return normalize_proxy(raw);
    }
    let mut http_val = None;
    let mut https_val = None;
    let mut socks_val = None;
    for part in raw.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "https" => https_val = normalize_proxy(val),
            "http" => http_val = normalize_proxy(val),
            "socks" => socks_val = normalize_proxy(val).map(|u| u.replacen("http://", "socks5://", 1)),
            _ => {}
        }
    }
    if is_https {
        // https 目标优先 https=，其次 http=，最后 socks=
        https_val.or(http_val).or(socks_val)
    } else {
        http_val.or(https_val).or(socks_val)
    }
}

fn env_proxy(is_https: bool) -> Option<String> {
    let keys: [&str; 3] = if is_https {
        ["HTTPS_PROXY", "https_proxy", "ALL_PROXY"]
    } else {
        ["HTTP_PROXY", "http_proxy", "ALL_PROXY"]
    };
    for k in keys {
        if let Ok(v) = std::env::var(k) {
            if let Some(u) = normalize_proxy(&v) {
                return Some(u);
            }
        }
    }
    if is_https {
        if let Ok(v) = std::env::var("all_proxy") {
            return normalize_proxy(&v);
        }
    }
    None
}

/// 读取注册表值（`reg query`），返回 REG_SZ / REG_DWORD 的原始字符串。
#[cfg(windows)]
fn reg_value(name: &str) -> Option<String> {
    let mut cmd = Command::new("reg");
    cmd.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
        "/v",
        name,
    ]);
    // 后台轮询不能弹黑框：CREATE_NO_WINDOW
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with(name) {
            continue;
        }
        if let Some(pos) = line.find("REG_SZ").or_else(|| line.find("REG_DWORD")).or_else(|| line.find("REG_EXPAND_SZ")) {
            let kind_len = if line[pos..].starts_with("REG_EXPAND_SZ") { 13 } else { 7 };
            return Some(line[pos + kind_len..].trim().to_string());
        }
    }
    None
}

#[cfg(not(windows))]
fn reg_value(_name: &str) -> Option<String> {
    None
}

fn registry_proxy(is_https: bool) -> Option<ProxyInfo> {
    let enabled = reg_value("ProxyEnable")?;
    let is_on = enabled.trim() == "1" || enabled.trim().eq_ignore_ascii_case("0x1");
    if !is_on {
        return None;
    }
    let server = reg_value("ProxyServer")?;
    let url = parse_proxy_server(&server, is_https)?;
    let bypass = reg_value("ProxyOverride")
        .map(|s| {
            s.split(';')
                .map(|x| x.trim().to_ascii_lowercase())
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Some(ProxyInfo { url, bypass })
}

/// 解析当前生效的代理（环境变量 > 自定义 > Windows 系统代理）。短缓存，避免每次请求都起 reg.exe。
pub fn resolve_proxy(is_https: bool) -> Option<ProxyInfo> {
    if let Some(u) = env_proxy(is_https) {
        return Some(ProxyInfo { url: u, bypass: Vec::new() });
    }
    if let Some(u) = custom_proxy() {
        return Some(ProxyInfo { url: u, bypass: Vec::new() });
    }
    type ProxyCache = Option<(Instant, [Option<ProxyInfo>; 2])>;
    static CACHE: OnceLock<Mutex<ProxyCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let idx = usize::from(is_https);
    if let Ok(g) = cache.lock() {
        if let Some((at, vals)) = g.as_ref() {
            if at.elapsed() < Duration::from_secs(10) {
                return vals[idx].clone();
            }
        }
    }
    let mut vals = [None, None];
    vals[0] = registry_proxy(false);
    vals[1] = registry_proxy(true);
    let picked = vals[idx].clone();
    if let Ok(mut g) = cache.lock() {
        *g = Some((Instant::now(), vals));
    }
    picked
}

fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or(rest);
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = if host.starts_with('[') {
        host.split(']').next().unwrap_or(host).trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host.to_ascii_lowercase()
}

fn bypassed(host: &str, bypass: &[String]) -> bool {
    if host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "0.0.0.0" {
        return true;
    }
    for b in bypass {
        if b == "<local>" {
            if !host.contains('.') {
                return true;
            }
            continue;
        }
        if let Some(suffix) = b.strip_prefix("*.") {
            if host == suffix || host.ends_with(&format!(".{suffix}")) {
                return true;
            }
        } else if let Some(suffix) = b.strip_prefix('.') {
            if host == suffix || host.ends_with(&format!(".{suffix}")) {
                return true;
            }
        } else if b == host {
            return true;
        }
    }
    false
}

/// 按目标 URL 构造读取了系统代理的 ureq Agent。构建失败时退回直连，绝不 panic。
pub fn build_http_agent_for(url: &str) -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new().timeout(HTTP_TIMEOUT);
    let is_https = url.to_ascii_lowercase().starts_with("https://");
    if let Some(px) = resolve_proxy(is_https) {
        let host = host_of(url);
        if !bypassed(&host, &px.bypass) {
            if let Ok(proxy) = ureq::Proxy::new(&px.url) {
                builder = builder.proxy(proxy);
            }
        }
    }
    builder.build()
}

/// 剥离代理 URL 中的 `user:password@` 凭据信息，防止在设置页 DOM 或诊断日志中暴露。
pub fn redact_proxy_url(url: &str) -> String {
    let trimmed = url.trim();
    if let Some(scheme_pos) = trimmed.find("://") {
        let (scheme, rest) = trimmed.split_at(scheme_pos + 3);
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(authority_end);
        if let Some(at_pos) = authority.rfind('@') {
            let host = &authority[at_pos + 1..];
            return format!("{scheme}***@{host}{tail}");
        }
    }
    trimmed.to_string()
}

/// 当前生效代理的一句话描述（设置页展示用，自动脱敏代理凭据）。
pub fn system_proxy_summary() -> String {
    match resolve_proxy(true) {
        Some(px) => format!("{}（{}）", redact_proxy_url(&px.url), proxy_source()),
        None => "直连（未检测到环境变量或系统代理）".to_string(),
    }
}

fn proxy_source() -> &'static str {
    if env_proxy(true).is_some() {
        "环境变量"
    } else if custom_proxy().is_some() {
        "自定义"
    } else {
        "系统代理"
    }
}

/// 设置页「连通性测试」用：返回当前生效的代理描述与一次探测结果。
pub fn probe_network(url: &str) -> Value {
    let target = if url.trim().is_empty() {
        "https://api.openai.com/"
    } else {
        url.trim()
    };
    let is_https = target.to_ascii_lowercase().starts_with("https://");
    let px = resolve_proxy(is_https);
    let started = Instant::now();
    let agent = build_http_agent_for(target);
    let result = agent.get(target).call();
    let (ok, detail) = match result {
        Ok(resp) => (true, format!("HTTP {}", resp.status())),
        Err(ureq::Error::Status(code, _)) => (true, format!("HTTP {code}（网络可达）")),
        Err(e) => (false, e.to_string()),
    };
    json!({
        "ok": ok,
        "detail": detail,
        "ms": started.elapsed().as_millis() as u64,
        "proxy": px.as_ref().map(|p| redact_proxy_url(&p.url)),
        "proxy_source": if env_proxy(is_https).is_some() { "env" } else if custom_proxy().is_some() { "custom" } else if px.is_some() { "system" } else { "direct" },
    })
}

// ── 错误分类与透传 ──────────────────────────────────────────────────────────

/// 把任意错误字符串归类成稳定的 error_kind，供前端展示可诊断提示。
pub fn classify_error(msg: &str) -> &'static str {
    let m = msg.trim();
    if m.starts_with("HTTP 401") || m.starts_with("HTTP 400") && m.contains("invalid_grant") {
        return "auth_expired";
    }
    if m.starts_with("HTTP 403") {
        return "cloudflare_blocked";
    }
    if m.starts_with("HTTP 429") {
        return "rate_limited";
    }
    if m.starts_with("HTTP 5") {
        return "server_error";
    }
    if m.starts_with("HTTP ") {
        return "schema_changed";
    }
    if m.contains("解析") || m.contains("JSON") || m.contains("字段") || m.contains("无效") {
        return "schema_changed";
    }
    if m.contains("未配置") || m.contains("缺") || m.contains("需登录") {
        return "not_configured";
    }
    "proxy_or_timeout"
}

pub fn error_hint(kind: &str) -> &'static str {
    match kind {
        "proxy_or_timeout" => "连接超时或网络不可达，请检查系统代理 / 网络",
        "auth_expired" => "登录或令牌已过期，请重新连接官方账号或刷新令牌",
        "cloudflare_blocked" => "被平台风控拦截（Cloudflare 403），请用官方登录窗重新连接",
        "rate_limited" => "接口限流（429），已自动退避，稍后重试",
        "schema_changed" => "接口返回字段变动或解析失败",
        "server_error" => "平台服务暂时不可用（5xx）",
        "not_configured" => "尚未配置或未登录",
        _ => "暂时无法获取",
    }
}

/// cache_key -> (时间戳 ms, error_kind, 原始错误)
type ErrEntry = (i64, String, String);

static LAST_ERRORS: OnceLock<Mutex<HashMap<String, ErrEntry>>> = OnceLock::new();

fn errors_map() -> &'static Mutex<HashMap<String, ErrEntry>> {
    LAST_ERRORS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn record_remote_error(cache_key: &str, msg: &str) {
    let kind = classify_error(msg);
    let now = crate::engine::clock::unix_ms();
    if let Ok(mut m) = errors_map().lock() {
        // 成功前一直保留最近一次失败原因，供诊断；但过期太久（>30 分钟）不再提示
        m.insert(cache_key.to_string(), (now, kind.to_string(), msg.to_string()));
    }
}

pub fn clear_remote_error(cache_key: &str) {
    if let Ok(mut m) = errors_map().lock() {
        m.remove(cache_key);
    }
}

/// 取某个 cache_key 最近一次失败（30 分钟内有效）。
pub fn remote_error_of(cache_key: &str) -> Option<Value> {
    let m = errors_map().lock().ok()?;
    let (at, kind, msg) = m.get(cache_key)?;
    let now = crate::engine::clock::unix_ms();
    if now - at > 30 * 60_000 {
        return None;
    }
    Some(json!({
        "key": cache_key,
        "kind": kind,
        "message": msg,
        "hint": error_hint(kind),
        "at": at,
    }))
}

/// 取若干 cache_key 中最近的一条失败。
pub fn latest_remote_error(keys: &[&str]) -> Option<Value> {
    let mut best: Option<Value> = None;
    for k in keys {
        if let Some(e) = remote_error_of(k) {
            let newer = best
                .as_ref()
                .and_then(|b| b["at"].as_i64())
                .map(|t| e["at"].as_i64().unwrap_or(0) > t)
                .unwrap_or(true);
            if newer {
                best = Some(e);
            }
        }
    }
    best
}

fn finish_response(resp: Result<ureq::Response, ureq::Error>) -> Result<Vec<u8>, String> {
    match resp {
        Ok(resp) => {
            let mut buf = Vec::new();
            resp.into_reader()
                .read_to_end(&mut buf)
                .map_err(|e| format!("读取响应失败：{e}"))?;
            Ok(buf)
        }
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            let snippet: String = body.chars().take(160).collect();
            if code == 403 && snippet.to_ascii_lowercase().contains("cloudflare") {
                Err(format!("HTTP 403 Cloudflare: {snippet}"))
            } else if snippet.is_empty() {
                Err(format!("HTTP {code}"))
            } else {
                Err(format!("HTTP {code} {snippet}"))
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn http_get_bytes(
    url: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<Vec<u8>, String> {
    let agent = build_http_agent_for(url);
    let mut req = agent.get(url);
    if let Some(b) = bearer {
        req = req.set("Authorization", &format!("Bearer {b}"));
    }
    if let Some(c) = cookie {
        req = req.set("Cookie", c);
    }
    for (k, v) in extra {
        req = req.set(k, v);
    }
    finish_response(req.call())
}

pub(crate) fn http_get(
    url: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
) -> Result<Value, String> {
    let bytes = http_get_bytes(url, bearer, cookie, extra)?;
    let body = String::from_utf8_lossy(&bytes);
    serde_json::from_str(&body).map_err(|e| format!("JSON 解析失败：{e}"))
}

pub(crate) fn http_post_json(
    url: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    extra: &[(&str, &str)],
    payload: &Value,
) -> Result<Value, String> {
    let agent = build_http_agent_for(url);
    let mut req = agent.post(url).set("Content-Type", "application/json");
    if let Some(b) = bearer {
        req = req.set("Authorization", &format!("Bearer {b}"));
    }
    if let Some(c) = cookie {
        req = req.set("Cookie", c);
    }
    for (k, v) in extra {
        req = req.set(k, v);
    }
    let bytes = finish_response(req.send_string(&payload.to_string()))?;
    let body = String::from_utf8_lossy(&bytes);
    serde_json::from_str(&body).map_err(|e| format!("JSON 解析失败：{e}"))
}

/// application/x-www-form-urlencoded POST（Google OAuth token 端点用）。
pub(crate) fn http_post_form(
    url: &str,
    form: &[(&str, &str)],
    extra: &[(&str, &str)],
) -> Result<Value, String> {
    let agent = build_http_agent_for(url);
    let mut req = agent
        .post(url)
        .set("Content-Type", "application/x-www-form-urlencoded");
    for (k, v) in extra {
        req = req.set(k, v);
    }
    let mut body = String::new();
    for (i, (k, v)) in form.iter().enumerate() {
        if i > 0 {
            body.push('&');
        }
        body.push_str(&form_urlencode(k));
        body.push('=');
        body.push_str(&form_urlencode(v));
    }
    let bytes = finish_response(req.send_string(&body))?;
    let text = String::from_utf8_lossy(&bytes);
    serde_json::from_str(&text).map_err(|e| format!("JSON 解析失败：{e}"))
}

fn form_urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    // 入口强制 ASCII + 长度校验：含中文等多字节字符时直接返回 None，避免字节切片落在字符中间。
    if !s.is_ascii() || s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
    let days = crate::engine::clock::days_from_civil(y, m, d)
        - crate::engine::clock::days_from_civil(1970, 1, 1);
    Some(days * 86_400_000 + hh * 3_600_000 + mm * 60_000 + ss * 1_000)
}

pub fn format_countdown_secs(diff_s: i64) -> String {
    let diff_s = diff_s.max(0);
    if diff_s < 60 {
        return "即将重置".into();
    }
    let mins = diff_s / 60;
    if mins < 60 {
        return format!("{mins}m");
    }
    let hrs = mins / 60;
    let rem_m = mins % 60;
    if hrs < 24 {
        return if rem_m > 0 {
            format!("{hrs}h {rem_m}m")
        } else {
            format!("{hrs}h")
        };
    }
    let days = hrs / 24;
    let rem_h = hrs % 24;
    if rem_h > 0 {
        format!("{days}d {rem_h}h")
    } else {
        format!("{days}d")
    }
}

/// 将 resets_at 格式化成精准倒计时（如 "2h 18m" / "42m" / "3d 4h"），解析失败退回短日期
pub fn format_countdown(resets_at: &str, now_ms: i64) -> String {
    if let Some(target) = parse_rfc3339_ms(resets_at) {
        return format_countdown_secs((target - now_ms) / 1000);
    }
    short_day(resets_at)
}

pub(crate) fn f64_at(v: &Value, ptr: &str) -> Option<f64> {
    let node = v.pointer(ptr)?;
    node.as_f64().or_else(|| node.as_str()?.parse::<f64>().ok())
}

pub(crate) fn short_day(s: &str) -> String {
    // 仅 ASCII 日期形态才走字节位取月/日；多字节字符用 get() 按字符边界取段，取不到就回落空串。
    if s.is_ascii() && s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let Some(m) = s.get(5..7) else { return String::new(); };
        let Some(d) = s.get(8..10) else { return String::new(); };
        let mi: u32 = m.parse().unwrap_or(0);
        let di: u32 = d.parse().unwrap_or(0);
        if mi > 0 && di > 0 {
            return format!("{m}/{d}");
        }
    }
    String::new()
}

pub(crate) fn item(label: &str, value: &str) -> Value {
    json!({ "label": label, "value": value })
}

pub(crate) fn percent_row(pct: i64, reset: String, note: &str, source: &str) -> Value {
    let level = level_of(pct as f64).to_string();
    json!({
        "app": "", "name": "", "kind": "percent",
        "pct": pct, "level": level, "reset": reset,
        "note": note, "items": [], "source": source,
        "freshness": "live",
    })
}

pub(crate) fn stats_row(items: Vec<Value>, note: &str, source: &str) -> Value {
    json!({
        "app": "", "name": "", "kind": "stats",
        "pct": 0, "level": "", "reset": "",
        "note": note, "items": items, "source": source,
        "freshness": "live",
    })
}

pub(crate) fn compute_pace(util: f64, pct: i64, rem_ms: i64, span_ms: i64) -> (Option<i64>, &'static str, String) {
    if span_ms <= 0 {
        return (None, "ok", String::new());
    }
    let rem_ms = rem_ms.clamp(0, span_ms);
    let elapsed_ms = (span_ms - rem_ms).max(0);
    let time_ratio = elapsed_ms as f64 / span_ms as f64;
    let tp = (time_ratio * 100.0).round() as i64;
    if util - time_ratio > 0.15 && pct < 85 {
        let eta_str = if util > 0.05 && time_ratio > 0.02 {
            let rate = util / (elapsed_ms as f64 / 60_000.0);
            let rem_util = (1.0 - util).max(0.0);
            let eta_min = (rem_util / rate).round() as i64;
            if eta_min > 0 && eta_min < 24 * 60 {
                if eta_min >= 60 {
                    format!("约 {}h{}m 触顶", eta_min / 60, eta_min % 60)
                } else {
                    format!("约 {eta_min}m 触顶")
                }
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        (Some(tp), "fast", eta_str)
    } else {
        (Some(tp), "ok", String::new())
    }
}

// ── 适配器级熔断（§4，P1）───────────────────────────────────────────────
// 同一适配器连续 3 次取数失败 → 打开 5 分钟；退避期内不再发请求，直接走旧快照 / 报原因。
// 5 分钟后放行一次探测：成功则清零恢复，失败则继续退避 5 分钟。
pub(crate) const BREAKER_FAIL_THRESHOLD: u32 = 3;
pub(crate) const BREAKER_BACKOFF_MS: i64 = 5 * 60_000;

#[derive(Default, Clone)]
struct BreakerState {
    fails: u32,
    open_until_ms: i64,
    last_error: String,
    opened_count: u64,
}

fn breaker_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, BreakerState>> {
    static B: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, BreakerState>>> =
        std::sync::OnceLock::new();
    B.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn now_ms() -> i64 {
    crate::engine::clock::unix_ms()
}

/// 该 cache_key 当前是否处于熔断退避期（true = 本轮不要发请求）。
pub(crate) fn breaker_is_open(key: &str, at_ms: i64) -> bool {
    breaker_map()
        .lock()
        .ok()
        .and_then(|g| g.get(key).map(|b| b.open_until_ms > at_ms))
        .unwrap_or(false)
}

/// 记录一次失败；连续失败达到阈值时打开熔断，返回是否刚刚打开 / 仍处于打开状态。
pub(crate) fn breaker_record_failure(key: &str, err: &str, at_ms: i64) -> bool {
    let mut g = match breaker_map().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let b = g.entry(key.to_string()).or_default();
    b.fails = b.fails.saturating_add(1);
    b.last_error = err.chars().take(160).collect();
    if b.fails >= BREAKER_FAIL_THRESHOLD {
        // 首次达到阈值，或退避到期后的探测再次失败 → 重新退避 5 分钟
        if b.open_until_ms <= at_ms {
            b.opened_count = b.opened_count.saturating_add(1);
        }
        b.open_until_ms = at_ms + BREAKER_BACKOFF_MS;
        true
    } else {
        false
    }
}

/// 成功一次 → 清零失败计数并关闭熔断。
pub(crate) fn breaker_record_success(key: &str) {
    if let Ok(mut g) = breaker_map().lock() {
        if let Some(b) = g.get_mut(key) {
            b.fails = 0;
            b.open_until_ms = 0;
            b.last_error.clear();
        }
    }
}

/// 熔断状态快照（诊断导出用）。
pub(crate) fn breaker_snapshot() -> Value {
    let at = now_ms();
    let g = match breaker_map().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let mut out = serde_json::Map::new();
    for (k, b) in g.iter() {
        if b.fails == 0 && b.open_until_ms == 0 {
            continue;
        }
        out.insert(
            k.clone(),
            json!({
                "fails": b.fails,
                "open": b.open_until_ms > at,
                "open_until_ms": if b.open_until_ms > at { json!(b.open_until_ms) } else { Value::Null },
                "opened_count": b.opened_count,
                "last_error": b.last_error,
            }),
        );
    }
    Value::Object(out)
}

/// 给 stale 快照打上「缓存 · X 分钟前」并附上本次失败原因。
fn mark_stale(mut stale: Value, age_s: u64, err_msg: Option<&str>, at_ms: i64) -> Value {
    let mins = (age_s / 60).max(1);
    let last_ok = stale
        .pointer("/reading/fetched_at")
        .and_then(|x| x.as_i64())
        .unwrap_or(at_ms - age_s as i64 * 1000);
    stale["last_success_at"] = json!(last_ok);
    if let Some(msg) = err_msg {
        let kind = classify_error(msg);
        stale["note"] = json!(format!("缓存 · {mins} 分钟前 · {}", error_hint(kind)));
        stale["freshness"] = json!("stale");
        stale["error_kind"] = json!(kind);
        stale["error"] = json!(msg);
        stale["error_hint"] = json!(error_hint(kind));
    } else {
        stale["note"] = json!(format!("缓存 · {mins} 分钟前"));
        stale["freshness"] = json!("stale");
    }
    crate::modules::quota::schema::set_reading_confidence(
        &mut stale,
        crate::modules::quota::schema::Confidence::Stale,
        Some(last_ok),
    );
    stale
}

/// 拉取远端额度结果的统一包装（可指定缓存 TTL）：
/// · 命中 TTL 直接返回；
/// · 熔断退避 / 429 退避期间返回旧快照并标注原因；
/// · 失败时记录 error_kind / 原始错误 / 熔断计数，有旧快照则带错误标记返回，否则返回 None。
pub(crate) fn cached_remote_ttl<F>(cache_key: &str, ttl: std::time::Duration, fetch: F) -> Option<Value>
where
    F: FnOnce() -> Result<Value, String>,
{
    let at = now_ms();
    if let Some(hit) = accounts::cache_get_ttl(cache_key, ttl) {
        return Some(hit);
    }
    if breaker_is_open(cache_key, at) {
        let msg = "连续失败（熔断退避中）".to_string();
        record_remote_error(cache_key, &msg);
        if let Some((stale, age_s)) = accounts::cache_get_stale(cache_key) {
            return Some(mark_stale(stale, age_s, Some(&msg), at));
        }
        return None;
    }
    if accounts::is_backed_off(cache_key) {
        let msg = "HTTP 429（退避中）".to_string();
        if let Some((stale, age_s)) = accounts::cache_get_stale(cache_key) {
            return Some(mark_stale(stale, age_s, Some(&msg), at));
        }
        return None;
    }
    match fetch() {
        Ok(mut row) => {
            clear_remote_error(cache_key);
            breaker_record_success(cache_key);
            // 默认官方 API 精确值；若解析器已标更准确的来源（如 local_daemon）则保留
            if row.get("reading").is_none() {
                crate::modules::quota::schema::attach_reading(
                    &mut row,
                    crate::modules::quota::schema::Source::OfficialApi,
                    crate::modules::quota::schema::Confidence::Exact,
                    at,
                );
            }
            accounts::cache_put(cache_key, row.clone());
            Some(row)
        }
        Err(e) => {
            if e.contains("HTTP 429") {
                accounts::record_rate_limit(cache_key);
            }
            let opened = breaker_record_failure(cache_key, &e, at);
            record_remote_error(cache_key, &e);
            crate::log_line(&format!(
                "[quota] remote fetch failed ({cache_key}): {} — {e}{}",
                classify_error(&e),
                if opened { "（连续失败，熔断退避 5 分钟）" } else { "" }
            ));
            if let Some((stale, age_s)) = accounts::cache_get_stale(cache_key) {
                return Some(mark_stale(stale, age_s, Some(&e), at));
            }
            None
        }
    }
}

pub(crate) fn cached_remote<F>(cache_key: &str, fetch: F) -> Option<Value>
where
    F: FnOnce() -> Result<Value, String>,
{
    cached_remote_ttl(cache_key, accounts::OAUTH_CACHE_TTL, fetch)
}

#[cfg(test)]
mod breaker_tests {
    use super::*;

    #[test]
    fn breaker_opens_after_three_failures_and_recovers_on_success() {
        let key = "test:breaker:demo";
        let t0 = 1_900_000_000_000i64;
        assert!(!breaker_is_open(key, t0));
        assert!(!breaker_record_failure(key, "proxy timeout", t0));
        assert!(!breaker_record_failure(key, "proxy timeout", t0 + 1000));
        assert!(breaker_record_failure(key, "proxy timeout", t0 + 2000), "第 3 次连续失败应打开熔断");
        assert!(breaker_is_open(key, t0 + 2000 + BREAKER_BACKOFF_MS - 1));
        // 退避 5 分钟后放行探测
        assert!(!breaker_is_open(key, t0 + 2000 + BREAKER_BACKOFF_MS));
        // 探测再失败 → 重新退避 5 分钟
        assert!(breaker_record_failure(key, "still down", t0 + 2000 + BREAKER_BACKOFF_MS));
        assert!(breaker_is_open(key, t0 + 2000 + BREAKER_BACKOFF_MS + 1000));
        // 成功一次立即清零恢复
        breaker_record_success(key);
        assert!(!breaker_is_open(key, t0 + 2000 + BREAKER_BACKOFF_MS + 1000));
        assert!(!breaker_record_failure(key, "one off", t0 + 2000 + BREAKER_BACKOFF_MS + 2000));
    }
}

#[cfg(test)]
mod proxy_tests {
    use super::*;

    #[test]
    fn proxy_server_plain_and_multi_protocol() {
        assert_eq!(parse_proxy_server("127.0.0.1:7890", true).as_deref(), Some("http://127.0.0.1:7890"));
        assert_eq!(
            parse_proxy_server("http=127.0.0.1:7890;https=127.0.0.1:7891", true).as_deref(),
            Some("http://127.0.0.1:7891")
        );
        assert_eq!(
            parse_proxy_server("http=127.0.0.1:7890;https=127.0.0.1:7891", false).as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(parse_proxy_server("  ", true), None);
    }

    #[test]
    fn proxy_bypass_matches_local_and_wildcard() {
        let bypass = vec!["<local>".to_string(), "*.corp.local".to_string()];
        assert!(bypassed("127.0.0.1", &bypass));
        assert!(bypassed("localhost", &bypass));
        assert!(bypassed("intranet", &bypass));
        assert!(bypassed("api.corp.local", &bypass));
        assert!(!bypassed("api.anthropic.com", &bypass));
    }

    #[test]
    fn classify_http_error_kinds() {
        assert_eq!(classify_error("HTTP 401 Unauthorized"), "auth_expired");
        assert_eq!(classify_error("HTTP 403 Cloudflare: cf"), "cloudflare_blocked");
        assert_eq!(classify_error("HTTP 429 Too Many Requests"), "rate_limited");
        assert_eq!(classify_error("HTTP 502 Bad Gateway"), "server_error");
        assert_eq!(classify_error("JSON 解析失败：eof"), "schema_changed");
        assert_eq!(classify_error("连接超时"), "proxy_or_timeout");
        assert_eq!(classify_error("HTTP 404"), "schema_changed");
    }
}

#[cfg(test)]
mod parse_tests {
    use super::*;

    #[test]
    fn rfc3339_rejects_non_ascii_and_short_inputs() {
        let ok = parse_rfc3339_ms("2026-12-22T10:00:00Z").expect("合法 RFC3339 应解析成功");
        assert!(ok > 0);
        // 含中文的非法时间戳：返回 None，不得 panic
        assert!(parse_rfc3339_ms("2026-12-22T10:00:00中文").is_none());
        assert!(parse_rfc3339_ms("2026年12月22日").is_none());
        assert!(parse_rfc3339_ms("2026-12-22").is_none());
        // 64 位哈希形态夹杂中文，解析路径不得 panic
        let _ = parse_rfc3339_ms(
            "7a2f9c1d4e6b80af123456789abcdef0123456789abcdef0123456789abcdef0 中文",
        );
    }

    #[test]
    fn short_day_and_countdown_never_panic_on_chinese() {
        assert_eq!(short_day("2026-12-22"), "12/22");
        assert_eq!(short_day("2026年12月22日"), "");
        assert_eq!(short_day("2026-12-22T10:00:00Z"), "12/22");
        // 含中文 / 哈希字符串：回落短日期或空串，不 panic
        let now = 1_900_000_000_000i64;
        let _ = format_countdown("2026-12-22T10:00:00中文", now);
        let _ = format_countdown(
            "7a2f9c1d4e6b80af123456789abcdef0123456789abcdef0123456789abcdef0",
            now,
        );
        let _ = format_countdown("中文时间戳", now);
    }
}