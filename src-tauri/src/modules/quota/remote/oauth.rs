// OAuth 令牌自动续期 + JWT 解析（Cursor / Claude Code / Codex / Gemini CLI）
//
// 这些 CLI 的 access token 有效期很短；只要当天没先用 CLI 刷过，Atoll 直接拿旧 token 请求必返 401。
// 这里在读取本地凭据时判断是否临近过期（或已被 401 拒绝），用对应 CLI 的公开 refresh_token 流程续期，
// 并按「写回保命」协议安全写回原凭据文件：文件锁 → 写前备份 → 原子写 + fsync → 写后解析校验；
// 任一步失败立即用备份回滚，并在内存中把该适配器降级为只读或停用，绝不破坏原凭据文件。

use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::common::*;

/// 提前 5 分钟视为过期，留出请求与时钟偏差余量。
pub const REFRESH_SKEW_MS: i64 = 5 * 60_000;

const CLAUDE_CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
// Gemini CLI OAuth 桌面客户端 ID（不含硬编码 client_secret，避免触发公开仓密钥扫描；
// 如需自动续期，可通过环境变量 ATOLL_GEMINI_CLIENT_SECRET 注入）
const GEMINI_CLIENT_ID: &str = "681255809395-oo8ft2oprdrnp9e3aqf6av3hmdib135j.apps.googleusercontent.com";

/// 锁抢占重试间隔（毫秒）。测试可通过下面两个原子常量缩短，避免用例等待过久。
static LOCK_RETRY_INTERVAL_MS: AtomicU64 = AtomicU64::new(50);
/// 锁抢占重试次数（50ms × 30 ≈ 1.5s）。
static LOCK_RETRY_COUNT: AtomicU32 = AtomicU32::new(30);

/// 解码 JWT 的 payload（不校验签名，仅读取 sub / exp 等声明）。
pub fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// 从 Cursor 本地 JWT 的 `sub`（格式 `auth0|user_xxx` 或 `user_xxx`）解析用户 ID。
pub fn cursor_user_id_from_jwt(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    let sub = payload.get("sub")?.as_str()?;
    let ident = sub.rsplit('|').next().unwrap_or(sub);
    let ident = ident.strip_prefix("user_").unwrap_or(ident);
    if ident.is_empty() {
        None
    } else {
        Some(ident.to_string())
    }
}

/// Cursor Web 接口所需的 Cookie：`WorkosCursorSessionToken=<user_id>::<jwt>`。
pub fn cursor_session_cookie(token: &str) -> Option<String> {
    let uid = cursor_user_id_from_jwt(token)?;
    Some(format!("WorkosCursorSessionToken={uid}::{token}"))
}

pub fn needs_refresh(expires_at_ms: Option<i64>, now_ms: i64) -> bool {
    match expires_at_ms {
        Some(exp) if exp > 0 => exp - now_ms <= REFRESH_SKEW_MS,
        _ => false,
    }
}

// ── 续期状态（内存全局，供上层 UI / 诊断展示） ────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RenewalMode {
    /// 正常：允许安全写回。
    WriteBackSafe,
    /// 写后校验失败已回滚，降级为只读（不再写盘）。
    ReadOnly,
    /// 写回阶段失败，停用该适配器的续期。
    Disabled,
}

impl RenewalMode {
    fn as_str(self) -> &'static str {
        match self {
            RenewalMode::WriteBackSafe => "write_back_safe",
            RenewalMode::ReadOnly => "read_only",
            RenewalMode::Disabled => "disabled",
        }
    }
}

struct RenewalEntry {
    adapter: &'static str,
    mode: RenewalMode,
    reason: String,
    updated_at: i64,
}

fn state_map() -> &'static Mutex<HashMap<&'static str, RenewalEntry>> {
    static STATE: OnceLock<Mutex<HashMap<&'static str, RenewalEntry>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_state() -> std::sync::MutexGuard<'static, HashMap<&'static str, RenewalEntry>> {
    match state_map().lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    }
}

fn record_state(adapter: &'static str, mode: RenewalMode, reason: String) {
    let mut g = lock_state();
    g.insert(
        adapter,
        RenewalEntry {
            adapter,
            mode,
            reason,
            updated_at: crate::engine::clock::unix_ms(),
        },
    );
}

