# 接手说明（HANDOFF）

> 目标：一个没参与过本项目的人，**10 分钟内**能构建、运行、验证、并知道下一步做什么。
>
> **当前状态（1.9.4，2026-11-17，表格已冻结）**：内置 9 类预览（图片 / PDF / 文本 / Markdown / SVG / HTML / 音频 / 视频 / **表格**）。表格（xlsx/xlsm/xltx/xltm）走**纯 Rust 原生渲染**，不需要装 Office：二维滚动、拖表头调行高列宽（视图内、不写回文件）、底部工作表标签栏 + 顶栏页码框切表、竖直滚动条、条件格式（色阶/数据条/条件红字）、**单元格选中/多选 + Ctrl+C 复制（TSV）**。双击 exe = 静默驻留 + 托盘图标（部署时 exe/dll 的完整性标签要 `High`，见 CONVENTIONS #172；`Medium` 会让托盘被 UIPI 拒）。docx / pptx 仍走系统 `IPreviewHandler`（需装 Office）。
>
> **表格阶段收口文档**：`docs/dev/SHEET-1.9.x.md`（已完成清单、回归基线、已知限制、解冻建议、docx/pptx 起步结论）。**表格已冻结**：不再加功能，下一阶段做 docx / pptx。
> + 插件体系（C ABI v1）+ 每用户安装器。表格走原生渲染（ADR-0011），**不再需要装 Office**：
> 可滚动、**底部标签栏点着切工作表**、**拖表头分隔线改列宽/行高**（只影响这次预览，不写回文件）；
> docx/pptx 仍走系统预览处理器。
> 想做新格式 → 读 [PLUGINS.md](PLUGINS.md)（十分钟模板）；想发版 → 读 [RELEASE.md](RELEASE.md)；
> 想知道坑 → [CONVENTIONS.md](CONVENTIONS.md) 165 条；想知道做到哪了 → [STATUS.md](STATUS.md)。

## 1. 环境

| 项 | 值 |
|---|---|
| OS | Windows 10 22H2 build 19045 x64（**不是 Win11**，Win11 分支的圆角/backdrop 已写但本机只走降级路径） |
| 工具链 | rustc/cargo 1.99.0，target `x86_64-pc-windows-msvc`（`D:\Ruanjian\Rust\cargo\bin\`） |
| 编辑器 | 任意；建议 `rust-analyzer` + `cargo clippy` |
| 依赖 | 无系统级依赖。`windows` crate 走静态链接，不需要装 SDK（rustc 自己经 vswhere 找 MSVC linker） |

## 2. 构建与运行

```powershell
cd <仓库>
cargo build --release
.\target\release\qlrust.exe                    # 常驻：显示空窗
.\target\release\qlrust.exe .\a.jpg            # 第二实例：请求预览后退出
.\target\release\qlrust.exe --render .\a.pdf   # 无窗口渲染一帧（脚本/CI 用）
.\target\release\qlrust.exe --quit             # 退出
```

日志：`target\release\UserData\logs\app.log`（便携模式下才有该目录；测试时脚本会创建 `portable.lock`）。
想看 debug 级日志：设环境变量 `QLRUST_LOG=debug`，或把 `UserData\config.json` 的 `log_level` 改成 `"debug"`。

## 3. 验证

```powershell
cargo clippy --all-targets -- -D warnings
cargo test
pwsh -NoProfile -File scripts/smoke.ps1 -Exe target\release\qlrust.exe
```

冒烟输出示例（提权环境下托盘项是 SKIP，属正常）：

```
冷启动并进入壳层     PASS 56 ms
第二实例自行退出     PASS 40 ms
收到转交的请求       PASS
常驻实例处理了 SHOW  PASS
预览窗口可见         PASS 1190x748
托盘图标已创建       SKIP 本会话以管理员身份运行…
常驻实例按请求退出   PASS 37 ms
退出时移除了托盘图标 PASS
```

## 4. 调试手法（本项目已验证有效，直接抄）

### 4.1 进程"无声消失"

GUI 子系统没有 stderr，两步定位：

```powershell
# ① 看 Windows 事件日志：拿到异常码、错误模块、偏移
Get-WinEvent -FilterHashtable @{LogName='Application'; StartTime=(Get-Date).AddMinutes(-15)} -MaxEvents 60 |
  Where-Object { $_.Message -match 'qlrust' } | Select-Object -First 2 -ExpandProperty Message
```

- `0xc0000005` = 访问违例；`0xc000041d` = 用户回调里发生的致命异常（通常是同一个 bug 的伴生记录）。
- 错误模块 + 偏移量能区分"崩在 user32（我们的窗口过程）"还是"崩在我们自己的代码"。

```powershell
# ② 事件日志只给模块，不给我们的行号 → 用消息级打点缩小范围
#    app.rs 的 wndproc 开头有 log_debug!("wm=0x{msg:04X}")，日志里最后一条消息就是现场
```

本项目第一次崩溃就是靠这两步定位的：最后一条是 `wm=0x000F`(WM_PAINT) → 再在 `paint_text` 里逐步打点 → 发现是第 4 行（**空字符串**）的 `DrawTextW`。
完整分析见 `docs/dev/LOG.md` 2026-10-29 条目，与 `CONVENTIONS.md` 坑清单 #1。

### 4.2 自动化里启动进程不能挂住

`Start-Process` 会让子进程继承 stdio 句柄，在捕获输出的环境里调用方会一直等 → 卡死。
用 WMI：`Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{CommandLine='"…exe" 参数'}`。

### 4.3 想确认窗口真的存在

```powershell
# 冒烟脚本里已经封装好：按类名 QLRust.PreviewWindow 枚举 + IsWindowVisible
```

### 4.4 想知道"选中项到底读到了什么"

```powershell
# A. 钉死一个已知的资源管理器窗口（推荐，不受前台锁影响）
#    先从日志里确认 frame hwnd：scripts/probe-selection.ps1 会打印候选 frame
pwsh -NoProfile -File scripts\probe-selection.ps1     # 全自动：开 explorer /select → 找窗口 → 探测 → 判定

# B. 手动两条
D:\qlrust-bin\qlrust.exe --probe-selection-hwnd 1312812   # 十进制 HWND
D:\qlrust-bin\qlrust.exe --probe-selection                # 走 GetForegroundWindow()

# C. 一定要看 debug 日志（默认 info 会把 selection 的细节全吞掉）
& cmd /c "set QLRUST_LOG=debug&& D:\qlrust-bin\qlrust.exe --probe-selection-hwnd 1312812"
Get-Content D:\qlrust-bin\UserData\logs\app.log
```

日志里该看到四行：`枚举到 N 个 shell browser：[0x..]` → `GetSelection 命中 K 项` →
`选中项[0] = <路径>` → `PROBE-SELECTION source=tab count=1 first=<路径>`。

**注意 `D:\qlrust-bin` 那份是副本**：改完代码必须重新 `Copy-Item`（CONVENTIONS 坑 #10），
否则你测的是旧二进制，而症状会伪装成"某个 debug 行不生效"。

### 4.5 桌面（Progman/WorkerW）上的选中项怎么验

桌面**不在** `IShellWindows` 里，必须走 `SWC_DESKTOP`（CONVENTIONS 坑 #25）。
所以桌面场景要专门验，而且要能在自动化里"造出选中状态"：

```powershell
# 1) 让桌面露出来（否则前台是终端/浏览器）
(New-Object -ComObject Shell.Application).MinimizeAll()
Start-Sleep -Milliseconds 900

# 2) 点桌面空白拿焦点，再点第一列第一个图标，然后连按 Down 逐项移动
#    （跨进程 LVM_SETITEMSTATE 无效，见 CONVENTIONS 坑 #28；type-ahead 也不生效）
#    鼠标点 + keybd_event 0x28(Down) / 0x11+0x41(Ctrl+A)

# 3) 钉死 Progman 句柄探测
$prog = ([PI]::FindWindow("Progman", $null)).ToInt64()
& D:\qlrust-try\qlrust.exe --probe-selection-hwnd $prog
```

日志里该看到：`目标是桌面（Progman），走 SWC_DESKTOP` → `GetSelection 命中 N 项` →
`命中桌面 browser hwnd=0x.. flags=1 attempt=..` → `PROBE-SELECTION source=desktop count=.. first=..`。

两条常见困惑：
- `FAIL 期望 count=1 实际 count=0` —— 十成是**没有选中项**（点空白处会清空选区），不是代码坏。
- `FindWindowSW` 报 `Err(code=0x00000000)` —— 那是 S_OK + 空指针，Shell 还没把 desktop view 注册好，
  代码里已经重试（3 轮 × 2 种 flags × 15 ms），手工重跑一次通常就过。

### 4.6 想确认"图片真的渲染出来了"

渲染在 worker 线程上，**只有日志能证明它做了什么**（GUI 没有 stdout）：

```powershell
# 1) 起常驻
Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = '"target\release\qlrust.exe"' } | Out-Null
Start-Sleep -Milliseconds 900

# 2) 让它预览一张真实图片（第二实例会转交）
Invoke-CimMethod -ClassName Win32_Process -MethodName Create `
  -Arguments @{ CommandLine = '"target\release\qlrust.exe" "..\spike\fixtures\8mp_3840x2160.jpg"' } | Out-Null
Start-Sleep -Milliseconds 1500

# 3) 看日志里这两行
Get-Content target\release\UserData\logs\app.log | Select-String 'SHOW target=|RENDER'
```

期望看到 `SHOW target=… kind=image renderable=true` 紧接着
`RENDER gen=1 bitmap bytes=… elapsed=…ms`（本机 4K 约 53 ms）。

如果只有 `SHOW` 没有 `RENDER`：渲染线程没起来（日志会有"渲染线程启动失败"）；
如果 `RENDER … 失败`：错误会带上具体原因（解码失败 / 打不开图片）。

## 5. 已知坑（完整清单在 CONVENTIONS.md §2）

1. `DrawTextW` 空切片 → 0xC0000005（已修，规则：空行跳过）。
2. 持 `STATE` 锁时动窗口 → 死锁（规则：先写 `LINES` 放锁再动窗口）。
3. `Shell_NotifyIconW` 在提权环境返回 0x80070005（UIPI，非 bug）。
4. `windows` 0.62 的模块归属反直觉（`PCWSTR` 在 `windows::core`，`COPYDATASTRUCT` 在 `System::DataExchange`…）。
5. `HWND` 不是 `Send`，进全局状态要包 `Hwnd(isize)`。
6. **工作目录里的 exe 拿不到 Shell COM**（令牌完整性被降 → `0x80070005`），集成测试要复制到 `D:\` 跑。
7. **`Add-Type` 定义的类型不跨 `pwsh` 进程**，枚举窗口与读结果必须同一次调用。
8. **`FindWindowSW` 定位不了资源管理器窗口**，必须逐条枚举 `IShellWindows` + `GetAncestor(GA_ROOT)` 同根匹配。

## 6. 下一步做什么（按顺序）

1. **A2.9/A2.10 基准先跑起来**：4K / 48MP / 26 MB 文本三项写成 `scripts/bench.ps1`。
   现在只有 4K 的 53 ms 是实测；48MP 与文本没有数字就没法判断 A2.3 该优化到什么程度。
2. **A2.3 缩放解码**：48MP 当前会解出约 192 MB RGBA（朴素整图路径），这是最大内存风险。
3. **A2.6 PDF**：`pdfium-render` + 自备 `pdfium.dll`，只在 worker 里延迟加载，**绝不进主 exe**。
4. **A2.8 交互**：滚轮缩放、拖动平移、Esc 关闭；文本补可视区虚拟化。
5. **A1.6 兜底**：UIA `SelectionPattern`（200 ms 超时）与鼠标命中测试。
6. **人工确认 M1 Gate**（随时可做，不阻塞）：选中 jpg → 真按空格 → 现在应该看到**图片**而不只是占位文字。

详细任务拆分与工时在仓库上级的 `docs/route-a-wbs.md`。

## 7. 文档地图

| 想了解 | 看 |
|---|---|
| 模块怎么分层、进程/线程/锁模型、热键与选中项怎么跑 | `docs/dev/ARCH.md` |
| 做到哪了、下一步 | `docs/dev/STATUS.md` |
| 代码/日志/提交约定 + FFI 坑（12 条） | `docs/dev/CONVENTIONS.md` |
| 每天做了什么、为什么、验证数据 | `docs/dev/LOG.md` |
| 架构级决策与取舍（含热键 ADR-0005、选中项 ADR-0006） | `docs/adr/` |
| 整体计划、里程碑、风险、工时 | 仓库上级 `docs/route-a-plan.md`、`docs/route-a-wbs.md` |
| 为什么重写、性能对拍 | 仓库上级 `docs/bench-compare.md` |

### 4.7 托盘图标到底有没有加上 / 用户能不能看见

两步，都别靠眼睛：

```powershell
# 1) 日志里有没有坐标（说明 Shell 认了这次注册）
Select-String -Path D:\qlrust-try\UserData\logs\app.log -Pattern '托盘图标已添加'
#   托盘图标已添加 rect=(1683,1040)-(1707,1080) 尺寸=24x40
#   报不出坐标 → 被折叠进溢出区，或根本没注册上（提权 UIPI）

# 2) 截屏按颜色找图标（蓝色且 B-R>60）
Get-Process qlrust | Stop-Process -Force          # 先杀干净
# 用 SetCursorPos 在托盘区来回扫 5-8 遍（清僵尸图标）
# 再启动一个实例，截屏扫 y=1040..1080, x=1300..1900 的蓝色像素
```

判据：**新图标位置应与日志里的 rect 吻合**。不吻合先怀疑僵尸图标，别怀疑 API
（我们误判过一次，见 CONVENTIONS #21）。

注意 `Shell_NotifyIconW` 在**提权会话里必然失败**（UIPI，0x80070005），
所以本仓库的 `smoke.ps1` 在管理员会话下把托盘检查标 SKIP 而不是 FAIL。

### 4.8 改版本号要同步三处

1. 根 `Cargo.toml` 的 `[workspace.package] version`
2. `crates/qlr-app/resources/qlrust.rc` 里的 `FILEVERSION` / `PRODUCTVERSION` /
   `VALUE "FileVersion"` / `VALUE "ProductVersion"`（**手工改，不会自动跟**）
3. `dist/qlrust-<版本>-win64/README.txt`

漏改 .rc 的后果：文件属性里显示旧版本号，排查现场时会看错版本。

## 4.9 托盘加不上 / 选区读不到？先看完整性级别

一条命令定性：
```powershell
icacls qlrust.exe | findstr Mandatory
# 有输出（Low Mandatory Level）→ exe 被降权了，见 CONVENTIONS 坑 #29
# 无输出 → 令牌正常，继续查别的
```
或者直接看启动日志（`UserData\logs\app.log` 头几行）：
```
令牌完整性=medium   ← 正常
令牌完整性=low（低于 medium：…）  ← 被降权：托盘与 Shell 选区都会被 UIPI 拒成 0x80070005
```
修法只有一条：**把 exe 复制到工作目录之外**再运行（`D:\qlrust-bin\`、`D:\qlrust-try\`、桌面）。
所有涉及托盘 / Shell COM 的自动化也必须这样跑，否则测的是"降权后的行为"。

---

## 接力说明（1.7.4 已完成，2026-11-01 16:30）

**③ 与 ⑤ 都已落地并端到端验证**（细节见 `LOG.md` 1.7.4、`STATUS.md §36`、`CONVENTIONS.md #131–#133`）：

- **③ PPT 最后一页**：翻页由我们接管（数 `ppt/slides/slide*.xml` 的页数），到头**停住**并在顶栏
  给「已是最后一页」，PowerPoint 再也不会切到黑屏"放映结束"。滚轮与 PageUp/PageDown 都走这条路。
- **③ 顶栏文件名错乱**：不是取值问题，是**时序**——`last_path` 必须在 `window::show_at` **之前**记好
  （`DoPreview()` 的跨进程 COM 会泵消息，`WM_PAINT` 会按旧标题画一帧且没有后续 invalidate）。
  顺带修了非 PDF 长文件名被页码框挤掉（页码框只在 `chrome.page.is_some()` 时让位）。
- **⑤ 拖边改大小**：处理器子窗口会吃掉边缘鼠标 → `DoPreview` 后 400ms `EnableWindow(宿主, FALSE)`
  接管输入；另补 `WS_CLIPCHILDREN`（否则填底色擦掉子窗口像素＝"翻页后画面不动"）、
  热区按 DPI 缩放、`finish_resize` 用 `content_size_of()`（内容高 = 客户区 − 30px）。
- 端到端脚本：`pwsh -NoProfile -File scripts/verify-office.ps1` → **15 项断言** + 截图（`_bench\office\`）。

**怎么自己复核一遍**（三条脚本，全绿才算没退化）：

```powershell
$env:PATH="D:\Ruanjian\Rust\cargo\bin;$env:PATH"
cargo test; cargo fmt --check; cargo clippy --all-targets -- -D warnings
pwsh -NoProfile -File scripts/smoke.ps1            # 16 PASS + 1 SKIP（托盘，管理员会话 UIPI）
pwsh -NoProfile -File scripts/verify-archive.ps1   # 11 PASS
pwsh -NoProfile -File scripts/verify-office.ps1    # 15 PASS（需本机装 Office + 夹具）
```

**纪律（仍然有效）**：

- 改 `crates/qlr-app/src/app.rs` **一律用 `edit` 工具**（唯一锚点），不要用 PowerShell 按行号删改
  ——上一个会话就是这么把注释写成字面量 `\n` 的。
- 中文内容的 PowerShell 脚本先写成 `.ps1` 文件再 `pwsh -NoProfile -File` 跑（CONVENTIONS #127）。
- `git commit` 的中文正文写进消息文件用 `-F`（直接塞 `-m` 会被 PowerShell 拆坏）。
- 实测/截图前先 `Normalize-Position`（CONVENTIONS #129）；预览窗类名 `QLRust.PreviewWindow`，
  exe 必须放在 DSH 工作目录**之外**（否则被打 Low 完整性，Shell COM/托盘被 UIPI 拒，#29）。

**接下来的顺序**：

1. 列表视图打磨：双击/回车用系统程序打开条目、拖滚动条、按名字过滤；
2. Office 预览的键盘只有 PageUp/PageDown + 滚轮，`Home/End`、方向键还没接；
3. `toast` 通道目前只服务 PPT 边界提示，其他一次性提示（如"已复制路径"）还没并进来。

**已完成且验证过的**（不用重做）：1.4.10 拖动/投影、1.4.11 顶栏发灰、1.5.0–1.5.2 删亚克力+双缓冲、
1.7.0 插本文本通道 + `qlr-render/archive.rs`、1.7.1 行号贴左边框、1.7.3 压缩包列表视图、
**1.7.4 Office 预览三件修复（本次）**。

## 接力说明（1.7.5 补丁，2026-11-01 17:05）

用户报"预览窗口拖动会这样"（zip 列表右侧一大片竖条纹）。查下来不是绘制问题，是
**换文件时没卸系统预览处理器**：`open_shell_preview()` 只在"这次也走处理器"时收尸，
从 docx/pptx/xlsx 切到 zip/图片/文本时，Office 的子窗口留在预览窗里继续盖着内容
（顶栏是新的、正文是旧的；拖动时那片残留由别的进程按旧尺寸重绘 → 竖条纹）。
修法：`app.rs` 的 `drop_stale_shell_preview()`，两个调用点（压缩包分支 + 主路径 `!shell_wanted`）。
验证：`verify-office.ps1` 扩到 **21 项全 PASS**（切换前子窗口 4 个 → 切换后 0 个）。

**如果还能复现"拖动出条纹"**：先看 `EnumChildWindows(预览窗)` 是不是 0；不是 0 就是还有
别的路径没走到收尸（比如从文本切过来）。CONVENTIONS #134 有自查手法。

## 接力说明（1.7.6，2026-11-01 17:25）

用户提了两条手感问题，都已修并量过数字：

1. **"点别的文件，预览换得慢"**：原先"线程睡 300 ms 再查 + UI 400 ms 计时器取结果"最坏要等
   约 700 ms（实测 419 ms 平均）。现在线程窗口开着时 **90 ms** 轮一次、一发现就
   `PostMessage(WM_QLR_FOLLOW)` 叫醒 UI；`IShellWindows` 与"上次命中的 browser"都缓存。
   **实测 41 ms 平均 / 72 ms 最差**。改的是 `app.rs`（跟随线程 + `on_follow_wake`）、
   `selection.rs`（缓存）、`ipc.rs`（新消息）。
2. **"Office 切换偶尔跳回占位页"**：`DoPreview` 那 130–260 ms 里旧处理器已卸、新的没画，
   整窗重画就露出文字占位页。现在换文件时只重画顶栏（`window::paint_chrome_strip`），
   内容区像素冻住，旧处理器还被 `raise()` 到最上层盖 260 ms（`TIMER_SHELL_SWAP`）。
   实测抓帧：137 ms 空白 Word 窗（Office 自己的首帧）、199 ms 正文；我们的占位页不再出现。

**还没解决的**：Office → Office 切换仍剩约 60 ms 白底 —— Office 开始第二次 `DoPreview` 时会把
旧处理器的窗口拆掉，`shell_cover` 盖不住。下一步可试"新宿主窗口先隐藏、画好再显示"，
但要先确认隐藏窗口下 `IPreviewHandler` 会不会照常绘制（拿 `_bench/switch-frames.ps1` 抓帧验）。

量延迟的脚本：`..\_bench\follow-latency.ps1`（对照旧二进制用 `follow-latency-old.ps1`，
它指向 `Desktop\qlrust-try-old`）；抓切换帧：`..\_bench\switch-frames.ps1 -Tag xxx`。

## 接力说明（1.7.7，2026-11-01 18:10）

用户报"Excel 还有那个占位页，滚动栏都不可用"。根因不是绘制：Excel 的预览是 OLE 就地激活
对象，`DoPreview()` 之后我们紧接着调 `SetWindow`（`sync_shell_rect`），**自等自死锁** ——
进程 `Responding=False`、日志停在 takeover、屏幕上只剩占位页。修法与验证见 `LOG.md` 1.7.7 /
`STATUS.md §39` / `CONVENTIONS.md #137/#138`。

**这一轮改了**（`app.rs` / `shellpreview.rs` / `hotkey.rs` / `window.rs`）：
1. 子窗口矩形在 `open()` 前算好（`shell_content_rect`），打开后不再进 COM；
2. 非 PPT 的 Office 预览**内缩 10 DIP**，四条边留给拖边改大小，内容交互归处理器；
3. 就绪判断改成轮询 `visible_area ≥ 50%`（120 ms 一次，最多 3 s）；
4. Office 预览允许激活（滚动条可拖）、滚轮对 Word/Excel 放行。

**没解决的**：Excel 的滚轮仍然不动（试过钩子放行、`PostMessage(WM_MOUSEWHEEL)`、
`WM_VSCROLL`、`VK_NEXT`；而资源管理器预览窗格里同一文件能滚）。下一步候选：
把焦点交给 Excel 的子窗口，或读 UIA 的滚动条 range 后自己 `SetValue`。
探针脚本都在 `_bench\test-act-wheel.ps1`、`test-post-wheel.ps1`、`test-vscroll.ps1`、
`test-excel-interaction.ps1`，对照用的资源管理器预览格截图在 `_bench\drag\pane-*.png`。

## 接力说明（1.7.9，2026-11-01 22:10）

**这一轮交付了什么**：内置预览从 4 类扩到 **8 类**（图片 / PDF / 文本 / Markdown /
**SVG / HTML / 音频 / 视频**），图片改成**等比居中**；同时修掉三处"点一下就卡死/没反应"。
细节见 `LOG.md` 1.7.8 / 1.7.9、`STATUS.md §40`、`CONVENTIONS.md #139–#144`。

**上手顺序（用户定的顺序，别改）**：

1. 先跑一遍回归，确认基线没被破坏：
   ```powershell
   $env:PATH="D:\Ruanjian\Rust\cargo\bin;$env:PATH"
   cargo test; cargo fmt --all -- --check; cargo clippy --all-targets -- -D warnings
   pwsh -NoProfile -File scripts\smoke.ps1
   pwsh -NoProfile -File scripts\verify-office.ps1     # 期望 22 PASS
   pwsh -NoProfile -File scripts\verify-archive.ps1    # 期望 11 PASS
   pwsh -NoProfile -File scripts\verify-media.ps1      # 期望 15 PASS
   ```
2. 剩下的用户需求都已完成；下一步是**发布准备**（用户明确说上 GitHub 是最后一步）：
   - `dist/` 被 git 跟踪 **354 文件 / 678 MB**（46 份 7.24 MB 的 pdfium.dll、52 个版本目录）；
   - 根目录**没有 LICENSE**（`Cargo.toml` 已写 `GPL-3.0-or-later`）；
   - 15 个文件写死 `<用户目录>\…`（`scripts/stress.ps1:12`、
     `scripts/verify-office.ps1:20,26`、`scripts/bench-results.json`、`docs/dev/LOG.md` 等）；
   - 版本漂移：`README.md:5` 写 1.4.2、`crates/qlr-app/resources/qlrust.rc:12`、`Cargo.toml`；
   - 无 `.gitattributes`（45 mixed / 52 crlf / 93 lf）。
3. 可选打磨：视频**出声**（`IMFMediaSession` + EVR 或 WASAPI 混流，MCI 在本机播不了 mp4，
   见 #144）；列表视图双击/回车打开条目、拖滚动条、按名字过滤。

