//! 统一 Agent 注册表（v3 单一事实来源）
//!
//! `%APPDATA%\atoll\agents\<id>.json` 是唯一的「已添加 Agent 清单」；
//! 内置模板库只用于「本机发现」展示与「+ 添加」时生成初始 JSON，绝不自动上岛；
//! 首次启动自动把旧版 `config.agents.added` 与 `adapters/*.json` 无损迁移过来（幂等）。
//!
//! 为什么需要这一层：旧版存在 `icon::known()`、`agent_adapters::builtin_adapters()`、
//! `config.agents.added` 三套互相打架的名单，内置模板删不掉、删完又自己冒出来。
//! 注册表把「已添加」收敛到磁盘目录这一处事实，热加载（每次 list 直接读目录），
//! 内置模板不落盘、不进运行时列表。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::engine::paths;
use crate::modules::agent_adapters::{
    AgentAdapterSpec, IconRule, IoStreamRule, Probes, QuotaRule, UiaRule, WatchRule,
};

/// 注册表条目：一条已落盘的用户 Agent。
/// `builtin` 恒为 false（内置模板不落盘），保留字段仅为兼容旧 AdapterView 前端结构。
#[derive(Clone, Debug, Serialize)]
pub struct RegistryEntry {
    pub spec: AgentAdapterSpec,
    pub file_path: String,
    pub builtin: bool,
}

// 测试用目录注入（**线程局部**）：生产环境永远走 `paths::agents_dir()`。
//
// 为什么用 thread_local 而不是 OnceLock / 全局 Mutex：
//   · OnceLock 只能 set 一次，测试里 `set_dir(None)` 复位会静默失效，导致后续测试
//     永远读到第一个测试的临时目录（曾把 quota 的白名单断言搞挂）；
//   · 全局 Mutex 也挡不住并行测试互相串目录。
// thread_local 让每个测试线程各自隔离，且不影响其它线程读到真实目录。
thread_local! {
    static DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// 注册表目录（= `paths::agents_dir()`，`%APPDATA%\atoll\agents`）。
pub fn dir() -> PathBuf {
    DIR_OVERRIDE
        .with(|c| c.borrow().clone())
        .unwrap_or_else(paths::agents_dir)
}

/// 测试注入临时目录；生产代码不调用。
#[cfg(test)]
pub(crate) fn set_dir(path: Option<&Path>) {
    DIR_OVERRIDE.with(|c| *c.borrow_mut() = path.map(|p| p.to_path_buf()));
}

// 测试用旧配置文件 / 旧 adapters 目录注入（生产路径见 `paths`）。
#[cfg(test)]
thread_local! {
    static LEGACY_SOURCES: std::cell::RefCell<(Option<PathBuf>, Option<PathBuf>)> =
        const { std::cell::RefCell::new((None, None)) };
}

#[cfg(test)]
fn set_legacy(config: Option<&Path>, adapters: Option<&Path>) {
    LEGACY_SOURCES.with(|c| {
        *c.borrow_mut() = (
            config.map(|p| p.to_path_buf()),
            adapters.map(|p| p.to_path_buf()),
        );
    });
}

/// 文件名兜底：把显示名压成安全的稳定文件名（与旧 adapters 规则一致）。
fn safe_filename(app: &str) -> String {
    let mut out = String::new();
    for ch in app.trim().chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' || !ch.is_ascii() {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    let s: String = out.chars().take(48).collect();
    if s.is_empty() {
        "custom-agent".into()
    } else {
        s
    }
}

/// 校验落盘 id：严格白名单 `[A-Za-z0-9_-]{1,64}`，杜绝 `../`、路径分隔符或盘符穿越。
fn validate_id(id: &str) -> Result<String, String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 64 {
        return Err("Agent ID 长度需在 1~64 字符之间".into());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Agent ID 仅允许字母、数字、短横线与下划线".into());
    }
    Ok(id.to_string())
}

