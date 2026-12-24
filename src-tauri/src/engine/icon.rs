// 应用图标（§11 第 6 步）：Agent 徽章用的是**应用自己的 logo**，不打包素材。
//
// v2 通用解析管线（消灭 `known()` 垄断；`known()` 只是内置模板表）：
//   1. **显式图标**：`icon_path` / `icon_data_url`（用户在设置页换的图）→ `custom`
//   2. **UWP 包**：exe 在 WindowsApps 里 → 向上找 `AppxManifest.xml`，解析 `<Logo>` 与
//      `uap:VisualElements` 的 `Square44x44Logo` / `Square150x150Logo` → `uwp_assets`
//   3. **package_family 通配扫描** `%LOCALAPPDATA%\Packages\`（**禁止**遍历无权限的
//      `C:\Program Files\WindowsApps` 根目录）→ `package_scan`
//   4. **运行中主进程 exe**：优先「拥有可见窗口的 PID」，避开 Electron 渲染子进程 / helper
//      → `exe_jumbo`（JUMBO / EXTRALARGE）或 `exe_shell`（ExtractIconEx / SHGetFileInfo 兜底）
//   5. **pid 直抽**：`QueryFullProcessImageNameW` 拿到 exe 再抽
//   6. 都不行 → `None`，前端退字母 + `brand_color`（不画问号）
//
// 抽图质量：`alpha > 16` 包围盒自动裁剪；有效内容宽高 < 画布 60% 或偏一角时，裁出后按
// 84% 安全占比居中绘制到 128×128，再 Lanczos 缩放。缓存文件 `<slug>-<stamp>-v3.png`，
// `rev`（源文件 mtime + 管线版本 + 尺寸）参与前端热更新；索引 key 统一小写、大小写不敏感。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/* ── 旧兼容：已知应用表（v1 API 保留，测试依赖）────────────────────────────── */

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
    ///
    /// v3 起图标请求统一走 `IconRequest`（由调用方给全 process_keys / exe / package_family），
    /// 这个旧表辅助函数保留给仍按 `known()` 逐条装配的调用方，故标 dead_code。
    #[allow(dead_code)]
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

/* ── v2 契约：请求 / 结果 / 入口 ────────────────────────────────────────── */

/// 一次图标解析请求（契约 §2.4）。
#[derive(Clone, Debug, Default)]
pub struct IconRequest {
    pub app: String,
    /// 进程名匹配前缀（小写、无 .exe）
    pub process_keys: Vec<String>,
    /// 桌面型应用：抽图只认主进程，不去看别名 / 渲染子进程。
    /// 当前管线已由调用方把主进程放在 `process_keys` 首位，故这里只作语义留痕。
    #[allow(dead_code)]
    pub desktop: bool,
    /// 已知 exe 路径（支持 `%VAR%` 展开）
    pub exe: Option<String>,
    /// 商店包族名，支持 `*` 通配（如 `Facebook.Muse_*`）
    pub package_family: Option<String>,
    /// 显式本地图标路径（png/ico/svg/jpg，支持 `%VAR%`）
    pub icon_path: Option<String>,
    /// 显式 `data:image/...;base64,...`
    pub icon_data_url: Option<String>,
    /// 已知 PID（动态 Agent 追图）
    pub pid: Option<u32>,
}

/// 一次图标解析结果。
#[derive(Clone, Debug)]
pub struct IconResult {
    pub data_url: String,
    /// `"custom" | "uwp_assets" | "package_scan" | "exe_jumbo" | "exe_shell"`
    pub source: &'static str,
    /// 缓存版本哈希（源文件 mtime + 管线版本 + 尺寸），前端据此热更新
    pub rev: String,
}

/// 管线版本号：抽图质量管线变了就 +1，旧尺寸 / 旧裁剪的缓存不再复用
const PIPELINE_VERSION: &str = "v3";
/// 徽章最终画布边长（24/26px 与高 DPI 下都干净）
const ICON_SIZE: u32 = 128;

/// data URL 允许的图像 MIME 白名单（仅 png / jpeg / webp）。
const DATA_URL_MAX_BYTES: usize = 256 * 1024; // 256 KiB：防前端塞超大 base64 撑爆内存

/// 校验显式图标 data URL：仅放行 `data:image/(png|jpeg|webp);base64,...`，
/// 限 256 KiB，校验严格 base64 字符集。合法时返回去首尾空白后的 URL。
fn validate_icon_data_url(raw: &str) -> Option<&str> {
    let s = raw.trim();
    if s.is_empty() || s.len() > DATA_URL_MAX_BYTES {
        return None;
    }
    // 严格要求以 data:image/ 开头（天然排除 UNC `\\` / 协议相对 `//` / 非法协议）；
    // 不对整串禁 `//`，因为合法 base64 字节（如连续 0xFF）中会自然出现 `//`。
    let rest = s.strip_prefix("data:image/")?;
    let (mime, b64) = rest.split_once(";base64,")?;
    let mime = mime.to_ascii_lowercase();
    if !matches!(mime.as_str(), "png" | "jpeg" | "webp") {
        return None;
    }
    if b64.is_empty() {
        return None;
    }
    if !b64
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
    {
        return None;
    }
    Some(s)
}

