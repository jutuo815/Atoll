// 标准化声明式 Agent 适配器引擎（%APPDATA%\atoll\adapters\*.json，热加载）
//
// 不再为一个新 Agent 写一套定制 Rust 代码：任何闭源 GUI 客户端（豆包 / Muse / Kimi / 元宝 / ChatGPT 桌面版）
// 或写本地日志/数据库的软件，只需一份标准 JSON（支持 uia + watch 两种通用原语）即可接入：
//
//   {
//     "app": "豆包",
//     "letter": "豆",
//     "process": "doubao",
//     "desktop": true,
//     "uia": {
//       "busy_buttons": ["停止", "停止生成", "Stop"],
//       "wait_buttons": ["继续生成", "允许", "确认"]
//     },
//     "watch": {
//       "paths": ["%LOCALAPPDATA%\\Doubao\\User Data\\Default\\IndexedDB\\*\\*.log"]
//     }
//   }

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::modules::agent_probes::{file_sig, WriteWatch};
use crate::modules::agentbridge;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiaRule {
    /// 窗口中出现这些名称的按钮即判定为「正在干活 (run)」
    pub busy_buttons: Vec<String>,
    /// 窗口中出现这些名称的按钮即判定为「等你处理 (wait)」
    pub wait_buttons: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchRule {
    /// 支持 %LOCALAPPDATA% / %APPDATA% / %USERPROFILE% / ~ 与 * 通配符
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QuotaRule {
    /// "none" | "api_key" | "jsonl"
    pub kind: String,
    /// kind == "api_key" 时指定 provider（openrouter / deepseek / siliconflow / moonshot / zhipu）
    pub provider: String,
    /// kind == "jsonl" 时指定日志目录列表
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentAdapterSpec {
    pub app: String,
    pub letter: String,
    pub process: String,
    pub aliases: Vec<String>,
    pub desktop: bool,
    pub enabled: bool,
    pub uia: Option<UiaRule>,
    pub watch: Option<WatchRule>,
    pub quota: Option<QuotaRule>,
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
        }
    }
}

impl AgentAdapterSpec {
    pub fn process_keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        for k in std::iter::once(self.process.as_str()).chain(self.aliases.iter().map(|s| s.as_str()))
        {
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
}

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

#[derive(Clone, Debug)]
pub struct AdapterProbeResult {
    /// "wait" | "run"
    pub state: &'static str,
    pub activity: String,
}

/// 内置标准模板（豆包 / Muse 开箱即用；用户在 adapters/ 写同名文件即可覆盖）
pub fn builtin_adapters() -> Vec<AgentAdapterSpec> {
    vec![
        AgentAdapterSpec {
            app: "豆包".into(),
            letter: "豆".into(),
            process: "doubao".into(),
            aliases: Vec::new(),
            desktop: true,
            enabled: true,
            uia: Some(UiaRule {
                busy_buttons: vec![
                    "停止".into(),
                    "停止生成".into(),
                    "停止回答".into(),
                    "Stop".into(),
                    "取消生成".into(),
                ],
                wait_buttons: vec!["继续生成".into(), "确认".into(), "允许".into()],
            }),
            watch: Some(WatchRule {
                paths: vec![
                    "%LOCALAPPDATA%\\Doubao\\User Data\\Default\\IndexedDB\\*\\*.log".into(),
                ],
            }),
            quota: Some(QuotaRule {
                kind: "none".into(),
                ..Default::default()
            }),
        },
        AgentAdapterSpec {
            app: "Muse".into(),
            letter: "M".into(),
            process: "muse".into(),
            aliases: Vec::new(),
            desktop: true,
            enabled: true,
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
            }),
            watch: Some(WatchRule {
                paths: vec![
                    "%LOCALAPPDATA%\\Packages\\Facebook.Muse_*\\LocalState\\*\\*.log".into(),
                    "%LOCALAPPDATA%\\Packages\\Facebook.Muse_*\\LocalState\\*.db-wal".into(),
                ],
            }),
            quota: Some(QuotaRule {
                kind: "none".into(),
                ..Default::default()
            }),
        },
    ]
}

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