/// 解析落盘 id：优先校验 `spec.id`（严格 ASCII 白名单），为空时回退显示名的安全文件名（允许中文，禁止路径分隔符与 `..`）。
fn resolve_id(spec: &AgentAdapterSpec) -> Result<String, String> {
    let id = spec.id.trim();
    if id.is_empty() {
        let fallback = safe_filename(&spec.app);
        if fallback.contains('/')
            || fallback.contains('\\')
            || fallback.contains("..")
            || fallback.contains(':')
        {
            return Err("非法的 Agent 文件名".into());
        }
        Ok(fallback)
    } else {
        validate_id(id)
    }
}

fn is_valid_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7 && b[0] == b'#' && b[1..].iter().all(|c| c.is_ascii_hexdigit())
}

/// 规整入库/落盘前的字段：去空白、去掉进程名 `.exe`、补齐首字母徽章、校验品牌色。
fn normalize_spec(spec: &mut AgentAdapterSpec) {
    spec.app = spec.app.trim().to_string();
    spec.process = spec.process.trim().trim_end_matches(".exe").to_string();
    if spec.letter.trim().is_empty() {
        spec.letter = spec.display_letter();
    }
    if let Some(ref c) = spec.brand_color {
        let t = c.trim();
        if is_valid_hex_color(t) {
            spec.brand_color = Some(t.to_string());
        } else {
            spec.brand_color = None;
        }
    }
}

/// 读取单个 JSON 文件并解析为条目；坏文件/空应用名一律跳过（不阻塞整目录）。
fn load_one(p: &Path) -> Option<RegistryEntry> {
    let raw = fs::read_to_string(p).ok()?;
    let mut spec = serde_json::from_str::<AgentAdapterSpec>(&raw).ok()?;
    normalize_spec(&mut spec);
    if spec.app.is_empty() {
        return None;
    }
    Some(RegistryEntry {
        spec,
        file_path: p.display().to_string(),
        builtin: false,
    })
}

/// 只读 `agents/*.json`（热加载）：每次调用直接扫目录，不做内存缓存，保证外部手改即时生效。
pub fn list() -> Vec<RegistryEntry> {
    let mut out: Vec<RegistryEntry> = Vec::new();
    let dir = dir();
    let Ok(rd) = fs::read_dir(&dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Some(entry) = load_one(&p) {
            out.push(entry);
        }
    }
    out.sort_by(|a, b| a.spec.app.cmp(&b.spec.app));
    // 按显示名去重（忽略大小写）：若磁盘上因历史迁移存在同名重复文件，只保留一份
    // 优先保留带非空 spec.id 或文件名非 custom-agent.json 的条目
    let mut deduped: Vec<RegistryEntry> = Vec::with_capacity(out.len());
    for entry in out {
        let key = entry.spec.app.to_ascii_lowercase();
        if let Some(prev) = deduped
            .iter_mut()
            .find(|e| e.spec.app.to_ascii_lowercase() == key)
        {
            let prev_is_generic = prev.file_path.ends_with("custom-agent.json");
            let cur_is_generic = entry.file_path.ends_with("custom-agent.json");
            let prefer_cur = (prev_is_generic && !cur_is_generic)
                || (prev.spec.id.trim().is_empty() && !entry.spec.id.trim().is_empty());
            if prefer_cur {
                *prev = entry;
            }
        } else {
            deduped.push(entry);
        }
    }
    deduped
}

/// 按 id 或显示名查找（忽略大小写）；同时兼容进程名匹配。
pub fn get(app_or_id: &str) -> Option<RegistryEntry> {
    let key = app_or_id.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    list().into_iter().find(|e| {
        e.spec.id.to_ascii_lowercase() == key
            || e.spec.app.to_ascii_lowercase() == key
            || e.spec.process.to_ascii_lowercase() == key
    })
}

