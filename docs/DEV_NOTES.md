# Atoll 开发笔记（原 README 全量实现记录，随版本累积）

> 面向开发者：模块内幕、配置字段、踩坑表、调试与验收命令。用户向说明见仓库根 README.md。

---

# Atoll

屏幕边缘的 AI 仪表盘：只展示、不派活。Rust + Tauri v2 + 原生前端（无打包器）。

当前版本：**0.1.2**（`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 与此保持一致）。

名字取自环礁：一条贴着屏幕顶的窄环，围住一圈各自独立的小岛（模块）。

设计与实现依据同仓外的方案文档《Atoll-架构交互UI方案.md》——`§9` 形态与徽章、`§10` 双主题、`§11` 开工顺序、`§13` 改名与搜索小窗。
模块怎么加：见 [`docs/MODULE.md`](docs/MODULE.md)。

> 0.2 起改名为 **Atoll**：crate/二进制 `atoll`、窗口 label `atoll`、配置与数据在 `%APPDATA%\atoll`、日志 `%APPDATA%\atoll\atoll-debug.log`。老的 `%APPDATA%\island` 第一次启动时自动整目录搬过来，不用手工迁。

## 当前进度

| 方案 §11 步 | 状态 |
|---|---|
| 1. Tauri 骨架 + NOACTIVATE 透明置顶窗口 | 已实现，实机验过 |
| 2. token 层：两套主题 + `data-theme` 切换 | 已实现 |
| 3. UI 壳：长条三档 + 单模块面板 | 已实现 |
| 4. 模块框架（trait / 快照缓存 / 降级 / 资源登记） | **已实现**，模块线程、降级、资源登记均有单测覆盖（全套后端单测见「跑起来」一节） |
| 5. 时钟 + 天气（含两个活徽章） | **已实现**：时钟走秒、天气接 Open-Meteo 真数据（15 分钟一刷，失败停上一图标） |
| 6. Agent 徽章图标抽取 | **已实现**：四个 Agent 全部抽到应用自身 logo（4/4 命中），按进程定位 exe + 商店包 Assets 兜底，PNG 缓存到 `%APPDATA%\atoll\icons` |
| 7. headline 仲裁 + 命中区 | **已实现**：§3.3 四条规则（优先级 / 60s 去重 / 3s 最短展示 / 5min 过期）带 6 个单测；点 headline 跳应用窗口、Alt+点钉住、行「⋯」上移/下移/隐藏、卡片标题区防误触 |

长条本身的三件事也做完了（不在原 §11 里，是你后来提的）：**贴屏幕顶、可沿左右和上拖拽、左右显示内容可配**。

### 逐个模块补齐（按目录顺序推进）

| 模块 | 状态 | 真数据/行为 |
|---|---|---|
| `calendar` 万年历 | **已接真数据** | 公历网格 + 法定节假日与调休（holiday-cn 年度 JSON，联网更新 → 缓存到 `%APPDATA%\atoll\holiday\<年>.json` → 都没有就诚实空态）；格子里标「休 / 班」，头上一行「本月无假期 / 休 N 天 · 补班 N 天」，底下一行「下一个假期 · 还有几天」+「下个补班」。农历/节气仍要年度数据源，继续 null |
| `agents` Agent 状态 | 已接真数据 | 行 = 进程/窗口读到的应用；**第一行固定是「豆包」（我自己，`self:true`）**，用豆包官方女头像 + Atoll 环标（**环上那颗豆 = 状态灯**：在跑绿转、等你琥珀闪、出错红闪、开了但闲着薄荷呼吸）。面板行与长条徽章**统一 20×20 圆形 + 同一圈环标**，其它 Agent 用应用自身 logo 居中放环里。「真在跑」只认事实，不再用 CPU 占用猜：主动信号桥接 `state == "run"`（且进程在跑、信号未过期），或本地会话 **8 秒内**真实写入（OpenCode DB / Antigravity `conversations/*.db` + `brain/.../transcript.jsonl` 的 mtime/size 递增）；停写 8 秒自动回落，拿不到信号的桌面端（豆包 / Gemini / Muse 等）稳态显示「在线 · 待命」。它汇报的是这套岛自己的健康状况（见 `engine/health.rs`）。模块取不到数据时它变红、口气改成「X 取不到数据 · 去看一眼」，行尾给「去处理」，点了把岛翻到那一页（`need_id` 用 `mod:<模块id>` 前缀，前端只在 `mod:` 前缀下跳页、不 ack——模块自己恢复了才消失，不装作已处理） |
| `quota` 额度 | **已接真数据（独立额度引擎，零 Magpie 依赖）** | 不再读取 `~/.config/magpie/quotas.json`。**只显示当前上岛（运行中）的 Agent**，每个至多一行：Layer 1 零登录直读本机原生数据（OpenCode 只读 `opencode.db` 的 `session_v2` 聚合今日/本月 Token 与费用、Antigravity 会话文件按本地日/周统计今日对话数 / 活跃轮次 / 本周会话数、Claude Code / Codex 解析本地 jsonl usage 或现有 OAuth 凭证、Cursor 读本地会话），有官方百分比余额时画剩余百分比进度条 + 重置时间，只有本地用量时展示今日 Token / 费用 / 轮次（不硬画假进度条），豆包 / Muse 等无额度概念的标「不计额」不造假。Layer 2 在「设置 → 额度」按需接入：填 API Key（OpenRouter / DeepSeek / SiliconFlow）查官方余额（30 分钟缓存）；Claude Code / Codex / Cursor 可打开受控官方登录窗连接账号（只存额度接口所需的只读会话，可一键断开）。30s 一读；长条上只放钱包徽章（取最紧那一档，红环＝有额度快见底） |
| `weather` 天气 | **已接真数据（v3）** | Open-Meteo 一次拿 current + hourly(24h) + daily(7 天)，15 分钟一刷。给出：未来 6 小时（彩色图标 + 温度 + 降水概率）、**几小时后开始下雨/下雪 + 约下多久 + 峰值强度**、**未来 7 天**（日期/星期/彩色图标/最高最低/降水概率，`forecast_days=7`，日雨量按 ÷6 折成小时强度定档，所以雨滴数=档位）、雨量四档（<2.5 小 / <8 中 / <16 大 / ≥16 暴，**档位＝图标里雨滴的个数**）、气温 ≤0.5℃ 或雪码自动切「小雪/中雪…」、预警（**道路结冰 · 蓝**：气温 ≤0.5° 或未来 12h 最低 ≤0° 且有降水；另有降雨 2.5/8/16/32 蓝黄橙红、大风 10.8/17.2、高温 35/37）。预警标 `alert_kind:"推算"`——Open-Meteo 没有中国官方预警。**和风天气的官方预警已决定不接**（`/v7/warning/now` 2026-09-01 停服，只剩收费的 `/weatheralert/v1/`，用户明确不做），所以预警永远是这套本机推算，页面上也据此标注 |
| `search` 本地搜索 | **已接真数据** | 广度优先遍历所有固定磁盘，只存名称+路径（不读内容）：目录写一行 `#路径`、文件写 `mtime/大小/名字/拼音首字母`；每次只扫 300ms 不挡面板，大目录到点**记下第几条下轮接着扫**（不重复计数）；本机实测 34 万文件 / 5 万目录 / 40 秒建完 / 索引 17.8 MB；页面上报进度、每盘条数、最近改动的 8 条（缓存与系统目录不进榜）。**搜索本身在独立的可激活小窗里**（岛是 NOACTIVATE 窗口收不到键盘）：默认 `Alt+Space` 随时开窗（被别的程序占用时自动临时回退 `Alt+S`），或面板里「开搜索窗 / 搜剪贴板」；剪贴板有文字就**直接拿它当关键词**搜。能搜：开始菜单/桌面的**应用**、全盘文件名、**拼音首字母**（`hyjy` → 会议纪要）、剪贴板中转站历史、截图 OCR 认出的文字。结果按「相等 > 前缀 > 中间」排，再按路径深浅、名字长短、新旧收尾，并滤掉浏览器缓存/`node_modules`/`Program Files`/`AppData` 这类成片同名的噪音 |
| `clipboard` 剪贴板中转站 | **已接真数据** | 2s 看一次剪贴板序号，变了才读；文字 / 图片 / 文件都收，**持久化**到 `%APPDATA%\atoll\stash\stash.db`（SQLite）+ `stash\files\` 文件副本（原文件删了还在），带来源应用、时间、字数/尺寸；默认保留 200 条 / 30 天，可调；**钉住的不清理**；密码管理器等**应用黑名单**与 Windows「别记我」标记整条跳过；`Alt+V` 叫出**浮层**（数字键 1–9 直接取前 9 条、打字可搜、右边预览、钉住 / 删除），也可以把文件**拖到长条上**投放 |
| `clip` 截图 | **已接真功能** | 全局热键 `Ctrl+Alt+S`（`RegisterHotKey`，专用线程 + 消息循环，可在 `hotkeys.clip` 改）→ 全屏透明覆盖层（压暗 + 框选 + 尺寸标签，Esc / 右键取消）→ 松手 BitBlt 抓那块 → 存 PNG（`%APPDATA%\atoll\shots`，留最近 60 张）→ 图直接进剪贴板（CF_DIB，别处能粘）。面板里每张有缩略图、尺寸、大小、多久前，能「复制」再来一次、「提取文字」（Windows 自带 OCR，后台自动跑并存进索引）、「存中转」；「译」默认走**本机 Magpie 网关**（`http://127.0.0.1:3425/v1`，免 key，路由组在设置里点一下就能换），也可以切回 OpenCode Zen（要 key；没填就直说没填，不假装能翻）；**译文直接进剪贴板**、并在行里标「已进剪贴板」，点译文可再复制一遍 |
| `assistant` 环礁助手 | **已接真功能** | 独立可激活对话窗（`assistant.html`，`Ctrl+Alt+A`）+ 本地 SQLite（`%APPDATA%\atoll\assistant.db`：待办、到期提醒、长期记忆、对话历史）+ 全岛实时上下文注入（天气/Agent/额度/日历/剪贴板）+ 岛下顺序浮云真提醒队列；支持本机 Magpie 免 Key 及 11 种 OpenAI 兼容供应商预设；语音播报默认走本地柔和提示音（`chime`），可在设置中按需切换微软在线神经语音（Edge TTS） |
| `prefs` 设置 | **已实现（独立窗口）** | 不再占面板一页：托盘右键「设置…」→ 弹一个**可激活的普通窗口**（`prefs.html`，无边框 + 自绘标题栏可拖，`prefs_open` / `prefs_close` 只 show/hide 不重建）。改完写 `save_config`，后端广播 `atoll://cfg-changed`，岛收到后重读配置 → 换主题 / 重排长条 / 重量高度，所以两边永远一致。之所以搬出去：岛是 `WS_EX_NOACTIVATE`，面板里放输入框也收不到键盘 |

## 跑起来

```powershell
cd C:\path\to\Atoll\src-tauri
cargo run
```

前端是纯静态文件且**编译期嵌入二进制**：改 `ui/` 后必须重新 `cargo build`，不需要 node。

```powershell
cargo test        # 后端单测：330+ passed / 0 failed（模块框架 + 仲裁 + 图标 + 激活 + Agent + 环礁助手 + 日历 + 中转站 + 搜索 + 拼音 + OCR + 路径 + 天气 + 截图 + 热键 + 额度 + 健康表 + 桥接鉴权 + 凭据密封 + 清单验签 + TTS）
```

## 模块框架一句话

**Rust 出数据 → 快照缓存 → 前端只读。** 界面渲染路径上一次模块调用都没有，所以模块慢/崩/断网，界面只会看到"没更新的旧快照"，不会卡也不会空白。

- 加模块 = 后端一个文件 + `modules/mod.rs` 一行 + 前端一份 descriptor + `index.html` 一行（详见 `docs/MODULE.md`）。
- 失败不清空：`Err` 时保留上一次成功的数据，界面画旧数据 + 底部"数据源异常：原因 · 显示 HH:MM 的快照"+ 重试；从没成功过才画降级卡片。
- 资源登记：`module_catalog` 报的是**实时存活线程数**；`disable()` 会 `join` 等线程真退出。单测断言了"禁用后 `fetch` 调用次数不再增长"。
- `Todo` 模块零线程（`cost = NONE`），四个还没接的模块不占任何资源。

## 已实现的行为

- 窗口：透明、无边框、置顶、不在 Alt+Tab 里（`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`），点击长条不会把焦点从你正在用的窗口抢走。
- 长条位置：**贴屏幕顶**（`y = 0`，没有留白）；**沿屏幕左右和上方拖拽**，松手落盘、下次启动原地起来；宽度变化时锚在"中心 x"，所以变宽不会跳回屏幕中间。
- 展开：悬停 260ms 展开、移开 420ms 收起；**点一下钉住**（不再自动收起，点面板外空白或按 `Esc` 取消钉住并收起）。
- **宽度只有一套**：长条和面板共用一个宽度（展开不换宽，只加高），最窄 320、最宽 760。长条跟着内容长；变宽立刻生效，变窄要等 1.2s 且窄过 16px 才算，时钟走字、温度 -6→-10 这类几像素抖动不会让它来回跳。
- 长条内容：`Agent 状态固定在最左`（不进配置、不受左右列表影响），右侧/左侧其余条目由配置决定；条目加多了岛自动变宽（上限 760，再多就省略号）。
- 长条条目就是模块的入口：**点时间开万年历、点天气开天气、点电池开额度、点剪贴板图标开中转站**。
- 万年历是**真节假日**：月历格子里直接标「休」（法定放假/调休放假，红）和「班」（调休补班，灰），底下一行「元旦 · 1/1 起 3 天 · 11 天后」和「补班 1/31 周日 · 41 天后」。假期表联网取，取完落盘缓存，断网就用缓存（页脚写清"联网更新 / 本地缓存"）。
- 中转站是**真剪贴板 + 持久历史**：复制点什么（文字 / 图片 / 文件），条目带来源应用、时间、字数/尺寸，存进 SQLite + 文件副本（退出不丢）；默认留 200 条 / 30 天，**钉住的不清理**，应用黑名单和 `Win+V` 里"别记我"的东西跳过；点一条就把内容放回剪贴板（不产生重复记录）。`Alt+V` 叫出浮层：数字键 1–9 快取、打字搜索、右侧预览、钉住 / 删除；把文件拖到长条上也能直接存入。
- 本地搜索是**真索引**：后台广度优先把全盘文件名扫一遍（34 万文件 / 40 秒 / 索引 17.8 MB），只存名称、路径、拼音首字母、不读内容；页面上能看到进度、每个盘多少条、最近改动的 8 条。搜索还能命中**应用名称 / 拼音首字母（`wx` → 微信、`zhdgf` → 综合大改方案）**、剪贴板历史和截图 OCR 文字。
- **搜索小窗**（岛本身收不到键盘，所以搜索必须另开一个可激活窗口）：默认 `Alt+Space` 随时开（被占用时回退 `Alt+S`），面板里也有「开搜索窗」「搜剪贴板」两个入口；开窗是 640×460 无边框圆角、贴着长条下方居中、始终置顶、不进任务栏；`Esc` 或右上 ✕ 关（关是 hide 不是销毁，下次开得快）；↑↓ 选、`Enter` 打开、`Ctrl+Enter` / 右键在资源管理器里定位、`Alt+B` 把剪贴板文字塞进输入框（`Alt+V` 已让给中转站浮层）。剪贴板里有文字时**入口直接拿它当关键词**，开窗就是结果。
- 搜索结果的排序是「名字全等 > 名字前缀 > 名字里出现」，同档再按**路径深浅**（`C:\path\to\Atoll\README.md` 排在十几层深的同名文件前面）、名字长短、新旧；同时滤掉成片同名的噪音（WebView2 缓存、`node_modules`、`.git`、`Program Files`、`AppData`、`WinSxS`、回收站），否则搜 `README` 前 80 条全是缓存垃圾。
- Agent 状态是**真数据**：每 2.5s 扫一次进程与窗口，同时读本机真实来源——**OpenCode**（只读 `%USERPROFILE%\.local\share\opencode\opencode.db` 的会话标题与 8 秒内写入）、**Antigravity**（`%USERPROFILE%\.gemini\antigravity` 的会话库/标注标题，mtime/size 8 秒内递增才算在跑）、**状态桥接信号**（`%APPDATA%\atoll\signals\*.json`，协议见 `docs/SIGNAL_PROTOCOL.md`）；行里写「最近活动 / 做完了 · 标题 / 窗口标题 / 在跑（没有窗口）/ 在线 · 待命 / 没在运行」，读不到就不写「正在思考」，没在运行的整行压暗。
- **几个 Agent 就几个圆徽章**：长条上 20×20 **圆形**，只放应用图标 11px，gap 2px **挨着排**；每个徽章外圈都是 **Atoll 环标本体**（同一份几何：环 r=320、线宽 104、右上留缺口，`atoll_logo.svg` 原样），**环上那颗豆就是状态灯**——琥珀等 / 绿在跑 / 红出错 / 灰=没开 / 薄荷=开着但闲着；**在跑时豆变绿、顺时针绕环转，其它状态豆在原地闪**（闪的是豆，环不动）。
- **徽章后面一条状态消息**：固定 176px 槽宽，每 3.2s 上下翻页（旧的上走、新的下进），**文字颜色跟着这条的状态色**；有待处理时**停止翻页、常驻**（琥珀加粗），一条琥珀都在没有就是"没消息"。
- 徽章与消息槽都是定宽：翻页/换字都不改岛宽（宽度只跟"几个 Agent、有没有待处理"有关）。
- Agent 那块：**点条状徽章 = 展开 Agent 列表**，点状态消息 = 跳到这条消息里那个应用的窗口；`Alt+点` 任何条目 = 钉住。
- Agent 行：整行可点（跳窗口），右侧「⋯」上移 / 下移 / 隐藏，全部写进配置，重启还在。
- **「去处理」**：某条 Agent 有待处理的事时，那一行行尾出现「去处理」按钮。点它 = 先标记已处理（长条上那条立刻从琥珀常驻退回普通词条）**再把那个应用的窗口提到前台**；行里留一句「已处理」，同一件事不会再喊你，文案变了才算新事件。
- 徽章：统一 20×20 **圆形**（`.badge` / `.badge.agent` / `.agb` 全是 `border-radius:50%`），灰底（`--badge-bg`），色只放图标上；图标取自**应用自己的 logo**（不打包素材），抽不到才退字母。外圈**不再是一条状态色环**，而是 Atoll 环标本体（`ui/js/icons.js` 的 `MARK`：`viewBox="140 140 744 744"` 正好铺满 20px，环 `stroke-width:104`，豆 `r=66`）——**一颗豆表达状态**，`--st` 由 `.wait/.run/.err/.off` 类名喂进去，`.run` 时豆沿 `atoll-orbit` 顺时针转、其余状态走 `atoll-blink`。环里图标 11px、字母 10px；`我自己`那一格是**豆包官方女头像 12px 居中**，同样套这圈环。截图是唯一虚线取景框（也是圆的）。长条上的额度入口是**钱包**（额度页里仍是电池）。
- **「在跑」靠事实，不靠猜**：`engine/activate.rs` 只采进程/窗口两类事实（不采 CPU），且排除 crashpad / connector / launcher / helper / `opencode-cli`（`serve --service`）等纯后台辅助进程；桌面型 Agent（OpenCode / Antigravity / 豆包 / Cursor / Gemini / Muse）必须主进程在跑或有可见窗口才算上岛。是否「正在干活」由 `modules/agents/` 的 `is_busy` 判定：信号 `run`（且进程在跑）或本地会话 8 秒内真实写入（`WriteWatch` 对比 mtime/size 是否递增），停写 8 秒立刻回落待命；退出的进程只有未过期的 `wait` / `err` 信号才短暂留岛，`done` / `idle` 绝不留岛。
- 图标：桌面 / 开始菜单 / 托盘 / 窗口图标已统一存放在 `src-tauri/icons/` 下：`32x32.png`、`128x128.png`、`128x128@2x.png`、`icon-256.png`、`icon.ico`（桌面版：深色圆角方块 + 白环 + 薄荷豆）和 `tray.ico`、`tray-white.png`、`tray-dark.png`（细环无方块版，按任务栏深浅选）。
- 主题：`ink`（耀黑）/ `porcelain`（瓷白），默认跟系统深浅色；设置窗里能改，右键长条能快速切。
- 设置窗：托盘右键「设置…」弹出（`prefs.html`），无边框、自绘标题栏、可拖可缩，改主题 / 勾长条左右条目 / 选天气地点 / 开关模块 / 回中贴顶 / 切翻译路由组 / 退出。它**不在面板里**了——岛是 `NOACTIVATE` 窗口，面板里放输入框也收不到键盘。
- 托盘：左键显示/隐藏长条，右键菜单「显示 / 隐藏」「设置…」「退出」；设置窗底部也有「退出 Atoll」。
- 开始菜单：`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Atoll.lnk` 指向 `src-tauri\target\debug\atoll.exe`（图标走 `src-tauri\icons\icon.ico`），开始菜单里搜 “Atoll” 就能开。
- 快照推送：Rust 后台线程 → `atoll://snapshot` → 前端按模块重绘。

## 配置

`%APPDATA%\atoll\config.json`（Rust 读写，前端只持有一份副本、改完整份回传）：

```json
{
  "theme": "ink",
  "bar": { "left": [], "right": ["calendar", "weather", "quota", "clip", "search", "clipboard"] },
  "window": { "cx": 1280, "cy": 0 },
  "weather": { "lat": 39.9042, "lon": 116.4074, "place": "北京", "unit": "c", "alert_notify": true, "refresh_min": 60 },
  "ui": {
    "lang": "system", "autostart": false, "paused": false,
    "fullscreen_avoid": "hide", "remember_last_page": true, "wheel_speed": "normal",
    "hover_close_ms": 1500, "hover_expand_ms": 180, "hover_switch_ms": 70
  },
  "calendar": { "week_start": "mon", "show_lunar": true, "show_terms": true, "show_holidays": true, "view": "month" },
  "agents": {
    "hidden": [], "order": [], "sound_min_secs": 30, "bridge_port": 17850,
    "notify_events": ["done", "wait", "error"], "quiet_hours": false, "quiet_start": "22:00", "quiet_end": "08:00"
  },
  "quota": { "refresh_secs": 30, "display_mode": "remaining", "alert_enabled": false, "alert_percent": 20, "forecast_warn": false },
  "modules": { "search": true },
  "clip": {
    "hotkey": "Alt+Shift+S",
    "route": "off",
    "gw_base": "", "gw_model": "", "zen_key": "", "to": "中文", "zen_model": "gpt-5-mini",
    "save_dir": "", "format": "png", "auto_save": true, "keep_count": 60, "ocr_lang": "zh-en"
  },
  "search": { "hotkey": "Alt+Space", "scope": ["files", "apps", "stash", "ocr"], "exclude_dirs": [], "max_results": 20, "app_action": "focus" },
  "stash": { "hotkey": "Alt+V", "auto_capture": true, "max_items": 200, "max_days": 30, "capture_types": ["text", "image", "file"], "max_text_mb": 4, "max_image_mb": 10, "max_storage_gb": 2 },
  "hotkeys": { "clip": "Alt+Shift+S", "search": "Alt+Space", "stash": "Alt+V", "toggle_island": "", "toggle_pause": "", "open_prefs": "" },
  "hotkey_rev": 2,
  "proxy_url": "", "log_level": "info",
  "updates": { "enabled": false, "manifest_url": "", "auto_check": false }
}
```

- `bar.left/right` 是模块 id 列表，顺序即显示顺序；`agents` 不在这里（固定最左）。
- `agents.hidden` 被隐藏的应用名；`agents.order` 自定义顺序（不在表里的排后面）。这两项就是面板里「⋯」改的东西。
- `window.cx` = 长条**中心 x**（`null` = 屏幕水平居中），`cy` = 顶边 y（`0` = 贴顶）。
- **统一热键表 `hotkeys`**（`hotkey_rev: 2` 起）：`clip` 截图（默认 `Alt+Shift+S`）、`search` 搜索窗（默认 `Alt+Space`）、`stash` 中转站（默认 `Alt+V`）、`toggle_island` 显示/隐藏岛、`toggle_pause` 暂停/恢复、`open_prefs` 打开设置；空串 = 未绑定。旧字段 `clip.hotkey` / `search.hotkey` / `stash.hotkey` 仍保留并始终与 `hotkeys` 同步（读旧配置自动回填，用户自改过的不覆盖）；`parse()` 认 `Alt+` / `Ctrl+Shift+F1` 这类写法。
- `ui.fullscreen_avoid`：`hide`（全屏时隐藏并停用悬停，默认）/ `keep`（只收面板，不拦悬停）/ `off`（从不）；兼容老配置的 `true`→`hide`、`false`→`off`。
- `ui.paused` 统一暂停/勿扰（默认关）；`ui.remember_last_page`、`ui.wheel_speed`（`slow`/`normal`/`fast`）在「设置 → 岛与长条」。
- `clip.route` 决定截图页的「译」走哪条路：`off`（默认，只截图）、`magpie`（本机网关）或 `zen`（OpenCode Zen，要 `zen_key`）。`clip.zen_key` 填了才启翻译。
- `clip.gw_base` 是 Magpie 网关地址（到 `/v1` 为止），`clip.gw_model` 是里面的路由组或模型 id：`group/xxx` 是路由组、`auto/xxx` 是单个模型。设置页「截图与翻译」里点一下写的就是这个字段。
- `clip.save_dir` 为空 = 默认 `%APPDATA%\atoll\shots`；`auto_save=false` 时截图落默认内部目录；`keep_count` 保留最近 N 张（5–500，默认 60）。**已知限制**：离线依赖无 JPEG 编码器，`format: "jpeg"` 目前仍落 PNG；`ocr_lang` 仅保存并在快照暴露，尚未透传到 Windows OCR（待补）。
- `search.scope` 控制来源（`files`/`apps`/`stash`/`ocr`）；`exclude_dirs` 每项一个目录、支持 `%VAR%`；`max_results` 5–50；`app_action`：`focus` 先聚焦已开窗口（没在跑再启动）或 `new` 每次新开实例。
- `agents.notify_events`：`done`/`wait`/`error`/`low_quota`；`quiet_hours` 静默时段支持跨午夜（如 `22:00`–`08:00`）。
- `quota`：`refresh_secs`（30/60/300/900）、`display_mode`（`remaining` 剩余为主 / `used` 已用为主）、`alert_enabled`+`alert_percent` 低额度预警、`forecast_warn` 耗尽预测。
- `updates.enabled` 自动下载更新默认 **false**，本次重组不暴露打开它的开关；`updates.auto_check` 只自动检查（默认关，不自动下载），手动检查/安装/打开 Releases 在「网络与更新」。
- `log_level`：`error`/`info`/`debug`。数据与隐私页可导出/导入配置（默认不含凭据）、备份/恢复、查看日志、导出诊断、重置全部设置（自动先备份到 `%APPDATA%\atoll\backups\`）。
- **向后兼容**：新键都带默认值（`#[serde(default)]`），老 `config.json` 直接可读；枚举/数值脏值由 `Config::normalize()` 在读写两侧归一；`hotkey_rev` 与 `bar_rev` 迁移各只跑一次。
- 配置文件坏了不影响启动：自动改名 `config.json.broken` 并用默认值。

额度**不需要你手写**，也不再看 Magpie：`quota` 模块是一套独立的额度引擎，只列当前上岛的 Agent。

- **Layer 1（免登，默认）**：直读本机原生数据——OpenCode 只读 `%USERPROFILE%\.local\share\opencode\opencode.db`（`session_v2` 聚合今日/本月 Token 与费用）；Antigravity/Gemini 统计 `%USERPROFILE%\.gemini\antigravity` 下会话库与 transcript 的今日对话数 / 活跃轮次 / 本周会话数；Claude Code 优先用 `~/.claude/.credentials.json` 的现有 OAuth 凭证查官方 5h/7d 用量，兜底解析 `~/.claude/projects/**/*.jsonl` 的 usage；Codex 优先用 `~/.codex/auth.json` 查官方用量，兜底解析 `~/.codex/sessions/**/*.jsonl`；Cursor 只读本地会话/配置统计；豆包 / Muse 无额度概念，显示「不计额」。
- **Layer 2（按需）**：「设置 → 额度」只列本机检测到的已安装 / 已上岛 Agent。填 API Key（`openrouter` / `deepseek` / `siliconflow` / `moonshot` / `zhipu` / `minimax`）走官方余额接口（成功结果缓存 30 分钟）；账号登录走 `claude` / `chatgpt`（Codex 同账号）/ `cursor` / `trae` / `trae_cn`，点「连接账号」打开受控官方登录窗，只收割该平台额度接口所需的只读会话，存入 `%APPDATA%\atoll\quota-accounts.json`；凭据用 Windows DPAPI 密封（当前用户可解密、不弹系统密钥框，旧明文凭据读取时兼容），随时「断开连接」一键清除。

有官网百分比余额的显示剩余百分比进度条 + 重置时间；只有本地用量或余额金额的显示今日 Token / 费用 / 轮次 / 余额（不硬画假进度条）。

## 踩过的坑（别再踩）

| 现象 | 原因 | 处理 |
|---|---|---|
| 面板永远不更新，只有启动时的数据 | 没有 `capabilities/default.json`，`core:event:default` 没授权，`listen` 直接拒绝 | 已加 `src-tauri/capabilities/default.json` |
| 鼠标明明还在面板上，界面自己收起了 | 面板重绘替换 `pbody` 子节点，浏览器补一对 `pointerleave` | 收起前用 `cursor_inside` 命令问系统要光标坐标，坐标在窗口内就不收 |
| 底部说明把面板顶高、被裁掉 | `.pfoot` 内容不换行限制 | 内容包 `<span>` + 单行省略，`title` 里放全文 |
| 天气图标只剩一个黑点 | SVG 没设 `fill:none; stroke:currentColor` | 徽章/图标 SVG 统一在 `app.css` 里定线宽和端点 |
| 编译报缺 `icons/icon.ico` | `tauri-build` 要求图标 | 已生成 `src-tauri/icons/` |
| 刚启动时页脚报 `Cannot read properties of null (reading 'source')` | `frame.foot()` 在"还没数据"（loading/首次失败）时也调了模块的 `footer(data)`，`data` 是 `null` | `foot()` 里先判 `snap.data`，没有就不画页脚 |
| 安静态宽度一路涨到 480 | 量宽度把 `.spring`（弹簧）也算进去了，窗口越宽它越宽 | 量宽度时跳过 `.spring` 和零宽子元素，只算"条目 + 间距 + 内边距" |
| 设置页把整个面板顶到 518px 高 | 面板高度取"所有模块最大"，设置页天生比别的页长 | 模块可声明 `noMeasure: true`：高度不参与取最大，自己在面板里滚，底部加渐隐提示 |
| 全屏游戏盖住岛时截不到图、也点不到 | 独占全屏直接绕过合成器，屏幕像素里没有岛 | 用 `tools/cdp.ps1` 走 WebView2 远程调试口：`Page.captureScreenshot` 只截 webview 内容，`Runtime.evaluate` 还能直接调命令验行为 |
| `PrivateExtractIconsW` 找不到 | `windows 0.58` 的 metadata 没收录这个 API | 用 `ExtractIconExW`（32×32 大图标）+ `SHGetFileInfoW` 兜底 |
| 商店应用（Muse / Gemini）找不到 exe | 装在 `C:\Program Files\WindowsApps`，普通权限列不出目录 | **先按「正在跑的进程」定位真实 exe**（`CreateToolhelp32Snapshot` + `QueryFullProcessImageNameW`），exe 在包里就往上找 `Assets\Square44x44Logo*.png` |
| Muse 徽章显示成「未知应用」占位图 | 商店应用的 exe 自带图标是系统占位图，而旧逻辑**先抽 exe 再找包** | 顺序反过来：exe 在包内（上层有 `Assets`）就**先读包里的图**，再退 exe 图标；包内图优先 `unplated` 且**取最大尺寸**（256 缩到 20px 才不糊），加了 `logo_score` 单测 |
| 图标抽不到就变问号 | 没有兜底 | 抽不到返回 `null`，前端退首字母（不画问号、不留空块） |
| `AttachThreadInput` 编译不到 | 它不在 `Win32::UI::Input::KeyboardAndMouse` | 在 `Win32::System::Threading` |
| 点 headline 提不动别的窗口 | 岛自己是 `WS_EX_NOACTIVATE`，不是前台进程，系统拒绝非前台进程 `SetForegroundWindow` | 临时 `AttachThreadInput` 借前台身份，提完立刻摘掉 |
| headline 每隔 15 秒莫名降级成「Gemini · 空闲」 | 去重把**正在显示的那条**也摘了，第二优先就顶上来 | 去重跳过当前 key；同 key 再来算「事件还在发生」，只刷新不清空（有回归单测） |
| CDP 截图里文字重影、多出一条横线 | `-ShotW/-ShotH` 走 `Emulation.setDeviceMetricsOverride`，缩放时偶发合成伪影 | 判真伪用**原生尺寸**截图（不带 `-ShotW/-ShotH`）；DOM 尺寸用 `Runtime.evaluate` 量 |
| 关了岛就找不回来 | 窗口是 `WS_EX_TOOLWINDOW`，任务栏里没有它 | 托盘：左键显示/隐藏，右键菜单「设置…」「退出」；设置页底部也留了退出 |
| 天气偶发「超过 800ms 没返回，已放弃等待」 | 默认预算是给本地读取用的，网络请求天然会超 | 硬超时改成模块自己声明 `budget()`：天气 9s（和风多接口串行 + 兜底），其余保持 800ms |
| 展开一下、收起一下，岛就一长一短地闪 | 展开态固定 480、安静态按内容算，两个数不一样；收起键还是 `display:none`，两种状态内容宽度也不同 | 全岛只留**一个宽度**：展开只加高；收起键改 `visibility:hidden` 仍占位；变宽立刻、变窄延时 1.2s 且要窄过 16px |
| 长条上的词条一边滚一边把岛撑宽/缩窄 | 词条按文字长度自适应 + 滚动动画 | 词条槽宽**按条数固定**（96/112/136/150），文字在槽里滚，滚动不参与宽度计算 |
| 刚启动先闪一下 320 的窄条 | 快照还没到就先画了空长条 | 第一帧 `visibility:hidden`，等 `document.fonts.ready` 量完宽度再露脸 |
| 点「去处理」窗口没反应 / 岛没变化 | 只标记不提前台，或者先提前台失败把标记也一起判失败 | `ack_agent` 一条命令干两件事：先标记（必成功）、再 `focus_app`（失败只写在返回文案里，不回滚标记） |
| Agent 行的徽章左边被削掉一块 | 行的 `margin: 0 -6px` 把内容顶到 `pbody` 的裁剪边界上，1.5px 状态色环正好落在外面 | `.panel` 左右 32 + `.pbody` 左右 8（内容位置不变，裁剪边界外移 8px），行 `margin 0 -8px` 抵回来 |
| 长条上的消息一翻页岛就抖 | 消息槽跟着文字长度走 | 消息槽定宽 176px，翻页只换字；徽章 32px 定宽、gap 2px 挨着排 |
| 日历页内容被裁掉半截（只量到"加载中"的矮骨架） | `measurePanel()` 只在启动时量一次，日历/Agent 的数据是**之后**才到的，高度按旧内容算 | 快照变化后**节流 300ms 重量一次**，高度变了且展开态就 `syncSize()`；模块不用自己声明高度 |
| 点一次「复制」中转站就多出一条一模一样的记录 | 自己写剪贴板也会让序号 +1，轮询把它当成"新的复制" | 写完立刻记下 `GetClipboardSequenceNumber()`，见着这个序号就跳过（`own_seq`） |
| 索引扫出 389 万文件、索引文件 613 MB（真实只有 34 万 / 18 MB） | 旧逻辑"大目录扫到一半到点"时把整个目录重新排队，同一个目录被扫很多遍，文件重复计数、路径重复写 | 改成**断点续扫**：`Job::Resume(dir, n)` 记住扫到第几条，下次跳过前 n 条接着来；索引格式也改成"目录写一行 `#路径`、文件只写名字" |
| `CF_UNICODETEXT` 在 `windows` crate 里找不到 | 0.58 的 `Win32_System_DataExchange` 没导出这几个格式常量 | 按 `WinUser.h` 的定值写死：`CF_UNICODETEXT=13`、`CF_HDROP=15`、`CF_DIB=8` |
| 点「截一张」/按 `Alt+`` 之后岛直接卡死、框选窗口停在 `about:blank` | 同步 `#[tauri::command]` 跑在主线程上，而 `WebviewWindowBuilder::build()` 要把"建窗口"丢回主线程 —— 主线程正卡在命令里等它，死锁 | 建窗口的命令一律声明成 `async fn`（在异步运行时线程上跑，主线程空着接活）；实测改完立刻出框 |
| 面板里缩略图一直是空的 | 壳里从来没调用过 `onMount`：注册表文档写着有，`renderPanel` 里没实现 | `renderPanel` 插完 DOM 就调 `spec.onMount(pbody, {data, snap})`，并 try/catch 包住（钩子抛错不能连累面板）；模块侧自己做幂等（事件只绑一次 `data-sh-bound`） |
| `tools/cdp.ps1` 报 `Cannot convert System.Object[] to System.Uri` | `Invoke-RestMethod` 把 `/json` 的**数组**当成一个对象返回，管道里过滤出来仍是"数组的数组"，`.webSocketDebuggerUrl` 就成了数组 | 自己 `foreach` 摊平；并且加了 `-Page main\|clip\|search\|prefs`——同时开着岛、框选层、搜索窗、设置窗时，目标顺序会变，必须点名 |
| 「豆包」那一格永远不明原因地报「取不到数据」 | 健康表要在**快照落库前**就知道 id 对应哪个中文名；`Registry::new` 里没登记，`note()` 只能拿 id 顶上，翻出来是一串英文 id | `Registry::new` 先把所有模块 `register(id, title)`；快照落库时 `Store::put` 再 `note(id, ok)` |
| 模板块挂了，点「豆包」行的「去处理」却把它标成已处理、从此不再提醒 | 用普通 ack 语义（`app:need_id` 拉黑） | 「我自己」这条的 `need_id` 用 `mod:<模块id>`：前端见到前缀只**跳页不 ack**，模块哪天取到数据了它自己消失——状态别说谎 |
| 长条最右边那个图标被切掉一半 | `measureBar()` 只数"宽度 > 0"的子元素，可 `spring` 和空的 `seg.left` 宽度是 0、**仍各占一个 gap**，于是少算 20px | 间距按全部子元素个数算（`all.length - 1`），只把 `spring` 的宽度当 0；判据是 `bar.scrollWidth === innerWidth` |
| 面板页脚那行字被翻页箭头压住 | `.edge` 是全高（`top:0;bottom:0`）热区 | 箭头收到中段（`top:46px;bottom:40px`），页脚右侧留 26px |
| 额度页电池看着像"满的" | 填充用了 `--t1`（正文近白） | 填充改 `--green`，黄/红仍按 ≤20% / ≤10% 换，长度照 pct || 改名之后长条变成一个空黑胶囊、`Atoll.shell` 未定义、`listen` 报权限被拒 | Tauri v2 的 core 权限按**窗口 label** 白名单发放，`capabilities/default.json` 里还写着旧 label `island` | 窗口 label 改成 `atoll` 后，`"windows"` 必须跟着写成白名单（当前 8 个 label：`atoll / search / prefs / clip / stash / clipbar / clippin / onboarding`）——**以后每加一个窗口，都要把它的 label 写进这里**，否则那个窗口的 `listen`/`set_size`/`show` 全废 |
| 前端整片 JS 挂了但控制台只报一句 `Atoll.style is undefined` | 批量改名把**DOM 引用**也替换了：`island.style` / `island.dataset` 被换成 `Atoll.style` / `Atoll.dataset`（`Atoll` 是命名空间对象，不是元素） | 只有 `window.Island` → `window.Atoll` 该改；`const island = I.el("atoll")` 这类变量名保持 `island`，`island.style/island.dataset` 一律不动 |
| 搜 `README` 前 80 条全是缓存里的小文件 | 索引是全盘的，WebView2 / Chromium 的 profile 目录里成片放着同名 `README`、`LICENSE`，且它们的 mtime 比你的文档新 | 搜索时按 `HIT_NOISE` 硬过滤（`ebwebview`、`webcache`、`node_modules`、`.git`、`Program Files`、`AppData`、`WinSxS`、回收站…），过滤后按路径深浅优先——`C:\path\to\Atoll\README.md` 立刻排第一 |
| 搜索窗在、但打不开第二次 / 每次开都闪一下 | 关窗用 `close()` 会把 webview 销毁，重建要重新加载页面 | `close` 只 `hide()`，下次 `show()+set_focus()`；要换词就发 `atoll://search-fill` 事件，不重建窗口 |
| 同步命令里建窗口 → 主线程死锁（搜索窗也会踩） | `#[tauri::command]` 默认在主线程跑，`WebviewWindowBuilder::build()` 要把建窗口排回主线程 | `search_open` 写成 `async fn` || 未来 7 天格在窄岛（526 及以下）右边被切掉一列 | `grid-template-columns: repeat(7, 1fr)` 的 `1fr` 最小是内容宽度，7 列挤不下就把格撑出面板 | 改 `repeat(7, minmax(0, 1fr))` + 格内 `min-width:0; overflow:hidden`，温度字号 11/9.5 |
| 长条里「我自己」那个环标几乎看不见 | 环标 SVG 的 `viewBox` 是 `0 0 1024 1024`，缩到 13px 时 `stroke-width: 1.6` 只剩 0.02px；豆半径 `r=54` 只剩 0.7px | 线宽按比例放大到 `stroke-width: 104`（≈1.3px），豆 `r=118`（≈3px）才看得出是灯；改任何 1024 viewBox 的图形都要先算这一步 |
| 托盘图标在任务栏上糊成一坨 / 深色任务栏上看不见 | 一开始直接拿桌面图标（带深色方块底）当托盘图；后来换成细环版，但只有深色一套 | 用包里的**细环版**，且按 `HKCU\...\Themes\Personalize\SystemUsesLightTheme` 选白环/深环——为此 `windows` crate 要开 `Win32_System_Registry` |
| 批量截图脚本把两套主题都拍成了耀黑 | 脚本里调 `Atoll.applySet('theme','porcelain')`，但 `applySet` **没暴露**到 `window.Atoll`（对外只有 `Atoll.shell.expand/collapse`），`undefined` 调用静默失败 | 切主题就走设置页里那颗真芯片：`[data-set=theme][data-val=ink\|porcelain]`，拍完回读 `document.documentElement.dataset.theme` 自检 |
| 截图翻译偶尔返回一堆零散字 | 网关那条 `auto/deepseek-v4.1-flash-1214` 确实能收图，但"能进图"不等于"认得准字" | 结果按"尽力而为"展示，不当 OCR 用；要准确文字请用系统截图 + 专门 OCR |
| 中转站里冒出自己刚译出来的话 | 「自己写的序号」只存了最新一个，连点两次「译」时前一个被覆盖，那一 tick 它看起来就像用户自己复制的 | 改成记最近 16 个序号（`OWN_SEQS` + `own_seq_is`），`fetch` 按集合判断 |
| 「我自己」那行隔一会儿就报「Agent 状态 取不到数据」 | `agents` 要枚举全机进程 + 逐窗口读标题，默认 800ms 预算在机器忙时会超 | `agents` 的 `budget()` 单独提到 2.5s（模块可以各自覆盖预算，默认仍是 800ms） |
| 长条上「我自己」的头像只露出一块蓝底 | `<img>` 是替换元素，`.av` 只写 `inset:2px` 不写尺寸时按原图 720px 渲染，被 20px 长条裁掉（CDP 量到 `naturalWidth=720, clientWidth=720`） | 必须显式给 `width/height: calc(100% - 4px)`，再 `object-fit:cover` + `border-radius:50%` |
| 设置窗里换了主题，岛纹丝不动 | 两个 webview 各持一份配置副本；`save_config` 只落盘不通知，岛那侧也没有重新 `theme.apply()` | `save_config` 广播 `atoll://cfg-changed`，岛收到后 `cfg.load() → theme.apply() → renderBar() → measurePanel()`（重量高度还要 `syncSize()`） |
| 想把天气那块蓝色方底裁成圆的，改 CSS 没反应 | 先误判成 SVG 的方底；其实是温度后面那颗 `i.wx-drop` 小标（16×12 + `border-radius:4px`） | 小标改胶囊 `border-radius:999px`；**注意 CSS/JS 是编译期嵌进二进制的，改完必须 `cargo build` 才生效**（只重启 exe 不变） |
| 环标套进徽章后，环外面还有一圈细线 | `.badge` / `.agb` 原有 `box-shadow: inset 0 0 0 1px` 的内描边，和环重叠成双线 | `.badge.agent, .agb { box-shadow: none }`，外圈只留环标 |
| 环标在 20px 徽章里被压成针尖 | 全局 `.badge svg` / `.agb svg` 把 svg 定成 13px 线条图标（`stroke-width:2`、`fill:none`），环标路径跟着被改 | 单独 `.badge .mk, .agb .mk { width/height:100%; stroke:none; fill:none }` 接管，描边/填充回到 `.mk-ring` / `.mk-bean` 自己声明 |
| 用 CDP 给徽章加 `.run` 类看不到转豆 | 长条 2.5s 一轮重绘，手加的类被冲掉 | 调试时注入 `<style>`（`.agb:nth-of-type(3) .mk-orbit{animation:...!important}`）而不是加类，重绘不影响 |
| 脚本调「固定到开始」一律 0x80070005 拒绝访问 | Win11 把 pin 动词代理给开始菜单 UI 进程，`Shell.Application` 的 `Verbs().DoIt()` / `InvokeVerb("pintostart")` 都不放行（非管理员也一样），没有官方 API | 只能放 `.lnk` 进开始菜单程序目录（出现在所有应用 / 搜索里），固定到开始屏幕那一下需要右键点一次 |
## 主题

