// 应用图标（§11 第 6 步）：Agent 徽章用的是**应用自己的 logo**，不打包素材。
//
// 取法顺序（越靠前越准）：
//   1. **正在跑的进程**：按进程名找到真实 exe 路径 —— 装在哪、是不是商店包都不影响
//   2. 商店包：exe 在 WindowsApps 里，就往上找 `Assets\Square44x44Logo*.png`（纯图标不带底，最合适）
//   3. exe 里抽图标：`ExtractIconExW`，不行再退 `SHGetFileInfoW`
//   4. 都不行 → None，前端退字母（不会画个问号）
//
// 抽到后转成 PNG 存 `%APPDATA%\atoll\icons\<名字>-<源文件修改时间>.png`。
// 文件名带源文件修改时间，应用升级后图标自动跟着换（旧文件只是没人读了）。

use std::path::{Path, PathBuf};

/// 一个已知应用
#[derive(Clone, Debug)]
pub struct Source {
    pub app: &'static str,
    pub letter: &'static str,
    /// 进程名（小写、不带 .exe 前缀）；应用在跑就能定位到真实 exe
    pub process: Option<&'static str>,
    /// 额外进程名（Electron 子进程 / CLI 启动器等），匹配时与 process 一并尝试
    pub aliases: &'static [&'static str],
    /// 桌面型应用：上网判定只认主进程（`process`）或可见窗口，图标也只从主程序提取，
    /// 绝不因为常驻后台的 CLI / helper 进程而上岛或把徽章换成别的图标
    pub desktop: bool,
    /// 没在跑时的已知安装位置
    pub exe: Option<String>,
    /// 商店包目录（含 Assets），exe 定位不到时的兜底
    pub package_dir: Option<String>,
}

impl Source {
    /// 该应用的全部进程名匹配前缀（去重、小写）
    pub fn process_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for key in self.process.into_iter().chain(self.aliases.iter().copied()) {
            let k = key.trim().trim_end_matches(".exe").to_ascii_lowercase();
            if !k.is_empty() && !out.contains(&k) {
                out.push(k);
            }
        }
        if out.is_empty() && !self.app.is_empty() {
            out.push(self.app.to_ascii_lowercase());
        }
        out
    }

    /// 主进程名（仅 `process`，不含别名）。桌面型应用「算不算在跑」以它为准。
    pub fn main_keys(&self) -> Vec<String> {
        self.process
            .into_iter()
            .map(|k| k.trim().trim_end_matches(".exe").to_ascii_lowercase())
            .filter(|k| !k.is_empty())
            .collect()
    }

    /// 提取徽章图标时允许查看的进程名：桌面型只看主程序，CLI 型可以看别名
    pub fn icon_keys(&self) -> Vec<String> {
        if self.desktop {
            self.main_keys()
        } else {
            self.process_keys()
        }
    }
}

/// 已知应用表。加新 Agent 就在这儿加一行；全都找不到也不算错，退字母。
pub fn known() -> Vec<Source> {
    let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());

    vec![
        Source {
            app: "Antigravity",
            letter: "A",
            process: Some("antigravity"),
            aliases: &[],
            desktop: true,
            exe: Some(format!("{la}\\Programs\\antigravity\\Antigravity.exe")),
            package_dir: None,
        },
        Source {
            app: "OpenCode",
            letter: "O",
            // 主进程锁定 opencode-desktop；"opencode" 只作为「有可见窗口的终端进程」别名。
            // 绝不包含 opencode-cli：它是桌面端退出后仍常驻的 serve --service 后台服务。
            process: Some("opencode-desktop"),
            aliases: &["opencode"],
            desktop: true,
            exe: Some(format!(
                "{la}\\Programs\\ai.opencode.desktop\\opencode-desktop.exe"
            )),
            package_dir: None,
        },
        Source {
            app: "Gemini",
            letter: "G",
            process: Some("gemini"),
            aliases: &["gemini-cli"],
            desktop: true,
            exe: None,
            package_dir: Some(format!("{pf}\\WindowsApps\\Google.Gemini")),
        },
        Source {
            app: "Muse",
            letter: "M",
            process: Some("muse"),
            aliases: &[],
            desktop: true,
            exe: None,
            package_dir: Some(format!("{pf}\\WindowsApps\\Facebook.Muse_8xx8rvfyw5nnt")),
        },
        Source {
            app: "豆包",
            letter: "豆",
            process: Some("doubao"),
            aliases: &[],
            desktop: true,
            exe: Some(format!("{la}\\Doubao\\Application\\app\\Doubao.exe")),
            package_dir: None,
        },
        // ── 阶段二：状态桥接协议覆盖的编码 Agent ─────────────────────
        Source {
            app: "Claude Code",
            letter: "C",
            process: Some("claude"),
            aliases: &["claude-code"],
            desktop: false,
            exe: Some(format!("{la}\\AnthropicClaude\\claude.exe")),
            package_dir: None,
        },
        Source {
            app: "Cursor",
            letter: "R",
            process: Some("cursor"),
            aliases: &[],
            desktop: true,
            exe: Some(format!("{la}\\Programs\\cursor\\Cursor.exe")),
            package_dir: None,
        },
        Source {
            app: "Codex",
            letter: "X",
            process: Some("codex"),
            aliases: &["codex-cli"],
            desktop: false,
            exe: Some(format!("{la}\\Programs\\codex\\Codex.exe")),
            package_dir: None,
        },
        Source {
            app: "Windsurf",
            letter: "W",
            process: Some("windsurf"),
            aliases: &[],
            desktop: true,
            exe: Some(format!("{la}\\Programs\\Windsurf\\Windsurf.exe")),
            package_dir: None,
        },
        Source {
            app: "Trae",
            letter: "T",
            process: Some("trae"),
            aliases: &[],
            desktop: true,
            exe: Some(format!("{la}\\Programs\\Trae\\Trae.exe")),
            package_dir: None,
        },
        Source {
            app: "Kiro",
            letter: "K",
            process: Some("kiro"),
            aliases: &[],
            desktop: true,
            exe: Some(format!("{la}\\Programs\\Kiro\\Kiro.exe")),
            package_dir: None,
        },
    ]
}