/// 原子写 `agents/<id>.json`（先写 `.tmp` 再 rename，避免半截文件被热加载读到）。
pub fn save(mut spec: AgentAdapterSpec) -> Result<String, String> {
    normalize_spec(&mut spec);
    if spec.app.is_empty() {
        return Err("Agent 名称不能为空".into());
    }
    if spec.process.is_empty() && spec.watch.is_none() {
        return Err("至少需要填写进程名或监控文件路径".into());
    }
    write_spec_atomic(&spec)
}

/// 原子写任意规格（允许纯信号 / 网页桥接型 Agent 不填进程名，供 `--connect` 与自动注册使用）。
pub fn save_any(mut spec: AgentAdapterSpec) -> Result<String, String> {
    normalize_spec(&mut spec);
    if spec.app.is_empty() {
        return Err("Agent 名称不能为空".into());
    }
    write_spec_atomic(&spec)
}

fn write_spec_atomic(spec: &AgentAdapterSpec) -> Result<String, String> {
    let dir = dir();
    fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    let id = resolve_id(spec)?;
    let path = dir.join(format!("{id}.json"));
    if path.parent() != Some(dir.as_path()) {
        return Err("非法的 Agent 目标路径".into());
    }
    let text = serde_json::to_string_pretty(spec).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &text).map_err(|e| format!("写入失败：{e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("落盘失败：{e}"))?;
    Ok(path.display().to_string())
}

/// 收到真实 `/signal` 或 Web Bridge 事件时，如该 Agent 尚未登记在 `agents/*.json`，
/// 自动落盘一条注册表记录，确保「设置 → 我的 Agent」立刻能看到并管理它。
/// 返回 `true` 表示本次新登记了记录。
pub fn ensure_registered_signal(
    app: &str,
    exe: Option<&str>,
    icon_data_url: Option<&str>,
) -> bool {
    #[cfg(test)]
    if DIR_OVERRIDE.with(|c| c.borrow().is_none()) {
        return false;
    }
    let app = app.trim();
    if app.is_empty() || get(app).is_some() {
        return false;
    }
    let mut spec = template_for(app).unwrap_or_else(|| AgentAdapterSpec {
        id: String::new(),
        app: app.to_string(),
        letter: String::new(),
        process: exe
            .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
            .unwrap_or("")
            .to_string(),
        aliases: Vec::new(),
        desktop: false,
        enabled: true,
        brand_color: None,
        uwp_host: false,
        package_family: None,
        uia: None,
        watch: None,
        quota: None,
        icon: None,
        probes: None,
        notes: Some("通过桥接信号自动接入".into()),
    });
    spec.app = app.to_string();
    if exe.is_some() || icon_data_url.is_some() {
        let mut ic = spec.icon.unwrap_or(IconRule {
            path: None,
            data_url: None,
            exe: None,
        });
        if ic.exe.is_none() {
            ic.exe = exe.map(|s| s.to_string());
        }
        if ic.data_url.is_none() {
            ic.data_url = icon_data_url.map(|s| s.to_string());
        }
        spec.icon = Some(ic);
    }
    save_any(spec).is_ok()
}

/// 真删文件（能加就能删）；找不到文件返回 Err，不静默成功。
pub fn remove(app_or_id: &str) -> Result<String, String> {
    let key = app_or_id.trim().to_ascii_lowercase();
    if key.is_empty() {
        return Err("未指定要移除的 Agent".into());
    }
    let entry = list()
        .into_iter()
        .find(|e| e.spec.id.to_ascii_lowercase() == key || e.spec.app.to_ascii_lowercase() == key)
        .ok_or_else(|| format!("未找到 {app_or_id} 的配置文件（内置模板不可删除）"))?;
    let p = PathBuf::from(&entry.file_path);
    fs::remove_file(&p).map_err(|e| format!("删除失败：{e}"))?;
    Ok(format!("已移除 Agent：{}", entry.spec.app))
}

/// 内置只读模板库（Coding / IDE / GUI Agent）。
/// 仅用于「本机发现」展示与「+ 添加」生成初始 JSON，绝不自动上岛。
pub fn templates() -> Vec<AgentAdapterSpec> {
    let la = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let exe_in_la = |rel: &str| {
        if la.is_empty() {
            None
        } else {
            Some(format!("{la}\\{rel}"))
        }
    };
    let simple = |id: &str,
                  app: &str,
                  letter: &str,
                  process: &str,
                  aliases: &[&str],
                  desktop: bool,
                  color: &str,
                  exe: Option<String>,
                  pkg: Option<&str>,
                  notes: &str| AgentAdapterSpec {
        id: id.into(),
        app: app.into(),
        letter: letter.into(),
        process: process.into(),
        aliases: aliases.iter().map(|s| (*s).into()).collect(),
        desktop,
        enabled: true,
        brand_color: Some(color.into()),
        uwp_host: false,
        package_family: pkg.map(|s| s.into()),
        uia: None,
        watch: None,
        quota: None,
        icon: exe.map(|e| IconRule {
            path: None,
            data_url: None,
            exe: Some(e),
        }),
        probes: None,
        notes: Some(notes.into()),
    };

    vec![
        simple(
            "claude",
            "Claude Code",
            "C",
            "claude",
            &["claude-code"],
            false,
            "#D97757",
            exe_in_la("AnthropicClaude\\claude.exe"),
            None,
            "极速 CLI Hook + 本地 JSONL 探针（支持岛内直批与官方 5h/7d 额度）",
        ),
        simple(
            "codex",
            "Codex",
            "X",
            "codex",
            &["codex-cli"],
            false,
            "#10A37F",
            exe_in_la("Programs\\codex\\Codex.exe"),
            None,
            "极速 CLI Hook + 本地 JSONL 探针（支持 ChatGPT 5h/7d 额度）",
        ),
        simple(
            "cursor",
            "Cursor",
            "R",
            "cursor",
            &[],
            true,
            "#2563EB",
            exe_in_la("Programs\\cursor\\Cursor.exe"),
            None,
            "Cursor Hooks + 本机免登额度与工作区统计",
        ),
        simple(
            "opencode",
            "OpenCode",
            "O",
            "opencode-desktop",
            &["opencode"],
            true,
            "#6366F1",
            exe_in_la("Programs\\ai.opencode.desktop\\opencode-desktop.exe"),
            None,
            "内置只读 SQLite 多会话探针 + 本地词元与多供应商 API 余额",
        ),
        simple(
            "antigravity",
            "Antigravity",
            "A",
            "antigravity",
            &["agy", "antigravity ide"],
            true,
            "#4285F4",
            exe_in_la("Programs\\antigravity\\Antigravity.exe"),
            None,
            "原生 Hook + SQLite/Protobuf 语义探针（运行/等审批/等输入/完成/报错）+ 本机额度",
        ),
        AgentAdapterSpec {
            id: "deepseek".into(),
            app: "DeepSeek".into(),
            letter: "D".into(),
            process: "deepseek".into(),
            aliases: vec!["deepseek-desktop".into(), "deepseek-cli".into()],
            desktop: true,
            enabled: true,
            brand_color: Some("#4D6BFE".into()),
            uwp_host: false,
            package_family: None,
            uia: Some(UiaRule {
                busy_buttons: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "Stop".into(),
                    "Stop generating".into(),
                ],
                wait_buttons: vec!["继续生成".into(), "确认".into(), "允许".into()],
                busy_match: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "Stop".into(),
                ],
                wait_match: vec!["继续生成".into(), "确认".into(), "允许".into()],
                busy_automation_ids: vec!["stop-button".into(), "stop-generate".into()],
                wait_automation_ids: Vec::new(),
                control_types: vec!["Button".into(), "Custom".into(), "Group".into()],
                region: "bottom".into(),
                wake_chromium: true,
                uwp_corewindow: false,
                busy_when_disabled: false,
                scan_limit: 400,
            }),
            watch: None,
            quota: Some(QuotaRule {
                kind: "api_key".into(),
                provider: "deepseek".into(),
                paths: Vec::new(),
            }),
            icon: None,
            probes: Some(Probes {
                uia: None,
                io_stream: Some(IoStreamRule {
                    enabled: true,
                    include_child_processes: true,
                    min_bytes_per_sec: 8_192,
                    max_bytes_per_sec: 600_000,
                    min_ops_per_sec: 12,
                    enter_secs: 3,
                    exit_secs: 3,
                }),
                watch: None,
                title: None,
            }),
            notes: Some(
                "DeepSeek 统一探针：网页版 SSE 流（chat.deepseek.com）+ 桌面端 UIA / IO 流脉冲".into(),
            ),
        },
        AgentAdapterSpec {
            id: "gemini".into(),
            app: "Gemini".into(),
            letter: "G".into(),
            process: "gemini".into(),
            aliases: vec!["gemini-cli".into()],
            desktop: true,
            enabled: true,
            brand_color: Some("#3B82F6".into()),
            uwp_host: false,
            package_family: Some("Google.Gemini*".into()),
            uia: Some(UiaRule {
                busy_buttons: vec![
                    "停止生成".into(),
                    "Stop generating".into(),
                    "Stop".into(),
                ],
                wait_buttons: vec!["确认".into(), "允许".into(), "Approve".into()],
                busy_match: vec!["停止生成".into(), "Stop generating".into(), "Stop".into()],
                wait_match: vec!["确认".into(), "允许".into(), "Approve".into()],
                busy_automation_ids: Vec::new(),
                wait_automation_ids: Vec::new(),
                control_types: vec!["Button".into(), "Custom".into(), "Group".into()],
                region: "bottom".into(),
                wake_chromium: true,
                uwp_corewindow: false,
                busy_when_disabled: false,
                scan_limit: 400,
            }),
            watch: None,
            quota: None,
            icon: None,
            probes: Some(Probes {
                uia: None,
                io_stream: Some(IoStreamRule {
                    enabled: true,
                    include_child_processes: true,
                    min_bytes_per_sec: 8_192,
                    max_bytes_per_sec: 600_000,
                    min_ops_per_sec: 12,
                    enter_secs: 3,
                    exit_secs: 3,
                }),
                watch: None,
                title: None,
            }),
            notes: Some(
                "Gemini 统一探针：CLI Hook + 本地聊天语义解析 + 网页版 SSE 流（gemini.google.com / aistudio）".into(),
            ),
        },
        simple(
            "windsurf",
            "Windsurf",
            "W",
            "windsurf",
            &[],
            true,
            "#06B6D4",
            exe_in_la("Programs\\Windsurf\\Windsurf.exe"),
            None,
            "Cascade Hooks + 本地套餐积分读取",
        ),
        simple(
            "kiro",
            "Kiro",
            "K",
            "kiro",
            &[],
            true,
            "#8B5CF6",
            exe_in_la("Programs\\Kiro\\Kiro.exe"),
            None,
            "Kiro 桌面端进程感知 + 本地 OAuth 积分额度",
        ),
        simple(
            "trae",
            "Trae",
            "T",
            "trae",
            &[],
            true,
            "#14B8A6",
            exe_in_la("Programs\\Trae\\Trae.exe"),
            None,
            "Trae 桌面端进程感知 + 月度额度与积分",
        ),
        simple(
            "trae_cn",
            "Trae CN",
            "T",
            "trae cn",
            &["trae"],
            true,
            "#14B8A6",
            exe_in_la("Programs\\Trae CN\\Trae CN.exe"),
            None,
            "Trae CN 桌面端进程感知 + 月度额度与积分",
        ),
        AgentAdapterSpec {
            id: "doubao".into(),
            app: "豆包".into(),
            letter: "豆".into(),
            process: "doubao".into(),
            aliases: vec!["doubao_webview".into()],
            desktop: true,
            enabled: true,
            brand_color: Some("#3B82F6".into()),
            uwp_host: false,
            package_family: None,
            uia: Some(UiaRule {
                busy_buttons: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "停止回答".into(),
                    "取消生成".into(),
                    "Stop".into(),
                ],
                wait_buttons: vec!["继续生成".into(), "确认".into(), "允许".into()],
                busy_match: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "停止回答".into(),
                    "取消生成".into(),
                    "Stop".into(),
                ],
                wait_match: vec!["继续生成".into(), "确认".into(), "允许".into()],
                busy_automation_ids: vec!["stop-generate".into(), "stop_btn".into()],
                wait_automation_ids: Vec::new(),
                control_types: vec!["Button".into(), "Custom".into(), "Group".into()],
                region: "bottom".into(),
                wake_chromium: true,
                uwp_corewindow: false,
                busy_when_disabled: false,
                scan_limit: 400,
            }),
            watch: Some(WatchRule {
                paths: vec![
                    "%LOCALAPPDATA%\\Doubao\\User Data\\Default\\IndexedDB\\*\\*.log".into(),
                ],
            }),
            quota: Some(QuotaRule {
                kind: "none".into(),
                provider: String::new(),
                paths: Vec::new(),
            }),
            icon: Some(IconRule {
                path: None,
                data_url: None,
                exe: Some("%LOCALAPPDATA%\\Doubao\\Application\\app\\Doubao.exe".into()),
            }),
            probes: Some(Probes {
                uia: None,
                io_stream: Some(IoStreamRule {
                    enabled: true,
                    include_child_processes: true,
                    min_bytes_per_sec: 8_192,
                    max_bytes_per_sec: 600_000,
                    min_ops_per_sec: 12,
                    enter_secs: 3,
                    exit_secs: 3,
                }),
                watch: Some(WatchRule {
                    paths: vec![
                        "%LOCALAPPDATA%\\Doubao\\User Data\\Default\\IndexedDB\\*\\*.log".into(),
                    ],
                }),
                title: None,
            }),
            notes: Some(
                "豆包桌面端：UIA 按钮识别 + 进程树 I/O 流式脉冲兜底，最小化也能识别生成中".into(),
            ),
        },
        AgentAdapterSpec {
            id: "muse".into(),
            app: "Muse".into(),
            letter: "M".into(),
            process: "muse".into(),
            aliases: Vec::new(),
            desktop: true,
            enabled: true,
            brand_color: Some("#0EA5E9".into()),
            uwp_host: true,
            package_family: Some("Facebook.Muse_*".into()),
            uia: Some(UiaRule {
                busy_buttons: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "Stop".into(),
                    "Cancel".into(),
                    "取消".into(),
                ],
                wait_buttons: vec![
                    "确认".into(),
                    "允许".into(),
                    "Approve".into(),
                    "Continue".into(),
                ],
                busy_match: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "Stop".into(),
                    "Cancel".into(),
                    "取消".into(),
                ],
                wait_match: vec!["确认".into(), "允许".into(), "Approve".into(), "Continue".into()],
                busy_automation_ids: Vec::new(),
                wait_automation_ids: Vec::new(),
                control_types: vec!["Button".into(), "Custom".into(), "ProgressBar".into()],
                region: "bottom".into(),
                wake_chromium: false,
                uwp_corewindow: true,
                busy_when_disabled: false,
                scan_limit: 400,
            }),
            watch: Some(WatchRule {
                paths: vec![
                    "%LOCALAPPDATA%\\Packages\\Facebook.Muse_*\\LocalState\\*\\*.log".into(),
                    "%LOCALAPPDATA%\\Packages\\Facebook.Muse_*\\LocalState\\*.db-wal".into(),
                ],
            }),
            quota: Some(QuotaRule {
                kind: "none".into(),
                provider: String::new(),
                paths: Vec::new(),
            }),
            icon: Some(IconRule {
                path: None,
                data_url: None,
                exe: None,
            }),
            probes: Some(Probes {
                uia: None,
                io_stream: Some(IoStreamRule {
                    enabled: true,
                    include_child_processes: true,
                    min_bytes_per_sec: 8_192,
                    max_bytes_per_sec: 600_000,
                    min_ops_per_sec: 12,
                    enter_secs: 3,
                    exit_secs: 3,
                }),
                watch: Some(WatchRule {
                    paths: vec![
                        "%LOCALAPPDATA%\\Packages\\Facebook.Muse_*\\LocalState\\*\\*.log".into(),
                        "%LOCALAPPDATA%\\Packages\\Facebook.Muse_*\\LocalState\\*.db-wal".into(),
                    ],
                }),
                title: None,
            }),
            notes: Some(
                "Muse 商店版：穿透 ApplicationFrameHost 与 CoreWindow，识别生成中按钮与流式脉冲".into(),
            ),
        },
    ]
}

