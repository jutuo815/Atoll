# 活的环礁 · 交互与体验规范（Phase 2 交付）

> 范围：把 Phase 1「环是礁，豆是灯」视觉方向落成**可直接编码**的交互决策。
> 只约束前端（`ui/`）：不改 Rust / 不新增 IPC / 不改设计板 `live-atoll-design.html`。
> 依据代码：`ui/js/modules/assistant.js`、`ui/js/assistant.js`、`ui/js/shell/{bar,interact,panel,bridge}.js`、`ui/js/core/{store,i18n,frame}.js`、`ui/index.html`、`ui/assistant.html`、`ui/css/app/{bar-extras,rail}.css`、`ui/css/assistant.css`、`ui/tests/static-check.mjs`。
> 基线：`npm test` 59 passed；`node ui/tests/static-check.mjs` 零 error；CSP `script-src 'self'`、`style-src 'self' 'unsafe-inline'`。

---

## 0. 摘要：本次要做的 9 个决策

| # | 决策 | 影响文件 |
|---|---|---|
| D1 | 主窗 mood 改为**单一推导阶梯**（7 级优先级），`moodOverride` 删除；happy 降级为手势 `data-act="hop"` | `modules/assistant.js` |
| D2 | `err` 启用，数据源**只**取 `store.statusOf("agents")==="error"`／agents 行 `state==="err"`／`stateOf("assistant")==="error"`（1.2s 确认，立即回落） | `modules/assistant.js`、`assistant.js` |
| D3 | 主窗 `think` = `agents.summary.running ≥ 1`（安静读数，不弹云朵），4s 保持防抖 | `modules/assistant.js` |
| D4 | **bar mini 点击 = 展开抽屉面板**（与其它条目统一，删掉 `interact.js` 的 assistant 特例）；打开独立窗改由「面板 hero 按钮 / 云朵点击 / 热键」承担 | `shell/interact.js`（−3 行）、`modules/assistant.js` |
| D5 | **面板 hero 56px 变可点击按钮**（打开助手窗，附热键），并成为**唯一**启用视线跟随的档位 | `modules/assistant.js`、`css/app/atoll.css` |
| D6 | 云朵时长 = **`clamp(2600, 1600 + 110×字数, 9000)`**，hover/focus/隐藏/竖排/展开/全屏全部**暂停计时**（不丢条），队列按优先级排序、上限 3 | `modules/assistant.js` |
| D7 | 微动作**只在 `idle` 派发**（避免与 think/alert/speak/err/sleep 的同一属性动画打架），`data-act` 用**定时器**清理（不依赖 `animationend`）；`prefers-reduced-motion` 下 0 派发 + 0 pointermove 计算 | `modules/assistant.js`、`shared/atoll-mark.js` |
| D8 | bar item 改成**持久节点**（`spec.syncBar`），否则任何模块快照（clipboard 2s / agents 2.5s）都会重建 `.live-atoll.mini`，动画相位被反复重置 | `shell/bar.js`、`modules/assistant.js` |
| D9 | 新增 `ui/js/shared/atoll-mark.js`（共用模板 + mood/act 写入器）与 `ui/css/app/atoll.css`（从 bar-extras 拆出，规避 700 行上限） | 新文件 + 两个 HTML 各加 1 行 |

---

## 1. 状态推导模型

### 1.1 两处运行时（不要试图统一）

| | 主窗（`index.html` + `modules/assistant.js`） | 独立窗（`assistant.html` + `assistant.js`） |
|---|---|---|
| 可用信号 | `I.store` 的 `assistant`/`agents`/`quota`/`weather` 快照 + `cfg.ui.paused` + `I.__shell.S`（expanded/fullscreen/edge）+ 本地时钟 | 只有：`busy`（chat 在途）、语音播报窗口、请求失败、本地时钟 |
| 有无云朵 | 有（岛下气泡队列） | 无 |
| 有无 `alert` | 有（队列在播时） | 永不出 `alert` |
| 有无 `think` | `agents.summary.running ≥ 1` | `busy === true`（带 60s 兜底） |
| 有无 `err` | store 故障（见 1.3） | 用户发起的请求失败（2.6s 瞬态） |
| 定时器归属 | 模块级，禁用即拆（见 3.7） | 窗口级，随窗销毁 |

### 1.2 主窗 mood 阶梯（从高到低，第一个命中即返回）

| 级 | mood | 触发条件（全部可读，无新 IPC） | 清除 / 回落 |
|---|---|---|---|
| R1 | `sleep` | `cfg.ui.paused === true`（**硬门**：不收集队列、不派发微动作、不推进云朵，CSS `.atoll.paused` 已隐藏云朵） | `paused` 变 false → 重新推导 |
| R2 | `speak` | `speakUntil > now`（语音简报 / 到点语音提醒 / 独立窗朗读设置） | 定时器 / 5s tick 到点清零 |
| R3 | `alert` | `currentItem !== null`（云朵正在播一条队列项，项自带 `mood:"alert"`） | `finishCurrent()` 后立即重推 |
| R4 | `sleep` | 夜间：本地小时 `h >= 23 || h < 7` | 跨过 07:00 由 5s tick 重推（**夜间压制 err/think**：不因为后台 Agent 在跑就在凌晨亮绿旋转） |
| R5 | `err` | 故障信号持续 ≥ `ERR_CONFIRM_MS=1200`（见 1.3） | 信号一消失**立即**回落（宁可短闪，不要长时间挂红） |
| R6 | `think` | `agents.summary.running ≥ 1`，进入后保持 `THINK_HOLD_MS=4000`（避免 Agent 起停造成 2.5s 一次闪烁） | 保持窗口到期且 `running` 归零 → 回 `idle` |
| R7 | `idle` | 以上都不命中 | — |

实现要点：
- `deriveMood(now)` 为**纯函数**（只读快照 + 时间），返回枚举字符串；`pushMood()` 只在值变化时写 DOM（`if (m === lastMood) return;`）。
- 推导触发：① `I.store.subscribe` 中 `id ∈ {assistant, agents, quota, weather}` → `queueDerive()`（**尾沿 250ms 防抖**，合并突发事件）；② 生命周期 5s tick（兜底：跨夜/跨 07:00、`speakUntil`/`errHoldUntil` 到点）；③ `cfg.subscribe`（语言/暂停变化）。
- `flashMood(mood, ms)` 保留函数名，但语义**改为把瞬态写成阶梯输入**，不再 override：
  - `flashMood("speak", ms)` → `speakUntil = Math.max(speakUntil, now + ms)`；
  - `flashMood("err", ms)` → `errHoldUntil = now + ms`（只对独立窗瞬态用，主窗 err 全数据驱动）；
  - `flashMood("happy", ms)` → 转调 `flashGesture("hop")`（**不改色**，忽略 `ms`），这样云朵点击与待办勾选的既有调用点可零改动。
- 删除 `moodOverride` 与 `moodTimer`（被 `speakUntil` / `errHoldUntil` 取代，语义更窄、可推导）。

### 1.3 信号读取点（函数 → 字段 → 判据）