`ink`（耀黑）/ `porcelain`（瓷白），默认跟系统深浅色走。

三个入口：**设置页第一块**（正式）、**右键点长条**（快速切）、`config.json` 的 `theme`（跟着机器走，优先级最高）。`localStorage["Atoll.theme"]` 只是配置读回来之前的兜底，所以"跟系统"只在从没手动切过时生效。

## 快捷键（窗口需要先拿到键盘焦点，当前基本用不上）

| 键 | 作用 |
|---|---|
| `Esc` | 收起并取消钉住 |
| `←` / `→` | 切换模块 |

全局热键（不依赖焦点，`RegisterHotKey`）：

| 键 | 作用 |
|---|---|
| `Alt+Shift+S` | 截图：压暗全屏 → 框选 → 进剪贴板（截完后台 OCR，可「提取文字」「存中转」） |
| `Alt+Space` | 打开搜索小窗（窗口已在就聚焦它，并把新词填进去）；被别的程序占用时自动回退 `Alt+S` |
| `Alt+V` | 打开剪贴板中转站浮层：数字键 1–9 快取、打字搜索、↑↓ + Enter、Esc 关闭 |

实际翻页靠面板左右边缘的 44px 热区点击。

## 调试

没有 devtools，所有诊断走文件日志 `%APPDATA%\atoll\atoll-debug.log`（可用 `ATOLL_LOG` 换路径）：

