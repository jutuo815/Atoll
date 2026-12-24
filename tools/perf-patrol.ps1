# Atoll 常驻性能自动化巡检基线
#
# 硬指标（方案阶段三）：
#   · 常驻内存（Working Set）< 40 MB
#   · 空闲 CPU < 0.3%（Atoll 自身，不含 WebView2 子进程时另列说明）
#   · 连续运行 24h：句柄数 / 线程数零增长
#
# 用法：
#   pwsh -File tools\perf-patrol.ps1                        # 单次基线（采样 IdleSeconds 秒空闲 CPU）
#   pwsh -File tools\perf-patrol.ps1 -Hours 24              # 连续巡检 24 小时（每 -IntervalSec 秒一采样）
#   pwsh -File tools\perf-patrol.ps1 -Hours 24 -IncludeWebView   # 连同 WebView2 子进程一起算总内存
#
# 结果：
#   控制台 PASS/FAIL 摘要；
#   每次采样追加到 %APPDATA%\atoll\perf-baseline.jsonl；
#   结束时输出汇总 JSON 到 %APPDATA%\atoll\perf-baseline-summary.json。
param(
  [string]$ProcessName = "atoll",
  [int]$IdleSeconds = 20,
  [int]$IntervalSec = 60,
  [double]$Hours = 0,
  [switch]$IncludeWebView,
  [string]$OutDir = (Join-Path $env:APPDATA "atoll")
)
$ErrorActionPreference = "Stop"

$MemLimitMB = 40.0
$CpuLimitPct = 0.3

function Get-AtollProcess {
  $main = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -First 1
  if (-not $main) { throw "找不到进程 $ProcessName：先启动 Atoll 再巡检。" }
  return $main
}

function Get-WebViewChildren([int]$ParentPid) {
  try {
    return Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
      Where-Object { $_.CommandLine -match "atoll" -or $_.ParentProcessId -eq $ParentPid }
  } catch { return @() }
}

function Sample-Mem([System.Diagnostics.Process]$p) {
  $ws = [math]::Round($p.WorkingSet64 / 1MB, 2)
  if ($IncludeWebView) {
    $kids = Get-WebViewChildren $p.Id
    $sum = 0.0
    foreach ($k in $kids) {
      $kp = Get-Process -Id $k.ProcessId -ErrorAction SilentlyContinue
      if ($kp) { $sum += $kp.WorkingSet64 }
    }
    $ws = [math]::Round(($p.WorkingSet64 + $sum) / 1MB, 2)
  }
  return $ws
}

# 空闲 CPU：取过程 CPU 秒数差 / 墙钟秒数 / 逻辑核数？——CPU 占用按整机百分比（任务管理器口径需除以核数）
# 这里用「单核百分比」：deltaCpu / deltaWall * 100；阈值 0.3% 指整机占用，需再除以逻辑核数。
function Measure-IdleCpu([System.Diagnostics.Process]$p, [int]$Seconds) {
  $p.Refresh()
  $c0 = $p.TotalProcessorTime.TotalSeconds
  $w0 = [DateTime]::UtcNow
  Start-Sleep -Seconds $Seconds
  $p.Refresh()
  $c1 = $p.TotalProcessorTime.TotalSeconds
  $w1 = [DateTime]::UtcNow
  $cores = [Environment]::ProcessorCount
  $wall = [math]::Max(0.1, ($w1 - $w0).TotalSeconds)
  return [math]::Round((($c1 - $c0) / $wall) * 100.0 / $cores, 3)
}

$stamp = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss")
$p = Get-AtollProcess
if (-not (Test-Path -LiteralPath $OutDir)) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }
$log = Join-Path $OutDir "perf-baseline.jsonl"

Write-Host "== Atoll 性能巡检 ==" -ForegroundColor Cyan
Write-Host ("进程 pid={0} 路径={1}" -f $p.Id, $p.Path)
Write-Host ("口径：主进程 {0}，空闲 CPU 采样 {1}s" -f ($(if ($IncludeWebView) { "atoll + WebView2 子进程" } else { "atoll（不含 WebView2 子进程，另列）" }), $IdleSeconds))

$samples = @()
$total = if ($Hours -gt 0) { [int][math]::Ceiling($Hours * 3600 / [math]::Max(5, $IntervalSec)) } else { 1 }
$endAt = (Get-Date).AddHours($Hours)
$cpu = Measure-IdleCpu $p $IdleSeconds
$p.Refresh()
$mem = Sample-Mem $p
$handles = $p.HandleCount
$threads = $p.Threads.Count
$wvCount = @(Get-WebViewChildren $p.Id).Count
$wvMem = 0.0
foreach ($k in Get-WebViewChildren $p.Id) {
  $kp = Get-Process -Id $k.ProcessId -ErrorAction SilentlyContinue
  if ($kp) { $wvMem += $kp.WorkingSet64 }
}
$wvMem = [math]::Round($wvMem / 1MB, 1)

$row = [ordered]@{
  at = $stamp
  pid = $p.Id
  memMB = $mem
  webviewCount = $wvCount
  webviewMemMB = $wvMem
  idleCpuPct = $cpu
  handles = $handles
  threads = $threads
  uptimeMin = [math]::Round(((Get-Date) - $p.StartTime).TotalMinutes, 1)
}
Add-Content -LiteralPath $log -Value ($row | ConvertTo-Json -Compress) -Encoding UTF8
$samples += $row
Write-Host ("[{0}] mem={1}MB  idleCPU={2}%  handles={3}  threads={4}  webview={5}个/{6}MB  uptime={7}min" -f $stamp, $mem, $cpu, $handles, $threads, $wvCount, $wvMem, $row.uptimeMin)

