//! 全局系统命令域：配置读写 / 快照与目录 / 模块启停 / 退出 / 开机自启 / 调试日志。

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{Emitter, Manager, State};

use crate::engine::config::normalize_edge;
use crate::host::{log_emit_err, log_line, AtollState, MODULE_AGENTS, SnapshotBundle};

static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

/// 优雅退出（阻塞版）：停掉全部模块线程 → 注销全局热键 → 退出进程。
/// 只允许在后台线程调用；若已在退出中，第二个调用直接 exit 加快安装包接管。
pub fn shutdown(app: &tauri::AppHandle) {
    if SHUTTING_DOWN.swap(true, Ordering::SeqCst) {
        app.exit(0);
        return;
    }
    if let Some(st) = app.try_state::<AtollState>() {
        st.registry.stop_all();
    }
    // Agent 状态机是 2 秒节流落盘的：退出前必须强制刷一次，否则最后 2 秒的会话与历史会丢
    crate::modules::agent_store::flush_now();
    crate::engine::hotkey::unregister_all();
    app.exit(0);
}

/// 请求异步退出：把可能较慢的模块线程 join 放到独立后台线程，绝不冻结主线程 UI。
pub fn request_shutdown(app: &tauri::AppHandle) {
    if SHUTTING_DOWN.load(Ordering::SeqCst) {
        return;
    }
    let app2 = app.clone();
    let _ = std::thread::Builder::new()
        .name("atoll-shutdown".into())
        .spawn(move || shutdown(&app2));
}

#[tauri::command]
pub fn quit_atoll(app: tauri::AppHandle) {
    request_shutdown(&app);
}

#[tauri::command]
pub fn get_config(state: State<'_, AtollState>) -> Result<crate::engine::config::Config, String> {
    let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
    Ok(cfg.masked_for_ui())
}

/// 前端改完整体回传，这里合并落盘，并立即应用模块开关 / 热键 / 开机自启 / 停靠位置。
/// 异步执行：模块停用要 join 取数线程，绝不能卡在 Tauri 主线程上。
#[tauri::command]
pub async fn save_config(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    mut next: crate::engine::config::Config,
) -> Result<(), String> {
    // 配置值边界兜底（前端坏了也不会写出离谱的配置）
    next.window.edge = normalize_edge(&next.window.edge);
    next.window.anchor = if next.window.anchor.is_finite() {
        next.window.anchor.clamp(0.0, 1.0)
    } else {
        0.5
    };
    next.appearance.font_size = next.appearance.font_size.clamp(11.0, 18.0);
    next.appearance.scale = next.appearance.scale.clamp(0.8, 1.3);
    next.appearance.radius = match next.appearance.radius.as_str() {
        "square" => "square".into(),
        _ => "round".into(),
    };
    next.ui.hover_close_ms = next.ui.hover_close_ms.clamp(200, 10_000);
    next.ui.hover_expand_ms = next.ui.hover_expand_ms.clamp(0, 1000);
    next.ui.hover_switch_ms = next.ui.hover_switch_ms.clamp(0, 600);
    next.ui.lang = match next.ui.lang.as_str() {
        "en" | "system" => next.ui.lang.clone(),
        _ => "zh".into(),
    };

    let cfg_handle = state.cfg.clone();
    let registry = state.registry.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let (hotkeys_changed, layout_changed) = {
            let mut cfg = cfg_handle.lock().map_err(|_| "配置锁坏了".to_string())?;
            let hk = cfg.clip.hotkey != next.clip.hotkey
                || cfg.search.hotkey != next.search.hotkey
                || cfg.stash.hotkey != next.stash.hotkey;
            let auto = cfg.ui.autostart != next.ui.autostart;
            let layout = cfg.window.edge != next.window.edge
                || (cfg.window.anchor - next.window.anchor).abs() > 1e-6
                || cfg.window.monitor != next.window.monitor;

            if auto {
                if let Err(e) = autostart_set(next.ui.autostart) {
                    log_line(&format!("[autostart] 写入注册表失败：{e}"));
                } else {
                    log_line(&format!(
                        "[autostart] 开机自启已{}",
                        if next.ui.autostart { "开启" } else { "关闭" }
                    ));
                }
                // 以注册表真实状态为准，失败时不把假值写进内存和磁盘
                next.ui.autostart = autostart_get();
            }

            // 还原前端脱敏占位符，防止保存其他字段时把内存里的真实密钥覆盖掉
            next.restore_masked_secrets(&cfg);

            // 先落盘成功再改内存：落盘失败时内存配置与磁盘保持一致
            next.save()?;
            crate::modules::quota::remote::set_custom_proxy(&next.proxy_url);
            *cfg = next.clone();
            (hk, layout)
        };

        // 配置里的模块开关立刻生效（阻塞 join 在 blocking 线程池执行）
        for (id, on) in next.modules.iter() {
            if registry.module(id).is_some() {
                registry.set_enabled(id, *on);
                if id == MODULE_AGENTS && !*on {
                    crate::modules::agents::clear_active_agents();
                }
            }
        }

        if hotkeys_changed {
            crate::engine::hotkey::unregister_all();
            super::hotkeys::setup_hotkeys(&app, &next);
        }

        if layout_changed {
            if let Err(e) = super::win::reposition_atoll(&app) {
                log_line(&format!("[window] 布局变化后落位失败：{e}"));
            }
        }

        log_emit_err("save cfg-changed", app.emit("atoll://cfg-changed", ()));
        Ok(())
    })
    .await
    .map_err(|e| format!("保存配置任务失败：{e}"))?
}

