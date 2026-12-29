# 更新日志

本项目遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

## [0.2.1] · 「环礁小灵 V6」重设计、Design System V5 与长条直开对话窗

### 视觉与动效

- **活的环礁 V5**：弃用 4 张白瓷 3D 机器人 PNG（约 320KB），改为与品牌 mark 同源的内联 SVG + CSS 动画——开口礁环（`--mk-ring`）+ 环上豆（状态色）+ 潟湖光池 + 声纳/巡检扫掠；零图片解码、零 id/defs/滤镜，ink / porcelain / aurora 三主题与 34px 长条 / 38px 助手窗 / 56px 面板三档统一，静止帧逐像素对齐品牌图标。
- **六态 + 一手势 + 四微动作**：待命 `--st-idle` / 思考 `--st-run` / 播报 `--st-run` / 提醒 `--st-wait` / 异常 `--st-err` / 小憩 `--st-off`；「愉悦」降级为 `hop` 手势（不改语义色）；眨眼 / 瞥视 / 涨潮 / 巡检只在待命态以递归单定时器低速派发。
- **降级与无障碍**：支持 `prefers-reduced-motion`（静态缺口读数、停派微动作与视线跟随）；可访问名称随状态更新；面板 hero 改为按钮并可指针视线跟随（±26°，rAF 合并）；云朵提示补 `role=status` 播报、Enter / Space / Esc 键盘操作与 `:focus-visible` 焦点环，关闭按钮不再嵌套在按钮语义内。

### 交互与逻辑

- **统一状态推导**：主窗按 `paused → 播报 → 提醒队列 → 夜间 → 异常 → 思考 → 待命` 七级阶梯派生 mood，思考来自 `agents.summary.running`（4s 保持），异常由 Agent/助手加载失败 1.2s 确认后慢起快落；独立窗按 `播报 → 思考(60s 超时兜底) → 异常 → 待命` 四态。
- **长条交互统一**：点击长条上的环礁条目改为与其它条目一致——展开抽屉并定位到环礁助手面板；打开独立窗由面板 hero 按钮、既有「打开助手」按钮、云朵点击与 `Ctrl+Alt+A` 承担。
- **长条节点持久化**：带 `syncBar` 的条目（助手 / Agent）重排时保留节点只更新属性，避免每 2 秒重建导致的动画相位重置。
- **云朵提醒体验**：按优先级（到期提醒 100 > Agent 待审批 90 > 天气预警 85 > 短临雨雪 80 > 额度告警 70 > 临期待办 60）排序、队列上限 3 条；显示时长按字数 `clamp(2600, 1600+110×字数, 9000)ms`；hover / 聚焦 / 隐藏 / 竖排 / 面板展开 / 全屏时暂停计时且不丢条，恢复至少保留 800ms；多队列显示 3 个进度点。
- 新增 `ui/js/shared/atoll-state.js`（纯逻辑，22 条单测）与 `ui/js/shared/atoll-mark.js`（唯一 DOM 写入器，10 条单测），`ui/css/app/atoll.css` 承接组件样式；新增 19 个中英 i18n 词条。
- 设计与体验文档：`dev/preview/live-atoll-design.html`（三主题静态设计板）、`dev/preview/live-atoll-ux-spec.md`（交互与体验规范）。

### 环礁助手形象重设计（独立窗 + 抽屉面板）

- **仪表舱独立窗**：头部改为「礁台」——56px 活的环礁当主角（点击 = hop、指针视线跟随），右侧是标题、状态胶囊与三项读数（待办 / 今日到期 / 记忆）；分段轨道带计数；底部状态栏显示模型是否就绪与打开热键。
- **对话**：助手消息改为带时间与动作（朗读 / 复制）的读数卡，用户消息为右对齐胶囊；空态时环礁站到台前（76px `stage` 档）并给出三条可点示例；请求在途显示思考占位，失败 / 超时落为异常态。
- **待办 / 记忆**：新增「环 + 豆」复选钮（完成后环内落豆）、逾期 / 今天 / 随时 / 之后 / 已完成分组、到期胶囊按紧急度着色（逾期红 / 两小时内琥珀 / 今天青 / 之后灰）；记忆行带分类标签；删除钮在悬停或聚焦时出现。
- **抽屉面板**：hero 旁并列状态胶囊与三项读数，待办列表改用同一套分组与色调（最多 6 条）。
- **共用层**：新增 `ui/js/shared/ast-view.js`（视图片段，7 条单测）与 `ui/css/app/ast.css`（环豆复选钮 / 行 / 分组 / 读数 / 状态胶囊），独立窗与面板共用同一套片段；新增 27 个中英 i18n 词条；开发预览 `dev/preview/assistant-panel.html`、`dev/preview/gen-assistant-harness.mjs` + `dev/preview/assistant-fake.js`。

