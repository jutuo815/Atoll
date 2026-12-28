#![cfg_attr(
    all(not(debug_assertions), not(feature = "console"), target_os = "windows"),
    windows_subsystem = "windows"
)]

//! Atoll 宿主入口：只保留启动装配（CLI 短路、单实例、状态注册、模块线程拉起、
//! 托盘 / 热键 / 后台监听线程）与命令注册表；命令按业务域拆分到 `host/` 下各模块。

mod engine;
mod modules;
mod tray;
mod host;

// 兼容旧有 crate-root 引用（托盘、引擎桥接、模块内部日志/避让读取）
pub use crate::host::config_snapshot;
pub use crate::host::debug_enabled;
pub use crate::host::is_fullscreen_now;
pub use crate::host::log_line;
pub use crate::host::prefs::open_prefs;
pub use crate::host::system::request_shutdown;
pub(crate) use crate::host::win::{apply_no_activate, reposition_atoll};

use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager};

use crate::engine::config::Config;
use crate::engine::module::Registry;
use crate::engine::snapshot::{Snapshot, Store};
use crate::host::AtollState;

fn main() {
    // CLI 自检 / 转发短路：atoll.exe --signal/--doctor/--inspect/--test-agent/--hook …
    // 必须在单实例互斥锁之前短路——不启 GUI、不抢锁；内部继续复用 bridge 的 stdin 转发能力。
    if let Some(code) = modules::agent_cli::maybe_run_cli() {
        std::process::exit(code);
    }
    // Web Bridge 宿主：浏览器拉起的是独立进程，必须在单实例检查之前短路，
    // 否则「已有实例在运行」会把 Native Messaging 通道直接挡掉。
    if let Some(code) = modules::agent_webbridge::maybe_run_host_cli() {
        std::process::exit(code);
    }

    // 单实例：第二次双击 exe / 开机自启与手动启动撞车 → 后来的实例记日志并尽力唤起已有实例
    if !host::acquire_single_instance() {
        host::log_line("[single-instance] 已有实例在运行，发送唤醒信号");
        #[cfg(windows)]
        {
            if host::signal_existing_instance() {
                host::log_line("[single-instance] 已通知已有实例显示窗口");
            } else {
                host::log_line("[single-instance] 唤醒信号发送失败");
            }
        }
        #[cfg(not(windows))]
        {
            // 有意忽略：非 Windows 无 Win32 唤醒能力，仅靠日志记录。
            let _ = ();
        }
        return;
    }

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            host::win::set_atoll_size,
            host::win::drag_atoll,
            host::win::snap_atoll,
            host::win::set_dock,
            host::win::recenter_atoll,
            host::win::atoll_rect,
            host::win::show_atoll,
            host::win::set_window_zoom,
            host::win::cursor_inside,
            host::system::quit_atoll,
            host::system::get_config,
            host::system::save_config,
            host::system::config_path,
            host::system::snapshot_all,
            host::system::module_catalog,
            host::system::set_module_enabled,
            host::system::refresh_module,
            host::system::dbg_log,
            host::agents::focus_app,
            host::agents::focus_agent_session,
            host::agents::resolve_agent_approval,
            host::agents::agent_hooks_status,
            host::agents::agent_hook_install,
            host::agents::agent_hook_uninstall,
            host::agents::agent_hook_test,
            host::agents::agent_adapters_list,
            host::agents::agent_adapter_save,
            host::agents::agent_adapter_delete,
            host::agents::agent_adapter_test,
            host::agents::agent_running_apps,
            host::agents::agent_integration_prompt,
            host::agents::agent_manage_state,
            host::agents::agent_add_discovered,
            host::agents::agent_remove,
            host::agents::agent_registry_list,
            host::agents::agent_diagnostics,
            host::agents::agent_icon_refresh,
            host::agents::agent_icon_set,
            host::agents::agent_inspect,
            host::agents::agent_doctor,
            host::agents::agent_uia_sample,
            host::agents::agent_uia_diff,
            host::agents::agent_webbridge_register,
            host::agents::agent_webbridge_unregister,
            host::agents::tts_speak,
            host::assistant::assistant_open,
            host::assistant::assistant_close,
            host::assistant::assistant_seed,
            host::assistant::assistant_state,
            host::assistant::assistant_add_todo,
            host::assistant::assistant_toggle_todo,
            host::assistant::assistant_delete_todo,
            host::assistant::assistant_add_memory,
            host::assistant::assistant_delete_memory,
            host::assistant::assistant_clear_messages,
            host::assistant::assistant_ack_reminder,
            host::assistant::assistant_chat,
            host::agents::peek_app,
            host::agents::ack_agent,
            host::stash::stash_copy,
            host::stash::stash_copy_plain,
            host::stash::stash_stored_files,
            host::stash::stash_pin,
            host::stash::stash_delete,
            host::stash::stash_clear,
            host::stash::stash_add_files,
            host::stash::stash_ocr,
            host::stash::stash_thumb,
            host::stash::stash_open_image,
            host::stash::stash_query,
            host::stash::stash_open,
            host::stash::stash_close,
            host::clip::clip_ocr,
            host::clip::clip_to_stash,
            host::clip::clip_begin,
            host::clip::clip_grab,
            host::clip::clip_cancel,
            host::clip::clipbar_close,
            host::clip::clip_save_shot,
            host::clip::clip_shot_path,
            host::clip::clip_pin,
            host::clip::clip_pin_close,
            host::clip::clip_thumb,
            host::clip::clip_copy_shot,
            host::clip::clip_translate,
            host::clip::clip_set_text,
            host::clip::clip_open_shot,
            host::clip::clip_open_dir,
            host::clip::clip_delete_shot,
            host::clip::clip_text,
            host::clip::tr_routes,
            host::weather::calendar_shift,
            host::weather::calendar_reset,
            host::weather::qweather_test,
            host::weather::weather_quota,
            host::weather::weather_refresh,
            host::weather::qweather_search,
            host::weather::qweather_key_status,
            host::search::search_open,
            host::search::search_close,
            host::search::search_seed,
            host::search::search_query,
            host::search::search_hit,
            host::search::search_copy_path,
            host::search::search_index_status,
            host::search::search_rebuild,
            host::prefs::prefs_open,
            host::prefs::prefs_close,
            host::quota::quota_providers,
            host::quota::quota_set_key,
            host::quota::quota_connect,
            host::quota::quota_finish_connect,
            host::quota::quota_disconnect,
            host::quota::quota_refresh,
        host::quota::quota_set_relay_base,
        host::quota::quota_test_key,
        host::quota::quota_network_probe,
        host::quota::quota_export_diagnostics,
        host::quota::quota_mark_false_positive,
        host::system::app_version,
        host::onboarding::onboarding_city_search,
        host::hotkeys::hotkeys_status,
        host::hotkeys::hotkeys_reapply,
        host::data::data_paths,
        host::data::open_data_dir,
        host::data::open_url,
        host::data::config_export,
        host::data::config_import,
        host::data::config_backup,
        host::data::config_restore,
        host::data::config_reset_all,
        host::data::config_page_defaults,
        host::data::logs_tail,
        host::data::log_open,
        host::data::diagnostics_export,
        host::data::shots_clear,
        host::data::monitors_list,
            host::onboarding::onboarding_open,
            host::onboarding::onboarding_close,
            host::onboarding::onboarding_scan,
            host::onboarding::onboarding_finish,
            host::update::update_check,
            host::update::update_apply
        ])
        .setup(|app| {
            let window = app
                .get_webview_window("atoll")
                .expect("window `atoll` 必须在 tauri.conf.json 里声明");

            #[cfg(windows)]
            if let Err(err) = host::win::apply_no_activate(&window) {
                eprintln!("[atoll] 设置 WS_EX_NOACTIVATE 失败：{err}");
            }

            let mut cfg_val = Config::load();
            // 注册表是开机自启的唯一事实来源：以系统里的实际值为准
            cfg_val.ui.autostart = host::system::autostart_get();
            let cfg = Arc::new(Mutex::new(cfg_val));
            host::register_global_cfg(cfg.clone());

            let store = Arc::new(Store::new());
            let handle = app.handle().clone();
            let notify: crate::engine::module::Notify = Arc::new(move |snap: Snapshot| {
                if snap.status != crate::engine::snapshot::Status::Ok {
                    host::log_line(&format!(
                        "[module] {} → {:?} {}",
                        snap.id,
                        snap.status,
                        snap.error.clone().unwrap_or_default()
                    ));
                }
                if let Err(err) = handle.emit_to(
                    tauri::EventTarget::webview_window("atoll"),
                    "atoll://snapshot",
                    &snap,
                ) {
                    eprintln!("[atoll] 推送快照失败 {}：{err}", snap.id);
                }
            });

            let registry = Arc::new(Registry::new(modules::build(cfg.clone()), store.clone(), notify));
            let cfg_snapshot = {
                let c = cfg.lock().unwrap_or_else(|e| e.into_inner());
                c.clone()
            };
            // 启动阶段即同步自定义代理，避免翻译/天气/更新在 quota 首次拉取前绕过代理
            modules::quota::remote::set_custom_proxy(&cfg_snapshot.proxy_url);
            let reg_for_quota = registry.clone();
            modules::agents::set_on_active_change(Arc::new(move || {
                reg_for_quota.refresh(host::MODULE_QUOTA);
            }));
            let app_for_notify = app.handle().clone();
            modules::agent_store::set_on_notify(Arc::new(move |ev| {
                let _ = app_for_notify.emit("atoll://agent-notify", ev);
            }));
            registry.start_configured(&cfg_snapshot.modules);

            app.manage(AtollState { registry, store, cfg: cfg.clone() });

            // 按配置的停靠边/锚点精确落位（隐藏状态下先摆好，前端量完尺寸再细调）
            if let Err(e) = host::win::reposition_atoll_window(&window, &cfg_snapshot) {
                host::log_line(&format!("[window] 启动落位失败：{e}"));
            }

            if let Err(err) = tray::setup(app.handle()) {
                eprintln!("[atoll] 托盘创建失败：{err}");
                host::log_line(&format!("[tray] 创建失败 {err}"));
            }

            host::hotkeys::setup_hotkeys(app.handle(), &cfg_snapshot);
            #[cfg(windows)]
            host::spawn_wake_listener(app.handle().clone());

            // 后台加固线程
            tray::spawn_theme_watcher(app.handle().clone());
            // Agent 状态桥接本地端口（127.0.0.1:17850）
            modules::agentbridge::spawn(app.handle().clone());
            // Web Bridge 在 v0.1.x 首发默认关闭：不再自动拉起驻留子进程或覆写浏览器 NativeMessagingHosts 注册表
            host::win::spawn_fullscreen_watcher(app.handle().clone(), cfg.clone());

            // 新机器首次启动自动弹出引导（完成过就不再弹）
            if !cfg_snapshot.ui.onboarding_done {
                if let Err(e) = modules::onboarding::open(app.handle()) {
                    host::log_line(&format!("[onboarding] 打开失败：{e}"));
                }
            }

            host::log_line(&format!(
                "[boot] Atoll v{} 启动 edge={} anchor={:.3}",
                env!("CARGO_PKG_VERSION"),
                cfg_snapshot.window.edge,
                cfg_snapshot.window.anchor
            ));

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Atoll 失败");
}
