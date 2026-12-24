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
            crate::host::log_line(&format!("[atoll] {provider} {kind} 凭据解密失败，已跳过：{e}"));
            None
        }
    }
}

fn load() -> Accounts {
    let path = crate::engine::paths::quota_accounts_file();
    let (acc, needs_migration) = load_from(&path);
    if needs_migration {
        // 检测到旧版明文凭据：自动加密回写迁移一次
        if let Err(e) = persist_to(&path, &acc) {
            crate::host::log_line(&format!(
                "[atoll] 凭据迁移为加密存储失败（保留旧文件，下次启动重试）：{e}"
            ));
        }
    }
    acc
}

/// 把损坏的凭据文件原样改名备份为 `quota-accounts.json.broken`（保留原始密文字节，便于人工恢复）。
fn backup_corrupt(path: &std::path::Path) -> Option<std::path::PathBuf> {
    let broken = path.with_extension("json.broken");
    std::fs::rename(path, &broken).ok().map(|_| broken)
}

/// 从指定文件读回账号与中转站配置；返回 (账号, 是否发现需迁移的存量明文凭据)。
/// 文件损坏（不是合法 JSON）时：先原样备份原始密文，再回退空凭据；错误写入日志文件。
fn load_from(path: &std::path::Path) -> (Accounts, bool) {
    let mut acc = Accounts::default();
    let mut needs_migration = false;
    let is_legacy = |s: &str| !s.is_empty() && !s.starts_with(crate::engine::secret::PREFIX);
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (acc, false),
        Err(e) => {
            crate::host::log_line(&format!("[atoll] 读取凭据文件失败（按空凭据继续）：{e}"));
            return (acc, false);
        }
    };
    let v = match serde_json::from_str::<Value>(&text) {
        Ok(v) if v.is_object() => v,
        Ok(_) => {
            let backup = backup_corrupt(path);
            crate::host::log_line(&format!(
                "[atoll] 凭据文件结构异常（不是 JSON 对象），已重置为空凭据；原文件备份：{}",
                backup.map(|p| p.display().to_string()).unwrap_or_else(|| "备份失败".into())
            ));
            return (acc, false);
        }
        Err(e) => {
            let backup = backup_corrupt(path);
            crate::host::log_line(&format!(
                "[atoll] 凭据文件解析失败，已重置为空凭据；原文件备份：{}（{e}）",
                backup.map(|p| p.display().to_string()).unwrap_or_else(|| "备份失败".into())
            ));
            return (acc, false);
        }
    };
    if let Some(keys) = v.get("keys").and_then(|x| x.as_object()) {
        for (p, val) in keys {
            if let Some(s) = val.as_str() {
                if cfg!(windows) && is_legacy(s) {
                    needs_migration = true;
                }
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
                if cfg!(windows) && is_legacy(cookies) {
                    needs_migration = true;
                }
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
    (acc, needs_migration)
}

/// 封一条凭据：DPAPI 加密；失败时返回 Err，由调用方拒绝明文落盘（绝不静默回退明文）。
fn seal_secret(plain: &str) -> Result<String, String> {
    crate::engine::secret::seal(plain).map_err(|e| format!("凭据 DPAPI 加密失败：{e}"))
}

fn persist(acc: &Accounts) -> Result<(), String> {
    persist_to(&crate::engine::paths::quota_accounts_file(), acc)
}

/// 原子写凭据文件：先封全部凭据（任一失败即中止），再写 `.tmp`、收紧 ACL、rename 覆盖。
fn persist_to(path: &std::path::Path, acc: &Accounts) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建凭据目录失败：{e}"))?;
    }
    let mut login = Map::new();
    for (p, c) in &acc.login {
        login.insert(p.clone(), json!({ "cookies": seal_secret(c)? }));
    }
    let mut keys = Map::new();
    for (k, v) in &acc.keys {
        keys.insert(k.clone(), Value::String(seal_secret(v)?));
    }
    let out = json!({
        "keys": Value::Object(keys),
        "login": Value::Object(login),
        "relay": { "base_url": acc.relay_base }
    });
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, out.to_string()).map_err(|e| format!("写凭据临时文件失败：{e}"))?;
    crate::engine::secret::lock_down_file(&tmp);
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("替换凭据文件失败：{e}"));
    }
    crate::engine::secret::lock_down_file(path);
    Ok(())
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
        persist(&acc)?;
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
    if let Err(e) = persist(&acc) {
        crate::host::log_line(&format!("[atoll] 保存 {provider} 登录会话失败：{e}"));
    }
    cache_clear();
}

