// Atoll · 主进程
//
// 职责只有三件：
//   1. 一个常驻窗口（NOACTIVATE + 透明 + 置顶 + 可拖 + 位置记在配置里）；
//   2. 跑模块框架：每个模块一个后台线程，写快照缓存，把变化推给前端；
//   3. 提供少量命令（读快照、读目录、启停模块、手动刷新、读写配置、移动自己）。
// 界面永远不直接调模块（ADR-002）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod engine;
mod modules;
mod tray;

use std::sync::{Arc, Mutex};

use tauri::State;
use tauri::{Emitter, LogicalPosition, LogicalSize, Manager};

use crate::engine::config::Config;
use crate::engine::module::{CatalogItem, Registry};
use crate::engine::snapshot::{Snapshot, Store};

struct AtollState {
    registry: Arc<Registry>,
    store: Arc<Store>,
    cfg: modules::CfgHandle,
}

#[derive(serde::Serialize)]
struct SnapshotBundle {
    modules: Vec<Snapshot>,
    catalog: Vec<CatalogItem>,
}

/// 把长条放到 (x, y)（逻辑像素，屏幕绝对坐标），并夹在显示器范围内。
///
/// 这里统一做夹取：拖拽时前端只管把鼠标位移换算成坐标，边界由这一处管，
/// 不会出现两个地方各算一遍、结果不一致。
fn place(window: &tauri::WebviewWindow, x: f64, y: f64) -> Result<(f64, f64), String> {
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(window.scale_factor().map_err(|e| e.to_string())?);

    let (mut nx, mut ny) = (x, y);
    if let Some(monitor) = window.current_monitor().map_err(|e| e.to_string())? {
        let scale = monitor.scale_factor();
        let msize = monitor.size().to_logical::<f64>(scale);
        let mpos = monitor.position().to_logical::<f64>(scale);
        let min_x = mpos.x;
        let max_x = mpos.x + msize.width - size.width;
        let min_y = mpos.y;
        let max_y = mpos.y + msize.height - size.height;
        nx = nx.clamp(min_x, max_x.max(min_x));
        ny = ny.clamp(min_y, max_y.max(min_y));
    }

    window
        .set_position(LogicalPosition::new(nx, ny))
        .map_err(|e| e.to_string())?;
    Ok((nx, ny))
}

/// 前端算好尺寸回传。位置沿用配置里的锚点（中心 x + 顶边 y），不无条件居中：
/// 用户把长条拖到左边，切到 480 宽时应该还在左边附近，而不是跳回屏幕中间。
#[tauri::command]
fn set_atoll_size(
    window: tauri::WebviewWindow,
    state: State<'_, AtollState>,
    width: f64,
    height: f64,
) -> Result<(), String> {
    let width = width.max(80.0);
    let height = height.max(24.0);

    window
        .set_size(LogicalSize::new(width, height))
        .map_err(|e| e.to_string())?;

    let (cx, cy) = {
        let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        (cfg.window.cx, cfg.window.cy as f64)
    };

    // 没有记录过位置（第一次启动）就水平居中、贴顶
    let x = match cx {
        Some(cx) => cx as f64 - width / 2.0,
        None => match window.current_monitor().map_err(|e| e.to_string())? {
            Some(monitor) => {
                let scale = monitor.scale_factor();
                let size = monitor.size().to_logical::<f64>(scale);
                let pos = monitor.position().to_logical::<f64>(scale);
                pos.x + (size.width - width) / 2.0
            }
            None => 0.0,
        },
    };

    place(&window, x, cy)?;
    Ok(())
}

/// 拖拽：前端把鼠标位移换算成屏幕逻辑坐标后连续调用这个。
/// 只挪窗口，不落盘（拖拽过程中每帧写文件既慢又没必要），落盘在松手时 save_config。
#[tauri::command]
fn move_atoll_to(window: tauri::WebviewWindow, x: f64, y: f64) -> Result<(f64, f64), String> {
    place(&window, x, y)
}

/// 岛当前在哪（逻辑像素，屏幕绝对坐标）+ 当前尺寸。
/// 拖拽要用它当原点：拖拽只发「位移」，不猜窗口坐标。
#[tauri::command]
fn atoll_rect(window: tauri::WebviewWindow) -> Result<(f64, f64, f64, f64), String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let pos = window
        .outer_position()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    Ok((pos.x, pos.y, size.width, size.height))
}

