# Atoll 桌面实例独立部署（Windows）
#
# 把当前源码编译成 Release，并安装到独立的用户级目录（默认 %LOCALAPPDATA%\Programs\Atoll），
# 开始菜单快捷方式指向独立副本；项目里的 target\release 只作为构建产物，不再被桌面实例占用。
# 用户数据仍在 %APPDATA%\atoll，升级不丢配置 / 额度账号 / 中转站。
#
# 用法：
#   pwsh -File tools\deploy-desktop.ps1              # 编译 → 安装独立副本 → 重启
#   pwsh -File tools\deploy-desktop.ps1 -NoBuild     # 跳过编译，直接把现有 Release 产物装过去

param(
  [switch]$NoBuild,
  [switch]$NoStart,
  [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "Programs\Atoll")
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root "src-tauri\Cargo.toml"
$relExe = Join-Path $root "src-tauri\target\release\atoll.exe"
$dstExe = Join-Path $InstallDir "atoll.exe"
$lnk = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs\Atoll.lnk"

function Stop-AtollProcess {
  Get-Process atoll -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Host ("      stop pid " + $_.Id + " (" + $_.Path + ")")
    try { Stop-Process -Id $_.Id -Force -ErrorAction Stop } catch {}
  }
  Start-Sleep -Milliseconds 800
}

Write-Host "== Atoll 桌面实例独立部署 ==" -ForegroundColor Cyan

if (-not $NoBuild) {
  Write-Host "[1/4] cargo build --release（离线优先）..." -ForegroundColor Cyan
  & cargo build --release --offline --manifest-path $manifest
  if ($LASTEXITCODE -ne 0) { throw "cargo build --release 失败（exit $LASTEXITCODE）" }
} else {
  Write-Host "[1/4] 跳过编译" -ForegroundColor DarkGray
}
if (-not (Test-Path -LiteralPath $relExe)) { throw "找不到构建产物：$relExe" }

Write-Host "[2/4] 停止正在运行的 Atoll ..." -ForegroundColor Cyan
Stop-AtollProcess

Write-Host ("[3/4] 安装到 " + $InstallDir + " ...") -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
$bak = "$dstExe.prev"
if (Test-Path -LiteralPath $dstExe) { Copy-Item -LiteralPath $dstExe -Destination $bak -Force }
Copy-Item -LiteralPath $relExe -Destination $dstExe -Force

$sh = New-Object -ComObject WScript.Shell
$s = $sh.CreateShortcut($lnk)
$s.TargetPath = $dstExe
$s.WorkingDirectory = $InstallDir
$s.IconLocation = "$dstExe,0"
$s.Description = "Atoll - AI Agent 桌面仪表盘"
$s.Save()
Write-Host ("      快捷方式：" + $lnk + " -> " + $dstExe)

if ($NoStart) { Write-Host "[4/4] 跳过启动（-NoStart）"; exit 0 }

Write-Host "[4/4] 启动独立实例 ..." -ForegroundColor Cyan
$p = Start-Process -FilePath $dstExe -WorkingDirectory $InstallDir -PassThru
Start-Sleep -Milliseconds 2000
$alive = Get-Process -Id $p.Id -ErrorAction SilentlyContinue
if (-not $alive) { throw "atoll.exe 启动后立刻退出了（旧版备份保留在 $bak，请看 %APPDATA%\atoll\atoll-debug.log）" }
Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue
Write-Host ("      running pid " + $alive.Id + "  path=" + $alive.Path + "  WS(MB)=" + [math]::Round($alive.WorkingSet64 / 1MB, 1))