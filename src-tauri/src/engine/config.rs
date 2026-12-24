// 配置：一个 JSON 文件，位置 %APPDATA%\atoll\config.json
//
// 为什么放 APPDATA 而不是仓库里：位置、主题、左右显示这些是"这台机器的使用习惯"，
// 换台机器就该是默认值；仓库里只留默认值（`Config::default`）。
//
// V3 新增：
//   · window.edge / anchor / monitor —— 永远贴边（top / left / right）+ 归一化锚点
//   · appearance —— 全局字体 / 字号 / 缩放 / 圆角风格
//   · ui —— 语言、开机自启、离开自动合上延迟、全屏避让、悬停灵敏度
//   · weather.source / weather.qweather —— 和风天气 Ed25519 JWT 凭据（私钥不入配置）

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct BarCfg {
    /// 长条左侧显示什么（竖排形态下 = 上半段），顺序即显示顺序
    pub left: Vec<String>,
    /// 长条右侧显示什么（竖排形态下 = 下半段）
    pub right: Vec<String>,
}

impl Default for BarCfg {
    fn default() -> Self {
        Self {
            left: Vec::new(),
            right: vec![
                "calendar".into(),
                "weather".into(),
                "quota".into(),
                "clip".into(),
                "search".into(),
                "clipboard".into(),
            ],
        }
    }
}

/// 停靠边：只认这三条，别的一律回退 top
pub const EDGES: [&str; 3] = ["top", "left", "right"];

pub fn normalize_edge(edge: &str) -> String {
    if EDGES.contains(&edge) { edge.to_string() } else { "top".to_string() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WinCfg {
    /// "top"（顶边横条）| "left"（左边竖条）| "right"（右边竖条）
    pub edge: String,
    /// 沿停靠边的归一化中心位置（0.0 ~ 1.0）；换分辨率 / 多屏不跑偏
    pub anchor: f64,
    /// 所在显示器名（Tauri Monitor::name）；None = 自动跟随光标/当前屏
    pub monitor: Option<String>,
    /// 旧版字段（V2 的窗口中心 x / 顶边 y），只为读老配置保留，不再用于布局
    #[serde(default)]
    pub cx: Option<i32>,
    #[serde(default)]
    pub cy: i32,
}

impl Default for WinCfg {
    fn default() -> Self {
        Self {
            edge: "top".into(),
            anchor: 0.5,
            monitor: None,
            cx: None,
            cy: 0,
        }
    }
}

/// 全局外观与排版（Appearance）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceCfg {
    /// system | harmony（HarmonyOS Sans）| sourcehan（思源黑体）| yahei（微软雅黑）| mono（等宽极客）| 自定义字体名
    pub font: String,
    /// 基础字号（12 ~ 16 px）
    pub font_size: f64,
    /// 界面缩放（0.90 紧凑 / 1.00 标准 / 1.10 舒适 / 1.20 大号）
    pub scale: f64,
    /// round（灵动圆润）| square（克制方正）
    pub radius: String,
}

impl Default for AppearanceCfg {
    fn default() -> Self {
        Self {
            font: "system".into(),
            font_size: 14.0,
            scale: 1.0,
            radius: "round".into(),
        }
    }
}

/// 通用交互与桌面行为（General）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiCfg {
    /// zh | en | system
    pub lang: String,
    /// 开机自动启动（写 HKCU\...\Run\Atoll）
    pub autostart: bool,
    /// 鼠标离开岛后多久自动合上（毫秒：800 / 1500 / 3000）
    pub hover_close_ms: u32,
    /// 全屏应用 / 游戏时自动隐藏、停用边缘悬停
    pub fullscreen_avoid: bool,
    /// 悬停展开延迟（毫秒）
    pub hover_expand_ms: u32,
    /// 展开态切页防抖（毫秒）
    pub hover_switch_ms: u32,
    /// 首次启动引导是否已完成（完成过就不再自动弹出）
    pub onboarding_done: bool,
}