/// 同步真抽（可慢）：按管线顺序逐级尝试，全部失败返回 `None`。
pub fn resolve(req: &IconRequest) -> Option<IconResult> {
    // 1. 显式 data URL 直接用，不再落盘缓存；白名单 / 尺寸 / 协议校验不过则回落后续管线
    if let Some(url) = req.icon_data_url.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Some(ok) = validate_icon_data_url(url) {
            return Some(IconResult {
                rev: rev_of(ok.as_bytes()),
                data_url: ok.to_string(),
                source: "custom",
            });
        }
    }

    // 2. 显式本地路径（png 解码裁剪；ico/jpg 走 shell；svg 无栅格化依赖，退 None）
    if let Some(raw) = req.icon_path.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Some(result) = from_icon_path(raw) {
            return Some(result);
        }
    }

    // 3. 定位 exe 候选：pid 直抽 > 运行中主进程 > 记录的安装路径
    let exe = req
        .pid
        .and_then(exe_of_pid)
        .or_else(|| exe_of_running_keys(&req.process_keys))
        .or_else(|| {
            req.exe
                .as_deref()
                .map(expand_env_path)
                .filter(|p| {
                    let t = p.trim();
                    !t.is_empty() && !t.starts_with("\\\\") && !t.starts_with("//") && Path::new(t).is_file()
                })
                .map(PathBuf::from)
        });

    if let Some(exe) = exe {
        // 商店包：exe 在 WindowsApps 里 → 先取包内成图。这类 exe 自带图标往往是系统的
        // 「未知应用」占位图（Muse 实测抽出来是白框+蓝块），所以不能沿用桌面程序的顺序。
        if let Some(root) = package_root_of(&exe) {
            // 清单登记的 logo（含 Assets 之外、150x150 版本）优先于扫 Assets 目录
            if let Some(result) = manifest_logo(&root, req.app.trim()) {
                return Some(result);
            }
            if let Some(png) = find_package_logo(&root) {
                if let Some(result) = cached_source(req.app.trim(), &png, "uwp_assets", || {
                    process_logo(&png, "uwp_assets")
                }) {
                    return Some(result);
                }
            }
        }
        // 4. 从 exe 抽图标（JUMBO → ExtractIconEx → shell 兜底）
        if let Some(result) = cached_exe(req.app.trim(), &exe) {
            return Some(result);
        }
    }

    // 5. package_family 通配扫描 LOCALAPPDATA\Packages（不碰 Program Files\WindowsApps 根目录）
    if let Some(family) = req.package_family.as_deref().filter(|s| !s.trim().is_empty()) {
        if let Some(result) = scan_package_family(family, req.app.trim()) {
            return Some(result);
        }
    }

    None
}

/// 进程内图标缓存（key 统一小写）；`invalidate` 与 `resolve_cached` 共用同一份。
static CACHE: std::sync::OnceLock<std::sync::RwLock<HashMap<String, IconResult>>> =
    std::sync::OnceLock::new();
/// 未抽到条目的上次重试时刻：10s 内不重扫进程表 + 抽 exe。
static LAST_MISS: std::sync::OnceLock<std::sync::Mutex<Option<std::time::Instant>>> =
    std::sync::OnceLock::new();

/// 只读内存缓存，**绝不触发抽图**。
///
/// 给 2.5s 轮询的 `agents::fetch()` 用：抽图（shell / jumbo / PNG 解码 + Lanczos）
/// 可能几十上百毫秒，绝不能占用模块取数线程的预算。未命中时配合 `warm()` 后台补抽，
/// 前端凭 `icon_rev` 变化做热更新，徽章会在下一拍自动换上。
pub fn peek_cached(app: &str) -> Option<IconResult> {
    let key = app.trim().to_ascii_lowercase();
    let lock = CACHE.get()?;
    lock.read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned()
}

/// 后台预热：缓存未命中时起一个一次性线程抽图并写回缓存。
///
/// 同一 app 同时只允许一个在飞线程，避免每 2.5s 刷一堆线程；抽不到也只记 miss，
/// 由 `resolve_cached` 的 10s 节流兜底重试。
pub fn warm(req: IconRequest) {
    use std::collections::HashSet;
    use std::sync::Mutex;

    static INFLIGHT: std::sync::OnceLock<Mutex<HashSet<String>>> = std::sync::OnceLock::new();

    let key = req.app.trim().to_ascii_lowercase();
    if peek_cached(&key).is_some() {
        return;
    }
    let set = INFLIGHT.get_or_init(|| Mutex::new(HashSet::new()));
    {
        let mut g = set.lock().unwrap_or_else(|e| e.into_inner());
        if !g.insert(key.clone()) {
            return;
        }
    }
    let key_for_thread = key.clone();
    let spawned = std::thread::Builder::new()
        .name("atoll-icon-warm".into())
        .spawn(move || {
            let _ = resolve_cached(&req);
            if let Some(s) = INFLIGHT.get() {
                if let Ok(mut g) = s.lock() {
                    g.remove(&key_for_thread);
                }
            }
        });
    if spawned.is_err() {
        // 线程起不来也不能让在飞标记永久卡住
        if let Some(s) = INFLIGHT.get() {
            if let Ok(mut g) = s.lock() {
                g.remove(&key);
            }
        }
    }
}

/// 进程内缓存；缺失项 10s 后台重试（应用在启动之后才打开时，图标不用重启岛也能出现）。
pub fn resolve_cached(req: &IconRequest) -> Option<IconResult> {
    use std::sync::{Mutex, RwLock};
    use std::time::{Duration, Instant};

    let key = req.app.trim().to_ascii_lowercase();
    let lock = CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Some(r) = lock.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Some(r.clone());
    }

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
    if !retry {
        return None;
    }

    let result = resolve(req)?;
    lock.write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, result.clone());
    Some(result)
}

/// 清内存缓存 + 删磁盘缓存，强制下次重抽（设置页「重新抽图」用）。
pub fn invalidate(app: &str) {
    let key = app.trim().to_ascii_lowercase();
    if let Some(lock) = CACHE.get() {
        lock.write().unwrap_or_else(|e| e.into_inner()).remove(&key);
    }
    // 磁盘缓存：slug 前缀匹配，清掉这个应用旧版本戳的所有 png
    let slug = slug_of(app);
    let dir = cache_dir();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&slug) && name.ends_with(".png") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// 取某个旧 Source 的图标 data URL；取不到就 `None`（前端退字母）。v1 兼容入口。
