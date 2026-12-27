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
                "assistant".into(),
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

/// 全屏应用 / 游戏时的避让策略：hide（隐藏并停用悬停，默认）| keep（只收起不拦悬停）| off（从不）。
/// 兼容旧配置的 bool 写法：true → hide，false → off。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FullscreenMode {
    #[default]
    Hide,
    Keep,
    Off,
}

impl FullscreenMode {
    pub fn as_str(self) -> &'static str {
        match self {
            FullscreenMode::Hide => "hide",
            FullscreenMode::Keep => "keep",
            FullscreenMode::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "keep" => FullscreenMode::Keep,
            "off" | "none" | "false" => FullscreenMode::Off,
            _ => FullscreenMode::Hide,
        }
    }

    /// 是否需要向前端/托盘发全屏事件（off 时完全不管）
    pub fn enabled(self) -> bool {
        self != FullscreenMode::Off
    }

    /// 是否停用悬停 / 托盘唤出（仅 hide 档）
    pub fn blocks_hover(self) -> bool {
        self == FullscreenMode::Hide
    }
}

impl Serialize for FullscreenMode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for FullscreenMode {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = FullscreenMode;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("fullscreen mode string (hide/keep/off) or legacy bool")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                Ok(if v { FullscreenMode::Hide } else { FullscreenMode::Off })
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(FullscreenMode::parse(v))
            }
        }
        d.deserialize_any(V)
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
    /// 全屏应用 / 游戏时的避让策略（hide / keep / off），兼容旧 bool
    pub fullscreen_avoid: FullscreenMode,
    /// 悬停展开延迟（毫秒）
    pub hover_expand_ms: u32,
    /// 展开态切页防抖（毫秒）
    pub hover_switch_ms: u32,
    /// 首次启动引导是否已完成（完成过就不再自动弹出）
    pub onboarding_done: bool,
    /// 统一暂停 / 勿扰：暂停后停止展开与提醒，长条显示「已暂停」；默认关
    pub paused: bool,
    /// 展开时记住上次停留的页；默认开
    pub remember_last_page: bool,
    /// 滚轮切页速度：slow | normal | fast；默认 normal
    pub wheel_speed: String,
}

impl Default for UiCfg {
    fn default() -> Self {
        Self {
            lang: "system".into(),
            autostart: false,
            hover_close_ms: 1500,
            fullscreen_avoid: FullscreenMode::Hide,
            hover_expand_ms: 180,
            hover_switch_ms: 70,
            onboarding_done: false,
            paused: false,
            remember_last_page: true,
            wheel_speed: "normal".into(),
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
    /// 温度单位："c"（℃）/ "f"（℉）；默认 ℃
    pub unit: String,
    /// 天气预警提醒开关（有暴雨/高温/寒潮等预警时显示并提醒）；默认开
    pub alert_notify: bool,
    /// 天气刷新频率（分钟）：30 / 60 / 180；默认 60
    pub refresh_min: u32,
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
            unit: "c".into(),
            alert_notify: true,
            refresh_min: 60,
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
    /// 通知事件类型（done / wait / error / low_quota）；默认完成 + 等审批 + 出错
    pub notify_events: Vec<String>,
    /// 静默时段（勿扰）：开启后时段内不播放提示音；默认关
    pub quiet_hours: bool,
    /// 静默开始时间 HH:MM；默认 22:00
    pub quiet_start: String,
    /// 静默结束时间 HH:MM；默认 08:00
    pub quiet_end: String,
    /// 提示音方式：chime（本地柔和提示音，默认，零外联）| tts（可选微软在线人声播报）
    pub sound_mode: String,
    /// 微软在线语音音色 ID（默认 zh-CN-XiaoxiaoNeural 晓晓）
    pub tts_voice: String,
    /// 语音播报语速百分比（-50..=50，默认 0）
    pub tts_rate: i32,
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
            notify_events: vec!["done".into(), "wait".into(), "error".into()],
            quiet_hours: false,
            quiet_start: "22:00".into(),
            quiet_end: "08:00".into(),
            sound_mode: "chime".into(),
            tts_voice: "zh-CN-XiaoxiaoNeural".into(),
            tts_rate: 0,
        }
    }
}

/// 额度与用量显示口径（P1）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct QuotaCfg {
    /// 刷新频率（秒）：30 / 60 / 300 / 900；默认 30
    pub refresh_secs: u32,
    /// 显示口径：remaining（剩余为主，默认）| used（已用为主）
    pub display_mode: String,
    /// 低额度预警开关；默认关
    pub alert_enabled: bool,
    /// 低额度预警阈值（剩余百分比，1–100）；默认 20
    pub alert_percent: u32,
    /// 耗尽预测提醒：按当前消耗速度预计重置前用完时提醒；默认关
    pub forecast_warn: bool,
}

impl Default for QuotaCfg {
    fn default() -> Self {
        Self {
            refresh_secs: 30,
            display_mode: "remaining".into(),
            alert_enabled: false,
            alert_percent: 20,
            forecast_warn: false,
        }
    }
}

/// 日历设置（P1）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarCfg {
    /// 周起始日：mon（周一，默认）| sun（周日）
    pub week_start: String,
    /// 显示农历；默认开
    pub show_lunar: bool,
    /// 显示节气；默认开
    pub show_terms: bool,
    /// 显示法定节假日 / 调休（含班/休角标）；默认开
    pub show_holidays: bool,
    /// 显示视图：month（月历，默认）| list（下个节日倒计时）
    pub view: String,
}

