# Atoll Agent Hook · 公共工具（PowerShell 5.1 兼容）
#
# 被 tools/agent-hooks/atoll-hook.ps1 等脚本 dot-source 引用，不单独执行。
# 负责：把「什么时候该报什么状态」说清楚，并安全地上报到 127.0.0.1:17850/signal。
#
# 错误分类（与 tools/atoll-signal.ps1 一致，文档见 docs/AGENT_BRIDGE.md）：
#   · offline（Atoll 没在跑）：TCP 连接被拒 / 目标不可达 / bridge.json 缺失且无环境变量凭据；
#     调用方静默退出 0，不往 signals 目录堆过期文件。
#   · rejected（已连上但被拒/出错）：HTTP 401/4xx/5xx、请求超时、收发失败；
#     调用方应把原因写到 stderr 并以非零退出，便于排障，不静默吞掉。

$script:HookDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$script:AtollRoot = Split-Path -Parent (Split-Path -Parent $script:HookDir)
$script:AtollSignal = Join-Path $script:AtollRoot "tools\atoll-signal.ps1"

# 读取桥接凭据（%APPDATA%\atoll\bridge.json）。
# 优先级：环境变量 ATOLL_SIGNAL_PORT / ATOLL_SIGNAL_TOKEN > bridge.json 记录值 > 默认 17850。
function Get-AtollBridge {
  $port = 17850
  $token = ""
  $bridgeFile = Join-Path $env:APPDATA "atoll\bridge.json"
  if (Test-Path -LiteralPath $bridgeFile) {
    try {
      $bj = Get-Content -LiteralPath $bridgeFile -Raw | ConvertFrom-Json
      if ($bj.port) { $port = [int]$bj.port }
      if ($bj.token) { $token = [string]$bj.token }
    } catch { }
  }
  if ($env:ATOLL_SIGNAL_PORT) {
    $ep = 0
    if ([int]::TryParse($env:ATOLL_SIGNAL_PORT, [ref]$ep) -and $ep -ge 1 -and $ep -le 65535) { $port = $ep }
  }
  if ($env:ATOLL_SIGNAL_TOKEN) { $token = [string]$env:ATOLL_SIGNAL_TOKEN }
  return @{ Port = $port; Token = $token }
}

# 统一上报入口：在同一进程里直接 POST（Hook 常常 1~2 秒就要返回，再起一次 powershell 会慢到被 Claude Code 杀超时）。
# 返回 @{ Status = "ok"|"offline"|"rejected"; Message = <string> }。鉴权头读取逻辑保持不变。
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
  if (-not $App -or -not $State) { return @{ Status = "offline"; Message = "missing app/state" } }
  $bridge = Get-AtollBridge
  if ($Port -le 0) { $Port = $bridge.Port }
  $token = $bridge.Token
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
    if ($token) { $req.Headers.Add("Authorization", "Bearer $token") }
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
    $req.ContentLength = $bytes.Length
    $stream = $req.GetRequestStream()
    $stream.Write($bytes, 0, $bytes.Length)
    $stream.Close()
    $resp = $req.GetResponse()
    $resp.Close()
    return @{ Status = "ok"; Message = "" }
  } catch [System.Net.WebException] {
    $we = $_.Exception
    if ($we.Response) {
      $code = [int]$we.Response.StatusCode
      return @{ Status = "rejected"; Message = "HTTP $code" }
    }
    switch ($we.Status) {
      "Timeout"        { return @{ Status = "rejected"; Message = "timeout" } }
      "SendFailure"    { return @{ Status = "rejected"; Message = "send failure" } }
      "ReceiveFailure" { return @{ Status = "rejected"; Message = "receive failure" } }
      default          { return @{ Status = "offline"; Message = $we.Message } }
    }
  } catch {
    return @{ Status = "offline"; Message = $_.Exception.Message }
  }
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
