// 截图（`clip` 模块的底座）
//
// 只做四件事，全部是同步的、可单独测试的纯函数 + 一层薄 Win32：
//   1. `grab`：把一个屏幕矩形抓成 BGRA 像素（top-down，行序从上到下）；
//   2. `to_png` / `from_png`：和 PNG 互转（存档、做缩略图）；
//   3. `to_dib`：转成 CF_DIB 要的格式（BITMAPINFOHEADER + 自底向上的行）；
//   4. `set_clipboard_dib`：把 DIB 放进剪贴板，别的程序可以直接粘。
//
// 刻意不做的事：不做选区 UI（那是前端覆盖层的事）、不猜 DPI（调用方把
// 物理像素算好传进来）、不常驻监听（监听在 main.rs 的热键线程里）。

use std::path::{Path, PathBuf};

#[cfg(windows)]
mod sys {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
        DIB_RGB_COLORS, HGDIOBJ, SRCCOPY,
    };

    struct ScreenDc(windows::Win32::Graphics::Gdi::HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            unsafe { ReleaseDC(HWND(std::ptr::null_mut()), self.0) };
        }
    }
    struct MemDc(windows::Win32::Graphics::Gdi::HDC);
    impl Drop for MemDc {
        fn drop(&mut self) {
            unsafe { let _ = DeleteDC(self.0); }
        }
    }
    struct BitmapGuard(windows::Win32::Graphics::Gdi::HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            unsafe { let _ = DeleteObject(HGDIOBJ(self.0 .0)); }
        }
    }

    /// 抓屏幕矩形（物理像素，屏幕绝对坐标）。返回 top-down BGRA。
    /// 三个 GDI 句柄全部走 RAII：中途任何一步失败都不会泄漏。
    pub fn grab(x: i32, y: i32, w: i32, h: i32) -> Result<(Vec<u8>, u32, u32), String> {
        if w <= 0 || h <= 0 {
            return Err("选区是空的".into());
        }
        unsafe {
            let screen = GetDC(HWND(std::ptr::null_mut()));
            if screen.is_invalid() {
                return Err("拿不到屏幕 DC".into());
            }
            let _screen = ScreenDc(screen);

            let mem = CreateCompatibleDC(screen);
            if mem.is_invalid() {
                return Err("建兼容 DC 失败".into());
            }
            let _mem = MemDc(mem);

            let bmp = CreateCompatibleBitmap(screen, w, h);
            if bmp.is_invalid() {
                return Err("建兼容位图失败".into());
            }
            let _bmp = BitmapGuard(bmp);

            let old = SelectObject(mem, HGDIOBJ(bmp.0));

            // CAPTUREBLT：把分层窗口（含我们自己的岛）也带上，否则截出来是个洞
            let copied = BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT).is_ok();

            let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // 负数 = top-down，省一次自行翻转
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = if copied {
                GetDIBits(
                    mem,
                    bmp,
                    0,
                    h as u32,
                    Some(buf.as_mut_ptr() as *mut _),
                    &mut bi,
                    DIB_RGB_COLORS,
                )
            } else {
                0
            };

            // 先把原对象选回去，再让 guard 释放位图和 DC（顺序不能反）
            SelectObject(mem, old);

            if !copied {
                return Err("BitBlt 失败（屏幕被独占？）".into());
            }
            if lines == 0 {
                return Err("GetDIBits 拿不到像素".into());
            }
            Ok((buf, w as u32, h as u32))
        }
    }

    /// 虚拟屏幕（所有显示器合起来的那块）的物理矩形：x, y, w, h
    pub fn virtual_screen() -> (i32, i32, i32, i32) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        }
    }

    }

/// 抓一块屏幕。坐标与尺寸都是**物理像素**，调用方负责换算。
pub fn grab(x: i32, y: i32, w: i32, h: i32) -> Result<(Vec<u8>, u32, u32), String> {
    #[cfg(windows)]
    {
        sys::grab(x, y, w, h)
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y, w, h);
        Err("只有 Windows 有截图".into())
    }
}

pub fn virtual_screen() -> (i32, i32, i32, i32) {
    #[cfg(windows)]
    {
        sys::virtual_screen()
    }
    #[cfg(not(windows))]
    {
        (0, 0, 1920, 1080)
    }
}

/// BGRA(top-down) → RGBA，供 png 编码
fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = bgra.to_vec();
    for px in out.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255; // 屏幕像素 alpha 恒为 0，写 PNG 前必须补成不透明
    }
    out
}

