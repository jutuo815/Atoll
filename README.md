<p align="center">
  <img src="docs/assets/atoll-desktop-icon.svg" width="88" height="88" alt="Atoll Logo" />
</p>

<h1 align="center">Atoll</h1>

<p align="center">
  贴在屏幕边缘的 AI 仪表盘：只展示、不派活。<br />
  Rust + Tauri v2 + 原生前端（零打包器、零外部依赖）· 曜黑 / 瓷白 / 极光玻璃三主题
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-0.1.0-111827?style=flat-square" alt="Version" />
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?style=flat-square" alt="Platform" />
  <img src="https://img.shields.io/badge/license-MIT-30c48d?style=flat-square" alt="License" />
</p>

<p align="center">
  <img src="docs/assets/preview-agents.png" width="48%" alt="Atoll Agent 状态面板（极光玻璃主题）" />
  <img src="docs/assets/preview-quota.png" width="48%" alt="Atoll 额度面板（极光玻璃主题）" />
</p>

## 能做什么

- **Agent 状态**：每 2.5s 读进程 / 窗口 / 本机会话，用「环上那颗豆」表示 运行 / 等待审批 / 出错 / 待命；支持岛内直接 允许 / 拒绝 审批。
- **额度与积分**：独立额度引擎，不依赖任何外部网关。免登录直读本机用量（Claude Code / Codex / Cursor / OpenCode / Antigravity / Gemini / Trae / Kiro…），也可按需填 API Key 或连接官方账号获取精准余额；支持 One-API / New-API 中转站余额。
- **天气**：Open-Meteo 免 Key 开箱即用（未来 6 小时、7 天预报、降雨/降雪/预警推算）；可选接入和风天气官方数据。
- **万年历**：公历 / 农历 / 节气 / 法定节假日与调休。
- **剪贴板中转站**：自动收藏文字 / 图片 / 文件，SQLite 持久化，`Alt+V` 浮层快取。
- **本地搜索**：全盘文件名 + 拼音首字母 + 剪贴板历史 + 截图 OCR 文字，`Alt+Space` 唤起。
- **截图**：全屏框选 → 保存 / OCR 提取文字 / 翻译（任意 OpenAI 兼容接口或 Zen）/ 置顶贴图。

## 安装与首次启动

1. 从 Releases 下载 `Atoll_*_x64-setup.exe`（或 `.msi`）安装，或本地构建（见下）。
2. 首次启动会弹出 30 秒引导：勾选本机检测到的 Agent → 搜索并选择城市 → 选择停靠边与开机自启 → 完成。
3. 日常操作：鼠标悬停长条展开面板；托盘右键可打开「设置…」或退出；全局热键默认 `Alt+Shift+S` 截图、`Alt+Space` 搜索、`Alt+V` 剪贴板。

> 代理：自动跟随 `HTTPS_PROXY` 环境变量与 Windows 系统代理；也可在 设置 → 通用 → 网络代理 中手动指定并做连通性测试。

## 从源码构建

前置：Rust stable、Node 18+（仅测试用）、WebView2 Runtime。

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
pwsh -File tools\build-installer.ps1 -DownloadBaseUrl "https://你的下载域/atoll/0.1.0"
```

也可直接 `cd src-tauri; cargo run` 调试运行。注意：前端资源在编译期嵌入二进制，改 `ui/` 后必须重新 `cargo build`。

## 配置与数据

均位于 `%APPDATA%\atoll\`：

| 文件 | 用途 |
|---|---|
| `config.json` | 主题、停靠边、热键、代理、模块开关等（损坏自动另存 `.broken` 并回退默认） |
| `quota-accounts.json` | 额度接入的 API Key / 登录会话（Windows DPAPI 加密） |
| `stash\` | 剪贴板中转站数据库与文件副本 |
| `shots\` | 截图（保留最近 60 张） |
| `atoll-debug.log` | 运行日志 |

离线重置：退出 Atoll 后删除上述文件即可；卸载时安装包会询问是否保留个人数据。

## 文档

- [docs/DEV_NOTES.md](docs/DEV_NOTES.md)：完整实现记录、配置字段、踩坑表、调试与验收命令
- [docs/MODULE.md](docs/MODULE.md)：如何新增模块
- [docs/AGENT_BRIDGE.md](docs/AGENT_BRIDGE.md)：Agent 状态上报协议
- [docs/SIGNAL_PROTOCOL.md](docs/SIGNAL_PROTOCOL.md)：文件信号协议
- [CHANGELOG.md](CHANGELOG.md)：版本变更记录

## 许可

[MIT](LICENSE) © 2026 WorkXingYao