# 通过 WebView2 远程调试口和岛里的页面说话（开发用）
#
# 前提：启动前设 $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9222"
# 为什么用它：岛是全屏游戏盖着的时候拿不到屏幕像素、也点不到，但 CDP 能
#   · 直接读页面里的变量 / 调 Atoll.invoke（验真命令）
#   · Page.captureScreenshot 只截 webview 内容，不受任何浮层影响
#
# 用法：
#   .\tools\cdp.ps1 -Expr "JSON.stringify(document.title)"
#   .\tools\cdp.ps1 -Expr "Atoll.invoke('atoll_rect')" -Await
#   .\tools\cdp.ps1 -Shot C:\WorkXingYao\shot.png -ShotW 480 -ShotH 440
param(
  [string]$Expr = "",
  [switch]$Await,
  [string]$Shot = "",
  [int]$ShotW = 480,
  [int]$ShotH = 440,
  [double]$ShotScale = 1,
  # 选哪个页面：main = 岛本体；clip = 框选覆盖层。同时开着两个窗口时必须指定，
  # 否则"第一个 page target"会随创建顺序变，脚本会连到另一个页面上（实测过）。
  [ValidateSet("main", "clip", "search", "prefs")]
  [string]$Page = "main"
)

$ErrorActionPreference = "Stop"

function Get-Ws {
  # 注意：Invoke-RestMethod 把 JSON 数组当成**一个**对象返回，直接管道过滤会拿到
  # "数组的数组"（webSocketDebuggerUrl 变成 Object[]）——必须自己 foreach 摊平。
  $all = Invoke-RestMethod http://127.0.0.1:9222/json
  $sel = @()
  foreach ($p in $all) {
    if ($p.type -ne "page") { continue }
    $isClip = $p.url -like "*clip.html*"
    $isSearch = $p.url -like "*search.html*"
    $isPrefs = $p.url -like "*prefs.html*"
    $want = if ($Page -eq "clip") { $isClip } elseif ($Page -eq "search") { $isSearch } elseif ($Page -eq "prefs") { $isPrefs } else { -not $isClip -and -not $isSearch -and -not $isPrefs }
    if ($want) { $sel += $p }
  }
  $t = $sel[0]
  if (-not $t) { throw "没有可用的 page target（$Page）" }
  $c = New-Object System.Net.WebSockets.ClientWebSocket
  $c.ConnectAsync([Uri]$t.webSocketDebuggerUrl, [Threading.CancellationToken]::None).Wait()
  $c
}

$client = Get-Ws
$script:id = 0

function Send-Rpc([hashtable]$payload) {
  $script:id++
  $payload.id = $script:id
  $json = $payload | ConvertTo-Json -Depth 12 -Compress
  $bytes = [Text.Encoding]::UTF8.GetBytes($json)
  $seg = New-Object System.ArraySegment[byte] -ArgumentList @(,$bytes)
  $client.SendAsync($seg, [System.Net.WebSockets.WebSocketMessageType]::Text, $true, [Threading.CancellationToken]::None).Wait()

  $buf = New-Object byte[] 262144
  while ($true) {
    $ms = New-Object System.IO.MemoryStream
    do {
      $r = $client.ReceiveAsync((New-Object System.ArraySegment[byte] -ArgumentList @(,$buf)), [Threading.CancellationToken]::None).Result
      $ms.Write($buf, 0, $r.Count)
    } while (-not $r.EndOfMessage)
    $text = [Text.Encoding]::UTF8.GetString($ms.ToArray())
    $msg = $text | ConvertFrom-Json
    if ($msg.id -eq $script:id) { return $msg }
  }
}

try {
  if ($Expr) {
    $res = Send-Rpc @{
      method = "Runtime.evaluate"
      params = @{
        expression    = $Expr
        awaitPromise  = [bool]$Await
        returnByValue = $true
      }
    }
    if ($res.result.exceptionDetails) {
      "EXCEPTION: " + ($res.result.exceptionDetails.text) + " " + ($res.result.exceptionDetails.exception.description)
    } else {
      $v = $res.result.result.value
      if ($null -eq $v) { $v = $res.result.result.description }
      if ($v -is [string]) { $v } else { $v | ConvertTo-Json -Depth 8 }
    }
  }

  if ($Shot) {
    $res = Send-Rpc @{
      method = "Page.captureScreenshot"
      params = @{
        format  = "png"
        clip    = @{ x = 0; y = 0; width = $ShotW; height = $ShotH; scale = $ShotScale }
        captureBeyondViewport = $false
      }
    }
    [IO.File]::WriteAllBytes($Shot, [Convert]::FromBase64String($res.result.data))
    "shot → $Shot"
  }
} finally {
  $client.Dispose()
}
