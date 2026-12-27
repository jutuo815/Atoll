//! 版本检查与一键热更新命令域。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::State;

use crate::host::AtollState;

static UPDATE_CHECK_BUSY: AtomicBool = AtomicBool::new(false);
static UPDATE_APPLY_BUSY: AtomicBool = AtomicBool::new(false);

struct BusyGuard(&'static AtomicBool);

impl BusyGuard {
    fn acquire(flag: &'static AtomicBool) -> Result<Self, String> {
        if flag.swap(true, Ordering::SeqCst) {
            Err("操作正在进行中，请勿重复点击".to_string())
        } else {
            Ok(Self(flag))
        }
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// 校验前端覆盖传入的更新 URL：非测试构建严格要求 https://，拒绝 http:// 明文降级。
/// 测试构建（cfg(test)）额外放行回环 http://，便于本地单测。
fn require_https_url(url: &str) -> Result<(), String> {
    let u = url.trim();
    #[cfg(not(test))]
    {
        if u.starts_with("https://") {
            Ok(())
        } else {
            Err("更新源 URL 必须使用 https://（拒绝 http:// 明文）".into())
        }
    }
    #[cfg(test)]
    {
        if u.starts_with("https://") {
            return Ok(());
        }
        let host = u
            .strip_prefix("http://")
            .unwrap_or(u)
            .split('/')
            .next()
            .unwrap_or("");
        // bracketed IPv6：`[::1]:8080`，括号内不能再按冒号切
        let host = if let Some(rest) = host.strip_prefix('[') {
            rest.split(']').next().unwrap_or(rest)
        } else {
            host.split(':').next().unwrap_or(host)
        };
        let loopback = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1";
        if u.starts_with("http://") && loopback {
            return Ok(());
        }
        Err("更新源 URL 必须使用 https://（测试构建仅放行回环 http://）".into())
    }
}

#[tauri::command]
pub async fn update_check(
    state: State<'_, AtollState>,
    url: Option<String>,
) -> Result<serde_json::Value, String> {
    let (enabled, cfg_url) = {
        let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (cfg.updates.enabled, cfg.updates.manifest_url.clone())
    };
    if !enabled {
        return Err("应用内热更新未启用，请前往 GitHub Releases 手动下载同格式安装包覆盖安装".into());
    }
    let manifest = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => cfg_url,
    };
    require_https_url(&manifest)?;
    // 同步 ureq 请求最长可达 8s，必须离开 Tauri 主线程执行，否则卡死整个岛
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = BusyGuard::acquire(&UPDATE_CHECK_BUSY)?;
        crate::engine::update::check(&manifest)
    })
    .await
    .map_err(|e| format!("检查更新任务失败：{e}"))?
}

#[tauri::command]
pub async fn update_apply(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    url: Option<String>,
) -> Result<String, String> {
    let (enabled, cfg_url) = {
        let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (cfg.updates.enabled, cfg.updates.manifest_url.clone())
    };
    if !enabled {
        return Err("应用内热更新未启用，请前往 GitHub Releases 手动下载同格式安装包覆盖安装".into());
    }
    let manifest = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => cfg_url,
    };
    require_https_url(&manifest)?;
    let msg = tauri::async_runtime::spawn_blocking(move || {
        let guard = BusyGuard::acquire(&UPDATE_APPLY_BUSY)?;
        let r = crate::engine::update::download_and_launch(&manifest);
        if r.as_ref().map(|m| m.starts_with("已下载并校验")).unwrap_or(false) {
            // 安装包已拉起，在程序退出前保持占用，防止 900ms 内再次点出一台安装器
            std::mem::forget(guard);
        }
        r
    })
    .await
    .map_err(|e| format!("更新下载任务失败：{e}"))??;
    // 安装包已静默拉起：稍等片刻让安装进程接管，然后优雅退出自己
    if msg.starts_with("已下载并校验") {
        let app2 = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            std::thread::sleep(std::time::Duration::from_millis(900));
            super::system::shutdown(&app2);
        });
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontend_url_must_be_https() {
        assert!(require_https_url("https://example.com/manifest.json").is_ok());
        assert!(require_https_url("http://example.com/manifest.json").is_err(), "明文 http 必须拒绝");
        assert!(require_https_url("ftp://example.com/a.json").is_err());
        assert!(require_https_url("http://localhost:8080/manifest.json").is_ok(), "测试构建放行回环");
        assert!(require_https_url("http://127.0.0.1:8080/manifest.json").is_ok());
        assert!(require_https_url("http://[::1]:8080/manifest.json").is_ok());
        assert!(require_https_url("http://localhost.evil.com/a.json").is_err(), "回环域名不能被前缀伪造");
        assert!(require_https_url("   ").is_err());
    }
}
