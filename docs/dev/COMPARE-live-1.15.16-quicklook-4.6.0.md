# QLRust 1.15.16 vs QuickLook 4.6.0 同机对拍

> 测量日期：2026-12-20 · 机器：i5-12400F / 16 GB / Windows 10 22H2 · 同一批 18 个夹具。
> 被测：QLRust 1.15.16（`dist\qlrust-1.15.16-win64.zip`，exe 4,548,608 B）与 QuickLook 4.6.0（官方包，297.5 MB / 1670 文件）。
> 本文是 README「与 QuickLook 原版的对比」的底稿；所有数字来自本轮重跑，不沿用 1.15.4 / 4.5.0 的旧数据。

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
| archive-demo.zip | 45 / 52 / 334 | 20.8 | 181 / 186 / — | 299.3 |
| audio-demo.wav | 30 / 37 / 369 | 27.2 | 182 / 186 / 582 | 344.5 |
| big-sheet.xlsx | 46 / 50 / 215 | 27.6 | 168 / — / — | 310.9 |
| code-demo.py | 31 / 35 / 250 | 27.6 | 167 / 171 / — | 299.5 |
| doc-demo.pdf | 45 / 48 / 208 | 40.8 | 198 / 203 / — | 308.5 |
| font-demo.ttf | 29 / 33 / 234 | 35.1 | 170 / 174 / 660 | 593.1 |
| img-alpha.png | 109 / 51 / 194 | 64.0 | 166 / 197 / 327 | 307.7 |
| img-huge.png¹ | 61 / 65 / 187 | 66.5 | 167 / 170 / 562 | 737.2 |
| img-photo.jpg | 77 / 80 / 223 | 70.6 | 165 / 198 / 363 | 366.5 |
| markdown-demo.md | 46 / 50 / 233 | 49.1 | 167 / 170 / 557 | 680.5 |
| office-demo.docx | 29 / 33 / 144 | 46.7 | 152 / — / — | 303.1 |
| office-demo.pptx | 46 / 49 / 257 | 45.3 | 183 / — / — | 303.7 |
| office-demo.xlsx | 30 / 34 / 168 | 45.3 | 165 / — / — | 300.3 |
| page-demo.html | 45 / 49 / 318 | 45.4 | 180 / 183 / 698 | 577.0 |
| table-demo.csv | 31 / 34 / 178 | 45.4 | 163 / 168 / — | 302.3 |
| text-long.txt | 30 / 34 / 164 | 45.5 | 185 / 188 / — | 304.6 |
| vector.svg | 46 / 50 / 172 | 48.3 | 152 / 155 / 272 | 530.6 |
| video-demo.mp4 | 95 / 99 / —² | 76.6 | 184 / 189 / 3750 | 410.7 |

「—」= 8 s 内未达到该状态。¹ `img-huge.png` 是空白图，只用于压测，不代表观感。² 视频由 mpv 持续出帧，不参与稳定判定。

## 3. 汇总

| 指标 | QLRust 1.15.16 | QuickLook 4.6.0 |
| --- | ---: | ---: |
| 出窗均值 / 中位 | **53 / 46 ms**（29–109） | 172 / 168 ms（152–198） |
| 就绪（能出窗的样本） | 18 / 18；就绪均值 49 / 中位 49 ms（33–99） | 14 / 18；就绪中位 185 ms |
| 首帧稳定 | 17 / 18 收敛，中位 **215 ms** | 9 / 18 收敛，中位 562 ms |
| 看文件 WS 均值 / 范围 | **46 MB**（20.8–76.6） | 404 MB（299.3–737.2） |
| 能出窗的夹具 | **18 / 18** | 14 / 18 |

QuickLook 未就绪的 4 个：`big-sheet.xlsx`、`office-demo.docx`、`office-demo.pptx`、`office-demo.xlsx`；`table-demo.csv` 能出窗但 8 s 内画面不收敛（WebView2 光标闪烁）。

## 4. 冷启动 / 空闲 / 单图 / 热切换

| 项目 | QLRust | QuickLook |
| --- | ---: | ---: |
| 冷启动 进程→出窗（3 轮） | **95 / 67 / 67 ms** | 1338 / 1282 / 1253 ms |
| 冷启动 进程→就绪（3 轮） | **224 / 130 / 137 ms** | 1367 / 1315 / 1316 ms |
| 空闲 WS / Private / 句柄 / 线程 | **14.2 MB / 3.5 MB / 328 / 11** | 171.9 MB / 138 MB / 1624 / 17 |
| 单张 1280×720 JPEG 峰值 WS | **49.6 MB**（基线 14.2） | 197.6 MB（基线 171.9） |
| 热切换 text→image 开始变 | **46 / 54 / 39 ms** | 55 / 52 ms |
| 热切换 text→image 稳定 | **171 / 169 / 155 ms** | 145 / 461 ms（第 2 轮窗口未命中丢样） |

冷启动口径：WMI 创建进程 → 15 ms 粒度轮询窗口 / 连续两帧；含轮询开销。QLRust 日志内 `SHOW elapsed` 为 35–37 ms、`RENDER` 8 ms（1280×720 JPEG），冷启动的 95 ms 首窗包含进程加载与消息泵起步。

## 5. Office 专项（QLRust）

| 夹具 | 大小 | 解析 (SHOW) | 出窗 | 画面稳定 | 内存达峰 | 翻页 | 峰值 WS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| xlsx-23k.xlsx | 0.07 MB | 1 ms | 47 ms | 295 ms | 44 ms | — | 17.0 MB |
| xlsx-160k.xlsx | 0.85 MB | 1 ms | 32 ms | 141 ms | 76 ms | — | 28.8 MB |
| docx-47p.docx³ | 0.04 MB | 2 ms | 65 ms | 256 ms | 35 ms | — | 16.3 MB |
| docx-heavy-image.docx | 11.13 MB | 1 ms | 32 ms | 192 ms | 194 ms | — | 118.6 MB |
| pptx-31p.pptx | 0.05 MB | 1 ms | 31 ms | 162 ms | 28 ms | 52 ms | 15.3 MB |
| pptx-62mb.pptx | 58.19 MB | 1 ms | 47 ms | 193 ms | 499 ms | 533 ms | 260.3 MB |

³ 生成器按 47 个分节写，QLRust 排版后页数为 94；此处只按文件大小与实测耗时记录，不把页数当夹具名。

要点：

- **pptx 58 MB 的 1 ms / 193 ms 不是完整渲染**：文字与版式先出，两张 30.6 MB 图片异步解码，499 ms 才达峰 260.3 MB；翻页 533 ms。
- **docx 11.13 MB 的峰值 118.6 MB**：4000×3000 JPEG 解码后的真实代价；普通文字文档仍只有 16 MB 量级。旧 README「懒解码后 6.7 MB」已不成立，不再引用。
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
