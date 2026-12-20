<#
.SYNOPSIS
    打发布包：dist\qlrust-<版本>-win64\ + 同名 zip + SHA256SUMS.txt。

.DESCRIPTION
    产物（与 README.txt 里写的一致）：
      qlrust.exe                  主程序（GUI 子系统）
      pdfium.dll                  PDF 渲染（运行时加载，缺了只是不能看 PDF）
      plugins\qlr_plugin_demo.dll 示例插件（视频占位图）
      plugins\qlr_plugin_office.dll Office/压缩包轻量预览（插件 ABI 参考实现）
      portable.lock               存在即"便携模式"：配置和日志留在本目录 UserData\
      README.txt                  上手说明

    `-Portable`（默认）会带 portable.lock；`-NoPortable` 打出来的包用于安装到
    %LOCALAPPDATA%，数据走用户目录。

.PARAMETER Version
    版本号，默认从 Cargo.toml 的 [workspace.package] version 读。

.PARAMETER Pdfium
    pdfium.dll 路径，默认按顺序找：
      _bench\pdfium\bin\pdfium.dll（仓库旁）
      ..\_bench\pdfium\bin\pdfium.dll

.EXAMPLE
    pwsh -NoProfile -File scripts\pack.ps1
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [string]$Pdfium = "",
    [string]$MpvDll = "",
    [switch]$NoPortable,
    [switch]$SkipBuild,
    [switch]$WithOptionalPlugins
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$repo = Split-Path -Parent $PSScriptRoot
Push-Location $repo
try {
    if (-not $Version) {
        $line = Select-String -Path 'Cargo.toml' -Pattern '^version = "(.+)"' | Select-Object -First 1
        if (-not $line) { throw 'Cargo.toml 里找不到 version' }
        $Version = $line.Matches[0].Groups[1].Value
    }
    Write-Host "打包 QLRust $Version"

    if (-not $SkipBuild) {
        Write-Host '  cargo build --release ...'
        & cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build 失败（$LASTEXITCODE）" }
    }

    $exe = Join-Path $repo 'target\release\qlrust.exe'
    if (-not (Test-Path $exe)) { throw "找不到 $exe" }

    if (-not $Pdfium) {
        foreach ($candidate in @(
                (Join-Path $repo '..\_bench\pdfium\bin\pdfium.dll'),
                (Join-Path $repo '_bench\pdfium\bin\pdfium.dll')
            )) {
            if (Test-Path $candidate) { $Pdfium = (Resolve-Path $candidate).Path; break }
        }
    }
    if (-not $Pdfium -or -not (Test-Path $Pdfium)) {
        throw '找不到 pdfium.dll（用 -Pdfium 指定；没有它 PDF 预览会不可用）'
    }

    $name = "qlrust-$Version-win64"
    $out = Join-Path $repo "dist\$name"
    if (Test-Path $out) { Remove-Item $out -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $out | Out-Null

    Copy-Item $exe $out
    Copy-Item $Pdfium (Join-Path $out 'pdfium.dll')
    # 视频：libmpv 内嵌后端（可选，缺了自动回退 MF 无声取帧）。
    if (-not $MpvDll) {
        foreach ($candidate in @(
                (Join-Path $repo '..\_bench\mpv\dev\libmpv-2.dll'),
                (Join-Path $repo '_bench\mpv\dev\libmpv-2.dll')
            )) {
            if (Test-Path $candidate) { $MpvDll = (Resolve-Path $candidate).Path; break }
        }
    }
    if ($MpvDll -and (Test-Path $MpvDll)) {
        Copy-Item $MpvDll (Join-Path $out 'libmpv-2.dll')
        # 精简自编译 libmpv 依赖 MinGW 运行库（libgcc/libwinpthread），与 DLL 同目录一起发。
        foreach ($dep in @('libgcc_s_seh-1.dll', 'libwinpthread-1.dll')) {
            $dp = Join-Path (Split-Path $MpvDll) $dep
            if (Test-Path $dp) { Copy-Item $dp $out }
        }
    } else {
        Write-Warning '未找到 libmpv-2.dll：视频将回退 MF（无声）。'
    }
    # 插件：**所有**构建出来的插件 dll 一律随包（1.15.16 起）。
    #
    # 用户决定废除"按需安装 dll 插件"的约定：少一个 dll = 少一类格式能看
    # （字体 / rtf / webp+RAW / tar / 旧 Office 保真），用户却只看到"这文件打不开"。
    # 体积代价 ~0.6 MB（压缩后更小），换来"装完即全格式"，不值得再让用户自己判断。
    # `-WithOptionalPlugins` 保留为兼容开关（现在是默认行为，不再改变结果）。
    $bundled = Get-ChildItem (Join-Path $repo 'target\release') -Filter 'qlr_plugin_*.dll' -File |
        Sort-Object Name |
        ForEach-Object { $_.Name }
    if ($WithOptionalPlugins) {
        Write-Host '  （-WithOptionalPlugins 已无作用：1.15.16 起所有插件 dll 默认随包）'
    }
    if ($bundled.Count -eq 0) {
        Write-Warning '没找到任何 qlr_plugin_*.dll：先 cargo build --release 再打包。'
    }
    foreach ($dll in $bundled) {
        $plugin = Join-Path $repo ('target\release\' + $dll)
        if (-not (Test-Path $plugin)) { continue }
        New-Item -ItemType Directory -Force -Path (Join-Path $out 'plugins') | Out-Null
        Copy-Item $plugin (Join-Path $out 'plugins')
    }
    $readme = Join-Path $repo 'packaging\README.txt'
    if (Test-Path $readme) { Copy-Item $readme $out }
    if (-not $NoPortable) {
        New-Item -ItemType File -Force -Path (Join-Path $out 'portable.lock') | Out-Null
    }

    # 校验和清单先写好再压缩：这样 zip 里也带 SHA256SUMS.txt。
    $sums = Get-ChildItem $out -Recurse -File | Sort-Object FullName | ForEach-Object {
        $rel = $_.FullName.Substring($out.Length + 1) -replace '\\', '/'
        $hash = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower()
        "$hash  $rel"
    }
    $sums | Set-Content (Join-Path $out 'SHA256SUMS.txt') -Encoding utf8NoBOM
    $sums | ForEach-Object { Write-Host "  $_" }

    $zip = Join-Path $repo "dist\$name.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $out '*') -DestinationPath $zip -CompressionLevel Optimal

    $exeSize = (Get-Item (Join-Path $out 'qlrust.exe')).Length
    Write-Host ("  产物：{0}" -f $out)
    Write-Host ("   zip：{0}（{1:N0} 字节）" -f $zip, (Get-Item $zip).Length)
    Write-Host ("   exe：{0:N0} 字节（{1:N2} MB）" -f $exeSize, ($exeSize / 1MB))
}
finally {
    Pop-Location
}
