# 额度解析器脱敏响应样本库（Quota §5 P1）

本目录存放额度解析器（`src/modules/quota/`）的**脱敏响应样本**，配合 `../golden_tests.rs`
做 golden test：每个样本都能被对应 parser 真实解析，测试断言窗口、剩余比例、重置时间、
积分/余额字段、套餐与分组等关键值。

## 目录与清单

- `manifest.json`：样本登记台账，每条记录包含
  `file`（样本文件名）、`agent`（所属 Agent）、`agent_version`（版本标注）、
  `captured_at`（样本构造/采集日期）、`parser`（对应解析函数）、`notes`（结构说明）。
- `*.v1.json`：各适配器的脱敏响应样本，命名规则 `<适配器>_<格式>.v<n>.json`。

| 样本文件 | Agent / 版本 | Parser |
| --- | --- | --- |
| `claude_usage.v1.json` | Claude Code 2.x | `parse_claude_usage` |
| `codex_wham.v1.json` | codex-cli 0.5x | `parse_codex_wham_usage` |
| `cursor_usage.v1.json` | Cursor 1.x | `parse_cursor_usage` |
| `cursor_legacy_usage.v1.json` | Cursor 1.x（旧版 /api/usage） | `parse_cursor_usage` |
| `kiro_usage_limits.v1.json` | Kiro CLI 1.x | `parse_kiro_usage_limits` |
| `gemini_quota.v1.json` | Gemini CLI 1.x | `parse_gemini_quota` |
| `agy_usage.v1.json` | agy 1.x | `parse_agy_usage` |
| `windsurf_cached_plan.v1.json` | Windsurf 1.x | `parse_windsurf_cached_plan` |
| `openrouter_credits.v1.json` | OpenRouter API | `openrouter_row_for_test` |
| `deepseek_balance.v1.json` | DeepSeek API | `deepseek_row_for_test` |
| `siliconflow_user_info.v1.json` | SiliconFlow API | `siliconflow_row_for_test` |

## 脱敏规则

1. **无真实凭证**：样本中不出现任何 Bearer 令牌、Cookie、JWT、API Key、账号 ID；
   如结构里需要标识字段，一律使用占位或省略。
2. **无个人信息**：不包含真实邮箱、用户名、组织 UUID、设备标识、昵称等；金额、比例、
   词元数均为人工构造的演示值。
3. **结构保真，数值虚构**：字段名、层级、类型与官方响应保持一致（便于 parser 真实消费），
   但所有业务数值为脱敏演示值；日期使用相对当前日期的未来时间，避免重置窗口变成负值。
4. **可解析、可复核**：每份样本必须是合法 JSON，能通过对应 parser；
   golden test 中的断言值与本目录样本一一对应，改动样本时需同步更新测试。

## 版本标注约定

- `agent_version` 是**合理标注**而非严格的官方版本号：例如 `Claude Code 2.x`、
  `codex-cli 0.5x`、`Cursor 1.x`、`agy 1.x`、`Windsurf 1.x`，用于表达样本覆盖的
  代际与字段结构；样本本身为脱敏构造，不代表某个真实安装版本的抓包内容。
- 当官方接口字段发生不兼容变更时，新增 `<格式>.v2.json` 并在 `manifest.json` 登记；
  **旧版本样本保留不删**，用于回归旧结构兼容。

## 旧样本保留约定

- 旧版接口结构（如 Cursor 旧版 `/api/usage` 的请求计数字段）与新版
  （`/api/usage-summary` 的套餐分项）**并存保留**，不得为了“统一结构”删除旧样本。
- 新增适配器时，在本目录补充对应样本并登记 `manifest.json`；golden test 同步覆盖。
- 样本只描述响应结构，不携带网络请求信息；测试不发起真实 HTTP 请求。
