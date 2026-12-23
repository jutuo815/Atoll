# 模块框架（§11 第 4 步）

一句话：**Rust 负责出数据，前端负责出画面，中间隔一层快照缓存。** 界面永远不直接调模块（ADR-002），所以模块卡死、超时、崩了，界面都不会卡——它只会看见一份"没更新"的快照。

## 1. 它在哪

```
src-tauri/src/
├─ engine/          框架层（不依赖任何模块）
│  ├─ module.rs      Module trait + Registry（起停线程、资源登记、手动刷新）
│  ├─ snapshot.rs    Snapshot / Store（快照缓存，失败保留上次好数据）
│  ├─ config.rs     配置（%APPDATA%\atoll\config.json）
│  ├─ secret.rs     凭据密封（DPAPI；旧明文兼容）
│  ├─ update.rs     版本检查 + 清单 Ed25519 验签
│  └─ clock.rs      本地时间（不引 chrono，走 GetLocalTime + civil 算法）
│     另有 almanac / health / hotkey / icon / ocr / pinyin / resample / shot /
│     paths / window_pos / activate / headline 等引擎内聚模块
├─ host/            Tauri 命令与窗口装配（main.rs 已瘦身为装配入口，按域拆分）
│  ├─ mod.rs / win.rs / prefs.rs / agents.rs / clip.rs / quota.rs /
│  ├─ search.rs / stash.rs / weather.rs / update.rs / system.rs /
│  ├─ hotkeys.rs / onboarding.rs
└─ modules/         轮询模块（每个目录/文件是一个模块）
   ├─ mod.rs         总装：加模块只改这里一行
   ├─ calendar.rs    万年历（真数据）
   ├─ agents/       Agent 状态：状态解析 / 会话快照 / 信号文件通道
   ├─ quota/        额度引擎（local 本机采集 / remote 官方接口 / accounts 账号存储）
   ├─ weather/       天气：和风 JWT + Open-Meteo 兜底 + 解析
   ├─ search/       全盘文件名索引 + 搜索窗（open / close / query / hit）
   ├─ clipboard.rs  剪贴板中转站（条目 + 持久化 + 黑名单）
   ├─ clip.rs       剪贴板常驻条（钉住条目）
   ├─ todo.rs        占位模块（status=Todo，零线程，框架不起线程）
   └─ demo.rs        模板：抄它写新模块

ui/
├─ index.html       岛本体（长条 + 面板）
├─ prefs.html       设置窗（独立可激活窗口，复用同一套 descriptor）
├─ search.html      搜索窗（独立可激活窗口，自带 js/css，不加载 core/ns.js）
├─ js/
├─ core/
│  ├─ ns.js         命名空间 + Tauri 桥 + 小工具
│  ├─ cfg.js        配置（get_config / save_config 的唯一入口）
│  ├─ registry.js   defineModule()
│  ├─ store.js      快照仓（snapshot_all + atoll://snapshot 事件）
│  ├─ frame.js      统一卡片外壳 + 四种标准状态
│  ├─ clockbus.js   全局 1s 时钟（窗口不可见自动停）
│  ├─ theme.js      双主题
│  ├─ i18n.js       中英双语绑定与残留检查
│  └─ appearance.js 全局字体 / 字号 / 圆角 / 缩放外观
├─ shell/           岛窗外壳：bridge / bar / panel / menus / drag 等
├─ prefs/           设置窗外壳：bridge / pages-a / pages-b / control
└─ modules/         每个模块一份 descriptor
```

## 2. 加一个模块 = 5 步

以「磁盘剩余空间」为例。

**① 后端写一个文件 `src-tauri/src/modules/disk.rs`**

```rust
use serde_json::{json, Value};
use std::time::Duration;
use crate::engine::module::{Cost, Module};

pub struct Disk;

impl Module for Disk {
    fn id(&self) -> &'static str { "disk" }        // 必须和前端 id 一字不差
    fn title(&self) -> &'static str { "磁盘" }
    fn interval(&self) -> Duration { Duration::from_secs(60) }
    fn cost(&self) -> Cost { Cost::THREAD }        // 声明占资源：调度 + 取数两条常驻线程

    fn fetch(&self) -> Result<Value, String> {
        // 这里可以阻塞、可以慢，但绝不能碰界面
        Ok(json!({ "free_gb": 128, "total_gb": 512 }))
    }
}

pub fn module() -> Box<dyn Module> { Box::new(Disk) }
```

