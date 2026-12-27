# 参与贡献

感谢你愿意帮 Atoll 变好。无论是报 bug、提建议还是写代码，都欢迎。

## 报 Bug

请用 issue 模板里的「Bug 报告」，并尽量附上：

- Atoll 版本、Windows 版本
- 相关 Agent 的名称与版本（如额度问题）
- 复现步骤，以及 `%APPDATA%\atoll\atoll-debug.log` 的相关片段（注意先脱敏，不要贴 API Key / 令牌）

## 提功能建议

用「功能建议」模板说明：你想解决什么问题、现在怎么凑合的、期望 Atoll 怎么做。Atoll 的定位是「只展示、不派活」的 AI 仪表盘，偏离这个定位的建议可能会被婉拒，先说声抱歉。

## 写代码

前置：Rust stable、Node 22+（仅测试与静态检查用）、WebView2 Runtime。Windows 从源码编译需安装 Visual Studio Build Tools 的「使用 C++ 的桌面开发」工作负载（提供 `cl.exe` 供 `ring` / `libsqlite3-sys` 编译）。

```powershell
cd src-tauri
cargo test --offline --all-targets
cargo clippy --offline --all-targets -- -D warnings
# 仓库根
node --test "ui/tests/**/*.test.js"
node ui/tests/static-check.mjs
```

约定：

- 前端资源在编译期嵌入二进制，改 `ui/` 后必须重新 `cargo build` 才能看到效果。
- 新增 Agent 额度/状态适配器：解析逻辑要宽容（字段缺失时降级而不是崩溃），并尽量附一份脱敏的真实响应样本做测试。
- 凭据相关改动请格外小心：只读优先，任何写回其他工具凭据文件的逻辑都要有备份与回滚，并在 PR 里说明。
- 提交前跑通上面的测试与 clippy；PR 描述写清改了什么、怎么验证的。

## 新增模块

见 [docs/MODULE.md](docs/MODULE.md)。模块应可独立开关，关闭时零开销；取数失败要显示原因，不能拖垮其他模块。
