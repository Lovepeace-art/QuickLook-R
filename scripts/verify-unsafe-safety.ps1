# unsafe SAFETY 守卫（纯静态）
#
# 规则：非插件 crate 的生产代码里，凡是出现"危险构造"
#   transmute / transmute_copy / from_raw_parts(_mut) / slice_from_raw_parts(_mut) /
#   get_unchecked(_mut) / mem::zeroed / assume_init / set_len
# 的那一行，其上方 4 行内必须有 `SAFETY` 注释，否则 FAIL。
# 插件 crate（qlr-plugin-*）由插件 ABI 契约统一担保，走白名单（见 docs/dev/UNSAFE.md）。
#
# 用法：pwsh -NoProfile -File scripts\verify-unsafe-safety.ps1 [-Repo <仓库根>]

param([string]$Repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path)

$ErrorActionPreference = "Stop"
$script:pass = 0; $script:fail = 0
function Check { param([string]$Name, [bool]$Cond, [string]$Detail = "")
    if ($Cond) { $script:pass++; Write-Host ("  PASS  " + $Name + $(if ($Detail) { " — " + $Detail } else { "" })) -ForegroundColor Green }
    else { $script:fail++; Write-Host ("  FAIL  " + $Name + $(if ($Detail) { " — " + $Detail } else { "" })) -ForegroundColor Red }
}

$danger = '\b(transmute|transmute_copy|from_raw_parts|from_raw_parts_mut|slice_from_raw_parts|slice_from_raw_parts_mut|get_unchecked|get_unchecked_mut|mem::zeroed|assume_init|set_len)\b'

Write-Host "== unsafe SAFETY 守卫（纯静态）==" -ForegroundColor Cyan
Write-Host ("repo=" + $Repo)

$doc = Join-Path $Repo "docs\dev\UNSAFE.md"
Check "docs/dev/UNSAFE.md 存在（策略文档）" (Test-Path $doc)

$files = Get-ChildItem (Join-Path $Repo "crates") -Recurse -Filter *.rs -File | Where-Object {
    $_.FullName -notmatch '\\tests\\' -and $_.Name -ne 'tests.rs' -and $_.Name -ne 'testutil.rs'
}

$unann = @()
$annCount = 0
$abiCount = 0
foreach ($f in $files) {
    $isPlugin = $f.FullName -match '\\qlr-plugin-'
    $lines = @(Get-Content $f.FullName)
    $cut = $lines.Count
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\s*#\[cfg\(test\)\]' -or $lines[$i] -match '^\s*mod tests\b') { $cut = $i; break }
    }
    for ($i = 0; $i -lt $cut; $i++) {
        $line = $lines[$i]
        if ($line.TrimStart().StartsWith("//")) { continue }
        if ($line -notmatch $danger) { continue }
        if ($isPlugin) { $abiCount++; continue }
        $hasS = $false
        for ($k = [Math]::Max(0, $i - 4); $k -lt $i; $k++) { if ($lines[$k] -match 'SAFETY') { $hasS = $true } }
        if ($hasS) { $annCount++ } else { $unann += ("{0}:{1}  {2}" -f $f.FullName.Replace("$Repo\", ""), ($i + 1), $line.Trim()) }
    }
}

Write-Host ("  非插件：已注释 {0} 处；插件（ABI 白名单，略过校验）{1} 处" -f $annCount, $abiCount)
Check "非插件危险构造全部有紧邻 SAFETY 注释" ($unann.Count -eq 0) ("未注释=" + $unann.Count)
if ($unann.Count -gt 0) { $unann | ForEach-Object { Write-Host ("    缺 SAFETY → " + $_) -ForegroundColor Yellow } }

Write-Host ""
$color = if ($script:fail -eq 0) { "Green" } else { "Red" }
Write-Host ("== 结果：{0} PASS / {1} FAIL ==" -f $script:pass, $script:fail) -ForegroundColor $color
if ($script:fail -gt 0) { exit 1 } else { exit 0 }
