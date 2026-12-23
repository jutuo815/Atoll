// 标准化声明式 Agent 适配器引擎（v3）。
//
// 不再为一个新 Agent 写一套定制 Rust 代码：任何闭源 GUI 客户端（豆包 / Muse / Kimi / 元宝 /
// ChatGPT 桌面版）或写本地日志 / 数据库的软件，只需一份标准 JSON 即可接入。
// v3 探针分四层：uia（窗口无障碍）/ io_stream（进程树流式脉冲）/ watch（文件写入）/ title（标题匹配）。
//
// 运行时清单单一事实来源是 `agent_registry`（`%APPDATA%\atoll\agents\<id>.json`）；
// 内置模板库只用于「本机发现」与「+ 添加」，**不再自动并入运行时列表**。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::modules::agent_probes::{file_sig, WriteWatch};
use crate::modules::agentbridge;
use crate::modules::agent_io::{self};
use crate::modules::agent_uia::{self, UiaControl, UiaSnapshot};

// ── 探针置信度（与契约 §2.3 常量对齐；低置信层进入需连续确认，由状态机防抖）─────────
pub const CONF_UIA: u8 = 70;
pub const CONF_WATCH: u8 = 60;
pub const CONF_IO: u8 = 50;
pub const CONF_TITLE: u8 = 40;

// ── v3 规则结构 ────────────────────────────────────────────────────────────────

/// 图标规则：本地路径 / data URL / 已知 exe 三选一（路径支持 %VAR% 展开）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct IconRule {
    pub path: Option<String>,
    pub data_url: Option<String>,
    pub exe: Option<String>,
}

/// v1 兼容：监控文件写入（支持环境变量 + * 通配符）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchRule {
    pub paths: Vec<String>,
}

/// v1 不变：额度规则
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QuotaRule {
    /// "none" | "api_key" | "jsonl"
    pub kind: String,
    /// kind == "api_key" 时指定 provider
    pub provider: String,
    /// kind == "jsonl" 时指定日志目录列表
    pub paths: Vec<String>,
}

/// UIA 规则：v1 按钮名 + v2 多属性 / 多类型 / 区域 / 反选
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct UiaRule {
    // ── v1 兼容 ──
    /// 窗口中出现这些名称的按钮即判定为「正在干活 (run)」
    pub busy_buttons: Vec<String>,
    /// 窗口中出现这些名称的按钮即判定为「等你处理 (wait)」
    pub wait_buttons: Vec<String>,
    // ── v2 扩展 ──
    /// 匹配 CurrentName / HelpText / ClassName / AriaRole（子串，忽略大小写）
    pub busy_match: Vec<String>,
    pub wait_match: Vec<String>,
    /// 匹配 CurrentAutomationId
    pub busy_automation_ids: Vec<String>,
    pub wait_automation_ids: Vec<String>,
    /// 关注的控件类型；空走默认 [Button, Custom, Group, Image, ProgressBar, Text]
    pub control_types: Vec<String>,
    /// "all" | "bottom"（默认底部 35%）| "top"
    pub region: String,
    /// 扫描前 SendMessageTimeoutW(WM_GETOBJECT) 唤醒 Chromium/Electron/WebView2 无障碍树
    pub wake_chromium: bool,
    /// 穿透 ApplicationFrameHost 找 Windows.UI.Core.CoreWindow 子窗口取真实 PID
    pub uwp_corewindow: bool,
    /// 反选规则：等待类按钮 IsEnabled==false（发送置灰）也算 busy
    pub busy_when_disabled: bool,
    /// 单次最多检查的控件数；0 走默认 400
    pub scan_limit: u32,
}

impl Default for UiaRule {
    fn default() -> Self {
        Self {
            busy_buttons: Vec::new(),
            wait_buttons: Vec::new(),
            busy_match: Vec::new(),
            wait_match: Vec::new(),
            busy_automation_ids: Vec::new(),
            wait_automation_ids: Vec::new(),
            control_types: Vec::new(),
            region: "bottom".into(),
            wake_chromium: true,
            uwp_corewindow: false,
            busy_when_disabled: false,
            scan_limit: 0,
        }
    }
}

/// 进程树流式脉冲规则
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct IoStreamRule {
    /// 是否启用 io_stream 层
    pub enabled: bool,
    /// 递归进程树（含 network.mojom / msedgewebview2 子进程）
    pub include_child_processes: bool,
    /// 下行字节 / 秒 下限（默认 256）
    pub min_bytes_per_sec: u64,
    /// 下行字节 / 秒 上限（默认 600_000；超过视为大文件下载 / 更新，忽略）
    pub max_bytes_per_sec: u64,
    /// 操作次数 / 秒 下限（默认 4）
    pub min_ops_per_sec: u64,
    /// 连续 N 秒脉冲才进入 run（默认 2）
    pub enter_secs: u32,
    /// 连续 N 秒静默才退出 run（默认 3）
    pub exit_secs: u32,
}

impl Default for IoStreamRule {
    fn default() -> Self {
        Self {
            enabled: false,
            include_child_processes: true,
            min_bytes_per_sec: 256,
            max_bytes_per_sec: 600_000,
            min_ops_per_sec: 4,
            enter_secs: 2,
            exit_secs: 3,
        }
    }
}