**② 后端注册：`modules/mod.rs` 加一行**

```rust
mod disk;
...
Arc::from(disk::module()),
```

**③ 前端写 `ui/js/modules/disk.js`**

```js
(function (I) {
  I.registry.defineModule({
    id: "disk",                                   // 对齐后端
    title: "磁盘",
    icon: I.icons.tray,                           // 徽章图标
    tint: "tray",                                 // 图标色 token
    render: ({ data }) => `
      <div class="row">
        <span class="name">剩余</span>
        <span class="st">${data.free_gb} GB / ${data.total_gb} GB</span>
      </div>`,
    footer: (data) => `每分钟刷新一次`,
  });
})(window.Atoll);
```

**④ 前端注册：`ui/index.html` 加一行 `<script>`**

**⑤ 重新 `cargo build`**（前端资源是编译期嵌进二进制的，改 ui 必须重新 build）

完事。翻页、徽章、量高、降级、主题、事件推送全部自动生效——`demo` 模块就是这么加的，打开它就能看到第 9 页。

## 3. 契约

### 3.1 后端 `Module` trait

| 方法 | 作用 | 默认 |
|---|---|---|
| `id()` / `title()` | 身份；id 要和前端 descriptor 一致 | 必填 |
| `interval()` | 后台刷新周期 | 60s |
| `cost()` | 声明要占的资源；`THREAD` 为调度 + 取数两条常驻线程，`NONE` 不起线程 | `THREAD` |
| `status()` | 返回 `Todo` 表示"还没接" | `Ok` |
| `fetch()` | 取数；失败就 `Err(原因)` | 必填 |
| `budget()` | 单次取数的**硬预算**：超了立刻降级、不再等它 | 800ms |
| `enabled_by_default()` | 默认是否启用 | `true` |

`fetch()` 的两种返回决定了界面长什么样：

- `Ok(json)` → `status: Ok`
- `Err("原因")` → `status: Error`，**上一次的成功数据被保留**，界面画旧数据 + 底部"数据源异常"。从没成功过 → 画降级卡片。
- 超过 `budget()`（默认 800ms）没返回 → 同样走 `Error`，错误文案写明"已放弃等待"；被放弃的那次取数在后台自然结束、结果丢弃。所以**模块里可以放心写阻塞代码，但要把自己的预算声明成真实量级**（天气 9s）。

### 3.2 快照 `Snapshot`

```json
{ "id": "weather", "status": "ok|error|todo", "data": {...},
  "updated_at": 1766300000000, "took_ms": 3, "error": null, "seq": 7 }
```

- `updated_at` 是**本地时间按 UTC 记的毫秒**，前端用 `Atoll.hhmm(ms)` 转，别走 `new Date()`（会被时区再加一次偏移）。
- `seq` 单调递增，前端可用它判断"要不要重画"。
- `data` 里的 `stub: true` → 界面右上角自动打「示例」角标。

### 3.3 前端 descriptor

| 字段 | 作用 |
|---|---|
| `id` / `title` / `icon` | 必填 |
| `render(ctx)` | 必填，返回 HTML 字符串；`ctx = { data, snap, esc, hhmm }` |
| `tint` | 徽章图标色 token：`clock / wx / quota / search / feed / tray / clip`（`tray` 是图标键/色令牌，不是模块 id；中转站模块 id 为 `clipboard`） |
| `barItem(ctx)` | **放在长条上时画什么**，返回 HTML 字符串（没有这个字段的模块上不了长条） |
| `tickBar(el, now)` | 长条条目的秒级更新，只碰 `el` 里面那点 DOM（时钟用，避免整条重画） |
| `footer(data)` | 面板底部那行说明 |
| `tick(ctx)` | 每秒回调（需要走字/大盘的模块用，别自己 setInterval） |
| `noMeasure` | `true` = 面板高度不参与"取所有模块最大"，自己在面板里滚（设置页用） |
| `onMount(root, ctx)` | DOM 落地后调用：补缩略图、绑事件这类只能在 DOM 到位后做的事。**壳在每次 `renderPanel` 后都会调它**，所以要幂等（事件只绑一次、异步结果走缓存） |
| `order` | 翻页顺序的兜底值（有后端 catalog 时以 catalog 为准） |

**硬约定**：

- `render` 会被反复调用（量高度要遍历所有模块），里面**不许做 IO、不许改窗口尺寸、不许读时间以外的外部状态**。
- 组件里**不许出现颜色字面量**，一律用 `themes.css` 的变量（§10.4 的验收项）。
- 模块只管画自己的内容，**不许自己设高度**——面板高度由框架取"所有模块最大值"（`noMeasure` 除外）。