| 信号 | 读取点 | 字段 / 判据 | 用于 |
|---|---|---|---|
| 暂停 | `I.cfg.get().ui.paused` | `=== true` | R1 |
| 模块开关 | `I.store.isEnabled("assistant")` | 为 false → 整个模块早退（见 3.6） | 全 |
| Agent 故障 | `I.store.statusOf("agents") === "error"` 或 `I.store.get("agents").data.rows[]` 中 `r.state === "err"` / `r.fine_state === "err"` | 任一成立（且 `isEnabled("agents")`） | R5 `err` |
| Agent 在忙 | `I.store.get("agents").data.summary.running` | `Number(...) >= 1` | R6 `think` |
| Agent 等人 | `rows[].needs_action === true` / `r.state === "wait"` | 已有：入云朵队列（`prio 90`） | R3 `alert` |
| 助手快照故障 | `I.store.statusOf("assistant") === "error"` | 待办/记忆取数失败 | R5 `err` |
| 到期提醒 | `assistant.data.due_reminders[]`（`{id,title}`） | 已有：入队（`prio 100`） | R3 |
| 待办临期 | `assistant.data.todos[]`（`due_at`，30min 内） | 已有：入队（`prio 60`） | R3 |
| 天气预警 | `weather.data.warn[].name`（受 `cfg.weather.alert_notify !== false`） | 已有：入队（`prio 85`） | R3 |
| 短临雨雪 | `weather.data.nowcast`（`text` + `start_min ∈ [0,30]`） | 已有：入队（`prio 80`） | R3 |
| 额度低 | `quota.data.rows[]`：`r.low === true` 或 `pct <= cfg.quota.alert_percent`（仅 `cfg.quota.alert_enabled === true`） | 已有：入队（`prio 70`） | R3 |
| 夜间 | `new Date().getHours()` | `>= 23 || < 7` | R4 |

**`err` 明确不采用的候选（连同理由，避免后续又被加回来）**
- `quota.rows[].error_kind` / `freshness === "stale"` / `sanity.ok === false`：额度取数失败在代理/中转网络下极频繁，会把整条岛常年染红；且额度面板已有「取数失败 / 数值异常」徽标，职责不重叠。
- `store.statusOf("weather") === "error"`：天气是参考信息，失败不该让「助手」被判异常。
- `assistant.data.api_ready === false`：新装用户默认未配 Key，这是**配置态**不是错误（否则首次启动就红灯）。
- 云朵队列项本身：队列 → `alert`（R3），绝不驱动 `err`。

### 1.4 时长 / 阈值常量（集中定义，便于测试）

```js
const ERR_CONFIRM_MS  = 1200;   // err 确认窗口
const THINK_HOLD_MS   = 4000;   // think 保持窗口
const SPEAK_BASE_MS   = 800,  SPEAK_PER_CHAR = 210;
const SPEAK_MIN_MS    = 1800, SPEAK_MAX_MS = 12000;   // speakHold(text)
const CHAT_TIMEOUT_MS = 60000;  // 独立窗 think 兜底
const CLOUD_BASE_MS   = 1600, CLOUD_PER_CHAR = 110;
const CLOUD_MIN_MS    = 2600, CLOUD_MAX_MS = 9000;    // cloudHold(text)
const CLOUD_RESUME_MS = 800;    // 暂停恢复后的最小剩余时长
const QUEUE_MAX       = 3;
const GAP_MS          = 380;    // 既有：条与条之间静默
const ACT_GAP_MS      = 3000;   // 微动作结束后静默
const ACT_JITTER_MS   = 4000;   // 随机抖动上限
const ACT_MS = { blink: 420, gaze: 1600, tide: 3200, scan: 1600, hop: 620 };
const GAZE_CLAMP = 26;          // 视线跟随夹限（度）
```

`speakHold(text) = clamp(SPEAK_MIN_MS, SPEAK_BASE_MS + SPEAK_PER_CHAR * len, SPEAK_MAX_MS)`；
`cloudHold(text) = clamp(CLOUD_MIN_MS, CLOUD_BASE_MS + CLOUD_PER_CHAR * len, CLOUD_MAX_MS)`；
`len = Array.from(String(text || "")).length`（按码点，避免 emoji 少算）。
`notifySound.speakText()` 不返回结束时刻（见 `ui/js/shared/notify-sound.js` 182–192 行），所以语音时长只能按字数估算 —— 这也是把 speak 从「固定 4000」改成「按字数」的原因。

### 1.5 独立窗 mood 阶梯（`ui/js/assistant.js`）

| 级 | mood | 条件 | 清除 |
|---|---|---|---|
| W1 | `speak` | `speakUntil > now`（朗读按钮 / 朗读消息） | 到期（按 `speakHold(文本)`） |
| W2 | `think` | `busy === true` 且 `chatDeadline > now` | 请求 resolve/reject 或 **60s 超时** |
| W3 | `err` | `errHoldUntil > now`（发送失败 / 超时，**2.6s**） | 到期 |
| W4 | `idle` | 其余（**夜间不切 sleep**：窗口是用户主动打开的，睡觉会让人以为卡住） | — |

必改的三处（现文件 17–30 / 116–143 行）：
1. `sendChat()` 用 `Promise.race([I.invoke(...), timeout(CHAT_TIMEOUT_MS)])` 包一层；超时分支写一条助手消息（`I.t("ast.chat.timeout")`）、`flashMood("err", 2600)`、`finally` 里恢复输入与焦点。**保证 think 不会无限转**。
2. 成功分支的 `setMood("happy", 1400)` → `flashGesture("hop")`（620ms，不改色）。
3. 失败分支的 `setMood("idle")` → `flashMood("err", 2600)`（真正用上 `err`）。
4. `refresh()` 失败仍然**静默**（后台刷新不弹错、不变色）。
5. 朗读按钮：`setMood("speak", 4000)` → `speakUntil = now + speakHold(m.content)`。

### 1.6 DOM 写入契约（`ui/js/shared/atoll-mark.js` 新增，两个文档共用）

`modules/assistant.js` 里的 `liveAtollHtml` 移到 `ui/js/shared/atoll-mark.js`，`index.html` 与 `assistant.html` 都在 `modules/assistant.js` / `assistant.js` 之前加载它（`I.atoll`）。原因：`assistant.html` 目前**不加载** `modules/assistant.js`（它依赖 `I.registry`），独立窗拿不到 `I.liveAtollHtml`。

```js
I.atoll = {
  html(variant, mood, opt),      // 字符串模板（见 §7 规格），零 id / 零 defs / 零内联 script
  setMood(root, mood),           // 写 data-mood + aria-label +（mini 时）title
  act(root, name),               // 派发 data-act，返回 ms；内部定时清理；reduced-motion 时 no-op
  clearActs(root),
  label(mood), tip(mood),
};
```

写入约定（**单一事实来源**）：
- 状态只写 `data-mood`，**不再双写 `.idle/.think/…` 类**（理由见 §7）。`syncDomMood()` 里 `classList.remove("idle","happy",…)` 整体删掉。
- 手势只写 `data-act`（`blink|gaze|tide|scan|hop`），用定时器清理，`if (el.dataset.act === name) delete el.dataset.act`。
- 多实例：`root.querySelectorAll(".live-atoll")` 一次写全（主窗 = mini + hero）。
- `barItem()` / `render()` 的 html 里**已经带上** `data-mood` 与 `aria-label`（由 `atoll.html()` 生成），所以 `renderBar()` 重建节点后不会丢状态。

---

## 2. 三处载体的交互决策

### 2.1 决策表

| | bar mini（顶栏 34px） | bar mini（竖排轨道 36×32 位） | 面板 hero（56px） | 独立窗头部（38px） |
|---|---|---|---|---|
| 语义 | `role="img"` + 动态 `aria-label` | 同左 | 装饰件 `aria-hidden="true"`，包在 `<button>` 里 | `role="img"` + 动态 `aria-label` |
| 可聚焦 | 否（`tabindex` 不加） | 否 | **是**（按钮本身焦点） | 否 |
| hover | 刻度级放大 1.06（`@media (hover:hover)`）+ 视线跟随（仅 hero） | 同 mini，无放大 | 放大 1.06 + **豆跟随指针** | 无（`pointer-events:none`，别抢拖拽） |
| 点击 | `gotoModule("assistant")` → 展开面板 | 同左 | **打开助手窗口**（`assistant_open`） | 无（头部 `data-tauri-drag-region`） |
| 键盘 | 无（等价的键盘路径 = 热键 `Ctrl+Alt+A`） | 同左 | `Enter`/`Space` = 点击；`focus-visible` 焦点环 | 无 |
| `title` | `I.t("ast.tip.bar", {s})` = "环礁助手 · 待命中 · 点击展开面板" | 同左 | `I.t("ast.open.title")` | — |
| `aria-label` | `I.t("ast.label." + mood)` = "环礁：待命" | 同左 | 按钮 label = "打开环礁助手窗口" | `I.t("ast.label." + mood)` |
| 云朵 | 有 | **无**（既有 CSS：`[data-edge=left/right]` 隐藏） | — | — |