/// 窗口标题规则
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleRule {
    /// 窗口标题含这些词 → run
    pub busy_patterns: Vec<String>,
    /// 窗口标题含这些词 → wait
    pub wait_patterns: Vec<String>,
}

/// 四层探针规则汇总（v1 的 uia / watch 读取时自动并入这里）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Probes {
    pub uia: Option<UiaRule>,
    pub io_stream: Option<IoStreamRule>,
    pub watch: Option<WatchRule>,
    pub title: Option<TitleRule>,
}

/// Agent 规格（v3）
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentAdapterSpec {
    // ── v1 既有字段（语义不变，JSON 名不变）──
    pub app: String,
    pub letter: String,
    pub process: String,
    pub aliases: Vec<String>,
    pub desktop: bool,
    pub enabled: bool,
    /// v1 字段：读取时自动并入 probes.uia
    pub uia: Option<UiaRule>,
    /// v1 字段：读取时自动并入 probes.watch
    pub watch: Option<WatchRule>,
    pub quota: Option<QuotaRule>,

    // ── v2/v3 新增 ──
    /// 稳定 id；为空时 = safe_filename(app)
    pub id: String,
    /// "#RRGGBB"；缺省时按 app 名哈希生成低饱和度色
    pub brand_color: Option<String>,
    /// 顶层窗口属于 ApplicationFrameHost（UWP/MSIX）
    pub uwp_host: bool,
    /// 如 "Facebook.Muse_*"（支持 * 通配）
    pub package_family: Option<String>,
    pub icon: Option<IconRule>,
    pub probes: Option<Probes>,
    /// 给用户看的一句话说明
    pub notes: Option<String>,
}

impl Default for AgentAdapterSpec {
    fn default() -> Self {
        Self {
            app: String::new(),
            letter: String::new(),
            process: String::new(),
            aliases: Vec::new(),
            desktop: true,
            enabled: true,
            uia: None,
            watch: None,
            quota: None,
            id: String::new(),
            brand_color: None,
            uwp_host: false,
            package_family: None,
            icon: None,
            probes: None,
            notes: None,
        }
    }
}

impl AgentAdapterSpec {
    /// 进程匹配键：小写、去掉 .exe、去重
    pub fn process_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for k in std::iter::once(self.process.as_str()).chain(self.aliases.iter().map(|s| s.as_str())) {
            let clean = k.trim().trim_end_matches(".exe").to_ascii_lowercase();
            if !clean.is_empty() && !out.contains(&clean) {
                out.push(clean);
            }
        }
        out
    }

    pub fn display_letter(&self) -> String {
        let l = self.letter.trim();
        if !l.is_empty() {
            return l.chars().take(1).collect();
        }
        self.app
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into())
    }

    /// 合并 v1 字段到 probes：v3 规则优先；v1 的 uia / watch 作为兜底自动并入。
    pub fn merged_probes(&self) -> Probes {
        let p = self.probes.clone().unwrap_or_default();
        Probes {
            uia: p.uia.or(self.uia.clone()),
            io_stream: p.io_stream,
            watch: p.watch.or(self.watch.clone()),
            title: p.title,
        }
    }
}