fn cache_dir() -> PathBuf {
    crate::engine::paths::icons_dir()
}

/// 源文件版本戳：拿修改时间当版本，换了版本就换缓存文件名
fn stamp_of(p: &Path) -> u64 {
    use std::time::UNIX_EPOCH;
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn data_url_of(png_bytes: &[u8]) -> String {
    use base64::Engine;
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png_bytes)
    )
}

/// 取某个应用的图标 data URL；取不到就 None（前端退字母）
pub fn icon_data_url(src: &Source) -> Option<String> {
    // 1. 正在跑的进程：真实 exe 路径（桌面型只看主程序，绝不被 CLI / helper 换图）
    for key in src.icon_keys() {
        let Some(exe) = exe_of_running(&key) else {
            continue;
        };
        // 商店包（exe 在 WindowsApps 里）**先取包内成图**：这类 exe 自带的图标
        // 往往就是系统的「未知应用」占位图（Muse 实测抽出来是白框+蓝块），
        // 所以不能沿用桌面程序的顺序。
        if let Some(root) = package_root_of(&exe) {
            if let Some(png) = find_package_logo(&root) {
                if let Some(url) = cached_or_make(src.app, &png, || {
                    std::fs::read(&png).map_err(|e| e.to_string())
                }) {
                    return Some(url);
                }
            }
        }
        if let Some(url) = from_exe(src.app, &exe) {
            return Some(url);
        }
    }

    // 2. 没在跑：用记下来的安装位置
    if let Some(exe) = src.exe.as_deref() {
        let p = Path::new(exe);
        if p.is_file() {
            if let Some(url) = from_exe(src.app, p) {
                return Some(url);
            }
        }
    }

    // 3. 配好的商店包目录
    if let Some(dir) = src.package_dir.as_deref() {
        if let Some(png) = find_package_logo(Path::new(dir)) {
            if let Some(url) = cached_or_make(src.app, &png, || {
                std::fs::read(&png).map_err(|e| e.to_string())
            }) {
                return Some(url);
            }
        }
    }

    None
}

