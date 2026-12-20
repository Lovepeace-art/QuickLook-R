# QLRust 1.15.16 vs QuickLook 4.6.0 同机对拍（第二轮复测）

> 测量日期：2026-12-20（第二轮复测；内存优化提交 b4302a8 之后） · 机器：i5-12400F / 16 GB / Windows 10 22H2 · 同一批 18 个夹具。
> 被测：QLRust 1.15.16（b4302a8 后 `target\release\qlrust.exe`，4,553,216 B）与 QuickLook 4.6.0（官方包，297.5 MB / 1670 文件）。
> 本文是 README「与 QuickLook 原版的对比」的底稿；所有数字来自 2026-12-20 第二轮重测，不沿用 1.15.4 / 4.5.0 或同日上午第一轮的旧数据。

## 1. 方法

- 两个工具都用 **WMI `Win32_Process.Create`** 冷启动，避免 `Start-Process` 在 agent 环境挂起；每个夹具单独冷启动一次，8 s 超时。
- QLRust 以 `qlrust.exe --show <文件>` 打开；QuickLook 以 `QuickLook.exe <文件>` 打开。
- 指标：
  - **出窗**：进程创建 → 首次枚举到可见、尺寸 ≥ 200×150 的预览窗。
  - **就绪**：QLRust 指窗口类 `QLRust.PreviewWindow` 可截屏；QuickLook 指标题变成 `QuickLook - <文件名>`。
  - **画面稳定**：从进程创建起，`PrintWindow(PW_RENDERFULLCONTENT)` 连续两帧采样一致的时间；视频持续出帧，必然不收敛。
  - **内存**：采样期间进程工作集峰值；QuickLook 只加它自己的**后代进程**（4.6 的 WebView2 只在字体 / Markdown / HTML / SVG 等 viewer 才拉起，不能把所有 `msedgewebview2.exe` 都算进来）。
- 截图统一 `PrintWindow`；视频预览是 mpv 子窗口，`PrintWindow` 全黑，改用 `CopyFromScreen` 抓桌面。
- 夹具目录：`<桌面>\qlrust-dev\compare`；探针脚本只在仓外 `_bench\compare-460` 使用，不进仓库。

## 2. 逐夹具主表

| 夹具 | QLRust 出窗 / 就绪 / 稳定 (ms) | QLRust WS (MB) | QuickLook 出窗 / 就绪 / 稳定 (ms) | QuickLook WS (MB) |
| --- | ---: | ---: | ---: | ---: |
| archive-demo.zip | 97 / 97 / 327 | 16.1 | 208 / 260 / 504 | 179.2 |
| audio-demo.wav | 50 / 50 / 321 | 23.5 | 158 / 168 / 2664 | 249.4 |
| big-sheet.xlsx | 36 / 36 / 225 | 23.8 | 143 / — / — | 205.0 |
| code-demo.py | 53 / 53 / 241 | 23.9 | 130 / 458 / — | 227.7 |
| doc-demo.pdf | 50 / 50 / 179 | 37.4 | 129 / 206 / 4920 | 239.5 |
| font-demo.ttf | 48 / 48 / 195 | 30.7 | 130 / 180 / 620 | 522.8 |
| img-alpha.png | 66 / 66 / 199 | 59.4 | 135 / 139 / 327 | 246.6 |
| img-huge.png¹ | 50 / 50 / 169 | 60.6 | 133 / 137 / 522 | 609.1 |
| img-photo.jpg | 51 / 51 / 175 | 64.0 | 135 / 139 / 306 | 307.1 |
| markdown-demo.md | 34 / 34 / 168 | 38.3 | 104 / 151 / 663 | 641.2 |
| office-demo.docx | 49 / 49 / 196 | 36.8 | 147 / — / — | 271.5 |
| office-demo.pptx | 49 / 49 / 193 | 35.6 | 136 / — / — | 267.8 |
| office-demo.xlsx | 47 / 47 / 195 | 35.6 | 131 / — / — | 267.7 |
| page-demo.html | 52 / 52 / 189 | 35.8 | 132 / 138 / 660 | 547.5 |
| table-demo.csv | 50 / 50 / 197 | 35.8 | 133 / 137 / — | 274.6 |
| text-long.txt | 32 / 32 / 157 | 35.9 | 135 / 138 / — | 273.3 |
| vector.svg | 50 / 50 / 234 | 38.5 | 118 / 165 / 285 | 575.6 |
| video-demo.mp4 | 93 / 93 / — | 66.4 | 135 / 142 / 3898 | 400.9 |

「—」= 8 s 内未达到该状态。¹ `img-huge.png` 是空白图，只用于压测，不代表观感。² 视频由 mpv 持续出帧，不参与稳定判定。

## 3. 汇总

| 指标 | QLRust 1.15.16 | QuickLook 4.6.0 |
| --- | ---: | ---: |
| 出窗均值 / 中位 | **53 / 50 ms**（32–97） | 137 / 134 ms（104–208） |
| 就绪（能出窗的样本） | 18 / 18；就绪均值 53 / 中位 50 ms（32–97） | 14 / 18；就绪中位 147 ms（137–458） |
| 首帧稳定 | 17 / 18 收敛，中位 **195 ms** | 11 / 18 收敛，中位 620 ms |
| 看文件 WS 均值 / 范围 | **38.8 MB**（16.1–66.4） | 350.4 MB（179.2–641.2） |
| 能出窗的夹具 | **18 / 18** | 14 / 18 |

