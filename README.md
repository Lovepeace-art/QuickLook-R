# QLRust

**用 Rust 原生重写的 QuickLook 替代品** —— 空格预览、跟随资源管理器选中项、内置原生渲染、插件扩展。单进程 Win32 原生窗口，主程序约 4.2 MB；随包提供 libmpv / PDFium 等 DLL，**无需安装 Office 或 .NET 运行时**。当前版本 **1.15.16**。

## 支持的格式

[图片](docs/screenshots/preview-image.png) |
[PDF](docs/screenshots/preview-pdf.png) |
[文本](docs/screenshots/preview-text.png) |
[源码](docs/screenshots/preview-code.png) |
[Markdown](docs/screenshots/preview-markdown.png) |
[表格（xlsx）](docs/screenshots/preview-sheet.png) |
[音频](docs/screenshots/preview-audio.png) |
[视频](docs/screenshots/preview-video.png) |
[zip](docs/screenshots/preview-archive.png) |
[文档（docx）](docs/screenshots/preview-office.png) |
[演示文稿（pptx）](docs/screenshots/preview-office.png) |
SVG / HTML / EPUB / PSD / 字体（插件）

全部为**内置原生渲染**（无需装 Office）：图片（png/jpg/gif/bmp/webp/tiff/ico/**PSD/PSB**）、PDF、文本/源码、Markdown、SVG、HTML、EPUB、表格（xlsx/xlsm/xltx/xltm/**xls**）、文档（docx/docm/dotx/dotm）、演示文稿（pptx/pptm/potx/potm/ppsx/ppsm）、压缩包（zip/cbz/jar/war 目录树）、**文件夹**（目录树 + 每行系统图标 + 底部「N 个文件夹，M 个文件」）、音频、视频。仅 ODF（odt/ods/odp）与老式 `.doc/.ppt` 仍走系统 `IPreviewHandler`（需本机装字处理软件）。11 类格式后端均可在设置里切换「内置 / 保真（系统处理器）」。

## 主要功能

- **空格预览**：跟随资源管理器选中项（含多标签与桌面），`Esc` / 点击收起；单实例转发。
- **对比模式（多窗口 / 锁）**：点顶栏「锁」把当前窗钉住（冻结显示的文件）并另开一个新窗继续跟随选中，可叠多个锁窗。被锁窗仍完整交互（缩放 / 翻页 / 拖边 / 表格点选复制），互不影响。`Esc` / `×` 关闭光标所在的窗。见 [方案](docs/plans/compare-mode-multi-window.md)。
- **交互**：滚轮缩放 / 滚动、文本类顶栏 `− / +` 真字号缩放并按新字号重新折行、文本鼠标选中复制、PDF/docx/pptx 连续纵向滚动、PDF 书签目录跳页、表格行列号点选整行整列。图片滚轮缩放为同版测试版：480ms 补间 + 2ms 高频采样（「设置 → 高级 → 图片缩放动画」可关）。
- **设置**：快捷键、高级（图片缩放动画）、格式后端（按类型名 / 扩展名搜索，逐类型切换内置或保真）、插件（启用 / 禁用 / 打开目录）、更新与启动（更新 / 置顶 / 热键 / 开机自启 / 内容缩放 / 自动重载 / 隐藏系统托盘）。文件被外部修改后约 800 ms 自动重载（默认关）。
- **自动更新**：后台静默检查只弹托盘气泡、不打断使用；确认后下载并校验 SHA256，可自动覆盖安装并重启（保留 `UserData` 配置与日志），不可写目录回退为手动解压。
- **插件**：进程内 C ABI（4 个导出符号，`ABI_VERSION = 1`），`plugins\*.dll` 扫描；示例与可选插件（字体 / 文本类 / WIC 图片+RAW / tar / 旧 Office 保真）随完整包提供。
- **视频**：内嵌 libmpv 解码 / 渲染 / 音频 / 音画同步（`vo=gpu-next` / d3d11va 硬解），播完自动收起、点画面获焦点、滚轮缩放、进度条实时刷新。

## 与 QuickLook 原版的对比

上游 [QuickLook](https://github.com/QL-Win/QuickLook)（C# / WPF，4.5.0）。下表性能 / 内存数字为同一台机器（i5-12400F / 16 GB / Win10 22H2）、同一批 18 个夹具、**1.15.4 版与原版同机对拍的最后一组数据**（1.15.10 未重新对拍，渲染管线与架构未变）；格式覆盖、体积、字体、视频为 **1.15.10 现状**：

| 指标 | QLRust | QuickLook 4.5.0 |
| --- | ---: | ---: |
| 冷启动 · 进程 → 窗口出现（3 轮中位） | **32 ms**（61 / 32 / 32） | 1085 ms（1085 / 1091 / 1063） |
| 冷启动 · 进程 → 画面稳定/就绪 | **108 ms**（198 / 108 / 108） | 1110 ms（1131 / 1110 / 1082） |
| 预览窗口出现（18 夹具均值 / 中位） | **59 ms / 56 ms** | 190 ms / 147 ms |
| 首帧稳定（收敛样本均值） | **253 ms（16 / 18 收敛）** | 358 ms（仅 4 / 18 收敛，文本类带光标闪烁不可比） |
| 热切换 · 换文件 → 画面开始变 | 31–41 ms¹ | 13–67 ms¹ |
| 热切换 · 换文件 → 新画面稳定 | **64–70 ms**¹ | 159–360 ms¹ |
| 看一张 1280×720 图的内存 | **18.4 MB** | 163.1 MB |
| 看文件期间内存（18 夹具均值） | **30.5 MB（10.9–94.4）** | 722.4 MB（553–990） |
| 空闲内存 / 句柄 / 线程 | **10.0 MB / 197 / 7**¹ | 95.7 MB / 500 / 16¹ |
| 分发包 / 主程序 | **22.0 MB / 4.2 MB 单 exe** | 约 278 MB / 托管程序集 |
| 能出窗的夹具 | **17 / 18** | 14 / 18 |
| 支持的扩展名 | **168（内置，另有插件扩展）** | **416（29 种语言）** |
| 字体预览 | **支持（字体插件，ttf/otf/ttc/otc）** | 支持（DirectWrite 样本页） |
| 视频声音 | **有（内嵌 libmpv + 自带音频输出，音画同步）** | 有 |
| 表格 xlsx（本机实测） | **内置原生渲染，不需要装 Office**（23,167 格真实表：解析 17.6 ms、首帧 23 ms、宿主 +6 MB） | 未装 `OfficeViewer-Native` → 打不开 |
| 文档 docx（本机实测） | **内置原生分页 + 连续纵向滚动，不需要装 Office**（47 页报告：解析 8–10 ms、峰值常驻 ~11 MB；中文合同 1–2 ms / 8.7 MB；图片重文档懒解码后 1 ms / 6.7 MB，旧 430–440 ms / 36 MB） | 未装 `OfficeViewer-Native` → 打不开 |
| 演示文稿 pptx（本机实测） | **内置原生分页 + 连续滚动 + 原生图表自绘，不需要装 Office**（31 页提案：解析 8 ms；62 MB 演示 37 ms 且 3 个图表可显示；峰值常驻 ~8–13 MB） | 未装 `OfficeViewer-Native` → 打不开 |
| 压缩包 | **内置目录树，129 ms** | 插件列表，488 ms |
| 文件夹 | **内置目录树，懒加载子目录 + 行图标** | 文件夹插件 `FolderViewer` |

完整数据、逐夹具明细与测量口径：[docs/dev/COMPARE-live-1.8.3-fix.md](docs/dev/COMPARE-live-1.8.3-fix.md)（上一版：[COMPARE-live-1.8.2.md](docs/dev/COMPARE-live-1.8.2.md)）。

> 性能 / 内存对拍数据取自 2026-11-22（1.15.4，同一台机器、同一批 18 夹具、8 s 超时）。
> 标 ¹ 的「热切换 / 空闲资源」沿用 1.8.2–1.8.3 口径，未随后续复测。
> 原版的「首帧稳定」对文本/PDF/HTML/Office 类不可比（WPF 光标闪烁、WebView2 动画导致 8 s 内拿不到 3 帧一致），故主口径用「窗口出现 + 内存 + 覆盖」。

### 各格式原生渲染实测（1.15.4，本机）

| 文件 | 解析 | 峰值常驻 | 说明 |
| --- | ---: | ---: | --- |
| xlsx 真实月报（23,167 格） | 17.6 ms | 宿主 +6 MB | 逐格网格，冻结窗格 |
| xlsx 大表（160,008 格） | 104.5 ms | — | 同上，40 万格上限 |
| docx 47 页报告 | 8–10 ms | ~11 MB | 原生分页 / 连续纵向滚动 |
| docx 中文合同 | 1–2 ms | 8.7 MB | |
| docx 图片重（懒解码） | 1 ms | 6.7 MB | 旧「解析即全量解码」430–440 ms / 36 MB |
| pptx 31 页提案 | 8 ms | ~10 MB | 原生分页 / 连续滚动 / 图表自绘 |
| pptx 62 MB 演示（3 个原生图表） | 37 ms | ~13 MB | 图表按矢量自绘，非截图 |

> xlsx / docx / pptx 全部为**内置原生渲染，不需要装 Office**。docx / pptx 的连续纵向滚动是整页纵向连读，滚动时只重画可见的 1–3 页，**内存与翻页式持平**（模型本就在内存，不缓存整页位图）。图片改为**按页懒解码**：打开时只读元数据，当前页首次绘制时才解码并缓存，图片重的文档峰值常驻从 36 MB 降到 6.7 MB。

## 安装

**绿色版（推荐）**：从 [Releases](https://github.com/Lovepeace-art/QuickLook-R/releases) 下载 `qlrust-1.15.16-win64.zip`（约 22.0 MB，含 exe、7 个 DLL 插件、`pdfium.dll`、`libmpv-2.dll` 与 `SHA256SUMS.txt`），解压到任意目录，双击 `qlrust.exe` 即可。目录里有 `portable.lock` 时数据（配置/日志）写在同目录 `UserData\`，不碰注册表。

**安装版**（免管理员，装到 `%LOCALAPPDATA%\Programs\QLRust` 并注册"打开方式"）：

```powershell
pwsh -NoProfile -File scripts\install.ps1              # 安装（默认不抢占扩展名关联）
pwsh -NoProfile -File scripts\install.ps1 -Autostart   # 附带开机自启
pwsh -NoProfile -File "%LOCALAPPDATA%\Programs\QLRust\uninstall.ps1"   # 卸载（含关联、注册表、开始菜单、数据目录）
```

首次运行会有 SmartScreen 提示（无代码签名证书），选"更多信息 → 仍要运行"即可。

**系统要求**：Windows 10 / Windows 11，x64。表格（xlsx/xlsm/xltx/xltm/**xls**，老式 BIFF 由纯 Rust `calamine` 解析，见 [ADR-0011](docs/adr/0011-native-sheet-preview.md)）、文档（docx/docm/dotx/dotm，见 [docx 方案](docs/plans/docx-native-preview.md)）、演示文稿（pptx/pptm/potx/potm/ppsx/ppsm）均为**内置原生渲染，不需要装 Office**；图片含 **PSD/PSB** 内置解码（纯 Rust `psd`）；**EPUB** 内置（解包按 spine 逐章排版，归 HTML 族）；仅其余 ODF（odt/ods/odp）与老式 `.doc/.ppt` 走系统 `IPreviewHandler`，需本机装字处理软件。PDF 与视频分别需要随包提供的 `pdfium.dll`、`libmpv-2.dll`（**缺失视频时明确报错，请使用完整安装包；1.15.10 已移除 Media Foundation 回退**）。

## 从源码构建 / 验证

需要 Rust（edition 2021）与 Windows x64 工具链：

```powershell
# 若 cargo 不在 PATH，先把 <Rust 安装目录>\bin 加入 PATH
$env:TEMP = $env:TMP = "$PWD\target\test-temp"   # 避免 update 单测的 temp_dir 权限问题
cargo build --release
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
```

端到端脚本（`scripts\*.ps1`）：`smoke.ps1`（单实例 / 热键 / 窗口 / 翻页 / 缩放 / 退出）、`verify-media.ps1`、`verify-office.ps1`、`verify-docx.ps1`、`verify-pptx.ps1`、`verify-sheet.ps1`、`verify-pdf.ps1`、`verify-archive.ps1`、`verify-mediashape.ps1`、`verify-multiwin.ps1`、`verify-newfmt.ps1`（PSD / EPUB / HTML 新格式端到端）、`verify-layers.ps1`（纯静态分层扫描）、`verify-docsync.ps1`（README 版本号 / 扩展名数 / 格式类数一致性守卫）、`verify-prod-panics.ps1`（生产代码 panic 棘轮守卫）、`verify-unsafe-safety.ps1`（unsafe SAFETY 注释守卫）、`bench.ps1` / `stress.ps1`。仓库不带测试夹具，缺失时相关检查 SKIP；造夹具见 `scripts\make-fixtures.ps1`。开发约定、踩坑清单与接力状态见 [AGENTS.md](AGENTS.md) 与 [docs/dev](docs/dev/)。

## 致谢

- **[QuickLook](https://github.com/QL-Win/QuickLook)**（Paddy Xu）：这个交互范式（空格预览、跟在资源管理器选中项后面、插件化）与大量行为契约都来自它；本项目的快捷键语义、便携目录布局、插件模型、系统预览处理器接入方式都参考了它。本项目是**独立重写**，代码不拷贝。
- **[PDFium](https://pdfium.googlesource.com/pdfium/)**（BSD-3-Clause）：PDF 光栅化，运行时动态加载，源码仓库不含该 DLL（随发布包提供）。
- **[windows-rs](https://github.com/microsoft/windows-rs)**（MIT OR Apache-2.0）：Win32 / COM / Direct2D / Media Foundation 绑定。
- **Rust 社区**：本项目零第三方 GUI / 运行时框架，全部靠 std + `windows-rs` 完成，受益于社区里关于 GDI / Direct2D / Media Foundation 的经验帖。
- **libmpv**（`libmpv-2.dll`，随绿色包提供；1.15.9 起为按预览需求精简自编译并 strip 的 ~35 MB 版本，含 H.264/HEVC/VP9 软硬解与 AAC/MP3/Opus/AC3/EAC3/PCM 音频；不含 VP8/AV1/MPEG4/VC1/FLAC 等，遇到可换完整版 DLL，见 [NOTICE.md](NOTICE.md)）：视频内嵌解码 / 渲染 / 音频 / 音画同步。**缺失时明确报错，请使用完整安装包。**
- Windows 平台上那些"没有好文档"的部分（`IPreviewHandler` 的输入同步呼叫限制、`CreateSvgDocument` 的能力边界、MCI 的路径怪癖）都是靠实测 + 踩坑记录磨出来的，清单见 [CONVENTIONS](docs/dev/CONVENTIONS.md)。

## 许可

**GPL-3.0-or-later**，全文见 [LICENSE](LICENSE)，来源与第三方组件说明见 [NOTICE.md](NOTICE.md)。

与上游 QuickLook 同许可：本项目为**独立重写**（代码不从上游拷贝），但行为契约（快捷键、便携目录布局、插件语义、系统预览处理器的接入方式）大量参考上游，按衍生作品对待。

---

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)