/// 全部已知应用 → data URL（取不到的没有这一项）。
/// 进程内缓存；但缓存里缺的条目会在下次调用时**再尝试抽取并补进去**——
/// 应用在启动之后才打开时，图标不需要重启岛也能出现。
pub fn cached_map() -> std::collections::HashMap<String, String> {
    use std::sync::{OnceLock, RwLock};
    static MAP: OnceLock<RwLock<std::collections::HashMap<String, String>>> = OnceLock::new();
    let lock = MAP.get_or_init(|| RwLock::new(std::collections::HashMap::new()));

    let sources = known();
    let missing = {
        let g = lock.read().unwrap_or_else(|e| e.into_inner());
        sources
            .iter()
            .any(|s| !s.app.is_empty() && !g.contains_key(s.app))
    };
    if missing {
        use std::sync::{Mutex, OnceLock};
        use std::time::{Duration, Instant};
        // 未抽到的图标不要每轮刷新都重扫进程表 + 抽 exe（10s 再试一次即可）
        static LAST_MISS: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
        let retry = {
            let mut last = LAST_MISS
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let due = last.map_or(true, |t| t.elapsed() >= Duration::from_secs(10));
            if due {
                *last = Some(Instant::now());
            }
            due
        };
        if retry {
            let mut made = Vec::new();
            for src in &sources {
                let already = {
                    let g = lock.read().unwrap_or_else(|e| e.into_inner());
                    g.contains_key(src.app)
                };
                if !already {
                    if let Some(url) = icon_data_url(src) {
                        made.push((src.app.to_string(), url));
                    }
                }
            }
            if !made.is_empty() {
                let mut g = lock.write().unwrap_or_else(|e| e.into_inner());
                for (k, v) in made {
                    g.insert(k, v);
                }
            }
        }
    }
    lock.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 从 exe 抽图标（带缓存）
fn from_exe(app: &str, exe: &Path) -> Option<String> {
    if !exe.is_file() {
        return None;
    }
    cached_or_make(app, exe, || extract_from_exe(exe))
}

/// exe 属于商店包的话，返回包根目录（含 Assets 的那一层）
fn package_root_of(exe: &Path) -> Option<PathBuf> {
    let mut cur = exe.parent()?;
    for _ in 0..3 {
        if cur.join("Assets").is_dir() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
    None
}

/// 按进程名前缀找正在跑的 exe（找到第一个就够）
#[cfg(windows)]
fn exe_of_running(key: &str) -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let key = key.to_ascii_lowercase();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    let mut found: Option<PathBuf> = None;

    while more && found.is_none() {
        let end = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
        let stem = name.trim_end_matches(".exe");

        if crate::engine::activate::stem_matches(stem, &key) {
            if let Ok(h) = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                )
            } {
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                if unsafe {
                    QueryFullProcessImageNameW(
                        h,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut len,
                    )
                }
                .is_ok()
                {
                    found = Some(PathBuf::from(String::from_utf16_lossy(
                        &buf[..len as usize],
                    )));
                }
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }

    unsafe {
        let _ = CloseHandle(snap);
    }
    found
}

#[cfg(not(windows))]
fn exe_of_running(_key: &str) -> Option<PathBuf> {
    None
}

/// 缓存命中就读缓存；否则跑一次 `make` 拿到 PNG 字节再写缓存
fn cached_or_make(
    app: &str,
    version_src: &Path,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Option<String> {
    let stamp = stamp_of(version_src);
    let dir = cache_dir();
    let slug = app.to_ascii_lowercase().replace(' ', "-");
    let prefix = format!("{slug}-");
    // v2 = 高清抽图（SHIL_JUMBO 256 → Lanczos 128）；旧 32px 缓存不再复用
    let target = dir.join(format!("{prefix}{stamp}-v2.png"));

    if let Ok(bytes) = std::fs::read(&target) {
        if !bytes.is_empty() {
            return Some(data_url_of(&bytes));
        }
    }

    let bytes = make().ok()?;
    if bytes.is_empty() {
        return None;
    }
    std::fs::create_dir_all(&dir).ok()?;
    let _ = std::fs::write(&target, &bytes);
    // 同一个应用旧版本戳的缓存文件没用了：清掉，别让目录越积越多
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let path = e.path();
            if path != target && name.starts_with(&prefix) && name.ends_with(".png") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Some(data_url_of(&bytes))
}

/// 商店包里的 logo：要 **unplated（不带底板）**，并且**越大越好**
/// （256 缩到 20px 才不糊；44 的默认图在灰底徽章上会发虚）。
fn find_package_logo(dir: &Path) -> Option<PathBuf> {
    let assets = dir.join("Assets");
    let entries = std::fs::read_dir(&assets).ok()?;
    let mut best: Option<(u32, PathBuf)> = None;

    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let Some(score) = logo_score(&name) else {
            continue;
        };
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, e.path()));
        }
    }

    best.map(|(_, p)| p)
}

/// 给包内候选图打分；不是 Square44x44Logo 的返回 None。
/// 规则：unplated 加分（纯图标），targetsize 越大越好，没有 targetsize 的默认图算 44。
fn logo_score(name: &str) -> Option<u32> {
    if !name.ends_with(".png") || !name.contains("square44x44logo") {
        return None;
    }
    let size = name
        .split("targetsize-")
        .nth(1)
        .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(44);
    let mut score = size;
    if name.contains("unplated") {
        score += 1000;
    }
    Some(score)
}

/* ── Windows：从 exe 抽图标 → PNG 字节 ─────────────────── */