impl Default for UiCfg {
    fn default() -> Self {
        Self {
            lang: "system".into(),
            autostart: false,
            hover_close_ms: 1500,
            fullscreen_avoid: true,
            hover_expand_ms: 180,
            hover_switch_ms: 70,
            onboarding_done: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WxCfg {
    pub lat: f64,
    pub lon: f64,
    pub place: String,
    /// "qweather"（和风天气官方，失败自动兜底）| "open-meteo"（只用 Open-Meteo）
    pub source: String,
    pub qweather: QWeatherCfg,
}

impl Default for WxCfg {
    fn default() -> Self {
        Self {
            // 中性默认坐标（北京）；首次引导会按用户选择的城市覆写
            lat: 39.9042,
            lon: 116.4074,
            place: "北京".into(),
            source: "open-meteo".into(),
            qweather: QWeatherCfg::default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct QWeatherCfg {
    pub enabled: bool,
    /// 开发者 ID（JWT payload.iss，控制台-设置，Q 开头）
    pub developer_id: String,
    /// 凭据 ID（JWT header.kid）
    pub kid: String,
    /// 项目 ID（JWT payload.sub）
    pub sub: String,
    /// 专属 API Host，如 xxxx.re.qweatherapi.com（可带 https://）
    pub host: String,
}

impl Default for QWeatherCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            developer_id: String::new(),
            kid: String::new(),
            sub: String::new(),
            host: String::new(),
        }
    }
}

/// Agent 列表的顺序、隐藏与桥接/审批/提醒偏好
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentsCfg {
    /// 用户显式添加的 Agent 名单（开箱默认为空，真正从头开始、能加能删）
    pub added: Vec<String>,
    /// 被隐藏的应用名（本次不显示，数据照常刷新）
    pub hidden: Vec<String>,
    /// 自定义顺序（应用名）；不在表里的排在后面，保持默认相对顺序
    pub order: Vec<String>,
    /// 是否允许在岛内直接审批工具权限（Allow / Deny）；默认关（克制只展示）
    pub inline_approval: bool,
    /// 长任务完成 / 等审批 / 报错时播放柔和提示音（全屏自动静音）；默认关
    pub sound_notify: bool,
    /// 触发「完成」提示音的最短任务时长（秒），默认 30 秒
    pub sound_min_secs: u32,
    /// 本地桥接监听端口，默认 17850
    pub bridge_port: u16,
    /// 额度页是否显示所有已添加的 Agent（含未运行）；默认开。关闭后仅显示运行中的 Agent
    pub quota_show_all: bool,
}

impl Default for AgentsCfg {
    fn default() -> Self {
        Self {
            added: Vec::new(),
            hidden: Vec::new(),
            order: Vec::new(),
            inline_approval: false,
            sound_notify: false,
            sound_min_secs: 30,
            bridge_port: 17850,
            quota_show_all: true,
        }
    }
}

/// 截图（`clip`）的口径
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipCfg {
    /// 全局热键，写法如 "Alt+`"、"Ctrl+Shift+S"（解析见 engine/hotkey.rs）
    pub hotkey: String,
    /// 翻译走哪条通道："off"（未配置，只截图不翻译）/ "magpie"（本机 Magpie 网关，免 key）/
    /// "compat"（任意 OpenAI 兼容接口：Base URL + Key + Model）/ "zen"（OpenCode Zen，要 key）
    pub route: String,
    /// 网关 / 兼容接口地址（到 /v1 为止）；route=magpie 或 compat 时用
    pub gw_base: String,
    /// 模型名（`group/xxx`、`auto/xxx` 或兼容接口的 model id）；route=magpie 或 compat 时用
    pub gw_model: String,
    /// 兼容接口的 API Key（route=compat 时用，也可留空表示免鉴权）
    pub api_key: String,
    /// OpenCode Zen 的 key：留空就只截图、不翻译（不假装能翻）
    pub zen_key: String,
    /// 让 OCR 翻成什么语言
    pub to: String,
    /// 送 OCR 的模型名（Zen 的免费通道）
    pub zen_model: String,
}

impl Default for ClipCfg {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Shift+S".into(),
            // 不预置任何本机网关地址：开箱只截图；用户填好通道后（设置 → 热键与翻译）才启用翻译
            route: "off".into(),
            gw_base: String::new(),
            gw_model: String::new(),
            api_key: String::new(),
            zen_key: String::new(),
            to: "中文".into(),
            zen_model: "gpt-5-mini".into(),
        }
    }
}

/// 搜索小窗的口径
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    /// 叫出可激活搜索窗的全局热键（岛本体收不到键盘，打字只能在那个窗里）
    pub hotkey: String,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".into(),
        }
    }
}

