// 轻量版本检查 + 一键热更新（零额外 Tauri 插件）
//
// manifest 是任意静态 HTTP(S) JSON，且必须带 Ed25519 签名：
//   { "version":"0.4.0",
//     "url":"https://example.com/Atoll_0.4.0_x64-setup.exe",
//     "kind":"nsis" | "msi" | "exe",
//     "sha256":"下载文件的 SHA-256（十六进制）",
//     "notes":"本次更新说明",
//     "signature":"base64(Ed25519 签名，覆盖 kind/notes/sha256/url/version 规范化载荷)" }
//
// 验签约定：载荷 = 按字母序排序的紧凑 JSON（kind, notes, sha256, url, version），
// 不含 signature 字段；签名用发布私钥签发，公钥内嵌（构建期 env 可覆盖）。
// 缺签名 / 签名不符 / 公钥未配置一律拒绝更新；之后再校验下载包 sha256。
//
// 一键更新：下载到 %LOCALAPPDATA%\atoll\updates\（私有目录 + 受保护 DACL），
// 校验 sha256，静默启动安装包后退出自己。
// 没有配置 manifest / 当前已是最新 / 校验失败时都直说，不假装更新成功。

use base64::Engine as _;
use ed25519_dalek::{Signature, VerifyingKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::time::Duration;

/// 内嵌发布公钥（base64，32 字节 Ed25519 验证公钥）。
/// 构建期可用环境变量 `ATOLL_RELEASE_PUBLIC_KEY` 覆盖；为空表示未配置公钥，
/// 此时清单验签一律拒绝（fail-closed），不允许「无签名即放行」。
const RELEASE_PUBLIC_KEY: &str = match option_env!("ATOLL_RELEASE_PUBLIC_KEY") {
    Some(k) => k,
    None => "",
};

/// 签名清单覆盖的载荷字段（不含 signature 本身），按字母序规范化序列化后参与验签。
const SIGNED_FIELDS: &[&str] = &["kind", "notes", "sha256", "url", "version"];

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn ver_parts(s: &str) -> Vec<u64> {
    s.trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .take(3)
        .map(|x| x.parse::<u64>().unwrap_or(0))
        .collect()
}

/// 解析 x.y.z[-pre][+build]（支持 v 前缀）；核心三段非纯数字时返回 None 走宽松回退。
fn parse_semver(s: &str) -> Option<([u64; 3], Option<String>)> {
    let t = s.trim().trim_start_matches('v');
    let build_split = t.split_once('+').map_or(t, |(a, _)| a);
    let (core, pre) = build_split.split_once('-').map_or((build_split, None), |(a, b)| (a, Some(b.to_string())));
    let nums: Vec<u64> = core.split('.').map(|x| x.parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
    if nums.len() != 3 {
        return None;
    }
    Some(([nums[0], nums[1], nums[2]], pre))
}

fn cmp_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let ia: Vec<&str> = a.split('.').collect();
    let ib: Vec<&str> = b.split('.').collect();
    for (x, y) in ia.iter().zip(ib.iter()) {
        if x == y {
            continue;
        }
        let nx = x.parse::<u64>().ok();
        let ny = y.parse::<u64>().ok();
        let ord = match (nx, ny) {
            (Some(px), Some(py)) => px.cmp(&py),
            (Some(_), None) => Ordering::Less, // 数字标识符优先级低于字母标识符
            (None, Some(_)) => Ordering::Greater,
            (None, None) => x.as_bytes().cmp(y.as_bytes()),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ia.len().cmp(&ib.len())
}

/// 语义化版本比较：latest > current（遵循 SemVer：预发布版低于同号正式版，忽略 +build 元数据）。
pub fn is_newer(latest: &str, current: &str) -> bool {
    if let (Some((na, pa)), Some((nb, pb))) = (parse_semver(latest), parse_semver(current)) {
        for i in 0..3 {
            if na[i] != nb[i] {
                return na[i] > nb[i];
            }
        }
        return match (pa.as_deref(), pb.as_deref()) {
            (None, None) => false,
            (Some(_), None) => false, // 0.4.0-beta 不比 0.4.0 新
            (None, Some(_)) => true,  // 0.4.0 比 0.4.0-beta 新
            (Some(a), Some(b)) => cmp_prerelease(a, b).is_gt(),
        };
    }
    let a = ver_parts(latest);
    let b = ver_parts(current);
    for i in 0..3 {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn normalize_manifest(v: &Value) -> Result<Value, String> {
    let latest = v
        .get("version")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("tag_name").and_then(|x| x.as_str()))
        .map(|s| s.trim().trim_start_matches('v').to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "更新清单缺少 version".to_string())?;
    // 兼容 GitHub Releases API：从 assets 里拿第一个安装包
    let (url, kind) = if let Some(a) = v.get("assets").and_then(|x| x.as_array()) {
        let pick = a.iter().find_map(|it| {
            let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_lowercase();
            let u = it.get("browser_download_url").and_then(|x| x.as_str()).unwrap_or("");
            if u.is_empty() {
                return None;
            }
            if name.ends_with(".msi") {
                Some((u.to_string(), "msi".to_string()))
            } else if name.ends_with(".exe") {
                Some((u.to_string(), "nsis".to_string()))
            } else {
                None
            }
        });
        match pick {
            Some((u, k)) => (u, k),
            None => (String::new(), "nsis".to_string()),
        }
    } else {
        let u = v.get("url").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        let kind = v
            .get("kind")
            .and_then(|x| x.as_str())
            .unwrap_or("nsis")
            .trim()
            .to_lowercase();
        (u, kind)
    };
    let sha = v
        .get("sha256")
        .or_else(|| v.get("checksum"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let notes = v
        .get("notes")
        .or_else(|| v.get("body"))
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .chars()
        .take(600)
        .collect::<String>();
    Ok(json!({
        "version": latest,
        "url": url,
        "kind": if kind.is_empty() { "nsis".to_string() } else { kind },
        "sha256": sha,
        "notes": notes,
    }))
}

/// 解析原始清单文本（仅做字段规范化，不做验签；测试辅助）。
#[cfg(test)]
fn parse_manifest(text: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("更新清单不是 JSON：{e}"))?;
    normalize_manifest(&v)
}

/// 构造参与验签的规范化载荷：按 SIGNED_FIELDS 字母序输出紧凑 JSON，不含 signature。
pub fn canonical_payload(v: &Value) -> Result<String, String> {
    let mut map = serde_json::Map::new();
    for k in SIGNED_FIELDS {
        map.insert(
            (*k).to_string(),
            v.get(*k).cloned().unwrap_or(Value::Null),
        );
    }
    serde_json::to_string(&Value::Object(map))
        .map_err(|e| format!("规范化载荷序列化失败：{e}"))
}

/// 用指定验证公钥校验清单签名：缺签名 / 签名不符一律拒绝。
pub fn verify_manifest_with_pk(raw: &Value, pk: &VerifyingKey) -> Result<(), String> {
    let sig_b64 = raw
        .get("signature")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "清单缺少 signature 字段（Ed25519 签名）".to_string())?;
    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(sig_b64.trim())
        .map_err(|e| format!("signature 不是合法 base64：{e}"))?;
    let sig: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "signature 必须是 64 字节 Ed25519 签名")?;
    let normalized = normalize_manifest(raw)?;
    let message = canonical_payload(&normalized)?;
    pk.verify_strict(message.as_bytes(), &Signature::from_bytes(&sig))
        .map_err(|e| format!("清单签名校验失败：{e}"))?;
    Ok(())
}

/// 签发端与验签端共用的签名入口：先按 normalize_manifest 规范化，再对 canonical_payload 签名，
/// 最后把规范化字段与 signature 一起写回 raw，并用私钥对应的公钥自验一次。
/// （正式调用方是 examples/sign_manifest.rs 与单元测试；主程序只做验签所以非 test 构建不引用。）
#[allow(dead_code)]
pub fn sign_manifest_with_key(raw: &mut Value, key: &ed25519_dalek::SigningKey) -> Result<(), String> {
    use ed25519_dalek::Signer;
    let normalized = normalize_manifest(raw)?;
    let message = canonical_payload(&normalized)?;
    let sig = key.sign(message.as_bytes());
    let mut signed = normalized;
    signed["signature"] = Value::String(
        base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()),
    );
    verify_manifest_with_pk(&signed, &key.verifying_key())?;
    *raw = signed;
    Ok(())
}

/// 校验清单签名：缺签名 / 签名不符 / 公钥未配置一律拒绝。
fn verify_manifest(raw: &Value) -> Result<(), String> {
    if RELEASE_PUBLIC_KEY.trim().is_empty() {
        return Err("未配置发布公钥，拒绝验签更新（构建时设置 ATOLL_RELEASE_PUBLIC_KEY）".into());
    }
    let pk_bytes = base64::engine::general_purpose::STANDARD
        .decode(RELEASE_PUBLIC_KEY.trim())
        .map_err(|e| format!("内嵌公钥 base64 错误：{e}"))?;
    let pk_arr: [u8; 32] = pk_bytes
        .try_into()
        .map_err(|_| "公钥必须是 32 字节")?;
    let pk = VerifyingKey::from_bytes(&pk_arr).map_err(|e| format!("内嵌公钥非法：{e}"))?;
    verify_manifest_with_pk(raw, &pk)
}

/// 校验 URL 必须走 https://：拒绝 http:// 明文降级与内网 SSRF。
/// 测试构建（cfg(test)）额外放行回环 http://（localhost / 127.0.0.1 / [::1]），便于本地单测。
fn require_https(url: &str) -> Result<(), String> {
    let u = url.trim();
    #[cfg(not(test))]
    {
        if u.starts_with("https://") {
            Ok(())
        } else {
            Err("更新源 URL 必须使用 https://（拒绝 http:// 明文降级）".into())
        }
    }
    #[cfg(test)]
    {
        if u.starts_with("https://") {
            return Ok(());
        }
        if u.starts_with("http://") && is_loopback_host(u) {
            return Ok(());
        }
        Err("更新源 URL 必须使用 https://（测试构建仅放行回环 http://）".into())
    }
}

/// 从 `http://host[:port]/...` 里取出主机名（仅测试构建的回环放行用）。
#[cfg(test)]
fn is_loopback_host(u: &str) -> bool {
    let host = u
        .strip_prefix("http://")
        .unwrap_or(u)
        .split('/')
        .next()
        .unwrap_or("");
    //  bracketed IPv6：`[::1]:8080`，括号内不能再按冒号切
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or(rest)
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn fetch_manifest(url: &str) -> Result<Value, String> {
    let u = url.trim();
    if u.is_empty() {
        return Err("还没配置更新源：在 设置 → 更新 里填更新清单 URL（一个静态 JSON 地址）".into());
    }
    require_https(u)?;
    const MAX_MANIFEST_BYTES: u64 = 1024 * 1024; // 1 MiB：防异常源用超大 body 撑爆内存
    let resp = ureq::get(u)
        .timeout(Duration::from_secs(8))
        .call()
        .map_err(|e| format!("连不上更新源：{e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取更新清单失败：{e}"))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("更新清单超过 1MB 大小上限，已拒绝读取".into());
    }
    let body = String::from_utf8(bytes).map_err(|_| "更新清单不是合法 UTF-8 文本".to_string())?;
    let raw: Value =
        serde_json::from_str(&body).map_err(|e| format!("更新清单不是 JSON：{e}"))?;
    verify_manifest(&raw)?;
    normalize_manifest(&raw)
}

/// 检查更新；返回 {current, latest, has_update, url, kind, sha256, notes}
pub fn check(manifest_url: &str) -> Result<Value, String> {
    let m = fetch_manifest(manifest_url)?;
    let latest = m["version"].as_str().unwrap_or("");
    let has = is_newer(latest, CURRENT);
    Ok(json!({
        "current": CURRENT,
        "latest": latest,
        "has_update": has,
        "url": m["url"],
        "kind": m["kind"],
        "sha256": m["sha256"],
        "notes": m["notes"],
    }))
}

fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("打开下载文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("读下载文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// 比对下载包 sha256（大小写不敏感），不符返回 Err。
fn verify_sha256(actual: &str, want: &str) -> Result<(), String> {
    if !actual.eq_ignore_ascii_case(want) {
        // 截断摘要必须按字符（char）取，不能按字节切片：多字节 / 全角字符会切坏 UTF-8 panic。
        let a: String = actual.chars().take(12).collect();
        let w: String = want.chars().take(12).collect();
        return Err(format!("安装包校验失败（sha256 不匹配）：期望 {w}…，实际 {a}…"));
    }
    Ok(())
}

const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB 单包上限

/// 下载文件名只允许安全字符，杜绝签名清单里的 version 携带路径分隔符/`..`。
fn safe_file_version(v: &str) -> String {
    let mut s: String = v
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '_' })
        .collect();
    s = s.trim_matches('.').to_string();
    if s.is_empty() {
        "new".to_string()
    } else {
        s
    }
}

/// 更新包私有下载目录：`%LOCALAPPDATA%\atoll\updates\`。
///
/// 不用 `%TEMP%`：那里普通用户也可写，存在目录联接（symlink/junction）与残留包被替换的
/// TOCTOU 风险；私有目录创建后再套一层受保护 DACL（仅当前用户 + SYSTEM + Administrators）。
fn updates_dir() -> Result<std::path::PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("atoll"));
    let dir = base.join("atoll").join("updates");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建更新目录失败：{e}"))?;
    lock_down_dir(&dir);
    Ok(dir)
}

