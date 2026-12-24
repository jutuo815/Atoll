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
# -NeverFail：任何异常都 exit 0，绝不因为上报失败阻断 Agent 的 Hook（兼容旧行为）
#
# 错误语义：
#   · offline（Atoll 没在跑：连接被拒 / 不可达 / bridge.json 缺失且无 env 凭据）：
#     未加 -SkipWhenOffline 时落盘写 %APPDATA%\atoll\signals\<app>.json（文件通道兜底），退出 0。
#   · rejected（已连上但被拒/出错：401/4xx/5xx/超时/响应 ok:false）：
#     原因写 stderr；未加 -NeverFail 时以退出码 1 退出（不再无条件吞错恒 exit 0）。
param(
  [Parameter(Mandatory=$true)][string]$App,
  [Parameter(Mandatory=$true)][string]$State,
  [string]$Text = "",
  [string]$NeedId = "",
  [int]$Ttl = 300,
  [long]$StartedAt = 0,
  [long]$DurationMs = 0,
  [int]$Port = 0,
  [switch]$SkipWhenOffline,
  [switch]$NeverFail
)
$ErrorActionPreference = "Stop"
# 读取桥接凭据（%APPDATA%\atoll\bridge.json）；环境变量优先于文件。
$bridgeFile = Join-Path $env:APPDATA "atoll\bridge.json"
$bridgePort = 17850
$token = ""
if (Test-Path -LiteralPath $bridgeFile) {
  try {
    $bj = Get-Content -LiteralPath $bridgeFile -Raw | ConvertFrom-Json
    if ($bj.port) { $bridgePort = [int]$bj.port }
    if ($bj.token) { $token = [string]$bj.token }
  } catch { }
}
if ($env:ATOLL_SIGNAL_PORT) {
  $ep = 0
  if ([int]::TryParse($env:ATOLL_SIGNAL_PORT, [ref]$ep) -and $ep -ge 1 -and $ep -le 65535) { $bridgePort = $ep }
}
if ($env:ATOLL_SIGNAL_TOKEN) { $token = [string]$env:ATOLL_SIGNAL_TOKEN }
if ($Port -le 0) { $Port = [int]$bridgePort }

$status = "offline"
$reason = ""
$json = "{}"
try {
  $body = [ordered]@{ app = $App; state = $State; ttl = $Ttl }
  if ($Text) { $body.text = $Text }
  if ($NeedId) { $body.need_id = $NeedId }
  if ($StartedAt -gt 0) { $body.started_at = $StartedAt }
  if ($DurationMs -gt 0) { $body.duration_ms = $DurationMs }
  $json = $body | ConvertTo-Json -Compress -Depth 4
  $headers = @{}
  if ($token) { $headers["Authorization"] = "Bearer $token" }
  $r = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/signal" -Method Post -ContentType "application/json; charset=utf-8" -Headers $headers -Body ([System.Text.Encoding]::UTF8.GetBytes($json)) -TimeoutSec 2
  if ($r.ok) { $status = "ok" } else { $status = "rejected"; $reason = "response ok=false" }
} catch {
  $ex = $_.Exception
  $resp = $null
  # 兼容 PS 5.1（WebException.Response）与 PS 7（HttpResponseException.Response）
  if ($ex.PSObject.Properties['Response'] -and $ex.Response) { $resp = $ex.Response }
  # 不用字面量 [System.Net.Http.HttpResponseMessage]：PS 5.1 未加载该程序集时会抛 TypeNotFound。
  if (-not $resp -and $_.TargetObject -and $_.TargetObject.PSObject.Properties['StatusCode']) { $resp = $_.TargetObject }
  if ($resp) {
    $status = "rejected"; $reason = "HTTP $([int]$resp.StatusCode)"
  } elseif ($ex -is [System.Threading.Tasks.TaskCanceledException] -or ($ex.PSObject.Properties['Status'] -and [string]$ex.Status -eq "Timeout")) {
    $status = "rejected"; $reason = "timeout"
  } else {
    $status = "offline"; $reason = $ex.Message
  }
}

if ($status -eq "offline" -and -not $SkipWhenOffline) {
  # 文件通道兜底：Atoll 没在跑时落盘，由后端文件通道读取。
  $dir = Join-Path $env:APPDATA "atoll\signals"
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  $safe = ($App -replace '[^\p{L}\p{Nd}_-]', '-')
  $path = Join-Path $dir "$safe.json"
  $tmp = Join-Path $dir ".$safe.$PID.tmp"
  [System.IO.File]::WriteAllText($tmp, $json, (New-Object System.Text.UTF8Encoding($false)))
  Move-Item -LiteralPath $tmp -Destination $path -Force
}

if ($NeverFail) { exit 0 }
if ($status -eq "rejected") {
  [Console]::Error.WriteLine("[atoll-signal] 上报失败：$reason（app=$App state=$State）")
  exit 1
}
exit 0
