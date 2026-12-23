// Atoll 卸载钩子（NSIS .nsh）
//
// 作用：卸载时清理 %APPDATA%\atoll（配置、缓存、桥接凭据、DPAPI 加密凭据、会话历史）。
//
// 挂载方式（需在 tauri.conf.json 配置，见 R1 报告「需外部联动」）：
//   bundle: {
//     windows: {
//       nsis: {
//         installerHooks: "tools/nsis-uninstall-hooks.nsh"
//       }
//     }
//   }
//
// 支持的钩子宏（tauri-utils 2.11 已确认存在）：
//   NSIS_HOOK_PREUNINSTALL  —— 删除任何文件/注册表/快捷方式之前
//   NSIS_HOOK_POSTUNINSTALL —— 文件/注册表/快捷方式删除之后
//
// 说明：本脚本不主动 KillProcess；若 Atoll 仍在运行，被占用的文件会残留，
// 建议用户先退出 Atoll 再卸载。$APPDATA 由 NSIS 按当前用户展开。

!macro NSIS_HOOK_PREUNINSTALL
  ClearErrors
  RMDir /r "$APPDATA\atoll"
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ClearErrors
  RMDir /r "$APPDATA\atoll"
!macroend