while ((Get-Date) -lt $endAt) {
  Start-Sleep -Seconds ([math]::Max(5, [math]::Min($IntervalSec, [int][math]::Max(1, ($endAt - (Get-Date)).TotalSeconds))))
  if ((Get-Date) -lt $endAt -or $samples.Count -lt $total) {
    $p = Get-AtollProcess
    $cpu = if ($samples.Count -eq 1 -and $Hours -gt 0) { $cpu } else { Measure-IdleCpu $p ([math]::Min($IntervalSec, [math]::Max(3, $IdleSeconds))) }
    $p.Refresh()
    $wvNow = 0.0
    foreach ($k in Get-WebViewChildren $p.Id) {
      $kp = Get-Process -Id $k.ProcessId -ErrorAction SilentlyContinue
      if ($kp) { $wvNow += $kp.WorkingSet64 }
    }
    $s2 = [ordered]@{
      at = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss")
      pid = $p.Id
      memMB = Sample-Mem $p
      webviewCount = @(Get-WebViewChildren $p.Id).Count
      webviewMemMB = [math]::Round($wvNow / 1MB, 1)
      idleCpuPct = $cpu
      handles = $p.HandleCount
      threads = $p.Threads.Count
      uptimeMin = [math]::Round(((Get-Date) - $p.StartTime).TotalMinutes, 1)
    }
    Add-Content -LiteralPath $log -Value ($s2 | ConvertTo-Json -Compress) -Encoding UTF8
    $samples += $s2
    Write-Host ("[{0}] mem={1}MB  idleCPU={2}%  handles={3}  threads={4}  uptime={5}min" -f $s2.at, $s2.memMB, $s2.idleCpuPct, $s2.handles, $s2.threads, $s2.uptimeMin)
  }
  if ($samples.Count -ge $total -and $Hours -gt 0) { break }
}

$first = $samples[0]
$last = $samples[-1]
$maxMem = [double](($samples | ForEach-Object { [double]$_.memMB } | Measure-Object -Maximum).Maximum)
$maxCpu = [double](($samples | ForEach-Object { [double]$_.idleCpuPct } | Measure-Object -Maximum).Maximum)
$handleGrowth = $last.handles - $first.handles
$threadGrowth = $last.threads - $first.threads

$memPass = $maxMem -lt $MemLimitMB
$cpuPass = $maxCpu -lt $CpuLimitPct
$leakPass = ($handleGrowth -le 0) -and ($threadGrowth -le 0)
$durationHours = [math]::Round(((Get-Date) - [datetime]::ParseExact($first.at, "yyyy-MM-dd HH:mm:ss", $null)).TotalHours, 2)
$longRunVerified = $durationHours -ge 23.5

$summary = [ordered]@{
  at = (Get-Date).ToString("yyyy-MM-dd HH:mm:ss")
  process = $ProcessName
  samples = $samples.Count
  observedHours = $durationHours
  memMaxMB = $maxMem
  memLimitMB = $MemLimitMB
  memPass = $memPass
  idleCpuMaxPct = $maxCpu
  idleCpuLimitPct = $CpuLimitPct
  cpuPass = $cpuPass
  handlesFirst = $first.handles
  handlesLast = $last.handles
  handleGrowth = $handleGrowth
  threadsFirst = $first.threads
  threadsLast = $last.threads
  threadGrowth = $threadGrowth
  leakGrowthZero = $leakPass
  longRun24hVerified = $longRunVerified
  pass = ($memPass -and $cpuPass -and $leakPass)
  note = if ($longRunVerified) { "已覆盖 ≥24h 连续运行" } else { "本次只观测了 $durationHours 小时；24h 句柄/线程零增长需用 -Hours 24 跑满一天后复核（此处 leakGrowthZero 仅代表当前观测窗口）" }
}
$sumPath = Join-Path $OutDir "perf-baseline-summary.json"
$summary | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $sumPath -Encoding UTF8

Write-Host ""
Write-Host "== 结果 ==" -ForegroundColor Cyan
Write-Host ("内存: 峰值 {0} MB（阈值 < {1} MB） -> {2}" -f $maxMem, $MemLimitMB, $(if ($memPass) { "PASS" } else { "FAIL" }))
Write-Host ("空闲 CPU: 峰值 {0}%（阈值 < {1}%） -> {2}" -f $maxCpu, $CpuLimitPct, $(if ($cpuPass) { "PASS" } else { "FAIL" }))
Write-Host ("句柄/线程: {0} -> {1}（Δ{2}） / {3} -> {4}（Δ{5}） -> {6}" -f $first.handles, $last.handles, $handleGrowth, $first.threads, $last.threads, $threadGrowth, $(if ($leakPass) { "零增长" } else { "有增长" }))
Write-Host ("观测时长: {0}h（24h 连续运行验收：{1}）" -f $durationHours, $(if ($longRunVerified) { "已覆盖" } else { "未跑满，需 -Hours 24" }))
Write-Host ("明细: {0}" -f $log)
Write-Host ("汇总: {0}" -f $sumPath)
if ($summary.pass) { exit 0 } else { exit 1 }