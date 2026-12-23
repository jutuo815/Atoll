# Atoll Agent 模块爆改 · 实施契约（v3）

> 本文件是本轮并行改造的**唯一接口约定**。所有实现者只允许改自己负责的文件，
> 需要契约之外的接口时**不要动别人的文件**，在最终报告里写明「需要 X 暴露 Y」。
> 验收时以本契约为准；字段名/函数签名不得擅自更改。

## 0. 全局硬规则

1. 仓库 `C:\WorkXingYao\Atoll` 工作树有 40+ 未提交改动：**禁止 commit / stash / reset / checkout / 丢弃任何现有改动**。只在现有工作树上继续改。
2. 只改「你负责的文件」清单里的文件；其它文件只读。
3. 依赖离线：只能 `cargo check --offline` / `cargo test --offline`，**不得新增 crate 依赖**（`windows` crate 的 feature 可以加，由 B 负责）。
4. 基线：`cargo test --offline --manifest-path src-tauri\Cargo.toml` → **186 passed / 0 failed / 2 ignored**（2026-12-23 实测）。改造后不得让测试数变少、不得引入失败。
5. 多个实现者并行编辑同一 crate：`cargo check` 可能因为**别人**正在改的文件报错。
   只修**你自己文件**里的错误；别人文件的错误在报告里列出来即可，不要越权修改。
6. 所有新增/修改的 Rust 代码必须带中文注释说明「为什么」，沿用仓库既有风格（`//` 段注释 + 关键决策说明）。
7. 不得引入 `unsafe` 之外的全局状态泄漏；新线程必须是可停止 / 惰性启动的守护线程（`std::thread::spawn` + `OnceLock`），且不能 panic 主进程。

## 1. 文件所有权（严格互斥）

| 代号 | 负责文件 |
|---|---|
| **A · 图标引擎** | `src-tauri/src/engine/icon.rs`（可整体重写；保留旧公开 API 兼容） |
| **B · 探针引擎** | `src-tauri/src/modules/agent_adapters.rs`、`src-tauri/src/modules/agent_uia.rs`（新）、`src-tauri/src/modules/agent_io.rs`（新）、`src-tauri/Cargo.toml`（**只允许**在 `windows` features 数组里加 feature） |
| **C · 注册表 + 状态机** | `src-tauri/src/modules/agent_registry.rs`（新）、`src-tauri/src/modules/agent_store.rs`、`src-tauri/src/modules/agent_install.rs` |
| **D · 桥接 + CLI + 命令** | `src-tauri/src/modules/agentbridge.rs`、`src-tauri/src/modules/agent_cli.rs`（新）、`src-tauri/src/main.rs`、`src-tauri/src/host/agents.rs` |
| **E · 岛内前端** | `ui/js/modules/agents.js`、`ui/js/modules/agents-dom.js`、`ui/js/icons.js`、`ui/css/app/rail.css`（需要时可在 `ui/css/app/` 新增 `agents.css` 并在 `ui/index.html` 追加一行 `<link>`） |
| **F · 设置页前端** | `ui/js/prefs/pages-b.js`、`ui/js/prefs/control.js`、`ui/js/prefs/bridge.js`、`ui/css/prefs/*.css`、`ui/prefs.html` |
| **G · Web Bridge 扩展** | `extensions/web-bridge/**`（新目录）、`src-tauri/src/modules/agent_webbridge.rs`（新） |
| **O · 集成（协调者）** | `src-tauri/src/modules/agents/mod.rs`、`src-tauri/src/modules/agents/session.rs`、`src-tauri/src/modules/agents/tests.rs`、`src-tauri/src/modules/mod.rs`、`src-tauri/src/engine/paths.rs` |

`paths.rs` 已由 O 预置：`paths::agents_dir()`（`%APPDATA%\atoll\agents`）与旧的 `paths::adapters_dir()`。
`modules/mod.rs` 已预置 `agent_cli / agent_io / agent_registry / agent_uia / agent_webbridge` 五个模块声明，
对应文件已建占位骨架（内容由各负责人整体替换）。

## 2. 数据契约

### 2.1 Agent 规格（B 定义，C/D/E/F 依赖）

`modules/agent_adapters.rs`：

