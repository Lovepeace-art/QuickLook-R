# 新格式端到端验证：PSD/PSB（原生图像解码）、EPUB（原生排版，归 HTML 族）、HTML（样式渲染）
#
# 这几类此前没有专门的 verify-*.ps1 断言（verify-pdf/media 只覆盖 PDF 与常规图片/音视频）。
# 本脚本靠日志 + PrintWindow 截图验证，不靠眼睛：
#   1. PSD/PSB：`SHOW … kind=image … plugin=-`（原生 psd crate 解码，不退回系统处理器），
#      `RENDER gen=1 image … ink>0`（画出来的不是空白），窗口像素非纯白，无 panic。
#   2. EPUB：`SHOW … kind=html … plugin=-`（归 HTML 排版族），`RENDER gen=1 html … ink>0`，
#      窗口非空白，无 panic。
#   3. HTML：`SHOW … kind=html`，`RENDER gen=1 html … ink>0`，窗口非空白，无 panic。
#
# 用法：
#   pwsh -NoProfile -File scripts/verify-newfmt.ps1
#   pwsh -NoProfile -File scripts/verify-newfmt.ps1 -Fixtures D:\samples          # 目录里自动找 *.psd/*.epub/*.html
#   pwsh -NoProfile -File scripts/verify-newfmt.ps1 -Psd a.psd -Epub b.epub -Html c.html
# 缺某类夹具时那一项 SKIP（不算失败）。
# 退出码：0 = 全过（含全 SKIP）；1 = 有失败项。
#
# 前置：夹具目录默认取 `$env:QLRUST_FIXTURES`，否则仓库旁的 `..\..\qlrust-dev`。

param(
    [string]$Exe = "target\release\qlrust.exe",
    [string]$OutDir = "..\_bench\newfmt",
    [string]$Fixtures = "",
    [string]$Psd = "",
    [string]$Epub = "",
    [string]$Html = "",
    [int]$ImageBudgetMs = 30000,
    [int]$HtmlBudgetMs = 15000
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Fixtures) {
    $Fixtures = if ($env:QLRUST_FIXTURES) { $env:QLRUST_FIXTURES } else { Join-Path $root "..\..\qlrust-dev" }
}

if (-not (Test-Path $Exe)) { throw "找不到可执行体：$Exe（先 cargo build --release）" }
$Exe = (Resolve-Path $Exe).Path
if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir -Force | Out-Null }
$OutDir = (Resolve-Path $OutDir).Path

# 便携模式（数据写在 exe 同目录）。副本放 %TEMP%：DSH 工作目录里的 exe 会被打 Low 完整性
# 标签，托盘 / Shell 预览 / UIPI 相关能力都会变（CONVENTIONS #29）。
$work = Join-Path $env:TEMP "qlrust-newfmt-verify"
if (Test-Path $work) {
    Get-Process qlrust -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 250
    Remove-Item $work -Recurse -Force
}
New-Item -ItemType Directory -Path $work -Force | Out-Null
$app = Join-Path $work "qlrust.exe"
Copy-Item $Exe $app
New-Item -ItemType File -Path (Join-Path $work "portable.lock") | Out-Null
$srcDlls = @(Get-ChildItem (Join-Path $root "target\release") -Filter "qlr_plugin_*.dll" -ErrorAction SilentlyContinue)
if ($srcDlls.Count -gt 0) {
    $dstPlugins = Join-Path $work "plugins"
    New-Item -ItemType Directory -Path $dstPlugins -Force | Out-Null
    $srcDlls | ForEach-Object { Copy-Item $_.FullName $dstPlugins -Force }
}
$logFile = Join-Path $work "UserData\logs\app.log"
New-Item -ItemType Directory -Path (Join-Path $work "UserData") -Force | Out-Null
'{"log_level":"debug"}' | Set-Content (Join-Path $work "UserData\config.json") -Encoding UTF8

Add-Type -Namespace NV -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumWinProc cb, IntPtr p);
public delegate bool EnumWinProc(IntPtr hWnd, IntPtr lParam);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f);
public struct RECT { public int L, T, R, B; }
'@

Add-Type -AssemblyName System.Drawing

$script:fail = 0
$script:pass = 0
$script:skip = 0

function Check { param([string]$Name, [bool]$Ok, [string]$Detail = "")
    if ($Ok) {
        $script:pass++
        Write-Host ("  PASS  {0}{1}" -f $Name, $(if ($Detail) { " — $Detail" } else { "" })) -ForegroundColor Green
    } else {
        $script:fail++
        Write-Host ("  FAIL  {0}{1}" -f $Name, $(if ($Detail) { " — $Detail" } else { "" })) -ForegroundColor Red
    }
}