### 3.4 长条放什么：配置驱动，不写死在 HTML 里

长条的三个位置是固定的，只有内容可配：

```
[ Agent 状态（固定最左） ][ left 列表 … ] ——弹簧—— [ right 列表 … ][ 收起 ]
```

- `config.bar.left` / `config.bar.right` 是**模块 id 数组**，顺序即显示顺序；`agents` 不进配置。
- 一个模块想上长条，就给个 `barItem()`：

```js
barItem: ({ data }) => `<span class="wx">${icon}<b>${data.temp_c}°</b></span>`,
```

- 条目本身是入口：壳把点击代理成"展开到该模块那一页"，不钉住：鼠标离开后按设定延迟自动合上，Esc / 收起键可立即收起。模块不用管点击。
- **例外：`agents`**。它一次返回**多条词条**（几个 Agent 几条，`data-agent="应用名"`），点词条是**跳到那个应用的窗口**（`focus_app`），点词条里的徽章才是展开到 Agent 列表页；点击任何条目都只切到该模块那一页，不再有钉住。
- 关掉的模块即使还在 `bar.left/right` 里也不会显示（`store.isEnabled` 先过一遍）。
- **宽度只有一套**：长条宽度 = 面板宽度（`S.w`），最窄 320、最宽 760。条目多了自动变宽；变宽立刻生效，变窄要等 1.2s 且窄过 16px（防时钟走字、温度位数变化把岛晃来晃去）。
- **回调里画多块内容时，每块宽度必须自己定死**：`agents` 是「圆徽章 20px × N（gap 2px 挨着排）+ 一条 176px 的消息槽」，消息上下翻页只换字不换宽。别让条目按文字长度自适应：翻页/换字会一路改岛宽，看起来就是一长一短地闪。

### 3.5 headline 从哪来：模块报候选，引擎仲裁

模块**不决定**谁上长条，只往 `data.headline` 里报一条已经仲裁好的结果（阶段 1 由模块内部调 `engine/headline.rs`）。

```json
"headline": { "app": "Antigravity", "letter": "A", "state": "wait",
              "text": "Antigravity 等你点头", "prio": 1, "others": 3, "icon": "data:image/png;base64,…" }
```

仲裁规则（`engine/headline.rs`，6 个单测）：

| 规则 | 实现 |
|---|---|
| 优先级 | 等你决定 1 > 出错 2 > 刚做完 3 > 正在跑 4 |
| 去重 | 同一 key（模块+实体+事件）上屏后 60s 内不许再抢；**当前正在显示的那条不参与去重**，否则会被第二优先顶掉 |
| 最短展示 | 3s 内只有严格更高优先级能插队 |
| 过期 | ttl 默认 5min；同 key 再来算"事件还在发生"，只刷新不清空 |

`others` 就是面板顶部「另有 N 条也在等你」的 N。

### 3.6 「需要你处理」与「去处理」：一条闭环

长条不再只显示一条 headline，而是**每个 Agent 一条词条**；「需要你处理」是其中一种状态，走这条路：

| 环节 | 在哪 | 说明 |
|---|---|---|
| 信号 | `agents/signal.rs::needs_now()` | 现在只有 `ATOLL_DEMO_NEED="App:文案\|App:文案"` 注入（验收用）。真钩子接进来就往同一个地方塞 |
| 行数据 | `rows[].needs_action / need_id / need_text / acked` | `need_id = "应用:文案"`，**文案变了就是新事件**，标记过旧的不会把新的吞掉 |
| 长条 | `.agb` × N + `.agn` | 一排 20×20 的**圆徽章**挨着排（`border-radius:50%`，gap 2px，里面只有应用图标，外圈=状态色；**第一格是「我自己」，不套外圈，改用 Atoll 环标，环上那颗豆的颜色就是状态**），后面跟一条消息槽：每 3.2s 上下翻一次，**文字颜色跟着这条的状态走**（琥珀=等 / 红=错 / 绿=在跑 / 灰=没开）；有待处理时**不翻页、常驻琥珀** |
| 按钮 | 行尾 `[data-go]` | 有待处理才出现。点击 → `ack_agent(app, need_id)` |
| 命令 | `host/agents.rs::ack_agent` | 先在 `agents::acked` 里标记，再 `refresh("agents")`，最后 `focus_app(app)` 把窗口提到前台；提不起来只写进返回文案，不回滚标记 |
| 之后 | 行里 `已处理` | 长条那条退回普通词条；同一件事不再喊你 |

