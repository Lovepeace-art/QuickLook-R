# 文件夹预览（1.15.15）的端到端验证：真进程 + PrintWindow 截图 + 日志断言。
#
#   pwsh -NoProfile -File scripts/verify-folder.ps1 -Exe target\release\qlrust.exe -OutDir ..\_bench\folder
#
# 断言优先读日志里的稳定字符串（`FOLDER …`、`ARCHIVE 点击 …`、`ARCHIVE 滚动 …`），
# 其次才是像素（三列、行图标、底栏文字）。截图一律 PrintWindow(PW_RENDERFULLCONTENT)，
# 不用 CopyFromScreen（CONVENTIONS #54）。
param(
    [string]$Exe = "target\release\qlrust.exe",
    [string]$OutDir = "verify-folder-out"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) { throw "找不到可执行体：$Exe（先 cargo build --release）" }
$Exe = (Resolve-Path $Exe).Path
if (-not (Test-Path $OutDir)) { New-Item -ItemType Directory -Path $OutDir -Force | Out-Null }
$OutDir = (Resolve-Path $OutDir).Path

# 便携模式（数据写在 exe 同目录）。副本放在 %TEMP%：DSH 工作目录里的 exe 会被打 Low
# 完整性标签，托盘/Shell 相关能力会被 UIPI 拒（CONVENTIONS #29）。
$work = Join-Path $env:TEMP "qlrust-folder-verify"
if (Test-Path $work) {
    Get-Process qlrust -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 250
    Remove-Item $work -Recurse -Force
}
New-Item -ItemType Directory -Path $work -Force | Out-Null
$app = Join-Path $work "qlrust.exe"
Copy-Item $Exe $app
New-Item -ItemType File -Path (Join-Path $work "portable.lock") | Out-Null
$logFile = Join-Path $work "UserData\logs\app.log"
New-Item -ItemType Directory -Path (Join-Path $work "UserData") -Force | Out-Null
# 点击/展开/滚动/懒加载的证据都在 debug 级日志里，先落一份 debug 配置再启动。
'{"log_level":"debug"}' | Set-Content (Join-Path $work "UserData\config.json") -Encoding UTF8

Add-Type -Namespace FV -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumWinProc cb, IntPtr p);
public delegate bool EnumWinProc(IntPtr hWnd, IntPtr lParam);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(int f, int dx, int dy, int d, UIntPtr e);
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr hdc, uint f);
[DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
public struct RECT { public int L, T, R, B; }
public struct POINT { public int X, Y; }
'@

function Start-Qlr { param([string[]]$ArgList = @())
    $cmd = '"' + $app + '"'
    if ($ArgList.Count -gt 0) { $cmd += " " + (($ArgList | ForEach-Object { '"' + $_ + '"' }) -join " ") }
    $r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $cmd }
    if ($r.ReturnValue -ne 0) { throw "WMI 创建进程失败，ReturnValue=$($r.ReturnValue)" }
    [int]$r.ProcessId
}

function Get-Preview {
    $script:found = [IntPtr]::Zero
    $cb = [FV.Win+EnumWinProc]{
        param($h, $l)
        if ([FV.Win]::IsWindowVisible($h)) {
            $sb = [System.Text.StringBuilder]::new(256)
            [void][FV.Win]::GetClassName($h, $sb, 256)
            if ($sb.ToString() -eq "QLRust.PreviewWindow") { $script:found = $h; return $false }
        }
        return $true
    }
    [void][FV.Win]::EnumWindows($cb, [IntPtr]::Zero)
    $script:found
}

$results = [System.Collections.Generic.List[object]]::new()
function Check { param([string]$Name, [bool]$Ok, [string]$Detail = "")
    $results.Add([pscustomobject]@{ 检查 = $Name; 结果 = $(if ($Ok) { "PASS" } else { "FAIL" }); 细节 = $Detail }) }

function Read-Log { if (Test-Path $logFile) { Get-Content $logFile -Raw } else { "" } }

function Wait-Log { param([string]$Pattern, [int]$TimeoutMs = 4000)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if ((Read-Log) -match $Pattern) { return $true }
        Start-Sleep -Milliseconds 60
    }
    return $false
}

# 窗口一半在屏幕外时 PrintWindow 只拿到可见部分，会掺上一帧的"幽灵"（#129）。
function Normalize-Position { param([IntPtr]$Hwnd)
    $r = New-Object FV.Win+RECT
    [void][FV.Win]::GetWindowRect($Hwnd, [ref]$r)
    $sw = [FV.Win]::GetSystemMetrics(0)
    $sh = [FV.Win]::GetSystemMetrics(1)
    if ($r.R -gt $sw -or $r.B -gt $sh -or $r.L -lt 0 -or $r.T -lt 0) {
        $w = $r.R - $r.L
        $h = $r.B - $r.T
        [void][FV.Win]::SetWindowPos($Hwnd, [IntPtr]::Zero, 60, 40, $w, $h, 0x0004)
        Start-Sleep -Milliseconds 250
    }
}

