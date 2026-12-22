# Atoll Agent Hook · OpenCode 安装（把跟踪插件放进 plugins 目录）
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-opencode.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-opencode.ps1 -Uninstall
#   ... -CheckOnly    # 只打印 OpenCode SQLite 里看到的会话状态（不装任何东西）
#
# 插件做了什么：每 1.2s 只读看一眼 ~/.local/share/opencode/opencode.db 的最新活跃会话，
# 状态变化时 POST 127.0.0.1:17850/signal（app=OpenCode）。Atoll 没开就静默跳过。
param(
  [string]$PluginsDir = (Join-Path $env:USERPROFILE ".config\opencode\plugins"),
  [switch]$Uninstall,
  [switch]$CheckOnly
)
$ErrorActionPreference = "Stop"
$src = Join-Path $PSScriptRoot "opencode-plugin.js"
$dst = Join-Path $PluginsDir "atoll-status.js"
$probe = Join-Path $PSScriptRoot "probe-opencode.mjs"

function Get-OpenCodeState {
  if (-not (Test-Path -LiteralPath $probe)) { return "缺少 $probe" }
  $out = & node $probe 2>&1
  return ($out | Out-String).Trim()
}

if ($CheckOnly) {
  Write-Host "== Atoll OpenCode 状态探针（只读）==" -ForegroundColor Cyan
  Write-Host (Get-OpenCodeState)
  exit 0
}

if ($Uninstall) {
  if (Test-Path -LiteralPath $dst) { Remove-Item -LiteralPath $dst -Force; Write-Host "已移除 $dst" } else { Write-Host "本来就没装：$dst" }
  exit 0
}

if (-not (Test-Path -LiteralPath $src)) { throw "缺少 $src" }
New-Item -ItemType Directory -Force -Path $PluginsDir | Out-Null
Copy-Item -LiteralPath $src -Destination $dst -Force
Write-Host "已安装 OpenCode 插件：$dst（重开 OpenCode 生效）"
Write-Host "当前 OpenCode 会话状态（只读）："
Write-Host (Get-OpenCodeState)
