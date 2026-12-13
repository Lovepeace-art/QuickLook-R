# 文档一致性守卫（纯静态，无需夹具/无需起进程）
#
# 目的：README 是最容易过时的文件。本脚本把 README 里几处"真值"与源码对账，
# 一旦源码版本号 / 扩展名集合 / 格式类数变化而 README 没跟上，就 FAIL。
#
# 校验项：
#   1. README「当前版本 **X.Y.Z**」与 Cargo.toml [workspace.package] version 一致
#   2. README 下载包名 qlrust-X.Y.Z-win64.zip 用的是同一版本号
#   3. README 表格「**N（内置」的扩展名数 == format.rs 中 *_EXTS 去重后的数量
#   4. README「N 类格式后端」的 N == format.rs 中 *_EXTS 常量块数（= 格式后端类数）
#   5. README 脚本清单列出了 verify-newfmt.ps1 与 verify-docsync.ps1 本身
#
# 用法： pwsh -NoProfile -File scripts\verify-docsync.ps1
#        （默认按脚本所在目录的上一级为仓库根；可 -Repo 指定）

param([string]$Repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path)

$ErrorActionPreference = "Stop"
$script:pass = 0
$script:fail = 0

function OK { param([string]$Name, [bool]$Cond, [string]$Detail = "")
    if ($Cond) { $script:pass++; Write-Host ("  PASS  " + $Name + $(if ($Detail) { " — " + $Detail } else { "" })) -ForegroundColor Green }
    else { $script:fail++; Write-Host ("  FAIL  " + $Name + $(if ($Detail) { " — " + $Detail } else { "" })) -ForegroundColor Red }
}

Write-Host "== README 文档一致性校验（纯静态）==" -ForegroundColor Cyan
Write-Host ("repo=" + $Repo)

$cargoPath  = Join-Path $Repo "Cargo.toml"
$readmePath = Join-Path $Repo "README.md"
$formatPath = Join-Path $Repo "crates\qlr-core\src\format.rs"
foreach ($p in @($cargoPath, $readmePath, $formatPath)) {
    if (-not (Test-Path $p)) { Write-Host ("  缺少文件：" + $p) -ForegroundColor Red; exit 1 }
}

$cargo  = Get-Content $cargoPath  -Raw
$readme = Get-Content $readmePath -Raw
$fmt    = Get-Content $formatPath -Raw

# ---- 真值 1：Cargo 版本 ----
$vm = [regex]::Match($cargo, '(?m)^\s*version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"')
if (-not $vm.Success) { Write-Host "  Cargo.toml 里没找到 version = \"X.Y.Z\"" -ForegroundColor Red; exit 1 }
$ver = $vm.Groups[1].Value
Write-Host ("  源码版本：" + $ver)

OK ("README「当前版本 **$ver**」与 Cargo 一致") ($readme -match [regex]::Escape("当前版本 **$ver**")) $ver
OK ("README 下载包名 qlrust-$ver-win64.zip") ($readme -match [regex]::Escape("qlrust-$ver-win64.zip")) ""

# ---- 真值 2：扩展名集合 ----
$ms = [regex]::Matches($fmt, '(?s)const\s+\w+_EXTS\s*:\s*&\[&str\]\s*=\s*&\[(.*?)\];')
if ($ms.Count -eq 0) { Write-Host "  format.rs 里没解析到 *_EXTS 常量" -ForegroundColor Red; exit 1 }
$all = @()
foreach ($m in $ms) {
    $all += ([regex]::Matches($m.Groups[1].Value, '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value.ToLower() })
}
$extCount  = ($all | Sort-Object -Unique).Count
$kindCount = $ms.Count

# README 表格「**N（内置，另有插件扩展）**」
$rm = [regex]::Match($readme, '\*\*(\d+)（内置')
$readmeExt = if ($rm.Success) { [int]$rm.Groups[1].Value } else { -1 }
OK ("README 扩展名数 == 源码去重数") ($readmeExt -eq $extCount) ("README={0} 源码={1}" -f $readmeExt, $extCount)

# README「N 类格式后端」
$km = [regex]::Match($readme, '(\d+)\s*类格式后端')
$readmeKind = if ($km.Success) { [int]$km.Groups[1].Value } else { -1 }
OK ("README 格式类数 == 源码 *_EXTS 块数") ($readmeKind -eq $kindCount) ("README={0} 源码={1}" -f $readmeKind, $kindCount)

# ---- README 脚本清单 ----
OK ("README 脚本清单含 verify-newfmt.ps1") ($readme -match 'verify-newfmt\.ps1') ""
OK ("README 脚本清单含 verify-docsync.ps1") ($readme -match 'verify-docsync\.ps1') ""
OK ("README 脚本清单含 verify-prod-panics.ps1") ($readme -match 'verify-prod-panics\.ps1') ""
OK ("README 脚本清单含 verify-unsafe-safety.ps1") ($readme -match 'verify-unsafe-safety\.ps1') ""

Write-Host ""
$color = if ($script:fail -eq 0) { "Green" } else { "Red" }
Write-Host ("== 结果：{0} PASS / {1} FAIL ==" -f $script:pass, $script:fail) -ForegroundColor $color
if ($script:fail -gt 0) { exit 1 } else { exit 0 }