/// 按 id 或显示名查找内置 GUI 模板（仅在用户点「+ 添加」时用来生成真实 JSON 文件）
pub fn template_for(id_or_app: &str) -> Option<AgentAdapterSpec> {
    let key = id_or_app.trim().to_ascii_lowercase();
    builtin_adapters().into_iter().find(|b| {
        b.app.to_ascii_lowercase() == key || b.process.to_ascii_lowercase() == key
    })
}

/// 读取 `%APPDATA%\atoll\adapters\*.json`（只认真实落盘的适配器文件，能加就能删）。
/// 内置标准模板先并入运行时列表；用户同名（忽略大小写）落盘的文件覆盖对应内置。
pub fn load_all() -> Vec<AdapterView> {
    load_from_dir(&crate::engine::paths::adapters_dir())
}

fn load_from_dir(dir: &Path) -> Vec<AdapterView> {
    let mut out: Vec<AdapterView> = builtin_adapters()
        .into_iter()
        .map(|spec| AdapterView {
            spec,
            builtin: true,
            file_path: String::new(),
        })
        .collect();

    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(mut spec) = serde_json::from_str::<AgentAdapterSpec>(&raw) {
                    spec.app = spec.app.trim().to_string();
                    spec.process = spec.process.trim().trim_end_matches(".exe").to_string();
                    if spec.app.is_empty() {
                        continue;
                    }
                    let view = AdapterView {
                        spec,
                        builtin: false,
                        file_path: p.display().to_string(),
                    };
                    // 用户同名覆盖内置；否则作为新自定义 Agent 追加
                    if let Some(pos) = out
                        .iter()
                        .position(|v| v.spec.app.eq_ignore_ascii_case(&view.spec.app))
                    {
                        out[pos] = view;
                    } else {
                        out.push(view);
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.spec.app.cmp(&b.spec.app));
    out
}

pub fn save_adapter(mut spec: AgentAdapterSpec) -> Result<String, String> {
    spec.app = spec.app.trim().to_string();
    spec.process = spec.process.trim().trim_end_matches(".exe").to_string();
    if spec.app.is_empty() {
        return Err("Agent 名称不能为空".into());
    }
    if spec.process.is_empty() && spec.watch.is_none() {
        return Err("至少需要填写进程名或监控文件路径".into());
    }
    if spec.letter.trim().is_empty() {
        spec.letter = spec.display_letter();
    }
    let dir = crate::engine::paths::adapters_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败：{e}"))?;
    let path = dir.join(format!("{}.json", safe_filename(&spec.app)));
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(&spec).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("写入失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("落盘失败：{e}"))?;
    Ok(format!("已保存适配器：{}", path.display()))
}

pub fn delete_adapter(app: &str) -> Result<String, String> {
    let dir = crate::engine::paths::adapters_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Ok("未发现自定义适配器".into());
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&p) {
            if let Ok(spec) = serde_json::from_str::<AgentAdapterSpec>(&raw) {
                if spec.app.eq_ignore_ascii_case(app.trim()) {
                    std::fs::remove_file(&p).map_err(|e| format!("删除失败：{e}"))?;
                    return Ok(format!("已移除自定义适配器：{app}"));
                }
            }
        }
    }
    Err(format!("未找到 {app} 的自定义配置文件（内置模板不可删除）"))
}

// ── 通用原语 1：Watch 文件写入探针（支持环境变量 + * 通配符）────────────────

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
                // 不区分大小写替换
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
    if writing {
        Some(AdapterProbeResult {
            state: "run",
            activity: "正在生成".into(),
        })
    } else {
        None
    }
}

// ── 通用原语 2：Win32 UI Automation 窗口按钮探针 ────────────────────────────

