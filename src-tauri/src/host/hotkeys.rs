//! 全局热键注册：截图 / 搜索窗 / 中转站浮层 + 注册状态回显。

use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

use crate::engine::config::Config;
use crate::host::log_line;

#[derive(Clone, Debug, Serialize)]
pub struct HotkeyState {
    /// "clip" | "search" | "stash"
    pub id: String,
    /// 中文名（截图 / 搜索窗 / 剪贴板中转站）
    pub label: String,
    /// 实际生效的热键（搜索窗回退后是回退键）
    pub key: String,
    /// 配置里原本写的热键
    pub configured: String,
    pub ok: bool,
    pub error: String,
    /// 非空表示因冲突临时回退到了 key，原键是这个
    pub fallback_from: String,
}

static STATUS: OnceLock<Mutex<Vec<HotkeyState>>> = OnceLock::new();

fn status_cell() -> &'static Mutex<Vec<HotkeyState>> {
    STATUS.get_or_init(|| Mutex::new(Vec::new()))
}

fn record(st: HotkeyState) {
    if let Ok(mut g) = status_cell().lock() {
        g.retain(|x| x.id != st.id);
        g.push(st);
    }
}

/// 当前三个全局热键的注册状态（供引导页 / 设置页回显）。
pub fn status_list() -> Vec<HotkeyState> {
    let g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    let order = ["clip", "search", "stash"];
    let mut out = g.clone();
    out.sort_by_key(|x| order.iter().position(|o| *o == x.id).unwrap_or(9));
    out
}

pub fn status_json() -> Value {
    json!({ "items": status_list() })
}

/// 读取三个全局热键当前是否注册成功（设置页 / 引导页回显用）
#[tauri::command]
pub fn hotkeys_status() -> Value {
    status_json()
}

/// 改键后立即注销旧热键并按最新配置重新注册，返回新的注册状态
#[tauri::command]
pub fn hotkeys_reapply(app: tauri::AppHandle) -> Value {
    let cfg = crate::host::config_snapshot().unwrap_or_default();
    setup_hotkeys(&app, &cfg);
    status_json()
}

pub fn setup_hotkeys(app: &tauri::AppHandle, cfg: &Config) {
    // 改键重注册前先全部注销，避免旧注册占着键位
    crate::engine::hotkey::unregister_all();
    if let Ok(mut g) = status_cell().lock() {
        g.clear();
    }

    // ── 截图 ──
    let clip_key = cfg.clip.hotkey.clone();
    let app_clip = app.clone();
    let clip_res = crate::engine::hotkey::setup(&clip_key, move || {
        let h = app_clip.clone();
        // 热键直达模块开框选；不再向前端发 atoll://hotkey（前端无监听，属孤儿事件，R3 已移除发射）
        if let Err(e) = crate::modules::clip::begin(&h) {
            log_line(&format!("[hotkey] 开框选失败 {e}"));
        }
    });
    match clip_res {
        Ok(b) => {
            log_line(&format!(
                "[hotkey] 注册成功 {}（mods={:#x} vk={:#x}）",
                clip_key, b.modifiers, b.vk
            ));
            record(HotkeyState {
                id: "clip".into(),
                label: "截图".into(),
                key: clip_key.clone(),
                configured: clip_key.clone(),
                ok: true,
                error: String::new(),
                fallback_from: String::new(),
            });
        }
        Err(e) => {
            log_line(&format!("[hotkey] 注册失败：{e}"));
            eprintln!("[atoll] 热键：{e}");
            record(HotkeyState {
                id: "clip".into(),
                label: "截图".into(),
                key: clip_key.clone(),
                configured: clip_key.clone(),
                ok: false,
                error: e.to_string(),
                fallback_from: String::new(),
            });
        }
    }

    // ── 搜索窗 ──
    let app_search = app.clone();
    let on_search = move || {
        let h = app_search.clone();
        if let Err(e) = crate::modules::search::open(&h, "") {
            log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
        }
    };
    let configured_search = cfg.search.hotkey.clone();
    let mut search_key = configured_search.clone();
    let mut search_res = crate::engine::hotkey::setup(&search_key, on_search.clone());
    let mut fallback_from = String::new();
    // Alt+Space 常被输入法 / 桌面助手占用：注册失败时临时回退老热键 Alt+S，保证搜索窗还能叫出来
    if search_res.is_err() && search_key == "Alt+Space" {
        log_line("[hotkey] 搜索窗 Alt+Space 被别的程序占用，临时回退 Alt+S（可在设置里改）");
        fallback_from = search_key.clone();
        search_key = "Alt+S".into();
        search_res = crate::engine::hotkey::setup(&search_key, on_search);
    }
    match search_res {
        Ok(b) => {
            log_line(&format!(
                "[hotkey] 搜索窗 {}（mods={:#x} vk={:#x}）",
                search_key, b.modifiers, b.vk
            ));
            record(HotkeyState {
                id: "search".into(),
                label: "搜索窗".into(),
                key: search_key.clone(),
                configured: configured_search.clone(),
                ok: true,
                error: String::new(),
                fallback_from,
            });
        }
        Err(e) => {
            log_line(&format!("[hotkey] 搜索窗注册失败：{e}"));
            record(HotkeyState {
                id: "search".into(),
                label: "搜索窗".into(),
                key: search_key.clone(),
                configured: configured_search.clone(),
                ok: false,
                error: e.to_string(),
                fallback_from: String::new(),
            });
        }
    }

    // ── 剪贴板中转站浮层（Alt+V）──
    let stash_key = cfg.stash.hotkey.clone();
    let app_stash = app.clone();
    let stash_res = crate::engine::hotkey::setup(&stash_key, move || {
        let h = app_stash.clone();
        if let Err(e) = crate::modules::stash::open(&h) {
            log_line(&format!("[hotkey] 开中转站浮层失败 {e}"));
        }
    });
    match stash_res {
        Ok(b) => {
            log_line(&format!(
                "[hotkey] 中转站 {}（mods={:#x} vk={:#x}）",
                stash_key, b.modifiers, b.vk
            ));
            record(HotkeyState {
                id: "stash".into(),
                label: "剪贴板中转站".into(),
                key: stash_key.clone(),
                configured: stash_key.clone(),
                ok: true,
                error: String::new(),
                fallback_from: String::new(),
            });
        }
        Err(e) => {
            log_line(&format!("[hotkey] 中转站注册失败：{e}"));
            record(HotkeyState {
                id: "stash".into(),
                label: "剪贴板中转站".into(),
                key: stash_key.clone(),
                configured: stash_key.clone(),
                ok: false,
                error: e.to_string(),
                fallback_from: String::new(),
            });
        }
    }
}