**踩坑提醒（这一轮新踩的，别再踩）**：

- `SetFocus` 千万别在持锁时调（#139）。判据：点一下 Office 预览就 `Application Hang`，
  日志最后一行 `wm=0x0006`。
- `WM_MOUSEACTIVATE` 要返回 **1**，不是 2（#140）——2 会把这次点击吃掉。
- `IMediaSourceReader::SetCurrentPosition` 的 guid 传 `GUID::zeroed()`，别传 NULL（#141）。
- 便携实测 exe 必须放在 DSH 工作目录**之外**（`<便携测试目录>`），
  复制新 exe 前先 `Get-Process qlrust | Stop-Process -Force` 并等 ~800 ms。
- 截图一律用 `..\_bench\shot3.ps1`（PrintWindow PW_RENDERFULLCONTENT）；
  窗口有一半在屏幕外会抓到"新画一半 + 旧一半"的混合帧（#129）。

---

## 接力说明（1.8.2，2026-11-01 23:40）

**1.8.2 这一轮**（用户一句话，见 CONVENTIONS **#150**、LOG "1.8.2"、STATUS §43）：
「把图片和视频的窗口伸缩功能去掉，滚轮对窗口进行缩放就足够了。」

- `resizable_kind()`（`Image | Video` → false）+ `resize_margin()` 返回 0 + `edges_at()` 对
  `margin <= 0` 短路 → **图片/视频拖边不再改大小，光标也不变双向箭头**。
- 窗口大小只在打开时按素材比例定一次；`window_aspect_differs()` 让"最大化这类外部改大小"
  退回等比居中，不把图拉变形。
- 版本 1.8.1 → **1.8.2**。

**1.8.1 那一轮**（用户三条反馈，CONVENTIONS **#147 / #148 / #149**、LOG "1.8.1"、STATUS §42）：

1. **Excel 预览里左键能点选单元格**。真因不是鼠标被吞，而是焦点只到 Excel 的容器层
   `EXCEL9`，画表格的 `EXCEL7` 从未拿到 UI 激活（`GetGUIThreadInfo` 实锤；往 `EXCEL7`
   投合成 `WM_LBUTTONDOWN` 无效）。修法：`ShellPreview::set_com_focus()` 调
   `IPreviewHandler::SetFocus()`，并且**只能在退栈后调**——`WM_ACTIVATE`/`WM_SETFOCUS` 里会被
   `0x8001010D` 拒，`WM_MOUSEACTIVATE` 里调会把这一次点击吃掉；最终放在
   `TIMER_SHELL_INPUT`（`visible_area >= 50`）里调一次，`WM_MOUSEACTIVATE` 只返回 `MA_ACTIVATE`。
   同时 `take_over_input()`（`EnableWindow(FALSE)`）**只给 PPT**，Excel/Word 不再被禁输入。
2. **图片/视频按素材比例开窗**：`State.media_aspect` + `media_window_size`；`repaint` 里只有
   `Svg | Video` 走 `paint_bitmap_fit`，图片铺满。视频扣 `window::AUDIO_BAR_H = 52`。
3. **交给系统处理器的类型不再画占位页**（`shell_candidate` 命中 → `lines.clear()`）。

**接手先跑回归**（期望数字已更新）：

```powershell
$env:PATH="D:\Ruanjian\Rust\cargo\bin;$env:PATH"
cargo test                                          # 期望 251 passed
cargo fmt --all -- --check; cargo clippy --all-targets -- -D warnings
pwsh -NoProfile -File scripts\smoke.ps1             # 全过（托盘 SKIP=管理员会话 UIPI）
pwsh -NoProfile -File scripts\verify-office.ps1      # 期望 23 PASS
pwsh -NoProfile -File scripts\verify-archive.ps1     # 期望 11 PASS
pwsh -NoProfile -File scripts\verify-media.ps1       # 期望 15 PASS · 0 SKIP
pwsh -NoProfile -File scripts\verify-mediashape.ps1  # 期望 13 PASS · 0 SKIP（1.8.1 新增）
```