#[tauri::command]
fn show_atoll(window: tauri::WebviewWindow) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())?;
    window.set_always_on_top(true).map_err(|e| e.to_string())
}

#[tauri::command]
fn quit_atoll(app: tauri::AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn get_config(state: State<'_, AtollState>) -> Result<Config, String> {
    let cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
    Ok(cfg.clone())
}

/// 前端改完整体回传，这里合并落盘，并立即应用模块开关。
/// 用「整体回传」而不是「逐字段增量」：前端持有的是唯一一份 UI 状态，
/// 回传整体最不容易出现两边各改一半、谁覆盖谁的竞态。
#[tauri::command]
fn save_config(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    next: Config,
) -> Result<(), String> {
    {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        *cfg = next.clone();
        cfg.save()?;
    }

    // 配置里的模块开关立刻生效（没写进 map 的模块保持现状，不动）
    for (id, on) in next.modules.iter() {
        if state.registry.module(id).is_some() {
            state.registry.set_enabled(id, *on);
        }
    }

    // 设置窗改了配置，岛要跟着重排长条（两个 webview 各持一份副本，只能靠通知同步）
    let _ = app.emit_to(
        tauri::EventTarget::webview_window("atoll"),
        "atoll://cfg-changed",
        (),
    );
    Ok(())
}

#[tauri::command]
fn config_path() -> String {
    engine::config::path().display().to_string()
}

/// 前端启动时拉一次全量：所有模块的最新快照 + 模块目录（含启用状态与实时线程数）。
#[tauri::command]
fn snapshot_all(state: State<'_, AtollState>) -> SnapshotBundle {
    SnapshotBundle {
        modules: state.store.all(),
        catalog: state.registry.catalog(),
    }
}

#[tauri::command]
fn module_catalog(state: State<'_, AtollState>) -> Vec<CatalogItem> {
    state.registry.catalog()
}

#[tauri::command]
fn set_module_enabled(
    state: State<'_, AtollState>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    if state.registry.module(&id).is_none() {
        return Err(format!("没有这个模块：{id}"));
    }
    state.registry.set_enabled(&id, enabled);
    Ok(())
}

#[tauri::command]
fn refresh_module(state: State<'_, AtollState>, id: String) -> Result<(), String> {
    if state.registry.module(&id).is_none() {
        return Err(format!("没有这个模块：{id}"));
    }
    state.registry.refresh(&id);
    Ok(())
}

/// 跳到某个 Agent 的窗口（长条 headline / 面板 Agent 行）
/// 岛自己是 NOACTIVATE，不是前台进程，所以提前台得借前台身份（见 engine/activate.rs）
#[tauri::command]
fn focus_app(app: String) -> Result<String, String> {
    crate::engine::activate::focus_app(&app)
}

/// 只探测会跳到哪个窗口、不真提前台（调试用，避免打断用户当前窗口）
#[tauri::command]
fn peek_app(app: String) -> Result<String, String> {
    crate::engine::activate::peek_app(&app)
}

/// 面板 Agent 行末尾的「去处理」：标记成已处理 + 刷一轮 + **把那个应用的窗口提到前台**。
/// 返回给前端一句话（提到窗口的结果），前端把它显示在行里 / 写日志。
#[tauri::command]
fn ack_agent(
    state: State<'_, AtollState>,
    app: String,
    need_id: String,
) -> Result<String, String> {
    if !crate::modules::agents::ack(&app, &need_id) {
        return Err("这条没有可处理的事（need_id 为空）".into());
    }
    state.registry.refresh("agents");
    // 顺序要紧：先标记、再提窗口。提窗口可能因为窗口最小化/应用没窗口而失败，
    // 但标记已经生效——不能让「提不起来」把「已处理」也一起失败掉。
    match crate::engine::activate::focus_app(&app) {
        Ok(msg) => Ok(format!("已处理 · {msg}")),
        Err(e) => Ok(format!("已处理 · 窗口没提起来：{e}")),
    }
}

/// 中转站：把某一条记下的文本放回剪贴板
#[tauri::command]
fn clip_copy(state: State<'_, AtollState>, seq: u32) -> Result<String, String> {
    let msg = crate::modules::clipboard::copy_back(seq)?;
    state.registry.refresh("tray");
    Ok(msg)
}