/// 剪贴板中转站（§3.3）：自己的 SQLite + 文件副本，留在 %APPDATA%\atoll\stash
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct StashCfg {
    /// 叫出中转站浮层的全局热键（数字键取前 9 条）
    pub hotkey: String,
    /// 复制即自动收录
    pub auto_capture: bool,
    /// 最多保留多少条（钉住的不计入清理）
    pub max_items: u32,
    /// 最多保留多少天（钉住的不清理）
    pub max_days: u32,
    /// 应用黑名单：来自这些进程（exe 名，不带 .exe，不区分大小写）的复制不收录
    pub blacklist: Vec<String>,
}

impl Default for StashCfg {
    fn default() -> Self {
        Self {
            hotkey: "Alt+V".into(),
            auto_capture: true,
            max_items: 200,
            max_days: 30,
            blacklist: vec![
                "1password".into(),
                "1passwordconsole".into(),
                "bitwarden".into(),
                "keeperpasswordmanager".into(),
                "keepass".into(),
                "keepassxc".into(),
                "keepass64".into(),
                "keepassxc-proxy".into(),
                "lastpass".into(),
                "dashlane".into(),
                "nordpass".into(),
                "protonpass".into(),
                "strongbox".into(),
            ],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "ink" / "porcelain" / "aurora" / null(跟系统)
    pub theme: Option<String>,
    pub bar: BarCfg,
    pub window: WinCfg,
    pub weather: WxCfg,
    pub appearance: AppearanceCfg,
    pub ui: UiCfg,
    /// Agent 行的顺序与隐藏
    pub agents: AgentsCfg,
    /// 截图（热键、翻译通道）
    pub clip: ClipCfg,
    /// 搜索小窗（热键）
    pub search: SearchCfg,
    /// 剪贴板中转站（热键 / 收录 / 保留 / 黑名单）
    pub stash: StashCfg,
    /// 热键默认值迁移版本（0/缺省 = 老的 Alt+S / Alt+`；1 = Alt+Space / Alt+Shift+S）
    /// 显式字段级 default：容器上的 #[serde(default)] 会让缺省值取 Config::default() 的 1，老配置就迁不动了
    #[serde(default)]
    pub hotkey_rev: u32,
    /// 长条默认项迁移版本（0/缺省 = 老配置；1 = 已补上 clip / search）
    #[serde(default)]
    pub bar_rev: u32,
    /// 额度备注里对账号（邮箱/手机号）脱敏，默认开
    pub privacy: bool,
    /// 自定义代理 URL（如 http://127.0.0.1:7890）；留空 = 自动跟随环境变量 / Windows 系统代理
    #[serde(default)]
    pub proxy_url: String,
    /// 轻量版本检查与一键热更新（manifest JSON 地址；为空则只做本地检查）
    pub updates: UpdateCfg,
    /// 模块开关；没写就是模块自己的默认值
    pub modules: BTreeMap<String, bool>,
}

/// 轻量更新配置：manifest 是一个静态 JSON：
/// { "version":"0.4.0", "url":"https://.../Atoll_0.4.0_x64-setup.exe",
///   "kind":"nsis", "sha256":"...", "notes":"更新说明" }
/// v0.1.1 首发默认关闭（enabled = false），统一引导至 GitHub Releases 手动覆盖安装。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateCfg {
    pub enabled: bool,
    pub manifest_url: String,
}

/// 前端 get_config 返回给 UI 的密钥占位符：只表达「已配置」，不下发真实明文。
pub const SECRET_MASK: &str = "__ATOLL_SECRET_SET__";

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: None,
            bar: BarCfg::default(),
            window: WinCfg::default(),
            weather: WxCfg::default(),
            appearance: AppearanceCfg::default(),
            ui: UiCfg::default(),
            modules: BTreeMap::new(),
            privacy: true,
            proxy_url: String::new(),
            updates: UpdateCfg::default(),
            agents: AgentsCfg::default(),
            clip: ClipCfg::default(),
            search: SearchCfg::default(),
            stash: StashCfg::default(),
            hotkey_rev: 1,
            bar_rev: 2,
        }
    }
}