pub fn to_png(bgra: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let rgba = bgra_to_rgba(bgra);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

pub fn png_to_rgba(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    buf.truncate(info.buffer_size());
    // 统一成 RGBA：调色板/灰度/16bit 都靠 EXPAND 到位，这里只补 alpha
    let mut rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut v = Vec::with_capacity(buf.len() / 3 * 4);
            for p in buf.chunks_exact(3) {
                v.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            v
        }
        png::ColorType::GrayscaleAlpha => {
            let mut v = Vec::with_capacity(buf.len() / 2 * 4);
            for p in buf.chunks_exact(2) {
                v.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
            v
        }
        png::ColorType::Grayscale => {
            let mut v = Vec::with_capacity(buf.len() * 4);
            for g in buf.iter().copied() {
                v.extend_from_slice(&[g, g, g, 255]);
            }
            v
        }
        png::ColorType::Indexed => return Err("不支持的调色板 PNG".into()),
    };
    for px in rgba.chunks_exact_mut(4) {
        if px[3] == 0 {
            px[3] = 255;
        }
    }
    Ok((rgba, info.width, info.height))
}

/// BGRA(top-down) → CF_DIB 字节（BITMAPINFOHEADER + 自底向上的行，32 位）
pub fn to_dib(bgra: &[u8], w: u32, h: u32) -> Vec<u8> {
    let header = 40usize;
    let stride = (w as usize) * 4;
    let mut out = vec![0u8; header + stride * (h as usize)];
    let put = |o: &mut [u8], at: usize, v: u32| o[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut out, 0, 40); // biSize
    put(&mut out, 4, w);
    put(&mut out, 8, h); // 正数 = 自底向上
    out[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    out[14..16].copy_from_slice(&32u16.to_le_bytes()); // biBitCount
    put(&mut out, 16, 0); // BI_RGB
    put(&mut out, 20, (stride * h as usize) as u32);
    // biXPelsPerMeter / biYPelsPerMeter / biClrUsed / biClrImportant 留 0
    for row in 0..h as usize {
        let src = row * stride;
        let dst = header + (h as usize - 1 - row) * stride;
        out[dst..dst + stride].copy_from_slice(&bgra[src..src + stride]);
        // alpha 位在 DIB 里没人看，但有程序会当预乘，统一写 255
        for px in out[dst..dst + stride].chunks_exact_mut(4) {
            px[3] = 255;
        }
    }
    out
}

/// CF_DIB 字节 → BGRA(top-down) + 宽高（剪贴板里拷来的图片转存用）
///
/// 认 BI_RGB 的 24/32 位 DIB（正高度=自底向上，负高度=自顶向下），以及 32 位 BI_BITFIELDS
/// （最常见的 BGRA 掩码布局）。alpha 一律写 255：剪贴板里的图 alpha 常常是 0。
pub fn dib_to_bgra(dib: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    if dib.len() < 40 {
        return Err("DIB 太短".into());
    }
    let u32_at = |at: usize| u32::from_le_bytes([dib[at], dib[at + 1], dib[at + 2], dib[at + 3]]);
    let bi_size = u32_at(0) as usize;
    let w = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
    let h_raw = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
    let bpp = u16::from_le_bytes([dib[14], dib[15]]) as usize;
    let compression = u32_at(16);
    if w <= 0 || h_raw == 0 {
        return Err("DIB 尺寸不对".into());
    }
    if bpp != 24 && bpp != 32 {
        return Err(format!("不支持的 DIB 位深：{bpp}"));
    }
    if compression != 0 && !(compression == 3 && bpp == 32) {
        return Err(format!("不支持的 DIB 压缩方式：{compression}"));
    }
    let header = bi_size.max(40);
    // BI_BITFIELDS 且头只有 40 字节时，后面还跟 12 字节掩码
    let offset = if compression == 3 && header == 40 {
        40 + 12
    } else {
        header
    };
    let wu = w as usize;
    let hu = h_raw.unsigned_abs() as usize;
    let top_down = h_raw < 0;
    let src_stride = (wu * bpp).div_ceil(32) * 4;
    let need = offset + src_stride * hu;
    if dib.len() < need {
        return Err("DIB 数据不够一整张图".into());
    }
    let mut out = vec![0u8; wu * hu * 4];
    for row in 0..hu {
        let src_row = if top_down { row } else { hu - 1 - row };
        let s = offset + src_row * src_stride;
        let d = row * wu * 4;
        if bpp == 32 {
            for x in 0..wu {
                let p = s + x * 4;
                let q = d + x * 4;
                out[q] = dib[p];
                out[q + 1] = dib[p + 1];
                out[q + 2] = dib[p + 2];
                out[q + 3] = 255;
            }
        } else {
            for x in 0..wu {
                let p = s + x * 3;
                let q = d + x * 4;
                out[q] = dib[p];
                out[q + 1] = dib[p + 1];
                out[q + 2] = dib[p + 2];
                out[q + 3] = 255;
            }
        }
    }
    Ok((out, w as u32, hu as u32))
}

/// CF_DIB 字节 → PNG 字节（剪贴板里的图存进中转站）
pub fn dib_to_png(dib: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let (bgra, w, h) = dib_to_bgra(dib)?;
    let png = to_png(&bgra, w, h)?;
    Ok((png, w, h))
}

pub fn set_clipboard_dib(dib: &[u8]) -> Result<(), String> {
    crate::modules::clipboard::set_dib(dib)
}

/// 读取截图相关配置（auto_save / save_dir / keep_count / format）；配置未注册时给保守兜底。
fn clip_prefs() -> (bool, String, usize, String) {
    match crate::host::config_snapshot() {
        Some(c) => (
            c.clip.auto_save,
            c.clip.save_dir.clone(),
            c.clip.keep_count.clamp(5, 500) as usize,
            c.clip.format.clone(),
        ),
        None => (true, String::new(), 60, "png".to_string()),
    }
}

/// 截图保存目录：开启自动保存且配置了目录时用用户目录；否则回到默认内部目录
/// （auto_save=false 时截图仍落内部目录供复制 / 翻译，不写用户 save_dir）。
pub fn shots_dir() -> PathBuf {
    let default = crate::engine::paths::shots_dir();
    let (auto_save, save_dir, _, _) = clip_prefs();
    let save_dir = save_dir.trim();
    if auto_save && !save_dir.is_empty() {
        let p = PathBuf::from(save_dir);
        if p.is_absolute() {
            return p;
        }
    }
    default
}

/// 存一张 PNG 到截图目录，文件名带本地时间，返回路径。
///
/// 保留数量取配置 `clip.keep_count`（兜底 60）；编码目前恒为 PNG——离线依赖里没有
/// JPEG 编码器，`clip.format == "jpeg"` 仅在快照 / 配置中如实暴露，落盘仍是 PNG。
pub fn save_png(png: &[u8], w: u32, h: u32) -> Result<PathBuf, String> {
    let dir = shots_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    let t = crate::engine::clock::now();
    let stamp = format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    );
    let mut path = dir.join(format!("{stamp}_{w}x{h}.png"));
    // 同一秒里连按两次：加个后缀，别互相覆盖
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stamp}_{w}x{h}_{n}.png"));
        n += 1;
    }
    std::fs::write(&path, png).map_err(|e| format!("写文件失败：{e}"))?;
    let keep = clip_prefs().2;
    prune(&dir, keep);
    Ok(path)
}