/// 截图：打开框选覆盖层（长条/面板按钮、全局热键、托盘都走这一个入口）
///
/// 必须是 `async`：同步命令跑在主线程上，而 `WebviewWindowBuilder::build()`
/// 要把"建窗口"这件事丢回主线程再做，主线程正卡在这条命令里等它 —— 直接死锁
/// （实测：窗口停在 about:blank，invoke 永不返回）。
#[tauri::command]
async fn clip_begin(app: tauri::AppHandle) -> Result<(), String> {
    crate::modules::clip::begin(&app)
}

/// 框选结束：抓、存、进剪贴板。坐标是覆盖层里的 CSS 像素，`scale` 是它的 devicePixelRatio。
#[tauri::command]
fn clip_grab(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
) -> Result<crate::modules::clip::ShotOut, String> {
    let out = crate::modules::clip::grab(&app, x, y, w, h, scale)?;
    state.registry.refresh("clip");
    Ok(out)
}

#[tauri::command]
fn clip_cancel(app: tauri::AppHandle) {
    crate::modules::clip::cancel(&app);
}

#[tauri::command]
fn clip_thumb(name: String) -> Result<String, String> {
    crate::modules::clip::thumb(&name)
}

#[tauri::command]
fn clip_copy_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = crate::modules::clip::copy(&name)?;
    state.registry.refresh("clip");
    Ok(msg)
}

#[tauri::command]
fn clip_translate(name: String) -> Result<serde_json::Value, String> {
    crate::modules::clip::translate(&name)
}

/// 把译文放回剪贴板：截图的「译」完了直接能粘，省一次选中复制
#[tauri::command]
fn clip_set_text(text: String) -> Result<String, String> {
    let n = crate::modules::clipboard::set_text(&text)?;
    Ok(format!("译文已进剪贴板（{n} 字）"))
}

// ── 搜索小窗 ────────────────────────────────────────────────────────────────
// 岛本体 NOACTIVATE 收不到键盘，所以「能打字搜」只能另开一个**可激活**窗口。
// 建窗口的命令必须 async（见 docs/MODULE.md §3.8），否则主线程自锁。

/// 叫出搜索窗；`q` 是预填的词（空 = 只开窗）。
#[tauri::command]
async fn search_open(app: tauri::AppHandle, q: String) -> Result<(), String> {
    crate::modules::search::open(&app, &q)
}

#[tauri::command]
fn search_close(app: tauri::AppHandle) {
    crate::modules::search::close(&app);
}

/// 窗口刚建好时问一次：「上次叫我是为了搜什么？」
#[tauri::command]
fn search_seed() -> String {
    crate::modules::search::take_seed()
}

/// 在索引里按文件名找；只读索引文件，不碰磁盘内容
#[tauri::command]
fn search_query(q: String, limit: Option<usize>) -> Vec<serde_json::Value> {
    crate::modules::search::query(&q, limit.unwrap_or(60).min(200))
}

/// 打开命中的文件 / 在资源管理器里定位它
#[tauri::command]
fn search_hit(path: String, reveal: bool) -> Result<String, String> {
    crate::modules::search::hit(&path, reveal)
}

// ── 设置窗 ──────────────────────────────────────────────────────────────────
// 设置从面板里搬出来，改成托盘右键弹的独立窗口。原因：岛的窗口是 WS_EX_NOACTIVATE，
// 面板里放输入框也收不到键盘；独立窗是可激活的普通窗口，以后要加真的输入框不受限。
// 建窗口的命令必须 async（同 search_open），否则主线程自锁。

