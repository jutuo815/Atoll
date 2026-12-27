//! 全局热键注册：统一热键表六项（截图 / 搜索窗 / 中转站 / 显隐岛 / 暂停恢复 / 打开设置）+ 注册状态回显。

use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};

use tauri::{Emitter, Manager};

use crate::engine::config::Config;
use crate::host::log_line;

#[derive(Clone, Debug, Serialize)]
pub struct HotkeyState {
    /// 动作 id：clip / search / stash / toggle_island / toggle_pause / open_prefs
    pub id: String,
    /// 中文名（截图 / 搜索窗 / 剪贴板中转站 / 显示或隐藏岛 / 暂停或恢复 Island / 打开设置）
    pub label: String,
    /// 实际生效的热键（搜索窗回退后是回退键）
    pub key: String,
    /// 配置里原本写的热键
    pub configured: String,
    pub ok: bool,
    pub error: String,
    /// 非空表示因冲突临时回退到了 key，原键是这个
    pub fallback_from: String,
    /// 与 fallback_from 同值（新前端按 fallback 读取）
    pub fallback: String,
}

static STATUS: OnceLock<Mutex<Vec<HotkeyState>>> = OnceLock::new();

fn status_cell() -> &'static Mutex<Vec<HotkeyState>> {
    STATUS.get_or_init(|| Mutex::new(Vec::new()))
}

fn record(mut st: HotkeyState) {
    st.fallback = st.fallback_from.clone();
    if let Ok(mut g) = status_cell().lock() {
        g.retain(|x| x.id != st.id);
        g.push(st);
    }
}

/// 统一热键表的固定顺序（前端按 id 展示）。
const ORDER: [&str; 7] = [
    "assistant",
    "clip",
    "search",
    "stash",
    "toggle_island",
    "toggle_pause",
    "open_prefs",
];

/// 当前全部热键动作的注册状态（供引导页 / 设置页回显）。
pub fn status_list() -> Vec<HotkeyState> {
    let g = status_cell().lock().unwrap_or_else(|e| e.into_inner());
    let mut out = g.clone();
    out.sort_by_key(|x| ORDER.iter().position(|o| *o == x.id).unwrap_or(9));
    out
}

pub fn status_json() -> Value {
    json!({ "items": status_list() })
}

/// 读取全部热键当前是否注册成功（设置页 / 引导页回显用）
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

/// 注册一条热键；空串视为未绑定（不注册、记录状态）。解析失败不 panic，进 status.error。
fn register<F: Fn() + Send + 'static>(id: &str, label: &str, spec: &str, on: F) -> HotkeyState {
    let spec = spec.trim().to_string();
    if spec.is_empty() {
        return HotkeyState {
            id: id.into(),
            label: label.into(),
            key: String::new(),
            configured: String::new(),
            ok: false,
            error: "未绑定".into(),
            fallback_from: String::new(),
            fallback: String::new(),
        };
    }
    match crate::engine::hotkey::setup(&spec, on) {
        Ok(b) => {
            log_line(&format!(
                "[hotkey] 注册成功 {id}（{spec} mods={:#x} vk={:#x}）",
                b.modifiers, b.vk
            ));
            HotkeyState {
                id: id.into(),
                label: label.into(),
                key: spec.clone(),
                configured: spec,
                ok: true,
                error: String::new(),
                fallback_from: String::new(),
            fallback: String::new(),
            }
        }
        Err(e) => {
            log_line(&format!("[hotkey] 注册失败 {id}：{e}"));
            eprintln!("[atoll] 热键 {id}：{e}");
            HotkeyState {
                id: id.into(),
                label: label.into(),
                key: spec.clone(),
                configured: spec,
                ok: false,
                error: e.to_string(),
                fallback_from: String::new(),
            fallback: String::new(),
            }
        }
    }
}

