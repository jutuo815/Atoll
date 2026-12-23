# Atoll Agent 状态桥接协议（阶段二）

Atoll 不只读进程/窗口：任何 Coding Agent 都可以通过 **本地端口** 或 **信号文件** 上报
`思考中 / 等审批 / 完成 / 报错` 以及 **单次任务耗时**，岛会在 1 秒内刷新（端口通道
直接触发 agents 模块刷新，文件通道随 agents 模块每 2.5s 一轮的读取落盘信号）。

## 1. 本地端口（推荐）

监听：`http://127.0.0.1:17850`（只绑回环地址，不对外网开放）

### 1.1 鉴权（v3 起强制）

启动时生成 256bit 强随机 token，写入凭据文件 `%APPDATA%\atoll\bridge.json`：

```json
{ "port": 17850, "token": "<64 位十六进制>", "pid": 12345 }
```

- 文件 ACL 仅当前用户 + SYSTEM 可读；进程内存另留一份供 CLI 短路校验。
- 除 `GET /health`（匿名，响应体不含 token / 凭据 / 会话明细）外，**所有写路由**必须带鉴权头：

  ```http
  Authorization: Bearer <token>
  ```

  或等价的 `X-Atoll-Token: <token>`。无法设置请求头的客户端（如 Claude Code 原生 HTTP Hook）
  可改用查询参数 `?token=<token>`（仅本机回环）。鉴权失败返回 `401 {"ok":false,"error":"unauthorized"}`，
  不透露任何内部状态。
- 本桥接**不下发任何 CORS 头**（`Access-Control-Allow-Origin` 及预检通配头已彻底移除）；
  本地回环、非浏览器跨域场景不需要 CORS 协商。

### 1.2 端口 / token 取值优先级

| 项 | 优先级（高 → 低） |
|---|---|
| 端口（脚本侧） | 环境变量 `ATOLL_SIGNAL_PORT` > `bridge.json` 记录端口 > 默认 `17850` |
| token | 环境变量 `ATOLL_SIGNAL_TOKEN` > `bridge.json` 记录 token > 无鉴权头（服务端将 401） |

服务端监听端口取配置 `agents.bridge_port`（≥1024，否则默认 `17850`）；启动后把实际端口
连同 token 写入 `bridge.json`，供外部脚本读取。仓库内脚本（`atoll-signal.ps1`、
`_atoll-hook-lib.ps1`、`opencode-plugin.js`）均自动读取 `bridge.json`，无需手写 token。

```http
POST /signal          （/hook 等价）
Content-Type: application/json
Authorization: Bearer <token>
```

字段：

| 字段 | 必填 | 说明 |
|---|---|---|
| `app` | 是 | 显示名，要和 Atoll 的 Agent 行一致：`Claude Code` / `OpenCode` / `Antigravity` / `Cursor` / `Codex` / `Gemini` / `Muse` / `豆包`。兼容 `agent` 字段名。 |
| `state` | 是 | 归一到 `thinking` / `run` / `wait_input` / `wait_approval` / `err` / `done` / `idle` / `compacting`。别名兼容：`think/planning/plan`→thinking；`running/busy/tool`→run；`waiting/need/ask/wait_input`→wait_input；`approval/approve/permission`→wait_approval；`failed/fail/error`→err；`complete/completed/finish/finished`→done；`compact/compacting`→compacting。 |
| `text` | 否 | 一句话说明，如「正在改登录页」 |
| `need_id` | 否 | 稳定标识；同一条待审批不会重复提醒，点「去处理」后不再冒出来 |
| `ttl` | 否 | 秒，默认 300；超过 ttl 没更新自动作废 |
| `started_at` | 否 | 本次任务开始的毫秒时间戳（Atoll 自动算耗时） |
| `duration_ms` | 否 | 也可以直接给本次任务耗时（毫秒） |

完成/报错时 Atoll 会把耗时写进活动文案（如 `做完了 · 改登录页 · 用时 1 分 23 秒`），
行数据里同时带 `elapsed_ms`。

健康检查：`GET http://127.0.0.1:17850/health`（匿名免鉴权）→
`{"ok":true,"service":"atoll-agent-bridge","version":3,...}`，不回显 token 与凭据。

一行上报（PowerShell，脚本自动读 `bridge.json` 取端口 + token）：

```powershell
pwsh -File tools\atoll-signal.ps1 -App "Claude Code" -State thinking -Text "在改登录页"
```

或直接用 curl（手动带鉴权头）：

```bash
curl -s http://127.0.0.1:17850/signal \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer <token>" \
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
      { "hooks": [ { "type": "command", "command": "pwsh -NoProfile -File \"{{ATOLL_ROOT}}/tools/atoll-signal.ps1\" -App \"Claude Code\" -State thinking -StartedAt $([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())" } ] }
    ],
    "PreToolUse": [
      { "matcher": "*", "hooks": [ { "type": "command", "command": "pwsh -NoProfile -File \"{{ATOLL_ROOT}}/tools/atoll-signal.ps1\" -App \"Claude Code\" -State wait -Text \"等待工具调用\"" } ] }
    ],
    "Stop": [
      { "hooks": [ { "type": "command", "command": "pwsh -NoProfile -File \"{{ATOLL_ROOT}}/tools/atoll-signal.ps1\" -App \"Claude Code\" -State done -Text \"本轮完成\"" } ] }
    ]
  }
}
```