/// 运行时视图（注册表条目 + 旧前端兼容字段）
#[derive(Clone, Debug, Serialize)]
pub struct AdapterView {
    pub spec: AgentAdapterSpec,
    pub builtin: bool,
    pub file_path: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RunningAppOption {
    pub process: String,
    pub title: String,
}

/// 探测结论：state + activity + 命中层 + 置信度
#[derive(Clone, Debug)]
pub struct AdapterProbeResult {
    /// "wait" | "run"
    pub state: &'static str,
    pub activity: String,
    /// "uia" | "io_stream" | "watch" | "title"
    pub source: &'static str,
    pub confidence: u8,
}

// ── 诊断结构（设置页「实时探测仪」与 CLI --doctor / --test-agent）────────────────

#[derive(Clone, Debug, Serialize)]
pub struct LayerDiag {
    pub ok: bool,
    pub hit: bool,
    pub detail: String,
    pub ms: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProbeDiagnostics {
    pub process: LayerDiag,
    pub uia: LayerDiag,
    pub io_stream: LayerDiag,
    pub watch: LayerDiag,
    pub title: LayerDiag,
    pub verdict: String,
}

// ── 侦察与差分嗅探结构 ──────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize)]
pub struct InspectReport {
    pub process: String,
    pub tree: Vec<(u32, u32, String)>,
    pub windows: Vec<(isize, u32, String, bool, bool)>,
    pub uia: Option<UiaSnapshot>,
    pub io: Option<(u64, u64)>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UiaDiff {
    pub added: Vec<UiaControl>,
    pub removed: Vec<UiaControl>,
    pub suggestion: UiaRule,
}

// ── 注册表委托：运行时清单只读 agents/*.json，内置模板不落盘、不自动上岛 ──────────

/// 读取本机真正落盘的 Agent（注册表热加载）。内置模板只出现在发现 / 添加流程里。
pub fn load_all() -> Vec<AdapterView> {
    crate::modules::agent_registry::list()
        .into_iter()
        .map(|e| AdapterView {
            spec: e.spec,
            builtin: e.builtin,
            file_path: e.file_path,
        })
        .collect()
}

/// 内置只读模板库（豆包 / Muse / …）；不再写进运行时列表。
/// 保留旧签名供外部 CLI / 未来接线调用；当前 host 命令直接走 registry，故暂为死代码。
#[allow(dead_code)]
pub fn builtin_adapters() -> Vec<AgentAdapterSpec> {
    crate::modules::agent_registry::templates()
}

/// 按 id 或显示名取内置模板（仅「+ 添加」时用来生成初始 JSON）
#[allow(dead_code)]
pub fn template_for(id_or_app: &str) -> Option<AgentAdapterSpec> {
    crate::modules::agent_registry::template_for(id_or_app)
}

#[allow(dead_code)]
pub fn save_adapter(mut spec: AgentAdapterSpec) -> Result<String, String> {
    spec.app = spec.app.trim().to_string();
    spec.process = spec.process.trim().trim_end_matches(".exe").to_string();
    if spec.app.is_empty() {
        return Err("Agent 名称不能为空".into());
    }
    if spec.process.is_empty() && spec.watch.is_none() && spec.probes.as_ref().and_then(|p| p.watch.as_ref()).is_none() {
        return Err("至少需要填写进程名或监控文件路径".into());
    }
    if spec.letter.trim().is_empty() {
        spec.letter = spec.display_letter();
    }
    // v1 字段并入 probes，落盘即为 v3 形态
    let probes = spec.merged_probes();
    spec.probes = Some(probes);
    crate::modules::agent_registry::save(spec)
}

/// 真删文件（能加就能删）；注册表找不到时返回 Err
#[allow(dead_code)]
pub fn delete_adapter(app: &str) -> Result<String, String> {
    crate::modules::agent_registry::remove(app.trim())
}

// ── 通用原语 1：Watch 文件写入探针（环境变量 + * 通配符）─────────────────────────

pub fn expand_env_path(raw: &str) -> String {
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
                let lower = s.to_ascii_uppercase();
                if let Some(idx) = lower.find(&token) {
                    s.replace_range(idx..idx + token.len(), &val);
                }
            }
        }
    }
    s
}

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

fn expand_glob(pattern: &str) -> Vec<PathBuf> {
    let expanded = expand_env_path(pattern);
    if !expanded.contains('*') {
        let p = PathBuf::from(&expanded);
        return if p.is_file() { vec![p] } else { Vec::new() };
    }
    let norm = expanded.replace('/', "\\");
    let segs: Vec<&str> = norm.split('\\').collect();
    if segs.is_empty() {
        return Vec::new();
    }
    let mut cur: Vec<PathBuf> = if segs[0].ends_with(':') {
        vec![PathBuf::from(format!("{}\\", segs[0]))]
    } else {
        vec![PathBuf::from(segs[0])]
    };
    for seg in segs.iter().skip(1) {
        if seg.is_empty() {
            continue;
        }
        let mut next = Vec::new();
        for base in cur {
            if !seg.contains('*') {
                let cand = base.join(seg);
                if cand.exists() {
                    next.push(cand);
                }
            } else if let Ok(rd) = std::fs::read_dir(&base) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if wildcard_match(seg, &name) {
                        next.push(entry.path());
                        if next.len() >= 64 {
                            break;
                        }
                    }
                }
            }
            if next.len() >= 64 {
                break;
            }
        }
        cur = next;
        if cur.is_empty() {
            break;
        }
    }
    cur.into_iter().filter(|p| p.is_file()).collect()
}

fn watch_store() -> &'static Mutex<HashMap<String, WriteWatch>> {
    static MAP: OnceLock<Mutex<HashMap<String, WriteWatch>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn probe_watch_rule(app: &str, rule: &WatchRule, now_ms: i64) -> Option<AdapterProbeResult> {
    if rule.paths.is_empty() {
        return None;
    }
    let mut sum_len: u64 = 0;
    let mut max_mtime: u64 = 0;
    let mut matched = false;
    for pat in &rule.paths {
        for fp in expand_glob(pat) {
            let (len, mt) = file_sig(&fp);
            if len > 0 || mt > 0 {
                matched = true;
                sum_len = sum_len.wrapping_add(len);
                max_mtime = max_mtime.max(mt);
            }
        }
    }
    if !matched {
        return None;
    }
    let writing = watch_store()
        .lock()
        .map(|mut m| {
            m.entry(app.to_string())
                .or_default()
                .observe((sum_len, max_mtime), max_mtime as i64, now_ms)
        })
        .unwrap_or(false);
    writing.then(|| AdapterProbeResult {
        state: "run",
        activity: "正在生成".into(),
        source: "watch",
        confidence: CONF_WATCH,
    })
}

// ── 通用原语 4：标题探针（复用 activate::probe_apps 的窗口标题）─────────────────

fn title_contains(title: &str, patterns: &[String]) -> Option<String> {
    let t = title.trim().to_ascii_lowercase();
    if t.is_empty() {
        return None;
    }
    for pat in patterns {
        let p = pat.trim().to_ascii_lowercase();
        if !p.is_empty() && t.contains(&p) {
            return Some(pat.trim().to_string());
        }
    }
    None
}