QuickLook 未就绪的 4 个：`big-sheet.xlsx`、`office-demo.docx`、`office-demo.pptx`、`office-demo.xlsx`；首帧未收敛的 7 个：`big-sheet.xlsx`、`code-demo.py`、`office-demo.docx`、`office-demo.pptx`、`office-demo.xlsx`、`table-demo.csv`、`text-long.txt`（多为 WebView2 光标闪烁 / 动画）。

## 4. 冷启动 / 空闲 / 单图 / 热切换

| 项目 | QLRust | QuickLook |
| --- | ---: | ---: |
| 冷启动 进程→出窗（3 轮） | **112 / 66 / 67 ms** | 1334 / 1365 / 1309 ms |
| 冷启动 进程→就绪（3 轮） | **249 / 147 / 126 ms** | 1397 / 1396 / 1373 ms |
| 空闲 WS / Private / 句柄 / 线程 | **10.6 MB / 2.5 MB / 198 / 7** | 175.8 MB / 138.9 MB / 1705 / 21 |
| 单张 1280×720 JPEG 峰值 WS | **46.3 MB**（基线 10.6） | 191.7 MB（基线 175.8） |
| 热切换 text→image 开始变 | **43 / 54 / 52 ms** | 52 / 39 ms（2 轮有记录） |
| 热切换 text→image 稳定 | **167 / 166 / 154 ms** | 145 / 487 ms（第 2 轮窗口未命中丢样） |

冷启动口径：WMI 创建进程 → 15 ms 粒度轮询窗口 / 连续两帧；含轮询开销。QLRust 日志内 `SHOW elapsed` 为 36–38 ms、`RENDER` 9 ms（1280×720 JPEG），冷启动的 112 ms 首窗包含进程加载与消息泵起步。QuickLook 的空闲项为启动后 2 s 单次采样。

## 5. Office 专项（QLRust）

| 夹具 | 大小 | 解析 (SHOW) | 出窗 | 画面稳定 | 内存达峰 | 翻页 | 峰值 WS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| xlsx-23k.xlsx | 0.07 MB | 1 ms | 31 ms | 326 ms | 28 ms | — | 14.5 MB |
| xlsx-160k.xlsx | 0.85 MB | 1 ms | 31 ms | 193 ms | 74 ms | — | 25.9 MB |
| docx-47p.docx³ | 0.04 MB | 2 ms | 65 ms | 300 ms | 35 ms | 53 ms | 13.4 MB |
| docx-heavy-image.docx | 11.13 MB | 1 ms | 46 ms | 184 ms | 230 ms | — | 110.6 MB |
| pptx-31p.pptx | 0.05 MB | 2 ms | 31 ms | 163 ms | 28 ms | 40 ms | 12.5 MB |
| pptx-62mb.pptx | 58.19 MB | 1 ms | 31 ms | 157 ms | 498 ms | 532 ms | 256.4 MB |

³ 生成器按 47 个分节写，QLRust 排版后页数为 94；此处只按文件大小与实测耗时记录，不把页数当夹具名。

要点：

- **pptx 58 MB 的 1 ms / 157 ms 不是完整渲染**：文字与版式先出，两张 30.6 MB 图片异步解码，498 ms 才达峰 256.4 MB；翻页 532 ms。
- **docx 11.13 MB 的峰值 110.6 MB**：4000×3000 JPEG 解码后的真实代价；普通文字文档仍只有 13 MB 量级。旧 README「懒解码后 6.7 MB」已不成立，不再引用。
- 所有 Office 夹具在 QLRust 侧都无需安装 Office；解析耗时来自日志 `SHOW ... elapsed`，不是端到端首屏。

## 6. 体积 / 插件 / 扩展名

| 项 | QLRust 1.15.16 | QuickLook 4.6.0 |
| --- | ---: | ---: |
| 分发包 | 21.1 MB（zip） | 297.5 MB（1670 文件） |
| 主程序 | 4.3 MB 单 exe | 托管程序集 + 运行时 |
| 插件 | 7 个随包 DLL | 25 个插件目录 |
| 扩展名 | 168 个内置（`--list-extensions` 实测）+ 66 项插件扩展（启动日志） | 不逐项统计（旧「416」无本轮依据，已从 README 删除） |

## 7. QuickLook 4.6.0 打不开 Office 的原因

本机装的是 **32 位 Office 2016**，QuickLook 4.6.0 是 x64 进程。它的 Office viewer 走进程内 `IPreviewHandler`，x64 宿主无法加载 32 位 Office 的预览处理器：

- docx：`WINWORD.EXE -Embedding` 被拉起（约 93 MB WS），随后停在一个 455×206、标题只有 `QuickLook` 的空白窗，8 s 内不出现 `QuickLook - <文件名>`。
- xlsx / pptx / big-sheet：连 Office 进程都不起，直接空白 / 不响应。

这不是「未装 OfficeViewer-Native」的旧结论，而是**位宽不匹配**。换 64 位 Office 或换机器结果可能不同，README 已按「本机实测打不开」表述并注明环境。

## 8. 限制与可比性

- QuickLook 的文本 / PDF / HTML / Markdown / 表格带 WPF 光标或 WebView2 动画，8 s 内经常拿不到连续一致帧；「首帧稳定」只对收敛样本统计，主口径仍是「出窗 + 内存 + 覆盖」。
- QLRust 的视频由 mpv 子窗口持续出帧，`PrintWindow` 抓不到，稳定判定跳过；视频截图用桌面抓屏。
- 夹具多为合成文件（渐变图、测试视频、合成表），用于同口径对比，不代表真实业务文件的绝对耗时。
- 冷启动数字包含轮询粒度（15 ms）与 PowerShell 枚举开销；与进程内计时（日志 `elapsed`）不是同一口径，不能混用。
