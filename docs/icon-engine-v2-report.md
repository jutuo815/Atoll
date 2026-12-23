# 图标引擎 v2 改造报告（A · `engine/icon.rs`）

> 改造范围：仅 `src-tauri/src/engine/icon.rs`（整体重写，旧公开 API 与旧测试全部保留）。
> 验证命令：`cargo check --offline --manifest-path src-tauri\Cargo.toml`（工作目录 `C:\WorkXingYao\Atoll`）。
> 未跑 `cargo test`（协调者最后统一跑）。

## ① 实际实现的公开 API 签名（逐条对照契约 §2.4）

| 契约要求 | 实现签名 | 偏离说明 |
|---|---|---|
| `IconRequest` | `#[derive(Clone, Debug, Default)] pub struct IconRequest { pub app: String, pub process_keys: Vec<String>, pub desktop: bool, pub exe: Option<String>, pub package_family: Option<String>, pub icon_path: Option<String>, pub icon_data_url: Option<String>, pub pid: Option<u32> }` | 无偏离，字段名/类型一致 |
| `IconResult` | `#[derive(Clone, Debug)] pub struct IconResult { pub data_url: String, pub source: &'static str, pub rev: String }` | 无偏离；`source` 取值 `custom` / `uwp_assets` / `package_scan` / `exe_jumbo` / `exe_shell` |
| `resolve` | `pub fn resolve(req: &IconRequest) -> Option<IconResult>` | 无偏离；同步真抽（可慢），失败返回 `None`（前端退字母 + brand_color） |
| `resolve_cached` | `pub fn resolve_cached(req: &IconRequest) -> Option<IconResult>` | 无偏离；内存缓存，缺失项 10s 重试 |
| `cached_map` | `pub fn cached_map() -> HashMap<String, String>` | **一处兼容处理**：key 统一小写（契约要求）；同时写入一份原大小写键，兼容尚未改造的旧调用方（`modules/agents/mod.rs`、`host/onboarding.rs` 目前按原大小写 `icons.get(s.app)`）。旧调用方改完后可去掉原大小写副本 |
| `known` | `pub fn known() -> Vec<Source>` | 无偏离；旧内置模板表原样保留，`Source` 结构与 `process_keys / main_keys / icon_keys` 方法不变 |
| `invalidate` | `pub fn invalidate(app: &str)` | 无偏离；清内存缓存 + 删磁盘 slug 前缀缓存文件，强制重抽 |
| `brand_color_for` | `pub fn brand_color_for(app: &str, configured: Option<&str>) -> String` | 无偏离；配置合法 `#RRGGBB` 透传（归一小写），否则 FNV-1a 哈希出低饱和（42–59%）、中高明度（55–66%）色，同名稳定 |
| `icon_data_url(&Source)` | `pub fn icon_data_url(src: &Source) -> Option<String>` | 无偏离；v1 兼容入口，内部折成 `IconRequest` 走新管线，另保留旧 `package_dir` 绝对目录兜底 |