function Save-Shot { param([IntPtr]$Hwnd, [string]$Name)
    Add-Type -AssemblyName System.Drawing
    $r = New-Object FV.Win+RECT
    [void][FV.Win]::GetWindowRect($Hwnd, [ref]$r)
    $w = $r.R - $r.L; $h = $r.B - $r.T
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    [void][FV.Win]::PrintWindow($Hwnd, $hdc, 2)   # 2 = PW_RENDERFULLCONTENT
    $g.ReleaseHdc($hdc)
    $file = Join-Path $OutDir $Name
    $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    $file
}

# 行高/顶栏高度必须和 `window::list_row_height()` / `window::CHROME_HEIGHT` 对得上：
# 这里只用来算"点第几行"，数值不对会在日志里立刻看出来（点错行 → 名字对不上）。
$rowHeight = 26
$chromeHeight = 30
$paddingTop = 16
function Click-Row { param([IntPtr]$Hwnd, [int]$Row)
    $pt = New-Object FV.Win+POINT
    [void][FV.Win]::ClientToScreen($Hwnd, [ref]$pt)
    $y = $pt.Y + $chromeHeight + $paddingTop + ($Row * $rowHeight) + [int]($rowHeight / 2)
    [void][FV.Win]::SetCursorPos($pt.X + 120, $y)
    Start-Sleep -Milliseconds 180
    [void][FV.Win]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 120
    [void][FV.Win]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 350
}

# ---- 0. 清理 + 夹具 ----
Get-Process qlrust -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 250
$fixtures = Join-Path $work "fixtures"
New-Item -ItemType Directory -Path $fixtures -Force | Out-Null

# 顶层：2 个目录（assets / src）+ 7 个文件 = 9 行。
$tree = Join-Path $fixtures "tree"
New-Item -ItemType Directory -Path $tree -Force | Out-Null
foreach ($n in "readme.md", "notes.txt", "data.csv", "build.log", "song.mp3", "pic.png", "doc.pdf") {
    Set-Content -Path (Join-Path $tree $n) -Value ("x" * 200) -Encoding ASCII
}
$srcDir = Join-Path $tree "src"
New-Item -ItemType Directory -Path $srcDir -Force | Out-Null
foreach ($n in "main.rs", "lib.rs") { Set-Content -Path (Join-Path $srcDir $n) -Value "fn main() {}" -Encoding ASCII }
New-Item -ItemType Directory -Path (Join-Path $srcDir "nested") -Force | Out-Null
Set-Content -Path (Join-Path $srcDir "nested\deep.txt") -Value "deep" -Encoding ASCII
$assetsDir = Join-Path $tree "assets"
New-Item -ItemType Directory -Path $assetsDir -Force | Out-Null
Set-Content -Path (Join-Path $assetsDir "logo.svg") -Value "<svg/>" -Encoding ASCII

# 滚动夹具：40 个文件，一屏放不下。
$many = Join-Path $fixtures "many"
New-Item -ItemType Directory -Path $many -Force | Out-Null
1..40 | ForEach-Object { Set-Content -Path (Join-Path $many ("f{0:d2}.txt" -f $_)) -Value ("y" * ($_ * 4)) -Encoding ASCII }

# 隐藏文件不该出现在列表里。
$hiddenRoot = Join-Path $fixtures "hidden"
New-Item -ItemType Directory -Path $hiddenRoot -Force | Out-Null
Set-Content -Path (Join-Path $hiddenRoot "visible.txt") -Value "v" -Encoding ASCII
$hiddenFile = Join-Path $hiddenRoot "secret.txt"
Set-Content -Path $hiddenFile -Value "s" -Encoding ASCII
[System.IO.File]::SetAttributes($hiddenFile, [System.IO.FileAttributes]::Hidden)

# ---- 1. 冷启动 + 打开文件夹 ----
$hostPid = Start-Qlr
Start-Sleep -Milliseconds 900
Start-Qlr -ArgList @($tree) | Out-Null
Check "文件夹进内置列表视图" (Wait-Log "SHOW archive .*tree" 5000) ""

$text = Read-Log
Check "只摊开一层（顶层 9 行）" ($text -match "FOLDER 2 个文件夹 · 7 个文件 · .*（顶层 9 行）")

$hwnd = Get-Preview
Check "预览窗口可见" ($hwnd -ne [IntPtr]::Zero)
if ($hwnd -eq [IntPtr]::Zero) { $results | Format-Table -AutoSize; exit 1 }
Normalize-Position -Hwnd $hwnd
Start-Sleep -Milliseconds 250
$shot1 = Save-Shot -Hwnd $hwnd -Name "01-tree.png"