### 2.2 决策 D4：bar 点击开面板，不再直接弹独立窗

**取舍**：选「统一为面板」。
- 现状不一致：`interact.js` 174–182 行专门为 `data-item="assistant"` 拦了一条分支 → 直接 `assistant_open`；而其它的 `data-item` 全部走 `gotoModule`（同一次点击的其它条目是「展开抽屉并切页」）。同一个视觉组里两种点击后果，违反一致性（Nielsen #4）；且 assistant 模块**本来就有面板**（hero + 摘要 + 打开助手/问剪贴板/语音简报 + 待办），点击却跳过它。
- hover 已经承担「预览」：`pointerover` → `hoverTarget()` 认 `.bi[data-item]` → 展开面板到 assistant 页。所以**点击 = 把悬停预览钉住**最自然；「打开独立窗」是另一个决定，应由面板上的显式按钮承担（那里看得见热键）。
- 独立窗入口不减反增：① 面板 hero 按钮（新，见 2.3）；② 既有 `打开助手 Ctrl+Alt+A` chip；③ 云朵点击；④ 全局热键。

**最小改法（`ui/js/shell/interact.js` 第 174–182 行）**
```js
const item = base.closest("[data-item]");
if (item) {
  f.gotoModule(item.dataset.item);   // 删掉 assistant 特例，其余不变
  return;
}
```
**对 hover-expand 状态机的影响评估**：无新增状态。三种点击路径都收敛到既有 `f.gotoModule(id)`：`S.expanded===false` → `setExpanded(true,"goto …")`（`panel.js` 251–269 行）；已展开 → `renderPanel() + crossfade() + queueHeight(80)`；已在 assistant 页 → 再渲染一次（与其它条目同行为）。
**测试影响**：现有 59 条测试**没有**任何一条覆盖 `interact.js` 的 bar 点击分支（已核：`cfg.test.js` 只断言 `bar.right` 含 `assistant`，`prefs.test.js` 只列分组 id）。改动不触碰 `I.cfg` 默认值 —— **`assistant` 仍在 `bar.right` 里，位置与宽度不变**。
**可发现性补偿**（必须一起做，否则是「更一致但更难开窗」的净退步）：
1. 面板 hero 成为按钮（2.3），并在 `title` 里带热键；已有 `ast.open` chip 不动。
2. bar mini 的 `title` 写明动作："点击展开面板"（`ast.tip.bar`），并在 `aria-label` 里带状态。
3. 云朵点击仍直达独立窗（这是最常用的路径：有提醒时用户要点进去处理）。

**备选（若 team-lead 否决）**：不改 `interact.js`，则必须补齐三处：hero 按钮 + bar `title`="点击打开环礁助手窗口" + 面板 chip 文案不变；并接受「assistant 与其它条目点击后果不一致」的已知缺陷。本轮**推荐主方案**。

### 2.3 面板 hero：从装饰变成主入口（解决「hero 悬停/点击无响应」）

`render()` 里改成：
```js
const heroHtml = `<button type="button" class="ast-hero-atoll" data-open-assistant
    title="${I.esc(t("ast.open.title"))}" aria-label="${I.esc(t("ast.open.title"))}">
    ${I.atoll.html("hero", mood, { decorative: true, gaze: true })}
  </button>`;
```
- `decorative: true` → `aria-hidden="true"`：**屏幕阅读器只听按钮一次**，不会「环礁：待命」+「打开环礁助手窗口」念两遍。
- `onMount` 现在只 `root.querySelector("[data-open-assistant]")`（只绑第一个），改成 `querySelectorAll` 逐个绑（hero 按钮 + chip 都在）。
- 尺寸：按钮 `width/height:56px; border-radius:50%; padding:0; border:0; background:transparent; cursor:pointer;` 焦点环用 `:focus-visible { outline: 2px solid var(--st-idle); outline-offset: 2px; }`（56px 圆角焦点环，见 §5）。
- 面板每次重绘（html 变化）都会重建按钮与 listener → `onMount` 已保证只在新 html 时调用，无重复绑定。
- 点击后：`I.invoke("assistant_open", { seed: "" })` + `I.atoll.act(document, "hop")`（给一次 620ms 的确认手势，对应「按下就跳一下」，不依赖返回）。

### 2.4 独立窗头部（38px `.ast`）

- 变体名必须是 **`ast`**（38px），不是现在的 `hero`：`assistant.html` 第 13 行现为 `class="live-atoll hero idle"`，只靠 `assistant.css` 的 `#astMascot.live-atoll.hero { width:38px; height:38px }` 硬压回 38px（历史补丁）。改为 `class="live-atoll ast"` + `data-mood="idle"`，并**删除那条 CSS 覆盖**。
- 去掉 `#astMascot` 上的 `data-tauri-drag-region`（父级 `<header class="ast-top">` 已有），并给 `.live-atoll.ast { pointer-events:none }`：避免环礁吃掉拖拽手势。
- 语义：`role="img"` + `aria-label` 随阶梯更新；不加 `aria-live`（不打断读屏）。
- 无 hover/click（不是入口）；窗口顶栏的 `#astClose` 与标签页仍是原有 tab 序。

### 2.5 竖排轨道（`data-edge="left|right"`）

- `.bi[data-item="assistant"]` 是 36×32 图标位、云朵被既有 CSS 隐藏（`rail.css` 108–121、`bar-extras.css` 250–256）。**规则不变**（这是既有布局约束，不是缺陷）。
- 新增：竖排下**暂停云朵队列推进**（见 4.3），否则会在「看不见」的状态下把队列一条条播完并消耗冷却。
- 竖排点击 = `gotoModule("assistant")` → 抽屉在轨道旁展开，面板里有「打开助手」按钮 → 独立窗仍可达。
- 竖排里 `.la-sweep` 由 `.live-atoll.mini` 规则隐藏（既），不需要额外处理。

---

## 3. 手势与微动作调度

### 3.1 `hop`（happy 手势）的触发点（穷举，别再多）

| 位置 | 触发 | 说明 |
|---|---|---|
| 云朵点击 / Enter / Space | `flashMood("happy", 1200)` → hop | 既有调用点保留 |
| 面板待办 `[data-ast-toggle]` 点击 | `flashMood("happy", 1800)` → hop | 既有调用点保留 |
| 独立窗待办 `[data-toggle]` 勾选 | `setMood("happy", 1400)` → hop | 改为 `flashGesture("hop")` |
| 独立窗 chat 成功 | 同上 | 同上 |
| 面板 hero 按钮点击 | hop（确认反馈） | 新增 |

**删除**：主窗生命周期里 `idleTick % 6 === 0 → flashMood("happy", 1300)`（约 30s 一次的无因欢乐）。理由：happy 现在是「手势」，没有触发事件就是噪声；且它会覆盖语义色，与「色 = 系统五态」冲突。

### 3.2 微动作（`blink / gaze / tide / scan`）预算与节奏

