// 配置：一个 JSON 文件，位置 %APPDATA%\atoll\config.json
//
// 为什么放 APPDATA 而不是仓库里：位置、主题、左右显示这些是"这台机器的使用习惯"，
// 换台机器就该是默认值；仓库里只留默认值（`Config::default`）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BarCfg {
    /// 长条左侧显示什么，顺序即显示顺序
    pub left: Vec<String>,
    /// 长条右侧显示什么
    pub right: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WinCfg {
    /// 长条中心 x（逻辑像素）；None = 屏幕水平居中
    pub cx: Option<i32>,
    /// 长条顶边 y；0 = 贴屏幕顶
    pub cy: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WxCfg {
    pub lat: f64,
    pub lon: f64,
    pub place: String,
}

/// Agent 列表的顺序与隐藏（面板里 Agent 行右侧「⋯」改的就是这两个）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentsCfg {
    /// 被隐藏的应用名（本次不显示，数据照常刷新）
    pub hidden: Vec<String>,
    /// 自定义顺序（应用名）；不在表里的排在后面，保持默认相对顺序
    pub order: Vec<String>,
}

/// 截图（`clip`）的口径
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipCfg {
    /// 全局热键，写法如 "Alt+`"、"Ctrl+Shift+S"（解析见 engine/hotkey.rs）
    pub hotkey: String,
    /// 翻译走哪条通道："magpie"（本机 Magpie 网关，免 key）或 "zen"（OpenCode Zen，要 key）
    pub route: String,
    /// Magpie 网关地址（到 /v1 为止）；route=magpie 时用
    pub gw_base: String,
    /// Magpie 里选哪个路由组 / 模型（`group/xxx` 或 `auto/xxx`）；route=magpie 时用
    pub gw_model: String,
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
            hotkey: "Alt+`".into(),
            // 默认走本机 Magpie 网关：免 key、断网也能用本机模型，路 groups 在设置里换
            route: "magpie".into(),
            gw_base: "http://127.0.0.1:3425/v1".into(),
            gw_model: "auto/deepseek-v4.1-flash-1214".into(),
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
            hotkey: "Alt+S".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// "ink" / "porcelain" / null(跟系统)
    pub theme: Option<String>,
    pub bar: BarCfg,
    pub window: WinCfg,
    pub weather: WxCfg,
    /// Agent 行的顺序与隐藏
    pub agents: AgentsCfg,
    /// 截图（热键、翻译通道）
    pub clip: ClipCfg,
    /// 搜索小窗（热键）
    pub search: SearchCfg,
    /// 额度备注里对账号（邮箱/手机号）脱敏，默认开
    pub privacy: bool,
    /// 模块开关；没写就是模块自己的默认值
    pub modules: BTreeMap<String, bool>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: None,
            bar: BarCfg {
                // Agent 状态不在这里配：它固定在最左端（用户要求，见 docs/MODULE.md）
                left: Vec::new(),
                right: vec![
                    "calendar".into(),
                    "weather".into(),
                    "quota".into(),
                    "tray".into(),
                ],
            },
            window: WinCfg { cx: None, cy: 0 },
            weather: WxCfg {
                lat: 46.75,
                lon: 82.98,
                place: "塔城".into(),
            },
            modules: BTreeMap::new(),
            privacy: true,
            agents: AgentsCfg::default(),
            clip: ClipCfg::default(),
            search: SearchCfg::default(),
        }
    }
}

pub fn path() -> PathBuf {
    crate::engine::paths::config_file()
}

impl Config {
    pub fn load() -> Self {
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(text) => match serde_json::from_str::<Config>(&text) {
                Ok(c) => c,
                Err(e) => {
                    // 配置坏了不能让整个岛起不来：留个备份，用默认值继续
                    eprintln!("[atoll] 配置解析失败（用默认值）：{e}");
                    let _ = std::fs::rename(&p, p.with_extension("json.broken"));
                    Config::default()
                }
            },
            Err(_) => Config::default(),
        }
    }

    /// 原子写：先写同目录临时文件，再 rename 覆盖（写到一半崩了不会留下半截 JSON）
    pub fn save(&self) -> Result<(), String> {
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }
}