#[cfg(windows)]
fn extract_from_exe(exe: &Path) -> Result<Vec<u8>, String> {
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let wide: Vec<u16> = exe.to_string_lossy().encode_utf16().chain([0]).collect();

    // 首选 shell 高清图标（SHIL_JUMBO 256×256，其次 SHIL_EXTRALARGE 48×48）；
    // 拿不到再退 ExtractIconExW（32×32）和 SHGetFileInfo。
    let hicon = jumbo_hicon(&wide)
        .or_else(|| extract_hicon(&wide))
        .or_else(|| shell_hicon(&wide))
        .ok_or("抽不到图标")?;

    let result = hicon_to_png(hicon);
    unsafe {
        let _ = DestroyIcon(hicon);
    }
    result
}

/// SHGetFileInfoW 取系统图标索引 → SHGetImageList(SHIL_JUMBO / SHIL_EXTRALARGE) 拿高清 HICON
#[cfg(windows)]
fn jumbo_hicon(wide: &[u16]) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Controls::IImageList;
    use windows::Win32::UI::Shell::{
        SHGetFileInfoW, SHGetImageList, SHFILEINFOW, SHGFI_SYSICONINDEX, SHIL_EXTRALARGE,
        SHIL_JUMBO,
    };

    let mut info = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX,
        )
    };
    if ok == 0 {
        return None;
    }
    for size in [SHIL_JUMBO, SHIL_EXTRALARGE] {
        let Ok(list) = (unsafe { SHGetImageList::<IImageList>(size as i32) }) else {
            continue;
        };
        let Ok(icon) = (unsafe { list.GetIcon(info.iIcon, 0x1) }) else {
            continue;
        };
        if !icon.is_invalid() {
            return Some(icon);
        }
    }
    None
}

/// shell32!ExtractIconExW：拿 exe 里第 0 个图标的 32×32 版本
#[cfg(windows)]
fn extract_hicon(wide: &[u16]) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ExtractIconExW;
    use windows::Win32::UI::WindowsAndMessaging::HICON;

    let mut large = HICON::default();
    let n = unsafe {
        ExtractIconExW(
            PCWSTR(wide.as_ptr()),
            0,
            Some(&mut large as *mut HICON),
            None,
            1,
        )
    };
    if n == 0 || large.is_invalid() {
        None
    } else {
        Some(large)
    }
}

/// SHGetFileInfoW：连 exe 里没有图标资源的情况也能给一个（shell 兜底）
#[cfg(windows)]
fn shell_hicon(wide: &[u16]) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};

    let mut info = SHFILEINFOW::default();
    let ok = unsafe {
        SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ok == 0 || info.hIcon.is_invalid() {
        None
    } else {
        Some(info.hIcon)
    }
}

/// HICON → PNG 字节（走颜色位图的 32bpp BGRA）
#[cfg(windows)]
fn hicon_to_png(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Result<Vec<u8>, String> {
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(hicon, &mut info) }.map_err(|e| format!("GetIconInfo：{e}"))?;

    let pixels = (|| -> Result<(Vec<u8>, i32, i32), String> {
        let bmp = info.hbmColor;
        if bmp.is_invalid() {
            return Err("图标没有颜色位图".into());
        }

        let mut bm = BITMAP::default();
        let got = unsafe {
            GetObjectW(
                HGDIOBJ(bmp.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut _),
            )
        };
        if got == 0 {
            return Err("GetObject 拿不到位图尺寸".into());
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());

        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // 负高度 = 从上到下，省得自己翻转
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;

        let mut buf = vec![0u8; (w * h * 4) as usize];
        let hdc = unsafe { GetDC(None) };
        let lines = unsafe {
            GetDIBits(
                hdc,
                bmp,
                0,
                h as u32,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bi,
                DIB_RGB_COLORS,
            )
        };
        unsafe { ReleaseDC(None, hdc) };
        if lines == 0 {
            return Err("GetDIBits 取不到像素".into());
        }

        // BGRA → RGBA。整张图 alpha 全 0 说明这张图标没有透明通道，补成不透明。
        let mut rgba = Vec::with_capacity(buf.len());
        for px in buf.chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        if !rgba.chunks_exact(4).any(|px| px[3] != 0) {
            for px in rgba.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }
        Ok((rgba, w, h))
    })();

    // 位图句柄要还回去（不管像素取没取到）
    unsafe {
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        }
    }

    let (rgba, w, h) = pixels?;
    // 256 的 JUMBO 图标别直接塞进 data URL：Lanczos 缩到 128×128，24/26px 与高 DPI 都干净
    let (rgba, w, h) = if w > 128 || h > 128 {
        let scale = 128.0 / w.max(h) as f64;
        let dw = ((w as f64 * scale).round() as u32).max(1);
        let dh = ((h as f64 * scale).round() as u32).max(1);
        (
            crate::engine::resample::resize_rgba(&rgba, w as u32, h as u32, dw, dh),
            dw as i32,
            dh as i32,
        )
    } else {
        (rgba, w, h)
    };
    encode_png(&rgba, w as u32, h as u32)
}