fn probe_title_rule(keys: &[String], rule: &TitleRule) -> Option<AdapterProbeResult> {
    let apps = crate::engine::activate::probe_apps(keys);
    for (_, p) in apps {
        let Some(title) = p.window else { continue };
        if let Some(hit) = title_contains(&title, &rule.busy_patterns) {
            return Some(AdapterProbeResult {
                state: "run",
                activity: format!("正在生成（{hit}）"),
                source: "title",
                confidence: CONF_TITLE,
            });
        }
        if let Some(hit) = title_contains(&title, &rule.wait_patterns) {
            return Some(AdapterProbeResult {
                state: "wait",
                activity: format!("等你确认 · {hit}"),
                source: "title",
                confidence: CONF_TITLE,
            });
        }
    }
    None
}

// ── 探测编排：四层按置信度取最高命中；uia 最小化时交 io_stream 兜底 ──────────────

fn consider(best: &mut Option<AdapterProbeResult>, cand: AdapterProbeResult) {
    match best {
        None => *best = Some(cand),
        Some(b) if cand.confidence > b.confidence => *best = Some(cand),
        _ => {}
    }
}

/// 运行单个适配器的通用探测：uia → watch → io_stream → title，命中即按置信度仲裁。
pub fn probe_adapter(spec: &AgentAdapterSpec, now_ms: i64) -> Option<AdapterProbeResult> {
    if !spec.enabled {
        return None;
    }
    let probes = spec.merged_probes();
    let keys = spec.process_keys();
    let mut best: Option<AdapterProbeResult> = None;

    // 1. UIA（缓存只读，不阻塞模块预算；最小化如实上报，继续往下兜底）
    if let Some(rule) = &probes.uia {
        if let Some(o) = agent_uia::probe(&keys, rule) {
            if o.state == "wait" {
                consider(
                    &mut best,
                    AdapterProbeResult { state: "wait", activity: o.activity, source: "uia", confidence: CONF_UIA },
                );
            } else if o.state == "run" {
                consider(
                    &mut best,
                    AdapterProbeResult { state: "run", activity: o.activity, source: "uia", confidence: CONF_UIA },
                );
            }
        }
    }

    // 2. Watch 文件写入（v1 原语）
    if let Some(rule) = &probes.watch {
        if let Some(res) = probe_watch_rule(&spec.app, rule, now_ms) {
            consider(&mut best, res);
        }
    }

    // 3. io_stream 进程树脉冲（最小化 / 无 UIA 时的兜底层）
    if let Some(rule) = &probes.io_stream {
        if let Some(o) = agent_io::probe(&keys, rule) {
            if o.state == "run" {
                consider(
                    &mut best,
                    AdapterProbeResult { state: "run", activity: o.activity, source: "io_stream", confidence: CONF_IO },
                );
            }
        }
    }

    // 4. 标题匹配
    if let Some(rule) = &probes.title {
        if let Some(res) = probe_title_rule(&keys, rule) {
            consider(&mut best, res);
        }
    }

    best
}

/// 设置页「保存并测试」：立即实测该适配器当前命中的事实
pub fn test_adapter(spec: &AgentAdapterSpec) -> String {
    let keys = spec.process_keys();
    let probes = crate::engine::activate::probe_apps(&keys);
    let running = keys
        .iter()
        .any(|k| probes.get(k).map(|p| p.running).unwrap_or(false));
    let now_ms = crate::engine::clock::unix_ms();
    match probe_adapter(spec, now_ms) {
        Some(hit) => format!("命中状态 [{}]：{}", hit.state, hit.activity),
        None if running => "进程运行中，当前待命（未检测到停止/确认按钮、流式脉冲或文件写入）".into(),
        None => "当前未检测到该进程运行（启动应用后将自动上岛）".into(),
    }
}

// ── 诊断 ────────────────────────────────────────────────────────────────────────

