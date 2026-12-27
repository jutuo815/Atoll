// 截图（`clip`）
//
// 分三层，各自只管一件事：
//   · `module()` —— 面板那一页：列出最近的截图（名称 / 尺寸 / 大小 / 多久前）；
//   · `begin()` / `cancel()` —— 框选覆盖层这一层的开与关（窗口 + 前后台）；
//   · `grab()` —— 真正抓图：先把覆盖层藏起来（不然截到自己），等一帧，抓、存、进剪贴板。
//
// 抓图本身（BitBlt / DIB / PNG / 裁剪）在 engine/shot.rs，这里只做编排。
// 翻译走 OpenCode Zen，**没配 key 就直说没配**——不假装能翻、也不偷偷调别的接口。

use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

use crate::engine::module::{Cost, Module};
use crate::engine::shot;
use tauri::Emitter;

pub struct Clip {
    cfg: crate::modules::CfgHandle,
}

impl Module for Clip {
    fn id(&self) -> &'static str {
        "clip"
    }
    fn title(&self) -> &'static str {
        "截图"
    }

    /// 截图是事件驱动的，列目录很便宜，不需要频繁刷
    fn interval(&self) -> Duration {
        Duration::from_secs(30)
    }
    fn cost(&self) -> Cost {
        // 热键线程归它：设置里关掉截图模块，这条线程就该消失
        Cost::THREAD
    }
    fn budget(&self) -> Duration {
        Duration::from_millis(1500)
    }

    fn fetch(&self) -> Result<Value, String> {
        let shots = shot::list(8);
        let total = std::fs::read_dir(shot::shots_dir())
            .map(|d| d.count())
            .unwrap_or(0);
        let hotkey = {
            let c = self.cfg.lock().map_err(|_| "配置锁坏了".to_string())?;
            let (ch, model, ok) = match c.clip.route.as_str() {
                "zen" => (
                    "OpenCode Zen".to_string(),
                    c.clip.zen_model.clone(),
                    !c.clip.zen_key.trim().is_empty(),
                ),
                "compat" => (
                    "OpenAI 兼容接口".to_string(),
                    c.clip.gw_model.clone(),
                    !c.clip.gw_base.trim().is_empty() && !c.clip.gw_model.trim().is_empty(),
                ),
                "magpie" => (
                    "Magpie 网关".to_string(),
                    c.clip.gw_model.clone(),
                    !c.clip.gw_base.trim().is_empty(),
                ),
                _ => ("未配置".to_string(), String::new(), false),
            };
            (
                c.clip.hotkey.clone(),
                c.clip.to.clone(),
                ch,
                model,
                ok,
                c.clip.save_dir.clone(),
                c.clip.format.clone(),
                c.clip.auto_save,
                c.clip.keep_count,
                c.clip.ocr_lang.clone(),
            )
        };
        // 每张截图带一句 OCR 文字（后台识别完才有）：面板上能看到「图里认出了什么」
        let ocr_map: std::collections::HashMap<String, String> =
            crate::modules::stash::with_store(|s| {
                Ok(shots
                    .iter()
                    .filter_map(|sh| s.shot_ocr_get(&sh.name).map(|t| (sh.name.clone(), t)))
                    .collect())
            })
            .unwrap_or_default();
        Ok(json!({
            "dir": shot::shots_dir().display().to_string(),
            "total": total,
            "hotkey": hotkey.0,
            "to": hotkey.1,
            "channel": hotkey.2,
            "model": hotkey.3,
            "can_translate": hotkey.4,
            "save_dir": hotkey.5,
            "format": hotkey.6,
            "auto_save": hotkey.7,
            "keep_count": hotkey.8,
            "ocr_lang": hotkey.9,
            "shots": shots.iter().map(|s| json!({
                "name": s.name,
                "w": s.w,
                "h": s.h,
                "bytes": s.bytes,
                "at_ms": s.at_ms,
                "ocr": crate::modules::stash::preview_of(ocr_map.get(&s.name).map(|x| x.as_str()).unwrap_or("")),
                "has_ocr": ocr_map.contains_key(&s.name),
            })).collect::<Vec<_>>(),
        }))
    }
}