/// 清除某个 provider：Key 类型清 Key，登录类型清会话；都清掉。返回是否有变化。
pub fn disconnect(provider: &str) -> bool {
    let mut acc = store().lock().unwrap_or_else(|e| e.into_inner());
    let had = acc.keys.remove(provider).is_some() || acc.login.remove(provider).is_some();
    if had {
        if let Err(e) = persist(&acc) {
            crate::host::log_line(&format!("[atoll] 清除 {provider} 凭据落盘失败：{e}"));
        }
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

fn validate_relay_base(b: &str) -> Result<(), String> {
    if b.is_empty() || crate::engine::net::is_https_or_loopback(b) {
        Ok(())
    } else {
        Err("出于安全原因，非本机（localhost / 127.0.0.1 / ::1）中转站地址必须使用 https://".into())
    }
}

/// 保存 / 清除中转站 Base URL；非本机回环地址强制要求 https://，防止明文传输 API Key（传空串清除）。
pub fn set_relay_base(base: &str) -> Result<bool, String> {
    let b = base.trim().trim_end_matches('/').to_string();
    if !b.is_empty() {
        validate_relay_base(&b)?;
    }
    let mut acc = store().lock().unwrap_or_else(|e| e.into_inner());
    let changed = acc.relay_base != b;
    if changed {
        acc.relay_base = b;
        persist(&acc)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("atoll-acc-{}-{tag}", std::process::id()))
            .join("quota-accounts.json")
    }

    #[test]
    fn relay_base_validation_blocks_bypass_and_allows_https_or_loopback() {
        for bad in [
            "http://localhost.evil.com",
            "http://127.evil.com",
            "http://[::1].evil.com",
            "http://localhost:80@evil.com",
            "http://relay.example.com",
        ] {
            assert!(validate_relay_base(bad).is_err(), "应拒绝：{bad}");
        }
        for good in [
            "https://relay.example.com",
            "http://localhost:11434",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
        ] {
            assert!(validate_relay_base(good).is_ok(), "应放行：{good}");
        }
    }

    #[test]
    fn persist_then_load_round_trips_and_never_writes_plaintext() {
        let path = temp_path("roundtrip");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let mut acc = Accounts::default();
        acc.keys.insert("openrouter".into(), "sk-or-secret-123".into());
        acc.login.insert("claude".into(), "session=abc; sk-ant-xyz".into());
        acc.relay_base = "https://relay.example.com".into();

        persist_to(&path, &acc).expect("持久化应成功");
        let text = std::fs::read_to_string(&path).unwrap();
        #[cfg(windows)]
        {
            assert!(text.contains("dpapi:"), "Windows 下落盘必须是 DPAPI 密文");
            assert!(!text.contains("sk-or-secret-123"), "不得出现明文 Key");
            assert!(!text.contains("sk-ant-xyz"), "不得出现明文 cookie");
        }
        assert!(!path.with_extension("json.tmp").exists(), "临时文件应已 rename 消掉");

        let (back, needs_migration) = load_from(&path);
        assert!(!needs_migration, "已加密文件不应再触发迁移");
        assert_eq!(back.keys.get("openrouter").map(String::as_str), Some("sk-or-secret-123"));
        assert_eq!(back.login.get("claude").map(String::as_str), Some("session=abc; sk-ant-xyz"));
        assert_eq!(back.relay_base, "https://relay.example.com");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn legacy_plaintext_file_triggers_encrypt_migration() {
        let path = temp_path("legacy");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let legacy = json!({
            "keys": { "deepseek": "sk-legacy-plain-key" },
            "login": { "cursor": { "cookies": "cursor-session=plain" } },
            "relay": { "base_url": "https://relay.example.com" }
        });
        std::fs::write(&path, legacy.to_string()).unwrap();

        let (acc, needs_migration) = load_from(&path);
        assert_eq!(needs_migration, cfg!(windows), "Windows 下旧明文必须标记迁移");
        assert_eq!(acc.keys.get("deepseek").map(String::as_str), Some("sk-legacy-plain-key"));
        assert_eq!(acc.login.get("cursor").map(String::as_str), Some("cursor-session=plain"));

        // 模拟 load() 的自动加密回写
        persist_to(&path, &acc).expect("迁移回写应成功");
        let (back, again) = load_from(&path);
        assert!(!again, "迁移后再次加载不应重复触发");
        assert_eq!(back.keys.get("deepseek").map(String::as_str), Some("sk-legacy-plain-key"));
        assert_eq!(back.login.get("cursor").map(String::as_str), Some("cursor-session=plain"));
        #[cfg(windows)]
        {
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(text.contains("dpapi:"));
            assert!(!text.contains("sk-legacy-plain-key"));
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_accounts_file_is_backed_up_before_reset() {
        let path = temp_path("corrupt");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // 模拟写到一半损坏的凭据文件：仍含 DPAPI 密文字节，但 JSON 不完整
        let raw = b"{\"keys\":{\"openrouter\":\"dpapi:CORRUPTED-CIPHERTEXT\",";
        std::fs::write(&path, raw).unwrap();

        let (acc, needs_migration) = load_from(&path);
        assert!(!needs_migration);
        assert!(acc.keys.is_empty(), "损坏文件应回退为空凭据");
        assert!(acc.login.is_empty());
        assert_eq!(acc.relay_base, "");

        // 原始密文必须原样备份，而不是被静默覆盖/丢弃
        let broken = path.with_extension("json.broken");
        assert!(broken.is_file(), "损坏的原始凭据文件必须另存 .broken");
        assert_eq!(std::fs::read(&broken).unwrap(), raw, "备份字节必须与原始密文完全一致");
        assert!(!path.exists(), "损坏文件应改名移走，避免下次启动反复解析失败");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn seal_secret_returns_encrypted_prefix() {
        #[cfg(windows)]
        {
            let sealed = seal_secret("sk-test").expect("加密应成功");
            assert!(sealed.starts_with(crate::engine::secret::PREFIX));
            assert_eq!(crate::engine::secret::open(&sealed).unwrap(), "sk-test");
        }
        #[cfg(not(windows))]
        {
            assert_eq!(seal_secret("sk-test").unwrap(), "sk-test");
        }
    }
}