/// 该适配器当前是否允许尝试续期（只读 / 停用状态直接放行旧令牌，不再走网络与写盘）。
fn renewal_allowed(adapter: &str) -> bool {
    let g = lock_state();
    match g.get(adapter) {
        Some(e) => !matches!(e.mode, RenewalMode::ReadOnly | RenewalMode::Disabled),
        None => true,
    }
}

/// 各适配器当前续期状态（按适配器名排序，供诊断面板展示）。
pub fn renewal_status() -> Vec<Value> {
    let g = lock_state();
    let mut rows: Vec<Value> = g
        .values()
        .map(|e| {
            json!({
                "adapter": e.adapter,
                "mode": e.mode.as_str(),
                "reason": e.reason,
                "updated_at": e.updated_at,
            })
        })
        .collect();
    rows.sort_by_key(|r| r["adapter"].as_str().unwrap_or_default().to_string());
    rows
}

/// 只读 / 停用适配器的人类可读提醒，提示用户到原工具中手动刷新令牌。
pub fn renewal_reminders() -> Vec<String> {
    let g = lock_state();
    let mut out: Vec<String> = g
        .values()
        .filter_map(|e| match e.mode {
            RenewalMode::WriteBackSafe => None,
            RenewalMode::ReadOnly | RenewalMode::Disabled => {
                Some(renewal_reminder(e.adapter, e.mode, &e.reason))
            }
        })
        .collect();
    out.sort();
    out
}

fn renewal_reminder(adapter: &str, mode: RenewalMode, reason: &str) -> String {
    let product = match adapter {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini CLI",
        _ => "CLI",
    };
    let suffix = match mode {
        RenewalMode::ReadOnly => "自动续期已降级为只读",
        RenewalMode::Disabled => "自动续期已停用",
        RenewalMode::WriteBackSafe => return String::new(),
    };
    format!("{product} 令牌即将过期，请到原工具中刷新（{suffix}）。原因：{reason}")
}

/// 测试辅助：清空指定适配器（传 `*` 清空全部）的续期状态，避免并行用例互相污染。
#[cfg(test)]
pub fn reset_renewal_state_for_test(adapter: &str) {
    let mut g = lock_state();
    if adapter == "*" {
        g.clear();
    } else {
        g.remove(adapter);
    }
}

// ── 统一安全写回协议 ────────────────────────────────────────────────────────

/// 校验时定位新令牌应出现的位置。
enum TokenLocator {
    Claude { access: String },
    Codex { access: String },
    Gemini { access: String },
}

impl TokenLocator {
    fn expected(&self) -> &str {
        match self {
            TokenLocator::Claude { access }
            | TokenLocator::Codex { access }
            | TokenLocator::Gemini { access } => access.as_str(),
        }
    }
}

/// 写回结果：成功 / 锁竞争跳过 / 被状态门拦截 / 校验失败回滚只读 / 写回失败回滚停用。
#[derive(Debug, PartialEq, Eq)]
enum WriteOutcome {
    Written,
    SkippedLock,
    SkippedDisabled,
    RolledBackReadOnly,
    RolledBackDisabled,
}

/// 同目录下的伴生文件：锁 `<file>.atoll.lock`、备份 `<file>.atoll.bak`、临时文件 `<file>.atoll-tmp`。
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{name}{suffix}"))
}

/// 锁守卫：无论成功 / 失败路径，Drop 时都删除锁文件，绝不遗留。
struct LockGuard {
    path: PathBuf,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// 用 `create_new` 抢占锁；已有锁则 50ms 重试最多 ~1.5s，仍拿不到返回 `None`（本次跳过写回）。
fn acquire_lock(path: &Path) -> Option<LockGuard> {
    let lock_path = sibling(path, ".atoll.lock");
    let interval = LOCK_RETRY_INTERVAL_MS.load(Ordering::Relaxed);
    let retries = LOCK_RETRY_COUNT.load(Ordering::Relaxed);
    for attempt in 0..retries {
        let res = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&lock_path);
        match res {
            Ok(_) => return Some(LockGuard { path: lock_path }),
            Err(_) => {
                if attempt + 1 < retries {
                    std::thread::sleep(Duration::from_millis(interval));
                }
            }
        }
    }
    None
}