- `[ui] …` 前端（`Atoll.log`，含每次展开收起、面板高度、宽度变化及原因、配置保存、拖拽起止、搜索窗开关）
- `[module] …` Rust 侧模块状态（只在非 Ok 时记，避免刷盘）
- `[agents] …` Rust 侧「去处理」标记
- `[cursor] …` 收起判定时的光标与窗口矩形

### 造一个「需要你处理」来验常驻词条和「去处理」

真信号要各家 Agent 自己的钩子（还在待办），验收用环境变量注入：

```powershell
$env:ATOLL_DEMO_NEED="OpenCode:等你选模型|Muse:等你确认发布"
Start-Process .\src-tauri\target\debug\atoll.exe
```

长条上这两条会变琥珀常驻词条，Agent 页两行出现「去处理」。点一下 = 标记 + 把那个应用窗口提到前台。

### 隔着全屏应用验（CDP）

岛被全屏游戏或别的顶层窗口盖住时，屏幕像素和鼠标都够不着它。用 WebView2 的远程调试口：

```powershell
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9222"
Start-Process .\src-tauri\target\debug\atoll.exe
cd C:\path\to\Atoll

.\tools\cdp.ps1 -Expr "Atoll.invoke('atoll_rect')" -Await      # 窗口在哪、多大
.\tools\cdp.ps1 -Expr "Atoll.shell.expand(8)" -Await            # 直接展开到第 8 页（设置）
.\tools\cdp.ps1 -Shot .\shot.png -ShotW 480 -ShotH 435          # 只截 webview
```