（`{{ATOLL_ROOT}}` 是仓库根目录占位符：跑 `install-claude-code.ps1` 安装时会自动替换；手工合并时换成你的仓库绝对路径。Claude Code 的 Hook 事件若在你的版本里不同，把同样的命令挂到对应事件即可；`-StartedAt` 建议在会话开始事件里写到一个临时文件，完成时通过 `-DurationMs` 上报。）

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
`UserPromptSubmit→thinking`、`PreToolUse→run`、`PostToolUse→thinking`、`Notification→wait`、`Stop→done`、`SubagentStop→done`。
单个 Hook 也可以手动调用：`powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook tool -App "Claude Code"`。

#### SubagentStop 语义

- **PS1 命令 Hook 模板**（`atoll-hook.ps1`）：`SubagentStop` 映射为 `done`，子 Agent 结束即报完成。
- **原生 HTTP Hook**（`agent_install.rs` 内置适配）：`SubagentStop` 只把该会话的子 Agent 并发计数减一
  （`bump_subagent -1`），**不置 `done`**；`SubagentStart` 计数加一。两套路径语义不同，按接入方式区分。

#### 脚本错误语义（E 定稿）

Hook / 上报脚本**不再无条件吞错恒 `exit 0`**，按连接结果分两类：

| 分类 | 触发条件 | 行为 |
|---|---|---|
| `offline`（Atoll 没在跑） | TCP 连接被拒 / 目标不可达；`bridge.json` 缺失且无环境变量凭据 | 静默退出 `0`；`atoll-signal.ps1` 未加 `-SkipWhenOffline` 时落盘写文件通道兜底，不堆过期文件 |
| `rejected`（已连上但被拒/出错） | HTTP 401 / 4xx / 5xx、请求超时、收发失败、响应体 `ok:false` | 原因写 stderr；默认非零退出（`atoll-signal.ps1` 退出 `1`，`atoll-hook.ps1` 退出 `2`），便于排障 |

兼容开关：`-NeverFail`（`atoll-signal.ps1`）保留旧行为，任何异常都 `exit 0`。
鉴权头读取逻辑不变：`bridge.json` > 环境变量 `ATOLL_SIGNAL_TOKEN`。`opencode-plugin.js`
同口径：连接被拒/不可达静默跳过；4xx/5xx 或其他失败打到插件日志。

### OpenCode

OpenCode 已有本地 SQLite 适配（Atoll 会只读 `opencode.db` 显示最近会话）。
需要精确到「思考中 / 等审批 / 完成 / 报错」时，在插件的 `event` 订阅里调用：

```js
const report = (state, text = "") =>
  fetch("http://127.0.0.1:17850/signal", {
    method: "POST",
    headers: { "Content-Type": "application/json", "Authorization": `Bearer ${bridgeToken}` },
    body: JSON.stringify({ app: "OpenCode", state, text }),
  }).then((r) => { if (!r.ok) console.error(`[atoll] 信号被拒 HTTP ${r.status}`); })
    .catch((err) => {
      // 连接被拒/不可达（Atoll 没开）静默跳过；其余失败打到插件日志
      const code = err?.cause?.errno || err?.cause?.code || "";
      if (!["ECONNREFUSED", "ENOTFOUND", "EHOSTUNREACH", "ECONNRESET"].includes(code))
        console.error(`[atoll] 信号上报失败：${err?.message || err}`);
    });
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

两个 Agent 共用的基础设施在 `tools/agent-hooks/`：`_atoll-hook-lib.ps1`（统一上报，同进程 POST、按 §脚本错误语义分类）、
`atoll-hook.ps1`（统一事件入口 `-Hook start|tool|wait|done|err`）、`claude-code.settings.template.json`（`{{ATOLL_ROOT}}` 占位符模板）。
脚本为 UTF-8 带 BOM，Windows PowerShell 5.1 与 PowerShell 7 都能跑；端口可用环境变量 `ATOLL_SIGNAL_PORT` 覆盖。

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

## 5. 更新清单签名约定（engine/update.rs）

清单地址来自配置 `updates.manifest_url`，默认为空（只做本地版本检查，不联网更新）。版本清单必须带 Ed25519 签名，缺签名 / 签名不符 / 公钥未配置一律拒绝更新：

```json
{
  "version": "0.4.0",
  "url": "https://example.com/Atoll_0.4.0_x64-setup.exe",
  "kind": "nsis",
  "sha256": "下载文件的 SHA-256（十六进制）",
  "notes": "本次更新说明",
  "signature": "base64(Ed25519 签名)"
}
```

- **规范化载荷**：取 `kind / notes / sha256 / url / version` 五个字段，按字母序输出紧凑
  JSON（不含 `signature` 本身），对该字节串签名。
- **公钥**：内嵌发布公钥（base64，32 字节）；构建期可用环境变量
  `ATOLL_RELEASE_PUBLIC_KEY` 覆盖。公钥为空时验签 fail-closed，不允许放行无签名清单。
- **签名工具**：`cargo run --example sign_manifest -- --keygen` 生成密钥对；
  `cargo run --example sign_manifest -- manifest.json` 把签名写回清单。私钥经
  `ATOLL_SIGNING_KEY`（base64）提供，离线妥善保管，绝不进仓库。
- 下载包仍二次校验 SHA-256；占位 / 不可达 URL 给出明确可读错误。