# Atoll 状态与额度可靠性方案

> 目标：状态和额度做到极致可靠。
> 原则：**尽全力给值，给值就标可信度，给不出要说明原因并当 bug 追。**
> 「不知道」只能是兜底状态，不能是默认状态；诚实是手段，可用才是目的。

---

## 1. 先定义什么叫可靠（指标）

没有指标的「可靠」是口号。建议给自己定这几条，连续运行 7 天验收：

| 指标 | 目标 |
|---|---|
| 额度行有值率 | ≥ 95% 的时间有新鲜数据（非缓存冒充） |
| 状态误报 | < 1 次/天（豆子跳错、假「等待审批」） |
| 未知率 | 额度/状态显示「不知道」的时长占比 < 5% |
| 单适配器故障影响 | 一个 Agent 取数失败，不拖慢、不污染其他模块 |
| 凭据安全 | 永不损坏其他工具的登录态（零容忍） |

未知率和错误率同等重要：超预算 = 适配器坏了要修，不是界面灰一片还觉得诚实。

**指标埋点已提升为 P0**（`quota/metrics.rs`）：每个适配器独立记录最近成功时间 `last_success_at`、失败原因分布 `failure_reason_distribution`、unknown 累计时长 / 有值率 `value_rate_pct`、采样延迟（最近/最大/平均）；Agent 状态行提供「标为误报」一键记录（本地 JSONL `false_positives.jsonl` + 内存统计），用于 7 天验收误报率。指标随额度 fetch 顶层 `metrics` 字段下发，并进入脱敏诊断导出。

---

## 2. 数据模型：每个值带来源、时间和可信度

所有状态/额度值内部统一结构：

```rust
struct Reading<T> {
    value: T,
    source: Source,        // OfficialApi / LocalDaemon / LocalFile / Inference
    fetched_at: Instant,   // 采样时间
    confidence: Confidence // Exact / Estimated / Inferred / Stale
}
```

来源分四级，取数按级降级，前一级失败才用下一级：

1. **官方 API**（填了 Key / 连了官方账号）
2. **本地守护进程直连**（如 Antigravity 语言服务器 RetrieveUserQuotaSummary）
3. **本地文件解析**（会话文件、用量日志、state 数据库）
4. **进程/窗口推断**（只能推断运行/待命，不许推断审批）

四级全失败才允许显示「不知道」，且必须同时显示：失败原因分类 + 上次成功时间。

**增量落地方式（不做全链路重构）**：保持现有 row JSON 与前端契约不变，仅增量追加字段：

- 每个 row 新增 `reading: { source, fetched_at, confidence }`（`source`: official_api / local_daemon / local_file / inference；`confidence`: exact / estimated / inferred / stale；`fetched_at` 为 epoch ms）；
- 失败 / 缓存行追加 `last_success_at`；
- 含词元 / 费用估算的行追加 `pricing: { effective_from, effective_until, expired, estimated }`；
- 顶层追加 `metrics` 与 `oauth_renewal: { status, reminders }`。

### 界面诚实规则

- 推断级、估算级、缓存数据必须视觉降级：灰字、空心豆、标「缓存 · N 分钟前」「估算」。
- 区分「错」和「不精确」：显示「约剩 62%」而真实 58% 是估算，标出来即可；显示 62% 而实际已用完被限流，才是错误，必须靠下面的 sanity check 拦截。
- 旧数据绝不冒充新数据：过期就标过期。

---

## 3. 状态机：迟滞防抖，审批要实证

