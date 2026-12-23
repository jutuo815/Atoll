//! 全局热键注册：截图 / 搜索窗 / 中转站浮层。

use crate::engine::config::Config;
use crate::host::log_line;

pub fn setup_hotkeys(app: &tauri::AppHandle, cfg: &Config) {
    let clip_key = cfg.clip.hotkey.clone();
    let app_clip = app.clone();
    match crate::engine::hotkey::setup(&clip_key, move || {
        let h = app_clip.clone();
        // 热键直达模块开框选；不再向前端发 atoll://hotkey（前端无监听，属孤儿事件，R3 已移除发射）
        if let Err(e) = crate::modules::clip::begin(&h) {
            log_line(&format!("[hotkey] 开框选失败 {e}"));
        }
    }) {
        Ok(b) => log_line(&format!(
            "[hotkey] 注册成功 {}（mods={:#x} vk={:#x}）",
            clip_key, b.modifiers, b.vk
        )),
        Err(e) => {
            log_line(&format!("[hotkey] 注册失败：{e}"));
            eprintln!("[atoll] 热键：{e}");
        }
    }

    let app_search = app.clone();
    let on_search = move || {
        let h = app_search.clone();
        if let Err(e) = crate::modules::search::open(&h, "") {
            log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
        }
    };
    let mut search_key = cfg.search.hotkey.clone();
    let mut search_res = crate::engine::hotkey::setup(&search_key, on_search.clone());
    // Alt+Space 常被输入法 / 桌面助手占用：注册失败时临时回退老热键 Alt+S，保证搜索窗还能叫出来
    if search_res.is_err() && search_key == "Alt+Space" {
        log_line("[hotkey] 搜索窗 Alt+Space 被别的程序占用，临时回退 Alt+S（可在设置里改）");
        search_key = "Alt+S".into();
        search_res = crate::engine::hotkey::setup(&search_key, on_search);
    }
    match search_res {
        Ok(b) => log_line(&format!(
            "[hotkey] 搜索窗 {}（mods={:#x} vk={:#x}）",
            search_key, b.modifiers, b.vk
        )),
        Err(e) => log_line(&format!("[hotkey] 搜索窗注册失败：{e}")),
    }

    // 剪贴板中转站浮层（Alt+V）：列表 + 搜索 + 数字键取前 9 条
    let stash_key = cfg.stash.hotkey.clone();
    let app_stash = app.clone();
    match crate::engine::hotkey::setup(&stash_key, move || {
        let h = app_stash.clone();
        if let Err(e) = crate::modules::stash::open(&h) {
            log_line(&format!("[hotkey] 开中转站浮层失败 {e}"));
        }
    }) {
        Ok(b) => log_line(&format!(
            "[hotkey] 中转站 {}（mods={:#x} vk={:#x}）",
            stash_key, b.modifiers, b.vk
        )),
        Err(e) => log_line(&format!("[hotkey] 中转站注册失败：{e}")),
    }
}