派发前置条件（**全部**满足才发）：
1. `deriveMood() === "idle"`（`think/speak/alert/err/sleep` 一律不发 —— 原因见 3.3）；
2. `isEnabled("assistant")` 且 `!cfg.ui.paused` 且非夜间；
3. `!document.hidden`；`!(I.__shell && I.__shell.S && I.__shell.S.fullscreen)`；
4. `!reducedMotion()`（`matchMedia("(prefers-reduced-motion: reduce)").matches`）；
5. 距上一次 `hop` 结束 ≥ `ACT_GAP_MS`（手势优先，微动作让路）。

节奏与选型：
- 用**递归单定时器**（不用 `setInterval`）：`nextAt = actStart + ACT_MS[act] + ACT_GAP_MS + rand(0, ACT_JITTER_MS)`；`rand` 用 `Math.random()`（无 CSP 问题）。
- 选型序列（权重，禁止连续重复）：`blink` 0.40 / `gaze` 0.25 / `tide` 0.20 / `scan` 0.15；`scan` 每 5 次最多 1 次（34px/38px 上它只剩「豆转一圈 + 单环声纳」，太频繁会像故障）。
- 单次 ≤ 3.2s（`tide` 最长），静默 ≥ 3s（`ACT_GAP_MS`）——与设计板 §4 一致。
- 派发对象：主窗所有 `.live-atoll`（mini + hero 同拍，视觉上是「同一只环礁」）；独立窗由自己的运行时按同样规则派发，**不与主窗同步**（两个窗口、两只独立生命）。
- `gaze` 微动作与「指针视线跟随」是两件事：微动作是 `data-act="gaze"`（豆自己滑一格），跟随是 `--la-gaze` 变量（见 3.4）。

### 3.3 与状态动画的冲突矩阵（为什么只在 idle 派发）

| 状态 | `blink`(改 reef dasharray) | `gaze`(改 .la-bead transform) | `tide`(改 .la-svg/.la-pool) | `scan`(改 .la-orbit + .la-sweep) | `hop`(改 .la-svg/.la-pool/.la-bean/.la-reef) |
|---|---|---|---|---|---|
| idle | ✅ | ✅ | ✅ | ✅ | ✅ |
| think | ⚠ 抢 `la-reef`（6s 微息） | ⚠ 豆在绕环时滑 ±18° 读成抖动 | 可 | ❌ 抢 `.la-orbit` 旋转 | ✅ 覆盖 0.62s |
| speak | ⚠ 抢 reef 三拍 | ⚠ 抢豆的 scale 拍 | ⚠ 抢 pool 拍 | ❌ | ✅ |
| alert | ⚠ 抢 reef 睁大 | ⚠ 抢豆双闪 | ⚠ | ❌ | ✅（设计板要求 any mood 可见） |
| err | ⚠ 抢 reef 心跳 | ✅ | ⚠ | ❌ | ✅ |
| sleep | ⚠ 抢 reef 合眼 | ✅ | ⚠ | ❌ | ✅ |

CSS 里 `[data-act]` 规则写在 `[data-mood]` 之后（同特异性时后者胜），所以「能覆盖」但不是设计意图 —— 覆盖期间状态动画相位被打断、结束后又从 0 开始，闪烁的风险大于收益。**结论：只允许 `hop` 跨状态叠加；四个微动作仅 `idle`。**

### 3.4 指针视线跟随（只在 hero 56px 启用）

| 项 | 决策 |
|---|---|
| 作用范围 | 仅 `.live-atoll.hero.gaze`（面板页、已展开、`mood === "idle"`）；34px/38px 不启用（豆 4.8px 在 34px 上滑 ±26° ≈ 2px 位移，读成抖动而不是注视） |
| 数学 | 与设计板一致：`ang = atan2(e.clientY - cy, e.clientX - cx) * 180/π; d = ang + 45; d = ((d + 540) % 360) - 180; clamp(d, ±26)`；`el.style.setProperty("--la-gaze", d.toFixed(1) + "deg")` |
| 节流 | 单个 `requestAnimationFrame` 合并：`if (rafId) return; rafId = rAF(...)`；全局只挂 **1 个** `pointermove`（不 per-element） |
| 生命周期 | 模块 `startLifeLoop()` 时挂一次；`dispose()` 时 `removeEventListener`。handler 里先判「hero 存在 && 展开 && idle && !reducedMotion && !paused」再算（全 false 时一次函数调用就返回，成本可忽略） |
| 复位 | `pointerleave`（`#drawer`）/ `window.blur` / 面板收起 / mood 离开 idle → `--la-gaze: 0deg`（CSS `transition: transform .55s var(--ease-out)` 自然回位） |
| 降级 | `prefers-reduced-motion: reduce` → 不挂/不更新（CSS 也已把 `.la-bead` transition 关掉） |

### 3.5 多实例同步 + 「bar 重建重置动画相位」（必须修）

问题：`interact.js` 的 store 订阅末尾有
```js
if (bar.querySelector(`.bi[data-item="${id}"]`)) f.renderBar();   // 任何模块快照都会命中
```
而 `renderBar()` 直接 `I.el("bar-right").innerHTML = …`（`bar.js` 62–69 行），于是 **clipboard 每 2s、agents 每 2.5s** 都会把 `.live-atoll.mini` 整段 SVG 重新插入 → CSS 动画从 0 帧重启 → 9s 呼吸 / 3.2s 旋转 永远走不完，视觉上像静止或抽搐。

修法（按优先级）：
1. **P0｜assistant 走持久节点**（复用既有 `spec.syncBar(bi, ctx)` 先例，`agents` 已用同一机制）：
   - `bar.js`：把 `renderAgentLead()` 里的「找/建 `.bi` → 首次 `barItem()` 填 → 之后 `syncBar()`」逻辑抽成 `syncItem(seg, id)`；`renderBar()` 对 `bar-left` / `bar-right` 的每个条目用它。
   - `modules/assistant.js` 增加 `syncBar(bi, ctx)`：只调用 `I.atoll.setMood(bi, deriveMood())` 与 `bi.title = I.atoll.tip(...)`，**不写 innerHTML**（首帧已由 `barItem()` 生成）。
   - 效果：mini 的 DOM 节点在整个会话里不换，动画相位连续；高度测量不受影响（节点尺寸不变）。
2. **P1｜收窄重绘触发**：`interact.js` 那句改为「仅当 `id` 是本长条上的条目时才 `renderBar()`」——`clipboard` 快照只重绘 clipboard 相关的更大范围是浪费，这条直接把无关重绘砍掉。
3. 面板 hero：`renderPanel` 已有「html 未变不写 DOM」的判定（`panel.js` 56–62 行）→ mood 稳定时 hero 节点也被保留；只要 `render()` 里的 html 只随 mood 变化（不要塞每秒变化的时间），相位即连续。

### 3.6 停止与恢复（状态机）

| 条件 | 生命周期 tick | 微动作链 | 云朵队列 | 视线跟随 | 恢复 |
|---|---|---|---|---|---|
| `isEnabled("assistant") === false` | 清 `lifeTimer` | 取消、`clearActs` | `finishCurrent()` + 清 `showTimer/gapTimer` | 不挂/移除 | `store.subscribe` 中检测到重新启用 → `start()`（被动订阅保留，零定时器） |
| `cfg.ui.paused` | 保留 5s tick（要感知恢复） | 不发（前置条件 2） | 不收集（既有 `collectReminders` 早退）；显示中 → 暂停计时 | 不更新 | cfg 变更 → 重推 |
| 夜间（23–7） | 保留 tick | 不发 | **照常**（夜间提醒仍然要给，只是 `paused` 才拦） | 不更新（mood≠idle） | 5s tick 跨 07:00 重推 |
| `S.fullscreen`（hide 档） | 保留 tick | 不发 | **暂停计时**（bar 都被收起/窗口不可见） | 不更新 | 事件/下次 tick 恢复 |
| `document.hidden` | tick 内早退（既有） | 不发 | 暂停计时 | 不更新 | `visibilitychange` |
| 面板展开（`S.expanded`） | 保留 | 照发（hero 可见） | **暂停计时**（CSS 已隐藏云朵） | 启用 | 收起后恢复 |
| 竖排（`f.vertical()`） | 保留 | 照发（mini 可见） | **暂停计时**（CSS 已隐藏云朵） | 不适用 | 回顶边恢复 |

