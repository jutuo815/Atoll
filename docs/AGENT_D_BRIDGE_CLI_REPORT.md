# D 侧交付报告：桥接 / CLI 自检工具链 / Tauri 命令（契约 §2.5）

> 范围：`agentbridge.rs`、`agent_cli.rs`（新）、`main.rs`、`host/agents.rs`。
> 验证：`cargo check --offline --manifest-path src-tauri/Cargo.toml` 通过（EXIT=0）；
> `cargo check --tests --offline` 我负责的测试代码编译通过（其余 B/C 测试模块另有并行残留错误，见下）。
> 未运行 `cargo test`（按协调者要求最后统一跑）。

## ① 实际实现的命令与函数签名（逐条对照契约 §2.5）

### Tauri 命令（`src-tauri/src/host/agents.rs`，均已注册进 `main.rs` 的 `invoke_handler!`）

| 契约签名 | 实现情况 | 偏离 |
| --- | --- | --- |
| `agent_registry_list() -> Vec<RegistryEntry>` | ✅ 直调 `agent_registry::list()` | 无 |
| `agent_diagnostics(app: String) -> ProbeDiagnostics` | ✅ 经 `resolve_spec` 取规格后调 `agent_adapters::diagnostics(&spec)` | 契约固定无 `Result`；找不到规格时退到默认规格，探针层在进程层报未命中，不向上抛错 |
| `agent_icon_refresh(app: String) -> Result<String, String>` | ✅ `icon::invalidate(app)` → `icon::resolve(&req)`；成功后 `registry.refresh(MODULE_AGENTS)` + `emit("atoll://cfg-changed")`，返回命中来源 | 无 |
| `agent_icon_set(app: String, path: Option<String>, data_url: Option<String>) -> Result<String, String>` | ✅ 读写 spec 的 `icon` 字段 → `registry::save` → `icon::invalidate` → refresh + emit | 空串视为未传；`exe` 子字段本命令不写 |
| `agent_inspect(process: String) -> InspectReport` | ✅ 直调 `agent_adapters::inspect_process(&process)` | 无 |
| `agent_doctor() -> serde_json::Value` | ✅ bridge 端口/监听/鉴权 + 全部注册表 Agent 的图标命中与探针诊断 | 无 |
| `agent_uia_sample(app: String) -> Option<UiaSnapshot>` | ✅ `resolve_spec` 后 `agent_adapters::uia_snapshot(&spec)` | 无 |
| `agent_uia_diff(app: String, idle: UiaSnapshot, busy: UiaSnapshot) -> UiaDiff` | ✅ `agent_adapters::uia_diff(&idle, &busy)` | `app` 参数契约保留但差分不使用，命名 `_app` |

### CLI 子命令（`src-tauri/src/modules/agent_cli.rs`）

入口：`pub fn maybe_run_cli() -> Option<i32>`——未命中子命令返回 `None`，交回 GUI 启动流程；
在 `main.rs` 单实例检查**之前**短路，不启 GUI、不抢互斥锁。

| 子命令 | 实现情况 |
| --- | --- |
| `--signal` | 复用 `agentbridge::maybe_run_cli_hook()`：读 stdin JSON，自动带 bridge.json 的 port+token 转发；Atoll 未开静默 exit 0 |
| `--hook <agent>` | 同上，走原生 Hook 路由（既有能力保留） |
| `--doctor` | 纯 JSON 到 stdout：bridge 端口 / 可达性 / 鉴权就绪 / 已加载 Agent 列表 / 每个 Agent 图标命中与来源 / 各探针层诊断 / 错误列表；端口探活 300ms 超时 |
| `--inspect <process>` | 调 `agent_adapters::inspect_process`，JSON 输出；缺参数走 stderr，退出码 2 |
| `--test-agent <id>` | 连续采样 3 秒（每 500ms 一帧诊断快照），输出 `diagnostics` 各层命中 + `probe_adapter` 最终裁决（state/activity/source）；缺参数走 stderr，退出码 2 |
| `--help` | JSON 列出全部子命令及说明 |

输出纪律：正常结果纯 JSON 写 stdout；错误只走 stderr；退出码 2。

### 桥接协议（`src-tauri/src/modules/agentbridge.rs`）

- `/signal` JSON 在既有 `pid` 之外，额外接受可选 `exe`（别名 `executable`/`exe_path`）、`icon`（别名 `icon_data_url`/`data_url`）。
- 两者收敛进 `SessionRecord.icon_hint: Option<String>`（JSON 对象字符串 `{"exe":...,"icon":...}`，只保留非空项）；缺省为 `None`，旧客户端不上报不影响既有行为。
- 鉴权与 401 行为**完全未改**：Bearer / X-Atoll-Token / ?token=，常量时间比较；`/health` 仍免鉴权。
- 新增 3 个单测：`signal_parses_exe_icon_and_pid_into_record`、`signal_without_hint_fields_keeps_icon_hint_none`、`build_icon_hint_omits_empty_and_returns_none_when_absent`；既有 5 个 bridge 测试保留未改。

## ② 改动要点