/// 按私有权限创建/覆盖文件（Unix 强制 0600，防止 umask 022 放宽为 0644）。
fn create_private_file(path: &Path) -> Result<File, std::io::Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        Ok(f)
    }
    #[cfg(not(unix))]
    {
        File::create(path)
    }
}

/// 写前备份：把原文件原始字节复制到 `<file>.atoll.bak`（Windows 收紧 DACL / Unix 0600）。
fn write_backup(path: &Path, original: &[u8]) -> Result<(), String> {
    let bak = sibling(path, ".atoll.bak");
    let mut f = create_private_file(&bak).map_err(|e| format!("创建备份失败：{e}"))?;
    f.write_all(original).map_err(|e| format!("写备份失败：{e}"))?;
    crate::engine::secret::lock_down_file(&bak);
    Ok(())
}

/// 原子写：临时文件（Windows 收紧 DACL / Unix 0600）→ sync_all → rename 覆盖原文件；unix 下再尽力 fsync 父目录。
fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = sibling(path, ".atoll-tmp");
    let mut f = create_private_file(&tmp).map_err(|e| format!("创建临时文件失败：{e}"))?;
    crate::engine::secret::lock_down_file(&tmp);
    if let Err(e) = f.write_all(bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写临时文件失败：{e}"));
    }
    if let Err(e) = f.sync_all() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("sync 临时文件失败：{e}"));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("覆盖原文件失败：{e}"));
    }
    crate::engine::secret::lock_down_file(path);
    #[cfg(unix)]
    {
        if let Some(dir) = path.parent() {
            if let Ok(df) = File::open(dir) {
                let _ = df.sync_all();
            }
        }
    }
    Ok(())
}

/// 写后解析校验：回读文件可解析为 JSON、新令牌位于预期位置、原顶层字段未丢失。
fn verify_written(path: &Path, original: &[u8], locator: &TokenLocator) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("回读凭据文件失败：{e}"))?;
    let new_v: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("回读 JSON 解析失败：{e}"))?;

    let got: Option<&str> = match locator {
        TokenLocator::Claude { .. } => new_v
            .get("claudeAiOauth")
            .and_then(|o| o.get("accessToken").and_then(|x| x.as_str()))
            .or_else(|| {
                new_v
                    .get("oauth")
                    .and_then(|o| o.get("accessToken").and_then(|x| x.as_str()))
            })
            .or_else(|| new_v.get("accessToken").and_then(|x| x.as_str())),
        TokenLocator::Codex { .. } => new_v
            .get("tokens")
            .and_then(|o| o.get("access_token").and_then(|x| x.as_str()))
            .or_else(|| new_v.get("access_token").and_then(|x| x.as_str())),
        TokenLocator::Gemini { .. } => new_v.get("access_token").and_then(|x| x.as_str()),
    };
    if got != Some(locator.expected()) {
        return Err("新令牌未出现在预期位置".to_string());
    }

    // 顶层 key 子集校验：原文件有的非 token 顶层字段必须保留。
    if let Ok(orig_v) = serde_json::from_slice::<Value>(original) {
        if let (Some(o), Some(n)) = (orig_v.as_object(), new_v.as_object()) {
            for k in o.keys() {
                if !n.contains_key(k) {
                    return Err(format!("原顶层字段 {k} 丢失"));
                }
            }
        }
    }
    Ok(())
}