### 3.7 计时器 / 监听器归属与清理责任

| 句柄 | 归属 | 何时创建 | 何时清 |
|---|---|---|---|
| `lifeTimer`（5s） | `modules/assistant.js` 模块级 | `startLifeLoop()` | `stopLifeLoop()`（禁用/卸载） |
| `actChainTimer`（微动作递归） | 同上 | `idle` 且未排期时 | `stopLifeLoop()` / 离开 idle（保留也行，`idle` 判定在派发前） |
| `el._laT`（每元素 act 定时器） | `atoll-mark.js` | `I.atoll.act()` | 下一次 `act()`/`clearActs()`；回调里判 `el.dataset.act === name` |
| `speakTimer` / `errTimer`（到期重推） | `modules/assistant.js` | `flashMood()` | 再次 `flashMood()` 覆盖；`stopLifeLoop()` |
| `showTimer`（云朵倒计时） | 同上 | `pumpQueue()` | `finishCurrent()` / `stopLifeLoop()` |
| `holdTimer`（400ms 云朵暂停轮询） | 同上 | 云朵显示期间 | 同上（**只在有条目显示时存在**） |
| `gapTimer`（380ms） | 同上 | `finishCurrent()` | 到期/`stopLifeLoop()` |
| `cloudBound`（云朵上的 click/keydown/focus/pointer 监听） | 同上 | 首次 `syncCloudDom` | 元素随文档存在，**不拆**（模块禁用时用 `wrap.hidden` 早退，回调里先判 enabled） |
| `pointermove` + `rafId`（视线） | 同上 | `startLifeLoop()` | `stopLifeLoop()` |
| `mq` `change`（reduced-motion） | `atoll-mark.js` 模块级 | 首次读取时 | 常驻（单例，进程结束） |
| `cfg.subscribe` / `store.subscribe` | `modules/assistant.js` | `startLifeLoop()` 首次 | 保留（被动回调，不产生定时器）；如需彻底退出可用返回值 |
| `moodTimer` / `moodOverride` | —— | **删除** | —— |
| 独立窗 `chatDeadline` / `speakTimer` / `errTimer` | `assistant.js` 窗口级 | 请求/朗读时 | 请求结束 / 到期 / 窗口关闭 |

`stopLifeLoop()` 结束必须满足：无 `setInterval`、无 pending `setTimeout`、无 `pointermove` 监听、`.live-atoll` 上无残留 `data-act`。

---

## 4. 云朵气泡体验

### 4.1 显示时长公式（不做固定 7500ms）

```js
function cloudHold(text) {
  const n = Array.from(String(text || "")).length;
  return Math.min(CLOUD_MAX_MS, Math.max(CLOUD_MIN_MS, CLOUD_BASE_MS + CLOUD_PER_CHAR * n));
}
```

| 文案 | 字数 | 时长 |
|---|---|---|
| `提醒：喝水` | 5 | 2600ms（下限） |
| `Antigravity 正在等你处理` | 17 | 3470ms |
| `天气预警：暴雨橙色预警` | 11 | 2810ms |
| `25分钟后：给客户回电话并确认合同细节` | 21 | 3910ms |
| 70 字长预警 | 70 | 9000ms（上限） |

理由：固定 7500ms 对 6 字短句是「等它消失」的拖沓，对 60 字是「来不及读」。按 110ms/字（≈9 字/秒，中文提示语速的 2 倍，留出扫读余量）线性取值 + 上下限；不做逐条配置，不做按语言切换系数（英文同公式，`len` 更大 → 时长自然更长）。

### 4.2 排队顺序、条数、去重

- 每条候选带 `prio`，`refreshLiveState()` 入队后**按 `prio` 降序排序**（同分保持收集顺序）：
  `due:100` / `ag-wait:90` / `wx-warn:85` / `wx-nowcast:80` / `quota-low:70` / `soon-todo:60`。
- 队列上限 `QUEUE_MAX = 3`（超出丢弃最低分，等到前 3 条播完再重新收集；`seenUntil` 冷却仍在「真正显示时」才写入 —— 现有 `pumpQueue` 里的 `seenUntil.set` 位置正确，保留）。
- 冷却沿用现值，不做微调：due/agent 15min、wx-warn 2h、nowcast 45min、quota 60min、soon-todo 35min。
- 条间静默 `GAP_MS = 380`（既有）。

### 4.3 暂停（看不见就不许计时）

统一谓词 `cloudHeld()`：
```
hoverHold || focusHold || document.hidden || f.vertical() || S.expanded || S.fullscreen
```
- 显示期间开一个 400ms 的 `holdTimer` 轮询 `cloudHeld()`：进入 held → 记 `remain = deadline - now` 并停表；退出 held → `deadline = now + max(remain, CLOUD_RESUME_MS)`。
- 为什么轮询而不是纯事件：`S.expanded` / `S.fullscreen` / `f.vertical()` 在 shell 内部变化，没有对外事件可订阅；400ms 轮询只在「有条目显示时」存在，比新增 shell 回调更省事、也不改 shell API。
- hover/focus 事件：`pointerenter`/`pointerleave` + `focusin`/`focusout`（后者必须，键盘用户也需要停表）。
- `pumpQueue()` 入口增加门：`if (cloudHeld()) { syncCloudDom(null)?? }` —— **不要**在这里清零；若门关闭且无 `currentItem`，直接 `return`（不取新条目）。若门在显示中关闭，走上面的暂停逻辑，**不丢条**。

### 4.4 交互与 DOM 微调

结构与事件（`index.html` 48–61 行）：
1. **`#atollCloudClose` 从 `.ac-body` 内移到 `.atoll-cloud` 内、与 `.ac-body` 同级**（`role="button"` 里嵌 `<button>` 是嵌套交互，读屏会把「关闭」算进云朵名称或让焦点顺序错乱）。CSS：`.ac-close { position:absolute; right:6px; top:50%; transform:translateY(-50%); }`、`.ac-body { padding-right:30px; }`。既有的 `box.addEventListener("click", …closest("#atollCloudClose")…)` 判定不变（冒泡仍在 `.atoll-cloud` 内）。
2. `.atoll-cloud` 保持 `role="button" tabindex="0"`，**去掉 `title`**（改用 `aria-label` 或依赖内容）→ 实际上保留 `title` 作鼠标提示也行，但要 i18n：`data-i18n-title="ast.cloud.hint"`（zh「打开环礁助手」）。
3. 键盘：`keydown` 在 `.atoll-cloud` 上：`Enter`/`Space` → 与点击同（`hop` + `finishCurrent()` + `assistant_open`，`preventDefault` 防空格滚动）；`Escape` → 仅关闭本条（`finishCurrent()`，`stopPropagation()`，不触发 shell 的 Esc 收起）。
4. 关闭按钮：`aria-label` 走 i18n `ast.cloud.close`（现为硬编码中文「关闭」），`title` 同；`focus-visible` 光环见 §5；点击后**焦点回到 `.atoll-cloud-wrap` 外层**（`document.activeElement.blur()` 或焦点交给 `#panel`），不要留在已隐藏的节点里。
5. 焦点环：`.atoll-cloud:focus-visible { outline: 2px solid var(--st-wait); outline-offset: 2px; }`；`.ac-close:focus-visible { outline: 2px solid var(--st-wait); outline-offset: 1px; }`（App 内一致：不使用浏览器默认蓝）。
6. 队列 > 1 时（**唯一新增视觉件**，3 个 3px 点，`aria-hidden`）：
   ```html
   <span class="ac-dots" aria-hidden="true"><i class="on"></i><i></i><i></i></span>
   ```
   `.ac-dots i { width:3px; height:3px; border-radius:50%; background: color-mix(in srgb, var(--la-st) 32%, transparent); }` / `.on { background: var(--la-st); }`；仅渲染 `min(queue.length+1, 3)` 个点、当前点 `.on`。若视觉不通过：删掉该 span 即可，其余规则不受影响；同时把队列信息补进 `title`/`aria-label`（`ast.cloud.more`）。