/// 把单侧长条列表里的旧模块 id `tray` 改名为 `clipboard`；已存在 clipboard 时去重丢弃旧 tray。
/// 返回是否发生了改动。
fn rename_tray_to_clipboard(side: &mut Vec<String>) -> bool {
    let mut seen = side.iter().any(|x| x == "clipboard");
    let mut changed = false;
    let mut out = Vec::with_capacity(side.len());
    for item in side.drain(..) {
        if item == "tray" {
            changed = true;
            if seen {
                continue;
            }
            seen = true;
            out.push("clipboard".to_string());
        } else {
            out.push(item);
        }
    }
    *side = out;
    changed
}

pub fn path() -> PathBuf {
    crate::engine::paths::config_file()
}

impl Config {
    /// 老配置（缺 hotkey_rev）里如果还是旧默认热键，迁到方案默认的 Alt+Space / Alt+Shift+S。
    /// 只迁一次；用户自己改过别的键就不动。返回是否发生了改动。
    pub fn migrate_hotkeys(&mut self) -> bool {
        if self.hotkey_rev >= 1 {
            return false;
        }
        if self.search.hotkey == "Alt+S" {
            self.search.hotkey = "Alt+Space".into();
        }
        if self.clip.hotkey == "Alt+`" {
            self.clip.hotkey = "Alt+Shift+S".into();
        }
        self.hotkey_rev = 1;
        true
    }

    /// 长条布局一次性迁移（分两个版本阶段，只迁一次）：
    /// rev 0→1：补上 clip / search（只补不在任何一侧的）；
    /// rev 1→2：模块 id `tray` 更名为 `clipboard`（去重：已存在 clipboard 时丢弃旧 tray）。
    /// 用户自己手动调整过的条目不再被覆盖。返回是否发生了改动。
    pub fn migrate_bar(&mut self) -> bool {
        let mut changed = false;

        if self.bar_rev < 1 {
            for id in ["clip", "search"] {
                let exists = self.bar.left.iter().any(|x| x == id)
                    || self.bar.right.iter().any(|x| x == id);
                if !exists {
                    self.bar.right.push(id.to_string());
                }
            }
            self.bar_rev = 1;
            changed = true;
        }

        if self.bar_rev < 2 {
            let left_changed = rename_tray_to_clipboard(&mut self.bar.left);
            let right_changed = rename_tray_to_clipboard(&mut self.bar.right);
            if left_changed || right_changed {
                changed = true;
            }
            self.bar_rev = 2;
        }

        changed
    }

    /// 代理 URL 是否带认证信息（`user:pass@host`）——带认证信息时落盘必须加密。
    fn proxy_has_auth(url: &str) -> bool {
        url.contains('@')
    }