pub fn module(cfg: crate::modules::CfgHandle) -> Box<dyn Module> {
    Box::new(Clip { cfg })
}

#[derive(Serialize, Clone)]
pub struct ShotOut {
    pub name: String,
    pub path: String,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
}

/// 打开（或复用）框选覆盖层，铺满整个虚拟屏幕（所有显示器）。
///
/// 覆盖层是**透明的**：桌面从它底下透出来，JS 只画一层压暗 + 选区框。
/// 这样不用把 2560×1440 的截图当 data URL 塞进 webview（几十兆的字符串），
/// 代价是"框选时看到的是活画面"——抓图那一步会把覆盖层先藏起来，不会截到自己。
pub fn begin(app: &tauri::AppHandle) -> Result<(), String> {
    use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

    let (vx, vy, vw, vh) = shot::virtual_screen();
    if vw <= 0 || vh <= 0 {
        return Err("拿不到屏幕尺寸".into());
    }

    if let Some(win) = app.get_webview_window("clip") {
        win.set_position(PhysicalPosition::new(vx, vy))
            .map_err(|e| e.to_string())?;
        win.set_size(PhysicalSize::new(vw as u32, vh as u32))
            .map_err(|e| e.to_string())?;
        win.show().map_err(|e| e.to_string())?;
        win.set_always_on_top(true).map_err(|e| e.to_string())?;
        win.set_focus().map_err(|e| e.to_string())?;
        let _ = win.emit("atoll://clip-reset", ());
        return Ok(());
    }

    let win = WebviewWindowBuilder::new(app, "clip", WebviewUrl::App("clip.html".into()))
        .title("框选")
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(true)
        .visible(false)
        .build()
        .map_err(|e| format!("建框选窗口失败：{e}"))?;

    // 用物理像素摆放：虚拟屏幕的原点可能就是负的（副屏在主屏左边）
    win.set_position(PhysicalPosition::new(vx, vy))
        .map_err(|e| e.to_string())?;
    win.set_size(PhysicalSize::new(vw as u32, vh as u32))
        .map_err(|e| e.to_string())?;
    win.show().map_err(|e| e.to_string())?;
    win.set_always_on_top(true).map_err(|e| e.to_string())?;
    win.set_focus().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn cancel(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(win) = app.get_webview_window("clip") {
        let _ = win.hide();
    }
}

/// 抓一块屏幕（坐标是覆盖层里的 CSS 像素，这里换算成屏幕物理像素）。
///
/// 顺序不能反：**先藏覆盖层、再等 120ms、再抓**。Windows 隐藏一个分层窗口要几帧，
/// 立刻抓会把自己的压暗层一起截进去（实测过：图整体发灰）。
///
/// DPI：跨显示器时覆盖层里的 `devicePixelRatio` 是主屏那个值，副屏缩放不同的话
/// 不能拿它换算；这里一律用覆盖层窗口自己的 `scale_factor()`，并夹到虚拟屏幕的
/// 物理矩形里，保证「框里看到什么就抓到什么」。
pub fn grab(
    app: &tauri::AppHandle,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    _scale: f64,
) -> Result<ShotOut, String> {
    use tauri::Manager;

    if !(w.is_finite() && h.is_finite() && x.is_finite() && y.is_finite()) || w < 4.0 || h < 4.0 {
        return Err("框太小了".into());
    }

    // 抓图前记下覆盖层原点与所在显示器，抓完在选区下方浮出工具条
    let (clip_origin, overlay_scale, mon_bounds) = {
        use tauri::Manager;
        match app.get_webview_window("clip") {
            Some(w) => {
                let pos = w.outer_position().ok();
                let sc = w.scale_factor().unwrap_or(1.0);
                let mon = w.current_monitor().ok().flatten().map(|m| {
                    let s = m.scale_factor();
                    let ps = m.position();
                    let sz = m.size();
                    (
                        ps.x as f64 / s,
                        ps.y as f64 / s,
                        ps.x as f64 / s + sz.width as f64 / s,
                        ps.y as f64 / s + sz.height as f64 / s,
                    )
                });
                (pos, sc, mon)
            }
            None => (None, 1.0, None),
        }
    };
    let scale = if overlay_scale.is_finite() && overlay_scale > 0.0 {
        overlay_scale
    } else {
        1.0
    };
    if let Some(win) = app.get_webview_window("clip") {
        let _ = win.hide();
    }
    std::thread::sleep(Duration::from_millis(120));

    let (vx, vy, vw, vh) = shot::virtual_screen();
    let screen = VirtualScreen { x: vx, y: vy, w: vw, h: vh };
    let (gx, gy, gw, gh) = physical_rect(x, y, w, h, scale, screen)?;

    let (bgra, gw, gh) = shot::grab(gx, gy, gw, gh)?;
    let png = shot::to_png(&bgra, gw, gh)?;
    let dib = shot::to_dib(&bgra, gw, gh);
    let path = shot::save_png(&png, gw, gh)?;
    let _ = shot::set_clipboard_dib(&dib);

    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let bytes = png.len() as u64;

    // 后台跑一次系统 OCR，把图里的文字写进索引（本地搜索能搜到截图内容）；失败不打扰
    let ocr_name = name.clone();
    let _ = std::thread::Builder::new()
        .name("shot-ocr".into())
        .spawn(move || crate::modules::stash::ocr_shot_quiet(ocr_name));

    let out = ShotOut {
        name,
        path: path.display().to_string(),
        w: gw,
        h: gh,
        bytes,
    };
    // 选区下方浮出极简工具条（复制 / OCR / 翻译 / 置顶 / 保存）
    // 坐标换算回覆盖层逻辑像素：工具条窗口是普通窗口，位置用逻辑像素
    let ox = clip_origin.map(|p| p.x as f64 / scale).unwrap_or(0.0);
    let oy = clip_origin.map(|p| p.y as f64 / scale).unwrap_or(0.0);
    let _ = open_bar(app, &out, ox + x, oy + y + h + 10.0, mon_bounds);
    Ok(out)
}

/// 虚拟屏幕物理边界：多屏时原点可能为负。
#[derive(Clone, Copy, Debug)]
pub(crate) struct VirtualScreen {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// 覆盖层 CSS 矩形 → 虚拟屏幕物理矩形（夹到屏幕范围内，越界 BitBlt 会填黑）。
/// 单独抽出来给单测覆盖：多屏负原点、高 DPI、贴边裁切都在这里定。
pub(crate) fn physical_rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
    screen: VirtualScreen,
) -> Result<(i32, i32, i32, i32), String> {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    if screen.w <= 0 || screen.h <= 0 {
        return Err("拿不到屏幕尺寸".into());
    }
    let fx = (x * scale).round();
    let fy = (y * scale).round();
    let fw = (w * scale).round();
    let fh = (h * scale).round();

    // CSS 坐标原点就是虚拟屏幕左上角；换算为虚拟屏幕物理坐标后与屏幕矩形求交。
    let vx = screen.x as f64;
    let vy = screen.y as f64;
    let vx2 = vx + screen.w as f64;
    let vy2 = vy + screen.h as f64;
    let x1 = (vx + fx).max(vx);
    let y1 = (vy + fy).max(vy);
    let x2 = (vx + fx + fw).min(vx2);
    let y2 = (vy + fy + fh).min(vy2);
    if x2 <= x1 || y2 <= y1 {
        return Err("选区完全在屏幕外".into());
    }
    Ok((x1 as i32, y1 as i32, (x2 - x1) as i32, (y2 - y1) as i32))
}

/// 选区工具条窗口（clipbar）：紧贴选区下方（下面放不下就翻到选区上方），始终置顶
fn open_bar(
    app: &tauri::AppHandle,
    shot: &ShotOut,
    sx: f64,
    sy: f64,
    mon: Option<(f64, f64, f64, f64)>,
) -> Result<(), String> {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

    if let Some(old) = app.get_webview_window("clipbar") {
        let _ = old.close();
    }
    const BAR_W: f64 = 460.0;
    const BAR_H: f64 = 190.0;
    let mut bx = sx;
    let mut by = sy;
    if let Some((mx0, my0, mx1, my1)) = mon {
        let min_x = mx0 + 8.0;
        let max_x = (mx1 - BAR_W - 8.0).max(min_x);
        bx = bx.clamp(min_x, max_x);
        let min_y = my0 + 8.0;
        let max_y = (my1 - BAR_H - 8.0).max(min_y);
        if by > max_y {
            // 下面放不下：尝试翻到选区上方（sy 已经是「选区底部 + 间距」）
            by = sy - 54.0 - BAR_H;
        }
        by = by.clamp(min_y, max_y);
    }
    let url = format!(
        "clipbar.html?name={}&w={}&h={}",
        percent_encode(&shot.name),
        shot.w,
        shot.h
    );
    let win = WebviewWindowBuilder::new(app, "clipbar", WebviewUrl::App(url.into()))
        .title("Atoll 截图工具")
        .inner_size(BAR_W, BAR_H)
        .position(bx, by)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(true)
        .visible(true)
        .build()
        .map_err(|e| format!("建截图工具条失败：{e}"))?;
    let _ = win.set_focus();
    Ok(())
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub fn close_bar(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("clipbar") {
        let _ = w.close();
    }
}

/// 「保存」：复制一份到 图片\\Atoll\\ 下（不覆盖同名，冲突加 -2、-3）
pub fn save_to_pictures(name: &str) -> Result<String, String> {
    let src = shot::shots_dir().join(sanitize(name)?);
    if !src.is_file() {
        return Err("这张截图已经不在了".into());
    }
    let home = std::env::var("USERPROFILE").map_err(|_| "读不到 USERPROFILE".to_string())?;
    let dir = std::path::PathBuf::from(home).join("Pictures").join("Atoll");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    let stem = name.trim_end_matches(".png");
    let mut target = dir.join(name);
    let mut n = 2;
    while target.exists() {
        target = dir.join(format!("{stem}-{n}.png"));
        n += 1;
    }
    std::fs::copy(&src, &target).map_err(|e| format!("保存失败：{e}"))?;
    Ok(target.display().to_string())
}

/// 截图的本机绝对路径（贴图窗口 / 拖出用）
pub fn shot_path(name: &str) -> Result<String, String> {
    let p = shot::shots_dir().join(sanitize(name)?);
    if !p.is_file() {
        return Err("这张截图已经不在了".into());
    }
    Ok(p.display().to_string())
}

/// 贴图悬浮置顶：开一个无边框置顶小窗显示截图，可拖动、滚轮缩放、双击关闭
///
/// 注意：
///   · `skip_taskbar(true)` 并在建窗后补 `WS_EX_TOOLWINDOW`，贴图只挂在桌面上，绝不出现在任务栏；
///   · 尺寸按逻辑像素算（无边框窗口的 inner_size 本来就是逻辑像素），
///     不能把物理像素宽高直接塞进去，否则 150%/200% DPI 下会放大 1.5~2 倍；
///   · 窗口落在光标所在的显示器（多屏时在鼠标那块屏上），不固定主屏；
///   · 先 `visible(false)` 建好、摆好位置再 show，避免左上角闪一下。
pub fn pin_image(app: &tauri::AppHandle, name: &str) -> Result<String, String> {
    use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
    let p = shot::shots_dir().join(sanitize(name)?);
    if !p.is_file() {
        return Err("这张截图已经不在了".into());
    }
    if let Some(old) = app.get_webview_window("clippin") {
        let _ = old.close();
    }
    let bytes = std::fs::read(&p).map_err(|e| e.to_string())?;
    let (_, pw, ph) = shot::png_to_rgba(&bytes)?;
    let (w, h) = (pw as f64, ph as f64);
    let scale = (360.0 / w.max(1.0)).min(1.0);
    let iw = (w * scale).max(120.0);
    let ih = (h * scale).max(80.0);
    let url = format!("pin.html?name={}", percent_encode(name));
    let (ax, ay) = pin_pos(app, iw, ih);
    let win = WebviewWindowBuilder::new(app, "clippin", WebviewUrl::App(url.into()))
        .title("Atoll 贴图")
        .inner_size(iw, ih)
        .position(ax, ay)
        .decorations(false)
        .transparent(true)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(true)
        .visible(false)
        .build()
        .map_err(|e| format!("开贴图窗口失败：{e}"))?;
    // 无边框置顶窗：补一次「不进任务栏」的扩展样式，防止 Tauri 建窗时又加回 APPWINDOW
    #[cfg(windows)]
    {
        let _ = crate::apply_no_activate(&win);
    }
    let _ = win.show();
    let _ = win.set_always_on_top(true);
    Ok("已贴到屏幕上（拖动移动 · 滚轮缩放 · 双击 / 右键关闭）".into())
}

/// 贴图窗口落点（逻辑坐标）：落在光标所在显示器，没有光标信息就更到主屏居中
fn pin_pos(app: &tauri::AppHandle, iw: f64, ih: f64) -> (f64, f64) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT::default();
        let has = unsafe { GetCursorPos(&mut pt) }.is_ok();
        let monitor = if has {
            app.available_monitors()
                .ok()
                .unwrap_or_default()
                .into_iter()
                .find(|m| {
                    let mp = m.position();
                    let ms = m.size();
                    pt.x >= mp.x && pt.x < mp.x + ms.width as i32 && pt.y >= mp.y && pt.y < mp.y + ms.height as i32
                })
                .or_else(|| app.primary_monitor().ok().flatten())
        } else {
            app.primary_monitor().ok().flatten()
        };
        if let Some(m) = monitor {
            let s = m.scale_factor();
            let pos = m.position().to_logical::<f64>(s);
            let size = m.size().to_logical::<f64>(s);
            let x = pos.x + ((size.width - iw) / 2.0).max(0.0);
            let y = pos.y + ((size.height - ih) / 2.0).max(0.0);
            return (x, y);
        }
    }
    let _ = (app, iw, ih);
    (120.0, 120.0)
}