/// 五层探针实时诊断：每层记录 ok / hit / detail / ms，最后给一句话裁决。
pub fn diagnostics(spec: &AgentAdapterSpec) -> ProbeDiagnostics {
    let keys = spec.process_keys();
    let probes = spec.merged_probes();

    // 进程层
    let t0 = Instant::now();
    let apps = crate::engine::activate::probe_apps(&keys);
    let running = apps.values().any(|p| p.running);
    // 进程树子进程数（含 network.mojom / msedgewebview2），供诊断详情展示
    let tree = agent_io::process_tree(&keys, true);
    let proc_detail = if running {
        let names: Vec<&str> = apps.iter().filter(|(_, p)| p.running).map(|(k, _)| k.as_str()).collect();
        let children = tree.len().saturating_sub(1);
        format!("{} 在跑（+{} 子进程）", names.join(" / "), children)
    } else {
        "进程未运行".to_string()
    };
    let process = LayerDiag {
        ok: running,
        hit: running,
        detail: proc_detail,
        ms: t0.elapsed().as_millis() as u64,
    };

    // UIA 层
    let t1 = Instant::now();
    let uia_outcome = probes.uia.as_ref().and_then(|rule| agent_uia::probe(&keys, rule));
    let uia_hit = uia_outcome.as_ref().map(|o| o.state != "idle").unwrap_or(false);
    let uia_detail = match &uia_outcome {
        // 最小化不放弃：如实上报，交 io_stream 兜底
        Some(o) if o.minimized => "窗口已最小化（交 io_stream 兜底）".into(),
        Some(o) => o.activity.clone(),
        None => "未启用 UIA 规则".into(),
    };
    let uia = LayerDiag {
        ok: uia_outcome.is_some(),
        hit: uia_hit,
        detail: uia_detail,
        ms: t1.elapsed().as_millis() as u64,
    };

    // io_stream 层
    let t2 = Instant::now();
    let io_outcome = probes.io_stream.as_ref().and_then(|rule| agent_io::probe(&keys, rule));
    let io_hit = io_outcome.as_ref().map(|o| o.state == "run").unwrap_or(false);
    let io_detail = match &io_outcome {
        Some(o) if o.state == "run" => format!(
            "{:.1} KB/s → 正在生成",
            o.sample.bytes_per_sec as f64 / 1024.0
        ),
        Some(_) => "静默待命".into(),
        None => "未启用 io_stream 规则".into(),
    };
    let io_stream = LayerDiag {
        ok: io_outcome.is_some(),
        hit: io_hit,
        detail: io_detail,
        ms: t2.elapsed().as_millis() as u64,
    };

    // Watch 层
    let t3 = Instant::now();
    let now_ms = crate::engine::clock::unix_ms();
    let watch_hit = probes
        .watch
        .as_ref()
        .and_then(|rule| probe_watch_rule(&spec.app, rule, now_ms));
    let watch_hit_bool = watch_hit.is_some();
    let watch = LayerDiag {
        ok: probes.watch.is_some(),
        hit: watch_hit_bool,
        detail: watch_hit
            .as_ref()
            .map(|h| h.activity.clone())
            .unwrap_or_else(|| "未观察到新鲜文件写入".into()),
        ms: t3.elapsed().as_millis() as u64,
    };

    // Title 层
    let t4 = Instant::now();
    let title_hit = probes.title.as_ref().and_then(|rule| probe_title_rule(&keys, rule));
    let title_hit_bool = title_hit.is_some();
    let title_state = title_hit.as_ref().map(|h| h.state).unwrap_or("idle");
    let title = LayerDiag {
        ok: probes.title.is_some(),
        hit: title_hit_bool,
        detail: title_hit
            .as_ref()
            .map(|h| h.activity.clone())
            .unwrap_or_else(|| "标题未命中忙碌 / 等待词".into()),
        ms: t4.elapsed().as_millis() as u64,
    };

    // 一句话裁决：按置信度从高到低找首个命中层
    let verdict = if uia_hit {
        format!("uia 命中 → {}", uia_outcome.as_ref().map(|o| o.state).unwrap_or("idle"))
    } else if watch_hit_bool {
        "watch 命中 → run".into()
    } else if io_hit {
        "io_stream 命中 → run".into()
    } else if title_hit_bool {
        format!("title 命中 → {title_state}")
    } else {
        "待命（未命中任何探针层）".into()
    };

    ProbeDiagnostics {
        process,
        uia,
        io_stream,
        watch,
        title,
        verdict,
    }
}

// ── 侦察与差分 ──────────────────────────────────────────────────────────────────

/// 抓取当前 UIA 快照（空闲 / 忙碌各一份，供差分向导）
pub fn uia_snapshot(spec: &AgentAdapterSpec) -> Option<UiaSnapshot> {
    let keys = spec.process_keys();
    let rule = spec.merged_probes().uia.unwrap_or_default();
    agent_uia::snapshot_for(&keys, &rule)
}

/// 进程侦察：进程树、顶层窗口（含最小化 / UWP 宿主标记）、UIA 快照、实时 I/O、图标
pub fn inspect_process(key: &str) -> InspectReport {
    let clean = key.trim().trim_end_matches(".exe").to_ascii_lowercase();
    let keys = vec![clean.clone()];

    let tree = agent_io::process_tree(&keys, true);
    let windows = inspect_windows(&keys);

    // 侦察默认按 UWP 穿透 + Chromium 唤醒尝试抓快照
    let rule = UiaRule {
        uwp_corewindow: true,
        wake_chromium: true,
        region: "bottom".into(),
        ..Default::default()
    };
    let uia = agent_uia::snapshot_for(&keys, &rule);

    let io_rule = IoStreamRule {
        enabled: true,
        include_child_processes: true,
        ..Default::default()
    };
    let io = agent_io::current_sample(&keys, &io_rule);

    // 图标走图标引擎缓存；命中则回填 data URL
    let icon = crate::engine::icon::cached_map()
        .get(&clean)
        .cloned()
        .or_else(|| {
            keys.iter()
                .filter_map(|k| crate::engine::icon::cached_map().get(k).cloned())
                .next()
        });

    InspectReport {
        process: clean,
        tree,
        windows,
        uia,
        io,
        icon,
    }
}