    /// UI 展示用脱敏：把 `scheme://user:pass@host:port` 的认证段替换为 `***`。
    fn mask_proxy_url(url: &str) -> String {
        if !url.contains('@') {
            return url.to_string();
        }
        let Some(at) = url.rfind('@') else {
            return url.to_string();
        };
        let rest = &url[at + 1..];
        if let Some(scheme_end) = url.find("://") {
            format!("{}://***@{}", &url[..scheme_end], rest)
        } else {
            format!("***@{rest}")
        }
    }

    /// 把落盘的 DPAPI 密文凭据解密回内存明文；旧明文原样保留。解密失败的字段留空。
    /// 返回是否发现需要迁移为密文的存量明文凭据（Windows 平台）。
    fn unseal_secrets(&mut self) -> bool {
        let mut needs_migration = false;
        #[cfg(windows)]
        {
            if !self.clip.zen_key.is_empty()
                && !self.clip.zen_key.starts_with(crate::engine::secret::PREFIX)
            {
                needs_migration = true;
            }
            if !self.clip.api_key.is_empty()
                && !self.clip.api_key.starts_with(crate::engine::secret::PREFIX)
            {
                needs_migration = true;
            }
            if Self::proxy_has_auth(&self.proxy_url)
                && !self.proxy_url.starts_with(crate::engine::secret::PREFIX)
            {
                needs_migration = true;
            }
        }
        match crate::engine::secret::open(&self.clip.zen_key) {
            Ok(plain) => self.clip.zen_key = plain,
            Err(e) => {
                crate::host::log_line(&format!("[atoll] zen_key 解密失败，已置空：{e}"));
                self.clip.zen_key = String::new();
            }
        }
        match crate::engine::secret::open(&self.clip.api_key) {
            Ok(plain) => self.clip.api_key = plain,
            Err(e) => {
                crate::host::log_line(&format!("[atoll] api_key 解密失败，已置空：{e}"));
                self.clip.api_key = String::new();
            }
        }
        match crate::engine::secret::open(&self.proxy_url) {
            Ok(plain) => self.proxy_url = plain,
            Err(e) => {
                crate::host::log_line(&format!("[atoll] proxy_url 解密失败，已置空：{e}"));
                self.proxy_url = String::new();
            }
        }
        needs_migration
    }

    /// 生成一份用于落盘的副本：敏感字段写回 DPAPI 密文；加密失败拒绝落盘，绝不静默回退明文。
    fn sealed_clone(&self) -> Result<Self, String> {
        let mut c = self.clone();
        if !c.clip.zen_key.is_empty() {
            c.clip.zen_key = crate::engine::secret::seal(&c.clip.zen_key)
                .map_err(|e| format!("zen_key 加密失败，拒绝明文落盘：{e}"))?;
        }
        if !c.clip.api_key.is_empty() {
            c.clip.api_key = crate::engine::secret::seal(&c.clip.api_key)
                .map_err(|e| format!("api_key 加密失败，拒绝明文落盘：{e}"))?;
        }
        // 代理 URL 含认证信息（@）时落盘走 DPAPI，避免明文密码留在 config.json
        if Self::proxy_has_auth(&c.proxy_url) && !c.proxy_url.starts_with(crate::engine::secret::PREFIX) {
            c.proxy_url = crate::engine::secret::seal(&c.proxy_url)
                .map_err(|e| format!("proxy_url 加密失败，拒绝明文落盘：{e}"))?;
        }
        Ok(c)
    }

    /// 生成返回给前端 UI 的脱敏副本：非空密钥替换为 `SECRET_MASK`，不下发明文；
    /// 代理 URL 的认证段脱敏为 `scheme://***@host:port`。
    pub fn masked_for_ui(&self) -> Self {
        let mut c = self.clone();
        if !c.clip.zen_key.is_empty() {
            c.clip.zen_key = SECRET_MASK.to_string();
        }
        if !c.clip.api_key.is_empty() {
            c.clip.api_key = SECRET_MASK.to_string();
        }
        c.proxy_url = Self::mask_proxy_url(&c.proxy_url);
        c
    }

