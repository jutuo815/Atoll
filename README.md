<p align="center">
  <img src="docs/assets/atoll-desktop-icon.svg" width="88" height="88" alt="Atoll Logo" />
</p>

<h1 align="center">Atoll</h1>

<p align="center">
  贴在屏幕边缘的 AI 仪表盘：只展示、不派活。<br />
  一眼看清每个 Agent 在干什么、额度还剩多少，不用挨个切窗口。
</p>

<p align="center">
  Rust + Tauri v2 + 原生前端（零打包器、零外部依赖）· 曜黑 / 瓷白 / 极光玻璃三主题
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-0.2.0-111827?style=flat-square" alt="Version" />
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/license-MIT-30c48d?style=flat-square" alt="License" />
</p>

<p align="center">
  <img src="docs/assets/preview-agents.png" width="48%" alt="Atoll Agent 状态面板（极光玻璃主题）" />
  <img src="docs/assets/preview-quota.png" width="48%" alt="Atoll 额度面板（极光玻璃主题）" />
</p>
<p align="center">
  <img src="docs/assets/preview-weather.png" width="48%" alt="Atoll 天气面板（极光玻璃主题）" />
  <img src="docs/assets/preview-prefs.png" width="48%" alt="Atoll 独立设置窗口（极光玻璃主题）" />
</p>

## 为什么做这个

同时开着 Claude Code、Codex、Cursor、Antigravity 的人都有同一个问题：谁在跑、谁在等我批准、谁的额度快见底了，要挨个切窗口才知道。Atoll 把这些收进屏幕边缘一条长条里，悬停展开、移开收起，不抢注意力，只在需要你的时候亮起来。

## 能做什么

- **Agent 状态**：每 2.5s 读进程 / 窗口 / 本机会话，用「环上那颗豆」表示 运行 / 等待审批 / 出错 / 待命；桥接 / Hook 会话可在岛内直接 允许 / 拒绝 审批（**默认关闭**，需在 设置 → Agent 接入 → 交互与提醒 勾选「允许在岛内直接审批（Allow / Deny）」；仅对原生 Hook 或桥接上报的审批请求生效，本地进程扫描发现的状态不会出现审批按钮）。
- **额度与积分**：独立额度引擎，不依赖任何外部网关。免登录直读本机用量（Claude Code / Codex / Cursor / OpenCode / Antigravity / Gemini / Trae / Kiro…），也可按需填 API Key 或连接官方账号获取精准余额；支持 One-API / New-API 中转站余额。
- **天气**：Open-Meteo 免 Key 开箱即用（未来 6 小时、7 天预报、降雨/降雪/预警推算）；可选接入和风天气官方数据。
- **万年历**：公历 / 农历 / 节气 / 法定节假日与调休。
- **剪贴板中转站**：自动收藏文字 / 图片 / 文件，SQLite 持久化，`Ctrl+Alt+V` 浮层快取。
- **本地搜索**：全盘文件名 + 拼音首字母 + 剪贴板历史 + 截图 OCR 文字，`Ctrl+Alt+F` 唤起。
- **截图**：全屏框选 → 保存 / OCR 提取文字 / 翻译（任意 OpenAI 兼容接口或 Zen）/ 置顶贴图，`Ctrl+Alt+S` 唤起。
- **环礁助手**：常驻长条右侧的「活的环礁」小精灵（与品牌 mark 同源的矢量礁环 + 状态灯豆，六态随全岛数据变化：待命 / 思考 / 播报 / 提醒 / 异常 / 小憩，带呼吸、眨眼、瞥视、涨潮、巡检微动作，支持系统「减少动态效果」降级），支持独立对话窗（`Ctrl+Alt+A`）、本地 SQLite 待办/到期提醒/长期记忆、全岛实时数据感知（天气/Agent/额度/日历）与岛下顺序浮云提醒；支持本机 Magpie 免 Key 接入或 11 种 BYOK OpenAI 兼容供应商预设。

所有模块可开关、可排序，用不上的关掉就是零开销。

## 安装与首次启动