#[cfg(windows)]
mod uia_win {
    use super::{AdapterProbeResult, RunningAppOption, UiaRule};
    use std::collections::HashSet;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::core::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_ControlTypePropertyId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible,
    };

    thread_local! {
        static UIA: Option<IUIAutomation> = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
        };
    }

    fn proc_map() -> std::collections::HashMap<u32, String> {
        let mut map = std::collections::HashMap::new();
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
        items: Vec<(HWND, u32, String)>,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut WinList);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut buf = vec![0u16; (len as usize + 1).min(512)];
        let n = GetWindowTextW(hwnd, &mut buf);
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]).trim().to_string();
        if !title.is_empty() {
            list.items.push((hwnd, pid, title));
        }
        BOOL(1)
    }

    fn visible_windows() -> Vec<(HWND, u32, String)> {
        let mut list = WinList { items: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_cb), LPARAM(&mut list as *mut _ as isize));
        }
        list.items
    }

    /// 枚举当前有可见窗口的桌面应用，供「设置 → + 添加 Agent」下拉选
    pub fn list_running_apps() -> Vec<RunningAppOption> {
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
        let pmap = proc_map();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (_, pid, title) in visible_windows() {
            let Some(proc_name) = pmap.get(&pid) else {
                continue;
            };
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

    fn matches_any(name: &str, patterns: &[String]) -> Option<String> {
        let n = name.trim().to_ascii_lowercase();
        if n.is_empty() {
            return None;
        }
        for pat in patterns {
            let p = pat.trim().to_ascii_lowercase();
            if !p.is_empty() && (n == p || n.contains(&p)) {
                return Some(name.trim().to_string());
            }
        }
        None
    }

    /// 扫描指定进程的可视主窗口按钮，命中 wait_buttons → wait，命中 busy_buttons → run
    pub fn probe_process_uia(keys: &[String], rule: &UiaRule) -> Option<AdapterProbeResult> {
        if keys.is_empty() || (rule.busy_buttons.is_empty() && rule.wait_buttons.is_empty()) {
            return None;
        }
        let pmap = proc_map();
        let target_hwnd = visible_windows().into_iter().find_map(|(hwnd, pid, _)| {
            if unsafe { IsIconic(hwnd).as_bool() } {
                return None;
            }
            let pname = pmap.get(&pid)?;
            if keys
                .iter()
                .any(|k| crate::engine::activate::stem_matches(pname, k))
            {
                Some(hwnd)
            } else {
                None
            }
        })?;

        UIA.with(|cell| {
            let uia = cell.as_ref()?;
            unsafe {
                let root = uia.ElementFromHandle(target_hwnd).ok()?;
                let var = VARIANT::from(UIA_ButtonControlTypeId.0);
                let cond = uia
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &var)
                    .ok()?;
                let arr = root.FindAll(TreeScope_Descendants, &cond).ok()?;
                let len = arr.Length().ok()?.min(120);
                let mut busy_hit: Option<String> = None;
                for i in 0..len {
                    let Ok(el) = arr.GetElement(i) else {
                        continue;
                    };
                    let Ok(bstr) = el.CurrentName() else {
                        continue;
                    };
                    let name = bstr.to_string();
                    if let Some(hit) = matches_any(&name, &rule.wait_buttons) {
                        return Some(AdapterProbeResult {
                            state: "wait",
                            activity: format!("等你确认 · {hit}"),
                        });
                    }
                    if busy_hit.is_none() {
                        if let Some(hit) = matches_any(&name, &rule.busy_buttons) {
                            busy_hit = Some(hit);
                        }
                    }
                }
                busy_hit.map(|hit| AdapterProbeResult {
                    state: "run",
                    activity: format!("正在生成（{hit}）"),
                })
            }
        })
    }
}

#[cfg(not(windows))]
mod uia_win {
    use super::{AdapterProbeResult, RunningAppOption, UiaRule};
    pub fn list_running_apps() -> Vec<RunningAppOption> {
        Vec::new()
    }
    pub fn probe_process_uia(_keys: &[String], _rule: &UiaRule) -> Option<AdapterProbeResult> {
        None
    }
}

pub fn list_running_apps() -> Vec<RunningAppOption> {
    uia_win::list_running_apps()
}

/// 运行单个适配器的通用探测（UIA 优先，Watch 兜底）
pub fn probe_adapter(spec: &AgentAdapterSpec, now_ms: i64) -> Option<AdapterProbeResult> {
    if !spec.enabled {
        return None;
    }
    if let Some(ref uia) = spec.uia {
        if let Some(res) = uia_win::probe_process_uia(&spec.process_keys(), uia) {
            return Some(res);
        }
    }
    if let Some(ref watch) = spec.watch {
        if let Some(res) = probe_watch_rule(&spec.app, watch, now_ms) {
            return Some(res);
        }
    }
    None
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
        None if running => "进程运行中，当前待命（未检测到停止/确认按钮或 8 秒内文件写入）".into(),
        None => "当前未检测到该进程运行（启动应用后将自动上岛）".into(),
    }
}

