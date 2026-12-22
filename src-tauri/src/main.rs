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

/// 贴顶吸附距离（逻辑像素）：窗口顶边落在显示器顶边这个范围内就吸成贴顶态
/// （对应前端 data-docked="1"：顶角收平、顶部不留阴影安全边距）。
const DOCK_SNAP: f64 = 12.0;

/// 离 (x, y) 最近的显示器矩形（逻辑像素）：x, y, w, h
fn nearest_monitor(window: &tauri::WebviewWindow, x: f64, y: f64) -> Option<(f64, f64, f64, f64)> {
    let monitors = window.available_monitors().ok()?;
    let mut best: Option<(f64, (f64, f64, f64, f64))> = None;
    for monitor in monitors {
        let scale = monitor.scale_factor();
        let msize = monitor.size().to_logical::<f64>(scale);
        let mpos = monitor.position().to_logical::<f64>(scale);
        let rect = (mpos.x, mpos.y, msize.width, msize.height);
        let dx = if x < rect.0 {
            rect.0 - x
        } else if x > rect.0 + rect.2 {
            x - (rect.0 + rect.2)
        } else {
            0.0
        };
        let dy = if y < rect.1 {
            rect.1 - y
        } else if y > rect.1 + rect.3 {
            y - (rect.1 + rect.3)
        } else {
            0.0
        };
        let dist = dx * dx + dy * dy;
        if best.as_ref().map_or(true, |(d, _)| dist < *d) {
            best = Some((dist, rect));
        }
    }
    best.map(|(_, r)| r)
}

/// 把窗口放到 (x, y)（逻辑像素，屏幕绝对坐标），夹在显示器范围内，并吸附贴顶。
///
/// 注意坐标是**窗口外框**（含前端 12px/16px 的透明阴影安全留白）：
/// 窗口水平居中即外壳居中；贴顶时窗口 y = 显示器顶边，外壳顶边与屏幕顶边齐平。
fn place(window: &tauri::WebviewWindow, x: f64, y: f64) -> Result<(f64, f64), String> {
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(window.scale_factor().map_err(|e| e.to_string())?);

    let (mut nx, mut ny) = (x, y);
    // 取离目标位置最近的那块显示器来夹取（副屏/多屏时不会用错显示器边界）
    if let Some((mx, my, mw, mh)) = nearest_monitor(window, x, y) {
        let min_x = mx;
        let max_x = mx + mw - size.width;
        let min_y = my;
        let max_y = my + mh - size.height;
        nx = nx.clamp(min_x, max_x.max(min_x));
        ny = ny.clamp(min_y, max_y.max(min_y));
        // 贴顶吸附：顶边靠近显示器顶边就对齐上去（拖离超过阈值才恢复悬浮）
        if ny <= my + DOCK_SNAP {
            ny = my;
        }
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

/// 岛当前在哪（逻辑像素，屏幕绝对坐标）+ 当前尺寸 + 是否贴顶（1/0）。
/// 拖拽要用它当原点；前端也要靠第 5 项切换 data-docked（贴顶/悬浮圆角与阴影留白）。
#[tauri::command]
fn atoll_rect(window: tauri::WebviewWindow) -> Result<(f64, f64, f64, f64, f64), String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let pos = window
        .outer_position()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    let size = window
        .inner_size()
        .map_err(|e| e.to_string())?
        .to_logical::<f64>(scale);
    // 贴顶判定：窗口顶边和所在显示器顶边齐平（窗口本身已含阴影安全留白；
    // 贴顶时前端的顶部留白为 0，外壳顶边就是屏幕顶边）
    let docked = window
        .available_monitors()
        .map(|ms| {
            let cx = pos.x + size.width / 2.0;
            ms.iter().any(|m| {
                let s = m.scale_factor();
                let mp = m.position().to_logical::<f64>(s);
                let msz = m.size().to_logical::<f64>(s);
                cx >= mp.x && cx <= mp.x + msz.width && (pos.y - mp.y).abs() <= 0.75
            })
        })
        .unwrap_or(false);
    Ok((
        pos.x,
        pos.y,
        size.width,
        size.height,
        if docked { 1.0 } else { 0.0 },
    ))
}

#[tauri::command]
fn show_atoll(window: tauri::WebviewWindow) -> Result<(), String> {
    window.show().map_err(|e| e.to_string())?;
    window.set_always_on_top(true).map_err(|e| e.to_string())
}

/// 优雅退出：停掉全部模块线程 → 注销全局热键 → 退出进程
pub fn shutdown(app: &tauri::AppHandle) {
    if let Some(st) = app.try_state::<AtollState>() {
        st.registry.stop_all();
    }
    engine::hotkey::unregister_all();
    app.exit(0);
}

#[tauri::command]
fn quit_atoll(app: tauri::AppHandle) {
    shutdown(&app);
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
    let hotkeys_changed = {
        let mut cfg = state.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
        let changed =
            cfg.clip.hotkey != next.clip.hotkey || cfg.search.hotkey != next.search.hotkey;
        *cfg = next.clone();
        cfg.save()?;
        changed
    };

    // 配置里的模块开关立刻生效（没写进 map 的模块保持现状，不动）
    for (id, on) in next.modules.iter() {
        if state.registry.module(id).is_some() {
            state.registry.set_enabled(id, *on);
        }
    }

    // 只有热键真改了才注销旧绑定并重注册，避免拖长条/切主题反复折腾全局热键
    if hotkeys_changed {
        engine::hotkey::unregister_all();
        setup_hotkeys(&app, &next);
    }

    // 设置窗改了配置，**所有窗口**（岛 + 搜索窗）都要跟着重排/换主题；
    // 以前只 emit_to 岛，搜索窗主题和设置窗自己都停在旧副本上。
    let _ = app.emit("atoll://cfg-changed", ());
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
async fn clip_grab(
    app: tauri::AppHandle,
    state: State<'_, AtollState>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
) -> Result<crate::modules::clip::ShotOut, String> {
    let app2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        crate::modules::clip::grab(&app2, x, y, w, h, scale)
    })
    .await
    .map_err(|e| e.to_string())??;
    state.registry.refresh("clip");
    Ok(out)
}