```rust
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentAdapterSpec {
    // ── v1 既有字段（语义不变，JSON 名不变）──
    pub app: String,        // 显示名，如 "豆包"
    pub letter: String,     // 首字徽章兜底
    pub process: String,    // 主进程名（不含 .exe）
    pub aliases: Vec<String>,
    pub desktop: bool,
    pub enabled: bool,
    pub uia: Option<UiaRule>,      // v1 字段：读取时自动并入 probes.uia
    pub watch: Option<WatchRule>,  // v1 字段：读取时自动并入 probes.watch
    pub quota: Option<QuotaRule>,

    // ── v2/v3 新增 ──
    pub id: String,                    // 稳定 id；为空时 = safe_filename(app)
    pub brand_color: Option<String>,   // "#RRGGBB"；缺省时按 app 名哈希生成低饱和度色
    pub uwp_host: bool,                // 顶层窗口属于 ApplicationFrameHost（UWP/MSIX）
    pub package_family: Option<String>,// 如 "Facebook.Muse_*"（支持 * 通配）
    pub icon: Option<IconRule>,
    pub probes: Option<Probes>,
    pub notes: Option<String>,         // 给用户看的一句话说明
}

pub struct IconRule {
    pub path: Option<String>,      // 本地 png/ico/svg/jpg（支持 %VAR%）
    pub data_url: Option<String>,  // data:image/...;base64,...
    pub exe: Option<String>,       // 已知 exe 路径（支持 %VAR%）
}

pub struct Probes {
    pub uia: Option<UiaRule>,
    pub io_stream: Option<IoStreamRule>,
    pub watch: Option<WatchRule>,
    pub title: Option<TitleRule>,
}

pub struct UiaRule {
    // v1 兼容
    pub busy_buttons: Vec<String>,
    pub wait_buttons: Vec<String>,
    // v2 扩展
    pub busy_match: Vec<String>,          // 匹配 CurrentName / HelpText / ClassName / AriaRole（子串，忽略大小写）
    pub wait_match: Vec<String>,
    pub busy_automation_ids: Vec<String>, // 匹配 CurrentAutomationId
    pub wait_automation_ids: Vec<String>,
    pub control_types: Vec<String>,       // 默认 ["Button","Custom","Group","Image","ProgressBar","Text"]
    pub region: String,                   // "all" | "bottom"（默认 bottom：包围盒中心 y 落在窗口底部 35%）| "top"
    pub wake_chromium: bool,              // 扫描前 SendMessageTimeoutW(WM_GETOBJECT) 唤醒无障碍树
    pub uwp_corewindow: bool,             // 穿透 ApplicationFrameHost 找 Windows.UI.Core.CoreWindow 子窗口取真实 PID
    pub busy_when_disabled: bool,         // 反选规则：发送按钮 IsEnabled==false 也算 busy
    pub scan_limit: u32,                  // 单次最多检查的控件数，默认 400（不再写死 120）
}

pub struct IoStreamRule {
    pub enabled: bool,
    pub include_child_processes: bool,   // 默认 true：递归进程树（含 network.mojom / msedgewebview2 子进程）
    pub min_bytes_per_sec: u64,          // 默认 256
    pub max_bytes_per_sec: u64,          // 默认 600_000（超过视为大文件下载/更新，忽略）
    pub min_ops_per_sec: u64,            // 默认 4
    pub enter_secs: u32,                 // 默认 2（连续 N 秒脉冲才进入 run）
    pub exit_secs: u32,                  // 默认 3（连续 N 秒静默才退出 run）
}

pub struct TitleRule {
    pub busy_patterns: Vec<String>,      // 窗口标题含这些词 → run
    pub wait_patterns: Vec<String>,      // 窗口标题含这些词 → wait
}

pub struct WatchRule { pub paths: Vec<String> }          // v1 不变
pub struct QuotaRule { pub kind: String, pub provider: String, pub paths: Vec<String> } // v1 不变
```

`AdapterProbeResult` 扩展（**必须**）：

```rust
pub struct AdapterProbeResult {
    pub state: &'static str,   // "run" | "wait"
    pub activity: String,
    pub source: &'static str,  // "uia" | "io_stream" | "watch" | "title"
    pub confidence: u8,        // uia=70, watch=60, io_stream=50, title=40
}
```

诊断（**必须**，供设置页「实时探测仪」与 CLI 使用）：