function Skip { param([string]$Name, [string]$Why)
    $script:skip++
    Write-Host ("  SKIP  {0} — {1}" -f $Name, $Why) -ForegroundColor Yellow
}

function Get-Log {
    if (-not (Test-Path $logFile)) { return @() }
    try { return @(Get-Content $logFile -ErrorAction Stop) } catch { return @() }
}

function Start-Host {
    Get-Process qlrust -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 300
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $app
    $psi.WorkingDirectory = $work
    $psi.UseShellExecute = $false
    [void][System.Diagnostics.Process]::Start($psi)
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        if ((Get-Log | Select-String -SimpleMatch "壳层就绪" -Quiet)) { return $true }
        Start-Sleep -Milliseconds 100
    }
    return $false
}

function Send-File { param([string]$Path)
    $args = @{ CommandLine = ('"' + $app + '" "' + $Path + '"') }
    $r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments $args
    return ($null -ne $r.ProcessId)
}

function Find-Preview {
    $found = [IntPtr]::Zero
    $cb = [NV.Win+EnumWinProc] {
        param($h, $l)
        $sb = New-Object System.Text.StringBuilder 256
        [void][NV.Win]::GetClassName($h, $sb, 256)
        if ($sb.ToString() -eq "QLRust.PreviewWindow" -and [NV.Win]::IsWindowVisible($h)) {
            $script:found = $h
            return $false
        }
        return $true
    }
    $script:found = [IntPtr]::Zero
    [void][NV.Win]::EnumWindows($cb, [IntPtr]::Zero)
    return $script:found
}

# 截图非纯白占比（7px 网格采样）：空白/白底窗口会接近 0。
function Get-InkRatio { param([IntPtr]$Hwnd, [string]$Out)
    $r = New-Object NV.Win+RECT
    [void][NV.Win]::GetClientRect($Hwnd, [ref]$r)
    $w = $r.R - $r.L
    $h = $r.B - $r.T
    if ($w -lt 40 -or $h -lt 40) { return 0.0 }
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    [void][NV.Win]::PrintWindow($Hwnd, $hdc, 2)
    $g.ReleaseHdc($hdc)
    $g.Dispose()
    if ($Out) { $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png) }
    $hit = 0
    $total = 0
    for ($y = 3; $y -lt $h; $y += 7) {
        for ($x = 3; $x -lt $w; $x += 7) {
            $c = $bmp.GetPixel($x, $y)
            $total++
            if ($c.R -lt 240 -or $c.G -lt 240 -or $c.B -lt 240) { $hit++ }
        }
    }
    $bmp.Dispose()
    if ($total -eq 0) { return 0.0 }
    return [double]$hit / [double]$total
}

# 解析某夹具：起宿主 → 送文件 → 等 RENDER gen=<RenderKind> → 校验日志 + 截图。
# $Kind      = SHOW 行的类别名（image/html），来自 format.rs 的 Kind::name。
# $RenderKind = 画布种类 token：位图类（PSD）出 "bitmap"，文本排版类（EPUB/HTML）出 "text"。
#   注意：`ink` 对位图是"非背景像素数"，对文本画布是"行数"——两者 >0 都说明画出了内容。
function Test-Format { param(
    [string]$Label, [string]$Path, [string]$Kind, [string]$RenderKind, [string]$ShotName, [int]$BudgetMs
)
    $before = (Get-Log).Count
    if (-not (Start-Host)) { throw "宿主没起来（$Label 轮）" }
    [void](Send-File $Path)
    $deadline = (Get-Date).AddMilliseconds($BudgetMs)
    $renderRe = "RENDER gen=\d+ $RenderKind "
    $hit = $null
    while ((Get-Date) -lt $deadline) {
        $hit = (Get-Log | Select-Object -Skip $before | Select-String -Pattern $renderRe | Select-Object -Last 1)
        if ($hit) { break }
        Start-Sleep -Milliseconds 120
    }
    $text = ((Get-Log | Select-Object -Skip $before) -join "`n")

    $ink = -1
    if ($hit) {
        # 解析 ink 与 elapsed
        $ms = -1
        $mm = [regex]::Match($hit.Line, 'ink=(\d+).*?elapsed=(\d+)ms')
        if ($mm.Success) { $ink = [long]$mm.Groups[1].Value; $ms = [int]$mm.Groups[2].Value }
        Check ("{0} 出帧（RENDER gen … {1}）" -f $Label, $RenderKind) $true ("ink={0} elapsed={1}ms" -f $ink, $ms)
        Check ("{0} 画面非空白（ink>0）" -f $Label) ($ink -gt 0) ("ink={0}" -f $ink)
    } else {
        Check ("{0} 出帧（{1}ms 内等到 RENDER gen … {2}）" -f $Label, $BudgetMs, $RenderKind) $false
    }

    # SHOW 行：kind 正确、renderable=true、走原生（plugin=-）
    $showOk = ($text -match ("kind=" + [regex]::Escape($Kind) + " renderable=true plugin=-"))
    Check ("{0} 原生接管（SHOW kind={1} renderable=true plugin=-）" -f $Label, $Kind) $showOk
    Check ("{0} 没有退回系统处理器（无 SHELL 预览已接管）" -f $Label) (-not ($text -match "SHELL 预览已接管"))

    # 截图非纯白（截图本身就证明"画面有内容"）
    $hwnd = Find-Preview
    if ($hwnd -ne [IntPtr]::Zero) {
        $shot = Join-Path $OutDir $ShotName
        $ratio = Get-InkRatio $hwnd $shot
        Check ("{0} 窗口像素非纯白（>0.01）" -f $Label) ($ratio -gt 0.01) ("ratio={0:N3} → {1}" -f $ratio, $shot)
    } else {
        Skip ("{0} 窗口像素" -f $Label) "没拿到窗口句柄"
    }

    Check ("{0} 没有 panic" -f $Label) (-not ($text -match "panic"))
    Get-Process qlrust -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 200
}

