// 额度模块的账号本地存储：API Key 与可选的登录会话 cookie。
//
// 文件：%APPDATA%\atoll\quota-accounts.json（不走 config.json）。
// 结构：
// {
//   "keys":  { "openrouter": "sk-or-…", "deepseek": "…", "siliconflow": "…" },
//   "login": { "claude": { "cookies": "name=value; …" },
//              "chatgpt": { "cookies": "…" },
//              "cursor": { "cookies": "…" } }
// }
//
// 内存缓存 30 分钟：余额查询结果按 provider 缓存，改 Key / 断开连接时立即失效。

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const KEY_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
pub const OAUTH_CACHE_TTL: Duration = Duration::from_secs(3 * 60);

/// 走 API Key 查余额的 provider
pub const KEY_PROVIDERS: [&str; 7] = [
    "openrouter",
    "deepseek",
    "siliconflow",
    "moonshot",
    "zhipu",
    "minimax",
    "relay",
];
/// 走内嵌登录窗收割会话的 provider
pub const LOGIN_PROVIDERS: [&str; 5] = ["claude", "chatgpt", "cursor", "trae", "trae_cn"];

#[derive(Default)]
struct Accounts {
    keys: HashMap<String, String>,
    login: HashMap<String, String>,
    /// 通用 One-API / New-API 中转站 Base URL（provider = "relay"）
    relay_base: String,
}

fn store() -> &'static Mutex<Accounts> {
    static S: OnceLock<Mutex<Accounts>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(load()))
}

/// 读回一条凭据：DPAPI 密文解密；旧明文兼容返回；解密失败返回 None（丢弃该条，不 panic）。
fn open_secret(stored: &str, provider: &str, kind: &str) -> Option<String> {
    match crate::engine::secret::open(stored) {
        Ok(plain) => Some(plain),
        Err(e) => {
            eprintln!("[atoll] {provider} {kind} 凭据解密失败，已跳过：{e}");
            None
        }
    }
}

fn load() -> Accounts {
    let path = crate::engine::paths::quota_accounts_file();
    let mut acc = Accounts::default();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            if let Some(keys) = v.get("keys").and_then(|x| x.as_object()) {
                for (p, val) in keys {
                    if let Some(s) = val.as_str() {
                        if let Some(plain) = open_secret(s, p, "API Key") {
                            acc.keys.insert(p.clone(), plain);
                        }
                    }
                }
            }
            if let Some(login) = v.get("login").and_then(|x| x.as_object()) {
                for (p, val) in login {
                    let cookies = val
                        .get("cookies")
                        .and_then(|x| x.as_str())
                        .unwrap_or_default();
                    if !cookies.is_empty() {
                        if let Some(plain) = open_secret(cookies, p, "登录 cookie") {
                            acc.login.insert(p.clone(), plain);
                        }
                    }
                }
            }
            acc.relay_base = v
                .pointer("/relay/base_url")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
        }
    }
    acc
}

/// 封一条凭据：DPAPI 加密；加密失败则回退明文（避免凭据丢失，下次保存再试）。
fn seal_secret(plain: &str) -> String {
    crate::engine::secret::seal(plain).unwrap_or_else(|_| plain.to_string())
}

fn persist(acc: &Accounts) {
    let path = crate::engine::paths::quota_accounts_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let login: Value = Value::Object(
        acc.login
            .iter()
            .map(|(p, c)| (p.clone(), json!({ "cookies": seal_secret(c) })))
            .collect::<Map<String, Value>>(),
    );
    let out = json!({ "keys": Value::Object(
        acc.keys.iter().map(|(k, v)| (k.clone(), Value::String(seal_secret(v)))).collect::<Map<String, Value>>()
    ), "login": login, "relay": { "base_url": acc.relay_base } });
    let _ = std::fs::write(&path, out.to_string());
}

// ── 结果缓存（分级 TTL）+ 429 指数退避 ─────────────────────────────────────

fn cache() -> &'static Mutex<HashMap<String, (Instant, Value)>> {
    static C: OnceLock<Mutex<HashMap<String, (Instant, Value)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn backoff_map() -> &'static Mutex<HashMap<String, (Instant, u32)>> {
    static B: OnceLock<Mutex<HashMap<String, (Instant, u32)>>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(HashMap::new()))
}

#[allow(dead_code)]
pub fn cache_get(key: &str) -> Option<Value> {
    cache_get_ttl(key, KEY_CACHE_TTL)
}

pub fn cache_get_ttl(key: &str, ttl: Duration) -> Option<Value> {
    let map = cache().lock().unwrap_or_else(|e| e.into_inner());
    let (at, v) = map.get(key)?;
    if at.elapsed() > ttl {
        return None;
    }
    Some(v.clone())
}

/// 即使过期也取回最近一次有效快照（429 退避或断网时兜底，不掉成空白）
pub fn cache_get_stale(key: &str) -> Option<(Value, u64)> {
    let map = cache().lock().unwrap_or_else(|e| e.into_inner());
    let (at, v) = map.get(key)?;
    Some((v.clone(), at.elapsed().as_secs()))
}

pub fn cache_put(key: &str, v: Value) {
    cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key.to_string(), (Instant::now(), v));
    backoff_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(key);
}