Add-Type -AssemblyName System.Drawing
$img = [System.Drawing.Bitmap]::new($shot1)
$hasName = $false; $hasSize = $false; $hasTime = $false; $hasIcon = $false; $hasFooter = $false
for ($y = 40; $y -lt [Math]::Min($img.Height, 400); $y++) {
    for ($x = 20; $x -lt 200; $x++) { if ($img.GetPixel($x, $y).R -lt 120) { $hasName = $true } }
    for ($x = 600; $x -lt 700; $x++) { if ($img.GetPixel($x, $y).R -lt 200) { $hasSize = $true } }
    for ($x = 700; $x -lt 860; $x++) { if ($img.GetPixel($x, $y).R -lt 200) { $hasTime = $true } }
    # 行图标带：缩进 16 + 折叠标记 12 = 28 起，16px 宽。文件夹图标是黄的，整屏只有图标是黄的。
    for ($x = 26; $x -lt 50; $x++) {
        $p = $img.GetPixel($x, $y)
        if ($p.R -gt 190 -and $p.G -gt 140 -and $p.B -lt 130) { $hasIcon = $true }
    }
}
$footerTop = $img.Height - 30
for ($y = $footerTop; $y -lt $img.Height - 2; $y++) {
    # 底栏文字是浅灰（LineNumber 色 ≈#9A9A9A），阈值别卡太死；窗口描边是 #C8C8C8 更浅。
    for ($x = 12; $x -lt 320; $x++) { if ($img.GetPixel($x, $y).R -lt 190) { $hasFooter = $true } }
}
$img.Dispose()
Check "列表三列都画出来了" ($hasName -and $hasSize -and $hasTime) ("名字={0} 大小={1} 时间={2} 截图={3}" -f $hasName, $hasSize, $hasTime, $shot1)
Check "行图标画出来了（文件夹黄图标）" $hasIcon $shot1
Check "底栏有统计文字" $hasFooter $shot1

# ---- 2. 点目录行：懒加载 + 展开 / 折叠（第 0 行是 assets）----
Click-Row -Hwnd $hwnd -Row 0
$expanded = Wait-Log "ARCHIVE 点击 assets/ 展开=true" 2500
Check "点目录行展开" $expanded
Check "展开时按需读子目录（FOLDER 展开）" (Wait-Log "FOLDER 展开 .*assets" 2500)
Start-Sleep -Milliseconds 250
$shot2 = Save-Shot -Hwnd $hwnd -Name "02-expanded.png"
Check "展开后行数变多（9 → 10 行）" ((Read-Log) -match "ARCHIVE 点击 assets/ 展开=true（共 10 行")

Click-Row -Hwnd $hwnd -Row 0
Check "再点同目录折叠" (Wait-Log "ARCHIVE 点击 assets/ 展开=false" 2500)
Start-Sleep -Milliseconds 250
$shot3 = Save-Shot -Hwnd $hwnd -Name "03-collapsed.png"
Check "折叠后画面与展开时不同" ((Get-FileHash $shot2).Hash -ne (Get-FileHash $shot3).Hash)

# ---- 3. 隐藏文件不出现 ----
$before = (Read-Log).Length
Start-Qlr -ArgList @($hiddenRoot) | Out-Null
Start-Sleep -Milliseconds 1200
$hiddenLog = (Read-Log).Substring($before)
Check "隐藏文件被过滤（只列 1 个文件）" ($hiddenLog -match "FOLDER 0 个文件夹 · 1 个文件")

# ---- 4. 滚轮按行滚动 ----
Start-Qlr -ArgList @($many) | Out-Null
Start-Sleep -Milliseconds 1200
$hwnd = Get-Preview
Normalize-Position -Hwnd $hwnd
Start-Sleep -Milliseconds 250
$shotA = Save-Shot -Hwnd $hwnd -Name "04-many-top.png"
& $app --wheel -720 2>&1 | Out-Null
Check "滚轮按行滚动" (Wait-Log "ARCHIVE 滚动" 2500)
Start-Sleep -Milliseconds 350
$shotB = Save-Shot -Hwnd $hwnd -Name "05-many-scrolled.png"
Check "滚动前后画面不同" ((Get-FileHash $shotA).Hash -ne (Get-FileHash $shotB).Hash)

# ---- 5. 盘符根不接管（和原版 FolderViewer 一致）----
$beforeRoot = (Read-Log).Length
# 注意别写 "C:\"：WMI 的命令行里 `\` 会把结尾引号转义掉，路径会被拼成 cwd 的子路径。
Start-Qlr -ArgList @("C:/") | Out-Null
Check "盘符根被拒绝（不画列表）" (Wait-Log "SHOW 拒绝 kind=folder" 3000)
$rootLog = (Read-Log).Substring($beforeRoot)
Check "盘符根没进列表视图" ($rootLog -notmatch "SHOW archive")

# ---- 6. 收尾 ----
& $app --quit 2>&1 | Out-Null
Start-Sleep -Milliseconds 600

$results | Format-Table -AutoSize
$failed = ($results | Where-Object { $_.结果 -eq "FAIL" }).Count
$passed = ($results | Where-Object { $_.结果 -eq "PASS" }).Count
Write-Output ("合计：{0} PASS · {1} FAIL（截图在 {2}）" -f $passed, $failed, $OutDir)
exit $(if ($failed -gt 0) { 1 } else { 0 })