/// 差分对比：busy 相对 idle 新增的控件 → busy 规则；消失 / 变灰的控件 → wait 规则建议。
pub fn uia_diff(idle: &UiaSnapshot, busy: &UiaSnapshot) -> UiaDiff {
    let key = |c: &UiaControl| format!("{}|{}|{}", c.name, c.automation_id, c.control_type);
    let idle_keys: HashSet<String> = idle.controls.iter().map(key).collect();
    let busy_keys: HashSet<String> = busy.controls.iter().map(key).collect();

    let added: Vec<UiaControl> = busy
        .controls
        .iter()
        .filter(|c| !idle_keys.contains(&key(c)))
        .cloned()
        .collect();
    let removed: Vec<UiaControl> = idle
        .controls
        .iter()
        .filter(|c| !busy_keys.contains(&key(c)))
        .cloned()
        .collect();

    let busy_names: Vec<String> = added.iter().map(|c| c.name.clone()).filter(|s| !s.is_empty()).collect();
    let wait_names: Vec<String> = removed.iter().map(|c| c.name.clone()).filter(|s| !s.is_empty()).collect();
    let busy_aids: Vec<String> = added.iter().map(|c| c.automation_id.clone()).filter(|s| !s.is_empty()).collect();
    let wait_aids: Vec<String> = removed.iter().map(|c| c.automation_id.clone()).filter(|s| !s.is_empty()).collect();
    let control_types: Vec<String> = added
        .iter()
        .chain(removed.iter())
        .map(|c| c.control_type.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    // 反选规则（发送按钮变灰 = 正在生成）有两种来源，都要覆盖：
    //   1. 消失的控件里本来就有被禁用的；
    //   2. 同一个控件在两份快照里都在，但 enabled 由 true 变 false（最常见的 UWP / Electron 表现）。
    let disabled_flip = busy.controls.iter().any(|b| {
        !b.enabled
            && idle
                .controls
                .iter()
                .any(|i| key(i) == key(b) && i.enabled)
    });
    let busy_when_disabled = disabled_flip || removed.iter().any(|c| !c.enabled);

    let suggestion = UiaRule {
        busy_buttons: busy_names.clone(),
        wait_buttons: wait_names.clone(),
        busy_match: busy_names,
        wait_match: wait_names,
        busy_automation_ids: busy_aids,
        wait_automation_ids: wait_aids,
        control_types,
        region: "bottom".into(),
        wake_chromium: true,
        uwp_corewindow: false,
        busy_when_disabled,
        scan_limit: 400,
    };

    UiaDiff { added, removed, suggestion }
}

// ── 本机可见应用枚举（设置 → + 添加 Agent 下拉）────────────────────────────────

#[cfg(windows)]
mod inspect_win {
    use super::*;
    use crate::engine::activate::stem_matches;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible,
    };

    fn proc_map() -> HashMap<u32, String> {
        let mut map = HashMap::new();
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return map;
        };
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
            let name = String::from_utf16_lossy(&entry.szExeFile[..end])
                .trim_end_matches(".exe")
                .trim_end_matches(".EXE")
                .to_ascii_lowercase();
            map.insert(entry.th32ProcessID, name);
            more = unsafe { Process32NextW(snap, &mut entry) }.is_ok();
        }
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(snap);
        }
        map
    }

    struct WinList {
        items: Vec<(HWND, u32, String, bool)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut WinList);
        if !IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let len = GetWindowTextLengthW(hwnd);
        let mut title = String::new();
        if len > 0 {
            let mut buf = vec![0u16; (len as usize + 1).min(512)];
            let n = GetWindowTextW(hwnd, &mut buf);
            title = String::from_utf16_lossy(&buf[..n.max(0) as usize]).trim().to_string();
        }
        let iconic = IsIconic(hwnd).as_bool();
        list.items.push((hwnd, pid, title, iconic));
        BOOL(1)
    }

    pub fn windows_for(keys: &[String]) -> Vec<(isize, u32, String, bool, bool)> {
        let pmap = proc_map();
        let mut list = WinList { items: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut list as *mut _ as isize));
        }
        list.items
            .into_iter()
            .filter_map(|(hwnd, pid, title, iconic)| {
                let name = pmap.get(&pid).cloned().unwrap_or_default();
                let uwp_host = name == "applicationframehost";
                let matched = keys.iter().any(|k| stem_matches(&name, k)) || uwp_host;
                matched.then_some((hwnd.0 as isize, pid, title, iconic, uwp_host))
            })
            .collect()
    }

    const SKIP: &[&str] = &[
        "atoll",
        "explorer",
        "textinputhost",
        "shellexperiencehost",
        "searchhost",
        "applicationframehost",
        "systemsettings",
        "lockapp",
        "nvidia overlay",
        "taskmgr",
    ];

    pub fn running_apps() -> Vec<RunningAppOption> {
        let pmap = proc_map();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut list = WinList { items: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut list as *mut _ as isize));
        }
        for (_, pid, title, _) in list.items {
            let Some(proc_name) = pmap.get(&pid) else { continue };
            if proc_name.is_empty() || SKIP.contains(&proc_name.as_str()) || !seen.insert(proc_name.clone()) {
                continue;
            }
            out.push(RunningAppOption {
                process: proc_name.clone(),
                title: title.chars().take(48).collect(),
            });
        }
        out.sort_by(|a, b| a.process.cmp(&b.process));
        out
    }
}