#[tauri::command]
pub fn config_path() -> String {
    crate::engine::config::path().display().to_string()
}

/// 前端启动时拉一次全量：所有模块的最新快照 + 模块目录（含启用状态与实时线程数）。
#[tauri::command]
pub fn snapshot_all(state: State<'_, AtollState>) -> SnapshotBundle {
    SnapshotBundle {
        modules: state.store.all(),
        catalog: state.registry.catalog(),
    }
}

#[tauri::command]
pub fn module_catalog(state: State<'_, AtollState>) -> Vec<crate::engine::module::CatalogItem> {
    state.registry.catalog()
}

#[tauri::command]
pub async fn set_module_enabled(
    state: State<'_, AtollState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    if state.registry.module(&id).is_none() {
        return Err(format!("没有这个模块：{id}"));
    }
    let registry = state.registry.clone();
    tauri::async_runtime::spawn_blocking(move || {
        registry.set_enabled(&id, enabled);
        if id == MODULE_AGENTS && !enabled {
            crate::modules::agents::clear_active_agents();
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("切换模块状态任务失败：{e}"))?
}

#[tauri::command]
pub fn refresh_module(state: State<'_, AtollState>, id: String) -> Result<(), String> {
    if state.registry.module(&id).is_none() {
        return Err(format!("没有这个模块：{id}"));
    }
    state.registry.refresh(&id);
    Ok(())
}

#[tauri::command]
pub fn dbg_log(msg: String) {
    if crate::host::debug_enabled() {
        log_line(&format!("[ui] {msg}"));
    }
}

// ───────────────────────────── 开机自启（HKCU Run）─────────────────────────────

#[cfg(windows)]
pub(crate) fn autostart_get() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};

    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val: Vec<u16> = "Atoll\0".encode_utf16().collect();
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    rc == ERROR_SUCCESS
}

/// 注册表键 RAII 守卫：离开作用域（含 early return）自动 RegCloseKey。
#[cfg(windows)]
struct RegKeyGuard(windows::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        use windows::Win32::System::Registry::RegCloseKey;
        if !self.0.is_invalid() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

#[cfg(windows)]
pub(crate) fn autostart_set(on: bool) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_SZ,
    };

    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let val: Vec<u16> = "Atoll\0".encode_utf16().collect();
    unsafe {
        let mut hkey = HKEY::default();
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("打开 Run 注册表项失败：{}", rc.0));
        }
        // 句柄交给 RAII 守卫：后续写值 / 删值任一分支返回都会自动关闭
        let _guard = RegKeyGuard(hkey);
        if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * 2;
            let rc = RegSetValueExW(
                hkey,
                PCWSTR(val.as_ptr()),
                0,
                REG_SZ,
                Some(std::slice::from_raw_parts(wide.as_ptr() as *const u8, bytes)),
            );
            if rc == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("写 Run 注册表失败：{}", rc.0))
            }
        } else {
            let rc = RegDeleteValueW(hkey, PCWSTR(val.as_ptr()));
            if rc == ERROR_SUCCESS || rc.0 == 2 {
                Ok(())
            } else {
                Err(format!("删 Run 注册表失败：{}", rc.0))
            }
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn autostart_get() -> bool {
    false
}

#[cfg(not(windows))]
pub(crate) fn autostart_set(_on: bool) -> Result<(), String> {
    Ok(())
}

/// 前端「关于」页读取真实版本号（构建时由 Cargo.toml 注入）
#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
