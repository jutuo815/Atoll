# Atoll Agent Hook · 统一事件入口（OpenCode / Claude Code / 手写脚本都走这里）
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook start -App "Claude Code"
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook tool  -App "Claude Code"   # stdin 可带 tool_name
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook wait  -App "Claude Code" -Text "等你确认"
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook done  -App "Claude Code"
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\atoll-hook.ps1 -Hook err   -App "Claude Code" -Text "出错原因"
#
# 从 stdin 读 JSON（Claude Code 会把 hook_event_name / tool_name / prompt 等喂过来）。
# 错误语义：Atoll 没在跑（offline）静默退出 0；已连上但被拒/超时（rejected）写 stderr 并以退出码 2 退出。
# 鉴权 token 由 _atoll-hook-lib.ps1 统一读取（bridge.json > 环境变量），这里不改。
param(
  [Parameter(Mandatory=$true)][ValidateSet("start","thinking","tool","wait","done","err","stop","idle")][string]$Hook,
  [string]$App = "",
  [string]$Text = "",
  [string]$NeedId = "",
  [int]$Ttl = 300
)
. "$PSScriptRoot\_atoll-hook-lib.ps1"
if (-not $App) { $App = Resolve-AtollApp "" }
if (-not $App) { exit 0 }
$tool = ""
try {
  $raw = [Console]::In.ReadToEnd()
  if ($raw) {
    $ev = $raw | ConvertFrom-Json -ErrorAction SilentlyContinue
    if ($ev) {
      if ($ev.tool_name) { $tool = [string]$ev.tool_name }
      elseif ($ev.tool -and $ev.tool.name) { $tool = [string]$ev.tool.name }
      if (-not $Text) {
        if ($ev.prompt) { $Text = ([string]$ev.prompt).Substring(0, [Math]::Min(60, ([string]$ev.prompt).Length)) }
        elseif ($ev.message) { $Text = ([string]$ev.message).Substring(0, [Math]::Min(60, ([string]$ev.message).Length)) }
      }
      if (-not $NeedId -and $ev.need_id) { $NeedId = [string]$ev.need_id }
    }
  }
} catch {}
$state = Get-AtollStateFor $Hook
if (-not $Text -and $tool) { $Text = "执行工具 $tool" }
if ($state -eq "run" -and -not $Text) { $Text = "执行工具中" }
$res = Invoke-AtollSignal -App $App -State $state -Text $Text -NeedId $NeedId -Ttl $Ttl
if ($res.Status -eq "rejected") {
  [Console]::Error.WriteLine("[atoll-hook] 上报失败：$($res.Message)（app=$App state=$state）")
  exit 2
}
exit 0
