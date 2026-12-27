# 安全政策

Atoll 会读取本机各 Agent 的用量与登录状态，并可在本机加密保存你填入的 API Key / 会话。我们认真对待这类问题。

## 报告漏洞

如果你发现安全问题（例如凭据泄露、越权读取、更新机制被劫持等），请**不要**公开提 issue，而是通过 GitHub 的私密漏洞报告功能联系维护者：

仓库页面 → Security → Report a vulnerability

请附上复现步骤与影响范围。我们会尽快确认并修复，修复发布后会在更新日志中致谢（除非你希望匿名）。

## 支持版本

| 版本 | 安全更新 |
|---|---|
| 0.1.x | ✅ |
| 更早版本 | ❌ |

## 设计边界（供审查参考）

- **凭据存储**：`quota-accounts.json` 与 `config.json` 中的敏感字段（API Key、带认证信息的代理 URL）均保存在 `%APPDATA%\atoll\`，经 Windows DPAPI 加密并收紧文件 DACL；导出配置时默认清空所有敏感字段（含密文导出保持 DPAPI 密封并收紧权限）。
- **本机桥接令牌**：`%APPDATA%\atoll\bridge.json` 存本机回环 256-bit 随机令牌，文件 DACL 仅允许当前用户、SYSTEM 与本地管理员组访问。
- **可选第三方凭据**：和风天气 Ed25519 私钥（`qweather-ed25519-private.pem`）仅在本机读取签发 JWT，不写入 `config.json` 也不上传。
- **无遥测**：网络请求仅限用户启用的功能与其配置的服务。提示音默认使用本地柔和提示音（零外联）；微软在线神经语音（Edge TTS）仅在用户主动开启后使用。
- 额度读取逻辑位于 `src-tauri/src/modules/quota/`，欢迎审计。