### 管线顺序（契约 §2.4.2）
1. 显式 `icon_data_url` → `custom`（不落盘）；
2. 显式 `icon_path`（png 解码裁剪；ico/jpg 走 shell；svg 无栅格化依赖，退 `None`）→ `custom`；
3. exe 定位：`pid` 直抽（`QueryFullProcessImageNameW`）→ 运行中主进程 exe → 记录的安装路径（`%VAR%` 展开）；
4. exe 属商店包：先解析 `AppxManifest.xml`（`<Logo>`、`Square44x44Logo`、`Square150x150Logo`）→ `uwp_assets`；再扫 `Assets` 目录（沿用旧 `logo_score` 大小/unplated 打分）；
5. 从 exe 抽图标：`SHIL_JUMBO/EXTRALARGE` → `ExtractIconExW` → `SHGetFileInfoW`，来源分别标 `exe_jumbo` / `exe_shell`；
6. `package_family` 通配扫描 `%LOCALAPPDATA%\Packages\`（**未遍历** `C:\Program Files\WindowsApps` 根目录）→ `package_scan`；
7. 全部失败 → `None`。

## ② 改动要点

- **Alpha 包围盒自动裁剪**：`alpha > 16` 求 bbox；有效内容宽/高 < 画布 60% 或包围盒中心偏到一角（中间 30% 带状区之外）时裁出，按 84% 安全占比缩放到盒子内，居中贴到 128×128 透明画布，再 Lanczos 缩放（复用 `resample::resize_rgba`）；铺满画布的图直接等比收到 128 以内。
- **缓存版本升级**：文件名 `<slug>-<stamp>-v3.png`；`rev` = sha256(`mtime|v3|128`) 前 8 位，供前端热更新；旧 v2/v1 缓存不复用；同 slug 旧版本戳文件自动清理。
- **进程定位**：一次 Toolhelp 快照 + 一次 `EnumWindows`；优先「拥有可见窗口的 PID」，helper / 渲染子进程由 `activate::stem_matches` 排除；`pid` 直抽走 `QueryFullProcessImageNameW`。
- **索引大小写不敏感**：`app.trim().to_ascii_lowercase()` 作为内存缓存 key；`slug_of` 小写化。
- **清单解析**：不引入 xml crate，按属性名/元素名做轻量文本解析（包清单结构稳定）；斜杠归一化后相对包根解析。
- **零新增依赖**：未改 `Cargo.toml`，未加 windows feature；复用既有 `sha2`、`base64`、`png`、`windows` 0.58。
- **测试**：6 个旧测试原样保留（`png_roundtrip_2x2` / `known_table_is_consistent` / `opencode_excludes_background_cli_*` / `desktop_agents_lock_icon_source_to_main_process` / `package_logo_prefers_big_unplated` / `icons_smoke`）；新增 8 个纯逻辑单测：
  1. `alpha_bbox_finds_corner_block` — bbox 圈定角落红块；
  2. `crop_fit_centers_small_content` — 小内容裁后居中、四角透明；
  3. `manifest_parses_logo_and_visual_elements` — `<Logo>` 与两个 VisualElements 属性解析；
  4. `package_family_wildcard_match` — 通配/忽略大小写/不相关目录排除；
  5. `brand_color_stable_valid_and_configured_passes` — 同名稳定、格式合法、配置透传、非法配置回退；
  6. `rev_stable_and_changes_with_input` — 同输入稳定、mtime 变则 rev 变；
  7. `slug_lowercases_and_hyphenates` — slug 规则；
  8. `empty_request_resolves_to_none` — 空请求安全返回 `None`，不 panic。

## ③ cargo check 结果与遗留错误

- `engine/icon.rs` 本身：**0 error / 0 warning**（过滤检查输出无任何 `icon.rs` 行）。
- 整 crate 仍有 **79 个 error / 4 warning**，全部来自并行改造中别人负责的文件，按契约未越权修改。归类如下（供协调者分派）：

### B · `modules/agent_adapters.rs`（类型/字段尚未补齐，连带报错）
- 缺失类型：`IconRule`、`IoStreamRule`、`Probes`、`TitleRule`、`ProbeDiagnostics`、`InspectReport`、`UiaDiff`、`UiaSnapshot`；
- 缺失函数：`diagnostics`、`inspect_process`；
- `AgentAdapterSpec` 缺失字段：`id`、`brand_color`、`uwp_host`、`package_family`、`icon`、`probes`、`notes`；
- `UiaRule` 缺失字段：`busy_match`、`wait_match`、`busy_automation_ids`、`wait_automation_ids`、`control_types`、`region`、`wake_chromium`、`uwp_corewindow`、`busy_when_disabled`、`scan_limit`；
- `AdapterProbeResult` 缺失 `source` 字段。
- 连带报错文件：`agent_registry.rs`、`agent_cli.rs`、`host/agents.rs`、`agent_io.rs`。

### B · Cargo.toml feature
- `agent_io.rs:106` 使用 `Win32_NetworkManagement::IpHelper`，该 feature 未在 `Cargo.toml` windows features 数组启用（B 负责加 feature）。

### C · `modules/agent_registry.rs`
- `dir_override()` 返回类型与 `OnceLock<Mutex<Option<PathBuf>>>` 不匹配；`get_or_init` 误用导致 `lock()` 方法找不到；
- 大量 `AgentAdapterSpec` / `UiaRule` 字段缺失（根因同 B，类型定义在 B 侧）。

### D · `main.rs` / `host/agents.rs` / `modules/agent_cli.rs` / `modules/agentbridge.rs`
- `main.rs` 已注册 8 个 Tauri 命令，但 `host/agents.rs` 尚未定义：`agent_registry_list`、`agent_diagnostics`、`agent_icon_refresh`、`agent_icon_set`、`agent_inspect`、`agent_doctor`、`agent_uia_sample`、`agent_uia_diff`；
- `agent_cli.rs` 引用 `agentbridge` 模块（未在该作用域声明）；`diagnostics` / `inspect_process` 缺失（根因同 B）；
- `agentbridge.rs:274/344` 写 `SessionRecord.icon_hint`，但 `SessionRecord`（C 侧 `agent_store.rs`）尚无该字段；`agent_cli.rs:79-82` 读 `spec.icon / package_family`（根因同 B）。

### B · `modules/agent_io.rs` 实现细节
- `EnumWindows` 回调签名不匹配（形参应为 `LPARAM`，当前写成 `isize`）；未使用的 `HANDLE` 导入告警。

## ④ 需要其它负责人配合的点

1. **（O/D 配合）`cached_map` key 兼容**：当前同时写小写键与原大小写键。`modules/agents/mod.rs` 第 433/523/615 行、`host/onboarding.rs` 的 `icons.get(...)` 改为按 `app.to_ascii_lowercase()` 取键后，可让我删掉原大小写副本。
2. **（D 配合）图标命令接线**：`agent_icon_refresh(app)` 应调用 `icon::invalidate(app)` 后重新 `resolve`；`agent_icon_set(app, path, data_url)` 应把路径/data URL 写进对应 Agent 的 `IconRule`。这两条命令我侧 API 已就绪，等待 D 在 `host/agents.rs` 落地。
3. **（B 配合）`IconRequest` 字段映射**：B 侧 `AgentAdapterSpec.icon`（`IconRule { path, data_url, exe }`）、`package_family`、`pid` 组装成 `IconRequest` 时：`exe` 来自 `IconRule.exe`（不是旧 `Source.exe`）；`icon_path = IconRule.path`；`icon_data_url = IconRule.data_url`。
4. **未实现项说明**：SVG 显式路径当前退 `None`（仓库无栅格化依赖）；如前端需要 SVG 徽章，需另行引入渲染库（属新依赖，需协调者批准）。
5. **缓存命中时的来源标签**：exe 路径缓存命中后 `source` 回退默认 `exe_jumbo`；若诊断页需要区分缓存图究竟是 jumbo 还是 shell，需在缓存旁写一个小 sidecar 记录来源（当前未做，契约未强制）。