pub fn close_pin(app: &tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("clippin") {
        let _ = w.close();
    }
}

/// 缩略图（最长边 260px 的 data URL）。面板里一行一张，前端自己缓存。
pub fn thumb(name: &str) -> Result<String, String> {
    let path = shot::shots_dir().join(sanitize(name)?);
    shot::thumb_data_url(&path, 144)
}

/// 用系统默认程序打开路径（文件或目录）
pub fn open_path(p: &std::path::Path) -> Result<String, String> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let file = wide(&p.display().to_string());
        let verb = wide("open");
        let h = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if h.0 as isize <= 32 {
            return Err(format!("系统没打开它（ShellExecute 返回 {}）", h.0 as isize));
        }
        Ok(format!("已打开：{}", p.display()))
    }
    #[cfg(not(windows))]
    {
        let _ = p;
        Err("这个平台还没接打开文件".into())
    }
}

/// 打开一张截图看大图（系统默认看图程序）
pub fn open_shot(name: &str) -> Result<String, String> {
    let path = shot::shots_dir().join(sanitize(name)?);
    if !path.is_file() {
        return Err("这张截图已经不在了".into());
    }
    open_path(&path)
}

/// 打开截图目录
pub fn open_dir() -> Result<String, String> {
    let dir = shot::shots_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    open_path(&dir)
}