```rust
#[derive(Clone, Debug, Serialize)]
pub struct LayerDiag { pub ok: bool, pub hit: bool, pub detail: String, pub ms: u64 }

#[derive(Clone, Debug, Serialize)]
pub struct ProbeDiagnostics {
    pub process: LayerDiag,     // 例：ok=true, detail="doubao.exe + 4 子进程"
    pub uia: LayerDiag,         // 例：ok=true, hit=false, detail="未见停止按钮（扫描 86 控件）", ms=42
    pub io_stream: LayerDiag,   // 例：ok=true, hit=true, detail="18.4 KB/s → 正在生成", ms=3
    pub watch: LayerDiag,
    pub title: LayerDiag,
    pub verdict: String,        // 一句话最终裁决，如 "io_stream 命中 → run"
}

pub fn diagnostics(spec: &AgentAdapterSpec) -> ProbeDiagnostics;
```

侦察与差分嗅探（**必须**，供 `--inspect` / 设置页向导）：

```rust
#[derive(Clone, Debug, Serialize)]
pub struct UiaControl { pub name: String, pub automation_id: String, pub control_type: String,
                        pub class_name: String, pub enabled: bool, pub cx: i32, pub cy: i32, pub w: i32, pub h: i32 }

#[derive(Clone, Debug, Serialize)]
pub struct UiaSnapshot { pub hwnd: isize, pub title: String, pub pid: u32, pub process: String,
                         pub rect: (i32,i32,i32,i32), pub controls: Vec<UiaControl>, pub ms: u64 }

#[derive(Clone, Debug, Serialize)]
pub struct InspectReport {
    pub process: String,
    pub tree: Vec<(u32 /*pid*/, u32 /*ppid*/, String /*name*/)>,
    pub windows: Vec<(isize /*hwnd*/, u32 /*pid*/, String /*title*/, bool /*iconic*/, bool /*uwp_host*/)>,
    pub uia: Option<UiaSnapshot>,
    pub io: Option<(u64 /*bytes/s*/, u64 /*ops/s*/)>,
    pub icon: Option<String>,   // 图标 data URL（走 icon::resolve）
}

#[derive(Clone, Debug, Serialize)]
pub struct UiaDiff { pub added: Vec<UiaControl>, pub removed: Vec<UiaControl>,
                     pub suggestion: UiaRule /* 自动填表建议 */ }

pub fn inspect_process(key: &str) -> InspectReport;
pub fn uia_snapshot(spec: &AgentAdapterSpec) -> Option<UiaSnapshot>;
pub fn uia_diff(idle: &UiaSnapshot, busy: &UiaSnapshot) -> UiaDiff;
```

B 保留并保持兼容的既有公开函数：`process_keys()`、`display_letter()`、`load_all()`、
`builtin_adapters()`（语义改为**只读模板库**）、`template_for()`、`save_adapter()`、
`delete_adapter()`（语义改为**真删文件**）、`probe_adapter()`、`test_adapter()`、
`list_running_apps()`、`expand_env_path()`、`integration_prompt()`（内容升级为 v2）。

**关键语义变更**：`load_all()` **不再**把内置模板强行注入运行时列表，只返回
`agent_registry::list()` 的结果（用户真正落盘的 Agent）。内置模板只出现在
「本机发现」与「+ 添加」里。

### 2.2 注册表（C 定义，B/D/F 依赖）

`modules/agent_registry.rs`：

```rust
#[derive(Clone, Debug, Serialize)]
pub struct RegistryEntry {
    pub spec: AgentAdapterSpec,   // B 的结构
    pub file_path: String,
    pub builtin: bool,            // 恒为 false（内置模板不落盘）；保留字段以兼容旧 AdapterView
}

pub fn dir() -> std::path::PathBuf;                       // = paths::agents_dir()
pub fn list() -> Vec<RegistryEntry>;                      // 只读 agents/*.json（热加载）
pub fn get(app_or_id: &str) -> Option<RegistryEntry>;    // 忽略大小写
pub fn save(spec: AgentAdapterSpec) -> Result<String, String>;  // 原子写 agents/<id>.json
pub fn remove(app_or_id: &str) -> Result<String, String>;       // 真删文件（能加就能删）
pub fn templates() -> Vec<AgentAdapterSpec>;             // 内置只读模板库（豆包/Muse/…）
pub fn template_for(id_or_app: &str) -> Option<AgentAdapterSpec>;
pub fn migrate_once();                                    // 旧 config.agents.added + adapters/*.json → agents/*.json（幂等）
```

B 的 `load_all()/save_adapter()/delete_adapter()/builtin_adapters()/template_for()`
**必须**改为委托给上面这些函数（保持旧签名，行为按新语义）。