pub fn setup_hotkeys(app: &tauri::AppHandle, cfg: &Config) {
    // 改键重注册前先全部注销，避免旧注册占着键位
    crate::engine::hotkey::unregister_all();
    if let Ok(mut g) = status_cell().lock() {
        g.clear();
    }

    // ── 截图 ──
    let app_clip = app.clone();
    let on_clip = move || {
        let h = app_clip.clone();
        // 热键直达模块开框选；不再向前端发 atoll://hotkey（前端无监听，属孤儿事件）
        if let Err(e) = crate::modules::clip::begin(&h) {
            log_line(&format!("[hotkey] 开框选失败 {e}"));
        }
    };
    record(register("clip", "截图", &cfg.hotkeys.clip, on_clip));

    // ── 搜索窗（Alt+Space 常被输入法 / 桌面助手占用：失败临时回退 Alt+S）──
    let app_search = app.clone();
    let on_search = move || {
        let h = app_search.clone();
        if let Err(e) = crate::modules::search::open(&h, "") {
            log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
        }
    };
    let search_spec = cfg.hotkeys.search.trim().to_string();
    let mut search_state = register("search", "搜索窗", &search_spec, on_search);
    if !search_state.ok && search_spec == "Alt+Space" {
        log_line("[hotkey] 搜索窗 Alt+Space 被别的程序占用，临时回退 Alt+S（可在设置里改）");
        let app_search2 = app.clone();
        let on_search2 = move || {
            let h = app_search2.clone();
            if let Err(e) = crate::modules::search::open(&h, "") {
                log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
            }
        };
        match crate::engine::hotkey::setup("Alt+S", on_search2) {
            Ok(b) => {
                log_line(&format!(
                    "[hotkey] 搜索窗 Alt+S（mods={:#x} vk={:#x}）",
                    b.modifiers, b.vk
                ));
                search_state.ok = true;
                search_state.error = String::new();
                search_state.fallback_from = search_state.key.clone();
                search_state.fallback = search_state.fallback_from.clone();
                search_state.key = "Alt+S".into();
            }
            Err(e) => {
                search_state.error = e.to_string();
            }
        }
    }
    record(search_state);

    // ── 剪贴板中转站浮层 ──
    let app_stash = app.clone();
    let on_stash = move || {
        let h = app_stash.clone();
        if let Err(e) = crate::modules::stash::open(&h) {
            log_line(&format!("[hotkey] 开中转站浮层失败 {e}"));
        }
    };
    record(register(
        "stash",
        "剪贴板中转站",
        &cfg.hotkeys.stash,
        on_stash,
    ));

    // ── 显示 / 隐藏岛 ──
    let app_island = app.clone();
    let on_island = move || {
        let h = app_island.clone();
        let Some(win) = h.get_webview_window("atoll") else {
            return;
        };
        match win.is_visible() {
            Ok(true) => {
                if let Err(e) = win.hide() {
                    log_line(&format!("[hotkey] 隐藏岛失败：{e}"));
                }
            }
            _ => {
                if let Err(e) = win.show() {
                    log_line(&format!("[hotkey] 显示岛失败：{e}"));
                }
                if let Err(e) = win.set_always_on_top(true) {
                    log_line(&format!("[hotkey] 置顶失败：{e}"));
                }
                if let Err(e) = crate::host::win::reposition_atoll(&h) {
                    log_line(&format!("[hotkey] 落位失败：{e}"));
                }
            }
        }
    };
    record(register(
        "toggle_island",
        "显示或隐藏岛",
        &cfg.hotkeys.toggle_island,
        on_island,
    ));

    // ── 暂停 / 恢复 Island ──
    let app_pause = app.clone();
    let on_pause = move || {
        let h = app_pause.clone();
        match crate::host::toggle_paused() {
            Ok(paused) => {
                log_line(&format!(
                    "[hotkey] 暂停状态 → {}",
                    if paused { "已暂停" } else { "已恢复" }
                ));
                crate::host::log_emit_err(
                    "toggle-pause cfg-changed",
                    h.emit("atoll://cfg-changed", ()),
                );
                crate::tray::refresh_pause_item(&h);
            }
            Err(e) => log_line(&format!("[hotkey] 翻转暂停失败：{e}")),
        }
    };
    record(register(
        "toggle_pause",
        "暂停或恢复 Island",
        &cfg.hotkeys.toggle_pause,
        on_pause,
    ));

    // ── 一键呼出环礁助手 ──
    let app_ast = app.clone();
    let on_ast = move || {
        let h = app_ast.clone();
        std::thread::spawn(move || {
            if let Err(e) = crate::modules::assistant::open(&h, "") {
                log_line(&format!("[hotkey] 打开环礁助手失败：{e}"));
            }
        });
    };
    record(register(
        "assistant",
        "打开环礁助手",
        &cfg.hotkeys.assistant,
        on_ast,
    ));

    // ── 打开设置 ──
    let app_prefs = app.clone();
    let on_prefs = move || {
        let h = app_prefs.clone();
        if let Err(e) = crate::host::prefs::open_prefs(&h) {
            log_line(&format!("[hotkey] 打开设置失败：{e}"));
        }
    };
    record(register(
        "open_prefs",
        "打开设置",
        &cfg.hotkeys.open_prefs,
        on_prefs,
    ));
}