/// 删除单张截图
pub fn delete(name: &str) -> Result<String, String> {
    let path = shot::shots_dir().join(sanitize(name)?);
    if !path.is_file() {
        return Err("这张截图已经不在了".into());
    }
    std::fs::remove_file(&path).map_err(|e| format!("删除失败：{e}"))?;
    Ok("已删除".into())
}

/// 「这张再复制一次」
pub fn copy(name: &str) -> Result<String, String> {
    let path = shot::shots_dir().join(sanitize(name)?);
    shot::copy_png_to_clipboard(&path)?;
    Ok("已复制到剪贴板".into())
}

/// 文件名只能是本目录里的一张 png：挡掉 `..`、斜杠、别的后缀。
fn sanitize(name: &str) -> Result<String, String> {
    if name.is_empty()
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || !name.to_ascii_lowercase().ends_with(".png")
    {
        return Err("文件名不合法".into());
    }
    Ok(name.to_string())
}

/// 翻译通道的地址、模型、鉴权头 —— 两条路共用同一段请求代码
struct Route {
    url: String,
    model: String,
    auth: Option<String>,
    /// 出错时怎么写这条通道的名字
    label: String,
}

fn route_of(cfg: &crate::engine::config::Config) -> Result<Route, String> {
    let r = cfg.clip.route.trim().to_ascii_lowercase();
    if r == "off" || r.is_empty() {
        return Err("翻译通道未配置：请到 设置 → 热键与翻译 选择 OpenAI 兼容接口 / Zen / Magpie 网关".into());
    }
    if r == "zen" {
        let key = cfg.clip.zen_key.trim().to_string();
        if key.is_empty() {
            return Err(format!(
                "翻译通道选了 OpenCode Zen，但还没配 key —— 在 {} 里填 clip.zen_key，或在设置里换通道",
                crate::engine::config::path().display()
            ));
        }
        return Ok(Route {
            url: "https://opencode.ai/zen/v1/chat/completions".into(),
            model: cfg.clip.zen_model.clone(),
            auth: Some(format!("Bearer {key}")),
            label: "Zen".into(),
        });
    }
    if r == "compat" {
        let base = cfg.clip.gw_base.trim().trim_end_matches('/').to_string();
        let model = cfg.clip.gw_model.trim().to_string();
        if base.is_empty() || model.is_empty() {
            return Err("翻译通道选了 OpenAI 兼容接口，但 Base URL 或模型名为空（设置 → 热键与翻译）".into());
        }
        let key = cfg.clip.api_key.trim().to_string();
        if !key.is_empty() && !crate::engine::net::is_https_or_loopback(&base) {
            return Err("出于安全原因，携带 API Key 的非本机翻译接口必须使用 https://".into());
        }
        return Ok(Route {
            url: format!("{base}/chat/completions"),
            model,
            auth: if key.is_empty() { None } else { Some(format!("Bearer {key}")) },
            label: "OpenAI 兼容接口".into(),
        });
    }
    // route=magpie：本机 Magpie 网关（免 key，路由组在设置里换）
    let base = cfg.clip.gw_base.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err("翻译通道是 Magpie，但网关地址是空的（设置 → 热键与翻译）".into());
    }
    let parsed = tauri::Url::parse(&base).map_err(|_| "Magpie 网关地址不是合法 URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Magpie 网关地址必须使用 http:// 或 https://".into());
    }
    Ok(Route {
        url: format!("{base}/chat/completions"),
        model: cfg.clip.gw_model.clone(),
        auth: None,
        label: "Magpie 网关".into(),
    })
}