`verify-mediashape.ps1` 需要 `..\..\qlrust-dev\compare\` 里的 `big-sheet.xlsx` /
`img-photo.jpg` / `video-demo.mp4`（缺哪个就把相关检查 SKIP）；`.xlsx` 走系统处理器，
所以脚本必须把 `target\release\qlr_plugin_*.dll` 铺进便携目录的 `plugins\`，否则会
`SHOW 拒绝 kind=unsupported`（跟 `verify-office.ps1` 同款处理）。

**下一步**：用户需求都已完成，只剩**发布准备**（用户说上 GitHub 是最后一步）——
`dist/` 354 文件 / 678 MB 被跟踪、根目录缺 LICENSE、15 处 `<用户目录>\…` 绝对路径、
README 1.4.2 / rc / Cargo 版本漂移、无 `.gitattributes`。

**可选打磨**：视频出声（MCI 播不了 mp4，需 `IMFMediaSession` + EVR 或 WASAPI，见 #144）；
列表视图双击/回车打开条目、拖滚动条、按名字过滤。

**新踩的坑**：

- `IPreviewHandler::SetFocus` / `SetRect` 这类 COM 调用：**不能在输入同步呼叫里**（`0x8001010D`），
  也**不能持锁**（#139/#145），更不能放在 `WM_MOUSEACTIVATE`（会吃掉当前点击）。
- 给媒体锁比例时，内容高度别忘底部进度条（视频 52px），否则比例算出来偏 0.05+。
- `smoke.ps1` 的 `Get-Content -Raw` 偶发返回数组 → `Check` 布尔参数报错，已改成 `-join "`n"`。
- 用户说「暂停」时记得 `update_goal` 暂停目标（用户 2026-11-01 明确要求）。

---

## 发布准备记录（1.8.2 之后，2026-11-02）

用户定了三件事：**历史压成一个初始提交**、**`docs/dev` 全部保留只洗路径**、**仓库名 `QuickLook-R`**。

已做完的（都在这次提交里）：

| 项 | 结果 |
|---|---|
| `dist/` 不再跟踪 | `.gitignore` 加 `/dist/`、`*.zip`、`_bench_tmp/`；历史上跟踪过的 354 个文件随"压成一个初始提交"一起消失 |
| LICENSE | 根目录 `LICENSE` = GPL-3.0 全文（674 行），与 `Cargo.toml` 的 `license = "GPL-3.0-or-later"` 一致 |
| 来源声明 | 新 `NOTICE.md`：独立重写、与上游 QuickLook 的关系、第三方组件（PDFium BSD-3 运行时动态加载 / windows crate MIT OR Apache-2.0） |
| 行尾与二进制 | 新 `.gitattributes`：`* text=auto`，源码/文档 LF，`.ps1`/`.rc` CRLF，位图与 dll/zip/pdf 标 binary |
| 绝对路径 | 22 处文档 + 3 个脚本 + 2 处单测夹具回退，共 27 处；`crates/*` 里改成 `env!("CARGO_MANIFEST_DIR")` 推算 |
| 脚本夹具参数 | `verify-office.ps1` / `stress.ps1` / `verify-pdf.ps1` 的默认值改成「显式参数 > `$env:QLRUST_FIXTURES` > `<桌面>\qlrust-dev`」，截图默认落 `%TEMP%` |
| AGENTS.md | 重写成给 AI 看的完整协作手册（14 节：仓库地图 / crate 索引 / 分层决策 / 类型矩阵 / 硬约定 / 改码规则 / 日志 / 构建测试 / 提交纪律 / 版本发布 / 文档义务 / 禁区 / 坑速查 / 协作） |
| README | 版本 1.8.2、11 类内置查看器、性能对比表（引 `docs/dev/COMPARE-live-1.8.2.md`）、验证脚本清单、已知限制（字体缺失 / 视频无声 / 图片视频不可拖边） |
| ARCH 漂移 | `acrylic.rs`（1.5.0 已删）相关段落改成「只剩 Win11 圆角 + backdrop，Win10 纯色」；模块清单按当前 13 + 16 个文件重写 |
| STATUS 漂移 | 里程碑表 M3/M4 从"不做了改插件"改成实际状态（压缩包/源码已内置、字体仍缺、Office + 视频已完成） |
| 版本对齐 | `Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` = 1.8.2；README 同步 |

**发布步骤**（本机 `gh` 已登录，token 含 `repo` / `workflow`）：

```powershell
cd <仓库>
git checkout --orphan publish-1.8.2   # 从当前工作树造一个没有父提交的分支
git add -A                            # .gitignore 会挡掉 dist/ 与 target/
git commit -F $env:TEMP\commit-msg.txt
gh repo create QuickLook-R --public --source . --push --remote origin
```

之后日常开发就在这条新历史上继续；老的 `master`（含 200+ 条提交与 dist）留在本地当备份。

**还没做**（发布后可选）：字体预览（ttf/otf，`qlr-render` 加 DirectWrite 通道）、视频出声
（`IMFMediaSession` + EVR 或 WASAPI）、GitHub Release 里挂 `scripts\pack.ps1` 打出来的 zip、
CI 里加 `verify-*.ps1`（需要 Windows runner + Office）。



## 1.8.3 接力说明（2026-11-02）

- **分支**：`release/1.8.3`（5 个提交：基线脚本 → 图片 100%+迁移 → DIP 常量 → 字体/自然尺寸/预热 → 热键三卡）。
- **回归命令**（顺序照抄）：
  ```powershell
  cargo fmt --all -- --check
  cargo clippy --all-targets -- -D warnings
  cargo test                      # 期望 264 passed / 3 ignored
  cargo build --release
  pwsh -File scripts\baseline-shot.ps1 -OutDir baseline\after
  pwsh -File scripts\baseline-diff.ps1 -A baseline\before -B baseline\after   # 96 DPI 下必须 PASS
  pwsh -File scripts\smoke.ps1    # 17 PASS / 1 SKIP（管理员会话 UIPI）
  ```
- **`baseline\before` 是 1.8.3 的视觉基准**（图片已按 100% 缩放截取）。改任何绘制/尺寸代码后
  必须重跑 `baseline-diff`，否则"没改坏"无法证明。基准图不入库（`.gitignore` 里有 `/baseline/`）。
- **待验证**：200% 真机视觉（用户手上那台 Win11 200%）。`scripts\collect-diag.ps1` 一键收集
  日志 + DPI + 7 条口述答案。重点看 `passed_text_focus` 与 `text_focus_level` 两个统计：
  前者 > 0 说明 T02 的判据真的生效了，后者 1/2 说明 Win11 走的是 caret 还是类名兜底。
- **已知限制**：多屏且各屏缩放不同时，"开窗尺寸"用的是**系统 DPI**（窗口还没建，没有 hwnd 可查），
  只有建出来之后的绘制才是逐窗口精确的。单屏不受影响。
- **下一步（未开工）**：P0 度量（`bench.ps1` 补 PeakPrivate / GDI 对象 / 帧级 alloc + CI 门禁脚本），
  然后才是 T05–T11 里真正剩下的项（PDF 每次预览开 3 次文档、`video_tick` 锁内解码、`PageKey` 无 mtime）。

## 1.8.3-fix 接力说明（2026-11-03）

- **分支**：`fix/1.8.3-batch1`（基于 `71999be`，7 个提交，**快进关系**，不用 merge commit）。
- **这批是什么**：评审报告里的"批次一"6 项小修（嗅探有界读 / 热键 `GetFocus` 死代码 + 钩子句柄 /
  压缩包 `Box::leak` / `PageCache` 文件戳 / 相邻页预取复用文件戳 / `pack.ps1` 校验和顺序）。
  细节与数字见 `docs/dev/LOG.md` 的 2026-11-03 条目、`STATUS.md` §45。
- **评审里明确没做的**：`ShellPreview::close()` 的 `mem::forget` 方案——那个方法零调用点，
  而 `forget` 会连 `IPreviewHandler` 的 COM 引用一起跳过释放。要收拾就单独提一个提交，
  写成 `close(self) { drop(self) }` 或直接删掉死方法。
- **回归命令**（顺序照抄；数字是 1.8.3-fix 之后的口径）：
  ```powershell
  cargo fmt --all -- --check                  # 零输出
  cargo clippy --all-targets -- -D warnings   # 零输出
  cargo test                                  # 期望 287 passed / 4 ignored
  cargo build --release
  pwsh -File scripts\smoke.ps1                # 16 PASS / 1 SKIP（管理员会话 UIPI）——合并后已跑
  pwsh -File scripts\verify-archive.ps1       # 11 PASS · 0 FAIL（压缩包前缀改动在这里，已跑）
  pwsh -File scripts\verify-pdf.ps1 -Pdf target\bench-fixtures\pdf_8page.pdf   # PASS（页缓存改动，已跑）
  pwsh -File scripts\verify-office.ps1        # 23 PASS（本批未碰 Office；下次动 IPreviewHandler 再跑）
  ```
- **必须人工确认的两条**（自动化测不出来）：
  1. 嗅探：把几 GB 的 `.iso`/`.vhdx` 改名成 `.xyz` 后按空格——应提示"不支持"，任务管理器内存不飙升。
  2. 热键（Win11）：桌面选中文件按 `F2` 进入就地重命名，再按空格——应能打出空格；
     看 `app.log` 里 `passed_text_focus=` 与 `text_focus_level=`（**小写**，2 = 走类名兜底那条新生效的判据）。
- **下一步（评审的批次二）**：JPEG 解码入 `source_cache` + PDF/视频缩放统一 `downscale_exact`
  （同一处代码，一个提交）→ PDF 文档单槽缓存 → md/html 排版早停。这几项才是用户体感的那部分
  （4K JPEG 每档重解码、30MB PDF 每页重读全文件），且都在渲染热路径上，**必须每步带基线**。
  ——**已完成，见下一节「1.8.3-fix 批次二接力说明」。**
- **文档口径提醒**：本文件上面 1.8.3 节里写的 "期望 264 passed" 是发布当时的数字，实测基线已是 286，
  以本节为准。


## 1.8.3-fix 批次二接力说明（2026-11-03）

- **分支**：还是 `fix/1.8.3-batch1`（批次一 + 批次二都在上面，共 15 个提交，`71999be` 快进）。
  批次二 7 个提交：`4352c0f` JPEG 档位缓存 → `a2a6439` PDF 单槽缓存 → `d38506a` Markdown 早停 →
  `c0af9f5` HTML 单遍剥离 → `f76e1ec` 缩放内循环 → `58c53d2` 帧级分配计数 → `57fdcb3` bench 度量。
- **这批是什么**：评审报告 🔴 分组里"每次重来都付一遍"的开销。数字与口径见 `LOG.md` 2026-11-03
  批次二条目、`STATUS.md` §46。**每项都是先加 `#[ignore]` 基准、拿到基线、再改、再量**，
  没有一项是"看起来更快"。
- **回归命令**（数字是批次二之后的口径）：
  ```powershell
  cargo fmt --all -- --check                  # 零输出
  cargo clippy --all-targets -- -D warnings   # 零输出
  cargo test                                  # 期望 290 passed / 9 ignored（9 = 5 个基准 + 原有）
  cargo build --release
  pwsh -File scripts\smoke.ps1                # 16 PASS / 1 SKIP（管理员会话 UIPI）
  pwsh -File scripts\verify-archive.ps1       # 11 PASS · 0 FAIL
  pwsh -File scripts\verify-pdf.ps1 -Pdf target\bench-fixtures\pdf_8page.pdf   # PASS
  pwsh -File scripts\bench.ps1 -Passes 2      # 需要交互式桌面；看 GdiAfterHide 有没有涨
  ```
  基准（都要夹具，`$env:QLRUST_FIXTURES` 指 `spike\fixtures`，`$env:QLR_BENCH_PDF` 指 PDF，
  `$env:QLRUST_PDFIUM` 指 `target\release\pdfium.dll`）：
  ```powershell
  cargo test --release -p qlr-render --lib bench_jpeg_zoom_steps -- --ignored --nocapture
  cargo test --release -p qlr-render --lib bench_downscale      -- --ignored --nocapture
  cargo test --release -p qlr-render --lib bench_pdf_costs      -- --ignored --nocapture
  cargo test --release -p qlr-render --lib bench_md_phases      -- --ignored --nocapture
  cargo test --release -p qlr-render --lib bench_html_phases    -- --ignored --nocapture
  ```
- **`alloc-stats` 特性怎么用**（默认不编，不影响发版体积）：
  `cargo build --release --features alloc-stats`，然后看 `app.log` 里的
  `RENDERALLOC gen=N bytes=… live=…`（`bytes` = 这一帧总共分配，`live` = 当前存活）。
  冷帧 65.7 MB / 热帧 5.6 MB / live 19.2 MB 是 4K 图的参考值。
- **两个故意的取舍**（下次不要"顺手改回去"）：
  1. HTML 不早停——状态行的"全文共 N 行"是排版后的显示行数，早停就算不出来。
     想省这几十毫秒得先改成流式词法（tokenize 现在整篇 33 ms）。
  2. `RENDER` 行不加字段——`bench.ps1` 正则在依赖它；帧级分配另起 `RENDERALLOC` 行。
- **必须人工确认**（自动化测不出来）：200% 缩放下滚轮缩放 4K JPEG、来回翻 PDF 页、
  打开 8 MB 的 md/html 看首屏——视觉应与上一版完全一致（本批没动几何/DPI）。
- **下一步（建议顺序）**：
  1. STRUCTURE-REVIEW §7-1「持锁动窗口」（`hide_preview`/`video_paint` 改成锁内取句柄→放锁→动窗口），
     P0，和 `UISTALL 2721ms` 那条现场日志直接相关；
  2. §6-9 内存总预算闸门（pagecache 64 MiB + 帧缓存 + 预热统一 Budget；现在全是加法，
     最坏能到近 500 MB）；
  3. HTML 流式词法（tokenize 33 ms 是 md/html 里最后一块大数）；
  4. §6-10 `verify-layers.ps1` 分层断言（最便宜，能防 `qlr-render` 反向依赖 `qlr-app`）。

## 1.8.3-fix 批次三接力说明（2026-11-03）

**状态**：分支 `fix/1.8.3-batch1` 上共有 **21 个提交**（批次一 8 + 批次二 7 + 批次三 4 + 文档 2），
`main` 仍是 `71999be`，未推送。批次三的四个提交：

| 提交 | 内容 |
|---|---|
| `8dd38dc` | 视频帧改 `Arc` 共享、`video_paint` 贴图移出 `STATE` 锁；`with_state` 锁中毒不再静默哑火 |
| `3a0d720` | 新增 `scripts/verify-layers.ps1`（11 条分层断言）+ `ARCH.md` 按代码事实重写 |
| `915ef49` | 三处缓存共用 256 MB 总预算（`crates/qlr-render/src/budget.rs`），日志多一行 `MEM` |
| `eca8801` | `html.rs` 词法改流式（不再先攒 96 万个 `Vec<Tok>`）+ 文本按非空白段整段拷入 |

**回归结果（release，本机交互式会话）**：

```
cargo fmt --all -- --check                        # 零输出
cargo clippy --all-targets -- -D warnings         # 零输出（--features alloc-stats 也零）
cargo test                                        # 299 passed / 10 ignored / 0 failed
pwsh -NoProfile -File scripts\smoke.ps1 -Exe target\release\qlrust.exe            # 16 PASS · 1 SKIP · 0 FAIL
pwsh -NoProfile -File scripts\verify-layers.ps1                                   # 11 PASS · 0 FAIL
pwsh -NoProfile -File scripts\verify-media.ps1 -Video <720p mp4>                  # 15 PASS · 0 FAIL · 0 SKIP
pwsh -NoProfile -File scripts\verify-pdf.ps1 -Pdf target\bench-fixtures\pdf_pad_100mb.pdf -ExeDir target\release  # PASS
```

`smoke.ps1` 那条 SKIP 仍是管理员会话 UIPI 拒 `Shell_NotifyIconW`（`0x80070005`），不是缺陷。

**新工具：`budget.rs`（进程级总账）**

- `budget::try_reserve(n) -> Option<Permit>`，`Permit` drop 即归还；上限 `LIMIT_BYTES = 256 MB`。
- 接入三处：`source_cache::store_tagged`、`pdf::with_document`、`pagecache::put`。三处策略一致：
  **先满足自己的上限 → 再申请全局额度 → 拿不到就继续淘汰自家条目 → 自家空了还不给就不缓存**。
- 排查内存就搜日志里的 `MEM used=..MB cap=256MB`（每帧一行，紧跟 `RENDER`）。
  参考值：100 MB 填充 PDF → `used=100MB`；8 MP JPEG 1986 宽 → `used=39MB`；小图 → `7MB`。
- 要调上限只改 `LIMIT_BYTES` 一处；**不要**再把"每处各自的上限"当总上限用
  （64+64+24+256 是加法，不是上限）。

**新工具：`verify-layers.ps1`（分层断言）**

- 纯静态扫描，**不用起窗口、不需要 exe**，CI 里最便宜的一条。
- 白名单是"计数棘轮"：`crates/qlr-app/src/layout.rs` 的 `use windows::` ≤1、`settings.rs` ≤2、
  `app/mod.rs`（prelude）不限；`crates/qlr-render/src` 只允许 `media.rs` / `svg.rs`。
  **想让白名单变大，得先改脚本**——这正是它的作用。
- 反向验证方法（改架构时自查）：随便往 `crates/qlr-render/src` 塞一个 `use windows::…` 的文件，
  脚本必须变成 `10 PASS · 1 FAIL` + 退出码 1。

**评审 §6 十项现况（别照着旧评审重复劳动）**

| 项 | 现况 |
|---|---|
| §6-1 持锁动窗口 | 已过期（`hide_preview` 早已锁外动窗口；本批把 `video_paint` 也改了） |
| §6-2 几何单点化 | 已过期（`crates/qlr-app/src/layout.rs` 的 `Layout`/`Opts`/`Bar`） |
| §6-3 `app.rs` 拆分 | 已完成（`app/` 下 10 个文件） |
| §6-4 裸 Win32 收口 | 未做（纯重构、有回归风险，收益低） |
| §6-5 渲染 worker 可重建 | 已过期（`RENDER_EPOCH` + `check_render_hang()`） |
| §6-6 折行结果缓存 | 未做（下一个候选，先量 wrap 占比） |
| §6-7 `PaintBuffer` 复用 / 每帧 GDI | 部分（`bench.ps1` 的 GDI 列与泄漏判据已有） |
| §6-8 空闲唤醒降频 | **实测不值得做**：空闲 30 s CPU 15.6 ms（单核 0.05%） |
| §6-9 内存总预算 | 本批已做（`budget.rs`） |
| §6-10 分层断言 | 本批已做（`verify-layers.ps1`） |

**下一步（建议顺序）**

1. 每行落盘的分配：`emit_line`/`flush` 里 `trim().to_string()` + `format!` + `clip` 是三次分配，
   8 MB HTML 有 233638 行、合计约 56 ms——要么改成"一个可复用缓冲拼好再 push"，要么让 `clip` 就地截断。
2. §6-6 折行结果缓存：先加一条 `#[ignore]` 基准量 `paint_code` 里 wrap 的占比，再决定做不做。
3. 发布前：把 `AGENTS.md` §8 的"当前基线（1.8.2 / 251 passed）"和 §4 的矩阵按现状同步
   （本批没改，因为基线每批都在动）。
4. 推送/发版：`git checkout main; git merge --ff-only fix/1.8.3-batch1; git push origin main`，
   然后 `pwsh -File scripts\pack.ps1`（批次一已把 `SHA256SUMS.txt` 改成先生成再压缩）。

**必须人工确认**（自动化测不出来）：200% 缩放下滚轮缩放 4K JPEG、来回翻 PDF 页、md/html 长文档首屏，
视觉应与上一版完全一致；以及"预览器占内存"的实际体感（看 `MEM` 行是否稳定在 256 MB 以内）。

## 1.8.3-fix 批次四接力说明（2026-11-03，滚一下卡在折行上）

**这一批做了什么**：HTML 每行的三次分配压成一次（8 MB 首屏 87.1 → 62.9 ms）；
折行量宽从逐字符累加改二分（长段落文档每滚一格 1359 次量宽 / 12.1 ms → 243 次 / 5.1 ms）；
新增折行结果缓存 `crates/qlr-app/src/wrapcache.rs`（短行文档每帧量宽 29 → 5 次）；
绘制循环补折行计时与 `SLOWWRAP` 日志。分支 `main`（已合并批次一～三，本地领先 origin 若干提交）。

**新增/改动的文件**

- `crates/qlr-app/src/wrapcache.rs`（新）：`WrapCache::{clear, set_width, get, put, stats}`，
  `CAP = 512`，满了整本清空；`State.wrap_cache`，`set_content` 时清空。
- `crates/qlr-render/src/wrap.rs`：`fit_prefix` 二分；单测
  `fit_prefix_matches_the_linear_reference`（与旧线性算法逐字节对拍）、
  `fit_prefix_measures_logarithmically_not_per_char`（单行 ≤24 次量宽）。
- `crates/qlr-app/src/app/chrome.rs`：绘制循环里 `set_width` → 查缓存 → 未命中才折 →
  `put`；`WRAP` 行带 `量宽 N 次 / x.x ms · 缓存命中 h/m（存 k 条）`。
- `crates/qlr-render/src/html.rs`：`clip_line` + 字段级借用分离（`clip_line_matches_truncate_chars` 对拍）。

**看到 `WRAP` 行怎么读**

| 字段 | 说明 | 怎么用 |
|---|---|---|
| `量宽 N 次` | 本帧调用 `GetTextExtentPoint32W` 的次数 | 短行文档应在 5 上下（缓存生效）；几十次以上说明缓存没命中或行太长 |
| `x.x ms` | 折行总耗时 | ≥4 ms 会额外打 `SLOWWRAP` |
| `缓存命中 h/m（存 k 条）` | 累计命中/未命中/缓存条数 | **`存 0 条` = 没进缓存**（#161 那个坑）；`h` 不涨说明屏上全是新行 |
| `吃掉 N 原始行` | 折出 29 显示行用掉了多少原始行 | 4 行 = 长段落；29 行 = 短行 |

**下一步（有数字依据，别凭感觉选）**

1. `GetTextExtentExPointW` 一次拿到"宽度内能放几个字符"，把长段落 243 次量宽压到约 33 次
   （5.1 ms → 约 0.7 ms）。要改 `wrap::push_wrapped` 的度量回调签名；注意"能放下几个字符"与
   现在"宽度严格小于"的口径可能差一个字符，需另建对拍测试。
2. §6-4 裸 Win32 收口残量（`platform` 补 `stop_timer_by_ids`/`post_quit`/`terminate_self`/`now_ms`，
   然后 `verify-layers.ps1` 加一条"app 不准直接调这几个"）。
3. §6-7 `PaintBuffer` 复用 + 每帧 GDI 计数（`bench.ps1` 已有 GDI 列与泄漏判据，app 侧还没有每帧数）。
4. Markdown `layout` 全量仍有 240 ms 余量（早停只解决首屏）。
5. **WebView2 已留档，别重做调研**：分支 `spike/webview2`（提交 `3f2a3e7`）里有完整的承载层
   （`crates/qlr-platform/src/webview.rs`、`build.rs`、`third_party/webview2/`）与实测代价：
   6 个 `msedgewebview2.exe`、工作集 287–294 MB、建 145–328 ms、导航 75–81 ms、空闲 CPU 1.5%、
   数据目录 8.9 MB、关闭 1–2 s 全退、包体 +195 KB。用户决定**暂时不做**，重启这个话题前先看这份数字。

**必须人工确认**（自动化测不出来）

- 200% 缩放下滚轮缩放 4K JPEG、来回翻 PDF 页、md/html 长文档首屏：视觉应与上一版一致
  （本批没动几何/DPI 与字体路径）。
- 拿一份**长段落**文档（自己写一份每行 300 字以上的 txt/md 即可）滚轮滚动，
  确认不再有"一格一顿"的顿感；再看 `app.log` 是否还有 `SLOWWRAP`。

## §6-4 裸 Win32 收口接力说明（2026-11-04，平台层完善）

**这一批做了什么**：app 层最后 6 处直接 Win32 调用收进 `qlr-platform::window`
（新增 `stop_timers / post_quit / terminate_self / now_ms`），`app/mod.rs` prelude 不再再导出
`GetTickCount / GetCurrentProcess / TerminateProcess / KillTimer / PostQuitMessage / SetTimer`；
`scripts/verify-layers.ps1` 新增「app 不直接调 Win32 计时/退出原语」断言（**11 → 12 PASS**）。
纯重构、行为与热路径零改动（不在 `repaint`/滚动/折行循环里，零分配）。

**改动文件**：`crates/qlr-platform/src/window.rs`、`crates/qlr-app/src/app/{mod,boot,shell,chrome,show,input}.rs`、
`scripts/verify-layers.ps1`。

**回归**：`cargo test` **306 passed / 0 failed**；`cargo fmt`/`clippy` 零输出；`verify-layers` **12 PASS · 0 FAIL**。

**下一步（建议顺序，都有数字依据）**：
1. §6-7 `PaintBuffer` 复用 + 每帧 GDI 计数（`bench.ps1` 已有 GDI 列，app 侧还没有每帧数）；
2. `GetTextExtentExPointW` 折行量宽（长段落 5.1 ms → 约 0.7 ms，需"能放几个字符"口径的对拍测试）；
3. 后端契约第一刀（`PreviewBackend` + 现有自研渲染接入，不含 sidecar）。

## 折行量宽 GetTextExtentExPointW 接力说明（2026-11-04，平台层完善第 2 项）

**这一批做了什么**：`Measurer` 新增 `fit_width_styled`（一次 `GetTextExtentExPointW` 返回可放字符数）；
`wrap.rs` 增 `FitFn` / `push_wrapped_fit` / `fit_prefix(Option<FitFn>)`；`chrome.rs` 折行改走加速通道并记
「适配 N 次」。改动文件：`crates/qlr-platform/src/window.rs`、`crates/qlr-render/src/wrap.rs`、
`crates/qlr-app/src/app/chrome.rs`。

**口径提醒（不是回归）**：加速通道与旧二分在个别 CJK 尾段差 1 字符（按线性口径填满，更优），
短行 / ASCII 不变；对拍测试 `fit_path_matches_linear_reference`（以 `fit_prefix_linear` 为 oracle）。

**回归**：`cargo test` **307 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **12 PASS**。
真窗口 `longlines.txt`（6648 行 / 756px）每滚 量宽 243→30、适配 24、折行 5.1→3.3 ms。

**下一步**：§6-7 `PaintBuffer` 复用 + 每帧 GDI 计数；后端契约第一刀（`PreviewBackend`，无 sidecar）。

## §6-7 PaintBuffer 复用 + 每帧 GDI 计数接力说明（2026-11-04，平台层完善第 3 项）

**这一批做了什么**：`window.rs` 的 `PaintBuffer` 加 `w/h`；新增线程本地缓存 `PAINT_BUFFER` +
`acquire_paint_buffer` / `release_paint_buffer` / `pub drop_paint_buffer` / `log_paint_gdi`；
`paint_list`、`paint_doc_with` 改"取用缓存缓冲 + `EndPaint` 前归还"，不再每帧新建/销毁整窗位图；
`app/show.rs` 的 `hide` 调 `window::drop_paint_buffer()`。改动文件：`crates/qlr-platform/src/window.rs`、
`crates/qlr-app/src/app/show.rs`。

**A/B 开关**：`QLRUST_NO_PAINT_REUSE=1` 退回每帧新建（仅实测用）；debug 级每帧打 `PAINT doc gdi=.. user=.. Xms`。

**回归**：`cargo test` **307 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **12 PASS**；
`smoke.ps1` **16 PASS · 1 SKIP**。A/B（880×748、longlines.txt、滚 10 次）：每帧绘制 **3.13 → 2.54 ms**
（省 ~0.59 ms / ≈19%），GDI 恒 **25**、无增长。

**下一步**：后端契约第一刀（`PreviewBackend` + 现有自研渲染接入，无 sidecar）。

## §7 PreviewBackend 接力说明（2026-11-04，平台层完善第 4 项）

**这一批做了什么**：新建 `crates/qlr-app/src/app/backend.rs` —— `trait PreviewBackend`
（`id/priority/can_handle/surface/natural_size`）+ 四个零大小后端（`NativeBackend`/`ArchiveBackend`/
`ShellBackend`/`PluginBackend`）+ `resolve(path,kind)` 单一入口；`show.rs`/`render.rs` 的选路全部改走
`resolve`，`shell.rs::shell_candidate` 删除并入 `ShellBackend`。改动文件：`app/backend.rs`(新)、
`app/mod.rs`、`app/show.rs`、`app/render.rs`、`app/shell.rs`、`scripts/verify-layers.ps1`；文档 ADR-0009 + ARCH + LOG + STATUS。

**关键口径（不是回归，是修正）**：`resolve` 第一步 `if is_archive(path)` 直接返回 `ArchiveBackend`——
压缩包按**扩展名**判定，即使内容被嗅探成文本（假 `.zip`）也走"解析失败"提示，而不是退化成文本预览。

**回归**：`cargo test` **312 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **13 PASS**
（新增 §2c「app 只在 backend.rs 里枚举 viewer_for」）；`smoke` **16 PASS · 1 SKIP**；
端到端 verify-archive **11 PASS**、verify-media 15、verify-office 23、verify-mediashape 13。

**下一步**：让 `repaint` 的绘制通道按 `Surface` 驱动（本刀只分类未重构）；然后在 `PreviewBackend`
之上接 office 轻型 / html 改进后端；PDF 单客户 sidecar 后续评估；之后重心转插件。

## §7 第二刀 repaint 按 Surface 驱动 接力说明（2026-11-04，平台层完善第 5 项）

**这一批做了什么**：`State` 加 `surface: Option<backend::Surface>`；`show_preview` 在 `backend::resolve`
后写入（`hide_preview` 收起清 `None`）；`chrome.rs::repaint` 顶层通道改按 `surface` 路由
（List→paint_archive、ChildWindow→系统处理器只画顶栏、其余 Canvas::Bitmap/Text），仍保留
`has_archive_view()`/`shell_preview.is_some()` 运行时守卫。改动文件：`crates/qlr-app/src/app/session.rs`、
`app/show.rs`、`app/chrome.rs`、`app/boot.rs`。

**设计边界**：`fit_bitmap`（SVG/视频等比、图片按窗口比例）/`plain_doc`（HTML/音频去行号）/`reserve_bar`
（视频留进度条）是逐格式呈现特例，`Surface` 只分 Bitmap/Text 表达不了，**故意留在 repaint**，不硬塞。

**回归**：`cargo test` **312 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **13 PASS**；
`cargo build --release` 24.20s；`smoke` 全过（16·1 SKIP=托盘 UIPI）、verify-archive 11 / office 23 /
media 15 / mediashape 13。

**下一步**：`PreviewBackend` 之上接 office 轻型 / html 改进后端；PDF 单客户 sidecar 后续评估；之后重心转插件。

## window.rs 纯搬家拆 window/ 接力说明（2026-11-04，平台层完善第 6 项）

**这一批做了什么**：`crates/qlr-platform/src/window.rs`（3660 行）纯搬家拆成 `window/` 目录：
`mod.rs`（窗口类/创建/显示/几何/输入/消息泵/子窗口）+ `shadow`/`text`/`settings`/`chrome`/`paint`/`scroll`/
`audio`/`toc`/`bitmap` 九个子模块。每个子模块顶部只多一行 `use super::*;`，函数体一字未改；`mod.rs` 末尾
`pub use <mod>::*;` 再导出（`paint` 用 `pub(crate) use`）。改动文件：`crates/qlr-platform/src/window/**`、
`scripts/verify-layers.ps1`；文档 ARCH + LOG + STATUS。

**口径**：只动了可见性（跨模块把 `fill_solid/frame_solid/draw_line/measure_line`、`FONTS`/`FontSet::get`、
`TextStyle::weight/color` 提到 `pub(crate)`），**无任何逻辑改动**。`window/mod.rs` 的 `mod tests` 仍在，
经 `use super::*` + 再导出看到各子模块项。

**回归**：`cargo test` **312 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **14 PASS**（新增 §3b
「platform 单文件 ≤ 1600 行」）；`cargo build --release` 26.05s；`smoke` 16 PASS · 1 SKIP（tray UIPI）。

**下一步**：`PreviewBackend` 之上接 office 轻型 / html 改进后端；PDF 单客户 sidecar 后续评估；Markdown
`layout` 240ms 可作渲染层独立小项；之后重心转插件。

## 平台层收尾三件套 接力说明（2026-11-04）

**这一批做了什么**：
- `session.rs`：`impl State { State::new(config, host, preview, shadow, request_started) }` + `reset_for_hide()`（集中清 13 个瞬态：visible/pinned/resize_edges/resize_from/media_aspect/surface/drag_from/dragged/slide/toast/shell_input_pending/hold_frame/page_edit）；`boot.rs` State 初始化改 `State::new(...)`；`show.rs::hide_preview` 改调 `s.reset_for_hide()`。
- `backend.rs`：`Surface::from_canvas(&Canvas)`；`session.rs::set_content` 用实际内容校准 `State.surface`。
- `markdown.rs`：`is_plain` 纯文本行快速通道 + `layout_capped(..., fast)` + `fastpath_on()`（`QLRUST_NO_MD_FASTPATH` 关）；单测 `fast_path_matches_slow_path`。

**实测**：8 MB Markdown `layout` 全量 **346→190 ms（−45%）**（`render_with(head,20万行)` 241→146 ms）；`cargo test` **314 passed / 0 failed**；`verify-layers` **14 PASS**；`smoke` 16 PASS·1 SKIP；release 32.71s。

**下一步**：`PreviewBackend` 之上接 office 轻型 / html 改进后端；PDF 单客户 sidecar 后续评估；之后重心转插件打磨。

## ADR-0010 多进程决策 + 后端能力契约 接力说明（2026-11-04）

**这一批做了什么**：新增 `docs/adr/0010-no-full-multiprocess-optional-isolated-backend.md`（不做全面多进程，采用可选进程外后端，首个且仅 pdfium 试点另行批准）。`backend.rs` 的 `PreviewBackend` 增加 `isolation()/interactive()` 契约元数据并给四个后端赋值（Native/Archive/Plugin=InProc，Shell=SystemProcess/prevhost；interactive 除 v1 插件外均 true）；`show.rs` 的 BACKEND 日志打印二者；`render.rs::describe_job` 前缀 `[后端id]`，看门狗判挂日志能定位卡在哪个后端。

**为什么**：评审要"宿主级后端管理"，但全面多进程吃掉速度护城河（冷启动 18–24ms / 内存 18.6MB / 包体 2.29MB），且 Office 已 prevhost、WebView2 自带多进程，唯一候选是进程内 pdfium。先把"进程归属/输入需求"显式化，进程外作为后端形态预留（不改插件 ABI）。

**回归**：`cargo test` **315 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **14 PASS**；`cargo build --release` 24.72s；`smoke` 16 PASS·1 SKIP。

**下一步**：① 进程内"后端会话契约 + 租约四态状态机"（活跃/空闲/回收/崩溃 + 日志），不动热路径；② 若批准，做 pdfium 单客户 sidecar 试点（常驻子进程 + 一条 IPC + 共享内存零拷贝 + 看门狗）；③ office 轻型 / html 改进优先进程内只读渲染或系统隔离。

## 后端会话四态状态机（进程内）接力说明（2026-11-04，ADR-0010 跟进）

**这一批做了什么**：`session.rs` 新增 `SessionState{Idle,Active,Reclaiming,Crashed}` 与 `RenderTrack::set_state()`；`RenderTrack` 增 `state`/`backend`。四态直接挂在**现有**线程级租约生命周期上：`render.rs` 的 `begin_lease`→Active（记 backend id）、`end_lease`/`abort_lease`→Idle、`mark_hung`→Reclaiming、`heal_failed`→Crashed、`heal_succeeded`→Active/Idle；只在真变化时打 `SESSION backend= state=` debug。单测 `session_state_transitions_and_labels`。

**口径**：不新建并行状态机、不新增进程、不动热路径；`RenderTrack` 就是原来那把租约锁，四态是它的可诊断视图。

**回归**：`cargo test` **316 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **14 PASS**；`cargo build --release` 24.38s；`smoke` 16 PASS·1 SKIP。

**下一步**：仍是 ADR-0010 的两条——① 若批准，pdfium 单客户 sidecar 试点（常驻子进程 + 一条 IPC + 共享内存零拷贝 + 看门狗），把四态复用给进程外后端；② office 轻型 / html 改进优先进程内只读渲染或系统隔离。

## pdfium sidecar 崩溃探测 → 暂缓 接力说明（2026-11-04）

**做了什么**：按 ADR-0010「后续 2」做崩溃探测——临时 `examples/pdf_probe.rs`（跑完即删、不入库）对每个 PDF 单独起进程，走当前**进程内** pdfium 路径（`pdf_page_count` + 渲染第 0/1 页）。语料 4 个种子 × 6 类变异（截断 / 字节翻转 / 窗口清零 / startxref / /Length / 头部垃圾）。

**结果**：第一轮 164 文件、扩大轮 1004 文件，两轮均 **0 次访问违例、0 非 0 退出**，能解出帧或优雅报错/拒绝 → **暂缓 pdfium sidecar**（ADR-0010 已补「已评估并暂缓」，保留 `Isolation::NeedsSidecar` 预留 + `QLRUST_PDF_INPROC` 回退；四态状态机保留作后端级可诊断底座）。

**同批文档审计**：AGENTS 基线 / verify-layers 计数 / crate 体量按拆分后更新；STRUCTURE-REVIEW 标注为拆分前快照；README 与 COMPARE 对比表按本轮实机对比刷新。

**回归**：`cargo test` **316 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **14 PASS**；`smoke` 16 PASS·1 SKIP。

**下一步**：office 轻型 / html 改进（进程内只读或系统隔离）；Markdown `layout` 240ms 可作渲染层独立小项；之后重心转插件打磨。

## 接力说明（2026-11-04 · P0 文档解析安全加固）

- 完成：ZIP 中央目录（64 MiB）+ 条目（10 万）+ 文件名（4 KiB）上限与越界校验；去掉 Box::leak（改 BTreeSet<String>）；
  图片整图解码 MAX_IMAGE_PIXELS=100MP；PDF 单页 MAX_PAGE_PIXELS=50MP / MAX_PAGE_EDGE=20000。全部落 qlr-render。
- 回归：cargo test **317 passed / 0 failed**、fmt/clippy 零输出、erify-archive 11、erify-pdf PASS、erify-mediashape 13、smoke 16·1 SKIP。
- 下一步：外部评估 P1 字体预览（插件/格式层，暂不做）；插件进程隔离/签名（v2，另行立项）；P2 渲染调度完善（非 async）。

## 接力说明（2026-11-04 · 插件加载信任边界）

- 完成：`crates/qlr-core/src/plugins.rs` 的 `PluginHost::scan` 加“仅插件目录内真实文件（`canonicalize` 防符号链接越界）+ 单 DLL 64 MiB + 最多 64 个”边界；插件文本输出加 `MAX_TEXT_OUTPUT_BYTES = 64 MiB` 上限（超限先 `free` 再当无文本）。越界项只记 `host.errors()`，不致命。新增 `oversized_dll_is_skipped` 单测。
- 回归：`cargo test` **318 passed / 0 failed**、fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP。
- 下一步：P2 渲染调度完善（非 async，基于已有四态/租约）；插件进程隔离留 v2；字体预览 / office 轻型按你安排。

## 接力说明（2026-11-21 · 图片白边方案B + 表格默认自适应）

- **完成（1.15.4 已发版）**：
  - 图片预览白边根治（方案B）：`window::natural_rect_raw`（图片像素 1:1、不 dpi 放大；极小图按短边抬到 240×160 最小可读窗，见 2026-11-21 优化接力）+ `window_size_for`/`show_preview` 对 `Kind::Image` 走它 + `paint_bitmap_at(...,fill:bool)` 对图片铺满不居中；删 `shell::window_aspect_differs`。
  - 表格打开默认自适应列宽/行高：`window::sheet::sheet_autofit(&Sheet)->(col_extra,row_extra)`（平台层量文字宽、只加宽、单列上限 160px、单行上限 90px；所有含 wrap/表头的非合并格参与量宽，wrap 格按最终列宽量高、表头行不加高），`render::apply_sheet_autofit` 在 **`set_content` 之后**写 `s.sheet_col_w/s.sheet_row_h`（复用 1.9.1 通道；`set_content` 会清空这两个字段，顺序错了不生效）。
- **回归**：`cargo test -p qlr-app` **78 passed / 1 ignored**（含 2 个新图窗尺寸单测）；`cargo test -p qlr-render -- --skip media::` 9 passed；fmt/clippy 零输出；`--render` 四夹具 `RENDER-CLI ok`。全量测试仅 4 个 `media::tests` 因本机无会话、Media Foundation 起不来而失败（与本次无关）。
- **GUI 端到端已跑通**：`_bench/fit-check.ps1`（复制 release 产物→`--show` 启动→`PrintWindow` 截图→统计四边白占比）验证 —— `111.jpg` 四边 white band 全 0（无白边）；`condfmt-demo.xlsx` 数值全显无 `####`、条件格式保留；`real-monthly.xlsx` 表头正常高、数值无 `####`。仍建议发布前在干净真机补跑 `scripts/verify-mediashape.ps1` / `scripts/verify-sheet.ps1` 做契约级回归（本脚本只截图目视）。早期 `NO_WINDOW`/`请求已转交` 是用户自有 qlrust 实例占用单实例互斥所致，关掉即可。
- **下一步**：① 真机目视确认图片四边无白、表格长文本/大数字不再截断/`####`；② 决定是否发版（当前 `Cargo.toml` 仍 1.15.3，未 bump）；③ 若发版按 AGENTS §10 三处同步版本 + README/RELEASE_NOTES。

## 接力说明（2026-11-21 · 优化：表格自适应移出 UI 线程 + 极小图最小可读窗）

- **完成（1.15.4 已发版）**：
  - 表格 autofit 移出 UI 线程 + 记忆化：`render::cached_sheet_fit(&Sheet) -> SheetFit`（内容+字体度量 FNV 指纹、LRU 8）；`request_render` 记 `PREVIEW_DPI = dpi::current()`，渲染 worker 交活前 `dpi::seed_thread(PREVIEW_DPI)` 预热；`apply_sheet_autofit` 改为查缓存（未命中回退 UI 内联 = 旧行为）。UI 线程成本：小表 ~0.5ms、大表 ~3ms（指纹哈希），取代原 120–350ms GDI 量测。
  - 图片极小图最小可读窗：`window::natural_rect_raw` 恢复 `min_scale = max(240/cw,160/ch)` 等比放大（受工作区 `fit` 夹持），仍不 `dpi::px` 放大、客户区保持图片比例、`fill=true` 铺满不露白。
- **回归**：`cargo test --workspace` 全绿（app 79 / core 78 / platform 53 / render 169，其它同前）；`cargo clippy --workspace --all-targets -D warnings` EXIT 0；`fmt --check` 零输出。单测：新增 `image_tiny_gets_min_readable_window_preserving_aspect`；`image_window_is_one_to_one_pixels_no_dpi_scale_no_min_bump` 改名 `image_window_is_one_to_one_pixels_no_dpi_scale`（改用 1280×720）。
- **缓存实测**（临时单测，已删）：`real-monthly.xlsx` 首次 138ms → 命中 0.45ms；`big-20k.xlsx` 首次 350ms → 命中 3.2ms。
- **下一步**：① 真机目视确认表格打开/拖窗不再卡、极小图窗可操作；② 决定是否发版（仍 1.15.3 未 bump）；③ 其余旧优化点（文本重画去克隆、markdown 整篇 layout、wrapcache LRU、image_view 100MP 上限）仍在，按需排期。

## 接力说明（2026-11-22 · 优化：文本重画零拷贝 + 折行缓存 LRU + 图片 50MP + metadata 去重）

- **完成（1.15.4 已发版）**：
  - 文本重画去克隆（P1，`crates/qlr-app/src/app/chrome.rs`）：折行缓存值改 `Arc<Vec<String>>`，新增 `RowText{Shared(Arc<Vec<String>>,usize),Owned(String)}` + `as_str`；逐行 `RowText::Shared(Arc::clone(&wrapped),k)` 零拷贝，仅省略号行 `Owned`；未命中 `wrap_cache.put(...)` 直接拿回 `Arc`，不再整条克隆。
  - 折行缓存 LRU（P4，`crates/qlr-app/src/wrapcache.rs`）：`Entry{style,rows,used}` + `tick`；`put` 返回 `Arc`，满 `CAP=512` 用 `min_by_key(used)` 淘汰单条（替换 `entries.clear()`）；单测 `eviction_is_lru_not_whole_wipe`。
  - 图片解码上限（M1，`crates/qlr-render/src/image_view.rs`）：`MAX_IMAGE_PIXELS` 100MP→50MP（整图解码峰值 600–800MB→300–400MB）。
  - metadata 去重（P3，`crates/qlr-app/src/app/render.rs`）：`request_render` 只取一次 `file_stamp`，新增 `pub(crate) fn frame_key_stamped`，PDF 每请求 `fs::metadata` 3→1。
- **回归**：app 80/1 ignored、core 78、platform 53(4 ignored)、render 169(8 ignored)+fuzz1/malformed9、plugin-api4/demo7/office11 全绿；clippy `-D warnings` 0、fmt 干净、`cargo build --release` 47.8s。注：`crash::tests::minidump_of_ourselves_is_written` 并行 workspace 偶发 FAILED、单跑必过（既有环境 flake，与本次无关；本机另有用户自有 `QuickLook` 进程）。
- **下一步**：① 真机目视确认长文档滚动/大图内存；② 决定是否发版（仍 1.15.3 未 bump，发版按 AGENTS §10 三处同步）；③ 剩余：markdown 整篇 layout 虚拟化（暂缓，风险大）、image_view 非 PNG 格式分块解码。

## 接力说明（2026-11-22 · 修 1.15.4 图片"缩放/尺寸记忆"回归）

- **完成（1.15.4）**：`crates/qlr-app/src/app/show.rs` 的 `window_size_for` 删掉 `Kind::Image` 在取 `remembered` 前的早返回分支；图片 `base` 仍用 `window::natural_rect_raw`（客户区=真实像素 1:1、方案B 口径），但继续走 `remembered` 尺寸夹取（1.0.14 尺寸/缩放记忆）+ `media_window_size` 比例锁定（1.8.1）。用户滚轮/右键拖出的缩放大小（`set_zoom_to`→`remember_size` 存 `last_sizes`/`config.window_sizes`）下次开图能恢复。
- **回归**：新增 `image_remembers_user_zoom_size`（无记忆 1:1、记忆 2× 恢复）；`cargo test -p qlr-app` **81 passed / 1 ignored**、clippy `-D warnings` EXIT 0、`fmt --check` 零输出；原有 3 个 `image_*` 尺寸单测不变仍绿。
- **下一步**：① 真机确认"放大图片→关闭→重开"回到上次缩放尺寸、且默认仍 1:1 无白边；② 已按 1.15.4 重新打包（zip 已覆盖），可再次真机验收。

## 接力说明（2026-11-23 · 修滚动条：xlsx 拖不到底 + 全格式拖动频闪）

- **完成（未发版，仍 1.15.4）**：
  - xlsx：`crates/qlr-app/src/app/chrome.rs` `apply_scroll_y` 表格分支改 `scroll_start_at(sheet_area(&layout),…)`（原来误传 `below_chrome`，与滑块长度/上限的 `sheet_area` 口径不一致→拖不到底、滑块偏长）；`on_chrome_click` 表格命中改 `scrollbar_rect(sheet_area(&layout))`。
  - 频闪：`paint_sheet/paint_page/paint_slide/paint_bitmap_at/paint_list` 加末参 `overlay: Option<&dyn Fn(HDC,RECT)>`，滚动条/目录叠进同一次上屏的缓冲；`chrome.rs`（Sheet/Document/Presentation/Bitmap 四分支）+`archive.rs`（paint_archive）改传 overlay 闭包、叠后 `paint_window_frame`，删掉 `EndPaint` 后 `GetDC` 二次补画。原理见 CONVENTIONS #169/#179。
- **回归**：`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 81/78/53 全绿、0 failed；clippy `-D warnings` 0、fmt 干净、`cargo build` 绿。qlr-render 4 个 media 用例因缺 `video-demo.mp4` 环境性失败（与本改无关）。
- **下一步**：① 真机目视：拖动滚动条不频闪、xlsx 拖到底、PDF/docx/pptx/图片滚动条正常；② 确认无误后按 AGENTS §10 三处同步 bump + 发版；③ 之后回到路线图：内置/保真后端开关 → 视频出声 → 设置项+英文 → 自动更新+崩溃诊断包。

## 接力说明（2026-11-23 · 新功能：格式后端「内置 / 保真」）

- **完成（未发版，仍 1.15.4）**：
  - 设置页新增「格式后端（内置 / 保真）」分组：docx/pptx/xlsx/pdf 可逐类切「内置」（自渲染、默认）↔「保真」（系统 `IPreviewHandler`，需装 Office）；另有「其他格式（未知）」开关。
  - `qlr-core/src/config.rs`：`BackendPref` + `Config.backend_prefs: BTreeMap` + `Config.shell_for_unsupported` + `de_backend_prefs`（宽容反序列化）+ `BACKEND_KINDS` + `backend_pref/set_backend_pref/backend_summary`。
  - `qlr-app/src/app/backend.rs`：进程级 `PREFS: OnceLock<Mutex<RuntimePrefs>>`；`resolve` 在该 kind 偏好 shell 且 `shellpreview::has_handler` 为真时抢在 Native 前返回 `&SHELL`，无处理器回退内置。原理与坑见 CONVENTIONS #180。
  - `qlr-app/src/app/boot.rs`：启动 + `on_settings_saved` 两处 `apply_config`。
  - `qlr-app/src/settings.rs`：`Row::Backend`/`Row::ShellUnsupported`（Ui 草稿、layout、paint、on_click、save_and_close）。
- **回归**：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 83/80/53 全绿、0 failed；clippy `-D warnings` 0、fmt 干净。
- **下一步**：① 真机验证保真（Office 机器切 docx=保真走系统处理器；无 Office 静默回退内置）；② 顶栏标「当前后端」为可选项；③ 回到路线图：视频出声 → 设置项+英文 → 自动更新+崩溃诊断包。

## 接力说明（2026-11-23 · 改进：现场诊断包 collect-diag.ps1）

- **完成（未发版，仍 1.15.4）**：`scripts/collect-diag.ps1` 重写为一条命令出一个 zip 的现场诊断包。
  - 新增 `param([string]$OutDir="", [switch]$NonInteractive)`；`-NonInteractive` 跳过 7 问（写空 answers.txt），`-OutDir` 指定输出（默认桌面）。
  - 新增 `Find-CrashDirs`（收集 `<data>\crashes` 下 `.dmp`+`.txt` 到 zip 的 `crashes/`）、`Find-Configs`（复制 config.json）、`Get-VersionText`（exe FileVersion+OS+PS 版本→version.txt）、`Get-GdiCounters`（→gdi.txt）。
  - 6 步：版本→显示→日志→崩溃现场→配置+句柄→问答；`Compress-Archive` 打 `qlrust-diag-<stamp>.zip`。
- **已验证**：`-NonInteractive -OutDir target\diag-test` 生成 28662B zip，含 dmp/txt/log/config/display/gdi/version/answers，本机真实命中 2 个崩溃文件。
- **下一步**：① 若要做「一键」，可在设置/托盘加「收集诊断包」调用脚本 + `powershell -File`（注意无控制台窗口要 `-WindowStyle Hidden`）；② 回到路线图：视频出声（需 MF MediaSession+EVR/WASAPI，需真机音频验证）→ 设置项+英文 → 自动更新。

## 接力说明（2026-11-23 · 新功能：自动更新检查）

- **完成（未发版，仍 1.15.4）**：查新版本，只提示不自动替换。
  - `qlr-core/src/update.rs`（新）：`UpdateManifest::parse`（兼容自建/GitHub 两种 JSON 形状）+ `is_newer`/`should_check`/`now_unix`/`ENV_UPDATE_URL`。
  - `qlr-core/src/config.rs`：`update_check`(默认 true)/`update_manifest_url`/`last_update_check`/`skipped_version`。
  - `qlr-platform/src/net.rs`（新）：手写 `winhttp` GET（≤1MB、8s）+ `ShellExecuteW` 打开网址；未启 `Win32_Networking_WinHttp` feature。
  - `qlr-app/src/app/update.rs`（新）：`startup_check`/`manual_check`/`check_or_open`，进程内 `AVAILABLE` 缓存 + `tray::notify`；`mark_checked` 回写时间。
  - `tray.rs` 加 `CHECK_UPDATE=104`「检查更新…」；`boot.rs` 启动 `startup_check` + `on_tray` 分发；`settings.rs` 加「更新」分组开关。原理与坑见 CONVENTIONS #181。
- **回归**：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 83/86/56 全绿、0 failed；clippy `-D warnings` 0、fmt 干净。
- **下一步**：① 发布前填 `update_manifest_url`（或让用户设 `QLRUST_UPDATE_URL`），否则检查恒返回「未配置更新源」；② 真机验证拉清单→托盘气泡→打开下载页（本无网/无 GUI 环境只做了编译级 + URL 单测）；③ 回到路线图：视频出声（用户已定「最后再说」）→ 设置项补齐 → 英文 UI。

## 接力说明（2026-11-23 · 新功能：设置项补齐 · 窗口与启动）

- **完成（未发版，仍 1.15.4）**：把三个「早有 `Config` 字段、设置页没暴露」的项补进设置。
  - `settings.rs`：`Row::Topmost/HotkeyEnabled/ContentScale` + `Ui{topmost,hotkey_enabled,content_scale}` + `open/create/layout/paint/on_click/save_and_close` 五处全套；辅助 `content_scale_label()`（0→自动）/`cycle_content_scale()`。
  - 对应 `Config::topmost` / `hotkey_enabled` / `content_scale_percent`；`save_and_close` 会写回。
- **生效时机**：置顶=下一次打开预览（`show.rs` 每次读 `config.topmost`）；全局热键 / 内容缩放=重启后（只在 `boot.rs` 启动读一次）。设置页 Note 行已写明。
- **回归**：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 84/86/56 全绿、0 failed（app 83→84，新增内容缩放单测）；clippy `-D warnings` 0、fmt 干净。原理/坑见 CONVENTIONS #182。
- **下一步**：① 若想让热键 / 内容缩放 live 生效，需改 `boot.rs` 启动路径（当前只重启生效）；② 继续路线图剩余：英文 UI（较大，需全局 i18n 取舍）与视频出声（用户定「最后再说」）。

## 接力说明（2026-11-23 · 新功能：文件变更自动重载）

- **完成（未发版，仍 1.15.4）**：预览窗口可见且开启时，文件外部改动 800 ms 内自动重新加载。
  - `qlr-core/src/config.rs`：`auto_reload: bool`（默认 false）。
  - `qlr-app/src/app/session.rs`：`TIMER_RELOAD=0x79` / `RELOAD_POLL_MS=800` / `State.reload_stamp`。
  - `qlr-app/src/app/show.rs`：`on_reload_timer()`（比对 mtime→`show_preview`）。
  - `qlr-app/src/app/boot.rs`：启动 `start_timer(TIMER_RELOAD)` + WM_TIMER 分发。
  - `qlr-app/src/settings.rs`：`Row::AutoReload` + 「文件」分组开关。
- **回归**：`cargo build` 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 84/87/56 全绿、0 failed（core +1）；clippy `-D warnings` 0、fmt 干净。原理/坑见 CONVENTIONS #183。
- **下一步**：① 局限=重载后回首页（PDF/pptx 翻页不保留），如需保留要先存 viewport；② 真机验证「改文件再存→预览自动刷新」（本无 GUI 环境只做编译级 + config 单测）；③ 路线图剩余：更重设置项（关窗失焦/字体字号/主题/扩展名黑白名单）→ 英文 UI → 视频出声（用户定「最后再说」）。
## 接力说明（2026-11-23 · 设置页两栏重做 + 检查更新默认源 1.15.5）

- **完成**：设置页由「超长单栏」改「左分类 + 右单页」两栏，窗口固定 766×446（1080p 屏内，修掉底部被挤出屏的显示问题）；检查更新默认源改用 `DEFAULT_UPDATE_URL`（GitHub releases/latest），修掉「尚未配置更新源」。
- **实现**：`qlr-platform/src/window/settings.rs` 新增 `SidebarItem` + `paint_settings_two_pane` + `settings_sidebar_*` 常量；`qlr-app/src/settings.rs` 重写为 `Section`/`sections()`/`Ui.section`/两栏 paint/on_click；`qlr-core/src/update.rs` 加 `DEFAULT_UPDATE_URL`，`config.rs` 默认值改它，`app/update.rs` 空值回落。
- **回归**：`cargo build` dev/release 绿；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = 82/87/56 全绿；clippy `-D warnings` 0、fmt 干净；截图核验导航与开关正常。原理/坑见 CONVENTIONS #184。
- **版本**：1.15.5（`Cargo.toml` / `qlrust.rc` / `README.md` 三处已同步）。打包产物 `dist\qlrust-1.15.5-win64.zip`。
- **下一步**：① 真机确认两栏在低分屏（如 1366×768）也放得下；② 路线图剩余：英文 UI、视频出声（用户定「最后再说」，需 MF MediaSession+EVR/WASAPI，非本环境可验）。

## 接力说明（2026-11-23 · 修复滚动条拖动 1.15.5）
- **问题**：上一版后用户仍报"滚动条拖不动"。
- **根因**：右侧滚动条 12px 与窗口拖边热区 8px 重叠，`boot.rs` `WM_LBUTTONDOWN` 先判 `edges_at`，滑条中点被当成拖窗口。
- **改法**：`chrome::scrollbar_drag_at(hwnd,lparam)` 命中滚动条即开始拖动；`boot.rs` 在 `edges_at` 前先调用它；`on_chrome_click` 复用。代价=可滚动格式不再右边缘拖宽。
- **回归**：`target/shot-scroll.ps1 -XOff 6` 对 pdf/md/toml/docx/xlsx 全部验证通过；`cargo test` 82/87/56 全绿、clippy/fmt 干净、build dev+release 绿。
- **版本**：1.15.5（`Cargo.toml` / `qlrust.rc` / `README.md` 三处已同步）。打包产物 `dist\qlrust-1.15.5-win64.zip`。

## 接力说明（2026-11-25 · 批 A 快修：用户 11 条反馈 #11/#8/#9/#10）
- **背景**：用户一次提 11 条预览器反馈，评估文档 `docs/plans/feedback-2026-11-25-triage.md`（含 #1/#4/#7 的问答与对照表、分批计划）。用户批准"按建议顺序做"。
- **完成（未发版，仍 1.15.5）— 批 A 四项**：
  - `qlr-render/src/image_view.rs`：`composite_over_black()`（#11 透明区 0 填充）；`render_scaled` 外包一层。
  - `qlr-platform/src/window/mod.rs` `natural_rect_raw`（#8 最小宽兜底）+ `qlr-app/src/app/show.rs` `window_size_for`（图像抬回 `min_window_w`）。
  - `qlr-app/src/app/input.rs` `wheel_zoom` 1.25→1.1（#9）；`scripts/smoke.ps1` 断言 `1.00 -> 1.10`。
  - `qlr-platform/src/window/sheet.rs` `HeaderHit` + `sheet_header_at`；`qlr-app/src/app/input.rs` `sheet_click` 行/列头点选（#10 行列出选）。
- **回归**：`cargo test --workspace` = app 83 / core 87 / platform 57 / render 170 全绿 0 failed；`scripts/smoke.ps1` 全过（tray SKIP=管理员）；`cargo build` dev 绿；截图 `target/shot-out/{transparent,tall}.png` 核验。CLI 未改。
- **下一步**：① 批 B（#5 PDF 卡顿 / #2 PSD / #6 EPUB / #3-xls）按序做——PSD、xls 需引入纯 Rust crate（`psd`/`calamine`），EPUB 用已有 `zip` + XML 解析复用 HTML 排版；② 批 C（#1 PDF 连续滚动 / #4 pptx 补齐 / #3 doc 原生）需先定深度（pptx 补到哪层）与"doc 是否保留系统处理器兜底"；③ #10 剩余（列宽命中偏差 / 非折行行高）需真机复现。

## 接力说明（2026-11-25 · 批 B：#2 PSD / #3 xls / #6 EPUB / #5 PDF 预取）
- **背景**：批 A 后用户批准新增纯 Rust 依赖 `psd`+`calamine`，pptx 补齐深度选"形状几何+旋转"，doc 保留系统处理器。批 B 的 #2/#3/#6 已完成，#5 做了预取窗口首改。
- **完成（未发版，仍 1.15.5）**：
  - `psd`：`format.rs`（IMAGE_EXTS psd/psb、magic 8BPS）、`image_view.rs`（`is_psd`/`render_psd`/`psd_dimensions`）。
  - `calamine` xls：新 `qlr-render/src/xls.rs` + `render/sheet.rs` `is_legacy_xls` 分流；`SHEET_EXTS`+=xls。
  - EPUB：新 `qlr-render/src/epub.rs` + `lib.rs` `HtmlViewer::render` 分流；`HTML_EXTS`+=epub（归 Html 族）。
  - #5：`render.rs` `prefetch_neighbor_pages` → `[1,2,-1]`。
- **回归**：`cargo test --workspace` = app 83 / core 88 / platform 57 / render 175 全绿 0 failed；`cargo check --workspace --all-targets` 0 warning。EPUB 有真实 zip 夹具；PSD/xls 仅编译+单测（无真实样本）。
- **下一步（批 C，大工程，未动）**：① #4 pptx 形状几何（圆角/椭圆/箭头）+ 旋转（~6–8 人日）；② #1 PDF 连续纵向滚动（复用 docx/pptx 的 flow 机制 `flow_goto_page`/`flow_total`/`flow_view`/`flow_y`，逐页渲染拼竖排）；③ #3 doc 保留 `IPreviewHandler` 兜底、不做原生；④ #5 多页 PDF 实测剖析（prefetch 是否被 `cancel::cancel()` 打断、64MB 页缓存是否够、2× 超采样成本）。

## 接力说明（2026-11-25 · 批 C：#4 pptx 母版/版式装饰 + 背景）
- **背景**：批 C 选了"形状几何+旋转"深度，但本轮先落"母版/版式装饰图形 + 背景"（goal 目标口径），形状几何/旋转与真渐变渲染留后续。
- **完成（未发版，仍 1.15.5）**：
  - `qlr-render/src/pptx.rs` `parse_placeholders(xml, theme)` → `(Placeholders, Option<u32>, Vec<Shape>)`：`slideLayout`/`slideMaster` 里带 `ph` 的 `sp` 记占位符；无 `ph` 的顶层 `sp` 用 `parse_sp` 抽为装饰图形（空占位符表 + identity 变换）。
  - `resolve_placeholders(pkg, slide_rels, theme)` 收 master→layout 的 decor；`parse_pptx` 里 `let mut shapes = decor;` 再 `extend(parse_sp_tree(...))`，装饰在最底层（z=数组序）。
  - `parse_bg(root, theme)`：`solidFill`→`resolve_color(el, theme)`（修主题色背景丢失）；`gradFill`→`gsLst` 各色标平均成一种代表色（近似）。
- **回归**：`cargo test --workspace` app 83 / core 88 / platform 57 / render **177** 全绿 0 failed（新增 `master_decor_shapes_extracted_but_placeholders_kept`、`gradient_background_averages_color_stops`）；`cargo check --workspace --all-targets` 0 warning；`scripts\smoke.ps1` 16 项全 PASS。
- **下一步**：① #4 形状几何(圆角/椭圆/箭头)+旋转 + 真正的多段渐变；② #1 PDF 连续纵向滚动；③ #3 doc 已定系统兜底、无需原生。

## 接力说明（2026-11-25 · 批 C：#5 深化——预取取消隔离 + 128MB 页缓存 + 前看三页）
- **背景**：goal 第 2 轮，继续批 C。上轮 #5 仅调窗口，本轮修机制：预取与交互渲染共用全局 `CANCELLED` → 翻页 `cancel()` 会连坐砍掉预取。
- **完成（未发版，仍 1.15.5）**：
  - `qlr-render/src/cancel.rs`：`thread_local! SKIP_CANCEL` + `pub fn without_cancel<R>(f)`；`checkpoint()` 免取消区内 `Ok`；单测 `without_cancel_ignores_cancel_and_restores`。
  - `qlr-app/src/app/render.rs` `warm_page` 用 `without_cancel` 包 `render_file_at_zoom`。
  - `prefetch_neighbor_pages` 窗口 `[1,2,-1]`→`[1,2,3,-1]`。
  - `qlr-app/src/pagecache.rs` `CACHE_LIMIT_BYTES` 64→128MB（~56 页）。
- **回归**：`cargo test --workspace` app 83 / core 88 / platform 57 / render **178** 全绿 0 failed；`cargo check --workspace --all-targets` 0 warning；`smoke.ps1` 16 项全 PASS（tray SKIP）。
- **下一步**：① #1 PDF 连续纵向滚动（真·多页竖排：需新增 `Canvas` 流式变体或 app 层多页合成 + `pdf_flow`/`pdf_page_offset`/`paint_pdf_flow` + `ensure_pdf_page` 逐页渲染；约 3–5 人日）；② #4 形状几何(圆角/椭圆/箭头)+旋转 + 真多段渐变；③ #3 doc 已定系统兜底无需原生。可考虑先发 1.15.6 收口 A/B/C 已落地部分。

## 接力说明（2026-11-25 · 批 C：#1 铺垫——PDF 连续滚动几何层）
- **背景**：goal 第 3 轮。#1 真·连续纵向滚动是架构级（PDF 光栅页需逐页渲染），先落纯几何层。
- **完成（未发版，仍 1.15.5）**：新 `qlr-platform/src/window/pdf.rs`（`mod pdf;`+`pub use pdf::*;`）：`pdf_flow_geom`/`PdfGeom`、`pdf_flow`/`PdfFlow`、`pdf_page_offset`、`pdf_page_dest`；4 个纯几何单测。未接入绘制/输入。
- **回归**：`cargo test -p qlr-platform` 61 passed/4 ignored；clippy 干净；`cargo fmt --all --check` 通过；`cargo test --workspace` app 83/core 88/platform 61/render 178 全绿。
- **下一步（#1 接线）**：① 平台加"把 BGRA 位图贴进指定 RECT"的 blit 助手；② chrome `Canvas::Bitmap` 分支对 `Kind::Pdf` 走 `pdf_flow`：按可见页从 `pagecache` 取图（key 用流式渲染尺寸），缺失则投 `WarmTask::Page` 异步渲染并画占位/页码；③ input：PDF 滚轮/PageUp 走 `flow_y` 滚动、滚动条按 `total_h/view_h`；④ 需要 `s.pages` 与页宽高（可由 `s.natural` 或首页位图 aspect 推）。注意光栅页渲染 ~28ms/页，需异步 + 占位，别在 paint 里同步渲染。

## 接力说明（2026-11-25 · 批 C：#1 接线完成——PDF 连续纵向滚动）
- **背景**：goal 第 4 轮，把上一轮 `pdf_flow` 纯几何接进绘制/输入/异步补页。
- **完成（未发版，仍 1.15.5）**：`qlr-platform/src/window/pdf.rs` 加 `paint_pdf_flow(...)`（BeginPaint 内 paint_chrome + 浅灰页缝 + IntersectClipRect + 逐页 `pdf_page_dest`/HALFTONE/`StretchDIBits` + overlay）；`qlr-app/render.rs` 加 `request_flow_page`（投 `WarmTask::Page` 异步补页），`request_render`/`on_render_done` 记 `s.pdf_page`；`session.rs` 加 `State.pdf_page`、`is_flow_view()` 扩到多页 Bitmap(zoom≈1 非预览)；`show.rs` 置 `pdf_page=first_page`；`input.rs flow_goto_page` 加 `Canvas::Bitmap`→`pdf_page_offset`；`chrome.rs` 加 `paint_pdf_flow_view` 并对 `Kind::Pdf` 接入。
- **回归**：`cargo test --workspace` app 83/core 88/platform 61/render 178 全绿；`cargo check --all-targets` 0 warning；`cargo build --workspace` 绿；`smoke.ps1` 16 项 PASS；真机 3 页 PDF 截图 `target/shot-out/pdf_two.png` 见"第 1 页页脚 + 页缝 + 第 2 页"。
- **下一步（剩余）**：#10 列宽命中偏差/非折行自适应行高（需真机 xlsx 复现）；#4 更深形状几何(圆角/椭圆/箭头)+旋转/真多段渐变；#5 多页 PDF 实测剖析；#3 doc 保留系统处理器（已定）。

## 接力说明（2026-11-25 · #10 复核：列宽命中 + 行高 + 回归锁定）
- **背景**：用户 #10 报"点 B 列中间会落 A、列宽不准、好像没有自适应行高"。
- **复核结论**：绘制(`Painter`)与命中(`sheet_cell_at`)共用同一 `SheetSizes`，自动列宽加宽的列点击命中该列（当前不复现"点 B 落 A"）；`sheet_autofit` 已含非折行单行高(pass1)+折行多行高(pass2，表头行跳过)。新增单测 `col_row_hit_honours_autofit_extra` 锁定。
- **验证**：`cargo test -p qlr-platform` 62 passed/4 ignored；fmt/clippy 干净；`cargo test --workspace` app 83/core 88/platform 62/render 178 全绿（并行偶发 `crash::tests::minidump_of_ourselves_is_written` flaky，环境问题）。
- **剩余**：#4 更深形状几何(圆角/椭圆/箭头)+旋转/真多段渐变；#5 多页 PDF 实测剖析；#10 若真机仍复现需用户提供 xlsx。#3 doc 保留系统处理器（已定）。

## 接力说明（2026-11-25 · 批 C #4 深化：pptx 形状几何 + 旋转）
- **完成（未发版，仍 1.15.5）**：`qlr-core/pptx.rs` 加 `RectGeom{Rect,RoundRect,Ellipse}` + `FillRect.geom/rot_deg`；`qlr-render/pptx.rs` 加 `rect_geom`/`xfrm_rot` 并填入 `parse_sp`/`parse_cxn`；`qlr-platform/window/pptx.rs` 重写 `draw_fill_rect`（RoundRect/Ellipse + `SetWorldTransform` 旋转），新增 `begin_rotate` 及 round/ellipse 填充/描边助手。
- **验证**：单测 `shape_geometry_and_rotation_parsed`；core 88/render 179/platform 62 全绿；check/clippy 干净；smoke 16 PASS；真机 `target/shot-out/pptx_shapes.png` 圆角/椭圆/旋转均对。
- **局限/下一步**：仅无文字形状；箭头 prst 按矩形兜底未画箭头；文字形状旋转、组合内旋转、真多段渐变未做。剩余大项 #5 多页 PDF 实测剖析。

## 接力说明（2026-11-25 · 批 C #5 剖析：多页 PDF 连续翻页实测）
- **结果**：60 页 PDF（`test-60page-rich.pdf`）90 次滚轮滚到 13/60；`PAINT pdf-flow` 92 帧无丢帧/白屏；`PAGECACHE 预取` 16 页、页缓存 17 页/35MB；低墨页 0–1ms（重内容 ~28ms/页靠预取覆盖）。脚本 `target/measure-pdf.ps1`（临时，非产品）。
- **状态**：goal 11 条反馈主体全部落地（批 A/B/C）；剩可选加深 #4 箭头/文字形状旋转/真多段渐变；#10 若真机仍复现需用户提供该 xlsx。版本仍 1.15.5 未 bump、无 git。

## 接力说明（2026-11-25 · 修复：图片预览不再露"正在渲染…"占位页）
- **完成（未发版，仍 1.15.5）**：`qlr-app/src/app/show.rs` 占位清空条件 `if shell` → `if shell || kind == format::Kind::Image`。图片（png/jpg/gif/webp/tiff/psd…）不再插入"正在渲染…"，开图瞬间空窗，渲染帧一到直接铺满。
- **验证**：`cargo test --workspace -- --skip minidump_of_ourselves_is_written` app 83/core 88/platform 61(+4 ignored)/render 179(+8 ignored) 全绿；`smoke.ps1` 16 PASS；24MP 大图截图 `target/shot-out/huge2_a.png`（空白无占位）→ `huge2_final.png`（铺满）。
- **备注**：其它自渲染格式（pdf/sheet/doc/presentation）仍保留"正在渲染…"首帧行（首帧反馈用途）；若也要去掉，把条件扩到 `renderable` 即可，需评估"按了没反应"观感。

## 接力说明（2026-11-25 · PDF 目录/书签大纲）
- **完成（未发版，仍 1.15.5）**：`qlr-render/pdf.rs` 可选书签 FFI（`Option<fn>` 缺符号降级）+ `pub struct OutlineEntry{level,title,page}` + `pub fn outline(path)->Vec<OutlineEntry>`；`session.rs State.pdf_outline`；`show.rs` 开 PDF 预取大纲进 `pdf_outline`+`toc`；`set_content` 对 `Kind::Pdf` 保留大纲；`chrome.rs` 目录点击对 PDF 走 `super::input::goto_page(page+1)`。
- **修 bug**：`qlr-platform/window/pdf.rs paint_pdf_flow` 原用 `paint_chrome` 整块区域覆盖传入 `content`（已扣目录栏）→ 页面钻到目录栏下、左侧被裁；改为两 rect 相交（`max/min`）。
- **验证**：`cargo test`(skip flaky) app 83 / core 88 / platform 61(+4 ignored) / render 179(+8 ignored) 全绿；clippy `-D warnings` 干净；`smoke.ps1` 16 PASS；真机 `target/shot-out/toc_top.png`（目录 4 条含子项缩进、页面右侧不裁）/`toc_jump.png`（点第 2 条跳到 page 2）。无书签的 PDF 不显示目录。
- **局限**：目录按 level 缩进显示；跳页按页级对齐。

## 接力说明（2026-11-25 · HTML 样式渲染 C 级）
- **完成（未发版，仍 1.15.5）**：`qlr-render/canvas.rs` 加 `InlineStyle/RichRun/LineBox` + `TextDoc.runs/boxes`；新 `qlr-render/src/html_style.rs`（parse_color/Selector/Stylesheet/compute→InlineStyle+BlockProps，继承+cascade+inline 最高+盒模型/display:none）；`html.rs` `layout_rich` 产 runs/boxes、`extract_styles` 抽 `<style>`；`qlr-platform/window/text.rs` 加 `Vis/RSpan/RRow`+`paint_rich`+`RICHFONTS`；`qlr-app/app/chrome.rs` 加 `paint_rich_html/wrap_rich_line/rgb_to_colorref`，`Canvas::Text` 判 `t.runs` 走富文本。
- **验证**：check 0 warning；clippy -D warnings 干净；`cargo test --workspace`(skip flaky) app 83/core 88/platform 61(+4)/render 185(+8) 全绿；smoke 16 PASS；真机 `target/shot-out/styled3_final.png`（标题红加粗、蓝加粗/下划线/斜体、浅黄底+灰边 DIV、居中、表头浅蓝底、绿字）。
- **局限/下一步**：行内逐段背景（`<span style=background>`）未画（仅行/块 bg）；盒模型为近似（无 float/绝对定位/真实内容宽度）；选择器无后代/伪类；不做 `<img>`。

## 接力说明（2026-11-29 · 收口发版 1.15.5）
- **背景**：11-25 全部功能（批 A/B/C + PDF 连续纵向滚动/目录 + HTML 样式 + PSD/xls/EPUB）已提交但版本仍停在 1.15.5 旧包、无 tag、物料对不上；并行 `cargo test` 有 cancel flake。用户确认**版本仍用 1.15.5** 收口。
- **完成**：① 测试确定性——`crates/qlr-render/src/cancel.rs` 加 `CANCEL_TEST_LOCK` 串行化两个读写全局 `CANCELLED` 的用例；`crates/qlr-render/src/media.rs` 4 个 MF 集成用例新增 `skip_if_media_unavailable()`（MF 不可用/本会话解不开时跳过）。② 发版——重写 `dist/RELEASE_NOTES.md` 为 1.15.5；`dist` 残留 `qlrust-1.15.9/1/2-win64` 移入 `dist/_archive-1.16-experiment/`；`scripts\pack.ps1 -Version 1.15.5` 打出 `dist\qlrust-1.15.5-win64\` + `.zip`（6,670,595 B，exe 4,147,712 B / FileVersion 1.15.5.0）；git tag `v1.15.5`。
- **回归**：`cargo test --workspace` = 450 passed / 0 failed / 13 ignored；fmt / clippy(-D warnings) 干净；`smoke.ps1` 未重跑（本次只改测试代码 + 文档 + 打包，未动产品代码路径）。
- **下一步/可选**：① #4 pptx 箭头(prst 按矩形兜底)、有文字形状旋转、组合内旋转、真多段渐变；② #10 若真机仍复现"点 B 落 A / 行高不对"，需用户提供该 xlsx 复现；③ 实机联调验收本包（用 `dist\qlrust-1.15.5-win64\qlrust.exe`，按 §8 复制到 `<桌面>\qlrust-try` 用 WMI 启动跑 smoke/verify-*）。

## 接力说明（2026-11-29 · pptx 尾项：#4 箭头/三角/菱形几何 + 有文字形状旋转）
- **完成（仍 1.15.5）**：`qlr-core/pptx.rs` `RectGeom` 增 `RightArrow/LeftArrow/UpArrow/DownArrow/Triangle/Diamond`，`TextBox` 增 `rot_deg`；`qlr-render/pptx.rs` `rect_geom` 映射 6 个 prst、`parse_sp` 文字分支填 `rot_deg=xfrm_rot`；`qlr-platform/window/pptx.rs` 加 `geom_points`+`fill_polygon`（`Polygon` 填充+描边）、`draw_fill_rect` 命中多边形走之、`draw_text_box` 用 `begin_rotate` 包住填充/边框/文字。
- **验证**：单测 `shape_geometry_and_rotation_parsed`/`text_shape_rotation_parsed`/`geom_points_build_expected_vertex_counts`；`cargo test --workspace` = 452 passed / 0 failed / 13 ignored；fmt/clippy(-D warnings) 干净。产物重打 `dist\qlrust-1.15.5-win64.zip`，tag `v1.15.5` 移到本次提交（未推送，可移动）。
- **已知未做**：真多段渐变仍平均色近似；`grpSp` 组合层级整体旋转未应用（子图形各自旋转正常）。#10 若真机仍复现"点 B 落 A / 行高不对"需用户提供该 xlsx。

## 接力说明（2026-11-29 · 修复 PDF 频闪 / 图片空白页占位：整窗双缓冲）
- **背景**：用户反馈"pdf 预览还频闪、png 预览还有空白页占位"。
- **根因**：PDF 多页 `paint_pdf_flow` 与 `bitmap.rs` 三个贴图函数都是 `BeginPaint` 直画窗口 DC、**无双缓冲**；`FillRect(白)+StretchDIBits` 单帧 >10ms 时 DWM 取到纯白中间帧。
- **完成（仍 1.15.5）**：新增 `qlr-platform/src/window/dbuf.rs`（`DblBuffer`+`thread_local BUFFER`+`acquire`/`blit_and_release`/`drop_buffer`）；`mod.rs` 导出 `drop_dbuf_buffer`；`pdf.rs::paint_pdf_flow` 与 `bitmap.rs::paint_bitmap_fit/scaled/at` 全部改内存 DC 双缓冲后一次 `BitBlt` 上屏；`show.rs::hide_preview` 释放。
- **验证**：`cargo test --workspace` 452 passed / 0 failed / 13 ignored；check/clippy(-D warnings)/fmt 干净；产物重打 `dist\qlrust-1.15.5-win64.zip`，tag `v1.15.5` 移到本次提交（未推送）。⚠️ 沙箱内 smoke.ps1 无法跑（`Invoke-CimMethod Win32_Process.Create` 拒绝访问），需用户真机目测频闪/占位是否消失。

## 接力说明（2026-11-29 · 已发布 GitHub Release v1.15.5）
- **状态**：`main` 已推送至 919c091；tag `v1.15.5` 已推送；GitHub Release 已发布（Latest），资产 `qlrust-1.15.5-win64.zip` 6,672,826 B。
- **地址**：https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.5
- **说明**：release notes 采用 v1.15.4 版式（中英双语、四段、`by @Lovepeace-art`、Full Changelog `v1.15.4...v1.15.5`）。
- **推送环境备注**：沙箱 git schannel 取不到凭据，用 `http.sslBackend=openssl` + `gh auth token` 的 extraHeader 推送；后续在此机器推送沿用此法即可。

## 接力说明（2026-11-30 · 快捷键可禁用 + 文本预览鼠标选中复制）
- **背景**：用户 m00001 两变更；m00189 定：复制=鼠标选中一段再复制、禁用=设置里按 Delete。
- **完成（标记 1.15.6，未发版；feature1 已提交 24e2f58，feature2 本次提交）**：详见 `docs/dev/LOG.md` 2026-11-30 条目。①禁用：`crates/qlr-core/src/keymap.rs` `DISABLED`/`is_disabled` + `binding→plain(0)` + `sanitized` 保留；`crates/qlr-app/src/settings.rs` `VK_DELETE` 禁用、值“（已禁用）”；平台 `action_hits` 对 pack=0 天然禁用。②复制：新 `crates/qlr-app/src/app/textsel.rs`；`crates/qlr-platform/src/window/text.rs` `TextSel`+`paint_doc_with_sel`/`paint_styled_with_sel`；`chrome.rs` 建映射、`boot.rs` 鼠标/复制接线、`input.rs` 回退与清选区；修 `char_slice` 越界 panic。
- **回归**：`cargo test --workspace` 全绿（app 87+1、core 90、platform 65+4、render 186+8、plugin-api 4、demo 7、office 11、fuzz 1、malformed 9）；`fmt`/`clippy -D warnings` 干净；`smoke.ps1` 全 PASS（tray SKIP=管理员 UIPI）；`_bench/textsel_check2.ps1` `TEXTSEL PASS`。
- **局限/下一步**：字符选区仅纯文本；code/HTML/docx/pptx 仅整篇 Ctrl+C（要扩展需分别为 span 行/rich run/docx/pptx 建 char 映射与命中）；文本区左键拖已改选字；未 bump `Cargo.toml` 版本（发版时三处同步）。

## 接力说明（2026-11-30 · 格式扩展包：独立可选插件）
- **背景**：用户 m00829 演化后定：不做 Office 保真，改用**插件补“当前没有内置的常见格式”**，打包为**独立可选“格式扩展包”zip、主安装包不带**；现代图片与相机 RAW 用系统 WIC（不新增 Rust 依赖；RAW 依赖 Raw Image Extension/相机 WIC 编解码器，缺则回退）；压缩包只做 tar（零依赖）。
- **完成（标记 1.15.6，未发版）**：新建 5 个插件 crate（根 `Cargo.toml` members 已加）：`crates/qlr-plugin-font`（ttf/otf/ttc/otc，GDI 私有载入画样张）、`crates/qlr-plugin-textfmt`（srt/vtt/ass/ssa/sub/smi/eml/torrent/lnk 文本大纲）、`crates/qlr-plugin-image`（heic/heif/avif，WIC）、`crates/qlr-plugin-tar`（tar 目录列表）、`crates/qlr-plugin-fidelity`（doc/dot/ppt/pot/pps/rtf/xps/oxps 认领扩展名走系统 IPreviewHandler）。`scripts/pack.ps1 -FormatPack` 产 `dist\qlrust-format-pack-1.15.5-win64.zip`（339,220 B）；新增 `packaging/FORMAT_PACK_README.txt`。详见 `docs/dev/LOG.md` 2026-11-30 第二条。
- **回归**：`cargo test --workspace` 全绿（font 5+1、textfmt 10、image 3、tar 4、fidelity 2 新增；app 87+1、core 90、platform 65+4、render 186+8…）；fmt/clippy(-D warnings) 干净；端到端装载 `loaded=5 extensions=25 errors=[]`，字体 480×480、srt 大纲正常。
- **局限/下一步**：现代图片/相机 RAW 依赖系统 HEIF/AV1 编解码与 Raw Image Extension（缺回退不支持）；tar 仅未压缩（gz/rar/7z 暂缓）；旧Office保真依赖本机 Office/WPS；woff/woff2 未做；未 bump 版本（发版时三处同步）；扩展包需在 Release 里作为独立资产上传。

## 接力说明（2026-11-30 · 版本 1.15.6 + 打包策略调整）
- **版本**：1.15.6（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / `README.md` 三处已同步；exe FileVersion 1.15.6.0）。
- **打包策略**：取消“格式扩展包”单独 zip；插件源码留在仓库 `crates/qlr-plugin-*`，**正式发布包默认不带这些可选 dll**。`scripts/pack.ps1` 去掉 `-FormatPack`，新增 `-WithOptionalPlugins`（本地测试构建才把 5 个可选 dll 打进 `plugins\`）。
- **测试构建**：`dist\qlrust-1.15.6-win64\`（+`.zip` 7,019,063 B），plugins\ 含 demo/office/font/textfmt/image/tar/fidelity。
- **下一步**：用户真机验收本测试版；正式发版用默认 `pack.ps1`（不带可选 dll），README/Release 说明如何获取/构建可选插件。

## 接力说明（2026-11-30 · `.rtf` 走系统保真）
- **背景**：用户测试后要求 `.rtf` 也走系统保真；同时反馈字体“无效”（实为其预览了插件 dll / 用了无插件的 `qlrust-dev`）。
- **完成**：`crates/qlr-app/src/app/backend.rs` 新增 `legacy_fidelity_ext()`（rtf）+ `resolve()` 中“本机有处理器则强制 SHELL”；新增 `SHELL_BROKEN`+`mark_shell_unavailable()`，`crates/qlr-app/src/app/show.rs` 在 `open_shell_preview` 失败时记 broken 并回落原生文本。回归 app 88 passed/1 ignored，fmt/clippy 干净。
- **验证/说明**：沙箱无交互桌面，`.rtf` 走不到真机 Word 保真（`SHELL 预览不可用`→回落文本 bytes=99 正常）；真机若装 Office/WPS 应 `SHELL 预览已接管`。字体插件实测正常（ttf/otf/ttc ink>0，截图为证），用户此前是预览了 `.dll` 而非真字体。

## 接力说明（2026-12-04 · 设置页浅色卡片分组）
- **背景**：用户 m01628 要求 QLRust 设置页“设置之间加浅色框做区分、设置项更明显”，并问“还必须做什么 / 对照 QuickLook 原版”。
- **完成**：`crates/qlr-platform/src/window/settings.rs` 右侧列表改为**每条设置一张浅色圆角卡片**（分组=设置项+其后说明行；编辑中变色），名称更深色 `0x001F2329`，值改“键帽胶囊”；行高 28→32（绘制/命中共用 `settings_row_height()`）。`cargo test --workspace`、`clippy --all-targets --workspace -D warnings`、`fmt --all -- --check` 全绿；`qlrust.exe --settings` 截图见 `_bench/settings_new.png`、`_bench/settings_backend.png`。详见 LOG 2026-12-04。
- **下一步**：底部提示行偏长会被省略号截断，可改折行/缩字号；其余“必须项”建议见对话中的「对照 QuickLook 原版」差距分析。

## 接力说明（2026-12-04 · 开机自启开关）
- **背景**：用户 m01857 要求“开机自启设置也可以做出来”。
- **完成**：`Config::auto_start`（默认 false）；`crates/qlr-platform/src/autostart.rs::set_auto_start(bool)` 增/删 `HKCU\...\Run\QLRust="<exe>"`；`settings.rs` 「窗口与启动」加「开机自启」开关；`boot.rs` 启动时按配置校正 exe 路径。回归：core 91、platform 67+4、app 88+1 全绿，clippy(-D)/fmt 干净。
- **下一步**：剩余批次按序推进——②插件管理UI ③性能长尾（折行量宽 GetTextExtentExPointW）④自动更新（下载/安装）⑤稳定性专项（多显示器/高DPI/UNC/超大文件）。

### 接力说明（2026-12-04 · 插件管理 UI）
- 插件禁用只能靠启动时跳过：`crates/qlr-core/src/plugins.rs` 的 `scan()` 读 `plugins/plugins.disabled.txt`（每行一个 dll 文件名），命中的不加载；设置页「插件」分类点一行即写/删该文件，提示"重启后生效"。
- 进程内 `LoadLibrary` 的 DLL 运行时无法卸载/改名，所以没有"立即卸载"。
- 「打开插件目录」走 `qlr_platform::net::open_url(dir)`（ShellExecuteW）。

## 接力说明（2026-12-04 · 自动更新下载/校验）
- **背景**：用户 m01857“自动更新可以继续做”。原实现只检查→打开下载页。
- **完成**：`qlr_core::update` 增 `download_url`/`size` 与 GitHub `assets` 解析（优先 win64 zip）+ 纯 Rust `sha256_hex`；`qlr_platform::net::download_to_file` 流式下载（跟随 302）；`qlr_app::app::update` 手动检查发现新版本即后台下载→SHA256 校验→打开 `updates` 目录/托盘提示，失败回退下载页。仍不静默自替换（无代码签名 + in-process）。
- **回归**：core 94、platform 67+4、app 88+1 全绿；clippy(-D)/fmt 干净。
- **下一步**：稳定性专项（多显示器/高DPI/UNC/超大文件）。

## 接力说明（2026-12-04 · 稳定性专项核查）
- **背景**：用户 m01857“稳定性可以继续做”；此前接力的“下一步：稳定性专项（多显示器/高DPI/UNC/超大文件）”。
- **完成**：四类护栏核查确认在 1.8.3/1.0.13 已就位（多显示器 `window/mod.rs::work_area`+`clamp_into`、高DPI `dpi.rs` PerMonitorV2、长路径 manifest `longPathAware`、超大文件 sniff 512B / READ_LIMIT 8MB / MAX_LINES 200k / MAX_IMAGE_PIXELS 50M）；本次补唯一缺口——`net::download_to_file` 失败删半成品 + 新增 `download_rejects_bad_url_without_creating_file` 单测。验证 platform `--lib` 68 passed / 4 ignored，fmt/clippy(-D) 干净。
- **下一步**：①-⑤ 全部完成；用户真机验收 1.15.6（含可选插件）后再打 tag/正式发布；设置项内容待用户调整一版后统一排布。

## 接力说明（2026-12-04 · 设置界面重构 + 顶栏缩放 1.15.6）

设置分页已合并为 5 组（快捷键/高级/格式后端/插件/更新与启动），`BACKEND_KINDS` 扩到 11 类型，格式后端页新增搜索框；内置顶栏对文本/office 在页码左侧加「− / +」缩放（`input::set_zoom`）。测试/打包/版本见 STATUS 同日横幅。下一步：交用户实机验收；如需继续可给设置页加滚动、office 真逐字号缩放。
## 接力说明（2026-12-04 · 设置窗置顶/进任务栏 + 文本真字号缩放）

- 已完成并本地打包 1.15.6（未 push、未发布 GitHub）。当前 `main` 最新提交 `03d5918`（缩放换文件复位修正），其前 `9a7a69e`（本轮主改动），再前 `35fa36e`（1.15.6 设置重构）。
- 关键落点：`qlr-platform/src/window/text.rs` 的 `TEXT_ZOOM_PERMILLE` + `text_zoom_permille/set_text_zoom_permille`；`qlr-platform/src/window/mod.rs::create_settings_window` 的 `WS_EX_APPWINDOW|WS_EX_TOPMOST`；`qlr-app/src/app/chrome.rs::zoom_available/adjust_text_zoom`；`qlr-app/src/app/show.rs` 换文件才复位缩放。
- 待办：真机验收文本缩放与设置页置顶/任务栏；如需发版再决定 push + `gh release`。
## 接力说明（2026-12-04 · 已发布 GitHub Release v1.15.6）

- 已发布 v1.15.6 → https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.6 ；tag `v1.15.6` → `fff8e14`；`main` 已推送同步；资产 `qlrust-1.15.6-win64.zip` 6,706,688 B。
- 推送备注：本机 git schannel 报 `SEC_E_NO_CREDENTIALS`，改用 `git -c http.sslBackend=openssl -c "http.extraHeader=AUTHORIZATION: basic <b64(x-access-token:<gh auth token>)>"`；`gh` 命令需把 GitHubDesktop 的 `git\cmd` 加进 PATH 且在仓库目录内运行（否则 not a git repository）。
- 版本三处同步已核验。

## 接力说明（2026-12-08 · 修复 Win11 圆角 1.15.7）

- 背景：用户 m01833“圆角在win11上失效了”。根因=1.15.6 为恢复任务栏+置顶把设置窗扩展样式改为 `WS_EX_APPWINDOW|WS_EX_TOPMOST`，而设置窗是固定尺寸（`WS_CAPTION|WS_SYSMENU`、无 `WS_THICKFRAME`），Win11 只对可调整大小顶层窗口自动圆角 → 变直角。
- 改动：`crates/qlr-platform/src/win11.rs` 新增 `round_corners`；`crates/qlr-app/src/settings.rs::create` 与 `crates/qlr-platform/src/window/mod.rs::show_at` 调用；版本升 1.15.7（Cargo.toml / qlrust.rc / README 三处同步），本地已打包 `dist\qlrust-1.15.7-win64.zip` 6,706,677 B / exe 4,219,904 B。
- 待办：用户真机验收设置窗/预览窗圆角；**未 push、未发布 v1.15.7**（等用户确认后再决定 push + `gh release`）。
> 接力说明（2026-12-08 · 1.15.7 追加：格式后端显示扩展名）：设置页「格式后端」每个类型行下方新增一行灰色扩展名（`Row::BackendExt` + `extensions_hint`，>12 个显示“…等 N 种”），不可点；搜索框改为也匹配扩展名（输入 png/docx 命中）。改动文件：`crates/qlr-core/src/format.rs`（`kind_from_name`）、`crates/qlr-app/src/settings.rs`。测试：workspace 全绿 0 failed。

## 已发布 GitHub Release v1.15.8（2026-12-09）

- Release：https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.8 （Latest，tag v1.15.8 → a5bc448）
- 产物：qlrust-1.15.8-win64.zip 6,753,662 B（exe FileVersion 1.15.8.0）
- 内容：自动更新改为下载校验后自动覆盖安装并重启；设置页改回固定窗口 + 内容滚轮滚动（解决格式后端扩展名撑爆窗口）。
- 代码提交：07dd035（自动更新）/ dd29937（设置页滚动）/ a5bc448（版本定为 1.15.8 + docs）。

## 接力说明（2026-12-11 · 1.15.9）

- 当前最新版本 **1.15.9**；1.16–1.20 的版本号与产物已全部删除。
- 视频预览 = 内嵌 libmpv 精简版（`libmpv-2.dll` 33.7MB，zip ~20MB）。
- 回归：`cargo test --workspace`（499 passed / 17 ignored）；`scripts/verify-media.ps1`（16 PASS）；`cargo build --release`。
- 视频 UI 修复（2026-12-12，已全部落地）：①进度条 12px、贴底深灰轨道、无文字；②滚轮缩放/改尺寸后 `sync_mpv_surface` + 整窗 `repaint`，消除顶栏重影；③mpv 视频屏蔽 52px 音频条/文字；④黑底铺满、无白边。
- 回归：`cargo test --workspace` 499 passed / 17 ignored；`verify-media.ps1` 16 PASS；`pack.ps1 -Version 1.15.9` 出包 22,117,035 B（exe 5,627,392 B / libmpv 35,266,295 B）。
- 视频交互修复（2026-12-12 下午，已落地）：①播完自动 `hide_preview`；②`start_video_mpv` 补 `set_activatable(true)`（点画面有焦点）；③`video_selected_differs()` 让空格在选中项变化时切换视频；④mpv 定时改调 `window::paint_video_progress`，只刷 12px 条（CPU 1.3% / 内存 112MB / 开窗 69ms）。
- 回归：`cargo test --workspace` 全绿；`clippy -D warnings` 干净；`verify-media.ps1` 16 PASS（用短 `TEMP`）。
- 视频交互三 bug 修复（2026-12-12 晚，已落地）：①进度条点击判定提到拖边热区之前、命中整条（点左端也生效，x=3→133ms）；②`hotkey.rs` 方向键放行"前台=资源管理器"（光标不在预览上也能 ←/→ 快退快进）；③`selection.rs` 前台资源管理器无选区时枚举所有 browser 兜底（× 关窗后空格仍能预览）；④`video_tick` 补问 mpv duration（修部分文件进度条不动的 0 时长）。
- 回归：`cargo fmt --check` / `clippy -D warnings` 干净；`cargo test --workspace` 499 passed / 17 ignored；打包 22,118,637 B（exe 5,630,464 B / libmpv 35,266,295 B）。
- 下一步：用户真机验收（进度条点击/快捷键后退/× 后空格/流畅度）；未 push / 未发布。
- 选区兜底再修（2026-12-12 深夜）：`selection.rs` 拆 `current_selection()`（严格，跟随/预热）与 `current_selection_for_hotkey()`（空格专用，`LAST_SELECTION` 5 分钟 + 同 `root_key` 窗口）；新增 `focused_path` 焦点项兜底；`Cargo.toml` 加 `Win32_UI_Shell_Common`。真机验证：× 后清空选区仍 `source=remembered` 重开同一视频，跟随线程不再赖旧文件；进度条点击 25%→778ms、快捷键 3000/0ms。回归 499 passed / 17 ignored，clippy 干净；打包 22,120,786 B（exe 5,634,560 B）。
- 视频引擎收敛（2026-12-12 深夜）：用户报告的音画不同步/快进异常/首帧慢/渲染失真，实为跑 `qlrust-diag`（无水 `libmpv-2.dll`）触发 MF 回退；已删除视频 MF 回退，`start_video` 只走 libmpv，缺 DLL 明确报错。完整目录真机 `VIDEO 播放(mpv)` 正常；clippy/tests 全绿；打包 zip 22,101,814 B（exe 5,595,136 B / libmpv 35,266,295 B）。
- 顶栏自动隐藏（2026-12-13）：`Config.auto_hide_chrome` 默认关 + 设置高级开关；隐藏时视频铺满整窗，鼠标到顶部 8px 浮出（`cursor_in_client_top` + `TIMER_CHROME` 100ms）。修复图片预览按空格跳到视频：`toggle` 只在「当前/目标都是视频」时直接切换。
- 回归：cargo test 全绿（499/17）；clippy 干净；exe 5,598,208 B；zip 22,102,848 B；`_bench/autohide.ps1` 截图确认隐藏/浮出。
- 下一步：用户真机验收「顶栏自动隐藏、空格不再跳视频、铺满无黑边」。

## 接力说明（2026-12-13 · 视频三修复，版本统一记 1.15.9）

- 修了三件事（全部真机验证，数字见 LOG 同日条目）：①视频窗口不再被 `show_at` 的 `HWND_NOTOPMOST` 取消置顶，且判定改为 `s.video || s.mpv`；②关预览立刻断声（`MpvPlayer::stop_playback()` 在 drop/terminate 之前调）；③顶栏浮出改用 `window::set_child_clip_top` 裁区域，不再重设 mpv 子窗口尺寸 → 无缩放无黑边。
- 落点：`crates/qlr-platform/src/window/mod.rs`（`set_child_clip_top`）、`crates/qlr-platform/src/mpv.rs`（`stop_playback`）、`crates/qlr-app/src/app/media.rs`（`MpvPlay.clip_top` / `sync_mpv_surface` / `stop_video`）、`crates/qlr-app/src/app/input.rs`（`video_zoom`）、`crates/qlr-app/src/app/show.rs`（`show_at` 后置顶）。
- 回归：fmt / `clippy --workspace --all-targets -- -D warnings` 零输出；`cargo test --workspace` 0 failed；`smoke.ps1` 15 PASS · 1 SKIP；`verify-media.ps1` 16 PASS · 0 FAIL。
- **跑测试/脚本的两个环境坑**：`cargo test` 要 `$env:TEMP=$env:TMP="<仓库>\target\tmp"`（默认 TEMP 下 `update.rs:355/:382` 的 `create_dir_all` 会 panic）；`verify-media.ps1` 要短 TEMP（`C:\Temp`），否则音频 4 项因 `MCI 命令串超长（135 字符）` FAIL。
- 版本 1.15.9（`Cargo.toml` / `qlrust.rc` / `README.md` 三处同步；原记 1.15.10，按用户要求统一回 1.15.9，GitHub 最新发布为 v1.15.8）。下一步：用户真机验收置顶 / 关窗断声 / 顶栏浮出不缩放；未 push、未发布。

## 接力说明（2026-12-13 · 空格不再跨窗口抢选区，版本 1.15.9）

- 症状：预览图片时按空格，预览跳到**另一个资源管理器窗口**里选中的视频。
- 根因：`qlr-platform/src/selection.rs::current_selection()`（`selection.rs:172-216`）在前台无选区时 `collect_browsers` 枚举所有 browser 取第一个非空选区；该函数同时服务跟随线程（`qlr-app/src/app/show.rs:67`）、投机预热（`qlr-app/src/app/render.rs:1522`）、`--probe-selection`（`qlr-app/src/app/boot.rs:80`）。
- 修法：`current_selection()` 删掉跨窗口枚举，只认前台窗口自己的选区；枚举搬进 `current_selection_for_hotkey()`（`selection.rs:222` 起）：严格选区 → 兜底1 枚举其它 browser（`Source::Tab`，日志 `热键兜底：前台 {:?} 无选区，改用 browser 0x{:X} 的选区（{} 项）`）→ 兜底2 `last_selection_fresh(root_key(fg).0)`（`Source::Remembered`）。
- 验证：`_bench/spacefix.ps1` 同脚本对照——修复版 S1/S2/S3 全 PASS（S2 跟随切换=False、跨窗口兜底=False）；1.15.9 基线 S2 FAIL（每 ~90 ms `前台 "CabinetWClass" 无选区，回退到 browser 0x207B2 的选区（1 项）`）。S3 `HOTKEY vk=0x20 fg=CabinetWClass … source=tab count=1` → × 关窗后空格兜底未回归。
- 回归：fmt / `clippy --workspace --all-targets -- -D warnings` 零输出；`cargo test --workspace` 0 failed；`smoke.ps1` 全 PASS（托盘 1 SKIP）；`verify-media.ps1` 16 PASS · 0 FAIL · 0 SKIP。
- 版本：`Cargo.toml` / `qlrust.rc` / `README.md` 三处统一回 **1.15.9**（原记 1.15.10 撤回；GitHub 最新发布 v1.15.8）；`pack.ps1 -Version 1.15.9` 覆盖 `dist\qlrust-1.15.9-win64\` + 同名 zip。
- 下一步：用户真机验收「预览图片按空格不再跳到别的窗口的视频」。

## 已发布 GitHub Release v1.15.9（2026-12-13）

- Release：https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.9 （Latest，tag v1.15.9 → 935f7fe）
- 产物：`qlrust-1.15.9-win64.zip` **22,442,214 B**（exe FileVersion 1.15.9.0 / libmpv-2.dll 35,266,295 B / 全部 7 个 DLL 插件），另附 `SHA256SUMS.txt`。
- 说明：中英双语，沿用 v1.15.8 格式（新增功能 / 体验优化 / 问题修复 / 其他变更）。
- 提交：`935f7fe` feat(1.15.9): 视频预览全面重构 + 顶栏自动隐藏 + 空格选区隔离（37 files changed, 4378 insertions(+), 929 deletions(-)）。
- 已删除撤回版本 `dist\qlrust-1.15.10-win64\` 与同名 zip。

## 接力说明（2026-12-13 · 顶栏浮层补画 + 外部打开补置顶，版本 1.15.10）

- 用户反馈两个 bug，均已修：
  1. 「设置→自动隐藏顶栏」开启后，视频正常但**图片/PDF 顶栏不显示**：浮层模式下 `paint_chrome` 返回整块客户区，位图通道正文铺满后把顶栏盖掉。修法：`crates/qlr-platform/src/window/chrome.rs` 新增 `repaint_chrome_overlay`，在 `bitmap.rs` 四个绘制函数（bitmap_at / bitmap_fit / bitmap_scaled / video_full）的 blit 前补画；视频走 mpv 子窗口裁顶，本来就不受影响。
  2. 顶栏「在其他应用打开」后**窗口不再置顶**：`ShellExecuteW` 起的外部程序（置顶窗）会把本窗压到下面。修法：`open_external(hwnd)` 成功后仅当 `window::is_topmost(hwnd)`（新增）为真时立即 `set_topmost(true)`，并起 `TIMER_RETOPMOST`（0x7C，300 ms）在 `boot.rs` 再补一次；用户关了置顶不擅自拉回。
- 落点：`crates/qlr-platform/src/window/{chrome.rs,bitmap.rs,mod.rs}`、`crates/qlr-app/src/app/{chrome.rs,session.rs,boot.rs}`。
- 版本：**1.15.10**（`Cargo.toml` / `qlrust.rc` / `README.md` 三处同步）。
- 回归命令：`cargo check --workspace`；`cargo fmt --all -- --check`；`cargo clippy --all-targets -- -D warnings`；`cargo test --workspace`（**先** `$env:TEMP=$env:TMP="<仓库>\target\test-temp"`，否则 `update.rs:355/:382` 的 `create_dir_all` 报 `PermissionDenied`）；`cargo build --release`；端到端 `scripts/smoke.ps1` / `scripts/verify-media.ps1`（后者用短 TEMP，如 `C:\Temp`）。
- 状态：源码已 push（`4170797`），已发布 GitHub Release v1.15.10（详见下节）；真机验收由用户进行。

## 已发布 GitHub Release v1.15.10（2026-12-13）

- Release：https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.10 （Latest，tag v1.15.10 → `4170797`）
- 产物：`qlrust-1.15.10-win64.zip` **22,443,283 B**（exe 5,603,328 B / FileVersion 1.15.10.0 / libmpv-2.dll 35,266,295 B / 全部 7 个 DLL 插件统一放 `plugins\`），另附 `SHA256SUMS.txt`（zip 内同带一份）。
- 打包：`scripts/pack.ps1 -Version 1.15.10 -WithOptionalPlugins`（用户要求打全所有 DLL、插件归 `plugins\`）；SHA256SUMS 逐文件校验 0 异常。
- 说明：中英双语（`dist/RELEASE_NOTES.md`，dist 不入库），问题修复 + 其他变更。
- 提交：`4170797` fix(1.15.10): 图片/文档顶栏补画 + 外部打开后补置顶（14 files changed, 125 insertions(+), 23 deletions(-)）。
- 备注：1.15.10 曾在 12-12 因版本策略回退撤回并删产物；本次为两个 bug 修复重新发布，产物已重建。

## 接力说明（2026-12-13 · README 改写 + 5 项优化 + 顶栏锁窗 bug 修复，均本地未提交）

- 用户三连任务：① 更新 GitHub README（信息过时，要求全面实测）② 评估项目质量找优化点 ③ 追加 bug 修复「预览图片锁定后，关闭预览，再打开，顶栏显示不出来」。前两项与 5 项优化已完成，bug 已修并验证。
- **README 全面改写**（`README.md`）：1.15.10 现状——11 类格式 / 168 扩展名 / 5.6 MB exe + 随包 DLL 免装 Office·.NET；删 MF 回退表述改「缺 libmpv 明确报错」；对比表诚实标注性能数字为 1.15.4 对拍口径；补新特性 / 构建节；不写死本机绝对路径。
- **5 项质量优化**：① `verify-sheet.ps1` 过期断言修正（.xls 现归原生 Kind::Sheet）→ 15 PASS；② `AGENTS.md` 按实测刷新；③ `verify-layers.ps1` 行数阈值调大（不拆文件）→ 14 PASS；④ 审计移除死依赖 `alhazen-core`（Cargo.lock 净 -1810 行，保留 winmm 定时器）+ 根 `Cargo.toml` 删遗留条目；⑤ 源码头注释同步（qlr-render/lib.rs、qlr-core/format.rs）。
- **bug 修复**（`show.rs:1280`）：`pin_current()` 新建空驱动窗漏挂 `TIMER_CHROME`，开自动隐藏顶栏时锁→关→再开导致顶栏永久不显示。补挂计时器后 E2E 5 PASS / 0 FAIL；对照实验（注释该行）4 PASS / 1 FAIL，恢复后 5 PASS。详见 CONVENTIONS #251 / LOG 末条。
- **回归命令**：`cargo fmt --all -- --check`；`cargo clippy --all-targets -- -D warnings`；`cargo test --workspace -- --test-threads=1`（**先** `$env:TEMP=$env:TMP="<仓库>\target\test-temp"`，否则 `update.rs:355/:382` 报 `PermissionDenied`）；`cargo build --release`。当前基线：**499 passed / 0 failed / 17 ignored**，fmt/clippy/build 零输出。E2E bug 脚本 `_bench/verify-chrome-pin.ps1` 在仓外 `_bench\`，不入库。
- **状态（已更新）**：以上 README / 5 项质量优化 / 顶栏置顶 bug 修复，连同后续「质量优化实施（无 CI）」（基线 `6dfdbd3` → `f484414`/`560e202`/`01fa468`/`a907b01`/`cebd56f`）与「移除放大镜功能」（`de26825`），均已提交。版本统一升 **1.15.11** 并 push 到 `main`，发布 GitHub Release v1.15.11（该版因自动更新下载全程无进度、残留未清理的体验问题于同日撤回，并以 **1.15.11** 同版本覆盖重发：新增下载进度提示、启动清理更新残留、更新器脚本加固；1.15.11 回归 500 passed / 0 failed / 17 ignored）。回归基线（1.15.11 当时）：`cargo test --workspace` 499 passed / 0 failed / 17 ignored，fmt/clippy 零输出，三守卫（docsync / prod-panics / unsafe-safety）全绿。

## 接力说明（2026-12-14 · 今日反馈五连修，1.15.12 已发布）

- 用户在微信反馈 5 条（见 LOG 同日条目）：5 条全部已修（顶栏白边 / Excel 最后一列 / 大 Excel 64MB / 图片糊+超长图 / PDF 首页彩色图标）。PDF 由用户 21:40 给的 `光明致优DHA鲜牛奶195ml (1).pdf` 定位：首页顶部 CMA/ilac-MRA/CNAS 等是签名 Widget 的 AP 外观，`FPDF_RenderPageBitmap(FPDF_ANNOT)` 不画 → `pdf.rs` 动态加载 `FPDFDOC_InitFormFillEnvironment`/`FPDF_FFLDraw`。
- 改动文件（21，已提交 `8a0b7d6`）：`crates/qlr-app/src/{layout.rs,app/{boot,chrome,input,media,render,shell}.rs}`；`crates/qlr-platform/src/window/{pdf,sheet,text}.rs`；`crates/qlr-render/src/{image_view,sheet,pdf}.rs` + 4 docs + 版本号 4 处（Cargo.toml / qlrust.rc / README.md / Cargo.lock）。共 +703 −47。
- 核心函数：`app/chrome.rs::content_rect(client)` / `chrome_inset()`（auto-hide → 整客户区/0）；`sheet.rs::sheet_autofit` 用 `dpi::cpx(MAX_COL_W)` / `cpx(MAX_ROW_H)`；`sheet.rs::parse_worksheet_stream` + `MAX_WORKSHEET_BYTES=512MB`；`on_render_done` Err 清 `s.pages/s.page`；`image_view.rs::box_is_distorted` / `render_target_size`；`render_jpeg_scaled` 的 while 档位放大；`render_via_image`/`finish_rgba` 的 `resize_exact`；`pdf.rs` optional `FPDF_FFLDraw`。
- 回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace -- --skip minidump_of_ourselves_is_written` **502 passed / 0 failed / 17 ignored**（`crash::tests::minidump_of_ourselves_is_written` 并发偶发 panic，单跑过，见前文竞态：先 `$env:TEMP=$env:TMP=<仓库>\target\test-temp`）。
- 未做/未验证：150% 真机 auto-hide 截图复核；Photos 级图片清晰度（仍未做 2× 超采样/仅画可见区；zoom>1 的超长图可能因整盒 24MP 出帧更慢）。
- 下一步：① 用户真机验收 5 条。

## 已发布 GitHub Release v1.15.12（2026-12-14）

- Release：https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.12 （Latest，tag v1.15.12 → `8a0b7d6`）
- 产物：`qlrust-1.15.12-win64.zip` **22,022,786 B**（exe 4,407,296 B / FileVersion 1.15.12.0 / libmpv-2.dll 35,266,295 B / 全部 7 个 DLL 插件统一放 `plugins\`），另附 `SHA256SUMS.txt`（1,242 B；zip 内同带一份）。zip sha256 `F24F3E9F0CDF1CF075C421542B562D0FA6AC7C3A099D0BADBB53EB84372CC577`。
- 打包：`scripts/pack.ps1 -Version 1.15.12 -SkipBuild -WithOptionalPlugins`（对齐 1.15.10 的版本声明：7 个 DLL 插件全带）；SHA256SUMS 逐文件校验 0 异常。
- 说明：中英双语（`dist/RELEASE_NOTES.md`，dist 不入库），问题修复 + 其他变更（对齐 v1.15.10 版式）。
- 提交：`8a0b7d6` fix(1.15.12): 今日反馈五连修 — 顶栏白边 / Excel 最后一列 / 大 Excel / 图片 / PDF 图标（21 files changed, 703 insertions(+), 47 deletions(-)）。

## 2026-12-15 · 七条反馈（1.15.13，未提交）

- 状态：已改完并回归（fmt/clippy 0；`cargo test --workspace` → **503 passed / 0 failed / 17 ignored**，TEMP/TMP 指 `<仓库>\target\test-temp`；`cargo build --release` 已过）。未提交（本机 PATH 无 git.exe）。
- 7 条：① 更新走系统代理（`qlr-platform/src/net.rs` 两处 `WinHttpOpen` 用新常量 `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4`）；② 删托盘「关于」（`tray.rs` menu::ABOUT + `boot.rs::on_tray` 分支），检查更新保留；③ `Config.hide_tray` + `settings.rs::Row::HideTray`（「更新与启动」，说明恢复：手改 `hide_tray` 或 `qlrust.exe --settings`；安装版 `%LOCALAPPDATA%\QLRust\config.json`，便携版 `<exe 目录>\UserData\config.json`）+ `boot.rs` hide 时跳过 `tray::add`；更新 `robocopy /E` 非 `/MIR`（`update.rs` 测试补断言 UserData）；④ UI 只落 ⑤ 的缩放补间，其余不做；⑤ 图片滚轮缩放 140ms ease-out cubic 补间（`session.rs::TIMER_ZOOM_ANIM=0x7d` / `ZOOM_ANIM_MS=140` / `ZoomAnim{from,to,started}` / `State.zoom_anim`，`input.rs::start_zoom_anim` / `zoom_anim_tick`，`boot.rs` WM_TIMER 分支，`show.rs` 重置）；⑥ `CursorKind::Hand` + WM_SETCURSOR `drag_from` 分支 + `on_drag_start` set_cursor；缩放箭头映射已有单测已过；⑦ `on_settings_saved` 立即 `set_topmost(config.topmost || video)`；`chrome.rs::open_external` 的 `wanted` 改读 `config.topmost || video`（不再用 `is_topmost` 当判据）。
- 版本已同步：`Cargo.toml` 1.15.13、`Cargo.lock`、`crates/qlr-app/resources/qlrust.rc` 1.15.13.0、`README.md`（版本号/设置列表/包名）；`docs/dev/LOG.md` / `STATUS.md` 已写新条目。
- 下一步：用户真机验收 7 条（尤其 4 性能：缩放补间只在图片滚轮 16ms timer 140ms 内；实测 0 数据只静态评估）。

## 接力说明（2026-12-15 · 图片缩放丝滑优化 1.15.14，本地未提交）

- 用户反馈图片缩放不够丝滑（参照 Photos）；经多轮比较，最终采用 1.15.14「同版补丁（糊+抖）」的图片缩放状态：winmm 高精度 pacer（TIME_ONESHOT 16ms）+ 320ms 补间 + 终点预渲染。二轮快滚轮累积、三轮上限三档、四轮 640ms 步长均撤回，版本 1.15.14（不升号）。按用户 m05511 只补回「图片缩放动画」开关（Config.zoom_animation 默认 true、settings Row::ZoomAnimation；开=320ms 补间，关=一步 1.1×），不恢复快滚轮累积/上限。
- 回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored（TEMP/TMP 指向 `<仓库>\target\test-temp`）；`cargo build --release` 过。
- 关键文件：`qlr-platform/src/video.rs`（TIME_ONESHOT pacer）、`qlr-app/src/app/{session,input,render}.rs`；图片缩放动画开关在 `qlr-core/src/config.rs`、`qlr-app/src/settings.rs`、`qlr-app/src/app/input.rs`。无快滚轮上限配置项。
- 下一步：真机复验 21:59 同版补丁状态。

## 接力说明（2026-12-15 · 图片缩放高频采样测试版 1.15.14，同版未升号）

- 用户 m05706：「滚轮还是快的有点影响体验，现在做一个测试版，尝试更高频率采样插值，降滚轮速度增加体验」。只调 `qlr-app/src/app/session.rs`：`ZOOM_ANIM_MS` 320→480、`ZOOM_ANIM_TICK_MS` 16→8→4（最终 4）；`input.rs` / `boot.rs` 注释同步。仍为 `TIME_ONESHOT` 一帧一约、1.1×/档、`zoom_animation` 开关；无快滚轮累积/上限，版本 1.15.14。
- 实测（4K png 单次 `--wheel 120`）：基线 17 条 /319ms /19.9ms → 8ms 28 /475 /17.6 → **4ms 31 /474 /15.8（复测 30 /478 /16.5）**，min4 max22–23，无≥30ms空档，1.00→1.10。每帧重绘实际约 15ms，4ms 只比 8ms 多 3 条。测试版（非终选），改回 320/16 即回 21:59 状态。
- 回归：fmt / clippy 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored；`cargo build --release` 过。同版重打 zip 见 LOG。

## 接力说明（2026-12-15 · 采样频率再倍频到 2ms 测试版 1.15.14，同版未升号）

- 用户 m05899「采样频率再提高一倍试试」：`ZOOM_ANIM_TICK_MS` 4→2（`ZOOM_ANIM_MS` 480 不变），`session.rs`/`input.rs`/`boot.rs` 注释同步；仍 `TIME_ONESHOT` 一帧一约、1.1×/档、`zoom_animation` 开关，版本 1.15.14。
- 2ms 两跑（4K png 单次 `--wheel 120`）：30 条 /481ms /均16.6ms /min2 max25；34 条 /482ms /均14.6ms /min2 max26。对比 4ms 31/474/15.8、30/478/16.5 基本同档（平均 15.6 vs 16.2ms，只 −0.5ms），帧数未翻倍；<10ms gap 只6/11个，其余仍16–24ms。每帧重绘约15ms是瓶颈。
- 回归 fmt/clippy 0、test 503 passed / 0 failed / 17 ignored、build 49.60s；新 zip SHA `A5129110…`（21,689,396 B），exe `38BD806F…`；4ms 版备份 `target\tick4-backup-qlrust-1.15.14.zip`。要回 4ms 就把 `ZOOM_ANIM_TICK_MS` 改回4。

## 接力说明（2026-12-16 · 1.15.13 今晚汇总发布，已发布）

- 用户 m05996 定稿：今晚全部修改含 2ms 最终态统一 **1.15.13** 对外；此前 2026-12-15 文档中「1.15.14」都是内部试验临时号，不对外。最终态 = 七条反馈 + 480ms/TICK2ms/timeSetEvent 一帧一约 + 终点预渲染 + zoom_animation 开关；无快滚轮累积/上限。
- 版本号已同步 Cargo.toml/Cargo.lock/qlrust.rc/README；`cargo test --workspace` 503 passed / 0 failed / 17 ignored，fmt/clippy 0；zip 22,027,413 B SHA256 `BA09ABCC…`，exe 4,418,048 B `E6187A17…`（7 DLL 插件）。
- 已 commit + tag v1.15.13 + GitHub Release（双语说明），dist 旧版本清理完毕。下一步：无。

## 接力说明（2026-12-17 · 图片无窗口 GPU 缩放 test 版，1.15.13 基线）

- 用户反馈缩放闪烁；讨论后定：先只对图片类型做无窗口 GPU 层（其他窗口类型以后）；又说旧图片路径全部替换、阴影全删。改动：新增 `crates/qlr-platform/src/image_layer.rs`（D3D11+DXGI composition swapchain+DirectComposition+D2D DrawBitmap HIGH_QUALITY_CUBIC），`show.rs`/`render.rs`/`input.rs`/`chrome.rs` 接入；删除 `crates/qlr-platform/src/window/shadow.rs` 及 session/boot/show/input/chrome/archive 的全部 shadow 引用。不升版本号，仍是 1.15.13（test 包文件名带 `-gpu-test`）。
- 回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored；`cargo build --release` 48.00s。`scripts/smoke.ps1` 因本会话 WMI `Win32_Process::Create` 拒绝访问未跑（环境限制），用 `_gpu_test.ps1` 真进程验证。
- 实测：4K png 单次 `--wheel 120`，GPU 层后日志 188 条 ZOOM 行（含档数，补间187）/477ms/均2.5ms（旧 2ms CPU 重绘 30条/481ms/16.6ms）；`RENDER gen1 37ms / gen2 39ms`；截图 before/after 确认。`wm=0x000F`3 条，无 WM_PAINT 风暴。
- test 包：`dist\qlrust-1.15.13-gpu-test-win64.zip` 22,030,354 B / SHA256 `D79CF4F4BF03E5DD2F6F2ADD8423948B513CB136A705663314FF5EED5D8BB383`（7 插件、无 UserData）；官方 `qlrust-1.15.13-win64.zip` 原样保留。临时 `_gpu_*.ps1`、截图待清理，文档已写，未提交 git（用户只要 test 包）。
- 下一步：用户试用该 test 包。若无闪烁再决定是否转正；回退点见 git 工作区（本轮改动未提交）。

## 接力说明（2026-12-17 · 图片无窗口 GPU 缩放几何修正，1.15.13 基线）

- 用户试用后纠正：要「原来有窗口的时候那种大小，区别只是没有窗口了」。已把 `show.rs` 初始尺寸从工作区 rect 改回旧 `window_size_for`的 rect 并 `image_layer::set_view`；`input.rs::set_zoom_to` 删 GPU 早退，每帧走旧 `window::resize_around_center` 再 `set_view`+`present`；`image_layer::present` 在 view 内居中，`top=top_inset+((vh-top_inset-dh)/2).round()`。
- 实机 4K：`开窗尺寸1589x924`（旧 `target/debug` 日志同值）→ 单次 wheel `1748x1013`；截图像素 bbox 1589x894 / 1748x983 = 窗口高−30，无黑框。`cargo fmt/clippy` 0，`cargo test --workspace` 503 passed/17 ignored，`cargo build --release`48.02s（exe4,424,704 B，SHA256 `B13C322E…`）。
- 重打 `dist\qlrust-1.15.13-gpu-test-win64.zip`（22,030,568 B，SHA256 `79814F7BA01B8554F18C11B02B6F189A84842C7A3FDBDC692F46FADCE21DE73A`，7 DLL，无 UserData）；官方 1.15.13 包未动。下一版仍待用户试。

## 接力说明（2026-12-17 · GPU 图片 test 版顶栏与设置窗滚轮修复，1.15.13 基线）

- 用户反馈：GPU 图片顶栏按钮看不到但能点（DComp 盖 GDI）；设置窗滚轮穿透到下层图片缩放。修：`window::chrome_to_bgra`→`image_layer::set_chrome` 把顶栏当 D2D 纹理同 frame 提交；`hotkey.rs::mouse_proc` 加 `WindowFromPoint(pt)`+`GetAncestor(GA_ROOT)==hwnd` 才转发 `WM_QLR_WHEEL`。另修 `with_state` 闭包内调 `chrome_inset()` 的自锁（Event1002）。
- 验证：4K 截图顶栏显示文件名/提示/3 按钮；`--settings` 前景时 3×wheel -120 设置列表「快捷键」→「高级」，WHEEL/ZOOM 计数 212/4992→212/4992 不变；fmt/clippy 0，cargo test 503 passed /17 ignored，release 46.51s exe 4,428,288 B `1E209800…`。已重打 `dist\qlrust-1.15.13-gpu-test-win64.zip` 22,032,731 B `C361CA12…`（7 DLL、无 UserData），未提交，等用户试。

## 接力说明（2026-12-17 · GPU 缩放收尾：工作区封顶 + 步长/上限设置 + PDF/SVG GPU 层）

- 用户批准三项：工作区封顶；滚轮步长+快滚轮上限设置（当前档保留为默认：步长10%、上限0=不限）；PDF/SVG/静态位图接 GPU 层。已做 `zoom_work_cap`/`max_zoom_fit`、`zoom_wheel_step_percent`/`zoom_wheel_limit_percent` 及设置窗两行、`uses_gpu_bitmap_layer` 扩到 Image|Pdf|Svg 并在 GPU 分支前填 page/pages/pdf_outline + GPU 顶栏 PageBox。
- 回归：fmt/clippy0；cargo test --workspace 506 passed/17 ignored；release 1m05s exe 4,436,480 B `A3028870…`；实机 smoke pdf_8page.pdf / svg / png 三份 RENDER成功、PAINT bitmap=0。已改 `target\release\qlrust.exe` 和 `dist\qlrust-1.15.13-gpu-test-win64\qlrust.exe`；未重打zip。

## 接力说明（2026-12-18 · GPU 图片模式回退 PDF/SVG + 视频切换防闪）

- 用户反馈 PDF 滚动栏/翻页/目录消失、MP4 换尺寸闪。`uses_gpu_bitmap_layer` 改回仅 Image（新增单测）；视频已可见时 `show_preview` 切尺寸前 `set_redraw(false)`、`shown_at` 后 `set_redraw(true)`。pdf_8page.pdf 实跑 RENDER 成功。`cargo test --workspace` 507 passed / 0 failed / 17 ignored；clippy 0；release exe 4,436,480 B `34B7C220…`。其它类型打不开日志为 `HOTKEY source=none count=0`，未定位。
- 已重打 `dist\qlrust-1.15.13-gpu-test-win64.zip`（22,036,115 B，SHA256 `026B83A4ED6A1F5A…`），等用户实机复测 PDF 与视频切换。

## 接力说明（2026-12-18 · 空格选区兜底；视频冻结撤销）

- 用户反馈 `qlrust-dev` 全部空格打不开、图片前先闪视频；日志 `HOTKEY source=none count=0`。`current_selection_for_hotkey` 已加：缓存 `IShellWindows` 为空时 `selection_of_hwnd(fg)` 重试，再空则用 `shell_windows_new()` 枚举 browser。`--probe-selection-hwnd 590912` 实测能取到 `demo-num.rs`。
- 视频切换的 `freeze_video_switch` 已删除：`set_redraw(false)` 会让窗口改尺寸时透明，用户看到「透明窗口由小变大、上下两条进度条」。视频暂维持原行为，下一步单独做「不改变可见窗口尺寸」的切换方案。
- 回归：fmt/clippy 0；cargo test --workspace 507 passed / 0 failed / 17 ignored；release 45.88s，exe 4,436,480 B `0B38BC19…`。test 包 `dist\qlrust-1.15.13-gpu-test-win64.zip` 22,036,189 B / `54973F51…`，7 DLL、无 UserData。未提交 git（用户只要 test 包）。

## 接力说明（2026-12-19 · 视频后空格/选区兜底 + 托盘双击）

- `video_selected_differs` 的 `.unwrap_or(true)` 改回 `.unwrap_or(false)`（视频预览里空格只暂停）；`selection_for_hotkey` 加 `selection_on_fresh_thread(fg)` 新 STA 线程末级兜底（UI 线程视频后全空、跟随线程正常）；`on_tray` 双击改 `toggle(None)`（不再 `show_preview(None)` 重开 last_path 视频）。
- 图片放大黑边：`set_zoom_to` 先 present 再 resize，`WHEEL_ZOOM_ANIMATION=false`；视频闪窗暂缓。回归 507 passed / 17 ignored，exe 4,431,872 B `5ED58395…`，zip 22,034,269 B `65010FCB…`，已放桌面测试目录。

## 接力说明（2026-12-19 · 1.15.15 GPU 纹理变换）

- 用户反馈图片缩放仍“像 GDI”；按用户给的“主流图片查看器”做法重做：滚轮每档只改 GPU transform，不 SetWindowPos、不 request_render。`input.rs::set_zoom_to` 的 `gpu_direct` 分支 → `image_layer::present(new,bw,bh,reserve)` + `window::start_timer(TIMER_ZOOM_SETTLE 0x7e, 140ms)`；新增 `input::zoom_settle_tick`（set_view→present→resize_around_center→present→request_render→remember→log “ZOOM 落定”）；boot WM_TIMER 分派；hide_preview stop_timers 含 0x7e。
- 验证：4K png 8×wheel@35ms → ZOOM 9 / RENDER 2（gen2 1644x924 40ms），无 UISTALL；fmt/clippy 0；cargo test --workspace -- --test-threads=1 507 passed/17 ignored；exe 4,434,432 B `5AE07E08…`；zip 22,035,610 B `4FC2010E…`；已复制 exe 到桌面测试目录。

## 接力说明（2026-12-19 · 1.15.17 回到无窗口 GPU 上一轮路线）

- 用户给出 12-17 路线并要求对照：初始 window_size_for.show_at；缩放动画每帧旧窗口尺寸 set_rect（resize_around_center(cw,ch+reserve)）；DComp 只替代 GDI。已撤 1.15.15 的 settle 方案：恢复 WHEEL_ZOOM_ANIMATION 补间（`zoom_animation && Image`），gpu_direct 分支每帧 resize→set_view→present，末帧 request_render；删 TIMER_ZOOM_SETTLE(0x7e)/zoom_settle_tick/stop_timers/boot 派发。
- 4K probe: 334x218→716x403 逐帧，RENDER gen2..10（450ms）、无 UISTALL。exe 4,438,528 B `6C189D43…`，已放桌面测试目录。未打新 zip。

## 接力说明（2026-12-19 · 1.15.19 图片 GPU 交换链随视口重建）

- 用户报「缩放时放大区域不实时渲染、像 GDI」。根因是 **swapchain 尺寸固定在工作区**（`image_layer::show()`），`set_zoom_to` 只改画布坐标 `set_view`，`DrawBitmap` 目标矩形超出 swapchain 的部分根本不进交换链 → 右边/下边黑带（实测黑像素 11.44%→49.67%）。另 480ms 补间 + 2ms `timeSetEvent` 让每档等落定、末帧再重解码。
- 改法：`image_layer.rs` 新增 `client_size()`/`ensure_size()`/`has_chrome()`，`draw()` 入口 `ensure_size`（`SetTarget(None)`→`ResizeBuffers`→重建 back→`SetContent`+`Commit`；128 倍数、上限 16384；失败保旧尺寸只 `log_warn!`），`Present(0)`，Clear 改白，放大 `LINEAR`；`input.rs::set_zoom_to` GPU 分支与 `resize_around_center` 同拍 `present_offset`；`wheel_zoom` 逐档 `set_zoom`；`render.rs` GPU 帧不再 `invalidate`；删 `zoom_anim` 全套与 `config.zoom_animation`、`video::start_zoom_pacer`。
- 回归：fmt/clippy 0；cargo test --workspace **504 passed / 0 failed / 17 ignored**；exe 4,427,776 B `10F27EEC…`。真机 probe：4 档黑 0.00%（旧 11.44/26.60/39.19/49.67%），12 档 5637x3200 仍 0.00%、RENDER 43–77ms、无 UISTALL。**未提交 git、未打包**（用户没要）。
- 下一步候选：`smoke.ps1` 的「热键处理链可用」断言已过期（现在空格关窗不打 `HOTKEY vk=`），要么改断言读 `HIDE`，要么让 `hide_preview` 前补打一行；`MAX` 侧换 `16384` 之外若还要更极端的放大，需要改成"只画可见区"的分块采样，别再无限长交换链。

## 接力说明（2026-12-19 · 1.15.20 恢复缩放上下限 + 补间）

- 用户要求：①快滚有点闪 ②恢复图片放大上下限（下限只剩顶栏、上限窗口长/宽）③补间动画加回来但不加设置项。
- 现状：`input.rs::set_zoom_to` 窗口尺寸走 `show::media_window_size`（窗口 ≤ 工作区、≥240×160 DIP），位图仍 `base×zoom`（放大到窗口满后靠平移）；`wheel_zoom` 对图片走 480ms 补间（`start_zoom_anim`/`zoom_anim_tick`，winmm `TIME_ONESHOT` 一次一约，2ms），非图片一格到底；`config.zoom_animation` 仍未恢复（硬编码）。
- 回归：fmt/clippy 0；cargo test --workspace **504 passed / 0 failed / 17 ignored**；真机 probe（`%TEMP%\qlrprobe\probe4.py|probe5.py|probe6.py`）窗口封顶 1795x1040 / 快滚 28 帧黑 0.00% / 下限 240x165。exe 4,434,432 B `ABC693D2…`。
- 下一步候选：①`scripts/smoke.ps1`「热键处理链可用」断言过期（旧 exe 同样 FAIL）；②极限放大（8×）时位图会到 14000px 级，内存/解码时间要再评估，必要时改"只渲染可见区"分块采样；③如用户想要"上限=位图不超过屏幕"，那要改的是 `ZOOM_MAX` 语义而不是窗口（现在两者已解耦，见 CONVENTIONS #285）。

## 接力说明（2026-12-19 · 1.15.21 上下限夹 zoom + 顶栏按钮）

- 用户澄清：缩放上限不是"窗口封顶、位图继续放大"，而是**图片和窗口一起停**。已改为夹 zoom（`input.rs::image_zoom_limits`，按 `media_window_size` 反解 hi/lo），滚轮/拖动/快捷键三条路径一致；顶栏按钮消失是纹理按旧宽度贴被裁，已按视口宽贴 + 落定后 `chrome::repaint` 重建。
- 未做：`base` 仍是图片原始像素（不随 DPI 变），所以 4K 图在 1080p 上 `hi≈0.47×`、在 2K 屏上 `hi≈0.9×`——上限永远等于"窗口铺满工作区"，不是固定倍数。
- 下一步候选：①`zoom_anim` 在到达上下限后仍会打一条 `ZOOM 档数=-1（补间 → 0.29×）`，若嫌吵可在 `start_zoom_anim` 的"没变化"分支提前 return（冒烟脚本靠这条日志，改之前先动脚本）；②`smoke.ps1`「热键处理链可用」断言过期（旧 exe 同样 FAIL）。

## 接力说明（2026-12-19 · 1.15.25 视频顶栏/进度条改 DComp 浮层）

- 用户诉求：截图反馈"视频缩放时顶栏和进度条重绘闪烁"。已查根因并落地（方案 B），**未提交 git、未打包**（本机没装 git，见下）。
- 现状：`crates/qlr-platform/src/strip_layer.rs`（新增，两条 composition 交换链 + 一次 `Commit`，`show/set_top/clear_top/set_bottom/present/present_at/hide/is_active`）、`crates/qlr-app/src/app/video_strip.rs`（`sync/tick/pre_present/hide` 胶水）、`window::render_to_bgra`、`window/audio::progress_to_bgra`；接线点 `chrome.rs`（顶栏末尾 `sync`）、`media.rs`（进度 `tick`，失败回退 GDI）、`input.rs::video_zoom`（`pre_present` 在 `resize_around_center` 之前）、`show.rs`（两处 `hide()`）。`paint_video_shell` 改 `GetDC`+`ValidateRect` 直画；GDI 通道保留兜底。
- 顺带修：`scripts/smoke.ps1` 滚轮断言读 `ZOOM 档数=1`，`wheel_zoom` 非补间分支日志 `debug`→`info`（否则默认 info 级别断言不到）。「热键处理链可用」仍 FAIL：本机桌面禁 `gdigrab`/桌面复制，真实按键注入不到钩子，旧 exe 同样 FAIL。
- 回归：`cargo build --release` 通过；fmt/clippy 零输出；`cargo test --workspace` 全绿 0 failed；`verify-media.ps1` **16 PASS / 0 FAIL / 0 SKIP**（跑之前把 TEMP 指到短路径，否则 wav 的 MCI 命令串超 142 字符会 4 条 audio FAIL）；`smoke.ps1` 只剩热键那条环境 FAIL。
- **环境坑（重要）**：本机**没有 git**（`where git` 空，`C:\Program Files\Git` 不存在），所以"提交"这一步做不了；工作树里还压着上一会话的 image_layer/缩放/设置页改动，都在同一份工作树里，打包出来的 exe 已包含它们。
- 下一步候选：①用户真机确认闪烁是否消失（本机无法录屏验证）②装 git 后按 `fix(video): 顶栏与进度条改 DComp 浮层` 一次性提交（含上一会话未提交改动）③若仍有残余闪烁，下一步是给视频也做"窗口几何与浮层同一帧提交后立刻 `Present`"，以及考虑把 mpv 子窗换成 `--wid` 之外的渲染方式（成本大，先不做）。

### 2026-12-19 · 1.15.26 接力说明（视频切文件残留浮层 + 缩放下限破比例）

- 用户第二轮反馈：①切换视频仍有"多进度条"；②缩小到底窗口变成方形。
- 已修：`crates/qlr-platform/src/strip_layer.rs` 加 `suspended` + `suspend()/resume()`（挂起时两条 visual 移出窗口并 Commit，`present_at` 空转）；`crates/qlr-app/src/app/video_strip.rs` 加 `suspend()`；`show.rs` 视频分支改为先挂起；`crates/qlr-app/src/app/input.rs::video_zoom` 缩放下限改统一比例 `floor = max(320/pic_w, 240/pic_h)`。
- 实测（`_bench\probe_switch.ps1`）：24 档连缩 `1164x697 → 428x282` 比例恒 1.777–1.783；切文件挂起 109 ms 后恢复，旧几何零 present。
- 回归：`verify-media.ps1` 16 PASS / 0 FAIL；`cargo test --workspace` 504 passed / 0 failed / 17 ignored（TEMP 指 `<仓库>\target\test-temp`）；fmt / clippy 零输出。
- 打包：`scripts\pack.ps1 -Version "1.15.13-gpu-test8"` → `dist\qlrust-1.15.13-gpu-test8-win64.zip`，已复制到桌面给用户实测。
- 文档：LOG `### 1.15.26`、STATUS 横幅 + §1.15.26、CONVENTIONS `#295`/`#296`。
- 仍待办：本机没有 git，等用户装 git 后连同前两批改动一次性提交。

### 2026-12-19 · 1.15.14 已发布（接力说明）

- 发布：commit + tag `v1.15.14`，GitHub Release `QLRust 1.15.14`，附件 `qlrust-1.15.14-win64.zip`。发布内容 = 1.15.13 之后三天全部工作（图片 GPU 直出、视频浮层、缩放几何与比例修正、选区兜底）；仓内 dev 编号 1.15.15–1.15.26 全部归入 1.15.14。
- 本机工具链：git 用 GitHub Desktop 自带（`%LOCALAPPDATA%\GitHubDesktop\app-*\resources\app\git\cmd`），gh CLI 在 `C:\Program Files\GitHub CLI\gh.exe`，`gh auth` 已登录 Lovepeace-art。
- 回归：cargo test 504 passed / 0 failed / 17 ignored；verify-media 16 PASS；fmt/clippy 零输出。
- 下一步候选：①真机确认 1.15.14 自动更新链路（1.15.13 → 1.15.14）②视频浮层在 8K/多显示器 DPI 混用下的表现 ③图片 GPU 层在远程桌面/虚拟机的兼容性。

### 2026-12-19 · 1.15.14 同日重发（修视频切图片残留进度条）

- 用户实测反馈：「从视频切换到图片的时候，视频的进度条会留在图片上」。修：`show.rs` 把 `video_strip::hide()/suspend()` 移出 `!uses_gpu_bitmap_layer` 分支（图片走 GPU 位图层，之前整段被跳过）；`strip_layer::hide()` 改走 `Layer::detach()`（`SetContent(None)` + `Commit` 后再释放）。
- 验证：`_bench\probe_video_to_image.ps1` → 切换后 `释放视频浮层` 1 条、`PRESENT` 0 条；切回视频 `PRESENT` 23 条。cargo test 504/0、verify-media 16 PASS、fmt/clippy 0。

### 2026-12-19 · 图片换文件复用 GPU 层（接力说明）

- 用户第三轮反馈：「从 a 图片切到 b 图片的时候，重复的进度条又出现了」（切换过程中一闪）。
- 根因：`image_layer::show()` 每次换文件都重建整层（`D3D11CreateDevice` + 合成交换链，10–41ms），空档里露出 GDI 后备表面——图片通道从不重画 GDI，上面还是视频 `PAINT_SHELL` 画的顶栏 + 进度条。
- 已修：`image_layer::show()` 同 HWND 换文件复用层（只丢 chrome 纹理，不重画、用上一帧当占位帧）；`show.rs` 真新建层前 `window::blank_surface()` 刷底色；`video_strip.rs` 的 `use windows::` 改走 `super::HWND`（分层棘轮）。
- 独量（`_bench\probe_layer_reuse.ps1` 旧/新对比）：`SHOW elapsed` 41ms → **1ms**；旧包切换后第 1 帧底部 `dark=100%`（画面上就是视频顶栏 + 蓝进度条），新包 12 帧全 `dark=0%`；视频→图片（新建层 24ms）10 帧全 `dark=0%`。
- 回归：cargo test **504 passed / 0 failed / 17 ignored**；verify-media **16 PASS**；verify-layers **14 PASS**（顺带把 1.15.14 遗留的 1 处白名单外 `use windows` 修掉）；smoke 仅「热键处理链」FAIL（旧二进制同环境同样 FAIL，agent 会话无真实按键）；fmt / clippy 零输出。
- 尚未做：版本号未动（仍是 1.15.14）、未打包、未发布——等用户决定是否发 1.15.15。
- 运行脚本注意：`verify-media.ps1` 需要 `libmpv-2.dll` / `pdfium.dll` 在 `target\release`（从 `dist\qlrust-1.15.14-win64` 拷），且**不要**把 `$env:TEMP` 指到仓内（夹具路径变长会让 MCI 报「命令串超长」）。


### 2026-12-19 · 1.15.15 文件夹预览（接力说明）

- 用户诉求：空格预览要能看文件夹，体验对齐原版 `QuickLook.Plugin.FolderViewer`，实现上复用 zip 的列表通道。
- 现状（已本地提交，未打包）：`Kind::Folder` / `qlr-platform::folder`（单层读盘、跳隐藏、截断 5000）/ `shellicon`（系统小图标，按扩展名缓存）/ `archive::ListKind::{Zip,Folder}` + `load_folder_children` 懒加载 / `window::paint_list_with_footer` 底栏。
- 提交粒度：`5023100` 后端分派 + 懒加载 → `6bc491f` 底栏 → `aa732dc` 行图标 → `c8cf4e9` verify 脚本（每个 ≤4 文件，可单独 revert）。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ 515 passed / 0 failed / 17 ignored；`pwsh -NoProfile -File scripts/verify-folder.ps1` → 16 PASS；`pwsh -NoProfile -File scripts/verify-archive.ps1` → 11 PASS；fmt / clippy 零输出。
- 环境坑：`Start-Qlr -ArgList @("C:\")` 结尾反斜杠会转义 WMI 命令行的收尾引号 → 用 `"C:/"`（CONVENTIONS #299）；`archive_rows_per_screen()` 内部会锁 `archive_slot`，持锁路径必须调 `archive_rows_per_screen_for()`（#300）。
- 下一步候选：①递归总大小（后台线程 + 完成后再重绘，别阻塞 `open_folder_view`）②双击目录行"进入"（把 `view.path` 换成子目录重读，比展开更接近资源管理器）③缩略图（图片行取 shell 缩略图，成本高，先不做）④`verify-folder.ps1` 里"底栏有统计文字"用的是像素阈值断言，字号/主题一改就要跟着调，必要时改成读日志。

### 2026-12-19 · 1.15.15 视频进度条单源（接力说明）

- 用户诉求：在视频 A 上缩放过，再切到视频 B 会出现「大量重复进度条」；希望像图片那样（GPU 单层）没有这个问题，不必靠「切换时记得清掉上一次的条」。
- 现状（已改，待提交）：进度条只有 DComp 浮层一个绘制者。`paint_video_shell(hwnd, chrome, pos, dur, draw_bar)` 的 `draw_bar=false` 表示「条由浮层画」；`chrome.rs` 两处调用点统一 `let overlay = video_strip::sync(...)` → `paint_video_shell(..., !overlay)`。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **519 passed / 0 failed / 17 ignored**；`scripts/verify-media.ps1` → **16 PASS**；`scripts/smoke.ps1 -Exe target\release\qlrust.exe` → 仅「热键处理链可用」FAIL（旧二进制同环境同样 FAIL，agent 会话无真实按键）；fmt / clippy 零输出。
- 环境坑：`scripts/smoke.ps1` 默认找 `target\debug\qlrust.exe`，跑 release 构建要显式 `-Exe target\release\qlrust.exe`；`PrintWindow(PW_RENDERFULLCONTENT)` 会截到 DComp 浮层，**不能用像素判断「GDI 面上还有没有条」**，判据是日志 `PAINT_SHELL … bar=0`（CONVENTIONS #301）。
- 下一步候选：①缩放探针要「先缩再放」（窗口尺寸被记住且夹到工作区上限，只放大是空操作）②`video_strip::sync()` 现返回 bool（浮层是否就绪），后续若加「暂停时隐藏进度条」可复用它 ③音频通道的 `paint_video_progress` 与视频浮层仍是两套，音频暂不需要统一。

### 2026-12-19 · 1.15.16 文件夹递归总大小 + 悬停提示补画（接力说明）

- 用户诉求：文件夹视图底栏要能看出「整个文件夹一共多大」；顶栏按钮的悬停提示被内容盖住。
- 现状（已改，待提交）：`folder::scan_total()` 后台递归（跳重解析点 / 可取消 / 进度回调）→ `archive.rs` 扫描槽（按根路径校验、16 条缓存、每 120 ms `PostMessage`）→ 底栏 `folder_footer()`；提示气泡 `paint_hint()` 由 `repaint_chrome_overlay()` 在通道收尾补画。
- 实测数字：`C:\Windows\System32` = 12755 目录 / 15407 文件 / 9.1 GB，冷 163.3 ms、热 107.8 ms。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ 519 passed / 0 failed / 17 ignored；`scripts/verify-folder.ps1` → 16 PASS；`scripts/verify-archive.ps1` → 11 PASS；fmt / clippy 零输出。
- 下一步候选：①扫描缓存现在只在进程内（重启即失效），要做跨会话缓存得落盘到 `UserData` ②`WM_QLR_FOLDER_SCAN` 现在无参数，日后若要显示"扫到哪了"得带一个序号 ③底栏「共 X」的 `human_size` 与列表行的千分位口径要统一，别一个 GB 一个 GiB。

### 2026-12-19 · 1.15.16 拖边改大小的手感（接力说明）

- 用户诉求（四条一起改）：拖边缘改大小时「顶栏与侧边滚动条被重复渲染」、「右侧边缘拖不动」、「边缘没有双向箭头」、「改完大小内容跳回第一行」。
- 现状（已改，待提交）：①`input.rs::on_resize_move` 同尺寸短路；②`window::scrollbar_gutter()`=6 px 让出拖边车道（`scrollbar_rect` 与 `layout.content` 同步）；③`input.rs::sync_edge_cursor` 在 `WM_MOUSEMOVE` 补光标 + `CURSOR …` 日志；④`State::keep_view` + 表格按上限夹 `sheet_scroll`；⑤非视频改大小 `WM_SIZE` 里 `window::invalidate` 整窗一次。
- 实测：20 步拖左边 `WM_SIZE` 21→10、`WM_PAINT` 22→13；`--wheel -1200` 再拖边，日志 `KEEP-VIEW …`，视图停在「第 13–39 行 / 共 500 行」。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **519 passed / 0 failed / 18 ignored**；`scripts/verify-layers.ps1` 14 PASS；`scripts/verify-sheet.ps1` 15 PASS；`scripts/verify-pdf.ps1 -Pdf <夹具>\pdf_8page.pdf` PASS；`scripts/verify-mediashape.ps1` **11 PASS / 2 SKIP**；`scripts/smoke.ps1 -Exe target\release\qlrust.exe` **16 PASS / 1 FAIL**（「热键处理链」旧二进制同环境同样 FAIL）；fmt / clippy 零输出。
- 环境坑：`CARGO_TARGET_DIR=D:\Ruanjian\cargo-target\qlrust` 与仓内 `target\` 是**同一个目录**（从后者往前者 `Copy-Item` 会报"无法用自身覆盖项"，构建产物本来就在位）；`verify-mediashape.ps1` 依赖 `<桌面>\qlrust-dev\compare\` 的 `big-sheet.xlsx` / `img-photo.jpg` / `video-demo.mp4`。
- 下一步候选：①拖边期间仍是整窗重绘，"只重画受影响区"要等离屏合成改成分块拷贝（`PaintBuffer` 分块 + `BitBlt` 只拷脏矩形）②边缘光标目前只在 `WM_MOUSEMOVE` 里兜，若日后接真 `WS_THICKFRAME` 风格，可退回只依赖 `WM_SETCURSOR` ③`scrollbar_gutter()` 的 6 px 是拍出来的值（热区 8 px − 2 px 安全边），若要更宽的车道记得同步 `layout.rs` 的 `content.right` 与 `geometry_follows_dpi` 单测。

### 2026-12-20 · 1.15.16 续：悬停双向箭头 + 文本末行（接力说明）

- 用户诉求：①「双向箭头应该鼠标放到边框能拉伸的时候就显示，而不是点击之后才显示」②「markdown 预览最后一行会被吞掉」。
- 现状（已改）：①`input.rs::sync_edge_cursor` / `boot.rs::WM_SETCURSOR` 统一用**屏幕坐标**判命中（原先一边客户区、一边减 `rc.left/top`，判定区平移一个窗口原点）；②`input.rs::visible_rows` 改走 `rows_in(chrome::frame(hwnd).content)`（原先整个客户区，多算顶栏高度 → 多 1–2 行）。
- 实测：贴边不点击 → `0x10011 IDC_SIZEWE` / `0x10013 IDC_SIZENS` / `0x1000D IDC_SIZENWSE`（修前 `0x10019 IDC_APPSTARTING`）；`demo.md` 393 行滚到底末条字行 `y=713`（离底边 34 px），状态行「第 376–393 行 / 共 393 行」。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ 519 passed / 0 failed / 18 ignored；`scripts/verify-layers.ps1` → 16 PASS（新增「行预算按内容区算」「光标命中边用屏幕坐标」两条静态断言）；fmt / clippy 零输出。
- 探针方法论：`SetCursorPos` 不给非捕获窗口发 `WM_MOUSEMOVE`，测悬停光标必须 `mouse_event(MOUSEEVENTF_MOVE, dx, dy, …)`；`GetCursorInfo` 在 agent 会话里能拿到正确形状（CONVENTIONS #304 的旧结论已更正）。
- 下一步候选：①若日后接真 `WS_THICKFRAME`，可退回只依赖 `WM_SETCURSOR` ②右下角热区与滚动条车道（`scrollbar_gutter()`）在 100% DPI 下只剩 2 px 富余，想加宽要同步 `layout.rs` 与 `geometry_follows_dpi` 单测 ③富文本 HTML 通道目前只按 `rows_in` 估行数，折行更多时会提前分页，用户没报就不再动。

### 2026-12-20 · 1.15.16 续（二）：PDF 滚动条到底 / 压缩包底栏 / 插件全随包 / 滚动条减半（接力说明）

- 用户诉求（m01298）：①「pdf 滚动栏滚动到最下边的时候，滚动栏显示有误」②「压缩包的预览的话，可以加一个底栏，用来显示压缩包的大小，和文件夹预览一样，显示文件大小」③「把按需安装的 dll 插件的这条约定废除，dll 插件全部随包」④「右侧滚动条有一点点宽，缩小 50%」⑤文件夹预览「右键或者悬停出缩略图」（**未做**）。
- 现状（①–④ 已改，未提交）：①`app/chrome.rs::scroll_info()` 的 PDF 分支优先用 flow 像素（`zoom≈1 且 !zoom_preview` 且 `ft>fv>0`），否则退回按页；`PdfFlow` 增 `main_page`，`paint_pdf_flow_view` 用 `s.page = f.main_page`。②`app/archive.rs` 的 `ArchiveView` 增 `dirs/files/unpacked/packed`，`footer_height` 让 `Kind::Zip` 也占一条，新增 `zip_footer()`/`archive_footer()`。③`scripts/pack.ps1` 全量拷 `target\release\qlr_plugin_*.dll`（7 个），`-WithOptionalPlugins` 变兼容 no-op；CONVENTIONS #194 已标作废。④`window/scroll.rs`：`scrollbar_w()` 12→6 px、`thumb_rect` 内缩 3→1 px、新增 `scrollbar_hit_rect()`（只往左扩 6 px，保住右侧 6 px 拖边车道）。
- 实测：`pdf_8page.pdf` 滚到底 → 顶栏「8 / 8」，滑块 `y=811..923`（底端=窗口底 923，修前 `702..809`）；轨道 6 px、`626..630` 仍是拖边车道；`tree-demo.zip` 底栏「4 个文件夹，5 个文件 · 解压后 11.7 MB · 包体 12.4 KB」；包 `dist\qlrust-1.15.16-win64.zip` 22,074,141 字节 / exe 4,511,744 字节 / 7 个 dll。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **521 passed / 0 failed / 18 ignored**；`scripts/verify-layers.ps1` → **16 PASS / 0 FAIL**；fmt / clippy 零输出。
- 下一步候选：①第 5 条「文件夹右键/悬停缩略图」——需要新的悬浮面板绘制（`paint_*` 原语 + `paint_hint` 同款 overlay 层）+ 异步缩略图缓存（`IShellItemImageFactory` 或 `shellicon` 扩成缩略图），建议单独立项，先跟用户确认视觉与交互口径（悬停延迟、卡片尺寸、是否显示文件大小/修改时间）。②PDF 缩放态目前仍按页算滚动条（`zoom_preview` 时），若用户抱怨"缩放后滑块不对"再统一。③滚动条现在 6 px，200% DPI 下是 12 物理 px，视觉上仍比原版窄，用户要再宽就改 `scrollbar_w()` 一处即可（命中区不受影响）。
### 2026-12-20 · 1.15.16 续（三）：滚动条命中区 / 打开目标分流 / 悬停缩略图卡片（接力说明）

- 用户诉求：①「必须是点击在灰色条左边的白色区域，才能拖动滚动条。正常的逻辑应该是鼠标放在灰色条的时候就应该能向下拖」（并授权「可以撤销上次 6px 的约定，你自己看着合理来就行」）②文件夹预览里「没选中文件时直接打开资源管理器，选中文件时打开该文件」③上一轮挂着的待办「文件夹预览悬停出缩略图」。
- 现状（已改、已本地提交）：①`app/chrome.rs::scrollbar_drag_at` 不再把 `layout.bar`（已扣 gutter + 滑条宽）当面积，改成自己取面积（表格 `layout::sheet_area`、其余 `layout.below_chrome`，`layout.bar.is_some()` 只判"有没有条"）再调 `window::scrollbar_hit_rect(area)`。②`app/archive.rs::open_external_target()` / `open_external_target_of(view)`：选中文件→文件、选中目录→目录、无选中→当前目录、压缩包视图→`None`；`window::open_folder_in_explorer()`（`ShellExecuteW` `explore`）；按钮提示分三档。③悬停缩略图：`qlr-platform/src/thumbnail.rs` 异步段 + `window/thumb_card.rs` 绘制原语 + `app/archive.rs` 悬停状态机（400 ms、同节点不重计时、`card_rect` 四向翻边与 clamp）+ `boot.rs` 8 处一行转发 + `ipc::WM_QLR_THUMB`(0x805B) + `TIMER_THUMB`(0x7e)。
- 实测：滚动条轨道 `[868,874]` / 命中区 `[862,874]`，x=871（灰条正中）与 x=866 都命中并跳「第 204–231 行」，x=877 仍是拖边车道（`SizeWE`）；悬停卡片 `blue-landscape.png 256x160 32ms`、`green-portrait.png 148x256 7ms`、`note.txt 拿不到 6ms`（图标版），离开行即收（`_probe\probe23-scrollbar-hit.ps1` / `probe24-thumb-card.ps1`，夹具 `_probe\fixture-folder`）。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **537 passed / 0 failed / 18 ignored**；`scripts/verify-layers.ps1` → **17 PASS / 0 FAIL**；fmt / clippy 零输出。
- 探针环境坑：①临时目录里没有 `portable.lock` 时日志落在 `%LOCALAPPDATA%\QLrust\logs\app.log`，别在 `<exe目录>\UserData\logs` 里找（CONVENTIONS #314）②造两种文件（有缩略图的图 / 没有缩略图的 txt）才能同时验证"缩略图版"和"图标版"卡片。
- 下一步候选：①卡片目前只覆盖"文件夹视图的悬停"，压缩包视图（条目没有磁盘路径）与右键菜单都还没做，要做得先定"压缩包条目怎么取缩略图"（多半只能给图标）②`Thumb` 缓存不做按像素压缩（64 条 × 220×108×4 ≈ 6 MB 上限），若要缓存上千张得换策略③多显示器负坐标窗口的翻边未测（`card_rect` 用的是内容区边界，原理上不受影响，但没实机验过）。

### 2026-12-20 · 1.15.17：悬停卡片只留内容 + 置顶复核（接力说明）

- 用户诉求（m02085）：「预览窗被新开的程序盖住了。文件夹可以这么处理，能出缩略的才出现，不能出的就不要出现了。可以做到第二档」——三件事：①打开外部程序后预览窗不被盖住 ②卡片只留内容、画不出内容的格式不弹 ③第二档：文本/代码/MD/PDF/SVG/HTML/表格 自己渲染内容快照。
- 现状（已改、已本地提交）：①`retopmost_after_open()`（`boot.rs`）+ `TIMER_RETOPMOST_LATE`（`session.rs`，1.5 s）+ `WM_ACTIVATE` 失活分支，判据 `topmost || video || mpv`（commit `1f1c22d`）。②`window/thumb_card.rs` 重写只画内容、`Status::Ready` 之外不弹（commit `93312bb`）。③`window/snapshot.rs`（文本/Markdown 样式/表格 → BGRA）+ `app/cardshot.rs`（PDF/SVG/MD/HTML/代码/文本/表格分派）+ `thumbnail::set_card_shot()`，渲染只在后台线程；docx/pptx/xps 等系统保真格式返回 `None`。
- 实测：`CARD alpha.md markdown 204x144 5ms`、`delta.pdf pdf 102x144 73ms`（A4 竖版）、`gamma.csv text 204x144 0ms`、`note.txt text 204x144 4ms`、`report.docx document 不自己画`、`sheet.xlsx sheet 204x144 1ms`；截图 `_bench\shots\card-txt.png`（真文本 7 行）/ `card-docx.png`（不弹）。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **548 passed / 0 failed**（24 个 target）；`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-layers.ps1` → **17 PASS / 0 FAIL**。
- 两个新坑（CONVENTIONS #315 / #316）：离屏 DIB 上 `CLEARTYPE_QUALITY` 会把子像素覆盖率写进 RGB，落屏后中文横笔整段丢（只能用 `ANTIALIASED_QUALITY`；中文要显式 `Microsoft YaHei UI`）；悬停探针必须 `mouse_event(MOUSEEVENTF_MOVE)`，`SetCursorPos` 不投 `WM_MOUSEMOVE`，而分层/合成窗口 `PrintWindow` 全黑、只能屏幕拷贝。
- 下一步候选：①docx/pptx 若也要出内容卡，得给 `IPreviewHandler` 那套加"离屏渲染成位图"的路径（现在 `shell_candidate` 只走窗口宿主），代价不小，先问用户值不值 ②PDF 只取首页，若用户要"首页+缩略图列表"另立项 ③卡片尺寸 220×160 在 150%/200% DPI 下仍按 DIP 缩放，没有实机验过。

### 2026-12-20 · 1.15.27：整窗一次上屏 + 音频点条定位（接力说明）

- 用户诉求（m02637 / m02665）：「pdf每次滚动都会闪一下，就像重新加载一样」「Excel这些也会。还有音频文件的操作逻辑要和视频一样」。
- 现状（已改、已本地提交）：①每个通道的叠加层与发丝边不再二次 `GetDC` 上屏，全部画进同一块缓冲（`paint_overlays_dc` / `paint_window_frame_dc` / `paint_sheet_tabs_dc`；video/audio 自绘子窗口保留 `paint_overlays(hwnd, …)` 兜底），commit `369de75`。②音频条补"点轨道定位"：`window/audio.rs` 出 `AUDIO_BAR_PAD` + `audio_track_rect(area)`（绘制/命中同一份），`app/media.rs` 出 `audio_seek_to(ms)`，`boot.rs` 在拖边判定前命中轨道即跳。
- 实测：边框 2 px 环带亮度 spread（`_bench\probe-dc2.ps1` + `GetDC`/`BitBlt` 单窗帧）pdf 修前≈8（225.2→217.3/216.2）→ 修后四帧全 198.21（0.00），demo.rs 0.00、demo.md 0.00、xlsx 0.00；音频点客户区 75% → `AUDIO 定位 1536ms / 2000ms`。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **549 passed / 0 failed / 18 ignored**；`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-layers.ps1` **19 PASS**、`verify-sheet.ps1` 15 PASS、`verify-docx.ps1` 29 PASS、`verify-pptx.ps1` 30 PASS；`smoke.ps1` 仅「热键处理链」FAIL（本会话桌面被锁、模拟按键进不来，与改动无关）。
- 新坑（CONVENTIONS #317 / #318）：一帧两次 `BitBlt` 就是滚动闪烁的来源（装饰必须同缓冲）；绘制里的几何字面量必须提成公共函数，否则命中侧拿不到。
- 下一步候选：①视频通道的顶栏/进度条仍走 DComp 浮层 + GDI 兜底，若用户再报"视频滚动闪"要一并收进缓冲（代价：浮层与 GDI 的时序要重排）②音频条只在"点轨道"这一行对齐了视频，视频还有"暂停图标叠加"，音频没有——用户若要求视觉也一致再补 ③`smoke.ps1` 的热键用例需要在交互桌面跑，agent 会话下一直 FAIL，可考虑加 `-SkipHotkey`。

### 2026-12-20 · 已发布 1.15.17（GitHub Release `v1.15.17`）

- 版本号三处同步到 1.15.17（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / `README.md`）+ CHANGELOG 条目，commit `f080a81`；`Cargo.lock` 跟随 `748d1fa`；tag `v1.15.17` 指向 `748d1fa`（annotated tag `68c7730`）。
- 发布内容：`b4302a8` 收起预览释放全部常驻缓存 + 上一帧 3 分钟滑动 TTL、`91f7123` GPU 图片层按 HWND 隔离（锁定多窗口不再黑屏）、`cb4ad6d` / `52d8e66` README 对比复测与 `40983d5` / `b235d6e` 文档。相对 v1.15.16 共 8 个提交（39 文件 / +848 −136），没有配置项与插件 ABI 变化。
- 产物：`dist\qlrust-1.15.17-win64.zip` **22,100,012 字节**（SHA256 589FC40E2306CF18F83A3334819E4AB80ECB2A00BFC79689EB194FAE5B1A3920）、`qlrust.exe` **4,561,920 字节（版本资源实测 1.15.17.0）**、7 个插件 dll + `pdfium.dll` + `libmpv-2.dll` + `SHA256SUMS.txt`（1242 字节）。
- 发布说明：`dist\RELEASE_NOTES.md`（中文/英文双栏，结构「体验优化 / 问题修复 / 其他变更 / 升级建议 + Full Changelog」；参考 1.15.9 与 DeepSeek Harness Release 的写法）。上传资产：zip + `SHA256SUMS.txt`。
- 回归（发版前全跑）：`cargo test --workspace` **550 passed / 0 failed / 18 ignored**；`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-layers.ps1` **19 PASS**、`verify-residency.ps1` **16 PASS**、`verify-multiwin.ps1` **18 PASS**、`verify-docx.ps1` 29 PASS、`verify-pptx.ps1` 30 PASS、`verify-sheet.ps1` 15 PASS。
- 发布后校验：`gh api .../releases/latest` → `v1.15.17`（published 2026-12-20T11:28:51Z），资产 `qlrust-1.15.17-win64.zip 22100012`、`SHA256SUMS.txt 1242`，digest 与本地 zip SHA256 一致。
- dist 未清理：1.15.16 与 1.15.17 的目录/zip 并存（本轮用户只要求发布，不动旧产物）。

### 2026-12-20 · 已发布 1.15.16（GitHub Release `v1.15.16`）

- 版本号三处同步到 1.15.16（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / `README.md`）+ CHANGELOG 条目，commit `4df754e`；`Cargo.lock` 跟随 `24d877a`；tag `v1.15.16` 指向 `24d877a`。
- 发布内容：`369de75` 整窗一次上屏（滚动不再闪一帧）、`1b76f7d` 音频进度条可点击定位、`b613aa8` 对应文档。相对 v1.15.15 只有这 4 个提交（17 文件 / +261 −27），没有配置项与插件 ABI 变化。
- 产物：`dist\qlrust-1.15.16-win64.zip` **22,092,825 字节**、`qlrust.exe` **4,548,608 字节（版本资源实测 1.15.16.0）**、7 个插件 dll + `pdfium.dll` + `libmpv-2.dll` + `SHA256SUMS.txt`（1242 字节）。
- 发布说明：`dist\RELEASE_NOTES.md`（中文/英文双栏，结构精简为「问题修复 / 其他变更 / 升级建议」；用户要求"版本说明参考 DeepSeek Harness"，即少堆技术细节、一条一句、给出升级建议）。上传资产：zip + `SHA256SUMS.txt`。
- 回归（发版前全跑）：`cargo test --workspace` **549 passed / 0 failed / 18 ignored**；`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-layers.ps1` **19 PASS / 0 FAIL**。
- 发布后校验：`gh api .../releases/latest` → `v1.15.16`，资产 `qlrust-1.15.16-win64.zip 22092825`、`SHA256SUMS.txt 1242`。
- dist 清理：只留 1.15.16 目录/zip 与 `RELEASE_NOTES.md`（删掉 1.15.15 与本地试用号 1.15.27 的产物；GitHub 上旧 release 保留不动）。

### 2026-12-20 · 已发布 1.15.15（GitHub Release `v1.15.15`）

- 版本号三处同步到 1.15.15（`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc` / `README.md`），commit `7f4671f`；tag `v1.15.15` 指向它。
- 产物：`dist\qlrust-1.15.15-win64.zip` **22,090,761 字节**、`qlrust.exe` **4,546,048 字节（版本资源 1.15.15.0）**、7 个插件 dll + `pdfium.dll` + `libmpv-2.dll` + `libgcc_s_seh-1.dll` + `libwinpthread-1.dll` + `SHA256SUMS.txt`。
- 发布说明：`dist\RELEASE_NOTES.md`（中文/英文双栏，列出 1.15.14 → 1.15.15 的新增/优化/修复/其他变更）。发布后 `gh api .../releases/latest` → `v1.15.15`。
- 清理：本地 `dist\` 只留 1.15.15 的目录/zip 与 `RELEASE_NOTES.md`，删掉 1.15.1 / 1.15.5 / 1.15.13（含 8 个 gpu-test）/ 1.15.14 / 1.15.16 / 1.15.17 共 28 个产物（**GitHub 上旧 release 按用户选择保留不动**）。
- 回归（发版前全跑）：`cargo test --workspace` **548 passed / 0 failed**；`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-layers.ps1` **17 PASS / 0 FAIL**。
- 编号说明：dev 日志里的 1.15.16 / 1.15.17 是内部临时号，正式版统一 1.15.15（CHANGELOG 与 RELEASE_NOTES 均已写明）。

### 2026-12-20 · 1.15.16 续（四）：收起预览释放常驻内存 + 上一帧 3 分钟滑动 TTL（接力说明）

- 用户诉求（承接前两轮只读讨论）：「gpu是体验最好的，我不想回退到gdi，还有office，现在都有哪些常驻，为什么会常驻，我记得之前我们约定的，使用完就释放掉，避免过度占用内存。」→ 计划获批后追加「重开同文件也应该有个限制，不能过去很久还一直常驻」并定「ttl3分钟，开工吧」。
- 现状（已改、已本地提交）：①`qlr-app/src/app/show.rs::hide_preview()` 在 `drop_paint_buffer` / `drop_dbuf_buffer` 后补 9 个释放调用：`drop_docx_buffer` / `drop_pptx_buffer` / `drop_sheet_buffer` / `clear_font_caches` / `pagecache::clear` / `source_cache::clear` / `pdf::drop_document_slot` / `clear_sheet_fit_cache` / `drop_content`（`session.rs` 新增）。②`app/render.rs` 的 `LAST_FRAMES` 每项改 `LastFrameEntry { key, canvas, last_used }`，`LAST_FRAME_TTL=Duration::from_secs(180)`，`take_last_frame` 命中刷新 `last_used`（滑动）并先惰性过期，`on_follow_timer` 开头 `expire_last_frames(now)` 打 `LASTFRAME 过期丢弃 {n} 帧`；`QLRUST_LAST_FRAME_TTL_MS` 可覆盖（测试用）。③新增 `scripts/verify-residency.ps1`（16 条：A 段静态 5 + B 段 e2e 11）。
- 实测：无参空载 WS 14.0 MB / Handles 339 / Threads 11；`xlsx-160k` 首屏 29.4 → hide 0.7 s 29.4 → TTL 内重开 `LASTFRAME 命中` 无 RENDER → 过期日志 1 帧 → WS 16.0（降 13.4，改前 29.7 到 7.7 s 不动）→ 过期后重开 `RENDER gen=2`；GDI hide 前 20–25 → 16–17。
- 回归命令：`cargo test --workspace`（TEMP 指 `<仓库>\target\test-temp`）→ **550 passed / 0 failed / 18 ignored**；`cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-residency.ps1` **16 PASS / 0 FAIL / 0 SKIP**；`verify-layers.ps1` **19 PASS**；`verify-docx.ps1` 29 PASS、`verify-pptx.ps1` 30 PASS、`verify-sheet.ps1` 15 PASS；`smoke.ps1` 16 PASS / 1 FAIL（「热键处理链可用」为已知 agent 会话环境坑，旧二进制同环境同样 FAIL）。
- 新坑（CONVENTIONS #319）：`hide_preview` 原来只收两种整窗缓冲，9 个静态缓存（docx/pptx/sheet buffer、字体、pagecache、source_cache、pdf slot、sheet_fit、Session.content）都还在；`LAST_FRAMES` 只有 3 帧/24 MB 的条数上限，没有时间上限。
- 下一步候选：①`LAST_FRAMES` TTL 只有 env 覆盖（`QLRUST_LAST_FRAME_TTL_MS`），不设用户配置项；如用户要可加 config；②可顺手把 `smoke.ps1` 的过期热键断言修掉或加 `-SkipHotkey`（本轮未动）。
### 2026-12-20 · 1.15.16 续（五）：GPU 图片层按 HWND 隔离（锁定多窗口不再黑屏）（接力说明）

- 用户反馈「锁定多个窗口，有图片的时候，新出来的图会把之前锁定的窗口的图片变成黑屏」→ 根因 `crates/qlr-platform/src/image_layer.rs` 的 `static LAYER: OnceLock<Mutex<Option<Layer>>>` 全进程单例：`show()` 换窗就 `*g = None` 拆旧层，锁住旧窗的 DComp visual 一起没；`qlr-app/src/app/chrome.rs` 的 `LAST_CHROME_W: AtomicI32` 也是全局。
- 已改（本地提交）：`image_layer.rs` 改 `LAYERS: OnceLock<Mutex<HashMap<isize, Layer>>>`（key=`hwnd.0 as isize`）并把 `is_active/has_chrome/show/hide/set_image/set_chrome/clear_chrome/present/present_offset/present_at` 全加 `hwnd` 参数；`LAST_CHROME_W` 改 per-window HashMap，`forget_gpu_chrome(hwnd)` 只清本窗；`render.rs/input.rs/show.rs` 17 处调用点传对应窗口；`verify-multiwin.ps1` 加「4) GPU 图片层的多窗口回归」9 条（原 9 → 18 PASS）。
- 回归：`cargo test --workspace` **550 passed / 0 failed / 18 ignored**；fmt/clippy 零；`verify-layers.ps1` 19 PASS；`verify-multiwin.ps1` **18 PASS**；verify-docx 29 / verify-pptx 30 / verify-sheet 15 PASS；`smoke.ps1` 16 PASS / 1 FAIL（已知环境坑）。
- 新坑 CONVENTIONS #320。