/// 本地诊断日志：更新器独立成模块（examples/sign_manifest 也编译本文件），
/// 不依赖 crate::host；非 Windows / 示例构建下降级到 stderr。
fn log_warn(msg: &str) {
    eprintln!("[update] {msg}");
}

/// 收紧目录 ACL：仅当前用户 SID、SYSTEM（SY）与本地管理员组（BA）完全控制，阻断继承。
#[cfg(windows)]
fn current_user_sid_string() -> Result<String, String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct TokenGuard(HANDLE);
    impl Drop for TokenGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
    struct LocalStringGuard(*mut core::ffi::c_void);
    impl Drop for LocalStringGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = LocalFree(HLOCAL(self.0));
                }
            }
        }
    }

    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|e| format!("OpenProcessToken 失败：{e}"))?;
        let _token_guard = TokenGuard(token);

        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
        let min_size = std::mem::size_of::<TOKEN_USER>();
        if (needed as usize) < min_size {
            return Err("GetTokenInformation 返回长度不足".to_string());
        }
        let word_len = (needed as usize).div_ceil(std::mem::size_of::<usize>());
        let mut buf = vec![0usize; word_len];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            needed,
            &mut needed,
        )
        .map_err(|e| format!("GetTokenInformation(TokenUser) 失败：{e}"))?;

        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_pwstr = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut sid_pwstr)
            .map_err(|e| format!("ConvertSidToStringSidW 失败：{e}"))?;
        let _sid_guard = LocalStringGuard(sid_pwstr.0 as *mut core::ffi::c_void);
        sid_pwstr
            .to_string()
            .map_err(|e| format!("SID 转 UTF-8 失败：{e}"))
    }
}

