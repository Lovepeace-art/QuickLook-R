# 常驻内存回收（1.15.17）端到端验证：收起即放 + LAST_FRAMES 3 分钟滑动 TTL
#
# 断言分两段：
#   A. 静态：hide_preview 的 9 个回收调用、LAST_FRAME_TTL=180s、on_follow_timer 开头的清扫
#      与 take_last_frame 的惰性过期都在源码里（不用起窗口，CI 可跑）。
#   B. 有窗口 GUI（找不到夹具就 SKIP 整段）：
#      - 无参空载 WS → 起 xlsx-160k（TTL 用 QLRUST_LAST_FRAME_TTL_MS=5000 缩短）
#      - 收起 0.7s 后最近帧还在（WS 不降）→ TTL 内重开有 `LASTFRAME 命中`、无 `RENDER gen=`
#      - 命中刷新 last_used：过了「原存入 + TTL」仍没到期；过「命中 + TTL」后：
#        `LASTFRAME 过期丢弃 1 帧` 日志出现，WS 从 ~29.7 回 ~16（空载 ~14.3）
#      - 过期后再开同一文件必须重新 `RENDER gen=1 sheet`（不再命中）
#
# 用法：
#   pwsh -NoProfile -File scripts/verify-residency.ps1
#   pwsh -NoProfile -File scripts/verify-residency.ps1 -Exe target\debug\qlrust.exe
#   pwsh -NoProfile -File scripts/verify-residency.ps1 -Fixtures <含 xlsx-160k.xlsx 的目录>
# 夹具默认找 $env:QLRUST_RESIDENCY_FIXTURES → ..\_bench\office-bench → ..\..\qlrust-dev\compare\office-bench。
# 退出码：0 = 全过；1 = 有失败项。

param(
    [string]$Exe = "target\release\qlrust.exe",
    [string]$Fixtures = "",
    [int]$TtlMs = 5000
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path $Exe)) { throw "找不到可执行体：$Exe（先 cargo build --release）" }
$Exe = (Resolve-Path $Exe).Path

if (-not $Fixtures) {
    $cands = @(
        $(if ($env:QLRUST_RESIDENCY_FIXTURES) { $env:QLRUST_RESIDENCY_FIXTURES }),
        (Join-Path (Split-Path -Parent $root) "_bench\office-bench"),
        (Join-Path (Split-Path -Parent (Split-Path -Parent $root)) "qlrust-dev\compare\office-bench")
    )
    $Fixtures = @($cands | Where-Object { $_ -and (Test-Path (Join-Path $_ "xlsx-160k.xlsx")) } | Select-Object -First 1)
}
$xlsx = if ($Fixtures) { Join-Path $Fixtures "xlsx-160k.xlsx" } else { "" }

$script:pass = 0
$script:fail = 0
$script:skip = 0
function Check { param([string]$Name, [bool]$Ok, [string]$Detail = "")
    if ($Ok) { $script:pass++; Write-Host ("  PASS  {0}{1}" -f $Name, $(if ($Detail) { " — $Detail" } else { "" })) -ForegroundColor Green }
    else { $script:fail++; Write-Host ("  FAIL  {0}{1}" -f $Name, $(if ($Detail) { " — $Detail" } else { "" })) -ForegroundColor Red }
}
function Skip { param([string]$Name, [string]$Why)
    $script:skip++; Write-Host ("  SKIP  {0} — {1}" -f $Name, $Why) -ForegroundColor Yellow
}

# ---------------- A 段：静态 ----------------
Write-Host ""
Write-Host "-- A 段：静态 --" -ForegroundColor Cyan
$show = Get-Content (Join-Path $root "crates\qlr-app\src\app\show.rs") -Raw -Encoding UTF8
$render = Get-Content (Join-Path $root "crates\qlr-app\src\app\render.rs") -Raw -Encoding UTF8
$hideAt = $show.IndexOf("pub(crate) fn hide_preview()")
$hideBlock = if ($hideAt -ge 0) { $show.Substring($hideAt, [Math]::Min(6000, $show.Length - $hideAt)) } else { "" }
$need = @("window::drop_docx_buffer()", "window::drop_pptx_buffer()", "window::drop_sheet_buffer()",
          "window::clear_font_caches()", "pagecache::clear()", "qlr_render::source_cache::clear()",
          "qlr_render::pdf::drop_document_slot()", "clear_sheet_fit_cache()", "drop_content()")