/// 记录 HTTP 429 限流：指数退避 5m → 15m → 30m
pub fn record_rate_limit(key: &str) {
    let mut map = backoff_map().lock().unwrap_or_else(|e| e.into_inner());
    let strikes = map.get(key).map(|(_, n)| (*n + 1).min(3)).unwrap_or(1);
    map.insert(key.to_string(), (Instant::now(), strikes));
}

pub fn is_backed_off(key: &str) -> bool {
    let map = backoff_map().lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, strikes)) = map.get(key) else {
        return false;
    };
    let wait_secs = match strikes {
        1 => 5 * 60,
        2 => 15 * 60,
        _ => 30 * 60,
    };
    at.elapsed().as_secs() < wait_secs
}

pub fn cache_clear() {
    cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    backoff_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

// ── 读写 API ───────────────────────────────────────────────────────────────

pub fn is_key_provider(provider: &str) -> bool {
    KEY_PROVIDERS.contains(&provider)
}

pub fn is_login_provider(provider: &str) -> bool {
    LOGIN_PROVIDERS.contains(&provider)
}

/// 取已保存的 API Key（未配置返回 None）
pub fn key(provider: &str) -> Option<String> {
    store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys
        .get(provider)
        .cloned()
}

/// 保存 / 删除 API Key；传空串即删除。返回是否有变化。
pub fn set_key(provider: &str, key: &str) -> Result<bool, String> {
    if !is_key_provider(provider) {
        return Err(format!("不支持的 Key 提供商：{provider}"));
    }
    let mut acc = store().lock().unwrap_or_else(|e| e.into_inner());
    let before = acc.keys.get(provider).cloned();
    if key.trim().is_empty() {
        acc.keys.remove(provider);
    } else {
        acc.keys.insert(provider.to_string(), key.trim().to_string());
    }
    let changed = before.as_deref() != Some(key.trim());
    if changed {
        persist(&acc);
        cache_clear();
    }
    Ok(changed)
}

/// 取已保存的登录会话 cookie 串
pub fn login_cookie(provider: &str) -> Option<String> {
    store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .login
        .get(provider)
        .cloned()
}

/// 保存登录会话 cookie 串
pub fn set_login(provider: &str, cookies: &str) {
    let mut acc = store().lock().unwrap_or_else(|e| e.into_inner());
    acc.login
        .insert(provider.to_string(), cookies.trim().to_string());
    persist(&acc);
    cache_clear();
}

/// 清除某个 provider：Key 类型清 Key，登录类型清会话；都清掉。返回是否有变化。
pub fn disconnect(provider: &str) -> bool {
    let mut acc = store().lock().unwrap_or_else(|e| e.into_inner());
    let had = acc.keys.remove(provider).is_some() || acc.login.remove(provider).is_some();
    if had {
        persist(&acc);
        cache_clear();
    }
    had
}

/// 读取 One-API / New-API 中转站 Base URL
pub fn relay_base() -> Option<String> {
    let b = store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .relay_base
        .trim()
        .to_string();
    if b.is_empty() {
        None
    } else {
        Some(b)
    }
}

fn is_loopback_http(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("http://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        host_port.split(']').next().unwrap_or("").trim_start_matches('[')
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    host == "localhost" || host == "::1" || host.starts_with("127.")
}

/// 保存 / 清除中转站 Base URL；非本机回环地址强制要求 https://，防止明文传输 API Key（传空串清除）。
pub fn set_relay_base(base: &str) -> Result<bool, String> {
    let b = base.trim().trim_end_matches('/').to_string();
    if !b.is_empty() {
        let lower = b.to_ascii_lowercase();
        if !lower.starts_with("https://") && !is_loopback_http(&b) {
            return Err("出于安全原因，非本机（localhost / 127.0.0.1）中转站地址必须使用 https://".into());
        }
    }
    let mut acc = store().lock().unwrap_or_else(|e| e.into_inner());
    let changed = acc.relay_base != b;
    if changed {
        acc.relay_base = b;
        persist(&acc);
        cache_clear();
    }
    Ok(changed)
}

pub fn has_key(provider: &str) -> bool {
    store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys
        .contains_key(provider)
}

pub fn has_login(provider: &str) -> bool {
    store()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .login
        .contains_key(provider)
}

/// 上岛 Agent → (provider, 官方登录页 URL)。
pub fn app_to_login(app: &str) -> Option<(&'static str, &'static str)> {
    match app {
        "Claude Code" => Some(("claude", "https://claude.ai")),
        "Codex" => Some(("chatgpt", "https://chatgpt.com")),
        "Cursor" => Some(("cursor", "https://cursor.com")),
        "Trae" => Some(("trae", "https://www.trae.ai/account-setting#usage")),
        "Trae CN" => Some(("trae_cn", "https://www.trae.cn/account-setting#usage")),
        _ => None,
    }
}

/// 各登录 provider 收割 cookie 时归属的域名片段（用于从 cookie 列表里筛）
pub fn login_hosts(provider: &str) -> &'static [&'static str] {
    match provider {
        "claude" => &["claude.ai", "anthropic.com"],
        "chatgpt" => &["chatgpt.com", "openai.com", "chat.openai.com"],
        "cursor" => &["cursor.com", "cursor.sh"],
        "trae" => &["trae.ai", "marscode.com"],
        "trae_cn" => &["trae.cn", "marscode.cn"],
        _ => &[],
    }
}
