// 凭据本地加密（Windows DPAPI，绑定当前用户上下文）
//
// 密文格式：`dpapi:<base64(CryptProtectData 输出 blob)>`。
//
// 兼容旧明文：`open()` 见到没有 `dpapi:` 前缀的字符串按明文原样返回；
// 下次保存时由调用方写回密文完成迁移。解密失败一律返回 `Err`，绝不 panic。
//
// 非 Windows 构建（仅理论兜底）：seal 退化为明文透传；open 遇到 `dpapi:` 前缀返回 Err
// （不能把密文当明文原样回传给调用方）。

#[cfg(windows)]
use windows::Win32::Foundation::HLOCAL;
#[cfg(windows)]
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use base64::Engine as _;

/// 密文前缀，落在配置/账号文件里时一眼可辨
pub const PREFIX: &str = "dpapi:";

fn b64_encode(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .map_err(|e| format!("base64 解码失败：{e}"))
}

/// DPAPI 返回的 blob 由 LocalAlloc 分配：用 RAII 守卫保证任何提前返回分支都会 LocalFree。
#[cfg(windows)]
struct BlobGuard(*mut core::ffi::c_void);

#[cfg(windows)]
impl BlobGuard {
    fn new(blob: &CRYPT_INTEGER_BLOB) -> Self {
        Self(blob.pbData as *mut core::ffi::c_void)
    }
}

#[cfg(windows)]
impl Drop for BlobGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Foundation::LocalFree(HLOCAL(self.0));
            }
        }
    }
}

#[cfg(windows)]
fn blob_to_vec(out_blob: &CRYPT_INTEGER_BLOB, what: &str) -> Result<Vec<u8>, String> {
    let len = out_blob.cbData as usize;
    if len == 0 {
        // 空明文往返：DPAPI 允许输出 0 字节
        return Ok(Vec::new());
    }
    if out_blob.pbData.is_null() {
        return Err(format!("{what}返回空指针"));
    }
    let mut buf = vec![0u8; len];
    unsafe {
        std::ptr::copy_nonoverlapping(out_blob.pbData, buf.as_mut_ptr(), len);
    }
    Ok(buf)
}

#[cfg(windows)]
unsafe fn dpapi_seal(plain: &[u8]) -> Result<Vec<u8>, String> {
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    // 禁止弹任何 UI（静默失败交给上层拒绝落盘）
    CryptProtectData(
        &in_blob,
        None,
        None,
        None,
        None,
        CRYPTPROTECT_UI_FORBIDDEN,
        &mut out_blob,
    )
    .map_err(|e| format!("DPAPI 加密失败：{e}"))?;
    let _guard = BlobGuard::new(&out_blob);
    let buf = blob_to_vec(&out_blob, "DPAPI 加密")?;
    if buf.is_empty() {
        return Err("DPAPI 加密返回空数据".to_string());
    }
    Ok(buf)
}

#[cfg(windows)]
unsafe fn dpapi_open(blob: &[u8]) -> Result<Vec<u8>, String> {
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    CryptUnprotectData(
        &in_blob,
        None,
        None,
        None,
        None,
        CRYPTPROTECT_UI_FORBIDDEN,
        &mut out_blob,
    )
    .map_err(|e| format!("DPAPI 解密失败（可能已换用户/换机器）：{e}"))?;
    // RAII：任何分支（包括空明文、错误返回）都会释放输出 blob
    let _guard = BlobGuard::new(&out_blob);
    blob_to_vec(&out_blob, "DPAPI 解密")
}

/// 把明文字符串封成 `dpapi:` 密文；空串也会被正常加密（支持空明文往返）。
pub fn seal(plain: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        let blob = unsafe { dpapi_seal(plain.as_bytes()) }?;
        Ok(format!("{PREFIX}{}", b64_encode(&blob)))
    }
    #[cfg(not(windows))]
    {
        let _ = plain;
        Ok(plain.to_string())
    }
}