impl Default for CalendarCfg {
    fn default() -> Self {
        Self {
            week_start: "mon".into(),
            show_lunar: true,
            show_terms: true,
            show_holidays: true,
            view: "month".into(),
        }
    }
}

/// 统一热键表（P0+P1）。clip/search/stash 与旧字段 clip.hotkey 等双向同步，
/// 旧配置在 hotkey_rev<2 时自动回填；新动作留空 = 未绑定。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeysCfg {
    pub clip: String,
    pub search: String,
    pub stash: String,
    /// 一键呼出环礁助手
    pub assistant: String,
    /// 显示 / 隐藏岛
    pub toggle_island: String,
    /// 暂停 / 恢复 Island
    pub toggle_pause: String,
    /// 打开设置
    pub open_prefs: String,
}

impl Default for HotkeysCfg {
    fn default() -> Self {
        Self {
            clip: "Ctrl+Alt+S".into(),
            search: "Ctrl+Alt+F".into(),
            stash: "Ctrl+Alt+V".into(),
            assistant: "Ctrl+Alt+A".into(),
            toggle_island: String::new(),
            toggle_pause: String::new(),
            open_prefs: String::new(),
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
    /// 截图保存目录；留空 = 默认 %APPDATA%\atoll\shots
    pub save_dir: String,
    /// 截图格式：png（默认）| jpeg
    pub format: String,
    /// 框选后自动保存到保存目录；默认开
    pub auto_save: bool,
    /// 保留最近截图数量（5–500）；默认 60
    pub keep_count: u32,
    /// OCR 识别语言：zh-en（默认）| en | ja
    pub ocr_lang: String,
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
            save_dir: String::new(),
            format: "png".into(),
            auto_save: true,
            keep_count: 60,
            ocr_lang: "zh-en".into(),
        }
    }
}

/// 搜索小窗的口径
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    /// 叫出可激活搜索窗的全局热键（岛本体收不到键盘，打字只能在那个窗里）
    pub hotkey: String,
    /// 索引范围：files / apps / stash / ocr 的子集；默认全选
    pub scope: Vec<String>,
    /// 排除目录（每行一个，支持 %VAR% 环境变量）；默认空
    pub exclude_dirs: Vec<String>,
    /// 最大结果数（5–50）；默认 20
    pub max_results: u32,
    /// 搜到应用后回车行为：focus（聚焦已开窗口，默认）| new（新开实例）
    pub app_action: String,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".into(),
            scope: vec!["files".into(), "apps".into(), "stash".into(), "ocr".into()],
            exclude_dirs: Vec::new(),
            max_results: 20,
            app_action: "focus".into(),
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
    /// 收录类型：text / image / file 的子集；默认全选
    pub capture_types: Vec<String>,
    /// 单条文本上限（MB：1 / 4 / 16 / 64）；默认 4
    pub max_text_mb: u32,
    /// 单条图片上限（MB：5 / 10 / 25 / 50）；默认 10
    pub max_image_mb: u32,
    /// 总存储上限（GB：1 / 2 / 4 / 8 / 16）；默认 2
    pub max_storage_gb: u32,
}