`Atoll.shell.expand(i)` / `.collapse()` 是开发钩子，岛上没有任何地方调它。**`applySet` 没有暴露**（切主题要走设置页那颗真芯片 `[data-set=theme][data-val=ink|porcelain]`）。

一次拍完 8 页 × 2 主题（先量高度再按主题各来一遍）：

```powershell
pwsh -File .\tools\shots-all.ps1
```

### 纯界面预览（不启动 Tauri）

`dev/preview/preview.html?theme=ink&page=prefs`：用一份假桥喂固定快照，跑的是同一套 css/js（预览假数据在 `dev/preview/`，不随 `frontendDist=../ui` 打包）。
无头 Edge 出图：

```powershell
& "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe" --headless=new --disable-gpu `
  --user-data-dir=.\_edgeprofile --force-device-scale-factor=1 --window-size=480,470 `
  --virtual-time-budget=4000 --screenshot=.\shot.png `
  "file:///C:/path/to/Atoll/dev/preview/preview.html?theme=porcelain&page=prefs"
```

故障注入（验降级用）：

```powershell
$env:ATOLL_FAULT='weather'        # 第一次成功、之后失败 → 验"保留上次快照"
$env:ATOLL_FAULT='weather-hard'   # 一次都不成功      → 验"降级卡片"
```

## 待办（按方案 §11 往下推）

1. ~~`icon_source`：抽应用自身 logo~~ —— 已完成（进程定位 + 商店包兜底 + 按源文件 mtime 缓存）。
2. ~~headline 点开跳到对应应用窗口~~ —— 已完成（`focus_app`，面板 Agent 行同样生效）。
3. ~~托盘图标 + 退出入口~~ —— 已完成（托盘左键显示/隐藏、右键菜单「设置…」「退出」；设置页底部也有退出）。
4. ~~`fetch` 的 800ms 硬超时~~ —— 已完成（`Module::budget()`，默认 800ms，天气 9s；超时立刻降级，不等它）。
5. ~~天气坐标的界面入口~~ —— 已完成（设置页「天气地点」8 个候选，点了立刻换坐标并刷新；精确坐标仍可改 `config.json`）。
6. Agent 的**任务级**信号还没接：现在只有进程/窗口（真的），「等你确认 / 正在跑任务」要各家 CLI 自己的钩子。仲裁器已经就位，喂候选即可。
7. 命中区还差一条：面板内 Agent 行的「跳到窗口」在应用没开窗口时只写日志（比如 Gemini 只跑了启动器），要不要顺带拉起应用还没定。
8. ~~想手打地名/坐标就没有入口了~~ —— 搜索已经用「可激活小窗」这条路走通了（`ui/search.html`），地名/坐标输入哪天要做，照同一套开窗即可。
9. 搜索只搜**名字**，不搜内容（内容检索要建全文索引，另算一份预算）；也没做「按类型筛 / 按修改时间筛」，等真用起来再说。
10. ~~`quota.json` 里现在是示例数字，谁来写这份文件~~ —— 已由 V3.4 独立额度引擎取代：Layer 1 直读各家本机原生数据，Layer 2 在设置页按需填 API Key / 连接账号，不再需要手工维护 `quota.json` 或依赖 Magpie。
11. ~~翻译只认 OpenCode Zen~~ —— 已完成：默认走本机 Magpie 网关，设置页「翻译 → 路由组」点一下换组（清单来自网关 `/v1/models`，本机 108 个）。
12. 截图「译」对图片里的**文字**认得一般（零散 OCR）。要么换成专门的 OCR，要么只给"看着像什么"的说明——还没定。

---

## V3 · 桌面常驻形态重构（0.3.0）

按《Atoll-V3综合大改方案.md》落地，核心变化如下。

### 1. 永远贴边（顶 / 左 / 右）

- 配置：`window { edge: "top"|"left"|"right", anchor: 0~1, monitor }`，位置只由后端按**显示器 WorkArea 的逻辑坐标**计算，绝不压任务栏、绝不悬空。
- 拖拽：按光标到三条边的距离 + **48px 迟滞**决定吸附边；拖到别的边松手必然贴边并落盘（`drag_atoll` 跟手 → `snap_atoll` 落盘 + 精确吸附）。
- **左 / 右竖排**：收起态是 48px 宽的圆角轨道（顶部豆包徽章 / 中部模块图标 / 底部收起键）；悬停展开成 320~360px 宽的抽屉，从贴边一侧向外水平展开（左停靠向右展、右停靠向左展），面板多高轨道就跟着长多高（上限 560）。全部由 `.atoll[data-edge]` 驱动，DOM 不变、上下分组复用 `bar.left/right`。
- 一键复位、停靠位置切换在设置页「停靠与长条」。

### 2. 悬停即看（取消钉住）

- 删除「钉住」：没有 `pinned`、没有 Alt+点、点空白不再钉住。
- 鼠标停到条目上 **180ms** 展开（「外观」里可调灵敏度：80/180/320ms），展开态切页防抖 **70ms**。
- 鼠标离开后 **1.5s** 自动合上（`ui.hover_close_ms`，设置页可选 0.8 / 1.5 / 3 秒）；合上前用系统光标坐标复核 `cursor_inside`，光标仍在岛上就不合。
- 菜单打开、截图翻译进行中暂停合上；收起键 / `Esc` 立即合上。

### 3. P0 桌面形态硬伤修复

- **Release 部署**：`#![cfg_attr(not(any(debug_assertions, feature="console")), windows_subsystem="windows")]`，双击 exe 不弹 CMD 黑窗；调试日志只在 `ATOLL_DEBUG=1` 时写。
- **任务栏零图标**：`skipTaskbar: true` + `WS_EX_TOOLWINDOW`；设置窗打开时才在任务栏出现，关闭 hide 后立刻恢复无图标。
- **单实例**：`Global\AtollSingleInstance` 互斥锁（无权限回退 `Local\`），重复启动立刻退出。
- **一键部署**：`pwsh -File tools\deploy-local.ps1`（备份旧产物 → 停旧进程 → 编译 Release → 开始菜单快捷方式指向 `target\release\atoll.exe` → 启动；编译失败自动回滚旧 exe 并重启旧版本）。

### 4. 设置页重做（独立窗口）

左侧 7 组导航 + 右侧卡片：**通用 / 外观与排版 / 停靠与长条 / 模块管理 / 天气 / 翻译与热键 / 关于**。

- 外观：全局字体（系统默认 / HarmonyOS Sans / 思源黑体 / 微软雅黑 / 等宽 / 自定义字体名）、字号 12~16、缩放 90/100/110/120%、圆角圆润/方正——**实时生效、不用重启**（字体/字号/圆角走 CSS 变量，缩放走 `set_window_zoom`，岛和设置窗都吃同一份 `appearance`）。
- 语言：简体中文 / English / 跟随系统（`ui.lang`），`core/i18n.js` 重扫 DOM，**切换即时生效**。
- 开机自启：写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `Atoll` 值（不需要管理员）。
- 全屏避让、离开延迟、悬停灵敏度、额度账号脱敏。
- 停靠与长条：三边停靠、一键复位；长条条目按左右两组勾选、上下排序。
- 模块管理：每个模块开关即时生效（停用会停后台线程）。
- 天气：城市搜索（和风 GeoAPI）、经纬度、数据源、和风凭据（开发者 ID `iss` / kid / sub / API Host）、私钥状态、测试连接、刷新。
- 翻译与热键：截图/搜索热键（保存即重新注册）、翻译通道（Magpie 网关 / OpenCode Zen）、网关地址与路由组、Zen key/模型、译文语言。

> 和风凭据里 `kid` / `sub`（项目 ID）与 `API Host` 默认留空，按需在设置页自行填写。
> 设置页开发预览：`dev/preview/preview-prefs.html?theme=ink&page=weather`（`page=` 7 组任意切，`lang=en` 看英文）。

### 5. 和风天气（Ed25519 JWT）+ Open-Meteo 兜底

- 纯 Rust `ed25519-dalek` 从 `%APPDATA%\atoll\qweather-ed25519-private.pem`（PKCS#8）读私钥签发 JWT：header `{"alg":"EdDSA","kid":kid}`、payload `{"sub":sub,"iat":now-30,"exp":now+900}`，`Authorization: Bearer <token>`，token 缓存 720 秒提前续签；私钥只在 Rust 读，不写配置、不发给界面，不经系统证书库 / Windows Hello。
- 接口：`/v7/weather/now`、`/v7/weather/24h`、`/v7/weather/7d`、`/v7/warning/now`（官方预警）、`/v7/air/now`（失败回退 `/airquality/v1/current/{lat}/{lon}`）、`/geo/v2/city/lookup`（城市搜索）。
- 缺凭据 / 失败自动回退 Open-Meteo，并在 `source` / `fallback_reason` 标注「来源=Open-Meteo 兜底…」。
- 长条与面板接入新图标码（`sun/partly/cloud/overcast/rain1..4/snow/thunder/fog/ice`），面板头部多一行 AQI。

### 6. 桌面常驻加固

- **全屏避让**：700ms 轮询前台窗口，覆盖所在显示器整屏（非 Atoll、非桌面/任务栏类）→ 自动收起岛并禁用悬停，退出全屏恢复；`ATOLL_DISABLE_FULLSCREEN=1` 可关掉（测试用）。设置页可关 `ui.fullscreen_avoid`。
- **系统深浅色**：2s 轮询 `SystemUsesLightTheme`，切换托盘图标（白环/深环）并广播 `atoll://system-theme`，主题=跟随系统时岛实时跟着变。
- **Lanczos 缩图**：`engine/resample.rs` 纯 Rust Lanczos3（预乘 alpha）——托盘 256→32、截图缩略图。
- **Agent signals 协议**：外部程序写 `%APPDATA%\atoll\signals\*.json`：`{app, state:"wait"|"run"|"err"|"idle", text, need_id, ttl}`（默认 ttl 300s，过期作废；未知 state 丢弃）；与进程/窗口读到的真实状态合并，旧 `ATOLL_DEMO_NEED` 兼容保留。