1. 从 [Releases](https://github.com/jutuo815/Atoll/releases) 下载 Windows 安装包并核对 `SHA256SUMS.txt`：
   - **Windows 10/11**：`Atoll_*_x64-setup.exe`（NSIS）或 `Atoll_*_x64_zh-CN.msi`（升级时请使用**同格式安装包**直接覆盖安装，保留个人数据）
   - **macOS**：当前处于源码预览阶段，暂缓提供正式 `.dmg` 安装包
2. 首次启动会弹出 30 秒引导：勾选本机检测到的 Agent → 搜索并选择城市 → 选择停靠边与开机自启 → 完成。
3. 日常操作：鼠标悬停长条展开面板；托盘右键可打开「设置…」或退出；全局热键默认 `Ctrl+Alt+A` 环礁助手、`Ctrl+Alt+S` 截图、`Ctrl+Alt+F` 搜索、`Ctrl+Alt+V` 剪贴板。

> 代理：自动跟随 `HTTPS_PROXY` 环境变量与 Windows 系统代理；也可在 设置 → 通用 → 网络代理 中手动指定并做连通性测试。
>
> 安装包暂未做代码签名，首次运行 Windows SmartScreen 可能弹出提示，核对 Release 页的 `SHA256SUMS.txt` 一致后点「更多信息 → 仍要运行」即可；介意的话可以从源码自行构建。

## 隐私与凭据

额度引擎需要读取本机各 Agent 的用量与登录状态，这是它能免登录显示额度的前提，边界说清楚：

- **只读优先（含 OAuth 续期例外）**：默认只读取本机用量文件与会话状态；当 Claude Code / Codex / Gemini CLI 的本机 OAuth 令牌临近过期时，会**自动**续期并原子写回续期后的令牌（自动续期默认开启，无单独开关；写前备份、写后校验，校验成功后清理临时备份；失败自动回滚，回滚成功即清理明文备份，仅当回滚本身也失败时才保留 `<凭据文件>.atoll.bak` 供人工恢复）。
- **本地存储**：你填的 API Key（含截图翻译 Key）与登录会话仅保存在本机 `%APPDATA%\atoll\`（`config.json` 与 `quota-accounts.json`），经 Windows DPAPI 加密落盘，不上传任何第三方服务器。
- **无遥测**：Atoll 不收集使用数据。网络请求只发生在你启用的功能上（天气、额度查询、截图翻译、环礁助手对话等），目标都是你配置的服务。提示音默认使用本地柔和提示音（零外联）；若在设置中主动开启「微软在线语音（Edge TTS）」，朗读文本会发往微软 Edge 在线语音服务合成音频。
- **可审计**：全部代码开源，额度读取逻辑在 `src-tauri/src/modules/quota/`，欢迎审查。

## 从源码构建

前置：Rust stable、Node 22+（仅测试与静态检查用）、WebView2 Runtime。

```powershell
# 后端
cd src-tauri
cargo test --offline --all-targets
cargo clippy --offline --all-targets -- -D warnings

# 前端（仓库根）
node --test "ui/tests/**/*.test.js"
node ui/tests/static-check.mjs

# 本地编译并部署到独立桌面实例（%LOCALAPPDATA%\Programs\Atoll，不占用项目目录）
pwsh -File tools\deploy-desktop.ps1

# 项目内 Release 构建 + 指向 target\release 的本地调试部署
pwsh -File tools\deploy-local.ps1

# 打安装包（NSIS + MSI + 更新清单）
pwsh -File tools\build-installer.ps1 -DownloadBaseUrl "https://你的下载域/atoll/0.2.0"
```

也可直接 `cd src-tauri; cargo run` 调试运行。注意：前端资源在编译期嵌入二进制，改 `ui/` 后必须重新 `cargo build`。

## 配置与数据

均位于 `%APPDATA%\atoll\`：

| 文件 | 用途 |
|---|---|
| `config.json` | 主题、停靠边、热键、代理、模块开关等（损坏自动另存 `.broken` 并回退默认） |
| `quota-accounts.json` | 额度接入的 API Key / 登录会话（Windows DPAPI 加密；文件损坏时原样另存 `quota-accounts.json.broken` 再回退空配置，错误写入 `atoll-debug.log`） |
| `stash\` | 剪贴板中转站数据库与文件副本 |
| `assistant.db` | 环礁助手本地数据库（待办、提醒、长期记忆、对话历史） |
| `shots\` | 截图（保留最近 60 张） |
| `atoll-debug.log` | 运行日志 |

离线重置：退出 Atoll 后删除上述文件即可；交互卸载时安装包会询问是否保留个人数据（静默卸载 `/S` 及按 Esc 均默认保留数据）。

## 常见问题

**额度显示不准 / 取不到？**
先看额度行右侧的失败原因提示（代理超时、登录过期、被限流等都有分类）。免登录直读依赖各 Agent 的本地文件格式，对方升级后可能需要 Atoll 跟进适配，欢迎提 issue 并附上 Agent 版本号。

**支持 macOS / Linux 吗？**
Windows 10/11 为当前正式支持平台；macOS 处于源码预览阶段（待补齐 Keychain 凭据加密、权限/窗口停靠适配与签名公证后再提供正式 `.dmg` 安装包）。Linux 欢迎共建。

**和动态岛类工具（如 NotchNook）有什么区别？**
那些以媒体控制、文件暂存为主；Atoll 的核心是多 Agent 状态与额度，剪贴板/搜索/截图是顺带解决的桌面工具。

## 文档

- [docs/DEV_NOTES.md](docs/DEV_NOTES.md)：完整实现记录、配置字段、踩坑表、调试与验收命令
- [docs/MODULE.md](docs/MODULE.md)：如何新增模块
- [docs/AGENT_BRIDGE.md](docs/AGENT_BRIDGE.md)：Agent 状态上报协议
- [docs/SIGNAL_PROTOCOL.md](docs/SIGNAL_PROTOCOL.md)：文件信号协议
- [CHANGELOG.md](CHANGELOG.md)：版本变更记录

## 参与贡献

提 issue、报 bug、加 Agent 适配器都欢迎，先看 [CONTRIBUTING.md](CONTRIBUTING.md)。安全问题请按 [SECURITY.md](SECURITY.md) 私下报告，不要公开提 issue。

## 许可

[MIT](LICENSE) © 2026 WorkXingYao