/// 只留最近 keep 张，别把磁盘堆满
fn prune(dir: &Path, keep: usize) {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .map(|x| x.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
        })
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, e.path()))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, p) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
}

pub struct ShotMeta {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub bytes: u64,
    pub at_ms: i64,
}

/// 列最近的截图（按修改时间倒序）。尺寸从文件名里取，读不出来就不写。
pub fn list(limit: usize) -> Vec<ShotMeta> {
    let dir = shots_dir();
    let mut out: Vec<ShotMeta> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if !path
                .extension()
                .map(|x| x.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
            {
                return None;
            }
            let meta = e.metadata().ok()?;
            let name = path.file_name()?.to_string_lossy().to_string();
            let (w, h) = size_from_name(&name);
            let at_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Some(ShotMeta {
                name,
                w,
                h,
                bytes: meta.len(),
                at_ms,
            })
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.at_ms));
    out.truncate(limit);
    out
}

fn parse_dims(token: &str) -> Option<(u32, u32)> {
    let (w, h) = token.split_once('x')?;
    if w.is_empty() || h.is_empty() {
        return None;
    }
    let w: u32 = w.parse().ok()?;
    let h: u32 = h.parse().ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

/// 文件名约定：`<时间>_<W>x<H>[_<序号>].png`。
/// 同一秒连按两次会带 `_2` 后缀，所以从右往左找第一个像尺寸的段。
fn size_from_name(name: &str) -> (u32, u32) {
    let stem = name
        .strip_suffix(".png")
        .or_else(|| name.strip_suffix(".PNG"))
        .unwrap_or(name);
    for token in stem.rsplit('_').take(2) {
        if let Some(wh) = parse_dims(token) {
            return wh;
        }
    }
    (0, 0)
}

/// 缩略图（最长边 ≤ max_w），返回 data URL 直接塞进 <img>
pub fn thumb_data_url(path: &Path, max_w: u32) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (rgba, w, h) = png_to_rgba(&bytes)?;
    let scale = (max_w as f32 / w as f32).min(1.0);
    let tw = (w as f32 * scale).round().max(1.0) as u32;
    let th = (h as f32 * scale).round().max(1.0) as u32;
    // Lanczos3 高质量缩图（预乘 alpha），替换原先的最近邻抽点（锯齿/发糊）
    let small = crate::engine::resample::resize_rgba(&rgba, w, h, tw, th);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, tw, th);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().map_err(|e| e.to_string())?;
        wr.write_image_data(&small).map_err(|e| e.to_string())?;
    }
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&out);
    Ok(format!("data:image/png;base64,{b64}"))
}