没有信号时：所有行 `needs_action=false`，长条上一条琥珀都没有，按钮一个都不出现——**不猜**。

### 3.7 有状态的模块：自己拿着历史，`fetch` 只报"到此为止的现状"

多数模块是"每次问世界一次"（天气、Agent 扫描）。**中转站**和**全盘搜索**这类要记住历史，就得模块自己持有状态：

```rust
pub struct Clipboard { state: Mutex<State> }   // State { last_seq, items: Vec<Item> }
```

规矩只有三条：

1. **状态挂在模块结构体上**（`Mutex`，别用 `static mut`），`fetch()` 里锁住、更新、把当前全量转成 JSON 返回。框架不知道你内部怎么变，它只负责把 JSON 推给前端。
2. **别把别人的数据乱写盘**：剪贴板有密码——中转站现在会持久化到本机 `stash.db` + 文件副本，但必须带**应用黑名单**（密码管理器等跳过）和「别记我」标记过滤，并且只留在用户本机 `%APPDATA%\atoll`，不上传、不外发。
3. **自己造成的变更要自己认出来**：中转站"复制回去"也会让剪贴板序号 +1，轮询就会把这条当成新复制。写完立刻记下 `GetClipboardSequenceNumber()`，见到就跳过（`own_seq()`）——否则点一次复制面板里就多一条重复。

### 3.8 会开窗口的模块：命令必须是 `async`

截图（`clip`）要开一个铺满屏幕的框选覆盖层，这是**第二个 webview 窗口**。踩到的坑值得写进规矩：

- **建窗口的 `#[tauri::command]` 一律写 `async fn`**。同步命令跑在主线程上，而 `WebviewWindowBuilder::build()` 内部要把建窗口这件事丢回主线程（然后等它）——主线程正卡在这条命令里等 `build()` 返回，于是死锁。现象很有欺骗性：窗口对象建出来了（CDP 里能看到一个 `about:blank` target），但 `invoke` 永不返回，整个岛界面像卡住。
- **窗口用物理像素摆放**：`set_position(PhysicalPosition)` + `set_size(PhysicalSize)`，直接用 `GetSystemMetrics(SM_*VIRTUALSCREEN)` 那套值，副屏在主屏左边时原点可能是负的，别自己算逻辑坐标。
- **别把整屏截图传进 webview**：覆盖层做成真透明窗口，桌面从底下透出来，只画压暗 + 选区洞；抓图那一步在 Rust 侧做（先藏覆盖层、等 120ms、再 `BitBlt`），既省了几十兆的 data URL，也不会截到自己的压暗层。

搜索小窗（`search`）是**第三个窗口**，它多教了两件事：

- **一加窗口，就要同步 `capabilities/default.json` 的 `"windows"`**。Tauri v2 的 core 权限是按窗口 label 发的白名单，没写进去的 label 会被拒：`listen`、`set_size`、`set_position`、`show` 全不生效。现在共 8 个 label：`["atoll","search","prefs","clip","stash","clipbar","clippin","onboarding"]`（`clip` 的框选窗只做覆盖层、不需要这些权限，所以没列）。漏写时的现象是窗口能出现、但里面的事件全哑、`window.Atoll` 都不一定有。
- **关窗用 `hide()`，不用 `close()`**。搜索窗要被反复开关，`close()` 会销毁 webview、下次重建又要重新加载页面（还闪一下）。`hide()` 留着实例，重开只 `show() + set_focus()`；换了关键词就发 `atoll://search-fill` 事件让它自己换词，而不是重建。命令侧用 `app.get_webview_window("search")` 判存在。
- **通用「可激活小窗」配方**（以后地名输入、任何要打字的功能照抄）：`decorations(false) + transparent + shadow + always_on_top + skip_taskbar + visible(false)` → 摆到主屏上方居中（`primary_monitor()` 取逻辑尺寸算 x）→ `show() + set_focus()`；页面自带自己的 `invoke`（**不加载 `core/ns.js`**，它不是岛的一部分）；主题跟 `get_config().theme` 走。
- **开关状态要能被岛知道**：热键线程 → `search::open(&handle, "")`；面板入口 → 前端 `search_open({q})`，剪贴板入口先 `clip_text()` 取文字再开，取不到就把按钮文案临时改成「剪贴板里没文字」，别弹空窗。