### Design System V5 全方位升级（ui-ux-pro-max）

- **设计规范单一事实源**：新增 `design-system/atoll/MASTER.md`，固化三主题色板、WCAG AA/AAA 对比度表、字号/间距/圆角阶梯、动效曲线、焦点与降级规范及硬性约束清单。
- **主题对比度与全局无障碍基线（`ui/css/themes.css`、`ui/js/icons.js`）**：重新校准 `ink` / `porcelain` / `aurora` 三主题的 `--t2`、`--t3`、四态色与 `--accent`/`--on-accent`，文字与状态色在 `s0`/`s1`/`s2` 表面全部满足 WCAG AA（≥ 4.5:1）；新增 `--fs-clk`/`--fs-xl`/`--fs-2xl`、`--sp-1`..`--sp-6`、`--focus-ring`/`--focus-glow`、`--border-hover`、`--shadow-card`、`--scroll-thumb` 共享 Token；补齐全局 `:focus-visible` 焦点环与 `@media (prefers-reduced-motion: reduce)` 基线。
- **全窗口视觉与交互一致性**：清零所有样式表中的小数像素字号碎片（`10.5`/`11.5`/`12.5`/`13.5px`）；修复额度面板顶栏按钮居中散落问题并补齐 `aria-expanded`；骨架屏 `.sk i` 升级为平滑光扫 shimmer；全 9 个窗口统一毛玻璃背板（`--shell-backdrop`）、滚动条 Token、`scroll-padding-block` 与 `:active` 按压微反馈；修复 `pin.css` 关闭按钮在 `porcelain` 主题下的白底白字对比度问题；将引导页 Agent 勾选项改为视觉隐藏以支持键盘聚焦切换。
- **语义化与静态检查清零**：为设置窗与各独立窗补齐 `role="group"`/`aria-pressed`、`role="switch"`/`aria-checked`、`aria-current="page"`、`role="listbox"`/`role="alert"`/`role="status"`、`aria-live`、`aria-label`、`type="button"` 与 `aria-hidden="true"`；将 `emptyHtml`/`historyHtml` 从 `ui/js/modules/agents.js` 迁入 `ui/js/modules/agents-dom.js`（`static-check` 降至 0 错误 0 警告）；新增 `ui/tests/design-system.test.js`（4 条回归测试，总计 93/93 通过）。

### 环礁小灵 V6 与交互升级

- **长条单击直开对话框**：单击长条上的环礁助手直接打开独立对话窗（清除待触发悬停定时器、短时抑制悬停展开并触发 `hop` 手势，若抽屉已展开则自动收起），同步中英 tooltip 与单测。
- **「环礁小灵 V6」形象重设计**：纤细光学礁环轨道（与 Agent 徽章清晰区分）、珊瑚芽天线、双侧圆润耳罩、白瓷/浅瓷机身（`porcelain` 主题自动切换石墨描边）+ 深曜石光学面罩与高光弧、柔光腮红/微笑与四角星芒；`mini`（34px）与 `ast`（38px）隐藏微细节并放大眼眸比例。
- **对话舱与抽屉面板升级**：`.ast-win[data-mood]` 情绪色氛围光、圆形光学底座、紧凑仪表读数胶囊、悬浮分段轨道、非对称聊天气泡、空态聚光灯晕与圆角浮动输入舱；抽屉面板 `.ast-hero-bar` 同步升级为同源圆角状态卡。

### 修复