#[tauri::command]
fn clip_cancel(app: tauri::AppHandle) {
    crate::modules::clip::cancel(&app);
}

#[tauri::command]
async fn clip_thumb(name: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::thumb(&name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn clip_copy_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = tauri::async_runtime::spawn_blocking(move || crate::modules::clip::copy(&name))
        .await
        .map_err(|e| e.to_string())??;
    state.registry.refresh("clip");
    Ok(msg)
}

#[tauri::command]
async fn clip_translate(name: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || crate::modules::clip::translate(&name))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn clip_open_shot(name: String) -> Result<String, String> {
    crate::modules::clip::open_shot(&name)
}

#[tauri::command]
fn clip_open_dir() -> Result<String, String> {
    crate::modules::clip::open_dir()
}

#[tauri::command]
fn clip_delete_shot(state: State<'_, AtollState>, name: String) -> Result<String, String> {
    let msg = crate::modules::clip::delete(&name)?;
    state.registry.refresh("clip");
    Ok(msg)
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

/// 在索引里按文件名找；只读索引文件，不碰磁盘内容。
/// 用 async + spawn_blocking：查询进入后端单线程队列串行执行，不占主线程。
#[tauri::command]
async fn search_query(q: String, limit: Option<usize>) -> Result<Vec<serde_json::Value>, String> {
    let lim = limit.unwrap_or(60).min(200);
    tauri::async_runtime::spawn_blocking(move || crate::modules::search::query_async(&q, lim))
        .await
        .map_err(|e| e.to_string())?
}

/// 把命中文件的路径复制进剪贴板（搜索窗快捷键 / 按钮用）
#[tauri::command]
fn search_copy_path(path: String) -> Result<String, String> {
    crate::modules::clipboard::set_text(&path)?;
    Ok("路径已复制".into())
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
        // 岛/搜索窗可能改过配置（如隐藏模块、换主题），重开设置窗先让它重读一遍
        let _ = app.emit_to(
            tauri::EventTarget::webview_window("prefs"),
            "atoll://cfg-changed",
            (),
        );
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "prefs", WebviewUrl::App("prefs.html".into()))
        .title("Atoll 设置")
        .inner_size(560.0, 660.0)
        .min_inner_size(440.0, 380.0)
        .decorations(false)
        .transparent(true)
        .shadow(true)
        // 设置窗不再强制置顶：用户切到别的窗口时要能被正常盖住
        .always_on_top(false)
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

/// 日历翻月 / 回到今天（面板上的 ‹ › 和「今天」）
#[tauri::command]
fn calendar_shift(state: State<'_, AtollState>, delta: i32) -> Result<(), String> {
    crate::modules::calendar::shift(delta);
    state.registry.refresh("calendar");
    Ok(())
}

#[tauri::command]
fn calendar_reset(state: State<'_, AtollState>) -> Result<(), String> {
    crate::modules::calendar::reset();
    state.registry.refresh("calendar");
    Ok(())
}

/// 临时调试出口：前端写，Rust 也写（同一份日志，方便对时间线）。
/// 正式版默认关闭，只有 `ATOLL_DEBUG=1` 时才写。
#[tauri::command]
fn dbg_log(msg: String) {
    if debug_enabled() {
        log_line(&format!("[ui] {msg}"));
    }
}

/// 是否开调试日志：debug 构建默认开，release 要显式 `ATOLL_DEBUG=1`
fn debug_enabled() -> bool {
    cfg!(debug_assertions) || std::env::var_os("ATOLL_DEBUG").is_some()
}

/// 日志：全局串行、带时间戳、单文件上限 2MB 滚动成 `.log.1`（旧方案只增不减且无锁，
/// 多条线程同时写会交错，长期运行把磁盘写满）。
static LOG_LOCK: Mutex<()> = Mutex::new(());
const LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;

fn log_line(msg: &str) {
    use std::io::Write;
    let _g = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = crate::engine::paths::log_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(m) = std::fs::metadata(&path) {
        if m.len() > LOG_MAX_BYTES {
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
        let _ = writeln!(f, "{ts} {msg}");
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
        if debug_enabled() {
            log_line(&format!(
                "[cursor] pt=({},{}) rect=({},{})-({},{}) inside={inside}",
                pt.x, pt.y, rc.left, rc.top, rc.right, rc.bottom
            ));
        }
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

/// 注册全部全局热键（启动时 + 配置改动后重新注册）。
/// 每个热键一条专用线程，互不影响：一个被别的程序占用不该拖累另一个。
fn setup_hotkeys(app: &tauri::AppHandle, cfg: &Config) {
    // 截图热键：默认 Alt+`
    let clip_key = cfg.clip.hotkey.clone();
    let app_clip = app.clone();
    match engine::hotkey::setup(&clip_key, move || {
        let h = app_clip.clone();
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
            clip_key, b.modifiers, b.vk
        )),
        Err(e) => {
            log_line(&format!("[hotkey] 注册失败：{e}"));
            eprintln!("[atoll] 热键：{e}");
        }
    }

    // 搜索窗热键：默认 Alt+S
    let search_key = cfg.search.hotkey.clone();
    let app_search = app.clone();
    match engine::hotkey::setup(&search_key, move || {
        let h = app_search.clone();
        if let Err(e) = crate::modules::search::open(&h, "") {
            log_line(&format!("[hotkey] 开搜索窗失败 {e}"));
        }
    }) {
        Ok(b) => log_line(&format!(
            "[hotkey] 搜索窗 {}（mods={:#x} vk={:#x}）",
            search_key, b.modifiers, b.vk
        )),
        Err(e) => log_line(&format!("[hotkey] 搜索窗注册失败：{e}")),
    }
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
            clip_open_shot,
            clip_open_dir,
            clip_delete_shot,
            calendar_shift,
            calendar_reset,
            search_open,
            search_close,
            search_seed,
            search_query,
            search_hit,
            search_copy_path,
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
            let cfg_snapshot = {
                let c = cfg.lock().unwrap_or_else(|e| e.into_inner());
                c.clone()
            };
            // 按配置直接启动：显式关掉的模块从头到尾不起线程，不再「全启 → 逐个禁」地抖一下
            registry.start_configured(&cfg_snapshot.modules);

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

            // 全局热键（截图 + 搜索窗）：独立线程注册，这里只关心成没成
            setup_hotkeys(app.handle(), &cfg_snapshot);

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("启动 Atoll 失败");
}
