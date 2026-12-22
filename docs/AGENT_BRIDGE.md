# Atoll Agent 状态桥接协议（阶段二）

Atoll 不只读进程/窗口：任何 Coding Agent 都可以通过 **本地端口** 或 **信号文件** 上报
`思考中 / 等审批 / 完成 / 报错` 以及 **单次任务耗时**，岛会在 1 秒内刷新（端口通道
直接触发 agents 模块刷新，文件通道等下一轮 15s 轮询）。

## 1. 本地端口（推荐）

监听：`http://127.0.0.1:17850`（只绑回环地址，不对外网开放）

```http
POST /signal          （/hook 等价）
Content-Type: application/json
```

字段：

| 字段 | 必填 | 说明 |
|---|---|---|
| `app` | 是 | 显示名，要和 Atoll 的 Agent 行一致：`Claude Code` / `OpenCode` / `Antigravity` / `Cursor` / `Codex` / `Gemini` / `Muse` / `豆包`。兼容 `agent` 字段名。 |
| `state` | 是 | `thinking`（思考中）/ `run`（干活中）/ `wait` 或 `wait_approval`（等审批）/ `done` 或 `completed`（完成）/ `err` 或 `error`（报错）/ `idle`（空闲） |
| `text` | 否 | 一句话说明，如「正在改登录页」 |
| `need_id` | 否 | 稳定标识；同一条待审批不会重复提醒，点「去处理」后不再冒出来 |
| `ttl` | 否 | 秒，默认 300；超过 ttl 没更新自动作废 |
| `started_at` | 否 | 本次任务开始的毫秒时间戳（Atoll 自动算耗时） |
| `duration_ms` | 否 | 也可以直接给本次任务耗时（毫秒） |

完成/报错时 Atoll 会把耗时写进活动文案（如 `做完了 · 改登录页 · 用时 1 分 23 秒`），
行数据里同时带 `elapsed_ms`。

健康检查：`GET http://127.0.0.1:17850/health` → `{"ok":true,"service":"atoll-agent-bridge",...}`

一行上报（PowerShell）：

```powershell
pwsh -File tools\atoll-signal.ps1 -App "Claude Code" -State thinking -Text "在改登录页"
```

或直接用 curl：

```bash
curl -s http://127.0.0.1:17850/signal -H "Content-Type: application/json" \
  -d '{"app":"Codex","state":"wait_approval","text":"要执行 rm -rf build/","need_id":"codex-42"}'
```

## 2. 信号文件（端口不可用时）

把同样的 JSON 写到 `%APPDATA%\atoll\signals\<任意名>.json`（文件修改时间参与 TTL）：

```json
{ "app": "Cursor", "state": "done", "text": "修好了 3 个测试", "duration_ms": 83000 }
```

## 3. 各 Agent 接入示例

> 各工具 Hook 名称/配置格式可能随版本变化，下面是可直接照抄的**命令调用**；放到对应
> 工具的「启动任务 / 需要审批 / 结束 / 出错」事件里即可。

### Claude Code（Hooks）

`~/.claude/settings.json`：

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [ { "type": "command", "command": "pwsh -NoProfile -File C:/WorkXingYao/Atoll/tools/atoll-signal.ps1 -App \"Claude Code\" -State thinking -StartedAt $([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())" } ] }
    ],
    "PreToolUse": [
      { "matcher": "*", "hooks": [ { "type": "command", "command": "pwsh -NoProfile -File C:/WorkXingYao/Atoll/tools/atoll-signal.ps1 -App \"Claude Code\" -State wait -Text \"等待工具调用\"" } ] }
    ],
    "Stop": [
      { "hooks": [ { "type": "command", "command": "pwsh -NoProfile -File C:/WorkXingYao/Atoll/tools/atoll-signal.ps1 -App \"Claude Code\" -State done -Text \"本轮完成\"" } ] }
    ]
  }
}
```

（Claude Code 的 Hook 事件若在你的版本里不同，把同样的命令挂到对应事件即可；
`-StartedAt` 建议在会话开始事件里写到一个临时文件，完成时通过 `-DurationMs` 上报。）

**开箱即用（推荐）**：仓库自带 `tools/agent-hooks/`，不用手写上面这些命令：

```powershell
# 自动合并进 ~/.claude/settings.json（只增删带 atoll-hook.ps1 的项，先备份 settings.json.atoll-bak.*）
powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-claude-code.ps1
# 只看会写入什么、不动文件
powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-claude-code.ps1 -DryRun
# 移除
powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-claude-code.ps1 -Uninstall
```

它把 `tools\agent-hooks\atoll-hook.ps1` 挂在这些事件上（stdin 的 `tool_name` / `prompt` 会被读成一句说明）：
`UserPromptSubmit→thinking`、`PreToolUse→run`、`PostToolUse→thinking`、`Notification→wait`、`Stop / SubagentStop→done`。
单个 Hook 也可以手动调用：`powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook tool -App "Claude Code"`。
Hook 速度优先：同一进程内直接 POST，800ms 超时，失败吞掉并 `exit 0` —— Atoll 没开时静默跳过、不会卡住 Agent。

### OpenCode

OpenCode 已有本地 SQLite 适配（Atoll 会只读 `opencode.db` 显示最近会话）。
需要精确到「思考中 / 等审批 / 完成 / 报错」时，在插件的 `event` 订阅里调用：

```js
import { execFile } from "node:child_process";
const report = (state, text = "") =>
  fetch("http://127.0.0.1:17850/signal", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ app: "OpenCode", state, text }),
  }).catch(() => {});
