; Atoll 卸载钩子（NSIS .nsh）
;
; 挂载：tauri.conf.json → bundle.windows.nsis.installerHooks = "../tools/nsis-uninstall-hooks.nsh"
;
; 行为：
;   1. 仅在非升级卸载（$UpdateMode <> 1）时清理开机自启与询问个人数据；
;      不执行全局 taskkill /F /IM atoll.exe，避免误杀同名进程或强杀损坏 SQLite；
;   2. 静默卸载（/S）与被动模式（/P）默认保留个人数据，绝不静默清空；
;   3. 交互卸载弹窗显式区分 IDYES（保留）与 IDNO（删除），Esc / 关闭窗口等其余返回值
;      一律兜底保留个人数据，防止误删。
;
; 支持的钩子宏（tauri-utils 2.x）：
;   NSIS_HOOK_PREUNINSTALL  —— 删除文件/注册表/快捷方式之前
;   NSIS_HOOK_POSTUNINSTALL —— 删除之后

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ; 1) 清理开机自启注册表项
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Atoll"

    ; 2) 静默卸载（/S）或被动模式（/P）默认保留用户数据，跳过交互弹窗
    IfSilent atoll_keep_data
    ${If} $PassiveMode == 1
      Goto atoll_keep_data
    ${EndIf}

    ; 3) 交互卸载：仅当用户明确点击「否」时才删除个人数据；点击「是」或按 Esc/关闭均保留
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 \
      "是否保留 Atoll 的个人数据？$\r$\n$\r$\n包括：配置、截图、剪贴板中转站历史、已保存的凭据。$\r$\n选择「否」将彻底删除 %APPDATA%\atoll 与 WebView2 缓存。" \
      IDYES atoll_keep_data IDNO atoll_wipe_data
    Goto atoll_keep_data

    atoll_wipe_data:
      RMDir /r "$APPDATA\atoll"
      RMDir /r "$LOCALAPPDATA\com.workxingyao.atoll"
      Goto atoll_pre_done

    atoll_keep_data:
      ; 保留用户数据，仅清理可能失效的 WebView2 空闲缓存
      RMDir /r "$LOCALAPPDATA\com.workxingyao.atoll\EBWebView\Default\Cache"

    atoll_pre_done:
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ClearErrors
    ; 卸载文件删完后再清理一次空壳目录（非递归，用户数据保留时这里是空操作）
    RMDir "$APPDATA\atoll"
  ${EndIf}
!macroend