### 2.3 统一状态机与存储（C 定义，B/D/O 依赖）

`modules/agent_store.rs` 新增：

```rust
pub const CONF_HOOK: u8 = 100;
pub const CONF_WEB: u8 = 90;
pub const CONF_DB: u8 = 80;
pub const CONF_UIA: u8 = 70;
pub const CONF_WATCH: u8 = 60;
pub const CONF_IO: u8 = 50;
pub const CONF_TITLE: u8 = 40;
pub const CONF_PROCESS: u8 = 10;

#[derive(Clone, Debug)]
pub struct SignalEvent {
    pub app: String,
    pub session_id: String,      // 空 → "probe"
    pub source: &'static str,    // "hook" | "web" | "db" | "uia" | "watch" | "io_stream" | "title"
    pub confidence: u8,
    pub state: String,           // 归一化后的 8 细态：thinking|run|wait_approval|wait_input|compacting|done|err|idle
    pub text: String,
    pub pid: Option<u32>,
    pub now_ms: i64,
}

/// 全来源统一入口：置信度仲裁 + 滞回防抖 + 自动计时 + 终态归档历史
pub fn ingest_signal(ev: SignalEvent);
pub fn flush_now();              // 立即落盘（退出 / 测试用）
pub fn start_persist_worker();   // 2 秒节流防抖落盘守护线程（幂等）
```

滞回规则（必须实现）：
- `confidence >= 80`（Hook / Web / DB）：**立即**切换；
- `confidence < 80`（UIA / Watch / IO / Title）：进入需连续 `enter` 次确认（默认 1.5s，按 1s 采样即 2 次），
  退出需连续 `exit` 秒静默（默认 3s）；
- 低置信信号**不得**覆盖当前更高置信度的活跃状态（例如 Hook 的 run 不会被 IO 脉冲的 idle 顶掉）；
- 任何来源从 `idle → run/thinking/wait_*` 自动补 `started_at`；`run → idle/done` 且持续 ≥ 3s
  自动写一条 `done` 进 `history`（带 `duration_ms`）；
- `upsert_session()` 保持既有语义与签名（Hook 路径继续用它），但**落盘改为节流**（脏标记 + 2s 防抖），
  `flush_now()` / 进程退出时必须落盘；既有 4 个测试必须继续通过。

### 2.4 图标引擎（A 定义，B/D/O/E 依赖）

`engine/icon.rs`：

```rust
#[derive(Clone, Debug, Default)]
pub struct IconRequest {
    pub app: String,
    pub process_keys: Vec<String>,      // 小写、无 .exe
    pub desktop: bool,
    pub exe: Option<String>,            // 支持 %VAR% 展开
    pub package_family: Option<String>, // 支持 * 通配
    pub icon_path: Option<String>,
    pub icon_data_url: Option<String>,
    pub pid: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct IconResult {
    pub data_url: String,
    pub source: &'static str,  // "custom" | "uwp_assets" | "package_scan" | "exe_jumbo" | "exe_shell"
    pub rev: String,           // 缓存版本哈希（源文件 mtime + 管线版本 + 尺寸），前端据此热更新
}

pub fn resolve(req: &IconRequest) -> Option<IconResult>;         // 同步真抽（可慢）
pub fn resolve_cached(req: &IconRequest) -> Option<IconResult>;  // 内存缓存；缺失项 10s 后台重试
pub fn cached_map() -> std::collections::HashMap<String, String>; // 旧 API，key 统一小写
pub fn known() -> Vec<Source>;                                  // 旧 API，保留
pub fn invalidate(app: &str);                                   // 清内存 + 删磁盘缓存，强制重抽
pub fn brand_color_for(app: &str, configured: Option<&str>) -> String; // "#RRGGBB"，缺省按名字哈希生成低饱和度高级色
```

必须实现的质量修复：
1. **Alpha 包围盒自动裁剪**：拿到 RGBA 后扫描 `alpha > 16` 求 bbox；若有效内容宽高 < 画布 60% 或偏向一角，
   裁出有效区域按 84% 安全占比居中绘制到 128×128，再 Lanczos 缩放；
