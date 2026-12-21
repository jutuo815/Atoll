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
            (
                c.clip.hotkey.clone(),
                c.clip.to.clone(),
                !c.clip.zen_key.trim().is_empty(),
            )
        };
        Ok(json!({
            "dir": shot::shots_dir().display().to_string(),
            "total": total,
            "hotkey": hotkey.0,
            "to": hotkey.1,
            "can_translate": hotkey.2,
            "shots": shots.iter().map(|s| json!({
                "name": s.name,
                "w": s.w,
                "h": s.h,
                "bytes": s.bytes,
                "at_ms": s.at_ms,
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
        let _ = win.emit("clip://reset", ());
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
pub fn grab(
    app: &tauri::AppHandle,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
) -> Result<ShotOut, String> {
    use tauri::Manager;

    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    if w < 4.0 || h < 4.0 {
        return Err("框太小了".into());
    }

    if let Some(win) = app.get_webview_window("clip") {
        let _ = win.hide();
    }
    std::thread::sleep(Duration::from_millis(120));

    let (vx, vy, vw, vh) = shot::virtual_screen();
    let px = (x * scale).round() as i32;
    let py = (y * scale).round() as i32;
    let pw = (w * scale).round() as i32;
    let ph = (h * scale).round() as i32;

    // 夹到屏幕里：框可以贴边，但不能越界（越界 BitBlt 会填黑）
    let gx = vx + px.clamp(0, vw.saturating_sub(1));
    let gy = vy + py.clamp(0, vh.saturating_sub(1));
    let gw = pw.clamp(1, vw - px.clamp(0, vw.saturating_sub(1)));
    let gh = ph.clamp(1, vh - py.clamp(0, vh.saturating_sub(1)));

    let (bgra, gw, gh) = shot::grab(gx, gy, gw, gh)?;
    let png = shot::to_png(&bgra, gw, gh)?;
    let dib = shot::to_dib(&bgra, gw, gh);
    let path = shot::save_png(&png, gw, gh)?;
    let clip_err = shot::set_clipboard_dib(&dib).err();

    let bytes = png.len() as u64;
    Ok(ShotOut {
        name: path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
        path: path.display().to_string(),
        w: gw,
        h: gh,
        bytes: if clip_err.is_some() { bytes } else { bytes },
    })
}

/// 缩略图（最长边 260px 的 data URL）。面板里一行一张，前端自己缓存。
pub fn thumb(name: &str) -> Result<String, String> {
    let path = shot::shots_dir().join(sanitize(name)?);
    shot::thumb_data_url(&path, 144)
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

/// OCR / 翻译：只在用户点「翻译」时调一次（免费通道有限流，不预跑、不批量）。
pub fn translate(name: &str) -> Result<Value, String> {
    use base64::Engine;

    let path = shot::shots_dir().join(sanitize(name)?);
    let cfg = crate::engine::config::Config::load();
    let key = cfg.clip.zen_key.trim().to_string();
    if key.is_empty() {
        return Err(format!(
            "还没配 OpenCode Zen 的 key —— 在 {} 里填 clip.zen_key 后再试",
            crate::engine::config::path().display()
        ));
    }

    let bytes = std::fs::read(&path).map_err(|e| format!("读图失败：{e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let prompt = format!(
        "把这张截图里的文字原样认出来，然后翻译成{}。只输出译文，不要解释、不要加标题。图里没有文字就直接回「没有文字」。",
        cfg.clip.to
    );
    let body = json!({
        "model": cfg.clip.zen_model,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{b64}") } }
            ]
        }],
        "max_tokens": 1200
    });

    let resp = ureq::post("https://opencode.ai/zen/v1/chat/completions")
        .timeout(Duration::from_secs(40))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());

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
            Ok(json!({ "text": out, "model": cfg.clip.zen_model }))
        }
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            Err(format!(
                "Zen 返回 {code}：{}",
                body.chars().take(160).collect::<String>()
            ))
        }
        Err(e) => Err(format!("连不上 Zen：{e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_blocks_traversal_and_foreign_types() {
        assert!(sanitize("20261221_235501_1280x720.png").is_ok());
        assert!(sanitize("../config.json").is_err());
        assert!(sanitize("a/b.png").is_err());
        assert!(sanitize("a\\b.png").is_err());
        assert!(sanitize("config.json").is_err());
        assert!(sanitize("").is_err());
    }
}