/// 生成标准化「让你的 Agent 自己接入 Atoll」提示词（带本机真实路径与端口）
pub fn integration_prompt() -> String {
    let port = agentbridge::current_port();
    let adapters_dir = crate::engine::paths::adapters_dir();
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|| "atoll.exe".into());

    format!(
        r#"请帮我把当前工具 / 指定 Agent 接入我本机的桌面灵动岛 Atoll（无需修改 Atoll 源码，全部走标准接口）。

## Atoll 本机信息
- 桥接健康检查：`GET http://127.0.0.1:{port}/health`
- 标准状态上报：`POST http://127.0.0.1:{port}/signal`
- 极速命令行转发：`"{exe}" --signal`（从 stdin 读 JSON，<15ms 转发，Atoll 未开时静默 exit 0）
- 声明式适配器目录：`{}`（写入 `.json` 后热加载，无需重启 Atoll）

## 方式 A：支持 Hook / 插件 / 脚本的 Coding Agent（优先）
在「开始思考 / 调用工具 / 等待审批 / 完成 / 出错」生命周期向 `POST http://127.0.0.1:{port}/signal` 发送标准 JSON：
```json
{{
  "app": "<显示名，如 Claude Code / MyAgent>",
  "session_id": "<会话唯一ID，防多窗口覆盖>",
  "state": "thinking | run | wait_approval | wait | done | err | idle",
  "text": "<一句话说明，如 正在改登录页>",
  "tool": "<可选：当前工具名>",
  "cwd": "<可选：当前项目目录>"
}}
```

## 方式 B：无 Hook 的 GUI 桌面端 / 日志型软件（如 豆包 / Muse / Kimi / 元宝 / 自定义工具）
直接在 `{}\<name>.json` 写入一份标准声明式适配器（支持 `uia` 窗口按钮探测 与 `watch` 8秒文件写入探测，二者可任选或并用）：
```json
{{
  "app": "<显示名>",
  "letter": "<首字>",
  "process": "<进程名，不含 .exe>",
  "desktop": true,
  "enabled": true,
  "uia": {{
    "busy_buttons": ["停止", "停止生成", "Stop", "取消"],
    "wait_buttons": ["允许", "确认", "继续生成"]
  }},
  "watch": {{
    "paths": ["%LOCALAPPDATA%\\<目录>\\*\\*.log"]
  }}
}}
```

完成后请调用 `GET http://127.0.0.1:{port}/health` 并发送一条测试信号验证连通。"#,
        adapters_dir.display(),
        adapters_dir.display(),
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
        assert!(p.contains("busy_buttons"));
        assert!(p.contains("adapters"));
    }

    #[test]
    fn builtin_adapters_are_merged_into_runtime_list() {
        let views = load_from_dir(&std::env::temp_dir().join("atoll-adapter-no-such-dir"));
        let doubao = views
            .iter()
            .find(|v| v.spec.app == "豆包")
            .expect("内置豆包必须并入运行时列表");
        assert!(doubao.builtin);
        assert!(doubao.file_path.is_empty());
        let muse = views
            .iter()
            .find(|v| v.spec.app == "Muse")
            .expect("内置 Muse 必须并入运行时列表");
        assert!(muse.builtin);
    }

    #[test]
    fn user_file_overrides_builtin_same_app() {
        let dir = std::env::temp_dir().join(format!("atoll-adapter-override-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let raw = serde_json::json!({
            "app": "豆包",
            "letter": "豆",
            "process": "doubao-custom",
            "desktop": true,
            "enabled": true,
        })
        .to_string();
        std::fs::write(dir.join("doubao.json"), raw).unwrap();

        let views = load_from_dir(&dir);
        let doubao = views.iter().find(|v| v.spec.app == "豆包").unwrap();
        assert!(!doubao.builtin, "用户文件覆盖后不能再标内置");
        assert_eq!(doubao.spec.process, "doubao-custom");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