impl Default for StashCfg {
    fn default() -> Self {
        Self {
            hotkey: "Alt+V".into(),
            auto_capture: true,
            max_items: 200,
            max_days: 30,
            capture_types: vec!["text".into(), "image".into(), "file".into()],
            max_text_mb: 4,
            max_image_mb: 10,
            max_storage_gb: 2,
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

/// 个人助手配置（支持 Magpie 本机网关免 Key + 主流供应商预设 + 自定义 OpenAI 兼容）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantCfg {
    /// 供应商 id：magpie / deepseek / openai / siliconflow / qwen / zhipu / kimi / doubao / openrouter / ollama / custom
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub voice_remind: bool,
}

impl Default for AssistantCfg {
    fn default() -> Self {
        Self {
            provider: "magpie".into(),
            base_url: "http://127.0.0.1:3425/v1".into(),
            api_key: String::new(),
            model: String::new(),
            voice_remind: false,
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
    /// 额度显示口径 / 刷新 / 预警（P1）
    pub quota: QuotaCfg,
    /// 日历显示设置（P1）
    pub calendar: CalendarCfg,
    /// 个人助手（今日待办 / 长期记忆 / BYOK 对话）
    pub assistant: AssistantCfg,
    /// 统一热键表（P0+P1）；legacy clip.hotkey / search.hotkey / stash.hotkey 与其同步
    pub hotkeys: HotkeysCfg,
    /// 热键默认值迁移版本（0/缺省 = 老的 Alt+S / Alt+`；1 = Alt+Space / Alt+Shift+S；2 = 已迁入统一 hotkeys 表）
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
    /// 日志级别：error | info（默认）| debug
    #[serde(default)]
    pub log_level: String,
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
    /// 启动后自动检查更新（只检查、不自动下载）；默认关（保持现状）
    pub auto_check: bool,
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
            log_level: "info".into(),
            updates: UpdateCfg::default(),
            agents: AgentsCfg::default(),
            clip: ClipCfg::default(),
            search: SearchCfg::default(),
            stash: StashCfg::default(),
            quota: QuotaCfg::default(),
            calendar: CalendarCfg::default(),
            assistant: AssistantCfg::default(),
            hotkeys: HotkeysCfg::default(),
            hotkey_rev: 3,
            bar_rev: 3,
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

/// 多选枚举归一：去重、只保留白名单内的值；结果为空时回退 `fallback`。
/// 输入已经全合法且无重复时保持原顺序不变。
fn normalize_subset(input: &[String], allowed: &[&str], fallback: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in input {
        let t = s.trim().to_ascii_lowercase();
        if allowed.contains(&t.as_str()) && !out.iter().any(|x| x == &t) {
            out.push(t);
        }
    }
    if out.is_empty() {
        out = fallback.iter().map(|s| s.to_string()).collect();
    }
    out
}

/// HH:MM 时间归一：非法写法回退默认值。
fn normalize_hhmm(s: &str, fallback: &str) -> String {
    let t = s.trim();
    let mut it = t.split(':');
    let h = it.next().and_then(|x| x.parse::<u32>().ok());
    let m = it.next().and_then(|x| x.parse::<u32>().ok());
    if it.next().is_none() && matches!((h, m), (Some(h), Some(m)) if h < 24 && m < 60) {
        format!("{:02}:{:02}", h.unwrap(), m.unwrap())
    } else {
        fallback.to_string()
    }
}

pub fn path() -> PathBuf {
    crate::engine::paths::config_file()
}

impl Config {
    /// 热键迁移（分两版，只迁一次）：
    /// rev 0→1：旧默认 Alt+S / Alt+` 迁到 Alt+Space / Alt+Shift+S（用户自改过的不覆盖）；
    /// rev 1→2：把 legacy clip/search/stash 热键回填进统一 hotkeys 表（新动作留空 = 未绑定），
    ///           之后统一表为唯一事实来源，legacy 字段始终与它同步，旧代码/旧前端仍可读。
    /// 返回是否发生了改动。
    pub fn migrate_hotkeys(&mut self) -> bool {
        let mut changed = false;
        if self.hotkey_rev < 1 {
            if self.search.hotkey == "Alt+S" {
                self.search.hotkey = "Alt+Space".into();
            }
            if self.clip.hotkey == "Alt+`" {
                self.clip.hotkey = "Alt+Shift+S".into();
            }
            self.hotkey_rev = 1;
            changed = true;
        }
        if self.hotkey_rev < 2 {
            // 统一表里的 clip/search/stash 若是默认值，则以 legacy 字段为准（回填）；
            // 统一表已有自定义值（手改新键）则保留，避免覆盖。
            let def = HotkeysCfg::default();
            if self.hotkeys.clip == def.clip && !self.clip.hotkey.trim().is_empty() {
                self.hotkeys.clip = self.clip.hotkey.clone();
            }
            if self.hotkeys.search == def.search && !self.search.hotkey.trim().is_empty() {
                self.hotkeys.search = self.search.hotkey.clone();
            }
            if self.hotkeys.stash == def.stash && !self.stash.hotkey.trim().is_empty() {
                self.hotkeys.stash = self.stash.hotkey.clone();
            }
            self.hotkey_rev = 2;
            changed = true;
        }
        if self.hotkey_rev < 3 {
            // rev 2→3：把容易与系统/QQ/微信冲突的 Alt+* 默认热键升级为不易冲突的 Ctrl+Alt+*
            // （只迁移旧默认值，用户自定义的热键一律保留）
            if self.hotkeys.clip == "Alt+Shift+S" {
                self.hotkeys.clip = "Ctrl+Alt+S".into();
            }
            if self.hotkeys.search == "Alt+Space" || self.hotkeys.search == "Alt+S" {
                self.hotkeys.search = "Ctrl+Alt+F".into();
            }
            if self.hotkeys.stash == "Alt+V" {
                self.hotkeys.stash = "Ctrl+Alt+V".into();
            }
            if self.hotkeys.assistant == "Alt+A" || self.hotkeys.assistant.trim().is_empty() {
                self.hotkeys.assistant = "Ctrl+Alt+A".into();
            }
            self.hotkey_rev = 3;
            changed = true;
        }
        // 统一表为唯一事实来源：同步回 legacy 字段
        if self.clip.hotkey != self.hotkeys.clip {
            self.clip.hotkey = self.hotkeys.clip.clone();
            changed = true;
        }
        if self.search.hotkey != self.hotkeys.search {
            self.search.hotkey = self.hotkeys.search.clone();
            changed = true;
        }
        if self.stash.hotkey != self.hotkeys.stash {
            self.stash.hotkey = self.hotkeys.stash.clone();
            changed = true;
        }
        changed
    }

    /// 配置值归一化（读盘与保存两侧共用）：枚举字面量回退默认、数值夹到合法区间。
    /// 返回是否发生了改动（load 时用于决定是否写回）。# 不会碰凭据。
    pub fn normalize(&mut self) -> bool {
        let before = serde_json::to_string(self).unwrap_or_default();
        self.window.edge = normalize_edge(&self.window.edge);
        if !self.window.anchor.is_finite() {
            self.window.anchor = 0.5;
        }
        self.window.anchor = self.window.anchor.clamp(0.0, 1.0);

        self.appearance.font_size = if self.appearance.font_size.is_finite() {
            self.appearance.font_size.clamp(11.0, 18.0)
        } else {
            14.0
        };
        self.appearance.scale = if self.appearance.scale.is_finite() {
            self.appearance.scale.clamp(0.8, 1.3)
        } else {
            1.0
        };
        self.appearance.radius = match self.appearance.radius.as_str() {
            "square" => "square".into(),
            _ => "round".into(),
        };

        self.ui.lang = match self.ui.lang.as_str() {
            "en" | "system" => self.ui.lang.clone(),
            _ => "zh".into(),
        };
        self.ui.hover_close_ms = self.ui.hover_close_ms.clamp(200, 10_000);
        self.ui.hover_expand_ms = self.ui.hover_expand_ms.clamp(0, 1000);
        self.ui.hover_switch_ms = self.ui.hover_switch_ms.clamp(0, 600);
        self.ui.wheel_speed = match self.ui.wheel_speed.as_str() {
            "slow" | "fast" => self.ui.wheel_speed.clone(),
            _ => "normal".into(),
        };

        self.weather.source = match self.weather.source.as_str() {
            "qweather" => "qweather".into(),
            _ => "open-meteo".into(),
        };
        self.weather.unit = match self.weather.unit.as_str() {
            "f" | "fahrenheit" => "f".into(),
            _ => "c".into(),
        };
        self.weather.refresh_min = match self.weather.refresh_min {
            30 | 60 | 180 => self.weather.refresh_min,
            _ => 60,
        };

        self.agents.sound_min_secs = self.agents.sound_min_secs.clamp(5, 600);
        if self.agents.bridge_port < 1024 {
            self.agents.bridge_port = 17850;
        }
        self.agents.notify_events = normalize_subset(
            &self.agents.notify_events,
            &["done", "wait", "error", "low_quota"],
            &["done", "wait", "error"],
        );
        self.agents.quiet_start = normalize_hhmm(&self.agents.quiet_start, "22:00");
        self.agents.quiet_end = normalize_hhmm(&self.agents.quiet_end, "08:00");
        self.agents.sound_mode = match self.agents.sound_mode.as_str() {
            "tts" => "tts".into(),
            _ => "chime".into(),
        };
        self.agents.tts_voice = crate::engine::tts::normalize_voice(&self.agents.tts_voice);
        self.agents.tts_rate = self.agents.tts_rate.clamp(-50, 50);

        self.quota.refresh_secs = match self.quota.refresh_secs {
            30 | 60 | 300 | 900 => self.quota.refresh_secs,
            _ => 30,
        };
        self.quota.display_mode = match self.quota.display_mode.as_str() {
            "used" => "used".into(),
            _ => "remaining".into(),
        };
        self.quota.alert_percent = self.quota.alert_percent.clamp(1, 100);

        self.calendar.week_start = match self.calendar.week_start.as_str() {
            "sun" => "sun".into(),
            _ => "mon".into(),
        };
        self.calendar.view = match self.calendar.view.as_str() {
            "list" => "list".into(),
            _ => "month".into(),
        };

        self.clip.format = match self.clip.format.as_str() {
            "jpeg" | "jpg" => "jpeg".into(),
            _ => "png".into(),
        };
        self.clip.keep_count = self.clip.keep_count.clamp(5, 500);
        self.clip.ocr_lang = match self.clip.ocr_lang.as_str() {
            "en" | "ja" | "zh-en" => self.clip.ocr_lang.clone(),
            _ => "zh-en".into(),
        };
        self.clip.route = match self.clip.route.as_str() {
            "compat" | "zen" | "magpie" => self.clip.route.clone(),
            _ => "off".into(),
        };

        self.search.scope = normalize_subset(
            &self.search.scope,
            &["files", "apps", "stash", "ocr"],
            &["files", "apps", "stash", "ocr"],
        );
        self.search.exclude_dirs = self
            .search
            .exclude_dirs
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        self.search.max_results = self.search.max_results.clamp(5, 50);
        self.search.app_action = match self.search.app_action.as_str() {
            "new" => "new".into(),
            _ => "focus".into(),
        };

        self.stash.capture_types = normalize_subset(
            &self.stash.capture_types,
            &["text", "image", "file"],
            &["text", "image", "file"],
        );
        self.stash.max_text_mb = self.stash.max_text_mb.clamp(1, 64);
        self.stash.max_image_mb = self.stash.max_image_mb.clamp(1, 50);
        self.stash.max_storage_gb = self.stash.max_storage_gb.clamp(1, 16);
        self.stash.max_items = self.stash.max_items.clamp(10, 2000);
        self.stash.max_days = self.stash.max_days.clamp(1, 365);

        self.log_level = match self.log_level.as_str() {
            "error" | "debug" => self.log_level.clone(),
            _ => "info".into(),
        };

        // 统一热键表与 legacy 单向同步（统一表为准，空串 = 未绑定，不在此处回退默认）
        self.clip.hotkey = self.hotkeys.clip.clone();
        self.search.hotkey = self.hotkeys.search.clone();
        self.stash.hotkey = self.hotkeys.stash.clone();

        let after = serde_json::to_string(self).unwrap_or_default();
        before != after
    }

    /// 「恢复本页默认值」：返回该设置页对应配置子树（JSON 片段），由前端合并保存。
    /// 未知页面返回空对象。
    pub fn page_defaults(page: &str) -> serde_json::Value {
        use serde_json::json;
        let d = Config::default();
        match page {
            "general" => json!({
                "ui": { "lang": d.ui.lang, "autostart": d.ui.autostart, "paused": d.ui.paused,
                        "fullscreen_avoid": d.ui.fullscreen_avoid },
                "privacy": d.privacy,
            }),
            "appearance" => json!({ "theme": d.theme, "appearance": d.appearance }),
            "dock" => json!({
                "window": { "edge": d.window.edge, "anchor": d.window.anchor, "monitor": d.window.monitor },
                "bar": d.bar,
                "ui": { "hover_close_ms": d.ui.hover_close_ms, "hover_expand_ms": d.ui.hover_expand_ms,
                        "hover_switch_ms": d.ui.hover_switch_ms, "remember_last_page": d.ui.remember_last_page,
                        "wheel_speed": d.ui.wheel_speed },
            }),
            "weather" => json!({ "weather": d.weather }),
            "calendar" => json!({ "calendar": d.calendar }),
            "assistant" => json!({ "assistant": d.assistant }),
            "agents" => json!({ "agents": d.agents }),
            "quota" => json!({ "quota": d.quota, "agents": { "quota_show_all": d.agents.quota_show_all } }),
            "clipboard" => json!({ "stash": d.stash }),
            "search" => json!({ "search": d.search }),
            "clip" => json!({ "clip": d.clip }),
            "hotkeys" => json!({
                "hotkeys": d.hotkeys,
                "clip": { "hotkey": d.hotkeys.clip },
                "search": { "hotkey": d.hotkeys.search },
                "stash": { "hotkey": d.hotkeys.stash },
            }),
            "network" => json!({ "proxy_url": d.proxy_url, "updates": d.updates }),
            "data" => json!({ "log_level": d.log_level }),
            _ => json!({}),
        }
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

        if self.bar_rev < 3 {
            let exists = self.bar.left.iter().any(|x| x == "assistant")
                || self.bar.right.iter().any(|x| x == "assistant");
            if !exists {
                self.bar.right.push("assistant".to_string());
                changed = true;
            }
            self.bar_rev = 3;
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
    pub fn unseal_secrets(&mut self) -> bool {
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
            if !self.assistant.api_key.is_empty()
                && !self.assistant.api_key.starts_with(crate::engine::secret::PREFIX)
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
        match crate::engine::secret::open(&self.assistant.api_key) {
            Ok(plain) => self.assistant.api_key = plain,
            Err(e) => {
                crate::host::log_line(&format!("[atoll] assistant.api_key 解密失败，已置空：{e}"));
                self.assistant.api_key = String::new();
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

    /// 生成一份用于落盘 / 含密文导出的副本：敏感字段写回 DPAPI 密文；加密失败拒绝落盘，绝不静默回退明文。
    pub(crate) fn sealed_clone(&self) -> Result<Self, String> {
        let mut c = self.clone();
        if !c.clip.zen_key.is_empty() {
            c.clip.zen_key = crate::engine::secret::seal(&c.clip.zen_key)
                .map_err(|e| format!("zen_key 加密失败，拒绝明文落盘：{e}"))?;
        }
        if !c.clip.api_key.is_empty() {
            c.clip.api_key = crate::engine::secret::seal(&c.clip.api_key)
                .map_err(|e| format!("api_key 加密失败，拒绝明文落盘：{e}"))?;
        }
        if !c.assistant.api_key.is_empty() {
            c.assistant.api_key = crate::engine::secret::seal(&c.assistant.api_key)
                .map_err(|e| format!("assistant.api_key 加密失败，拒绝明文落盘：{e}"))?;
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
        if !c.assistant.api_key.is_empty() {
            c.assistant.api_key = SECRET_MASK.to_string();
        }
        c.proxy_url = Self::mask_proxy_url(&c.proxy_url);
        c
    }

    /// 生成非凭据导出的副本：全部密钥与带认证的代理 URL 置空，不残留 SECRET_MASK。
    pub(crate) fn scrubbed_for_export(&self) -> Self {
        let mut c = self.masked_for_ui();
        c.clip.zen_key = String::new();
        c.clip.api_key = String::new();
        c.assistant.api_key = String::new();
        if Self::proxy_has_auth(&self.proxy_url) {
            c.proxy_url = String::new();
        }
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
        if self.assistant.api_key == SECRET_MASK {
            self.assistant.api_key = current.assistant.api_key.clone();
        }
        if !current.proxy_url.is_empty() && self.proxy_url == Self::mask_proxy_url(&current.proxy_url) {
            self.proxy_url = current.proxy_url.clone();
        }
    }

    pub fn load() -> Self {
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(text) => match Self::parse_json(&text) {
                Ok(mut c) => {
                    // 解密落盘的密文凭据（旧明文兼容）；若发现存量明文则立即迁移写回密文
                    let mut changed = c.unseal_secrets();
                    // 方案 §2 的默认热键：搜索 Alt+Space、截图 Alt+Shift+S；老配置是旧默认就迁一次；
                    // rev 1→2：legacy 热键回填统一 hotkeys 表
                    changed |= c.migrate_hotkeys();
                    changed |= c.migrate_bar();
                    // 枚举 / 数值归一（读盘侧也兜底手改的脏值）
                    changed |= c.normalize();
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

    /// 解析配置 JSON：兼容 Windows 工具写入的 UTF-8 BOM（\u{feff}），避免误判损坏。
    pub(crate) fn parse_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str::<Config>(text.trim_start_matches('\u{feff}'))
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
        crate::engine::secret::lock_down_file(&tmp);
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
        crate::engine::secret::lock_down_file(&p);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bom_prefixed_config_loads_cleanly() {
        let with_bom = "\u{feff}{\"theme\":\"ink\",\"weather\":{\"source\":\"qweather\",\"place\":\"乌苏\"}}";
        let c = Config::parse_json(with_bom).expect("带 UTF-8 BOM 的 config.json 也必须能解析");
        assert_eq!(c.weather.source, "qweather");
        assert_eq!(c.weather.place, "乌苏");
    }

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
            vec!["calendar", "weather", "quota", "clipboard", "clip", "search", "assistant"]
        );
        assert_eq!(c.bar_rev, 3);
        assert!(!c.migrate_bar(), "只迁一次");
        // 用户之后手动移除搜索，下次加载不能再补回来
        let after = serde_json::to_string(&c).unwrap();
        let mut again: Config = serde_json::from_str(&after).unwrap();
        assert_eq!(again.bar_rev, 3);
        assert!(!again.migrate_bar());
        // 已在左侧或右侧出现的不重复追加
        let custom = r#"{"bar":{"left":["clip"],"right":["search"]}}"#;
        let mut c2: Config = serde_json::from_str(custom).unwrap();
        assert!(c2.migrate_bar());
        assert_eq!(c2.bar.left, vec!["clip"]);
        assert_eq!(c2.bar.right, vec!["search", "assistant"]);
    }

    #[test]
    fn bar_migration_renames_tray_to_clipboard_and_dedups() {
        // rev=1 的老配置：列表里还是旧 id tray；同名 clipboard 已在右侧时旧 tray 去重丢弃
        let old = r#"{"bar_rev":1,"bar":{"left":["tray"],"right":["calendar","clipboard","tray"]}}"#;
        let mut c: Config = serde_json::from_str(old).unwrap();
        assert!(c.migrate_bar());
        assert_eq!(c.bar.left, vec!["clipboard"]);
        assert_eq!(c.bar.right, vec!["calendar", "clipboard", "assistant"]);
        assert_eq!(c.bar_rev, 3);
        assert!(!c.migrate_bar(), "只迁一次");
    }

    #[test]
    fn old_config_missing_hotkey_rev_migrates_once() {
        let old = r#"{"clip":{"hotkey":"Alt+`"},"search":{"hotkey":"Alt+S"}}"#;
        let mut c: Config = serde_json::from_str(old).unwrap();
        assert_eq!(c.hotkey_rev, 0, "老配置缺 hotkey_rev 必须是 0，不能吃容器默认值");
        assert_eq!(c.stash.hotkey, "Alt+V");
        assert!(c.migrate_hotkeys());
        assert_eq!(c.search.hotkey, "Ctrl+Alt+F");
        assert_eq!(c.clip.hotkey, "Ctrl+Alt+S");
        assert_eq!(c.hotkey_rev, 3);
        assert_eq!(c.hotkeys.search, "Ctrl+Alt+F", "冲突默认热键升级为 Ctrl+Alt+F");
        assert_eq!(c.hotkeys.clip, "Ctrl+Alt+S");
        assert_eq!(c.hotkeys.stash, "Ctrl+Alt+V");
        assert_eq!(c.hotkeys.assistant, "Ctrl+Alt+A");
        assert_eq!(c.hotkeys.toggle_island, "", "新动作默认未绑定");
        assert!(!c.migrate_hotkeys(), "只迁一次");
        // 用户自定义的热键不能被覆盖，并迁入统一表
        let custom = r#"{"clip":{"hotkey":"Ctrl+Shift+X"},"search":{"hotkey":"Alt+F"}}"#;
        let mut c2: Config = serde_json::from_str(custom).unwrap();
        assert!(c2.migrate_hotkeys());
        assert_eq!(c2.clip.hotkey, "Ctrl+Shift+X");
        assert_eq!(c2.search.hotkey, "Alt+F");
        assert_eq!(c2.hotkeys.clip, "Ctrl+Shift+X");
        assert_eq!(c2.hotkeys.search, "Alt+F");
        assert_eq!(c2.hotkey_rev, 3);
        // 统一表为唯一事实来源：改 hotkeys 后再次 migrate 会把 legacy 字段同步过去
        c2.hotkeys.clip = "Ctrl+Alt+P".into();
        assert!(c2.migrate_hotkeys());
        assert_eq!(c2.clip.hotkey, "Ctrl+Alt+P");
    }

    #[test]
    fn unified_hotkeys_rev2_config_keeps_custom_values() {
        let raw = r#"{"hotkey_rev":2,"hotkeys":{"clip":"Ctrl+Shift+1","search":"Ctrl+Shift+2","stash":"Ctrl+Shift+3","toggle_pause":"Ctrl+Alt+P"},
            "clip":{"hotkey":"Alt+Shift+S"}}"#;
        let mut c: Config = serde_json::from_str(raw).unwrap();
        c.migrate_hotkeys();
        assert_eq!(c.hotkey_rev, 3, "rev=2 升到 rev=3 且保留自定义热键");
        c.normalize();
        assert_eq!(c.hotkeys.clip, "Ctrl+Shift+1");
        assert_eq!(c.clip.hotkey, "Ctrl+Shift+1", "统一表覆盖 legacy 字段");
        assert_eq!(c.hotkeys.toggle_pause, "Ctrl+Alt+P");
    }

    #[test]
    fn p0_p1_new_config_defaults_and_roundtrip() {
        let c = Config::default();
        assert_eq!(c.quota.refresh_secs, 30);
        assert_eq!(c.quota.display_mode, "remaining");
        assert!(!c.quota.alert_enabled);
        assert_eq!(c.quota.alert_percent, 20);
        assert!(!c.quota.forecast_warn);
        assert_eq!(c.calendar.week_start, "mon");
        assert!(c.calendar.show_lunar && c.calendar.show_terms && c.calendar.show_holidays);
        assert_eq!(c.calendar.view, "month");
        assert_eq!(c.weather.unit, "c");
        assert!(c.weather.alert_notify);
        assert_eq!(c.weather.refresh_min, 60);
        assert_eq!(c.stash.capture_types, vec!["text", "image", "file"]);
        assert_eq!(c.stash.max_text_mb, 4);
        assert_eq!(c.stash.max_image_mb, 10);
        assert_eq!(c.stash.max_storage_gb, 2);
        assert_eq!(c.search.max_results, 20);
        assert_eq!(c.search.scope, vec!["files", "apps", "stash", "ocr"]);
        assert_eq!(c.search.app_action, "focus");
        assert_eq!(c.clip.keep_count, 60);
        assert_eq!(c.clip.format, "png");
        assert_eq!(c.clip.ocr_lang, "zh-en");
        assert!(c.clip.auto_save);
        assert!(!c.updates.enabled, "自动下载默认必须保持关闭");
        assert!(!c.updates.auto_check);
        assert!(!c.ui.paused);
        assert!(c.ui.remember_last_page);
        assert_eq!(c.ui.wheel_speed, "normal");
        assert_eq!(c.agents.notify_events, vec!["done", "wait", "error"]);
        assert!(!c.agents.quiet_hours);

        let mut m = c.clone();
        m.weather.unit = "f".into();
        m.weather.refresh_min = 180;
        m.stash.capture_types = vec!["text".into()];
        m.stash.max_text_mb = 16;
        m.stash.max_storage_gb = 8;
        m.search.scope = vec!["files".into(), "ocr".into()];
        m.search.exclude_dirs = vec!["%TEMP%".into()];
        m.search.max_results = 50;
        m.search.app_action = "new".into();
        m.clip.save_dir = "D:\\Shots".into();
        m.clip.format = "jpeg".into();
        m.clip.keep_count = 120;
        m.clip.auto_save = false;
        m.clip.ocr_lang = "en".into();
        m.quota.refresh_secs = 300;
        m.quota.display_mode = "used".into();
        m.quota.alert_enabled = true;
        m.quota.alert_percent = 35;
        m.quota.forecast_warn = true;
        m.calendar.week_start = "sun".into();
        m.calendar.view = "list".into();
        m.agents.sound_min_secs = 90;
        m.agents.bridge_port = 17900;
        m.agents.notify_events = vec!["done".into(), "low_quota".into()];
        m.agents.quiet_hours = true;
        m.agents.quiet_start = "23:30".into();
        m.ui.paused = true;
        m.ui.wheel_speed = "fast".into();
        m.ui.fullscreen_avoid = FullscreenMode::Keep;
        m.updates.manifest_url = "https://example.com/atoll.json".into();
        let text = serde_json::to_string(&m).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.weather.unit, "f");
        assert_eq!(back.weather.refresh_min, 180);
        assert_eq!(back.stash.capture_types, vec!["text"]);
        assert_eq!(back.stash.max_text_mb, 16);
        assert_eq!(back.stash.max_storage_gb, 8);
        assert_eq!(back.search.scope, vec!["files", "ocr"]);
        assert_eq!(back.search.exclude_dirs, vec!["%TEMP%"]);
        assert_eq!(back.search.max_results, 50);
        assert_eq!(back.search.app_action, "new");
        assert_eq!(back.clip.save_dir, "D:\\Shots");
        assert_eq!(back.clip.format, "jpeg");
        assert_eq!(back.clip.keep_count, 120);
        assert!(!back.clip.auto_save);
        assert_eq!(back.clip.ocr_lang, "en");
        assert_eq!(back.quota.refresh_secs, 300);
        assert_eq!(back.quota.display_mode, "used");
        assert!(back.quota.alert_enabled);
        assert_eq!(back.quota.alert_percent, 35);
        assert!(back.quota.forecast_warn);
        assert_eq!(back.calendar.week_start, "sun");
        assert_eq!(back.calendar.view, "list");
        assert_eq!(back.agents.sound_min_secs, 90);
        assert_eq!(back.agents.bridge_port, 17900);
        assert_eq!(back.agents.notify_events, vec!["done", "low_quota"]);
        assert!(back.agents.quiet_hours);
        assert_eq!(back.agents.quiet_start, "23:30");
        assert!(back.ui.paused);
        assert_eq!(back.ui.wheel_speed, "fast");
        assert_eq!(back.ui.fullscreen_avoid, FullscreenMode::Keep);
        assert_eq!(back.updates.manifest_url, "https://example.com/atoll.json");
    }

    #[test]
    fn fullscreen_mode_accepts_legacy_bool_and_normalizes() {
        let t: Config = serde_json::from_str(r#"{"ui":{"fullscreen_avoid":true}}"#).unwrap();
        assert_eq!(t.ui.fullscreen_avoid, FullscreenMode::Hide);
        let f: Config = serde_json::from_str(r#"{"ui":{"fullscreen_avoid":false}}"#).unwrap();
        assert_eq!(f.ui.fullscreen_avoid, FullscreenMode::Off);
        let k: Config = serde_json::from_str(r#"{"ui":{"fullscreen_avoid":"keep"}}"#).unwrap();
        assert_eq!(k.ui.fullscreen_avoid, FullscreenMode::Keep);
        assert_eq!(serde_json::to_string(&FullscreenMode::Keep).unwrap(), "\"keep\"");
        // 老的完整 config.json（全字段字符串）里写成 "true"/"false" 也能读
        let s: Config = serde_json::from_str(r#"{"ui":{"fullscreen_avoid":"false"}}"#).unwrap();
        assert_eq!(s.ui.fullscreen_avoid, FullscreenMode::Off);
    }

    #[test]
    fn normalize_fixes_dirty_values() {
        let raw = r#"{
            "ui":{"wheel_speed":"warp","hover_expand_ms":99999,"hover_switch_ms":0,"lang":"fr"},
            "weather":{"unit":"kelvin","refresh_min":7},
            "quota":{"refresh_secs":12,"display_mode":"??","alert_percent":999},
            "calendar":{"week_start":"fri","view":"grid"},
            "clip":{"format":"webp","keep_count":2,"ocr_lang":"xx"},
            "search":{"scope":["files","nope","files"],"max_results":999,"app_action":"weird","exclude_dirs":["  "," C:\\Temp "]},
            "stash":{"capture_types":["text","bad"],"max_text_mb":0,"max_image_mb":999,"max_storage_gb":0},
            "agents":{"sound_min_secs":1,"bridge_port":80,"notify_events":["bad"],"quiet_start":"25:99"},
            "ui2":null
        }"#;
        let mut c: Config = serde_json::from_str(raw).unwrap();
        assert!(c.normalize());
        assert_eq!(c.ui.wheel_speed, "normal");
        assert_eq!(c.ui.hover_expand_ms, 1000);
        assert_eq!(c.ui.hover_switch_ms, 0);
        assert_eq!(c.ui.lang, "zh");
        assert_eq!(c.weather.unit, "c");
        assert_eq!(c.weather.refresh_min, 60);
        assert_eq!(c.quota.refresh_secs, 30);
        assert_eq!(c.quota.display_mode, "remaining");
        assert_eq!(c.quota.alert_percent, 100);
        assert_eq!(c.calendar.week_start, "mon");
        assert_eq!(c.calendar.view, "month");
        assert_eq!(c.clip.format, "png");
        assert_eq!(c.clip.keep_count, 5);
        assert_eq!(c.clip.ocr_lang, "zh-en");
        assert_eq!(c.search.scope, vec!["files"]);
        assert_eq!(c.search.max_results, 50);
        assert_eq!(c.search.app_action, "focus");
        assert_eq!(c.search.exclude_dirs, vec!["C:\\Temp"]);
        assert_eq!(c.stash.capture_types, vec!["text"]);
        assert_eq!(c.stash.max_text_mb, 1);
        assert_eq!(c.stash.max_image_mb, 50);
        assert_eq!(c.stash.max_storage_gb, 1);
        assert_eq!(c.agents.sound_min_secs, 5);
        assert_eq!(c.agents.bridge_port, 17850);
        assert_eq!(c.agents.notify_events, vec!["done", "wait", "error"]);
        assert_eq!(c.agents.quiet_start, "22:00");
        assert!(!c.normalize(), "归一化幂等");
    }

    #[test]
    fn page_defaults_returns_expected_subtrees() {
        let g = Config::page_defaults("general");
        assert_eq!(g["ui"]["hover_close_ms"], serde_json::Value::Null);
        assert!(g["ui"].get("hover_close_ms").is_none(), "general 页不重置悬停延迟");
        assert_eq!(g["privacy"], true);
        let d = Config::page_defaults("dock");
        assert_eq!(d["window"]["edge"], "top");
        assert_eq!(d["ui"]["hover_expand_ms"], 180);
        assert_eq!(d["ui"]["hover_switch_ms"], 70);
        let q = Config::page_defaults("quota");
        assert_eq!(q["quota"]["refresh_secs"], 30);
        assert_eq!(q["agents"]["quota_show_all"], true);
        let h = Config::page_defaults("hotkeys");
        assert_eq!(h["hotkeys"]["clip"], "Ctrl+Alt+S");
        assert_eq!(h["hotkeys"]["toggle_island"], "");
        let w = Config::page_defaults("weather");
        assert_eq!(w["weather"]["unit"], "c");
        assert_eq!(w["weather"]["refresh_min"], 60);
        let n = Config::page_defaults("network");
        assert_eq!(n["updates"]["enabled"], false);
        assert_eq!(Config::page_defaults("nope"), serde_json::json!({}));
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

    #[test]
    fn assistant_key_is_sealed_and_scrubbed_on_export() {
        let mut c = Config::default();
        c.assistant.api_key = "sk-ast-secret-789".into();
        c.clip.api_key = "sk-clip-secret-789".into();
        c.proxy_url = "http://bob:pw@127.0.0.1:7890".into();

        let sealed = c.sealed_clone().expect("加密应成功");
        #[cfg(windows)]
        {
            assert!(sealed.assistant.api_key.starts_with("dpapi:"));
            assert!(!sealed.assistant.api_key.contains("sk-ast-secret-789"));
        }
        let scrubbed = c.scrubbed_for_export();
        assert_eq!(scrubbed.assistant.api_key, "");
        assert_eq!(scrubbed.clip.api_key, "");
        assert_eq!(scrubbed.clip.zen_key, "");
        assert_eq!(scrubbed.proxy_url, "");
        assert!(!serde_json::to_string(&scrubbed).unwrap().contains(SECRET_MASK));

        let def = Config::page_defaults("assistant");
        assert!(def.get("assistant").is_some(), "assistant 页应支持恢复默认");
    }
}
