# Atoll Web Bridge（网页版 AI 状态上岛 · 浏览器扩展）

一个极轻量、无后端、无追踪、源码可读的 Chrome / Edge 扩展（Manifest V3）。
它监听网页版 AI 的「停止生成」按钮、`aria-busy` 与 `fetch` / `EventSource` SSE 流生命周期，
把 `thinking / run / done / err` 状态 + 当前对话标题（截断 60 字符）通过
**Native Messaging** 推送给本机 Atoll 宿主，由宿主写进统一状态机。

## 支持站点

| 站点 | 规则 id | 域名 |
|---|---|---|
| 网页豆包 | `doubao` | `https://www.doubao.com/` |
| Gemini | `gemini` | `https://gemini.google.com/` |
| ChatGPT | `chatgpt` | `https://chatgpt.com/`、`https://chat.openai.com/` |
| Kimi | `kimi` | `https://kimi.moonshot.cn/` |
| 腾讯元宝 | `yuanbao` | `https://yuanbao.tencent.com/` |
| DeepSeek | `deepseek` | `https://www.deepseek.com/` |
| Claude | `claude` | `https://claude.ai/` |

各站点的候选选择器集中在 `rules.js`，页面改版后只需改这一张表。

## 文件说明

| 文件 | 作用 |
|---|---|
| `manifest.json` | MV3 清单：`nativeMessaging` / `storage` 权限、站点 host 与内容脚本注入 |
| `rules.js` | 站点规则表（停止按钮 / busy / 标题选择器），纯配置 |
| `content.js` | 状态推导：DOM 观察 + fetch/EventSource 钩子 + 提交动作识别 |
| `background.js` | Service Worker：把事件经 Native Messaging 转发给本机宿主，记录连接状态 |
| `options.html` / `options.js` | 选项页：站点开关、连接状态、手动测试事件、扩展 ID 与注册信息 |

## 安装步骤

### 1. 加载扩展（Chrome / Edge 一致）

1. 打开 `chrome://extensions/`（Edge 为 `edge://extensions/`）；
2. 打开右上角「开发者模式」；
3. 点「加载已解压的扩展程序」，选择本目录 `extensions/web-bridge/`；
4. 加载后在扩展详情页复制 **扩展 ID**（形如 `abcd…`）。

### 2. 注册 Native Messaging 宿主

宿主清单由 Atoll 程序侧写入：

- 清单路径：`%APPDATA%\atoll\webbridge-host.json`；
- 注册表（当前用户，无需管理员）：
  - `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.atoll.webbridge`
  - `HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.atoll.webbridge`
- 注册表默认值 = 宿主清单 JSON 的绝对路径；清单内 `path` 指向当前 `atoll.exe`，`type: stdio`。

Chrome 规定 `allowed_origins` **不能用通配符**，必须写确切的扩展 origin：
`chrome-extension://<扩展ID>/`。首次加载扩展后：

1. 在扩展选项页顶部复制扩展 ID；
2. 把 `chrome-extension://<扩展ID>/` 写入 `%APPDATA%\atoll\webbridge-ext-id.txt`
   （每行一个 origin；缺省补 `chrome-extension://` 前缀）；
3. 在 Atoll 里重新执行一次宿主注册（或重启 Atoll），清单即带上该 origin；
4. 刷新已打开的 AI 网页。

> 打包分发时建议在扩展 `manifest.json` 里固定 `"key"`，让扩展 ID 在各机器一致，
> 宿主清单即可预先写死 `allowed_origins`，免去手工填 ID。

### 3. 验证

1. 打开任一支持站点，发起一次对话；
2. 打开扩展选项页，「连接状态」应显示 **✓ 已连接本机宿主**，
   并列出最近站点、状态与累计条数；
3. 也可以点「发送测试事件」走一遍转发链路；
4. Atoll 岛内对应站点徽章应随生成 / 完成切换状态。

## 隐私说明

- **只上报**：状态枚举（`thinking / run / done / err`）、站点标识、会话分组键、对话标题（≤60 字符）。
- **不上报**：对话正文、提问、回复、工具调用内容；不读取 URL 的 query 参数与 hash；
  不接入任何第三方统计、遥测或广告服务。
- 扩展所有源码均在本目录可读，无混淆、无远程拉取脚本。

## 协议格式（扩展 → 宿主）

Native Messaging 长度前缀协议：4 字节小端 uint32 长度 + UTF-8 JSON。报文示例：

```json
{
  "app": "网页豆包",
  "site": "doubao",
  "session_id": "doubao:/chat/abc123",
  "state": "run",
  "title": "今天天气怎么样",
  "ts": 1737000000000
}
```

宿主侧实现见 `src-tauri/src/modules/agent_webbridge.rs`；单条消息超过 64 KiB 直接丢弃并写日志，不会 panic。