#[cfg(not(windows))]
mod inspect_win {
    use super::*;
    pub fn windows_for(_keys: &[String]) -> Vec<(isize, u32, String, bool, bool)> {
        Vec::new()
    }
    pub fn running_apps() -> Vec<RunningAppOption> {
        Vec::new()
    }
}

fn inspect_windows(keys: &[String]) -> Vec<(isize, u32, String, bool, bool)> {
    inspect_win::windows_for(keys)
}

pub fn list_running_apps() -> Vec<RunningAppOption> {
    inspect_win::running_apps()
}

// ── 集成提示词 v2 ──────────────────────────────────────────────────────────────

/// 生成「让你的 Agent 自己接入 Atoll」提示词：两种接入路径 + 鉴权 + 四步闭环。
pub fn integration_prompt() -> String {
    let port = agentbridge::current_port();
    let agents_dir = crate::engine::paths::agents_dir().display().to_string();
    let bridge_file = agentbridge::bridge_file_path().display().to_string();
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| "atoll.exe".into());
    // 提示词里直接带上当前 token 读取路径；直连 HTTP 必须从 bridge.json 取 Bearer
    let token_hint = agentbridge::current_token().unwrap_or_else(|| "<从 bridge.json 读取>".into());

    format!(
        r#"请帮我把当前工具 / 指定 Agent 接入我本机的桌面灵动岛 Atoll（无需修改 Atoll 源码，全部走标准接口）。

## Atoll 本机信息
- 桥接健康检查：`GET http://127.0.0.1:{port}/health`
- 标准状态上报：`POST http://127.0.0.1:{port}/signal`
- 极速命令行转发：`"{exe}" --signal`（从 stdin 读 JSON，<15ms 转发；Atoll 未开时静默 exit 0，**免 Token**）
- 声明式 Agent 目录：`{agents_dir}`（写入 `<id>.json` 后热加载，无需重启 Atoll）
- 鉴权文件：`{bridge_file}`，字段 `port` / `token`

## 鉴权规则（照抄否则 401）
- 路径一（优先）：走 `"{exe}" --signal`，CLI 自动从 bridge.json 带 Token，业务侧无需关心鉴权。
- 路径二（直连 HTTP）：必须先读 `{bridge_file}` 里的 `token`，请求头带
  `Authorization: Bearer {token_hint}`（也支持 `X-Atoll-Token` 或 query `?token=`）；
  没有 Token 或 Token 不匹配时 `/signal` 返回 401。

## 方式 A：支持 Hook / 插件 / 脚本的 Coding Agent
在「开始思考 / 调用工具 / 等待审批 / 完成 / 出错」生命周期向 `/signal` 发送标准 JSON：
```json
{{
  "app": "<显示名，如 Claude Code / MyAgent>",
  "session_id": "<会话唯一ID，防多窗口覆盖>",
  "state": "thinking | run | wait_approval | wait | done | err | idle",
  "text": "<一句话说明，如 正在改登录页>",
  "tool": "<可选：当前工具名>",
  "cwd": "<可选：当前项目目录>",
  "pid": "<可选：进程号>",
  "exe": "<可选：exe 路径>"
}}
```

## 方式 B：无 Hook 的 GUI 桌面端 / 日志型软件（豆包 / Muse / Kimi / 元宝 / 自定义工具）
在 `{agents_dir}\<id>.json` 写入一份标准声明式适配器。探针分四层：`probes.uia`（窗口无障碍）、
`probes.io_stream`（进程树流式脉冲，最小化也能识别）、`probes.watch`（文件写入）、`probes.title`（标题匹配）。
```json
{{
  "app": "<显示名>",
  "letter": "<首字>",
  "process": "<进程名，不含 .exe>",
  "desktop": true,
  "enabled": true,
  "icon": {{ "path": "<可选：本地 png/ico/svg/jpg，支持 %VAR%>" }},
  "probes": {{
    "uia": {{
      "busy_buttons": ["停止", "停止生成", "Stop", "取消"],
      "wait_buttons": ["允许", "确认", "继续生成"],
      "busy_match": ["停止", "Stop"],
      "wait_match": ["确认", "Approve"],
      "region": "bottom",
      "wake_chromium": true
    }},
    "io_stream": {{
      "enabled": true,
      "include_child_processes": true,
      "min_bytes_per_sec": 256,
      "max_bytes_per_sec": 600000,
      "min_ops_per_sec": 4,
      "enter_secs": 2,
      "exit_secs": 3
    }},
    "watch": {{ "paths": ["%LOCALAPPDATA%\\<目录>\\*\\*.log"] }},
    "title": {{ "busy_patterns": ["生成中"], "wait_patterns": ["审批"] }}
  }}
}}
```

## 必须走完的四步闭环
1. **侦察**：运行 `"{exe}" --inspect <进程名>`，读取进程树、顶层窗口、底部区域 UIA 控件清单与实时 I/O；
2. **写配置**：按侦察结果在 `{agents_dir}\<id>.json` 填好 `icon` / `probes.uia` / `probes.io_stream`（其余层按需）；
3. **验证**：运行 `"{exe}" --test-agent <id>`，连续采样 3 秒，确认徽章与状态（正在生成 / 等待 / 待命）符合预期；
4. **连通确认**：`GET /health` 在线后，发一条测试 `/signal`（或 `--signal`）验证零 401。

完成后请回报：进程名、命中的探针层、徽章状态与耗时。"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matches_glob_segments() {
        assert!(wildcard_match("*.log", "000012.log"));
        assert!(wildcard_match("Facebook.Muse_*", "Facebook.Muse_8xx8rvfyw5nnt"));
        assert!(!wildcard_match("*.log", "data.db"));
    }

    #[test]
    fn prompt_contains_standard_endpoints_and_schema() {
        let p = integration_prompt();
        assert!(p.contains("/signal"));
        assert!(p.contains("Authorization: Bearer"));
        assert!(p.contains("probes.uia"));
        assert!(p.contains("io_stream"));
        assert!(p.contains("agents"));
    }

    #[test]
    fn builtin_templates_are_not_force_merged_into_runtime_list() {
        // 新语义：内置模板只读模板库，load_all() 只返回注册表真实落盘的 Agent；
        // 这里断言模板库本身仍开箱可用，运行时列表不再被强行注入内置条目。
        let templates = builtin_adapters();
        assert!(templates.iter().any(|s| s.app == "豆包"));
        assert!(templates.iter().any(|s| s.app == "Muse"));
        let views = load_all();
        assert!(
            !views.iter().any(|v| v.builtin && (v.spec.app == "豆包" || v.spec.app == "Muse")),
            "内置模板不应自动并入运行时列表"
        );
    }

    #[test]
    fn v1_uia_watch_fields_merge_into_probes_on_read() {
        let raw = serde_json::json!({
            "app": "豆包",
            "letter": "豆",
            "process": "doubao-custom",
            "desktop": true,
            "enabled": true,
            "uia": { "busy_buttons": ["停止"], "wait_buttons": ["确认"] },
            "watch": { "paths": ["%LOCALAPPDATA%\\Doubao\\*\\*.log"] }
        });
        let spec: AgentAdapterSpec = serde_json::from_str(&raw.to_string()).unwrap();
        let probes = spec.merged_probes();
        assert!(probes.uia.is_some(), "v1 uia 应自动并入 probes.uia");
        assert!(probes.watch.is_some(), "v1 watch 应自动并入 probes.watch");
        assert_eq!(probes.uia.as_ref().unwrap().busy_buttons, vec!["停止".to_string()]);
        assert_eq!(spec.process_keys(), vec!["doubao-custom"]);
    }

    #[test]
    fn process_keys_strip_exe_and_dedupe() {
        let spec = AgentAdapterSpec {
            process: "Doubao.exe".into(),
            aliases: vec!["doubao".into(), "Doubao".into()],
            ..Default::default()
        };
        assert_eq!(spec.process_keys(), vec!["doubao"]);
    }

    #[test]
    fn title_pattern_match_is_case_insensitive_substring() {
        let pats = vec!["生成".to_string()];
        assert!(title_contains("Gemini 正在生成 - Chrome", &pats).is_some());
        assert!(title_contains("ChatGPT", &pats).is_none());
    }

    #[test]
    fn probe_result_confidence_matches_contract() {
        assert_eq!(CONF_UIA, 70);
        assert_eq!(CONF_WATCH, 60);
        assert_eq!(CONF_IO, 50);
        assert_eq!(CONF_TITLE, 40);
    }

    #[test]
    fn uia_diff_suggests_busy_and_wait_rules() {
        let idle = UiaSnapshot {
            hwnd: 1,
            title: "x".into(),
            pid: 1,
            process: "demo".into(),
            rect: (0, 0, 100, 100),
            controls: vec![
                UiaControl { name: "发送".into(), automation_id: "send".into(), control_type: "Button".into(), class_name: "btn".into(), enabled: true, cx: 0, cy: 0, w: 40, h: 20 },
            ],
            ms: 3,
        };
        let busy = UiaSnapshot {
            hwnd: 1,
            title: "x".into(),
            pid: 1,
            process: "demo".into(),
            rect: (0, 0, 100, 100),
            controls: vec![
                UiaControl { name: "停止".into(), automation_id: "stop".into(), control_type: "Button".into(), class_name: "btn".into(), enabled: true, cx: 0, cy: 80, w: 40, h: 20 },
                UiaControl { name: "发送".into(), automation_id: "send".into(), control_type: "Button".into(), class_name: "btn".into(), enabled: false, cx: 0, cy: 0, w: 40, h: 20 },
            ],
            ms: 4,
        };
        let diff = uia_diff(&idle, &busy);
        assert_eq!(diff.added.len(), 1);
        assert_eq!(diff.removed.len(), 0); // 发送仍在快照里（只是变灰），不算消失
        assert_eq!(diff.suggestion.busy_buttons, vec!["停止".to_string()]);
        assert!(diff.suggestion.busy_when_disabled, "变灰的发送按钮应开启反选规则");
    }

    #[test]
    fn package_family_wildcard_matches() {
        assert!(wildcard_match("Facebook.Muse_*", "Facebook.Muse_8xx8rvfyw5nnt"));
        assert!(!wildcard_match("Facebook.Muse_*", "Microsoft.WindowsCalculator_8wekyb3d8bbwe"));
    }
}