/// 按 id / 显示名 / 进程名查内置模板（仅用于已有的核心模板；任意新 Agent 无需预设即可通过 `--connect` 或 `/signal` 接入）。
pub fn template_for(id_or_app: &str) -> Option<AgentAdapterSpec> {
    let key = id_or_app.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    templates().into_iter().find(|b| {
        b.id.to_ascii_lowercase() == key
            || b.app.to_ascii_lowercase() == key
            || b.process.to_ascii_lowercase() == key
    })
}

/// 一次性幂等迁移：旧 `config.agents.added` 命中内置模板的生成对应 `agents/<id>.json`；
/// 旧 `adapters/*.json` 无损迁到 `agents/`。
///
/// 为什么幂等：线程局部标记保证每个线程只跑一次；落盘前再检查目标文件是否已存在，
/// 重复调用不会覆盖用户后来手改的配置。旧 `adapters/` 文件保留不删（安全回退）。
pub fn migrate_once() {
    // 幂等标记同样用 thread_local：测试里不同线程各自注入临时目录，
    // 进程级 OnceLock 会让后跑的测试直接跳过迁移（断言必挂）。生产只在启动线程调一次。
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if DONE.with(|c| c.replace(true)) {
        return;
    }
    {
        let mut copied = 0usize;
        let agents = dir();
        let _ = fs::create_dir_all(&agents);

        // 测试可注入旧配置/旧 adapters 目录；生产走 paths 的真实路径。
        #[cfg(test)]
        let (cfg_path, legacy_dir) =
            LEGACY_SOURCES.with(|c| c.borrow().clone());
        #[cfg(not(test))]
        let (cfg_path, legacy_dir) = (None, None);

        // 1. 旧 config.agents.added：对内置 Coding/GUI 模板生成对应 agents/<id>.json
        let cfg_source = cfg_path.unwrap_or_else(paths::config_file);
        if let Ok(cfg_text) = fs::read_to_string(&cfg_source) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&cfg_text) {
                if let Some(added) = v.pointer("/agents/added").and_then(|x| x.as_array()) {
                    for name in added.iter().filter_map(|x| x.as_str()) {
                        let name = name.trim();
                        if name.is_empty() {
                            continue;
                        }
                        if let Some(tpl) = template_for(name) {
                            let Ok(id) = resolve_id(&tpl) else {
                                continue;
                            };
                            let target = agents.join(format!("{id}.json"));
                            if !target.exists() && save(tpl).is_ok() {
                                copied += 1;
                            }
                        }
                    }
                }
            }
        }

        // 2. 旧 adapters/*.json → agents/（字段原样保留；坏文件跳过；旧文件不删）
        let adapters = legacy_dir.unwrap_or_else(paths::adapters_dir);
        if let Ok(rd) = fs::read_dir(&adapters) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let Ok(raw) = fs::read_to_string(&p) else {
                    continue;
                };
                let Ok(mut spec) = serde_json::from_str::<AgentAdapterSpec>(&raw) else {
                    continue;
                };
                normalize_spec(&mut spec);
                if spec.app.is_empty() {
                    continue;
                }
                let Ok(id) = resolve_id(&spec) else {
                    continue;
                };
                let target = agents.join(format!("{id}.json"));
                if !target.exists() && save(spec).is_ok() {
                    copied += 1;
                }
            }
        }

        crate::host::log_line(&format!(
            "[agents] 注册表一次性迁移完成：写入 {copied} 份 agents/*.json"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atoll-registry-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_list_get_round_trip() {
        let dir = temp_dir("rt");
        set_dir(Some(&dir));

        let tpl = template_for("doubao").expect("内置豆包模板必须存在");
        save(tpl).expect("保存模板应成功");

        let all = list();
        assert_eq!(all.len(), 1, "落盘一份后 list 应只有一条");
        let got = get("豆包").expect("按显示名应查到");
        assert_eq!(got.spec.app, "豆包");
        assert!(got.file_path.ends_with("doubao.json"));
        assert!(!got.builtin, "落盘条目不能标内置");

        // 大小写 / id 都能查到
        assert!(get("DOUBAO").is_some());
        assert!(get("doubao").is_some());

        set_dir(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_deletes_file_and_errors_when_missing() {
        let dir = temp_dir("rm");
        set_dir(Some(&dir));

        let tpl = template_for("muse").expect("内置 Muse 模板必须存在");
        save(tpl).unwrap();
        assert!(dir.join("muse.json").is_file());

        remove("Muse").expect("删除已落盘条目应成功");
        assert!(!dir.join("muse.json").is_file(), "文件必须真删掉");

        // 找不到文件必须返回 Err，不能静默成功
        assert!(remove("Muse").is_err());

        set_dir(None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn templates_cover_builtin_gui_agents() {
        let names: Vec<String> = templates().iter().map(|s| s.app.clone()).collect();
        assert!(names.contains(&"豆包".to_string()));
        assert!(names.contains(&"Muse".to_string()));
        assert!(template_for("muse").is_some());
        assert!(template_for("不存在的").is_none());
    }

    #[test]
    fn migrate_once_is_idempotent_and_keeps_old_files() {
        let dir = temp_dir("mig");
        let old_adapters = dir.join("adapters");
        fs::create_dir_all(&old_adapters).unwrap();
        let agents = dir.join("agents");
        fs::create_dir_all(&agents).unwrap();
        let cfg_dir = dir.join("config");
        fs::create_dir_all(&cfg_dir).unwrap();

        // 旧 adapters 里放一份自定义适配器
        let legacy = serde_json::json!({
            "app": "Kimi",
            "letter": "K",
            "process": "kimi",
            "desktop": true,
            "enabled": true,
        })
        .to_string();
        fs::write(old_adapters.join("kimi.json"), legacy).unwrap();

        // 配置文件旧 added 名单指向内置模板
        let config = serde_json::json!({
            "agents": { "added": ["豆包"], "hidden": [] }
        })
        .to_string();
        fs::write(cfg_dir.join("config.json"), config).unwrap();

        set_dir(Some(&agents));
        set_legacy(Some(&cfg_dir.join("config.json")), Some(&old_adapters));
        migrate_once();
        migrate_once();

        let migrated: Vec<String> = list().iter().map(|e| e.spec.app.clone()).collect();
        assert!(migrated.contains(&"Kimi".to_string()), "旧 adapters 适配器必须迁入 agents/");
        assert!(migrated.contains(&"豆包".to_string()), "旧 added 内置模板必须迁入 agents/");

        // 旧 adapters 文件保留不删（安全）
        assert!(old_adapters.join("kimi.json").is_file(), "旧 adapters 文件必须保留");

        set_dir(None);
        set_legacy(None, None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generic_agent_signal_auto_register_without_preset() {
        assert!(template_for("BrandNewAI").is_none(), "任意新 Agent 不需要内置预设");

        let dir = std::env::temp_dir().join(format!(
            "atoll-reg-sig-{}",
            crate::engine::clock::unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        set_dir(Some(&dir));

        assert!(ensure_registered_signal("BrandNewAI", None, None));
        assert!(!ensure_registered_signal("BrandNewAI", None, None));
        assert!(get("BrandNewAI").is_some());

        set_dir(None);
        let _ = fs::remove_dir_all(&dir);
    }
}