### 3.8.1 第四个窗口：设置窗（`prefs`），以及两个 webview 怎么保持一致

设置以前是面板里的一页（模块 `prefs`，`noMeasure:true`）。搬出去的理由很硬：岛的窗口是 `WS_EX_NOACTIVATE`，永远不会是前台窗口，面板里放输入框也收不到键盘。现在它是**可激活的普通窗口**：

- 后端 `open_prefs(&AppHandle)`（`host/prefs.rs`）：已存在就 `show()+set_focus()`，不存在才 `WebviewWindowBuilder` 建；命令 `prefs_open` 是 `async fn`（同 §3.8），`prefs_close` 只 `hide()`。
- 页面 `ui/prefs.html`：**复用同一份渲染代码**——加载 `ns / icons / cfg / registry / theme / i18n / appearance` + 全部 `modules/*.js`（设置内容定义在 `modules/settings.js`，descriptor id 仍为 `prefs`）+ `js/prefs/{bridge,pages-a,pages-b,control}.js`，然后直接把 `registry.get("prefs")` 的 `render/onMount` 接到窗口里。设置页只有一份，不会和岛里跑偏。
- 它没有 `store`，`js/prefs/bridge.js` 里给了一个最小 shim（`get/isEnabled/order/refresh/reloadCatalog`），数据来自一次 `snapshot_all` + `config_path`。
- 芯片点击后的 `apply()` 只做「改配置」（`cfg.save`），不碰任何布局；布局在岛那边。
- **两边一致性靠后端广播**：`save_config` 落盘后 `emit_to("atoll", "atoll://cfg-changed")`，岛收到就 `cfg.load() → theme.apply() → renderBar() → measurePanel() →（展开态）syncSize()`。少了这一步的典型现象：设置窗里换了主题，岛纹丝不动（它手里的配置副本没变）。
- 面板因此**少一页**：`shell/bridge.js::activeModules()` 把 `prefs` 过滤掉（模块定义还留着，给设置窗用）；`tools/shots-all.ps1` 的 `$pages` 同步去掉 prefs，切主题改成「开设置窗 → 点真芯片」。

## 4. 四种标准状态（框架统一画）
| 状态 | 触发 | 画法 |
|---|---|---|
| loading | 快照还没到 | 三行骨架 |
| todo | `status = todo` | 空态 + 原因 + 排期步骤，不显示底部线 |
| error（有旧数据） | `Err` 且以前成功过 | 正常内容 + 底部：`显示 HH:MM 的快照 · 数据源异常：原因` + 重试 |
| error（无数据） | 从没成功过 | 降级卡片：警示徽章 + `取不到数据` + 原因 + 重试 |

重试按钮统一 `data-act="retry"`，由壳（`shell/panel-actions.js`）代理到 `store.refresh` / `refresh_module`。

## 5. 资源登记：怎么核对"禁用后归零"

`Registry` 启一个 `Cost::THREAD` 模块就建**两条常驻线程**（调度线程 + 取数线程），停一个就 `join` 等它真退出（睡眠分片 100ms，最多等 100ms）；refresh 临时线程上限 8。`module_catalog` 返回的是**实时存活线程数**，不是声明值：

```bash
# 在 Rust 里
cargo test disable_stops_thread_and_reports_zero
```

测试做了三件事：刷新几轮 → 断言 `threads_live == 2` → `disable()` 后断言 `== 0` → 再等两轮周期，断言 `fetch` 调用次数**不再增长**（线程真的停了，不是只是标记了）。

`Todo` 类型模块 `cost = NONE`、`interval = 0`，框架**根本不起线程**，是零开销。当前总装列表为 `calendar / agents / quota / weather / search / clipboard / clip / demo`；`todo.rs` 是占位类型，未进总装。

## 6. 故障注入（手动验降级用）

```powershell
$env:ATOLL_FAULT='weather'       # 第一次成功，之后一直失败 → 验"保留上次快照"
$env:ATOLL_FAULT='weather-hard'  # 一次都不成功         → 验"降级卡片"
src-tauri\target\debug\atoll.exe
```

故障模式下天气的刷新周期缩到 4 秒（正常是 15 分钟），不用干等。`atoll-debug.log` 里会同时有 Rust 侧（`[module]`）和前端侧（`[ui]`）的记录，时间线能对上。

## 7. 当前边界（还没做的）