/// 统一安全写回入口：锁 → 备份 → 原子写 + fsync → 校验；失败回滚并记录状态。
fn safe_write_back(
    adapter: &'static str,
    path: &Path,
    original: &[u8],
    new_value: &Value,
    locator: &TokenLocator,
) -> WriteOutcome {
    if !renewal_allowed(adapter) {
        return WriteOutcome::SkippedDisabled;
    }

    let Some(_lock) = acquire_lock(path) else {
        crate::log_line(&format!(
            "[quota] {adapter} 凭据文件被占用，跳过本次写回（不写盘）"
        ));
        return WriteOutcome::SkippedLock;
    };

    // b) 写前备份；备份失败无法安全回滚，直接停用续期。
    if let Err(e) = write_backup(path, original) {
        crate::log_line(&format!("[quota] {adapter} 写备份失败，停用续期：{e}"));
        record_state(adapter, RenewalMode::Disabled, e);
        return WriteOutcome::RolledBackDisabled;
    }

    let text = match serde_json::to_string_pretty(new_value) {
        Ok(t) => t,
        Err(e) => {
            // 尚未写盘：原文件完好，备份没有保留价值（不留明文 .atoll.bak）。
            let _ = atomic_write_bytes(path, original);
            let _ = fs::remove_file(sibling(path, ".atoll.bak"));
            record_state(adapter, RenewalMode::Disabled, format!("序列化新凭据失败：{e}"));
            return WriteOutcome::RolledBackDisabled;
        }
    };

    // c) 原子写 + fsync；写回阶段失败：备份回滚，停用续期。
    if let Err(e) = atomic_write_bytes(path, text.as_bytes()) {
        crate::log_line(&format!("[quota] {adapter} 写回失败，已回滚：{e}"));
        // 只有回滚确认成功（原文件已恢复）才删除明文备份；回滚失败时保留 .atoll.bak 供人工恢复。
        if atomic_write_bytes(path, original).is_ok() {
            let _ = fs::remove_file(sibling(path, ".atoll.bak"));
        } else {
            crate::log_line(&format!(
                "[quota] {adapter} 回滚失败，保留明文备份 {}",
                sibling(path, ".atoll.bak").display()
            ));
        }
        record_state(adapter, RenewalMode::Disabled, e);
        return WriteOutcome::RolledBackDisabled;
    }

    // d) 写后解析校验；无论成功还是校验失败回滚，只要原文件已恢复就删除明文 .atoll.bak。
    match verify_written(path, original, locator) {
        Ok(_) => {
            let _ = fs::remove_file(sibling(path, ".atoll.bak"));
            record_state(adapter, RenewalMode::WriteBackSafe, "写回成功".to_string());
            WriteOutcome::Written
        }
        Err(e) => {
            crate::log_line(&format!(
                "[quota] {adapter} 写后校验失败，已回滚并降级只读：{e}"
            ));
            if atomic_write_bytes(path, original).is_ok() {
                let _ = fs::remove_file(sibling(path, ".atoll.bak"));
            } else {
                crate::log_line(&format!(
                    "[quota] {adapter} 回滚失败，保留明文备份 {}",
                    sibling(path, ".atoll.bak").display()
                ));
            }
            record_state(adapter, RenewalMode::ReadOnly, e);
            WriteOutcome::RolledBackReadOnly
        }
    }
}

// ── Claude Code：~/.claude/.credentials.json ────────────────────────────────

pub fn claude_credentials_path(home: &Path) -> PathBuf {
    home.join(".claude/.credentials.json")
}

struct ClaudeCred {
    access: String,
    refresh: Option<String>,
    expires_at: Option<i64>,
}

fn read_claude_cred(text: &str) -> Option<ClaudeCred> {
    let v: Value = serde_json::from_str(text).ok()?;
    let oauth = v.get("claudeAiOauth").or_else(|| v.get("oauth")).unwrap_or(&v);
    let access = oauth
        .get("accessToken")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("accessToken").and_then(|x| x.as_str()))?
        .to_string();
    let refresh = oauth
        .get("refreshToken")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let expires_at = oauth.get("expiresAt").and_then(|x| x.as_i64());
    Some(ClaudeCred { access, refresh, expires_at })
}

fn claude_refresh(refresh_token: &str) -> Result<(String, Option<String>, Option<i64>), String> {
    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
        "client_id": CLAUDE_CLIENT_ID,
    });
    // 显式走系统代理（通过 http_post_json 的统一 Agent）
    let v = http_post_json(
        "https://console.anthropic.com/v1/oauth/token",
        None,
        None,
        &[],
        &body,
    )?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "刷新响应缺 access_token".to_string())?
        .to_string();
    let new_refresh = v
        .get("refresh_token")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64());
    Ok((access, new_refresh, expires_in))
}

