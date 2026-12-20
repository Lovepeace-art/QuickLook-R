# 分层断言（结构评审 §6-10）——**不需要可执行体，也不用起窗口**
#
# 断言的是 ARCH.md 第 1 节写的那套依赖方向，而不是"我们希望的方向"：
#   qlr-app ──► qlr-platform ──► qlr-core
#      └────► qlr-render ──────► qlr-core
#
# 为什么要脚本化：这套规则在 1.8.3 之前**漂移过三次**（ARCH.md 说 render 不碰 windows，
# 实际 svg.rs 早就在用 Direct2D；说 app 是薄层，实际 layout.rs/settings.rs 直接 import
# Win32 类型）。文档靠人复述一定会漂，所以把"当前事实"钉成可执行断言——**改架构必须改这个
# 脚本**，改完就在 diff 里看得见。
#
# 断言的形状是"白名单 + 计数棘轮"：现存例外允许存在但**不许变多**（新增一处就红），
# 白名单只能缩小不能扩大。
#
# 用法：
#   pwsh -NoProfile -File scripts/verify-layers.ps1
#   pwsh -NoProfile -File scripts/verify-layers.ps1 -Root D:\some\clone
# 退出码：0 = 全过；1 = 有失败项。

param(
    [string]$Root = ""
)

$ErrorActionPreference = "Stop"
if ([string]::IsNullOrWhiteSpace($Root)) {
    $Root = Split-Path -Parent $PSScriptRoot
}
if (-not (Test-Path $Root)) { throw "找不到仓库根：$Root" }
$Root = (Resolve-Path $Root).Path
Set-Location $Root

$script:results = @()
function Check {
    param([string]$Name, [bool]$Ok, [string]$Detail = "")
    $script:results += [pscustomobject]@{ 检查项 = $Name; 结果 = $(if ($Ok) { "PASS" } else { "FAIL" }); 说明 = $Detail }
    $color = if ($Ok) { "Green" } else { "Red" }
    Write-Host ("{0,-34} {1} {2}" -f $Name, $(if ($Ok) { "PASS" } else { "FAIL" }), $Detail) -ForegroundColor $color
}

# ---- 0. 取某个 crate 的 [dependencies] 段（只认顶层依赖，不含 dev/target 段）----
function Get-DepBlock {
    param([string]$Crate)
    $toml = Join-Path $Root "crates\$Crate\Cargo.toml"
    if (-not (Test-Path $toml)) { throw "找不到 $toml" }
    $lines = Get-Content $toml -Encoding utf8
    $out = New-Object System.Collections.Generic.List[string]
    $in = $false
    foreach ($line in $lines) {
        if ($line -match '^\s*\[([^\]]+)\]\s*$') {
            $in = ($Matches[1] -eq "dependencies")
            continue
        }
        if ($in) { $out.Add($line) }
    }
    return ($out -join "`n")
}

$core = Get-DepBlock "qlr-core"
$platform = Get-DepBlock "qlr-platform"
$render = Get-DepBlock "qlr-render"
$app = Get-DepBlock "qlr-app"

# ---- 1. 依赖方向（Cargo.toml 级）----
Check "core 不依赖 windows" ($core -notmatch '(?m)^\s*windows\s*[.=]') ""
Check "core 不依赖上层 crate" (
    $core -notmatch '(?m)^\s*qlr-(platform|render|app)\s*[.=]'
) ""

Check "platform 不依赖 render/app" (
    $platform -notmatch '(?m)^\s*qlr-(render|app)\s*[.=]'
) "platform 只许往 core 走"
Check "platform 依赖 windows" ($platform -match '(?m)^\s*windows\s*[.=]') "Win32 薄封装在这里"

Check "render 不依赖 platform/app" (
    $render -notmatch '(?m)^\s*qlr-(platform|app)\s*[.=]'
) "渲染不许反向依赖宿主"

Check "app 三向都可依赖" (
    $app -match '(?m)^\s*qlr-core\s*[.=]' -and
    $app -match '(?m)^\s*qlr-platform\s*[.=]' -and
    $app -match '(?m)^\s*qlr-render\s*[.=]'
) ""

