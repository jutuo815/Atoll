//! 命令宿主层（R3 拆分）：`main.rs` 只保留启动装配，命令按业务域落到 `host/` 下各模块。
//!
//! 本文件放跨域共享的状态类型、日志、模块 id 常量、单实例互斥与配置快照；
//! 各命令域模块只认这里暴露的公共类型与帮助函数，不再互相直调内部实现。

pub mod agents;
pub mod assistant;
pub mod clip;
pub mod data;
pub mod hotkeys;
pub mod onboarding;
pub mod prefs;
pub mod quota;
pub mod search;
pub mod stash;
pub mod system;
pub mod update;
pub mod weather;
pub mod win;

use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::engine::config::Config;
use crate::engine::module::{CatalogItem, Registry};
use crate::engine::snapshot::{Snapshot, Store};

// ── 模块 id 常量（命令层 / 配置对齐用，避免裸字面量散落各处）──────────────────
pub const MODULE_CALENDAR: &str = "calendar";
pub const MODULE_ASSISTANT: &str = "assistant";
pub const MODULE_AGENTS: &str = "agents";
pub const MODULE_QUOTA: &str = "quota";
pub const MODULE_WEATHER: &str = "weather";
pub const MODULE_CLIPBOARD: &str = "clipboard";
pub const MODULE_CLIP: &str = "clip";

/// 岛后台模块注册表 + 会话快照存储 + 配置句柄，命令经 Tauri `State` 注入。
pub struct AtollState {
    pub(crate) registry: Arc<Registry>,
    pub(crate) store: Arc<Store>,
    pub(crate) cfg: crate::modules::CfgHandle,
}

#[derive(serde::Serialize)]
pub struct SnapshotBundle {
    pub(crate) modules: Vec<Snapshot>,
    pub(crate) catalog: Vec<CatalogItem>,
}

/// 当前是否处于全屏应用 / 游戏前台（全屏避让线程维护）
static FULLSCREEN: AtomicBool = AtomicBool::new(false);
/// 进程内唯一一份配置句柄（托盘等没有 State 的地方用）
static CFG_GLOBAL: OnceLock<crate::modules::CfgHandle> = OnceLock::new();

pub fn config_snapshot() -> Option<Config> {
    CFG_GLOBAL
        .get()
        .and_then(|h| h.lock().ok().map(|c| c.clone()))
}

pub fn is_fullscreen_now() -> bool {
    FULLSCREEN.load(Ordering::Relaxed)
}

pub fn set_fullscreen(v: bool) {
    FULLSCREEN.store(v, Ordering::Relaxed)
}

/// 把配置句柄登记到进程内全局（setup 时一次）。
pub fn register_global_cfg(cfg: crate::modules::CfgHandle) {
    // 有意忽略：OnceLock 只在 setup 里 set 一次，重复 set 在当前装配下不可能发生。
    let _ = CFG_GLOBAL.set(cfg);
}

/// 读取当前暂停 / 勿扰状态（托盘菜单文案、热键翻转用）。
pub fn paused_now() -> bool {
    CFG_GLOBAL
        .get()
        .and_then(|h| h.lock().ok().map(|c| c.ui.paused))
        .unwrap_or(false)
}

/// 直接设定暂停状态并落盘，返回当前值。供热键 / 托盘 / 数据命令复用。
pub fn set_paused(v: bool) -> Result<bool, String> {
    let h = CFG_GLOBAL.get().ok_or("配置句柄尚未初始化")?;
    let mut cfg = h.lock().map_err(|_| "配置锁坏了")?;
    cfg.ui.paused = v;
    cfg.save()?;
    Ok(cfg.ui.paused)
}

/// 翻转暂停 / 勿扰状态并落盘，返回翻转后的当前值。
pub fn toggle_paused() -> Result<bool, String> {
    let h = CFG_GLOBAL.get().ok_or("配置句柄尚未初始化")?;
    let mut cfg = h.lock().map_err(|_| "配置锁坏了")?;
    cfg.ui.paused = !cfg.ui.paused;
    cfg.save()?;
    Ok(cfg.ui.paused)
}

// ── 日志 ──────────────────────────────────────────────────────────────────

static LOG_LOCK: Mutex<()> = Mutex::new(());
const LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LogLevel {
    Error = 0,
    Info = 1,
    Debug = 2,
}

fn cfg_log_level() -> String {
    CFG_GLOBAL
        .get()
        .and_then(|h| h.lock().ok().map(|c| c.log_level.clone()))
        .unwrap_or_else(|| "info".into())
}

fn level_filter(level: LogLevel) -> bool {
    let rank = match cfg_log_level().as_str() {
        "error" => LogLevel::Error,
        "debug" => LogLevel::Debug,
        _ => LogLevel::Info,
    };
    level <= rank
}

