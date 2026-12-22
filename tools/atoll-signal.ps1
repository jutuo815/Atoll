# Atoll Agent 状态上报小工具（PowerShell，Windows 自带 5.1 也能跑）
#
# 供 Coding Agent 的 Hook / 包装脚本调用，把状态实时报告给 Atoll 的本地端口：
#   pwsh -File tools\atoll-signal.ps1 -App "Claude Code" -State thinking
#   pwsh -File tools\atoll-signal.ps1 -App "Claude Code" -State done -StartedAt 1766400000000
#   pwsh -File tools/atoll-signal.ps1 -App "OpenCode" -State wait -Text "等你选模型" -SkipWhenOffline
#
# -State: thinking | run | wait | done | err | idle
#   也可以写 wait_approval / wait_input / completed / error / 运行完成（别名，后端会归一）
# -SkipWhenOffline：Atoll 没在跑时直接退出（Hook 用，不往 signals 目录堆过期文件）
# -NeverFail：任何异常都 exit 0，绝不因为上报失败阻断 Agent 的 Hook
#
# 端口不可用（Atoll 没开）时自动落盘写 %APPDATA%\atoll\signals\<app>.json；Atoll 读文件通道。
param(
  [Parameter(Mandatory=$true)][string]$App,
  [Parameter(Mandatory=$true)][string]$State,
  [string]$Text = "",
  [string]$NeedId = "",
  [int]$Ttl = 300,
  [long]$StartedAt = 0,
  [long]$DurationMs = 0,
  [int]$Port = 17850,
  [switch]$SkipWhenOffline,
  [switch]$NeverFail
)
$ErrorActionPreference = "Stop"
$ok = $false
try {
  $body = [ordered]@{ app = $App; state = $State; ttl = $Ttl }
  if ($Text) { $body.text = $Text }
  if ($NeedId) { $body.need_id = $NeedId }
  if ($StartedAt -gt 0) { $body.started_at = $StartedAt }
  if ($DurationMs -gt 0) { $body.duration_ms = $DurationMs }
  $json = $body | ConvertTo-Json -Compress -Depth 4
  try {
    $r = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/signal" -Method Post -ContentType "application/json; charset=utf-8" -Body ([System.Text.Encoding]::UTF8.GetBytes($json)) -TimeoutSec 2
    if ($r.ok) { $ok = $true }
  } catch {}
  if (-not $ok -and -not $SkipWhenOffline) {
    $dir = Join-Path $env:APPDATA "atoll\signals"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $safe = ($App -replace '[^\p{L}\p{Nd}_-]', '-')
    $path = Join-Path $dir "$safe.json"
    $tmp = Join-Path $dir ".$safe.tmp"
    [System.IO.File]::WriteAllText($tmp, $json, (New-Object System.Text.UTF8Encoding($false)))
    Move-Item -LiteralPath $tmp -Destination $path -Force
  }
} catch {}
if ($NeverFail) { exit 0 }
if ($ok) { exit 0 }
exit 0