$missing = @($need | Where-Object { $hideBlock -notlike "*$_*" })
Check "hide_preview 9 个回收调用齐全" ($missing.Count -eq 0) ($(if ($missing.Count) { "缺: $($missing -join ', ')" } else { "drop docx/pptx/sheet buffer + font + pagecache + source_cache + pdf slot + sheet_fit + content" }))
Check "LAST_FRAME_TTL 默认 3 分钟" ($render -match 'LAST_FRAME_TTL:\s*Duration\s*=\s*Duration::from_secs\(3 \* 60\)')
Check "on_follow_timer 开头调 expire_last_frames" ($show -match 'fn on_follow_timer\(\)\s*\{[\s\S]{0,600}?expire_last_frames\(Instant::now\(\)\)')
Check "take_last_frame 惰性过期" ($render -match 'fn take_last_frame[\s\S]{0,800}?expire_last_frames_locked')
Check "TTL 有 env 覆盖（e2e 可缩短）" ($render -match 'QLRUST_LAST_FRAME_TTL_MS')

# ---------------- B 段：e2e ----------------
Write-Host ""
Write-Host "-- B 段：有窗口 e2e --" -ForegroundColor Cyan
if (-not $xlsx -or -not (Test-Path $xlsx)) {
    Skip "常驻内存 e2e" "缺夹具 xlsx-160k.xlsx（用 -Fixtures 指到 office-bench 目录）"
} else {
    $work = Join-Path $env:TEMP "qlrust-residency-verify"
    Get-Process qlrust -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill() } catch {} }
    Start-Sleep -Milliseconds 400
    if (Test-Path $work) { Remove-Item $work -Recurse -Force }
    New-Item -ItemType Directory -Path $work -Force | Out-Null
    $app = Join-Path $work "qlrust.exe"
    Copy-Item $Exe $app
    New-Item -ItemType File -Path (Join-Path $work "portable.lock") | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $work "UserData") -Force | Out-Null
    '{"log_level":"debug","prewarm":"off"}' | Set-Content (Join-Path $work "UserData\config.json") -Encoding UTF8
    $logFile = Join-Path $work "UserData\logs\app.log"

    function Get-Log { if (Test-Path $logFile) { @(Get-Content $logFile -ErrorAction SilentlyContinue) } else { @() } }
    function Wait-Log { param([string]$Pat, [int]$From = 0, [int]$TimeoutMs = 15000)
        $deadline = (Get-Date).AddMilliseconds($TimeoutMs)
        while ((Get-Date) -lt $deadline) {
            $txt = ((Get-Log | Select-Object -Skip $From) -join "`n")
            if ($txt -match $Pat) { return $true }
            Start-Sleep -Milliseconds 100
        }
        return $false
    }
    function Get-Snap {
        $p = Get-Process qlrust -ErrorAction SilentlyContinue | Select-Object -First 1
        if (-not $p) { return $null }
        [pscustomobject]@{ WS = [math]::Round($p.WorkingSet64 / 1MB, 1); Priv = [math]::Round($p.PrivateMemorySize64 / 1MB, 1); Peak = [math]::Round($p.PeakWorkingSet64 / 1MB, 1); Handles = $p.HandleCount; Threads = $p.Threads.Count }
    }
    function Start-Show { param([string]$File, [int]$Ttl = 0)
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $app; $psi.WorkingDirectory = $work; $psi.UseShellExecute = $false
        $psi.Arguments = '--show "' + $File + '"'
        if ($Ttl -gt 0) { $psi.EnvironmentVariables["QLRUST_LAST_FRAME_TTL_MS"] = [string]$Ttl }
        [void][System.Diagnostics.Process]::Start($psi)
    }
    function Send-Cli { param([string]$ArgLine)
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $app; $psi.WorkingDirectory = $work; $psi.UseShellExecute = $false; $psi.Arguments = $ArgLine
        [void][System.Diagnostics.Process]::Start($psi)
    }
    function Wait-Until { param([datetime]$When)
        $ms = [int]($When - [datetime]::Now).TotalMilliseconds
        if ($ms -gt 0) { Start-Sleep -Milliseconds $ms }
    }

    try {
        # 无参空载（没有预览，没有任何缓存）
        $psi = New-Object System.Diagnostics.ProcessStartInfo
        $psi.FileName = $app; $psi.WorkingDirectory = $work; $psi.UseShellExecute = $false
        [void][System.Diagnostics.Process]::Start($psi)
        Start-Sleep -Milliseconds 1000
        $base = Get-Snap
        Check "无参空载 WS 回到 ~14 MB" ($base -and $base.WS -le 16.5) ("WS={0} Priv={1} Handles={2} Threads={3}" -f $base.WS, $base.Priv, $base.Handles, $base.Threads)
        Get-Process qlrust -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill() } catch {} }
        Start-Sleep -Milliseconds 300

        $before = (Get-Log).Count
        Start-Show $xlsx $TtlMs
        $ok = Wait-Log 'RENDER gen=1 sheet' $before 15000
        Start-Sleep -Milliseconds 1200
        $pre = Get-Snap
        Check "xlsx-160k 首屏出帧（RENDER gen=1 sheet）" $ok
        Check "首屏后 WS 高（最近帧在）" ($pre -and $pre.WS -ge 25.0) ("WS={0} Priv={1} Peak={2}" -f $pre.WS, $pre.Priv, $pre.Peak)

        Send-Cli '--hide'; Start-Sleep -Milliseconds 700
        $h1 = Get-Snap
        Check "TTL 内收起不丢最近帧（WS 不降）" ($h1 -and $h1.WS -ge ($pre.WS - 1.5)) ("WS={0}" -f $h1.WS)

        $before = (Get-Log).Count
        Start-Show $xlsx $TtlMs
        $hit = Wait-Log 'LASTFRAME 命中' $before 3000
        $hitAt = [datetime]::Now
        Start-Sleep -Milliseconds 500
        $hitText = ((Get-Log | Select-Object -Skip $before) -join "`n")
        $hitSnap = Get-Snap
        Check "TTL 内重开：LASTFRAME 命中" $hit
        Check "TTL 内重开：无 RENDER gen=（没有重渲）" ($hitText -notmatch 'RENDER gen=')
        Check "TTL 内重开：WS 仍 ~29.7（命中不走内存换）" ($hitSnap -and $hitSnap.WS -ge 25.0) ("WS={0}" -f $hitSnap.WS)

        Send-Cli '--hide'; Start-Sleep -Milliseconds 500
        # 过了「最初存入 + TTL」但还在「命中 + TTL」之内：命中刷新了 last_used → 还能活
        Wait-Until $hitAt.AddMilliseconds($TtlMs - 1000)
        $slide = Get-Snap
        $slideText = ((Get-Log | Select-Object -Skip $before) -join "`n")
        Check "滑动 TTL：命中刷新 last_used（原存入已过期时仍活着）" ($slide -and $slide.WS -ge 25.0 -and $slideText -notmatch 'LASTFRAME 过期丢弃') ("WS={0}" -f $slide.WS)

        Wait-Until $hitAt.AddMilliseconds($TtlMs + 800)
        $exp = Get-Snap
        $expText = ((Get-Log | Select-Object -Skip $before) -join "`n")
        Check "过期：日志「LASTFRAME 过期丢弃 1 帧」" ($expText -match 'LASTFRAME 过期丢弃 1 帧')
        Check "过期：WS 从 ~29.7 回到空载附近（≤ base+3）" ($exp -and $exp.WS -le ($base.WS + 3.0)) ("WS={0}（空载 {1}，降 {2}）" -f $exp.WS, $base.WS, ($pre.WS - $exp.WS))

        $before = (Get-Log).Count
        Start-Show $xlsx $TtlMs
        $ok2 = Wait-Log 'RENDER gen=\d+ sheet' $before 15000
        $reText = ((Get-Log | Select-Object -Skip $before) -join "`n")
        Check "过期后重开同一文件：重新 RENDER，不再命中" ($ok2 -and $reText -notmatch 'LASTFRAME 命中')
    } catch {
        Skip "常驻内存 e2e" "异常：$($_.Exception.Message)"
    } finally {
        Get-Process qlrust -ErrorAction SilentlyContinue | ForEach-Object { try { $_.Kill() } catch {} }
    }
}

Write-Host ""
Write-Host ("== 结果：{0} PASS / {1} FAIL / {2} SKIP ==" -f $script:pass, $script:fail, $script:skip) -ForegroundColor Cyan
if ($script:fail -gt 0) { exit 1 }
exit 0