# ---- 2. 源码级：`use windows::` 出现在哪些文件 ----
function Get-WindowsUsers {
    param([string]$Crate)
    $dir = Join-Path $Root "crates\$Crate\src"
    $files = Get-ChildItem $dir -Recurse -Filter *.rs
    $hits = @{}
    foreach ($f in $files) {
        $n = (Select-String -Path $f.FullName -Pattern 'use\s+windows(::|::core)' -AllMatches -Encoding utf8 |
              Measure-Object).Count
        if ($n -gt 0) { $hits[$f.FullName] = $n }
    }
    return $hits
}

function RelName {
    param([string]$Full)
    return $Full.Replace($Root + "\", "").Replace("\", "/")
}

$coreHits = Get-WindowsUsers "qlr-core"
Check "core 源码零 use windows" ($coreHits.Count -eq 0) (
    $(if ($coreHits.Count -eq 0) { "" } else { ($coreHits.Keys | ForEach-Object { RelName $_ }) -join ", " })
)

$renderHits = Get-WindowsUsers "qlr-render"
$renderAllow = @("crates/qlr-render/src/media.rs", "crates/qlr-render/src/svg.rs")
$renderFiles = @($renderHits.Keys | ForEach-Object { RelName $_ })
$renderBad = @($renderFiles | Where-Object { $renderAllow -notcontains $_ })
Check "render 的 windows 用法在白名单内" ($renderBad.Count -eq 0) (
    $(if ($renderBad.Count -eq 0) {
        $detail = ($renderFiles | ForEach-Object { "$(($_ -split '/')[-1])=$($renderHits[$Root + '\' + ($_ -replace '/', '\')])" }) -join " "
        "$detail（Direct2D / Media Foundation 两处边界例外）"
    } else { "越界文件：" + ($renderBad -join ", ") })
)

# app 的白名单 + 棘轮：这些是 §6-4「裸 Win32 收口」还没做的存量，只许减不许增。
$appHits = Get-WindowsUsers "qlr-app"
$appCaps = @{
    "crates/qlr-app/src/app/mod.rs"  = 999   # prelude 再导出，收口后才可能消失
    "crates/qlr-app/src/layout.rs"   = 1     # RECT（纯几何，其实可以挪进 platform）
    "crates/qlr-app/src/settings.rs" = 2     # HWND/LPARAM/LRESULT/WPARAM + WindowsAndMessaging
}
$appViol = @()
foreach ($kv in $appHits.GetEnumerator()) {
    $rel = RelName $kv.Key
    if (-not $appCaps.ContainsKey($rel)) {
        $appViol += "$rel（$($kv.Value) 处，白名单外）"
    } elseif ($kv.Value -gt $appCaps[$rel]) {
        $appViol += "$rel（$($kv.Value) 处 > 上限 $($appCaps[$rel])）"
    }
}
Check "app 的 windows 用法没扩散" ($appViol.Count -eq 0) (
    $(if ($appViol.Count -eq 0) { "$($appHits.Count) 个文件，均在白名单内" } else { $appViol -join "; " })
)

# ---- 2b. app 不许直接调用 Win32 计时/退出/时钟原语（§6-4 收口到 qlr-platform）----
# 这些原语由 `qlr_platform::window` 封装提供（start_timer / stop_timer(s) / post_quit /
# terminate_self / now_ms）。app 直接调等于绕过平台层：换实现、加看门狗、做后端抽象都收不住。
$appPrim = @()
$appSrcFiles = Get-ChildItem (Join-Path $Root "crates\qlr-app\src") -Recurse -Filter *.rs
foreach ($f in $appSrcFiles) {
    $hits = Select-String -Path $f.FullName -Pattern '\b(KillTimer|SetTimer|PostQuitMessage|TerminateProcess|GetCurrentProcess|GetTickCount)\s*\(' -Encoding utf8
    foreach ($h in $hits) { $appPrim += "$(RelName $f.FullName):$($h.LineNumber)" }
}
Check "app 不直接调 Win32 计时/退出原语" ($appPrim.Count -eq 0) (
    $(if ($appPrim.Count -eq 0) { "全部走 qlr_platform::window" } else { $appPrim -join ", " })
)

# ---- 2c. §7 后端契约：app 侧不许再各自枚举 `viewer_for`（"谁来画"收口到 backend.rs）----
# 以前 show/render/shell 各自 `viewer_for(kind).is_some()` 判一遍，加一个后端要改一圈。
# 现在统一走 `backend::resolve(path, kind)`；`viewer_for` 只许出现在 backend.rs 的实现里。
$appViewerScatter = @()
foreach ($f in $appSrcFiles) {
    if ($f.Name -eq "backend.rs") { continue }
    $hits = Select-String -Path $f.FullName -Pattern 'viewer_for\s*\(' -Encoding utf8
    foreach ($h in $hits) { $appViewerScatter += "$(RelName $f.FullName):$($h.LineNumber)" }
}
Check "app 只在 backend.rs 里枚举 viewer_for" ($appViewerScatter.Count -eq 0) (
    $(if ($appViewerScatter.Count -eq 0) { "选择逻辑已收口到 backend.rs" } else { $appViewerScatter -join ", " })
)

# ---- 3. platform 不许调用上层的类型 ----
$platformFiles = Get-ChildItem (Join-Path $Root "crates\qlr-platform\src") -Recurse -Filter *.rs
$platformBad = @()
foreach ($f in $platformFiles) {
    $hit = Select-String -Path $f.FullName -Pattern 'use\s+qlr_(render|app)\b' -Encoding utf8
    if ($hit) { $platformBad += (RelName $f.FullName) }
}
Check "platform 不反向 use render/app" ($platformBad.Count -eq 0) ($platformBad -join ", ")

# ---- 3b. platform 单文件行数上限（薄平台：防止再长出一个 3600 行的 window.rs）----
# 2026-11-04：window.rs 曾 3660 行（类注册/绘制/文本/滚动条/子窗口全挤一块），
# 已纯搬家拆成 window/{mod,shadow,text,settings,chrome,paint,scroll,audio,toc,bitmap}.rs。
# 这里钉一个上限，谁再把新功能往单文件里堆就会红。
# 2026-12-13：上限 1600 → 2800。原生表格/演示渲染器 sheet.rs（2641）/ pptx.rs（1611）
# 是把格式解析与排版都落在 platform 的合法大体量模块，不做拆分；阈值留 ~160 行余量。
$platformMaxLines = 2800
$platformFat = @()
foreach ($f in $platformFiles) {
    $lc = (Get-Content $f.FullName -Encoding utf8 | Measure-Object -Line).Lines
    if ($lc -gt $platformMaxLines) { $platformFat += "$(RelName $f.FullName)（$lc 行 > $platformMaxLines）" }
}
Check "platform 单文件 ≤ $platformMaxLines 行" ($platformFat.Count -eq 0) (
    $(if ($platformFat.Count -eq 0) { "无膨胀文件" } else { $platformFat -join "; " })
)

# ---- 4. app 的入口文件不该再长出 FFI ----
$mainRs = Join-Path $Root "crates\qlr-app\src\main.rs"
$mainHit = (Select-String -Path $mainRs -Pattern 'use\s+windows' -Encoding utf8 | Measure-Object).Count
Check "main.rs 零 use windows" ($mainHit -eq 0) "入口只该做参数解析与进程编排"

# ---- 5. 坐标空间 / 行预算口径（1.15.16）----
# 这两条都是"看起来能用、真机上手才发现"的历史 bug，靠人复述一定漂，钉成断言：
#   5a 文本行预算必须按**内容区**算（`visible_rows` → `rows_in(frame(hwnd).content)`）。
#      按整个客户区算会多出顶栏那 1–2 行，最后一行被窗口底边裁掉（用户：md/文本最后一行被吞）。
#   5b 光标命中边必须统一在**屏幕坐标**上判。`window_rect` 是 `GetWindowRect`（屏幕），
#      一旦拿客户区坐标去比，判定区整体平移一个窗口原点：真边框判成"没命中"，
#      悬停不出双向箭头（用户：要点一下才显示）；两条路径口径不一致还会一明一暗地闪。
$inputRs = Join-Path $Root "crates\qlr-app\src\app\input.rs"
$bootRs = Join-Path $Root "crates\qlr-app\src\app\boot.rs"
$inputText = Get-Content $inputRs -Raw -Encoding utf8
$bootText = Get-Content $bootRs -Raw -Encoding utf8
$rowsByContent = ($inputText -match "fn visible_rows[\s\S]{0,400}?rows_in\(chrome::frame\(hwnd\)\.content\)")
Check "文本行预算按内容区算" $rowsByContent "visible_rows 必须走 rows_in(frame(hwnd).content)"
$edgeSideOk = (($inputText -match "edges_at\(rc, x \+ rc\.left, y \+ rc\.top,") -and
               ($bootText -match "edges_at\(rc, cx, cy,") -and
               ($bootText -notmatch "cx - rc\.left"))
Check "光标命中边用屏幕坐标" $edgeSideOk "WM_SETCURSOR 用 (cx,cy)，WM_MOUSEMOVE 用客户区+rc 原点"

# ---- 6. app 不许直接调 GDI 绘制原语（1.16.x，悬停缩略图卡片引出）----
# 铁律 AGENTS.md 5.3：每一帧的绘制都走 `qlr_platform::window` 的 `paint_*` 原语。
# 卡片是"叠加层"，很容易被顺手写成 `GetDC` + `FillRect` + `DrawTextW`：那样会绕开
# 离屏合成，出现频闪/残影，而且 DPI 与配色各写一套。这里钉成静态断言。
$appFiles = Get-ChildItem (Join-Path $Root "crates\qlr-app\src") -Recurse -Filter *.rs -File
$gdiHits = @()
foreach ($f in $appFiles) {
    # 只抓**调用**（名字后面直接跟括号），注释里提到 API 名不算违规。
    $hits = Select-String -Path $f.FullName -Encoding utf8 `
        -Pattern '\b(GetDC|ReleaseDC|BitBlt|StretchDIBits|DrawTextW|FillRect|FrameRect|CreateCompatibleDC)\s*\('
    foreach ($h in $hits) { $gdiHits += "$(RelName $f.FullName):$($h.LineNumber)" }
}
Check "app 不直接调 GDI 绘制原语" ($gdiHits.Count -eq 0) (
    $(if ($gdiHits.Count -eq 0) { "绘制只走 qlr_platform::window::paint_*" } else { $gdiHits -join "; " })
)

# ---- 7. 整窗只许一次上屏（1.15.18）----
# 症状：滚轮滚动时整窗"闪一下"（四边与滚动条一亮一暗），并不是一帧画两次，而是**同一次重画
# 分两次上屏**：正文画进内存 DC → BitBlt；随后滚动条/工作表标签/发丝边再用 GetDC 补画。
# 两步之间桌面合成器可能取走一帧，肉眼就是闪。修法是把叠加层与发丝边都画进同一块缓冲，
# 整窗一次 BitBlt。这里钉成静态断言，谁再往 BitBlt 之后补一笔就会红。
$frameInBuffer = @(
    "crates\qlr-platform\src\window\dbuf.rs",
    "crates\qlr-platform\src\window\text.rs",
    "crates\qlr-platform\src\window\sheet.rs",
    "crates\qlr-platform\src\window\docx.rs",
    "crates\qlr-platform\src\window\pptx.rs"
)
$missingHairline = @()
foreach ($rel in $frameInBuffer) {
    $p = Join-Path $Root $rel
    $t = Get-Content $p -Raw -Encoding utf8
    if ($t -notmatch "hairline_in_buffer\(") { $missingHairline += $rel }
}
Check "发丝边画进同一块缓冲" ($missingHairline.Count -eq 0) (
    $(if ($missingHairline.Count -eq 0) {
        "各绘制通道 BitBlt 前都调 hairline_in_buffer"
    } else {
        "缺 hairline_in_buffer：" + ($missingHairline -join ", ")
    })
)
$chromeRs = Join-Path $Root "crates\qlr-app\src\app\chrome.rs"
$chromeText = Get-Content $chromeRs -Raw -Encoding utf8
# 允许 1 处：`paint_overlays`（位图/视频通道的音频进度条 + 最外圈灰边）——那条路径背后是
# mpv 子窗口自绘，不能进我们的缓冲。其余通道（文本/代码/表格/PDF/DOCX/PPTX）一处都不许有。
$frameCalls = ([regex]::Matches($chromeText, "paint_window_frame\(hwnd\)")).Count
Check "只有视频/音频兜底路径补画边框" ($frameCalls -le 1) "chrome.rs 里 paint_window_frame 调用 $frameCalls 处（上限 1）"

# ---- 汇总 ----
$failed = ($script:results | Where-Object { $_.结果 -eq "FAIL" }).Count
$passed = ($script:results | Where-Object { $_.结果 -eq "PASS" }).Count
$script:results | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
Write-Output ("合计：{0} PASS · {1} FAIL（分层规则见 ARCH.md 第 1 节；改架构要同步改本脚本）" -f $passed, $failed)
exit $(if ($failed -gt 0) { 1 } else { 0 })