/// 收紧目录 ACL（Windows 实现）；失败只记日志，不阻断下载主流程。
#[cfg(windows)]
fn lock_down_dir(path: &std::path::Path) {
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
            log_warn(&format!("获取当前用户 SID 失败，更新目录 ACL 未收紧：{e}"));
            return;
        }
    };
    // D:P = 显式保护型 DACL（阻断继承）；(A;;FA;;;sid) 等三条 ACE 完全控制。
    let sddl = format!("D:P(A;;FA;;;{sid})(A;;FA;;;SY)(A;;FA;;;BA)");
    unsafe {
        let sddl_w: Vec<u16> = sddl.encode_utf16().chain([0u16]).collect();
        let mut sd = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            1,
            &mut sd,
            None,
        )
        .is_err()
        {
            log_warn("解析 SDDL 失败，更新目录 ACL 未收紧");
            return;
        }
        let mut present = BOOL(0);
        let mut defaulted = BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        if GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted).is_err() {
            let _ = LocalFree(HLOCAL(sd.0));
            log_warn("提取 DACL 失败，更新目录 ACL 未收紧");
            return;
        }
        let path_w: Vec<u16> = path.as_os_str().encode_wide().chain([0u16]).collect();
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
            log_warn(&format!("更新目录 ACL 收紧失败（Win32 错误 {}）", r.0));
        }
    }
}