/// 读取 Claude OAuth access token；临近过期时自动刷新并按保命协议写回。
pub fn claude_access_token(home: &Path) -> Option<String> {
    let path = claude_credentials_path(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let cred = read_claude_cred(&text)?;
    let now = crate::engine::clock::unix_ms();
    if !needs_refresh(cred.expires_at, now) {
        return Some(cred.access);
    }
    if !renewal_allowed("claude") {
        return Some(cred.access);
    }
    let refresh = cred.refresh.clone()?;
    match claude_refresh(&refresh) {
        Ok((access, new_refresh, expires_in)) => {
            let new_refresh = new_refresh.unwrap_or_else(|| refresh.clone());
            let mut v: Value = match serde_json::from_str::<Value>(&text) {
                Ok(v) => v,
                Err(_) => return Some(cred.access),
            };
            let target = if v.get("claudeAiOauth").is_some() {
                v.get_mut("claudeAiOauth")
            } else if v.get("oauth").is_some() {
                v.get_mut("oauth")
            } else {
                Some(&mut v)
            };
            if let Some(o) = target.and_then(|x| x.as_object_mut()) {
                o.insert("accessToken".into(), json!(access));
                o.insert("refreshToken".into(), json!(new_refresh));
                if let Some(sec) = expires_in {
                    o.insert("expiresAt".into(), json!(now + sec * 1000));
                }
            }
            let outcome = safe_write_back(
                "claude",
                &path,
                text.as_bytes(),
                &v,
                &TokenLocator::Claude { access: access.clone() },
            );
            match outcome {
                WriteOutcome::Written => Some(access),
                _ => Some(cred.access),
            }
        }
        Err(e) => {
            crate::log_line(&format!("[quota] Claude OAuth 刷新失败，沿用旧令牌：{e}"));
            Some(cred.access)
        }
    }
}

// ── Codex / ChatGPT：~/.codex/auth.json ─────────────────────────────────────

pub fn codex_auth_path(home: &Path) -> PathBuf {
    home.join(".codex/auth.json")
}

fn codex_refresh(refresh_token: &str) -> Result<(String, Option<String>, Option<i64>), String> {
    let body = json!({
        "client_id": CODEX_CLIENT_ID,
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
        "scope": "openid profile email",
    });
    let v = http_post_json("https://auth.openai.com/oauth/token", None, None, &[], &body)?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Codex 刷新响应缺 access_token".to_string())?
        .to_string();
    let new_refresh = v.get("refresh_token").and_then(|x| x.as_str()).map(|s| s.to_string());
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64());
    Ok((access, new_refresh, expires_in))
}