- 托盘菜单、图标抽取（`icon_source`）、headline 跳窗口（`focus_app`）、`fetch` 硬超时都已完成。
- Agent 行数据来自会话快照与桥接信号；接真信号（等你确认 / 正在跑 / 完成）时在 `agents/` 取数侧替换，**仲裁和 UI 不用动**。
- 设置里能开关模块、能选天气地点（8 个固定候选）。想要手打地名/坐标得另开一个**可激活**的小窗——岛是 NOACTIVATE，输入框收不到键盘。
- Release profile 为 `panic = "unwind"`；debug 用 `catch_unwind` 兜住模块 panic，模块线程被隔离退出、不拖垮主程序——即便如此**模块里不要写会 panic 的代码**，错误一律用 `Err` 表达。

## 3.9 「我自己」那一格与健康表

Agent 区第一行固定是岛上这个助手自己（`self:true`），它只报两件读得到的事：本进程在、以及**这套岛有没有模块取不到数据**。

- 健康表在 `engine/health.rs`：`Registry::new` 先 `register(id, title)`（快照只带 id，翻成人话要标题），`Store::put` 每次落库 `note(id, ok)`；只有 `Error` 算坏，`Todo` 与「还没快照」都不算。
- 有坏模块时这一行变成待处理：红环 + 「X 取不到数据」+「去处理」按钮，`need_id` 用 `mod:<模块id>` 前缀。
- **`mod:` 前缀只跳页、不 ack**：前端把岛翻到那一页就算办完，不写「已处理」——模块恢复后这条要自己消失。用普通 ack 会把一个还在坏着的模块永久静音。

- `clip_set_text(text)`：把文字放回剪贴板（截图「译」完直接能粘）；和 `clip_copy_shot` 一样会记下自己写的序号，不当中转站里的新一条。
- 模块可以各自覆盖 `budget()`：`agents` 枚举进程+窗口要 2.5s，天气 9s，其余默认 800ms；**预算要给够**，否则自检条会把「慢」报成「取不到数据」。

## 8. quota 模块数据契约（V3.4 独立额度引擎）

模块 id 仍为 `quota`。`Quota::fetch` 返回：

```json
{
  "rows": [
    {
      "app": "OpenCode",
      "name": "OpenCode",
      "kind": "percent | stats | none",
      "pct": 72,
      "level": "" | "warn" | "bad",
      "reset": "12/24",
      "note": "…",
      "items": [ { "label": "今日 Token", "value": "12.3 万" } ],
      "source": "本地用量 | API Key | 账号连接 | 本地会话"
    }
  ],
  "active": ["OpenCode", "Antigravity"],
  "note": ""
}
```

- `rows` 严格按 `agents::active_agents()` 名单顺序，每个上岛 Agent 至多一行，不出现未上岛平台；`active` 为空时返回 `{"rows":[],"active":[],"note":""}`。
- `kind=percent`：只有拿到官方剩余百分比才用（OpenRouter 余额、Claude 5h/7d、Codex、Cursor 官方接口）；`pct` 0..100 整数，`level`：≤10 `bad`、≤25 `warn`，否则 `""`。
- `kind=stats`：本地真实用量或只有余额金额没有上限的场景，不画假进度条；`items` 为展示项。
- `kind=none`：无额度概念（豆包 / Muse 标「不计额」）或本机暂无数据，`note` 写明原因，不造假。
- 账号存 `%APPDATA%\atoll\quota-accounts.json`（不走 config.json）：`keys`（openrouter / deepseek / siliconflow / moonshot / zhipu / minimax）与 `login`（claude / chatgpt / cursor / trae / trae_cn 的 cookie 串）；凭据经 DPAPI 密封（旧明文读取兼容）；余额结果内存缓存 30 分钟，改 Key / 断开立即失效。

### 命令

| 命令 | 参数 | 说明 |
|---|---|---|
| `quota_providers` | `State` | 列出本机已装 / 上岛 Agent 及其可接入方式（Key / 登录） |
| `quota_set_key` | `provider, key` | 保存 / 空串删除 API Key；provider 仅 openrouter / deepseek / siliconflow / moonshot / zhipu / minimax |
| `quota_connect` | `app` | 打开官方登录窗（claude / chatgpt / cursor / trae / trae_cn；Codex 走 chatgpt 账号） |
| `quota_finish_connect` | `app` | 收割登录窗 cookie 落盘、关窗、刷新额度 |
| `quota_disconnect` | `provider` | 清除该 provider 的 Key 或登录会话 |