### 7. 视觉资产（V3 重制）

- 主图标：`image_gen` 生成 1024 母版 → 导出 `src-tauri/icons/`：`icon.ico`（16~256 多尺寸）、`icon-256.png`、`128x128.png`、`128x128@2x.png`、`32x32.png`；`ui/assets/app-icon.png` 512。
- 托盘：按 `atoll_logo.svg` 几何（环 r=320 线宽 92，右上 50° 缺口，豆在 -45° r=72）精确矢量绘制 **256px 白环 / 深环** → `icons/tray-white.png`（深色任务栏）/ `icons/tray-dark.png`（浅色任务栏），运行时 Lanczos 缩到 32。
- 豆包头像 512：`ui/assets/doubao-avatar.png`。
- 天气图标 11 张透明底 PNG（256px，3D 软胶玻璃质感）：`ui/assets/weather/{sunny,partly,cloudy,overcast,rain-light,rain-moderate,rain-storm,snow,thunder,fog,ice}.png`；`icons.js` 的 `I.wx` 改为 `<img class="wx-img">`，`rain3/rain4` 共用暴雨图。

### 8. 构建与验收

```powershell
# 后端（src-tauri/）
cargo test --manifest-path src-tauri\Cargo.toml          # 单测（含窗口吸附/配置/和风 JWT/信号/重采样/桥接鉴权/验签）
cargo clippy --manifest-path src-tauri\Cargo.toml --all-targets -- -D warnings

# 前端（仓库根，零外部依赖，Node 18+）
npm test                                                 # node --test "ui/tests/**/*.test.js"
npm run lint                                             # node ui/tests/static-check.mjs

pwsh -File tools\deploy-local.ps1                        # Release 编译 + 部署 + 启动（编译失败自动回滚旧版本）
pwsh -File tools\deploy-local.ps1 -DebugPort             # 带 9222 调试口启动，配合 tools\shots-all.ps1
```

