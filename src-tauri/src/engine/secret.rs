// 凭据本地加密（Windows DPAPI，绑定当前用户上下文）
//
// 密文格式：`dpapi:<base64(CryptProtectData 输出 blob)>`。
//
// 兼容旧明文：`open()` 见到没有 `dpapi:` 前缀的字符串按明文原样返回；
// 下次保存时由调用方写回密文完成迁移。解密失败一律返回 `Err`，绝不 panic。
//
// 非 Windows 构建（仅理论兜底）：seal/open 退化为明文透传，不做加密。

#[cfg(windows)]
use windows::Win32::Foundation::HLOCAL;
#[cfg(windows)]
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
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

#[cfg(windows)]
unsafe fn dpapi_seal(plain: &[u8]) -> Result<Vec<u8>, String> {
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    CryptProtectData(&in_blob, None, None, None, None, 0, &mut out_blob)
        .map_err(|e| format!("DPAPI 加密失败：{e}"))?;
    let len = out_blob.cbData as usize;
    if len == 0 || out_blob.pbData.is_null() {
        return Err("DPAPI 加密返回空数据".to_string());
    }
    let mut buf = Vec::with_capacity(len);
    std::ptr::copy_nonoverlapping(out_blob.pbData, buf.as_mut_ptr(), len);
    buf.set_len(len);
    // 输出 blob 由 LocalAlloc 分配，必须 LocalFree 释放
    let _ = windows::Win32::Foundation::LocalFree(HLOCAL(
        out_blob.pbData as *mut core::ffi::c_void,
    ));
    Ok(buf)
}

#[cfg(windows)]
unsafe fn dpapi_open(blob: &[u8]) -> Result<Vec<u8>, String> {
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    CryptUnprotectData(&in_blob, None, None, None, None, 0, &mut out_blob)
        .map_err(|e| format!("DPAPI 解密失败（可能已换用户/换机器）：{e}"))?;
    let len = out_blob.cbData as usize;
    if len == 0 || out_blob.pbData.is_null() {
        return Err("DPAPI 解密返回空数据".to_string());
    }
    let mut buf = Vec::with_capacity(len);
    std::ptr::copy_nonoverlapping(out_blob.pbData, buf.as_mut_ptr(), len);
    buf.set_len(len);
    let _ = windows::Win32::Foundation::LocalFree(HLOCAL(
        out_blob.pbData as *mut core::ffi::c_void,
    ));
    Ok(buf)
}

/// 把明文字符串封成 `dpapi:` 密文；空串原样返回 `dpapi:` 前缀的空密文。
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
    if rest.is_empty() {
        return Ok(String::new());
    }
    #[cfg(windows)]
    {
        let blob = b64_decode(rest)?;
        let plain = unsafe { dpapi_open(&blob) }?;
        String::from_utf8(plain).map_err(|e| format!("解密结果不是合法 UTF-8：{e}"))
    }
    #[cfg(not(windows))]
    {
        let _ = rest;
        Ok(stored.to_string())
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
    #[cfg(not(windows))]
    fn non_windows_falls_back_to_plaintext() {
        let s = "plain-secret";
        assert_eq!(seal(s).unwrap(), s);
        assert_eq!(open(s).unwrap(), s);
    }
}