#[cfg(unix)]
fn lock_down_dir(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

/// OsRng 生成随机十六进制文件名（12 字节 = 24 位十六进制），避免可预测临时文件名被抢注。
fn random_name() -> String {
    use rand_core::{OsRng, RngCore};
    let mut bytes = [0u8; 12];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// 清理更新目录里上次失败/中断遗留的 `.part` 文件，以及除 `keep` 之外的旧版本安装包。
fn clean_residue(dir: &std::path::Path, keep: Option<&std::path::Path>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            let name = ent.file_name().to_string_lossy().into_owned();
            let is_stale_part = ext == "part";
            let is_old_pkg = matches!(ext, "exe" | "msi")
                && name.starts_with("Atoll-")
                && keep.map_or(true, |k| p != k);
            if is_stale_part || is_old_pkg {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// 下载并校验安装包，返回本地文件路径
fn download_verified(m: &Value) -> Result<std::path::PathBuf, String> {
    let url = m["url"].as_str().unwrap_or("");
    if url.is_empty() {
        return Err("更新清单里没有可下载的安装包 url".into());
    }
    require_https(url)?;
    let want = m["sha256"].as_str().unwrap_or("").to_lowercase();
    if want.len() != 64 || !want.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("更新清单缺少合法的 sha256 校验值：拒绝执行未校验的安装包".into());
    }
    let kind = m["kind"].as_str().unwrap_or("nsis");
    let ext = if kind == "msi" { "msi" } else { "exe" };
    let dir = updates_dir()?;
    // 启动前清理历史残留：上次中断的 .part 与旧版本安装包（本次下载成功后再清一遍）
    clean_residue(&dir, None);
    let stamp = safe_file_version(m["version"].as_str().unwrap_or("new"));
    let rand = random_name();
    let path = dir.join(format!("Atoll-{stamp}-{rand}.{ext}"));
    let tmp = dir.join(format!("{rand}.{ext}.part"));
    // 任意下载/写入/校验错误都统一清理 .part，避免半截文件长期残留
    let result: Result<(), String> = (|| {
        let resp = ureq::get(url)
            .timeout(Duration::from_secs(120))
            .call()
            .map_err(|e| format!("下载更新包失败：{e}"))?;
        let mut file = std::fs::File::create(&tmp).map_err(|e| format!("建下载文件失败：{e}"))?;
        let mut reader = resp.into_reader().take(MAX_DOWNLOAD_BYTES + 1);
        let mut buf = [0u8; 65536];
        let mut total: u64 = 0;
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("下载中断：{e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_DOWNLOAD_BYTES {
                return Err("安装包超过 512MB 大小上限，已中止下载".into());
            }
            file.write_all(&buf[..n]).map_err(|e| format!("写下载文件失败：{e}"))?;
        }
        file.flush().map_err(|e| format!("刷写下载文件失败：{e}"))?;
        drop(file);
        let got = sha256_file(&tmp)?;
        verify_sha256(&got, &want)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存安装包失败：{e}"))?;
    // 清理目录里旧版本安装包与残留 .part（保留本次刚落盘的包）
    clean_residue(&dir, Some(&path));
    Ok(path)
}

/// 下载 → 校验 → 启动静默安装。调用方随后退出 Atoll，让安装包替换文件。
pub fn download_and_launch(manifest_url: &str) -> Result<String, String> {
    let m = fetch_manifest(manifest_url)?;
    let latest = m["version"].as_str().unwrap_or("");
    if !is_newer(latest, CURRENT) {
        return Ok(format!("已是最新版本 v{CURRENT}，无需更新"));
    }
    let path = download_verified(&m)?;
    let kind = m["kind"].as_str().unwrap_or("nsis");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        if kind == "msi" {
            std::process::Command::new("msiexec")
                .args(["/i", &path.to_string_lossy(), "/qn", "/norestart"])
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|e| format!("启动 MSI 安装失败：{e}"))?;
        } else {
            std::process::Command::new(&path)
                .args(["/S", "/NORESTART"])
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|e| format!("启动安装包失败：{e}"))?;
        }
        Ok(format!("已下载并校验 Atoll v{latest}，正在静默安装…"))
    }
    #[cfg(not(windows))]
    {
        let _ = (path, kind);
        Err("一键更新目前只支持 Windows 安装包".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(ver: &str) -> String {
        format!(
            r#"{{"version":"{ver}","url":"https://example.com/a.exe","kind":"nsis","sha256":"{}","notes":"修复"}}"#,
            "a".repeat(64)
        )
    }

    #[test]
    fn version_compare_basic() {
        assert!(is_newer("0.4.0", "0.3.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("0.3.0", "0.3.0"));
        assert!(!is_newer("0.2.9", "0.3.0"));
    }

    #[test]
    fn version_compare_prerelease_semver() {
        assert!(is_newer("0.4.0", "0.4.0-beta"));
        assert!(!is_newer("0.4.0-beta", "0.4.0"));
        assert!(is_newer("0.4.0-beta.2", "0.4.0-beta.1"));
        assert!(is_newer("0.4.0-beta.11", "0.4.0-beta.2"));
        assert!(is_newer("0.4.0-beta.beta", "0.4.0-beta.1"));
        assert!(!is_newer("0.4.0-beta.1+build2", "0.4.0-beta.1+build1"), "+build 元数据不影响优先级");
    }

    #[test]
    fn safe_file_version_blocks_traversal() {
        assert_eq!(safe_file_version("0.4.2"), "0.4.2");
        let bad = safe_file_version("../../evil\\x");
        assert!(!bad.contains('/') && !bad.contains('\\') && !bad.starts_with('.'));
        assert_eq!(safe_file_version(".."), "new");
    }

    #[test]
    fn signer_and_verifier_agree_on_unnormalized_manifest() {
        use rand_core::{OsRng, RngCore};
        let mut secret = [0u8; 32];
        OsRng.fill_bytes(&mut secret);
        let signing = ed25519_dalek::SigningKey::from_bytes(&secret);

        let cases = vec![
            // 缺 kind / notes，version 带 v 和首尾空格，sha256 大写，notes 超 600 字
            json!({
                "version": " v0.4.2 ",
                "url": "https://example.com/Atoll.exe",
                "sha256": "A".repeat(64),
            }),
            json!({
                "version": "v0.4.3",
                "url": " https://example.com/b.msi ",
                "kind": " MSI ",
                "sha256": format!("{}BF", "ab".repeat(31)),
                "notes": "长".repeat(700),
            }),
        ];
        for mut raw in cases {
            sign_manifest_with_key(&mut raw, &signing).expect("官方签名函数应成功");
            assert_eq!(raw["sha256"].as_str().unwrap().len(), 64);
            assert!(verify_manifest_with_pk(&raw, &signing.verifying_key()).is_ok());
            // 篡改任一受保护字段后必须验签失败
            let mut tampered = raw.clone();
            tampered["notes"] = Value::String("被篡改".into());
            assert!(verify_manifest_with_pk(&tampered, &signing.verifying_key()).is_err());
        }
    }

    #[test]
    fn manifest_parses_fields_and_github_assets() {
        let m = parse_manifest(&sample("0.4.1")).unwrap();
        assert_eq!(m["version"], "0.4.1");
        assert_eq!(m["kind"], "nsis");
        let gh = json!({
            "tag_name": "v0.5.0",
            "body": "更新说明",
            "assets": [
                { "name": "Atoll_0.5.0_x64-setup.exe", "browser_download_url": "https://github.com/x/y/releases/download/v0.5.0/Atoll.exe" }
            ]
        });
        let g = parse_manifest(&gh.to_string()).unwrap();
        assert_eq!(g["version"], "0.5.0");
        assert!(g["url"].as_str().unwrap().ends_with("Atoll.exe"));
        assert!(parse_manifest(r#"{"url":"x"}"#).is_err());
    }

    #[test]
    fn empty_manifest_url_is_rejected_with_guidance() {
        let e = fetch_manifest("").unwrap_err();
        assert!(e.contains("更新源"), "{e}");
    }

    #[test]
    fn signed_manifest_passes_verification() {
        use ed25519_dalek::{Signer, SigningKey};
        use rand_core::{OsRng, RngCore};
        let mut secret = [0u8; 32];
        OsRng.fill_bytes(&mut secret);
        let signing = SigningKey::from_bytes(&secret);
        let manifest = json!({
            "version": "0.4.2",
            "url": "https://example.com/Atoll.exe",
            "kind": "nsis",
            "sha256": "a".repeat(64),
            "notes": "修复",
        });
        let msg = canonical_payload(&manifest).unwrap();
        let sig = signing.sign(msg.as_bytes());
        let mut raw = manifest;
        raw["signature"] = Value::String(
            base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()),
        );
        let vk = signing.verifying_key();
        assert!(verify_manifest_with_pk(&raw, &vk).is_ok());
    }

    #[test]
    fn tampered_manifest_is_rejected() {
        use ed25519_dalek::{Signer, SigningKey};
        use rand_core::{OsRng, RngCore};
        let mut secret = [0u8; 32];
        OsRng.fill_bytes(&mut secret);
        let signing = SigningKey::from_bytes(&secret);
        let manifest = json!({
            "version": "0.4.2",
            "url": "https://example.com/Atoll.exe",
            "kind": "nsis",
            "sha256": "a".repeat(64),
            "notes": "修复",
        });
        let msg = canonical_payload(&manifest).unwrap();
        let sig = signing.sign(msg.as_bytes());
        let mut raw = manifest;
        raw["signature"] = Value::String(
            base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()),
        );
        // 篡改 url：签名必须失效
        raw["url"] = Value::String("https://evil.example.com/Atoll.exe".into());
        assert!(verify_manifest_with_pk(&raw, &signing.verifying_key()).is_err());
    }

    #[test]
    fn missing_signature_is_rejected() {
        use rand_core::{OsRng, RngCore};
        let mut secret = [0u8; 32];
        OsRng.fill_bytes(&mut secret);
        let vk = ed25519_dalek::SigningKey::from_bytes(&secret).verifying_key();
        let raw = json!({
            "version": "0.4.2",
            "url": "https://example.com/Atoll.exe",
            "kind": "nsis",
            "sha256": "a".repeat(64),
            "notes": "修复",
        });
        // 重点是缺 signature 字段必须被拒
        assert!(verify_manifest_with_pk(&raw, &vk).is_err());
    }

    #[test]
    fn unsigned_manifest_is_rejected_fail_closed() {
        // 未配置内嵌公钥时，verify_manifest 必须直接拒绝，不允许放行。
        let raw = json!({
            "version": "0.4.2",
            "url": "https://example.com/Atoll.exe",
            "kind": "nsis",
            "sha256": "a".repeat(64),
            "notes": "修复",
        });
        assert!(verify_manifest(&raw).is_err());
    }

    #[test]
    fn sha256_mismatch_is_rejected_and_match_passes() {
        let want = "A".repeat(64);
        let got = "B".repeat(64);
        assert!(verify_sha256(&got, &want).is_err());
        assert!(verify_sha256(&want, &want).is_ok());
        // 大小写不敏感
        assert!(verify_sha256(&want.to_lowercase(), &want).is_ok());
    }

    #[test]
    fn sha256_error_message_handles_multibyte_without_panic() {
        // 含中文 / 全角字符的摘要：截断必须按字符走，不能按字节切片（否则 UTF-8 截断 panic）
        let want = "这不是合法摘要，全角：ｑｗｅｒｔｙ".to_string();
        let got = "另外一段中文，aaaaaa".to_string();
        let err = verify_sha256(&got, &want).expect_err("不匹配必须报错");
        assert!(err.contains("期望"), "{err}");
        assert!(err.contains("实际"), "{err}");
        // 字符数远小于 12 也不能 panic
        let short = "短";
        let err2 = verify_sha256(short, &want).expect_err("不匹配必须报错");
        assert!(err2.contains("实际"), "{err2}");
    }

    #[test]
    fn https_only_url_validation() {
        // 正式构建：只放行 https；测试构建额外放行回环 http（本测试即跑在 cfg(test) 下）
        assert!(require_https("https://example.com/Atoll.exe").is_ok());
        assert!(require_https("https://127.0.0.1/a.exe").is_ok());
        assert!(require_https("http://example.com/Atoll.exe").is_err(), "明文 http 必须拒绝");
        assert!(require_https("ftp://example.com/a.exe").is_err(), "非 http(s) 必须拒绝");
        assert!(require_https("http://localhost:8080/a.exe").is_ok(), "回环 http 测试构建放行");
        assert!(require_https("http://127.0.0.1:8080/a.exe").is_ok());
        assert!(require_https("http://[::1]:8080/a.exe").is_ok());
        // 回环前缀不能被伪造：localhost.evil.com 不算回环
        assert!(require_https("http://localhost.evil.com/a.exe").is_err());
        assert!(require_https("http://127.0.0.1.evil.com/a.exe").is_err());
        assert!(require_https("").is_err());
    }

    #[test]
    fn random_name_is_hex_and_unique() {
        let a = random_name();
        let b = random_name();
        assert_eq!(a.len(), 24);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b, "随机名不应重复");
    }
}