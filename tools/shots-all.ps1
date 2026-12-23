# 双主题全量截图：先把 7 个面板模块逐个展开量出高度，再按 ink / porcelain 各拍一遍。
#
# 两处和以前不一样：
#   · 设置页已经从面板里搬走（托盘右键 → 独立窗口），所以 $pages 里没有 prefs 了；
#   · 切主题走的是**设置窗里的真按钮**（V3 设置页：左侧导航 + 右侧卡片，[data-act=theme][data-val=...]），
#     不是内部函数——这样才能顺便验证「设置窗改完岛跟着变」这条链路。
#
# 用法：pwsh -File tools\shots-all.ps1   （要求 atoll.exe 已带 --remote-debugging-port=9222 启动）
# 路径按脚本所在位置相对解析，仓库挪目录后不用改脚本。
$root = Split-Path -Parent $PSScriptRoot
$cdp = Join-Path $root "tools\cdp.ps1"
$pages = @("calendar", "agents", "quota", "weather", "search", "clipboard", "clip")

function Cdp($expr) { & $cdp -Page main -Expr $expr 2>&1 | Select-Object -Last 1 }
function CdpAwait($expr) { & $cdp -Page main -Await -Expr $expr 2>&1 | Select-Object -Last 1 }

function Set-Theme([string]$theme) {
  # 开设置窗（已开就是 show，不重建），点那颗芯片，再顺手拍一张设置窗自己
  & $cdp -Page main -Await -Expr "Atoll.invoke('prefs_open').then(()=>'ok')" 2>&1 | Out-Null
  Start-Sleep -Milliseconds 700
  $r = & $cdp -Page prefs -Expr "(()=>{const b=document.querySelector('[data-act=theme][data-val=$theme]');if(!b)return 'missing';b.click();return 'ok'})()" 2>&1 | Select-Object -Last 1
  Start-Sleep -Milliseconds 900
  & $cdp -Page prefs -Shot "$root\shot-atoll-prefs-win-$theme.png" -ShotW 680 -ShotH 600 2>&1 | Select-Object -Last 1
  $now = CdpAwait "document.documentElement.dataset.theme"
  "主题 $theme → $r / 岛实际 $now"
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