7. `syncCloudDom(rem)` 保持现有职责，追加：写入 `#atollCloudLive` 文本、写 `aria-label`（当队列 >1 时附「还有 N 条」）、更新 `.ac-dots`、**不**在此处碰计时器。
8. `syncSize` 联动保持现状：`sh.S.cloudVisible` 变化时调 `sh.f.syncSize()`（`cloudExtraH()` 只在 `!vertical && !windowOpen` 时计 76px，与新的暂停门天然一致）。

### 4.5 aria-live 断言级别

- 新增 `<span class="sr-only" id="atollCloudLive" role="status" aria-live="polite" aria-atomic="true"></span>`（放在 `#atollCloudWrap` 内、`.atoll-cloud` 外）。`sr-only` 需在 `app/atoll.css` 定义（1 条规则，项目内目前没有 `.sr-only`，需新增）。
- 写文本的时机：`pumpQueue()` 显示新条目时写入 `rem.text`（+ 队列 >1 时 `I.t("ast.cloud.more",{n})`）；`finishCurrent()` 时清空。
- 断言级别：**polite**（`assertive` 会打断用户正在听的内容；提醒不紧急到打断）。
- `wrap.hidden` 时 live region 不可读，天然静默；不得为了播报而把 wrap 打开。
- 状态（mood）变化**不进 live region**：`.live-atoll` 的 `aria-label` 只随焦点/读屏遍历时读一次，不做 live，避免 5s 一次的噪声（Nielsen 极简 + 克制）。

### 4.6 隐藏规则是否调整

**不调整**，保留既有 4 条隐藏（`[hidden]`、`[data-mode="busy"]`、`[data-edge="left|right"]`、`.paused`）。它们与 4.3 的暂停门一一对应，语义一致：**「显示不出来」= 「不许消耗队列」**。

---

## 5. 无障碍与降级清单

### 5.1 语义与角色

| 元素 | 属性 |
|---|---|
| `.live-atoll.mini` / `.live-atoll.ast` | `role="img" aria-label="环礁：{状态}"`；内部 `svg aria-hidden="true" focusable="false"`；`.la-pool/.la-ripple` `aria-hidden="true"`；**无 tabindex** |
| `.live-atoll.hero` | `aria-hidden="true"`（装饰），外层 `<button type="button" class="ast-hero-atoll" aria-label="打开环礁助手窗口">` |
| `.atoll-cloud` | `role="button" tabindex="0"`；名称=内容文本（`.ac-txt`） |
| `.ac-close` | `<button type="button" aria-label="关闭此条提醒">`，移出 `.ac-body` |
| `#atollCloudLive` | `role="status" aria-live="polite" aria-atomic="true"` |
| 独立窗 header | `<header>` 不变；`#astMascot` `role="img" aria-label` |

### 5.2 键盘与焦点

- 云朵：`Enter`/`Space` 激活、`Esc` 关本条；关闭键可 Tab 到；焦点样式见 4.4。
- 面板 hero 按钮：`Enter`/`Space` 打开助手窗；`focus-visible` 圆环（2px `--st-idle` + 2px offset）。
- 面板内 `[data-ast-toggle]`（待办圈）已是 `<button>`，无需改。
- 已知遗留（本次不做，需在 PR 里写明）：**`bar` 上所有 `data-item` 条目都不是可 Tab 元素**（历史设计：贴边仪表 = 鼠标 + 热键）。本次不单独给 assistant 加 `tabindex`，否则会造出「只有它能 Tab 到」的孤立焦点站，且 `bar` 没有焦点环规范。键盘路径 = 热键 `Ctrl+Alt+A` + 托盘 + 云朵（可聚焦）。建议在 CHANGELOG 的 Known limitations 里列一条。

### 5.3 对比度

| 元素 | 事实 | 处置 |
|---|---|---|
| 状态色豆（`--st-run/wait/idle/err`）对 `--surface-0` | ink 三色 ≥ 3:1（非文本图形达标） | ✅ 不需改 |
| `sleep` 的 `--st-off`（`#525866` / `#9ca3af`）对底色 | 约 2.1:1（ink）/ 2.3:1（porcelain），**低于 3:1** | 可接受：sleep 由**几何**（合眼 350/10）+ `aria-label` + 面板文案「小憩中」共同承载，不靠色；若要达标把 sleep 的豆提到 `--t3`（留给视觉复核，非阻断） |
| 云朵正文 `--t1` on `--shell-bg` | 高对比（既有） | ✅ |
| `.ac-close` `--t2` opacity .72 | 12px 图标在 hover 才满色，静态约 4:1 | 可接受（非正文）；`focus-visible` 补光环 |
| 状态不可色盲依赖 | 每个 mood 有**独立动作**（呼吸/绕环/三拍/睁大+声纳/心跳/合眼）+ 文本 `aria-label` | ✅ |

### 5.4 `prefers-reduced-motion`

CSS（照抄设计板 §B 末段，落在 `app/atoll.css`）：
```css
@media (prefers-reduced-motion: reduce) {
  .live-atoll, .live-atoll * { animation: none !important; transition: none !important; }
  .live-atoll .la-ripple, .live-atoll .la-sweep { display: none; }
  .live-atoll[data-mood="alert"] .la-reef { stroke-dasharray: 288 72; }
  .live-atoll[data-mood="err"]   .la-reef { stroke-dasharray: 330 30; }
  .live-atoll[data-mood="sleep"] .la-reef { stroke-dasharray: 350 10; }
}
```
JS：`I.atoll.reduced()`（`matchMedia("(prefers-reduced-motion: reduce)")` 单例 + `change` 监听）为 true 时：① 微动作链**不排期**；② `I.atoll.act()` no-op（返回 0，不写 `data-act`）；③ 视线跟随不更新并把 `--la-gaze` 复位；④ **云朵计时不变**（文本阅读不受动效影响）；⑤ `hop` 也不做（reduced-motion 下「跳」= 动效）。系统设置切换时立即生效（`change` 回调清 pending act + 重排微动作）。

### 5.5 `forced-colors`

**不需要新增规则**。理由：状态由 SVG `fill/stroke`（`forced-colors` 不改写 SVG 绘制色）与文本承载；`.la-pool` 径向渐变在强制色下会消失，但豆与环仍在 → 信息不丢。唯一受影响的是云朵的 `filter: drop-shadow` 与 `inset box-shadow`（强制色下被抹掉），此时云朵仍有 `--shell-bg` 实底 + 文本，可读。可选项（非必须）：`@media (forced-colors: active) { .atoll-cloud .ac-body { border: 1px solid CanvasText; } }`。

### 5.6 屏幕阅读器重复朗读抑制