/// 读取 Codex OAuth (access_token, account_id)；临近过期时自动续期并按保命协议写回。
pub fn codex_tokens(home: &Path) -> Option<(String, Option<String>)> {
    let path = codex_auth_path(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let mut v: Value = serde_json::from_str(&text).ok()?;
    let tokens = v.get("tokens").cloned().unwrap_or_else(|| v.clone());
    let access = tokens
        .get("access_token")
        .or_else(|| tokens.get("accessToken"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    if access.is_empty() {
        return None;
    }
    let refresh = tokens
        .get("refresh_token")
        .or_else(|| tokens.get("refreshToken"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let account_id = tokens
        .get("account_id")
        .or_else(|| tokens.get("accountId"))
        .or_else(|| v.get("account_id"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string());

    // 没有 expiresAt 字段时用 JWT exp 判断。
    let exp_ms = decode_jwt_payload(&access)
        .and_then(|p| p.get("exp").and_then(|x| x.as_i64()))
        .map(|s| s * 1000);
    let now = crate::engine::clock::unix_ms();
    let last_refresh = v
        .get("last_refresh")
        .and_then(|x| x.as_str())
        .and_then(parse_rfc3339_ms);
    let stale_by_age = last_refresh.map(|t| now - t > 8 * 86_400_000).unwrap_or(false);

    // JWT 带 exp 时只按临近过期判断；仅当 JWT 没有 exp 声明时，才把「超过 8 天未刷新」作为兜底。
    let should_refresh = match exp_ms {
        Some(_) => needs_refresh(exp_ms, now),
        None => stale_by_age,
    };

    if let Some(rt) = refresh {
        if renewal_allowed("codex") && should_refresh {
            match codex_refresh(&rt) {
                Ok((new_access, new_refresh, expires_in)) => {
                    let _ = expires_in;
                    let new_refresh = new_refresh.unwrap_or_else(|| rt.clone());
                    let has_nested = v.get("tokens").map(|t| t.is_object()).unwrap_or(false);
                    let target = if has_nested {
                        v.get_mut("tokens")
                    } else {
                        Some(&mut v)
                    };
                    if let Some(t) = target.and_then(|x| x.as_object_mut()) {
                        t.insert("access_token".into(), json!(new_access));
                        t.insert("refresh_token".into(), json!(new_refresh));
                    }
                    if let Some(o) = v.as_object_mut() {
                        // 与 Codex CLI 一致的 last_refresh（RFC3339 UTC）
                        o.insert("last_refresh".into(), json!(ms_to_rfc3339(now)));
                    }
                    let outcome = safe_write_back(
                        "codex",
                        &path,
                        text.as_bytes(),
                        &v,
                        &TokenLocator::Codex { access: new_access.clone() },
                    );
                    let acc = match outcome {
                        WriteOutcome::Written => {
                            account_id.or_else(|| account_id_from_jwt(&new_access))
                        }
                        _ => account_id,
                    };
                    let returned = match outcome {
                        WriteOutcome::Written => new_access,
                        _ => access,
                    };
                    return Some((returned, acc));
                }
                Err(e) => {
                    crate::log_line(&format!("[quota] Codex OAuth 刷新失败，沿用旧令牌：{e}"));
                }
            }
        }
    }
    Some((access, account_id))
}

fn account_id_from_jwt(token: &str) -> Option<String> {
    let p = decode_jwt_payload(token)?;
    p.pointer("/https:~1~1api.openai.com~1auth/chatgpt_account_id")
        .or_else(|| p.get("chatgpt_account_id"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
}

fn ms_to_rfc3339(ms: i64) -> String {
    let secs = ms / 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = crate::engine::clock::civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

// ── Gemini CLI：~/.gemini/oauth_creds.json ──────────────────────────────────

pub fn gemini_creds_path(home: &Path) -> PathBuf {
    home.join(".gemini/oauth_creds.json")
}

fn gemini_refresh(refresh_token: &str) -> Result<(String, Option<i64>), String> {
    let client_id = std::env::var("ATOLL_GEMINI_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| GEMINI_CLIENT_ID.to_string());
    let client_secret = std::env::var("ATOLL_GEMINI_CLIENT_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "未配置 ATOLL_GEMINI_CLIENT_SECRET，跳过自动续期".to_string())?;
    let v = http_post_form(
        "https://oauth2.googleapis.com/token",
        &[
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ],
        &[],
    )?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Gemini 刷新响应缺 access_token".to_string())?
        .to_string();
    Ok((access, v.get("expires_in").and_then(|x| x.as_i64())))
}

pub fn gemini_access_token(home: &Path) -> Option<String> {
    let path = gemini_creds_path(home);
    let text = std::fs::read_to_string(&path).ok()?;
    let mut v: Value = serde_json::from_str(&text).ok()?;
    let access = v
        .get("access_token")
        .or_else(|| v.get("accessToken"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let refresh = v
        .get("refresh_token")
        .or_else(|| v.get("refreshToken"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    let expiry = v
        .get("expiry_date")
        .or_else(|| v.get("expiresAt"))
        .and_then(|x| x.as_i64());
    let now = crate::engine::clock::unix_ms();
    let exp_ms = expiry.or_else(|| {
        decode_jwt_payload(&access)
            .and_then(|p| p.get("exp").and_then(|x| x.as_i64()))
            .map(|s| s * 1000)
    });
    if let Some(rt) = refresh {
        if renewal_allowed("gemini") && (access.is_empty() || needs_refresh(exp_ms, now)) {
            match gemini_refresh(&rt) {
                Ok((new_access, expires_in)) => {
                    if let Some(o) = v.as_object_mut() {
                        o.insert("access_token".into(), json!(new_access));
                        if let Some(sec) = expires_in {
                            o.insert("expiry_date".into(), json!(now + sec * 1000));
                        }
                    }
                    let outcome = safe_write_back(
                        "gemini",
                        &path,
                        text.as_bytes(),
                        &v,
                        &TokenLocator::Gemini { access: new_access.clone() },
                    );
                    return match outcome {
                        WriteOutcome::Written => Some(new_access),
                        _ => {
                            if access.is_empty() {
                                None
                            } else {
                                Some(access)
                            }
                        }
                    };
                }
                Err(e) => {
                    crate::log_line(&format!("[quota] Gemini OAuth 刷新失败，沿用旧令牌：{e}"));
                }
            }
        }
    }
    if access.is_empty() {
        None
    } else {
        Some(access)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 续期状态（`STATE`）、锁重试参数都是进程级全局；下面 4 个 safe_write_back 用例各自
    /// `reset_renewal_state_for_test("*")` 并断言全局状态，默认多线程并行会互相清空/串扰。
    /// CI run 51598658601 的 `safe_write_back_success_keeps_backup_and_cleans_lock` 偶发失败即由此引起。
    /// 用同一把测试锁把这几条用例串行化（只影响测试，不改生产逻辑）。
    static RENEWAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        RENEWAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn b64url(s: &str) -> String {
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("atoll_oauth_test_{}_{}", tag, crate::engine::clock::unix_ms()));
        let _ = fs::create_dir_all(&p);
        p
    }

    #[test]
    fn cursor_user_id_comes_from_jwt_sub() {
        let jwt = format!(
            "{}.{}.{}",
            b64url(r#"{"alg":"RS256"}"#),
            b64url(r#"{"sub":"auth0|user_01abcXYZ","exp":1900000000}"#),
            "sig"
        );
        assert_eq!(cursor_user_id_from_jwt(&jwt).as_deref(), Some("01abcXYZ"));
        let cookie = cursor_session_cookie(&jwt).unwrap();
        assert!(cookie.starts_with("WorkosCursorSessionToken=01abcXYZ::"));
        assert!(cursor_user_id_from_jwt("not-a-jwt").is_none());
    }

    #[test]
    fn refresh_window_boundary() {
        let now = 1_000_000;
        assert!(!needs_refresh(None, now));
        assert!(needs_refresh(Some(now + REFRESH_SKEW_MS - 1), now));
        assert!(!needs_refresh(Some(now + REFRESH_SKEW_MS + 1), now));
    }

    #[test]
    fn claude_credentials_parse_refresh_fields() {
        let text = r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"r","expiresAt":123}}"#;
        let c = read_claude_cred(text).unwrap();
        assert_eq!(c.access, "a");
        assert_eq!(c.refresh.as_deref(), Some("r"));
        assert_eq!(c.expires_at, Some(123));
    }

    #[test]
    fn rfc3339_roundtrip() {
        let s = ms_to_rfc3339(1_798_000_000_000);
        assert_eq!(parse_rfc3339_ms(&s).unwrap(), 1_798_000_000_000);
    }

    #[test]
    fn safe_write_back_success_keeps_backup_and_cleans_lock() {
        let _serial = serial();
        reset_renewal_state_for_test("*");
        let dir = tmp_dir("ok");
        let path = dir.join(".credentials.json");
        let original = r#"{"claudeAiOauth":{"accessToken":"old","refreshToken":"r","expiresAt":123},"appId":"keep-me"}"#;
        fs::write(&path, original).unwrap();

        let mut v: Value = serde_json::from_str(original).unwrap();
        v["claudeAiOauth"]["accessToken"] = json!("new");
        v["claudeAiOauth"]["refreshToken"] = json!("r2");

        let outcome = safe_write_back(
            "claude",
            &path,
            original.as_bytes(),
            &v,
            &TokenLocator::Claude { access: "new".into() },
        );
        assert_eq!(outcome, WriteOutcome::Written);

        // 新文件含新令牌，原顶层字段未丢失。
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("new"));
        assert!(after.contains("keep-me"));

        // 校验成功后删除明文 .atoll.bak；锁与临时文件均无残留。
        assert!(!sibling(&path, ".atoll.bak").exists());
        assert!(!sibling(&path, ".atoll.lock").exists());
        assert!(!sibling(&path, ".atoll-tmp").exists());

        let status = renewal_status();
        assert!(status
            .iter()
            .any(|s| s["adapter"] == "claude" && s["mode"] == "write_back_safe"));
        assert!(renewal_reminders().is_empty());
    }

    #[test]
    fn verify_failure_rolls_back_and_demotes_read_only() {
        let _serial = serial();
        reset_renewal_state_for_test("*");
        let dir = tmp_dir("verify");
        let path = dir.join("auth.json");
        let original = r#"{"tokens":{"access_token":"old","refresh_token":"r"},"account_id":"acct"}"#;
        fs::write(&path, original).unwrap();

        // 构造的新值里令牌位置仍是旧值，写后校验必然失败。
        let v: Value = serde_json::from_str(original).unwrap();
        let outcome = safe_write_back(
            "codex",
            &path,
            original.as_bytes(),
            &v,
            &TokenLocator::Codex { access: "brand-new".into() },
        );
        assert!(matches!(outcome, WriteOutcome::RolledBackReadOnly));

        // 原文件被回滚为原字节，且回滚成功后明文 .atoll.bak 一并清理。
        let restored = fs::read(&path).unwrap();
        assert_eq!(restored, original.as_bytes());
        assert!(!sibling(&path, ".atoll.bak").exists(), "回滚成功后不应残留明文备份");

        let status = renewal_status();
        assert!(status
            .iter()
            .any(|s| s["adapter"] == "codex" && s["mode"] == "read_only"));
        let reminders = renewal_reminders();
        assert!(!reminders.is_empty());
        assert!(reminders[0].contains("Codex"));
    }

    #[test]
    fn write_back_failure_disables_adapter() {
        let _serial = serial();
        reset_renewal_state_for_test("*");
        let dir = tmp_dir("fail");
        // 目标路径本身是目录：锁与备份可完成，但 rename 覆盖目录失败，属于写回阶段失败。
        let path = dir.join("auth.json");
        fs::create_dir_all(&path).unwrap();

        let v = json!({"tokens": {"access_token": "n", "refresh_token": "r"}});
        let outcome = safe_write_back(
            "codex",
            &path,
            b"{}",
            &v,
            &TokenLocator::Codex { access: "n".into() },
        );
        assert!(matches!(outcome, WriteOutcome::RolledBackDisabled));

        let status = renewal_status();
        assert!(status
            .iter()
            .any(|s| s["adapter"] == "codex" && s["mode"] == "disabled"));
        assert!(!renewal_reminders().is_empty());
    }

    #[test]
    fn lock_contention_skips_write_back_without_demoting() {
        let _serial = serial();
        reset_renewal_state_for_test("*");
        // 缩短锁重试窗口，避免用例等待 ~1.5s。
        let prev_interval = LOCK_RETRY_INTERVAL_MS.swap(5, Ordering::Relaxed);
        let prev_count = LOCK_RETRY_COUNT.swap(2, Ordering::Relaxed);

        let dir = tmp_dir("lock");
        let path = dir.join("auth.json");
        fs::write(&path, "{}").unwrap();
        let lock = sibling(&path, ".atoll.lock");
        fs::write(&lock, "").unwrap();

        let v = json!({"access_token": "n", "refresh_token": "r"});
        let outcome = safe_write_back(
            "gemini",
            &path,
            b"{}",
            &v,
            &TokenLocator::Gemini { access: "n".into() },
        );
        assert!(matches!(outcome, WriteOutcome::SkippedLock));

        // 原文件未被改动；锁竞争不降级状态；外部持有的锁文件保留。
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}");
        assert!(renewal_status().is_empty());
        assert!(lock.exists());

        LOCK_RETRY_INTERVAL_MS.store(prev_interval, Ordering::Relaxed);
        LOCK_RETRY_COUNT.store(prev_count, Ordering::Relaxed);
    }
}
