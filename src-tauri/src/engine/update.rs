// 轻量版本检查 + 一键热更新（零额外 Tauri 插件）
//
// manifest 是任意静态 HTTP(S) JSON：
//   { "version":"0.4.0",
//     "url":"https://example.com/Atoll_0.4.0_x64-setup.exe",
//     "kind":"nsis" | "msi" | "exe",
//     "sha256":"下载文件的 SHA-256（十六进制）",
//     "notes":"本次更新说明" }
//
// 一键更新：下载到 %TEMP%\Atoll-update\，校验 sha256，静默启动安装包后退出自己。
// 没有配置 manifest / 当前已是最新 / 校验失败时都直说，不假装更新成功。

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::time::Duration;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn ver_parts(s: &str) -> Vec<u64> {
    s.trim()
        .trim_start_matches('v')
        .split(['.', '-', '+'])
        .take(3)
        .map(|x| x.parse::<u64>().unwrap_or(0))
        .collect()
}

/// 语义化版本比较：latest > current
pub fn is_newer(latest: &str, current: &str) -> bool {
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

fn parse_manifest(text: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("更新清单不是 JSON：{e}"))?;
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

fn fetch_manifest(url: &str) -> Result<Value, String> {
    let u = url.trim();
    if u.is_empty() {
        return Err("还没配置更新源：在 设置 → 更新 里填更新清单 URL（一个静态 JSON 地址）".into());
    }
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err("更新清单 URL 必须以 http:// 或 https:// 开头".into());
    }
    let body = ureq::get(u)
        .timeout(Duration::from_secs(8))
        .call()
        .map_err(|e| format!("连不上更新源：{e}"))?
        .into_string()
        .map_err(|e| format!("读取更新清单失败：{e}"))?;
    parse_manifest(&body)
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

/// 下载并校验安装包，返回本地文件路径
fn download_verified(m: &Value) -> Result<std::path::PathBuf, String> {
    let url = m["url"].as_str().unwrap_or("");
    if url.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("更新清单里没有可下载的安装包 url".into());
    }
    let want = m["sha256"].as_str().unwrap_or("").to_lowercase();
    if want.len() != 64 {
        return Err("更新清单缺少合法的 sha256 校验值：拒绝执行未校验的安装包".into());
    }
    let kind = m["kind"].as_str().unwrap_or("nsis");
    let ext = if kind == "msi" { "msi" } else { "exe" };
    let dir = std::env::temp_dir().join("Atoll-update");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建临时目录失败：{e}"))?;
    let path = dir.join(format!("Atoll-{}.{ext}", m["version"].as_str().unwrap_or("new")));
    let resp = ureq::get(url)
        .timeout(Duration::from_secs(120))
        .call()
        .map_err(|e| format!("下载更新包失败：{e}"))?;
    let tmp = path.with_extension(format!("{ext}.part"));
    {
        let mut file = std::fs::File::create(&tmp).map_err(|e| format!("建下载文件失败：{e}"))?;
        let mut reader = resp.into_reader();
        let mut buf = [0u8; 65536];
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("下载中断：{e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| format!("写下载文件失败：{e}"))?;
        }
        file.flush().ok();
    }
    let got = sha256_file(&tmp)?;
    if got != want {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("安装包校验失败（sha256 不匹配）：期望 {}…，实际 {}…", &want[..12], &got[..12]));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存安装包失败：{e}"))?;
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
    }
    #[cfg(not(windows))]
    {
        let _ = kind;
        return Err("一键更新目前只支持 Windows 安装包".into());
    }
    Ok(format!("已下载并校验 Atoll v{latest}，正在静默安装…"))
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
}