- 主窗同页存在 2 个实例（bar mini + 面板 hero）：hero 标 `aria-hidden="true"`，只有 mini 有名字 → **只念一次**。
- 独立窗只有 1 个实例，正常命名。
- `.ac-dots`、`.la-pool`、`.la-ripple`、`svg` 全 `aria-hidden`。
- 面板里的 `heroSummary` 文本（"全岛状态正常"）继续可见可读，与 mini 的 `aria-label` 是「同义不同层」（按钮提示 vs 面板正文），不构成重复播报（不会同时出现）。

---

## 6. 验收清单（可勾选）

**功能与状态**
- [ ] 主窗 mood 严格按 R1→R7 阶梯输出；`moodOverride`/`moodTimer` 已删除（全仓库 grep 为 0）。
- [ ] paused → `sleep` 且不收集队列、不派发微动作；恢复后 5s 内回到正确 mood。
- [ ] 夜间（23–7）→ `sleep`；夜间出现云朵仍能切 `alert`；夜间 `err`/`think` 不生效。
- [ ] `agents` 有 `state:"err"` 行（或 `statusOf("agents")==="error"`）持续 1.2s → `err`；数据恢复后 ≤1 次推导即回落（不挂红）。
- [ ] `agents.summary.running ≥ 1` → `think`；全部结束后保持 ≤4s 再回 `idle`。
- [ ] `happy` 不再是 mood：全仓库无 `data-mood="happy"`、无 `.happy` 类；完成待办/点云朵走 `data-act="hop"` 且颜色不变。
- [ ] 无「30s 一次自动 happy」（`idleTick % 6` 分支已删）。
- [ ] 独立窗：sendChat 成功 → hop；失败 → `err` 2.6s → `idle`；60s 无返回 → 超时错误消息 + `err` + 输入框与按钮恢复可用（`busy=false`、`astSend.disabled=false`）。
- [ ] 独立窗朗读：`speak` 时长随文本长度变化（短句 ≈1.8s，长句封顶 12s），不固定 4000。

**交互**
- [ ] 点 bar 上的环礁 → 展开抽屉并定位到 assistant 面板（与其它条目一致）；hover 仍能预览；`bar.right` 默认配置未变。
- [ ] 面板 hero 可点击 → 打开助手窗口；`Enter`/`Space` 同效；有 `focus-visible` 焦点环。
- [ ] 云朵：点击/`Enter`/`Space` → hop + 打开助手窗；`Esc` → 只关本条且不收起岛；关闭键可 Tab 到、`focus-visible` 有环；关闭后焦点不留在隐藏节点。
- [ ] 云朵时长符合公式（贴 3 个字 → 2600ms，40 字以上明显更长且 ≤9000ms）。
- [ ] 云朵 hover / focus-within / `document.hidden` / 竖排 / 面板展开 / fullscreen 时**停表**，离开后按剩余时间继续（剩余 ≥800ms）；期间**不丢条**、不提前写冷却。
- [ ] 队列 >1 条按 `prio` 先后播报（到期提醒 > Agent 等待 > 天气 > 额度 > 待办临期），最多 3 条。
- [ ] 竖排轨道下即使有队列也不会消耗（切回顶边后仍能看到该条）。
- [ ] 独立窗头部为 `.live-atoll.ast`（38px），`assistant.css` 里 `#astMascot.live-atoll.hero` 覆盖已删。

**动效与性能**
- [ ] bar mini 的 `.live-atoll` 节点长时间不被重建：连续观察 60s，`data-mood` 稳定时节点引用不变（DevTools 里选中后刷新快照不失焦）。
- [ ] 微动作只在 `idle`；间隔 ≥3s（实测 20 次采样无违反）；`scan` 占比 ≤20%；无连续两次同动作。
- [ ] 任何 act 结束后 `data-act` 都被移除；切换窗口/失焦/暂停 30s 后回来**不残留** `data-act`。
- [ ] 视线跟随只在 hero、只在展开 + idle、夹在 ±26°；指针离开/收起/失焦后 `--la-gaze` 回 `0deg`；`pointermove` 全局只有 1 个监听。
- [ ] 打开 `prefers-reduced-motion: reduce`（系统或 DevTools 模拟）：全站零 animation；`data-act` 从不写入；`--la-gaze` 不动；alert/err/sleep 缺口取静态值（288/72、330/30、350/10）；ripple/sweep 不可见。
- [ ] 模块禁用（设置里关掉环礁助手）后：`lifeTimer`、`actChainTimer`、`showTimer`、`holdTimer`、`gapTimer` 全部清零，`pointermove` 已移除，DOM 上无 `.live-atoll`（bar 不再渲染）；重新启用后 1s 内恢复。

**工程约束（不得回归）**
- [ ] `npm test` → **59 passed**（数量不减、用例不改）。
- [ ] `node ui/tests/static-check.mjs` → **0 error**；新增 warning 需在 PR 说明。
- [ ] `i18n.test.js` 的 ZH/EN 键对齐通过（新词条两侧都加，见 §8）。
- [ ] `ui/css/app/atoll.css` 内**无独立 hex 字面量**（`css/app/` 下的独立 hex 会被 static-check 直接报 error；只允许 `var(--tok, #fallback)`）。
- [ ] 单文件行数 ≤700（`modules/assistant.js`、`shared/atoll-mark.js`、`css/app/atoll.css`、`shell/bar.js` 均在限内）。
- [ ] 两个 HTML 新增 `<link>`/`<script>` 均为本地相对路径且文件真实存在（static-check 会校验）。
- [ ] 无内联 `<script>`、无 `onclick=` 属性、无 `eval`（CSP `script-src 'self'`）。
- [ ] 无外部资源（无 CDN、无远程字体、无 `assets/atoll/*.png` 引用；4 张 PNG 可删）。
- [ ] `innerHTML` 新增插值均走 `I.esc` / 无 `src`/`href` 插值（static-check 注入面审计）。
- [ ] 三主题（ink / porcelain / aurora）下：环 `--mk-ring` 清晰、豆状态色可辨、sleep 不糊、云朵在 porcelain 仍可见。

---

## 7. Phase 1 方案与现有架构的冲突 / 建议（不改设计板）