///
/// v3 的行装配已改走 `resolve_cached(&IconRequest)`，这里只留给仍按旧表取图的调用方。
#[allow(dead_code)]
pub fn icon_data_url(src: &Source) -> Option<String> {
    let req = request_from_source(src);
    if let Some(r) = resolve(&req) {
        return Some(r.data_url);
    }
    // 旧兼容：配好的商店包目录（绝对路径）——新管线按包族名扫 LOCALAPPDATA\Packages，
    // 这里保留老的绝对目录兜底，避免老配置突然掉图。
    if let Some(dir) = src.package_dir.as_deref() {
        if let Some(png) = find_package_logo(Path::new(dir)) {
            return cached_source(src.app, &png, "package_scan", || {
                process_logo(&png, "package_scan")
            })
            .map(|r| r.data_url);
        }
    }
    None
}

/// 全部已知应用 → data URL（取不到的没有这一项）。旧 API，key 统一小写。
pub fn cached_map() -> HashMap<String, String> {
    let mut out = HashMap::new();
    for src in &known() {
        if let Some(r) = resolve_cached(&request_from_source(src)) {
            // 契约：索引 key 统一小写；同时写原大小写键，兼容尚未改造的旧调用方
            out.insert(src.app.to_ascii_lowercase(), r.data_url.clone());
            out.insert(src.app.to_string(), r.data_url);
        }
    }
    out
}

/// 把旧 `Source` 折成 v2 请求（旧表 → 新管线的适配层）。
///
/// `pub`：`agents` 模块对「旧版内置 Coding Agent」仍然按 `icon::known()` 逐条装配
/// 行数据，需要用同一套折算规则喂给新管线，避免两处各写一份导致图标来源漂移。
pub fn request_from_source(src: &Source) -> IconRequest {
    // 旧 package_dir 是绝对目录（…\WindowsApps\<包族名>），取basename 当 family 兜底
    let family = src
        .package_dir
        .as_deref()
        .and_then(|d| d.rsplit('\\').next())
        .map(str::to_string);
    IconRequest {
        app: src.app.to_string(),
        process_keys: src.process_keys(),
        desktop: src.desktop,
        exe: src.exe.clone(),
        package_family: family,
        icon_path: None,
        icon_data_url: None,
        pid: None,
    }
}

/* ── 颜色：按名字哈希生成低饱和度高级色 ──────────────────────────────────── */

/// 外部配置了 `#RRGGBB` 就用配置值；否则按 app 名哈希出一个低饱和度、中高明度的高级色。
/// 同一名 → 同一色（稳定，不随随机数变）。
pub fn brand_color_for(app: &str, configured: Option<&str>) -> String {
    if let Some(c) = configured.map(str::trim).filter(|s| is_hex_color(s)) {
        return c.to_ascii_lowercase();
    }
    // FNV-1a 64：纯整数哈希，不依赖随机源，跨进程结果一致
    let mut hash: u64 = 1469598103934665603;
    for b in app.trim().to_ascii_lowercase().bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    let hue = (hash % 360) as f64;
    // 饱和度 42%–59%、明度 55%–66%：避开高饱和刺眼色和纯黑纯白
    let sat = 0.42 + ((hash >> 8) % 18) as f64 / 100.0;
    let light = 0.55 + ((hash >> 16) % 12) as f64 / 100.0;
    hsl_to_hex(hue, sat, light)
}

/// 校验 `#RRGGBB`（大小写均可）。
fn is_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7
        && b[0] == b'#'
        && b[1..].iter().all(|c| c.is_ascii_hexdigit())
}

/// HSL(0–360, 0–1, 0–1) → `#RRGGBB`
fn hsl_to_hex(hue: f64, sat: f64, light: f64) -> String {
    let c = (1.0 - (2.0 * light - 1.0).abs()) * sat;
    let hp = hue / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = light - c / 2.0;
    let ch = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", ch(r), ch(g), ch(b))
}

/* ── 缓存 / 版本戳 / 文件路径 ────────────────────────────────────────────── */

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

/// 缓存文件名 slug：小写、空格转连字符
fn slug_of(app: &str) -> String {
    app.trim().to_ascii_lowercase().replace(' ', "-")
}

