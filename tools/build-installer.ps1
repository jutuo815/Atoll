# 构建 Atoll 安装包（NSIS exe + MSI）
#
# 需要 Tauri v2 CLI：`cargo install tauri-cli --version "^2" --locked`
# 或已安装 `cargo-tauri` / `npx @tauri-apps/cli`。
#
# 用法：
#   pwsh -File tools\build-installer.ps1
# 产物：
#   src-tauri\target\release\bundle\nsis\Atoll_*_x64-setup.exe
#   src-tauri\target\release\bundle\msi\Atoll_*_x64_zh-CN.msi
param(
  [switch]$SkipCargoInstall
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root "src-tauri\Cargo.toml"

function Find-Tauri {
  $c = Get-Command cargo-tauri -ErrorAction SilentlyContinue
  if ($c) { return @{ Kind = "cargo-tauri"; Exe = $c.Source; Args = @("build") } }
  $c = Get-Command cargo -ErrorAction SilentlyContinue
  if ($c) {
    & cargo tauri --version *> $null
    if ($LASTEXITCODE -eq 0) { return @{ Kind = "cargo"; Exe = $c.Source; Args = @("tauri","build") } }
  }
  $n = Get-Command npx -ErrorAction SilentlyContinue
  if ($n) { return @{ Kind = "npx"; Exe = $n.Source; Args = @("--yes","@tauri-apps/cli@2","build") } }
  return $null
}

$t = Find-Tauri
if (-not $t) {
  if ($SkipCargoInstall) { throw "找不到 Tauri CLI（cargo-tauri）。请先 cargo install tauri-cli --version '^2' --locked 或加 npx @tauri-apps/cli。" }
  Write-Host "[1/2] 未找到 Tauri CLI，尝试 cargo install tauri-cli --version '^2' --locked ..." -ForegroundColor Cyan
  & cargo install tauri-cli --version "^2" --locked
  if ($LASTEXITCODE -ne 0) { throw "安装 tauri-cli 失败（可能离线/网络受限）。请联网后重试，或使用 npx @tauri-apps/cli build。" }
  $t = Find-Tauri
  if (-not $t) { throw "安装后仍找不到 cargo-tauri，请检查 PATH（通常是 %USERPROFILE%\.cargo\bin）" }
}

Write-Host ("[2/2] 开始打包（NSIS + MSI）: " + $t.Exe + " " + ($t.Args -join " ")) -ForegroundColor Cyan
Push-Location $root
try {
  if ($t.Kind -eq "npx") {
    & $t.Exe @($t.Args + @("--bundles", "nsis,msi"))
  } elseif ($t.Args.Count -ge 2 -and $t.Args[0] -eq "tauri") {
    & $t.Exe tauri build --bundles nsis,msi
  } else {
    & $t.Exe build --bundles nsis,msi
  }
  if ($LASTEXITCODE -ne 0) { throw "Tauri 打包失败（exit $LASTEXITCODE）" }
} finally { Pop-Location }

$bundle = Join-Path $root "src-tauri\target\release\bundle"
$out = @()
$out += Get-ChildItem (Join-Path $bundle "nsis") -Filter *.exe -ErrorAction SilentlyContinue
$out += Get-ChildItem (Join-Path $bundle "msi") -Filter *.msi -ErrorAction SilentlyContinue
if (-not $out.Count) { throw "打包命令成功但没找到安装包，检查 $bundle" }

# 生成热更新清单（sha256 + 版本），把 URL 改成你的下载地址即可给 update-check 使用
$ver = (Get-Content (Join-Path $root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json).version
$dir = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
foreach ($f in $out) {
  $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $f.FullName).Hash.ToLower()
  $kind = if ($f.Extension -eq ".msi") { "msi" } else { "nsis" }
  $manifest = [ordered]@{
    version = $ver
    url     = "https://your-download-host.example/$($f.Name)"
    kind    = $kind
    sha256  = $sha
    notes   = "Atoll $ver Windows x64"
  }
  $mf = Join-Path $dir ("atoll-update-$($f.BaseName).json")
  $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $mf -Encoding UTF8
  Write-Host ("产物: " + $f.FullName + "  (" + [math]::Round($f.Length / 1MB, 1) + " MB)")
  Write-Host ("更新清单: " + $mf + " （把 url 改成实际下载地址后上传，再在 Atoll 设置→更新 里填这个 JSON 的 URL）")
}