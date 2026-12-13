# 生产代码 panic 棘轮守卫（纯静态，无需夹具/进程）
#
# 背景：本仓库的 panic!/expect/unwrap 绝大多数在 #[cfg(test)] 测试模块里（属正常断言）。
# 真正要求：**生产代码**里不要新增"可被畸形输入触发的 panic"。
# 本脚本按"测试边界"切分每个 .rs（首个 #[cfg(test)] 或 mod tests 之后视为测试），
# 只统计生产段的 `.unwrap()` / `.expect(` / `panic!(`，并与冻结的基线比较：
#   - 超过基线 → FAIL（提醒：要么修掉，要么确认无害后上调顶部基线常量）
#   - 低于基线 → 也算 PASS（棘轮只防"变多"，鼓励变少）
#
# 现状基线（2026-12-13 盘点，均已人工确认为不变式安全、畸形输入不可触发）：
#   unwrap=18  expect=1  panic=1(故意：app/render.rs 的 QLUST_PANIC_TEST)
#
# 用法：pwsh -NoProfile -File scripts\verify-prod-panics.ps1 [-Repo <仓库根>]

param([string]$Repo = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path)

$ErrorActionPreference = "Stop"
$BASELINE_UNWRAP = 18
$BASELINE_EXPECT = 1
$BASELINE_PANIC  = 1

$script:pass = 0; $script:fail = 0
function Check {
    param([string]$Name, [bool]$Cond, [string]$Detail = "")
    $suffix = if ($Detail) { " — $Detail" } else { "" }
    if ($Cond) { $script:pass++; Write-Host ("  PASS  " + $Name + $suffix) -ForegroundColor Green }
    else { $script:fail++; Write-Host ("  FAIL  " + $Name + $suffix) -ForegroundColor Red }
}

Write-Host "== 生产代码 panic 棘轮守卫 ==" -ForegroundColor Cyan
Write-Host ("repo=" + $Repo)

$crates = Join-Path $Repo "crates"
$files = Get-ChildItem $crates -Recurse -Filter *.rs -File | Where-Object {
    $_.FullName -notmatch '\\tests\\' -and
    $_.Name -ne 'tests.rs' -and
    $_.Name -ne 'testutil.rs' -and
    $_.Name -ne 'build.rs'
}

$rows = @(); $tu = 0; $te = 0; $tp = 0
foreach ($f in $files) {
    $lines = @(Get-Content $f.FullName)
    $cut = $lines.Count
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i] -match '^\s*#\[cfg\(test\)\]' -or $lines[$i] -match '^\s*mod tests\b') { $cut = $i; break }
    }
    $prod = if ($cut -gt 0) { $lines[0..($cut - 1)] } else { @() }
    $txt = ($prod -join "`n")
    $u = ([regex]::Matches($txt, '\.unwrap\(\)')).Count
    $e = ([regex]::Matches($txt, '\.expect\(')).Count
    $p = ([regex]::Matches($txt, 'panic!\(')).Count
    if (($u + $e + $p) -gt 0) {
        $rows += [pscustomobject]@{ File = $f.FullName.Replace("$Repo\", ""); unwrap = $u; expect = $e; panic = $p }
        $tu += $u; $te += $e; $tp += $p
    }
}
$rows | Sort-Object @{ Expression = { $_.unwrap + $_.expect + $_.panic } } -Descending |
    Format-Table -AutoSize | Out-String | Write-Host

Check ("生产 unwrap 数 <= 基线 $BASELINE_UNWRAP") ($tu -le $BASELINE_UNWRAP) ("实计=$tu")
Check ("生产 expect 数 <= 基线 $BASELINE_EXPECT") ($te -le $BASELINE_EXPECT) ("实计=$te")
Check ("生产 panic 数 <= 基线 $BASELINE_PANIC") ($tp -le $BASELINE_PANIC) ("实计=$tp")

Write-Host ""
$color = if ($script:fail -eq 0) { "Green" } else { "Red" }
Write-Host ("== 结果：{0} PASS / {1} FAIL ==" -f $script:pass, $script:fail) -ForegroundColor $color
Write-Host "  若确属无害新增，确认后上调本脚本顶部 BASELINE_* 常量并写明原因。"
if ($script:fail -gt 0) { exit 1 } else { exit 0 }
