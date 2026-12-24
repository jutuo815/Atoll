//! 首次启动引导命令域。

use tauri::{Emitter, Manager, State};

use crate::engine::config::normalize_edge;
use crate::host::{
    config_snapshot, log_line, AtollState, MODULE_AGENTS, MODULE_CALENDAR, MODULE_QUOTA, MODULE_WEATHER,
};

/// 引导页城市搜索：Open-Meteo 地理编码（免 key），返回 [{name, admin, country, lat, lon}]。
/// 异步并在 blocking 线程池执行，避免弱网/超时阻塞 Tauri 主线程 UI。
#[tauri::command]
pub async fn onboarding_city_search(q: String) -> Vec<serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || onboarding_city_search_blocking(&q))
        .await
        .unwrap_or_default()
}

fn onboarding_city_search_blocking(q: &str) -> Vec<serde_json::Value> {
    let q = q.trim();
    if q.is_empty() {
        return Vec::new();
    }
    let needle = q.to_ascii_lowercase();
    let mut out: Vec<serde_json::Value> = Vec::new();
    // 常见中文城市兜底（Open-Meteo 对少数小城中文检索较弱）
    const LOCAL: &[(&str, &str, f64, f64)] = &[
        ("塔城", "新疆", 46.75, 82.98),
        ("乌鲁木齐", "新疆", 43.83, 87.62),
        ("北京", "北京", 39.9042, 116.4074),
        ("上海", "上海", 31.23, 121.47),
        ("广州", "广东", 23.13, 113.26),
        ("深圳", "广东", 22.54, 114.06),
        ("杭州", "浙江", 30.27, 120.15),
        ("成都", "四川", 30.57, 104.07),
        ("重庆", "重庆", 29.56, 106.55),
        ("西安", "陕西", 34.34, 108.94),
        ("武汉", "湖北", 30.59, 114.31),
        ("南京", "江苏", 32.06, 118.8),
        ("天津", "天津", 39.08, 117.2),
        ("苏州", "江苏", 31.3, 120.58),
        ("郑州", "河南", 34.75, 113.62),
        ("长沙", "湖南", 28.23, 112.94),
        ("沈阳", "辽宁", 41.8, 123.43),
        ("哈尔滨", "黑龙江", 45.8, 126.53),
        ("青岛", "山东", 36.07, 120.38),
        ("昆明", "云南", 25.04, 102.71),
        ("厦门", "福建", 24.48, 118.09),
        ("海口", "海南", 20.04, 110.34),
    ];
    for (name, admin, lat, lon) in LOCAL {
        if name.contains(q) || name.to_ascii_lowercase().contains(&needle) {
            out.push(serde_json::json!({ "name": name, "admin": admin, "country": "中国", "lat": lat, "lon": lon }));
        }
    }
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language=zh&format=json",
        urlencode(q)
    );
    let agent = crate::modules::quota::remote::build_http_agent_for(&url);
    if let Ok(resp) = agent.get(&url).timeout(std::time::Duration::from_secs(4)).call() {
        if let Ok(text) = resp.into_string() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(list) = v.get("results").and_then(|x| x.as_array()) {
                for it in list {
                    let name = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    let lat = it.get("latitude").and_then(|x| x.as_f64());
                    let lon = it.get("longitude").and_then(|x| x.as_f64());
                    if name.is_empty() || lat.is_none() || lon.is_none() {
                        continue;
                    }
                    if out.iter().any(|x| {
                        x["name"].as_str() == Some(name)
                            && (x["lat"].as_f64().unwrap_or(0.0) - lat.unwrap()).abs() < 0.2
                    }) {
                        continue;
                    }
                    out.push(serde_json::json!({
                        "name": name,
                        "admin": it.get("admin1").and_then(|x| x.as_str()).unwrap_or(""),
                        "country": it.get("country").and_then(|x| x.as_str()).unwrap_or(""),
                        "lat": lat.unwrap(),
                        "lon": lon.unwrap(),
                    }));
                    if out.len() >= 12 {
                        break;
                    }
                }
            }
            }
        }
    }
    out
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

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
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn onboarding_finish(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    city: String,
    lat: f64,
    lon: f64,
    edge: String,
    autostart: bool,
    apps: Option<Vec<String>>,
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
        // 关键：把引导页勾选的 Agent 写回 agents.added（否则额度页 / 快捷入口仍为空）
        for a in apps.unwrap_or_default() {
            let a = a.trim();
            if !a.is_empty() && !next.agents.added.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                next.agents.added.push(a.to_string());
            }
        }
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
    state.registry.refresh(MODULE_AGENTS);
    state.registry.refresh(MODULE_QUOTA);
    crate::host::log_emit_err("onboarding cfg-changed", app.emit("atoll://cfg-changed", ()));
    crate::modules::onboarding::close(&app);
    Ok(())
}
