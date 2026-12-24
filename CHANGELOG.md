# 更新日志

本项目遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

## [0.1.2] · 发布流水线修复、文档对齐与上线前顺手修

> v0.1.1 的 tag 因 CI 偶发失败与发布 job 缺陷未产出正式 Release（tag 不再移动），本版本包含 [0.1.1] 的全部变更并补齐以下修复，是首个公开发布的正式版本。

### 发布与 CI

- 修复 OAuth 写回用例并行串扰导致的偶发失败：`safe_write_back_*` 4 条用例共用进程级续期状态，测试内用同一把锁串行化（只影响测试，不改生产逻辑）。
- 修复 Release workflow 的 publish job 失败：`gh release create` 显式指定 `--repo`，不再依赖 git 工作区上下文。
- Release 流程改为「创建草稿 → 校验 3 个资产与 `SHA256SUMS.txt` → 自动取消 draft 发布」，确保陌生人打开 Releases 页即可下载非草稿、非预发布的正式版本。

### 文档对齐

- README：岛内直接 允许 / 拒绝 审批注明**默认关闭**，需在 设置 → Agent 接入 → 交互与提醒 勾选「允许在岛内直接审批（Allow / Deny）」，且仅对桥接 / Hook 上报的审批请求生效。
- README：OAuth 续期改为「默认开启」的准确表述；写回校验成功后清理临时备份，失败回滚成功时同步清理明文 `.atoll.bak`（仅回滚本身失败时保留供人工恢复）。
- README：补充 `quota-accounts.json` 损坏时原样另存 `.broken` 再回退空配置、错误写入 `atoll-debug.log`。

### 稳定性与体验

- 搜索索引加入 24 小时 TTL：过期后重新扫描（常驻进程在下一轮 fetch 原地重建），新文件能搜到、已删文件不再常驻；「文件不在了」的错误文案与重建逻辑保持一致。
- 中转站文件收录加入单文件 50 MB 上限与单次 20 个上限：超限 / 不存在 / 复制失败逐个给出原因；文件复制移出全局锁，落库失败时清理孤儿副本；剪贴板自动收录同样走锁外复制。
- 凭据 / 配置损坏：`quota-accounts.json` 非法 JSON 或结构异常时先原样备份为 `quota-accounts.json.broken`（保留原始密文）再回退空凭据；凭据与配置相关错误统一写入 `atoll-debug.log`，不再只打印到 stderr。

## [0.1.1] · Windows 安全加固、卸载数据保护与发布流水线重构

### 安全与凭据保护

- **截图翻译 API Key 加密与脱敏**：`clip.api_key` 纳入 Windows DPAPI 加密落盘，启动自动迁移存量明文，加密失败拒绝落盘；`get_config` 不再向前端下发完整明文密钥。
- **桥接凭据文件 ACL 加固**：修复 `bridge.json` SDDL 语法与主体配置，改为仅允许当前用户 SID、SYSTEM 与本地管理员组访问。
- **多项边界收敛**：`agent_adapter_save` 增加 ID 白名单防路径穿越；`search_hit` 拒绝 UNC 路径并对可执行/脚本文件默认仅定位不直接执行；非本机中转站与带 Key 翻译接口强制 `https://`；代理展示与探测自动脱敏账密；登录 Cookie 采集改为严格域匹配并移除全量 Cookie 兜底；`brand_color` 增加 hex 白名单并补齐 CSP 指令；OAuth 续期写回在 Unix 强制 `0600` 并在校验成功后清理 `.atoll.bak`。

### 安装、卸载与发布

- **NSIS 卸载钩子数据保护**：增加 `$UpdateMode` 与 `$PassiveMode` 守卫；静默卸载（`/S`）与按 Esc 关闭弹窗默认保留 `%APPDATA%\atoll` 个人数据；移除全局 `taskkill /F /IM atoll.exe`；关闭 NSIS 静默降级（`allowDowngrades: false`）。
- **首发收敛**：关闭默认无条件拉起 Web Bridge 驻留子进程与自动写注册表；「关于」页暂闭一键热更新入口，统一引导至 GitHub Releases 手动下载同格式安装包覆盖安装并核对 `SHA256SUMS.txt`；macOS 暂缓提供正式 DMG 安装包（源码预览中）。
- **发布流水线重构**：改为 `verify → build-windows → publish` 三段式单发布者架构，`workflow_dispatch` 不触碰正式 Release，增加 semver 与 `origin/master` 祖先链校验，自动生成 `SHA256SUMS.txt`。

### 稳定性与自诊断

- 修复模块手动刷新与 `disable()` 并发导致的线程 `join` 死等，且禁用后不再回写迟到快照。
- `onboarding_city_search` 改为异步 `spawn_blocking`，消除弱网下首启城市搜索卡死主线程。
- 中转站 `stash.db` 去除 `.expect()` panic，库损坏时自动备份 `.corrupt-*` 并重建空库。
- 修复启动初期自定义代理未及时同步及 QWeather 绕过代理的问题；修正 `--doctor` 读取真实端口与稳定 Agent ID。

## [0.1.0] · 首个公开版本（开箱即用、极光玻璃皮肤与独立额度引擎）

### 外观与体验

