# 双主题全量截图：先把 9 个模块逐个展开量出面板高度，再按 ink / porcelain 各拍一遍。
# 切主题走设置页里那颗真芯片（[data-set=theme][data-val=...]），不走内部函数。
# 用法：pwsh -File tools\shots-all.ps1   （要求 atoll.exe 已带 --remote-debugging-port=9222 启动）
$root = "C:\WorkXingYao\Atoll"
$cdp = Join-Path $root "tools\cdp.ps1"
$pages = @("calendar", "agents", "quota", "weather", "search", "tray", "clip", "prefs")

function Cdp($expr) { & $cdp -Page main -Expr $expr 2>&1 | Select-Object -Last 1 }
function CdpAwait($expr) { & $cdp -Page main -Await -Expr $expr 2>&1 | Select-Object -Last 1 }

function Set-Theme([string]$theme) {
  Cdp "Atoll.shell.expand(7),'x'" | Out-Null
  Start-Sleep -Milliseconds 700
  Cdp "document.querySelector('.pbody').scrollTop=0,'x'" | Out-Null
  Start-Sleep -Milliseconds 300
  $r = Cdp "(()=>{const b=document.querySelector('[data-set=theme][data-val=$theme]');if(!b)return 'missing';b.click();return 'ok'})()"
  Start-Sleep -Milliseconds 900
  $now = CdpAwait "document.documentElement.dataset.theme"
  "主题 $theme → $r / 实际 $now"
}

$w = (CdpAwait "String(innerWidth)") -as [int]
Cdp "Atoll.shell.collapse(),'x'" | Out-Null
Start-Sleep -Milliseconds 900
# 条高要在**收起态**量：面板开着时 innerHeight 是面板高度，会拿它去裁长条图
$bar = (CdpAwait "String(innerHeight)") -as [int]
"条宽 $w，条高 $bar"

$heights = @{}
for ($i = 0; $i -lt $pages.Count; $i++) {
  Cdp "Atoll.shell.expand($i),'x'" | Out-Null
  Start-Sleep -Milliseconds 1400
  $h = (CdpAwait "String(innerHeight)") -as [int]
  $heights[$i] = $h
  "$($pages[$i]) 展开高 $h"
}

foreach ($theme in @("ink", "porcelain")) {
  Set-Theme $theme
  for ($i = 0; $i -lt $pages.Count; $i++) {
    $name = $pages[$i]
    Cdp "Atoll.shell.expand($i),'x'" | Out-Null
    Start-Sleep -Milliseconds 700
    if ($name -eq "prefs") { Cdp "document.querySelector('.pbody').scrollTop=0,'x'" | Out-Null; Start-Sleep -Milliseconds 400 }
    $out = "$root\shot-atoll-$name-$theme.png"
    & $cdp -Page main -Shot $out -ShotW $w -ShotH $heights[$i] 2>&1 | Select-Object -Last 1
  }
}

# 长条（收起态）也各拍一张
foreach ($theme in @("ink", "porcelain")) {
  Set-Theme $theme
  Cdp "Atoll.shell.collapse(),'x'" | Out-Null
  Start-Sleep -Milliseconds 900
  & $cdp -Page main -Shot "$root\shot-atoll-bar-$theme.png" -ShotW $w -ShotH $bar 2>&1 | Select-Object -Last 1
}
Set-Theme "ink"
"done"
