# Atoll Agent Hook · 公共工具（PowerShell 5.1 兼容）
#
# 被 tools/agent-hooks/atoll-hook.ps1 等脚本 dot-source 引用，不单独执行。
# 负责：把「什么时候该报什么状态」说清楚，并安全地上报到 127.0.0.1:17850/signal。
# 原则：任何失败都吞掉；Atoll 没开时静默跳过，不往 signals 目录堆过期文件。

$script:HookDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$script:AtollRoot = Split-Path -Parent (Split-Path -Parent $script:HookDir)
$script:AtollSignal = Join-Path $script:AtollRoot "tools\atoll-signal.ps1"
if ($env:ATOLL_SIGNAL_PORT) { $script:AtollPortDefault = [int]$env:ATOLL_SIGNAL_PORT } else { $script:AtollPortDefault = 17850 }

# 统一上报入口：在同一进程里直接 POST（Hook 常常 1~2 秒就要返回，再起一次 powershell 会慢到被 Claude Code 杀超时）
function Invoke-AtollSignal {
  param(
    [string]$App,
    [string]$State,
    [string]$Text = "",
    [string]$NeedId = "",
    [long]$StartedAt = 0,
    [long]$DurationMs = 0,
    [int]$Ttl = 300,
    [int]$Port = 0
  )
  if (-not $App -or -not $State) { return }
  if ($Port -le 0) { $Port = $script:AtollPortDefault }
  try {
    $body = [ordered]@{ app = $App; state = $State; ttl = $Ttl }
    if ($Text) { $body.text = $Text }
    if ($NeedId) { $body.need_id = $NeedId }
    if ($StartedAt -gt 0) { $body.started_at = $StartedAt }
    if ($DurationMs -gt 0) { $body.duration_ms = $DurationMs }
    $json = $body | ConvertTo-Json -Compress -Depth 4
    $req = [System.Net.HttpWebRequest]::Create("http://127.0.0.1:$Port/signal")
    $req.Method = "POST"
    $req.ContentType = "application/json; charset=utf-8"
    $req.Timeout = 800
    $req.ReadWriteTimeout = 800
    $req.KeepAlive = $false
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
    $req.ContentLength = $bytes.Length
    $stream = $req.GetRequestStream()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Close()
    $resp = $req.GetResponse()
    $resp.Close()
  } catch { }
}

# 读 stdin 的 Hook 输入（JSON）。读不到就返回空串；调用前 stdin 已被管道关闭，不会阻塞。
function Read-HookInput {
  param([string]$Text)
  if ($Text) { return $Text }
  try {
    $raw = [Console]::In.ReadToEnd()
    if ($raw) { return $raw }
  } catch {}
  return ""
}

function ConvertFrom-HookJson {
  param([string]$Raw)
  if (-not $Raw) { return $null }
  try {
    $obj = $Raw | ConvertFrom-Json -ErrorAction Stop
    return $obj
  } catch { return $null }
}

# 按 Hook 输入里的事件名归一成 atoll 状态：thinking / run / wait / done / err / idle
function Get-AtollStateFor {
  param([string]$Kind)
  switch ($Kind) {
    "start"    { return "thinking" }
    "thinking" { return "thinking" }
    "tool"     { return "run" }
    "wait"     { return "wait" }
    "done"     { return "done" }
    "err"      { return "err" }
    "stop"     { return "done" }
    default    { return $Kind }
  }
}

# 来源应用：允许 Hook 配置里用 ATOLL_APP 覆盖，默认取调用方传入
function Resolve-AtollApp {
  param([string]$Default)
  if ($env:ATOLL_APP) { return $env:ATOLL_APP }
  return $Default
}

# 从 Hook 输入里取「一句人话」：优先工具名，其次提示词前 60 字
function Get-AtollSnippet {
  param([string]$ToolName, [string]$Prompt)
  if ($ToolName) { return "执行工具 $ToolName" }
  if ($Prompt) { return $Prompt.Substring(0, [Math]::Min(60, $Prompt.Length)) }
  return ""
}