/// 列出 Magpie 网关里能选的路由组/模型，给设置页做选择器。
/// 网关没起来不算错——返回空列表 + 一句人话，页面照样能开。
pub fn routes() -> Value {
    let cfg = crate::host::config_snapshot().unwrap_or_else(crate::engine::config::Config::load);
    let base = cfg.clip.gw_base.trim().trim_end_matches('/').to_string();
    let mut out: Vec<Value> = Vec::new();
    let mut note = String::new();
    if base.is_empty() {
        note = "clip.gw_base 是空的".into();
    } else {
        match crate::modules::quota::remote::build_http_agent_for(&format!("{base}/models"))
            .get(&format!("{base}/models"))
            .timeout(Duration::from_millis(2500))
            .call()
        {
            Ok(r) => {
                let text = r.into_string().unwrap_or_default();
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    if let Some(list) = v["data"].as_array() {
                        for m in list {
                            let id = m["id"].as_str().unwrap_or("").to_string();
                            if id.is_empty() {
                                continue;
                            }
                            let name = m["display_name"]
                                .as_str()
                                .or_else(|| m["name"].as_str())
                                .unwrap_or(&id)
                                .to_string();
                            // 路由组（group/…）排最前：换一个组等于换一批模型
                            out.push(json!({
                                "id": id,
                                "name": name,
                                "group": id.starts_with("group/"),
                                "current": id == cfg.clip.gw_model,
                            }));
                        }
                        out.sort_by(|a, b| {
                            let ga = a["group"].as_bool().unwrap_or(false);
                            let gb = b["group"].as_bool().unwrap_or(false);
                            gb.cmp(&ga).then(
                                a["id"]
                                    .as_str()
                                    .unwrap_or("")
                                    .cmp(b["id"].as_str().unwrap_or("")),
                            )
                        });
                    }
                }
            }
            Err(e) => note = format!("网关没应答：{e}"),
        }
    }
    json!({
        "base": base,
        "route": cfg.clip.route,
        "current": cfg.clip.gw_model,
        "items": out,
        "note": note
    })
}