- 2.5s 轮询 + 推断必然抖动：**状态变化按时间窗口迟滞防抖**（保持现有实现，不退回「两次采样」）：运行态候选需持续 `ENTER_MS = 1500ms` 才切入，待命/退出候选需持续 `EXIT_MS = 3000ms` 才切出；高置信信号（≥80，如 Hook 实证）立即切换。宁可慢几秒，不能误报。误报三次，用户就再也不看岛了。
- 优先级：等待审批 > 出错 > 等回复 > 完成未读 > 运行中 > 待命。
- **「等待审批」必须有明确信号源**：仅原生 hook / 桥接上报的实证事件（白名单 `hook` / `bridge`）允许生成 `approval_id` 并触发岛内审批按钮；窗口标题、UIA、进程推断等推测来源即使声称 wait_approval 也只降级为普通「等你确认 / 去处理」，不生成 `approval_id`，且裁决时二次校验来源白名单。
- 岛内审批必须**二次确认**：首次点击进入待确认态（3 秒内再点一次才生效），防误触。
- 审批动作写本地审计日志 `approval-audit.jsonl`：何时、对哪个 Agent / 会话、批了什么工具与参数预览、决策（allow/deny/fallback）、信号来源、PID；请求 / 裁决 / 取消全留痕，点错可追溯。
- 状态长时间无变化且进程消失 → 自动降为待命/离线，不许僵尸状态常驻。

---

## 4. 适配器隔离与熔断

- 每个 Agent 适配器独立超时（**HTTP 保持 6s**、CLI 5s）、**适配器级并行**取数、独立熔断：连续失败 3 次退避 5 分钟一试（退避到期放行一次探测，成功即恢复；退避期内直接返回旧快照并显示「缓存 · 原因」），界面显示「取数失败 · 原因」。整体 join 上限 8s，超时适配器单独回一条「取数超时」行，不拖慢其他适配器。
- 修复串行逐行构建互相拖慢：`build_rows` 对每个 Agent 独立线程并发取数（带独立超时与独立熔断），不再一个慢适配器拖住整页。
- 失败原因分类沿用现有口径：`proxy_or_timeout / auth_expired / cloudflare_blocked / rate_limited / schema_changed / server_error / not_configured`，并给人类可读提示。
- 一个适配器卡死不能阻塞 UI 线程和其他模块：取数全异步，UI 只读快照。
- 文件组织（已完成按 Agent 拆分）：`quota/rows/{opencode,claude,codex,cursor,windsurf,kiro,trae,gemini,antigravity}.rs` 与 `quota/local/{opencode,jsonl,antigravity,cursor,windsurf,kiro,gemini,trae}.rs`，一个坏了好定位、好回滚。

---

## 5. 契约测试与样本库（长期收益最大）

额度引擎本质是逆向十几个 Agent 的本地凭据与接口，对方改格式是常态。

- 每个适配器存一份**脱敏真实响应样本**做 golden test，注明抓取时的 Agent 版本（已落地：`quota/samples/` + `manifest.json` + `README.md`，覆盖 Claude / Codex / Cursor（含旧版 `/api/usage`）/ Kiro / Gemini / agy / Windsurf / OpenRouter / DeepSeek / SiliconFlow，共 11 份样本 + 4 个宽容降级测试，见 `quota/golden_tests.rs`）。
- 对方改格式时测试先红、用户后知道；发布前跑全量样本回归。
- 解析层宽容处理：字段缺失/类型变化时降级（用旧值+异常标记），不许崩、不许给假值。
- 样本随版本积累，旧版本样本保留，防「修好新版弄坏旧版」。

---

## 6. 凭据红线：默认「写回保命」（已落地）

OAuth 自动续期写回凭据文件是最高风险点：出 bug 会损坏用户其他工具的登录态。

- 默认**写回保命**而不是只读；仅当**写后校验失败**时才降级为只读提醒（不写盘，提示用户「去原工具里刷新一下」并附原因）。
- 写回协议全部满足（`quota/remote/oauth.rs`）：
  - 只在令牌确实临近过期时触发（`needs_refresh`；Codex 的 `stale_by_age` 仅在 JWT 无 `exp` 时兜底）；
  - 同目录文件锁 `<file>.atoll.lock`（create_new 抢占，50ms × 30 次 ≈ 1.5s 超时则跳过本轮，不写盘、不降级；Drop 必删锁）；
  - 写前备份原文件字节到 `<file>.atoll.bak`；
  - 写临时文件 + `sync_all` + rename 原子覆盖（unix 尽力 fsync 父目录）；
  - 写后回读解析校验：JSON 可解析、新 token 确实落在对应位置、原顶层非 token 字段不丢失；
  - 任何一步失败（含校验失败）立即从备份回滚：校验失败→`read_only` + 提醒；写回阶段失败→`disabled` 停用该适配器续期；
  - 续期状态通过 `renewal_status()` / `renewal_reminders()` 暴露到额度顶层 `oauth_renewal`，界面显示只读/停用提醒条。
