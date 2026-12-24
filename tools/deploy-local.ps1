# Atoll V3 本地发布部署（Windows）
#
# 做四件事：
#   1. 备份并停掉正在跑的旧 atoll（debug / release 都停）
#   2. cargo build --release（Release 版是 windows 子系统：双击 exe 不弹 CMD 黑窗）
#   3. 开始菜单快捷方式指向 target\release\atoll.exe
#   4. 启动 Release 版并报进程状态
#
# 编译失败回滚：编译前先把旧产物复制成 atoll.exe.prev；编译失败时恢复旧 exe 并重启旧版本，
# 用户手上不会面对一个已退出、又起不来的岛。编译成功后清理备份。
#
# 用法：
#   pwsh -File tools\deploy-local.ps1               # 完整：编译 → 替换 → 启动
#   pwsh -File tools\deploy-local.ps1 -NoBuild      # 跳过编译，只重启
#   pwsh -File tools\deploy-local.ps1 -NoStart      # 只编译 + 更新快捷方式
#   pwsh -File tools\deploy-local.ps1 -DebugPort    # 带 WebView2 调试口 9222 + 调试日志启动（配合 tools\cdp.ps1 / shots-all.ps1）
param(
  [switch]$NoBuild,
  [switch]$NoStart,
  [switch]$DebugPort
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root "src-tauri\Cargo.toml"
$relDir = Join-Path $root "src-tauri\target\release"
$exe = Join-Path $relDir "atoll.exe"
$bak = Join-Path $relDir "atoll.exe.prev"
$lnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Atoll.lnk"

function Stop-AtollProcess {
  Get-Process atoll -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Host ("      stop pid " + $_.Id + " (" + $_.Path + ")")
    try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch {}
  }
  Start-Sleep -Milliseconds 600
}

function Start-AtollRelease {
  if ($DebugPort) {
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
    $env:ATOLL_DEBUG = "1"
    Write-Host "      调试口 9222 已开（ATOLL_DEBUG=1）"
  }
  $p = Start-Process -FilePath $exe -WorkingDirectory $relDir -PassThru
  Start-Sleep -Milliseconds 1800
  $alive = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
  if (-not $alive) { throw "atoll.exe 启动后立刻退出了（看 %APPDATA%\atoll\atoll-debug.log）" }
  Write-Host ("      running pid " + $alive.Id + "  标题=" + $alive.MainWindowTitle + "  WS(MB)=" + [math]::Round($alive.WorkingSet64 / 1MB, 1))
}

Write-Host "== Atoll 本地部署（V3） ==" -ForegroundColor Cyan

# 1. 备份旧产物（运行中的 exe 可被共享读取复制），再停旧进程
$hadOld = Test-Path -LiteralPath $exe
if ($hadOld -and -not $NoBuild) {
  Copy-Item -LiteralPath $exe -Destination $bak -Force
}
Stop-AtollProcess

# 2. 编译（失败则回滚旧版本）
if (-not $NoBuild) {
  Write-Host "[2/4] cargo build --release ..." -ForegroundColor Cyan
  & cargo build --release --manifest-path $manifest
  if ($LASTEXITCODE -ne 0) {
    Write-Host "编译失败，回滚旧版本..." -ForegroundColor Red
    if ($hadOld -and (Test-Path -LiteralPath $bak)) {
      Copy-Item -LiteralPath $bak -Destination $exe -Force
      Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
      Start-AtollRelease
    }
    throw "cargo build --release 失败（exit $LASTEXITCODE）；已回滚旧版本。"
  }
} else {
  Write-Host "[2/4] 跳过编译（-NoBuild）" -ForegroundColor DarkGray
}
if (-not (Test-Path -LiteralPath $exe)) { throw "找不到发布产物：$exe" }
Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
$ver = (Get-Item $exe).VersionInfo.FileVersion
Write-Host ("      产物：" + $exe + "  " + [math]::Round((Get-Item $exe).Length / 1MB, 1) + " MB  v" + $ver)

Write-Host "[3/4] 开始菜单快捷方式 → release\atoll.exe" -ForegroundColor Cyan
$shell = New-Object -ComObject WScript.Shell
$sc = $shell.CreateShortcut($lnk)
$sc.TargetPath = $exe
$sc.WorkingDirectory = $relDir
$sc.IconLocation = "$exe,0"
$sc.Description = "Atoll — 永远贴边的 AI 仪表盘"
$sc.Save()
Write-Host ("      " + $lnk)

if ($NoStart) {
  Write-Host "[4/4] 不启动（-NoStart）" -ForegroundColor DarkGray
  Write-Host "完成。" -ForegroundColor Green
  exit 0
}

Write-Host "[4/4] 启动 Release 版 ..." -ForegroundColor Cyan
Start-AtollRelease
Write-Host "完成。岛应在主屏顶边正中（或上次停靠的边）。" -ForegroundColor Green
