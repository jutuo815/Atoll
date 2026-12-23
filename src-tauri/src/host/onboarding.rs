//! 首次启动引导命令域。

use tauri::{Emitter, Manager, State};

use crate::engine::config::normalize_edge;
use crate::host::{
    config_snapshot, log_line, AtollState, MODULE_CALENDAR, MODULE_WEATHER,
};

#[tauri::command]
pub async fn onboarding_open(app: tauri::AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::onboarding::open(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn onboarding_close(app: tauri::AppHandle) {
    crate::modules::onboarding::close(&app);
}

/// 扫描本机已安装 / 正在运行的 Agent，给引导页第一步展示
#[tauri::command]
pub fn onboarding_scan() -> Vec<serde_json::Value> {
    let srcs = crate::engine::icon::known();
    let mut keys: Vec<String> = Vec::new();
    for s in &srcs {
        for k in s.process_keys() {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
    }
    let probes = crate::engine::activate::probe_apps(&keys);
    srcs.iter()
        .map(|s| {
            let probe = {
                let mut merged = crate::engine::activate::Probe::default();
                for key in s.process_keys() {
                    if let Some(p) = probes.get(&key) {
                        merged.running |= p.running;
                        if merged.window.is_none() {
                            merged.window = p.window.clone();
                        }
                    }
                }
                merged
            };
            let exe_ok = s
                .exe
                .as_ref()
                .map(|p| std::path::Path::new(p).is_file())
                .unwrap_or(false);
            let pkg_ok = s
                .package_dir
                .as_ref()
                .map(|p| std::path::Path::new(p).is_dir())
                .unwrap_or(false);
            let path = s.exe.clone().unwrap_or_default();
            serde_json::json!({
                "app": s.app,
                "letter": s.letter,
                "found": exe_ok || pkg_ok || probe.running,
                "running": probe.running,
                "path": path,
            })
        })
        .collect()
}

/// 完成引导：写城市坐标 / 停靠边 / 开机自启，标记 onboarding_done
#[tauri::command]
pub fn onboarding_finish(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    city: String,
    lat: f64,
    lon: f64,
    edge: String,
    autostart: bool,
) -> Result<(), String> {
    let edge = normalize_edge(&edge);
    if city.trim().is_empty() {
        return Err("请选择一个城市".into());
    }
    {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        let mut next = cfg.clone();
        next.window.edge = edge;
        next.window.anchor = 0.5;
        next.window.monitor = None;
        next.weather.place = city.trim().to_string();
        if lat.is_finite() && lon.is_finite() {
            next.weather.lat = lat;
            next.weather.lon = lon;
        }
        if let Err(e) = super::system::autostart_set(autostart) {
            log_line(&format!("[onboarding] 开机自启设置失败：{e}"));
        }
        next.ui.autostart = super::system::autostart_get();
        next.ui.onboarding_done = true;
        next.save()?;
        *cfg = next;
    }
    if let Some(win) = app.get_webview_window("atoll") {
        if let Err(e) = super::win::reposition_atoll_window(&win, &config_snapshot().unwrap_or_default()) {
            log_line(&format!("[onboarding] 落位失败：{e}"));
        }
    }
    state.registry.refresh(MODULE_WEATHER);
    state.registry.refresh(MODULE_CALENDAR);
    crate::host::log_emit_err("onboarding cfg-changed", app.emit("atoll://cfg-changed", ()));
    crate::modules::onboarding::close(&app);
    Ok(())
}