/// rev：源文件 mtime + 管线版本 + 画布尺寸 的 sha256 前 8 位；前端据此判断是否热更新。
fn rev_of(key: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(key);
    let digest = h.finalize();
    digest[..4]
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

/// 缓存命中就读缓存；否则跑一次 `make` 拿到 PNG 字节再写缓存。
/// `make` 同时回传图标来源（jumbo / shell），用于前端展示与诊断。
fn cached_source(
    app: &str,
    version_src: &Path,
    default_source: &'static str,
    make: impl FnOnce() -> Result<(Vec<u8>, &'static str), String>,
) -> Option<IconResult> {
    let stamp = stamp_of(version_src);
    let rev = rev_of(format!("{stamp}|{PIPELINE_VERSION}|{ICON_SIZE}").as_bytes());
    let dir = cache_dir();
    let slug_source = if app.trim().is_empty() {
        version_src.file_name()?.to_string_lossy().into_owned()
    } else {
        app.trim().to_string()
    };
    let slug = slug_of(&slug_source);
    // v3 = 包围盒裁剪 + 84% 安全占比；旧 v2 / v1 缓存不复用
    let target = dir.join(format!("{slug}-{stamp}-{PIPELINE_VERSION}.png"));

    let (bytes, source) = if let Ok(b) = std::fs::read(&target) {
        if b.is_empty() {
            return None;
        }
        (b, default_source)
    } else {
        let (made, source) = make().ok()?;
        if made.is_empty() {
            return None;
        }
        std::fs::create_dir_all(&dir).ok()?;
        let _ = std::fs::write(&target, &made);
        // 同一个应用旧版本戳的缓存文件没用了：清掉，别让目录越积越多
        prune_old_slug(&dir, &slug, &target);
        (made, source)
    };
    Some(IconResult {
        data_url: data_url_of(&bytes),
        source,
        rev,
    })
}

/// 清掉同 slug 下除 `keep` 之外的旧 png 缓存。
fn prune_old_slug(dir: &Path, slug: &str, keep: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.path() != keep && name.starts_with(slug) && name.ends_with(".png") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/* ── 本地图标路径 ────────────────────────────────────────────────────────── */

fn from_icon_path(raw: &str) -> Option<IconResult> {
    let expanded = expand_env_path(raw);
    let trimmed = expanded.trim();
    // 拒绝 UNC 网络路径（`\\server\share` 与协议相对 `//server/share`），防路径穿越到网络位置
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return None;
    }
    let p = Path::new(&expanded);
    if !p.is_file() {
        return None;
    }
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => {
            let bytes = std::fs::read(p).ok()?;
            cached_source("", p, "custom", move || {
                process_png_bytes(&bytes).map(|b| (b, "custom"))
            })
        }
        // ico / jpg：走 shell 图标通道（仓库不带图像栅格化库）
        "ico" | "jpg" | "jpeg" => {
            cached_source("", p, "custom", || extract_from_exe(p))
        }
        // svg：当前没有栅格化依赖；显式 svg 路径在前端退字母，这里不报错、不造占位图
        _ => None,
    }
}

/* ── 商店包：清单解析 + Assets 打分 ───────────────────────────────────────── */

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

/// 解析包根目录下的 `AppxManifest.xml`，取清单登记的 logo 候选图（`<Logo>` 与
/// `Square44x44Logo` / `Square150x150Logo`）。清单是 XML 但仓库不引入 xml crate；
/// 这里按属性名 / 元素名做轻量文本解析——包清单结构稳定，路径相对包根，不追求通用校验。
fn manifest_logo(root: &Path, app: &str) -> Option<IconResult> {
    let manifest = root.join("AppxManifest.xml");
    let text = std::fs::read_to_string(&manifest).ok()?;
    let mut best: Option<(u32, PathBuf)> = None;
    for rel in manifest_paths(&text) {
        let p = root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if !p.is_file() {
            continue;
        }
        // 44x44 按大小 / unplated 打分；清单里其它规格（150x150、StoreLogo）默认 44 参与
        let score = logo_score(&p.file_name()?.to_string_lossy()).unwrap_or(44);
        if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
            best = Some((score, p));
        }
    }
    let (_, png) = best?;
    cached_source(app, &png, "uwp_assets", || process_logo(&png, "uwp_assets"))
}

/// 从清单文本里抽出候选 logo 相对路径（斜杠归一化）。
fn manifest_paths(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(element_text(text, "logo"));
    for attr in ["Square44x44Logo", "Square150x150Logo"] {
        out.extend(attr_values(text, attr));
    }
    out.dedup();
    out
}

/// 取某个 XML 属性的值（属性名忽略大小写；引号包裹）。
fn attr_values(text: &str, name: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(pos) = lower[from..].find(&needle) {
        let start = from + pos;
        let after = start + needle.len();
        let rest = &text[after..];
        if let Some(eq) = rest.find('=') {
            let rest2 = &rest[eq + 1..];
            if let Some(q) = rest2.find('"') {
                let val = &rest2[q + 1..];
                if let Some(end) = val.find('"') {
                    let v = val[..end].replace('\\', "/");
                    if !v.is_empty() {
                        out.push(v);
                    }
                }
            }
        }
        from = after;
    }
    out
}

/// 取某个元素的文本内容（标签名忽略大小写；嵌套同名元素不支持，包清单用不到）。
fn element_text(text: &str, tag: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(o) = lower[from..].find(&open) {
        let os = from + o;
        match lower[os + open.len()..].find(&close) {
            Some(c) => {
                let cs = os + open.len() + c;
                let v = text[os + open.len()..cs].trim().replace('\\', "/");
                if !v.is_empty() {
                    out.push(v);
                }
                from = cs + close.len();
            }
            None => break,
        }
    }
    out
}

/// package_family 通配扫描 `%LOCALAPPDATA%\Packages\`：目录名即包族名，`*` 单段通配。
fn scan_package_family(family: &str, app: &str) -> Option<IconResult> {
    let base = std::env::var("LOCALAPPDATA").ok()?;
    let pkgs = Path::new(&base).join("Packages");
    let entries = std::fs::read_dir(&pkgs).ok()?;
    let mut chosen: Option<PathBuf> = None;
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if wildcard_match(family, &name) {
            chosen = Some(dir);
            break;
        }
    }
    let dir = chosen?;
    // 先清单登记的 logo，再扫 Assets 目录（与 UWP 包定位一致）
    if let Some(r) = manifest_logo(&dir, app) {
        return Some(r);
    }
    let png = find_package_logo(&dir)?;
    cached_source(app, &png, "package_scan", || process_logo(&png, "package_scan"))
}

/// 通配匹配：`*` 匹配任意段；忽略大小写。`*` 不出现时整名相等。
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    let t = text.to_ascii_lowercase();
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == t;
    }
    let mut rest = t.as_str();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            if !rest.starts_with(part) {
                return false;
            }
            rest = &rest[part.len()..];
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else if let Some(pos) = rest.find(part) {
            rest = &rest[pos + part.len()..];
        } else {
            return false;
        }
    }
    true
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

/* ── 进程定位：运行中主进程 / pid 直抽 ────────────────────────────────────── */