1. **`main.rs`**：CLI 短路由 `agentbridge::maybe_run_cli_hook()` 换成 `agent_cli::maybe_run_cli()`；8 条新命令注册进 `invoke_handler!`。
2. **`host/agents.rs`**：
   - 既有写命令改走注册表：`agent_adapter_save` → `agent_registry::save`；`agent_adapter_delete` → `agent_registry::remove`；`agent_remove` 先卸 Hook（仅 Coding Agent id），再 `registry::remove` 真删 `agents/<id>.json`，清活跃/测试会话，刷新 MODULE_AGENTS/QUOTA 并 emit——删除后重启不再自动冒出。
   - 图标管线：refresh/set 均经 `icon::invalidate` 清缓存后重抽；改完 refresh 注册表并发 `atoll://cfg-changed`。
   - 复用小工具：`resolve_spec`（注册表优先，旧适配器目录兜底）、`icon_request`（拼契约 §2.4 `IconRequest`）、`icon_info`（缓存优先，未命中同步真抽）。
3. **`agent_cli.rs`**：全新模块；bridge 可达性用 TCP 300ms 探活（CLI 进程内存里 `is_listening` 恒 false）；`--test-agent` 采样窗口 3 秒，最后一帧诊断 + probe 裁决作为结论。
4. **`agentbridge.rs`**：`make_record` 补 `icon_hint: None`；`build_icon_hint` 收敛 exe/icon；新增 3 个单测。

## ③ cargo check 结果与遗留错误

- `cargo check --offline`：**EXIT=0，无 error**。63 条 warning 均为其它负责人模块的 dead-code（icon.rs、adapters、install、registry、store、uia、webbridge），我负责的 4 个文件无 warning。
- `cargo check --tests --offline`：我负责的 bridge 测试编译通过；测试模块残留 6 个错误，全部位于 B/C 文件（非本轮 D 侧引入）：
  - `agent_uia.rs:541/543/545`：`RECT` 类型未在作用域；
  - `agent_adapters.rs:1126/1127`：类型不匹配；
  - `agent_registry.rs:377`：`OnceLock` 上 `as_ref` 未满足 trait 边界。
- 未跑 `cargo test`。

## ④ 需要其它负责人配合的点

### A（图标引擎 `engine/icon.rs`）
- 我已按契约 §2.4 调用：`IconRequest{app, process_keys, desktop, exe, package_family, icon_path, icon_data_url, pid}`、`IconResult{source, rev, ...}`、`resolve(&IconRequest) -> Option<IconResult>`、`resolve_cached(&IconRequest) -> Option<IconResult>`、`invalidate(&str)`。
- 请确认这些名字/字段与 A 的实现对齐；当前旧 `known()`/`icon_keys` 等仍被旧命令复用，未删。

### B（探针 / 适配器 `agent_adapters.rs`、`agent_uia.rs`、`agent_io.rs`）
- 需对外提供：`ProbeDiagnostics{process,uia,io_stream,watch,title,verdict}`、`InspectReport`、`UiaDiff`、`IconRule`、`AgentAdapterSpec`，以及 `diagnostics` / `inspect_process` / `uia_snapshot` / `uia_diff` 签名。
- **`UiaSnapshot` / `UiaControl` 必须派生 `serde::Deserialize`**：`agent_uia_diff` 命令要把两份快照作为入参从前端 JSON 反序列化；仅 `Serialize` 会过不了 Tauri `CommandArg` 绑定（当前 check 已通过，说明 B 已补，请复核）。
- `AdapterProbeResult.source` 字段需就位（CLI `--test-agent` 裁决输出用）。
- 测试模块残留：`agent_uia.rs` RECT 导入、`agent_adapters.rs:1126` 类型不匹配。

### C（注册表 / 状态机 `agent_registry.rs`、`agent_store.rs`、`agent_install.rs`）
- 注册表 API 已对齐：`list/get/save/remove`、`RegistryEntry{spec,file_path,builtin}`，D 侧直接调用。
- **字段 `SessionRecord.icon_hint: Option<String>` 已由 D 侧加入**（详见下方偏离说明）；C 的状态机可在写会话时回填、读会话时透出。
- `agent_install.rs` 内 `registry::` 短名引用应确认为 `agent_registry::`（并行期间残留，check 已通过请复核）；测试字面量的 `icon_hint: None` 已补齐。

## 偏离「只改 4 个文件」的说明（需协调者知悉）

为避免 D 侧桥接功能与新测试无法编译，本轮对 C 名下两个文件做了**最小机械改动**：

1. `agent_store.rs`：按契约 §2.5 给 `SessionRecord` 增加 `pub icon_hint: Option<String>`（Option 字段反序列化旧落盘 JSON 自动缺省 None，向后兼容），并在全部 `SessionRecord` 字面量补 `icon_hint: None`。
2. `agent_install.rs`：补一处测试 `SessionRecord` 字面量的 `icon_hint: None`（跟随字段新增的机械修正）。

除此之外未改其它负责人文件；未新增 crate 依赖；未执行 commit / stash / reset。