/// 「这张再复制一次」：读 PNG → DIB → 剪贴板
pub fn copy_png_to_clipboard(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let (rgba, w, h) = png_to_rgba(&bytes)?;
    let mut bgra = rgba;
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let dib = to_dib(&bgra, w, h);
    set_clipboard_dib(&dib)
}

/// 从一块 BGRA 里裁出子矩形（都是 top-down）。目前只有单测直接用到。
#[allow(dead_code)]
pub fn crop(
    bgra: &[u8],
    w: u32,
    h: u32,
    x: u32,
    y: u32,
    cw: u32,
    ch: u32,
) -> Result<Vec<u8>, String> {
    if x + cw > w || y + ch > h || cw == 0 || ch == 0 {
        return Err(format!("裁剪越界：{x},{y} {cw}x{ch} 不在 {w}x{h} 里"));
    }
    let src_stride = (w * 4) as usize;
    let dst_stride = (cw * 4) as usize;
    let mut out = Vec::with_capacity(dst_stride * ch as usize);
    for row in 0..ch as usize {
        let start = (y as usize + row) * src_stride + (x as usize) * 4;
        out.extend_from_slice(&bgra[start..start + dst_stride]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3x2 的纯色块，裁剪与 DIB 行序都能一眼看出来
    fn sample() -> (Vec<u8>, u32, u32) {
        let w = 3u32;
        let h = 2u32;
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                // BGRA：B = 行号，G = 列号
                v.extend_from_slice(&[y as u8, x as u8, 9, 0]);
            }
        }
        (v, w, h)
    }

    #[test]
    fn crop_takes_the_requested_window() {
        let (px, w, h) = sample();
        let sub = crop(&px, w, h, 1, 0, 2, 2).unwrap();
        // 第 0 行取 (1,0)(2,0)，第 1 行取 (1,1)(2,1)
        assert_eq!(sub.len(), 2 * 2 * 4);
        assert_eq!(&sub[0..4], &[0, 1, 9, 0]);
        assert_eq!(&sub[4..8], &[0, 2, 9, 0]);
        assert_eq!(&sub[8..12], &[1, 1, 9, 0]);
        assert!(
            crop(&px, w, h, 2, 0, 2, 1).is_err(),
            "越界要报错，不能静默截一半"
        );
    }

    #[test]
    fn dib_is_header_plus_bottom_up_rows() {
        let (px, w, h) = sample();
        let dib = to_dib(&px, w, h);
        assert_eq!(dib.len(), 40 + (w * h * 4) as usize);
        let bi_w = u32::from_le_bytes(dib[4..8].try_into().unwrap());
        let bi_h = i32::from_le_bytes(dib[8..12].try_into().unwrap());
        assert_eq!((bi_w, bi_h), (3, 2), "DIB 头写宽度和正高度（自底向上）");
        // 先存的是最后一行（y = 1），每像素 alpha 补 255
        assert_eq!(&dib[40..44], &[1, 0, 9, 255]);
        assert_eq!(&dib[40 + 12..40 + 16], &[0, 0, 9, 255]);
    }

    #[test]
    fn png_roundtrip_keeps_size_and_colors() {
        let (px, w, h) = sample();
        let png = to_png(&px, w, h).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let (rgba, rw, rh) = png_to_rgba(&png).unwrap();
        assert_eq!((rw, rh), (w, h));
        // BGRA(0,0,9) → RGBA(9,0,0,255)：第一个像素的 B/G 都是 0
        assert_eq!(&rgba[0..4], &[9, 0, 0, 255]);
        // 第二列（G=1）能反过来证明通道没串：RGBA(9,1,0,255)
        assert_eq!(&rgba[4..8], &[9, 1, 0, 255]);
    }

    #[test]
    fn size_parsed_back_from_name() {
        assert_eq!(size_from_name("20261221_235501_1280x720.png"), (1280, 720));
        assert_eq!(size_from_name("20261221_235501_1280x720_2.png"), (1280, 720));
        assert_eq!(size_from_name("weird.png"), (0, 0));
    }
}