- **Windows 目录 ACL 继承修复（`src-tauri/src/engine/secret.rs`）**：`windows_lock_down_file` 对目录应用保护型 DACL（`D:P`）时补充 `OICI`（对象 + 容器继承）标志，修复剪贴板中转站 `files/` 子目录继承权限被清空导致的 `os error 5`（拒绝访问）问题，并新增回归单测 `lock_down_dir_preserves_child_write_access`。

## [0.2.0] · 环礁助手、16 页设置重组、统一热键与安全加固

### 新功能与体验

- **环礁助手（`assistant`）**：新增常驻岛右侧的 3D 环礁小精灵、独立对话窗（`Ctrl+Alt+A`）、本地 SQLite 待办/到期提醒/长期记忆/对话历史，以及岛下顺序浮云提醒队列；支持本机 Magpie 免 Key 接入与 11 种 OpenAI 兼容供应商预设。默认仅开启高价值提醒（到期提醒、Agent 待审批、天气预警、低额度告警），避免过度打扰。
- **设置中心重组**：重整为 3 分组 16 页（通用 / 停靠 / 外观 / 模块 / 助手 / Agent / 额度 / 天气 / 日历 / 剪贴板 / 搜索 / 截图 / 热键 / 网络与更新 / 数据与隐私 / 关于），新增全局搜索、数据导出/导入/备份/恢复与诊断包导出。
- **统一热键表**：默认热键升级为不易冲突的 `Ctrl+Alt+A`（助手）、`Ctrl+Alt+S`（截图）、`Ctrl+Alt+F`（搜索）、`Ctrl+Alt+V`（剪贴板）。
- **语音播报**：默认走本地柔和提示音（零外联）；用户主动开启「微软在线神经语音（Edge TTS）」后支持多音色与语速试听。主动点击「朗读 / 语音简报」时，在提示音模式下优先使用本机离线语音合成。
- **OCR 语言偏好**：截图 OCR 支持优先按设置页选择的语言（中英 / 英文 / 日文）初始化识别引擎。

### 安全与稳定性加固

- **配置导出凭据加密与脱敏**：`config_export` 统一复用 `Config::sealed_clone()` / `scrubbed_for_export()`，修复导出时遗漏 `assistant.api_key` 的问题；导出、备份与诊断文件统一收紧 Windows DACL。
- **Windows 本地文件 DACL 统一收敛**：消除 `agentbridge.rs` 中重复的 SDDL 实现，统一复用 `engine::secret::lock_down_path()`；OAuth 续期临时备份（`.atoll.bak` / `.atoll-tmp`）、`config.json`、`assistant.db` 与 `stash.db` 均收紧访问权限。
- **环礁助手防间接提示词注入与事务一致**：对剪贴板与岛内实时快照添加不可信数据围栏；附带剪贴板时禁止自动执行 `SAVE_MEMORY` / `DONE_TODO`；仅在模型成功响应后成对落库对话消息，避免失败重试产生连续 `user` 触发 HTTP 400。
- **网络代理一致性**：`assistant` 与 `tts` 统一继承环境变量与 Windows 系统代理（`tts` 补充 `Proxy-Authorization: Basic`）；`clip` 改为读内存 `config_snapshot()` 消除无锁读盘竞态。
- **热更新与“假开关”收敛**：`host/update.rs` 补齐 `updates.enabled` 运行时门禁；未注入公钥时隐藏设置页热更新清单输入与自动检查开关；`clip.format` 收敛为诚实的无损 PNG；`bridge_port` 修改后提示需重启生效。
- **Web Bridge 修复**：宿主 CLI 增加识别 Chromium 传入的 `chrome-extension://` 参数并通过本机 HTTP `/signal` 转发至主 GUI 进程；移除扩展 `content.js` 中在 MV3 隔离世界无效的 `fetch/EventSource` 覆写。
- **环礁助手生命周期与 i18n**：移除 `render()` 内副作用与 IPC，模块禁用时清理 5s 定时器；设置页支持清空 `assistant.api_key` 并支持「恢复本页默认」；补齐 `assistant` 独立窗与模块双语词典。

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