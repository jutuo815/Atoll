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

#[tauri::command]
pub async fn update_check(
    state: State<'_, AtollState>,
    url: Option<String>,
) -> Result<serde_json::Value, String> {
    let manifest = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => {
            let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            cfg.updates.manifest_url.clone()
        }
    };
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
    let manifest = match url {
        Some(u) if !u.trim().is_empty() => u,
        _ => {
            let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            cfg.updates.manifest_url.clone()
        }
    };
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
