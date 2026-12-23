; Atoll 卸载钩子（NSIS .nsh）
;
; 挂载：tauri.conf.json → bundle.windows.nsis.installerHooks = "../tools/nsis-uninstall-hooks.nsh"
;
; 行为：
;   1. 卸载前先结束正在运行的 Atoll（托盘常驻，不结束会占用 exe / 数据文件导致残留）；
;   2. 清理开机自启项（HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Atoll，与 host/system.rs 对应）；
;   3. 询问用户是否保留个人数据（配置、截图、剪贴板中转站、加密凭据）——选「否」才删除；
;      静默卸载（/S）默认删除数据，便于批量清理。
;
; 支持的钩子宏（tauri-utils 2.x）：
;   NSIS_HOOK_PREUNINSTALL  —— 删除文件/注册表/快捷方式之前
;   NSIS_HOOK_POSTUNINSTALL —— 删除之后

!macro NSIS_HOOK_PREUNINSTALL
  ; 1) 结束 Atoll 主进程（含托盘进程与子进程）；进程不存在时 taskkill 返回非 0，忽略即可
  nsExec::ExecToLog 'taskkill /F /IM atoll.exe /T'
  Pop $0
  Sleep 600

  ; 2) 清理开机自启注册表项
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Atoll"

  ; 3) 询问是否保留个人数据
  IfSilent atoll_silent_wipe
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 \
    "是否保留 Atoll 的个人数据？$\r$\n$\r$\n包括：配置、截图、剪贴板中转站历史、已保存的凭据。$\r$\n选择「否」将彻底删除 %APPDATA%\atoll 与 WebView2 缓存。" \
    IDYES atoll_keep_data
  atoll_silent_wipe:
    RMDir /r "$APPDATA\atoll"
    RMDir /r "$LOCALAPPDATA\com.workxingyao.atoll"
    Goto atoll_pre_done
  atoll_keep_data:
    ; 保留用户数据，仅清理可能失效的 WebView2 空闲缓存
    RMDir /r "$LOCALAPPDATA\com.workxingyao.atoll\EBWebView\Default\Cache"
  atoll_pre_done:
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ClearErrors
  ; 卸载文件删完后再清理一次空壳安装痕迹（非递归，用户数据保留时这里是空操作）
  RMDir "$APPDATA\atoll"
!macroend