/// 叫出设置窗（已存在就 show + 提前台，不重建，保留上次滚动位置）
pub fn open_prefs(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

    if let Some(win) = app.get_webview_window("prefs") {
        win.show().map_err(|e| e.to_string())?;
        let _ = win.set_focus();
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "prefs", WebviewUrl::App("prefs.html".into()))
        .title("Atoll 设置")
        .inner_size(560.0, 660.0)
        .min_inner_size(440.0, 380.0)
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(false)
        .resizable(true)
        .visible(false)
        .focused(true)
        .build()
        .map_err(|e| format!("建设置窗失败：{e}"))?;

    // 摆在主屏中间偏上：设置是个「回头看一眼」的窗口，别压住岛也别落到屏幕最底下
    if let Ok(Some(mon)) = win.primary_monitor() {
        let scale = mon.scale_factor();
        let size = mon.size().to_logical::<f64>(scale);
        let pos = mon.position().to_logical::<f64>(scale);
        let w = 560.0_f64.min(size.width - 40.0);
        let h = 660.0_f64.min(size.height - 80.0);
        let x = pos.x + (size.width - w) / 2.0;
        let y = pos.y + ((size.height - h) / 2.0).max(60.0);
        let _ = win.set_position(tauri::LogicalPosition::new(x, y));
    }

    win.show().map_err(|e| e.to_string())?;
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
async fn prefs_open(app: tauri::AppHandle) -> Result<(), String> {
    open_prefs(&app)
}

/// 关设置窗只 hide 不销毁：下次开秒出，也不用重新灌一遍模块
#[tauri::command]
fn prefs_close(app: tauri::AppHandle) {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("prefs") {
        let _ = win.hide();
    }
}

/// 剪贴板里的文字（搜索窗的「搜剪贴板」用它，只读不记）
#[tauri::command]
fn clip_text() -> Result<String, String> {
    crate::modules::clipboard::current_text()
}

/// 翻译通道能选什么：问本机 Magpie 网关要一份路由组/模型清单（网关没起来就返回空 + 原因）
#[tauri::command]
async fn tr_routes() -> serde_json::Value {
    crate::modules::clip::routes()
}

/// 临时调试出口：前端写，Rust 也写（同一份日志，方便对时间线）。
#[tauri::command]
fn dbg_log(msg: String) {
    log_line(&format!("[ui] {msg}"));
}

fn log_line(msg: &str) {
    use std::io::Write;
    let path = crate::engine::paths::log_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{msg}");
    }
}

/// 光标是否还在岛里（屏幕坐标判定，不信 DOM 的 pointerleave）
///
/// 为什么需要这个：面板重绘会替换 pbody 的子节点，浏览器可能因此补一对
/// pointerleave/pointerenter；如果只信 DOM，鼠标明明还停在岛上也会被收起。
/// 这里直接问系统：GetCursorPos 落在窗口矩形内就是里面。
#[tauri::command]
fn cursor_inside(window: tauri::WebviewWindow) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

        let raw = match window.hwnd() {
            Ok(h) => h,
            Err(_) => return false,
        };
        let hwnd = windows::Win32::Foundation::HWND(raw.0 as isize as *mut core::ffi::c_void);

        let mut pt = POINT::default();
        let mut rc = RECT::default();
        unsafe {
            if GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rc).is_err() {
                log_line("[cursor] GetCursorPos/GetWindowRect 失败");
                return false;
            }
        }
        let inside = pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
        log_line(&format!(
            "[cursor] pt=({},{}) rect=({},{})-({},{}) inside={inside}",
            pt.x, pt.y, rc.left, rc.top, rc.right, rc.bottom
        ));
        inside
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        false
    }
}