fn write_log(level: LogLevel, msg: &str) {
    if !level_filter(level) {
        return;
    }
    use std::io::Write;
    let _g = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = crate::engine::paths::log_file();
    if let Some(dir) = path.parent() {
        // 有意忽略：目录建不出来时，下面的打开调用会自然失败，日志写不进去属预期。
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(m) = std::fs::metadata(&path) {
        if m.len() > LOG_MAX_BYTES {
            // 有意忽略：旧日志轮转失败不影响本次写入，留下当前文件继续记。
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
    }
    let t = crate::engine::clock::now();
    let ts = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.year, t.month, t.day, t.hour, t.minute, t.second, t.millis
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        // 有意忽略：日志自身的写盘失败无法再写一条日志说明。
        let _ = writeln!(f, "{ts} {msg}");
    }
}

/// 普通信息级日志（默认落盘）。
pub fn log_line(msg: &str) {
    write_log(LogLevel::Info, msg);
}

/// 错误级日志：即便日志级别调到 error 也会落盘。
#[allow(dead_code)]
pub fn log_error(msg: &str) {
    write_log(LogLevel::Error, msg);
}

/// 调试级日志：只有日志级别调到 debug（或编译期 debug 构建）才落盘。
#[allow(dead_code)]
pub fn log_debug(msg: &str) {
    write_log(LogLevel::Debug, msg);
}

pub fn debug_enabled() -> bool {
    cfg!(debug_assertions) || std::env::var_os("ATOLL_DEBUG").is_some()
}

/// 命令 / 后台线程里发事件：失败只记日志（目标窗口可能已关闭），不向上抛错。
pub fn log_emit_err(label: &str, res: Result<(), tauri::Error>) {
    if let Err(e) = res {
        log_line(&format!("[emit] {label} 失败：{e}"));
    }
}

// ── 单实例 ───────────────────────────────────────────────────────────────

/// 事件 HANDLE RAII 守卫：离开作用域（含 early return / panic 路径）自动 CloseHandle。
#[cfg(windows)]
struct HandleGuard(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for HandleGuard {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// 第二实例：触发命名事件叫醒已有实例（替代靠窗口标题匹配的 focus_app，托盘隐藏 / 多显示器时也必达）。
#[cfg(windows)]
pub fn signal_existing_instance() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Threading::{CreateEventW, SetEvent};
    let wide: Vec<u16> = "Local\\AtollWakeEvent".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        match CreateEventW(None, false, false, PCWSTR(wide.as_ptr())) {
            Ok(ev) => {
                let _guard = HandleGuard(ev);
                SetEvent(ev).is_ok()
            }
            Err(_) => false,
        }
    }
}

/// 主实例：后台线程等待唤醒事件，收到后显示并置顶岛窗口、刷新前端。
#[cfg(windows)]
pub fn spawn_wake_listener(app: tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    let wide: Vec<u16> = "Local\\AtollWakeEvent".encode_utf16().chain(std::iter::once(0)).collect();
    let ev = unsafe { CreateEventW(None, false, false, PCWSTR(wide.as_ptr())) };
    let Ok(ev) = ev else {
        log_line("[single-instance] 创建唤醒事件失败");
        return;
    };
    // HANDLE 不是 Send：转成 usize 再在线程里还原；线程内由守卫负责关闭
    let ev_raw = ev.0 as usize;
    let spawned = std::thread::Builder::new()
        .name("atoll-wake".into())
        .spawn(move || unsafe {
            let ev = windows::Win32::Foundation::HANDLE(ev_raw as *mut core::ffi::c_void);
            let _guard = HandleGuard(ev);
            loop {
                if WaitForSingleObject(ev, u32::MAX) != WAIT_OBJECT_0 {
                    break;
                }
                log_line("[single-instance] 收到第二实例唤醒信号，显示岛窗口");
                if let Some(win) = app.get_webview_window("atoll") {
                    let _ = win.show();
                    let _ = win.set_always_on_top(true);
                    let _ = win.set_focus();
                }
                log_emit_err("wake", app.emit("atoll://wake", ()));
            }
        });
    if spawned.is_err() {
        // 线程没起来：主线程这里把事件句柄关掉，避免泄漏
        unsafe {
            let _ = CloseHandle(ev);
        }
        log_line("[single-instance] 唤醒监听线程启动失败");
    }
}

/// 命名互斥锁：同一会话里只允许一个 Atoll。第二个实例不再静默退出，而是
/// 先记日志、触发唤醒事件叫出已有实例（见 `main.rs` 的第二实例分支）。
/// 优先 `Global\AtollSingleInstance`（跨会话唯一），无权限时退到 `Local\`。
#[cfg(windows)]
pub fn acquire_single_instance() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    fn try_name(name: &str) -> Option<bool> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            match CreateMutexW(None, false, PCWSTR(wide.as_ptr())) {
                Ok(handle) => {
                    let err = GetLastError();
                    if err == ERROR_ALREADY_EXISTS {
                        // 有意忽略：句柄关闭失败不影响互斥锁判定。
                        let _ = CloseHandle(handle);
                        Some(false)
                    } else {
                        // 不关闭句柄：进程活多久锁就持有多久
                        Some(true)
                    }
                }
                Err(_) => None,
            }
        }
    }

    decide_single_instance(try_name("Global\\AtollSingleInstance"), || {
        try_name("Local\\AtollSingleInstance")
    })
}

/// 单实例判定纯逻辑：Global 可用就用 Global；Global 创建失败退到 Local 时，
/// Local 明确返回 Some(false)（已有实例）必须返回 false；Local 创建失败(None)才按独占放行。
#[cfg(any(test, windows))]
fn decide_single_instance(global: Option<bool>, local: impl FnOnce() -> Option<bool>) -> bool {
    if let Some(ok) = global {
        return ok;
    }
    local().unwrap_or(true)
}

#[cfg(not(windows))]
pub fn acquire_single_instance() -> bool {
    true
}

#[cfg(test)]
mod single_instance_tests {
    #[test]
    fn local_fallback_respects_already_exists() {
        assert!(super::decide_single_instance(Some(true), || Some(false)));
        assert!(!super::decide_single_instance(Some(false), || Some(true)));
        assert!(!super::decide_single_instance(None, || Some(false)));
        assert!(super::decide_single_instance(None, || Some(true)));
        assert!(super::decide_single_instance(None, || None));
    }
}