- API Key / 会话继续 DPAPI 加密存储；日志与诊断导出永不包含凭据原文。

---

## 7. 数值 Sanity Check

以下情况一律拦截，显示上次可信值 + 异常标记，不直接上屏：

- 额度为负数或超过已知上限；
- 重置时间在过去或远得离谱；
- 两次采样跳变过大且无合理解释（如剩余量瞬间涨满但未到重置点）；
- 百分比与绝对值互相矛盾。

实现（`quota/sanity.rs`）：异常值不能只 clamp 了事——标 `sanity: { ok:false, reasons:[...], kept_last_trusted }` 并**保留上次可信值**（降级为 stale 展示 + 「数值异常」徽标 + 说明）；没有历史可信值时仅对越界百分比做最小夹取并保留异常标记，绝不冒充正常值。解析器为各窗口/行增量输出 `reset_at` 用于重置时间与跳变判定。

价格表（pricing）带生效日期 `effective_from = 2026-01-01` / `effective_until = 2026-12-31`（`pricing::meta_at`）；过期自动标「估算」，并挂到含词元/费用估算的行 `pricing` 字段，不冒充精确计费。

---

## 8. 可观测性

- 本地诊断页（额度页顶部「导出诊断」）：一键导出脱敏 JSON 到 `%APPDATA%\atoll\diagnostics\atoll-diag-<ts>.json`，含每个适配器最近成功时间、失败原因分布、采样延迟、unknown 时长 / 有值率、熔断状态、OAuth 续期状态、误报记录、最近审批审计。
- 用户报 bug 时发诊断文件即可定位，不用猜、不用复现。
- 诊断数据只存本地，不上传；导出前自动脱敏（递归敏感 key 替换 + 路径 / 用户名 / 令牌 / cookie / 邮箱文本脱敏，见 `quota/diagnostics.rs`）。

---

## 9. 落地顺序

| 阶段 | 内容 | 理由 |
|---|---|---|
| P0 | 数据分级 + 界面诚实显示（§2） | 一两天见效，先止住「错值上屏」 |
| P0 | 状态迟滞（维持时间窗口径）+ 审批实证 + 二次确认 + 审计日志（§3） | 防误报，保信任 |
| P0 | 凭据默认「写回保命」（§6） | 零容忍风险 |
| P0 | 指标埋点 + 一键误报（§1、§8） | 没有指标就无法验收，提前到 P0 |
| P1 | 样本库 + golden test（§5） | 长期收益最大，抗对方改格式 |
| P1 | 适配器级并行 + 独立超时/熔断（保持 6s）+ 按 Agent 拆文件（§4） | 故障隔离 |
| P2 | Sanity check 全覆盖 + pricing 生效日期（§7） | 随手补 |
| P2 | 脱敏诊断导出（§8） | 用数据验收 7 天 |

验收标准：连续开 7 天，达到 §1 全部指标，才算「状态+额度极致可靠」达成；达不到就先修适配器，不加新 Agent、不加协作向功能。

> 协作向模块冻结属产品决策：本次不改已上线的 bridge / 审批通道结构，仅按 §3 给审批补上「实证信号白名单 + 二次确认 + 审计日志」三件套。

---

## 附：与产品定位的关系

- Atoll 的差异化是**状态 + 额度**；天气/日历/剪贴板/搜索/截图是常驻理由，不是卖点，不喧宾夺主。
- 桥接、安装、UIA、Web 桥、CLI 等协作向模块与「只展示、不派活」的定位冲突，建议冻结，等可靠性指标达标后再评估。
- 展示错了是小事，替用户批错了是大事；审批功能要么砍，要么实证信号 + 二次确认 + 审计日志三件套齐全。