/// OCR / 翻译：只在用户点「翻译」时调一次（免费通道有限流，不预跑、不批量）。
pub fn translate(name: &str) -> Result<Value, String> {
    use base64::Engine;

    let path = shot::shots_dir().join(sanitize(name)?);
    let cfg = crate::host::config_snapshot().unwrap_or_else(crate::engine::config::Config::load);
    let route = route_of(&cfg)?;

    let bytes = std::fs::read(&path).map_err(|e| format!("读图失败：{e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let prompt = format!(
        "把这张截图里的文字原样认出来，然后翻译成{}。只输出译文，不要解释、不要加标题。图里没有文字就直接回「没有文字」。",
        cfg.clip.to
    );
    let body = json!({
        "model": route.model.clone(),
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{b64}") } }
            ]
        }],
        "max_tokens": 1200
    });

    let mut req = crate::modules::quota::remote::build_http_agent_for(&route.url)
        .post(&route.url)
        .timeout(Duration::from_secs(60))
        .set("Content-Type", "application/json");
    if let Some(auth) = &route.auth {
        req = req.set("Authorization", auth);
    }
    let resp = req.send_string(&body.to_string());

    match resp {
        Ok(r) => {
            let text = r.into_string().map_err(|e| e.to_string())?;
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("返回不是 JSON：{e}"))?;
            let out = v["choices"][0]["message"]["content"]
                .as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    format!(
                        "返回里没有译文：{}",
                        text.chars().take(160).collect::<String>()
                    )
                })?;
            Ok(json!({ "text": out, "model": route.model, "channel": route.label }))
        }
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            Err(format!(
                "{} 返回 {code}：{}",
                route.label,
                body.chars().take(160).collect::<String>()
            ))
        }
        Err(e) => Err(format!("连不上{}：{e}", route.label)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compat_route_rejects_key_over_cleartext_non_loopback() {
        let mut cfg = crate::engine::config::Config::default();
        cfg.clip.route = "compat".into();
        cfg.clip.gw_model = "gpt-test".into();
        cfg.clip.api_key = "sk-clip-secret".into();
        for bad in [
            "http://localhost.evil.com",
            "http://127.evil.com",
            "http://[::1].evil.com",
            "http://localhost:80@evil.com",
            "http://evil.example.com/v1",
        ] {
            cfg.clip.gw_base = bad.into();
            assert!(route_of(&cfg).is_err(), "携带 Key 时必须拒绝：{bad}");
        }
        for good in [
            "https://api.example.com/v1",
            "http://localhost:11434/v1",
            "http://127.0.0.1:8080/v1",
            "http://[::1]:8080/v1",
        ] {
            cfg.clip.gw_base = good.into();
            assert!(route_of(&cfg).is_ok(), "应放行：{good}");
        }
        // 不带 Key 时不做 https 限制（沿用原行为）
        cfg.clip.api_key.clear();
        cfg.clip.gw_base = "http://192.168.1.2:8080/v1".into();
        assert!(route_of(&cfg).is_ok());
    }

    #[test]
    fn sanitize_blocks_traversal_and_foreign_types() {
        assert!(sanitize("20261221_235501_1280x720.png").is_ok());
        assert!(sanitize("../config.json").is_err());
        assert!(sanitize("a/b.png").is_err());
        assert!(sanitize("a\\b.png").is_err());
        assert!(sanitize("config.json").is_err());
        assert!(sanitize("").is_err());
    }

    fn vs(x: i32, y: i32, w: i32, h: i32) -> VirtualScreen {
        VirtualScreen { x, y, w, h }
    }

    #[test]
    fn physical_rect_scales_and_clamps_on_negative_virtual_origin() {
        // 副屏在主屏左边：虚拟屏幕原点为负。100% DPI，选区在第二屏。
        let (gx, gy, gw, gh) = physical_rect(100.0, 50.0, 400.0, 300.0, 1.0, vs(-1920, 0, 4480, 1440)).unwrap();
        assert_eq!((gx, gy, gw, gh), (-1820, 50, 400, 300));

        // 150% DPI：CSS 矩形 × 1.5 换算到物理像素。
        let (gx, gy, gw, gh) = physical_rect(100.0, 50.0, 400.0, 300.0, 1.5, vs(0, 0, 3840, 2160)).unwrap();
        assert_eq!((gx, gy, gw, gh), (150, 75, 600, 450));

        // 200% DPI：数字取整不丢像素。
        let (_, _, gw, gh) = physical_rect(10.2, 10.7, 200.4, 100.1, 2.0, vs(0, 0, 5120, 2880)).unwrap();
        assert_eq!((gw, gh), (401, 200));
    }

    #[test]
    fn physical_rect_clamps_selection_to_screen_edge() {
        // 选区拖出屏幕右/下边缘：不能越界（BitBlt 越界会填黑）。
        let (gx, gy, gw, gh) = physical_rect(3700.0, 2050.0, 500.0, 400.0, 1.0, vs(0, 0, 3840, 2160)).unwrap();
        assert_eq!((gx, gy, gw, gh), (3700, 2050, 140, 110));

        // 负坐标（从屏幕外往内拖）贴到虚拟屏幕原点。
        let (gx, gy, gw, gh) = physical_rect(-30.0, -20.0, 200.0, 100.0, 1.0, vs(-1920, 0, 1920, 1080)).unwrap();
        assert_eq!((gx, gy, gw, gh), (-1920, 0, 170, 80));

        // 异常缩放回退到 1.0；屏幕尺寸非法报错。
        let (_, _, gw, _) = physical_rect(0.0, 0.0, 100.0, 100.0, f64::NAN, vs(0, 0, 1920, 1080)).unwrap();
        assert_eq!(gw, 100);
        assert!(physical_rect(0.0, 0.0, 100.0, 100.0, 1.0, vs(0, 0, 0, 1080)).is_err());
    }
}
