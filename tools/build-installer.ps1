# 构建 Atoll 安装包（NSIS exe + MSI），并生成可直接上传的 Ed25519 签名更新清单
#
# 需要 Tauri v2 CLI：`cargo install tauri-cli --version "^2" --locked`
# 或已安装 `cargo-tauri` / `npx @tauri-apps/cli`。
#
# 正式热更新打包（推荐）：
#   $env:ATOLL_RELEASE_PUBLIC_KEY = "<base64 32字节公钥，编译期内嵌进客户端>"
#   $env:ATOLL_SIGNING_KEY        = "<base64 32字节私钥，签名后立即清掉或离线保管>"
#   pwsh -File tools\build-installer.ps1 -DownloadBaseUrl "https://你的下载域/atoll/0.4.2"
#   密钥生成：cargo run --manifest-path src-tauri\Cargo.toml --offline --example sign_manifest -- --keygen
#
# 仅本地测试安装包（不含热更新能力，不产出签名清单）：
#   pwsh -File tools\build-installer.ps1 -AllowUnsignedLocal
#
# 产物：
#   src-tauri\target\release\bundle\nsis\Atoll_*_x64-setup.exe
#   src-tauri\target\release\bundle\msi\Atoll_*_x64_zh-CN.msi
#   dist\atoll-update-<安装包名>.json  （已签名清单：url 已是最终下载地址，上传后切勿再改 url）
param(
  [switch]$SkipCargoInstall,
  [string]$DownloadBaseUrl = $env:ATOLL_DOWNLOAD_BASE_URL,
  [switch]$AllowUnsignedLocal
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$cargoManifest = Join-Path $root "src-tauri\Cargo.toml"

# ── 预检：在任何耗时编译前先检查热更新密钥材料，避免打完包才发现验签/签名走不通 ──
$pubKey = ($env:ATOLL_RELEASE_PUBLIC_KEY | Out-String).Trim()
if (-not $AllowUnsignedLocal) {
  if (-not $pubKey) {
    throw "未设置 ATOLL_RELEASE_PUBLIC_KEY（编译期内嵌公钥，不设则打出的包一律拒绝热更新）。请先用 sign_manifest --keygen 生成密钥对并设置环境变量；若只打本地测试包请加 -AllowUnsignedLocal。"
  }
  if (-not $env:ATOLL_SIGNING_KEY -or -not $env:ATOLL_SIGNING_KEY.Trim()) {
    throw "未设置 ATOLL_SIGNING_KEY（清单签名私钥，base64 32 字节）。已生成的包可补签，但本次直接中止以防漏签。若只打本地测试包请加 -AllowUnsignedLocal。"
  }
  if ([string]::IsNullOrWhiteSpace($DownloadBaseUrl)) {
    throw "未指定 -DownloadBaseUrl（或环境变量 ATOLL_DOWNLOAD_BASE_URL）。url 属于签名载荷，必须在签名前确定最终下载地址，不能先签名后改 url。"
  }
}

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
  Write-Host "[1/3] 未找到 Tauri CLI，尝试 cargo install tauri-cli --version '^2' --locked ..." -ForegroundColor Cyan
  & cargo install tauri-cli --version "^2" --locked
  if ($LASTEXITCODE -ne 0) { throw "安装 tauri-cli 失败（可能离线/网络受限）。请联网后重试，或使用 npx @tauri-apps/cli build。" }
  $t = Find-Tauri
  if (-not $t) { throw "安装后仍找不到 cargo-tauri，请检查 PATH（通常是 %USERPROFILE%\.cargo\bin）" }
}

Write-Host ("[2/3] 开始打包（NSIS + MSI）: " + $t.Exe + " " + ($t.Args -join " ")) -ForegroundColor Cyan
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

$ver = (Get-Content (Join-Path $root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json).version
$bundle = Join-Path $root "src-tauri\target\release\bundle"
$out = @()
$out += Get-ChildItem (Join-Path $bundle "nsis") -Filter "*$ver*.exe" -ErrorAction SilentlyContinue
$out += Get-ChildItem (Join-Path $bundle "msi") -Filter "*$ver*.msi" -ErrorAction SilentlyContinue
if (-not $out.Count) { throw "打包命令成功但没找到当前版本 $ver 的安装包，检查 $bundle" }

Write-Host "[3/3] 生成更新清单..." -ForegroundColor Cyan
$dir = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Get-ChildItem $dir -Filter "atoll-update-*.json" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

foreach ($f in $out) {
  $sha = (Get-FileHash -Algorithm SHA256 -LiteralPath $f.FullName).Hash.ToLower()
  $kind = if ($f.Extension -eq ".msi") { "msi" } else { "nsis" }
  $mf = Join-Path $dir ("atoll-update-$($f.BaseName).json")

  if ($AllowUnsignedLocal) {
    $manifest = [ordered]@{
      version = $ver
      url     = "https://unsigned-local.invalid/$($f.Name)"
      kind    = $kind
      sha256  = $sha
      notes   = "Atoll $ver Windows x64（本地未签名测试包，客户端会拒绝热更新）"
    }
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $mf -Encoding UTF8
    Write-Host ("产物: " + $f.FullName + "  (" + [math]::Round($f.Length / 1MB, 1) + " MB)")
    Write-Host ("本地测试清单（未签名、不可上传用于热更新）: $mf") -ForegroundColor Yellow
    continue
  }

  $finalUrl = ($DownloadBaseUrl.TrimEnd('/')) + "/" + $f.Name
  $manifest = [ordered]@{
    version = $ver
    url     = $finalUrl
    kind    = $kind
    sha256  = $sha
    notes   = "Atoll $ver Windows x64"
  }
  $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $mf -Encoding UTF8

  $signOut = & cargo run --offline --locked --manifest-path $cargoManifest --example sign_manifest -- $mf 2>&1
  if ($LASTEXITCODE -ne 0) { throw "清单签名失败（$LASTEXITCODE）：`n$($signOut -join "`n")" }

  # 校验签名私钥推导出的公钥与编译期内嵌公钥一致，防止签错私钥导致线上验签失败
  $keyLine = $signOut | Where-Object { $_ -match "发布公钥\(base64\)：" } | Select-Object -Last 1
  $derivedPub = ($keyLine -split "：", 2)[1].Trim()
  if ($derivedPub -ne $pubKey) {
    throw "签名私钥对应的公钥 ($derivedPub) 与 ATOLL_RELEASE_PUBLIC_KEY ($pubKey) 不一致！请确认两把钥匙来自同一对密钥。"
  }
  $signed = Get-Content -LiteralPath $mf -Raw | ConvertFrom-Json
  if (-not $signed.signature) { throw "签名工具未写出 signature 字段：$mf" }

  Write-Host ("产物: " + $f.FullName + "  (" + [math]::Round($f.Length / 1MB, 1) + " MB)")
  Write-Host ("已签名更新清单: $mf") -ForegroundColor Green
  Write-Host ("  下载地址: $finalUrl")
  Write-Host "  请把安装包与这份 JSON 一起上传（JSON 不要放改动后的 url），然后把 JSON 的在线地址填进 Atoll 设置 → 更新。" -ForegroundColor Green
}
