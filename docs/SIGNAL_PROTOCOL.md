# Agent 信号通道协议

Atoll 从两条通道接收 Coding Agent 的状态：**本地端口**（HTTP，推荐）与**信号文件**（Atoll
没在跑时的兜底）。端口通道的鉴权、字段与命令行工具见 [AGENT_BRIDGE.md](./AGENT_BRIDGE.md)；
本文件只描述文件通道。

## 1. 信号文件

- 目录：`%APPDATA%\atoll\signals\`（不存在时由上报脚本创建）。
- 文件名：`<安全名>.json`，非字母 / 数字 / 下划线 / 连字符的字符替换为 `-`；文件名会作为
  缺省 `app` 提示（JSON 里的 `app` 优先）。
- 写入约定：先写临时文件 `.<安全名>.tmp`，再原子 `Move-Item` 覆盖正式文件，避免读到半截 JSON。
- 有效期：文件**修改时间**参与 TTL。`ttl` 秒，默认 `300`，夹取范围 `5..86400`；超过 ttl
  没更新的信号直接丢弃。

## 2. JSON 字段

| 字段 | 必填 | 说明 |
|---|---|---|
| `app` | 是 | 显示名（与 Atoll Agent 行一致）；缺省取文件名 |
| `state` | 是 | 状态，见 §3 归一规则 |
| `text` | 否 | 一句话说明，如「正在改登录页」 |
| `need_id` | 否 | 稳定标识；同一条待审批不重复提醒，点「去处理」后不再冒出来；缺省为 `sig:<app>:<text>` |
| `ttl` | 否 | 秒，默认 `300`，夹取 `5..86400` |
| `started_at` | 否 | 任务开始的毫秒时间戳；缺省时按当前时间算耗时 |
| `duration_ms` | 否 | 直接给本次任务耗时（毫秒）；`elapsed_ms` 为同义字段 |

## 3. 状态归一（文件通道）

文件通道解析器把原始状态归一到粗粒度四态 + 空闲：

| 原始写法（小写） | 归一 |
|---|---|
| `wait` / `waiting` / `need` / `approval` / `approve` / `wait_approval` / `ask` | `wait` |
| `run` / `running` / `busy` / `thinking` / `think` / `planning` / `plan` | `run` |
| `err` / `error` / `failed` / `fail` | `err` |
| `idle` / `done` / `complete` / `completed` / `finish` / `finished` | `idle` |

> 端口 HTTP 通道的归一表更细（`thinking / run / wait_input / wait_approval / err / done /
> idle / compacting`），见 AGENT_BRIDGE.md §1。两条通道最终都由前端按状态色渲染。

完成态文案由后端补齐：`done` 类状态自动加「做完了 · 」前缀；带耗时的完成态再附「用时 X 秒/分」。

## 4. 读取节奏

- `agents` 模块每 **2.5s** 一轮调 `read_signals()` 读取落盘信号；端口通道可在 POST 后即时
  触发模块刷新。
- 信号落盘后若 Atoll 一直没开，文件会按各自 TTL 自然过期；`tools/atoll-signal.ps1` 的
  `-SkipWhenOffline` 可在 Atoll 未运行时跳过落盘（不堆过期文件）。

## 5. 验收注入：`ATOLL_DEMO_NEED`

`ATOLL_DEMO_NEED` 环境变量用于验收「需要你处理」闭环，格式 `App:文案|App:文案`：

```powershell
$env:ATOLL_DEMO_NEED = "Claude Code:要执行 rm -rf build/|Cursor:确认安装依赖"
```

- 每个 `应用:文案` 拆成一条待处理事件；`文案变了就是新事件`，标记过旧的不会把新的吞掉。
- 这是演示 / 验收注入，不经过信号文件；真 Hook 接进来走端口或文件通道即可。

## 6. 凭据文件

桥接凭据落 `%APPDATA%\atoll\bridge.json`：

```json
{ "port": 17850, "token": "<64 位十六进制>", "pid": 12345 }
```

脚本读取优先级：环境变量 `ATOLL_SIGNAL_PORT` / `ATOLL_SIGNAL_TOKEN` > `bridge.json` >
默认 `17850`（无 token 时服务端 401）。鉴权头形式与端口绑定见 AGENT_BRIDGE.md §1。