// session.status -> report("thinking"); permission.updated -> report("wait_approval")
// session.idle -> report("done"); session.error -> report("err")
```

**开箱即用（推荐）**：OpenCode 各版本的插件事件 API 不一致，所以仓库里给的是一个**只读 DB 探针插件**，
不依赖任何版本的事件名：每 1.2s 看一次 `~/.local/share/opencode/opencode.db` 的最新活跃会话
（最新 assistant 还没 completed / 最新 tool part 还是 running → `run`；tool 出错 → `err`；
会话 idle 或 assistant 有 completed 时间 → `done` 并带 `duration_ms`；有新 user 消息 → `thinking`），
状态变化才 POST `127.0.0.1:17850/signal`（`app="OpenCode"`），Atoll 没开就静默跳过。

```powershell
# 安装（复制到 %USERPROFILE%\.config\opencode\plugins\atoll-status.js，重开 OpenCode 生效）
powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-opencode.ps1
# 只读看看插件现在能从 DB 读到什么状态
powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-opencode.ps1 -CheckOnly
# 卸载
powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-opencode.ps1 -Uninstall
```

不想装插件也可以把 `tools\agent-hooks\atoll-hook.ps1` 挂到 OpenCode 的 shell/命令 Hook 上，或直接
`fetch("http://127.0.0.1:17850/signal", …)`。

两个 Agent 共用的基础设施在 `tools/agent-hooks/`：`_atoll-hook-lib.ps1`（统一上报，同进程 POST、失败吞掉）、
`atoll-hook.ps1`（统一事件入口 `-Hook start|tool|wait|done|err`）、`claude-code.settings.template.json`（模板）。
所有脚本 UTF-8 带 BOM，Windows PowerShell 5.1 与 PowerShell 7 都能跑；端口可用环境变量 `ATOLL_SIGNAL_PORT` 覆盖。

### Cursor

Cursor 支持命令 Hook（不同版本入口名可能是 `hooks.json` / 设置里的 Hooks）。在
「任务开始 / 等待确认 / 完成 / 失败」处调用同一条命令：

```powershell
pwsh -NoProfile -File tools\atoll-signal.ps1 -App "Cursor" -State thinking
pwsh -NoProfile -File tools\atoll-signal.ps1 -App "Cursor" -State wait -Text "等你确认"
pwsh -NoProfile -File tools\atoll-signal.ps1 -App "Cursor" -State done -Text "改完了"
```

### Codex

Codex CLI 可在 wrapper / 任务脚本的前后各加一行：

```powershell
$t0 = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
pwsh -File tools\atoll-signal.ps1 -App "Codex" -State thinking -StartedAt $t0
# ... 运行 codex ...
pwsh -File tools\atoll-signal.ps1 -App "Codex" -State done -DurationMs ([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() - $t0)
```

### Antigravity

Atoll 已读取 `~/.gemini/antigravity/conversations/*.db` 的最新会话；同样可以在其任务
Hook（若版本支持）或外层脚本里调用 `atoll-signal.ps1 -App "Antigravity" ...`。

## 4. 验证

```powershell
Invoke-RestMethod http://127.0.0.1:17850/health
pwsh -File tools\atoll-signal.ps1 -App "Claude Code" -State wait -Text "等你确认合并" -NeedId demo-1
pwsh -File tools\atoll-signal.ps1 -App "Claude Code" -State done -DurationMs 83000
```

打开岛上的 Agent 页或看顶栏翻页消息，应看到对应状态与「用时 1 分 23 秒」。