/// 按进程名前缀找正在跑的 exe：优先「拥有可见窗口的 PID」，避开 Electron 渲染子进程 / helper。
#[cfg(windows)]
fn exe_of_running_keys(keys: &[String]) -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
    };

    if keys.is_empty() {
        return None;
    }

    // 进程快照：(pid, 小写 exe 文件名)
    let mut procs: Vec<(u32, String)> = Vec::new();
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut more = unsafe { Process32FirstW(snap, &mut entry) }.is_ok();
    while more {
        let end = entry
            .szExeFile
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
        procs.push((entry.th32ProcessID, name));
        more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
    }
    unsafe {
        let _ = CloseHandle(snap);
    }

    // 整名相等 / key + 分隔符前缀；helper / 渲染子进程由 stem_matches 排除
    let matched: Vec<(u32, String)> = procs
        .into_iter()
        .filter(|(_, name)| keys.iter().any(|k| crate::engine::activate::stem_matches(name, k)))
        .collect();
    if matched.is_empty() {
        return None;
    }

    // 一次 EnumWindows 收集「拥有可见窗口的 PID」；图标优先从这类 PID 抽，
    // 免得抽到 Electron 后台渲染进程 / crashpad 之类的占位图。
    let mut window_pids: Vec<u32> = Vec::new();
    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let s = &mut *(lparam.0 as *mut Vec<u32>);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if !s.contains(&pid) {
            s.push(pid);
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut window_pids as *mut _ as isize));
    }

    let target = matched
        .iter()
        .find(|(pid, _)| window_pids.contains(pid))
        .or_else(|| matched.first())
        .map(|(pid, _)| *pid)?;

    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, target) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(h);
    }
    ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

#[cfg(not(windows))]
fn exe_of_running_keys(_keys: &[String]) -> Option<PathBuf> {
    None
}

/// 按 PID 直抽 exe 路径（`QueryFullProcessImageNameW`）：动态 Agent 追图用。
#[cfg(windows)]
fn exe_of_pid(pid: u32) -> Option<PathBuf> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(h);
    }
    ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

#[cfg(not(windows))]
fn exe_of_pid(_pid: u32) -> Option<PathBuf> {
    None
}

/// 展开路径里的 `%VAR%`（与适配器模块的 `expand_env_path` 同义，这里自包含一份，避免跨模块依赖）。
fn expand_env_path(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
        if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
            s = format!("{home}\\{rest}");
        }
    }
    for var in ["LOCALAPPDATA", "APPDATA", "USERPROFILE", "TEMP"] {
        let token = format!("%{var}%");
        if s.to_ascii_uppercase().contains(&token) {
            if let Ok(val) = std::env::var(var) {
                let upper = s.to_ascii_uppercase();
                if let Some(idx) = upper.find(&token) {
                    s.replace_range(idx..idx + token.len(), &val);
                }
            }
        }
    }
    s
}

/* ── 从 exe 抽图标 → PNG 字节 ─────────────────────────────────────────────── */

#[cfg(windows)]
fn extract_from_exe(exe: &Path) -> Result<(Vec<u8>, &'static str), String> {
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let wide: Vec<u16> = exe.to_string_lossy().encode_utf16().chain([0]).collect();

    // 首选 shell 高清图标（SHIL_JUMBO 256×256，其次 SHIL_EXTRALARGE 48×48）；
    // 拿不到再退 ExtractIconExW（32×32）和 SHGetFileInfo。来源标签随通道一起回传。
    let (hicon, source) = jumbo_hicon(&wide)
        .map(|h| (h, "exe_jumbo"))
        .or_else(|| extract_hicon(&wide).map(|h| (h, "exe_shell")))
        .or_else(|| shell_hicon(&wide).map(|h| (h, "exe_shell")))
        .ok_or("抽不到图标")?;

    let result = hicon_to_png(hicon);
    unsafe {
        let _ = DestroyIcon(hicon);
    }
    result.map(|b| (b, source))
}