#[cfg(not(windows))]
fn extract_from_exe(_exe: &Path) -> Result<Vec<u8>, String> {
    Err("非 Windows 平台不抽图标".into())
}

/// RGBA → PNG 字节（纯内存，不落盘）
pub fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_roundtrip_2x2() {
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 0, 0, 0, 0,
        ];
        let png = encode_png(&rgba, 2, 2).expect("编码失败");
        assert_eq!(&png[1..4], b"PNG", "必须是 PNG 魔数");

        let decoder = png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader = decoder.read_info().expect("解不回来");
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).expect("读帧失败");
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(&buf[..16], &rgba[..], "像素必须一模一样");
    }

    #[test]
    fn known_table_is_consistent() {
        for s in known() {
            assert!(!s.app.is_empty());
            assert_eq!(s.letter.chars().count(), 1);
            assert!(
                s.exe.is_some() || s.package_dir.is_some(),
                "{} 没有来源",
                s.app
            );
            assert!(!s.process_keys().is_empty(), "{} 没有进程名", s.app);
        }
    }

    #[test]
    fn opencode_excludes_background_cli_from_online_and_icon_sources() {
        let all = known();
        let oc = all.iter().find(|s| s.app == "OpenCode").unwrap();
        let keys = oc.process_keys();
        assert!(keys.contains(&"opencode-desktop".to_string()));
        assert!(keys.contains(&"opencode".to_string()), "有可见窗口的 opencode 终端仍可作为别名");
        assert!(!keys.contains(&"opencode-cli".to_string()), "后台 serve --service 不能作为上岛依据");
        // 桌面型：主进程只有 opencode-desktop，图标只从它（或安装路径 exe）抽，绝不回退 CLI
        assert_eq!(oc.main_keys(), vec!["opencode-desktop".to_string()]);
        assert_eq!(oc.icon_keys(), vec!["opencode-desktop".to_string()]);
        assert!(oc.desktop);

        // "opencode" 别名按分隔符匹配也不会命中 opencode-cli
        assert!(!crate::engine::activate::stem_matches("opencode-cli.exe", "opencode"));
        assert!(crate::engine::activate::stem_matches("opencode-desktop.exe", "opencode-desktop"));

        let claude = all.iter().find(|s| s.app == "Claude Code").unwrap();
        assert!(claude.process_keys().iter().any(|k| k == "claude-code"));
        assert!(!claude.desktop, "CLI 型 Agent 多种进程名都算");
    }

    #[test]
    fn desktop_agents_lock_icon_source_to_main_process() {
        for s in known().iter().filter(|s| s.desktop) {
            let mains = s.main_keys();
            assert_eq!(mains.len(), 1, "{} 必须有且只有一个主进程名", s.app);
            assert_eq!(s.icon_keys(), mains, "{} 的图标来源只能看主进程", s.app);
        }
    }

    #[test]
    fn package_logo_prefers_big_unplated() {
        // Muse 包里的真实文件名：256 的 unplated 才是那个蓝色 M
        assert_eq!(
            logo_score("square44x44logo.targetsize-256_altform-unplated.png"),
            Some(1256)
        );
        // 默认图（不带 targetsize）当 44 算，排在 256 后面
        assert_eq!(logo_score("square44x44logo.png"), Some(44));
        // 小图就算 unplated 也比大图低（44 + 1000 < 256 + 1000）
        assert_eq!(
            logo_score("square44x44logo.targetsize-48_altform-unplated.png"),
            Some(1048)
        );
        // 不是 44 方块 logo 的一律不参与
        assert_eq!(logo_score("storelogo.png"), None);
        assert_eq!(logo_score("square150x150logo.png"), None);
    }

    /// 真机用：`cargo test -- --ignored icons_smoke --nocapture` 看本机抽到几个
    #[test]
    #[ignore]
    fn icons_smoke() {
        let mut hit = 0;
        for s in known() {
            let got = icon_data_url(&s);
            println!(
                "{} → {}",
                s.app,
                got.as_ref()
                    .map(|u| format!("{} 字节 data URL", u.len()))
                    .unwrap_or_else(|| "没抽到（退字母）".into())
            );
            if got.is_some() {
                hit += 1;
            }
        }
        println!("命中 {hit} 个");
    }
}