2. **UWP 智能定位**：exe 在 `WindowsApps` 时向上找 `AppxManifest.xml`，解析 `<Logo>` 与
   `uap:VisualElements` 的 `Square44x44Logo` / `Square150x150Logo`；另支持 `package_family` 通配扫描
   `%LOCALAPPDATA%\Packages\`（**不要**遍历无权限的 `C:\Program Files\WindowsApps` 根目录）；
3. **优先选有可见窗口的进程 PID** 抽图（避开 Electron 渲染子进程 / helper）；
4. **动态 Agent 追图**：给了 `pid` 时用 `QueryFullProcessImageNameW` 抽图；
5. **缓存版本号升级**为 `<slug>-<stamp>-v3.png`，`rev` 参与前端热更新；
6. **索引大小写不敏感**（`app.to_ascii_lowercase()` 为 key）；
7. 旧测试（`known_table_is_consistent` / `opencode_excludes_background_cli_*` /
   `desktop_agents_lock_icon_source_to_main_process` / `package_logo_prefers_big_unplated` /
   `png_roundtrip_2x2` / `icons_smoke`）**必须保留并通过**。

### 2.5 桥接 / CLI / Tauri 命令（D 定义）

`modules/agentbridge.rs`：
- `/signal` JSON 额外接受可选字段 `pid`（u32）、`exe`（字符串）、`icon`（data URL），
  并写进 `SessionRecord`（`pid` 已有字段；`exe`/`icon` 存到新增的可选字段 `icon_hint: Option<String>`）；
- 保持既有鉴权（`Authorization: Bearer` / `X-Atoll-Token` / `?token=`）与 401 行为不变；
- 既有测试必须继续通过。

`modules/agent_cli.rs`（新）：

```rust
pub fn maybe_run_cli() -> Option<i32>;   // 命中 --doctor/--inspect/--test-agent/--signal/--help 时返回退出码
```

| 命令 | 行为 |
|---|---|
| `--signal` | 保持既有：读 stdin JSON，自动带上 `bridge.json` 的 port + token 转发到 `/signal`；Atoll 未开时静默 exit 0 |
| `--doctor` | 输出 JSON：bridge 端口 / 监听状态 / 鉴权是否就绪 / 已加载 Agent 列表 / 每个 Agent 图标是否命中与来源 / 各探针层耗时与错误 |
| `--inspect <process>` | 输出 JSON（`agent_adapters::inspect_process`）：进程树、可见窗口（含 UWP 宿主标记）、底部区域 UIA 控件清单、实时 I/O 采样、图标抽取结果 |
| `--test-agent <id>` | 连续采样 3 秒，输出各层探针命中详情与最终裁决状态（`agent_adapters::diagnostics` + `probe_adapter`） |
| `--help` | 列出上述子命令 |

`main.rs`：把 CLI 短路从 `modules::agentbridge::maybe_run_cli_hook()` 换成
`modules::agent_cli::maybe_run_cli()`（内部可继续调用 `agentbridge::maybe_run_cli_hook()`）。

`host/agents.rs` 新增 Tauri 命令（**必须注册到 `main.rs` 的 `invoke_handler`**）：

```rust
agent_registry_list() -> Vec<RegistryEntry>
agent_diagnostics(app: String) -> ProbeDiagnostics
agent_icon_refresh(app: String) -> Result<String, String>   // icon::invalidate + 重新 resolve，返回来源
agent_icon_set(app: String, path: Option<String>, data_url: Option<String>) -> Result<String, String>
agent_inspect(process: String) -> InspectReport
agent_doctor() -> serde_json::Value
agent_uia_sample(app: String) -> Option<UiaSnapshot>          // 差分嗅探：抓一份当前快照
agent_uia_diff(app: String, idle: UiaSnapshot, busy: UiaSnapshot) -> UiaDiff
```

既有命令（`agent_adapters_list` / `agent_adapter_save` / `agent_adapter_delete` /
`agent_adapter_test` / `agent_running_apps` / `agent_integration_prompt` /
`agent_manage_state` / `agent_add_discovered` / `agent_remove` …）**签名保持不变**，
但内部改为走注册表：`agent_adapter_delete` / `agent_remove` 必须**真删** `agents/<id>.json`
（并卸 Hook），删除后重启不再自动冒出。

### 2.6 前端行数据契约（O 产出，E/F 消费）

`agents::fetch()` 的 `rows[]` 每行（**在既有字段全部保留的基础上新增**）：

```jsonc
{
  "app": "豆包", "letter": "豆",
  "state": "run",                    // 粗态："" | "run" | "wait" | "err"（不变）
  "fine_state": "run",               // 8 细态：thinking|run|tool|compacting|wait|done|idle|err
  "activity": "正在生成",
  "running": true, "online": true,
  "started_at": 1737000000000, "elapsed_ms": 12000,
  "icon": "data:image/png;base64,…", // 可能为 null
  "icon_rev": "a1b2c3",              // 图标缓存版本；变化即热更新 .agb-core
  "icon_source": "uwp_assets",       // custom|uwp_assets|package_scan|exe_jumbo|exe_shell|"letter"
  "brand_color": "#3B82F6",
  "source": "io_stream",             // 当前状态来自哪一层
  "diag": { "process": {...}, "uia": {...}, "io_stream": {...}, "watch": {...}, "title": {...}, "verdict": "…" }
}
```

`sessions[]` 子会话项保持既有字段；新增 `fine_state`（可选）。

**E 必须实现**：
1. `.agb` / `.badge.agent` 上记录 `dataset.iconRev` 与 `dataset.letter`；增量刷新（`patchPanel` / `syncBar`）
   一旦发现 `icon_rev` 或 `letter` 变化，**只原地替换 `.agb-core` 内部内容**，不动 `.agb-ring`（不打断旋转动画）；
2. 竖排轨道（`rail.css`）取消 `.agb:not(:first-child){display:none}`，改为按优先级
   （`wait > err > run > idle`）最多展示 **3 颗**徽章，超过时在第 3 颗右下角显示 `+N` 汇总角标，悬停展开全部；
3. 8 细态文案：`思考中…` / `正在生成` / `正在用 <tool>` / `整理上下文…` / `等你审批` / `做完了 · 用时 1 分 12 秒`；
4. `diag` 缺失时不得报错（向后兼容）。

**F 必须实现**（设置页）：
1. 「Agent 接入」每条已添加 Agent 卡片可展开「诊断详情」：徽章预览 + 图标来源 + 「更换图标 / 重新抽图」按钮；
   每层探针实时灯牌与读数（`进程 ✓ (doubao.exe + 4 子进程)` · `UIA ○ (未见停止按钮, 42ms)` · `IO流 ✓ (18.4 KB/s → 正在生成)`）；
2. 编辑 Agent 表单支持自定义图标（本地 `.png/.ico/.svg` 路径或 data URL）与 `brand_color`；
3. 「+ 添加」/「移除」走注册表（`agent_registry_list` / `agent_adapter_save` / `agent_adapter_delete`），
   移除后立即从列表消失且重启不再出现；
4. 「空闲 vs 生成」UIA 差分嗅探向导：两次 `agent_uia_sample` + 一次 `agent_uia_diff`，把建议规则一键填进表单；
5. 「让 AI 帮我接」提示词入口继续可用（`agent_integration_prompt`）。

### 2.7 Web Bridge（G）

- `extensions/web-bridge/`：极简 Chrome/Edge 扩展（manifest v3 + 规则表 + background），
  监听各主流 AI 网页的「停止生成」DOM 变化与 `fetch` SSE 生命周期，
  通过 **Native Messaging** 把 `thinking/run/done/err` + 对话标题推给本机宿主；
- `src-tauri/src/modules/agent_webbridge.rs`：Native Messaging 宿主（stdin/stdout 长度前缀协议），
  收到事件后调用 `agent_store::ingest_signal`（source = `"web"`, confidence = 90）；
  提供 `pub fn spawn()`, `pub fn host_manifest_path() -> PathBuf`, `pub fn register_host() -> Result<String,String>`（写注册表 `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.atoll.webbridge` 等）。
- 不得引入新 crate；不得阻塞主进程；扩展代码必须可读、无追踪、无后端。

## 3. 验收清单（来自方案文档第八章）

- 豆包桌面端：发长问题 → 2 秒内绿环旋转、显示「正在生成」并实时读秒；最小化后绿环仍转；结束 3 秒内回落并进「最近完成」（带耗时）。
- Muse 商店版：穿透 `ApplicationFrameHost`，徽章是高清居中的 Muse Logo，不是白框或字母 M。
- 外部 Agent 用提示词接入：能 `--inspect` → 写配置 → `--test-agent` 验证；`--signal` / HTTP（带 Token）零 401；岛上无需重启即热更新徽章与状态。
- 能加就能真删：移除后重启不再冒出；竖排停靠时多个运行中 Agent 均可见（待审批优先置顶）。
- 性能：5+ Agent 时 `agents::fetch()` < 50ms，无模块超时，CPU 增量 < 1%。