/// 让窗口不抢焦点、不进 Alt+Tab：WS_EX_NOACTIVATE + WS_EX_TOOLWINDOW。
///
/// Tauri 的 focus:false 只保证创建时不激活；用户点长条时仍会激活并把焦点从
/// 正在用的窗口抢走。原生 ex-style 才是「点了也不成为前台窗口」。
#[cfg(windows)]
fn apply_no_activate(win: &tauri::WebviewWindow) -> Result<(), String> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    let raw = win.hwnd().map_err(|e| e.to_string())?;
    let hwnd = HWND(raw.0 as isize as *mut core::ffi::c_void);

    unsafe {
        let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let next = cur | (WS_EX_NOACTIVATE.0 as isize) | (WS_EX_TOOLWINDOW.0 as isize);
        if next != cur {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
        }
    }
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            set_atoll_size,
            move_atoll_to,
            atoll_rect,
            show_atoll,
            quit_atoll,
            get_config,
            save_config,
            config_path,
            snapshot_all,
            module_catalog,
            set_module_enabled,
            refresh_module,
            cursor_inside,
            focus_app,
            peek_app,
            ack_agent,
            clip_copy,
            clip_begin,
            clip_grab,
            clip_cancel,
            clip_thumb,
            clip_copy_shot,
            clip_translate,
            clip_set_text,
            search_open,
            search_close,
            search_seed,
            search_query,
            search_hit,
            clip_text,
            prefs_open,
            prefs_close,
            tr_routes,
            dbg_log
        ])
        .setup(|app| {
            let window = app
                .get_webview_window("atoll")
                .expect("window `atoll` 必须在 tauri.conf.json 里声明");

            #[cfg(windows)]
            if let Err(err) = apply_no_activate(&window) {
                eprintln!("[atoll] 设置 WS_EX_NOACTIVATE 失败：{err}");
            }

            let cfg = Arc::new(Mutex::new(Config::load()));

            // 模块框架：store 是 UI 唯一的数据来源，notify 把变化推给前端。
            let store = Arc::new(Store::new());
            let handle = app.handle().clone();
            let notify: crate::engine::module::Notify = Arc::new(move |snap: Snapshot| {
                // 只记录异常状态，正常刷新不写日志（避免日志把磁盘写满）
                if snap.status != crate::engine::snapshot::Status::Ok {
                    log_line(&format!(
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

            let registry = Arc::new(Registry::new(
                modules::build(cfg.clone()),
                store.clone(),
                notify,
            ));
            registry.start_all();

            // 配置里显式关掉的模块，启动时就不起线程
            {
                let c = cfg.lock().unwrap_or_else(|e| e.into_inner());
                for (id, on) in c.modules.iter() {
                    if !*on && registry.module(id).is_some() {
                        registry.set_enabled(id, false);
                    }
                }
            }

            // 热键线程要读一次配置；cfg 本体马上要交给 State 托管，先留个把手
            let cfg_for_hotkey = cfg.clone();

            app.manage(AtollState {
                registry,
                store,
                cfg,
            });

            // 托盘：岛不在任务栏里，退出和叫回来都靠它
            if let Err(err) = tray::setup(app.handle()) {
                eprintln!("[atoll] 托盘创建失败：{err}");
                log_line(&format!("[tray] 创建失败 {err}"));
            }

            // 全局热键：默认 Alt+`（可在配置 clip.hotkey 改）。
            // 注册在专用线程里，所以这里只关心"成没成"，不占主线程。
            {
                let hotkey = {
                    let c = cfg_for_hotkey.lock().unwrap_or_else(|e| e.into_inner());
                    c.clip.hotkey.clone()
                };
                let handle2 = app.handle().clone();
                match engine::hotkey::setup(&hotkey, move || {
                    let h = handle2.clone();
                    // 热键线程里别干重活：开窗口这种要主线程做的事丢回去
                    let _ = h.emit_to(
                        tauri::EventTarget::webview_window("atoll"),
                        "atoll://hotkey",
                        "clip",
                    );
                    if let Err(e) = crate::modules::clip::begin(&h) {
                        log_line(&format!("[hotkey] 开框选失败 {e}"));
                    }
                }) {
                    Ok(b) => log_line(&format!(
                        "[hotkey] 注册成功 {}（mods={:#x} vk={:#x}）",
                        hotkey, b.modifiers, b.vk
                    )),
                    Err(e) => {
                        log_line(&format!("[hotkey] 注册失败：{e}"));
                        eprintln!("[atoll] 热键：{e}");
                    }
                }
            }

            // 第二个热键：叫出可激活的搜索小窗（默认 Alt+S，配置 search.hotkey）
            // 右边那个 run 是独立的注册线程，两个热键互不影响：一个被占用不该拖累另一个。
            {
                let hotkey = {
                    let c = cfg_for_hotkey.lock().unwrap_or_else(|e| e.into_inner());
                    c.search.hotkey.clone()
                };
                let handle3 = app.handle().clone();
                match engine::hotkey::setup(&hotkey, move || {
                    let h = handle3.clone();
                    if let Err(e) = crate::modules::search::open(&h, "") {
                        log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
                    }
                }) {
                    Ok(b) => log_line(&format!(
                        "[hotkey] 搜索窗 {}（mods={:#x} vk={:#x}）",
                        hotkey, b.modifiers, b.vk
                    )),
                    Err(e) => log_line(&format!("[hotkey] 搜索窗注册失败：{e}")),
                }
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Atoll 失败");
}