    /// 把前端回传配置中的占位符还原为内存里的真实密钥（含脱敏过的代理 URL）。
    pub fn restore_masked_secrets(&mut self, current: &Config) {
        if self.clip.zen_key == SECRET_MASK {
            self.clip.zen_key = current.clip.zen_key.clone();
        }
        if self.clip.api_key == SECRET_MASK {
            self.clip.api_key = current.clip.api_key.clone();
        }
        if !current.proxy_url.is_empty() && self.proxy_url == Self::mask_proxy_url(&current.proxy_url) {
            self.proxy_url = current.proxy_url.clone();
        }
    }

    pub fn load() -> Self {
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(text) => match serde_json::from_str::<Config>(&text) {
                Ok(mut c) => {
                    // 老配置/手改配置的脏值清理
                    c.window.edge = normalize_edge(&c.window.edge);
                    if !c.window.anchor.is_finite() {
                        c.window.anchor = 0.5;
                    }
                    c.window.anchor = c.window.anchor.clamp(0.0, 1.0);
                    // 解密落盘的密文凭据（旧明文兼容）；若发现存量明文则立即迁移写回密文
                    let mut changed = c.unseal_secrets();
                    // 方案 §2 的默认热键：搜索 Alt+Space、截图 Alt+Shift+S；老配置是旧默认就迁一次
                    changed |= c.migrate_hotkeys();
                    changed |= c.migrate_bar();
                    if changed {
                        let _ = c.save();
                    }
                    c
                }
                Err(e) => {
                    // 配置坏了不能让整个岛起不来：原文件改名留痕（原始密文/配置），用默认值继续，错误进日志文件
                    crate::host::log_line(&format!("[atoll] 配置解析失败（已另存 .broken，用默认值）：{e}"));
                    let _ = std::fs::rename(&p, p.with_extension("json.broken"));
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    /// 原子写：先写同目录临时文件，再 rename 覆盖（写到一半崩了不会留下半截 JSON）。
    /// 敏感字段在落盘副本里写回 DPAPI 密文，内存里仍是明文。
    pub fn save(&self) -> Result<(), String> {
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let out = self.sealed_clone()?;
        let text = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_v2_config_loads_with_v3_defaults() {
        // V2 的 config.json：没有 appearance / ui / window.edge
        let old = r#"{
            "theme": "porcelain",
            "bar": { "left": [], "right": ["calendar","weather"] },
            "window": { "cx": 1116, "cy": 0 },
            "weather": { "lat": 46.75, "lon": 82.98, "place": "塔城" },
            "privacy": true,
            "modules": { "search": true }
        }"#;
        let c: Config = serde_json::from_str(old).expect("旧配置必须能读");
        assert_eq!(c.window.edge, "top");
        assert!((c.window.anchor - 0.5).abs() < 1e-9);
        assert_eq!(c.window.cx, Some(1116), "旧字段保留但不再用于布局");
        assert_eq!(c.appearance.font, "system");
        assert_eq!(c.appearance.font_size, 14.0);
        assert_eq!(c.appearance.scale, 1.0);
        assert_eq!(c.ui.hover_close_ms, 1500);
        assert_eq!(c.ui.lang, "system");
        assert_eq!(c.weather.source, "open-meteo", "缺省应走免 key 的 Open-Meteo，不预置个人和风凭据");
        assert_eq!(c.weather.qweather.kid, "", "不应带任何个人硬编码 kid");
        assert!(c.weather.qweather.enabled);
        assert_eq!(c.bar.right, vec!["calendar", "weather"]);
        assert_eq!(c.bar_rev, 0, "老配置缺 bar_rev 必须是 0");
    }

    #[test]
    fn bar_migration_adds_clip_and_search_once() {
        let old = r#"{"bar":{"left":[],"right":["calendar","weather","quota","tray"]}}"#;
        let mut c: Config = serde_json::from_str(old).unwrap();
        assert!(c.migrate_bar());
        assert_eq!(
            c.bar.right,
            vec!["calendar", "weather", "quota", "clipboard", "clip", "search"]
        );
        assert_eq!(c.bar_rev, 2);
        assert!(!c.migrate_bar(), "只迁一次");
        // 用户之后手动移除搜索，下次加载不能再补回来
        let after = serde_json::to_string(&c).unwrap();
        let mut again: Config = serde_json::from_str(&after).unwrap();
        assert_eq!(again.bar_rev, 2);
        assert!(!again.migrate_bar());
        // 已在左侧或右侧出现的不重复追加
        let custom = r#"{"bar":{"left":["clip"],"right":["search"]}}"#;
        let mut c2: Config = serde_json::from_str(custom).unwrap();
        assert!(c2.migrate_bar());
        assert_eq!(c2.bar.left, vec!["clip"]);
        assert_eq!(c2.bar.right, vec!["search"]);
    }

    #[test]
    fn bar_migration_renames_tray_to_clipboard_and_dedups() {
        // rev=1 的老配置：列表里还是旧 id tray；同名 clipboard 已在右侧时旧 tray 去重丢弃
        let old = r#"{"bar_rev":1,"bar":{"left":["tray"],"right":["calendar","clipboard","tray"]}}"#;
        let mut c: Config = serde_json::from_str(old).unwrap();
        assert!(c.migrate_bar());
        assert_eq!(c.bar.left, vec!["clipboard"]);
        assert_eq!(c.bar.right, vec!["calendar", "clipboard"]);
        assert_eq!(c.bar_rev, 2);
        assert!(!c.migrate_bar(), "只迁一次");
    }

    #[test]
    fn old_config_missing_hotkey_rev_migrates_once() {
        let old = r#"{"clip":{"hotkey":"Alt+`"},"search":{"hotkey":"Alt+S"}}"#;
        let mut c: Config = serde_json::from_str(old).unwrap();
        assert_eq!(c.hotkey_rev, 0, "老配置缺 hotkey_rev 必须是 0，不能吃容器默认值 1");
        assert_eq!(c.stash.hotkey, "Alt+V");
        assert!(c.migrate_hotkeys());
        assert_eq!(c.search.hotkey, "Alt+Space");
        assert_eq!(c.clip.hotkey, "Alt+Shift+S");
        assert_eq!(c.hotkey_rev, 1);
        assert!(!c.migrate_hotkeys(), "只迁一次");
        // 用户自定义的热键不能被覆盖
        let custom = r#"{"clip":{"hotkey":"Ctrl+Shift+X"},"search":{"hotkey":"Alt+F"}}"#;
        let mut c2: Config = serde_json::from_str(custom).unwrap();
        assert!(c2.migrate_hotkeys());
        assert_eq!(c2.clip.hotkey, "Ctrl+Shift+X");
        assert_eq!(c2.search.hotkey, "Alt+F");
    }

    #[test]
    fn edges_are_normalized() {
        assert_eq!(normalize_edge("left"), "left");
        assert_eq!(normalize_edge("right"), "right");
        assert_eq!(normalize_edge("bottom"), "top");
        assert_eq!(normalize_edge(""), "top");
    }

    #[test]
    fn new_fields_round_trip() {
        let mut c = Config::default();
        c.window.edge = "right".into();
        c.window.anchor = 0.25;
        c.appearance.font = "HarmonyOS Sans SC".into();
        c.appearance.font_size = 15.0;
        c.appearance.scale = 1.1;
        c.ui.hover_close_ms = 3000;
        let text = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.window.edge, "right");
        assert!((back.window.anchor - 0.25).abs() < 1e-9);
        assert_eq!(back.appearance.font, "HarmonyOS Sans SC");
        assert!((back.appearance.font_size - 15.0).abs() < 1e-9);
        assert_eq!(back.ui.hover_close_ms, 3000);
    }

    #[test]
    fn clip_keys_round_trip_through_sealed_clone_and_masking() {
        let mut c = Config::default();
        c.clip.zen_key = "sk-round-trip-123".into();
        c.clip.api_key = "sk-compat-secret-456".into();
        let sealed = c.sealed_clone().expect("加密应成功");
        #[cfg(windows)]
        {
            assert!(sealed.clip.zen_key.starts_with("dpapi:"));
            assert_ne!(sealed.clip.zen_key, "sk-round-trip-123");
            assert!(sealed.clip.api_key.starts_with("dpapi:"));
            assert_ne!(sealed.clip.api_key, "sk-compat-secret-456");
        }
        let mut opened = sealed;
        assert!(!opened.unseal_secrets() || cfg!(not(windows)));
        assert_eq!(opened.clip.zen_key, "sk-round-trip-123");
        assert_eq!(opened.clip.api_key, "sk-compat-secret-456");

        // UI 脱敏副本不得暴露真实明文，回传时可还原
        let masked = opened.masked_for_ui();
        assert_eq!(masked.clip.zen_key, SECRET_MASK);
        assert_eq!(masked.clip.api_key, SECRET_MASK);
        let mut incoming = masked;
        incoming.restore_masked_secrets(&opened);
        assert_eq!(incoming.clip.zen_key, "sk-round-trip-123");
        assert_eq!(incoming.clip.api_key, "sk-compat-secret-456");

        // 存量明文触发迁移标记（Windows 下）
        let mut legacy = Config::default();
        legacy.clip.api_key = "sk-legacy-plain".into();
        let migrated = legacy.unseal_secrets();
        #[cfg(windows)]
        assert!(migrated);
        let _ = migrated;
    }

    #[test]
    fn proxy_url_with_auth_is_sealed_masked_and_restored() {
        let c = Config {
            proxy_url: "http://alice:s3cret-pass@127.0.0.1:7890".into(),
            ..Config::default()
        };

        let sealed = c.sealed_clone().expect("加密应成功");
        #[cfg(windows)]
        {
            assert!(sealed.proxy_url.starts_with("dpapi:"), "带认证的代理 URL 落盘必须加密");
            assert!(!sealed.proxy_url.contains("s3cret-pass"), "不得出现明文密码");
        }
        let mut opened = sealed;
        assert!(!opened.unseal_secrets() || cfg!(not(windows)));
        assert_eq!(opened.proxy_url, "http://alice:s3cret-pass@127.0.0.1:7890");

        // UI 脱敏：密码段不得下发
        let masked = opened.masked_for_ui();
        assert_eq!(masked.proxy_url, "http://***@127.0.0.1:7890");
        assert!(!masked.proxy_url.contains("s3cret"));
        assert!(!masked.proxy_url.contains("alice"));
        // 回传脱敏值时可还原为真实代理地址
        let mut incoming = masked;
        incoming.restore_masked_secrets(&opened);
        assert_eq!(incoming.proxy_url, "http://alice:s3cret-pass@127.0.0.1:7890");
        // 用户主动改填新值时不覆盖
        let mut custom = Config {
            proxy_url: "http://10.0.0.2:8080".into(),
            ..Config::default()
        };
        custom.restore_masked_secrets(&opened);
        assert_eq!(custom.proxy_url, "http://10.0.0.2:8080");

        // 无认证信息的代理 URL 不加密、不脱敏
        let plain = Config {
            proxy_url: "http://127.0.0.1:7890".into(),
            ..Config::default()
        };
        let sealed_plain = plain.sealed_clone().unwrap();
        assert_eq!(sealed_plain.proxy_url, "http://127.0.0.1:7890");
        assert_eq!(plain.masked_for_ui().proxy_url, "http://127.0.0.1:7890");

        // 存量明文带认证代理触发迁移标记（Windows）
        let mut legacy = Config {
            proxy_url: "http://user:pw@proxy.example.com:8080".into(),
            ..Config::default()
        };
        let migrated = legacy.unseal_secrets();
        #[cfg(windows)]
        assert!(migrated);
        let _ = migrated;
    }
}