Write-Host "== 新格式端到端验证（PSD / EPUB / HTML）==" -ForegroundColor Cyan
Write-Host "exe=$Exe"
Write-Host "fixtures=$Fixtures"
Write-Host ""

# ---------- 夹具解析 ----------
function First-ByExt { param([string]$Dir, [string]$Ext)
    if (-not (Test-Path $Dir)) { return "" }
    $f = Get-ChildItem -Path $Dir -Filter "*.$Ext" -File -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($f) { return $f.FullName }
    return ""
}
if (-not $Psd)  { $Psd  = First-ByExt $Fixtures "psd"; if (-not $Psd) { $Psd = First-ByExt $Fixtures "psb" } }
if (-not $Epub) { $Epub = First-ByExt $Fixtures "epub" }
if (-not $Html) { $Html = First-ByExt $Fixtures "html" }

# ---------- 1) PSD / PSB：原生图像解码 ----------
Write-Host "-- PSD / PSB（原生图像解码）--" -ForegroundColor DarkCyan
if (-not $Psd -or -not (Test-Path $Psd)) {
    Skip "PSD 原生图像" "缺 *.psd/*.psb 夹具（用 -Psd 指定或放 $Fixtures）"
} else {
    $size = (Get-Item $Psd).Length
    Write-Host ("  夹具：{0}（{1:N1} MB）" -f (Split-Path -Leaf $Psd), ($size / 1MB))
    Test-Format -Label "PSD" -Path $Psd -Kind "image" -RenderKind "bitmap" -ShotName "psd.png" -BudgetMs $ImageBudgetMs
}

# ---------- 2) EPUB：原生排版（归 HTML 族）----------
Write-Host "-- EPUB（原生排版，归 HTML 族）--" -ForegroundColor DarkCyan
if (-not $Epub -or -not (Test-Path $Epub)) {
    Skip "EPUB 原生排版" "缺 *.epub 夹具（用 -Epub 指定或放 $Fixtures）"
} else {
    $size = (Get-Item $Epub).Length
    Write-Host ("  夹具：{0}（{1:N1} MB）" -f (Split-Path -Leaf $Epub), ($size / 1MB))
    Test-Format -Label "EPUB" -Path $Epub -Kind "html" -RenderKind "text" -ShotName "epub.png" -BudgetMs $HtmlBudgetMs
}

# ---------- 3) HTML：样式渲染 ----------
Write-Host "-- HTML（样式渲染）--" -ForegroundColor DarkCyan
if (-not $Html -or -not (Test-Path $Html)) {
    Skip "HTML 样式渲染" "缺 *.html 夹具（用 -Html 指定或放 $Fixtures）"
} else {
    Write-Host ("  夹具：{0}（{1:N1} KB）" -f (Split-Path -Leaf $Html), ((Get-Item $Html).Length / 1KB))
    Test-Format -Label "HTML" -Path $Html -Kind "html" -RenderKind "text" -ShotName "html.png" -BudgetMs $HtmlBudgetMs
}

Write-Host ""
Write-Host ("== 结果：{0} PASS / {1} FAIL / {2} SKIP ==" -f $script:pass, $script:fail, $script:skip) -ForegroundColor Cyan
if ($script:fail -gt 0) { exit 1 }
exit 0
