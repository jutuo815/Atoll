# Atoll Agent Hook · Claude Code 一键安装（合并进 ~/.claude/settings.json）
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-claude-code.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\agent-hooks\install-claude-code.ps1 -Uninstall
#
# 行为：
#   · 自动备份 settings.json → settings.json.atoll-bak.<时间>
#   · 只增删带 "atoll-hook.ps1" 的 Hook 项，不动你已有的其它 Hook
#   · 安装前可先试：powershell -File tools\agent-hooks\install-claude-code.ps1 -DryRun
param(
  [string]$Settings = (Join-Path $env:USERPROFILE ".claude\settings.json"),
  [switch]$Uninstall,
  [switch]$DryRun
)
$ErrorActionPreference = "Stop"

$hookScript = (Join-Path $PSScriptRoot "atoll-hook.ps1").Replace("\", "/")
$base = "powershell -NoProfile -ExecutionPolicy Bypass -File `"$hookScript`""
$events = [ordered]@{
  UserPromptSubmit = @{ hook = "start";    matcher = $null; extra = "" }
  PreToolUse       = @{ hook = "tool";     matcher = "*";   extra = "" }
  PostToolUse      = @{ hook = "thinking"; matcher = "*";   extra = "" }
  Notification     = @{ hook = "wait";     matcher = $null; extra = " -Text `"等你确认`"" }
  Stop             = @{ hook = "done";     matcher = $null; extra = "" }
  SubagentStop     = @{ hook = "done";     matcher = $null; extra = "" }
}

$settingsPath = $Settings
$dir = Split-Path -Parent $settingsPath
$cfg = $null
if (Test-Path -LiteralPath $settingsPath) {
  $text = Get-Content -LiteralPath $settingsPath -Raw -Encoding UTF8
  if ($text.Trim()) {
    try { $cfg = $text | ConvertFrom-Json -ErrorAction Stop } catch { throw "settings.json 不是合法 JSON：$settingsPath（$($_.Exception.Message)）" }
  }
}
if (-not $cfg) { $cfg = [pscustomobject]@{} }
if (-not ($cfg.PSObject.Properties.Name -contains "hooks") -or -not $cfg.hooks) {
  $cfg | Add-Member -NotePropertyName hooks -NotePropertyValue ([pscustomobject]@{}) -Force
}

foreach ($ev in $events.Keys) {
  $def = $events[$ev]
  # 现有事件数组
  $arr = @()
  if ($cfg.hooks.PSObject.Properties.Name -contains $ev -and $cfg.hooks.$ev) {
    foreach ($g in @($cfg.hooks.$ev)) {
      $keep = @()
      foreach ($h in @($g.hooks)) {
        $cmd = [string]$h.command
        if ($cmd -and $cmd -match "atoll-hook\.ps1") { continue }
        $keep += $h
      }
      if ($keep.Count -gt 0) { $arr += [pscustomobject]@{ matcher = if ($g.PSObject.Properties.Name -contains "matcher") { $g.matcher } else { $null }; hooks = $keep } }
    }
  }
  if (-not $Uninstall) {
    $cmd = "$base -Hook $($def.hook) -App `"Claude Code`"$($def.extra)"
    $item = [pscustomobject]@{ type = "command"; command = $cmd; timeout = 5 }
    $group = [ordered]@{}
    if ($def.matcher) { $group.matcher = $def.matcher }
    $group.hooks = @($item)
    $arr += [pscustomobject]$group
  }
  $cfg.hooks | Add-Member -NotePropertyName $ev -NotePropertyValue @($arr) -Force
}

$json = $cfg | ConvertTo-Json -Depth 12
if ($DryRun) { Write-Host $json; exit 0 }
New-Item -ItemType Directory -Force -Path $dir | Out-Null
if (Test-Path -LiteralPath $settingsPath) {
  $bak = "$settingsPath.atoll-bak." + (Get-Date -Format "yyyyMMdd-HHmmss")
  Copy-Item -LiteralPath $settingsPath -Destination $bak -Force
  Write-Host "已备份：$bak"
}
[System.IO.File]::WriteAllText($settingsPath, $json, (New-Object System.Text.UTF8Encoding($false)))
if ($Uninstall) { Write-Host "已从 $settingsPath 移除 Atoll Hook" } else { Write-Host "已写入 $settingsPath（重开 Claude Code 生效）" }