CI（`.github/workflows/ci.yml`，windows-latest）依次跑：clippy `-D warnings` → cargo test → 前端 node:test → 静态检查。

- 前端预览（不启动 Tauri）：`dev/preview/preview.html?theme=ink&page=weather&edge=left|right`、`dev/preview/preview-prefs.html?theme=ink&page=appearance`。
- 实机验证清单：任务栏 0 图标、无 CMD 黑窗、重复启动被单实例拦下、日志正常、设置窗可开可关、三边停靠与悬停展开/离开自动合上。

## V3.1 整改（2026-12-22）

本轮按《Atoll-V3.1整改任务书-给执行端.md》完成阶段一/二/三代码；当前本机验收：`cargo test --offline` 168 passed / 0 failed / 2 ignored，`cargo clippy --offline --all-targets -- -D warnings` 零告警，前端 21 用例全过、静态检查通过（1 个行数软警告）。

- **贴边拖拽与统一高度**：`drag_atoll` / `snap_atoll` / `set_atoll_size` 支持临时边/锚点，拖过屏边可换边吸附；展开面板高度取所有启用模块的自然高度最大值，切页不再跳高度。
- **Agent 与桥接**：本地桥接 `POST http://127.0.0.1:17850/signal`（`/hook` 等价）与匿名 `GET /health`。**v3 起强制 token 鉴权**：启动生成 256bit token 落 `%APPDATA%\atoll\bridge.json`，写路由须带 `Authorization: Bearer <token>` / `X-Atoll-Token: <token>` / `?token=<token>`；除 health 外鉴权失败回 401，不下发任何 CORS 头。状态归一到 `thinking / run / wait_input / wait_approval / err / done / idle / compacting`（兼容 think/planning、running/busy/tool、waiting/need/ask、failed/fail、finish/finished 等别名），支持 `started_at` / `duration_ms` 耗时展示。协议与 Claude Code / OpenCode / Cursor / Codex / Antigravity 接入示例见 `docs/AGENT_BRIDGE.md`，文件通道协议见 `docs/SIGNAL_PROTOCOL.md`，命令行工具 `tools/atoll-signal.ps1`。Agent 列表补充 Claude Code / Cursor / Codex，图标使用应用自身高清 logo（JUMBO + Lanczos3 缓存）。
- **额度**：同名多账号折叠（主行取最紧 pct，`accounts[]` + `accounts_count`），`quota-history.json` 采样，面板显示每日消耗速度与预计剩余天数；≤30 天时进度条呼吸提醒。
- **中转站**：面板分「最近 / 常驻」两栏；条目支持纯文本粘贴（只写文本，不带富文本）；文件条目带拖出把手，可通过 Tauri asset 协议拖到资源管理器（拖出行为待在真机 Explorer 目测复核）。
- **截图**：选区松手后，选区下方（放不下则上方）浮出工具条：复制 / 本地 OCR 提字 / 翻译 / 置顶贴图 / 保存到 `图片\Atoll` / 关闭；贴图窗口可拖动、双击或 ✕ 关闭。
- **时钟与天气**：新增离线农历与二十四节气（Meeus 太阳黄经算法，不依赖网络），面板显示农历 / 生肖 / 节气倒计时；新增倒计时与 25/5 番茄钟，收起态长条显示剩余时间与细进度条。天气新增和风 `/v7/minutely/5m` 分钟级降水解析（`nowcast`）与顶栏最高级预警提示。**和风 401 已定位并打通**：JWT payload 缺少官方必填的 `iss`（开发者 ID，Q 开头）；已在 `QWeatherCfg.developer_id`、设置页与 JWT 签发逻辑中补齐，真机请求返回 `HTTP 200` + `"code":"200"`，App 实时数据源切回和风（官方预警 / AQI / 分钟级降水均生效）。
- **产品化**：首次启动引导窗（扫描 Coding Agent、22 个城市、停靠边、开机自启）；设置→关于新增更新源 manifest URL、检查更新 / 一键更新；更新清单带 Ed25519 签名（五字段字母序规范化载荷，签发与验签共用同一规范化逻辑，公钥经编译期 `ATOLL_RELEASE_PUBLIC_KEY` 注入，`examples/sign_manifest.rs` 生成密钥/签名，签名时强制要求 `ATOLL_SIGNING_KEY`），下载包再校验 SHA-256；`tools/build-installer.ps1` 用 Tauri CLI 产出 NSIS/MSI 并自动生成签名更新清单（正式打包须传 `-DownloadBaseUrl` 并设好 `ATOLL_RELEASE_PUBLIC_KEY` / `ATOLL_SIGNING_KEY`，或加 `-AllowUnsignedLocal` 只打本地测试包）；`tools/perf-patrol.ps1` 采样常驻内存/空闲 CPU/句柄/线程并写 `perf-baseline.jsonl` 与汇总。

已知限制（诚实记录）：24h 连续性能巡检需用 `perf-patrol.ps1 -Hours 24` 跑满一天；安装包需本机具备 Tauri CLI 与 NSIS/WiX 工具链后运行 `build-installer.ps1` 生成；更新下载/安装仅做了单测，未用真实下载地址端到端执行。