| # | 冲突 | 事实 | 建议 |
|---|---|---|---|
| C1 | 变体名 `hero` 被**两处**用：设计板 `.hero`=56px 面板 hero、`.ast`=38px 助手窗；但生产 `ui/assistant.html:13` 写的是 `class="live-atoll hero idle"`，靠 `ui/css/assistant.css:45` 的 `#astMascot.live-atoll.hero{width:38px;height:38px}` 硬改回 38px | 三档尺寸的语义被一个 ID 覆盖规则打乱 | 生产统一到设计板：助手窗改 `ast`（38px），删掉那条 ID 覆盖；`hero` 只留给面板 56px |
| C2 | 「class 与 `data-mood` 双写」 | 双写会让 `.think`（旧 CSS 残留）与 `[data-mood="think"]` 抢同一属性；Playwright/人工排查时分不清谁是真相 | **只写 `data-mood`**；`syncDomMood` 的 `classList.remove("idle","happy","think","speak","alert","sleep")` 删掉；`.happy` 类彻底废弃（happy 是 act）。设计板 §3 的 note 允许「只换标记不换语义映射」，此处正是换标记 |
| C3 | `--la-st` 的作用域 | 设计板只在 `.live-atoll` 上定义 `--la-st`，但 §八「微调 1」要求云朵描边也走 `--la-st`；`.atoll-cloud` 不是 `.live-atoll` 的子节点，会拿到未定义值 | `--la-st` **只定义在组件根**：`.live-atoll`（按 mood）与 `.atoll-cloud`（按 tone：默认 `--st-wait`、`.busy`→`--st-run`、`.idle`→`--st-idle`）；**不要**提升到 `.atoll` 根（会串色到 bar 里其它条目，且 `[data-mood]` 覆盖时出现瞬间回退） |
| C4 | `liveAtollHtml` 只在 `modules/assistant.js` 里，独立窗加载不到（`assistant.html` 不引 modules） | 设计板 §9「JS 字符串模板 `liveAtollHtml(variant,mood,act)`」默认三个窗口同一份 | 抽到 `ui/js/shared/atoll-mark.js`（`I.atoll`），两个 HTML 共用；`modules/assistant.js` 删除本地实现并保留 `I.liveAtollHtml` 兼容别名（1 行）以防外部引用 |
| C5 | 设计板 §9 说「状态切换只需写 `el.dataset.mood`」，但没说 `aria-label` / `title` 谁维护 | 只改 dataset 会让读屏停在「环礁：待命」 | 由 `I.atoll.setMood()` 一处同时写 `data-mood` + `aria-label` + `title`；`I.atoll.html()` 的内联属性保证重建后一致 |
| C6 | 设计板里的 `html.rm` 手动降级类 | 那是设计板自测用，生产不需要（靠 `@media (prefers-reduced-motion: reduce)`） | 生产**不引入** `html.rm`；若日后要「应用内降级开关」，用 `document.documentElement.dataset.rm="1"` 并复用同一组规则（预留，不做） |
| C7 | 行数上限 | `bar-extras.css` 现 485 行，设计板 §B+§C 合计约 300 行；整块替换后叠加云朵调整会顶到 700 上限 | 新建 `ui/css/app/atoll.css`（约 290 行）承载 `.live-atoll*`/`.la-*`/`.atoll-cloud*`/`.ac-*`，从 `bar-extras.css` 删掉旧段（降到约 190 行）；`index.html` 与 `assistant.html` 各加一行 `<link>`。**顺序**：`atoll.css` 放在 `bar-extras.css` 之后（`index.html` 现有顺序里 bar-extras 在 `css/quota.css` 前，插在 bar-extras 之后即可） |
| C8 | 设计板 §9「待删：4 张 PNG」 | `assistant.html:16` 有 `<img src="assets/atoll/idle.png">`、`modules/assistant.js` 有 `ATOLL_IMG` 映射 | 一并删除；`static-check` 的 HTML 引用存在性检查会提醒漏删，删文件前先删引用 |
| C9 | `err` 在设计板是「可选态」 | §3 note 说「不实现也不影响其余五态」；但本轮明确要覆盖异常 | 本轮**实现** `err`，语义限定为「相关数据源故障」（§1.3），不做「用户未配置」的红灯 |

---

## 8. i18n 新增词条（`ui/js/core/i18n.js`，ZH/EN 两侧都要加）

| key | 中文 | English | 使用处 |
|---|---|---|---|
| `ast.label.idle` | 环礁：待命 | Atoll: idle | `I.atoll.label()` |
| `ast.label.think` | 环礁：思考中 | Atoll: thinking | 同上 |
| `ast.label.speak` | 环礁：播报中 | Atoll: speaking | 同上 |
| `ast.label.alert` | 环礁：有待处理提醒 | Atoll: reminder pending | 同上 |
| `ast.label.err` | 环礁：异常 | Atoll: error | 同上 |
| `ast.label.sleep` | 环礁：小憩中 | Atoll: resting | 同上 |
| `ast.state.idle` | 待命 | idle | 短状态词（`ast.tip.bar` 的 `{s}`） |
| `ast.state.think` | 思考中 | thinking | 同上 |
| `ast.state.speak` | 播报中 | speaking | 同上 |
| `ast.state.alert` | 有待处理 | needs attention | 同上 |
| `ast.state.err` | 异常 | error | 同上 |
| `ast.state.sleep` | 小憩中 | resting | 同上 |
| `ast.tip.bar` | 环礁助手 · {s} · 点击展开面板 | Atoll Assistant · {s} · Click to open panel | `.bi[data-item=assistant]` 的 `title` |
| `ast.open.title` | 打开环礁助手窗口 | Open the Atoll Assistant window | hero 按钮 `title`/`aria-label` |
| `ast.cloud.close` | 关闭此条提醒 | Dismiss this reminder | `.ac-close` `aria-label`/`title` |
| `ast.cloud.hint` | 打开环礁助手 | Open Atoll Assistant | `.atoll-cloud` `title` |
| `ast.cloud.more` | 还有 {n} 条提醒 | {n} more reminder(s) | 队列 >1 时的 `title`/live 文本 |
| `ast.chat.timeout` | 请求超时（60 秒），已中止。 | Request timed out after 60s. | 独立窗超时消息 |
| `ast.chat.error` | 出错： | Error: | 独立窗失败消息前缀（替换硬编码「出错：」） |

注意：`i18n.test.js` 用正则核对 ZH/EN 键集完全一致 → 19 个 key 必须两侧同增同减；`I.t(key, {n: 2})` 的插值语法是 `{n}`。
（`ast.title`、`ast.open` 已存在，复用不新增。）

---

## 9. 关键实现片段（给前端工程对照，不是最终代码）

```js
/* modules/assistant.js · 状态阶梯（纯函数，便于单测） */
function deriveMood(now) {
  const ui = ((I.cfg && I.cfg.get && I.cfg.get()) || {}).ui || {};
  if (ui.paused) return "sleep";                        // R1
  if (speakUntil > now) return "speak";                 // R2
  if (currentItem) return "alert";                      // R3
  if (isNight(now)) return "sleep";                     // R4
  if (errSince && now - errSince >= ERR_CONFIRM_MS) return "err";      // R5
  if (thinkUntil > now || runningAgents() >= 1) return "think";        // R6
  return "idle";                                        // R7
}

/* err 的“慢起快落”滞回 */
function sampleErr() {
  const bad = storeError("assistant") || storeError("agents") || agentsRowErr();
  const now = Date.now();
  if (bad) { if (!errSince) errSince = now; }
  else errSince = 0;                                    // 立即回落
}
```

```js
/* shared/atoll-mark.js · 唯一写入器 */
function setMood(root, mood) {
  (root || document).querySelectorAll(".live-atoll").forEach((el) => {
    el.dataset.mood = mood;
    el.setAttribute("aria-label", label(mood));
    if (el.classList.contains("mini")) el.title = tip(mood);
  });
}
function act(root, name) {
  if (reduced()) return 0;
  const ms = ACT_MS[name] || 600;
  (root || document).querySelectorAll(".live-atoll").forEach((el) => {
    if (el._laT) clearTimeout(el._laT);
    el.dataset.act = name;
    el._laT = setTimeout(() => {
      el._laT = 0;
      if (el.dataset.act === name) delete el.dataset.act;
    }, ms);
  });
  return ms;
}
```

```html
<!-- I.atoll.html(variant, mood, opt) 输出（零 id / 零 defs / 零滤镜） -->
<span class="live-atoll mini" data-mood="idle" role="img" aria-label="环礁：待命"
      title="环礁助手 · 待命 · 点击展开面板">
  <span class="la-pool" aria-hidden="true"></span>
  <span class="la-ripple" aria-hidden="true"></span>
  <svg class="la-svg" viewBox="140 140 744 744" aria-hidden="true" focusable="false">…</svg>
</span>
<!-- decorative:true（hero）→ 去掉 role/aria-label/title，加 aria-hidden="true" -->
```

---

## 10. 未决 / 需 team-lead 确认（2 项，其余均为已定决策）

1. **D4（bar 点击 = 面板）** 若被否决，按 §2.2「备选」执行（不改 `interact.js`），并接受一致性缺陷。
2. **§4.4 第 6 条的 `.ac-dots`** 是本次唯一新增视觉件（3×3px 点）。视觉侧若认为云朵不该加任何元素，删掉该 span 并把队列信息只放进 `title`/live 文本，其余规范不变。