/// 读回明文：`dpapi:` 密文走 DPAPI 解密；无前缀按旧明文兼容返回。
/// 密文存在但解密失败 → Err（调用方应丢弃该凭据，不要 panic）。
pub fn open(stored: &str) -> Result<String, String> {
    let Some(rest) = stored.strip_prefix(PREFIX) else {
        // 旧明文：原样返回
        return Ok(stored.to_string());
    };
    #[cfg(windows)]
    {
        if rest.is_empty() {
            return Ok(String::new());
        }
        let blob = b64_decode(rest)?;
        let plain = unsafe { dpapi_open(&blob) }?;
        String::from_utf8(plain).map_err(|e| format!("解密结果不是合法 UTF-8：{e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = rest;
        Err("非 Windows 平台不支持 DPAPI，无法解开 dpapi: 密文".to_string())
    }
}

/// 收紧凭据文件或目录 ACL：仅当前用户（及 Windows 上的 SYSTEM / Administrators）可读写。
/// 失败只记日志，不影响主流程（调用方仍已原子写盘）。
pub(crate) fn lock_down_path(path: &std::path::Path) {
    #[cfg(windows)]
    {
        windows_lock_down_file(path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
    }
}

/// 收紧凭据文件 ACL 的便捷别名。
pub(crate) fn lock_down_file(path: &std::path::Path) {
    lock_down_path(path);
}

#[cfg(windows)]
pub(crate) fn current_user_sid_string() -> Result<String, String> {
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
        // 使用 usize 切片保证指针自然对齐，避免从 Vec<u8> 强转 *const TOKEN_USER 的未对齐 UB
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

#[cfg(windows)]
fn windows_lock_down_file(path: &std::path::Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{BOOL, HLOCAL, LocalFree};
    use windows::Win32::Security::ACL;
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR,
    };

    let sid = match current_user_sid_string() {
        Ok(s) => s,
        Err(e) => {
            crate::log_line(&format!("[atoll] 获取当前用户 SID 失败，凭据文件 ACL 未收紧：{e}"));
            return;
        }
    };
    // D:P = 显式保护型 DACL（阻断继承）；目录必须带 OICI（对象+容器继承），否则子目录会被清空 inherited ACE 导致拒绝访问
    let flags = if path.is_dir() { "OICI" } else { "" };
    let sddl = format!("D:P(A;{flags};FA;;;{sid})(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)");
    unsafe {
        let sddl_w: Vec<u16> = sddl.encode_utf16().chain([0u16]).collect();
        let mut sd = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
        if let Err(e) = ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_w.as_ptr()),
            1,
            &mut sd,
            None,
        ) {
            crate::log_line(&format!("[atoll] 解析 SDDL 失败：{e}"));
            return;
        }
        let mut present = BOOL(0);
        let mut defaulted = BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        if let Err(e) = GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) {
            let _ = LocalFree(HLOCAL(sd.0));
            crate::log_line(&format!("[atoll] 提取 DACL 失败：{e}"));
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
                "[atoll] 凭据文件 ACL 收紧失败（Win32 错误 {}）：{}",
                r.0,
                path.display()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn dpapi_round_trip_recovers_plaintext() {
        let secret = "sk-atoll-测试-凭据-1234567890";
        let sealed = seal(secret).expect("加密应成功");
        assert!(sealed.starts_with(PREFIX));
        assert_ne!(sealed, format!("{PREFIX}{secret}"));
        let opened = open(&sealed).expect("解密应成功");
        assert_eq!(opened, secret);
    }

    #[test]
    #[cfg(windows)]
    fn dpapi_round_trip_empty_plaintext() {
        let sealed = seal("").expect("空串加密应成功");
        assert!(sealed.starts_with(PREFIX), "空串也必须带 dpapi: 前缀");
        let opened = open(&sealed).expect("空串解密应成功");
        assert_eq!(opened, "", "空明文必须能往返");
        // 前缀后为空的旧格式仍视作空串
        assert_eq!(open(PREFIX).expect("空密文兼容"), "");
    }

    #[test]
    #[cfg(windows)]
    fn legacy_plaintext_is_passed_through() {
        let plain = "sk-old-plaintext-legacy";
        assert_eq!(open(plain).expect("旧明文应兼容"), plain);
    }

    #[test]
    #[cfg(windows)]
    fn tampered_ciphertext_is_rejected() {
        let sealed = seal("会被篡改的内容").expect("加密应成功");
        // 翻转会话：改掉前缀之后的 base64 内容
        let bad = format!("{PREFIX}AAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert!(open(&bad).is_err(), "损坏密文必须拒绝");
        assert!(open(&sealed).is_ok());
    }

    #[test]
    #[cfg(windows)]
    fn lock_down_file_accepts_existing_file() {
        let p = std::env::temp_dir().join(format!("atoll-secret-acl-{}.tmp", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        lock_down_file(&p);
        assert!(p.exists());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    #[cfg(windows)]
    fn lock_down_dir_preserves_child_write_access() {
        let dir = std::env::temp_dir().join(format!("atoll-secret-dir-acl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let child = dir.join("files");
        std::fs::create_dir_all(&child).unwrap();
        lock_down_path(&dir);
        let f = child.join("probe.txt");
        std::fs::write(&f, b"ok").expect("目录加锁后子目录必须仍可写");
        assert_eq!(std::fs::read(&f).unwrap(), b"ok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(not(windows))]
    fn non_windows_falls_back_to_plaintext() {
        let s = "plain-secret";
        assert_eq!(seal(s).unwrap(), s);
        assert_eq!(open(s).unwrap(), s);
        assert!(open(&format!("{PREFIX}AAAA")).is_err(), "非 Windows 不应原样回传密文");
    }
}