- **极光玻璃（Aurora Glass）主题**：新增第三套暗黑光学玻璃皮肤，包含顶部极光微漫射、磨砂毛玻璃外壳、暖琥珀待办高亮行、金辉「去处理」按钮与星光进度条，支持 7 窗口实时同步切换。
- **透明窗口阴影与边框修复**：关闭设置/搜索/引导/中转站透明窗口的原生 DWM 阴影并收敛 CSS 投影扩散半径，彻底消除圆角窗口外圈的矩形阴影/白框。

### 额度与积分

- **系统代理自动继承**：额度请求统一走一个按 URL 构造的 Agent，优先 `HTTPS_PROXY` 环境变量，其次设置页「网络代理」，最后读取 Windows 注册表系统代理（`ProxyEnable / ProxyServer / ProxyOverride`，支持 `http=;https=` 多段写法与 `<local>` 绕过）。
- **失败原因透传**：远端取数失败归类为 `proxy_or_timeout / auth_expired / cloudflare_blocked / rate_limited / schema_changed / server_error / not_configured`，写入对应额度行（`error / error_kind / error_hint`）并在卡片上显示「取数失败」与人类可读提示；有旧快照时标注「缓存 · N 分钟前 · 原因」。
- **Cursor JWT**：从本地 JWT 的 `sub` 解析用户 ID，按官方 Web 口径用 Cookie `WorkosCursorSessionToken=<user_id>::<jwt>` 请求，Bearer 仅作兜底。
- **OAuth 自动续期**：Claude Code / Codex / Gemini CLI 的本地 OAuth 令牌临近过期时自动调用 refresh_token 流程续期并安全写回凭据文件；Codex 缺 account_id 时从 id_token 解析。
- **Antigravity 本机直连**：发现 `~/.gemini/antigravity/daemon/hub_*.json`，直连语言服务器 `RetrieveUserQuotaSummary`，拿到按模型分组的 5h / 周剩余配额与重置倒计时；失败再回退 `agy` CLI。
- **中转站余额**：支持 One-API / New-API 的 Base URL + 令牌，查询站内剩余额度与已用额度。
- **展示策略**：设置页新增「显示所有已配置 / 已绑定的 Agent」开关（默认开，运行中的排前并亮标「运行中」），关闭后仅显示运行中的 Agent。
- **测试连接**：每个 API Key / 中转站渠道新增「测试连接」按钮，实时请求并回显具体余额或失败原因。

### 开箱体验

- 移除配置里的个人硬编码：默认天气改为 Open-Meteo 免 Key（北京坐标），不再预置个人和风 `kid`；截图翻译默认关闭且不预置本机网关地址，可选「OpenAI 兼容接口（Base URL + Key + Model）」/ Zen / Magpie。
- 首次引导完成时把勾选的 Agent **写回 `agents.added`**，并立即刷新额度 / Agent 模块。
- 引导页城市支持实时搜索（Open-Meteo 地理编码 + 常见城市本地兜底）。
- 引导页新增热键自检预览，直接展示三个全局热键的注册状态。
- 「关于」页版本号改为从后端读取（不再写死）。

### 体验与稳定性

- 热键注册状态持久记录：设置页与引导页回显每个热键是否注册成功、是否因冲突临时回退；改键保存后立即重新注册并提示失败项。
- 单实例唤起改为命名事件 `Local\AtollWakeEvent`：第二次双击会唤醒已有实例显示窗口，不再依赖窗口标题匹配。
- OCR 缺语言包时返回可操作指引（Windows 设置 → 语言选项 → 安装「光学字符识别」）。
- 修复后台读取系统代理（`reg query`）及额度 CLI 子进程未加 `CREATE_NO_WINDOW` 导致命令行窗口频繁一闪而过的问题。
- 清理死代码：删除废弃的 `settings.js`；`demo` 模块仅在 debug 构建或 `ATOLL_ENABLE_DEMO=1` 时注册；拆分 `control.js` / `agents.js` 保持单文件 ≤ 700 行；前端静态检查 0 警告。

### 分发与工程

- NSIS 卸载钩子：卸载前结束 Atoll 进程、清理 `HKCU\...\Run\Atoll` 自启项，并询问是否保留个人数据（静默卸载默认清理）。
- 安装包启用 `webviewInstallMode: downloadBootstrapper`（silent）。
- 新增 `.github/workflows/release.yml`：标签推送时校验三处版本一致性 → clippy / 单测 / 前端测试 / 静态检查 → 构建 NSIS + MSI 并创建草稿 Release。
- 新增 `LICENSE`（MIT）与本文件；README 精简为面向用户，完整实现记录迁至 `docs/DEV_NOTES.md`。
- `tools/*.ps1` 统一 UTF-8 BOM，并在 Windows PowerShell 5.1 下解析验证通过。
- 新增 `tools/deploy-desktop.ps1`：把 Release 安装到独立目录 `%LOCALAPPDATA%\Programs\Atoll` 并更新开始菜单快捷方式，桌面实例与项目目录解耦。

## [早期内部开发里程碑 · V3 架构重构]（公开前内部代号 0.3.0）

- 永远贴边（顶 / 左 / 右）+ 悬停即看，取消钉住。
- 独立设置窗（通用 / 外观 / 停靠 / 模块 / 天气 / 额度 / 热键 / 关于）。
- 全新额度引擎、Agent 状态桥接鉴权、首次启动引导、签名更新清单。
- 详细内容见 [docs/DEV_NOTES.md](docs/DEV_NOTES.md) 的 V3 / V3.1 章节。