/// exe 走缓存抽取；来源标签以 exe 抽取通道为准（jumbo / shell）。
fn cached_exe(app: &str, exe: &Path) -> Option<IconResult> {
    cached_source(app, exe, "exe_jumbo", || extract_from_exe(exe))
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

/// GDI 位图 RAII 守卫：离开作用域（含 early return / panic 路径）时自动 DeleteObject。
#[cfg(windows)]
struct BmpGuard(windows::Win32::Graphics::Gdi::HGDIOBJ, bool);

#[cfg(windows)]
impl Drop for BmpGuard {
    fn drop(&mut self) {
        if self.1 {
            use windows::Win32::Graphics::Gdi::DeleteObject;
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
}

/// 屏幕 DC RAII 守卫：取像素结束后自动 ReleaseDC。
#[cfg(windows)]
struct DcGuard(windows::Win32::Graphics::Gdi::HDC);

#[cfg(windows)]
impl Drop for DcGuard {
    fn drop(&mut self) {
        use windows::Win32::Graphics::Gdi::ReleaseDC;
        unsafe {
            let _ = ReleaseDC(None, self.0);
        }
    }
}

/// HICON → PNG 字节（走颜色位图的 32bpp BGRA；内含包围盒裁剪 + 居中归一化）
#[cfg(windows)]
fn hicon_to_png(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Result<Vec<u8>, String> {
    use windows::Win32::Graphics::Gdi::{
        GetDC, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    let mut info = ICONINFO::default();
    unsafe { GetIconInfo(hicon, &mut info) }.map_err(|e| format!("GetIconInfo：{e}"))?;

    // 两个位图句柄都交给 RAII 守卫：后续任一分支 early return 也不会泄漏
    let color = BmpGuard(HGDIOBJ(info.hbmColor.0), !info.hbmColor.is_invalid());
    let mask = BmpGuard(HGDIOBJ(info.hbmMask.0), !info.hbmMask.is_invalid());

    let pixels = (|| -> Result<(Vec<u8>, i32, i32), String> {
        if color.0.is_invalid() {
            return Err("图标没有颜色位图".into());
        }

        let mut bm = BITMAP::default();
        let got = unsafe {
            GetObjectW(
                color.0,
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut _),
            )
        };
        if got == 0 {
            return Err("GetObject 拿不到位图尺寸".into());
        }
        let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
        if w <= 0 || h <= 0 || w > MAX_ICON_DIM as i32 || h > MAX_ICON_DIM as i32 {
            return Err(format!("图标位图尺寸非法（{w}×{h}）"));
        }
        let pixel_bytes = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| "图标像素字节数溢出".to_string())?;

        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // 负高度 = 从上到下，省得自己翻转
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;

        let mut buf = vec![0u8; pixel_bytes];
        let hdc = unsafe { GetDC(None) };
        if hdc.is_invalid() {
            return Err("GetDC 取不到屏幕 DC".into());
        }
        let _dc = DcGuard(hdc);
        let lines = unsafe {
            GetDIBits(
                hdc,
                info.hbmColor,
                0,
                h as u32,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bi,
                DIB_RGB_COLORS,
            )
        };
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

    // 守卫在函数返回时自动释放 color / mask 位图；这里显式 drop 让顺序可读
    drop(color);
    drop(mask);

    let (rgba, w, h) = pixels?;
    // 包围盒裁剪 + 84% 安全占比居中归一化到 128×128（Lanczos 在 crop_and_fit 内完成）
    let (out, ow, oh) = crop_and_fit(&rgba, w as u32, h as u32);
    encode_png(&out, ow, oh)
}

#[cfg(not(windows))]
fn extract_from_exe(_exe: &Path) -> Result<(Vec<u8>, &'static str), String> {
    Err("非 Windows 平台不抽图标".into())
}

/* ── 图像质量：Alpha 包围盒裁剪 + 居中归一化 ───────────────────────────────── */

/// 读包内 logo 文件 → 解码裁剪 → 回传字节与来源标签（供 `cached_source` 闭包使用）。
fn process_logo(png: &Path, source: &'static str) -> Result<(Vec<u8>, &'static str), String> {
    let bytes = std::fs::read(png).map_err(|e| e.to_string())?;
    process_png_bytes(&bytes).map(|b| (b, source))
}

/// 图标位图最大边长（0 或超限直接拒绝，防异常尺寸 / 整数溢出打爆内存）。
const MAX_ICON_DIM: u32 = 4096;

/// 校验图标位图尺寸：必须在 1..=MAX_ICON_DIM 之间。
fn validate_dimensions(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 || w > MAX_ICON_DIM || h > MAX_ICON_DIM {
        return Err(format!("图标分辨率非法（{w}×{h}）：必须在 1..={MAX_ICON_DIM} 之间"));
    }
    Ok(())
}

/// 解码 PNG 字节 → 8-bit RGBA（4 通道）。
///
/// 非 RGBA 输入（24-bit RGB、灰度、灰度 Alpha、调色板）经 EXPAND 变换后按 color type
/// 显式展开成 4 通道；字节数一律 `checked_mul`，不假设 `buf.len() >= w*h*4`。
fn decode_png_to_rgba(raw: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    use png::Transformations;

    let mut decoder = png::Decoder::new(std::io::Cursor::new(raw));
    // EXPAND：调色板 / 灰度 / 低位深展开到 8-bit RGB(A)；STRIP_16：16-bit 压到 8-bit。
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;

    let (width, height) = {
        let info = reader.info();
        validate_dimensions(info.width, info.height)?;
        (info.width, info.height)
    };

    let mut buf = vec![0u8; reader.output_buffer_size()];
    reader.next_frame(&mut buf).map_err(|e| e.to_string())?;

    let channels = match reader.output_color_type().0 {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return Err("不支持的调色板 PNG".into()),
    };
    let pixel_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(channels as usize))
        .ok_or_else(|| "图标像素字节数溢出".to_string())?;
    if buf.len() < pixel_bytes {
        return Err("图标像素字节不足，PNG 帧被截断".into());
    }
    let src = &buf[..pixel_bytes];

    let rgba = match reader.output_color_type().0 {
        png::ColorType::Rgba => src.to_vec(),
        png::ColorType::Rgb => {
            let mut v = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for p in src.chunks_exact(3) {
                v.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
            v
        }
        png::ColorType::GrayscaleAlpha => {
            let mut v = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for p in src.chunks_exact(2) {
                v.extend_from_slice(&[p[0], p[0], p[0], p[1]]);
            }
            v
        }
        png::ColorType::Grayscale => {
            let mut v = Vec::with_capacity((width as usize) * (height as usize) * 4);
            for &g in src {
                v.extend_from_slice(&[g, g, g, 255]);
            }
            v
        }
        png::ColorType::Indexed => unreachable!(),
    };
    Ok((rgba, width, height))
}

/// 解码 PNG 字节 → RGBA，走包围盒裁剪 + 居中归一化 → 重新编码。
fn process_png_bytes(raw: &[u8]) -> Result<Vec<u8>, String> {
    let (rgba, w, h) = decode_png_to_rgba(raw)?;
    let (out, w, h) = crop_and_fit(&rgba, w, h);
    encode_png(&out, w, h)
}

/// Alpha 包围盒：`alpha > 16` 的像素才算有效内容；返回 `(x0, y0, x1, y1)`（右/下开区间）。
fn alpha_bbox(rgba: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (w as usize, h as usize);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
    let mut found = false;
    for y in 0..h {
        for x in 0..w {
            let a = rgba[(y * w + x) * 4 + 3];
            if a > 16 {
                found = true;
                if x < x0 {
                    x0 = x;
                }
                if x > x1 {
                    x1 = x;
                }
                if y < y0 {
                    y0 = y;
                }
                if y > y1 {
                    y1 = y;
                }
            }
        }
    }
    found.then(|| (x0 as u32, y0 as u32, (x1 + 1) as u32, (y1 + 1) as u32))
}

/// 包围盒裁剪 + 居中归一化：
/// - 有效内容宽/高 < 画布 60%，或包围盒中心明显偏到一角 → 裁出有效区域；
/// - 裁出的内容按 84% 安全占比缩放到盒子内，居中贴到 128×128 透明画布；
/// - 内容本来就铺满画布 → 直接等比缩到 128 以内（旧行为）。
fn crop_and_fit(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let Some((x0, y0, x1, y1)) = alpha_bbox(rgba, w, h) else {
        // 全透明：返回一张空的 128×128 画布，前端退字母
        return (vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize], ICON_SIZE, ICON_SIZE);
    };
    let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    let (w, h) = (w as usize, h as usize);
    let cw = x1 - x0;
    let ch = y1 - y0;

    // 是否偏一角：包围盒中心落在画布中间 30% 带状区域之外
    let cx = (x0 + x1) as f64 / 2.0;
    let cy = (y0 + y1) as f64 / 2.0;
    let corner = cx < w as f64 * 0.35 || cx > w as f64 * 0.65
        || cy < h as f64 * 0.35
        || cy > h as f64 * 0.65;
    let need_crop = cw < (w as f64 * 0.60) as usize || ch < (h as f64 * 0.60) as usize || corner;

    let (cropped, sw, sh) = if need_crop {
        let mut c = Vec::with_capacity(cw * ch * 4);
        for y in y0..y1 {
            let row = &rgba[(y * w + x0) * 4..(y * w + x1) * 4];
            c.extend_from_slice(row);
        }
        (c, cw, ch)
    } else {
        (rgba.to_vec(), w, h)
    };

    // 裁剪过的内容按 84% 安全占比；铺满画布的内容直接收到 128 边长内
    let box_side = if need_crop {
        (ICON_SIZE as f64 * 0.84).floor() as usize
    } else {
        ICON_SIZE as usize
    };
    let scale = box_side as f64 / sw.max(sh) as f64;
    let dw = ((sw as f64 * scale).round() as u32).max(1);
    let dh = ((sh as f64 * scale).round() as u32).max(1);
    let scaled = crate::engine::resample::resize_rgba(&cropped, sw as u32, sh as u32, dw, dh);

    let mut out = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
    let dw = dw as usize;
    let dh = dh as usize;
    let ox = (ICON_SIZE as usize - dw) / 2;
    let oy = (ICON_SIZE as usize - dh) / 2;
    for y in 0..dh {
        let dst = ((oy + y) * ICON_SIZE as usize + ox) * 4;
        let src = y * dw * 4;
        out[dst..dst + dw * 4].copy_from_slice(&scaled[src..src + dw * 4]);
    }
    (out, ICON_SIZE, ICON_SIZE)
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

    /* ── v2 新功能：纯逻辑单测（不依赖真实机器状态）────────────────────────── */

    /// 32×32 透明底，仅左上角一块 8×8 红块：bbox 必须正好圈住这块内容。
    #[test]
    fn alpha_bbox_finds_corner_block() {
        let w = 32u32;
        let h = 32u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..8 {
            for x in 0..8 {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = 255;
                rgba[i + 3] = 255;
            }
        }
        let bbox = alpha_bbox(&rgba, w, h).expect("应该有有效内容");
        assert_eq!(bbox, (0, 0, 8, 8));
    }

    /// 角落的小内容经过裁剪 + 居中归一化后，内容应落到画布中央，四角保持透明。
    #[test]
    fn crop_fit_centers_small_content() {
        let w = 32u32;
        let h = 32u32;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..6 {
            for x in 0..6 {
                let i = ((y * w + x) * 4) as usize;
                rgba[i] = 200;
                rgba[i + 1] = 30;
                rgba[i + 2] = 30;
                rgba[i + 3] = 255;
            }
        }
        let (out, ow, oh) = crop_and_fit(&rgba, w, h);
        assert_eq!((ow, oh), (128, 128));
        // 画布中心必须是红块
        let center = (64 * 128 + 64) * 4;
        assert!(out[center] > 150);
        assert!(out[center + 1] < 100);
        // 四角透明
        for (x, y) in [(0u32, 0u32), (127, 0), (0, 127), (127, 127)] {
            let i = ((y * 128 + x) * 4) as usize;
            assert_eq!(out[i + 3], 0, "角落必须透明");
        }
    }

    /// AppxManifest.xml：`<Logo>` 与两个 VisualElements 属性都要被解析成相对路径。
    #[test]
    fn manifest_parses_logo_and_visual_elements() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
         xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
  <Properties>
    <DisplayName>Muse</DisplayName>
    <Logo>Assets\StoreLogo.png</Logo>
  </Properties>
  <Applications>
    <Application Id="App">
      <uap:VisualElements
        Square44x44Logo="Assets\Square44x44Logo.targetsize-256_altform-unplated.png"
        Square150x150Logo="Assets\Square150x150Logo.png"/>
    </Application>
  </Applications>
</Package>"#;
        let paths = manifest_paths(xml);
        assert!(paths.contains(&"Assets/StoreLogo.png".to_string()));
        assert!(paths.contains(
            &"Assets/Square44x44Logo.targetsize-256_altform-unplated.png".to_string()
        ));
        assert!(paths.contains(&"Assets/Square150x150Logo.png".to_string()));
    }

    /// package_family 通配：忽略大小写；`*` 匹配后缀；不相关目录被排除。
    #[test]
    fn package_family_wildcard_match() {
        assert!(wildcard_match("Facebook.Muse_*", "facebook.muse_8xx8rvfyw5nnt"));
        assert!(wildcard_match("google.gemini", "Google.Gemini"));
        assert!(!wildcard_match("Facebook.Muse_*", "Microsoft.WindowsCalculator_8wekyb3d8bbwe"));
        assert!(!wildcard_match("muse", "musicale"));
    }

    /// brand_color：同一名稳定同色；格式合法；外部配置的 `#RRGGBB` 原样透传。
    #[test]
    fn brand_color_stable_valid_and_configured_passes() {
        let c1 = brand_color_for("豆包", None);
        let c2 = brand_color_for("豆包", None);
        assert_eq!(c1, c2);
        assert!(is_hex_color(&c1), "{} 必须是 #RRGGBB", c1);
        // 配置色透传并归一为小写
        assert_eq!(brand_color_for("豆包", Some("#3B82F6")), "#3b82f6");
        // 非法配置色退回哈希色
        assert!(is_hex_color(&brand_color_for("豆包", Some("nope"))));
    }

    /// rev：同一输入稳定；输入（mtime）变了 rev 跟着变。
    #[test]
    fn rev_stable_and_changes_with_input() {
        let r1 = rev_of(b"12345|v3|128");
        let r2 = rev_of(b"12345|v3|128");
        assert_eq!(r1, r2);
        let r3 = rev_of(b"12346|v3|128");
        assert_ne!(r1, r3);
        assert_eq!(r1.len(), 8);
    }

    /// slug：小写、空格转连字符、去首尾空白。
    #[test]
    fn slug_lowercases_and_hyphenates() {
        assert_eq!(slug_of("Claude Code"), "claude-code");
        assert_eq!(slug_of("  Antigravity  "), "antigravity");
        assert_eq!(slug_of("OpenCode_Desktop"), "opencode_desktop");
    }

    /// 空请求走 Default，解析时应安全返回 None（不 panic、不抽真进程）。
    #[test]
    fn empty_request_resolves_to_none() {
        let req = IconRequest::default();
        assert!(resolve(&req).is_none());
    }

    /* ── 1.4 / 3.1：图标管线解码与协议白名单回归 ─────────────────────────────── */

    #[test]
    fn dimension_guard_rejects_zero_and_huge() {
        assert!(validate_dimensions(2, 2).is_ok());
        assert!(validate_dimensions(0, 2).is_err(), "宽 0 必须拒绝");
        assert!(validate_dimensions(2, 0).is_err(), "高 0 必须拒绝");
        assert!(validate_dimensions(5000, 2).is_err(), "超 4096 必须拒绝");
        assert!(validate_dimensions(2, 5000).is_err());
    }

    #[test]
    fn decode_rgb_png_expands_to_rgba() {
        // 2×2 24-bit RGB：红、绿、蓝、黑
        let rgb = [255u8, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0];
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().expect("写 PNG 头失败");
            w.write_image_data(&rgb).expect("写 RGB 帧失败");
        }
        let (rgba, w, h) = decode_png_to_rgba(&buf).expect("24-bit RGB PNG 必须能解码");
        assert_eq!((w, h), (2, 2));
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        assert_eq!(&rgba[12..16], &[0, 0, 0, 255]);
    }

    #[test]
    fn decode_indexed_png_expands_to_rgba() {
        // 调色板：0=红 1=绿 2=蓝；2×2 索引帧 [0,1,2,0]
        let palette = [255u8, 0, 0, 0, 255, 0, 0, 0, 255];
        let indices = [0u8, 1, 2, 0];
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Indexed);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_palette(palette.to_vec());
            let mut w = enc.write_header().expect("写 PNG 头失败");
            w.write_image_data(&indices).expect("写索引帧失败");
        }
        let (rgba, w, h) = decode_png_to_rgba(&buf).expect("调色板 PNG 必须能解码");
        assert_eq!((w, h), (2, 2));
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
        assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
        assert_eq!(&rgba[12..16], &[255, 0, 0, 255]);
    }

    #[test]
    fn decode_grayscale_png_expands_to_rgba() {
        let gray = [200u8, 100, 50, 0];
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().expect("写 PNG 头失败");
            w.write_image_data(&gray).expect("写灰度帧失败");
        }
        let (rgba, w, h) = decode_png_to_rgba(&buf).expect("灰度 PNG 必须能解码");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgba[0..4], &[200, 200, 200, 255]);
        assert_eq!(&rgba[4..8], &[100, 100, 100, 255]);
    }

    #[test]
    fn decode_rejects_garbage_bytes() {
        assert!(decode_png_to_rgba(b"not a png").is_err());
        assert!(decode_png_to_rgba(&[]).is_err());
    }

    #[test]
    fn data_url_whitelist_blocks_non_image_and_unc() {
        assert!(validate_icon_data_url("data:image/png;base64,iVBORw0KGgo=").is_some());
        assert!(validate_icon_data_url("data:image/jpeg;base64,/9j/4AA").is_some());
        assert!(validate_icon_data_url("data:image/webp;base64,UklGRg==").is_some());
        // 合法 base64 负载中出现连续 `//`（如连续 0xFF 像素）必须放行，不能被误杀
        assert!(validate_icon_data_url("data:image/png;base64,////AAAA").is_some());
        // 非白名单 MIME
        assert!(validate_icon_data_url("data:image/gif;base64,AAAA").is_none());
        assert!(validate_icon_data_url("data:text/plain;base64,AAAA").is_none());
        // UNC / 协议相对路径伪装
        assert!(validate_icon_data_url("\\\\evil\\share\\icon.png").is_none());
        assert!(validate_icon_data_url("//evil/share/icon.png").is_none());
        assert!(validate_icon_data_url("data:image/png;base64,\\\\evil\\share").is_none());
        // 非法 base64 字符 / 空 base64
        assert!(validate_icon_data_url("data:image/png;base64,!!!").is_none());
        assert!(validate_icon_data_url("data:image/png;base64,").is_none());
        // 超 256 KiB
        let big = format!("data:image/png;base64,{}", "A".repeat(256 * 1024));
        assert!(validate_icon_data_url(&big).is_none());
        // 非 data URL / 空串
        assert!(validate_icon_data_url("https://example.com/a.png").is_none());
        assert!(validate_icon_data_url("").is_none());
    }
}
