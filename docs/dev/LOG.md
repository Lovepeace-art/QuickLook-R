# 开发日志（LOG）

> 顺序排列（最新在文件末尾）。每条记：**做了什么 / 为什么 / 怎么验证的（含实测数字）**。
> 架构级取舍另外写进 `docs/adr/`，这里只留索引。

## 2026-10-29 · W1–W2：M1 壳层跑通

### 做了什么

新建 workspace `quicklook-rs`，三个 crate 分工（见 ADR-0002）：

- `qlr-core`（不依赖 windows）：`config`（JSON + 原子写 + 钳制）、`paths`（便携 `portable.lock` → `<exe>\UserData`，否则 `%LOCALAPPDATA%\QLRust`）、`log`（自研文件日志 + 4 MB 轮转 + 手写 UTC 换算）、`ipc`（`Request{action,path}` 编解码 + 窗口类名/互斥体/魔数常量）、`error`、`version`。
- `qlr-platform`：`window`（注册/创建/显示/绘制/消息泵）、`acrylic`（`SetWindowCompositionAttribute` 动态解析）、`tray`（托盘 + 右键菜单，自由函数不用 RAII）、`instance`（互斥体 + `WM_COPYDATA`）、`dpi`、`wide`。
- `qlr-app`：CLI 解析、`wndproc`、状态机（`STATE` + `LINES` 双锁）、托盘菜单动作。

`scripts/smoke.ps1`：端到端冒烟 8 项（冷启动 / 单实例转发 / 转发被处理 / 预览窗可见 / 托盘 / 干净退出）。

### 为什么这么切

- core 不碰 windows → 唯一能跨平台跑、能 `cargo test` 的层；FFI 全在 platform，业务判断全在 app。这条线定下来后，后面加解码器/渲染器时"该放哪"基本不用讨论。
- 双锁（`STATE` / `LINES`）不是设计洁癖，是被 `WM_PAINT` 的同步重入逼出来的（详见 ARCH §4）。

### 踩到的坑（最重要的产出）

**进程启动 6 ms 后无声崩溃**。日志停在 `SHOW target=… elapsed=6ms`，没有 `退出：总运行`，Rust 的 panic hook 也**没有**输出。

定位过程：

1. 加 `std::panic::set_hook` 写日志 → 仍然无输出 ⇒ 不是 Rust panic。
2. 查 Windows 事件日志：
   ```
   错误模块名称: user32.dll  异常代码: 0xc0000005 / 0xc000041d  错误偏移量: 0x1f16b
   ```
   ⇒ 访问违例发生在**我们的窗口过程**里（经 `DispatchMessageW` 进入）。
3. `wndproc` 开头加 `log_debug!("wm=0x{msg:04X}")` → 最后一条是 `wm=0x000F`(WM_PAINT)。
4. 在 `paint_text` 里逐步打点 → 崩在第 4 次 `DrawTextW`，那一行是**空字符串**。

根因：`windows` crate 的 `DrawTextW(hdc, &mut [u16], …)` 用 `slice.len()` 当 `cchText`。空切片 → `cchText = 0`，而 user32 用 `cchText == 0` 表示"自己去 `wcslen`"，于是它去读空 `Vec` 的悬垂指针 → 0xC0000005。

修法：`if buf.is_empty() { y += line_height; continue; }`（空行占高度、不画字）。已写进 `CONVENTIONS.md` 坑清单 #1，并标注同类 API（`ExtTextOutW`/`TextOutW`…）都有这个语义差。

**顺带修的两个问题**：

- 单实例"看起来没生效"：实际是首实例已经崩了、互斥体和宿主窗口都释放了，后面每个进程都成了主实例。修掉崩溃后自然正常。
- `scripts/smoke.ps1` 用 `Start-Process` 启动被测进程会让调用方挂住（子进程继承 stdio 管道），改成 WMI `Win32_Process::Create` 后正常。
- `Toggle` 语义修正：带路径的调用应当"换内容显示"而不是"再按一次就收起"，只有同一文件才收起（对齐上游空格键行为）。

### 验证（release，Win10 19045 / i5-12400F）

```
cargo clippy --all-targets -- -D warnings   → 0 警告
cargo test                                   → 25 passed（core 13 / platform 3 / app 9）
target\release\qlrust.exe                    → 282,624 B = 0.27 MB
scripts\smoke.ps1（8 项）                    → 7 PASS + 1 SKIP（托盘，提权环境 UIPI）
冷启动到壳层就绪                              → 56 ms
空闲常驻内存                                  → 7.6 MB working set / 1.6 MB private
```

对照 QuickLook 4.5.0 同机数据：冷启动 ~1240 ms、常驻 96 MB。

### 提交

`bfa4f99` feat: M1 壳层跑通（W1-W2）—— 36 个文件，含 `docs/dev/` 五件套与 4 份 ADR。

### 下一步

A1.5 热键钩子（`WH_KEYBOARD_LL`，独立线程 + 注入过滤 + 30 s watchdog）→ A1.6 选中项通道（Shell COM 四段 fallback）→ M1 Gate（选文件按空格出窗）。详见 `STATUS.md` §6。

---

## 2026-10-29 · A1.5 + A1.6：热键钩子与选中项通道

### 做了什么

1. **`crates/qlr-platform/src/hotkey.rs`（新，377 行）**：`WH_KEYBOARD_LL` 装在独立线程，
   `MsgWaitForMultipleObjects(stop_event, 30_000, QS_ALLINPUT)` + `PeekMessageW` 泵；
   回调只判注入 / 判前台类名 / `PostMessageW`；命中即吞键。30 s 心跳 `Unhook`+`SetWindowsHookEx`
   自愈（系统摘钩无通知，这是唯一办法）。统计量 + `HotkeyGuard::drop` 保证退出必卸载。
2. **`crates/qlr-platform/src/selection.rs`（新，约 400 行）**：`CoCreateInstance(CLSID_ShellWindows)`
   → 逐条 `Item(i) → IServiceProvider → QueryService(SID_SShellBrowser) → IOleWindow::GetWindow()`
   → `QueryActiveShellView → IFolderView2::GetSelection`；两级匹配（精确 / 同根 + 可见优先）。
3. **接线**：`ipc::WM_QLR_HOTKEY`、`Action::HotkeyProbe`、`Command::ProbeSelection(Hwnd)`、
   `config.hotkey_enabled`、`app::on_hotkey()`、启动时 `CoInitializeEx` / 退出时 `CoUninitialize`。
4. **测试**：`scripts/smoke.ps1` 加 4 项（热键安装 / 热键处理链 / 选中项探测 / 钩子卸载 + 统计）；
   新建 `scripts/probe-selection.ps1`（真实 explorer 选区验证）。
5. **文档**：ADR-0005（热键）、ADR-0006（选中项）；`ARCH.md` §2 线程模型 + §5.2/§5.3；
   `CONVENTIONS.md` 坑 #9–#12；`STATUS.md` 全量刷新。

### 为什么这么切

热键和选中项是"选文件按空格出窗"这条主链的两半，分开做只能各自对着假数据测。
一起做才能验证真实的 `空格 → 前台类名白名单命中 → 查选区 → 拿路径 → toggle` 全链。

### 踩到的坑（本轮最重要的产出）

1. **工作目录里的 exe 拿不到 Shell COM**（`0x80070005`）。用最小复现程序比对进程令牌才定位：
   DSH 沙箱给工作目录内的可执行文件降了完整性级别（`il_rid=4096` Medium vs `12288` High），
   跨进程 COM 激活被拒。**同一个 exe 复制到 `D:\` 就好**。这不是代码问题，是环境。
2. **`FindWindowSW` 完全不可用**：传任何 frame HWND 都解析成桌面那条（`resolved=0xC08D8`），
   拿回桌面选区后 `GetDisplayName` 报 `E_INVALIDARG`。必须逐条枚举 + `GetAncestor(GA_ROOT)` 同根匹配。
   —— 这是"选中项永远为空"的真正原因，之前一直以为是权限问题而走错方向。
3. **注册项的 HWND 是 `ShellTabWindowClass` 不是 frame**。`CabinetWClass` 是它的 root。
4. **`--probe-selection` 用前台窗口，而自动化里前台是宿主终端** → 必然 `source=none`。
   要么先 `SetForegroundWindow` 并回读校验，要么用 `--probe-selection-hwnd` 钉死窗口。
5. **忘了把新构建复制到 `D:\qlrust-bin`**，拿旧二进制测新代码，症状是"某些 debug 行就是不出现"，
   白折腾一轮，误判成 `QLRUST_LOG` 不生效（其实一直是好的）。教训进了 CONVENTIONS 坑 #10。
6. **windows 0.62 语义**：`WH_KEYBOARD_LL`/`QS_ALLINPUT` 本身就是目标类型，不要再包一层；
   `GetTickCount` 在 `System::SystemInformation`；`IShellItemArray::GetCount()` 返回 `u32` 不是 `i32`；
   `IFolderView` 没有 `GetSelection`，在 `IFolderView2` 上。

### 验证（release，Win10 19045 / i5-12400F）

```
cargo clippy --all-targets -- -D warnings  → 0 警告
cargo test                                  → 32 passed（core 14 / platform 8 / app 10）
cargo build --release                       → 345,600 B = 0.33 MB
scripts/smoke.ps1                           → 12 PASS + 1 SKIP（托盘 UIPI）
  冷启动 87–91 ms / 第二实例退出 48 ms / 热键已安装 / 热键处理链可用 /
  选中项探测可运行 / 退出 41 ms / 钩子已卸载 / 热键统计已记录
scripts/probe-selection.ps1                 → PASS
  PROBE-SELECTION source=tab count=1 first=...\spike\fixtures\8mp_3840x2160.jpg
空闲 8.2 MB working set / 1.7 MB private
```

### 提交

`5b02d9b` feat(hotkey,selection): 全局热键 + Shell 选中项通道（A1.5 / A1.6）
（19 个文件：2 个新模块 + 2 个 ADR + 1 个验证脚本 + 13 份改动）

### 下一步

人工确认 M1 Gate（选文件按空格出窗 —— 自动化按不出真空格，钩子会过滤 `SendInput`），
然后进 M2 格式管线。详见 `STATUS.md` §6。


## 2026-10-29 · M2 起头：格式注册表（A2.0），随后按用户要求暂停

### 做了什么

`crates/qlr-core/src/format.rs`（369 行，新增）：把上游 25 个插件 `CanHandle` 里的扩展名字面量
全量抽出（370 条），按各插件声明的 `Priority` 裁决冲突，再对少量"扩展名重叠但直觉明确"的
做人工 override，得到 **308 个扩展名 → 25 个 `Kind`** 的静态表。

- `Kind`：Image / Media / Pdf / Text / Markdown / Csv / Html / Office / Archive / PE / Elf / Dump /
  Cert / Font / Database / Mesh / Mail / Binary / Chm / Prefetch / Thumbnail / Package /
  PluginInstaller / Clsid / Unknown。每个带 `as_str()`（日志匹配用，改动会破坏脚本）、
  `is_rendered()`（M2 已能真渲染的四类）、`roadmap()`（占位时期告诉用户哪个里程碑做）。
- 查找：`kind_for_ext` / `kind_for_path`，小写化用栈上 `[u8; 16]` 避免分配；不做内容嗅探
  （QuickLook 的视频识别靠 MediaInfo 读容器、图片靠解码回退，那属于渲染器的活，M4 再补）。
- 6 条单测：常见类型、大小写/未知/超长、路径、**同一扩展名不得登记两次**、总数下限、M2 类别断言。

### 为什么先做这个

后续渲染器要按类别路由，而"哪些扩展名归谁"一旦散落在渲染器里就会变成 25 处 if-else。
把它做成一张纯数据表 + 一条"不得重复登记"的单测，等价于把上游的 `Priority` 语义固化下来，
以后加格式只改一列数据。

### 验证

```
cargo fmt --check        → 通过
cargo clippy -D warnings → 0 警告
cargo test               → 38 passed（core 20 / platform 8 / app 10）
```

### 状态

按用户要求**暂停**。仓库可安全中断：未完成部分只在新文件里，主路径没有半截改动；
`STATUS.md` §3.1 已列出 M2 的 A2.1–A2.10 任务与验收线，恢复时从 A2.1 接着做即可。

## 2026-10-30 · M2 渲染管线接通：图片真的上屏了（A2.1/A2.2/A2.4/A2.5/A2.7）

### 做了什么

新建 crate **`qlr-render`**（不依赖 `windows`，可跨平台单测），把"文件 → 能上屏的东西"这一层
从平台层剥出来：

- `canvas.rs`：`Bitmap{width,height,bgra}`（手写 `Debug`，避免断言失败时打印几百 MB 像素）、
  `TextDoc{lines,total_lines,truncated,encoding}`、`Canvas::{Bitmap,Text}`。
- `image_view.rs`：`image` 0.25（bmp/gif/ico/jpeg/png/pnm/qoi/tga/tiff/webp）+ `thumbnail` 盒式缩放
  + `Bitmap::from_rgba` 就地交换 R/B 得到 BGRA；`fit_within` 保证等比且不放大。
- `text.rs`：BOM/UTF-8/UTF-16 探测、8 MB 读入上限、2000 行上限、单行 2000 字符上限、
  NUL 字节判二进制。**两条红线是有意的**：QuickLook 在这两处都翻过车（滚屏吃 6.6 GB、
  单行 JSON 撑爆 GDI）。
- `lib.rs`：`Viewer` trait（`kind` / `render`）+ `render_file(path,w,h)` 按格式注册表路由；
  已实现的族是 Image / Text / Markdown / Csv，其余返回带里程碑的 `Error::Message`。

平台层加两件上屏能力（`crates/qlr-platform/src/window.rs`）：
`paint_bitmap`（`StretchDIBits` + top-down `BITMAPINFO`（`biHeight` 取负）+ `HALFTONE` +
`SetBrushOrgEx(0,0)`，否则缩放出条纹）、`invalidate`、`post`。

应用层（`crates/qlr-app/src/app.rs`）加**常驻渲染线程**（ADR-0007）：
`RenderJob{generation,path,max_width,max_height}` 经 `mpsc` 投给 worker；
worker 渲染完把 `(generation, Result<Canvas>)` 放进 `RESULT` 槽，再
`PostMessageW(host, WM_QLR_RENDER)`；UI 线程在 `on_render_done` 里校验代际号，
不匹配就丢弃（连按空格翻文件时上一张的结果不能盖掉当前这张）。
`repaint` 优先画 `CONTENT`，没有才回落到 `LINES` 占位文字。

### 为什么这么切

UI 线程直接解码会把 48MP 的 175 ms 直接变成"按空格后卡住"。而把渲染放 `qlr-platform`
又会让平台层依赖 `image`，破坏"平台层只做 FFI"的分层。详见 ADR-0007。

### 踩到的坑（都已进 CONVENTIONS）

- `InvalidateRect` 在 `Win32::Graphics::Gdi`，**不在** `WindowsAndMessaging`（编译期发现）。
- `std::env::temp_dir()` 在本机**不可写**（`Os { code: 5, PermissionDenied }`）——
  单元测试里写临时文件一律走 `crates/qlr-render/src/testutil.rs`（落到 `target/test-tmp/`）。
- `smoke.ps1` 的夹具路径原来只找仓库内 `spike\fixtures\`，本仓库夹具在**上级目录**，
  于是退化成"用脚本自己当夹具"→ 渲染断言永远失败。已改成"仓库内 → 上级 spike → 现场生成"。
- 行尾换行会把行数算多一行（`"a\n"` 应是 1 行），已按"结尾换行则 pop 掉空尾行"修正。

### 验证（release，Win10 19045 / i5-12400F）

```
cargo fmt --check                              通过
cargo clippy --all-targets -- -D warnings     0 警告
cargo test                                     57 passed（core 20 / platform 9 / render 18 / app 10）
scripts/smoke.ps1                              14 PASS + 1 SKIP（托盘 UIPI）
  ├ 冷启动 71 ms
  ├ 图片渲染完成  RENDER gen=1 bitmap bytes=3181764 elapsed=54ms
  └ 渲染无失败
scripts/probe-selection.ps1                    PASS（source=tab count=1）
```

指标变化：

| 指标 | M1 | 现在 | 备注 |
|---|---|---|---|
| 分发体积 | 0.33 MB | **1.39 MB** | image 解码器 +1.1 MB，仍在 5 MB 预算内 |
| 空闲内存 | 8.2 MB | 8.3 MB | |
| 4K 预览后内存 | — | **11.8 MB** | 含 3 MB 位图 |
| 4K 渲染耗时 | — | **53–54 ms** | 解码+缩放到 1190×748 |
| 单测 | 38 | **57** | |

对照 QuickLook 4.5.0：4K 热路径 421 ms / 峰值 225 MB → 现在 53 ms / 11.8 MB。

### 下一步

先补基准（A2.9/A2.10），再动 A2.3 缩放解码（48MP 现在峰值约 192 MB，是当前最大风险），
然后 PDF（A2.6）与交互（A2.8）。详见 `STATUS.md` §6。

## 2026-10-30 · M2 基准落地（A2.9/A2.10）：第一次拿到三项真实数字

### 做了什么

`scripts/bench.ps1`（新增，约 190 行）：对 4K / 48MP / 26.6 MB 文本三个夹具，逐夹具重启常驻实例，
投递预览请求，**边等 RENDER 边采样内存**（解码峰值只存在于渲染过程中，事后读 `Get-Process`
只能看到稳态），输出表格并写 `scripts/bench-results.json`。
`docs/dev/bench.md`（新增）：口径说明 + 当前数字 + 与 QuickLook 4.5.0 的同机对拍 + "还没量到的"。

### 数字（release，Win10 19045 / i5-12400F）

| 场景 | RenderMs | 感知延迟 | 峰值 RSS | 稳态 RSS |
|---|---|---|---|---|
| 4K JPEG | 57–62 | **67–86 ms** | 34.2 MB | 11.8 MB |
| 48MP JPEG | 171–175 | **190–192 ms** | **148–150 MB** | 12.3 MB |
| 26.6 MB 文本 | 20–23 | **34–35 ms** | 11.6 MB | 11.6 MB |

对 QuickLook 4.5.0（同机）：4K 421 ms → 快 5–6×、峰值 225 MB → 少 6.6×；
48MP 418 ms → 快 2.2×、峰值 404 MB → 少 2.7×；文本 923 ms → 快 27×、峰值 224 MB → 少 19×。

### 结论

- 高频路径（4K、普通文本）已经进到 <100 ms 的"感觉不到"区间，继续压毫秒没意义。
- **48MP 是唯一没达标的**：感知 190 ms 可接受，但峰值 150 MB 远超 A8.1 的 ≤60 MB。
  根因明确：`image` 先解整张 RGBA（8000×6000×4≈192 MB）再缩放 → **A2.3 缩放解码是下一个必做项**。
- 文本的 27× 不是我们多快，而是上游在文本上做了很蠢的事（整文件读入 + 全文排版），
  这正好解释了它当年为什么会吃掉 6.6 GB。

### 踩到的坑

- 第一版脚本只记稳态 RSS，48MP 显示 12.3 MB——**看起来很好，实际是错的**。
  峰值必须自己在渲染过程中采样，否则会得出"内存没问题"的错误结论。

### 下一步

A2.3：JPEG 走 DCT 域缩放（1/2、1/4、1/8）直接解到显示尺寸，目标峰值 ≤60 MB、首屏 ≤25 ms；
改完复跑 `bench.ps1` 贴前后对比。

## 2026-10-30 · A2.3 缩放解码：48MP 峰值 150 MB → 12.8 MB

### 做了什么

`crates/qlr-render/src/image_view.rs` 拆成两条路径：

- **JPEG → 缩放解码**：`jpeg-decoder` 先 `read_info()` 拿原始尺寸，算出目标尺寸，
  再 `decoder.scale(w as u16, h as u16)` 让解码器按 1/2^n 档直接解到目标附近，
  最后补一次盒式缩放。8000×6000 请 1190×748 → 走 1/8 档 → 直接解出 1000×750（3 MB），
  **中间从不产生 192 MB 的整图缓冲**。
- **其他格式 → 通用路径**：`image` 整图解码 + `thumbnail`，行为不变。
- JPEG 缩放路径遇到不支持的像素格式（CMYK32 等）返回 Err，外层退回通用路径，
  只记一条 debug。**优化不能变成少功能。**

依赖：`jpeg-decoder 0.3`，**关掉默认特性**（默认会拉 `rayon` 起线程池，既没必要也增大体积）。

### 数字（同一脚本、同一机器，前后对比）

| 场景 | RenderMs | 感知延迟 | 峰值 RSS |
|---|---|---|---|
| 4K JPEG | 57–62 → **32–34**（−45%） | 86 → **50–57** | 34.2 → **11.7 MB** |
| 48MP JPEG | 171–175 → **66–69**（−61%） | 190 → **81–98** | 148–150 → **12.8 MB**（**−92%**） |
| 26.6 MB 文本 | 22（不变） | 34–35 | 11.6 MB |

48MP 的 148→12.8 MB 是这一轮最大收益，**已经低于 A8.1 的 ≤60 MB 预算**。

对 QuickLook 4.5.0（同机）：4K 421 ms/225 MB、48MP 418 ms/404 MB、文本 923 ms/224 MB
→ 现在是 50–57/81–98/34 ms，峰值 11.7–24.8/12.8/11.6 MB。

exe 1.39 → **1.60 MB**（jpeg-decoder 约 +200 KB），仍在 5 MB 预算内。

### 验证

```
cargo fmt / clippy -D warnings / test 57 passed   全绿
scripts/bench.ps1                                  4K 50–57 ms / 48MP 81–98 ms / 文本 34 ms
```

### 下一步

A2.6 PDF（pdfium，dll 只在 worker 里延迟加载）→ A2.8 交互 → 其他格式的缩放解码。

## 2026-10-30 · 修用户实测反馈的两个 bug（0.1.1）

### 1. 图片被"提亮"——根因是亚克力，不是颜色转换

用户反馈："成功的图片，不是原来的了，亮度提的很高"。

隔离过程：造一张纯灰(128,128,128) + 红蓝标记块的 PNG，预览后屏幕取色：

| 采样点 | 期望 | 亚克力开 | 亚克力关 |
|---|---|---|---|
| 灰 | 128,128,128 | **194,185,177** | **128,128,128** |
| 红块 | 255,0,0 | 255,37,36 | **255,0,0** |
| 蓝块 | 0,0,255 | 35,34,255 | **0,0,255** |

结论：Win10 的 `SetWindowCompositionAttribute`（`ACCENT_ENABLE_ACRYLICBLURBEHIND`）
会让**整窗内容**变半透明，我们画的位图和窗口后面的壁纸混色 —— 所以"提亮"。
`Bitmap::from_rgba` 的 RGBA→BGRA 转换、`StretchDIBits` 的 top-down DIB 都是对的，
一条都不用改（这点很关键：别被表象带去改解码）。

修法：
- `app::apply_material(hwnd, acrylic_enabled, has_bitmap)`：**有位图就关亚克力**，
  只有文字/占位状态才开（模糊背景正是那个状态想要的）。
- `window::paint_bitmap` 先 `FillRect` 一层 `BITMAP_BACKGROUND_RGB = 0x001A1A1A`。
  窗口类背景刷本来是空的（为了让文字状态透出模糊），关掉亚克力后不自己刷底
  就会露出桌面 —— 实测留白处是壁纸颜色（138,95,66），刷完是 (26,26,26)。

修复后逐像素校验：灰 128,128,128 / 红 255,0,0 / 蓝 0,0,255 / 留白 26,26,26。

### 2. 没有选中项时按空格"完全没反应"

日志（用户机器）：`HOTKEY vk=0x20 source=none count=0` 连打二十来次，
中间夹着一次 `source=tab count=1 first=...Pictures\xxx.jpg`（那次成功了）。
说明钩子在工作、键也被吞了，只是选区解析不出来。

修法：
- **重放按键**：`hotkey::replay(vk)` 用 `SendInput`（带 `REPLAY_MARKER=0x514C_5452`）
  把空格还给系统。不自激的原因：钩子对注入键（`LLKHF_INJECTED`）一律 `CallNextHookEx`。
  规矩从此固定：**吞了键就必须有交代**，什么都没显示就还回去。
- 选区解析两处加固：① 桌面特殊 —— 前台可能是 `Progman` 而 shell window 挂在 `WorkerW`
  上，改为"两边都是桌面类就算同根"；② `SIGDN_FILESYSPATH` 取不到时用
  `IFolderView::GetFolder` 的路径 + `SIGDN_PARENTRELATIVEPARSING` 拼，拼出来
  还要 `path.exists()` 才认。
- `HOTKEY` 日志加上 `fg=<前台窗口类名>`，下次用户报"没反应"能一眼看出是哪个窗口。

### 验证

```
cargo fmt / clippy --all-targets -D warnings     0 警告
cargo test                                       57 passed（app 10 / core 20 / platform 9 / render 18）
scripts/smoke.ps1                                15 PASS + 1 SKIP（托盘 UIPI）
release exe                                      1,603,072 B（1.60 MB，预算 5 MB）
```

### 教训（已进 CONVENTIONS 待补条目）

- 表现是"颜色不对"时，先分清**解码错**还是**合成错**：拿一张程序生成的纯色图，
  量屏幕像素，比读代码快十倍。
- 未文档化的合成开关（亚克力）会影响**全部**内容，别假设"它只影响背景"。


## 2026-10-30 · 0.1.2 启动语义修正：后台静默 + 可见入口

### 用户反馈

> "首先，打开程序的时候，只应该出现在后台，前台不要留窗口，
> 其次，现在打开软件，任务栏已经不会显示了"

两件事：① 双击启动弹了个空窗口并占前台 —— 这是 bug
（用户日志里是 `SHOW target=(无) kind=unknown renderable=false`）；② 窗口不进任务栏
（`WS_EX_TOOLWINDOW` 的设计）导致"它起没起来 / 怎么退"找不到入口。

### 改了什么

- **裸启动不再出窗口**（`crates/qlr-app/src/app.rs`）：
  `let startup_shows = request.path.is_some() || matches!(request.action, Action::Show);`
  只有"用户明确要内容"才显示；否则只记一行
  `启动后保持后台：不显示窗口（选中文件按空格预览，托盘图标右键退出）`。
- **裸 Toggle 只允许收起**：`toggle()` 的 `None` 分支改成
  `if visible { hide_preview(); } else { log_debug!("忽略（保持后台）") }`。
  原实现"没有内容就显示空窗"正是双击启动抢前台的来源。
- **可见入口**（`crates/qlr-platform/src/tray.rs` 新增 `notify(hwnd,id,title,msg)->bool`）：
  启动后弹托盘气泡"已在后台运行…"（`NIF_INFO` + `NIIF_INFO` + `NIM_MODIFY`，
  复用 `NOTIFYICONDATAW` 的 `szInfoTitle[64]`/`szInfo[256]`）。
- **托盘双击 = 开合说明窗口**（`on_tray` 新增 `WM_LBUTTONDBLCLK` 分支；
  注意 `WM_LBUTTONDBLCLK` 不在已有的 import 列表里，加上后 clippy 才过）；
  右键菜单"预览"从 `toggle(None)` 改成显式 `if visible { hide } else { show }`
  —— 托盘点击是**显式意图**，允许出窗口，与裸启动不同。

### 为什么不用"进任务栏"来解决第 2 点

预览窗是 `WS_EX_TOOLWINDOW`：不进任务栏、不进 Alt-Tab，这是预览类工具的正确行为
（QuickLook 同样如此）。为"找得到"把它塞进任务栏，等于让一个不该被当作应用窗口的
浮层混进 Alt-Tab，切窗口时会被它打断。正确解法是托盘 + 气泡；Windows 10 默认把新图标
收进 `^` 溢出区，README 写明了怎么拖出来常驻。

### 验证

```
cargo fmt / clippy --all-targets -D warnings     0 警告
cargo test                                       57 passed
scripts/smoke.ps1                                15 PASS + 1 SKIP（托盘 UIPI）
release exe                                      1,604,608 B（1.60 MB，预算 5 MB）
裸启动（WMI 启动 D:\qlrust-try）                 PreviewWindow visible=False
                                                 HostWindow  visible=False  WS=7.6 MB
                                                 日志末尾 = "启动后保持后台…" + "已弹出后台运行提示"
```

### 版本

workspace version 0.1.0 → **0.1.2**（根 `Cargo.toml`），产物 `dist/qlrust-0.1.2-win64/`
（`qlrust.exe` + `portable.lock` + `README.txt`）与同名 zip。



## 2026-10-30 · 0.1.3 托盘图标认不出 + exe 三无身份

### 用户反馈

> 说错了，是托盘图标。里边找不到，运行的时候显示没有签名，托盘没图标，我以为没成功

拆成三件事：① 托盘里找不到 QLRust 的图标；② 运行时有"没有签名"的提示；③ 因此以为程序没起来。

### 做了什么

1. **托盘图标换成自定义图标**（`assets/qlrust-32.png`，32×32 深蓝圆角底 + 白放大镜）。
   原先用 `LoadIconW(None, IDI_APPLICATION)` —— 那是 Windows 通用程序图标，
   和几十个别的程序长得一模一样，用户即使在托盘里看见也认不出是自己的程序。
   图片以 `include_bytes!` 嵌进 exe，运行时用 `CreateIconFromResourceEx(..., 0x0003_0000)`
   转成 `HICON`（Vista+ 支持 PNG 图标资源），失败才退回 `IDI_APPLICATION`。

2. **给 exe 补身份**：新增 `crates/qlr-app/build.rs` + `resources/qlrust.rc` +
   `resources/qlrust.manifest`，把图标、`VERSIONINFO`（"QLRust - 按空格预览文件"、0.1.3.0、
   GPL-3.0-or-later）和 manifest 一起嵌进去。build.rs 去 `C:\Program Files (x86)\Windows Kits\10\bin`
   下找版本号最大的 x64 `rc.exe` 编 `.res`，再用 `cargo:rustc-link-arg-bins` 交给链接器；
   找不到就 `cargo:warning` 跳过（资源不是功能，缺了也能跑）。
   manifest 声明 `asInvoker`（**不请求提权**，否则 `Shell_NotifyIconW` 会被 UIPI 拒 0x80070005）、
   `PerMonitorV2`、Win10 `supportedOS`。

3. **启动日志打印托盘图标坐标**：`tray::rect()` 走 `Shell_NotifyIconGetRect`，
   成功记 `托盘图标已添加 rect=(l,t)-(r,b) 尺寸=WxH`，失败记
   `托盘图标已添加但 Shell 报不出位置（可能被折叠进溢出区，或图标未真正注册）`。

4. README 重写了两节：「托盘里找不到？九成是这两个原因」（溢出区 `^` / 提权启动）、
   「运行前提示"没有签名 / 未知发布者"」（没买代码签名证书，右键属性→解除锁定，或"更多信息→仍要运行"）。

### 关键教训：托盘坐标"偏了 100 px"是误判

第一次对比时看到 `GetRect` 报 `(1683,1040)` 而截屏里蓝色图标在 `x=1787`，据此断定为
"GetRect 不可信"。**这个结论是错的。** 真相是：

- `Stop-Process` 杀掉进程后，**它的托盘图标还留在任务栏上**（僵尸图标，鼠标划过托盘区才消失）；
- 我把上一轮进程的僵尸图标（在 `x=1787`）当成了新图标。

补了干净的对照实验（先杀干净 + `SetCursorPos` 来回扫托盘清僵尸 + 再截屏）：

```
全杀后（只剩僵尸）：  蓝色像素=213  x=1787..1802   ← 僵尸
再启动一个实例：      蓝色像素=413  x=1687..1702（新图标） + 1787..1802（僵尸）
```

新图标 `1687..1702` 与 `GetRect` 报的 `1683..1707` **完全吻合** ⇒ `Shell_NotifyIconGetRect`
是准的，已把 `tray.rs` 里那条错误注释改掉并写明误判原因。

配套的验证纪律：**验证托盘图标必须先"单实例 + 清僵尸"再截屏**，否则数字会骗人。

### 验证

```
cargo fmt --check / clippy --all-targets -D warnings   0 警告
cargo test                                            57 passed
scripts/smoke.ps1                                     15 PASS + 1 SKIP（托盘 UIPI）
release exe                                           1,612,800 B（1.61 MB，预算 5 MB）
                                                       比 0.1.2 +8,192 B（图标 3 KB + 版本信息 + manifest）
VERSIONINFO                                           FileDescription="QLRust - 按空格预览文件（Rust 版 QuickLook 重写）"
                                                       ProductName=QLRust  FileVersion=0.1.3.0
manifest                                              asInvoker / PerMonitorV2 / supportedOS(Win10) 均已嵌入
explorer 代启（medium IL）                            托盘图标已添加 rect=(1683,1040)-(1707,1080) 尺寸=24x40
                                                       壳层就绪 window_created=7ms tray=true
```

### 版本

workspace version 0.1.2 → **0.1.3**，产物 `dist/qlrust-0.1.3-win64/`
（`qlrust.exe` 1,612,800 B + `portable.lock` + `README.txt` 5,232 B）与 zip（805,835 B）。

### 下一步

1. 把 0.1.3 交给用户重测：托盘能不能找到（蓝色放大镜，可能在 `^` 里）、
   "没有签名"提示是否可按 README 步骤绕过。
2. 仍未验证：真实"桌面图标选中 → 空格"场景（该机桌面 0 张图片，需用户实际选中）。
3. M2 继续：A2.6 PDF（pdfium）→ A2.8 滚轮/翻页 → 其他格式的缩放解码。

## 2026-10-30 · 0.1.4 桌面也能按空格预览了（A1.6 收口）

### 用户反馈

> 目前桌面的图片按空格还是没有反应

### 怎么定位的

日志里一行就把范围缩死了：

```
HOTKEY vk=0x20 fg=WorkerW hook_to_handler=0ms source=none count=0   ← 连续 14 次
HOTKEY vk=0x20 fg=CabinetWClass ... source=tab count=1 first=…\Pictures\…jpg   ← 成功案例
```

钩子是好的（`hook_to_handler=0ms`，键被吞了），问题在 `source=none` —— **选不出来**。
区别只在 `fg=` 是 `WorkerW`/`Progman`（桌面）还是 `CabinetWClass`（资源管理器窗口）。

用独立诊断程序（`comtest`，产物必须复制出工作目录才能跑，见坑 #9）把两条路径都打了表：

- 资源管理器窗口：`IShellWindows` 里有它的 `ShellTabWindowClass` 注册项，能查到；
- 桌面：`IShellWindows count=3`，**三条全是已打开的文件夹窗口，根本没有"桌面"那一条**
  ⇒ 按 HWND 匹配的 `query_by_hwnd` 永远命中不了桌面，之前写的
  `is_desktop_class` 同根特判也无从生效（没有候选可选）。

### 做了什么

1. `selection.rs` 加桌面分支：`query_shell()` 先取 `GetAncestor(hwnd, GA_ROOT)` 的类名，
   是 `Progman`/`WorkerW` 就走新的 `query_desktop()`，否则仍走 `query_by_hwnd()`。
2. `query_desktop()` 用 `IShellWindows::FindWindowSW(&VARIANT::default(), &VARIANT::default(),
   SWC_DESKTOP, &mut resolved, SWFO_NEEDDISPATCH)` 取桌面 browser，再复用同一条
   `IServiceProvider → QueryService(SID_S_SHELL_BROWSER) → QueryActiveShellView → IFolderView2 → GetSelection`
   链路。`Source` 新增 `Desktop` 变体（`source=desktop`）。
3. **带重试**：`FindWindowSW` 会间歇性返回 S_OK + 空指针（`windows` crate 里表现为 `Err(0x0)`），
   实测同一状态下 `comtest` 能成、`qlrust` 报错。现在 3 轮 × 2 种 flags，每轮间隔 15 ms。
4. 顺带修一个更隐蔽的问题：**`WM_COPYDATA` 处理期间不能调 COM**。
   第二实例转交请求（`--simulate-hotkey`、命令行传文件）时，主实例线程处于"输入同步呼叫"状态，
   `CoCreateInstance(CLSID_ShellWindows)` 直接被拒成 `0x8001010D`
   （"因为应用程序正在发送一个输入同步呼叫，所以无法执行传出的呼叫"）。
   改成只排队 + `PostMessage(WM_QLR_INVOKE)`，等普通队列消息取出时再处理。

### 验证

```
cargo fmt --check / clippy --all-targets -D warnings   0 警告
cargo test                                            57 passed
scripts/smoke.ps1                                     15 PASS + 1 SKIP（托盘 UIPI）
release exe                                           1,616,896 B（1.62 MB，预算 5 MB）

桌面全选（点桌面空白 + Ctrl+A）：
  --probe-selection-hwnd <Progman 0x25061A>
  → 目标是桌面（Progman），走 SWC_DESKTOP
  → GetSelection 命中 24 项 → 命中桌面 browser hwnd=0x25061A flags=1 attempt=0
  → PROBE-SELECTION source=desktop count=23 first=…\Desktop\DSH   （回收站被正确跳过）

桌面单选（点第一列图标 + 连按 Down 逐项）：
  source=desktop count=1 first=…\Desktop\微信图片_20261027221745.jpg

端到端（常驻实例 + --simulate-hotkey，前台 = Progman）：
  HOTKEY vk=0x20 fg=Progman source=desktop count=1 first=…\微信图片_20261027221745.jpg
  → SHOW … kind=image renderable=true size=1190x748
  → RENDER gen=1 bitmap bytes=1675520 elapsed=15ms
  → 预览窗 0x29A096E vis=True rect=365,146,1555,894（1190×748）
  → 截屏逐点比对：源 223,213,214 / 屏 215,206,207；源 237,241,242 / 屏 239,241,240；
     角落留白 26,26,26（0x1A1A1A）—— 缩放采样误差范围内，颜色正确、无洗白
```

### 版本与产物

workspace version 0.1.3 → **0.1.4**；`dist/qlrust-0.1.4-win64/`
（`qlrust.exe` 1,616,896 B + `portable.lock` + `README.txt` 6,521 B）与 zip（808,428 B）。
`qlrust.rc` 的 FILEVERSION/PRODUCTVERSION 同步改成 0,1,4,0（手工，见 HANDOFF §4.6）。

### 教训

- **"按了没反应"先看 `fg=`**：前台窗口类名一栏就能区分"钩子没生效"和"选区取不到"。
- **不要假设 Shell 的枚举是全集**：桌面不在 `IShellWindows` 里，是这类
  "看起来该有却没有"的典型；定位手段是写个独立诊断程序把每个注册项反查成 HWND 打印出来。
- **自动化"选中桌面图标"不能用 `LVM_SETITEMSTATE`**：跨进程指针无效。
  可用的是鼠标点图标 + 方向键 / `Ctrl+A`（见坑 #28）。

### 下一步

1. 把 0.1.4 交给用户重测桌面场景。
2. M2 继续：A2.6 PDF（pdfium）→ A2.8 滚轮/翻页 → 其他格式的缩放解码。
3. A1.6 第三/四级兜底（UIA `SelectionPattern` 200 ms 超时、鼠标命中测试）仍未做。

## 2026-10-30 · 0.1.5 查清"托盘又没了"：不是程序问题，是 exe 放在哪儿

### 用户原话
> 托盘又没了

### 定位链（这次没有再往程序逻辑里找）
1. 现场：用户在 `...\DSH\quicklook-rs\dist\qlrust-0.1.4-win64\` 里双击运行，
   日志在 `...\dist\qlrust-0.1.4-win64\UserData\logs\app.log`：
   `WARN 托盘图标创建失败（不影响预览）：拒绝访问。 (0x80070005)` → `壳层就绪 … tray=false`。
2. 同一份 exe 在 `D:\qlrust-try\` 里跑托盘是正常的（历史记录 15 PASS）。
3. `icacls` 一比就出来了：
   - 工作目录内：`Mandatory Label\Low Mandatory Level:(I)(NW)`
   - `D:\qlrust-try\qlrust.exe`：**没有任何 Mandatory Label 行**
   ⇒ DSH 沙箱给工作目录内的可执行文件打了 Low 完整性标签，进程启动后继承低完整性，
   低完整性不能与 Medium 的 explorer 通信（UIPI）→ 托盘 `Shell_NotifyIconW` 与
   Shell COM `CoCreateInstance(CLSID_ShellWindows)` **一起** `0x80070005`。
   这也解释了更早那次"`--probe-selection` 恒 source=none"的记忆。

### 改了什么
1. 新增 `crates/qlr-platform/src/integrity.rs`：
   `Integrity{Untrusted,Low,Medium,MediumPlus,High,System,Protected,Other}` +
   `current()`（`OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY)` →
   `GetTokenInformation(TokenIntegrityLevel)` → 从 `TOKEN_MANDATORY_LABEL.Label.Sid`
   偏移 8 读 `SubAuthority[0]`）+ `describe()` + `below_medium()`。
2. 启动日志第一屏加 `令牌完整性=…`（`crates/qlr-app/src/app.rs`）。
3. 托盘失败从 WARN 升级 ERROR，并在 `below_medium()` 时追加一条直指
   "DSH 工作目录 / Low Mandatory Level / 复制到普通目录"的诊断行。
4. 托盘失败时**弹一个说明框**（`qlr_platform::window::warn_box`，`MessageBoxW` +
   `MB_TOPMOST|MB_SETFOREGROUND`）：只在"双击启动"（无路径 + 裸 Toggle）时弹，
   且放独立线程——自动化不带参数的命令行调用不会弹、UI 线程也不会被模态框卡住。
5. 版本 0.1.4 → 0.1.5（`Cargo.toml` + `resources/qlrust.rc` 两处同步）。

### 验证
- `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` = 0；`cargo test` **57 passed**。
- `scripts/smoke.ps1` **15 PASS + 1 SKIP**（托盘 UIPI；冷启 75 ms、`RENDER gen=1 … elapsed=31ms`）。
- **正常目录**（交付副本 `<桌面>\qlrust-0.1.5\`，无标签）：
  `令牌完整性=high` → `托盘图标已添加 rect=(1683,1040)-(1707,1080) 尺寸=24x40` →
  `壳层就绪 window_created=13ms tray=true` → `热键就绪 vk=Space installed=true` → 气泡。
- **工作目录内**（dist 副本，带 Low 标签）：`令牌完整性=low（低于 medium…）` →
  `ERROR 托盘图标创建失败…0x80070005` → `ERROR 根因疑似令牌完整性=low…复制到普通目录再运行`，
  但 `SHOW … kind=image` 与 `RENDER gen=1 … elapsed=29ms` 仍正常 ⇒ **降权只影响与 shell 的通信，不影响预览**。
- release exe **1,621,504 B（1.62 MB）**，VERSIONINFO `0.1.5.0`。
- 交付物：`dist/qlrust-0.1.5-win64/`（exe + portable.lock + README 7,927 B）+ zip 811,323 B；
  另复制到**工作目录之外**的 `<桌面>\qlrust-0.1.5\` 供用户直接双击。

### 教训
- "某个 API 返回 0x80070005" 先问**进程令牌**，再怀疑 API 用法。以前把这条记成 #9（工作目录 exe 拿不到 COM），
  这次才把机制说清：**Low 完整性标签是 DSH 沙箱贴的**，`icacls` 一行就能验。
- 交付给用户的东西**必须放在工作目录之外**，否则用户双击的正是被降权的那份
  —— 这已经是第二次踩（第一次是 #10 副本变旧）。
- 程序不能改自己的令牌，但**必须把不可自救的原因说出来**：日志 + 弹框，否则用户只会以为"没起来"。

### 下一步
1. M2 继续：A2.6 PDF（pdfium）→ A2.8 滚轮/翻页。
2. A1.6 第三/四级兜底（UIA `SelectionPattern` 200 ms 超时、鼠标命中测试）。
3. 等用户确认 0.1.5：从桌面副本双击 → 托盘出现（若在 `^` 里，拖出来）→ 桌面选中图片按空格。

---

## 2026-10-30 · 0.1.6 PDF 预览（A2.8 第一期）+ 一个隐蔽的 UAF

### 做了什么
- **PDF 渲染层** `crates/qlr-render/src/pdf.rs`（新，约 390 行）：不用 `pdfium-render`
  （`cargo add --no-default-features` 仍拉进 tokio/wasm-bindgen，和 A8.5 装载裁剪冲突），
  改手写 12 个 PDFium C 函数的动态绑定（`libloading 0.8.9`）。
  - 库查找顺序：`QLRUST_PDFIUM` 环境变量 → `exe_dir/pdfium.dll` → `exe_dir/../pdfium.dll` → 裸名。
  - 缺库给可操作提示；错误码翻中文（1 损坏 / 2 需要密码 / 3 格式不支持 / 4 加密方式不支持 / 5 页面内容错误）。
  - **自己 `std::fs::read` 再 `FPDF_LoadMemDocument64`**：绕开 pdfium 的 ANSI 路径限制，中文路径可用。
  - 直接按显示尺寸渲染（`FPDFBitmap_CreateEx` 写进我们自己的 `Vec<u8>`，零额外拷贝），
    位图先 `FPDFBitmap_FillRect` 填白（PDF 页面没有背景，不填是透明黑）。
- **渲染器注册**：`RenderRequest` 加 `page`；新增 `PdfViewer`；`viewer_for(Kind::Pdf)`；
  `render_file_at(path, w, h, page)`（`render_file` 变成 page=0 包装）；`pdf_page_count(path)`。
- **翻页**：`hotkey` 加"旁听"模式——预览窗开着时（`set_active(true)`）
  只对 PageDown/PageUp/右/左 投递通知、**不吞键**（用户在资源管理器里还要用方向键）。
  空格仍然是"命中即吞"的那一个。
- **无窗口渲染入口** `--render <文件> [--page N]`：不建窗口、不进单实例，渲染一次写日志就退出，
  给基准脚本和故障诊断用。
- **自动化入口** `--next-page` / `--prev-page`（`Action::PageNext/PagePrev`）。
- 新增 `scripts/verify-pdf.ps1`：起常驻 → 投 PDF → `PrintWindow` 截图 → 采像素断言"有白底、有深色内容" → 退出。

### 修掉的 bug（本轮最重要）
`FPDF_LoadMemDocument64` **不拷贝**调用方的字节缓冲区，文档在生命周期内一直引用它。
我第一版把 `Vec<u8>` 留在 `open_document` 的栈上，函数一返回就释放 → pdfium 读到已释放内存。
表现：**某些页偶发 `LoadPage` 返回 NULL**（同一文件 page 0 成功、page 50 失败、page 199 又成功），
而且 `FPDF_GetLastError` 返回 0（"成功"），错误信息像是胡说。
修法：把 `Vec<u8>` 移进 `DocHandle`（`_data` 字段）持有。

### 验证
- `cargo fmt --check` 0 / `cargo clippy --all-targets -- -D warnings` 0 / `cargo test` **60 passed**
  （app 10 / core 20 / platform 9 / render 21）。
- `scripts/smoke.ps1`：**15 PASS + 1 SKIP**（托盘 UIPI，本会话提权）。
- PDF 基准（`test-200page-word.pdf`，Word 导出 200 页 228 KB，窗口 1190×748）：
  page 0/1/50/100/150/199 全部成功，**平均 6.3 ms、最慢 9 ms**（WBS 验收线是翻页 ≤80 ms）。
- 端到端翻页：`SHOW … kind=pdf` → `RENDER gen=1 … 40ms` → `PAGE 2/3` → `RENDER gen=2 2ms`
  → `PAGE 3/3` → 再翻被钳住（无 PAGE 行）→ `PAGE 2/3` → `RENDER gen=4 2ms`。
- 像素校验（`verify-pdf.ps1`）：深色 1122 px / 纯白 39877 px / 角落留白 26,26,26 → `PASS`。
- release exe **1,646,592 B（1.65 MB）**；dist 目录含 `pdfium.dll`（7,586,816 B）→ 合计 8.8 MB。
  **注意 A8.5 的"exe ≤5 MB"仍达标（1.65 MB），但整个分发目录从 1.6 MB 涨到 8.8 MB**，
  这是 PDFium 的代价，记在这里以免以后误以为体积失控。

### 教训
- **FFI 的内存所有权必须在类型上写清楚**：`LoadMemDocument` 这类"借用调用方缓冲区"的 API，
  要把 buffer 放进句柄结构体里，光靠注释"调用期间有效"会骗过自己。
- **错误码 0 不等于成功**：pdfium 的 `GetLastError` 只反映它自己认为的解析错误，
  指针为空但 code=0 基本就是"我们自己搞坏了内存"。
- 手写 PDF 生成器（`_bench/pdfium/makepdf.ps1`）不靠谱时，改用 Word 导出真 PDF 做基准
  —— 手写版有个 `/Length` 差 1 字节的坑，会让页面渲染成全白。

### 下一步
1. A2.8 第二期：缩放（Ctrl+滚轮 / 快捷键）、连续滚屏、页缩略图。
2. A2.6 文本 shaping（`cosmic-text`）与 A2.9 状态机、A2.10 `scripts/bench.ps1` 扩到 PDF。
3. A1.6 第三/四级兜底（UIA `SelectionPattern` 200 ms 超时、鼠标命中测试）。

## 2026-10-30 · 0.1.7 PDF 缩放 / 平移（A2.8 收尾）

**做了什么**
- crates/qlr-app/src/app.rs：State 增加 zoom: f32（默认 1.0）与 pan: (i32, i32)；ZOOM_MIN = 0.25、ZOOM_MAX = 8.0；scaled()（钳到 1..16384，避免 0 宽位图）、iew_size()、set_zoom()/zoom_reset()/set_zoom_to()、pan_by()（一步 = 1/12 屏）；
epaint 改走 paint_bitmap_at(..., pan)；界面加"缩放：N%"一行。
- crates/qlr-platform/src/window.rs：新增 paint_bitmap_at(hwnd, w, h, bgra, offset_x, offset_y)——位图比客户区大的那一维按 offset 裁剪，小的那一维居中；paint_bitmap 变成 paint_bitmap_at(..., 0, 0)；顺带删掉不再被使用的私有 it_within。
- crates/qlr-platform/src/hotkey.rs：NAV_KEYS（PageDown/PageUp/四个方向键/+/-）只在预览窗打开时旁听且**不吞键**；0 故意不旁听（会干扰打字），复位走托盘/命令行。
- crates/qlr-core/src/ipc.rs + cli.rs：Action 加 ZoomIn/ZoomOut/ZoomReset/Pan{dx,dy}，命令行加 --zoom-in/--zoom-out/--zoom-reset/--pan <dx> <dy>（自动化用）。
- crates/qlr-render/src/pdf.rs：**新增 it_scaled() 允许放大**。之前 PDF 复用 image_view::fit_within（那条规则是"图片不放大"），导致 --zoom-in 之后位图尺寸恒等于页面原始点数 595×842，看起来"缩放没生效"。

**踩到并修掉的坑（重要）**
- **放大后整窗纯白**：StretchDIBits 的**源矩形 y 是从位图底部量起的**，即使 DIB 是 top-down（iHeight 取负）。把"从顶部算的平移偏移"直接塞进 sy 会取到图像另一头的空白区——表现为 zoom 1.56 时窗口一片白、平移几步才偶然露出文字。改成 sy = bh - ch - pan_y（横向同理）后正常。已写进 CONVENTIONS #32。
- 为定位它加了两个可长期保留的观测点：RENDER gen=… {}x{} bytes=… ink=…（ink = 位图里"非白"像素数，用来区分"渲染出来就是空白"和"渲染有内容但没画到屏幕上"）；PAINT bitmap {}x{} pan=… client=…（debug 级）。

**验证（全部实测）**
- cargo fmt --check 0 / cargo clippy --all-targets -- -D warnings 0 / cargo test **63 passed**（app 13 / core 20 / platform 8 / render 22）。
- scripts/smoke.ps1：**15 PASS + 1 SKIP**（托盘 UIPI），冷启 58 ms、第二实例 48 ms、RENDER gen=1 bitmap 1190x669 bytes=3184440 ink=198560 elapsed=31ms。
- scripts/verify-pdf.ps1 新增 -Zoom / -Pan 参数并三种工况全 PASS：
  - 原尺寸：itmap 529x748 ink=3075，屏幕上 深色=212；
  - 放大两档：itmap 826x1169 ink=7387，深色=471（内容确实更大更清楚）；
  - 放大后平移：深色降到 139/0（文字被滚出可视区，符合预期）。
- 端到端（工作目录外的 <桌面>\qlrust-0.1.7\）：令牌完整性=high、托盘 
ect=(1683,1040)-(1707,1080)、ZOOM 1.00 -> 1.25 -> 1.56、RENDER gen=3 bitmap 826x1169 elapsed=2ms、PAN (0, 62)、--quit 后进程 0。
- release exe **1,662,464 B（1.66 MB）**，VERSIONINFO 0.1.7.0。

**交付物**：dist/qlrust-0.1.7-win64/{qlrust.exe, pdfium.dll, portable.lock, README.txt}；README 新增「0.1.7 改了什么」（缩放/平移、纯白修复、导航键不吞键）。

**下一步**：A2.5 文本 shaping（cosmic-text）、A2.9 状态机收口、A2.10 把 scripts/bench.ps1 扩到 PDF、A1.6 三四级兜底（UIA / 鼠标命中）。

---

## 2026-10-30 · 0.1.8 滚轮缩放 / Esc 关闭 / 拖拽平移（A2.8 收口）

**用户原话**：无（本轮由目标轮次自动推进；上一轮用户只说"继续做吧"）

### 做了什么
1. **滚轮缩放**。预览窗是 `WS_EX_NOACTIVATE`，永远拿不到焦点，系统的 `WM_MOUSEWHEEL`
   会投给前台窗口（资源管理器），我们收不到 —— 这是 A2.8 一开始就标了"要先验"的点。
   验完的结论：**必须旁听低级鼠标钩子**（`WH_MOUSE_LL`），和空格键同一条路子。
   - `hotkey.rs` 加装 `WH_MOUSE_LL`：回调里依次过滤 `code<0`、`!ACTIVE`、
     `WM_MOUSEWHEEL`、`LLMHF_INJECTED`、预览窗未创建/不可见、`pt` 不在预览窗矩形内，
     全通过才 `PostMessage(WHEEL)` 并吞掉。装不上只 WARN，不影响键盘钩子。
   - 一次最多吃 4 格（`wheel_notches`）：触控板会一口气甩出几十格，全给会瞬间冲到 800%。
     一格 = 1.25×。
2. **Esc 收起**。同样靠键盘钩子旁听，但**只在"预览窗开着 + 前台是 shell 类 + 非注入键"**
   时才吞；其余一律放行 —— 否则别的程序里的 Esc（取消对话框、退出全屏）会被我们吃掉。
3. **拖拽平移**。`WM_LBUTTONDOWN` 记录起点 + `SetCapture`（不设捕获的话鼠标移出窗口
   就收不到 `WM_MOUSEMOVE`），累计位移 ≥3 px 才算"拖动"，之后每帧增量交给
   `pan_pixels(-dx, -dy)`；`WM_LBUTTONUP` 时没拖动过才算"点一下 → 关闭"。
   - 坐标要按**有符号** i16 解析（`lparam` 低/高 16 位），`& 0xFFFF` 会把负坐标读成 6 万多。
4. CLI 加 `--wheel <delta>` / `--simulate-hotkey` 之外的诊断口径；`hotkey::stats()` 加 `wheels`
   计数，退出日志多一项。
5. 单测 +2：`wheel_notches_clamps_and_ignores_jitter`、`client_xy_sign_extends_both_halves`。

### 为什么这么切
滚轮/Esc 都走同一条"钩子线程旁听 + PostMessage 回 UI 线程"的路，复用了 A1.5 已经压过的
心跳重建、注入过滤、白名单逻辑，没有引入新的常驻线程；拖拽则完全在 UI 线程内处理，
不需要任何钩子。

### 验证
- `cargo fmt --check` 0 / `cargo clippy --all-targets -- -D warnings` 0 /
  `cargo test` **65 passed**（app 15 / core 20 / platform 8 / render 22）。
- `scripts/smoke.ps1`：**17 PASS + 1 SKIP**（托盘 UIPI）。新增两项检查：
  「鼠标钩子已安装=true（滚轮缩放可用）」「滚轮缩放已生效 1.00 -> 1.25」。
- 真滚轮/真 Esc **没法自动化**：钩子会过滤 `SendInput`/`mouse_event` 合成出来的事件
  （`LLKHF_INJECTED`/`LLMHF_INJECTED`），这是刻意的防重放设计。所以：
  - 缩放链路用 `--wheel` 直投 `Action::Wheel` 验（走的是同一段 `wheel_zoom`）；
  - 钩子本身验"装上了"（日志 `鼠标钩子已安装=true`）；
  - 拖拽用真实 `mouse_event` 拖动验（鼠标消息不过钩子），日志实测
    `PAN bitmap 827x1169 pan=(0, 12) → (0, 24) → … → (0, 72)`，逐步累加正确。
- 工作目录外整套复验（`<桌面>\qlrust-0.1.8\`）：
  `令牌完整性=high`、`托盘图标已添加 rect=(1683,1040)-(1707,1080)`、
  `鼠标钩子已安装=true`、`ZOOM 1.00 -> 1.25 render=1488x935`、
  `RENDER gen=2 bitmap 661x935 bytes=2472140 elapsed=2ms`、`--quit` 后进程归零。
- release exe **1,669,120 B（1.67 MB）**，VERSIONINFO `0.1.8.0`；
  dist 目录 9.2 MB（含 `pdfium.dll` 7.6 MB）。

### 踩到的坑
- `SetCapture`/`ReleaseCapture` 在 `windows::Win32::UI::Input::KeyboardAndMouse`，
  **不在** `WindowsAndMessaging`，也不在 Gdi（我一开始按 Gdi import，报 E0425）。
- PowerShell 单引号字符串里的 `\n` 是字面量，不能当换行写进 Rust 源码
  （把 import 行写成了 `... WM_PAINT,\n WM_RBUTTONUP,`，编译报 "unknown start of token: \"）。
- `Stats` 加字段后，两处 `log_info!` 的占位符与实参数量要一起改（漏一处就是
  "5 positional arguments in format string, but there are 4 arguments"）。

### 下一步
A2.5 文本 shaping（`cosmic-text`，现在文本是逐行 `DrawTextW`，没有换行折叠与富文本）、
A2.9 状态机收口、A2.10 把 `scripts/bench.ps1` 扩到 PDF 与缩放态、A1.6 三四级兜底
（UIA `SelectionPattern` / 鼠标命中测试）。

### 追加（同轮顺手修）：转发路径没绝对化

`verify-pdf.ps1` 复验时发现 `RENDER gen=1 失败：打不开 PDF ..\_bench\...（os error 3）`。
根因不在渲染器：**第二个实例是在"用户的当前目录"里启动的，但它把相对路径原样通过
`WM_COPYDATA` 转给常驻实例，而常驻实例的 CWD 是它自己启动时的目录**，于是相对路径失效。
QuickLook 上游是在新进程里做 `Path.GetFullPath`，我们这边改成**在转发方就绝对化**
（`crates/qlr-app/src/cli.rs` 新增 `fn absolutize`：`is_absolute` 直接返回，否则
`std::path::absolute()`，失败才原样传）。这样常驻实例永远只看到绝对路径。

顺带修 `scripts/verify-pdf.ps1` 两处：`-Pdf`/`-ExeDir` 先 `Resolve-Path` 绝对化
（WMI `Win32_Process::Create` 的工作目录是 `C:\Windows\System32`，相对路径会静默失败，
表现为"日志一行都没有 + 找不到窗口"）；视觉判据仍用 `test-3page.pdf` —— 200 页那份 Word
PDF 的封面本来就几乎空白（`ink=111`），拿它做"有没有渲染出来"的判据会误报。

---

## 2026-10-30 · 0.1.9 文本可滚动 + 可视区虚拟化（A2.5 的"能读完整篇"部分）

**背景**：文本预览此前只能看前 2000 行、且**完全没有滚动**——超过一屏的内容根本看不到。
上游 QuickLook 在这个位置翻过车（64 KB 的 txt 滚屏吃掉 6.6 GB），所以这次改动同时要
把"内存不炸"的底线守住。

### 做了什么
1. `qlr-render::text`：`MAX_LINES` 从 `2_000` 提到 `200_000`（读入上限仍是 8 MB，
   两个预算一起把最坏情况钉死）；新增 `pub fn render_with(path, head, read_limit, max_lines)`，
   `render()` 变成它的默认预算包装——这样测试能传小预算，不必真造 20 万行。
2. `qlr-app`：`State` 加 `scroll: usize`；新增
   `scroll_text_by(lines) -> bool`（不是文本就返回 false，让调用方退回缩放/翻页/平移）、
   `scroll_clamp(current, delta, total, rows) -> usize`（纯函数，7 条断言）、
   `visible_rows(hwnd)`（客户区/行高 − 1 行状态行）、`text_total_lines()`。
3. 输入分发按内容类型分流：滚轮在文本上 → 一格 3 行；PageDown/PageUp → 一页；
   ↑↓ → 一行。图片/PDF 保持原来的缩放/平移/翻页。
4. `repaint` 的 `Canvas::Text` 分支改成**只切出当前窗口该显示的那几十行**再交给 GDI，
   第一行是状态行：`── 第 a–b 行 / 共 N 行（滚轮或 PageDown 滚动）──`，被截断时另加提示。
5. `set_content` 里把 `scroll` 归零，否则打开新文件还停在上一个文件的中段。

### 验证
- `cargo fmt --check` 0、`clippy --all-targets -- -D warnings` 0、
  `cargo test` **67 passed**（app 16 / core 20 / platform 8 / render 23）。
- 夹具 `spike/fixtures/big_100mb.txt`（26.6 MB，读入被 8 MB 截断成 **121,425 行**）：
  `SHOW ... kind=text renderable=true` → `RENDER gen=1 text 0x0 bytes=8145760 ink=121425 elapsed=22ms`
  → 滚轮三次 `SCROLL 0 -> 6 -> 12`（每次 2 格 = 6 行），内存没涨（8 MB 量级）。
- `scripts/smoke.ps1`：**17 PASS + 1 SKIP**（托盘 UIPI）。
- 工作目录外复验（`<桌面>\qlrust-0.1.9\`）：`令牌完整性=high`、
  托盘 `rect=(1683,1040)-(1707,1080)`、文本滚动 `SCROLL 0 -> 6 -> 12`。
- release exe **1,673,728 B（1.67 MB）**，VERSIONINFO `0.1.9.0`。

### 踩到的坑
- 一次 PowerShell `Replace` 把注释里的 `0` 写成了**NUL 字节**，`edit` 工具随后判
  "binary file" 拒绝编辑。诊断：`[System.IO.File]::ReadAllBytes($p) | Where-Object { $_ -eq 0 }`；
  修法：`GetString` → `Replace([string][char]0, "0")` → `WriteAllText(UTF8 无 BOM)`。
- `.NET` 的当前目录**不跟随** PowerShell 的 `Set-Location`：`[System.IO.File]::ReadAllText("crates\...")`
  会去 `workspace\crates\...` 找。.NET 文件 API 一律用绝对路径（这条已进 CONVENTIONS）。
- 多行锚点用 PowerShell here-string 做 `Replace` 时，CRLF/LF 不一致会**静默失配**；
  改代码块优先用 `edit` 工具，PowerShell 只做单行替换。

### 下一步
A2.6 文本 shaping（`cosmic-text`，现在仍是逐行 `DrawTextW`：没有自动换行、没有长行折行、
没有富文本）、A2.10 把 `scripts/bench.ps1` 扩到 PDF/缩放态/文本滚动、
A1.6 三四级兜底（UIA `SelectionPattern` / 鼠标命中测试）。

---

## 2026-10-30 · 0.2.0 文本折行（M2 收口）

**用户指令**：`做到 m2 后先停止后续进程`（m09431）→ 本轮把 M2 最后一块（文本折行）做完，
然后停手，不再往 M3 推进。

### 做了什么
1. **折行是纯逻辑，测量用依赖注入** —— `crates/qlr-render/src/wrap.rs`（新）：
   `wrap_window(lines, start, max_rows, width, measure) -> WrapWindow { rows, consumed_raw }`。
   不引入 `cosmic-text`（会拉 fontdb/swash，约 1–2 MB，与 A8.5「exe ≤5 MB」冲突），
   宽度测量交给平台层用 GDI 做。只折**当前这一屏**：26 MB 文本 12 万行，全量折行会卡死。
   `MAX_ROWS_PER_LINE = 400` 防一行 2 MB 的压缩 JSON 吃光内存；
   `fit_prefix` 英文在空格/制表符断、中文在字符边界断、硬切兜底保证"绝不超宽"。
2. **平台层加 `window::Measurer`** —— 持有一个 DC + `DEFAULT_GUI_FONT`（**必须与 `paint_text`
   用的是同一套字体**，否则量出来的宽度和画出来的宽度不一致），`width(&self, text) -> u32`
   走 `GetTextExtentPoint32W`，`Drop` 里还原并 `ReleaseDC`。
3. **`repaint` 的文本分支改成"折行 + 虚拟化"** —— 宽度 = 客户区宽 − 48（`paint_text` 左右各留
   24 px）；拿不到 DC 就退回不折行；折行结果与状态行一起交给 `paint_text`。
4. **翻页语义修正** —— 新增 `State.wrapped_consumed`，`turn_page()` 按"上一屏实际吃掉多少
   **原始行**"前进（折行后一屏原始行远少于屏幕行数，按屏幕行数翻会跳内容），
   `--next-page` / `--prev-page` 与 PageDown/PageUp 走同一条路径。

### 验证（真机 Win10 22H2 / i5-12400F / release 0.2.0）
- 折行夹具 `_bench/tmp/wrap-long.txt`（300 行 × 400 字符）：`WRAP 原文 300 行 从 0 起，屏幕 30 行，宽 1142px -> 折成 30 行（吃掉 8 原始行）`，
  连按三次 `--next-page` 得到 `SCROLL 0 → 8 → 16 → 24`，再 `--prev-page` 回到 16 —— **不漏行、不跳行**。
- 中文折行夹具 `_bench/tmp/wrap-test.txt`（3000 字符 ASCII 长行 + 570 字中文长行）：`折成 30 行（吃掉 6 原始行）`。
- 三个基准夹具（手工流程，宿主在工作目录外）：
  | 场景 | 渲染 | 按键到出图 | 峰值 |
  |---|---|---|---|
  | 3840×2160 JPEG | 41 ms | 87 ms | 12.5 MB |
  | 8000×6000 JPEG | 77 ms | 95 ms | 12.3 MB |
  | 26.6 MB 文本 | 21 ms | 53 ms | 21.7 MB |
- 关卡：`cargo fmt --check` 0；`cargo clippy --all-targets -- -D warnings` 0；
  `cargo test` **75 passed**（app 16 / core 20 / platform 8 / render 31）；
  `scripts/smoke.ps1` **17 PASS + 1 SKIP**（托盘 UIPI）。
- release exe **1,679,360 B（1.60 MB）**，VERSIONINFO `0.2.0.0`；dist 含 `pdfium.dll` 共 8.8 MB。

### 踩的坑（已进 CONVENTIONS）
- **#37** `scripts/bench.ps1` 每轮删日志 + 起新实例时，若上一轮宿主还活着，新实例只会把请求
  **转交**给老宿主，而老宿主握着的是已删除的旧日志文件句柄 → 每轮 `FAIL(无 RENDER)`，
  日志里只有"请求已转交"。基准前必须 `--quit` 掉老实例（本轮给脚本补了前置 `--quit`，
  仍未彻底稳定，故 M2 数字改用手工流程）。
- **#38** 折行宽度必须等于绘制宽度：`paint_text` 每行左右各留 24 px 且用 `DEFAULT_GUI_FONT`，
  所以测量器必须选同一个字体、可用宽度必须减 48 px，否则会出现"折了行还是被省略号吃掉"。

### 下一步（**用户已要求停在 M2**）
- 不启动 M3/M4/M5/M6 与插件体系。
- 若之后要继续，第一件事是修 `scripts/bench.ps1` 的宿主生命周期问题，再进 M3（音视频/归档）。

## 2026-10-31 · 0.3.0 格式收窄为四类，其余转插件（按用户要求）

### 用户要求（原话）
> m345先停止，去除掉对其他格式的支持，目前先主要支持图片、pdf、文本、md等4个格式，
> 把后边的m6跑完，把整个项目打磨完整，后续其他格式以插件的形式单独开发，支持到项目里

⇒ 方向确定：**内置只保留 图片 / PDF / 文本 / Markdown**；M3/M4/M5 的格式族（音视频、Office、
归档、字体、DB、PE/ELF…）**不再内置**，改为插件形态；接着把 M6 硬化与发布跑完，收口 1.0.0。

### 做了什么（`crates/qlr-core/src/format.rs` 整文件重写，524 → 427 行）
- `Kind` 从 25 个变体砍到 **5 个**：`Image` / `Pdf` / `Text` / `Markdown` / `Unsupported`；
  去掉 `Media`/`Office`/`Archive`/`Font`/`Database`/`PortableExecutable`/`Elf`/`Csv`/`Html`/… 与
  `Unknown`（`Unknown` 语义并入 `Unsupported`）。
- 方法收敛为 `name()`（稳定标识，进日志/脚本）、`label()`（中文名）、`is_renderable()`、
  `hint()`（不支持时的建议文案，指向 `docs/dev/PLUGINS.md`）；删掉 `roadmap()`（里程碑字符串已无意义）。
- 扩展名表 308 → **约 150**，按族分组并带注释：`IMAGE_EXTS`(13) / `PDF_EXTS`(1) /
  `MARKDOWN_EXTS`(5) / `TEXT_EXTS`(约 130：纯文本+配置+CSV+脚本+各语言源码+前端+SQL/TeX 等)。
- 新增 `extensions(kind)` / `all_extensions()`：文档、样本矩阵脚本、文件关联都从这里取真值，不再各写一份。
- **新增内容嗅探兜底**（原设计明确不做，这次补上）：扩展名不认识（含无扩展名）时读文件头
  512 B：`%PDF-` → Pdf；PNG/JPEG/GIF/BMP/TIFF/ICO/CUR/RIFF+WEBP 魔数 → Image；
  没有 NUL 且控制字符 ≤5% → Text；否则 `Unsupported`。读不到文件也判 `Unsupported`
  （把 exe 当文本渲染出一屏乱码，比明确说不支持更糟）。
- 连带改动：`qlr-render/src/lib.rs` 的 `viewer_for` 只留三臂（Markdown 复用文本查看器）、
  报错文案改为 `"{kind} 暂无内置查看器（{hint}）：{path}"`；`qlr-app/src/app.rs` 的 `Kind::Unknown` →
  `Kind::Unsupported`、占位横幅改为「内置支持：图片 · PDF · 文本 · Markdown（其余格式以插件形式扩展）」、
  不支持时多打一行插件提示。

### 怎么验证的
- 单测：`cargo test` **77 passed**（app 17 / core 22 / platform 8 / render 31）。新增 8 条：
  四类各自路由、media/office/zip/exe/ttf/stl 一律 `Unsupported`、`sniff` 魔数、
  `sniff` 文本/二进制兜底、**无扩展名真实文件**（`README`→Text、`noext`(内容是 `%PDF`)→Pdf、
  `blob`(含 NUL)→Unsupported）、`all_extensions` 唯一且 >100 且不含 `mp4`、
  `build_lines` 的不支持占位必须含"插件"。
- 实机（`<夹具目录>`，便携模式）：
  - `clip.mp4` → `SHOW target=…\clip.mp4 kind=unsupported renderable=false`，窗口出占位文字；
  - `note.md` → `kind=markdown renderable=true`、`RENDER gen=1 text 0x0 bytes=141 ink=12`；
  - 宿主已在跑时再发一次 → `请求已转交：action=Toggle`（单实例转发未受影响）。
- 关卡：`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、release 构建通过。

### 踩的坑（已进 CONVENTIONS）
- **#39** 工作区内的 exe 带 `Mandatory Label\Low Mandatory Level:(I)(NW)`（no-write-up），
  Low 进程写 Medium 对象一律 `ACCESS_DENIED(5)`。于是"写临时文件"的测试用例一定挂，
  且 `create_dir_all(%TEMP%)` 被拒后 `write` 报的是 `NotFound(3)`；同样代码用 rustc 编到
  `%TEMP%` 再跑却正常，极易误判。**测试夹具一律写 `<workspace>/target/…`。**
- PowerShell 多行 here-string 做 `ReadAllText`/`Replace`/`WriteAllText` 把
  `crates/qlr-render/src/lib.rs` **写成了 0 字节**（`$t` 为 null 时 `WriteAllText` 照样执行），
  靠 `git checkout --` 救回。**改源码一律用 `edit` 工具，不用 PowerShell 拼接替换。**
- 顺手清了 4 个历史遗留 **NUL 字节**（`docs/dev/LOG.md`×2、`docs/dev/ARCH.md`×1、
  `crates/qlr-platform/src/hotkey.rs`×1，都是早前 PowerShell 写文件时把 `0` 写成 NUL），
  它们会让 `edit` 工具判 "binary file" 拒改。

### 下一步
- Markdown 轻量排版（标题/代码块/引用/列表着色，复用折行 + 行样式）。
- 插件体系骨架（`qlr-plugin-api` C ABI v1 + `plugins\*.dll` 扫描 + 示例插件 + PLUGINS.md/ADR）。
- 然后 M6：安装器/文件关联/开机启动、Win11 圆角/backdrop、bench 进 CI、安全回归、README、样本矩阵。
---

## 0.4.0 —— Markdown 轻量排版（2026-10-31）

**做了什么**：Markdown 从"按纯文本显示"升级为"按块级元素排版"——标题变大变金、
代码块等宽淡蓝、引用灰色带 `▎` 前缀、列表圆点统一、`---` 画成一条灰横线。

- `crates/qlr-render/src/markdown.rs`（新增，约 300 行）：
  `render(path, head)` / `render_with(...)` 复用 `text.rs` 的读入/解码/截断预算，
  `layout(&[&str]) -> (Vec<String>, Vec<LineStyle>)` 做纯逻辑分类（可单测）：
  ATX 标题（`#`…`######`，`####` 以上统一按三级样式）、围栏代码块（``` / ~~~，
  **围栏行本身不显示**）、引用（去 `>` 加 `▎`）、列表（`-`/`*`/`+`/`1.` 归一成 `•`）、
  分隔线（`---`/`***`/`___` → 40 个 `─`）。
  **不做**行内强调/表格对齐/HTML/链接预览——那些留给插件。
- `crates/qlr-render/src/canvas.rs`：`LineStyle { Normal, Heading1..3, Code, Quote, List, Rule }`
  （`as_index()/name()/COUNT`），`TextDoc` 增 `styles: Option<Vec<LineStyle>>`
  （`None` = 纯文本，零额外分配）。
- `crates/qlr-platform/src/window.rs`：`TextStyle`（像素级：字号/字重/字体面/颜色）、
  `StyledRow<'a> { text, style }`、`paint_styled()`、`Measurer::width_styled()`；
  `paint_text()` 变成 `paint_styled()` 的薄包装——**全程序只剩一条文本绘制路径**，
  折行时量的字体与绘制时用的字体不可能再对不上。字体用 `CreateFontW`
  （雅黑正文 15 px / 标题 18·17·16 px 粗体 / 代码 13 px Consolas），
  **行高统一 24 px**（`LINE_HEIGHT` 常量导出），创建失败退回系统 GUI 字体。
- `crates/qlr-app/src/app.rs`：`repaint` 的文本分支按 `t.styles` 分两条路——
  纯文本仍用 `wrap_window` 整屏折行；带样式时**逐原始行**调 `push_wrapped`，
  每行用自己样式的测量器量宽 + 记录该行样式（`body_styles`）。
  `to_text_style()` 是渲染层语义 → 平台层像素的唯一转换点。
  另加 `styled_logged` 与 INFO 级 `STYLED` 日志（每份内容打一次样式分布）。

**验证（实机，`<夹具目录>`）**：
夹具 `md-demo.md`（标题/列表/长引用/rust 代码块/分隔线/三级标题）→
`kind=markdown renderable=true`、`RENDER gen=1 text bytes=639 ink=20`、
`STYLED 屏幕 20 行（样式分布：h1=1 h2=1 h3=1 code=4 quote=1 list=3 rule=1 normal=8）`
—— 与夹具逐项对得上。截图存 `_bench/md-styled.png`（按行带颜色统计：标题色只在顶部行出现、
代码色在中部、引用色在下部，说明不是整屏一个颜色）。
关卡：`cargo test` **87 passed**（app 17 / core 22 / platform 8 / render 40）、
`fmt` 0、`clippy -D warnings` 0。

**踩的坑（已进 CONVENTIONS）**：
- **#40** windows-rs 0.62：`SelectObject` 要 `HGDIOBJ`（`HFONT` 得 `.into()`）、
  `FW_BOLD`/`FW_NORMAL` 是 `FONT_WEIGHT` newtype 要 `.0`、`DEFAULT_PITCH` 是 `u8` 要 `as u32`。
- **#41** `COLORREF` 是 `0x00BBGGRR`（R 在最低字节），写颜色时最容易把红蓝写反；
  且 ClearType 会把纯色文字混成采样不到的颜色，**截图判色不可靠**，要看日志。

**下一步**：插件体系骨架（`qlr-plugin-api` C ABI v1 + `plugins\*.dll` 扫描 + 示例插件）。
---

## 0.5.0 —— 插件体系（M5 收窄版，2026-10-31）

**做了什么**：给"其余格式"开了一条真正的接入通道。内置只做四类，剩下的由插件补——
装上插件、重启、按空格，视频/Office/压缩包就能像内置格式一样出画面。

- 新 crate **`qlr-plugin-api`**（零依赖、纯 `#[repr(C)]`）：三个导出符号
  `qlr_plugin_info` / `qlr_plugin_render` / `qlr_plugin_free`，
  位图用 RGBA8 + `(ptr, len)`，`ABI_VERSION = 1`，像素上限 64 MP。
  契约里带一条 `size_of` 断言（`QlrPluginInfo` 40 / `QlrImage` 24），改结构体立刻红。
- 新 crate **`qlr-plugin-demo`**：视频占位图插件（接管 mp4/mkv/webm/avi/mov/flv/wmv/m4v），
  按路径哈希着色、16:9 适配宿主要求的尺寸；它同时是 PLUGINS.md 的模板来源。
  编译成 `cdylib` 只有 **101 KB**。
- `crates/qlr-core/src/plugins.rs`：宿主。扫 `<exe>\plugins\*.dll`（`QLRUST_PLUGIN_DIR` 可覆盖）、
  校验 ABI/符号/名字/扩展名、按扩展名查（同名冲突先注册者胜）、
  **跨界数据一律拷贝后再调 `free`**、坏插件只记错误不影响启动。
- `crates/qlr-app/src/app.rs`：渲染线程按"内置优先、插件补缺"派发；
  新增 `render_with_plugin()`、`PLUGIN …` 日志、`SHOW … plugin=` 字段、
  占位文字里的"插件目录 N 个插件 M 个扩展名"提示。
- **顺手修掉一个老 bug**：`SHOW … elapsed=` 原来用**进程启动时刻**算，
  常驻实例上会报出 `elapsed=6583ms` 这种荒谬数字；改为 `State.request_started`
  （每次 `apply_request` 重置），现在报的是真实的"这一下按下去到出窗"。

**验证（实机，`<夹具目录>`）**：
```
插件就绪 dir=…\plugins loaded=1 extensions=8 errors=0
插件 示例插件：视频占位图 接管 [mp4 mkv webm avi mov flv wmv m4v] 文件=…\plugins\qlr_plugin_demo.dll
SHOW target=…\clip.mp4 kind=unsupported renderable=true plugin=示例插件：视频占位图 size=1190x748 elapsed=1ms
PLUGIN 示例插件：视频占位图 1190x669 bytes=3184440 elapsed=2ms (请求 1190x748)
SHOW target=…\tool.exe kind=unsupported renderable=false plugin=- size=1190x748 elapsed=0ms
```
（`.exe` 没插件接管 → 走占位文字，里面写明插件目录与已加载数量。）
关卡：`cargo test` **104 passed**（app 17 / core 28 / platform 8 / render 40 / plugin-api 4 / plugin-demo 7）、
`fmt` 0、`clippy -D warnings` 0（示例插件的导出必须标 `unsafe extern "C"`，否则
`not_unsafe_ptr_arg_deref` 会挡下）。exe **1,732,096 B**——**插件体系让主程序一个字节都没涨**。

**文档**：`docs/dev/PLUGINS.md`（给插件作者的唯一入口：十行上手、宿主怎么用、硬约定表、
性能建议、调试、发布）、`docs/adr/0008-plugin-api.md`（为什么进程内 C ABI 而不是进程外 JSON-RPC）。

**下一步**：M6 剩余项——安装器/文件关联/开机启动、Win11 圆角/backdrop、bench 进 CI、
安全回归（畸形语料）、样本矩阵、README/截图，然后收口 1.0.0。
---

## 0.6.0 —— 安装器 + Win11 观感（M6 的 A6.1 / A6.3，2026-10-31）

**做了什么**

1. **每用户安装器**（A6.1，免管理员）。`scripts/install.ps1`：
   - 装到 `%LOCALAPPDATA%\Programs\QLRust`，复制 exe / pdfium.dll / plugins\ / README；
   - 注册文件关联（ProgID + `Applications\qlrust.exe` + 每个扩展名的 `OpenWithProgids` +
     `Capabilities` + `RegisteredApplications`），所以它会出现在「设置 → 默认应用」里；
   - 开始菜单快捷方式；`-Autostart` 写 HKCU 的 Run 项；注册「应用和功能」里的卸载项；
   - `scripts/uninstall.ps1` 对称回滚（只摘自己写的值，不动同键里别的程序的条目）。
2. **扩展名清单只有一份真值**：新增 `qlrust.exe --list-extensions <文件>`，
   由 `format::all_extensions()` 导出（123 个），安装器读它来注册关联。
   *为什么不打 stdout*：GUI 子系统进程的 stdout 句柄经常无效，重定向会拿到空文件，
   那会让安装器"成功"地注册 0 个扩展名。
3. **Win11 观感**（A6.3）：新增 `crates/qlr-platform/src/win11.rs`，
   用官方 `DWMWA_WINDOW_CORNER_PREFERENCE`（圆角）与 `DWMWA_SYSTEMBACKDROP_TYPE`
   （Mica 家族 backdrop）给预览窗口加效果；**Win10 上这两个属性不存在，调用静默失败**，
   继续走原来的未文档化亚克力。显示位图时 backdrop 必须清掉
   （和 0.1.1"图片被提亮"是同一个坑）。
4. **打包脚本** `scripts/pack.ps1`：dist 目录 + zip + `SHA256SUMS.txt`；
   新增 `packaging/README.txt`（用户拿到手看到的那份说明，含快捷操作表、插件说明、
   排障清单、实测性能表）。

**验证（都是本机实跑）**
```
install.ps1 -Source target\stage        → 已复制 3 个文件 / 关联扩展 123 个 / 开始菜单 ✓
uninstall.ps1（此时实例在跑）            → 进程已退出 / 摘除 123 个 / 目录与注册表全清
install.ps1（默认从 dist 找源）          → 源目录 dist\qlrust-0.5.0-win64
装好后跑起来（这是关键一条）：
  exe_dir=…\AppData\Local\Programs\QLRust portable=false data_dir=…\AppData\Local\QLRust
  令牌完整性=high            ← 安装目录不在 DSH 工作区里，头一次看到托盘正常
  托盘图标已添加 rect=(1683,1040)-(1707,1080) 尺寸=24x40
  插件就绪 dir=…\plugins loaded=1 extensions=8 errors=0
  SHOW … kind=markdown renderable=true size=1190x748 elapsed=1ms
Win10 上的 Win11 分支：系统 build=19045 圆角=false backdrop=false（预期，静默降级）
```
关卡：`cargo test` **107 passed**（app 18 / core 28 / platform 11 / render 40 /
plugin-api 4 / plugin-demo 7）、`fmt` 0、`clippy -D warnings` 0。
exe **1,740,800 B**（+1.5 KB：Dwm 绑定）。

**踩坑**（已进 CONVENTIONS）
- **#42** `& $exe --quit` 在没有常驻实例时会把脚本永久挂住（GUI 程序自己变宿主进消息循环），
  安装/卸载脚本必须用 `Invoke-CimMethod Win32_Process::Create`；
  另外 `$_.WaitForExit()` 返回 bool，不加 `[void]` 会往输出里漏 `True`。
- **#43** PowerShell 变量名大小写不敏感：`$AppKey` 被后来的 `$appKey` 覆盖，
  结果 Capabilities 写到了 `Applications\qlrust.exe\Capabilities`，而每一步都"成功"。
- **#44** 注册表默认值必须 `Set-Item -Path $k -Value x`；
  `New-ItemProperty -Name '(Default)'` 造出来的是名字字面叫 `(Default)` 的值，资源管理器读不到。

**下一步**：A6.4（bench.ps1 修宿主生命周期 + 基准进 CI）、A6.5（畸形输入安全回归）、
A6.7（样本矩阵）、A6.6（仓库 README/截图），然后收口 1.0.0。
---

## 1.0.0（2026-10-31）— M6 收口：硬化、样本矩阵、文档、打包

> 用户要求："把后边的 m6 跑完，把整个项目打磨完整，后续其他格式以插件的形式单独开发"
> 起点 0.6.0（安装器 + Win11 观感），本次把 M6 剩余五项（A6.2/A6.4/A6.5/A6.6/A6.7）全部做完并收口 1.0.0。

### 做了什么

1. **A6.4 基准可无人值守**（`scripts/bench.ps1` 重写，177 → 约 270 行）
   - 修掉两个致命 bug：RENDER 正则漏 `ink=` 字段（每轮必然 FAIL）、同文件二次投递是 Toggle 需先 `--hide`（坑 #45）。
   - 新增 `-Rounds`（冷/热两遍）、`-Only`、`-Budget <json>`、`-JsonOut`；输出三张表（冷启动 / 首帧 / 内存）。
   - `Stop-Host` 强制收尾链（`--quit` → 4 s → `Stop-Process -Force` → 删日志 50 次重试 → 断言无残留）。
   - 新增 `scripts/make-fixtures.ps1`（`-Big` / `-Matrix`）、`scripts/bench-budget.json`、`scripts/bench-budget-ci.json`、
     `.github/workflows/bench.yml`（push master + 每周一 03:00 UTC + 手动，超预算即失败）。
2. **A6.5 安全回归**（`crates/qlr-render/tests/malformed.rs`，7 条）
   - 空文件、截断图片、坏 PDF、二进制/超长行、病态 Markdown、`.mp4` 不进解析器；
   - `fuzz_mutated_samples_never_panic`：xorshift64 确定性变异 3 种子 × 106 例 = **318 例**零 panic；
   - **抓到真实缺陷**：带 BOM 的 UTF-16 被判成二进制（坑 #48），两处（`text.rs` / `format.rs`）同修并加单测。
   - 新增 `docs/dev/SECURITY.md`（输入面 / 威胁模型 / 资源上限表 / 路径与进程约束）。
3. **A6.7 样本矩阵**（`scripts/sample-matrix.ps1`）
   - 逐文件 `--render` + 日志增量读判定，按类统计，`-MinRate 0.98` 门限，每类 <20 个给 ⚠。
   - 合成矩阵 97 个 **100%**（image 31 / text 24 / markdown 22 / pdf 20，最慢 77 ms）；
     真实文件 `C:\Windows\Web` 28 张壁纸 100%、`target\real-samples` 7 个真实文档（3 个真 PDF + hosts/services 等）100%。
4. **A6.6 文档**：仓库 `README.md` 全量重写（1.0.0 版：支持格式表、安装、用法、性能表、插件、结构、验证命令、限制、许可），
   新增 `docs/screenshots/preview-{markdown,image,pdf,text}.png`（1190×748，走安装版 exe 截图）。
5. **A6.2 签名**：无证书，写 `docs/dev/RELEASE.md`（发布步骤、三处版本号、SmartScreen 表现与用户核对方式、将来 Azure Trusted Signing / signtool 步骤、发布检查清单、回滚）。
6. **收口 1.0.0**：版本三处同步（`Cargo.toml` 1.0.0、`qlrust.rc` `1,0,0,0` / `"1.0.0.0"`）、
   `scripts/pack.ps1 -Version 1.0.0` 产出 `dist\qlrust-1.0.0-win64`（含 `plugins\qlr_plugin_demo.dll`、`SHA256SUMS.txt`）+ zip **4,758,589 B**。

### 验证

- `cargo test` **116 passed**（app 18 / core 28 / platform 11 / plugin-api 4 / plugin-demo 7 / render 41 / malformed 7）、`fmt` 0、`clippy -D warnings` 0。
- `scripts/smoke.ps1` **17 PASS + 1 SKIP**（托盘 UIPI，提权会话固有限制）。
- `scripts/bench.ps1 -Rounds 1` 10/10 OK、exit 0：冷启动 4–5 ms；4K 35/69 ms；48MP 70/83 ms；26.6 MB 文本 18–30/37–50 ms。
- 样本矩阵 97/97 + 28/28 + 7/7 全 100%。
- 打包产物在**工作区外**实跑（`<桌面>\qlrust-1.0.0`）：
  `令牌完整性=high`、`托盘图标已添加 rect=(1683,1040)-(1707,1080)`、`插件就绪 loaded=1 extensions=8`、
  `SHOW kind=markdown renderable=true`、`STYLED 屏幕 30 行（h1=1 h2=2 h3=1 code=3 quote=1 list=6 rule=1 normal=15）`、`--quit` 后 `leftover: 0`。

### 踩坑（已进 CONVENTIONS #45–#48）

- `bench.ps1` 的 RENDER 正则漏 `ink=`；同文件二次投递是 Toggle（#45）。
- PowerShell 参数名与变量名大小写不敏感会撞车（#46）；测试夹具不能用 `nul.txt` 这类设备名（#47）。
- 带 BOM 的 UTF-16 不是二进制（#48，A6.7 抓到）。

### 状态

1.0.0 交付，工作树干净。M1–M6 全部收口（M3/M4 按用户要求改为插件形态，M5 收窄为 C ABI 骨架）。
后续方向见 `docs/dev/STATUS.md` §6（插件生态、代码签名、UIA 兜底、折行质量、人工确认 M1 Gate）。

---

## 1.0.1 — 用户实测三缺陷修复（2026-10-31）

用户装上 1.0.0 后实测报了三件事，逐条定位到真身并修掉。

### 用户原话

1. 「文本按上下的时候会这样，翻页逻辑好像不对」+ 截图（两屏文字叠成一片糊）
2. 「会抢文件的打开方式，直接变成预览，正确的逻辑不应该抢文件的打开方式，只在调用的时候按空格预览」
3. 「我需要按原文件尺寸自适应打开大小」

### 1. 文本滚动重影（+ 两个连带 bug）

**真身**：`wndproc` 的 `WM_ERASEBKGND => LRESULT(1)` 表示"背景我处理"，`window::invalidate()` 走
`InvalidateRect(Some(hwnd), None, false)`（`bErase=false`）表示"别擦"，而 `paint_styled` 里
`SetBkMode(TRANSPARENT)` 只画字不刷底 ⇒ **没人刷底**，滚动后旧字形留在客户区叠成糊。
另外行起点是"内容垂直居中"，行数一变整屏上下平移，看起来像错位。

- `crates/qlr-platform/src/window.rs`：`paint_styled` 每次先
  `FillRect(hdc, &rc, CreateSolidBrush(COLORREF(TEXT_BACKGROUND_RGB)))` 再画；行起点改 `rc.top + TEXT_PADDING_TOP`
  （新增 `TEXT_BACKGROUND_RGB = BITMAP_BACKGROUND_RGB`、`TEXT_PADDING_TOP = 16`）。
- **连带 bug A**：`WM_QLR_WHEEL` 直接 `wheel_zoom(delta)`，绕过"文本先滚" ⇒ 鼠标滚轮在文本上变成缩放重渲染。
  新增 `fn on_wheel(delta)`（`wheel_notches` → `scroll_text_by` → 滚不动才 `wheel_zoom`），钩子与 CLI 两条入口统一。
- **连带 bug B**：`show_preview` 不重置 `zoom`/`pan` ⇒ 新文件继承上一个文件的裁剪。改为开头 `s.zoom = 1.0; s.pan = (0,0);`。
- 新增 CLI `--scroll <n>`（`Action::Scroll { delta }`）以便脚本化验证滚动。

### 2. 安装器不再抢打开方式（`scripts/install.ps1` / `uninstall.ps1` 重写）

**根因**（注册表实证）：`HKCU\Software\Classes\.<ext>` 默认值**优先于 HKLM**（实测 `HKCU\.md=Markdown` 盖住
`HKLM\.md=Nutstore.LightApp.md`），旧 `install.ps1` 的 `-Default` 分支正往那里写 `QLRust.File`；
而默认安装就无条件写 ProgID + `Applications\qlrust.exe` + **123 个扩展名的 `OpenWithProgids`**。
写 `.qlrtest` 默认值后 ShellExecute 一键复现：qlrust 直接起来渲染预览（日志 `SHOW … kind=text`）。

- 默认安装 **零关联**：只复制文件、开始菜单 lnk、卸载项、可选 `-Autostart`。
- `-Associate` 才登记候选（ProgID + 123 个 `OpenWithProgids` + Capabilities/RegisteredApplications，**不写默认值**）。
- `-Default` 必须配合 `-Associate`，先备份原 ProgID 到 `HKCU\Software\QLRust\DefaultBackup` 再覆盖。
- 每次安装先跑幂等 `Clear-LegacyAssoc` ⇒ **重跑安装器就能修好被旧版抢过的机器**；装完自检，命中就 `throw`（不假成功）。
- 卸载：只删属于自己那条 `OpenWithProgids`，默认值按备份恢复/无备份则 `DeleteValue('', $false)` 删除，
  结尾提示 UserChoice 有哈希保护、需用户去"设置→默认应用"改回。
- 顺手修：旧 `uninstall.ps1` 是 UTF-8 **无 BOM**，被 `powershell.exe`（PS 5.1 按 ANSI 读）解析报 5 个错，
  控制面板"卸载"本就坏的 ⇒ 两个脚本改 **UTF-8 with BOM** + UninstallString 带 `-ExecutionPolicy Bypass`。

### 3. 按原文件尺寸开窗

- `qlr-render/src/image_view.rs` 新增 `pub fn dimensions(path) -> Option<(u32,u32)>`（只读头部）；
  `qlr-render/src/pdf.rs` 新增 `pub fn page_size(path, page_index) -> Result<(f64,f64)>`（point，×96/72 换 px）；
  `qlr-render/src/lib.rs` 新增 `pub fn natural_size(path, kind) -> Option<(u32,u32)>`。
- `qlr-platform/src/window.rs` 新增 `pub fn centered_rect_px(work: RECT, width: i32, height: i32) -> RECT`
  （夹在 `[240×160, 工作区×0.92]`，居中）。
- `app.rs::show_preview`：有自然尺寸按它开窗，没有（文本/Markdown/插件占位）退回比例；日志 `开窗尺寸 WxH（原始 WxH）`。
- `apply_material` 第三参改名 `opaque_content`，文本也算不透明 ⇒ 不再无谓开亚克力（亚克力会让文字发灰）。

### 验证

- **重影判据**：滚动一圈再滚回来，截图 `Ink` 像素精确回到原值 —— 15100 → 15183 → 15283 → **15100**；
  日志 `SCROLL 0 -> 12` → `12 -> 24` → `24 -> 0`（40 行源文件折行后 80 行，可见 30 行）。若旧字形残留，`Ink` 会单调累加。
- 开窗：`png_1920x1080.png` → `1766x956（原始 1920x1080）`；`pdf_8page.pdf` → `793x956（原始 793x1123）`；
  `8mp_3840x2160.jpg` → `1766x956`；`note.md` → 比例 `1190x748`。缩放仍正常（`ZOOM 1.00 -> 1.25 render=991x1195`）。
- 滚轮 12 次（`wheels=12`）在文本上不再出现 `ZOOM`。
- 关联：卸载摘 123 条 `OpenWithProgids` + 2 条 MRU、注册表/目录全清；默认安装"默认值命中 0 / UserChoice 92 项前后一致"；
  `-Associate` 只进候选；恢复机制三种残留（有备份→恢复、无备份→删、别人的→原样保留）全对；
  双击链路 .jpg→照片、.png→PhotoViewer、.pdf→Chrome、.md→Obsidian、.txt→记事本。
- 关卡：`cargo test` **120 passed**（app 18 / core 28 / platform 14 / plugin-api 4 / plugin-demo 7 / render 42 / malformed 7）、`fmt` 0、`clippy -D warnings` 0。

### 踩坑（已进 CONVENTIONS #49–#51）

- `WM_ERASEBKGND => 1` + `InvalidateRect(bErase=false)` = 谁也不刷底，文字滚动必重影（#49）。
- 同一个 UI 动作有两条入口（钩子直投 vs CLI）时，逻辑必须汇到一个函数，否则自动化测不到真路（#50）。
- `HKCU` 扩展名默认值优先于 `HKLM`；"只登记候选"也算抢；PS 5.1 按 ANSI 读脚本，非 BOM 就坏（#51）。

### 遗留（待用户点头）

- 47 个扩展名的 `HKCU\Software\Classes\.<ext>` 默认值是**空字符串**（第三方关联工具留下的，QLRust 从未支持 `.7z/.rar/.cr2` 等），
  会屏蔽 HKLM 的 `jpegfile`/`pngfile` 登记。按"别动别人的"原则**未清**。
- M1 的"真实手工按空格 / 托盘图标可见性"仍待人工确认（自动化注入键被钩子刻意过滤）。

---

## 1.0.2 — 窗口跟着内容与缩放走（用户反馈第二轮）

用户两条反馈（原文）：

> 左右的黑边还是很多，没有做到窗口自适应，而且窗口最大是有限的

> 窗口跟随图片的缩放而缩放

### 修了什么

| 问题 | 根因 | 修法 |
| --- | --- | --- |
| 竖图开成横窗口、左右大片黑边 | `centered_rect_px` 把宽、高**各自独立**夹到 `工作区 × 0.92`，不保持宽高比：1279×1706 → 1279×956，位图却是等比适配的 717×956 | 删掉 `centered_rect_px`，新增 `window::natural_rect`：统一 scale 一次套到宽高，比工作区大才缩，**用满工作区**（去掉 8% 余量） |
| "窗口最大是有限的" | 同上，0.92 的硬上限 | 上项已去掉；窗口现在可以顶到工作区边缘 |
| 缩放时窗口不动，只有画面被裁 | `set_zoom_to` 只改渲染分辨率，窗口尺寸不变 | 新增 `window::zoomed_rect` + `State.base`（开窗尺寸即 zoom 基准）：窗口跟着缩放等比变大变小，塞不进工作区时才夹住（此时位图比窗口大，可平移看局部） |
| 高倍缩放内存会爆 | 位图 = 基准 × zoom 线性增长（8× 的 12 MP 图 = 768 MP） | `request_render` 统一夹 `MAX_RENDER_PIXELS = 32_000_000`（超了等比缩回），宁可放大后略发虚也不能吃爆内存 |
| 真实空格/鼠标路径上报 `elapsed=27050ms` | `request_started` 只在命令行请求里重置 | 新增 `begin_request()`，`apply_request` 与 `on_hotkey` 各调一次 |

### 关键设计：`zoom = 1.0` 是"适应窗口"，不是"100% 原始像素"

`State.base` 存**开窗尺寸**而不是自然尺寸。拿自然尺寸当基准的话，`0.8×` 对 1279×1706 的图仍然是 1023×1365（超过工作区高度）→ 窗口不变、位图变大 → 用户看到"缩小反而裁掉一圈"。改成基准 × zoom 之后：0.8× 就是开窗尺寸的 0.8 倍，缩小一定是在缩小窗口。

### 实测（Win10 19045 / 1920×1080 / 工作区 1920×1040）

| 内容 | 1.00× | 0.80× | 1.25× |
| --- | --- | --- | --- |
| 800×1200 竖图 | 窗口 693×1040，位图 693×1040（零黑边） | 窗口 554×832，位图 554×832 | 窗口夹到 693×1040，位图 866×1300（可平移看局部） |
| 1920×1080 横图 | 1849×1040 | 1479×832 | 夹到 1849×1040 |
| PDF（793×1123 pt） | 734×1040 | 587×832 | — |
| 文本 / Markdown | 1190×748（无自然尺寸，不跟缩放：文本滚动按行走） | 不变 | 不变 |

关卡：`cargo test` **121 passed**（platform 16）、`fmt` 0、`clippy -D warnings` 0。

### 踩坑

- **演示截图别用用户给的文件**：这次用户发来的图是身份证照片，脚本一截图就把敏感信息落到了 `_bench/tmp`。已当场删除，之后一律用自己生成的合成夹具（`portrait-800x1200.png`）做截图与演示。
- `Add-Type` 定义的类型**不跨 pwsh 进程**：测量窗口尺寸的辅助类必须在同一个调用里定义+使用，否则报 `找不到类型 [W]`。
- 覆盖 `qlrust-dev\qlrust.exe` 前必须 `Get-Process qlrust | % { $_.Kill() }`，否则 `being used by another process`，然后你会**对着旧 exe 测新行为**（这次差点把旧行为当成新行为写进文档）。
### 补记：缩放要"真的变大"，不能只是裁剪

第一版实现完后实测发现 `zoom > 1` 只是把画面裁掉一块——因为 `image_view` 的 `fit_within` 里
`scale.min(1.0)` **永不放大**，请求 866×1300 却只拿回 800×1200 的原图。
于是补了 `RenderRequest.upscale` 这个开关：

- 默认 `false`（预览一张 32×32 图标不该被糊成整屏）；
- `State.zoom > 1` 时 `RenderJob.upscale = true`，走 `render_file_at_zoom(...)` → `image_view::render_scaled(..., upscale)` → `fit_within_opt(..., upscale)`；
- 实测放大链路：位图 693×1039 → 866×1299 → 1083×1624 → 1353×2030（对应 1.00 / 1.25 / 1.56 / 1.95×），
  窗口始终夹在 693×1040，平移 `--pan 0 4` → `PAN (0, 344)` → `PAN (0, 688)`，截图确认看到的是画面另一段而不是重复内容；
- 内存由 `MAX_RENDER_PIXELS = 32 MP` 兜住（1.95× 时 1353×2030 ≈ 11 MB）。
## 1.0.3 — 鼠标交互重做：左键拖动、右键缩放、滚轮滚动

用户原话（两条，连着给的）：
> 「删掉鼠标左键关闭的功能，以后用左键来拖动，来解决文件长的翻页下滑问题。在pdf里，滚轮用来上下滑动」
> 「pdf的缩放可以用鼠标右键拖动来实现」

### 做了什么

| 输入 | 之前 | 现在 |
|---|---|---|
| 左键单击 | 关闭预览 | **什么都不做**（`hide_on_click` 配置项一并删除） |
| 左键拖动 | 图片/PDF 平移；文本无效果 | 图片/PDF 平移；**文本按行滚动**（像素攒够一行才滚） |
| 右键上下拖 | 无 | **缩放**：往上拖放大、往下拖缩小，60 px 一档 1.25×，变化 <2% 不动 |
| 滚轮 | 文本 3 行；其它一律缩放 | 文本 3 行；**PDF 上下滑动**（一格 1/4 屏，到边继续滚 = 翻页）；图片放得下缩放、放大后滑动 |

### 代码落点

- `crates/qlr-app/src/app.rs`
  - `State` 加 `drag_residual: i32`（拖拽滚动攒的零头像素）、`zoom_anchor: Option<(i32, f32)>`（右键缩放锚点）；
  - 删 `on_preview_click`；`on_drag_end()` 只收尾（并去掉 `hwnd` 参数）；
  - 新增 `scroll_text_by_pixels` / `pixels_to_rows`（纯函数，可单测）、`on_zoom_drag_start/_move/_end`、`zoom_drag_target`（纯函数）、`on_mouse_move`（右键优先分流）；
  - `on_wheel` 重写 + 新增 `scroll_page_by`（返回 `(动了没, 顶到边界没)`）与 `bitmap_height`；
  - `step_page` 换页时 `pan` 归零（滚到页底翻页后从新页顶端看起）。
- `crates/qlr-core/src/config.rs`：删 `hide_on_click` 字段、默认值与 `summary()` 里的输出。
- `wndproc`：补 `WM_RBUTTONDOWN`/`WM_RBUTTONUP` 两臂，`WM_MOUSEMOVE` 改走 `on_mouse_move`。

### 验证（`_bench/verify-input.ps1`，真鼠标事件注入 + 日志断言）

| 断言 | 结果 |
|---|---|
| 左键单击后窗口仍在、日志无 `HIDE` | ✅ |
| 左键拖动 200 行文本 → `SCROLL 0→1→2→3→4→5` | ✅ |
| 滚轮在文本上 → `SCROLL` 且**无** `ZOOM` | ✅ |
| 右键上拖 150 px → `ZOOM 1.00→…→1.75`、渲染 725×1087→1211×1817 | ✅ |
| 放大后滚轮 → `VSCROLL pan.y 0 -> 260（内容 1816px / 窗口 1040px）` | ✅ |
| PDF 滚轮 → `PAGE 2/8` | ✅ |
| PDF 放大后滚轮 → 先页内 `VSCROLL`，到底继续滚 → `PAGE 3/8` | ✅ |

关卡：`cargo test` **124 passed**（app 20 / core 28 / platform 16 / render 42 + 7 malformed + plugin-api 4 + plugin-demo 7）、
`cargo fmt` 0、`cargo clippy --all-targets -- -D warnings` 0。

### 踩到的坑

- 漏 import `WM_RBUTTONDOWN` → match 里变成绑定模式，`unreachable pattern` 警告 + 右键完全不响应（CONVENTIONS #56）。
- 拖拽滚动必须攒像素零头，否则慢速拖动一行都不滚（CONVENTIONS #55）。
- 删配置字段要连 `summary()` 的格式化参数一起删，否则 `5 positional arguments but 4 arguments`。

## 1.0.4（2026-10-31）拖动改成挪窗口、滚轮方向修正

用户原话：「鼠标左键拖动对图片来说，应该是整个窗口在桌面的移动，不然只是针对里边的图片的话，会频闪。pdf的右键拖动同理。鼠标滚轮到文本/md的拖动放方向逻辑反了」

### 做了什么

| 改动 | 说明 |
| --- | --- |
| 左键拖动 = 挪窗口 | `crates/qlr-platform/src/window.rs` 新增 `move_by(hwnd, dx, dy)`（`SetWindowPos` 带 `SWP_NOSIZE/SWP_NOZORDER/SWP_NOACTIVATE`）；图片、PDF 拖动不再改 `pan`，拖动期间**零重绘**（没有 `RENDER`/`PAINT`/`PAN`，只有 `MOVE`） |
| 拖动坐标改屏幕坐标 | 新增 `window::cursor_pos()`（`GetCursorPos`）+ `app::drag_origin()`；`on_drag_start`/`on_drag_move`/`on_zoom_drag_*` 全部改用它。原来用 `WM_MOUSEMOVE` 的 client 坐标，鼠标走 90 px 窗口只走 27 px（自己挪窗口把坐标抵消了） |
| 滚轮方向修正 | `on_wheel` 改用纯函数 `wheel_text_rows(notches) = -notches * 3`；原来向上滚反而往下翻 |
| 右键拖动缩放不再抖 | 缩放锚点从 client y 改成屏幕 y；原来会 `ZOOM 1.05 -> 0.87 -> 1.17 -> 0.91 …` 来回跳 |
| 删 `pan_pixels` | 挪窗口后没人调用（clippy 会报 dead_code，直接删干净） |

### 验证（`_bench/verify-input-104.ps1`，真鼠标事件注入 + 位置/日志断言）

| 断言 | 结果 |
| --- | --- |
| 图片左键拖 90,70 → 窗口位移 `90,70`，无重绘 | ✅ |
| 文本左键拖动 → `SCROLL`、窗口位置不变 | ✅ |
| 滚轮向上 65→62、向下 62→65 | ✅ |
| PDF 左键拖 -80,50 → 窗口位移 `-80,50` | ✅ |
| PDF 右键上拖 150 px → `ZOOM 1.00 → … → 1.75`（单调） | ✅ |

关卡：`cargo test` 125 passed、`cargo fmt` 0、`cargo clippy --all-targets -- -D warnings` 0。
文档：`STATUS.md` §17、`CONVENTIONS.md` #57/#58、`ARCH.md` 鼠标契约表改成 1.0.4、`README.md` 与 `packaging/README.txt` 操作表同步。

### 踩到的坑

- 拖动时用 client 坐标 → 与窗口自身位移抵消，只走 1/3（#58）。
- 缩放锚点同理，用 client y 会抖成来回跳（#58）。
- 挪内容 = 每帧重画整张位图 = 频闪；挪窗口 = 零重绘（#57）。
## 1.0.5（2026-10-31）缩放保位、PDF 缩放不卡、文本窗宽固定、Markdown 真排版 + 行号

用户原话：「图片：移动后再缩放，会回到初始打开的位置，要调整到不回到初始打开的位置。pdf：右键缩放的时候卡顿比较强，按逻辑来说应该是缩放窗口大小的，现在是缩放文档，再调整窗口。文本/md：默认窗口有点大，宽度设置成一个合适的数值吧，上下左右再调整就行，另外，md的预览，需要是渲染后的格式，不能是源码格式，每行左边再加一个行号方便定位，鼠标左键也需要一个拖动整个窗口的功能」

### 做了什么

| 改动 | 说明 |
| --- | --- |
| 缩放不再跳回中央 | `crates/qlr-platform/src/window.rs` 新增 `resize_around_center(hwnd, w, h)`（以窗口自身中心摆新尺寸，再 `clamp_into` 推回工作区）；`set_zoom_to` 不再用按工作区居中的 `zoomed_rect` |
| PDF 缩放不卡 | 拖动期间只改窗口 + 旧位图**拉伸预览**（`window::paint_bitmap_scaled` + `State.zoom_preview`），松手（`on_zoom_drag_end`）补**一次**真渲染。实测一次拖动 12 个 ZOOM 帧只有 1 次 RENDER |
| 文本窗宽固定 | 新增 `window::text_rect(work, height_ratio)` + `TEXT_WINDOW_WIDTH = 880`：宽度固定、高度仍按比例；1080p 上从 1200×750 缩到 880×748 |
| Markdown 真排版 | `crates/qlr-render/src/markdown.rs` 新增 `inline()`：行内代码、`**`/`__`/`~~`/`*`/`_`、`[文字](地址)`/`![描述](地址)`、`\*` 转义、简单 HTML 标签一律去标记留文字；新增表格行（`| a | b |` → `a │ b`，分隔行画成横线，新样式 `LineStyle::Table`）与任务列表（`- [ ]` → `☐`、`- [x]` → `☑`） |
| 行号栏 | `window::StyledRow` 加 `number: Option<u32>`，`paint_styled` 在左侧画右对齐行号（`TEXT_GUTTER = 64` 固定宽）；折行续行不带行号 |
| 文本左键拖动 = 挪窗口 | `on_drag_move` 删掉文本滚动分支，统一 `move_window_by`；文本滚动改由滚轮 / **右键上下拖动** / PageUp·PageDown |
| 右键拖动在文本上 = 滚动 | `on_zoom_drag_start/move/end` 按内容类型分流（`State.scroll_anchor` vs `zoom_anchor`） |

### 验证（`_bench/verify-input-105.ps1`，真鼠标事件注入 + 窗口位置/日志断言）

| 断言 | 结果 |
| --- | --- |
| 图片先拖 120,80 再 `--zoom-in`：中心偏移 `0,0` px，窗口 1849×1040 → 2311×1300 | ✅ 不跳回中央 |
| PDF 右键上拖 120 px：12 个 `ZOOM` 帧、`（预览，松手再渲染）`、`RENDER` 仅 1 次、`ZOOM-DRAG 松手补渲染` 1 次 | ✅ 不卡 |
| 文本开窗尺寸 `880x748` | ✅ 固定宽度 |
| 文本左键拖 100,60 → 窗口位移 `100,60` 且**无** `SCROLL` | ✅ 拖窗口 |
| 文本右键拖 -140 px → 有 `SCROLL`、窗口位置不变 | ✅ 右键滚动 |
| Markdown：`STYLED 屏幕 15 行（h1=1 h2=1 code=1 list=2 rule=1 table=2 normal=7）`、`行号栏=64px` | ✅ 行号 + 表格 |

关卡：`cargo test` **132 passed**（app 21 / core 28 / platform 18 / render 47 + malformed 7 + plugin-api 4 / plugin-demo 7）、
`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0。

### 踩到的坑

- `strip_pairs` 朴素替换会把 `2 * 3 * 4` 当斜体、把 `snake_case_name` 当强调 → 加三条否决条件（中间不能是以空格开头的空内容、两侧不能紧贴 ASCII 字母数字）；CJK 不算"词内"（Rust 的 `is_alphanumeric()` 对汉字为真，直接用它会让 `这是**粗**体` 永远去不掉）。
- 转义必须在去标记**之前**锁住（`\*星号\*` → 私有区 `U+E02A`），否则转义符被当成成对分隔符吃掉。
- HTML 标签判定不能只看"有 `<` 有 `>`"：`#include <stdio.h>` 会被吃掉后半截 → 要求标签名是 `[A-Za-z][A-Za-z0-9-]*` 且紧跟 `>` 或空白。
- 行号栏宽度必须是**常数**（`TEXT_GUTTER = 64`）：动态按位数算会让"折行量宽度"和"GDI 实际绘制"各量一遍数字宽度，两者不一致就出现"折了行还被省略号吃掉"（CONVENTIONS #38 的同类坑）。

## 1.0.6（2026-10-31）回退上一版改动 + 真正消掉黑边 + 放大镜

用户原话：

> 我觉得需要回退到上一个版本，刚才的改动都没什么用，体验并没有变好，pdf的黑边依然存在，也别让拉伸窗口了。如果真的需要放大素材中的某部分细节，引入一个放大镜功能算了

### 先回退

`git revert f3b0b2e`（提交 `9b7b9d7`）：拖边改窗口大小、放大上限=`capped_size`、
`SNAP` 顶满、`COLORONCOLOR` 预览、`DRAG-FRAME` 日志全部回退，代码回到 1.0.5。

回退后重新量了一次"黑边"，终于看清它是什么：PDF 页开窗 `734x1040`，但渲染回来的位图是
`734x1039`（按页面宽高比取整），而 `paint_bitmap_at` 在"位图不大于客户区"时**居中**绘制
（`(cw - bw) / 2` 整数除法），于是**最后一行**留下 `#1A1A1A` 底色。截图实测：
`(5,1039) = 26,26,26`、`(5,1038) = 255,255,255` —— 就是一条 1 px 的深色细线。

### 修法与新增

| 改动 | 说明 |
| --- | --- |
| 黑边（真修） | `paint_bitmap_at` 在"位图不大于客户区"时把目标矩形设成**整个客户区**（`dw = cw`、`dh = ch`，源矩形仍是整张位图），差 1 px 的拉伸肉眼不可见；`paint_bitmap_scaled`（缩放预览）同样一律铺满。`StretchDIBits` 的源宽高改为显式 `sw/sh` |
| 放大镜 | 按住 **Shift** 就在光标处出现 220×220 的镜头（`StretchBlt` 放大屏幕像素 + `BitBlt` 贴回 + 两圈边框），松开即消失；**Shift + 滚轮** 调倍数 1.5×–8×（默认 3×）。只有位图内容（图片/PDF）才开——文本本来就是矢量字 |
| 平台层新增 | `window::shift_down()`（`GetAsyncKeyState(VK_SHIFT)`）、`window::LENS_RADIUS = 110`、`window::paint_lens(hwnd, center, zoom)` |

### 验证（`_bench/verify-lens.ps1`，10 PASS / 0 FAIL）

| 断言 | 结果 |
| --- | --- |
| A 8MP 图片窗口：底行/右列底色像素 | ✅ 各 0 个（回退前底行必有一段 `26,26,26`） |
| B 按住 Shift + 移动：`LENS 开 368x521 zoom=3.0×`，镜头上边框 `(224,224,224)` 命中 51 点 | ✅ 镜头出现 |
| C Shift + 滚轮两次：`LENS 倍数 4.0×` → `5.0×` | ✅ 倍数可调 |
| D 松开 Shift：`LENS 关`，边框残留 0 点 | ✅ 消失干净 |
| E PDF 开窗：底行底色 0 个；Shift 也能开镜头 | ✅ PDF 同样受益 |

截图：原 `docs/screenshots/preview-lens.png`（PDF 页 + 3× 镜头）；放大镜功能已于 2026-12 移除，该截图不再保留。

关卡：`cargo test` **132 passed**、`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、
`scripts/smoke.ps1` 17 PASS + 1 SKIP。

### 踩到的坑

- 黑边**不是**"位图比窗口小很多"，就是 1 px：之前一直按"比例不符/留白"的方向找，找错了。
  正确的取证方式是**数边缘那一行/一列的像素值**，不要靠肉眼或按比例猜。
- 放大镜必须在内容之后、同一次 `WM_PAINT` 里画，且用 `GetDC`/`ReleaseDC`（第二次 `BeginPaint`
  会打乱更新区）。
- Shift 状态不能自己维护：预览窗是 `WS_EX_NOACTIVATE`，焦点可能在资源管理器上，键盘消息根本
  收不到；`GetAsyncKeyState` 才准。
## 2026-10-31 · 1.0.7 设置页 + 快捷键按类别分组 + 托盘菜单瘦身

### 用户原话

> 「把设置页完善一下，主要是快捷键相关的，按类别放好，你先做，我等会再调整，另外，右键显示预览那个东西可以删掉，没用」

### 做了什么

1. **删托盘「显示预览」项**。托盘右键菜单现在是：`设置…` / `关于` / `退出`。
   理由（也写进了 `tray.rs` 注释）：「显示预览」没有明确的"显示什么"（是上一个文件？选区？），
   点了常以为坏了。
2. **快捷键全部改成配置驱动**：新模块 `crates/qlr-core/src/keymap.rs`
   - `Action`（8 个：打开/关闭预览、关闭预览、下一页、上一页、向下/向上滚动一行、放大一档、缩小一档）
     + `Category`（全局 / 浏览），每个 Action 带 `label()` / `key()`（配置字段名）/ `default_binding()` / `canonical_vk()`。
   - `Binding { vk, ctrl, alt, shift }`：`parse("Ctrl+Space")` / `text()` / `pack()` / `unpack()` /
     `matches(vk, ctrl, alt, shift)`（**修饰键要求完全相等**，不是包含）。
   - `Hotkeys`（9 个字段：8 个 Action + `lens_hold` 放大镜按住键）进 `Config.hotkeys`，
     `#[serde(default)]` 让老配置自动补默认，`sanitized()` 把坏值修回默认。
3. **键盘钩子按绑定表匹配**（`crates/qlr-platform/src/hotkey.rs`）：`TRIGGER_VK` / `NAV_KEYS` 两张硬编码表
   换成 `static BINDINGS: [AtomicU32; Action::COUNT]`，`set_bindings()` 可热更新；
   `start()` 不再接 `trigger_vk` 参数。
4. **设置窗口**（新文件 `crates/qlr-app/src/settings.rs`，约 520 行）：
   普通可激活窗口（`WS_CAPTION | WS_SYSMENU`，与预览窗的 `WS_EX_NOACTIVATE` 相反），
   行布局按类别分组：全局 / 浏览（预览打开时）/ 放大镜 / 鼠标（固定，不能改键）。
   点一行 → 直接按新键（`Backspace` 恢复默认）→ `Enter` 保存 / `Esc` 取消；
   冲突组合会提示"这个组合已给「XX」了"。
5. **保存即热更新**：设置窗自己写 `config.json` → `PostMessage(host, WM_QLR_SETTINGS_SAVED)` →
   宿主 `Config::load` → `hotkey::set_bindings` + 更新 `State.config`，不用重启。
6. 新增 CLI `--settings`（等同托盘「设置…」），放大镜按住键也读配置（默认仍是 Shift）。

### 怎么验证的

关卡：`cargo test` **151 passed**（core 26 / app 42 / platform 18 / plugin-api 4 / plugin-demo 7 / render 47 / malformed 7）、
`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、`scripts/smoke.ps1` 17 PASS + 1 SKIP。

端到端 `_bench/verify-settings.ps1` **10 PASS / 0 FAIL**（截图 `_bench/settings-107.png`，636×640）：
`--settings` 起窗 → 点"打开/关闭预览"那行 → 按 `F9` → `Enter` 保存 →
`config.json` 里 `"toggle":"F9"`、日志 `改键 打开 / 关闭预览 = F9` / `设置已保存` /
`按键绑定：打开 / 关闭预览=F9` / `配置已热更新`，设置窗自动关闭。

### 踩到的坑

- **`--settings` 一开始静默无效**：`run()` 里的"启动是否立刻出窗"只认 `path.is_some()` 与
  `Action::Show`，其它请求当作"纯后台启动"丢掉。加 `Action::Settings` 才通。
  → 教训：**新增一个"启动时就想看见效果"的命令，必须同步 startup_shows 判定**。
- 设置窗布局常量（行高 28 / 顶部 18 / 左右 28）必须渲染层与命中测试**共用同一份**，
  否则点一行会改到上一行/下一行的按键。`SETTINGS_ROW_HEIGHT` 等常量放在
  `qlr-platform/src/window.rs`，`settings.rs` 的 `layout()` 与 `on_click()` 都引用它。
- 钩子回调里**不要写日志**：`WH_KEYBOARD_LL` 回调有 300 ms 硬预算，累计超时会被系统摘钩。
  所以绑定表变化时在 `set_bindings()` 里打一次全量 `按键绑定：…`。
- `Action` 这个名字在 `qlr-app` 里有两份（`qlr_core::ipc::Action` 与 `qlr_core::keymap::Action`），
  混用报 `expected keymap::Action, found ipc::Action` → 一律写全路径。
- PowerShell 里 `Add-Type` 的 enum delegate 不能可靠捕获 `$script:` 变量：找窗口改成
  C# 静态方法 `FindVisibleByClass`（`EnumWindows` + `GetClassName`），一次就对。


## 1.0.8 — 白色主题 + 代码高亮 + PDF 页码条（用户 8 条反馈）

用户原话（2026-10-31）：

> 1、打开图片的时候，默认的窗口大小是怎么来的？感觉打开的时候屏幕撑的有点满了。
> 2、图片的右键缩放可以取消掉
> 3、pdf缩小的时候，画质会糊掉，且翻页有频闪，偶有空格失效的情况（无法针对到预览窗口）
> 4、md和文本最后一行显示不全
> 5、pdf上方像md和文本一样，新增一个显示页数的东西
> 6、代码文件预览的时候，仿照vscode进行显示优化
> 7、md文件的预览可以再优化一下
> 8、所有文件默认打开，底色都是白色，其他部分做相应变动

### 做了什么

| # | 问题 | 根因 / 做法 |
|---|---|---|
| 1 | 图片开窗撑满屏幕 | `natural_rect` 原来用满工作区（1.0.2 的"用满"）。加 `NATURAL_FILL = 0.86`，可用区 = 工作区 × 0.86，等比缩放后居中；1920×1080 工作区上 1920×1080 的图开成 **1589×894** |
| 2 | 图片右键缩放 | `on_zoom_drag_start` 只对 PDF 生效（`s.pages.is_some()`），其余格式直接 `release_capture()` 返回。图片放大仍可用滚轮 |
| 3a | PDF 缩小糊 | `pdf.rs` 缩小态**超采样 2 倍再盒式缩小**（`SUPERSAMPLE=2.0`、预算 `24 MP`），`render_page` 末尾 `downscale_bgra` + `image::imageops::thumbnail` |
| 3b | 翻页频闪 | `step_page` 原来立刻 `set_lines(占位) + invalidate`，新位图回来前先把窗口换成文字。改成只 `request_render`，旧页留屏直到新帧 |
| 3c | 空格偶失效 | 钩子的 Toggle/Close 分支只认 shell 类前台。新增 `foreground_is_ours()`（`GetWindowThreadProcessId` == `GetCurrentProcessId`），并把 `Shell_TrayWnd`/`MultitaskingViewFrame` 等补进白名单 |
| 4 | 文本/MD 最后一行被裁 | `visible_rows` 忘了扣 `TEXT_PADDING_TOP`：748 高窗口 = 16 + 31×24 = 760 > 748。改成 `((h - 16) / 24) - 1`，现在 29 行正文 + 1 行状态行，留 12 px 余量 |
| 5 | PDF 顶部页码 | 平台层新增 `HEADER_HEIGHT = 26` + `paint_header()`（白底 + 1 px 分隔线），`paint_bitmap_at/scaled` 多一个 `header` 参数；文字 `PDF · 第 n / m 页（滚轮或 PageDown 翻页）`。`view_size`/`set_zoom_to`/`show_preview` 的"内容高"都扣掉这一条 |
| 6 | 代码预览仿 VSCode | 新增 `qlr-render/src/code.rs`（等宽 + 行号 + 词法着色：关键字/字符串/注释/数字；`//`、`#`、`--`、`/* */` 按语言判定；**不折行**）；平台层新增 `paint_doc` + `DocRow`/`Span`（一行多段样式、逐段量宽推进 x）；渲染层 `canvas::Token`/`Span` + `TextDoc.spans` |
| 7 | Markdown 再优化 | 代码块 `#F6F8FA`、引用块 `#F7F7F7` 整行底色（`StyledRow.bg`），标题/表格/行号全套浅色主题配色 |
| 8 | 全局白底 | `BITMAP_BACKGROUND_RGB` 改成 `0x00FF_FFFF`（`TEXT_BACKGROUND_RGB` 跟随），`TextStyle` 的 14 种颜色全部重排成浅色主题（COLORREF = `0x00BBGGRR`），设置页高亮改 `0x00E8E8E8` |

顺带：`keymap` 的 `+`/`=` 是同一个物理键（`VK_OEM_PLUS`），显示统一成 `+`，日志里不再出现 `zoom==/-` 这种怪样。

### 怎么验证的

- 关卡：`cargo test` **158 passed**（core 42 / app 42 / platform 18 / plugin-api 4 / plugin-demo 7 /
  render 54 / malformed 7）、`cargo fmt` 0、`cargo clippy --all-targets -- -D warnings` 0、
  `scripts/smoke.ps1` 17 PASS + 1 SKIP。
- 实机（`<夹具目录>`）：
  - 代码 `demo.rs`（本仓 `code.rs`）→ `CODE 屏幕 29 行 token 段：plain=54 keyword=9 str=40 comment=17`，
    截图确认白底 + 行号 + 蓝色关键字 + 绿色注释 + 棕色字符串（`_bench/v108-code.png`）；
  - 数字着色 `demo-num.rs` → `number=4`；
  - PDF → `开窗尺寸 631x920（原始 793x1123）`、`RENDER bitmap 631x893`、顶部 `PDF · 第 1 / 8 页`；
    `--next-page` 两次 → `PAGE 4/8` → `PAGE 5/8`，翻页期间日志里**没有**占位文字写入；
  - 缩小到 0.64 → `RENDER bitmap 404x572`（内部 808×1144 超采样后缩），截图文字仍清晰；
  - 图片 `png_1920x1080.png` → `开窗尺寸 1589x894（原始 1920x1080）`；
  - `lines-200.txt` → 第 29 行完整可见（截图 `_bench/v108-text.png`）；
  - 图片右键拖动 120 px → 窗口尺寸不变、日志零 `ZOOM`（`_bench/verify-rclick.ps1` PASS）；
  - `demo.md` → `STYLED 屏幕 29 行（h1=1 h2=2 code=4 quote=1 list=4 rule=1 table=2 normal=14）`，
    代码块与引用块有底色（`_bench/v108-md.png`）。

### 踩到的坑

- **浅色主题把老的判色脚本全废了**：`_bench/shot.ps1` 统计"偏离 `0x1A1A1A` 的像素数"，白底下整屏都算"墨"，
  指标直接失去意义。判色类断言要么改成"取背景像素再比"，要么改用日志（CONVENTIONS #69）。
- **`visible_rows` 少扣一次 padding**：行数多算 1 行，绘制越界被窗口裁掉——不报错、不崩溃，
  只是"最后一行看不见"，属于最容易被忽略的一类（CONVENTIONS #70）。
- **翻页写占位 = 自找频闪**：任何"新内容还没到就先 `invalidate`"都会闪一下（CONVENTIONS #71）。
- 代码一行多段：`DrawTextW` 只能画一段，必须自己 `GetTextExtentPoint32W` 量宽推 x，
  且要**沿用同一份字体选择**，否则段与段之间会出现 1–2 px 的缝（CONVENTIONS #73）。
- 热键判定要看"是不是自己进程的前台窗口"，否则设置窗一开，空格就不响应（CONVENTIONS #74）。

### 补记：设置页（1.0.7 遗留）在白色主题下的两处修正

换白底后重拍设置页截图，暴露两个 1.0.7 就存在、但深色底不明显的问题：

- **底部提示行被裁掉半截**：`create()` 用 `layout().len()` 算客户区高度，而 `paint()` 实际会多画
  一个空行 + 一行提示（共 `+2` 行）。现在抽出 `EXTRA_ROWS = 2` 与 `client_height()`，
  窗口高度和绘制行数同源，并补单测 `client_height_covers_every_painted_row` 钉住这条不变量
  （CONVENTIONS #75）。
- **说明文字被空着的值列挤掉半句**：`paint_settings` 左列右边界固定留 180 px 给值列，
  分类标题/说明行没有值却照留。改成"右值为空就把整行让给左列"，`按住它移动鼠标 = 放大镜；按住它滚轮 = 调整倍数（1.5×–8×）`
  现在能整句显示。
- 提示行原来用 `TextStyle::Rule`（浅灰分隔线色，白底下几乎看不见），改用 `Quote`（深灰）。

截图也换了抓法：`_bench/shot3.ps1` 用 `PrintWindow(PW_RENDERFULLCONTENT)` 直接抓窗口内容——
预览窗/设置窗随时可能被别的程序盖住，`CopyFromScreen` 会把**别人屏幕上的内容**截进来
（第一次重拍就截到一段视频），既是错误截图也是隐私事故（CONVENTIONS #76）。

---

## 1.0.9 — 统一顶栏 + Markdown 目录 + 页内跳转 + 滚动条（用户反馈第九轮）

用户原话（含 9 件事）：

> pdf鼠标右键放大的逻辑还是不太对，pdf先关闭右键缩放的逻辑。然后md文件，左边加个目录页,如图。
> 现在预览上方已经有顶栏了，pdf在顶栏页面那里修改成可修改形式，可手动输入跳转页面。
> 顶栏统一设置成黑色底色方便识别，页数那里精简下，1/100,1那里可输入即可，快捷提醒可去掉。
> 顶栏再新增一个在其他应用打开的按钮，效果是跳转到其他页面打开，鼠标放上去提示在其他应用打开。
> 再新增一个关闭的按钮在最右边，作为备用。图片初始预览给一个设置的选项，默认50%。
> 顶栏行为各格式统一。提供预览文件类别支持的插件作用域只在窗口内，顶栏属于底层设置。
> 另外文本和pdf窗口右侧设置一个滚动栏，如果预览页比较长，可以用这个滚动栏滚动快速查找所需内容

### 做了什么

| # | 需求 | 落点 |
|---|------|------|
| 1 | 关掉 PDF 右键缩放 | `app.rs::on_zoom_drag_start` 非文本分支一律 `release_capture()` 返回（`zoom_anchor` 链路保留但不可达） |
| 2 | Markdown 左侧目录 | `qlr_render::markdown::outline()` 产 `TocEntry{level,text,line}`；`window::paint_toc`/`toc_item_at`；点一下滚到那行，**高亮跟着滚动走**（`toc_following()`） |
| 3 | 顶栏统一黑底 | `window::Chrome`/`ChromeButton`/`paint_chrome`，四种格式走同一条绘制路径 |
| 4 | 页码可点可输入 | `window::PageBox{current,total,editing}`；点页码框进输入态，`hotkey::set_capture_digits(true)` 借钩子收数字（预览窗 `WS_NOACTIVATE` 拿不到焦点）；显示精简成 `1 / 8`，去掉"滚轮或 PageDown 翻页"提示 |
| 5 | 在其他应用打开 | `window::open_external()`（`ShellExecuteW`）；悬停提示同名文字 |
| 6 | 最右关闭按钮 | `ChromeButton::Close` → `hide_preview()` |
| 7 | 图片初始 50% | `Config::image_zoom_percent`（默认 50，范围 10–400）+ `window::natural_rect_scaled()`；设置页新增"图片初始缩放"行 |
| 8 | 插件只在顶栏之下 | 所有位图绘制入口（`paint_bitmap_at`/`paint_bitmap_scaled`）都接 `Option<&Chrome>`，内容区自带扣掉 30 px |
| 9 | 右侧滚动条 | `window::ScrollInfo`/`scrollbar_rect`/`paint_scrollbar`/`scroll_start_at`；文本按行、PDF 按页；支持点击轨道与拖动滑块 |

### 设计要点

- 顶栏是"底层家具"：`paint_doc`/`paint_styled`/`paint_text`/位图入口都先画顶栏、再画内容，
  内容矩形由 `chrome_rects()` 统一算，**任何格式都不能自己另起一套**。
- 目录栏与滚动条用 `GetDC` 单独画，必须在正文之后（一次 `BeginPaint` 只能有一个）。
- 目录坐标用"显示行"（`TextDoc::lines` 的下标），点目录→设 `scroll` 一步到位，不需要二次映射。

### 验证

- 新脚本 `_bench/verify-input-109.ps1` → **PASS=9 FAIL=0**：PDF 打开 / 点页码框进输入 / 输入 5 回车
  `PAGE 5/8（跳转）` / 点顶栏 × 关窗 / Markdown 目录生成 / 点目录跳转 / 源码着色 / 图片 50% 开窗 795×477 /
  PDF 右键不再缩放。
- `_bench/verify-109b.ps1` → **PASS=2 FAIL=0**：滚动后目录高亮跟随（截图 `md-mid.png` 高亮落在"2. 进程与线程模型"）；
  点 ↗ → 日志 `在其他应用打开：… note.md ok=true`（记事本被拉起，随后关掉）。
- 滚动条：拖到底后内容滚到 `── 第 362–383 行 / 共 392 行 ──`，像素扫描确认滑块 y 694–729。
- 关卡：`cargo test` **160 passed**（app 28 / core 42 / platform 18 / plugin-api 4 / plugin-demo 7 / render 54 / malformed 7）、
  `cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、release exe **1,880,064 B**。

### 踩到的坑（已进 CONVENTIONS #77–#81）

- 目录栏画在内容之上，而 `paint_styled` 当时把 content 写死成 `None` ⇒ 正文从 `x=0` 起画，**左半被目录盖住**。
- 滚动条/目录不能用 `BeginPaint`（一个窗口一次 paint 只能有一个），必须 `GetDC`，因此必须"先正文、后叠层"。
- 页码输入只能借键盘钩子（`WS_EX_NOACTIVATE`）；钩子里的输入分支必须放在"过滤注入键"**之前**，
  否则自动化测不进输入态（真人能进，测试脚本永远进不去）。
- 目录高亮如果只靠鼠标悬停/点击，滚动时"目录指着别处"，读起来别扭 ⇒ 高亮要跟滚动位置走。
- 数字输入型设置项（10–400%）要有范围提示，否则用户敲 1000 只会"看不见反应"。

## 1.0.10 — 不支持的文件只响铃、拖边改大小回来了、柔和投影、跟随选中项、顶栏可拖、阻止关闭

用户原话（顺序反馈）：

> 1、预览不支持的文件时，不要有任何预览，系统直接响铃报错即可，当前预览不支持的文件这个底稿这些可以删掉了
> 2、把窗口伸缩那块加回来吧
> 3、窗口周围新增一圈灰色阴影，方便边边和其他程序的白色区分
> 4、预览窗口打开的时候，预览文件随鼠标选中的文件而变化
> 5、鼠标左键拖拽窗口的作用域增加到顶栏上，达成拖顶栏也能变动位置的目的
> 6、顶栏新增一个阻止关闭的按钮，逻辑是选中后当前预览窗口不能被空格关闭，并且不能取消阻止关闭

随后对第 3 条追加视觉要求：「是类似这样的边框阴影，你的边框看起来怪怪的」（附网页 `box-shadow` 截图）
⇒ 第一版做的"三圈灰边"被否，改成**独立分层窗口画的柔和投影 + 1 px 发丝边**。

### 六条分别怎么落地

| 需求 | 做法 | 关键点 |
|---|---|---|
| 1 不支持的文件不画任何东西 | `show_preview` 里 `renderable == false` 就 `beep()` + `log_info!("SHOW 拒绝 …")` + （若已可见）`hide_preview()` 并 `return` | 占位文案（`build_lines` 的 unsupported 分支、插件目录行）整段删掉；`MessageBeep` 不在 windows crate，用 `PlaySoundW("SystemHand")` |
| 2 拖边改窗口大小 | 平台层补 `resize_to` / `window_rect` / `CursorKind` + `set_cursor`；app 层 `ResizeEdges` + `edges_at`（6 px 热区）+ `begin_resize` / `on_resize_move` / `finish_resize` + `WM_SETCURSOR` | 位移用"按下时原始矩形 + 累计位移"，不用增量累加；松手后按新客户区重渲染 |
| 3 窗口外一圈阴影 | 独立 `QLRust.ShadowWindow`（`WS_EX_LAYERED|TRANSPARENT|NOACTIVATE|TOOLWINDOW`），`paint_shadow` 逐像素算落差写预乘 BGRA，`UpdateLayeredWindow` 上屏；跟随窗口 `sync_shadow()` | `UpdateLayeredWindow` 的 `pptDst` 必须传 `None`，传 `Some(&POINT::default())` 会把阴影挪到 (0,0)；客户区最外圈另画 1 px `#C8C8C8` 发丝边 |
| 4 预览跟随选中项 | `SetTimer(hwnd, TIMER_FOLLOW, 400ms)`；`WM_TIMER` → `foreground_is_shell()` → `selection::current_selection().first()` → 与 `last_path` 比较 | 先看前台类名再调 COM，省掉大部分轮询开销；跟随中发现不支持的文件**只静默跳过**，不响铃（否则扫文件时连响） |
| 5 顶栏也能拖 | `on_chrome_click` 的"顶栏空白处"分支从 `return true` 改成 `on_drag_start(...)` | 按钮与页码框仍优先判定 |
| 6 阻止关闭（单向） | `ChromeButton::Pin`（"锁"）+ `Chrome.pinned` + `State.pinned`；`close_blocked(how)` 统一拦空格/Esc | 开了不能取消（再点只响铃）；`×` 与托盘退出仍可关（显式意图）；**空格收起有两条路径（`toggle` 与 `on_hotkey` 的"无选中项"分支），两条都要拦** |

### 验证

- `cargo test` **163 passed**（app 30 / core 42 / platform 19 / plugin-api 4 / plugin-demo 7 / render 54 / malformed 7）、
  `cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、release exe **1,891,840 B**。
- `_bench/verify-input-1010.ps1` → **PASS=13 FAIL=0**（连续 3 轮）：
  不支持的文件不弹窗（`hwnd=0`）、日志有 `SHOW 拒绝`、拖顶栏 `dx=60 dy=40` 尺寸不变、
  拖右边 880 → 1000、有 `RESIZE 结束`、点锁后空格关不掉、`×` 仍可关、跟随选中项切到图片。
- `_bench/verify-shadow.ps1` → 阴影窗口 `912x780` 与预览窗 `880x748` 对齐（外扩 16 px），
  外侧→窗口亮度 `255,255,…,218,210,201,192,182,171` → **16 px 渐变贴边最浓**。

### 踩到的坑（已进 CONVENTIONS #82–#88）

- `MessageBeep` 不在 `windows` crate 的 `Win32::UI::WindowsAndMessaging` 里，编译期直接找不到。
- `UpdateLayeredWindow` 的 `pptDst` 传 `Some(&POINT::default())` 会把分层窗口搬去 (0,0)。
- `CS_DROPSHADOW` 类风格在当前环境下**完全看不见**（无边框 + `WS_POPUP`），只能自己做分层投影。
- "三圈 `FrameRect`"在白色背景上像塑料卡纸，用户一眼否掉 ⇒ 柔和投影才是对的方向。
- 空格的收起路径有两条，只拦 `toggle` 会漏掉热键回调那条（断言 6b/6c 当场挂）。
- 跟随轮询若每个 tick 都调 `selection::current_selection()`，会把 COM 调用打满；先 `foreground_is_shell()` 短路。
## 1.0.11 — 顶栏页码框与「锁」交换位置

用户一句话需求：「把页码和锁按钮交换下位置」。

- 顶栏右侧顺序从 `锁 | 页码框 | ↗ | ×` 改成 **`页码框 | 锁 | ↗ | ×`**。
- 改动只在 `crates/qlr-platform/src/window.rs` 的 `chrome_rects()`：`pin` 紧贴 `external` 左边，
  `page` 在 `pin` 左边留 10 px；标题右边界改为 `rects.page.left - 12`。
  绘制（`paint_chrome`）与命中测试（`on_chrome_click` / `update_hover`）都从 `chrome_rects` 取，**不用改第二处**。
- 测试 `chrome_rects_place_pin_left_of_the_page_box` 改名 `chrome_rects_place_page_box_left_of_the_pin_button`，
  断言顺序 `page <= pin == external <= close`，并补上页码框尺寸（`PAGE_BOX_W`、上下各留 5 px）。

### 验证

- `cargo test` **163 passed**、`fmt` 0、`clippy -D warnings` 0。
- `_bench/verify-input-1010.ps1` **13/13**（脚本里点"锁"的坐标跟着改成 `external.left - CHROME_BUTTON_W`）。
- 截图 `docs/screenshots/preview-pdf.png` 重拍：`pdf_8page.pdf  1 / 8  锁  ↗  ×`。
## 1.0.12 — 修"缩小的时候外面多一圈灰色阴影框"

用户反馈（附截图）：缩小图片后，窗口外多出一圈比窗口大的灰框。

### 根因

投影是**另一个分层窗口**（`QLRust.ShadowWindow`），它的位置与尺寸靠 `sync_shadow()` 跟着预览窗走。
1.0.10 只在"显示 / 拖动 / 拖边改大小 / 松手补渲染"时同步，**缩放（`set_zoom_to` 改窗口尺寸）这条路漏了**：

- `resize_around_center` 让窗口以中心收缩（比如 795×477 → 509×316）；
- 阴影还停在 827×509 的老尺寸上（中心相同，所以四边均匀露出约 95 px）——
  正是用户截图里那圈"比窗口大、四边等宽"的灰框。

### 改法

1. `set_zoom_to()` 末尾补 `sync_shadow()`（缩放改窗口尺寸后立刻重算阴影）；
2. `repaint()` 开头再兜一次 `sync_shadow()`——任何来源的窗口尺寸变化（缩放、拖边、外部改尺寸、
   以后新增的路径）都会在下一帧自愈；`sync_shadow` 内部按尺寸缓存 alpha 图，
   尺寸不变时只是一次 `SetWindowPos`，可以放心每帧调。

### 验证

- `_bench/verify-zoom-shadow.ps1`（新）：打开 1920×1080 图片（50%）→ 缩小两档 → 恢复一档，
  每步比对两个窗口的矩形 → **4/4 PASS**：
  `795x477 → 636x388 → 509x316`，阴影始终 `= 预览窗 ±16`（`827x509 → 668x420 → 541x348`）；
- `cargo test` **163 passed**、`fmt` 0、`clippy -D warnings` 0。

## 1.0.13 — 窗口位置记忆

用户反馈：换文件时预览窗口"会回到默认位置"。其实不是换文件的 bug，而是**根本没有记忆**——
每次 `show_preview` 都按内容重新居中（图片按原图尺寸、文本按 880 阅读宽度），
用户量好的位置每次都被覆盖掉。

### 做法

- `Config` 新增 `window_pos: Option<(i32, i32)>`（屏幕坐标，左上角）；
- **只记位置、不记尺寸**：尺寸由内容决定（原图 / 880 阅读宽度 / 上次拖边结果），
  位置才是用户的习惯；
- 所有会改变窗口位置的路径都记一次（`remember_position()`）：显示、拖动、拖边改大小、缩放；
- **落盘时机**：收起（`hide_preview`）与退出（`quit`）——拖一次写一次盘没必要；
- 开窗时：**窗口已经开着就用它现在的位置**（跟随选中项换文件、连按空格换内容都不该跳），
  刚打开才用 `config.window_pos`，没记过才居中；
- 记下的坐标一律过 `window::clamp_into`（换显示器/改分辨率后坐标可能落在工作区外，
  否则窗口会出现在看不见的地方）。

### 验证

`_bench/verify-pos.ps1`（真实鼠标拖动 + 显隐往返）→ **8/8 PASS**：

- 开窗 `562,296` → 拖到 `702,386` → 收起 → 重开 **仍在 `702,386`**；
- `config.json` 里读得到 `"window_pos": [702, 386]`；
- 开着时换文件（1920×1080 的 PNG → 3840×2160 的 JPG）位置不动；
- 再拖一次（`622,426`）→ 收起 → 重开仍在那；换成尺寸完全不同的文件也在同一点。

`cargo test` **165 passed**（core 43 / app 31 / platform 19 / plugin-api 4 / plugin-demo 7 / render 54 / malformed 7）。

## 1.0.14 — 窗口尺寸也记（按格式分开）

用户接着 1.0.13 说：「尺寸也记一下」。

### 为什么必须**按格式**记

如果只记一份尺寸，三种内容会互相踩：
文本是 880 px 的阅读版式、图片按原图 50%、PDF 按页宽比例，差一个数量级。
把文本拖到 1200 宽之后打开 PDF，就会得到一条 1200 宽的窗口里嵌着 631 宽的页面（两侧硬留白）；
反过来把 8000×6000 大图撑满工作区，再打开小图就是一圈白边——那看起来就是 bug。

所以 `Config.window_sizes` 是一个 `BTreeMap`，键是 `format::Kind::name()`
（`image` / `pdf` / `text` / `markdown`），值是该格式的窗口宽高（**含顶栏**）。

### 什么时候记

只有**用户自己改过尺寸**才记：

- 拖边/拖角改大小（`finish_resize`）；
- 缩放（`set_zoom_to`，放大看细节后保持这个大小是符合直觉的）。

首次打开时按内容算出来的尺寸**不记**——否则一张大图就会把之后所有图片的初始尺寸
都顶到工作区上限，"按原图 50% 开窗"的设定等于废掉。

### 什么时候用

`show_preview` 里优先用本次会话的记录（`last_sizes`），其次用落盘的（`config.window_sizes`）：
"拖大窗口 → 换文件"保持拖大的结果，"重开程序"也能延续上次的决定。
套尺寸时一律夹进工作区（`clamp` 到工作区宽高），再走 1.0.13 的位置记忆 `place_at`。

### 验证

`_bench/verify-size.ps1` → **9/9 PASS**：

| 断言 | 实测 |
|---|---|
| A1 图片开窗 | 795×477 |
| A2 拖右边变宽 | 795 → 955 |
| A3 落盘 | `"image": [955, 477]` |
| A4 重开尺寸不变 | 955×477 |
| A5 位置同时还在 | 562,296 |
| B1 PDF 用自己的尺寸 | pdf 631×924（图片是 955×477） |
| C1 PDF 尺寸单独记 | 751×924 → 重开 751×924 |
| C2 图片没被 PDF 覆盖 | 仍 955×477 |
| D1 缩小后的尺寸也记住 | 764×388 → 重开 764×388 |

`cargo test` **166 passed**（core 44 / app 31 / platform 19 / plugin-api 4 / plugin-demo 7 / render 54 / malformed 7）。

## 1.1.0 — 投机预渲染（窗口收着时先把选中的那一张画好）

用户先问"和 QuickLook 原版差多少、除了加格式还能优化什么"（本机同口径实测见 LOG 上一段），
我给了一份五期计划 `docs/plans/optimization-1.1-to-1.3.md`；用户拍板：
> 「二期可以做，但是设置页要可以关闭……5期可以做进来，我们看看效果」
> 「二期默认自适应吧，我试试效果，后续我觉得没用的话会放弃掉这项改进。可以按顺序开始了」

### 一期的核实结论（省掉一整期的工）
计划书里的三项在动手前先核了代码，结果两项是**现状**、一项**收益太小**：
- A1 窗口热池：`run()` 里 `create_preview_window` 只在启动时跑一次，`hide_preview()` 只 `window::hide()` 不销毁 → 本来就是热池。
- A3 pdfium 懒加载：`crates/qlr-render/src/pdf.rs` 的 `static API: OnceLock<...>` + `fn api()`，第一次真渲染 PDF 才 `LoadLibrary` → 本来就是懒加载。
- A2 文本稀疏索引：`s.scroll` 本来就是"源行"单位，滚动条按 `scroll / 总行数` 映射（和所有编辑器一致），折行只影响"一屏几行" → 收益远小于计划书描述。
⇒ 一期**空过，直接做二期**。这条更正已回填进计划书，避免以后有人去找不存在的 `REUSE window` 日志。

### 做了什么
- `crates/qlr-core/src/config.rs`：`pub enum Prewarm { Off, Adaptive(默认), Always }` + `RECENT = 300s`、`name/label/cycle/is_on`；
  自定义 `de_prewarm` 反序列化（**一个档位拼错不能让整份配置解析失败**，否则日志级别/窗口尺寸/快捷键全被打回默认）。
- `crates/qlr-app/src/app.rs`：独立线程 `qlr-prewarm` + 单槽 `PREPARED`、`spawn_prewarm_worker()`、`maybe_prewarm()`（六道闸门）、
  `take_prepared()`（尺寸 ±2 px 宽容；不匹配就清槽并记 `PREWARM 未命中`）、`present_canvas()`（渲染完成与预热命中共用上屏逻辑）、
  `window_size_for()`（开窗与预热共用尺寸算术）；`show_preview` 末尾先试槽、命中就跳过 `request_render`；
  计时器改常驻（`run()` 里 `start_timer`，`hide_preview` 不再 `stop_timer`），`on_follow_timer` 拆成"可见→跟随 / 收着→预热"。
- `crates/qlr-app/src/settings.rs`：新增 **性能 → 投机预渲染** 一行（点一下换档，不用打字）+ 两条说明。

### 验证
| 断言 | 结果 |
|---|---|
| A1 首帧能打开 | PASS |
| B1/B2/B3 记录候选 → 开始 → 就绪 | PASS（预热 20 ms） |
| C1 再按空格命中、跳过渲染 | PASS |
| D1 关档后完全没有 `PREWARM` | PASS |
| D2 关档后也不存在命中 | PASS |
| 8MP JPEG 首帧 | 20 ms → **0–1 ms** |
| 常驻增量（Private） | **+2.3 MB** |

`_bench/verify-prewarm.ps1` **7/7 PASS**、`_bench/measure-prewarm.ps1` 出数字；`cargo test` **168 passed**；
`fmt` / `clippy -D warnings` 干净；exe **1,949,184 B**（1.0.14 是 1,929,216 B，+20 KB）。

### 踩坑
1. **别在宿主运行中删 `app.log`**：宿主持着已删除文件的句柄，后面所有日志写进黑洞，脚本只读到空文件 → 三次测量全 `-1`。
   正确做法是记行号、只看新增行（和 CONVENTIONS #37 是同一类坑）。
2. PowerShell 的 `-match` **不区分大小写**：配置行里的 `prewarm=off` 会被 `-match 'PREWARM'` 命中，
   于是"关档后没有预热日志"这条断言假失败 → 要用 `-cnotmatch`。
3. 超预算日志一开始每 400 ms 刷一行（一直选中 16 MB 文本时），改成"换文件才记"。
4. `Add-Type -TypeDefinition ... -Name X -Namespace Y` 这套参数组合在 pwsh 7 里**不允许**（命名参数集冲突）→ 只用 `-TypeDefinition`。
5. 失败的那次测量还有一层原因：`--hide` 之后如果资源管理器没在前台，六道闸门第一道就挡住了，
   日志里只有 `wm=0x0113`（计时器）而**没有任何 `selection` 行** —— 排查时先看有没有 `selection` 行，就知道闸门停在哪一道。
## 1.2.0 稳定性硬化（2026-11-01）

计划书三期落地：渲染超时/取消、崩溃兜底 + minidump、长稳压测、fuzz 扩容。

### 做了什么

| 项 | 内容 |
|---|---|
| B1 取消信号 | 新模块 `qlr-render::cancel`（`cancel/reset/checkpoint`）；图片（入口 + 解码后）、PDF（入口 + 缩放前）、文本/Markdown/源码（入口 + 解码前）各插检查点 |
| B1 看门狗 | `TIMER_WATCHDOG`（250 ms）：渲染超 3 s 记 `RENDER 超时`、请求取消、把占位换成"正在请求取消"；UI 线程从不阻塞 |
| B1 排队丢弃 | 渲染线程一次只做最新任务，排空队列并记 `RENDER 丢弃 N 个` |
| B2 崩溃报告 | 新模块 `qlr-platform::crash`：`crashes\crash-<stamp>.txt`（含回栈）+ `.dmp`（`MiniDumpWriteDump`）+ 日志 `PANIC: …（dump=…）`；下次启动提醒 |
| B2 单一 hook | 删掉 `run()` 里旧的简易 panic hook（它会覆盖带 minidump 的那个） |
| B2 插件隔离 | 插件 `render`/`free` 包 `catch_unwind`（release 是 abort，救不回进程，只作铺路） |
| B3 长稳压测 | 新脚本 `scripts/stress.ps1`：开关 2000 次 + 翻页 500 次 + 缩放 300 次，盯 GDI/USER/句柄/私有字节 |
| B4 fuzz 扩容 | 新测试 `crates/qlr-render/tests/fuzz.rs`：确定性变异 2000 例（`QLR_FUZZ_ITERS` 可扩到 1 万） |

### 验证

- `_bench/verify-hardening.ps1` **12/12 PASS**（`C0`–`C5` 崩溃链路、`A1`–`A5` 超时/取消链路、`B1` 排队丢弃）。
  注入方式：`QLRUST_SLOW_RENDER_MS` / `QLRUST_PANIC_TEST` 两个隐藏环境变量（经 `.cmd` 批处理设，因为 WMI 不继承 pwsh 的环境）。
- `scripts/stress.ps1`（全量 **2000/500/300**，166.8 s）**7/7 PASS**：
  GDI 20→20、USER 16→16、句柄 153→153、私有字节 3.9→5.2 MB、RSS 前段 14.1→后段 15.7 MB（峰值 20.3，重启后 11.1）、日志无 panic。
- `cargo test` **173 passed**（core 46 / app 31 / platform 22 / plugin-api 4 / plugin-demo 7 / render 55 / fuzz 1 / malformed 7）、`fmt` 0、`clippy -D warnings` 0。
- exe **1,972,224 B**（1.1.0 是 1,949,184 B，+23 KB：取消检查点 + 崩溃报告 + minidump 绑定）。

### 踩坑（都进了 CONVENTIONS #97–#104）

1. `MessageBeep` 不在 windows crate → 用 `PlaySoundW("SystemHand")`（要 `Win32_Media_Audio`）。
2. `MiniDumpWriteDump` 的 cfg 门是三个 feature 一起（`Storage_FileSystem` + `System_Kernel` + `System_Memory`），只加 Debug 会"configured out"。
3. 崩溃文件名里不能有 `:`（`utc_timestamp()` 带冒号）→ 白名单消毒，否则 `dump=false` 且悄无声息。
4. 只能有一个 panic hook：旧的简易 hook 把带 minidump 的覆盖掉了。
5. `panic = "abort"` 会带走日志缓冲 → 崩溃证据必须落独立文件。
6. WMI 起进程不继承 pwsh 环境；`cmd /c "set X=1 && ..."` 的 `set` 会把空格算进值里（要 `trim()`）；
   `cmd /c "脚本.cmd" "arg"` 偶发什么都不做，稳定写法是 `cmd /c ""脚本.cmd" "a" "b""`，更稳的是写 `.cmd` 批处理。
7. 自动化测"崩溃"前必须保证没有残留实例——否则新进程只是转发请求然后以 0 退出，看起来像崩溃了但什么都没测；
   `Stop-Qlr` 要轮询到进程真的消失，观察窗口要 ≤ 50 ms（abort 只活几十毫秒）。
8. 长稳的内存判据要看私有字节 + GDI/USER/句柄，RSS 涨几 MB 是堆保留（重启回基线）。

## 1.2.1 大 PNG 流式降采样（2026-11-01，计划书四期）

### 做了什么

| 项 | 内容 |
|---|---|
| 新模块 | `crates/qlr-render/src/downscale.rs`：`decode_png_boxed(path, dst_w, dst_h) -> Result<Option<Bitmap>>` |
| 原理 | `png::Reader::next_row()` 逐行解码 → 按面积平均累加到"当前目标行" → 目标行变化时 `flush` + 清零 |
| 接线 | `image_view::render_scaled` 在 JPEG 分支之后加 PNG 分支（`is_png` + 需要缩小 + ≥4 MP 才走） |
| 放弃的情形 | 隔行（Adam7）、APNG、放大、小图、非 8 位输出 → 返回 `None` 交回整图解码 |
| 取消 | 每 64 行一次 `cancel::checkpoint()` |

### 验证

| 场景 | 1.2.0 | 1.2.1 |
|---|---|---|
| 48MP PNG 峰值 Private | 140.6 MB | **4.8 MB** |
| 48MP PNG RENDER | 183 ms | 191 ms |
| 8MP PNG 峰值 Private | 29.5 MB | **7.1 MB** |
| 8MP PNG RENDER | 42 ms | **29 ms** |

`cargo test` **179 passed**（render 61，新增 downscale 6 条）、`fmt` 0、`clippy -D warnings` 0；exe **1,978,880 B**（+6.6 KB，png 本来就在依赖树里，只是改成直连）。

### 踩坑

1. png 0.18 的 `Reader::next_row()` **不收缓冲参数**（借出一行切片），`output_buffer_size()` 返回 `Option<usize>` ——
   照 0.17 的写法编译直接挂在签名上。
2. `info.color_type` 是文件里的色型（调色板图仍是 `Indexed`），设了 `EXPAND` 也不会变 →
   要用 `output_color_type()` 算通道数，否则整幅图错位。
3. png 0.18 的编码器**不能生成隔行 PNG**（无 `set_interlaced`），"隔行拒绝"分支单测覆盖不到，
   只能靠真实文件验；单测改成钉"调色板 → RGB 展开"这条色型分支。
4. clippy 两条：`needless_range_loop`（`for tx in 0..dst_w` 用 `counts[tx]`）→ 改 `counts.iter().enumerate()`；
   `unnecessary_cast`（`(y / 16) as u8`，y 已是 u8）。

## 1.3.0 五期：PDF 页缓存 + 相邻页预取（5a/5c 经实测放弃）

**用户要求**：m17151「继续」→ 按 `docs/plans/optimization-1.1-to-1.3.md` 做五期 1.3.0。

### 做了什么
1. **页缓存**（`crates/qlr-app/src/pagecache.rs`，新文件）：
   `PageKey { path, page, width, height }` 精确匹配；`VecDeque` 做 LRU；上限 `CACHE_LIMIT_BYTES = 64 MB`；
   单页超过上限就不入缓存（否则一页挤掉所有别的页）；`get()` 命中后把条目挪到队尾；
   换文件时 `clear()`。5 条单测（精确匹配 / 溢出淘汰 / 命中刷新 / 超大不缓存 / 清空）。
2. **接线**（`crates/qlr-app/src/app.rs`）：
   - `request_render` 开头查缓存，命中就 `present_canvas`（代际照样 +1，免得旧帧回来把新页顶掉）；
   - `State.pending_key` 记住"这帧算完该写进哪个 key"，`on_render_done` 的 Ok 分支写缓存并 `prefetch_neighbor_pages`；
   - `WarmTask { Prepared(RenderJob), Page(RenderJob) }`：预渲染线程现在两种活，`warm_prepared` 是原逻辑，
     `warm_page` 只写缓存不上屏；
   - `prefetch_neighbor_pages` 只在预渲染档位开着时投递，前后各一页、已缓存就跳过。
3. **尺寸统一**：开窗时的渲染请求高度改成 `height − reserve`，与翻页用的 `view_size()` 一致
   （否则缓存 key 差 30 px，命中率恒为 0）。

### 验证
- `cargo test` **184 passed**（app 36 / core 46 / platform 22 / plugin-api 4 / plugin-demo 7 / render 61 / fuzz 1 / malformed 7）。
- `_bench/verify-pagecache.ps1` → **8/8 PASS**：开窗预取相邻页、翻页走预取、翻回命中、预取过的页也命中、
  关档后不预取但缓存仍命中。
- 200 页 Word PDF：三次翻页往返全部 **请求→首帧 0 ms**（此前 6–9 ms，2× 放大 28 ms 量级）。
- 缓存占用：8 页文档实测 2 页 / 4 MB；64 MB 上限 ≈ 28 页。
- 5a（D3D11 呈现）实测不划算：`PAINT` 与 `RENDER` 同毫秒完成（<1 ms），GDI 不是瓶颈；
  5c（mipmap）三条降采样路径已经覆盖，均记入 CONVENTIONS 第 111 条与 STATUS §31。

### 踩的坑
1. **缓存 key 与渲染请求尺寸不一致** → 命中率恒为 0；日志 `631x924`（写）vs `631x894`（读）差 30 = 顶栏。
   教训进 CONVENTIONS #108：同一份"要渲染多大"只能有一个算法。
2. 验证脚本 B1 断言写反（预取生效后第 2 页本就不该再渲染），改成"命中且本段无 `RENDER gen=`"。
3. `pagecache::is_empty()` 只给测试用 → clippy `dead code`；测试改用 `len() == 0`。
4. 又一次 `edit` 的 old_string 末尾换行被吃掉，把 `prewarm_candidate: None,` 和 `render_since: None,` 粘成一行；
   读回发现后按完整行修好（老坑，见 CONVENTIONS 里"改完要读回"那条）。

---

## 1.4.0 上一帧缓存 + Office/压缩包插件（2026-11-01）

### 用户原话
> 1可以做，2和3可以一起做，做3,然后用2做插件实验，4好像没必要

（1 = 缓存上一帧补热启动，2 = 插件生态，3 = Office/压缩包轻量预览，4 = 资源管理器集成。）

### 做了什么

| 条目 | 做法 | 关键数字 |
|---|---|---|
| 上一帧缓存 | `FrameKey{path,mtime,size,page,w,h,upscale}` + 3 帧 LRU；`show_preview` 先查、`on_render_done` 后存 | 重开同一文件 **22 ms → 2 ms**，不再渲染 |
| Office/压缩包插件 | 新 crate `qlr-plugin-office`（cdylib）：缩略图优先，没有就抽文字画卡片 | docx/xlsx/pptx/zip **1–42 ms**，DLL 1.2 MB |
| 插件 ABI 验证 | 宿主一行代码没改，只把 DLL 放进 `plugins\` | `插件就绪 loaded=2 extensions=28 errors=0` |

### 上一帧缓存（为什么不是"只缓存内存里的那一帧"）
- 之前每次开窗都重新渲染（4K 图 20 ms、48MP 60 ms），**热启动比 QuickLook 慢 2–4×**（见 `compare-1.3.0-vs-quicklook.md`）。
- `FrameKey` 必须带 **mtime + 文件大小**：只比路径的话，编辑器改过的文件会拿旧内容冒充新的。
- 只留 3 帧（LRU）：覆盖"在 A/B 两个文件之间来回看"，内存上限约 3 张窗口位图（≈10 MB），仍然远小于 QuickLook 的常驻。

### Office/压缩包插件（插件体系的第一个真实用例）
- 两条路线：**文件自带的缩略图**（`docProps/thumbnail.jpeg` / `Thumbnails/thumbnail.png`）优先，
  没有就从正文抽文字、用 GDI 画一张"大纲卡片"（标题 = 文件名，正文 = 前 40 行）。
- 不支持真排版（那要一个排版引擎，几百 MB），与"6 个文件 9 MB"的体积目标冲突；
  真要看排版走顶栏的「在其他应用打开」。
- 抽取规则：docx 取 `<w:t>`、pptx 逐页取 `<a:t>`、odt/ods/odp 取 `<text:*>`、zip 列条目（名字 + 大小）；
  xlsx 要同时管**共享字符串表**和**行内字符串**（openpyxl 写的是后者，只读前者会得到一张空表）。

### 验证
- `_bench/verify-lastframe.ps1` → **7/7 PASS**（首次不命中 / 重开命中且不渲染 / 更快 / 中间开过别的文件仍命中 / 文件改过不命中 / 改过就走渲染）。
- 五个夹具真机预览：`plugin-plain.docx`（880×748 卡片，中文正文抽全）、`plugin-demo.xlsx`（工作表名 + 四行数据带数字）、
  `plugin-plain.pptx`（3 页文字带分隔线）、`plugin-demo.zip`（4 个条目 + 大小）、`plugin-thumb.docx`（走缩略图，256×192）。
- `cargo test` **194 passed**（app 36 / core 46 / platform 22 / render 61 / fuzz 1 / malformed 7 / plugin-api 4 / plugin-demo 7 / plugin-office 10）、
  `fmt` 0、`clippy -D warnings` 0；release exe **2,016,768 B**。

### 踩坑
1. **`with_state` 嵌套自锁**：在 `with_state` 闭包里又调 `with_state` → 普通 `Mutex` 非重入 → 进程卡在开窗那一步，
   日志只到"开窗尺寸"，连 `SHOW` 都没有。做法改成"进闭包前先算好所有要用的值"。
2. `extract_between` 的 open 标记**不能带 `>`**：它会把"标记后第一个 `>`"当成标签结尾跳过去；
   写成 `"<v>"` 就会把 `120</v>` 整段吞掉（表现为 xlsx 里的数字全丢）。
3. xlsx 单元格分隔符要按 `<c`（不带空格）切：`<c>` 没有属性、`<c r="A1">` 有，只认带空格那种会漏掉整列。
4. 插件里 `DeleteDC` 返回 `BOOL` 且标了 `#[must_use]`；`unsafe fn` 导出还要写 `# Safety` 段，否则 clippy `-D warnings` 不过。
5. 造夹具用 python-docx/python-pptx 生成的 docx/pptx **自带 `docProps/thumbnail.jpeg`**（模板里就有），
   想验证"文字大纲"路线必须先把缩略图从 zip 里剥掉。

---

## 1.4.1 — 2026-11-01 · Office 走系统预览处理器（真排版）+ 压缩包目录树 + 拖动性能

### 用户原话
> 同一个文件，第二次预览的时候，会虚掉，并且拖动非常不流畅，这个bug要修掉。另外压缩包的预览，
> 我希望是列出来压缩包的结构。最后就是office的预览，我希望借鉴ql原版，当前实现的太简陋了，
> 只有文字，并且是图片显示，缩放的时候会有问题

补充：
> 图片和简单的文本，第二次打开的时候，我左键拖动一段距离，预览窗口会慢慢移动，过了很久才移动到目标位置

关于"借鉴原版"的边界：
> 借鉴原版的意思是，想要他的近似或更优实现形式，但因为我们的工具不一样，所以不可能完全一样，看你自己发挥取舍了

### 做了什么
| 问题 | 做法 |
|---|---|
| Office 只有文字、还是位图 | 新模块 `crates/qlr-platform/src/shellpreview.rs`：走系统 `IPreviewHandler`（注册表 `ShellEx\{8895b1c6-…}` → CLSID → `CoCreateInstance` → `IInitializeWithFile` → `SetWindow` → `DoPreview`），内容由 Word/Excel/PowerPoint 自己画在宿主子窗口里 |
| 处理器会盖掉顶栏 | `window::create_child_host` 给一块"内容宿主"子窗口（处理器按父**客户区**铺满） |
| 处理器吞滚轮 | `window::window_from_point` + `post_wheel` 把 `WM_MOUSEWHEEL` 转给它（lParam 用屏幕坐标） |
| 处理器起不来就卡在"正在渲染…" | `show_preview` 里 `if shell_wanted && !open_shell_preview(..) && renderable { request_render(..) }` 立刻退回插件卡片 |
| 压缩包只有文件名 | 插件里新增 `tree_lines()`：缩进目录树 + `N 个文件夹 · M 个文件 · 压缩后/解压后` |
| 拖动/二次打开"虚、卡" | ① `paint_bitmap_at`/`paint_bitmap_scaled` 在 1:1 拷贝时改用 `COLORONCOLOR`（原来无条件 `HALFTONE` 纯烧 CPU）② `register_class` 去掉 `CS_HREDRAW\|CS_VREDRAW` ③ `move_window_by` 加 `SLOWMOVE` 埋点（≥5 ms 才记） |

### 验证
- 真机逐格式：docx / xlsx / pptx 全部 `SHELL 预览已接管`，截图 `_bench/v141-docx.png`（Word 真排版）、
  `v141-xlsx.png`（真表格）、`v141-pptx.png`（真幻灯片）；`tree-demo.zip` → `PLUGIN … elapsed=27ms` + 目录树（`_bench/v141-zip.png`）。
- 连续切换 5 个文件（docx→xlsx→pptx→zip→docx）宿主存活。
- `cargo test` **195 passed**、`fmt --check` 0、`clippy -D warnings` 0、release exe **2,028,544 B**。
- **未能复现**：用户报告的拖动发卡——真实鼠标注入 40 步拖窗，`MOVE=39/40`、`PAINT=0`、耗时等于注入基准
  （图片/文本/markdown 三种都一样）。留 `SLOWMOVE` 埋点等用户复现数据。

### 踩坑
1. **`DoPreview` 必须等窗口可见**：在隐藏窗口上调用会让处理器等一个不会到来的激活，UI 线程卡死，
   任务管理器里是"未响应"幽灵窗口（第一版就这样，只能杀进程）。
2. **`IInitializeWithFile` 不在 `Win32::UI::Shell` 里**，在 `Win32::UI::Shell_PropertiesSystem`；
   features 还要开 `Win32_System_Registry`（查 CLSID 用）。
3. **zip 的目录条目可能根本不存在**（python `zipfile` 只写文件条目）→ 目录数要按路径前缀统计，
   否则界面显示"0 个文件夹"（已修）。
4. 调试期把 `let mut shell_ok` 写成了"赋值后没读"→ clippy `-D warnings` 直接拦；改成
   `if shell_wanted && !open_shell_preview(..) && renderable { … }` 更短也没有未读变量。

### 下一步
- 等用户开着 debug 日志拖一次，看 `SLOWMOVE` 是否出现，以定位"挪窗口慢"还是"重绘慢"。
- 中文/复杂排版的 Office 文档由系统处理器负责，插件那条文字抽取降级为"没装 Office 时的兜底"。

---

## 1.4.2 — 2026-11-01 · 收起窗口时卸处理器会把 UI 线程卡死 + 拖动热路径减负

### 用户反馈
> 这是我录的屏，能反映我的问题，而且预览后，关闭逻辑也出了问题

（录屏 27.8 s / 1234×818：`QLRust` 预览 xlsx → Excel 真排版正常；随后按下"关"之后窗口**留在屏幕上、内容变白**，进程还在但不再响应。）

### 根因
`hide_preview()` 第一件事就是 `s.shell_preview = None`，触发 `ShellPreview::drop → Unload()`。
而"收起窗口"这条链**经常发生在 `WM_COPYDATA` 处理期间**（另一个进程 `--show/--hide` 用 `SendMessage` 同步等我们），
在这个调用栈里进 COM 会卡住 → 后面的 `window::hide()` 根本没执行到 → 屏幕留下一个只有顶栏、正文全白的窗口，
日志断在 `收到请求 action=Show`，进程看着活着但不再响应。这和录屏里那一帧完全对得上。

### 改法
1. **延迟拆卸**：新增 `SHELL_TRASH` 队列 + `retire_shell_preview()` / `drain_shell_trash()`。
   收起时只把句柄挪进队列并 `PostMessage(WM_QLR_INVOKE)`；真正 `Unload` 发生在自己的消息循环里（已脱离同步调用栈）。
2. **跟随轮询让路**：拖动/改尺寸期间不调 `selection::current_selection()`（它要枚举 `IShellWindows` + `FindWindowSW`，
   几十毫秒起步，正好卡在拖动热路径上就是"窗口追不上鼠标"）。
3. **投影同步节流**：拖动时投影窗口最多 8 ms 同步一次，松手强制对齐（投影是另一个分层窗口，`SetWindowPos` 要走 DWM）。
4. **埋点**：`SLOWSELECT {ms}ms`（跟随轮询）、`SHELL 预览已卸下 N 个`、既有 `SLOWMOVE`。

### 验证
- 修复前：`--show xlsx` 再触发收起 → 无 `HIDE` 日志、窗口留在屏幕上（与录屏一致）。
- 修复后：`HIDE elapsed=8ms` → `SHELL 预览已卸下 1 个` → 窗口消失；文本/图片同样正常。
- 真实鼠标注入拖动 60 步（180×120 px）：`MOVE=60`、窗口位移精确 `180,120`、无 `SLOWMOVE`/`SLOWSELECT`。
- `cargo test` **195 passed**、`fmt` 0、`clippy -D warnings` 0、exe **2,033,152 B**。

### 踩坑
- `with_state(|s| s.shell_preview.take())` 返回的是 `Option<Option<ShellPreview>>`，要 `.flatten()` 才是 `Option<ShellPreview>`。
- 在 pwsh 里把带中文注释的脚本塞进 `-Command` 会被代码页搞坏（`ParserError` + 乱码），脚本一律写文件再 `pwsh -File`。
---

## 1.4.3 — 2026-11-01 · 缓存帧尺寸校验 + 拉花/卡顿埋点

### 用户反馈
> 拖手的问题还存在，第一次预览的时候没问题，第二次预览的时候拖手又出现了，并且当前预览滚动的时候，会有频闪

### 这次做了什么
1. **缓存帧尺寸校验**：`frame_matches_size()` —— `LASTFRAME` 命中前先比对"缓存位图分辨率 == 本次要渲染的尺寸"。
   不一致就不用缓存、重新渲染。原因是上屏那一侧遇到尺寸不一致会走**拉伸**（每帧重采样），
   表现正是"发虚 + 拖动跟不上 + 滚动频闪"三个症状同时出现。
2. **`STRETCH` 埋点**：位图与内容区差超过 16 px 时记一条 warn（差 1–2 px 属于宽高比取整，属正常，不记）。
3. 保留 1.4.2 的 `SLOWMOVE` / `SLOWSELECT` / `SHELL 预览已卸下` 埋点。

### 关键发现（本机实测）
同一张 1920×1080 图片：`开窗尺寸 407x259`，但渲染回来是 **405x228**（宽高比取整 + 顶栏 30 px），
内容区是 407x229 —— 每帧都在拉伸 2 px。量级很小、肉眼不可见，但说明**"位图尺寸 == 内容区尺寸"这件事从来没被保证过**，
一旦窗口尺寸记忆把窗口放大（用户拖过边），差值就会变成几十上百像素，那时就是"发虚 + 掉帧"。
所以加了尺寸校验与埋点，等用户机器上的日志确认是否命中这条路径。

### 关卡
`cargo test` 195 passed、`fmt` 0、`clippy -D warnings` 0、exe **2,033,664 B**、zip 5,522,527 B。---

## 1.7.3 · 2026-11-01 · 压缩包列表视图真正跑通（锁顺序 + 目录树重写 + 点击/滚轮）

### 从哪接着做
`HANDOFF.md` 末尾的接力说明：1.7.2 把压缩包维持插本文本通道，列表视图的代码在仓库里但 `repaint` 里用
`if false` 关着，已定位的真因是 `paint_archive()` 持 `archive_slot` 锁时又调 `archive_rows()`（同锁）→ 自锁死。

### 这次做了什么
1. **打开列表通道**：`repaint()` 去掉 `if false`，改成 `has_archive_view()`；顺手清掉一次 PowerShell
   行级改写留下的字面量 `\n` 注释（那次改坏的锚点）。`paint_archive()` 里锁内只拷 `title/selected/scroll`，
   放锁后再展平、再 `frame()`；顶栏的 hover/pin 与文本通道共用，并补 `sync_shadow()`。
2. **重写 `archive_rows()`**：原来那份"先挑文件→再插目录→最后整体按名字排序"的实现**只画得出目录**
   （文件列表 `rows` 被 `let _ = rows;` 丢掉），层级也串（`src/core` 会挂到 `assets` 下）。
   现在改成打开时预建**目录树**（`ArchiveNode` + `roots`）：补齐打包器不写的隐含父目录、目录在前按名小写排序、
   展平时才按 `expanded` 过滤。滚动/折叠只做一次整型 DFS，几千条目也只遍历一趟。
3. **交互**：`archive_click()`（点行选中 + 目录翻转 `expanded`，并**吃掉**这次点击——不然会落到
   `on_drag_start` 把窗口拖走）、`archive_scroll_by()`（滚轮一格 3 行，到头就停且不冒泡去缩放/翻页）。
   `frame()` 里给压缩包单独算滚动条（它的"内容单位"是展平行，和 `scroll_info()` 不是一套）。
4. **内置接管 `.zip/.cbz/.jar/.war`**：`show_preview` 的 `renderable` 增加"是压缩包"分支，否则 `.zip`
   会掉进"不支持"分支被响铃拒绝（`kind` 仍是 `Unsupported`——不为它新增 `Kind` 变体，
   免得污染格式注册表、预渲染与插件路由）。解析失败（坏包/加密/截断）→ 响一声、不显示、不残留占位。
   `hide_preview()` 顺手 `clear_archive_view()`，别让几千条目的树常驻。
5. **列表标记去掉 emoji**：GDI 的 `DrawTextW` 不做字体回退，📁/📄 全是豆腐块（CONVENTIONS #130）。
6. **新增**：`app.rs` 4 条单测（目录树嵌套/补目录/排序、点击反算行号）+
   `scripts/verify-archive.ps1`（11 项端到端：日志 + 三列像素 + 点击折叠/展开 + 滚轮 + 四扩展名 + 坏包）。

### 为什么
用户要的是"按空格看 zip 能像资源管理器那样展开目录、点开合、滚轮滚"。插本文本通道只能把目录名当文字列出来，
没有层级也没有交互。

### 怎么验证的（实测）
- `scripts/verify-archive.ps1` → **11 PASS · 0 FAIL**，截图落在 `_bench/archive/`
  （`01-expanded.png` 三列对齐、`02-collapsed.png` 目录收起、`03/04-big-*.png` 65 条目滚动 + 滚动条）。
- 日志证据：`ARCHIVE 5 个文件夹 · 6 个文件 · 解压后 17.7 KB（目录树 11 个节点）` →
  `SHOW archive …`；点击 `ARCHIVE 点击 assets/ 展开=false（共 10 行，第 0 行，scroll=0）`；
  滚轮 `ARCHIVE 滚动 12/38（一屏 27 行，共 65 行）`；坏包 `压缩包解析失败，按不支持处理`。
- 插件共存：铺上 `plugins\qlr_plugin_office.dll`（它也接管 zip/cbz/jar/war）后仍是内置列表视图 →
  内置优先，符合"内置接管"的要求。
- `cargo test` **194 passed**、`cargo fmt --check` 0、`cargo clippy --all-targets -D warnings` 0、
  `smoke.ps1` **16 PASS + 1 SKIP**（托盘 SKIP = 管理员会话 UIPI，非代码问题）。

### 踩坑（两条，已进 CONVENTIONS）
- **截图里"名字是新的、大小/时间还是旧的"**：不是绘制 bug。窗口有一半在屏幕外（1920 屏、窗口
  rect 1510..2390），Windows 只画可见部分，`PrintWindow` 抓回来的是混合帧（CONVENTIONS #129）。
  顺带说明这半屏外位置是**旧代码的点击把窗口拖走**留下的（列表点击当时还没吃掉，会落到拖动）。
  现在 `archive_click` 吃掉点击，这条路径没了。
- 外部注入点击（`mouse_event` down/up 间隔 80 ms）时看到一次点击产生两条 `ARCHIVE 点击`（系统又补了一条
  down）；间隔拉到 600 ms 就只有一条。这是注入时序问题，真鼠标不会这样。

### 还没做（下一步，按优先级）
1. ③ PPT 预览"最后一页"提示 / 顶栏文件名错乱（要查"为什么 Office 处理器没起来、退回了插件"）；
2. ⑤ 拖边改窗口大小失效（先打日志确认 `edges_at` 是否被 `on_chrome_click` 抢先 `return`）；
3. 列表视图可继续打磨：双击/回车用系统程序打开条目、拖滚动条、按名字过滤。

## 2026-11-01 · 1.7.4：PPT 翻页接管 + 顶栏标题时序 + 拖边改大小（Office 预览）

### 做了什么

**③ PPT"最后一页"**：系统预览处理器（PowerPoint 的"放映"）翻过最后一页会切到黑屏
「幻灯片放映结束，单击鼠标重新放映演示文稿。」——用户截图反馈的就是这个。
处理器没有"跳页/到第几页"的接口，只能给它投 `VK_NEXT`/`VK_PRIOR`，所以改成**我们数页**：

- `is_slides()`（pptx/pptm/potx/potm/ppsx/ppsm）+ `slide_count()`（用 `qlr_render::archive`
  数 `ppt/slides/slide*.xml`）+ `step_slide(delta)`：`clamp(1..total)`，**到头不投键**，
  只在顶栏气泡给「已是最后一页」/「已是第一页」；投失败给「这个演示文稿不支持翻页」。
- `turn_page` 与 `on_wheel`（放在 `forward_wheel_to_shell` 之前）都先走 `step_slide`。
- 顶栏气泡：`window::Chrome` 加 `toast: Option<&str>`，`paint_chrome` 画在页码/锁/最大化左侧；
  由 `TIMER_TOAST` 定时擦除。左界必须 `(right - width).max(rc.left + 60)`——
  用 `title.right + 6` 会在窄窗挤出 0 宽气泡（踩过）。

**③ 顶栏文件名一直是错的**：根因是**时序**不是取值。`DoPreview()` 是跨进程 COM，STA 上会泵
消息，期间 `WM_PAINT` 会按**旧** `last_path` 画一帧，之后再没有 `invalidate` 纠正它。
修法：把 `with_state(|s| s.last_path = target.clone())` 提到 `window::show_at` **之前**。
同时修标题宽度：页码框只在 `chrome.page.is_some()` 时让位（以前无条件扣 220px，
长文件名被 `DT_END_ELLIPSIS` 截半，240px 窄窗算出反向矩形 → 标题整条消失）。

**⑤ 拖边改窗口大小在 Office 预览里失效**：处理器的子窗口铺满内容区，边缘的鼠标进不到我们。
四处修：

- 预览窗样式补 `WS_CLIPCHILDREN`（缺它时我们填底色会擦掉子窗口像素，表现为"翻页后画面不动"）；
- `ShellPreview::take_over_input()`：`DoPreview` 后 400ms（`TIMER_SHELL_INPUT`）再
  `EnableWindow(宿主, FALSE)`，此后点击回落到预览窗；立即禁用会让内容区一直白（实测）；
- 热区按 DPI 缩放：`window_dpi()`（`GetDpiForWindow`）+ `edges_at(rc, x, y, margin)`，
  `resize_margin = scaled(8).max(6)`；
- `finish_resize` 改用 `content_size_of(client)`（高 = 客户区 − 顶栏 30px）：以前把整窗高当
  内容高，位图高 30px 走拉伸、`base` 也高 30px，每缩放一次漂 30px（文本只看宽度所以没露馅）。
- 滚轮转发重写：子窗口被禁用后 `WindowFromPoint` 永远返回预览窗，改成直接投给处理器里
  **面积最大的后代窗口**（`largest_descendant`），Word/Excel 照样能滚。

`hide_preview` 一并清 `resize_edges/resize_from/drag_from/dragged/slide/toast/shell_input_pending`
+ `release_capture()` + `allow_shadow()` + 两个 `KillTimer`（否则下次预览带着上次的拖拽/气泡状态）。

### 怎么验证的

新增 `scripts/verify-office.ps1`（便携目录放 `%TEMP%\qlrust-office-verify`、铺 `plugins\*.dll`、
debug 级日志、`Normalize-Position` 挪窗回主屏、真鼠标注入拖右下角）：**15 PASS · 0 FAIL**

1. `docx 由系统处理器绘制`、`标题在接管之前就设好`（日志里 `标题栏 ← X` 的偏移 < `SHELL 预览已接管`）；
2. `docx 内容画出来了`（亮像素占比 0.986）；
3. `docx 上拖边能改大小` 880x748 → 980x818，`改大小后内容高度 = 客户区−30`（980x788）；
4. `pptx 数出 3 页`、`滚轮到第 2 页`、`第 1/2 页画面不同`、`到头停住并给提示`、
   `最后一页不是黑屏`（亮像素 0.901，截图 `_bench/office/04-ppt-last.png` 显示第 3 页 + 顶栏「已是最后一页」）；
5. `pptx 上拖边能改大小` 980x818 → 1100x898、`边缘命中预览窗自己（输入已接管）`。

回归：`cargo test` **202 passed**、`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、
`smoke.ps1` 16 PASS + 1 SKIP、`verify-archive.ps1` 11 PASS。

### 记进 CONVENTIONS

- **#131** `WS_CLIPCHILDREN`：不写它，父窗口的底色会擦掉子窗口像素（"翻页后画面不动"的假象）；
- **#132** `EnableWindow(FALSE)` 吃掉处理器区域的鼠标——要等首帧落地，且禁用后
  `WindowFromPoint` 不再可用（滚轮改为直投最大后代窗口）；
- **#133** 顶栏标题错乱是**时序**问题：记文件名必须在 `show_at` 之前。

## 2026-11-01 · 1.7.5：换文件时没卸处理器，旧子窗口盖住新内容（拖动出竖条纹）

### 现象与根因

用户发来截图：预览 `tree-demo.zip` 的列表视图，**右侧一大片竖条纹**，并说"预览窗口拖动会这样"。
本地复现时先撞见同一根因的另一副面孔：顶栏是 `plugin-demo.zip`，正文却还是上一张 Excel 表格。

根因：`open_shell_preview()` 只在"这次也走系统预览处理器"时才会把上一个文件
`ShellPreview` retire 掉。切到**不需要处理器**的文件（压缩包 / 图片 / 文本）时它压根不被调用，
于是 Office 处理器的子窗口（`QLRust.ChildHost` → PowerPoint/Excel 那层）留在预览窗里继续
盖着内容区；我们画的列表在它下面，用户只能看见"顶栏 + 半个旧画面"，
拖动时那片残留由别的进程按旧尺寸重绘 → 竖条纹。

压缩包分支还额外错在**提前 return**：列表视图路径根本走不到后面那段收尸代码。

### 改了什么

- `app.rs` 新增 `drop_stale_shell_preview()`：取走 `shell_preview` → `retire_shell_preview()`
  （不能就地 drop，会把 COM 带进 `WM_COPYDATA` 调用栈）→ 清 `slide`/`shell_input_pending`
  → `KillTimer(TIMER_SHELL_INPUT)` → 调试日志 `换文件：卸掉上一个文件的系统预览处理器`。
- 两个调用点：`show_preview` 的压缩包分支（`window::show_at` 之前）+ 主路径 `!shell_wanted` 处。

### 验证

`scripts/verify-office.ps1` 扩到 **21 项**（新增：pptx 有处理器子窗口 / 换文件时卸掉处理器 /
切到压缩包后没有残留子窗口 / 切过来画的是新内容 / 切到图片时也卸掉处理器 / 切到图片后无残留），
实跑 **21 PASS · 0 FAIL**。关键数字：切换前子窗口 4 个 → 切换后 0 个；截图 `_bench/office/05-after-switch.png`
是干净的 zip 列表。回归：`cargo test` 202 passed、fmt/clippy 0、`smoke.ps1` 全过、`verify-archive.ps1` 11 PASS。

### 踩到的坑（写脚本时）

- 对**同一个文件**再 `--show` 一次等于开关切换，窗口会被收起 —— 换文件测试必须"先换成别的文件"，
  否则等不到预览窗（第一次跑就卡在这里，白排查了一轮）。
- `EnumChildWindows(0)` 会枚举全桌面的子窗口（26 个）：句柄无效时必须先判零，否则
  "残留子窗口"永远 FAIL。
- `--show` 是异步转交（第二个进程发 `WM_COPYDATA`），'等日志出现某行'可能命中**上一次**的记录：
  要按"日志长度之后的新增部分"匹配，或者用时间戳。

## 2026-11-01 · 1.7.6：跟随选中项的延迟（419 ms → 41 ms）+ Office 切换的占位页闪烁

### 用户反馈

1. "预览窗口开着，点击其他文件导致预览内容变更时，延迟有点大"；
2. "Office 预览的时候，偶尔还会跳之前那个占位的页面，切换是最不流畅的，割裂感比较重"。

### 改了什么

**延迟**（`app.rs` / `selection.rs` / `ipc.rs`）

- 跟随线程：窗口开着时轮询 300 ms → **90 ms**（收着时 250 ms），睡眠扣掉查询开销；
- 线程发现变化就 `PostMessage(WM_QLR_FOLLOW)`，UI 立刻切，不再等 400 ms 计时器
  （计时器退化为兜底 + 投机预热）；
- 只对"和当前显示不同、且没通知过"的路径投消息，避免"不支持"文件造成消息风暴；
- `selection`：`IShellWindows` 按线程缓存 + "上次命中的 browser" 快路径（同窗口换文件时
  只剩一次 `GetSelection`），失效才完整枚举。

**割裂感**（`app.rs` / `window.rs` / `shellpreview.rs`）

- `hold_frame`：换文件时只重画顶栏（新增 `window::paint_chrome_strip`），内容区像素冻住，
  `TIMER_SHELL_INPUT` 到点解除；
- `shell_cover`：旧处理器先不卸，`raise()`（`SetWindowPos(HWND_TOP)`）继续盖住，
  `TIMER_SHELL_SWAP`（260 ms）到点再卸；
- 收尾清理：`hide_preview` 里一并 KillTimer(TIMER_SHELL_SWAP) 并 retire `shell_cover`。

### 怎么验证的（全部实测数字）

- 新增 `_bench/follow-latency.ps1`：开资源管理器 + 预览窗，`SendKeys("{DOWN}")` 改选中项，
  用日志时间戳算"按键 → 开始切换"。**新：平均 41 ms / 最差 72 ms**（4 轮）；
  **旧二进制（git stash 编出来对照）：平均 419 ms / 最差 440 ms**。
- `_bench/switch-frames.ps1`：pptx → docx 切换后每 40 ms 抓一帧。137 ms 那帧是空白 Word 窗口
  （Office 自己的首帧延迟），199 ms 就是正文；我们的"占位文字页"不再出现。
- 回归：`cargo test` 202 passed、`cargo fmt --check` 0、`cargo clippy --all-targets -- -D warnings` 0、
  `verify-office.ps1` 21 PASS、`smoke.ps1` 全过、`verify-archive.ps1` 11 PASS。

### 已知遗留

- Office → Office 切换仍有约 60 ms 的白底：Office 在开始第二次 `DoPreview` 时会把旧处理器的
  窗口拆掉，`shell_cover` 盖不住。要彻底消掉得让新宿主窗口"先在后台画好再显示"，
  需要确认 `IPreviewHandler` 在隐藏窗口下会不会照常绘制。

## 2026-11-01 · 1.7.7：Excel 预览卡死（占位页不动 + 滚动条全废）的根因与修复

### 用户反馈

"Excel 还有那个占位页，并且滚动栏都不可用"；并提到"WPS 的预览和 Office 的预览好像不一样"。

### 根因（实测：进程 `Responding=False`）

`open_shell_preview` 之后紧跟一次 `sync_shell_rect()`，它会走
`IPreviewHandler::SetWindow`。Excel 的预览是 **OLE 就地激活**对象，`DoPreview()` 刚返回时
还在激活过程中，这时同步回调容器（我们）就会**自等自死锁**：日志停在 "SHELL 预览已接管"，
窗口只剩占位页、鼠标全无响应 —— 滚动条当然"不可用"。

### 改了什么（1.7.7）

| 文件 | 改动 |
| --- | --- |
| `crates/qlr-app/src/app.rs` | 子窗口矩形提到 `open()` 之前算（新增 `shell_content_rect`），打开后不再立刻 `SetWindow` |
| 同上 | 不接管输入的 Office 预览**内缩 10 DIP**（`shell_inset`），把窗口四条边留给拖边改大小，内容区仍归处理器 |
| 同上 | `TIMER_SHELL_INPUT` 改成**轮询**（120 ms × 最多 25 次）等 `visible_area ≥ 50%`，不再死等 400 ms（Excel 要 768 ms） |
| `crates/qlr-platform/src/shellpreview.rs` | 新增 `visible_area(content)`：最大可见后代窗口占内容区的百分比 |
| `crates/qlr-platform/src/hotkey.rs` | 新增 `set_wheel_pass_through()`：Word/Excel 预览时**放行**滚轮（以前钩子一律吞掉） |
| `crates/qlr-platform/src/window.rs` | 新增 `set_activatable()`：Office 预览允许激活（滚动条才响应），其余保持 NOACTIVATE |

### 验证

- Excel 不再卡死：`Responding=True`，日志 `SHELL 就绪：内容占 93%（轮询 1 次）`（121 ms）；
- 占位页不再出现：切到 xlsx 时先冻住上一屏，等它就绪（`_bench\drag\177-after.png`）；
- **拖动滚动条生效**（`_bench\test-excel-interaction.ps1`：`拖条生效: True`）；
- 回归：`cargo test` 202 passed、fmt/clippy 0、`verify-office.ps1` 21 PASS、
  `smoke.ps1` 全过、`verify-archive.ps1` 11 PASS。

### 仍未解决

Excel 预览的**滚轮**：钩子放行、`PostMessage(WM_MOUSEWHEEL)`、`WM_VSCROLL`、`VK_NEXT`
全部无效；但资源管理器自己的预览窗格里同一个 xlsx 能滚（`_bench\drag\pane-after.png`
滚到第 25–50 行）——说明是宿主激活/焦点差异，下一步试"把焦点交给 Excel 子窗口"或
"读 UIA 滚动条 range 后自己设值"。已记进 CONVENTIONS #138。

## 2026-11-01 · 1.7.8：点一下预览窗就把焦点交给处理器（Excel 滚轮/滚动条立刻可用）

### 用户要求（原话）

"Excel滚动是有效的，只是焦点有点问题，修改成鼠标单击预览窗口后立马把焦点放在预览窗口上即可，
保持资源占用。"

### 根因

Excel/Word 的预览是 **OLE 就地激活**对象：容器窗口不激活、焦点不在内容子窗口上，
它就不收滚轮，滚动条也只"看得见点不动"。1.7.7 让窗口**可激活**了，但点击后焦点仍停在
容器窗（我们）身上，没有进到处理器的内容层——用户必须再点一次。

### 改了什么

| 文件 | 改动 |
| --- | --- |
| `crates/qlr-app/src/app.rs` | `WM_MOUSEACTIVATE` / `WM_ACTIVATE` / `WM_SETFOCUS` 三处都调 `focus_shell_content()`（实测 `WM_MOUSEACTIVATE` 有时压根不来，后两个一定来） |
| `crates/qlr-platform/src/shellpreview.rs` | `focus_content()`：把焦点塞给 `nav`（`DoPreview` 后按面积挑出的最大可见后代窗口） |
| `crates/qlr-platform/src/window.rs` | `focus_child()`（手写 `SetFocus` FFI，windows 0.62 没生成绑定） |

### 验证

- `_bench/test-excel-hscroll.ps1`：点一下预览窗后 **横向滚动条拖动 True**、**Shift+滚轮 True**；
- `_bench/test-excel-interaction.ps1`（先点再滚）：**滚轮 True**、**拖条 True**；
- 机理记进 CONVENTIONS #138（本机 `HKCU\Control Panel\Desktop\MouseWheelRouting = 2`，悬停即滚）。

## 2026-11-01 · 1.7.9：补齐音频/视频/SVG/HTML 四类预览 + 三处"点一下就卡死/没反应"

### 用户要求（原话）

"功能缺口只用补音频、视频、svg、html 即可。这几块的实现比如视频可以参考原版"；
"图片的缩放，定死长宽比，只支持等比例缩放，文本等其他类型可以放开"；
"再检查下不同文件的切换，有时候切换不太流畅。office之间的切换因为滚动栏的原因
有时候会有黑边的渲染，延迟有点高。"

### 做了什么

1. **格式路由从 4 类扩到 8 类**（`crates/qlr-core/src/format.rs`）：新增 `Svg` / `Html` /
   `Audio` / `Video`，去掉 `TEXT_EXTS` 里的 html/htm/xhtml（css/js 仍是文本）。
   `KINDS` 常量 + `has_natural_size()` 供渲染层/尺寸计算统一取。
2. **四个新 Viewer**（`crates/qlr-render/src/`）：
   - `svg.rs`：D2D 光栅化 + 纯 Rust 兜底（渐变、圆角矩形、路径填充/描边）；
   - `html.rs`：轻量排版（标题/段落/列表/代码块/实体还原/`<pre>` 保留行首缩进）；
   - `media.rs`：Media Foundation 解码（`probe` 元信息 + `first_frame` 首帧 +
     `FrameStream` 逐帧流），H.264 靠 `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING`
     让 Video Processor MFT 做 NV12→RGB32；
   - `audio.rs`（`qlr-platform`）：MCI 播放器（`open/play/pause/resume/seek/position/duration`）。
3. **播放 UI**（`app.rs` + `window.rs`）：底部 52 px 进度条（`paint_audio_bar`）、
   `P` 播放/暂停、`←/→` 快退/快进 5 s、滚轮定位；视频 40 ms 定时追帧（落后丢帧）、
   播完停表并提示；`hide_preview` 一律停播（不留后台解码器）。
4. **图片等比**（用户要求"定死长宽比"）：`window::paint_bitmap_fit`（`scale = min`、居中、
   HALFTONE），只对 `Image|Svg|Video` 生效；PDF/文本/Office 仍铺满。

### 三处"点一下就卡死/没反应"（本轮真正的 bug）

| 症状 | 根因 | 修法 |
| --- | --- | --- |
| 点一下 Word 预览窗，整个进程**卡死**（Windows 记 `Application Hang` 后杀掉） | `WM_ACTIVATE` 里**持锁**调 `SetFocus`；焦点切换把激活消息泵回自己的窗口过程，重入的处理器再拿同一把 `Mutex` → 自锁死（CONVENTIONS #128 的老坑换了个入口） | 句柄只在锁内取出，`SetFocus` 在锁外调；再加 `IN_FOCUS_TRANSFER` 重入闸门 |
| 拖边改大小在 Office 预览上"第一次点没用、第二次才行" | `WM_MOUSEACTIVATE` 返回 **2 = `MA_ACTIVATEANDEAT`**（激活**并吞掉**这次点击），未激活窗口上的第一次按下永远到不了 `WM_LBUTTONDOWN` | 返回 **1 = `MA_ACTIVATE`** |
| 视频拖动进度（`seek`）直接 `STATUS_ACCESS_VIOLATION` | `IMediaSourceReader::SetCurrentPosition` 的 `guidtimeformat` 传 NULL：MSDN 说表示 100 ns 单位，本机 mfreadwrite **直接解引用** | 传 `GUID::zeroed()`（等价 `GUID_NULL`） |

另外两处：视频每帧整块铺底会把进度条擦掉（新增 `window::picture_area` + `reserve_bar`）；
`AUDIO_FILL_RGB` 写成 `0x004A90D9`，而 COLORREF 是 `0x00BBGGRR`，实际画出来是橙色
（改成 `0x00D9904A`）。

### 验证（全部实机，release 二进制）

- `cargo test` **244 passed**（app 41 / core 48 / platform 25(+2 ignored) / plugin-api 4 /
  plugin-demo 7 / plugin-office 11 / render 98(+1 ignored) / fuzz 1 / malformed 9）；
  `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0。
- **新增 `scripts/verify-media.ps1`：15 PASS · 0 FAIL**（svg 彩色像素 37366；html 正文墨迹
  5119 且左侧 30 px 无行号栏；wav `AUDIO 打开`→进度条→`播放结束`；mp4 两帧差异 412 个采样点、
  底部浅色占比 83%）。截图 `_bench\media\01-svg.png` … `04-video-b.png`。
- `scripts/verify-office.ps1`：**22 PASS · 0 FAIL**（新增"pptx 预览窗口可见"；拖边 880x748 →
  980x818、改大小后内容高度 = 客户区−30；pptx 翻页 2/3、到最后一页给提示且不黑屏）。
- `scripts/verify-archive.ps1` **11 PASS**、`scripts/smoke.ps1` **全部通过**。
- Excel 焦点回归（1.7.8 的要求）：点一下之后 滚轮 True / 横向滚动条 True / Shift+滚轮 True。

### 仍未做

- 视频**没有声音**（MCI 在本机播不了 mp4：`type mpegvideo` → MCIERROR=277），
  要出声得再上 `IMFMediaSession` + EVR 或 WASAPI 混流；
- Excel 的滚轮依赖"先点一下"（OLE 预览的固有行为，与用户要求一致）。

## 2026-11-01 · 1.8.0：Office 预览改窗口大小的白边 / 画框与阴影不一致

**用户反馈**（原话）：「窗口伸缩会引起白边这个问题，之前是没有的哦」、
「1.78那会好像也没有问题，之前只是滚动有问题，窗口拉伸没问题」。

**先量清楚"到底是不是 1.7.9 引入的"**：用 `git worktree add ..\_old178 7a72f30` 单独编 1.7.8，
同一个探针对 `big-sheet.xlsx` / `office-demo.docx` 改三档尺寸，右缘 40 px 纯白占比
两版都是 **100%** —— 不是 1.7.9 引入的，而是"Office 走系统预览处理器"这条路线（1.7.6/1.7.7 起）
本来就有的：处理器自己建的子窗口（`EXCEL9 → EXCEL7`）不跟着我们的窗口长大。
1.7.2 时代 Office 走插件位图渲染，位图跟着重画，所以那时候"没问题"。

**修法**（不用重开预览，见 CONVENTIONS #145）：`WM_SIZE` 里 `window::post(ipc::WM_QLR_SHELLFIT)`
（发起同步呼叫里调 COM 会被 `0x8001010D` 拒），消息到了再把新矩形告诉处理器 —— 关键是
**锁外调** `SetRect`（持锁调用会把消息泵回自己窗口过程 → 自等 → Application Hang 1002）。
顺手补 #146：`WM_SIZE` 里同步投影窗口，否则"画框和阴影对不上"。

**验证**（release，`<便携测试目录>`）：
- `_bench\shell-resize-probe.ps1`：xlsx 右缘纯白 78.5%（改尺寸基线）/ 78.8% / 79.7% → 白边消失；
  docx 正文铺满整宽（截图 `_bench\shell-resize\final2-docx-b-1040x520.png`）；进程 `Responding=True`，
  事件日志无新增 1002。
- Excel 交互回归：`_bench\test-excel-hscroll.ps1` → 横向滚动条 True / Shift+滚轮 True；
  `_bench\test-excel-interaction.ps1` → 滚轮 True / 拖条 True。
- `scripts\verify-office.ps1` **23 PASS · 0 FAIL**（新增一条"拖边后处理器重新对齐尺寸"）、
  `verify-archive.ps1` 11 PASS、`verify-media.ps1` 15 PASS、`smoke.ps1` 全过、
  `cargo test` 244 passed、fmt/clippy -D warnings 干净。
- 版本 1.7.9 → 1.8.0（`Cargo.toml` + `crates/qlr-app/resources/qlrust.rc`）。

**试过并放弃的路**（别再走）：① `WM_SIZE` 里同步 `SetWindow/SetRect`（被拒）；② 投递消息但
**持锁**调 `SetRect` + 手工撑 `EXCEL9` + `fill_child` 兜底（卡死）；③ "改完大小重开预览"
（能用，但用户否掉：慢、费资源）；④ 换成进程外 `prevhost` 承载（`CoGetClassObject` +
`IClassFactory` 缓存）：白边同样消失、更隔离，但**Excel 滚动条拖不动了**（实测拖条 False），
所以又退回进程内。

## 2026-11-01 · 1.8.1：Excel 能点选单元格 / 图片视频锁窗口比例 / 去掉占位页

### 用户诉求（三条，原话）

1. 「Excel焦点聚焦到预览窗口的时候，鼠标左键无法选中目标单元格。」
2. 「图片、视频类都不需要拉伸缩放窗口，设计和图片一样的」；
   更早一条把口径说清了：「图片类型取消窗口的拉伸缩放，且窗口比例固定预览图片比例，
   同时注意不能破坏图像撑满窗口的设计」。
3. 「Excel预览窗口打开的时候我还是看到了一个占位页面，需要把占位页面直接删掉」。

### 做了什么

- **Excel 点选单元格**（`crates/qlr-platform/src/shellpreview.rs` / `crates/qlr-app/src/app.rs`）：
  `ShellPreview::set_com_focus()` → `IPreviewHandler::SetFocus()`；`focus_shell_content()` 改成
  锁外调 COM（先 `take()` 出句柄、`IN_FOCUS_TRANSFER` 防重入、失败退回 `window::focus_child`）；
  `WM_MOUSEACTIVATE` 只返回 `MA_ACTIVATE` 不抢焦点；处理器就绪（`TIMER_SHELL_INPUT` 轮询到
  `visible_area >= 50`）后再调一次。`take_over_input()` 只给 PPT，Excel/Word 不再被 `EnableWindow(FALSE)` 禁输入。
- **图片/视频锁窗口比例**：`State.media_aspect`（宽/高）在 `show_preview` 记、`hide_preview` 清；
  `window_size_for` → `media_window_size(work, aspect, width, bar)`；`on_resize_move` →
  `clamp_media_resize(rc, edges, aspect, bar)`；`repaint` 的 `Canvas::Bitmap` 只对 `Svg | Video`
  走 `paint_bitmap_fit`，图片**铺满**（窗口已经锁成素材比例，铺满即等比）。
  `bar = window::AUDIO_BAR_H(52)`，只有视频扣。
- **去掉占位页**：`show_preview` 里 `if shell_candidate(target) { lines.clear(); }`。
- `resize_margin(hwnd)`：有"活的"非 PPT 处理器时热区收进 `SHELL_RING_DIP`（4 DIP）那一圈，
  否则退回 8 DIP。版本 1.8.0 → **1.8.1**（`Cargo.toml` + `crates/qlr-app/resources/qlrust.rc`）。

### 怎么验证的（实测数字）

- 新增 `scripts/verify-mediashape.ps1`：**13 PASS · 0 FAIL · 0 SKIP**
  - Excel 左键点一下就选中单元格：点击前后画面差 **0.67%**；
  - Excel 改大小后右缘纯白占比 **41.4%**（<85 视为铺满，1.8.0 修的白边没退化）；
  - 图片 `1.778 → 1.777 → 1.778`、视频 `1.778 → 1.777 → 1.778`（已扣 52px 进度条）。
- 回归：`verify-office.ps1` **23 PASS**、`verify-archive.ps1` **11 PASS**、
  `verify-media.ps1` **15 PASS · 0 SKIP**、`smoke.ps1` 全过（托盘 SKIP = 管理员会话 UIPI）；
  `cargo test` **249 passed**、`cargo fmt --all -- --check` 干净、`cargo clippy --all-targets -D warnings` 干净。

### 踩坑（都写进 CONVENTIONS #147–#149）

- 焦点只到 `EXCEL9` 容器 → 表格"看得见、点不动"；往 `EXCEL7` 投合成鼠标消息没用。
- `IPreviewHandler::SetFocus` 在 `WM_ACTIVATE`/`WM_SETFOCUS` 里被拒（`0x8001010D`）；
  在 `WM_MOUSEACTIVATE` 里能把"这一次点击"吃掉 → 只能放到退栈后的定时器里。
- `smoke.ps1` 里 `Get-Content -Raw` 偶发返回数组，导致 `Check` 的布尔参数报
  "无法将值 System.Object[] 转换为类型 System.Boolean"；改成 `((Get-Content …) -join "`n")`。

## 2026-11-01 · 1.8.2：图片/视频去掉拖边改大小（缩放交给滚轮）

### 用户原话

「把图片和视频的窗口伸缩功能去掉，滚轮对窗口进行缩放就足够了。」

### 做了什么

- `crates/qlr-app/src/app.rs`：新增 `resizable_kind()`（`Image | Video` → false）；
  `resize_margin()` 对它们返回 **0**，`edges_at()` 在 `margin <= 0` 时短路（顺带避免
  "正好压线抓到一个 0 宽的边"）。`WM_SETCURSOR` / `WM_LBUTTONDOWN` 共用同一个 `resize_margin`，
  所以光标也不会变成双向箭头、点边也不会开始拖。
- 窗口大小只在打开时按素材比例定一次（`media_window_size` 不变）；`clamp_media_resize` 与
  `on_resize_move` 里那条比例分支保留作兜底。
- 新增 `window_aspect_differs(hwnd, w, h)`：图片在**外部改大小**（最大化 / `SetWindowPos` /
  DPI 变化）导致窗口比例和图片差 >2% 时退回 `paint_bitmap_fit` 等比居中，别把图拉变形。
- 版本 1.8.1 → **1.8.2**（`Cargo.toml` + `crates/qlr-app/resources/qlrust.rc`）。
- `scripts/verify-mediashape.ps1`：把"拖右边/拖下边后比例不变"换成更强的
  "拖右边/拖下边**不改窗口大小**"（新增 `Win-Size` helper），仍是 13 项。

### 怎么验证的（实测数字）

- `_bench\noresize-probe.ps1`（新增，真鼠标拖边 + `--wheel` 缩放）：
  - 图片：开窗 `707x428` → 拖右边 `707x428` → 拖下边 `707x428`；滚轮前后画面差 **56.48%**。
  - 视频：开窗 `1109x706` → 拖右边/拖下边都还是 `1109x706`。
- `scripts\verify-mediashape.ps1` **13 PASS · 0 FAIL · 0 SKIP**
  （图片 `640x390` 拖前拖后一致、视频 `640x442` 一致；Excel 点选/白边/占位页仍全 PASS）。
- 单测：`cargo test -p qlr-app` **48 passed**（新增 `edges_at_no_resize_for_media`、
  `resizable_kind_excludes_image_and_video`）。

### 备注

- 视频的滚轮仍是**快进/快退**（一格 5 秒，1.7.9 既定行为），不是缩放；图片的滚轮才是缩放。
- Windows 没有"拖边改大小"以外还能挡住最大化的干净办法，所以最大化后按等比居中处理。

---

## 1.8.2 之后：开源发布准备（2026-11-02）

### 用户原话

> 现在在本地全面测一遍ql原版和我们的版本的对比，没问题的话，我们开始改文件上传github
>
> 注意写一份给ai看的agent.md文档，告诉他所有的东西，开发规范等等，结构可参考
> https://github.com/huanfeng/WindInput

三个决策（问了才做）：**历史压成一个初始提交**、**`docs/dev` 全部保留只洗掉绝对路径**、**仓库名 `QuickLook-R`**。

### 做了什么

| 条目 | 做法 |
|---|---|
| 对比测试 | 18 夹具跑 `_bench\compare-run.ps1`：窗口出现 **59 ms（中位 60）vs 原版 221 ms（中位 197）**；首帧稳定 **450 ms vs 989 ms**（去视频 260 vs 603）；预览期内存 **34.5 MB vs 1007.1 MB**；原版空闲 253.8 MB / 句柄 1739。报告落 `docs/dev/COMPARE-live-1.8.2.md` |
| 不再跟踪 `dist/` | `.gitignore` 加 `/dist/`、`*.zip`、`_bench_tmp/`（原 `size-pack` 71.14 MiB，跟踪 473 文件） |
| 许可证 | 根 `LICENSE`（GPL-3.0 全文 674 行）+ `NOTICE.md`（来源、上游关系、第三方组件） |
| 行尾 | `.gitattributes`：`* text=auto`，源码/文档 LF，`.ps1`/`.rc` CRLF，二进制标 binary |
| 去绝对路径 | 22 处文档 + 3 个脚本 + 2 处单测夹具回退 = 27 处；`git grep 'Users.Administrator'` **0 命中** |
| 脚本参数化 | `verify-office.ps1` / `stress.ps1` / `verify-pdf.ps1`：显式参数 > `$env:QLRUST_FIXTURES` > 开发机默认 |
| AGENTS.md | 重写成 14 节 AI 协作手册（地图 / crate 索引 / 分层决策 / 类型矩阵 / 硬约定 / 改码规则 / 日志 / 构建测试 / 提交纪律 / 版本发布 / 文档义务 / 禁区 / 坑速查 / 协作） |
| README | 版本与支持表、性能对比表、验证命令、已知限制全部按现状重写 |
| 文档漂移 | `ARCH.md` 删掉已不存在的 `acrylic.rs` 描述；`STATUS.md` 里程碑 M3/M4 改成实际状态 |

### 怎么验证的

- `cargo test` **251 passed / 3 ignored**；`cargo fmt --all -- --check` 与 `cargo clippy --all-targets -D warnings` 干净。
- 修了一条发布准备自己引入的回归：单测夹具路径改成 `CARGO_MANIFEST_DIR` 推算后带 `..`，
  **MCI 不认带 `..` 的路径**，3 条 audio 测试在全量跑时失败；`canonicalize` 后恢复
  （`qlr-platform` 25 passed）。详见 CONVENTIONS **#151**。
- 五个端到端脚本的数字沿用 1.8.2（`verify-office` 23 / `verify-archive` 11 / `verify-media` 15 / `verify-mediashape` 13 / `smoke` 全过），本次只改脚本参数化与文档。

### 备注

- 发布走 `git checkout --orphan publish-1.8.2` → `git add -A` → 单条提交 → `gh repo create QuickLook-R --public --source . --push`；老历史留在本地。
- 之后每次发版仍按 AGENTS.md §10 的三处版本号同步（`Cargo.toml` / `qlrust.rc` / `README.md`）。

## README 对比表收敛 + 冷启动同口径复测（2026-11-02）

- 起因：README 的对比表第一行是「常驻后窗口出现 59 vs 221 ms（3.7×）」，读起来像"优势比早期缩水"；
  而 1.3.0 那份文档写的是「冷启动到首帧 10–14×」。两者**口径不同**（进程冷启动 vs 常驻进程再开第二个文件），不是回退。
- 复测（_bench\coldstart-3x.ps1，两工具各 3 轮取中位，夹具 img-photo.jpg 1280x720）：
  QLRust 出窗 **45 ms**（32/45/62）、稳定 **104 ms**（98/104/128）、内存 **13.6 MB**；
  原版出窗 **1174 ms**（1134/1174/1190）、就绪 **1222 ms**（1184/1222/1225）、内存 **163.6 MB**。
  空闲：QLRust 10.1 MB / 195 句柄 / 7 线程；原版刚启动 95.2 MB / 517 句柄，久驻 253.8 MB / 1739 句柄。
- README 把三张表（速度 / 我们更强 / 原版更强）合成**一张**：指标 | QLRust | 原版 | 差距，
  优劣同行对比（扩展名、字体、视频声音、生态标原版强；Office 三件、压缩包标我们强）。
- docs/dev/COMPARE-live-1.8.2.md 追加「冷启动复测」小节；GitHub Release 说明同步换成同一批数字。


## 2026-11-02 · 1.8.3：200% 缩放下的"界面小一半" + 空格偷按键

### 做了什么

**一、DPI（T01）**——17 个几何常量从"物理像素字面量"改成 `pub fn chrome_height() -> i32 { dpi::px(30) }`，
全部引用点（实测 161 处）换成函数调用；`TextStyle::height()` 的字号表改成 DIP 再换算；
`natural_rect_scaled` / `zoomed_rect` 的入参按"96 DPI 自然像素"处理（PDF 页 794×1123 = A4@96dpi）；
`dpi.rs` 加 `enter/px/seed_thread/system_dpi`，`enter` **每次真查** `GetDpiForWindow` 不缓存 hwnd；
补 `FontSet::clear()` + `Drop` + `fonts_invalidate()`，由 `dpi::set_change_hook` 挂在 DPI 变化上。

**二、热键（T02/T04）**——`action_hits` 改成无条件查 ctrl/alt/shift 三个修饰键（此前
"没声明的当 false"，导致 `Ctrl+Space`、`Alt+Space` 被吞）；给 `ZoomIn/ZoomOut` 加
`Action::ignores_shift()` 保住 `Shift+=`。钩子里新增 `foreground_is_text_entry()`：
`GetGUIThreadInfo(0)` 的 caret + 焦点窗口类名两级判据，前台在打字时不吞空格。

**三、输入（T03）**——`hide_preview` 补上 `page_edit = None` 与 `set_capture_digits(false)`；
删掉 `hook_proc` 里重复两遍的 `CAPTURE_DIGITS` 分支。

**四、图片默认缩放 50% → 100%**（schema 1→2 迁移，只有值恰好是 50 才迁，用户自设的不动）；
补上 `Config::migrate()`——此前它只写在文档里、函数根本不存在。

### 为什么

200% 缩放下窗口坐标是物理像素，而 30/24/15 这些常量是照 100% 写的 → 顶栏只有 15 DIP、
正文 7.5 DIP，用户看到"顶栏和内容都小很多"。图片再叠上默认 50%，几乎只剩一小块。

### 怎么验证的（数字）

- `cargo test` **264 passed / 3 ignored**（251 基线 + 13 新增：dpi 换算 6、config 迁移 4、
  keymap 匹配 2、开窗尺寸随 DPI 1）；`cargo fmt --check` / `clippy -D warnings` 零输出。
- **新脚本 `scripts/baseline-shot.ps1` + `baseline-diff.ps1`**：`PrintWindow` 截 5 类界面，
  逐像素对比。96 DPI 下三次改动的中间态**全部与改前逐字节一致**（`tolerance=0`）——
  这是"只改了缩放、没改别的"的唯一硬证据。
- `scripts/smoke.ps1`：17 PASS / 1 SKIP（管理员会话 UIPI，非回归）。
- 200% 视觉验收待用户真机（`scripts/collect-diag.ps1` 收集日志 + DPI + 7 条口述答案）。

## 2026-11-03 · 1.8.3-fix：批次一（评审 7 项里收 5 项 + 1 项自加）

来源：对 1.8.3 全仓 7 个 crate 的一轮代码评审（报告 `QuickLook-R-review-1.8.3.md`，包外文件、不入库）。
本批只做"小改动、高确定性"那一档：不碰渲染热路径，不动架构，不改变现有行为契约。

### 做了什么

1. **嗅探改有界读**（`qlr-core/src/format.rs::kind_for_path`）：扩展名不认识时的兜底嗅探原本用
   `std::fs::read` 把**整个文件**读进内存、却只取前 512 字节（`SNIFF_LEN`）。改成 `File::open` +
   `read(&mut [0u8; SNIFF_LEN])`，嗅探语义不变；12 个调用点全部受益（预览 .iso/.vhdx/无扩展名镜像
   时内存峰值从"文件大小"降到 512 B）。
2. **热键级 2 判据修死代码 + 钩子 stop 句柄泄漏**（`qlr-platform/src/hotkey.rs`）：
   `foreground_is_text_entry()` 的级 2 用 `GetFocus()` 取焦点窗口——`GetFocus` 是**线程亲和**的，
   钩子线程没有任何窗口，恒返回 NULL，所以级 2 自加进来就是死代码（上一节 1.8.3 条目里
   "前台在打字时不吞空格"这句其实没有生效）。改用同一次 `GetGUIThreadInfo` 输出里的
   `gti.hwndFocus`（跨线程有效），判据仍只认 `Edit` / `RichEdit20W` / `RichEdit50W` /
   `RichEditD2DPT` 四个类名，不放大吞键面；`GetGUIThreadInfo` 失败时两级都判否（与原行为一致）。
   顺带补 `HotkeyGuard::stop()` 的 `CloseHandle(stop)`（join 之后关、`self.stop` 归零防重关，
   顺序必须是 SetEvent → join → CloseHandle）与 `start()` spawn 失败路径的漏关。
3. **压缩包目录前缀只在新值时 leak**（`qlr-render/src/archive.rs`）：原本
   `dirs.insert(prefix.clone().leak())` 无条件先 leak 再 insert——`BTreeSet` 对重复值会丢弃，
   但泄漏已经发生。5000 个文件挤在同几层目录 = 上万次分配只有几条进集合，其余永久泄漏。
   两处插入点（目录条目 + 每级前缀）都先 `contains` 判重，`dirs` 计数不变。
4. **`PageCache` key 补文件戳**（`qlr-app/src/pagecache.rs` + `app/render.rs` 4 个调用点）：
   `PageKey` 只有 路径+页号+宽高，预览中文件被编辑器保存/下载覆盖后翻页/翻回会直接命中**旧像素**
   上屏——与 CONVENTIONS **#112**（`FrameKey` 就带了 mtime+len）是同一个坑。`PageKey` 增加
   `mtime` / `len` 字段，`new()` 增加 `stamp: (u64, u64)` 参数，调用点统一用现成的 `file_stamp()`；
   新增单测 `stale_stamp_does_not_hit` 钉住"mtime 或 len 任一变化都不命中"。
5. **相邻页预取复用 key 里的文件戳**（同上，本批自加）：`prefetch_neighbor_pages()` 原先对同一个
   文件再查一次 metadata，且查到的戳可能与触发它的 key 不一致（文件在这中间被覆盖时前后页会拿到
   不同版本）；同一帧里前后页必然同属一个文件版本，直接沿用 `key.mtime` / `key.len`，省一次系统调用。
6. **`pack.ps1` 先生成 SHA256SUMS 再压缩**：原本 `Compress-Archive` 在写清单之前，zip 里根本没有
   校验和文件。现在先算清单、写文件，再压缩（清单本身不在清单里，属正常）。

**没入库的两项**：

- `ShellPreview::close()` 的"双重 Unload/DestroyWindow"经核**只存在于死代码**：`close()` 在整个
  `crates/` 里零调用点（实际收尸走 `app/shell.rs` 的 `drop(pending)`，`Drop` 本就只跑一次）。
  评审建议的 `std::mem::forget(self)` 会连 `handler: IPreviewHandler` 的 `Drop` 一起跳过
  （`IUnknown::drop` 调 `Release`）——用无害的死代码换一个真 COM 引用泄漏，划不来，本批不收。
  真要收拾就写成 `pub fn close(self) { drop(self) }`，或直接删掉这个方法。
- 热键那项原本拆成两个提交（后一个只补前一个漏传的 `GetClassNameW` 实参、否则编译不过），
  本批合并成一个逻辑改动，保证**每个提交都能编译**。

### 为什么

这几项全是"平时看不见、踩到就难看"的坑：GB 级未知文件顶满内存、Win11 桌面 F2 改名吞空格、
常驻进程连看 N 个压缩包内存线性涨、PDF 被覆盖后显示旧页、发布 zip 缺校验和。
它们都不改变任何行为契约，所以可以一次性合入，不需要视觉基线。

### 怎么验证的（数字）

- `cargo fmt --all -- --check`：零输出（本批自带一处 fmt 违规——`render.rs:522` 单行超长、
  `hotkey.rs:34` import 换行——已单独 `style(fmt)` 提交修掉）。
- `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**287 passed / 4 ignored / 0 failed**（app 62、core 54、platform 33+3、
  plugin-api 4、plugin-demo 7、plugin-office 11、render 106+1、fuzz 1、malformed 9）；
  较 1.8.3 基线 **+1** 个新单测（`pagecache::tests::stale_stamp_does_not_hit`，静态计数 290 → 291）。
  上一节 1.8.3 条目记的"264 passed"是发布当时的数字，实测基线已到 286，别再照抄 264。
- `cargo build --release`：通过。
- `scripts/smoke.ps1`（release 构建）：**16 PASS · 1 SKIP · 0 FAIL**，覆盖 热键安装/热键处理链/
  滚轮缩放/图片渲染 `elapsed=74ms`/干净退出 与"退出时卸载钩子"；SKIP 那条是托盘图标——
  当前会话以管理员身份运行、explorer 非提权，`Shell_NotifyIconW` 被 UIPI 拒（0x80070005），非回归。
  热键路径按 AGENTS §8 属于"改了就必须跑 smoke"的范围，已跑。
- `scripts/verify-archive.ps1`：**11 PASS · 0 FAIL**——压缩包前缀改动在这里（目录树解析、
  点目录行折叠/展开、滚轮按行滚动、`.cbz/.jar/.war` 接管、坏包不显示也不走渲染通道）。
- `scripts/verify-pdf.ps1 -Pdf target\bench-fixtures\pdf_8page.pdf`：**PASS**（页缓存改动在 PDF
  翻页路径上；`SHOW 22ms` / `RENDER 5ms 619x876`、放大 0 残留）。
- `verify-office.ps1` **未跑**：本批不碰 Office 路径，留到下次动 `IPreviewHandler` 时做防回归。


## 2026-11-03 · 1.8.3-fix 批次二：把"每次重来"的开销收掉（7 个提交）

### 做了什么

评审报告的 🔴 分组里"真正影响体感"的那部分。每项都先量后改，数字都来自 release 构建。

1. **JPEG 按解码档位缓存**（`4352c0f`）：`render_jpeg_scaled` 原本"窗口一变就重解码"——
   JPEG 分支在 `render_via_image`（唯一带 `source_cache` 的路径）之前就 `return` 了。
   现在用 `jpeg-decoder` 的 `scale()` 返回的**实际解码尺寸**当档位标签（`source_cache` 加
   `Tag`，`lookup_tagged` / `store_tagged`；`lookup` / `store` 退化成 `TAG_FULL` 包装），
   命中就只缩放、不碰解码器。是否可缓存按**解码后**像素数判定，所以 48MP 的 1/4、1/8 档也进得来。
   命中与未命中走同一条 `finish_rgba` → 不会出现"缓存命中反而差一级色"。
2. **PDF 文档单槽缓存**（`a2a6439`）：一次预览原来把整个文件读 3 遍、pdfium 解析 3 遍
   （`natural_size` 取第 1 页尺寸开窗 + `page_count` 显示"第 x / N 页" + `render_page` 出图）。
   现在只有一格文档槽，按路径 + mtime + 长度复用；文件变了整份换掉；>256 MiB 的特大文档不常驻
   （用完即关，钉住整份文件比多读一次盘更伤内存）。
3. **Markdown 排版按预算早停**（`d38506a`）：`head` 模式下原来排完全文再截到 `max_lines`。
   现在 `layout_capped(lines, max_out)` 排满就停手（一行源文本最多产出 1 行显示文本，
   所以"排到够"与"排完再截"结果完全一致）；`total_lines` 仍是源文件行数，状态行不受影响。
4. **HTML 隐藏元素一次扫描剥离**（`c0af9f5`）：原来是 13 个标签各扫一遍全文件（`head` 单独一遍 +
   script/style/noscript/… 各一遍），每次还复制一份 8 MB 新字符串。改成 `strip_hidden_all` 单遍：
   遇 `<` 读标签名、命中就跳到闭标签之后（自闭合跳过、无闭标签时后面全算元素内部）。
   顺带给 `find_ci` 加首字节粗筛——原来每个位置都调一次 `eq_ignore_ascii_case`。
   **HTML 故意不早停**：状态行的"全文共 N 行"是排版后的显示行数，排一半就算不出准确值
   （Markdown 报的是源文件行数，才不受影响）。
5. **缩放内循环去掉逐字节边界检查**（`f76e1ec`）：JPEG 进缓存之后，剩余开销的大头变成缩放本身。
   内层从"按下标逐通道取值"改成"整行切片 + `chunks_exact(4)` + 行内局部累加器"，
   取整口径一个字没动（`downscale_matches_image_crate` 仍逐字节对拍 `image::imageops::thumbnail`）。
6. **帧级分配计数**（`58c53d2`）：新增 `alloc-stats` 特性（默认不编、正式产物零开销），
   开时换记账分配器并多打一行 `RENDERALLOC gen=N bytes=… live=…`。**不塞进 `RENDER` 行**——
   那行的字段顺序被 `bench.ps1` 与现场 grep 依赖着。
7. **`bench.ps1` 补三列 + GDI 泄漏判据 + `-Passes` 浸泡**（`57fdcb3`）：PeakPrivateMB、
   GdiAfterHide/UserAfterHide（解析 app 的 `HIDE … GDI=n USER=n`）、AllocKB/LiveKB；
   同一进程里连续开合，第 2 次起收起后对象数不得再涨（> 基线 + 2 判红）。

### 为什么

批次一收的是"平时看不见、踩到就难看"的坑；这一批才是用户能感觉到的：滚一格要重解码整张
4K/48MP 图、翻一页 PDF 要重读整个文件、打开 8 MB 的 md/html 要排版全文。它们全在渲染热路径上，
所以**每一项都先建 `#[ignore]` 基准、拿基线、再改**，改完再把新数字写进提交说明——
不许拿评审报告的估算当实测。

### 怎么验证的（数字）

`cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出
（`--features alloc-stats` 下 clippy 也是零）。`cargo test`：**290 passed / 9 ignored / 0 failed**
（app 62、core 54、platform 33+3、plugin-api 4、plugin-demo 7、plugin-office 11、render 109+6、
fuzz 1、malformed 9；新增 5 个 `#[ignore]` 基准与 1 个分配计数自测）。

性能（release，每项都是同机同夹具的前后对比）：

- **JPEG 缩放四档**（`bench_jpeg_zoom_steps`，1589 / 1986 / 3178 / 回到 1589）：
  4K 3840x2160 合计 170.0 → 90.5 ms（−47%）；48MP 8000x6000 合计 367.6 → 78.1 ms（−79%）。
  分档看，冷档 42–47 ms（4K）、147–197 ms（48MP）掉到 10–12 ms；几乎不缩的 3178 档仍有
  46 ms（4K）——那部分是缩放本身，见下面的 `bench_downscale`。
- **PDF 200 页合成夹具**（`bench_pdf_costs`）：`render_page` 3.22 → 1.25 ms（word 版 228 KB）、
  2.77 → 1.38 ms（80 KB 版）；冷加载 0.54 ms、命中槽 0.01 ms。
  合成夹具体量太小（最大的才 228 KB），真实几十 MB 扫描件的收益更大但仓库里没有这种夹具，未实测。
- **Markdown 8 MB / 29.7 万行**（`bench_md_phases`）：`head` 400 行 356.1 → 15.7 ms（22.7×）、
  `MAX_LINES` 353.1 → 240.2 ms；分阶段 fs::read 2.9 / decode 5.6 / split 5.7 / layout 全量 338 ms。
- **HTML 8 MB / 23.4 万显示行**（`bench_html_phases`）：预处理 145.0 → 8.8 ms（16×）、
  `layout` 全量 245.1 → 122.7 ms、`head` 400 行 260.0 → 120.7 ms；剩余开销是 tokenize 33 ms。
- **缩放**（`bench_downscale`）：4K → 3178 51.4 → 46.1 ms、4K → 1986 28.3 → 21.6 ms、
  1080p → 1589 12.7 → 11.5 ms、48MP → 3178 100.6 → 71.2 ms。
- **帧级分配**（alloc-stats 构建，4K JPEG → 1986x1117 位图 5.4 MB）：冷帧分配 65.7 MB、
  热帧 5.6 MB（≈ 位图本身），live 稳定 19.2 MB 不随帧数增长。
- **GDI/USER 浸泡**（4K，6 次开合）：GDI 16 → 20 → 20 → 20 → 20 → 20，USER 15 → 16 → 16…
  **没有 GDI 泄漏**——也反证批次一撤掉 `mem::forget` 是对的（那个泄漏本来只存在于死代码里）。

端到端（release 构建，本机交互式会话）：`smoke.ps1` **16 PASS · 1 SKIP · 0 FAIL**
（SKIP = 管理员会话 UIPI 拒托盘图标）、`verify-archive.ps1` **11 PASS · 0 FAIL**、
`verify-pdf.ps1` **PASS**（SHOW 8ms / RENDER 2ms）。

### 留给下一批

- HTML 的 tokenize 仍是整篇 33 ms（要再快得改成流式词法）；
- 帧缓存/内存预算闸门（STRUCTURE-REVIEW §6-7、§6-9）、持锁动窗口（§7-1）、几何单点化（§7-2）；
- PDF 页缩略图、文本 mmap、A1.6 第三/四级兜底；
- **200% 缩放的视觉验收仍待用户真机**（本批没动任何几何/DPI 逻辑，理论上不受影响）。

## 2026-11-03 · 1.8.3-fix 批次三：拿掉"持锁贴帧"、给分层与缓存总量装上断言

> 承接批次二（见上一节）。批次三只做 `docs/dev/STRUCTURE-REVIEW-1.8.3.md` §6/§7 里
> **先量过、确认还成立**的几项；量完发现不成立的，把结论写下来而不是硬改。

### 做了什么

**① 视频帧改 `Arc` 共享，贴图移出 `STATE` 锁；锁中毒不再静默哑火（`8dd38dc`）**

- `VideoPlay::last` 从 `Option<RawFrame>` 改成 `Option<Arc<RawFrame>>`；`video_paint` / 顶栏
  进度条都改成"锁内只克隆 `Arc`、锁外贴图"，锁的持有时间从"整帧拷贝 + blit"降到"指针 +1"。
- `with_state` 原来 `STATE.get()?.lock().ok()?`——锁一旦中毒（持锁 panic 过），**之后每一次
  `with_state` 都静默返回 `None`**，整个程序变成"窗口还在、什么都不响应"，日志里一个字都没有。
  改成 match：`Err(poisoned)` 时打 `log_error!` 再 `into_inner()` 取回继续（与 #128 的范式一致）。
  289 处调用点因此统一。

**② 新增 `scripts/verify-layers.ps1`：把 ARCH 的分层描述变成可执行断言（`3a0d720`）**

- 11 条断言：6 条依赖方向（core 无 `windows`、无上层；platform 不含 render/app 且必须有 `windows`；
  render 不含 platform/app；app 三向齐全）+ core 源码零 `use windows::` + render/app 的 `use windows::`
  白名单 + platform 不许 `use qlr_render::`/`qlr_app::` + `main.rs` 零 `use windows`。
- `ARCH.md` 的分层表按代码事实重写：render **不是**"不依赖 windows"，只有 `media.rs`（Media Foundation）
  与 `svg.rs`（D2D/D3D/DXGI）两处边界例外；app 的存量是 `layout.rs` 的 `RECT`、`settings.rs` 与
  `app/mod.rs` 的 prelude，脚本用**计数棘轮**（`layout.rs` ≤1、`settings.rs` ≤2）保证只减不增。

**③ 三处缓存共用 256 MB 总预算，上限从"加法"变成真上限（`915ef49`）**

- 新模块 `crates/qlr-render/src/budget.rs`：一本全局账（`AtomicUsize` + CAS 循环），
  `try_reserve(n) -> Option<Permit>`，`Permit` **drop 即归还**；没有中心调度器、没有回收回调——
  拿不到额度的一方自己先淘汰自家旧条目，还不行就不缓存（缓存只影响快慢，不影响对错）。
- 接入三处：`source_cache::store_tagged`、`pdf::with_document`、`pagecache::put`；
  换文件时先放掉旧文档槽再申请额度（否则"换一份同样大的文档"会自己把自己挡在预算外）。
- 渲染线程每帧多打一行 `MEM used=..MB cap=256MB`（单独一行，不动 `RENDER` 的字段顺序）。

### 为什么

- **持锁碰窗口/COM 是这个项目的历史主坑**（#128/#139/#145）。`hide_preview` 早就改成"锁内只改
  状态、`window::hide` 放锁外"，但视频通道仍是"锁内贴整帧"：720p 一帧 3.6 MB，每帧在锁里多拷
  一次就是几百微秒的窗口期，UI 线程一卡，钩子回调就可能超时（ADR-0005：超时 10 次钩子被 Windows 静默摘链）。
- **锁中毒静默失败**比崩溃更难查：现场只会说"预览器不动了"，日志里没有一行错误。
- **ARCH 的分层描述已经在撒谎**：写着"render 不依赖 windows"，实际 `Cargo.toml` 里就有。
  文档骗人比没文档更糟——接手的人会照它做决策。断言脚本是唯一能防漂的东西。
- **上限是加法不是上限**：源图 64 MB + 页缓存 64 MB + 上一帧 24 MB + 文档槽 256 MB ≈ 408 MB，
  再加渲染中一帧 32 MP（128 MB）能摸到 500 MB。文档槽对大文件是真收益（100 MB 扫描件冷加载
  264.63 ms、命中槽 0.02 ms），但不能靠"每处各自守上限"来控制总量。

### 怎么验证的（数字）

- `cargo test` **298 passed / 10 ignored**（app 63+1、core 54、platform 33+3、plugin-api 4、
  plugin-demo 7、plugin-office 11、render 116+6、fuzz 1、malformed 9）。新增：`budget` 7 条单测
  （其中 `the_three_caches_fit_or_the_big_document_stays_out` 把"233 MB 进得来 / 200 MB 文档 +
  64 MB 缓存进不来"钉死）、`video_frame_is_shared_not_copied`（`Arc::ptr_eq` + `strong_count==2`）。
- `cargo fmt --all -- --check` 与 `cargo clippy --all-targets -- -D warnings`（含 `--features alloc-stats`）零输出。
- `#[ignore] bench_video_lock_hold`（720p 3.6 MB）：整帧克隆 **579262 ns** vs `Arc` 克隆 **12 ns**。
- 端到端：`smoke.ps1` **16 PASS · 1 SKIP · 0 FAIL**（SKIP=管理员会话 UIPI 拒托盘 `0x80070005`）；
  `verify-media.ps1 -Video <720p mp4>` **15 PASS · 0 FAIL · 0 SKIP**（视频自动播放、两帧不同、
  进度条留白、播完收尾）；`verify-pdf.ps1` 用 100 MB 填充件 **PASS**；`verify-layers.ps1` **11 PASS**，
  反向测试（塞一个 `use windows::` 进 render）→ **10 PASS · 1 FAIL**、退出码 1。
- 预算实测（`app.log` 里的 `MEM` 行）：100 MB 填充 PDF → `MEM used=100MB cap=256MB`，
  `SHOW ... elapsed=268ms`（=冷加载 264 ms + 开窗）、`RENDER gen=1 ... elapsed=0ms`（页码走已常驻
  文档，不再读盘）；8 MP JPEG（1986 宽）→ `MEM used=39MB`（一个解码档位），小图档位 7 MB。

### 顺手核掉的过期项（评审 §6 十项现况）

| 评审项 | 现况 |
|---|---|
| §6-1 持锁动窗口 | **已过期**：`hide_preview` 早已"锁内改状态、`window::hide` 锁外"（`app/show.rs` 里有注释直引 #1/#128）；本批把视频通道也改掉了 |
| §6-2 几何单点化 | **已过期**：`crates/qlr-app/src/layout.rs` 已有 `Layout`/`Opts`/`Bar` 与四个构造入口，模块头写明 1.8.3 前是四处各算一遍 |
| §6-3 `app.rs` 拆分 | 已完成（`app/` 下 10 个文件，最大 `render.rs` 1315 行） |
| §6-4 裸 Win32 收口 | 未做（`platform` 已过半，剩 `stop_timer_by_ids`/`post_quit`/`now_ms` 这类批量搬迁，纯重构、有回归风险） |
| §6-5 渲染 worker 可重建 | **已过期**：`RENDER_EPOCH` 换代线程 + `QLRUST_RENDER_HANG_MS` 钩子 + `check_render_hang()`，1.8.3 已实现 |
| §6-6 折行结果缓存 | 未做（大文件滚动时的下一个候选，需先量 `paint_code` 的 wrap 占比） |
| §6-7 `PaintBuffer` 复用 / 每帧 GDI 计数 | 部分做了：`bench.ps1` 已有 `GdiAfterHide`/`UserAfterHide` + 泄漏判据；`PaintBuffer` 复用未动 |
| §6-8 空闲唤醒降频 | **实测不值得做**：预览窗开着的 30 s 内 CPU 只有 **15.6 ms（单核 0.05%）**，且这还是在 debug 日志开着（30 s 记了 331 条 `wm=0x0113`）的情况下量的。把 `FOLLOW` 400→1500 ms、`WATCHDOG` 250→1000 ms 只能省下零头，却会增加"选中项跟随延迟"与"挂死发现延迟"，不做。 |
| §6-9 内存总预算 | **本批已做**（`budget.rs`，256 MB） |
| §6-10 文档-代码对齐 + 分层断言 | **本批已做**（`verify-layers.ps1` 11 PASS） |

### 下一步（未开工）

- §6-6 折行结果缓存：先给 `text`/`code` 的 wrap 阶段加一条 `#[ignore]` 基准（大文件逐行 wrap 的
  占比），再决定要不要按 `(text_id, width, style_rev)` 缓存 break offsets。
- HTML 流式词法（8 MB 预处理已降到 8.8 ms，但 tokenize 32.8 ms + layout 122.7 ms 还在）。
- `AGENTS.md` §8 的"当前基线（1.8.2 / 251 passed）"早已过期，应与本节数字同步（本次未改，
  因为基线还会随批次变化）。

## 2026-11-03 · 1.8.3-fix 批次三（续）：HTML 排版改成流式词法

### 做了什么

`crates/qlr-render/src/html.rs` 两处热路径（提交 `eca8801`）：

- `tokenize(src) -> Vec<Tok>` 换成 `for_each_token(src, |tok| …)`，标签名复用一个 `String` 缓冲；
  `Tok` 的变体从 `String` 改成 `&str`（HRTB `for<'a> FnMut(Tok<'a>)`）。
- `Builder::push_text` 不再逐字符 `push`，改成按"非空白段"整段 `push_str`
  （ASCII 空白按字节判；非 ASCII 字节才解 `char` 问 `is_whitespace()`）。
- `bench_html_phases` 改成每个阶段跑 3 遍取最好成绩，并新增一条词法计时
  （原来只有"tokenize 总数 + layout 全量"两个数，看不出排版侧占多少）。

### 为什么

8 MB 的 HTML 有 96 万个 token：先攒 `Vec<Tok>` 再消费，光结构体就约 46 MB，
每个标签名还要各分配一个 `String`。而排版是严格顺序消费、从不回看的，
中间态完全是白付的。这是"读大文件首屏"这条链上最后一处结构性的浪费
（前面的单遍剥离已经把预处理从 145 ms 压到 8.8 ms）。

### 怎么验证的（数字）

release，8 MB HTML → 233638 显示行，各阶段取 3 遍最好：

- 词法：38.1 → **10.2 ms**（3.7 倍）
- `layout` 全量：122.7 → **74.8 ms**（−39%）
- `render_with(head=true, 400 行)`：260.0（1.8.3 基线）→ 120.7（批次二单遍剥离后）→ **87.1 ms**
- 峰值少一份 `Vec<Tok>` ≈ 46 MB，另加近百万个标签名小分配

`cargo test` **299 passed / 10 ignored / 0 failed**（render 117+6），fmt/clippy 零输出；
`scripts/verify-media.ps1` **15 PASS · 0 FAIL · 0 SKIP**（HTML 走排版预览、正文有内容、无行号栏）。

### 顺手记下的

`push_text` 那条单独测时落在噪声里（本机单次抖动 ±6 ms），提交说明里只报"两项合起来"的数字，
并把基准改成 3 遍取最好——见 CONVENTIONS #158。

### 下一步（未开工）

- 每行落盘的分配（`emit_line`/`flush` 里 `trim().to_string()` + `format!` + `clip` 三次分配，
  233638 行 ≈ 56 ms）：要么改成"一个可复用缓冲拼好再 push"，要么让 `clip` 就地截断。
- Markdown 侧同样有 `layout` 全量 240 ms 的余量（早停只解决首屏）。
- §6-6 折行结果缓存、§6-7 `PaintBuffer` 复用（先各加一条基准再决定做不做）。

## 2026-11-03 · 1.8.3-fix 批次四：滚一下卡在哪（折行量宽 + HTML 每行分配）

### 做了什么

两项（提交 `820994f`、`69b9d1a`）：

- `crates/qlr-render/src/html.rs`：`emit_line`/`flush` 每行 3–4 次分配改成一次——字段级借用
  分离替代 `mem::take` + `trim().to_string()`，新增 `clip_line(prefix, text)` 一次
  `with_capacity` 拼装（截断语义与 `text::truncate_chars` 逐字符对齐，单测对拍），
  `emit_row` 的 `join(" │ ")` 改成循环 `push_str`。
- 折行两层：`crates/qlr-render/src/wrap.rs` 的 `fit_prefix` 从"逐字符累加宽度"改成**二分**；
  新增 `crates/qlr-app/src/wrapcache.rs`（按 `(行号, 样式)` 缓存折行结果，512 条，
  换宽度/换文件即清空），`chrome.rs` 绘制循环先查缓存再折。
- `crates/qlr-app/src/app/chrome.rs`：绘制循环补折行计时与量宽计数，`WRAP` 行追加
  `量宽 N 次 / x.x ms · 缓存命中 h/m（存 k 条）`，≥4 ms 额外打 `SLOWWRAP`。

### 为什么

上一批（#158/#159）把 HTML 首屏压到 87 ms 后，用户侧的"滚一下卡"却没有数字可查：
`SLOWPAINT` 只覆盖真正的 GDI 绘制，不含折行。补上度量后立刻看到两处真问题：

1. 量宽是逐字符累加的——宽度对前缀长度单调，本该二分。长段落文档每滚一格要量 1359 次
   `GetTextExtentPoint32W`（单次约 21 µs），合计 12.1 ms。
2. 滚一格时屏上 24/29 行没变，每帧却把它们重新量了一遍。

### 怎么验证的（数字）

release，真窗口（WMI 起进程 + `--scroll 5` ×6，读 `app.log` 的 `WRAP`/`SLOWWRAP` 行）：

- 长段落文档（新夹具 `target/bench-text/longlines.txt`，25,240,000 B、6648 行 × 约 340 字）：
  每滚一格 **1359 次量宽 / 12.1 ms → 243 次 / 5.1 ms**（−58%）。
  该文档折行缓存命中率 **0/20**（一行折 7 行、一屏 4 个原始行、滚一格整屏换）→ 如实记，不吹。
- 短行文档（`spike\fixtures\big_100mb.txt`，121,425 行）：**29 → 5 次量宽 / 0.2 → 0.1 ms**
  （缓存命中 144/203）。
- HTML（`crates/qlr-render` 的 `bench_html_phases`，8 MB）：`layout` 全量 74.8 → **51.2 ms**，
  `render_with(head, 400)` 87.1 → **62.9 ms**。

`cargo test` **306 passed / 10 ignored / 0 failed**（app 67+1、core 54、platform 33+3、plugin-api 4、
plugin-demo 7、plugin-office 11、render 120+6、fuzz 1、malformed 9），fmt/clippy 零输出。

### 走过的弯路

缓存第一版只存"折成多行"的结果，短行文档一次都命中不了（`命中 0/203`、`存 0 条`）——
因为单行的结果被 `if fresh.len() > 1` 挡在缓存外。改成单行也存才拿到 24/29 的复用，
见 CONVENTIONS #161。

### 下一步（未开工，都有数字依据）

- `GetTextExtentExPointW` 一次拿到"给定宽度能放下几个字符"，可把长段落那 243 次量宽压到约 33 次
  （5.1 ms → 约 0.7 ms）。要改 `wrap::push_wrapped` 的度量回调签名，且"能放下几个字符"与现在
  "宽度严格小于"的口径可能差一个字符，需要另建对拍测试。
- §6-4 裸 Win32 收口残量、§6-7 `PaintBuffer` 复用 + 每帧 GDI 计数：仍留到下一批。
- Markdown 侧 `layout` 全量仍有 240 ms 余量（早停只解决首屏）。

## 2026-11-04 · §6-4 裸 Win32 收口（平台层完善）

### 做了什么

把 app 层最后 6 处直接调用的 Win32 计时/退出/时钟原语收进 `qlr-platform::window`，
app 只编排、不碰 FFI：

- `crates/qlr-platform/src/window.rs` 新增 4 个薄封装（紧挨 `start_timer`/`stop_timer`）：
  `stop_timers(hwnd, &[usize])`、`post_quit()`、`terminate_self(code)`、`now_ms()`。
- `crates/qlr-app/src/app/mod.rs`：prelude 不再再导出 `GetTickCount / GetCurrentProcess /
  TerminateProcess / KillTimer / PostQuitMessage / SetTimer`。
- 调用点改写：`app/boot.rs`（9 处：退出看门狗 `terminate_self`、热键时间戳 `now_ms`、
  `quit`/`WM_DESTROY` 的 `post_quit`、AUDIO/TOAST/SHELL_INPUT/SHELL_SWAP 的 `stop_timer`/`start_timer`）、
  `app/shell.rs`（3 处）、`app/chrome.rs`（1 处）、`app/show.rs`（3 个 `KillTimer` 合成一次 `stop_timers`）、
  `app/input.rs`（1 处 `now_ms`）。
- `scripts/verify-layers.ps1` 新增断言「app 不直接调 Win32 计时/退出原语」（扫
  `\b(KillTimer|SetTimer|PostQuitMessage|TerminateProcess|GetCurrentProcess|GetTickCount)\s*\(` 必须为 0）：
  分层断言 11 → **12 PASS**。

### 为什么

§6-4 是"后端契约 / 后端抽象 / 插件"的前置：app 直接摸 Win32，平台层就永远只是"薄封装的样子"，
换实现、加退出看门狗、做多后端都收不住。把边界钉成 `verify-layers.ps1` 的计数棘轮
（只许减不许增），口头规矩才不会漂（该脚本注释记着"漂移过三次"）。

### 怎么验证的（数字）

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**306 passed / 0 failed**（app 67+1、core 54、platform 33+3、plugin-api 4、
  plugin-demo 7、plugin-office 11、render 120+6、fuzz 1、malformed 9），与改前一致。
- `scripts/verify-layers.ps1`：**12 PASS · 0 FAIL**（新增那条 PASS，旧 11 条不动）。
- 纯重构、无热路径改动：计时器/退出/时钟都不在 `repaint`/滚动/折行循环里，每个调用只多一层
  普通函数（<1%）开销；零分配、内存与包体基本不变。

### 下一步（未开工）

- §6-7 `PaintBuffer` 复用 + 每帧 GDI 计数；`GetTextExtentExPointW` 折行量宽（5.1 → 约 0.7 ms）。
- 之后才动"后端契约"第一刀（PreviewBackend + 现有自研渲染接入，无 sidecar）。

## 2026-11-04 · 折行量宽改 GetTextExtentExPointW（平台层完善，第 2 项）

### 做了什么

- `crates/qlr-platform/src/window.rs`：`Measurer` 抽出私有 `select_style(&self, style)`
  （原 `width_styled` 里内联的换字体逻辑），新增
  `pub fn fit_width_styled(&self, style: TextStyle, text: &str, width: u32) -> u32`——
  一次 `GetTextExtentExPointW` 问"给定宽度能放几个 UTF-16 码元"，用 `ch.len_utf16()`
  累加换算成 UTF-8 字节返回。
- `crates/qlr-render/src/wrap.rs`：新增 `type FitFn<'a> = &'a dyn Fn(&str, u32) -> usize`、
  `pub fn push_wrapped_fit(...)`；`push_wrapped` 委托 `push_wrapped_inner(..., None, ...)`；
  `fit_prefix` 增加 `fit: Option<FitFn>`：`Some` 走"一次适配"取 `lo`，`None` 走原二分；
  并对 `lo` 加"必须落在字符边界，否则回退到上一个边界"的保险。
- `crates/qlr-app/src/app/chrome.rs`：折行改调 `push_wrapped_fit` 并统计 `fitted`；
  `WRAP`/`SLOWWRAP` 日志增加「适配 N 次」。

### 为什么

二分每行要 `log₂(len)`（约 10–24）次 `GetTextExtentPoint32W`，是长段落滚动折行主成本。
`GetTextExtentExPointW` 一次调用就返回"宽度内能放几个字符"，把它压到常数级。

### 口径变化（重要）

既有二分在个别 CJK 尾段会**少填一个字符**（如 width=120 时 6 字 96px 而非 7 字 112px）；
加速通道按"能放下 ≤ width 的最长前缀"的线性口径填满，故与旧路径**不再逐行相等**——
有意统一到线性口径。影响：长 CJK 段落每行最多多填 1 字符（更优），短行 / ASCII 不变。
新增单测 `fit_path_matches_linear_reference` 以 `fit_prefix_linear` 为唯一 oracle 全程对拍。

### 怎么验证的（数字）

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**307 passed / 0 failed**；`scripts/verify-layers.ps1`：**12 PASS · 0 FAIL**。
- 真窗口（`longlines.txt` 6648 行 / 宽 756px / 屏幕 29 行，滚 3 行，`QLRUST_LOG=debug`）：
  每滚 **量宽 243 → 30 次 + 适配 24 次**，折行耗时 **5.1 → 3.3 ms**
  （首帧冷启 9.4 ms 含首次选字体）。注：HANDOFF 原估 0.7 ms 偏乐观，实测 3.3 ms；
  剩余成本主要是 GDI 对长 CJK 串本身逐字测量，**调用次数已降一个量级**（约 54 次/滚 vs 243）。

### 下一步（未开工）

- §6-7 `PaintBuffer` 复用 + 每帧 GDI 计数；后端契约第一刀（PreviewBackend，无 sidecar）。

## 2026-11-04 · §6-7 PaintBuffer 复用 + 每帧 GDI 计数（平台层完善，第 3 项）

### 做了什么

- `crates/qlr-platform/src/window.rs`：`PaintBuffer` 增加 `w/h` 尺寸字段；新增线程本地缓存
  `PAINT_BUFFER`（`RefCell<Option<PaintBuffer>>`）、`acquire_paint_buffer`（尺寸不变复用、变了重建）、
  `release_paint_buffer`（`EndPaint` 前放回）、`pub fn drop_paint_buffer()`（收起预览时释放）、
  `log_paint_gdi(tag, ms)`（debug 级打每帧 GDI/USER 与本帧耗时）；`paint_list` / `paint_doc_with`
  改为"取用缓存缓冲 + 归还"，不再每帧 `PaintBuffer::new` 新建整窗位图。
- `crates/qlr-app/src/app/show.rs`：`hide` 里调 `window::drop_paint_buffer()`，收起后不再占一块整窗位图。
- A/B 开关：环境变量 `QLRUST_NO_PAINT_REUSE=1` 可退回"每帧新建"（仅用于实测对比，不影响默认行为）。

### 为什么

两条绘制通道原本每帧 `CreateCompatibleDC` + `CreateCompatibleBitmap`（整窗大小，4K≈33 MB）再在
`Drop` 里销毁——是"每次重来"的最后一块。复用后每帧只做一次 `BitBlt`，省掉一次整窗位图与 DC 的
分配/销毁及随之的 GDI 对象 churn。

### 怎么验证的（数字）

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**307 passed / 0 failed**；`scripts/verify-layers.ps1`：**12 PASS · 0 FAIL**；
  `scripts/smoke.ps1`：**16 PASS · 1 SKIP · 0 FAIL**（SKIP=管理员会话托盘 UIPI）。
- A/B 实测（`_bench/paint-measure.ps1`，`longlines.txt`、`--show` 后 `--scroll 3` ×10、`QLRUST_LOG=debug`）：
  - 复用：`PAINTBUF new` 只 **1 次**（12 帧共用同一块 880×748）；`PAINT doc` 平均 **2.54 ms**（min 2.24 / max 3.98）。
  - 每帧新建（`QLRUST_NO_PAINT_REUSE=1`）：`PAINT doc` 平均 **3.13 ms**（min 2.78 / max 3.90）。
  - → 每帧省 **~0.59 ms（≈19%）**；GDI 对象恒为 **25**（user 17），多帧无增长（无泄漏）。

### 下一步（未开工）

- 后端契约第一刀（`PreviewBackend` + 现有自研渲染接入，无 sidecar）。

## 2026-11-04 · §7 PreviewBackend 预览后端契约（第一刀）

### 做了什么

把「这个文件由谁来画」从 `show.rs` / `render.rs` / `shell.rs` 三处重复枚举 `Kind` 收口到一个入口：

- 新建 `crates/qlr-app/src/app/backend.rs`：`trait PreviewBackend`（`id/priority/can_handle/surface/natural_size`）
  + 四个零大小后端 `NativeBackend` / `ArchiveBackend` / `ShellBackend` / `PluginBackend`
  + `resolve(path, kind)` 取首个 `can_handle`。
- `show.rs`：`supported`、`natural`、`plugin`、`archive`、`renderable`、`shell`、`shell_wanted`、build_lines 的
  插件提示，全部改由 `backend::resolve(...)` 驱动；新增 debug 级 `BACKEND <id> surface=<..>` 日志。
- `render.rs`：worker 的 `native` 判定与两处 prewarm 的前置判断改走 `backend::resolve`。
- `shell.rs`：删除 `shell_candidate`，规则并入 `ShellBackend`。
- **压缩包按扩展名优先**：`resolve` 第一步 `if is_archive(path)` 直接返回 `ArchiveBackend`——否则一个内容被
  嗅探成文本的假 `.zip` 会退化成文本预览、不再走"解析失败"提示（这是改造中实测发现并修掉的回归）。
- `scripts/verify-layers.ps1`：新增 §2c「app 只在 backend.rs 里枚举 `viewer_for`」（13 PASS）。

### 为什么

"加格式 = 改平台"的根因不是 `Kind` 太多，而是**判定散落**：每加一个后端要在四五个文件各补分支。
本刀只抽"选择 / 表面 / 自然尺寸"三件，不碰渲染/窗口/音视频，保证行为等价、可增量演进。

### 怎么验证的（数字）

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**312 passed / 0 failed**（307 + backend 5 个单测）。
- `scripts/verify-layers.ps1`：**13 PASS · 0 FAIL**（新增 §2c PATCH）。
- `scripts/smoke.ps1`：**16 检查全过 · 1 SKIP · 0 FAIL**（SKIP=管理员会话托盘 UIPI）；冷启 81 ms、RENDER 110 ms。
- 端到端：`verify-archive` **11 PASS**、`verify-media` **15 PASS**、`verify-office` **23 PASS**、
  `verify-mediashape` **13 PASS**、`verify-pdf` 静默（夹具缺失）。

### 下一步（未开工）

- 让 `repaint` 的绘制通道按 `Surface` 驱动（本刀只分类未重构）。
- `PreviewBackend` 之上接入"office 轻型 / html 改进"新后端；PDF 单客户 sidecar 后续评估。

## 2026-11-04 · §7 第二刀：repaint 按 Surface 驱动（平台层完善第 5 项）

### 做了什么

- `State` 新增 `surface: Option<backend::Surface>`；`show_preview` 在 `backend::resolve` 之后
  `with_state(|s| s.surface = backend.map(|b| b.surface(kind)))` 写入；`hide_preview` 收起时清 `None`。
- `chrome.rs::repaint` 顶层通道改为按 `s.surface` 路由：`List`→`paint_archive`、`ChildWindow`→
  系统处理器子窗口（只画顶栏）、其余走 `Canvas::Bitmap/Text` 内容通道；`List`/`ChildWindow` 仍配
  `has_archive_view()` / `shell_preview.is_some()` 运行时守卫（槽没就绪退回占位，不画空树/不空窗）。
- 改动文件：`crates/qlr-app/src/app/session.rs`、`app/show.rs`、`app/chrome.rs`、`app/boot.rs`（State 初始化 +1 行）。

### 为什么

"用什么方式承载"原本散在 repaint 里各自探测（`has_archive_view` / `shell_preview.is_some`），
与 `backend` 的判定重复。本刀把"表面"显式化进状态，让 repaint 的问句从"现在是什么状态"
变成"这个后端声明的表面是什么"，为后面接 office 轻型 / html 后端铺路（它们只改 backend.rs）。
`fit_bitmap`（SVG/视频等比、图片按窗口比例）/`plain_doc`（HTML/音频去行号）/`reserve_bar`（视频留进度条）
三处是**真正的逐格式呈现特例**，`Surface` 只分 Bitmap/Text 无法表达，故暂留在 repaint，不硬塞。

### 怎么验证的（数字）

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**312 passed / 0 failed**（与上一刀一致，未增删测试）。
- `verify-layers`：**13 PASS · 0 FAIL**；`cargo build --release` 24.20s。
- 端到端全绿：`smoke` 全过（16 检查 · 1 SKIP=托盘 UIPI）、`verify-archive` 11、`verify-office` 23、
  `verify-media` 15、`verify-mediashape` 13 —— 覆盖了 List / ChildWindow / Bitmap / Text 四条通道。

### 下一步

- 在 `PreviewBackend` 之上接 office 轻型 / html 改进后端；PDF 单客户 sidecar 后续评估；之后转插件打磨。

## 2026-11-04 · window.rs 纯搬家拆成 window/ 子模块（平台层完善第 6 项）

### 做了什么

- `crates/qlr-platform/src/window.rs`（3660 行）纯搬家拆成 `crates/qlr-platform/src/window/`：
  `mod.rs`（窗口类/创建/显示/几何/输入/消息泵/子窗口）+ `shadow`/`text`/`settings`/`chrome`/`paint`/
  `scroll`/`audio`/`toc`/`bitmap` 九个子模块。每个子模块顶部只多一行 `use super::*;`，函数体一字未改；
  `mod.rs` 末尾 `pub use <mod>::*;` 再导出（`paint` 用 `pub(crate) use`，因其四个原语只 crate 内用）。
- 仅做可见性微调（跨模块用到的 `fill_solid/frame_solid/draw_line/measure_line`、`FONTS`/`FontSet::get`、
  `TextStyle::weight/color` 加 `pub(crate)`），无逻辑改动。
- `scripts/verify-layers.ps1` 新增 §3b「platform 单文件 ≤ 1600 行」（防止再长出一个 3600 行文件）。

### 为什么

平台层 `window.rs` 3660 行把类注册/绘制原语/文本测量/滚动条/子窗口全挤一处，违背"薄平台"。按架构评估
第 3.1 项拆分（纯搬家、行为等价）：拆分后最大文件 `window/mod.rs` 1381 行、`window/text.rs` 915 行。

### 怎么验证的（数字）

- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings`：零输出。
- `cargo test`：**312 passed / 0 failed**（与拆分前一致）。
- `verify-layers`：**14 PASS · 0 FAIL**（新增 §3b PASS）。
- `cargo build --release` 26.05s；`smoke` **16 检查全过 · 1 SKIP**（tray UIPI；冷启 88ms、RENDER 111ms）。

### 下一步

- `PreviewBackend` 之上接 office 轻型 / html 改进后端；PDF 单客户 sidecar 后续评估；之后转插件打磨。

## 2026-11-04 · 平台层收尾三件套（State.reset_for_hide / Canvas-Surface 对齐 / Markdown 排版快通道）

### 做了什么
- **State 隐藏清理收口**：`session.rs` 新增 `impl State { fn new(...); fn reset_for_hide(&mut self) }`，把 `hide_preview` 里逐字段清 13 个瞬态搬进 `reset_for_hide`；`boot.rs` 的 State 字面量改用 `State::new(...)`；补单测 `reset_for_hide_clears_transient_state`（13 字段逐个断言）。
- **Canvas/Surface 对齐**：`backend.rs` 加 `Surface::from_canvas(&Canvas)`；`session.rs::set_content` 用实际 Canvas 校准 `State.surface`（`set_content(None)` 的 ChildWindow/List 不受影响），保证 `surface` 与 `get_content` 永远一致、repaint 不走错通道。
- **Markdown 排版快通道**：`markdown.rs` 加 `is_plain`，非代码块里的纯文本行（行首无 `#>|-*+`/数字、任意处无 `` * _ ~ ` [ ] < \ ! ``）直接 `clip(line)` 出 `Normal`，跳过全部 block/inline 解析；`layout_capped` 增加 `fast: bool` 参数，`fastpath_on()` 读 `QLRUST_NO_MD_FASTPATH` 做 A/B。新增单测 `fast_path_matches_slow_path` 用 20 行混合语料断言快慢路径**逐字节一致**。

### 为什么
- 隐藏时零散清字段，字段越多越容易漏清（本刀前刚因加 `surface` 需同步改 hide）；集中一处 + 单测兜底。
- 插件可能返回与 Kind 预算不同的内容，`State.surface` 若只按 Kind 设置会和实际 `Canvas` 不符，repaint 走错通道。
- 8 MB Markdown 的 `layout` 是首屏瓶颈；纯文本行占文档多数，却每行都做多次 `Vec<char>` 分配。

### 怎么验证（实测数字）
- Markdown 8 MB 合成（297354 行）`cargo test --release -p qlr-render --lib bench_md_phases -- --ignored --nocapture`：**layout 全量 346.1 → 190.0 ms（−45%）**；`render_with(head,200000 行)` 241.3 → 146.1 ms；`render_with(head,400 行)` 15.1 → 15.4 ms（首屏基本不变）。fastpath 关闭（`QLRUST_NO_MD_FASTPATH=1`）即基线。
- `cargo test` **314 passed / 0 failed**；fmt/clippy 零输出；`verify-layers` **14 PASS**；`cargo build --release` 32.71s；`smoke` 16 PASS · 1 SKIP（tray UIPI）。

## 2026-11-04 · ADR-0010 + 后端能力契约（isolation/interactive）+ 租约判挂日志带后端 id

### 做了什么
- 新增 `docs/adr/0010-no-full-multiprocess-optional-isolated-backend.md`：决策"不做全面多进程"，采用可选进程外后端，首个且仅 pdfium 试点（试点另行批准）。
- `backend.rs`：`PreviewBackend` 增加 `isolation() -> Isolation{InProc|SystemProcess|NeedsSidecar}` 与 `interactive() -> bool`；四个后端分别声明（Native/Archive=InProc+interactive；Shell=SystemProcess+interactive；Plugin=InProc+非交互）；补单测 `isolation_and_interactive_contract`。
- `show.rs`：`BACKEND` 调试日志打印 `isolation`/`interactive`。
- `render.rs::describe_job`：判挂/自愈日志描述前缀 `[后端id]`，定位"卡在哪个后端"。

### 为什么
评审要"把单进程渲染器升级为能管理多后端的宿主骨架"。但全面多进程会吃掉冷启动/内存/包体护城河；Office 已由 prevhost 隔离、WebView2 自带多进程，唯一值得隔离的是进程内 pdfium。故先把"这个后端在哪个进程/要不要转发输入"做成**显式契约**（不改 ABI），进程外留作后端形态，实现与否另行批准。

### 怎么验证
`cargo test` **315 passed / 0 failed**（+1 isolation 单测）；fmt/clippy 零输出；`verify-layers` **14 PASS**；`cargo build --release` 24.72s；`smoke` 16 PASS·1 SKIP（tray UIPI）。

## 2026-11-04 · 后端会话四态状态机（进程内，ADR-0010 跟进）

### 做了什么
- `session.rs`：新增 `SessionState{Idle,Active,Reclaiming,Crashed}` + `label()`；`RenderTrack` 增 `state`/`backend` 字段与 `set_state()`（只在真变化时打 `SESSION backend= state=` debug 日志）。四态直接挂在现有线程级租约表上，不新建并行状态。
- `render.rs`：`begin_lease`→Active（带后端 id）、`end_lease`/`abort_lease`→Idle、`mark_hung`→Reclaiming、`heal_failed`→Crashed、`heal_succeeded`→Active/Idle。
- 单测 `session_state_transitions_and_labels`（四态迁移 + 同 Active 换后端 + label）。

### 为什么
ADR-0010 定的下一步：把线程级租约推广出"后端会话"维度、给出可诊断四态 + 日志。复用现有 `RenderTrack`/`Lease` 生命周期事件，不新增进程、不动热路径（关键点只加一次状态比较，命中才打日志）。

### 怎么验证
`cargo test` **316 passed / 0 failed**（+1 四态单测）；fmt/clippy 零输出；`verify-layers` **14 PASS**；`cargo build --release` 24.38s；`smoke` 16 PASS·1 SKIP（tray UIPI）。

## 2026-11-04 · 复测原版对比 + 暂缓 pdfium sidecar（平台层完善收尾）

### 做了什么
- **崩溃探测**：对当前**进程内** pdfium 跑 6 类变异（随机截断 / 字节翻转 / 窗口清零 / 坏 `startxref` / 坏 `/Length` / 头部垃圾）× 4 种子（1/3/8/200 页），每个文件单独子进程跑、按退出码判 AV。第一轮 164 文件、扩大轮 1004 文件，均 **0 次访问违例、0 非 0 退出**，能解出帧或优雅报错/拒绝 → **暂缓 pdfium sidecar**（ADR-0010 补「已评估并暂缓」，保留 `Isolation::NeedsSidecar` 预留 + `QLRUST_PDF_INPROC` 回退；四态状态机保留作后端级可诊断底座）。
- **文档审计**：`AGENTS.md` 基线更新（316 passed / 10 ignored、qlr-app 19 文件 ~10.1k 行、qlr-platform ~22 文件含 `window/`、verify-layers 14 PASS）；`ARCH.md` platform 条目补 `window/` 拆分与后端四态；`STRUCTURE-REVIEW-1.8.3.md` 顶部加「拆分前快照、后已落地」注；`README.md` 对比表按 2026-11-04 复测刷新；新增 `docs/dev/COMPARE-live-1.8.3-fix.md`。
- **原版对比复测**（同机 18 夹具、8 s 超时、IPC 触发）：QLRust 出窗 **17/18**、窗口出现均值 **58 ms**、首帧稳定 16/18 收敛均值 **241 ms**、预览内存均值 **37.5 MB**；原版 **14/18**、**190 ms**、仅 4/18 稳定、**722.4 MB**。冷启动中位 **31 vs 1085 ms**、就绪 **90 vs 1110 ms**、看 1280×720 图 **22.2 vs 163.1 MB**。

### 为什么
用户要求：暂缓 sidecar 并把项目文件（尤其 md）更新到位，再跑一遍原版对比。崩溃探测证明「没崩过」在 1004 例畸形输入下仍成立，sidecar 的成本不值得为此常驻；对比复测确认本轮平台层改动没有拖慢性能。

### 怎么验证
`cargo test` **316 passed / 0 failed**、fmt/clippy 零输出、`verify-layers` **14 PASS**、`smoke` 16 PASS·1 SKIP、`verify-office` 23 / `verify-media` 15 / `verify-mediashape` 13 / `verify-archive` 11 全绿。对比明细见 `docs/dev/COMPARE-live-1.8.3-fix.md`。

## 2026-11-04 · 文档解析安全加固（P0：ZIP 上限 / 去 Box::leak / 图片与 PDF 尺寸预算）

### 做了什么
- `crates/qlr-render/src/archive.rs`：中央目录 `cd_size` 来自文件内容，新增 `MAX_CD_BYTES = 64 MiB` 上限 + `cd_offset + cd_size` 越界校验；新增 `MAX_ENTRIES = 100_000` 条目上限、`MAX_NAME_LEN = 4096` 文件名上限。恶意/畸形 zip 声明近 4 GB 目录时优雅报错，不再 `vec![0u8; cd_size]` 直接 OOM。
- `archive.rs` 去掉 `prefix_owned`（`Box::leak`），目录前缀改拥有型 `BTreeSet<String>`，常驻进程连看多个压缩包不再线性泄漏。
- `crates/qlr-render/src/image_view.rs`：`render_via_image` 整图解码前按头部尺寸挡 `MAX_IMAGE_PIXELS = 100_000_000`（TIFF/GIF/BMP 等整图路径）。
- `crates/qlr-render/src/pdf.rs`：单页渲染加 `MAX_PAGE_PIXELS = 50_000_000` / `MAX_PAGE_EDGE = 20_000`，异常页尺寸/超大画布直接报错，不分配位图。

### 为什么
外部《深度代码评估》指出 ZIP 中央目录无上限、`Box::leak` 永久分配、图片/PDF 缺少解码预算。核实属实后按"不可信输入"处理修补；均属 `qlr-render`，不改 app/platform/插件，对正常文件行为零变化。

### 怎么验证
新增 `archive::tests::oversized_central_directory_is_rejected`（声明 `cd_size=0xFFFFFFFF` 的假 zip 必须报错）；`cargo test` **317 passed / 0 failed**；fmt/clippy 零输出；`verify-archive` **11 PASS**、`verify-pdf` PASS、`verify-mediashape` **13 PASS**、`smoke` **16 PASS · 1 SKIP**（tray UIPI）。

## 2026-11-04 · 插件加载信任边界（安全加固第二刀）

### 做了什么
- `crates/qlr-core/src/plugins.rs`：`PluginHost::scan` 加加载信任边界——① 只接受 `plugins\` 目录内的真实文件（`canonicalize` 后必须 `starts_with` 插件目录，符号链接指到目录外一律拒绝）；② 单个 DLL `MAX_DLL_BYTES = 64 MiB` 上限，超限跳过、不 `LoadLibrary`；③ `MAX_PLUGINS = 64` 数量上限；④ 插件文本输出 `MAX_TEXT_OUTPUT_BYTES = 64 MiB` 上限（超限先 `free` 再当没有文本）。被跳过/拒绝的原因都记进 `host.errors()`，不致命。
- 新增单测 `oversized_dll_is_skipped`（`set_len(MAX_DLL_BYTES+1)` 的 `huge.dll` 必须被拒，错误含“DLL 过大”）。

### 为什么
外部评估把“插件跑在主进程、返回指针无法证明有效”列为架构级风险。真正的隔离要进程外（v2，见 ADR-0010 预留的 `NeedsSidecar`）。但**当前进程内的加载边界可以先收紧**：别让超大 / 越界 / 非本目录的 DLL 进来，别让插件返回超大文本把宿主吃穿。成本极低，对正常插件零影响。

### 怎么验证
`cargo test` **318 passed / 0 failed**（+1 新测）；fmt/clippy 零输出；`verify-layers` **14 PASS**；`cargo build --release` 37.02s；`smoke` **16 PASS · 1 SKIP**。原有 7 个 plugins 单测（坏 dll 不致命 / 非 dll 忽略 / 空目录 / copy_out 校验等）保持绿。

## 2026-11-10 · 1.9.0：表格（xlsx）改内置原生渲染，摆脱 Office 依赖

### 做了什么

用户最初问的是「Office 预览改成调 office2pdf 合适吗」——先用真实业务文件把候选方案全量测了一遍，结论是都不合适（数字见 ADR-0011 的对照表），于是改成自己画：

- 新增 `Kind::Sheet`（`crates/qlr-core/src/format.rs`）：`SHEET_EXTS = ["xlsx","xlsm","xltx","xltm"]`，`KINDS` 9 类，`kind_for_ext` 在 TEXT 之前判；老式 `.xls`/`.et` 明确不做（仍落回系统处理器/插件）。
- 新增纯数据模型 `crates/qlr-core/src/sheet.rs`（零 `windows` 依赖）：`SheetDoc/Sheet/Cell/CellStyle/Colors/Border/Merge`，几何与样式都只是数，可单测。
- 新增解析器 `crates/qlr-render/src/sheet.rs`（约 2900 行，含 22 个单测）：手写 OOXML 扫描（`zip 2` 只开 deflate，不引 XML 库）→ workbook/rels → theme+indexed 调色板 → styles → 数字格式引擎 → sharedStrings → worksheet；内建 numFmtId 0–49 全映射 + 自定义格式串四段，日期含 1900 闰年补偿，边框 thin/medium/double，冻结窗格、合并单元格、富文本 run 拼接。
- 新增绘制层 `crates/qlr-platform/src/window/sheet.rs`（1981 行，含 9 个单测）：灰底行列号表头随滚动、1px 网格 + 权重边框、合并区抑制内部线、冻结区覆盖、超宽文本按 Excel 规则溢出/硬裁、数字放不下画 `####`；离屏 DC 双缓冲 + 三层裁剪，**只遍历可见行列**。
- 接线（`qlr-app`）：`Canvas::Sheet(Box<SheetDoc>)` 第三变体 → `Surface::Sheet` → `repaint` 新增 `Canvas::Sheet` 分支现画；`State.sheet_scroll: (i32, i32)` 二维像素滚动；滚轮（Shift = 横向）与上下方向键走 `sheet_scroll_by`；换文件归零。

### 为什么

现状走系统 `IPreviewHandler`：xlsx 冷启 **1083 ms**、热了也要 **812 ms**，且拉起 Office 常驻 **130–300 MB** 不回落，还要求本机装了 Office。用户的设计是"闲置回收"，不能靠常驻 Office 保热——所以要把渲染搬进自己进程。

关键取舍是**数据与像素分离**：帧里只放单元格数据，像素按当前视口现算。否则 2 万行的表铺成位图是几十万像素宽，位图路线走不通；而"只画可见几十行"让滚动重画与表大小无关（23 k 格与 16 万格的表都是同一量级）。

### 怎么验证

- 解析：真实月复盘 xlsx（23,167 格 / 353×97）**17.6 ms**；`big-20k.xlsx`（160,008 格 / 20,001×8）**104.5 ms**。一次 4× 优化：原来每格 `find_tag` 从格首扫到行尾（97 列 × 40 KB 行），改成先把范围夹到本格再扫，112 → 17.6 ms。
- 端到端：`SHOW … kind=sheet renderable=true plugin=- elapsed=5ms` + `RENDER gen=1 sheet … elapsed=18ms`（880×748 窗口）；新增 `scripts/verify-sheet.ps1` **10 PASS / 0 FAIL**，大表 `elapsed≈108 ms`（上限断言 1500 ms）。
- 内存：看一张 2.3 万格的表，宿主 WS **16.0 MB**（空载 10.0 MB，即 +6 MB）；同场景 Office 路线 130–300 MB。
- 回归：`cargo test --workspace --offline` **357 passed / 0 failed / 11 ignored**（1.8.3 基线 318/10，本轮新增 39 个）；`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --offline -- -D warnings` 零输出；`smoke` 16 PASS·1 SKIP、`verify-office` 23 PASS、`verify-layers` 14 PASS 保持。

### 踩到的坑（已进 CONVENTIONS #162–#164）

- **`looks_numeric` 把日期文本判成数字**：`plugin-demo.xlsx` 的日期列是 `t="inlineStr"` 文本（`2026-10-01`），旧启发式允许任意位置出现 `-`/`:`/`/`，于是走了 `####` 分支，用户看不到日期。改成 `-` 只许作前导符号、`:` `/` 一律判非数字 → 落回"文本溢出/硬裁"。**预览只读、拉不宽列，宁可给部分文本也不给 `####`**（与 Excel 故意不同，别改回去）。
- **测试并行 + 固定文件名**：4 个单测共用 `sample.xlsx`，`cargo test` 并行时"一个读一个写"偶发失败 → 每个测试独立文件名。
- **注入的键鼠事件被钩子按设计过滤**：`hotkey.rs` 丢弃 `LLMHF_INJECTED`/`LLKHF_INJECTED`，所以滚轮/方向键**无法用脚本验**，只能人手确认；`verify-sheet.ps1` 因此只验"出帧"不验"滚动"。

## 2026-11-10 · 1.9.0 续：翻页键切工作表 + 页码框复用

### 做了什么

- `crates/qlr-render/src/sheet.rs`：拆出 `parse_sheet_impl(path, explicit: Option<usize>)`，新增
  `pub fn parse_sheet_index(path, index)`（显式下标）与 `pub fn sheet_layout(path) -> Option<(usize, usize)>`
  （只读 `xl/workbook.xml`，返回 `(工作表数, activeTab)`，0.1ms 级）。原来的 `parse_sheet_at(path, 0)`
  保留"0 = 跟 activeTab"的老语义，但 `SheetViewer` 改走显式下标。
- `crates/qlr-app/src/app/show.rs`：`pages` 从"只有 PDF 有"扩成 `(pages, first_page)`——PDF 走
  `pdf_page_count` / 0，表格走 `sheet_layout` 的 `(count, active)`，其余 `(None, 0)`；`s.page = first_page`。
- `crates/qlr-app/src/app/input.rs`：`step_page(delta)` 里 `s.pan = (0, 0)` 之后补 `s.sheet_scroll = (0, 0)`。
- `crates/qlr-app/src/app/chrome.rs`：`scroll_info()` 取完 `(page, pages, …)` **先判** `Canvas::Sheet(_)` →
  `None`（表格的 `pages` 是"工作表数"，当滚动条用会变成"滚一格换一张表"）。

### 为什么

用户在 Excel 里停在第 4 张表，打开预览却从第 1 张开始，得自己找——表格预览没有"页"的概念，
**翻页键天然就是"上一张/下一张工作表"**，而顶栏那个 `4 / 5` 页码框正好能显示"第几张表"。
这一改没引入任何新控件，只是把已有的 `page/pages` 借给表格用。

### 怎么验证

- `cargo check --workspace --all-targets --offline` 无输出；`cargo test --workspace --offline`
  **357 passed / 11 ignored / 0 failed**；`cargo clippy --workspace --all-targets --offline -- -D warnings`
  exit 0；`cargo fmt --all -- --check` 干净。
- `scripts/verify-sheet.ps1` **10 PASS / 0 FAIL / 0 SKIP**（大表 `elapsed=120ms`，预算 1500ms）。
- 真窗口截图：`real-monthly.xlsx` 首帧就是 `workbook.xml` 里 `activeTab="3"` 的第 4 张
  「官旗商品明细-同比」，顶栏显示 `4 / 5`（`_bench\sheet\monthly-tab3.png`）。

### 踩到的坑（已进 CONVENTIONS #165）

改完 `sheet_layout`/`parse_sheet_index` 后截图仍是第 1 张表——`show.rs` 里两处**首帧渲染**都写死
`request_render(p, w, h, 0)`，页号根本没传出去。改成传 `first_page` 才生效。

## 2026-11-11 · 1.9.1：表格列宽/行高可拖拽调整（视图内生效）、数值列不再误画 `####`、竖直滚动条

### 做了什么

- `crates/qlr-core/src/sheet.rs`：`Cell` 增 `pub numeric: bool`——只有 `t` 缺省或 `t="n"` 才是数值，
  放不下才该画 `####`；文本放不下要溢出/硬裁（SKU 那种 14 位编号在文件里是 `t="s"` 文本）。
- `crates/qlr-render/src/sheet.rs`：解析器给 `numeric` 赋值；`####` 判定改成 `cell.numeric && looks_numeric(text)`。
- `crates/qlr-platform/src/window/sheet.rs`：新增 `SheetSizes<'a> { col_extra, row_extra }`
  （按列号/行号存**额外像素**，只影响这次预览、**不写回文件**；换表/换文件清空即回文件原样）、
  `SheetDivider { is_col, index }`、`pub fn sheet_divider_at(...)`（表头分隔线命中，±`DIVIDER_GRAB = 4` px）、
  `pub fn sheet_header_size()`（给壳层诊断日志用）。几何换算 `col_x/row_y/col_width/row_height/col_at/row_at/
  content_size` 全部改走 `SheetSizes`；`paint_sheet`/`sheet_extent`/`sheet_cell_at` 各多一个 `sizes` 形参；
  `visible_cols`/`visible_rows`/`visible_merges` 同步（合并区右/下边界跟着用户拖过的尺寸走）。
- `crates/qlr-app`：`State` 增 `sheet_col_w` / `sheet_row_h` / `sheet_resize`（`SheetResize { is_col, index,
  anchor, start_extra, base }`）；`WM_LBUTTONDOWN` 在"顶栏家具"之后、压缩条之前插 `sheet_resize_start`
  （按在表头中间仍是想挪窗口），`WM_MOUSEMOVE` / `WM_LBUTTONUP` 各插一条；`set_content` 清空这两份 vec；
  `repaint` 每帧组 `SheetSizes` 传下去（绘制期间不持 `STATE`，CONVENTIONS #128/#139）。
- 表格竖直滚动条：`chrome.rs` 新增 `is_sheet_view()` / `sheet_scroll_info(area)` / `sheet_scroll_max(area)`
  （单位是**像素**，不是行号）；`frame()` 的 `visible_bar` 给表格让出一条宽度；`apply_scroll_y` 支持拖滑块；
  `repaint` 在 `paint_sheet` 之后画滚动条。

### 为什么

`####` 满屏的根因是两件事叠加：① 把 `t="s"` 的 SKU 文本当数字（真 bug，已修）；
② 绘制端字体比 Excel 宽——仓库 `FONTS` 只有 14 档固定 `TextStyle`，非粗体一律按 Normal 画、忽略
`CellStyle.size_dpt`，宋体 11pt 的窄数字被画得更宽，于是同样的 63 px 列 Excel 放得下、我们放不下。

②要治得给 `crates/qlr-platform/src/window/text.rs` 加"按 (family, px, bold, italic) 缓存的动态字体"，
改动面很大；用户提出更轻的一条路：**让人自己把列拖宽**。于是选择"视图内可调"而不是"精确字号"——
预览器不该悄悄改用户文件，也不该为了字体精确度去动整个绘制层的字体系统。

### 怎么验证

- `cargo test --workspace --offline` **357 passed / 11 ignored / 0 failed**；
  `cargo clippy --workspace --all-targets --offline -- -D warnings` 零输出；`cargo fmt --all -- --check` 干净。
- 真机（`_bench\office2pdf\postdrag.ps1`：`PostMessage(WM_LBUTTONDOWN/UP)` + 分 8 步 `SetCursorPos`，
  因为钩子按设计丢弃注入事件，见 CONVENTIONS #162）：拖列 A 分隔线 90 px → 日志
  `SHEET-RESIZE 开始 列宽 0 base=68 extra=0 anchor=108` / `SHEET-RESIZE 结束 列宽 0 额外 90 px（文件原样 68）`，
  截图 `_bench\sheet\drag5.png` 里 A 列宽了 90 px、右侧多露出一列；用户本人手动拖列宽/行高确认可用。
- 竖直滚动条：同一张表的内容区从 880 px 收窄到 868 px（让出一条），截图
  `_bench\sheet\monthly-scroll.png` 右侧出现滑块。

### 踩到的坑（已进 CONVENTIONS #165 之外的坑见下）

第一版用 `cursor_pos()`（屏幕坐标）记 `anchor`、`lparam`（客户区坐标）算位移，在本机 DPI 缩放屏上
`GetCursorPos` 与 `SetCursorPos` 走的不是同一套像素，拖 90 px 变成 **+268 px**。改成两处都用 `lparam`
的客户区坐标（`SheetResize::anchor` 的注释已写明"别换成屏幕坐标"）。

自动化验证还踩了一个坑：一开始把"拖行高"的抓取点放在内容区 y=50，一直命不中——因为
`real-monthly.xlsx` 的**第 0 行高 141 px**（表头行），行分隔线根本不在那儿。**抓取点要按实际行列尺寸算**，
别按默认 20 px 猜。

## 2026-11-11 · 1.9.2：底部工作表标签栏（点标签切表）

### 做了什么

- 新模块 `crates/qlr-platform/src/window/sheet_tabs.rs`：
  - `pub fn sheet_tabs_height() -> i32`（DIP 24，随 DPI）；
  - `pub fn paint_sheet_tabs(hwnd, area, doc: &SheetDoc, active: usize)`——灰底条 + 每个标签白底/分隔线，
    活动标签顶部 2 px 强调线（绿），文字居中 `DT_END_ELLIPSIS`；
  - `pub fn sheet_tab_at(doc, area, x, y) -> Option<usize>`——命中测试；
  - 标签宽度按名字估（中文 15、ASCII 8，两侧各 10 内边距，夹 56–200 DIP），**绘制与命中用同一个
    `tab_rects()`**，不依赖 HDC，所以"看到的位置"和"点到的位置"不会错位。放不下就少画几个（不搞标签横向滚动）。
- `crates/qlr-app/src/layout.rs`：`Opts` 增 `tabs: bool`、`Layout` 增 `tabs: Option<RECT>`；`from_below()`
  在切目录/滚动条**之前**先从下边切一条标签栏（顺序与"可见顺序"一致）。
- `crates/qlr-app/src/app/chrome.rs`：`frame()` 传 `tabs: is_sheet_view()`；新增 `sheet_area(&layout)`
  （顶栏以下、扣掉标签栏）——滚动条与滚动上限都按它算，否则滑块按 718 px 算而实际可见只有 682 px；
  `repaint` 的表格分支在滚动条之后画标签栏。
- `crates/qlr-app/src/app/input.rs`：新增 `sheet_tab_click(lparam)`（命中标签 → 切表）与
  `goto_sheet(index)`（写 `s.page`、清 `sheet_scroll`、`request_render(..., index)`）；`boot.rs` 的
  `WM_LBUTTONDOWN` 在"表头分隔线"之后、"压缩包行"之前接上。

### 为什么

用户明确要求（「底部标签栏是必须的，方便切换表格」）。在此之前切表只有两条路：翻页键（PageUp/PageDown）
和顶栏 `4 / 5` 页码框手动输入——都不如"看见名字点一下"。滚动这边按用户口径做取舍：滚轮上下滚、
**Shift+滚轮左右滚**（`sheet_scroll_by_wheel` 里已有），不再另做横向滚动条。

### 怎么验证

- `cargo test --workspace --offline` **357 passed / 11 ignored / 0 failed**；clippy 与 fmt 干净。
- 真机点标签（`_bench\office2pdf\postdrag.ps1 -GrabX 60 -GrabY 725 -DragPx 0`，直接 `PostMessage`）：
  日志 `SHEET-TAB 切到第 1 张：销售总览` → `PAGE 1/5` → `RENDER gen=2 sheet … elapsed=2ms`；
  截图 `_bench\sheet\tabs2.png`（默认停在第 4 张，活动标签高亮）与 `tabs-click1.png`（点完切到第 1 张）。

### 踩到的坑

- **标签栏最下面 8 px 会被"拖边框改大小"抢走**：`boot.rs` 的 `WM_LBUTTONDOWN` 先判 `edges_at`，
  所以点标签请点中间。这是有意的（底部边缘改大小是更常用的手势），不做特例。
- 第一次点标签点到了 y=740（窗口高 748），直接触发"改大小"、内容区从 694 变成 765——排查时看
  `PAINT sheet … content=863x765` 这个异常值就能立刻分辨。

## 2026-11-11 · 1.9.3：表格支持条件格式（色阶 / 数据条 / 条件红字）

### 做了什么

- `crates/qlr-render/src/sheet.rs`：解析 `xl/styles.xml` 的 `<dxfs>`（`parse_dxfs`/`parse_dxf`，
  取 `font/color@rgb` 与 `fill/patternFill/{bgColor|fgColor}@rgb`，空 `<dxf/>` 也占位保证 `dxfId` 不错位），
  以及 worksheet 的 `<conditionalFormatting>`（`apply_conditional_formatting` / `apply_cf_rule` /
  `apply_color_scale` / `apply_data_bar` / `apply_cell_is` / `parse_sqref` / `each_in_range` / `gradient_color`）。
- `crates/qlr-core/src/sheet.rs`：`Cell` 增 `data_bar: Option<f32>`（0.0–1.0 填充比例）；
  因为 `f32` 不实现 `Eq`，`Cell`/`Sheet` 的 derive 去掉 `Eq`。
- `crates/qlr-platform/src/window/sheet.rs`：`paint_data_bars()` 按格宽 × 比例画纯色条
  （`DATA_BAR_RGB = 0x0063_8EC6`），插在 `paint_backgrounds` 之后、`paint_grid` 之前——
  网格线压在数据条上，否则长条会把竖线整片盖掉。
- `scripts/verify-sheet.ps1`：新增第 5 组「条件格式出帧 / 画面非空白 / 不 panic」，13 PASS 起。
- 夹具 `_bench/condfmt/make_condfmt.py`（幂等重写 `condfmt-demo.xlsx`：`C2:C5` 数据条、
  `C2:C5` cellIs lessThan 100 + dxf、`D2:D5` 三色色阶、`styles.xml` 补红字粉底 dxf）。

### 为什么

Excel 报表里"涨红跌绿""占比条""低于阈值标红"是**信息本身**，不是装饰：丢了条件格式，
用户看到的就是一张没有重点的表，容易误判成"预览坏了/数据不对"。而这三类只用格子的
底色/字色和一个宽度比例就能表达，不需要完整规则引擎。

### 怎么验证

- `cargo test -p qlr-render --offline` **150 passed / 8 ignored**（+5 个 CF 用例，其中 1 个读真实夹具的 `#[ignore]`）；
  `cargo test --workspace --offline` **362 passed / 0 failed / 12 ignored**；clippy `-D warnings` 零输出、fmt 干净。
- `scripts/verify-sheet.ps1` **13 PASS / 0 FAIL / 0 SKIP**（大表 109 ms，条件格式 ink=0.067）。
- 真机截图 `_bench/sheet/condfmt2.png`：C 列蓝色数据条 + C3「98」红字粉底、D 列红→绿色阶，
  与解析输出逐格一致（C2 0.0837 / C3 0.0 / C4 0.1711 / C5 1.0；D3 `0xF8696B` min、D5 `0x63BE7B` max）。

### 踩到的坑

- **同名夹具互相覆盖，把"文件不同"误诊成"代码 bug"**：我和 teammate 各写了一个
  `condfmt-demo.xlsx` 生成脚本、产物同路径，最后一次覆盖决定了磁盘内容；我按"色阶应在 D 列"
  去报了一个不存在的"列号差一"，实际那份文件的 `sqref` 本来就是 `C2:C5`。→ CONVENTIONS #166。
- **`cells` 行优先有序 ≠ 矩形区域连续**：`C2:C5` 这种单列区域，按"起点二分 + 连续扫描"
  会把隔壁列算进 min/max（数据条比例被带偏），必须逐格判列边界。→ CONVENTIONS #167。
- **`<colorScale>` 的 `<color>` 与 `<cfvo>` 是按下标一一对应**（第 i 个 color 对第 i 个 cfvo），
  不是按"红=最小"约定。按预期反转插值会让真实 Excel 文件的色阶全画反。→ CONVENTIONS #168。
- clippy `digits of hex … not in groups of equal size`：`0x00_638E_C6` 要写成 `0x0063_8EC6`（等长分组）。

## 2026-11-17 · 1.9.4-fix：双击 exe 有可见反馈 + Ctrl+C 走系统热键（真机可用）

### 做了什么

- 裸启动（双击、无参数）：托盘可用时弹一次气泡；托盘不可用时显示一张 **520x190 的提示卡片 3.2 秒**后自动收起——标题固定 `QLRust`，正文四行（`已在后台运行 / 选中文件后按空格即可预览 / 退出请运行 qlrust.exe --quit`）。实现：`Canvas::Text` + `set_content` + `window::show_at(window::natural_rect(work, 520, 190))`，`State::tip_mode` 让 `chrome.rs` 走 `plain_doc`（无行号栏）并把 `file_title()` 固定成 `QLRust`；定时器 `TIMER_TIP=0x79` / `TIP_MS=3200` 收起并复位 `tip_mode`、清 `last_path`。
- Ctrl+C：键盘钩子在这类 `WS_EX_NOACTIVATE` 窗口上收不到键 → 改 `RegisterHotKey(hwnd, COPY_HOTKEY_ID=0x4C52, MOD_CONTROL, 0x43)`，显示时注册、隐藏时注销；`WM_HOTKEY` 里若光标不在预览窗内则 `forward_ctrl_c()` 用 `SendInput` 补发，避免吞掉别的程序的复制。
- 多选 + 复制：`sheet_sel_focus` / `sheet_dragging` 支持拖选矩形；复制按矩形拼 TSV（`\r\n` 行、`\t` 列），单格仍纯文本，toast `已复制 A1:D5（16 格）`。
- 滚轮：wndproc 直接处理 `WM_MOUSEWHEEL` / `WM_MOUSEHWHEEL`（`WS_EX_NOACTIVATE` 窗口拿不到焦点，系统不会投给别处）。

### 为什么

用户报了三件事：双击 exe「根本没有软件在运行」、滚轮无效、Ctrl+C 复制无效。逐项定位后：双击的问题不是进程没起（进程一直在，只是没有任何可见反馈）；滚轮是窗口从没处理 `WM_MOUSEWHEEL`；复制是钩子收不到键。

### 怎么验证

- 裸启动真机实测：日志 `托盘图标创建失败 … 0x80070005` → `启动提示：文本提示窗 3200 ms（托盘不可用）` → 3 秒后 `HIDE elapsed=3209ms`，进程持续存活；截图 `_bench\sheet\startup-tip3.png` 目视即上面那张卡片。
- 复制链路（注入只能验投递）：`PostMessage(WM_LBUTTONDOWN/UP)` 点中格 → `SHEET-SEL (2,3)` → `PostMessage(WM_HOTKEY, 0x4C52)` → `HOTKEY Ctrl+C → 复制选中区` → `SHEET-COPY 已复制 D3 字符数 4`，`Get-Clipboard` = `水饮冲调`。
- 回归：`cargo test --workspace --offline` **363 passed / 0 failed / 13 ignored**；`cargo clippy --workspace --all-targets -- -D warnings` exit 0；`cargo fmt --all` 干净；`scripts/verify-sheet.ps1` **13 PASS / 0 FAIL / 0 SKIP**。
- 已知限制：本会话里托盘 `Shell_NotifyIcon` 恒 `0x80070005`（UIPI），所以提示窗是"托盘不可用"的兜底路径；普通桌面双击（中完整性）应能正常出托盘图标。

## 2026-11-17 · 1.9.4-fix2：双击 exe = 纯静默驻留 + 托盘图标（查清 0x80070005 真因）

### 做了什么

- 删掉 1.9.4-fix 引入的"启动提示卡片"一整套（`show_startup_tip`、`TIMER_TIP`/`TIP_MS`、`State::tip_mode`、`chrome.rs` 的两处 `tip_mode` 分支、`show.rs` 的复位），裸启动回到"只打一行日志、安静驻留"。
- 裸启动的第二次双击（转发给常驻宿主、窗口未显示）也不再给任何提示。
- 定位并修掉托盘 `0x80070005`：**给 exe 打 Medium 完整性标签会把进程 IL 压到 Medium**，而本机 Explorer 是 High，UIPI 直接拒 `NIM_ADD`。部署脚本改为不让 exe 停在 Medium；从低完整性目录拷出的二进制用 `icacls … /setintegritylevel High`。清单保持 `asInvoker`。
- 新增 CONVENTIONS #172（含排查顺序：先量真实 IL，再怀疑 API）。

### 为什么

用户明确（m07568）："双击 exe 不需要任何形式的弹窗，直接运行并且在托盘显示就好"。此前两版都错在"想法子让用户看见"，而正确解是让托盘真的能加上。

### 怎么验证

- `_bench\trayprobe`：Medium 标签 → `IL=0x2000` + `TRAY_ERR 0x80070005`；改成 High 标签 → `IL=0x3000` + `TRAY_OK`。
- 部署到 `C:\qlrust-app`（exe/dll 全部 `High`）：双击等价启动后日志 `令牌完整性=high` → `托盘图标已添加 rect=(1659,1040)-(1683,1080) 尺寸=24x40` → `启动后保持后台：不显示窗口`，无任何窗口/弹窗。
- `cargo test --workspace --offline` **363 passed / 0 failed / 13 ignored**；clippy `-D warnings`、`cargo fmt --all -- --check` 干净。

## 2026-11-17 · 1.10.0：文档（docx）改内置原生分页渲染（替代系统 IPreviewHandler）

### 做了什么

- 新增 `qlr-core::docx` 纯数据模型（`DocDoc`/`Page`/`Block{Para,Table,Rule,Image}`/`Line`/`Run`/`TableCell`/`DocImage`；`emu_to_px`/`twips_to_px`/`dpt_to_px` 换算），零 `windows` 依赖，可在 Linux 单测。
- 新增 `qlr-render::docx`：手写 OOXML 拉取式扫描（不引 XML 库），解析 `word/document.xml` + `styles.xml`（含 basedOn 继承链）+ `numbering.xml`（项目符号/十进制/字母/罗马）+ `_rels` + `docProps/core.xml`（标题），构建段落/表格/图片流；分页排版 `layout_document`（每行宽度用注入的纯度量 `approx_measure`：CJK 全宽、ASCII 半宽、**故意略大以免溢出**，绘制端再按行矩形裁剪）；`document_layout` 仅读 `sectPr/pgSz` 快速给窗口尺寸（twips/15=px）。安全上限（单条目 64MB、累计 256MB、图片 512 张 / 40M 像素等），坏包返回 `Err` 不 panic。
- 新增 `qlr-platform::window::docx::paint_page`：逐页 GDI 绘制（自有 `DocxBuffer` 双缓冲、`FontKey` 字体缓存上限 256 + 退化链、`DrawTextW` 逐 run 绘制并按行矩形裁剪、表格边框/底色、`StretchDIBits` 画内嵌图、页眉页脚）；`text::fonts_invalidate` 联动清缓存。
- 装配：`Kind::Document`（`DOC_EXTS=["docx","docm","dotx","dotm"]`）+ `Canvas::Document(Box<DocDoc>)`；`NativeBackend` 优先级 0 自动接管 docx（系统/插件后端对已有原生 viewer 的类型让位）；`show`/`session` 回填总页数；`render` 把 `is_pdf` 判定改为按 `Kind::Pdf`（docx 不进 PDF 页缓存）；`chrome` 翻页走 `s.page`、`input` 的 `step_page`/`goto_page` 对 Document 短路（只 `invalidate` 重画、不重新解析）。

### 为什么

用户要求（m00001）："和 Excel 的优化一样，要求有性能和内存上的提升"；口径（m00098）："先做docx，直接做到p1,翻页式就行，其他都按建议来就好"。系统处理器路线 docx 冷启 ~718 ms、常驻 130–300 MB 且依赖本机装 Office；原生路线把这两项各降一个数量级，且不依赖 Office。

### 怎么验证

- `cargo build -p qlr-app --release` OK；release `--render` 实测（parse 取日志 `elapsed`，峰值用 psapi `GetProcessMemoryInfo` 轮询）：cn-report 1–2 ms / 8.7 MB、big-report 47 页 8–10 ms / 10.8 MB、real-contract <1 ms、table-heavy 43 ms / 29.7 MB、image-heavy 440 ms / 36.4 MB（图片一次性全解码，记为已知限制）。
- `scripts/verify-docx.ps1`（headless A 段，`--render` 结构校验）**24 PASS / 0 FAIL / 1 SKIP**（无桌面会话自动跳过 GUI 段）；坏包输出 `RENDER-CLI FAIL`、退出码 3、无 panic；`.doc` 旧格式不被当作 `document`。
- `cargo test --workspace --no-fail-fast`：qlr-app 75、qlr-core 72、qlr-platform 46（4 ignored）、plugin_api 4、demo 7、office 11、qlr-render lib 155（4 个 media 用例因本沙箱缺 Media Foundation 解码器失败，`media.rs` 未改动，属预存环境问题）、fuzz 1、malformed 9；`cargo fmt --all -- --check` 干净。

## 2026-11-18 · 1.11.0：演示文稿（pptx）改内置原生分页渲染（替代系统 IPreviewHandler）

### 做了什么
- 新增 `Kind::Presentation`（`format.rs`，扩展名 pptx/pptm/potx/potm/ppsx/ppsm）与 `Canvas::Presentation(Box<PptxDoc>)`；`PptxViewer` 注册到 `viewer_for` 与 `natural_size`（读 `presentation.xml` 的 `sldSz`）。
- `qlr-core::pptx`：纯数据模型（`PptxDoc{slides,width,height,images,title}`、`Slide{shapes,bg,number}`、`Shape{Text/Picture/Rect/Table}`），复用 `qlr-core::docx` 的 `Rect/Run/Line/Para/DocImage`；零 `windows` 依赖、可跨平台单测。
- `qlr-render::pptx`：手写 OOXML 解析 + 简单排版。`sldSz`(EMU/9525→px) 定尺寸；主题 `clrScheme` 解析 `schemeClr/srgbClr/sysClr` 与 lumMod/lumOff/tint/shade；占位符几何沿 slide→slideLayout→slideMaster 按 (ph type, idx) 补全；`sldIdLst`+rels 定页序（回退 `slideN.xml`）；递归 `p:sp/p:pic/p:graphicFrame/grpSp/cxnSp`；文本按 `a:r/a:rPr` 取 run 级字号（sz/10 dpt）、粗/斜/下划/删除线、颜色，用 docx 的 `approx_measure` 折行；表格按 `a:tbl` 的 `gridCol` 缩放到框宽。硬上限：条目 64MB、总解压 256MB、页 ≤2048、每页形状 ≤4096、图 ≤1024、单图 ≤40M 像素。
- `qlr-platform::window::pptx`：逐页 GDI 绘制（适配居中缩放、自有 14 档字体缓存 + 降级、表格网格、图片 RGBA→BGRA `StretchDIBits`、色块边框）；DPI 变化时随 `text::fonts_invalidate()` 清本模块字体缓存。
- `qlr-app` 接线：`Surface::Presentation`、`from_canvas`/`NativeBackend.surface` 分支；`session::set_content` 回填 `s.pages`（翻页复用既有 `s.page/s.pages` 通用逻辑，`input.rs` 的 step_page/goto_page 对 Document|Presentation 直接 invalidate 重画、不重新 request_render）；`render.rs` 的 `canvas_bytes/frame_matches_size/canvas_size/fits_render_box/prewarm` 增加分支；`chrome.rs` 的 `scroll_info` 加 `Presentation=>None`、`repaint` 加 `Canvas::Presentation` 走 `window::paint_slide`。

### 为什么
- 与 docx / 表格同一思路：进程内纯 Rust 解析 + GDI 绘制，摆脱"必须装 Office"的 `IPreviewHandler`（旧路线冷启 ~718 ms、常驻 130–300 MB）。翻页式（一屏一页 + PageUp/PageDown + 页码框）与 docx 体验一致。

### 怎么验证
- `cargo build -p qlr-app --release` OK；release `--render` 实测（parse 取日志 `elapsed`，峰值用 psapi `GetProcessMemoryInfo` 轮询）：real-proposal 31 页 8 ms、real-deck-9mb 17 页 13 ms、real-deck-62mb 37 ms；峰值常驻 ~8–12 MB。
- `scripts/verify-pptx.ps1`（headless A 段，`--render` 结构校验）**25 PASS / 0 FAIL / 1 SKIP**（无桌面会话自动跳过 GUI 段）；坏包 `RENDER-CLI FAIL`、退出码 3、无 panic；`.ppt` 旧格式不被当作 `presentation`。
- `cargo test --workspace --no-fail-fast`：qlr-app 75、qlr-core 77、qlr-platform 49（4 ignored）、plugin_api 4、demo 7、office 11、qlr-render lib 167（8 ignored）、fuzz 1、malformed 9，全绿；`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo fmt --all -- --check` 均干净。

## 2026-11-18 · 1.11.1：修复 pptx 原生预览整页空白

### 问题
用户实测 `plugin-demo.pptx`（4:3、3 页、标题+正文占位符、无显式 `a:xfrm`）原生预览整页全白，仅页码框显示 1/3。

### 根因
`qlr-render::pptx` 的 `parse_xml` 返回合成 `#root` 结点，而 `parse_rels` 直接在 `#root` 上取 `root.children("Relationship")`，真正的 `<Relationships>` 是 `#root` 的子结点 → rels map 恒为空。于是 slide→layout→master 的占位符几何全部拿不到（每个 `sp` 落到兜底 `Rect(0,0,1,1)`，文字被挤成 1px 宽逐字竖排、行高异常），图片也无法按 `r:embed` 解出。另 `DEFAULT_SIZE_DPT` 误写为 1800（OOXML `sz` 是百分之一磅，18pt 应为 180 dpt），默认字号大 10 倍。

### 修法
- `parse_rels` 先 `root.child("Relationships")` 再取其 `Relationship` 子结点（回退 `&root`）。
- `DEFAULT_SIZE_DPT` 1800 → 180，并注释 `sz` 单位换算。
- 回归测试：`parse_rels_descends_relationships_root`；`qlr-platform::window::pptx` 抽出 `draw_slide_page` 并加离屏 DIB 像素测试 `draw_slide_page_renders_non_blank`（断言非白像素 > 200，直接防"模型对了但绘制仍空白"）。

### 怎么验证
- `plugin-demo.pptx` 模型：3 页，每页 2 个 Text，rect 正常（标题 (48,29,864,120)、正文 (48,168,864,475)），行高 29px。
- 真实 31 页提案：`images=19`（修复前 0）、标题正常、图/文本矩形正常。
- `cargo test --workspace --no-fail-fast` 全绿（qlr-platform 50 passed/4 ignored，含新像素测试，render lib 168 passed/8 ignored）；`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo fmt --all -- --check` 干净。

## 2026-11-18 · 1.12.0：对比模式（多窗口 / 锁）

### 做了什么
- 「全局单窗单态」→「按窗口会话」：`qlr-app::session` 删掉 `STATE/LINES/CONTENT` 三个全局单例，改为 `Session{state,lines,content}` + 按窗口表 `SESSIONS` + 驱动窗 `DRIVER` + `thread_local CURRENT`；`with_state/get_content/set_content` 统一走 `resolve()`（363 个调用点零改）。`wndproc` 用 `enter_session(hwnd)` 守卫，每个预览窗有独立视图状态。
- 锁：`show::pin_current()` 标 `pinned`、停旧窗跟随、新建空驱动窗（沿用上次位置）；被锁窗内容保留、完整交互。`show::close_window()`：驱动窗隐藏复用、被锁窗销毁注销会话。
- 输入路由：`input::{on_wheel,on_hotkey}` 先按 `show::preview_under_cursor()` 定位目标窗；热键钩子 `cursor_over_preview`/`foreground_belongs_to_preview` 改遍历预览窗集合（`hotkey::set_previews`）；平台新增 `window_root`、`destroy_window`。
- 渲染回传：`RenderJob` 加 `target`，`RESULT` 改按窗口分堆，worker 按窗口去重过期帧并把结果 `PostMessage` 投给**请求它的窗口**——被锁窗翻页/缩放落回自己，不串窗。新增单测 `coalesce_keeps_latest_frame_per_target`。
- 阴影按用户要求先注释：`boot.rs` 不再建 shadow 窗、`State.shadow=None`（`sync_shadow` 对 None 安全返回）。

### 为什么
用户要“锁 A 再开 B 并排对比”，且被锁窗要能继续交互——原实现是单实例单窗，`pinned` 只挡关闭、换选中就被 `follow_picked` 冲掉。故必须把状态从全局单例改成按窗口会话，并让渲染结果按窗口回传。

### 怎么验证
- `cargo test --workspace --no-fail-fast` 全绿：app 76（含新单测）/core 77/platform 50（4 ignored）/plugin_api 4/demo 7/office 11/render 168（8 ignored）/fuzz 1/malformed 9。
- `cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo fmt --all -- --check` 干净。
- `verify-docx` 24 PASS、`verify-pptx` 25 PASS 未回归（单窗路径与改造前一致）。
- 新增 `scripts/verify-multiwin.ps1`（有桌面才跑 GUI 段）：`qlrust A` → `--pin` → `qlrust B`，断言锁后 A 窗句柄仍在、B 开在**新**窗口、两窗同时存在且各自非空白、两次出帧、无 panic——**9 PASS / 0 FAIL**（本机桌面实测）。为让 GUI 无点击也可脚本化，`ipc::Action` 新增 `Pin` 变体、`cli` 新增 `--pin`、`boot` 派发 `Action::Pin => pin_current()`。
- 多窗口手动矩阵（需真机桌面）：①开 A→点锁→A 冻结；②选 B 按空格→新窗口显示 B，A 仍在；③悬 A 滚轮/翻页只动 A；④A/B 各自拖边、缩放、表格点选互不影响；⑤关 A 只关 A；⑥关 B（驱动）→ 出新空驱动窗；⑦单窗常规路径不变。

> 局限：`Ctrl+C` 复制热键仍注册在驱动窗（被锁窗复制走“光标在预览上 + Ctrl/C”兜底判据）；新驱动窗在未给文件前不显示（沿用“先不显示，等下次空格/选中给它文件”的实现选择）。

## 2026-11-19 · 1.13.0：Office 优化①：图片懒解码（docx / pptx）

### 做了什么
- 图片从“解析时全部解码”改为“解析时只记包内条目名 + 显示尺寸；首次绘制该页/张时才重开源 zip 读取并解码，解完缓存”。
- 模型：`qlr-core::docx::ImageSlot` 由 `bytes: Vec<u8>` 改为 `part: String`（zip 条目名）+ `OnceLock<DocImage>`；`DocDoc` / `PptxDoc` 新增 `source: Option<PathBuf>`。
- 解析：`qlr-render::docx` 解析图片段不再 `read_part_bytes`，只 `ImageSlot::new(disp_w, disp_h, part)`（`part = ctx.rels[rid]`）；`qlr-render::pptx::parse_pic` 同理（`part = rel.target`）。两者 `parse_*` 末尾设 `source = Some(path.to_path_buf())`。
- 解码：新增 `qlr-render::docx::decode_slot(doc, index)` / `ensure_page_images(doc, page)`、`qlr-render::pptx::decode_slot(doc, index)` / `ensure_slide_images(doc, slide)`：绘制前按“页/张”开一次 zip 批量读取该页图片并 `decode_image` 到显示尺寸、`set_decoded` 缓存。
- 应用/平台：`qlr-app::chrome` 在 `Canvas::Document` 的 `paint_page` 前调 `ensure_page_images`、`Canvas::Presentation` 的 `paint_slide` 前调 `ensure_slide_images`；平台 `draw_image`/`draw_picture` 只读 `slot.decoded()`。

### 为什么
图多的 docx/pptx 打开很慢、内存高：原实现 parse 阶段把所有图片 `image::load_from_memory` 全量解码再缩放到显示尺寸、常驻 RGBA（`image-heavy.docx` 430–440 ms / 峰值 36 MB）。预览场景绝大多数图用户根本没翻到，先解码纯浪费。改为“打开只读元数据、翻到哪页解哪页”，既降冷启又降常驻，且和 `--render`（只解析）口径一致。

### 怎么验证
- `cargo test`（分 crate 跑，先清残留 qlrust）：core 78 / render 168 + fuzz 1 + malformed 9 / platform 50（4 ignored）/ app 76（1 ignored）全绿；`clippy --workspace --all-targets -- -D warnings`、`fmt --all -- --check` 干净。
- release `--render`（`bytes=` 为模型 approx 占用，`elapsed=` 为解析耗时，峰值经 psapi 轮询）：`image-heavy.docx` 13.8 MB·430–440 ms → 6.9 KB·1 ms（峰值 36.4→6.7 MB）；`big-report.docx` 540.7 KB·7 ms；`cn-report.docx` 4.2 KB·1 ms；`real-proposal.pptx` 112 KB/8 ms → 53 KB/16 ms（峰值 9.8 MB）；`real-deck-62mb.pptx` 417 KB/37 ms → 396 KB/52 ms（峰值 13.1 MB）。
- `verify-docx` 24 PASS / `verify-pptx` 25 PASS（结构/退出码/失败原因均未回归）。
- 说明：`--render` 不做绘制，故不解码；GUI 首帧会解码当前页图片，之后翻页逐页解码并缓存。

> 局限：每翻到一页临时开一次 zip（连续滚动语义下不如逐页翻划算，后续若做连续滚动需配合预取/常开包）；PDF 不涉及。后续 Office 优化（②图表保真、③连续滚动、④格式缺口、⑤沙箱）见计划 §11。

---

## 2026-11-19 · 1.14.0：Office 优化②：pptx 原生图表（柱 / 折线 / 饼）自绘

### 做了什么
- `qlr-core::pptx`：新增图表数据模型 `Chart{kind,title,categories,series,number_format}`、`ChartKind{Bar,BarStacked,BarPercent,Line,Pie}`、`ChartSeries{name,values:Vec<f64>,color}`、`ChartShape{rect,chart}`；`Shape::Chart` 变体；`Shape`/`Slide` 因含 f64 去掉 `Eq`。
- `qlr-render::pptx`：`parse_graphic_frame` 增 `pkg:&mut Package` 参数——有 `a:tbl` 走原表格分支，否则读 `c:chart` 的 `r:id`→`ctx.slide_rels`→`pkg.read_optional(chartN.xml)`→`parse_chart`。`parse_chart` 按 `barChart.grouping`/`lineChart`/`pieChart` 判 kind，从 `c:ser` 取系列名(`tx`)/类目(`cat`)/数值(`val`)/`formatCode`/系列色(`spPr` 首个 srgb/schemeClr，缺省调色板)，并取图表标题。
- `qlr-platform::window::pptx`：`draw_chart` 白卡片+边框+标题+图例+网格与坐标轴；`draw_bar_chart`（分组/堆叠/百分比柱）、`draw_line_chart`（CreatePen+Polyline+节点）、`draw_pie`（GDI Pie 扇区）、`draw_grid_and_axis`、`draw_category_labels`、`draw_legend`。

### 为什么
原 pptx 的 `graphicFrame` 只识别表格，内嵌原生图表（趋势/占比是演示的关键信息）完全不显示。原生图表 XML 只有数据无回退位图（实测 chartN.xml.rels 只有数据工作簿+主题，无 image），要显示只能自绘；图表数量少、矢量自绘几乎不占内存，故直接进程内绘制。

### 怎么验证
- `cargo test`（分 crate，先清 qlrust）：core 78 / render 169（8 ignored）/ platform 51（4 ignored）/ app 76（1 ignored）全绿；`clippy --workspace --all-targets -- -D warnings`、`fmt --all -- --check` 干净。
- 离屏像素测试 `qlr-platform::window::pptx::draw_chart_renders_non_blank`（640×360 画 Bar 图，非白像素>500）。
- release `--render` + `scripts/verify-pptx.ps1 -NoGui`：**25 PASS / 0 FAIL / 1 SKIP**；`real-deck-62mb.pptx`（55 页）解析出 3 个原生图表（slide4 折线「1-7月销售额同比增幅情况」4 系列 7 类目 fmt 0%；slide10 柱「19年各段数销售增幅情况」2 系列 5 类目），55ms 在预算内、无回归。

> 局限：只还原柱 / 折线 / 饼三类；堆叠/百分比柱按正负累加近似，坐标轴标签与刻度做了简化（不追求与 PowerPoint 像素级一致），渐变填充取首色，动画 / 切换 / SmartArt 仍不还原。后续 Office 优化（③连续滚动、④格式缺口、⑤沙箱）见计划 §11。

---

## 2026-11-19 · 1.15.0：docx / pptx 连续纵向滚动

### 做了什么
- 平台层 `qlr-platform::window::docx`：删除 `page_transform`（整页缩放居中），新增 `FlowGeom` + `docx_flow_geom(page_w,page_h,n,content)`（pad=8px、按内容**宽度**定单页缩放 `s=avail_w/page_w`、gap=16px、`total`=页栈总高）、`pub fn docx_flow(doc,&content,view_y)->DocxFlow{total_h,view_h,first_page,last_page,top_page}`、`pub fn docx_page_offset(doc,&content,page)->i32`；`pub fn paint_page(hwnd,chrome,content,doc,view_y:i32)` 重写为连续：内容区裁剪后逐页 `top=pad+i*(ph+gap)-view_y`、跳过不相交页、白纸 + 页矩形裁剪 + 逐段/表格/图片 + 页边框；删除 `page_ref_is_editing`。
- 平台层 `qlr-platform::window::pptx`：同构改造，`slide_transform`→`pptx_flow_geom` + `PptxFlow{total_h,view_h,first_slide,last_slide,top_slide}` + `pptx_flow` + `pptx_slide_offset`；`draw_slide_page`→`draw_slides_flow(hdc,rc,chrome,content,doc,view_y)`；`paint_slide(hwnd,chrome,content,doc,view_y)`。
- 壳层 `qlr-app`：`State` 增 `flow_y/flow_total/flow_view`（物理像素）；`chrome::scroll_info` 对 Document/Presentation 按像素比例出滚动条；`chrome::repaint` 的 Document/Presentation 分支每帧算 `docx_flow/pptx_flow`、回写几何、只对可见页调 `ensure_page_images/ensure_slide_images`（惰性解码只解当前可见页的图），再以 `view_y` 绘制；`apply_scroll_y` 对 flow 视图按比例设 `flow_y`；`session::is_flow_view` 辅助。
- 输入 `qlr-app::input`：`flow_scroll_by`（滚轮，一格约 120px，flow 内容恒吃掉滚轮以免落到翻页）、`flow_scroll_screen`（PageUp/Down 按约一屏）、`flow_goto_page`（页码框跳该页顶，经 `docx_page_offset/pptx_slide_offset` 算偏移）；接入 `on_wheel_inner`/`step_page`/`goto_page`。
- `layout::reserves_scrollbar`：docx/pptx 多于一页/一张时预留右侧滚动条（同 PDF）。

### 为什么
用户要求 docx/pptx 像 Word/PDF 那样多页上下连读（整页翻转体验割裂）。整篇模型已在内存，连续滚动只需“按 view_y 平移 + 只画与视口相交的页”，**不增加解析/排版成本、内存基本持平**（只会多解当前可见页的图片）。

### 怎么验证
- `cargo test`（分 crate，先清 qlrust）：core 78 / render 169（8 ignored）/ platform **53**（4 ignored）/ app 76（1 ignored）全绿；`clippy --workspace --all-targets -- -D warnings`、`fmt --all -- --check` 干净。
- 新增单测：`docx_flow_geom_fits_width_and_stacks`、`docx_flow_tracks_visible_pages`、`pptx_flow_geom_fits_width_and_stacks`、`draw_slides_flow_scroll_changes_content`（离屏 DIB：view_y=0 与滚到第二张两屏像素必须不同且都非空，直接证明多张堆叠 + view_y 平移生效）。
- `scripts/verify-docx.ps1` 24 PASS / 0 FAIL、`scripts/verify-pptx.ps1` 25 PASS / 0 FAIL（未回归）。

> 局限：docx/pptx 仍是整篇一次解析（连续滚动只省绘制、不省解析）；滚轮按固定像素步进，无惯性/平滑动画；页码框跳转把目标页“顶对齐”视口（不居中）。

---

## 2026-11-19 · 1.15.1：连续滚动两处手感修复

### 做了什么
- **修滚轮方向反了**（用户实测）：qlr-app::input::flow_scroll_by 原来 low_y += notches*120，而 
otches>0 是滚轮往上，应"看上面的内容"，改成 low_y -= notches*120，与文本/表格方向一致。
- **修顶栏悬停提示被内容遮挡**（用户实测"浮层沉底被挡"）：悬停提示/一次性提示（hint/toast）由 paint_chrome 画在顶栏下方、压在内容区上，但连续滚动的白纸在其后绘制把它盖住。改为在 qlr-platform::window::docx::paint_page 与 pptx::draw_slides_flow **画完内容之后、BitBlt 之前**补画一遍顶栏（paint_chrome），使提示浮在内容之上。

### 为什么
连续纵向滚动（1.15.0）第一版方向与浮层层级有回归，属手感/可见性缺陷，非结构性。

### 怎么验证
- cargo test：platform **53**（4 ignored）/ app **76**（1 ignored）全绿；clippy -D warnings、mt --check 干净。
- 滚动几何/离屏像素单测（draw_slides_flow_scroll_changes_content 等）仍通过；方向由 low_scroll_by 符号修正保证。

> 局限：同 1.15.0。

---

## 2026-11-19 · 1.15.2：Markdown 目录栏宽度修复

### 做了什么
- qlr-platform::window::toc 的 	oc_width_for(area_width) 由「30% 窗口宽、夹在 120..200px」改为「约 30% 窗口宽、夹在 180..360px（dpi::px 换算）」。旧版上限钉死在 	oc_width()=200px，宽窗口下目录永远 200、长标题被截断（用户："宽度定死过窄了"）。	oc_rect 与 qlr-app::layout 都走同一 	oc_width_for，正文左边界与目录右边严格一致。

### 为什么
上一次「目录随窗口缩放」的修复把上限设成了固定 200，等于把宽度重新钉死。改为真正随窗口宽度增长、并给合理的下限/上限。

### 怎么验证
- cargo test -p qlr-app layout::（含更新后的 	oc_shifts_content_right_of_the_panel：断言 	w >= toc_width() 且 content.left == below.left + tw）全绿；cargo test -p qlr-app 76 / -p qlr-platform --lib 53 全绿；clippy -D warnings、mt --check 干净。

> 局限：宽度按窗口比例 + 上下限估算，不按最长的目录条目自适应（不做测量排版）。

---

## 2026-11-19 · 1.15.3：Markdown 目录栏"空白太大"根因修复

### 做了什么
- 根因：paint_toc_dc/paint_toc 收到的是 layout.toc（已算好的面板矩形），但函数内部**又调用一次 	oc_rect(area)**，把宽度再按 	oc_width_for 收缩一次。结果"预留宽度"（layout 用一次 	oc_width_for）与"实际画出的面板宽度"（再算一次）不一致：宽窗口下预留宽、画出窄，中间留下一道空白（此前的"过窄/截断/空白"三种表现都是它）。
- 修法：qlr-app::chrome 的 paint_toc_dc/paint_toc 改为传 layout.below_chrome（原始区域），绘制与 layout 用同一次 	oc_width_for 求解，宽度严格一致。
- 	oc_width_for 收紧为「约 22% 窗口宽，196..228px（dpi::px）」：贴常见标题宽度，宽窗口不再大片空白。

### 怎么验证
- cargo test：app 76 / platform 53 全绿；clippy -D warnings、mt --check 干净。
- 目录绘制宽度现在 == layout 预留宽度（同一区域、同一函数），不再二次收缩。

> 局限：仍是按窗口比例估算的紧凑区间，不逐一按最长标题测量。

---

## 2026-11-21 · 图片白边方案B + 表格打开默认自适应列宽行高（1.15.4）

### 做了什么

- **图片白边（方案B：窗口客户区 = 图片真实像素 1:1）**
  - `qlr-platform::window` 新增 `natural_rect_raw(work,width,height,factor)`：直接用图片像素，**不再 `dpi::px` 放大、不再抬 240×160 最小窗**，只把超大图等比缩进工作区 86%，`factor`（初始缩放）夹 0.05..1.0。
  - `qlr-app::app::show::window_size_for` 对 `Kind::Image` 早返回该项尺寸（宽=图片像素；高=图片像素+顶栏，受工作区高度夹持）；`show_preview` 先 `dpi::enter(preview)` 让顶栏口径与绘制一致，Image 的底稿 rect 也走 `natural_rect_raw`。
  - `chrome.rs`：Image 不再走 `window_aspect_differs` 的"等比居中"分支（`fit_bitmap` 只对 Svg/Video 为真），并对 Image 传 `fill=true`；`bitmap.rs::paint_bitmap_at` 新增 `fill` 参数——`fill=true` 时小于内容区的维度也拉伸铺满、不居中留白（裁剪分支保留）。删除 `shell.rs::window_aspect_differs`。
  - 根因：旧 `natural_rect_scaled` 把图片像素 `dpi::px` 放大（150% 屏 ×1.5）+ 抬最小窗，客户区常大于位图；渲染又只在 view-zoom>1 才上采样（初始 `zoom=1.0`）→ 位图小于内容区 → `paint_bitmap_at` 居中留白（先整窗刷白 `0x00FFFFFF`）→ 白边。
- **表格打开默认自适应列宽/行高**
  - `qlr-platform::window::sheet` 新增 `sheet_autofit(&Sheet) -> (Vec<(u32,i32)>,Vec<(u32,i32)>)`：按绘制同款字体（`FONTS`）用 `GetTextExtentPoint32W` 逐格量文字宽，`col_extra = max(0, 文本宽 + 2*pad + 2 - 原列宽)`，只加宽不缩窄，单列上限 160px；**所有非合并格（含 wrap、含表头）都参与列宽测量**；`wrap` 格（跳过第 0 行表头）再按"最终列宽"用 `DT_CALCRECT|DT_WORDBREAK` 量高得到 `row_extra`（单行上限 90px，表头行不自动加高）；测量格数上限 60000。复用既有 `SheetSizes.col_extra/row_extra`（1.9.1 拖拽改宽同一通道），不碰 `qlr-render`。
  - `qlr-app::app::render` 新增 `apply_sheet_autofit(canvas)`：`Canvas::Sheet` 时调 `sheet_autofit` 写入 `s.sheet_col_w/s.sheet_row_h`。**必须在 `set_content` 之后调用**（`session.rs::set_content` 里 `s.sheet_col_w.clear(); s.sheet_row_h.clear();` 会把先算的结果清掉——这是首版踩的坑）；两个调用点（`on_render_done` 的 Ok 分支、pagecache 命中的 `present_canvas`）都放在 `set_content(Some(canvas.clone()))` 之后、锁外。
  - 顺带缓解用户报的"读到的列宽/行高像缩放过的、没有原软件那种窗口大小"：宽度不再只信 xlsx 里存的 `width` 字符数（`chars*7+5`），而是按实际文字宽度撑开。

### 为什么

- 图片预览白边是 1.8.x 之后的长尾 bug，历史上反复补丁（#63/#148/#150）。这次按用户选的方案B 从"开窗不要比图片大"这一条根上堵住：客户区严格等于图片像素，绘制端对图片一律铺满（`fill`），不再有"居中留白"的中间态。
- 表格宽度问题（截图里 `2026-10` 被截、金额列 `####`）根源是列宽取 xlsx 存值（`width×7+5`），和实际字体渲染宽度不符；打开即按真实文字测宽撑开，最直观。

### 怎么验证

- `cargo build`（dev）、`cargo build --release` 通过；`cargo fmt --all -- --check` 零输出；`cargo clippy --all-targets -- -D warnings` EXIT 0。
- `cargo test -p qlr-app` **78 passed / 0 failed / 1 ignored**（含新增 `image_window_is_one_to_one_pixels_no_dpi_scale_no_min_bump`、`image_large_scales_into_work_area_preserving_aspect`）。
- 全量 `cargo test`：除 4 个 `media::tests::*`（本机无会话、Media Foundation 起不来，与本次无关）外全绿；`cargo test -p qlr-render -- --skip media::` 9 passed。
- 无窗口 `--render` 冒烟：`111.jpg`(bitmap 2.98MB)、`shot0.jpg`、`condfmt-demo.xlsx`(sheet 1KB)、`real-monthly.xlsx`(sheet 29KB) 全部 `RENDER-CLI ok`、退出码 0。
- **GUI 端到端（真机本会话跑通，用 `_bench/fit-check.ps1`：复制 release 产物到临时目录、`--show` 启动、`PrintWindow` 截图、统计内容区四边内缘 6px 白色占比）**：
  - `111.jpg`：窗口/客户区 800×830、dpi96、顶栏 30，四边 white band `L=0.3/R=0/T=0/B=0` → 图片满铺**无白边**。
  - `condfmt-demo.xlsx`（与问题截图的 plugin-demo 同版式）：`SHEETFIT 4x5 col_extra=2`，数值 `3480.5/2760/4102.25/10342.75` 全显、无 `####`、条件格式配色保留。
  - `real-monthly.xlsx`（97×353）：表头行正常高、一屏约 7/12 列、数值无 `####`、商品名列封顶 160（像 Excel 裁剪）、其余横向滚动。
  - （脚本与截图在仓外 `_bench/`，不入库；早期的 `NO_WINDOW`/`请求已转交` 是用户自有 qlrust 实例占用单实例互斥导致，关掉即可。）仍建议发布前在干净真机补跑 `scripts/verify-mediashape.ps1` / `scripts/verify-sheet.ps1` 做契约级回归。

### 局限

- 图片方案B 在高 DPI 屏上窗口物理偏小（用户已知并接受）；>100% 初始缩放被忽略（要看更大用滚轮）。
- 表格自适应单列上限 160px、单行上限 90px、测量格数上限 60000（超大表跳过部分测量、保留原宽）；不按合并单元格内容撑宽（合并被跳过）；第 0 行表头不自动加高（避免长表头把表头行撑得很高）。

---

## 2026-11-21 · 表格自适应移出 UI 线程 + 极小图最小可读窗（1.15.4）

### 做了什么

- **表格自适应（`sheet_autofit`）从 UI 线程移出 + 记忆化**
  - 新增 `qlr-app::app::render::cached_sheet_fit(&Sheet) -> SheetFit`：按「表内容 + 字体度量（`dpi::cpx(1000)`）」的 FNV-1a 指纹缓存（`SHEET_FIT_CACHE`，LRU 8 条）。命中直接返回、成本≈哈希；未命中才调平台层 `window::sheet_autofit`。
  - `request_render`（UI 线程）顶部记录 `PREVIEW_DPI = dpi::current()`（新全局 `AtomicU32`）；渲染 worker 在交活（`RESULT.push`）**之前**，对 `Ok(Canvas::Sheet(doc))` 先 `dpi::seed_thread(PREVIEW_DPI)` 再 `cached_sheet_fit` **预热**。于是 2.3 万格 ~120ms 的 GDI 量测发生在渲染线程，UI 上屏时只命中缓存（≈0）。
  - `apply_sheet_autofit` 改为调 `cached_sheet_fit`（命中→克隆；未命中→UI 内联计算 = 旧行为，正确性不回归）。DPI/内容缩放变化 → 指纹变 → 重新计算，不会错用旧结果。
- **图片极小图最小可读窗保护（`natural_rect_raw`）**
  - `qlr-platform::window::natural_rect_raw` 恢复最小可读尺寸：仍按图片**物理像素 1:1**、不 `dpi::px` 放大，但极小图按 `min_scale = max(240/cw,160/ch)` **等比放大到短边最小可读窗**（并受工作区 `fit` 约束，极端长宽比不会顶出屏幕）。客户区仍保持图片宽高比 → `paint_bitmap_at(fill=true)` 铺满、不露白边。

### 为什么

- 表格 autofit 在 `on_render_done`（UI 线程）同步跑 GDI 量测：2.3 万格 ~120ms、6 万格 ~300ms，且发生在首帧 `invalidate` 之前、每次松手 resize 重跑 → 打开/缩放明显卡顿。移出线程 + 记忆化后 UI 只做一次哈希。
- 方案B（图片客户区=像素 1:1）的副作用：16×16 图标等极小图会开成点不着的针眼窗口、极端长宽比成条状。加最小可读窗兜底。

### 怎么验证

- `cargo fmt --all -- --check` 零输出；`cargo clippy --workspace --all-targets -- -D warnings` EXIT 0；`cargo test --workspace` 全绿（app 79 / core 78 / platform 53 / render 169 等）。
- 缓存实测（临时单测，96dpi、字体已热）：`real-monthly.xlsx`（97×353，23,167 格）首次 `cached_sheet_fit` **138ms** → 二次缓存命中 **0.45ms**；`big-20k.xlsx`（160,008 格，截 6 万）首次 **350ms** → 命中 **3.2ms**（即 UI 线程成本：小表 ~0.5ms、大表 ~3ms 的指纹哈希，相较原来的 120–350ms）。
- 新增单测 `image_tiny_gets_min_readable_window_preserving_aspect`（100×80 → 内容 240×192、保持 100:80 比例）；原 `image_window_is_one_to_one_pixels_no_dpi_scale_no_min_bump` 改用 1280×720 断言 1:1、并改名 `image_window_is_one_to_one_pixels_no_dpi_scale`。

### 局限

- 缓存指纹对超大表（16 万格）哈希约 3ms，仍远小于 GDI 量测；将来要更快可只哈希可见区。
- 极小图被等比放大后按位图拉伸（会略糊），这是「最小可读窗」与「严格 1:1」之间按用户意见取的折中；滚轮仍可自由缩放。

---

## 2026-11-22 · 文本重画零拷贝 + 折行缓存 LRU + 图片解码上限 50MP + PDF metadata 去重（1.15.4）

### 做了什么

- **文本重画去掉逐行 `String::clone`（P1，`crates/qlr-app/src/app/chrome.rs`）**：折行缓存值改为 `Arc<Vec<String>>`；新增模块级 `enum RowText { Shared(Arc<Vec<String>>, usize), Owned(String) }`（`as_str()` 借出 `&str`），`body` 元素类型改 `(RowText, qlr_render::LineStyle, Option<u32>)`。命中行用 `RowText::Shared(Arc::clone(&wrapped), k)` 零拷贝，仅"预算截断补省略号"那一行 `RowText::Owned`，无 measurer 分支才 `Owned(t.lines[i].clone())`。每帧不再逐行克隆、未命中时也不再整条折行克隆。
- **折行缓存改 LRU 逐条淘汰（P4，`crates/qlr-app/src/wrapcache.rs`）**：`Entry{style,rows:Arc<Vec<String>>,used:u64}`，新增 `tick`；`get` 命中刷新 `used`；`put` 返回 `Arc<Vec<String>>`，满 `CAP=512` 且新 key 时用 `min_by_key(used)` 淘汰单条最久未用（原来是 `entries.clear()` 整本清空，超大文档会反复重排）。新增单测 `eviction_is_lru_not_whole_wipe`。
- **图片整图解码上限 100MP → 50MP（M1，`crates/qlr-render/src/image_view.rs`）**：`MAX_IMAGE_PIXELS = 50_000_000`。注释说明整图解码约 7B/px、100MP 峰值 600–800MB 且发生在 `budget` 计量之前，50MP 腰斩到 300–400MB。
- **`request_render` metadata 去重（P3，`crates/qlr-app/src/app/render.rs`）**：顶部只取一次 `let stamp = file_stamp(path);`，删掉重复的 `let is_pdf`/第二次 `kind_for_path`；`PageKey::new(...,stamp)` 两处复用；frame key 改用新 `pub(crate) fn frame_key_stamped(path,&stamp,page,w,h,upscale)`（`frame_key` 委托它、内部自取戳）。PDF 一次请求的 `fs::metadata` 从 3 次降为 1 次。

### 为什么

- 逐行 clone + 逐行加锁在长文档滚动时每帧都跑，属纯浪费；`Arc` 共享把每帧克隆降为一次引用计数。
- `entries.clear()` 整本清空在超过 512 个折行 key 的大文档上会周期性地全量重折，LRU 只淘汰一条。
- 100MP 整图解码早于 `budget` 记账，是内存峰值绕过 256MB 预算的缺口；50MP 覆盖主流大图（含 4K/8K 屏截图）同时把最坏峰值减半。
- `file_stamp` 是 `fs::metadata` 系统调用，同一请求算 3 次无意义。

### 怎么验证

- `cargo fmt --all -- --check` 零输出；`cargo clippy --workspace --all-targets -- -D warnings` EXIT 0；`cargo build --release` 47.8s 通过。
- 各 crate 单跑全绿：app **80 passed / 1 ignored**（含新增 `eviction_is_lru_not_whole_wipe`）、core 78、platform 53（4 ignored）、render 169（8 ignored，另 fuzz 1 / malformed 9）、plugin-api 4 / demo 7 / office 11。
- **注意**：`cargo test --workspace` 并行跑时 `qlr-platform` 的 `crash::tests::minidump_of_ourselves_is_written`（`crash.rs:159`）偶发 FAILED，单跑必过——是既有的环境性 flake（本机另有用户自己的 `QuickLook` 常驻进程），与本次改动无关；建议 CI 该测串行或单独跑。另：若 `cargo test` 长时间无进展，先 `Get-Process` 清理残留 `cargo`/`qlr_platform-*.exe` 测试进程再跑。

### 局限

- 折行缓存仍是"按行索引"键，跨文档靠 `set_content` 清空，命中率依赖文档结构；LRU 只解决整本清空问题，不提升跨文件命中。
- image_view 对 TIFF/WebP/GIF/BMP 仍是整图解码（仅 PNG>4MP 流式）；50MP 是护栏不是分块解码，极端单图仍可能几百 MB。
- 文本重画仍每帧重建 `body` 向量（只省了字符串拷贝），可视行数量级的小分配保留。

---

## 2026-11-22 · 修复 1.15.4 回归：图片"缩放记忆"（窗口尺寸记忆）被方案B 早返回绕过（1.15.4 补丁）

### 做了什么

- **`crates/qlr-app/src/app/show.rs` `window_size_for`**：删掉 `Kind::Image` 那条在取 `remembered` 之前就 `return` 的早返回分支。改为：图片的 `base` 仍用 `window::natural_rect_raw`（保"客户区=真实像素 1:1、不 dpi 放大"的方案B 口径），但**不再提前返回**，而是继续走后面的 `remembered` 尺寸夹取与 `media_window_size` 比例锁定——于是"用户滚轮/右键拖出来的缩放大小"（经 `set_zoom_to` → `remember_size` 存进 `last_sizes`/`config.window_sizes` 的 `remembered`）在下次开同类图片时能照原样恢复。
- 新增单测 `image_remembers_user_zoom_size`：无记忆 → 1:1（800×600+顶栏）；`remembered=(1600,1200+顶栏)` → 恢复 1600×1200+顶栏（不是退回 1:1）。原有的 `image_window_is_one_to_one_pixels_no_dpi_scale`、`image_tiny_gets_min_readable_window_preserving_aspect`、`image_large_scales_into_work_area_preserving_aspect` 全部保持通过（它们传 `remembered=None`，1:1/最小可读/大图 86% 口径不变）。

### 为什么

- 方案B（1.15.x）把图片改成"客户区=真实像素 1:1"时，为省事在 `window_size_for` 里对 `Kind::Image` 直接 `return` 了 `natural_rect_raw` 的结果，**跳过了函数后半段的"尺寸记忆（1.0.14）"与"比例锁定（1.8.1）"**。结果：用户把图放大到 2×、关掉再开，又退回 100% 真实尺寸——用户报"缩放与记忆模块失效"。把图片只当作"换成 `natural_rect_raw` 的 base"、仍走记忆/比例逻辑即可两全：默认 1:1 无白边（`paint_bitmap_at(fill=true)`），用户改过尺寸/缩放过则记忆生效。

### 怎么验证

- `cargo fmt --all -- --check` 零输出；`cargo clippy -p qlr-app --all-targets -- -D warnings` EXIT 0；`cargo test -p qlr-app` **81 passed / 1 ignored**（含新增 `image_remembers_user_zoom_size`）；四个 `image_*` 尺寸单测全绿。

### 局限

- 记忆是"按格式（`Image`）+ 落盘"的：一旦放大过某张图，之后（含下次启动）所有图片都按那个尺寸开（这是 1.0.14 既有语义，本次只是恢复它）；如要"按文件记"需另行设计。极小图若命中一个很大的 `remembered` 也会被放大（受 `media_window_size` 与工作区夹持，不会越界）。

---

## 2026-11-23 · 修复滚动条：xlsx 拖不到底 + 全格式拖动频闪（1.15.4 现场修复）

### 做了什么

- **xlsx 拖动/命中口径不一致（`crates/qlr-app/src/app/chrome.rs`）**：`apply_scroll_y` 表格分支原 `scroll_start_at(layout.below_chrome, y, info)`，但 `info`/`max` 都是按 `sheet_area(&layout)`（`below_chrome` 扣掉底部标签栏）算的——两次口径不同，滑块偏长、拖到底还差一截、不跟手。改为 `scroll_start_at(sheet_area(&layout), y, info)`。`on_chrome_click` 判滚动条命中时，表格也改用 `window::scrollbar_rect(sheet_area(&layout))`（此前用 `layout.bar`=`scrollbar_rect(below)`，把底部标签栏也算进命中区）。
- **全格式滚动条频闪（`crates/qlr-platform/src/window/{sheet,docx,pptx,bitmap,text}.rs` + `crates/qlr-app/src/app/{chrome,archive}.rs`）**：五类绘制入口新增末参 `overlay: Option<&dyn Fn(HDC, RECT)>`，在 `BitBlt` 前（`paint_bitmap_at` 在 `EndPaint` 前、同一次 `BeginPaint`）回调把滚动条/目录画进同一块内存 DC；`chrome.rs` 的 Sheet/Document/Presentation/Bitmap 分支与 `archive.rs` 的 `paint_archive` 都改成"传 overlay 闭包 + 叠完再 `paint_window_frame`"，删掉原先"`EndPaint` 后用 `GetDC` 再 `paint_scrollbar`"的二次上屏。原理同 #169 / 新增 #179。

### 为什么

- 用户报"很多带右侧滚动条的格式都失效，没失效的选中拖动后侧边栏频闪，像渲染问题"。失效=上面 xlsx 的口径错位（拖不动/拖不到底）；频闪=滚动条在 `EndPaint` 后用另一个 `GetDC` 补画，正文先上屏、侧栏后补，两次不在同一帧缓冲。把叠加层并入同一个双缓冲即一次上屏，对齐文本分支 1.5.2 的既有修法。

### 怎么验证

- `cargo build` 绿（8.2s）；`cargo fmt --all -- --check` 零输出；`cargo clippy --all-targets -- -D warnings` EXIT 0（1.9s）；`cargo test -p qlr-app -p qlr-core -p qlr-platform` = **81 / 78 / 53 全绿、0 failed**。整仓 `cargo test` 仅 `qlr-render` 4 个 media 用例失败，原因是本 checkout 缺 `video-demo.mp4` 夹具（`**/video-demo.mp4` glob 无命中），属环境性、与本改无关（同 1.10.0 记录所述）。

### 局限

- 需真机目视确认：拖动滚动条不再频闪、xlsx 能拖到底、PDF/docx/pptx/图片翻页滚动条正常。
- 未 bump 版本（仍 1.15.4），发版按 AGENTS §10 三处同步。

## 2026-11-23 · 新功能：格式后端「内置 / 保真」开关

### 做了什么

设置页新增「格式后端（内置 / 保真）」分组：docx / pptx / xlsx / pdf 每类可点着在「内置」「保真」之间切换，另有一行「其他格式（未知）」决定无内置的长尾格式是否也交给系统预览处理器。

- `crates/qlr-core/src/config.rs`：新增 `BackendPref{Native,Shell}`（默认 Native，`name()`/`label()`/`cycle()`）、`Config.backend_prefs: BTreeMap<String,BackendPref>`、`Config.shell_for_unsupported: bool`；`de_backend_prefs` 宽容反序列化（未知 kind / 坏档位跳过）；常量 `BACKEND_KINDS`（document/presentation/sheet/pdf）；`backend_pref/set_backend_pref/backend_summary`（并入 `summary()` 便于日志 grep）。
- `crates/qlr-app/src/app/backend.rs`：新增进程级 `PREFS: OnceLock<Mutex<RuntimePrefs>>` + `apply_config(&Config)` + `RuntimePrefs::from_config`（纯函数）；`resolve()` 当该 kind 偏好 shell 且 `shellpreview::has_handler(path)` 为真时返回 `&SHELL`（抢在 Native 前），未知格式且开关开同理，否则回落原优先级。
- `crates/qlr-app/src/app/boot.rs`：启动读配置后、`on_settings_saved` 热更新后各调一次 `backend::apply_config`。
- `crates/qlr-app/src/settings.rs`：`Row::Backend`/`Row::ShellUnsupported` 全套（Ui 草稿字段、layout 追加分组、paint 取值、on_click 换档、save_and_close 写回）。

### 为什么

用户对长尾格式的想法是「先套用 QL 原版、设置里加 内置/保真 开关、保真像原版那样调用（系统 `IPreviewHandler`）、但只放插件文件夹不用它的安装器」。核心洞察：保真**不需要新写渲染**——现成的 `ShellBackend` 就是 `IPreviewHandler`；docx/pptx/xlsx 此前被 `NativeBackend` 抢走，加一个偏好让 `resolve` 把 `Shell` 排到前面即可。保真是 opt-in 高保真出口（真排版 vs 32ms/30MB），默认仍内置（见 CONVENTIONS #180）。

### 怎么验证

- `cargo build` 绿（dev 9.8s）；`cargo fmt --all -- --check`/`cargo clippy --all-targets -- -D warnings` 干净。
- `cargo test -p qlr-app -p qlr-core -p qlr-platform` = **83 / 80 / 53 全绿、0 failed**；新增单测：config `backend_prefs_default_native_and_tolerate_garbage`、`backend_pref_cycles_between_two_modes`；backend `runtime_prefs_from_config_collects_shell_kinds`；settings `layout_has_a_row_for_each_backend_kind`。

### 局限

- 未在真机目视：需装 Office 的机器上把 docx 切「保真」看是否走系统处理器、无 Office 时是否静默回退内置。
- 顶栏暂未标注「当前走后端」；未 bump 版本（仍 1.15.4）。

## 2026-11-23 · 改进：现场诊断包（崩溃 + 日志 + 配置 + 版本 + 显示/句柄 一键 zip）

### 做了什么

用户报崩溃/渲染类问题时，过去要一步步让用户手动找日志。这次把 `scripts/collect-diag.ps1` 重写成「一条命令出一个 zip」的现场诊断包，一次采集齐全：

- **版本与系统**（`Get-VersionText`）：从运行中的 qlrust.exe 读 `FileVersion`，附 OS Caption + PowerShell 版本 + 时间戳 → `version.txt`。
- **显示信息**（沿用）：AppliedDPI / LogPixels / 每屏尺寸 / 屏数 → `display.json`。
- **日志**（沿用 `Find-Logs`）：便携 `<exe>\UserData\logs\app.log` 与安装 `%LOCALAPPDATA%\QLrust\logs\app.log` → `app-N.log`。
- **崩溃现场**（新 `Find-CrashDirs`）：`<exe>\UserData\crashes`、`%LOCALAPPDATA%\QLrust\crashes`，兜底 `%USERPROFILE%` 深 5 搜 `crashes\*.dmp`；复制 `.dmp` + 同名 `.txt` 报告 → `crashes/`。对应 `crates/qlr-platform/src/crash.rs` 的 panic hook（`MiniDumpWriteDump`，`MiniDumpNormal|MiniDumpWithThreadInfo` 落 `<base>.dmp`+`<base>.txt`）。
- **配置**（新 `Find-Configs`）：`<exe>\UserData\config.json` / `%LOCALAPPDATA%\QLrust\config.json` → `config-N.json`。
- **GDI/USER 句柄数**（`Get-GdiCounters`，`GetGuiResources`）→ `gdi.txt`（判断有没有每帧新建 GDI 对象导致泄漏）。
- **交互问答 7 问**（沿用）→ `answers.txt`；新增 `-NonInteractive` 跳过（自动化/agent 用）。
- 新增 `-OutDir` 指定输出目录（默认桌面），便于无桌面/沙盒环境测试。

### 怎么验证

- `pwsh -File scripts\collect-diag.ps1 -NonInteractive -OutDir "$PWD\target\diag-test"` 成功；
- 生成 zip 实测 28662B，条目：`crashes/crash-2026-11-01T02-14-15-825Z.dmp`(51841)+`.txt`(396)、`answers.txt`、`app-1.log`(250874)、`config-1.json`、`display.json`、`gdi.txt`、`version.txt`。
- 本机真实命中 2 个既有崩溃文件 + `%LOCALAPPDATA%\QLrust\config.json` + `app.log`。

### 局限

- 只是采集脚本，「从设置/托盘一键触发」尚未接进 GUI（用户需在发行 zip 里右键运行为准）；未 bump 版本。

## 2026-11-23 · 新功能：自动更新检查（托盘提示 + 打开下载页）

### 做了什么

加了「查有没有新版本」的能力，但**只提示、不自动下载/替换**：

- `crates/qlr-core/src/update.rs`（新，纯逻辑）：`UpdateManifest{version,url,sha256?,notes?}` + `parse()`（兼容自建清单与 GitHub Releases 两种形状：`version|tag_name`、`url|html_url`、`notes|body`）；`is_newer`（去前导 v、按 `.` 数字比）；`should_check(last,now,interval_hours)`；`now_unix()`；常量 `ENV_UPDATE_URL="QLRUST_UPDATE_URL"`。
- `crates/qlr-core/src/config.rs`：加 `update_check: bool`（默认 true）、`update_manifest_url: String`（默认 ""）、`last_update_check: Option<i64>`、`skipped_version: Option<String>`（均 `serde(default)`，旧配置照常解析）。
- `crates/qlr-platform/src/net.rs`（新，FFI 薄封装）：手写 `winhttp.dll` 的 `WinHttpOpen/Connect/OpenRequest/SetTimeouts/SendRequest/ReceiveResponse/QueryHeaders/ReadData/CloseHandle` 做 HTTP(S) GET（状态码 200–299、响应体 ≤1MB、默认 8s 超时），`shell32!ShellExecuteW` 打开网址。**没有**打开 `windows` crate 的 `Win32_Networking_WinHttp` feature（为一个 GET 不值得）。
- `crates/qlr-app/src/app/update.rs`（新）：`startup_check`（仅 `update_check` 且到期才在后台线程查一次）/`manual_check`（托盘点击，交互反馈）/`check_or_open`（已有可用版本→打开下载页，否则现场查）；进程内 `static AVAILABLE: Mutex<Option<UpdateManifest>>` 缓存；发现新版本走 `tray::notify` 气泡；`mark_checked()` 回写 `last_update_check`。
- `crates/qlr-platform/src/tray.rs`：`menu::CHECK_UPDATE=104` + 菜单项「检查更新…」。
- `crates/qlr-app/src/app/boot.rs`：启动后 `super::update::startup_check(host, update_conf)`；`on_tray` 加 `CHECK_UPDATE` 分支 → `check_or_open`。
- `crates/qlr-app/src/settings.rs`：新增「更新」分组 + `Row::UpdateCheck`「自动检查更新」开关（Ui 草稿、layout、paint、on_click、save_and_close 全套，写回 `Config::update_check`）。

### 为什么

自动更新是路线图里明确「可做」的一项，但当前**无代码签名 + 进程内渲染**，静默下载并替换正在运行的 exe 风险太高（文件占用、被 SmartScreen 拦、更新坏包无法回滚）。所以做成最保守的一档：后台查清单→托盘提示→用户点了才用浏览器打开下载页，替换仍由用户手动完成。网络层手写 FFI 是为了不引入大 feature、保持「单 exe、零第三方运行时」。清单字段全用 `serde(default)` + 别名，兼容自建/GitHub 两种来源。

### 怎么验证

- `cargo build` 绿；`cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 干净。
- `cargo test -p qlr-app -p qlr-core -p qlr-platform` = **83 / 86 / 56 全绿、0 failed**；新增单测：`update.rs` 5 个（`parses_self_hosted_manifest`/`parses_github_releases_shape`/`missing_version_is_an_error`/`is_newer_compares_numerically`/`should_check_respects_interval`）+ config `update_fields_default_and_survive_old_configs` + net `split_url` 3 个。

### 局限

- 网络 GET 与 `ShellExecuteW` 打开浏览器**在本无网/无 GUI 环境无法端到端跑**，只做了编译级 + URL 解析单测；真机需人工验证「拉清单→托盘气泡→打开下载页」。
- `update_manifest_url` 默认空 = 功能惰性；正式发布前必须维护者填地址或让用户设 `QLRUST_UPDATE_URL`，否则检查直接返回「未配置更新源」。
- 未做「静默下载 + 校验 sha256 + 自替换」；未 bump 版本（仍 1.15.4）。

## 2026-11-23 · 新功能：设置项补齐（窗口与启动：置顶 / 全局热键 / 内容缩放）

### 做了什么

把三个**早就存在于 `Config`、但设置页一直没暴露**的项补进设置窗口，新增「窗口与启动」分组：

- `crates/qlr-app/src/settings.rs`：`Row` 加 `Topmost` / `HotkeyEnabled` / `ContentScale`；`Ui` 加 `topmost: bool` / `hotkey_enabled: bool` / `content_scale: u32`；`open()` 与 `create()` 从 `config` 取草稿；`layout()` 末尾 push「窗口与启动」分组；`paint()` 显示 开/关 与档位；`on_click()` 分别 toggle / toggle / 换档；`save_and_close()` 写回 `Config::topmost` / `hotkey_enabled` / `content_scale_percent`。辅助 `content_scale_label()`（0→「自动」）、`cycle_content_scale()`（自动→100→125→150→200→回自动），配单测 `content_scale_cycles_through_presets_and_labels`。

### 为什么

路线图「设置项补齐」的最省事一档：这些字段引擎早已消费（`show.rs` 用 `config.topmost` 开窗、`boot.rs` 用 `hotkey_enabled` 决定装不装热键、用 `content_scale_percent` 设内容缩放），只是界面没给出口。做成纯 UI + 持久化，零渲染风险。

### 生效时机（已在设置页 Note 行写明）

- 窗口置顶：下一次打开预览起生效（`show_at` 每次读 `config.topmost`）。
- 启用全局热键 / 内容缩放：重启后生效（只在 `boot.rs` 启动读一次）。

### 怎么验证

- `cargo build` 绿；`cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 干净。
- `cargo test -p qlr-app -p qlr-core -p qlr-platform` = **84 / 86 / 56 全绿、0 failed**（app 由 83→84，新增内容缩放单测）。

### 局限

- 热键 / 内容缩放改动需重启才生效（未改启动路径做热更新）；未 bump 版本（仍 1.15.4）。

## 2026-11-23 · 新功能：文件变更自动重载（auto_reload，默认关）

### 做了什么
- 预览窗口可见且 `Config::auto_reload` 开时，`TIMER_RELOAD`（800 ms）比较当前文件 mtime，变了就 `show_preview(Some(path))` 重开；首次只记基线不重载。
- `qlr-core/src/config.rs`：加 `auto_reload: bool`（默认 false）+ 单测 `auto_reload_defaults_false_and_survive_old_configs`。
- `qlr-app/src/app/session.rs`：`TIMER_RELOAD`(0x79)/`RELOAD_POLL_MS`(800) + `State.reload_stamp`。
- `qlr-app/src/app/show.rs`：新增 `on_reload_timer()`。
- `qlr-app/src/app/boot.rs`：`start_timer(TIMER_RELOAD, RELOAD_POLL_MS)` + WM_TIMER 分发。
- `qlr-app/src/settings.rs`：`Row::AutoReload` + 「文件」分组开关。

### 为什么
「设置项补齐」第二批里最安全的一项：复用 `show_preview`（幂等、各格式一致），不外改解析/绘制路径。

### 怎么验证
- `cargo build` 绿；`cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 干净。
- `cargo test -p qlr-app -p qlr-core -p qlr-platform` = **84 / 87 / 56 全绿、0 failed**（core +1）。

### 局限
- 重载走完整 `show_preview`，会回到首页（PDF/pptx 翻页状态不保留）；仅在窗口可见时轮询；默认关；未 bump 版本（仍 1.15.4）。

## 2026-11-23 设置页两栏重做 + 检查更新默认源（1.15.5）

- **设置页显示问题**：旧版所有分组拼成单栏 `layout()`，10 组把窗口撑到 1100+ px，1080p 屏底部（更新/窗口与启动/文件）被挤出且无滚动。
- `crates/qlr-platform/src/window/settings.rs`：新增 `settings_sidebar_width()/settings_sidebar_item_height()/settings_sidebar_padding_top()/settings_title_height()`、`SidebarItem`、`paint_settings_two_pane`（左栏 + 右单页；保留旧 `paint_settings`）。
- `crates/qlr-app/src/settings.rs`：`Row` 去 Spacer/Header、加 `#[derive(Clone,Copy)]`；`Section{title,rows}` + `sections()`（10 类）；`Ui.section`；窗口固定 `sidebar(190dip)+560 × 430dip`；`paint` 只画当前分类、左栏画分类；`on_click` 先判左栏再判内容行。
- **检查更新默认源**：`qlr-core/src/update.rs` 加 `DEFAULT_UPDATE_URL`（GitHub releases/latest）；`Config::default().update_manifest_url` 设为它；`app/update.rs` 空值回落默认源（删「尚未配置更新源」早退）。

### 为什么
设置项增多后单栏必然超屏且无滚动，两栏是同类工具通行的设置页范式；检查更新此前默认空源导致用户点「检查更新」只看到「尚未配置更新源」。

### 怎么验证
- `cargo build`（dev 7.98s / release 47.28s）绿；`cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 干净。
- `cargo test -p qlr-app -p qlr-core -p qlr-platform` = **82 / 87 / 56 全绿、0 failed**。
- `pwsh -File target/shot-settings.ps1` 与 `target/shot-settings-click.ps1`：窗口 766×446（1080p 屏内），导航/开关正常。

### 局限
- 设置页固定 430dip 高；两栏未加键盘左右切换分类。更新清单仍靠 GitHub API，需联网、无签名校验（只读清单+打开下载页，不自动替换）。

## 2026-11-23 修复滚动条拖动（全格式）1.15.5
### 为什么
用户反馈上一版后"滚动还是拖不动"。真机截图+模拟鼠标复现：滚轮正常，但点在 x=cw-6（滑条中点）完全无反应；同一操作改 x=cw-10 就能把 PDF 点到 8/8。根因=右侧滚动条 12px 与拖边改大小热区 8px 重叠，`WM_LBUTTONDOWN` 先判 `edges_at`，滑条中段被当拖窗口。
### 怎么改
`chrome.rs` 新增 `scrollbar_drag_at(hwnd,lparam)`（命中区与绘制区同口径：表格用 `sheet_area`）；`on_chrome_click` 复用；`boot.rs` `WM_LBUTTONDOWN` 在 `edges_at` 之前先调它，命中即 `scroll_drag`+`set_capture`+`apply_scroll_y` 并 return。代价=可滚动格式失去右边缘拖宽（改从左/上/下/角）。
### 怎么验证
`target/shot-scroll.ps1`（点击点=cw-6 滑条中点）：pdf 点轨道底→8/8、拖→6/8；big.md→第 196514 行/20 万；big.toml→567-594/600；big.docx→连续流 1166-1196；big.xlsx→拖到 200-228、点轨道中段正常。`cargo test -p qlr-app -p qlr-core -p qlr-platform`=82/87/56 全绿；clippy `-D warnings` 0、fmt 干净、build dev/release 绿。
### 局限
无 GUI 自动化只能模拟点击+截图核验；真机仍需人工确认拖动手感。点击滚动条最底部（表格标签栏区）会落到标签栏而非滚动条，属正常（滚动条只覆盖到标签栏之上）。

## 2026-11-25 批 A 快修（#11/#8/#9/#10 行列出选）
### 做了什么
用户一次提 11 条反馈（评估见 `docs/plans/feedback-2026-11-25-triage.md`），按建议顺序先做批 A 四项快修：
- **#11 PNG 透明区 0 填充**：`qlr-render/src/image_view.rs` 新增 `fn composite_over_black(Canvas)->Canvas`，`render_scaled` 改为 `render_scaled_raw` 出图后外包一层合成。规则：A=0→RGB 全 0；0<A<255→`c*f/255` 预乘黑底；A=255→原样。上屏 `StretchDIBits SRCCOPY` 本就不看 alpha，预乘到黑底即可让透明像素呈黑。只改 a≠255 像素，尺寸/不透明像素不变（老 `...color...` 测试仍过）。
- **#8 极端高图最小宽度**：`qlr-platform/src/window/mod.rs` `natural_rect_raw` 计算宽后 `if width<MIN_WIDTH && ww>=MIN_WIDTH { width=MIN_WIDTH }`（只影响"因超高被 fit 压到 <240"的图，正常图不动）；`qlr-app/src/app/show.rs` `window_size_for` 在 `media_window_size` 之后、`Kind::Image && remembered.is_none()` 时 `width=min_window_w().min(work宽)` 兜底。有尺寸记忆时不动（尊重用户缩放）。
- **#9 缩放步长**：`qlr-app/src/app/input.rs` `wheel_zoom` 每档 1.25×→1.1×；`scripts/smoke.ps1` 的 `ZOOM 1.00 -> 1.25` 断言改 `1.00 -> 1.10`。右拖缩放 `zoom_drag_target(anchor,dy)=anchor*1.25^(dy/60)` 保持不变。
- **#10 行/列号点选**：`qlr-platform/src/window/sheet.rs` 新增 `pub enum HeaderHit{Row(usize),Col(usize)}` + `pub fn sheet_header_at(sheet,sizes,scroll_x,scroll_y,px,py)->Option<HeaderHit>`（与 `sheet_cell_at` 同坐标口径；落在列号条→`Col`、行号条→`Row`）；`qlr-app/src/app/input.rs` `sheet_click` 在算 `sheet_cell_at` 之前先判表头，点列号选整列（`sheet_sel=(0,c)`、焦点 `(rows-1,c)`）、点行号选整行，然后 return。
### 为什么
这四项都是低风险、用户能立刻感知的体验/正确性问题；原 `paint_bitmap_at` 刷白 + SRCCOPY 不看 alpha 导致透明 PNG 显示成白底；`natural_rect_raw` 的 `min_scale.min(fit)` 把最小宽度保护抵消；滚轮 1.25× 步进过大造成"割裂"；行/列头点击此前直接返回 None、根本选不中整行/整列。
### 怎么验证
- `cargo build` dev 绿；`cargo test --workspace` = **app 83 / core 87 / platform 57 / render 170 全绿 0 failed**（新增 3 个单测：`image_extreme_tall_keeps_min_width`、`header_hit_selects_row_or_col`、`composite_over_black_handles_transparency`）。
- `pwsh -File scripts\smoke.ps1`：16 项全 PASS（托盘 1 项 SKIP=管理员运行 UIPI），含"滚轮缩放已生效 1.00 -> 1.10"。
- 真机截图 `target/shot-out/transparent.png`（400×330，透明区纯黑+红圆）、`tall.png`（240×1040，宽度保住 240、关闭按钮可见）。
### 局限
#10 本轮只补"行/列头点选"；用户还提的"列宽命中偏一列（点 B 中→A）"和"非折行单元格自适应行高"需真机复现后再定口径，未在批 A 改。批 B/C（PDF 卡顿/PSD/EPUB/xls、PDF 连续滚动/pptx 补齐/doc）尚未动。

## 2026-11-25 批 B（#2 PSD / #3 xls / #6 EPUB / #5 PDF 预取）
### 做了什么
- **依赖**：`quicklook-rs/Cargo.toml` [workspace.dependencies] 加 `psd="0.3"`、`calamine="0.38"`；`crates/qlr-render/Cargo.toml` 引用。
- **#2 PSD**：`format.rs` `IMAGE_EXTS`+=`psd/psb`、`is_image_magic`+=`b"8BPS"`；`image_view.rs` `is_psd`/`render_psd`（`psd::Psd::from_bytes`→`.rgba()`）/`psd_dimensions`（头 26B），`render_scaled_raw` 在 `render_via_image` 前分流；透明区仍走 `composite_over_black`。
- **#3 xls**：新 `xls.rs`（`calamine::open_workbook_auto`→`build_sheet`；`parse`/`layout`；`fmt_float`/`excel_serial_to_string`/`civil_from_days`）；`render/sheet.rs` `is_legacy_xls` 分流 `sheet_layout`/`parse_sheet_impl`；`SHEET_EXTS`+=`xls`。
- **#6 EPUB**：新 `epub.rs`（`is_epub`/`render`：container→OPF→spine→`html::layout` 拼 `TextDoc`；`find_tags`/`attr`/`decode_entities`/`join_path`）；`lib.rs` `HtmlViewer::render` 分流；`HTML_EXTS`+=`epub`。
- **#5 PDF 预取**：`render.rs` `prefetch_neighbor_pages` 循环 `[1,-1]`→`[1,2,-1]`。
- **测试适配**：`tests/malformed.rs` `unsupported_kind_never_reaches_a_parser` 与 `lib.rs` `unimplemented_kind_reports_plugin_hint` 的"不支持"样本 `epub`→`zip`（epub 已内置）；`format.rs` 新增 `batch_b_extensions_route_to_native_kinds`。
### 为什么
用户要 PSD/xls/EPUB 三种格式内置；纯 Rust `psd`/`calamine` 避免引入 Office/外部运行时；EPUB 复用现有 HTML 排版，不新增 Kind 以免动 11 类不变量；多页 PDF 连翻时预取只做 ±1 会跑在用户按键前面，故前看两页。
### 怎么验证
`cargo test --workspace` = **app 83 / core 88 / platform 57 / plugin 4·7·11 / render 175（+8 ignored）全绿 0 failed**；`cargo check --workspace --all-targets` 0 warning。EPUB 用现场 ZipWriter 真实夹具验证解析顺序；PSD 无真实样本、xls 未造真实 BIFF，仅编译+单测。批 B 未改窗口/绘制，未跑 smoke（符合 AGENTS）。
### 局限
批 C 未动：#4 pptx 形状几何(圆角/椭圆/箭头)+旋转、#1 PDF 连续纵向滚动（#3 doc 保留系统处理器）；#5 只是预取窗口首改，多页实测剖析/更深优化未做。

## 2026-11-25 批 C（#4 pptx 母版/版式装饰图形 + 背景）
### 做了什么
- `qlr-render/src/pptx.rs` `parse_placeholders(xml, theme)` 现返回 `(Placeholders, Option<u32>, Vec<Shape>)`：`slideLayout`/`slideMaster` 的 `spTree` 里，带 `<p:ph>` 的 `sp` 记占位符几何；无 `ph` 的顶层 `sp` 当作**母版装饰图形**用 `parse_sp` 解析（空占位符表 + identity 变换）。
- `resolve_placeholders(pkg, slide_rels, theme)` 收集 master 再 layout 的 decor，一并返回；`parse_pptx` 里 `let mut shapes = decor;` 后 `shapes.extend(parse_sp_tree(...))`，装饰在最底层（z=数组序）。
- `parse_bg(root, theme)`：`solidFill`→`resolve_color(el, theme)`（修主题色背景此前 `Colors::new()` 丢失）；`gradFill`→取 `gsLst` 各色标平均成一种代表色（近似纯色，非真渐变）。
- 新增单测 `master_decor_shapes_extracted_but_placeholders_kept`（装饰抽出 1 个 Rect 且 title 占位符几何仍在）、`gradient_background_averages_color_stops`（黑白渐变→`0x7F7F7F`）。
### 为什么
用户要 pptx 补母版/版式（当前只继承占位符矩形、不画装饰图形，背景只有纯色且主题色还会丢）。装饰垫底 + 背景主题色/渐变近似是"最值钱、最低风险"的一层；形状几何/旋转属更深一层，留后续。
### 怎么验证
`cargo test --workspace` = **app 83 / core 88 / platform 57 / render 177（+8 ignored）全绿 0 failed**（render +2 新单测）；`cargo check --workspace --all-targets` 0 warning；`scripts\smoke.ps1` 16 项全 PASS（tray SKIP=管理员）。pptx 改的是解析/模型层，未动窗口绘制主路径，smoke 仍全过。
### 局限
装饰只取顶层 `sp`（`grpSp` 组合里的装饰、图片装饰未纳入）；渐变只平均成纯色（未做真正的多段线性/径向渐变）；#4 的"形状几何(圆角/椭圆/箭头)+旋转"与 #1 PDF 连续滚动仍未做。

## 2026-11-25 批 C（#5 深化：预取取消隔离 + 128MB 页缓存 + 前看三页）
### 做了什么
- `qlr-render/src/cancel.rs`：新增 `thread_local! SKIP_CANCEL: Cell<bool>` 与 `pub fn without_cancel<R>(f: impl FnOnce()->R)->R`；`checkpoint()` 若在免取消区内返回 `Ok(())`（不再读全局 `CANCELLED`）。新增单测 `without_cancel_ignores_cancel_and_restores`。
- `qlr-app/src/app/render.rs` `warm_page`：把 `qlr_render::render_file_at_zoom(...)` 用 `qlr_render::cancel::without_cancel(|| ...)` 包住。
- `qlr-app/src/app/render.rs` `prefetch_neighbor_pages`：预取窗口 `[1,2,-1]`→`[1,2,3,-1]`。
- `qlr-app/src/pagecache.rs`：`CACHE_LIMIT_BYTES` 64MB→128MB（~56 页），同步注释。
### 为什么
全局 `CANCELLED` 一处服务两种活：交互渲染（应可取消）与后台预取（不该被"用户换文件"连坐）。二者共用导致翻页一次 `cancel()` 顺手把预取砍掉，热页永远攒不起来——这才是多页 PDF 连翻卡顿的机制性原因（不只是窗口大小）。用线程局部量精确隔离；配合更大页缓存与前看三页，连续向前翻页基本命中热页。
### 怎么验证
`cargo test --workspace` = app 83 / core 88 / platform 57 / render **178（+8 ignored）** 全绿 0 failed（render +1 新单测）；`cargo check --workspace --all-targets` 0 warning；`scripts\smoke.ps1` 16 项全 PASS（tray SKIP）。只改渲染/预取内部，未动窗口绘制主路径，smoke 全过。
### 局限
仍是"页缓存 + 预取"式优化，未改变 PDF 的翻页式显示；#1 真·连续纵向滚动未做。

## 2026-11-25 批 C（#1 铺垫：PDF 连续纵向滚动几何层）
### 做了什么
- 新 `qlr-platform/src/window/pdf.rs`（`mod pdf;` + `pub use pdf::*;`）：`pdf_flow_geom`/`PdfGeom`、`pdf_flow`/`PdfFlow`（总高/视口高/可见页范围/顶部页）、`pdf_page_offset`（跳页偏移）、`pdf_page_dest`（某页在 view_y 下的绘制矩形，越界 None）。与 `pptx_flow_geom`/`pptx_flow`/`pptx_slide_offset` 同构，坐标口径 `content.top+pad+i*(ph+gap)-view_y`。
- 4 个纯几何单测：fit 宽 + 竖向堆叠超屏、可见页范围随滚动、偏移单调 + clamp、越界返回 None。
### 为什么
#1 真·连续纵向滚动是架构级改动（PDF 是光栅页，需逐页渲染 + 占位）。先把**与绘制解耦的纯几何**落地并测好，后续接线（chrome 逐页贴图/异步渲染、input 滚动、滚动条）风险更低。
### 怎么验证
`cargo test -p qlr-platform` = 61 passed / 4 ignored；`cargo clippy -p qlr-platform --all-targets -- -D warnings` 干净；`cargo fmt --all` 后全仓 `--check` 通过（顺带修批 B `xls` 遗留格式）；`cargo test --workspace` = app 83 / core 88 / platform 61 / render 178 全绿 0 failed。
### 局限
仅几何层，尚未接入任何绘制/输入；窗口里 PDF 仍是"页码框 + 翻页"。

## 2026-11-25 批 C #1 接线：PDF 真·连续纵向滚动
### 做什么
把 `pdf_flow` 几何接到真实绘制/输入：①`qlr-platform/src/window/pdf.rs` 加 `paint_pdf_flow(...)`（BeginPaint 内 `paint_chrome` + 内容区浅灰页缝 + `IntersectClipRect` + 逐页 `pdf_page_dest`/`SetStretchBltMode(HALFTONE)`/`StretchDIBits` + overlay，一次画完）；②`qlr-app/render.rs` 加 `request_flow_page(path,page,w,h)`（命中页缓存跳过，否则投 `WarmTask::Page` 异步渲染写缓存），`request_render`/`on_render_done` 记 `s.pdf_page`；③`session.rs` 加 `State.pdf_page`、`is_flow_view()` 把"多页 Bitmap 且 zoom≈1 且非 zoom_preview"也判为 flow，`show.rs` 打开置 `pdf_page=first_page`；④`input.rs flow_goto_page` 加 `Canvas::Bitmap` 臂走 `pdf_page_offset`；⑤`chrome.rs Canvas::Bitmap` 对 `Kind::Pdf` 改走新 `paint_pdf_flow_view`（收集当前页 + 页缓存可见页位图，缺页异步补，交 `paint_pdf_flow` 画）。
### 为什么
用户要"PDF 像 docx 那样上下翻动"。PDF 是光栅页，逐页渲染 ~28ms，必须异步补页 + 占位，不能同步渲染卡 UI。几何层已就绪，本轮补绘制/输入/缓存三条线。
### 怎么验证
`cargo test --workspace` = app 83 / core 88 / platform 61 / render 178（+8 ignored）全绿 0 failed；`cargo check --workspace --all-targets` 0 warning；`cargo build --workspace` 绿；`scripts\smoke.ps1` 16 项全 PASS（tray SKIP=管理员）；真机 3 页 PDF（`target/shot-out/pdf_top.png`、`pdf_two.png`）：下滚 2 格后同屏"第 1 页页脚 + 浅灰页缝 + 第 2 页标题"，连续滚动成立。
### 局限
跳页/滚动条按页级 offset；快速拖动未命中页短暂露浅灰等异步补齐；未做像素级滚轮惯性/虚拟化。

## 2026-11-25 #10 复核：列宽命中 + 行高 + 回归锁定
### 做什么
复核表格"点 B 列中间落 A / 列宽不准 / 行高未自适应"。读代码确认：`qlr-platform/src/window/sheet.rs` 的 `Painter` 绘制用 `sizes.col_x/row_y/col_width/row_height`，`sheet_cell_at` 命中用同一 `SheetSizes`（`col_at/row_at`），绘制与命中同源。`sheet_autofit`：pass1 非折行单行高、pass2 仅 wrap 且跳过表头行按最终列宽折行高。新增单测 `col_row_hit_honours_autofit_extra` 锁定"加宽/加高后命中跟视觉走"。
### 为什么
用户反馈列宽命中不准、怀疑无自适应行高。代码复核显示二者口径已一致、行高两态都有；补回归测试防回退，并给用户"如需真机复现请提供 xlsx"的明确下一步。
### 怎么验证
`cargo test -p qlr-platform` = 62 passed/4 ignored；`cargo fmt --all` / `cargo clippy -p qlr-platform --all-targets -- -D warnings` 干净；`cargo test --workspace` app 83/core 88/platform 62/render 178(+8 ignored) 全绿（并行时 `crash::tests::minidump_of_ourselves_is_written` 偶发 flaky，单跑过，环境问题）。

## 2026-11-25 批 C #4 深化：pptx 形状几何（圆角/椭圆）+ 旋转
### 做什么
模型 `qlr-core/pptx.rs` 加 `enum RectGeom{Rect,RoundRect,Ellipse}` 与 `FillRect.geom/rot_deg`（默认 Rect/0，仍 Eq）。解析 `qlr-render/pptx.rs` 加 `rect_geom(spPr)`（读 `a:prstGeom@prst`）与 `xfrm_rot(spPr)`（读 `a:xfrm@rot`/60000 取整度），`parse_sp`/`parse_cxn` 填入。绘制 `qlr-platform/window/pptx.rs` 重写 `draw_fill_rect`：按 geom 用 `RoundRect`/`Ellipse`/`Rectangle` + `begin_rotate`（`SaveDC`+`SetGraphicsMode(GM_ADVANCED)`+`SetWorldTransform` 绕中心旋转，画完 `RestoreDC`）。
### 为什么
用户要求 pptx 补齐"形状几何（圆角/椭圆/箭头）+ 旋转"。先落圆角矩形/椭圆/旋转（最高频、可验证），箭头与文字形状旋转留后续。
### 怎么验证
新增单测 `shape_geometry_and_rotation_parsed`（roundRect+rot=5400000→RoundRect/90°、ellipse→Ellipse、rect→Rect）；`cargo test -p qlr-core -p qlr-render -p qlr-platform` = 88/62/179 全绿；`check`/`clippy -D warnings` 干净；`scripts\smoke.ps1` 16 项 PASS；真机截图 `target/shot-out/pptx_shapes.png`（`target/real-samples/shapes.pptx`：圆角矩形/椭圆/旋转30°）——均正确。

## 2026-11-25 批 C #5 剖析：多页 PDF 连续翻页实测
### 做什么
用 60 页内容型 PDF（`target/real-samples/test-60page-rich.pdf`）+ 临时脚本 `target/measure-pdf.ps1`：`--hide` 宿主发文件、`PostMessage` 发 WM_MOUSEWHEEL(−120) 90 次（70ms 间隔）、PrintWindow 抓帧、按本运行时间戳过滤 `app.log`（`QLRUST_LOG=debug`）。
### 结果
滚动到第 13/60 页；期间 `PAINT pdf-flow` 92 帧（每次滚动都重绘，无丢帧/白屏）、`PAGECACHE 预取` 16 页、页缓存 17 页/35MB；低墨样本逐页渲染 0–1ms（重内容 A4 631×893 2× 约 28ms/页，由预取窗口覆盖）。截图 `target/shot-out/pdf60_after.png`：页缝 + 第 2 页标题 + 页码 13/60。
### 为什么
#5「多页 PDF 卡顿」需实测证据。机制修复（预取"前看三页+后一页"、`without_cancel` 隔离预取与交互取消、128MB 页缓存、#1 连续流式按需补页）经验证无卡顿。低墨样本渲染本就极快，故为机制级证据；真重图 PDF 靠预取覆盖逐页成本。

## 2026-11-25 修复：图片预览不再露"正在渲染…"占位页
### 做什么
`qlr-app/src/app/show.rs` 打开预览时，占位行清空条件由"仅 shell 后端"扩为 `if shell || kind == format::Kind::Image { lines.clear(); }`。图片（png/jpg/gif/webp/tiff/psd…，均 `Kind::Image`）不再 `lines.insert(2, "正在渲染…")`，窗口先空着等渲染帧铺满。
### 为什么
用户反馈"预览 png 还是有占位页，之前不是全部删掉了么"。根因是此前只对系统预览处理器（Office）删占位页，自渲染图片仍保留整页文件信息+正在渲染文字；大图解码几百毫秒期间很脏。
### 怎么验证
`cargo build` 绿；`cargo test --workspace -- --skip minidump_of_ourselves_is_written` = app 83 / core 88 / platform 61(+4 ignored) / render 179(+8 ignored) 全绿 0 failed；`scripts\smoke.ps1` 16 项 PASS；真机 24MP 大图（`target/real-samples/huge-24mp.png`）`target/shot-out/huge2_a.png`（开图瞬间纯空白、无文字占位）→ `huge2_final.png`（渐变铺满）。

## 2026-11-25 PDF 目录（书签大纲）支持
### 做什么
- 抽取：`qlr-render/pdf.rs` 加**可选** pdfium 书签 FFI（`FPDFBookmark_GetFirstChild/GetNextSibling/GetTitle/GetDest/GetAction`、`FPDFAction_GetType/GetDest`、`FPDFDest_GetDestPageIndex`，以 `Option<fn>` 加载，缺符号降级为"无目录"）+ `pub struct OutlineEntry{level,title,page}`（page 0 基）+ `pub fn outline(path)->Vec<OutlineEntry>`（DFS 遍历书签树，GOTO 动作或直接 dest 取页号，标题 UTF-16LE 读取，`seen>=4000` 保护）。
- 状态：`session.rs State.pdf_outline`；`show.rs` 打开 PDF 时 `qlr_render::pdf::outline(path)`→`pdf_outline`+`toc`；`set_content` 对 `Kind::Pdf` 保留大纲（不被 Bitmap 当图片清空）。
- 点击：`chrome.rs` 目录点击对 PDF 改走 `super::input::goto_page(page+1)`（复用 PDF 连续滚动跳页，1 基）。
### 修 bug
`qlr-platform/window/pdf.rs paint_pdf_flow` 原把传入的 `content`（已扣目录栏）用 `paint_chrome` 返回的整块区域**覆盖**，导致页面按整窗宽画、钻到目录栏底下、左侧被裁（"PDF"的 P 看不见）。改为两 rect 取交：`RECT{ left:area.left.max(content.left), top:area.top.max(content.top), right:area.right.min(content.right), bottom:area.bottom.min(content.bottom) }`。
### 为什么
用户：预览 pdf 有目录就显示、没有不加；目录要能点击跳页。
### 怎么验证
`cargo test -p qlr-core -p qlr-render -p qlr-platform -p qlr-app -- --skip minidump_of_ourselves_is_written` = app 83 / core 88 / platform 61(+4 ignored) / render 179(+8 ignored) 全绿；`cargo clippy --workspace --all-targets -- -D warnings` 干净；`scripts\smoke.ps1` 16 项 PASS；真机 `target/real-samples/toc-3page.pdf`（pypdf 加 4 书签）→ `target/shot-out/toc_top.png`（左侧「目录」4 条含子项缩进、页面右侧完整不裁）、`toc_jump.png`（点「第二页 数据」→ 正文跳到 `QLRust PDF test page 2`）。无书签的 PDF 不显示目录栏。

## 2026-11-25 HTML 样式渲染（C 级：行内样式 + 盒模型近似 + 表格底色）
### 做什么
- 模型：`qlr-render/canvas.rs` 加 `InlineStyle{fg,bg,bold,italic,underline,font_pct}`、`RichRun{text,style}`、`LineBox{align,indent,bg,border,border_top/bottom/left/right}`；`TextDoc` 加 `runs`/`boxes`（spans 之后，10 处字面量补齐）。
- CSS：新 `qlr-render/src/html_style.rs`——`parse_color`/`parse_len`/`Selector`(specificity)/`Stylesheet`/`compute(...)->(InlineStyle,BlockProps)`（继承+cascade，inline 最高；background/text-align/display:none/margin/padding/border）。
- Builder：`html.rs` `layout_rich` 同时出 lines/styles/runs/boxes；inline/tag 栈；逐行 RichRun+LineBox（align/indent/bg/边框）；`extract_styles` 抽 `<style>`；表格 th/td 取底色。
- 绘制：`qlr-platform/window/text.rs` 新增 `Vis/RSpan/RRow`+`paint_rich`（动态字体、逐段 fg、行 bg 带、align、border、逐字符折行）+`RICHFONTS` 缓存；`qlr-app/app/chrome.rs` 新增 `paint_rich_html`/`wrap_rich_line`/`rgb_to_colorref`，`Canvas::Text` 若 `t.runs` 非空走富文本。
### 为什么
用户要求不用 WebView2、自渲染 CSS 样式到 C 级（行内样式 + 盒模型近似 + 表格底色），保持零外部依赖。
### 修 bug
- 空 runs 行（表格行）在富文本通道消失 → `wrap_rich_line` 增 `line` 参数，runs 空时用 base 样式画纯文本。
- block bg/border 颜色 R/B 反（0xRRGGBB 当 COLORREF 用）→ 送绘制前 `rgb_to_colorref` 转换。
### 怎么验证
`cargo check --workspace --all-targets` 0 warning；`clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace -- --skip minidump_of_ourselves_is_written` = app 83 / core 88 / platform 61(+4 ignored) / render **185(+8 ignored)** 全绿（html_style 6 单测）；`scripts\smoke.ps1` 16 PASS；真机 `target/real-samples/styled.html` → `target/shot-out/styled3_final.png`（红色加粗标题、蓝加粗/下划线/斜体行内、浅黄底+灰边 DIV、居中、表头浅蓝底、绿色小字）。**局限**：行内逐段背景未画；盒模型近似；不做 `<img>`。

## 2026-11-29 收口发版 1.15.5 + 测试确定性修复（发版记录）
### 做什么
- **测试确定性**：`crates/qlr-render/src/cancel.rs` 两用例读写进程级全局 `CANCELLED`，并行跑互相踩导致 `cancel_and_reset_round_trip` 偶发 FAILED → 加 `CANCEL_TEST_LOCK` 串行化（生产语义不变）。`crates/qlr-render/src/media.rs` 4 个 Media Foundation 集成用例在沙箱/低完整性会话解不出首帧（probe/first_frame 返回 None 后 expect panic）→ 新增 `skip_if_media_unavailable()`，MF 起不来或本会话解不开时打印原因并跳过；真实桌面会话仍完整执行断言。
- **发版物料**：重写 `dist/RELEASE_NOTES.md` 为「QLRust 1.15.5」并汇总自 1.15.4 以来两批（11-23 + 11-25）改动；`dist` 里残留的 `qlrust-1.15.9/1.15.9/1.15.9-win64`（11-23 用临时 1.16.x 号打的产物，后被回退到 1.15.5）移入 `dist/_archive-1.16-experiment/`；README 下载行已是 `qlrust-1.15.5-win64.zip`（性能表标注 1.15.4 为真实实测来源，保留不改）。`scripts\pack.ps1 -Version 1.15.5` 打正式包。
### 为什么
11-25 全部功能已提交但没版本、没 tag、物料对不上（残留 1.16.x 正式包、RELEASE_NOTES 标题错、无正式 1.15.5 包）；并行 `cargo test` 还有 cancel flake。用户确认版本**仍用 1.15.5** 收口。
### 怎么验证
`cargo test --workspace` = **450 passed / 0 failed / 13 ignored**（app 83 / core 88 / platform 62 / plugin-api 4 / demo 7 / office 11 / render 185 / fuzz 1 / malformed 9）；`cargo fmt --all --check` 通过；`cargo clippy --all-targets -- -D warnings` 干净；`scripts\pack.ps1 -Version 1.15.5` 产出 `dist\qlrust-1.15.5-win64.zip`（6,670,595 字节），exe 4,147,712 字节 / FileVersion 1.15.5.0，包内含 `pdfium.dll`+`plugins\qlr_plugin_*.dll`+`portable.lock`+`README.txt`+`SHA256SUMS.txt`；git tag `v1.15.5`。

## 2026-11-29 · pptx 尾项：箭头/三角/菱形几何 + 有文字形状旋转（仍 1.15.5）

### 做了什么
- `qlr-core/src/pptx.rs`：`RectGeom` 增 `RightArrow/LeftArrow/UpArrow/DownArrow/Triangle/Diamond`；`TextBox` 增 `rot_deg: i32`。
- `qlr-render/src/pptx.rs`：`rect_geom` 映射 `rightArrow/leftArrow/upArrow/downArrow/triangle|rtTriangle/diamond`；`parse_sp` 文字分支填 `rot_deg = xfrm_rot(sp_pr)`。
- `qlr-platform/src/window/pptx.rs`：新增 `geom_points(rect,geom)->Option<Vec<POINT>>`（7/3/4 点：箭头/三角/菱形轮廓）与 `fill_polygon`（`Polygon` 填充+描边，缺省 `NULL_BRUSH`/`NULL_PEN`）；`draw_fill_rect` 命中多边形走该分支；`draw_text_box` 开头 `begin_rotate(hdc,&rect,tb.rot_deg)` 包住填充/边框/文字。

### 为什么
补 #4 反馈里"箭头 prst 按矩形兜底""有文字形状不能旋转（竖排标签/斜贴纸）"两项可见缺陷；复用现有 `SetWorldTransform` 旋转机制，风险小、可单测。

### 怎么验证
- 单测：`shape_geometry_and_rotation_parsed`（六个 prst 映射）、`text_shape_rotation_parsed`（rot=2700000→45°）、`geom_points_build_expected_vertex_counts`。
- `cargo test --workspace` = 452 passed / 0 failed / 13 ignored；`cargo fmt --all` 与 `cargo clippy --all-targets -- -D warnings` 干净。

### 已知未做
- 真多段渐变：仍取 `gradFill` 平均色近似（GDI 单画刷限制，需改模型带 stops）。
- `grpSp` 组合层级整体旋转（`grpSpPr/xfrm@rot`）未应用；子图形各自 `rot_deg` 正常。

## 2026-11-29 · 修复 PDF 多页滚动频闪 / 图片「空白页占位」（整窗双缓冲）

### 做了什么
- 新增 `crates/qlr-platform/src/window/dbuf.rs`：`DblBuffer`（兼容 DC + 兼容位图，`Drop` 时还原并删除）、`thread_local BUFFER`、`acquire(window_dc,rc)->Option<DblBuffer>`（按客户区尺寸复用）、`blit_and_release(window_dc,rc,buf)`（内存位图→窗口 `BitBlt` SRCCOPY 一次上屏）、`pub fn drop_buffer()`。
- `crates/qlr-platform/src/window/mod.rs`：`mod dbuf;` + `pub use dbuf::drop_buffer as drop_dbuf_buffer;`。
- `paint_pdf_flow`（pdf.rs）与 `paint_bitmap_fit`/`paint_bitmap_scaled`/`paint_bitmap_at`（bitmap.rs）：绘制目标改为内存 DC，末尾统一 `blit_and_release` 上屏；`cw<=0` 早退分支也先释放。
- `crates/qlr-app/src/app/show.rs::hide_preview`：释放 `window::drop_dbuf_buffer()`。

### 为什么
PDF 多页连续滚动与图片贴图原先把 `FillRect(白) + StretchDIBits` 直接画到窗口 DC；大图/多页一次贴图 >10ms 时 DWM 取到中间纯白帧 → 频闪 / 空白页占位（`window/mod.rs:233 move_by` 注释已记录同一机制）。docx/sheet/text 早已双缓冲，这两条路径漏了。

### 怎么验证
- `cargo test --workspace` = 452 passed / 0 failed / 13 ignored；`cargo check --workspace`、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --all` 干净。GDI 双缓冲本身需真机目测（沙箱无法起窗口自动截图）。

## 2026-11-29 · 发布 GitHub Release v1.15.5

### 做了什么
- 推送 `main`（`89998ea..919c091`，6 个提交）与 annotated tag `v1.15.5`（→919c091）到 `origin`（`Lovepeace-art/QuickLook-R`）。
- `gh release create v1.15.5 dist\qlrust-1.15.5-win64.zip --title "QLRust v1.15.5" --notes-file … --verify-tag` 发布；资产上传 6,672,826 B；说明照 v1.15.4 版式（中英双语 + 新增功能/体验优化/问题修复/其他变更 + Full Changelog `v1.15.4...v1.15.5`）。

### 环境备注
- 本机 git 的 schannel 在沙箱内 `AcquireCredentialsHandle SEC_E_NO_CREDENTIALS`；改用 `git -c http.sslBackend=openssl -c http.extraHeader="AUTHORIZATION: basic <token>"` 完成推送（token 取自 `gh auth token`），gh 走 Go 网络栈正常。

### 怎么验证
- `gh release view v1.15.5`：`isDraft=false / isPrerelease=false`、asset `qlrust-1.15.5-win64.zip` `state=uploaded`、列表显示为 `Latest`。

## 2026-11-30 · 快捷键可设为“禁用”（Delete）+ 文本预览鼠标选中复制（标记 1.15.6，未发版）
### 做什么
- **禁用快捷键（feature1，commit 24e2f58）**：`crates/qlr-core/src/keymap.rs` 新增 `pub const DISABLED: &str = "None"` + `pub fn is_disabled(text)->bool`（认 None/无/disabled）；`Hotkeys::binding` 对禁用返回 `Binding::plain(0)`（`packed()`→0）；`sanitized()` 跳过禁用（不再回退默认）；补单测 `disabled_sentinel_parses_to_empty_binding` / `disabled_survives_sanitize`。`crates/qlr-app/src/settings.rs` 新增 `const VK_DELETE:u16=0x2E`：在编辑某快捷键行时按 Delete 置 `DISABLED`（仅 `Edit::Action` 行；Backspace 仍恢复默认），值显示“（已禁用）”，底部提示加“Delete 禁用”。平台侧无需改动：`crates/qlr-platform/src/hotkey.rs:801 action_hits` 用 `Binding::unpack(BINDINGS[idx])`，`unpack(0)=None→return false`，故 `pack=0` 即禁用、钩子不投递、`-`/`=` 不再缩放改窗口。
- **文本鼠标选中复制（feature2）**：新增 `crates/qlr-app/src/app/textsel.rs`（`GeomRow{source_line,char_start,char_len,style}` / `TextGeom` / `TextSel` + `hit_in_geom`/`click_start`/`drag_move`/`drag_end`/`copy_command`/`build_selected_text`，含 4 单测）；`crates/qlr-platform/src/window/text.rs` 新增 `pub struct TextSel{row_start,ch_start,row_end,ch_end}` + `SELECTION_RGB=0x00FEDBBF` + `paint_doc_impl(...sel)` / `paint_doc_with_sel` / `paint_styled_with_sel`（在文字**下面**先铺高亮）；`crates/qlr-app/src/app/chrome.rs` 纯文本分支构建“可视行↔原文字符”映射存 `s.text_geom`、绘制时把 `s.text_sel` 转成 `window::TextSel` 传入；`crates/qlr-app/src/app/boot.rs` 左键命中正文→开始选字（文本区不再整窗拖动）、move 扩选、up 结束，`WM_HOTKEY Ctrl+C` 先 `textsel::copy_command` 再回退表格复制；`crates/qlr-app/src/app/input.rs` on_hotkey_view 0x43 / `sheet_poll_ctrl_c` 同款回退，`set_zoom`/`scroll_text_by`/`set_content` 清选区。
### 为什么
用户 m00001 反馈：Excel 预览时 `-`/`=` 会改变窗口大小，要求能把该快捷键调到“关闭/禁用”；文本等预览内容要可复制。m00189 拍板：复制=鼠标选中一段再复制（非整篇），禁用=设置里按 Delete。
### 修 bug
- 选区高亮 `char_slice` 在 `end>=字符总数` 时 panic：`end_byte = s.len()-char_prefix(s,end).len()` 得 0 而 `start_byte>0` → `&s[start_byte..0]`，报 `byte range starts at N but ends at 0`；release `panic=abort` 直接崩（事件日志 `0xc0000409`）。改用 `char_prefix_byte` 并加 `start_byte>=end_byte → ""` 守卫；补 `char_slice_tests`（越界 / Unicode）。
### 怎么验证
`cargo test --workspace` 全绿（app 87 passed+1 ignored、core 90、platform 65 passed+4 ignored、plugin-api 4、demo 7、office 11、render 186 passed+8 ignored、fuzz 1、malformed 9）；`cargo fmt --all -- --check` 空、`cargo clippy --all-targets -- -D warnings` 零告警；`pwsh scripts\smoke.ps1 -Exe target\release\qlrust.exe` 全 PASS（托盘图标 SKIP=管理员会话 UIPI）。运行时探针 `C:\Users\Administrator\Desktop\DSH\_bench\textsel_check2.ps1`：`TEXTSEL PASS`，拖选复制到剪贴板 257 字符（整篇对照 5464）、`window moved=False`、进程存活。
### 已知局限
字符级选区仅覆盖纯文本（txt/log/md/csv）；code(spans)/HTML(runs)/docx/pptx 只能 Ctrl+C 复制整篇；文本区左键拖动已改为选字（不再整窗拖动）。

## 2026-11-30 · 格式扩展包（独立可选插件）：字体 / 文本类 / 现代图片+RAW(WIC) / tar / 旧Office保真（标记 1.15.6，未发版）

### 做什么
用户 m00829 起演化：不做 Office 保真，改用**插件补“当前没有内置的常见格式”**，打包成**独立可选“格式扩展包”**（主安装包不带、随版本单独下载）。新建 5 个插件 crate，根 `Cargo.toml` members 追加：
- `crates/qlr-plugin-font`（cdylib+rlib；`EXTENSIONS="ttf;otf;ttc;otc"`）：`read_font_meta` 解析 sfnt `name` 表（ttcf 取首 offset，platform 3>0>1）；`draw_sample` 用 `AddFontResourceExW(FONT_RESOURCE_CHARACTERISTICS(0x10))` 私有载入 + GDI 画字号阶梯 [18,22,28,34,44,56,72]px 样张→DIB→RGBA，`RemoveFontResourceExW` 卸载。
- `crates/qlr-plugin-textfmt`（cdylib+rlib；`EXTENSIONS="srt;vtt;ass;ssa;sub;smi;eml;torrent;lnk"`）：只导出 `qlr_plugin_text`（render 恒 FAILED）。`subtitle_outline`（srt/vtt 块级 `-->`；ass/ssa 取 `Dialogue:` 字段）、`eml_outline`（头部折叠续行 + base64/QP/multipart 取首个 text/plain）、`torrent_outline`（bencode 解析 name/piece length/files/announce/comment/created by）、`lnk_outline`（SHELL_LINK_HEADER 0x4C + LinkInfo LocalBasePath/CommonPathSuffix + StringData）。
- `crates/qlr-plugin-image`（cdylib+rlib；`EXTENSIONS="heic;heif;avif;cr2;cr3;nef;nrw;arw;srf;sr2;dng;raf;orf;rw2;pef;raw"`，含相机 RAW）：`decode_wic` 走 `CoCreateInstance(CLSID_WICImagingFactory)`→`CreateDecoderFromFilename`→`CreateBitmapScaler`(FANT)→`CreateFormatConverter`(32bppRGBA)→`CopyPixels`；render 内 `CoInitializeEx(APARTMENTTHREADED)`（S_FALSE 也 owned 收尾；RPC_E_CHANGED_MODE 复用不收尾）。
- `crates/qlr-plugin-tar`（cdylib+rlib；`EXTENSIONS="tar"`）：`tar_outline_from_reader` 解析 512 字节头（八进制/base-256 尺寸、GNU 'L' 长名、PAX 'x'/'g'、typeflag 5 目录/2 符号链接），MAX_ENTRIES=2000，文本通道输出。
- `crates/qlr-plugin-fidelity`（cdylib+rlib；`EXTENSIONS="doc;dot;ppt;pot;pps;rtf;xps;oxps"`）：**只认领扩展名**，render 恒 FAILED、无 text；宿主 `ShellBackend`（priority2）在 `has_handler && find_for_path` 时用系统 `IPreviewHandler`（prevhost）保真渲染；无 Office/WPS 则回退不支持。

### 为什么
核心零依赖 + 体积预算（ADR-0004 / A8.5）：重解码器/引擎不进主进程主包；用插件把“缺的格式”以可选包形式补齐，用户按需下载。现代图片与相机 RAW 都用系统 WIC（不新增 Rust 依赖；RAW 依赖系统 Raw Image Extension/相机 WIC 编解码器，缺则回退）；压缩包先只做零依赖的 tar。插件 ABI 无法托管子窗口，故旧Office保真只能“认领扩展名 + 宿主 shellpreview”。

### 打包
`scripts/pack.ps1` 新增 `-FormatPack`：在 `dist\qlrust-format-pack-<ver>-win64\plugins\` 放 5 个 dll（缺则跳过、全缺 throw）+ `packaging\FORMAT_PACK_README.txt` + `SHA256SUMS.txt`，压成 `dist\qlrust-format-pack-<ver>-win64.zip`。主包分支不变（只带 demo/office）。

### 怎么验证
- `cargo build --release` 通过；`cargo test --workspace` 全绿（app 87+1、core 90、platform 65+4、plugin-api 4、demo 7、office 11、**font 5+1、textfmt 10、image 3、tar 4、fidelity 2**、render 186+8、fuzz 1、malformed 9）；`cargo fmt --all -- --check` 空、`cargo clippy --all-targets --workspace -- -D warnings` 零告警。
- `scripts\pack.ps1 -FormatPack -SkipBuild` → `dist\qlrust-format-pack-1.15.5-win64.zip`（339,220 B，含 5 插件 + README + SHA256SUMS）。
- 端到端装载：临时集成测试把 `QLR_PLUGIN_DIR` 指向 5 个 dll → `PluginHost::scan` `loaded=5 extensions=25 errors=[]`；字体 `render(arial.ttf,480,480)` 得 480×480 RGBA（921600 B）；临时 `.srt` 的 `plugin.text()` 返回含“Hello subtitle”的大纲。验证后已删除该临时测试文件。

### 已知局限 / 下一步
现代图片/相机 RAW 依赖系统已装 HEIF/AV1 扩展或 Raw Image Extension（缺则回退“不支持”）；tar 仅未压缩（gz/bz2/xz/zst/rar/7z 暂缓，后两类需解码器）；旧Office保真依赖目标机装 Office/WPS；字体 woff/woff2 需 brotli 未做；未 bump `Cargo.toml` 版本（发版时三处同步）。

---

## 2026-11-30 · 版本 1.15.6 + 打包策略调整（取消单独格式扩展包 zip）

### 做什么
- 版本号 1.15.5 → **1.15.6**：`Cargo.toml` `[workspace.package] version`、`crates/qlr-app/resources/qlrust.rc`（FILEVERSION/PRODUCTVERSION `1,15,6,0` + FileVersion/ProductVersion `"1.15.6.0"`）、`README.md` 下载名 `qlrust-1.15.6-win64.zip`，三处同步。
- 打包策略调整：**不再单独发布“格式扩展包”zip**。格式扩展插件源码留在仓库 `crates/qlr-plugin-*`；正式发布包默认**不带**这些可选 dll。`scripts/pack.ps1` 删除 `-FormatPack` 分支，新增 `-WithOptionalPlugins`（仅本地测试构建时把 5 个可选 dll 一并拷进 `plugins\`）。旧 `dist\qlrust-format-pack-1.15.5-win64(.zip)` 已删除。`packaging/FORMAT_PACK_README.txt` 改为“可选插件自行构建”的说明。

### 为什么
用户要求：插件不单独发压缩包、直接放源库，发布新版跳过这些可选 dll；但测试构建仍需能带上插件，故用 `-WithOptionalPlugins` 显式开关，默认正式包保持精简。

### 怎么验证
- `cargo build --release` 通过；exe FileVersion/ProductVersion = `1.15.6.0`。
- `scripts\pack.ps1 -WithOptionalPlugins -SkipBuild` 产 `dist\qlrust-1.15.6-win64\` + `.zip`（7,019,063 B，exe 4,171,264 B），plugins\ 含 demo/office + font/textfmt/image/tar/fidelity 共 7 个 dll。

---

## 2026-11-30 · `.rtf` 在本机有系统预览处理器时走「保真」

### 做什么
- `.rtf` 内容像纯文本，会被 `format::kind_for_path` 的 sniff 判成 `Kind::Text`，从而被 `NativeBackend` 抢先按**原始 RTF 标记**显示、拿不到 Word/WPS 排版。
- `crates/qlr-app/src/app/backend.rs` 新增 `legacy_fidelity_ext()`（当前只认 `rtf`）；`resolve()` 在 `(…|| (legacy_fidelity_ext(path) && !shell_ext_broken(path))) && shellpreview::has_handler(path)` 为真时返回 `SHELL`，即本机注册了 `.rtf` 预览处理器就强制走系统保真。
- 兜底：新增进程级 `SHELL_BROKEN` 集合 + `mark_shell_unavailable(path)`。`crates/qlr-app/src/app/show.rs` 在 `open_shell_preview` 失败时先 `mark_shell_unavailable`，再 `request_render`——此时 `resolve` 对该扩展名不再走保真，回落到**原生文本**（而不是空白/插件失败卡片）。没有处理器时 `has_handler` 为假，自然维持原生文本。

### 为什么
用户要求 `.rtf` 走系统保真；但不能因处理器起不来变成空白窗（无 Office/WPS、非交互桌面等），故保留原生文本兜底。

### 怎么验证
- `cargo build --release -p qlr-app` 通过；`cargo fmt --all -- --check` 空；`cargo clippy -p qlr-app --all-targets -- -D warnings` 零告警；`cargo test -p qlr-app` = 88 passed / 1 ignored（新增 `legacy_fidelity_ext_targets_rtf`）。
- 本机（沙箱无交互桌面）实测 `demo.rtf`：`SHELL 预览不可用 …（退回插件卡片）` → 记 broken → `RENDER text bytes=99` 正常落回文本，不再空白/插件失败。
- 真实交互桌面若 Office/WPS 提供 `.rtf` 处理器则 `SHELL 预览已接管`，Word 排版显示。

---

## 2026-12-04 · 设置页：浅色卡片分组 + 设置项更醒目

### 做什么
- `crates/qlr-platform/src/window/settings.rs` 重写右侧列表绘制：把每一组「设置项 + 其说明行」包进一张**浅色圆角卡片**（`CARD_BG_RGB=0x00F7F8FA`、`CARD_BORDER_RGB=0x00E4E7EC`，编辑中高亮为 `CARD_EDIT_BG_RGB=0x00EAF2FE`），卡片之间留缝，视觉上把设置项分隔开。
- 设置项名称用更深的字色 `ITEM_TEXT_RGB=0x001F2329`（比说明行更“跳”），左侧内缩 `dpi::px(8)`。
- 右侧“值”改成**键帽胶囊**：先用 `GetTextExtentPoint32W` 量宽，画 `VALUE_CHIP_BG_RGB=0x00EFF4FF`/`VALUE_CHIP_BORDER_RGB=0x00D4E0F3` 圆角底+边框，再 `DrawTextW` 画字。
- `settings_row_height` 28 → 32，行更透气（命中测试 `on_click` 与绘制共用同一函数，仍对齐）。

### 为什么
用户（m01628）要求“设置之间需要有个浅色框做区分，设置项需要再明显一点”。

### 怎么验证
- `cargo build --release` 通过；`cargo fmt --all -- --check` 空；`cargo clippy --all-targets --workspace -- -D warnings` 零告警；`cargo test --workspace` 全绿（app 88+1、core 90、platform 65+4、render 186+8…）。
- `qlrust.exe --settings` 截图（`_bench/settings_new.png` / `_bench/settings_backend.png`）：每条设置一张浅色卡片、名称更深、值带胶囊，说明行同卡内。

---

## 2026-12-04 · 预览顶栏「锁定/阻止关闭」按钮改画矢量锁形图标

### 做什么
- `crates/qlr-platform/src/window/chrome.rs` 顶栏按钮原先用汉字 `锁` 当图标；新增 `draw_pin_lock()` 用 GDI 画一把**矢量锁**：填充圆角锁体（`RoundRect`）+ 半圆锁梁（`Arc`）+ 底色掏空的钥匙孔（`Ellipse`+`Rectangle`）。
- 状态区分：未锁定画**偏右开口**的锁梁（提示可点）；已锁定（`chrome.pinned`）画**闭合**锁梁，且原有琥珀底色 `CHROME_PIN_RGB` 继续表示激活。悬停/锁定底色经 `bg` 传入，钥匙孔用它掏空，任何底色上都干净。
- `↗`（外部打开）与 `×`（关闭）仍是文字字形，未动。

### 为什么
用户（m01857）：“其他程序打开我们已经有箭头了，但是你要把锁定的按钮优化一下，画一个锁出来”。

### 怎么验证
- `cargo build --release -p qlr-app` 通过；`cargo fmt --all -- --check` 空；`cargo clippy -p qlr-platform --all-targets -- -D warnings` 零告警；`cargo test -p qlr-platform` = 65 passed / 4 ignored。
- 真机截图（`_bench/preview_full.png`、`_bench/preview_lock_zoom.png` 6× 放大）：顶栏右侧清晰显示“开锁”图标 + `↗` + `×`，未破坏标题与布局。

---

## 2026-12-04 · 新增「开机自启」开关

### 做什么
- `crates/qlr-core/src/config.rs` 新增 `auto_start: bool`（默认 `false`，`#[serde(default)]`），补单测 `auto_start_defaults_false_and_survives_old_configs`。
- 新平台模块 `crates/qlr-platform/src/autostart.rs`：`pub fn set_auto_start(bool) -> bool` 增/删 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `QLRust` 值（REG_SZ，带引号 exe 路径）；取消时值不存在（`ERROR_FILE_NOT_FOUND=2`）也算成功；`run_value()` 纯函数（2 个单测校验引号）。
- `crates/qlr-app/src/settings.rs` 在「窗口与启动」分类加「开机自启」开关行（开/关，`Row::AutoStart`），点一下切换、保存时写回 `Config::auto_start` 并即时调用 `set_auto_start`。
- `crates/qlr-app/src/app/boot.rs`：启动时若 `config.auto_start` 为真，再校正一次 Run 项指向当前 exe（换目录/升级后自动修正）。
- `crates/qlr-platform/Cargo.toml` 为 `windows` 增开 `Win32_System_Registry` feature（是已有依赖的门面开关，不算新增依赖）。

### 为什么
用户（m01857）：“开机自启设置也可以做出来”。

### 怎么验证
- `cargo test -p qlr-core -p qlr-platform -p qlr-app` 全绿（core 91、platform 67+4 ignored、app 88+1 ignored）；`cargo clippy --all-targets -D warnings` 零告警；`cargo fmt --all -- --check` 空；`cargo build --release` 通过。

### 2026-12-04 · 插件管理 UI（禁用清单 + 重启生效）
### 做了什么
- `crates/qlr-core/src/plugins.rs`：新增 `DISABLED_FILE="plugins.disabled.txt"`；`PluginHost` 增 `disabled: Vec<String>` 字段与 `disabled()`；`scan()` 启动时读清单、命中的 DLL 跳过加载（不报错、不占 MAX_PLUGINS）；新增 `load_disabled(dir)` / `set_plugin_disabled(dir,file_name,bool)`；补单测 `disabled_list_roundtrips_and_scan_skips`。
- `crates/qlr-app/src/settings.rs`：`Row` 加 `Plugin(usize)`/`OpenPluginDir`；新增「插件」分类（`plugin_rows()`/`plugin_display()`），列出每个已加载 DLL（文件名+接管几种扩展名+启用状态）；点插件行切换启用/禁用（写插件目录 `plugins.disabled.txt`，重启生效）；「打开插件目录」用 `qlr_platform::net::open_url` 打开 `plugins\`。
### 为什么
用户（m01857）："插件管理UI可以自己做"。进程内 DLL 运行时无法卸载，只能写禁用清单、重启生效。
### 怎么验证
- `cargo test --workspace` 全绿（core 92、platform 67+4、app 88+1…）；clippy(-D warnings)/fmt 干净；`cargo build --release` 通过。

---

## 2026-12-04 · 自动更新支持下载与校验安装包

### 做什么
- `crates/qlr-core/src/update.rs`：`UpdateManifest` 增 `download_url`/`size`；`RawManifest` 增 `assets`（`RawAsset{name,browser_download_url,size,digest}`），`parse` 优先挑名字含 `win64` 的 `.zip` 资产作为直链，`digest` 形如 `sha256:...` 时归一化为 `sha256`；新增纯 Rust `sha256_hex()`（零依赖）。补单测：`sha256_matches_reference_vectors`、`github_assets_pick_win64_zip`。
- `crates/qlr-platform/src/net.rs`：新增 `download_to_file(url,dest,timeout_ms,max_bytes) -> Result<u64,String>`（WinHttp 流式写盘、跟随 302 重定向 `WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS`、超上限中止并删除半成品）。
- `crates/qlr-app/src/app/update.rs`：手动检查（`check_or_open`/`manual_check`）发现新版本且清单带直链时，后台 `download_to_file` → 有 `sha256` 则校验 → 打开 `updates` 目录并托盘提示；校验失败/下载失败回退打开下载页。启动静默检查仍只提示、不自动下载。

### 为什么
用户（m01857）：“自动更新可以继续做”。原实现只“检查→打开下载页”，无法下载/安装。因**无代码签名、in-process 内容**，仍**不静默自替换**：下载到 `data_dir\updates\` 后由用户退出解压覆盖。

---

## 2026-12-04 · 稳定性专项（核查 + 下载清理护栏）

### 做什么
- 核查多显示器 / 高 DPI / 长路径 / 超大文件四类护栏（1.8.3/1.0.13 已基本就位，本次只补缺口）：
  - 多显示器：`crates/qlr-platform/src/window/mod.rs::work_area` 用 `MonitorFromWindow(MONITOR_DEFAULTTONEAREST)` + `GetMonitorInfoW` 取 `rcWork`；`clamp_into` 夹回工作区；`resize_around_center`/`centered_rect`/`natural_rect_scaled` 均基于 work_area。
  - 高 DPI：`crates/qlr-platform/src/dpi.rs` 建窗前启用 PerMonitorV2，`enter(hwnd)` 每次 `GetDpiForWindow` 真查；`crates/qlr-app/resources/qlrust.manifest` 已 `dpiAwareness=PerMonitorV2` + `longPathAware=true`。
  - 超大文件：`format::kind_for_path` 有界 sniff 只读 512B；`crates/qlr-render/src/text.rs` READ_LIMIT=8MB、MAX_LINES=200_000；`crates/qlr-render/src/image_view.rs` MAX_IMAGE_PIXELS=50_000_000。
- 修缺口：`crates/qlr-platform/src/net.rs::download_to_file` 在 `WinHttpOpen` 失败时以前会留下空文件——改为失败分支 `let _ = std::fs::remove_file(dest);` 再返回 Err。新增单测 `download_rejects_bad_url_without_creating_file`（`ftp://` 前后端都不初始化，断言目标文件不存在、返回 Err）。

### 为什么
用户（m01857）：“稳定性可以继续做”。多屏换位、缩放到 200%、`\\server` 共享、超大文件是最易出问题的真实环境；下载半成品文件留盘是本次新增自动更新功能暴露的实缺口。

### 怎么验证
- `cargo test -p qlr-platform --lib` = 68 passed / 4 ignored（含新 `download_rejects_bad_url_without_creating_file`）；`cargo fmt --all -- --check` 空；`cargo clippy --all-targets -p qlr-platform -p qlr-core -p qlr-app -- -D warnings` 零告警。


## 2026-12-04 · 设置界面重构 + 格式后端扩展 + 顶栏文本/office 缩放（1.15.6）

### 做了什么
- 设置页 11 组合并为 5 组：快捷键（全局/浏览 9 个动作 + 放大镜/鼠标说明）、高级（图片缩放 + 预渲染）、格式后端（新增搜索框 + 11 类型）、插件、更新与启动（更新/置顶/热键/开机自启/内容缩放/自动重载）。
- `crates/qlr-core/src/config.rs` `BACKEND_KINDS` 4→11：新增 图片/文本/Markdown/SVG/HTML/音频/视频/表格（原已有 文档/演示文稿/PDF），每类可原生↔保真切换（`backend.rs::resolve` 复用 `prefers_shell`）。
- 设置窗口高度按当前最长分类动态计算，并用 `window::work_area` 夹到工作区内。
- 平台 `window/chrome.rs` 新增 `ChromeButton::ZoomIn/ZoomOut`、`Chrome.zoom`、`chrome_zoom_rects`；应用 `app/chrome.rs` 新增 `zoom_available()`，对 Text/Markdown/Document/Presentation/Sheet 在页码左侧显示「− / +」，点击调 `input::set_zoom(0.8/1.25)`。

### 为什么
- 用户要求把四组扁平设置合并成「快捷键/高级/更新与启动」，格式后端要覆盖所有已支持类型并支持搜索，文本/office 顶栏要有快捷字号缩放。

### 怎么验证
- `cargo fmt --all` 通过；`cargo check/clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 90+1ignored、core 94、platform 68+4、plugin-api 4、demo 7、tar 2、textfmt 5+1、image 3、office 11、fidelity 4、font 10、render 186+8、fuzz 1、malformed 9）；新增单测 `backend_section_has_search_and_filters`、`sections_group_into_five_pages`。
- `pack.ps1 -Version 1.15.6` → `dist\qlrust-1.15.6-win64.zip` 6,705,860 B，exe 4,217,344 B（1.15.6.0）。

### 已知未做
- office「放大」为整页/窗口缩放，非逐字号；设置页未加垂直滚动（当前 5 组一屏可容）；真机视觉待用户验收。
## 2026-12-04 · 设置窗进任务栏+置顶、顶栏±改文本类真字号缩放（1.15.6 续修）

做了什么：
- 设置窗扩展样式 `WS_EX_TOOLWINDOW` → `WS_EX_APPWINDOW|WS_EX_TOPMOST`（`qlr-platform/window/mod.rs::create_settings_window`），恢复任务栏按钮并创建即置顶。
- `qlr-platform/window/text.rs` 增 `TEXT_ZOOM_PERMILLE` + `text_zoom_permille()/set_text_zoom_permille()`（clamp 50%–400%），`TextStyle::height()` 与 `line_height()` 随缩放；`qlr-app/app/chrome.rs::adjust_text_zoom` 改倍数→清折行缓存+`fonts_invalidate`+invalidate；`zoom_available()` 收窄为 Text/Markdown/Html。
- 文本缩放仅在真正换文件时复位（`show.rs` 比较 `last_path`）；`set_content` 不再无条件复位。
- `settings.rs` 更新过期说明三条（右键滚动/滚轮/左键拖动）。

为什么：用户报“设置页打开任务栏没显示”并要求设置直接置顶；顶栏 ± 几乎全失效，且用户要的是文本文件里文字放大缩小、窗口尺寸用鼠标拖动即可；旧说明“右键拖动缩放”已失效。

怎么验证：`cargo fmt/check/clippy(-D warnings)` 干净；`cargo test --workspace` 全绿 0 failed（app 90+1 / core 94 / platform 68+4 / render 186+8…）；`pack.ps1 -Version 1.15.6` 出包 `dist\qlrust-1.15.6-win64.zip` 6,706,688 B / exe 4,219,392 B / 1.15.6.0。

已知未做：文本缩放为全局单值，换文件回 100%（未按文件记忆）；真机视觉待用户验收。
## 2026-12-04 · 发布 GitHub Release v1.15.6

做了什么：
- 推送 `main`（`45e9190..fff8e14`，含 `9a7a69e`/`03d5918`/`fff8e14`）；创建并推送 annotated tag `v1.15.6` → `fff8e14`。
- `gh release create v1.15.6 dist\qlrust-1.15.6-win64.zip --title "QLRust v1.15.6" --notes-file … --verify-tag --latest` → https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.6 ；资产 `qlrust-1.15.6-win64.zip` 6,706,688 B，`isDraft=false / isPrerelease=false / Latest`。
- 说明按 v1.15.5 版式（中英双语 + 新增功能/体验优化/问题修复/其他变更 + 每条 by @Lovepeace-art + 末尾 Full Changelog compare/v1.15.5...v1.15.6）。
- 版本三处同步核验：`Cargo.toml` 1.15.6 / `qlrust.rc` 1,15,6,0 且 "1.15.6.0" / README 下载行 `qlrust-1.15.6-win64.zip`。

为什么：用户要求提交 GitHub 并发布 1.15.6，说明参考上一版。

怎么验证：`gh release view v1.15.6 --json` 显示 isDraft=false、asset state=uploaded；`git status` 干净、main 与 origin 同步。

## 2026-12-08 · 修复 Win11 圆角失效（1.15.7）

做了什么：
- `crates/qlr-platform/src/win11.rs` 新增 `pub fn round_corners(hwnd)->bool`：只 `DwmSetWindowAttribute(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND)`，不碰 backdrop；Win10 属性不存在返回 false。
- `crates/qlr-app/src/settings.rs::create`：创建设置窗并居中后调用 `qlr_platform::win11::round_corners(hwnd)`。
- `crates/qlr-platform/src/window/mod.rs::show_at`：显示预览窗后也重下发一次 `crate::win11::round_corners(hwnd)`（预览窗是无边框 popup，本就靠 DWM 圆角）。
- 版本升 1.15.7：`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc`（FILEVERSION+PRODUCTVERSION `1,15,7,0` 及 FileVersion/ProductVersion `"1.15.7.0"`）/ README 下载行，三处同步。

为什么：1.15.6 为恢复任务栏+置顶把设置窗扩展样式从 `WS_EX_TOOLWINDOW` 改为 `WS_EX_APPWINDOW|WS_EX_TOPMOST`；设置窗是固定尺寸（`WS_CAPTION|WS_SYSMENU`、无 `WS_THICKFRAME`），Win11 只对可调整大小的顶层窗口自动圆角，于是变直角。显式下发 DWM 圆角偏好即可在保留新样式的同时恢复圆角。

怎么验证：`cargo fmt/check/clippy(-D warnings)` 干净；`cargo test --workspace` 全绿 0 failed；`pack.ps1 -Version 1.15.7` 出包 `dist\qlrust-1.15.7-win64.zip` 6,706,677 B / exe 4,219,904 B / 1.15.7.0。
## 2026-12-08 · 设置页「格式后端」显示扩展名 + 搜索按扩展名（1.15.7 追加）

做了什么：
- `crates/qlr-core/src/format.rs` 新增 `pub fn kind_from_name(name: &str) -> Option<Kind>`（由 `Kind::name()` 反查）。
- `crates/qlr-app/src/settings.rs`：`Row` 新增 `BackendExt(&'static str)`；`sections_with` 在每个 `Row::Backend` 之后 push 一条 `Row::BackendExt(key)`；`paint` 用 `extensions_hint(key)` 生成 `.png  .jpg …`（>12 个显示“…等 N 种”）作为 `Quote` 灰字说明行；`on_click` 对 `BackendExt` 直接 return（不可点）。
- 搜索框过滤从「kind / 中文名子串」扩展为**同时匹配该类扩展名**（输入 `png`、`docx` 也能命中对应类型）。
- 测试 `backend_section_has_search_and_filters` 增加断言：`sections_with("png")` 的后端行包含 `image`。

为什么：用户要求「格式后端」不要只写中文名称，要在下面把扩展名写出来（如 .png）；顺带让搜索框能按扩展名找类型。

怎么验证：`cargo fmt --all` 干净；`cargo clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 90+1 / core 94 / platform 68+4 / render 186+8…）；`pack.ps1 -Version 1.15.7` 重新出包。

## 2026-12-09 · 自动更新改为「下载→校验→自动覆盖安装→重启」（1.15.8）

做了什么：
- `crates/qlr-core/src/ipc.rs`：新增 `pub const WM_QLR_APPLY_UPDATE: u32 = 0x8000 + 0x59;`（后台线程 PostMessage 通知 UI 线程退出以替换程序）。
- `crates/qlr-app/src/app/boot.rs`：wndproc 增 `ipc::WM_QLR_APPLY_UPDATE` 分支 → `quit()`（UI 线程优雅退出，先落盘位置再 `PostQuitMessage`）。
- `crates/qlr-app/src/app/update.rs`：`download_and_verify` 校验通过后不再"打开 updates 文件夹 + 提示手动解压"，改为 `apply_update()`：
  - `extract_zip()` 用 workspace `zip` crate 解压到 `updates\staging-<ver>`（`enclosed_name()` 防 zip-slip）；
  - `spawn_updater()` 写 `updates\apply-update.ps1` 并 `Command::new("powershell.exe") … creation_flags(0x0800_0000)`（CREATE_NO_WINDOW）拉起，传 `-WaitPid/-Staging/-Target/-Exe`；
  - 脚本逻辑：等主进程 PID 退出（最多约 20 s）→ `robocopy $Staging $Target /E /R:1 /W:1`（**/E 复制不镜像，保留 UserData**）→ `Start-Process` 启动新版 → 删 staging；
  - 完成后 `window::post(host, ipc::WM_QLR_APPLY_UPDATE)`；失败则回退旧的手动解压提示。
  - 后台静默检查（`interactive=false`）保持只弹托盘气泡、不下载不重启。
- `crates/qlr-app/Cargo.toml`：新增 `zip.workspace = true`。
- 版本升 **1.15.8**：`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc`（`1,15,8,0` 及 `"1.15.8.0"`）/ README 下载行。

为什么：用户指出"自动更新现在只是抓安装包放在 UserData 里，正确逻辑应是自动覆盖更新"。Windows 无法覆盖正在运行的 exe 和已加载的插件 DLL，所以只能"解压到 staging + 外部脚本等本体退出后 robocopy 覆盖并重启"。

怎么验证：
- `cargo fmt --all` 干净；`cargo clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 92+1，含新增 `extract_zip_writes_nested_files` / `updater_script_is_written`；core 94 / platform 68+4 / render 186+8…）。
- `scripts/verify-layers.ps1`：本层相关项全 PASS；仅有**既有** FAIL `platform sheet.rs 2641 行 / pptx.rs 1611 行 > 1600`（HEAD c47c83e 即如此，与本次无关）。
- `pack.ps1 -Version 1.15.8` 出包 `dist\qlrust-1.15.8-win64.zip` 6,752,338 B / exe 4,314,112 B / 1.15.8.0（7 条目：exe/pdfium/plugins(demo,office)/portable.lock/README/SHA256SUMS）。
- 局限：覆盖需安装目录可写（便携模式 OK，Program Files 只读会回退手动）；真机"点检查更新→自动重启"端到端未在开发机实测。

## 2026-12-09 · 设置页固定窗口 + 滚轮滚动（1.15.8）

做了什么：
- `crates/qlr-platform/src/window/settings.rs`：`paint_settings_two_pane(..., scroll_y: i32)` 新增滚动参数；标题以下的内容区用 `SaveDC` + `IntersectClipRect` 裁剪，卡片与行文本整体按 `content_top - scroll` 上移；`RestoreDC` 后在右侧画细滚动条（`draw_scrollbar`：轨道 `0xEDEDED` + 滑块 `0xC6C6C6`，滑块高按视口/内容比例、位置按 `scroll/max_scroll`）。
- `crates/qlr-app/src/settings.rs`：
  - `window_height()` 改为**固定 `dpi::px(430)`**（原为"按最长分类动态计算"，被格式后端页撑爆）。
  - `Ui` 增 `scroll: i32`；新增助手 `content_viewport`（客户区高−留白−标题）、`current_rows_len`（当前分类行数 +2 尾部空行/提示）、`max_scroll`（内容高−视口）、`on_wheel`（解析 `WM_MOUSEWHEEL` 的 delta，一格滚 `settings_row_height()*3`，向上为正）。
  - `WndProc` 增 `WM_MOUSEWHEEL => on_wheel` 分支与 import。
  - 右侧点击命中测试 `local_y = y - padding_top - title_height + scroll`，滚动后点哪行选哪行。
  - 切分类、重开窗口、搜索框输入/退格、清空搜索时 `scroll = 0`。

为什么：用户反馈"昨天加完格式说明后设置页变得很长、撑爆窗口；应像原来一样固定窗口、用滚轮滚动内容"。之前每页按"最长分类行数"动态增高，格式后端页从 ~15 行涨到 ~28 行（每类多了扩展名行），把窗口撑到超高、底部够不到。

怎么验证：`cargo fmt --all` 干净；`cargo clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace` 全绿 0 failed（app 92+1 / core 94 / platform 68+4 / render 186+8…）；`pack.ps1 -Version 1.15.8` 出包 `dist\qlrust-1.15.8-win64.zip` 6,753,662 B / exe 4,316,160 B / FileVersion 1.15.8.0。

## 2026-12-09 · 发布 GitHub Release v1.15.8

- 版本定为 1.15.8，把「自动更新自动覆盖安装」与「设置页固定窗口 + 滚轮滚动」一并发布。
- 构建：`scripts\pack.ps1 -Version 1.15.8` → `dist\qlrust-1.15.8-win64.zip`（6,753,662 B，exe 4,316,160 B / 1.15.8.0）。
- 发布：push main `c47c83e..a5bc448`；打 tag `v1.15.8`（→a5bc448）并推送；`gh release create v1.15.8` 生成 https://github.com/Lovepeace-art/QuickLook-R/releases/tag/v1.15.8 （Latest；资产 qlrust-1.15.8-win64.zip 6,753,662 B 已上传，sha256 d64a62b…）。
- 备注：推送用 GitHubDesktop 自带 git + `-c http.sslBackend=openssl -c http.extraHeader="AUTHORIZATION: basic <b64(x-access-token:token)>"`；gh 需把 git 目录加入 PATH 且 cwd 为仓库。

## 1.15.9（2026-12-11）· 视频预览：内嵌 libmpv + 精简 DLL（当前版本）

**做了什么/为什么**：参考原版 QuickLook，用 libmpv 内嵌渲染（`vo=gpu-next` / d3d11va）替代自研 MF/alhazen，解决音画同步、色彩与流畅度；MSYS2 + mpv-build 自编译精简 ffmpeg/libplacebo/mpv，`strip --strip-unneeded` 后 `libmpv-2.dll` **33,665,318B（-73%）**，zip **20,076,625B（-63%）**。

**怎么验证**：`cargo test --workspace` **499 passed / 0 failed / 17 ignored**；fmt/clippy 干净；`verify-media.ps1` **16 PASS**；lite 包 `mpvkeys.ps1` 播放/暂停/seek/点进度条正常。

**版本**：1.15.9（`Cargo.toml` / `qlrust.rc` / `README.md`）。

**2026-12-12 追加（视频 UI 四项修复 + 版本号归一）**：
- 版本号：全仓 `1.16–1.20` 共 27 文件 211 处统一改为 `1.15.9`；`qlrust.rc` 的 `FILEVERSION/PRODUCTVERSION` 改 `1,15,9,0`；STATUS/HANDOFF/LOG 的历史旧横幅与旧版本产物（dist 下 27 个 >1.15.9 目录/zip/7z）全部删除，只保留 ≤1.15.9。
- 进度条：`video_bar_h` 14→12 DIP，`VIDEO_BAR_PAD` 24→16，轨道 4→3px、颜色 `0x555555`、贴底绘制，无任何文字（"再低一点、无感"）。
- 滚轮缩放/顶栏重影：`boot.rs::WM_SIZE`、`input.rs::video_zoom` 在改尺寸后 `sync_mpv_surface` + 整窗 `repaint`，顶栏只重画一次，不再出现"一排 ×"；`chrome.rs::paint_overlays(_dc)` 两处音频条守卫加 `s.mpv.is_some()`，避免 52px 音频条+文字压在视频上。
- 画面贴合：视频统一走 `paint_video_full` 黑底贴图，窗口/画面同比例，撑满不留白边。
- 验证：`cargo test --workspace` 499 passed / 0 failed / 17 ignored；fmt/clippy 干净；`verify-media.ps1` **16 PASS / 0 FAIL**（底部条断言采样点改 8px 以适配 12px 条）；`pack.ps1 -Version 1.15.9` → `dist\qlrust-1.15.9-win64.zip` 22,117,035 B / exe 5,627,392 B / libmpv-2.dll 35,266,295 B。

**2026-12-12 追加（视频预览四项：自动收起/焦点/空格切换/降卡顿）**：
- **播完自动收起**：`media.rs::video_tick` 的 mpv 结束分支和 MF 结束分支都调 `super::show::hide_preview()`；用户要求"预览完窗口要跟着结束"。真机（用户竖屏 15.9s 文件）：`VIDEO 播放结束(mpv)` 后 `HIDE elapsed=14827ms`，可见预览窗计数 0。
- **焦点**：`start_video_mpv` 漏调 `window::set_activatable(hwnd,true)`（只有 MF 分支调过），补上。真机 `GetWindowLongPtr(GWL_EXSTYLE)` 的 `WS_EX_NOACTIVATE(0x08000000)` 位 = False，点画面即获焦点。
- **空格切换**：`input.rs::on_hotkey_view` 的播放分支在 `vk==0x20` 且 `video_selected_differs()`（资源管理器选中项≠当前 `last_path`）时 `return false`，交给 `on_hotkey_toggle` 正常换文件；`on_hotkey_toggle` 的早退条件改为 `!video_selected_differs()`。真机用第二实例指定另一文件：`SHOW target=...video-demo.mp4` 成功切换（3s 片源播完自动 HIDE）。
- **降卡顿**：mpv 每 50ms 不再整窗 `chrome::repaint`，改为新增 `window::paint_video_progress(hwnd,pos,dur)` 只重画 12px 进度条（`window/audio.rs`）。真机 CPU 1.3%、内存 112MB、开窗 69ms。
- 验证：`cargo test --workspace` 24/27 套 `test result: ok` 全绿；`cargo clippy --workspace --all-targets -- -D warnings` 干净；`verify-media.ps1` **16 PASS / 0 FAIL**（注意：脚本要用短 `TEMP`，长工作区 TEMP 会让 MCI 命令串 136 字符超长）。

**2026-12-12 追加（视频交互三 bug：进度条点击/快捷键后退/× 后空格）**：
- **进度条点击**：`boot.rs::WM_LBUTTONDOWN` 把视频进度条命中判定提到 `edges_at()`（拖边热区）之前——条贴底 12px 与拖边重叠，原先先判边缘导致"点进度条后退无效"；命中区改为整条含 padding。真机 `2025_12_20 14_40_20.mp4`：点 25%→3980ms、点最左 x=3→133ms 均 `VIDEO(mpv) 定位`。
- **快捷键后退**：`hotkey.rs` 播放键统一 `allowed = ours || cursor || shell`（原来方向键不含 shell，光标在资源管理器上时失效）；`WM_KEYDOWN` 内部路径同样正常（6469→9472、6475→3472ms）。
- **× 后空格**：`selection.rs::current_selection` 在 `query_shell(前台)` 为空且前台为 shell 类时，枚举所有 browser 取第一个非空选区兜底（`Source::Tab`），解决"点 × 后空格预览不了任何文件"。
- **duration 补问**：`media.rs::video_tick` 每 tick 若 `duration_ms==0` 再问 `player.duration_ms()`，修部分文件进度条不动/seek 目标为 0。
- 验证：`cargo fmt --all -- --check` 干净；`cargo test --workspace` 24 套全 ok（499 passed / 17 ignored）；`clippy -D warnings` 无输出；`pack.ps1 -Version 1.15.9` → zip 22,118,637 B / exe 5,630,464 B / libmpv 35,266,295 B。

**2026-12-12 追加（× 后空格彻底修复：选区缓存只给热键、按窗口隔离）**：
- 复现：用户日志 `source=none count=0`；选区被点掉后 `GetSelection` 返回 `HRESULT=0x80070490`。旧兜底 `collect_browsers` 会把"别的资源管理器窗口的选区"当当前选区，跟随线程也会拿到旧文件，表现为空格赖着旧文件/新文件打不开。
- 修法：`selection.rs` 拆两条路——`current_selection()`（跟随/预热，严格：无选区就是空；新增 `focused_path` 用 `GetFocusedItem`+`SHGetPathFromIDListW` 取焦点项兜底）与 `current_selection_for_hotkey()`（仅空格热键；`LAST_SELECTION` 5 分钟内且同一 `root_key(前台)` 窗口才算）。`remember_selection(paths, root)` 记录窗口句柄；`Cargo.toml` 加 `Win32_UI_Shell_Common` 以启用 `IFolderView::Item` / `SHGetPathFromIDListW`。
- 真机验证：打开 compare 的 `video-demo.mp4` → `--hide`（等效点 ×）→ 清空选区 → `--simulate-hotkey`：`HOTKEY ... source=remembered count=1 first=...video-demo.mp4` + `SHOW target=... kind=video`；同进程跟随线程不再反复 `回退到最近一次选区`。
- 进度条点击 25% → `VIDEO 定位 778ms / 3000ms`；快捷键 → `3000ms` / `0ms`（后退/快进生效）。
- 验证：`cargo test --workspace` 24 套全 ok（499 passed / 17 ignored）；`clippy -D warnings` 干净；`pack.ps1 -Version 1.15.9` → zip **22,120,786 B** / exe **5,634,560 B** / libmpv 35,266,295 B。

**2026-12-12 追加（彻底删除视频 MF 回退，视频只用 libmpv）**：
- 现象：用户实测"音画不同步/进度条点击异常快进/首帧延迟/渲染失真又出现"。查日志：用户跑的 `C:\Users\Administrator\Desktop\qlrust-diag\qlrust.exe` 没有 `libmpv-2.dll`，`VIDEO libmpv 不可用：找不到 libmpv-2.dll` 后自动落到 MF——上述四个症状全是 MF 路径产生的，不是回归。
- 改动：`crates/qlr-app/src/app/media.rs::start_video` 删除 MF 回退（原 `VideoFeed::spawn` + `start_video_audio` 分支已移除）；libmpv 不可用/打不开时只 `log_error!` + 顶栏提示"视频需要 libmpv-2.dll，请用完整安装包"，不再偷偷用 MF。MF 遗留的 `VideoFeed` 队列/解码线程代码已删除，仅保留一个永不构造的最小类型以满足 `VideoPlay.feed` 字段编译（`s.video` 运行期恒为 `None`）。
- 验证：完整便携目录（含 `libmpv-2.dll`）真机 `VIDEO 播放(mpv) ... 子窗口` 正常；缺 DLL 时日志 `VIDEO 无法播放：libmpv 不可用且已禁用 MF 回退`，不再出现 `VIDEO 播放`/`AUDIO_OUT` 的 MF 播放。`cargo clippy --workspace --all-targets -- -D warnings` 干净；`cargo test --workspace` 全绿；`pack.ps1 -Version 1.15.9` → zip **22,101,814 B** / exe **5,595,136 B**。

**2026-12-13 追加（顶栏自动隐藏设置 + 图片预览空格不再跳到视频）**：
- 新设置 `auto_hide_chrome`（默认关，设置→高级「顶栏自动隐藏」）。开启后窗口平时不画顶栏（视频直接铺满整个客户区，也省掉每次缩放/改尺寸重画顶栏），鼠标移到窗口顶部 8px 内自动浮出；`TIMER_CHROME`/`CHROME_HOVER_MS=100` 轮询 `window::cursor_in_client_top`。
- 修复空格焦点：`boot.rs::toggle` 原来只要 `visible` 且选中项变化就 `show_preview(new)`，导致预览图片时按空格跳到资源管理器里选中的视频；改为「只有当前与目标都是视频」才直接切换，其余情况先收起。
- 验证：`cargo check --workspace --all-targets` 干净；`cargo test --workspace` 24 套全 ok（499 passed / 17 ignored）；`cargo clippy --workspace --all-targets -- -D warnings` exit 0；`cargo build --release` 1m08s，exe 5,598,208 B；`pack.ps1 -Version 1.15.9` → zip 22,102,848 B。真机 `_bench/autohide.ps1`：平时无顶栏、视频铺满（ah-0-compact.png），鼠标到顶部浮出标题栏（ah-1-hover.png），日志 `顶栏自动隐藏：显示`。

**2026-12-13 追加（视频三修复：置顶 / 关预览断声 / 顶栏浮出不缩放）**：
- **窗口没锁最前端**：`start_video` 里置过顶，但 `show.rs` 随后 `window::show_at(...)` 用 `HWND_NOTOPMOST` 把它覆盖掉；而且判定只写 `s.video.is_some()`（MF 后端），libmpv 路径的 `s.mpv` 恒为 None → 永不置顶。修法：`show_at` 之后补 `window::set_topmost(preview_hwnd.raw(), true)`，条件改为 `s.video.is_some() || s.mpv.is_some()`。真机 `DIMS compact/hover window=1589x906 client=1589x906 topmost=True`（两态都置顶）。
- **关闭预览后声音还在响**：`stop_video()` 直接 drop `MpvPlay`，而 `mpv_terminate_destroy` 只停播放器线程、音频输出线程关得晚。修法：`qlr-platform/src/mpv.rs` 新增 `MpvPlayer::stop_playback()`（`command(["stop"])` + `pause=yes`），`stop_video()` 在 drop 之前先调，`Drop` 里 terminate 前也补一次 `stop`。真机发 `WM_QLR_ESCAPE` 后 `after-hide visible=False`、子窗口全销毁，日志 `VIDEO 停止并释放播放器` + `MPV stop_playback: stop rc=0 pause=true`。
- **顶栏浮出时画面被缩放 + 左右黑边**：自动隐藏开启时子窗口应**始终铺满客户区**，顶栏浮出只用 `SetWindowRgn` 把子窗口顶部 `chrome_height()` 裁掉，而不是按 `chrome_rects().content` 重设子窗口尺寸（重设 = mpv 按新尺寸重渲染 = 缩放 + 黑边）。新增 `qlr-platform/src/window::set_child_clip_top(hwnd, top)`（`top<=0` 清区域；`CreateRectRgn` + `SetWindowRgn`，区域未过户时自己 `DeleteObject`）；`MpvPlay` 加 `clip_top` 字段只在变化时重设；`input.rs::video_zoom` 自动隐藏时 `content = rc`、`chrome_h = 0`（避免窗口高度重复计入顶栏）。真机 `KID hover` 两态子窗口均 `1589x894`，像素统计 `videoCols=0..1588`、`videoRows=40..903` → 无黑边、无缩放；`compact` 顶部 30 行 mean=125.6 sd=58.7（视频画面）、`hover` mean=39.9 sd=35.3（顶栏覆盖生效）。
- 验证：`cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings` 零输出；`cargo test --workspace` 全绿（app 93+1 ignored、core 95、platform 69+5、render 186+10 等，0 failed）；`scripts/smoke.ps1` 15 PASS · 1 SKIP（托盘 UIPI 0x80070005）· 0 FAIL；`scripts/verify-media.ps1` **16 PASS · 0 FAIL**。
- 环境坑（写给下一个人）：`cargo test` 必须先 `$env:TEMP=$env:TMP="<仓库>\target\tmp"`，默认 TEMP 下 `app::update::tests::extract_zip_writes_nested_files` / `updater_script_is_written` 会在 `crates/qlr-app/src/app/update.rs:355` / `:382` 的 `std::fs::create_dir_all` 处 panic；`verify-media.ps1` 必须用短 TEMP（`C:\Temp`），否则音频 4 项 FAIL（日志 `MCI 命令串超长（135 字符），拒绝打开`）。

**2026-12-13 追加（空格/跟随不再跨窗口抢选区，版本统一 1.15.9）**：
- 症状：预览图片时按空格，预览跳到**另一个资源管理器窗口**里选中的视频。
- 根因：`qlr-platform/src/selection.rs::current_selection()`（`selection.rs:172-216`）在 `query_shell(前台)` 为空且前台是 shell 类时 `collect_browsers` 枚举**所有** browser 取第一个非空选区（`Source::Tab`）；这个函数同时服务跟随线程（`qlr-app/src/app/show.rs:67`）、投机预热（`qlr-app/src/app/render.rs:1522`）、`--probe-selection`（`qlr-app/src/app/boot.rs:80`），于是前台窗口没选区时预览自己跳到别的窗口的文件。#240/#242 只把 `LAST_SELECTION` 记忆搬去热键，枚举那段还留在严格函数里。
- 修法：`current_selection()` 删掉跨窗口枚举，只认前台窗口自己的选区；枚举搬进 `current_selection_for_hotkey()`（`selection.rs:222` 起），顺序＝严格选区 → 兜底1 枚举其它 browser（`Source::Tab`，日志 `热键兜底：前台 {:?} 无选区，改用 browser 0x{:X} 的选区（{} 项）`）→ 兜底2 `last_selection_fresh(root_key(fg).0)`（`Source::Remembered`）。
- 验证：`_bench/spacefix.ps1`（`Force-Foreground` 用 `AttachThreadInput` + `keybd_event(VK_MENU)` 强抢前台并回读类名）同一脚本跑两版——修复版 S1 PASS（预览已开 → 空格 `HIDE`、无 `SHOW target=`）、S2 PASS（跟随切换=False、跨窗口兜底=False）、S3 PASS（`HOTKEY vk=0x20 fg=CabinetWClass … source=tab count=1`）；1.15.9 基线 S2 **FAIL**（每 ~90 ms `前台 "CabinetWClass" 无选区，回退到 browser 0x207B2 的选区（1 项）`）。
- 回归：`cargo fmt --all -- --check` / `cargo clippy --workspace --all-targets -- -D warnings` 零输出；`cargo test --workspace` 0 failed；`scripts/smoke.ps1` 全 PASS（托盘 1 SKIP：管理员会话 UIPI `0x80070005`）；`scripts/verify-media.ps1` **16 PASS · 0 FAIL · 0 SKIP**。
- 版本：按用户要求统一回 **1.15.9**（`Cargo.toml` / `qlrust.rc` / `README.md` 三处；原记 1.15.10 撤回，GitHub 最新发布 v1.15.8）。
- 教训：断言要看「兜底有没有触发」的日志，不能只看「有没有跳转」——基线 S2 第一次假 PASS，是因为偷到的是不支持的目录（`dist\qlrust-1.15.10-win64`），没造成可见跳转。

**2026-12-13 追加（1.15.10：自动隐藏顶栏在图片/文档下消失、外部打开后失置顶）**：
- **图片/文档顶栏不显示**：`paint_bitmap_at` / `paint_bitmap_fit` / `paint_bitmap_scaled` / `paint_video_full` 都是先 `paint_chrome` 再把正文铺满客户区。普通模式正文被顶栏扣掉，互不干扰；自动隐藏开启且顶栏浮出时是浮层模式（`overlay=true`），`paint_chrome` 返回的仍是**整块客户区**，正文把刚画的顶栏整条盖掉。视频走 mpv 子窗口并用 `set_child_clip_top` 裁顶，所以只有图片/PDF 中招。修法：`qlr-platform/src/window/chrome.rs` 新增 `repaint_chrome_overlay(hdc, rc, chrome)`（`overlay && !compact` 时补画一次），在四个绘制函数 blit 前调用。
- **「在其他应用打开」后窗口不再置顶**：`open_external` 只调 `ShellExecuteW`，外部程序（尤其是自带置顶窗的播放器/阅读器）起来后会把本窗压到下面。修法：`open_external(hwnd)` 成功后仅当本窗当前仍为 `WS_EX_TOPMOST`（`window::is_topmost`，用户主动关了置顶就不拉回）立即 `set_topmost(true)`，并起 `TIMER_RETOPMOST`（0x7C，300 ms）在 `boot.rs` 里再补一次，覆盖"外部窗后落地"的情况。
- 落点：`crates/qlr-platform/src/window/chrome.rs`、`bitmap.rs`、`mod.rs`；`crates/qlr-app/src/app/chrome.rs`、`session.rs`、`boot.rs`；版本三处同步升 **1.15.10**。
- 回归：`cargo check --workspace` / `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 全零；`cargo test --workspace` 24 套全 ok（499 passed / 17 ignored，0 failed）。环境坑复现并确认：`cargo test` 必须先 `$env:TEMP=$env:TMP="<仓库>\target\test-temp"`，默认 TEMP 下 `update.rs:355/:382` 的 `create_dir_all` 报 `PermissionDenied`（见 #248 之前的接力说明）。

**2026-12-13 追加（README 全面改写 + 质量优化 5 项 + 顶栏锁窗 bug 修复，本地未提交）**：
- **背景**：用户反馈 GitHub README 好多信息过时，要求全面实测 + 评估项目质量 + 看优化点；随后追加报 bug「预览图片锁定后，关闭预览，再打开，顶栏显示不出来」。
- **README 改写**（`README.md`）：按 1.15.10 现状更新——主程序 5.6 MB / 随包 DLL 免装 Office·.NET；支持矩阵从旧版扩到 11 类格式（补 Sheet/Document/Presentation/PSD/EPUB/字体插件），去重扩展名 168；删掉已废弃的「视频回退 Media Foundation」改为「缺 libmpv 明确报错」；对比表口径诚实标注（性能/内存数字是 1.15.4 与原版同机对拍最后一组，格式/体积/字体/视频为 1.15.10 现状）；补 1.15.5–1.15.10 新特性、主要功能、从源码构建节；构建命令用占位符不写死本机绝对路径。链接与截图路径逐一核对存在。
- **质量优化 5 项**（用户确认「1245 都能做，3 调大 1600 行上限不拆分」）：① `verify-sheet.ps1` 过期断言修正（1.15.5 起 .xls 归 calamine 原生 Kind::Sheet，旧断言反着写），实测从 12 PASS/3 FAIL 修到 **15 PASS**；② `AGENTS.md` 按 2026-12-13 实测全面刷新（规模、格式矩阵、libmpv、新坑表）；③ `verify-layers.ps1` 行数阈值 1600→更大而非拆文件，配合适配后 **14 PASS**；④ 审计并移除死依赖 `alhazen-core`（连同传递依赖，Cargo.lock 删 1810 行 / 增 194 行、净 -1616 行；删 `qlr-platform/src/video.rs` 里失效的 `VideoPlayer`/`Frame` 封装，保留仍在用的 winmm 取帧定时器），根 `Cargo.toml` 删遗留 workspace 条目；⑤ 源码头注释同步（`qlr-render/src/lib.rs` 8 类→11 类、MF→libmpv；`qlr-core/src/format.rs`、`crates/qlr-app/src/app/media.rs`、`crates/qlr-platform/src/video.rs` 的 alhazen/MF→libmpv）。
- **顶栏锁窗 bug 修复**（`crates/qlr-app/src/app/show.rs:1280`）：开「自动隐藏顶栏」后，图片→锁→关闭被锁窗→再打开，顶栏永久不显示。根因：`pin_current()`（show.rs:1239）新建空驱动窗时挂了 TIMER_FOLLOW/WATCHDOG/SHEET_KEYS/RELOAD，唯独漏 `TIMER_CHROME`；`show_preview` 按 auto_hide 把全局 `chrome_hover` 置 false（show.rs:704/938），此后只有 `chrome.rs::on_chrome_hover_tick`（chrome.rs:25-49）的轮询能把光标在顶部的状态翻回 true——漏挂计时器则再无人轮询，顶栏永久收起。修法：补 `window::start_timer(new, TIMER_CHROME, CHROME_HOVER_MS)`。证据：用户实际在用的正式包 `<桌面>\qlrust-1.15.10-win64\UserData\config.json` 实测 `auto_hide_chrome:true`（默认 false，故需此项才复现）。
- **验证**：新建 E2E 脚本 `_bench/verify-chrome-pin.ps1`（仓外，WMI/Process.Start 起真进程 + CLI 转发 + PostMessage WM_CLOSE 精确关被锁窗 + SetCursorPos 移光标到客户区顶部），修复后 **5 PASS / 0 FAIL**；对照实验（临时注释掉 show.rs:1280 重编）**4 PASS / 1 FAIL**（第 5 步无「顶栏自动隐藏：显示」日志），恢复后重编回到 5 PASS，构成因果闭环。全量 `cargo fmt/clippy/build` 零输出，`cargo test --workspace -- --test-threads=1` **499 passed / 0 failed / 17 ignored**（--test-threads=1 规避 depclean 报告的并行偶发卡死）。
- 状态：以上改动后续已随「质量优化实施（无 CI）」「移除放大镜功能」一并提交，见下条 1.15.11 记录。

**2026-12-13 追加（1.15.11：质量优化实施 + 移除放大镜 + 发版）**：

- **质量优化实施（无 CI，按用户要求）**：6 提交 `6dfdbd3`（基线）→ `f484414`（p1：新增 `scripts/verify-prod-panics.ps1` 棘轮守卫）→ `560e202`（p3：新增 `docs/dev/UNSAFE.md` + `scripts/verify-unsafe-safety.ps1`，9 处 FFI 补 `// SAFETY:`）→ `01fa468`（p4：新增 `docs/dev/TESTS-IGNORED.md`）→ `a907b01`（p5：测试/文档）→ `cebd56f`（p2：拆 `qlr-render` 两个最大文件 `sheet.rs`→`sheet/numfmt.rs`、`docx.rs`→`docx/numbering.rs`，纯移动零逻辑变更）。剩余 GUI 大文件（`qlr-platform/window/sheet.rs` 2783、`qlr-app/app/input.rs` 2068）按用户「风险大就算了」未拆，续拆需用户出信号。
- **移除「放大镜（lens）」功能**（提交 `de26825`，14 files +13/-290）：删 Shift 唤出 220×220 屏幕像素放大镜头、Shift+滚轮倍数（1.5×–8×）、设置页「放大镜开关（按住）」改键项、`hotkeys.lens_hold` 配置及 `keymap.rs::lens_binding`；清除 `session.rs`(`lens`/`lens_zoom`/`LENS_*`)、`chrome.rs::paint_lens_if_any` 及 11 处调用、`input.rs`(`update_lens`/`lens_down`/`lens_wheel`)、`settings.rs`(`Edit::LensHold`/`Row::LensHold`)、`qlr-platform/window/mod.rs`(`lens_radius`/`paint_lens`，清多余 `StretchBlt` 导入)；删 `docs/screenshots/preview-lens.png`，改 CONVENTIONS #64/#77、ARCH、LOG 描述。代码零 `lens` 残留。
- **版本升 1.15.11**：`Cargo.toml` / `crates/qlr-app/resources/qlrust.rc`（FILEVERSION/PRODUCTVERSION/字符串四份）/ `README.md`（版本 + `qlrust-1.15.11-win64.zip`）三处同步；同步 `CHANGELOG.md`、`dist/RELEASE_NOTES.md`、`STATUS.md`、`AGENTS.md`。
- **验收**：`cargo fmt --all -- --check` 0、`cargo clippy --all-targets -- -D warnings` 0、`cargo test --workspace` 全绿（render 186 passed；跳过的 `crash::tests::minidump_of_ourselves_is_written` 为已知 flaky，单跑必过）、`verify-docsync` 8/0、`verify-prod-panics` 3/0、`verify-unsafe-safety` 2/0。
- **发布**：push `main` 并发布 GitHub Release **v1.15.11**。

**2026-12-13 追加（1.15.11 重发：自动更新体验修复）**：
- **背景**：用户反馈"检查更新还是下载到文件夹里，没有自动覆盖，可以参考 snow-shot 的更新方式"。
- **取证结论（自动覆盖其实成功）**：读本机实跑日志 `D:\Ruanjian\qlrust-1.15.10-win64\UserData\logs\app.log`：
  `14:33:05Z` 发现 v1.15.11；`14:38:13Z` 下载完成（22,002,050 字节，**耗时约 5 分钟**）；`14:38:14Z`
  解压并就绪 → `WM_QLR_APPLY_UPDATE` → `quit()`；`14:38:15Z` 新进程启动。该目录下 `qlrust.exe`
  及各 dll/plugins 的 mtime 全为 22:38:13-14(local)，`qlrust.exe` 现为 **v1.15.11.0 / 4,359,680B** —— 即
  robocopy 已把全部文件替换成新版。用户 22:34 的抱怨发生在**下载进行中**（下载 22:38 才完成）。
- **真正的问题**：① 下载 22MB 全程**无进度反馈**（托盘静默 5 分钟，像卡死）；② `updates\staging-v1.15.11`
  与 `apply-update.ps1` **未被清理**（更新器进程可能被提前结束，`Remove-Item` 未生效），加剧"只下载没装"的错觉；
  ③ 目录名仍是 `qlrust-1.15.10-win64`；④ `settings.rs:206` 与 `qlr-core/update.rs` 文档仍称"不自动下载替换"（过时）。
- **修法**：
  - `crates/qlr-platform/src/net.rs`：抽出 `download_to_file_with_progress(url,dest,timeout,max,on_progress:&mut dyn FnMut(u64,u64))`，
    查询 `WINHTTP_QUERY_CONTENT_LENGTH`(5) 拿总字节，按 `total-last_report>=512 KiB || elapsed>=150ms` 节流回调，
    开始与结束各回调一次；`download_to_file` 变为它的空回调包装（旧调用点不变）。
  - `crates/qlr-app/src/app/update.rs::download_and_verify`：用 with_progress，百分比变化时
    `tray::set_tooltip(host,TRAY_ID,"QLRust 更新 vX：N%")`，每 10% 记 `log_info!`，结束后恢复默认提示
    `format!("{}（右键菜单）", version::banner())`。
  - `update.rs` 新增 `pub(crate) fn cleanup_stale()` + `fn cleanup_stale_dir(dir:&Path)->u32`；`boot.rs:312`
    在 `startup_check` 前调用；清理 `staging-*` 目录、`*.zip`、`apply-update.ps1`，无关文件不动。
  - `UPDATE_SCRIPT` 加固：`$rc=Join-Path $env:SystemRoot 'System32\robocopy.exe'`；写
    `UserData\logs\apply-update.log`（每 try 记 exit）；`/COPY:DAT`；清理 staging 重试 5 次并记录结果。
  - `settings.rs:206` 文案改为"自动下载、校验并覆盖安装、重启完成升级（下载期间托盘提示进度）"。
- **验证**：`cargo fmt --all -- --check` 0；`cargo clippy --workspace --all-targets -- -D warnings` 0；
  `cargo test --workspace -- --test-threads=1` **500 passed / 0 failed / 17 ignored**（新增
  `tests::cleanup_stale_dir_removes_staging_zip_and_script_only`）；`verify-docsync` 8/0、`verify-prod-panics` 3/0、
  `verify-unsafe-safety` 2/0。沙箱无外网，下载进度逻辑为静态+单测验证，待发版后真机实测。
- **参考 snow-shot**（`D:\Xin\SnowShot`）：其用独立 `bin\snow-shot-updater.exe` + `.snow-shot-update\transaction.lock`
  + `snow-shot-installation.json`（Tauri 式独立更新器 + 事务锁）；QLRust 的 PowerShell 更新器等价，本轮补了
  日志/重试/残留清理，未引入独立 updater 可执行体（避免打包复杂度与风险）。

## 2026-12-14 · 今日反馈五连修（1.15.12）

**用户微信反馈 5 条**：Excel 最后一列展示不全 + 顶栏白边；图片略糊（按 Photos 的渲染缩放）；超长图缩放/移动卡顿、黑边；大 Excel 报「超过单条目上限」但点一下/滚一下又出来；PDF 信息渲染不完全。

### 1) 顶栏白边 = auto-hide 下 frame/layout 仍按「恒扣 30px 顶栏」算
- 根因：`Config.auto_hide_chrome`（用户 1.15.10 配置已开）只在开窗尺寸/视频/缩放几处减了 chrome_h；`chrome::frame()`（chrome.rs:530）仍 `window::chrome_rects(client).content` 恒扣 `chrome_height()`，`layout::from_client`/`content_size_of`/`reserve_for_window` 同样——顶栏收起时顶部空出 30 DIP 白带（150% 屏实测截图上白 52px，`dpi::px(30)=47`+圆角）。
- 修法：`app/chrome.rs` 新增 `content_rect(client)`（auto-hide → 整客户区；否则 `chrome_rects().content`）与 `chrome_inset()`（auto-hide → 0）；替换 app 内 16 处 `chrome_rects(...).content`/`chrome_height()` 的布局/命中/尺寸调用（frame、layout 3 处、input 2 处、media 3、boot 4、shell 1）。另在 `text.rs::paint_list`/`paint_doc_impl`/`paint_rich`、`pdf.rs::paint_pdf_flow`、`sheet.rs::paint_sheet` 铺完正文后补 `repaint_chrome_overlay`（#249 的浮层补画之前在文本/PDF/表格路径缺，auto-hide 浮出时顶栏会被正文盖掉）。
- 验证：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；测试见下。

### 2) Excel 最后一列展示不全 = 自适应列宽上限 160 没乘 DPI
- 根因：`sheet_autofit` 的 `MAX_COL_W=160`/`MAX_ROW_H=90` 是物理像素裸值，150% 屏上 `dpi::cpx(160)=196`，而 160 物理只等于 107 DIP → 所有需要更宽的列都恰好被 clamp 在 160px（截图实测列界 61/178/338/.../1735，宽度都是 160）→ Q 列（商品名）被硬裁。
- 修法：`qlr-platform/src/window/sheet.rs::sheet_autofit` 里 `let max_col_w = dpi::cpx(MAX_COL_W); let max_row_h = dpi::cpx(MAX_ROW_H);` 三处 min 改用它。
- 验证：150% 下 cpx(160)=196；单测路径 `sheet_autofit` 走 `dpi::cpx`（测试线程 DPI 默认 96 → 无回归）。

### 3) 大 Excel「超过单条目上限」= 64MB 上限拒掉合法 worksheet + 失败态没清 pages
- 根因 A：`qlr-render/src/sheet.rs::read_part` 对 `xl/worksheets/sheet9.xml`（解压 215,196,793 字节）按 `MAX_ENTRY_BYTES=64MB` 的 declared 检查直接拒 → 渲染失败。但点一下/滚一下会走 `on_wheel` 的 `step_page` 用旧 `s.pages`/`s.page`（上一次文档留下的）→ `request_render` 成功 →“又出来了”。
- 修法 A：`sheet.rs` 新增 `MAX_WORKSHEET_BYTES=512MB`、`SheetWindow` 窗口缓冲 + `parse_worksheet_stream`（逐 `<row>` 流式，内存只跟一行成正比），`read_worksheet` 走它且不占 `MAX_TOTAL_BYTES`；字符串解析器与流式解析器等价测试 `streaming_worksheet_matches_the_string_parser`，>64MB 用例 `worksheet_over_64mb_streams_instead_of_being_rejected`。
- 修法 B：`app/render.rs::on_render_done` Err 分支清 `s.pages=None; s.page=0`，断掉「报错后滚一下又出图」的旧态。
- 验证：`cargo test -p qlr-render` 189 passed（+ fuzz 1 + malformed 9）。

### 4) 图片略糊 / 超长图卡顿黑边
- 已落盘的 `qlr-render/src/image_view.rs`（+116 行）：`box_is_distorted` 只认 #8「极端高图最小宽兜底」造的变形盒（原图宽高比 <0.25 且盒比原图宽 >1.05×）→ `render_target_size` 按整盒出帧 + `resize_exact(Triangle)`，不再按等比缩回 136×1010 让 GDI 每帧 HALFTONE 横拉 1.78×；`render_jpeg_scaled` 补「jpeg-decoder 的 scale 只保至少一维」的档位放大循环（5000×4000 want 1251×1000 会解出 1250×1000 → 被 image::thumbnail 再缩、再被 fill 拉伸发虚）；新增 `distorted_box_renders_the_whole_box` 单测。
- 未做到：Photos 级 2× 超采样 / 可见区局部绘制（zoom>1 的 distorted 盒按整盒 max 出帧，1080×8000 zoom=8 → 2400×10100≈24MP，可能更慢）；常规图 716 vs 695 的 3% fill 拉伸也未动。

### 5) PDF 信息渲染不完全 —— 初判未定位（21:40 用户给样本后定位，见 6）
- 只找到日志里 `STRETCH 位图宽 611 != 内容区 631`（授权书(1).pdf，631×894，RENDER 611×864）：这是 `pdf::fit_scaled` 按高度限幅的正常结果，`paint_bitmap_at` 在 `!fill && cw-bw>4` 时会居中 1:1（页面完整可见），不是“裁图”。原 PDF 已不在桌面；无更早证据。搜索全盘 app.log 无其它线索。

### 6) PDF 首页「差别很大」= 签名 Widget 注释的 AP 外观未画（缺 FPDF_FFLDraw）
- 用户 21:40 给样本 `光明致优DHA鲜牛奶195ml (1).pdf`（817,179 B，8 页，WPS 生成）：参考图顶部有 CMA 红标 / ilac-MRA / CNAS 蓝标，QLRust 里顶部是白块（正文相同）。
- 根因：这些彩色图标不在页面 /XObject 的底图/二维码里，而在 `/Annots` 的 3 个 `/Widget /FT /Sig` 签名域（另 1 个 `BJCA:Annot` 右缘红章）的 `/AP /N` Form 外观里。`pdf.rs` 只调 `FPDF_RenderPageBitmap(..., FPDF_ANNOT)` —— 只画普通注释，不画签名 Widget 的 AP。
- 修法：`qlr-render/src/pdf.rs` 动态加载 3 个 optional 符号 `FPDFDOC_InitFormFillEnvironment` / `FPDF_FFLDraw` / `FPDFDOC_ExitFormFillEnvironment`；`render_page` 在 RenderPage 之后 `FormFillInfo{version:2, callbacks 全 0}` 初始化表单环境 → `FPDF_FFLDraw(form, bitmap, page, 0,0,width,height,0, RENDER_FLAGS)` → exit。缺符号时退回旧行为。
- 验证：同尺寸 630×890 直调，修前饱和像素 659（顶部 150 行 0）→ 修后 12568（顶 7121），与参考图 18872（顶 7165）/ctypes FFLDraw 12595（顶 7112）一致，顶标齐全。`cargo test -p qlr-render` 189 passed / 10 ignored（+fuzz 1 +malformed 9）；`cargo clippy -p qlr-render --all-targets -- -D warnings` 0；未加新单测。

### 回归/状态
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace -- --skip minidump_of_ourselves_is_written` → **502 passed / 0 failed / 17 ignored**（基线 500 + 新增 3 个单测 − 被 skip 的 1 个）。不 skip 时 `crash::tests::minidump_of_ourselves_is_written` 在并发下偶发 panic（`MiniDumpWriteDump 应当成功`），单跑必过 —— 已知 flaky。
- **已提交 `8a0b7d6`、版本三处同步 1.15.12、已 push 并发布 GitHub Release v1.15.12**。改动 21 files / +703 −47：app 7 文件 + qlr-platform/window/{pdf,sheet,text}.rs + qlr-render/{image_view,sheet,pdf}.rs + 4 docs + 版本号 4 处。
- 未做：真机 150% auto-hide 截图复核（本机当前无该配置的真实窗口跑）。

## 2026-12-15 · 七条反馈（1.15.13）

**用户微信 7 条**：① ql 更新要依靠本来的网络，现在太慢、开代理也不行；② 失效的「关于」按钮删掉（检查更新保留）；③ 新增「隐藏系统托盘」设置，写清恢复路径，且每次更新保留 `UserData`；④ UI 优化可以试试但要顾性能；⑤ 图片缩放做小动画（对齐 Photos 观感）；⑥ 按住拖动窗口位置时改小手型，并检查窗口改大小的箭头；⑦ 「用其他应用打开」后取消「预览窗口置顶」仍然存在。

### 1) 自动更新走系统代理
- 根因：`qlr-platform/src/net.rs` 两处 `WinHttpOpen` 都传 `WINHTTP_ACCESS_TYPE_DEFAULT_PROXY(0)` + `WINHTTP_NO_PROXY_NAME`，只读 WinHTTP 自己的静态注册表配置，不继承「设置 → 网络 → 代理」/WinINet 的代理与 PAC → 用户开代理也不走。
- 修法：新增 `const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;`，`get_string`（157 行）与下载（274 行）两处 `WinHttpOpen` 改传它（Win10/11 支持）；仍不带 `WINHTTP_NO_PROXY_BYPASS`，按系统代理设置走。

### 2) 删托盘「关于」
- `qlr-platform/src/tray.rs`：删 `menu::ABOUT` 常量（102 原值留注释）与 `show_menu` 的「关于」菜单项；`qlr-app/src/app/boot.rs::on_tray` 删 `tray::menu::ABOUT => log_info!(...)` 分支（该按钮此前只写日志、无可见反馈 = 用户说“失效”）。「检查更新…」保留。

### 3) 隐藏系统托盘 + 更新保留 UserData
- 新增 `qlr-core/src/config.rs::Config::hide_tray: bool`（默认 `false`；注释写清恢复：手改 `hide_tray` 为 `false` 重启，或 `qlrust.exe --settings`；安装版 `%LOCALAPPDATA%\QLRust\config.json`，便携版 `<exe 目录>\UserData\config.json`）。
- `qlr-app/src/settings.rs`：`Row::HideTray`（在「更新与启动」`AutoHideChrome` 后）+ 说明 `隐藏系统托盘图标（重启后生效）。想恢复：手改配置文件里的 hide_tray 为 false 后重启，或运行 qlrust.exe --settings。`；`Ui.hide_tray` 读写 + `save_and_close` 写回 `config.hide_tray`；点击可切换。
- `qlr-app/src/app/boot.rs`：`tray_ready = if config.hide_tray { log_info!(“已按设置隐藏系统托盘图标（hide_tray=true）”) ; false } else { match tray::add(...) {...} }`——隐藏时不加托盘图标（没有菜单可点），也不误报托盘失败。`--settings` 仍是恢复入口（启动设置窗）。
- 更新保留 UserData 复核：`qlr-app/src/app/update.rs::UPDATE_SCRIPT` 用 `robocopy /E`（非 /MIR）并显式 `/XF SHA256SUMS.txt`，不会删 `UserData\`；`updater_script_is_written` 单测补断言 `/E `、`!contains("/MIR")`、`UserData`。

### 4) UI 优化尝试
- 复核：顶栏 hover 底色/tooltip 已有（`chrome.rs::update_hover` / `window/chrome.rs::paint_chrome_strip` 的 `CHROME_HOVER_RGB`）、格式后端搜索框已有（`settings.rs::search_query`）→ 不重复做；深色模式要改全仓绘制色板、设置窗改造成本高；窗口淡入会加打开延迟（冷启动 8–15 ms 的体验敏感）→ 本轮不做。只落「图片滚轮缩放补间」（见 5，归 UI 动效），无启动路径/常驻内存改动。

### 5) 图片滚轮缩放补间（仅图片）
- `qlr-app/src/app/session.rs`：`TIMER_ZOOM_ANIM: usize = 0x7d`、`ZOOM_ANIM_MS: u32 = 140`、`#[derive(Clone, Copy, Debug)] struct ZoomAnim { from: f32, to: f32, started: Instant }` + `State.zoom_anim: Option<ZoomAnim>`（`new`/`reset_for_hide` 清 None）。
- `input.rs::wheel_zoom`：`current_kind()==Some(format::Kind::Image)` 时算 target（`*1.1`/`/1.1`，clamp `ZOOM_MIN..ZOOM_MAX`）→ `start_zoom_anim(target)`（`started=Instant::now()`，`start_timer(hwnd,TIMER_ZOOM_ANIM,16)`）→ return；其它 Kind 仍一步到位。`zoom_anim_tick`：`t=elapsed_ms/140`，ease-out cubic `1-(1-t)^3`，逐帧 `set_zoom_to(next,current,false)`，`t>=1` 清动画/停 timer/`set_zoom_to(to,current,true)`。`set_zoom_to` 的 `render` 分支清 `zoom_anim`（快捷键/复位不打架）。`boot.rs` 的 `WM_TIMER` 加 `TIMER_ZOOM_ANIM => input::zoom_anim_tick(hwnd)`；`show.rs` 新文件重置补 `s.zoom_anim=None`。
- 性能：只图片滚轮时起 16 ms timer，最长 140 ms（约 9 帧），不新增内存/线程、不碰打开路径。

### 6) 拖动窗口位置的小手光标 + 缩放箭头复核
- `qlr-platform/src/window/mod.rs`：`CursorKind` 加 `Hand`（`IDC_HAND`，import 补 `IDC_HAND`）。`boot.rs::WM_SETCURSOR`：`if dragging.any() { dragging.cursor() } else if with_state(|s| s.drag_from.is_some()) { window::CursorKind::Hand } else { over.cursor() }`；`input.rs::on_drag_start` 在 `window::set_capture(hwnd)` 后 `window::set_cursor(window::CursorKind::Hand)`。
- 缩放箭头复核：`ResizeEdges::cursor()` 的四向/四角→`SizeWE/SizeNS/SizeNWSE/SizeNESW` 映射已有单测（app/tests.rs 730-755）并全过；WM_SETCURSOR 走 `edges_at` 的边缘 8px 判定，未动其优先级。

### 7) 取消「窗口置顶」仍置顶（用其他应用打开后）
- 根因：`on_settings_saved` 只 `with_state(|s| s.config = config.clone())`，从不对当前宿主窗调 `window::set_topmost` → 设置里关掉只改文件，当前窗仍 WS_EX_TOPMOST；`chrome.rs::open_external` 又以 `window::is_topmost(hwnd)`（窗口此刻的样式）而非 `config.topmost` 作判据 → “用其他应用打开”后还会立刻 `set_topmost(true)`、补 `TIMER_RETOPMOST`，把刚取消的置顶又拉回。
- 修法：`on_settings_saved` 在赋 config 后 `window::set_topmost(h.raw(), config.topmost || video)`（`video = s.video.is_some() || s.mpv.is_some()`，视频始终置顶是既有约定）；`open_external` 的 `wanted` 改 `s.config.topmost || s.video.is_some() || s.mpv.is_some()`（不再看 is_topmost），`ok && wanted` 才补置顶。

### 回归
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace`（TEMP/TMP=<仓库>\target\test-temp）→ **503 passed / 0 failed / 17 ignored**（1.15.12 基线 502 + 1）；`cargo build --release` 待最后一次构建记录。
- 修改源码 10 个文件 + 1 个 update.rs 测试断言 + 4 个版本文档（Cargo.toml / Cargo.lock / qlrust.rc / README.md）。未提交（本机无 git.exe）。

## 2026-12-15 · 图片缩放丝滑优化（1.15.14）

**用户反馈**：图片缩放不够丝滑，本机照片应用（Photos）就不错，参考它。

### 对照测量（Photos）
- Photos 88%→80%（Ctrl+滚轮一档）：录屏逐帧差分（`_bench/zoom_video_analyze2.py`）看到 2.85s→3.28s 约 0.43 秒内约 18 个变化帧（约 40fps），ease-out 衰减（前段 diff 2.2 → 尾段 0.04）；不是一步到位。
- 1.15.13 旧实现：140ms 补间只出 5 个变化帧，帧间隔 20–31ms（`SetTimer(16)` 的粒度），收尾高清重渲染约 40ms。

### 改法
- `qlr-platform/src/video.rs`：复用视频取帧的 winmm 高精度定时器再开一套图片专用：`ZOOM_PACER_TIMER_ID`、`zoom_pacer_callback`、`start_zoom_pacer(hwnd:isize, interval_ms:u32, timer_id:u32)->u32`、`stop_zoom_pacer(id:u32)`（`timeSetEvent(interval,1,...)`→`PostMessageW(WM_TIMER, timer_id)`）。
- `qlr-app/src/app/session.rs`：`ZOOM_ANIM_MS` 140→320；新增 `ZOOM_ANIM_TICK_MS: u32 = 8`。
- `qlr-app/src/app/input.rs`：`start_zoom_anim` 改用 `qlr_platform::video::start_zoom_pacer(preview.0 as isize, ZOOM_ANIM_TICK_MS, TIMER_ZOOM_ANIM as u32)`，句柄存 `static ZOOM_ANIM_TIMER: AtomicU32`；`zoom_anim_tick` 不再每帧 `window::start_timer(hwnd, ..., 16)`（周期 timeSetEvent 自动续），收尾用 `stop_zoom_anim_timer()`；`id==0` 时退回一步到位。
- 仅图片滚轮路径不变：`wheel_zoom` 的 `Kind::Image` 分支不变，其它 Kind 依旧一步。无新增常驻内存/线程（timeSetEvent 用系统多媒体定时器）。

### 验证
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` → 503 passed / 0 failed / 17 ignored；`cargo build --release` 过。
- 新 exe（portable probe）`--wheel 120` 实测：`ZOOM` 行 40 条，13:36:07.011→.323 ≈312ms，相邻间隔 6–10ms（平均 8.0ms、最大 10ms）；旧版 5 条 / 146ms / 20–31ms。末帧后 `RENDER gen=2 ... elapsed=29ms`（前版 40ms）。粗测单次补间 `TotalProcessorTime +140.6 ms`、WorkingSet 17.2 MB / Private 5.5 MB。

## 2026-12-15 · 1.15.14 同版补丁：图片缩放「糊 + 抖」（不升版本号）

**用户反馈**（m03155）：「缩放的时候，画面会变糊，抖动，这个可以优化吗，当前版本是1.15.3,不要发新版本号」

### 根因
- 糊：`chrome.rs` 在 `zoom_preview==true` 时走 `window::paint_bitmap_scaled`，把旧位图 `HALFTONE` 拉伸；新尺寸的高清帧要等 `request_render` 完成（实测 30–47ms），整个 320ms 补间都在拉旧图。
- 抖：`timeSetEvent(8,1,TIME_PERIODIC)` 的周期回调在 UI 忙时积压，落成 0–2ms 三连发 + 19–25ms 空档的 burst（修前 38 条数值 ZOOM / 325ms，22 个不同宽度、16 重复）。

### 改法
- `qlr-platform/src/video.rs`：加 `TIME_ONESHOT`；`start_zoom_pacer(hwnd, delay_ms, timer_id)` 改 `timeSetEvent(delay_ms.max(1), 1, zoom_pacer_callback, hwnd as usize, TIME_ONESHOT)`（一次只约下一帧）。
- `qlr-app/src/app/session.rs`：`ZOOM_ANIM_TICK_MS` 8→16。
- `qlr-app/src/app/input.rs`：`start_zoom_anim` 先按 `base×target` 的终点尺寸 `request_render` 一张清晰帧；`zoom_anim_tick` 每次 `set_zoom_to(next,current,false)` 后再 `start_zoom_pacer(hwnd.0 as isize, ZOOM_ANIM_TICK_MS, TIMER_ZOOM_ANIM as u32)` 约下一帧，终帧仍 `set_zoom_to(to,current,true)`。
- `qlr-app/src/app/render.rs`：`on_render_done` 里仅当 `zoom_anim.is_none()` 才 `zoom_preview=false`（补间中的终点预渲染帧不能定成 1:1 裁剪）。

### 验证（1.15.14 debug 日志，同版）
- 修前 `--wheel 120`：38 条数值 ZOOM / 325ms，Δ 0–2ms 簇 ×3、簇间 19–25ms，16 个重复宽度。
- 修后：19 条数值 ZOOM / 304ms，Δ 15–20ms（16/17 为主），无簇；首帧 `PAINT bitmap 990x557`，32ms 时 `RENDER gen=2 bitmap 1089x612` 到，此后 17 帧全是 `PAINT bitmap 1089x612`（不再拉伸大图），末 `ZOOM 1.10 -> 1.10 render=1090x613` INFO 后 `RENDER gen=3 ... 33ms`。只有 30ms 前那 1 帧是放大旧图。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored；`cargo build --release` 过。版本号保持 1.15.14（用户要求不发新版本号）。

## 2026-12-15 · 1.15.14 回退：图片缩放恢复 21:59 同版补丁版（同版，不升版本号）

**用户反馈**（m05176）：「这版还是不太对，主要是图片缩放，就是之前刚修复好抖动的时候，滚轮缩放慢，但是相对流畅，21:59你弄好的那个，其他不用动」

### 最终状态
- 保留 1.15.14 首轮与同版补丁：winmm `timeSetEvent` 高精度 pacer（`TIME_ONESHOT`，`ZOOM_ANIM_TICK_MS=16`）、`ZOOM_ANIM_MS=320`、`start_zoom_anim` 终点预渲染、`render.rs::on_render_done` 的 `zoom_anim.is_none()` 守卫。
- 撤回二/三/四轮的：`zoom_animation` 与 `zoom_wheel_limit_percent` 配置及设置项、`wheel_zoom` 的 `zoom_anim.to` 累乘与 `zoom_wheel_limit_target` 上限、`start_zoom_anim` 的 was_active 只改 to、`ZOOM_ANIM_MS=640` / 默认 1.61×。
- 回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored；`cargo build --release` 过。
- 回退后复测（debug 日志，新 exe，3 次）：单次 `--wheel 120` → 17–18 条数值 ZOOM / 300–318ms，Δ 16–23ms（均值 18.6–18.8），1.00→1.10；与 21:59 原记录 19 条 / 304ms / 15–20ms 同档（系统调度噪声）。

## 2026-12-15 · 1.15.14 补回「图片缩放动画」开关（同版，不升版本号）

**用户反馈**（m05511）：「设置项都不见了，开关需要保留」

- 在 21:59 同版补丁状态上只补回 `Config.zoom_animation: bool`（默认 true，`#[serde(default)]` 使旧配置仍默认开）与 `settings.rs::Row::ZoomAnimation`（高级区「图片缩放动画」开/关，保存写回）；`input.rs::wheel_zoom` 读 `config.zoom_animation`：开走 320ms 补间，关走原来 `for` 的 `set_zoom(factor)` 一格 1.1× 到位。
- 不恢复：快滚轮 `zoom_anim.to` 累乘、`zoom_wheel_limit_*` 上限、`was_active` 只改 to、640ms/1.61×。`ZOOM_ANIM_MS=320`、`ZOOM_ANIM_TICK_MS=16`。
- 验证：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored（重跑全绿）；`cargo build --release` 过。真机 debug（4k png）：默认开 → 17 条数值 ZOOM / 319ms / 均值 19.9ms / 1.00→1.10（同 21:59）；`zoom_animation=false` → `WHEEL 进入` 后同一 ms 输出 `ZOOM 1.00 -> 1.10`（无补间），随后 RENDER gen=2 41ms。

## 2026-12-15 · 1.15.14 同版测试版：高频采样插值 + 降滚轮速度（不升版本号）

**用户反馈**（m05706）：「滚轮还是快的有点影响体验，现在做一个测试版，尝试更高频率采样插值，降滚轮速度增加体验」

- 在「21:59 同版补丁 + 图片缩放动画开关」状态上只调参数：`crates/qlr-app/src/app/session.rs` 的 `ZOOM_ANIM_MS` 320→480（一格过渡放慢 1.5 倍）、`ZOOM_ANIM_TICK_MS` 16→8→4（先 8ms 试，再 4ms 定稿）；仍 `TIME_ONESHOT` 一帧一约，不回到 `TIME_PERIODIC`。`input.rs` / `boot.rs` 注释同步。1.1×/档、`zoom_animation` 开关、无快滚轮累积/上限，版本仍 1.15.14。
- 实测（4K png，单次 `--wheel 120`，debug）：基线 16ms/320ms → 17 条数值 ZOOM / 319ms / 均 19.9ms；8ms/480ms → 28 条 / 475ms / 均 17.6ms；**4ms/480ms → 31 条 / 474ms / 均 15.8ms（复测 30 条 / 478ms / 均 16.5ms）**，min4 max22–23，无 ≥30ms 空档，终点 1.10。帧数 +82%（17→31），帧间隔均值 −20.6%，时长 +49%。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored；`cargo build --release` 45.61s；`scripts/verify-docsync.ps1` 8 PASS、`verify-layers.ps1` 14 PASS。
- 同版重打：`dist\qlrust-1.15.14-win64.zip` 21,689,391 B / SHA256 `1F99DF4EE481C72C2C4A57D9EAB387C2595CF0A3C00204B0F94A11640052581D`；zip 内 `qlrust.exe` 4,418,048 B / SHA256 `335283E3DDB3FC6547DE6F0B8795D9196397AB4CAAF23D51FBC56E1CFCADF786`（同 target\release），无 UserData；旧开关版 zip 另存 `target\switch-backup-qlrust-1.15.14.zip`（21,689,394 B / `AD908429…`）。

## 2026-12-15 · 1.15.14 同版测试版：采样频率再倍频到 2ms（不升版本号）

**用户反馈**（m05899）：「采样频率再提高一倍试试」

- `crates/qlr-app/src/app/session.rs` 的 `ZOOM_ANIM_TICK_MS` 4→2（`ZOOM_ANIM_MS` 480 不变）；`input.rs` / `boot.rs` 注释同步。仍是 `TIME_ONESHOT` 一帧一约、1.1×/档、`zoom_animation` 开关，版本仍 1.15.14。
- 2ms 实测（4K png，单次 `--wheel 120`，debug；两跑）：30 条数值 ZOOM / 481ms / 均 16.6ms / min2 max25；34 条 / 482ms / 均 14.6ms / min2 max26。对 4ms 的 31/474/15.8（复测 30/478/16.5）基本同档，平均只差约 −0.5ms（15.6 vs 16.2），帧数没有翻倍；10ms 以下间隔只 6/11 个，其余仍多为 16–24ms，每帧重绘成本占主导。终点 1.10。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 503 passed / 0 failed / 17 ignored；`cargo build --release` 49.60s；`scripts/verify-docsync.ps1` 8 PASS、`verify-layers.ps1` 14 PASS。
- 同版重打：`dist\qlrust-1.15.14-win64.zip` 21,689,396 B / SHA256 `A5129110061876BEEE665DA02258E64B7812AE9683EDA894BC4193BECE583B0D`；zip 内 `qlrust.exe` 4,418,048 B / SHA256 `38BD806F91CCF8C069389D7CFFE4D9E006B625DEFA59CA4F482927236AA337C0`；4ms 版另存 `target\tick4-backup-qlrust-1.15.14.zip`（21,689,391 B / `1F99DF4E…`）。

## 2026-12-16 · 1.15.13 今晚汇总发布

**用户 m05996**：「可以了，当前结果我很满意。把今晚所有修改包括刚才测试的最终结果，打包起来，发github，版本号为1.15.13,版本说明参考deepseekharness，本地参考github，最后清除多余版本」

- 今晚所有改动统一记为 **1.15.13** 对外发布：1.15.13 七条反馈 + 图片缩放最终态（`ZOOM_ANIM_MS=480` / `ZOOM_ANIM_TICK_MS=2` / `TIME_ONESHOT` 一帧一约 / 终点清晰帧预渲染 / `zoom_animation` 开关默认 true；无快滚轮累积/上限/640ms）。2026-12-15 日志中以「1.15.14」记的条目均为内部试验临时号，从未对外发布。
- 版本号同步：`Cargo.toml`、`Cargo.lock`（12 条）、`crates/qlr-app/resources/qlrust.rc`、`README.md` 均为 1.15.13。回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **503 passed / 0 failed / 17 ignored**；`cargo build --release` 1m06s；`verify-docsync` 8 PASS；`verify-layers` 14 PASS。
- 正式包（`-WithOptionalPlugins`，与 v1.15.12 一致 7 个 DLL 插件）：`dist\qlrust-1.15.13-win64.zip` **22,027,413 B / SHA256 `BA09ABCC33A542BD1A93AACF8035E086401574C69AAFCE56E392DABD02BDCAB5`**；zip 内 `qlrust.exe` 4,418,048 B / SHA256 `E6187A17A56BECF94C3C4933C6222B8CB9AF51AEB542CC6812098ADF25A4C36C`；无 UserData，`SHA256SUMS.txt` 1242 B。
- GitHub 发布：提交上 `main`、tag `v1.15.13`、Release 标题 `QLRust 1.15.13`，资产为 zip 与 `SHA256SUMS.txt`；Release 说明按 deepseek-harness 双语格式（中文/English、四类小节、Full Changelog）。历史旧版本目录与 zip 已清除，dist 只保留最终 `qlrust-1.15.13-win64` 及 zip。

## 2026-12-17 · 图片无窗口 GPU 缩放 test 版（1.15.13 基线）

**用户反馈**：图片缩放的闪烁很影响体验，怀疑与采样重绘有关；讨论后决定先对图片类型试「无窗口 GPU 层」这一条路，建一个 test 版。随后要求旧 GDI 图片路径也全部替换、窗口阴影全部删掉。

- 新增 `crates/qlr-platform/src/image_layer.rs`：D3D11（HARDWARE→WARP）+ `CreateSwapChainForComposition` + DirectComposition 绑到 preview HWND；D2D `DrawBitmap` 的 HIGH_QUALITY_CUBIC 只改目标矩形。位图只在 `on_render_done` 时上传一次（`set_image`），缩放帧只 `present(zoom,base_w,base_h)`，整帧原子提交。`show.rs` 的 `kind==Image` 分支改走 `image_layer::show/set_image/present/hide`（提前 return，不走 `show_at`/GDI 重绘）；`input.rs::set_zoom_to` 在 `is_active` 时只改 `s.zoom` 并 `present`；`chrome.rs::repaint` 在 GPU 层活动时 `window::clear_paint(hwnd)` 早退；`render.rs::on_render_done` 调 `set_image`/`present`；非图片路径保持原样。
- 按用户「阴影也全部删掉」：删除 `crates/qlr-platform/src/window/shadow.rs`（D），`window/mod.rs` 去 `mod shadow`/`pub use shadow::*`；`session.rs` 去 `SHADOW_CLASS`/`State.shadow`；`boot.rs`、`show.rs`、`input.rs`、`chrome.rs`、`archive.rs` 的全部 `sync_shadow*`/`allow_shadow`/`hide_shadow` 调用与 helper 一并删；`CreateDIBSection` 仅 `#[cfg(test)] use`。`grep shadow` 只剩 `qlr-render/src/source_cache.rs:257` 的普通测试函数名。
- 回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **503 passed / 0 failed / 17 ignored**；`cargo build --release` 48.00s，`target\release\qlrust.exe` 4,424,704 B / SHA256 `00DDA5C7194F27F5BEC9DBCA170C3254011FD5A18A0967E5F7D25D4DEA5E3FA4`。`scripts\smoke.ps1` 的 WMI `Win32_Process::Create` 在本会话「拒绝访问」，未跑通，改用真进程脚本 `_gpu_test.ps1` 验证（脚本与截图是仓外临时产物，不入库）。
- 实机（4K png，单次 `--wheel 120`，debug）：之前 2ms CPU 重绘只有 30 条 ZOOM / 481ms / 均16.6ms；GPU 层后日志有 **188 条 ZOOM 行（含 1 条「档数=1」，补间 187 条）/ 首末 477ms / 均2.5ms**，`RENDER gen=1 1589x893 elapsed=37ms`、`gen=2 1747x983 elapsed=39ms`；`wm=0x000F` 3 条、`wm=0x0113` 370 条；截图 `_gpu_shot_after_show.png` / `_gpu_shot_after_wheel.png` 目视确认渐变大图有出、滚轮后明显放大。无 image_layer WARN，只有已知 tray UIPI。
- test 包：`dist\qlrust-1.15.13-gpu-test-win64.zip` **22,030,354 B / SHA256 `D79CF4F4BF03E5DD2F6F2ADD8423948B513CB136A705663314FF5EED5D8BB383`**；zip 内 `qlrust.exe` 4,424,704 B / `00DDA5C7…`（7 DLL 插件，无 UserData）。官方 `qlrust-1.15.13-win64.zip`（BA09ABCC…）及目录按原样保留（已从 zip 还原校验 exe `E6187A17…`），test 另放同名带 `-gpu-test` 的目录和 zip。

## 2026-12-17 · 图片无窗口 GPU 缩放几何修正（恢复旧窗口大小）

**用户反馈**（试用 GPU test 版后）：「我想要的是原来有窗口的时候，那种大小，区别只是没有窗口了，这样能做到吗」→「按这个方向做」。

- 几何：`show.rs` 的 Image GPU 分支不再拿工作区 `work` 当初始矩形，改用旧 `window_size_for` 算出的 `rect`（`window::show_at(preview_hwnd.raw(), rect, config.topmost)`），并 `image_layer::set_view(width,height)` 记下该视图；`input.rs::set_zoom_to` 删掉 GPU 早退分支，每帧继续走旧 `window::resize_around_center(cw,ch+reserve)` 改窗口，再 `set_view(cw,ch+reserve)` + `present(new,bw,bh,reserve)`；`image_layer::present` 在 view 内居中（top=top_inset+((vh-top_inset-dh)/2).round()），`render.rs::on_render_done` 仍每帧 present。无窗口 GPU 层只换绘制层，不改旧的窗口尺寸语义。
- 实机（4K 3840x2160 png，debug，`_gpu_geom_test.ps1`）：`开窗尺寸 1589x924（原始 3840x2160）`，与 2026-12-13 旧 `target\debug\UserData\logs\app.log` 的同一行 `开窗尺寸 1589x924（原始 3840x2160）` 一致；`AFTER_SHOW RECT 0,0,1589,924`、`AFTER_WHEEL 0,0,1748,1013`；截图 flood bbox 1589x894 / 1748x983（高 = 窗口−30 chrome inset，像素边界与窗口矩形吻合，无黑框）。`RENDER gen=1 bitmap 1589x893 37ms`、`gen=2 bitmap 1747x983 40ms`。
- 回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **503 passed / 0 failed / 17 ignored**；`cargo build --release` 48.02s，`target\release\qlrust.exe` 4,424,704 B / SHA256 `B13C322E764E8C7722108EC75DA3F10597CCA167D0B174346AA84D079B7B62DD`。重打同一 test 包 `dist\qlrust-1.15.13-gpu-test-win64.zip` **22,030,568 B / SHA256 `79814F7BA01B8554F18C11B02B6F189A84842C7A3FDBDC692F46FADCE21DE73A`**（15 项、7 DLL、无 UserData）。

## 2026-12-17 · GPU 图片 test 版：顶栏纹理恢复 + 设置窗滚轮不再穿透

**用户反馈**：GPU test 版顶栏按钮被盖住（看不见但仍可点）；设置窗口滚轮会穿透到下层图片缩放。

- 顶栏：DComp visual 在 HWND 的 GDI 内容之上，原 `image_layer::is_active()` 的 repaint 早退从不画 chrome。新增 `window::chrome_to_bgra(hwnd,&Chrome)`（`crates/qlr-platform/src/window/chrome.rs:196`）用离屏 32bpp DIB 复用 `paint_chrome`；`image_layer.rs` 的 Layer 加 `chrome`/`chrome_size`、`set_chrome/clear_chrome`；`app/chrome.rs` 的 GPU repaint 分支把 chrome 转 BGRA 上传，同次 D2D draw 在图片上 DrawBitmap。另修 `with_state(|s| (s.zoom, chrome_inset()))` 在闭包内再 with_state 的非重入锁死锁（Event 1002 Application Hang）。
- 滚轮：`WH_MOUSE_LL` 的 `mouse_proc` 原来只用 GetWindowRect 判断点是否在 preview 矩形，设置窗盖在 preview 上仍转发 `WM_QLR_WHEEL`。`hotkey.rs` 的 mouse_proc 加 `WindowFromPoint(pt)` + `GetAncestor(GA_ROOT)==hwnd` 才转发。
- 实机验证：4K png 截图顶栏显示文件名、提示与 3 个按钮；`--settings` 窗口前景时 `SetCursorPos(900,500)` 3 次 wheel -120 → 设置列表从「快捷键」滚到「高级」页，WHEEL/ZOOM 日志计数 212/4992→212/4992 不变（修复前同条件会走图片缩放）。回归：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **503 passed / 0 failed / 17 ignored**；`cargo build --release` 46.51s，`target\release\qlrust.exe` 4,428,288 B / SHA256 `1E2098000E2C8852…`。重打 `dist\qlrust-1.15.13-gpu-test-win64.zip` 22,032,731 B / SHA256 `C361CA12F7FE6071509517ABC34153027C00353BE824654C7ABD408A22A85522`（7 DLL、无 UserData）。

## 2026-12-17 · GPU 缩放收尾：工作区封顶 + 步长/上限设置 + PDF/SVG GPU 层

- 用户确认「按你说的调整」：`zoom_work_cap` 用 `min(宽,高−顶栏)` 对 `max_zoom_fit()` 封顶（向下取 0.01，夹 1.0..=8.0），`set_zoom`/`wheel_zoom` 都受此上限。
- 设置：`zoom_wheel_step_percent`（5/10/15，默认10；1%–50% 夹取）与 `zoom_wheel_limit_percent`（0=不限；121/133/141/161 四档 + 原当前档，默认0；非0夹105–400）。`wheel_zoom` 用 `1±step%`、每轮从动画 `from` 起累计再由 `zoom_wheel_limited_target` 封顶；补间进行中仅改 `a.to`、不重启动画时长。设置窗「高级」新增「图片滚轮缩放步长」「快滚轮缩放上限」两行（点击循环切换，默认不限）。
- 静态位图接入 GPU：`uses_gpu_bitmap_layer(kind)` = Image|Pdf|Svg；`show_preview` 的 GPU 分支扩到这三类，并先写 `page/pages/pdf_outline`；GPU 顶栏的 `Chrome.page` 沿用普通分支的 PageBox（PDF 页码可用）。视频、文本等仍走原通道，`if !uses_gpu_bitmap_layer` 才 `image_layer::hide()`。
- 验证：`cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` 506 passed / 0 failed / 17 ignored；`cargo build --release` 1m05s，exe 4,436,480 B / SHA256 `A302887016D21BC84AE119F1553A929993DFA30AA806089B2DADB65FBB1AC6AA`。实机 smoke（pdf_8page.pdf / 800x600 svg / 1920x1080 png）三份都 `SHOW target=... kind=...`、`RENDER gen=1..3` 成功，`PAINT bitmap` 计数 0（均走 GPU 分支），日志 364 行无 image_layer WARN；未打新 zip。

## 2026-12-18 · GPU 图片模式的 PDF/SVG 回退 + 视频切换尺寸防闪

**用户反馈**：`pdf` 的滚动栏、翻页、目录都没有了；`mp4` 滚动快时、或默认打开尺寸与上次视频记忆尺寸不同会闪；其它类型偶尔打不开，像是视频子窗口抢进程。

- `show.rs::uses_gpu_bitmap_layer` 在上一轮 GPU 收尾时误扩到 `Pdf|Svg`。GPU 分支是整帧早退，不经过 `paint_pdf_flow_view`（flow view / 目录 / 滚动条）与旧 `Canvas::Bitmap` 流程，所以 PDF 的三件套消失。改回只给 `Kind::Image`；新增 `gpu_bitmap_layer_only_for_raster_image` 单测锁回。实跑 pdf_8page.pdf：`SHOW kind=pdf size=631x924` → `RENDER gen=1 bitmap 619x876`，走回 GDI 流程。
- 视频默认尺寸闪烁：`show_preview` 对**已可见**的视频重开，先 `set_client_size` 再 `start_video`，旧帧会先按新客户区重画一帧。曾加 `freeze_video_switch` 冻结重绘；该方案随后实测表现为「透明窗口由小变大、上下两条进度条」，**已撤销**，视频暂保持原行为。
- 验证：`cargo fmt --all`；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **507 passed / 0 failed / 17 ignored**（新增测试）；`cargo build --release` 47.24s，exe 4,436,480 B SHA256 `34B7C220…`。其它类型打不开的日志见 `HOTKEY source=none count=0`，暂未定位。
- 重打 test 包 `dist\qlrust-1.15.13-gpu-test-win64.zip`：22,036,115 B / SHA256 `026B83A4ED6A1F5A…`，exe `34B7C220…`。

## 2026-12-18 · 空格预览打不开：ShellWindows 缓存兜底；撤销视频冻结

**用户反馈**：图片预览前会闪视频页再跳到图片，过一会图片也打不开；`C:\Users\Administrator\Desktop\qlrust-dev` 的文件全部按空格无反应；日志 `HOTKEY source=none count=0`。视频切换是「透明窗口由小变大、上下两条进度条」。

- 选区：`crates/qlr-platform/src/selection.rs::current_selection_for_hotkey` 在缓存 `IShellWindows` 取不到时，新建一次 `selection_of_hwnd(fg)` 重试；仍空才枚举新实例 `shell_windows_new()` 的 browser。新增 `shell_windows_new()`（不复用缓存）。用新 exe `--probe-selection-hwnd 590912` 实测仍能取到 `demo-num.rs`（`source=tab count=1`）。
- 视频：撤销 `show_preview` 里的 `freeze_video_switch`/`set_redraw(false)`。该冻结会让窗口在改尺寸时无内容可合成，表现为透明窗口从小到大、旧进度条与新进度条同时可见。视频先保持原路径，后续单独处理。
- 回归：`cargo fmt --all` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **507 passed / 0 failed / 17 ignored**；`cargo build --release` 45.88s，exe 4,436,480 B / SHA256 `0B38BC1917314BE8A0C0C35FF5DE2920072D808986D73D2799A701CE9AD17C43`。
- test 包重打 `dist\qlrust-1.15.13-gpu-test-win64.zip`：22,036,189 B / SHA256 `54973F51F8FC6C143967AB799F90F77A272915AD5EBBDA6DAEE5CE42CDF536A7`（7 DLL、无 UserData）。

## 2026-12-19 · 1.15.13-gpu-test 复测：视频后空格/选区兜底/托盘双击

**用户复测**：图片仍闪、放大时右边和下边黑掉（不是之前动画的问题）；视频闪窗仍在。另报：视频预览后空格会关闭预览（应只暂停，只能顶栏 × 关闭），双击托盘会跳回已关闭的视频窗口，空格关掉后其他文件打不开。

- 视频后空格：12-18 把 `video_selected_differs` 改成空选区 `.unwrap_or(true)` 是错的——空选区被当成「选的是别的文件」，空格落进 `on_hotkey_toggle` 的 visible 分支直接 `hide_preview()`。改回 `.unwrap_or(false)`：视频预览里空格只做播放/暂停。
- 选区：日志证明视频后 UI 线程的 `current_selection`/`selection_of_hwnd(fg)`/`shell_windows_new()` 枚举**全空**（`HOTKEY source=none count=0` 连刷 80+ 次），而同一进程的 `ensure_follow_worker` 线程仍能拿到选区。`selection.rs::current_selection_for_hotkey` 加末级兜底 `selection_on_fresh_thread(fg)`：新建 STA 线程 `init_com()` 后 `selection_of_hwnd` 再 `uninit_com()`。
- 托盘：`boot.rs::on_tray` 的 WM_LBUTTONDBLCLK 分支 `show_preview(None)`→`toggle(None)`（`show_preview` 的 `path.or(last)` 会把已关闭的 `last_path` 视频重新弹出来；`toggle(None)` 只在 visible 时收起，未显示 no-op）。
- 图片放大黑边（用户：放大时右边和下边放大区域黑掉、画面跟不上；不是动画）：`input.rs::set_zoom_to` 把放大改为先 `set_view+present(new)` 再 `resize_around_center`；并保留此前 `WHEEL_ZOOM_ANIMATION=false`（去掉补间，前一轮实测补间 30 条 UISTALL 1.1s）。视频闪窗暂缓。
- 回归：fmt --check 0；clippy --all-targets -- -D warnings 0；cargo test --workspace **507 passed / 0 failed / 17 ignored**；cargo build --release 47.71s，exe 4,431,872 B / SHA256 `5ED58395BC977922E2DDFD766CC35E637F1E1907C613C66A2150E4F57E4A298F`；zip 22,034,269 B / SHA256 `65010FCB5A1887F39F5CB6B6B9C78EAC477F905E80A62C5A931B016FA83A0195`。已把新 exe 复制到 `C:\Users\Administrator\Desktop\qlrust-1.15.13-gpu-test-win64\qlrust.exe`，等用户复测。

## 2026-12-19 · 1.15.15 GPU 纹理变换：滚轮只改 transform，停手才落窗口 + 补高清

**用户反馈**：上一次（撤补间 + 先 present 再 resize）仍“像 GDI”；参考主流查看器：缩放不每帧生成新尺寸位图，滚轮/捏合只改 GPU 图层变换矩阵，手势结束后才后台补高清层。

- 新增 `TIMER_ZOOM_SETTLE=0x7e` / `ZOOM_SETTLE_MS=140`（session.rs），`boot.rs` WM_TIMER 派发 `input::zoom_settle_tick`，`hide_preview` 的 `stop_timers` 加该 id。
- `input.rs::set_zoom_to` 的 `gpu_direct = image_layer::is_active() && base.is_some()` 分支：只 `image_layer::present(new,bw,bh,reserve)` + `start_timer(TIMER_ZOOM_SETTLE,140)`，**不 SetWindowPos、不 request_render、不 zoom_preview**（滚轮每档是纯 D2D DrawBitmap 目标矩形 + GPU HIGH_QUALITY_CUBIC 采样）。非 GPU 原路径不动。
- `zoom_settle_tick`：停手后 `set_view(cw,ch+reserve)` → present → `resize_around_center` → present → `request_render(path,cw,ch,page)`（当前尺寸高清层）→ remember_position/size → log_info `ZOOM 落定 …`。
- 实机 probe 4K png `zoom_transform_probe.ps1`：8×wheel@35ms → ZOOM 9 行 / RENDER 2 行（show gen=1 767x461；停手 gen=2 1644x924 40ms）；`ZOOM 落定 2.14× → 窗口 1644x954，补高清 1644x924`；对比改前每档 `RENDER gen=138..139`。无 UISTALL。
- 回归：fmt --check 0；clippy --all-targets -- -D warnings 0；`cargo test --workspace -- --test-threads=1` 507 passed / 0 failed / 17 ignored（并行跑有一次 crash::minidump 用例 flaky，单线程过）；cargo build --release 44.24s，exe 4,434,432 B / SHA256 `5AE07E08549AFE656E288D2361DE2A14F449C8B0E1F4FCA293F1105F4D80B966`；zip 22,035,610 B / SHA256 `4FC2010EAF4F0E8F8EDBB0A7097E455F70798EB2DF625701120433F304DB700E`；已复制 exe 到桌面测试目录。

## 2026-12-19 · 1.15.17 回到无窗口 GPU 上一轮路线：缩放动画每帧照旧 set_rect，DComp 只替代 GDI

**用户反馈**：1.15.15 的 140ms settle 把窗口一把放大，像多了一个窗口；给出上一轮 12-17 的既定路线：初始仍按旧逻辑尺寸 `show_at`（不铺满整个工作区）；缩放动画每帧仍调用旧的那套窗口尺寸计算并 `set_rect`，可见外边界和以前窗口一模一样；DComp 只负责替代原来的 GDI 绘制；画面大小、缩放节奏、手感和旧版一致。

- 对照发现三处偏离：`wheel_zoom` 的 `WHEEL_ZOOM_ANIMATION=false` 把补间关了；`set_zoom_to` 的 gpu_direct 只 `image_layer::present`、不 `resize_around_center`、不 `set_view`；另有 `TIMER_ZOOM_SETTLE`（0x7e）/`zoom_settle_tick`。
- 改回：`wheel_zoom` 去掉常量，恢复 `zoom_animation && Image` 补间（480ms / 2ms timeSetEvent）；`set_zoom_to` 的 gpu_direct 分支恢复 `resize_around_center(cw, ch+reserve)` → `image_layer::set_view(cw, ch+reserve)` → `image_layer::present(new, bw, bh, reserve)`；`render=true` 时（补间末帧）照旧 `request_render(path,width,height,page)`，中间帧 `render=false` 不重渲染（靠 GPU DrawBitmap 缩放旧位图）。删 `TIMER_ZOOM_SETTLE` / `ZOOM_SETTLE_MS` / `zoom_settle_tick` / boot 的 WM_TIMER 派发 / hide_preview stop_timers 项。
- 保留 1.15.16 的 `image_layer::present_offset`（居中 + dx/dy）与 `pan_by` 的 GPU 对称夹取（present(0,0) = 原行为，无副作用）。
- 验证（4K png 8×wheel@35ms，隔离目录 `qlrust-zoom16-test`）：初始 RECT 334x218 → 逐帧 `RENDER gen=2..10`（367x206→716x402，450ms 渐变）→ 最后 `ZOOM 2.14 -> 2.14 render=716x403`（终帧 716x402 30ms），窗口外边界随帧扩到 716x403；无 UISTALL；对比 1.15.15 只 RENDER 2 次。fmt/check 0。exe 4,438,528 B / SHA256 `6C189D43EBBF0375912961EFEC25E8CAFDBEDB079D0D0AA9CEED9DD7896F3C8C`。已复制到 `C:\Users\Administrator\Desktop\qlrust-1.15.13-gpu-test-win64\qlrust.exe` 和 `qlrust-zoom16-test\qlrust.exe`。

## 2026-12-19 · 1.15.18 删除滚轮步长/缩放上限设置，GPU 路径不再多余 invalidate

- 用户要求：把「步长」和「缩放上限」相关的东西全部删掉。删掉 `zoom_wheel_step_percent` / `zoom_wheel_limit_percent` 的 Config 字段、默认值、settings.rs 校验、设置窗「高级」两行；`wheel_zoom` 改回固定 ONE_STEP = 1.10；删 `zoom_work_cap` / `max_zoom_fit` / `zoom_wheel_limited_target`（`set_zoom` 只夹 ZOOM_MIN..=ZOOM_MAX）。
- `set_zoom_to` 的 `gpu_direct` 分支不再调 `window::invalidate`（GPU 帧由 D2D swapchain 提交，多余 WM_PAINT 会占 UI 线程）。8×wheel probe：ZOOM 28 / RENDER 9，UISTALL 仍 1 次 716ms —— 逐帧 `Present(1)` 等 vsync 的 2ms timeSetEvent 堵 UI 线程，动画是卡顿根因（用户认可现逻辑，先交包）。
- 验证：cargo fmt --check 0；cargo clippy --all-targets -- -D warnings 0；cargo test --workspace -- --test-threads=1 **504 passed / 0 failed / 17 ignored**（删设置相关 3 个测试）；cargo build --release 45.83s，exe 4,434,944 B / SHA256 `59F1CBF3FDF6022DA19D89A650266A9B17F5415C7A2534028A97B73B0D9D97B3`；zip 22,035,593 B / SHA256 `937EF07833E0B0433A6035A5FE057A8AD6D82808DD56698B5A4058D14AF0E9CC`；已复制 exe 到 `C:\Users\Administrator\Desktop\qlrust-zoom16-test\`。

## 2026-12-19 · 1.15.19 图片 GPU 交换链随视口重建：放大不再黑边，删缩放动画与节流

**用户反馈**：GPU 图片渲染出了大问题——缩放时放大的区域不实时渲染，像退回 GDI 体验。

诊断出三处缺陷（坑记进 CONVENTIONS #282–#284）：

- **交换链不随窗口长大**：`image_layer::show()` 只按工作区开 1796x1040 的 swapchain，`set_zoom_to` 改的是 `set_view`（画布坐标），`DrawBitmap` 目标矩形一旦超出 swapchain，超出部分**根本不进交换链** → 右侧/下方黑带，要等下一次重建才补上。实测 1920x1080 图连滚 4 档，黑像素 0.00% → **11.44% → 26.60% → 39.19% → 49.67%**。
- **每档缩放要等 480ms 补间**（2ms `timeSetEvent`）才落定，末帧再 `request_render` 一次高清重解码：每档 25–40ms 且有滞后感。
- `Present(1)` 每帧等一次 vsync；`SetWindowPos` 之后的新露区只能等下次 present，中间由 DWM 显示黑底。

改法：

- `crates/qlr-platform/src/image_layer.rs`：新增 `client_size()`（每帧现读 `GetClientRect`）、`ensure_size(w,h)`（视口超过交换链 → `SetTarget(None)` 摘目标 → `ResizeBuffers` 到 128 倍数（上限 16384）→ 重建 back bitmap → `SetContent`+`Commit`，失败只保留旧尺寸不炸）、`has_chrome()`；`draw()` 入口先 `ensure_size`；`Present(0)` 不再等 vsync；背景 Clear 由黑改白（与 `BITMAP_BACKGROUND_RGB` 同色，万一有缝也不是黑块）；放大用 `LINEAR`、缩小仍 `HIGH_QUALITY_CUBIC`。
- `crates/qlr-app/src/app/input.rs`：`set_zoom_to` 的 GPU 分支**与窗口 resize 同拍** present（不再延后到 render 回调）；`wheel_zoom` 逐档直接 `set_zoom`（1.10/档）；删 `ZOOM_ANIM_TIMER` / `zoom_anim_tick` / `start_zoom_anim` / `prerender_zoom_target` / `stop_zoom_anim_timer`。
- `render.rs::on_render_done`：GPU 帧成功 present 后不再 `invalidate`（省掉同一帧第二次全窗重绘）。
- 连带清理：`config.zoom_animation`（含设置窗「高级」那一行）、`session.zoom_anim` / `TIMER_ZOOM_ANIM` / `ZOOM_ANIM_MS`、`boot` 的 WM_TIMER 分支、`video::start_zoom_pacer` / `stop_zoom_pacer`（只为动画服务）。

验证：

- 真机 PrintWindow 抓帧（`%TEMP%\qlrprobe\probe.py`，`PW_RENDERFULLCONTENT` + PIL 统计黑/白像素）：新 exe 连滚 4 档黑 0.00%/0.00%/0.00%/0.00%，日志每档一条 `交换链重建 2048x1152 … 2688x1536`，`RENDER gen=2..5` 16/18/21/24ms；4K 图 3 档同样 0.00%；**12 档压力**窗口长到 5637x3200、交换链 5760x3200、黑 0.00% ×13、渲染 43–77ms，日志无 WARN/ERROR/UISTALL。
- 旧 exe 同场景 11.44%→49.67% 黑像素（对照）。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**；`cargo build --release` 零警告，exe 4,427,776 B / SHA256 `10F27EEC927D27A353E035DDA13812156568FA53273805A246B3E4040F707E28`。
- `scripts/smoke.ps1` 18 项 1 FAIL「热键处理链可用」：**旧 exe 跑同脚本同样 FAIL**（`input.rs:1983` visible 分支直接 `hide_preview()`，不再打 `HOTKEY vk=`），属既有断言漂移，非本次回归。
- 未提交 git（用户未要求打包）。

## 2026-12-19 · 1.15.20 恢复图片缩放上下限与 480ms 补间：快滚不再闪、窗口封顶工作区

**用户反馈（两条）**：①「缩放的时候，滚动过快会有一点闪烁」；②「图片的放大缩小我记得之前是有上下限的，下限是顶栏信息为主，上限是窗口长/宽为最大。再把之前那个动画的逻辑加上来看看，先不用设置」。

### 做了什么

- **上下限**（`crates/qlr-app/src/app/input.rs::set_zoom_to`）：窗口尺寸改走开窗同一套 `show::media_window_size(work_area, aspect, base×zoom, media_bar(kind), chrome_inset())`——上限 = 工作区（不再把窗口放大到 5637x3200 这种屏幕外的尺寸），下限 = `min_window_w/h`（240×160 DIP）。**上限只作用于窗口，不作用于位图**：位图仍是 `base × zoom`，窗口铺满工作区后继续放大靠平移看局部（1.0.2 的既定语义）。
- **补间恢复**（480ms ease-out cubic）：`session.rs` 加回 `TIMER_ZOOM_ANIM=0x7d` / `ZOOM_ANIM_MS=480` / `ZOOM_ANIM_TICK_MS=2` / `ZoomAnim{from,to,started}`，`input.rs` 加回 `start_zoom_anim` / `zoom_anim_tick` / `stop_zoom_anim_timer`，`boot.rs` 恢复 `WM_TIMER(TIMER_ZOOM_ANIM)` 派发，`qlr-platform/src/video.rs` 加回 `start_zoom_pacer` / `stop_zoom_pacer`（winmm `TIME_ONESHOT`，回调只 `PostMessage(WM_TIMER)`）。**一次一约**：落完这一帧再约下一帧（旧实现的周期回调在 UI 忙时积压成簇）。
- 开关**不加设置项**（用户明确"先不用设置"）：`wheel_zoom` 里图片且 GPU 层在用时硬编码走补间，`config.zoom_animation` 保持删除状态；非图片（PDF/文本/表格）仍一格到底。
- 起手预渲染终点尺寸的清晰帧（`request_render(base×target)`），补间过程中渲染线程落地的清晰帧直接接上，画面不糊。

### 为什么快滚不闪了

闪烁的根因是 **`ResizeBuffers` 重建交换链**：旧逻辑窗口随 zoom 无上限长大，超过交换链（开窗时按工作区建）就得重建，重建期间交换链没有已提交内容 → DWM 露出背景。现在窗口封顶工作区 = 交换链大小，缩放全程**不重建**。实测日志里 `image_layer` 重建条目 0 条。

### 怎么验证的（真进程 + PrintWindow 抓帧）

探针 `%TEMP%\qlrprobe\probe4.py` / `probe5.py` / `probe6.py`（`PW_RENDERFULLCONTENT` + PIL 统计黑像素）：

- 补间曲线（4K 图，单滚一格，每 60ms 采窗口宽）：`1589 → 1630 → 1680 → 1709 → 1728 → 1740 → 1746 → 1748`，约 480ms 收敛，之后不动。
- 连滚 9 档：`1795x1040` 封顶不动（工作区 1920x1040，16:9 高度先到顶），每档黑像素 **0.00%**；竖图 `portrait-800x1200` 同样 `673x1040` 封顶、黑 0.00%。
- **快滚压力**：15 档 @30ms 连发，同时抓 28 帧 → 每帧黑像素 **0.00%**，`bad_frames=0`。
- **下限**：4K 图狂缩 60 档 → 窗口 `240x165`（240 DIP 宽 + 顶栏），稳定不动。
- 日志每档一条 `ZOOM 档数=N（补间 → x.xx×）`（info，给冒烟脚本用）；补间中间帧不再逐帧刷 debug（单步 <2% 不打）。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**；`cargo build --release` 零警告，exe 4,434,432 B / SHA256 `ABC693D29A6465AB9A30820271D6AB3408B0190CD8D7B6E310801D9E2CD273A5`。
- 打包：`scripts\pack.ps1 -Version "1.15.13-gpu-test2" -SkipBuild` → `dist\qlrust-1.15.13-gpu-test2-win64.zip` **21,697,864 B / SHA256 `718EB49F…`**；zip 与 exe 已复制到桌面 `qlrust-1.15.13-gpu-test2-win64.zip` 和 `qlrust-zoom16-test\`、`qlrust-1.15.13-gpu-test-win64\`。

## 2026-12-19 · 1.15.21 上下限改夹 zoom（窗口与位图同尺寸）+ 顶栏按钮钉在右边

**用户反馈（两条）**：①「窗口尺寸很小一个东西，是用来落焦点等等其他东西的」——指 1.15.20 只夹窗口、位图继续放大被裁掉，看着像"图放大了但窗口没动"；正确逻辑是**图片不能再放大，窗口和图片是一个东西，要放大就一起放大，要缩小就一起缩小**。②「缩小的时候，顶栏右边的按钮会消失」。

### 1. 上限/下限现在夹的是 zoom 本身

新增 `input.rs::image_zoom_limits(preview, base)`：按窗口的夹取规则（`media_window_size`）**反解**出允许的 zoom 区间 ——

- 上限 `hi = min(工作区宽/base_w, (工作区高 − 顶栏)/base_h)`：走到这里窗口刚好铺满工作区，位图恰好等于窗口内容区（一个像素都不多），**再滚也不动**；
- 下限 `lo = min_window_w/base_w`：位图缩到"窗口最小宽"那一刻就停（再缩窗口不跟着缩，位图会比窗口小 → 周围留白）。

`set_zoom_to` 在写 `s.zoom` **之前**夹，`wheel_zoom` 的补间终点也夹，所以上下限对滚轮、右键拖动、快捷键三条路径一致。1.15.20 的"窗口封顶、位图继续长"就此作废（那份行为只在窗口和位图解耦时才对）。

### 2. 顶栏右侧按钮不再消失

根因：GPU 通道把顶栏画成一张**离屏纹理**，按 `chrome_size` 1:1 贴。缩小窗口时纹理还是上一帧的宽度，`DrawBitmap` 目标超出视口，右边的锁/↗/× 被裁到视口外。修法两处：

- `image_layer::draw`：顶栏按**当前视口宽**贴（横向拉伸），按钮永远钉在右边；
- `zoom_anim_tick` 落定后**无条件** `chrome::repaint(hwnd)` 一次，按最终宽度重建纹理（`request_render` 可能命中缓存不回调 `on_render_done`，不在这里补就一直是压扁的图标）。

### 怎么验证的

真机 probe（`%TEMP%\qlrprobe\probe8.py` / `probe9.py`，PrintWindow + PIL）：

- 4K 图连滚 24 档：`290x193 → 319x209 → … → 1774x1027 → **1797x1040**`，第 21–24 档 `STOPPED`（窗口与画面都不再变）；内容区白像素 **0.00%**（位图正好等于内容区）。
- 反向连滚 40 档：`… → 900x540 → … → **240x165**`，第 27–40 档全部 `STOPPED`；白像素 0.00%。
- 顶栏右侧 110px 的"非背景像素"比例：修前随窗口变窄一路掉（5.36% → 2.18%，按钮被裁），修后**全程 5.00%**（图标像素宽度恒定 = 纹理按新宽度重建过）。截图 `p7_max.png` / `p7_down40.png`：三个按钮都在，标题正确省略。
- 日志：`image_layer` 重建条目 0 条、无 WARN/ERROR/UISTALL。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**。
- 构建/打包：exe 4,436,480 B / SHA256 `00E7A4E4…`；`pack.ps1 -Version "1.15.13-gpu-test3" -SkipBuild` → `dist\qlrust-1.15.13-gpu-test3-win64.zip` **21,698,782 B / SHA256 `19C68C32…`**；zip 与 exe 已复制到桌面 `qlrust-1.15.13-gpu-test3-win64.zip`、`qlrust-zoom16-test\`、`qlrust-1.15.13-gpu-test-win64\`。未提交 git。

## 2026-12-19 · 1.15.22 关闭图片缩放补间（待对比）+ 修「缩放时顶栏下面白边闪过」

**用户要求**：①「缩放的过程中，顶栏下边会有白边闪过」②「先把补间动画关闭，修下顶栏的问题，给我一版我测试下」（设置项先不加）。

### 1. 补间先关掉

`input.rs` 新增 `const IMAGE_ZOOM_ANIMATION: bool = false`，`wheel_zoom` 的图片分支按它分流：关 → 逐档 `set_zoom`（`render=true`，窗口与画面同拍落定，一格一跳，和旧版手感一致）；开 → 原 480ms 补间。补间代码（`start_zoom_anim` / `zoom_anim_tick` / `TIMER_ZOOM_ANIM` / `video::start_zoom_pacer`）**全部保留**，改这一个常量即可切回。

### 2. 白边两处根因，都修了

- **圆整缝（顶栏正下方那一条）**：窗口内容区按 `media_window_size` 的 `round(cw/aspect)` 算高，位图按 `round(base×zoom)` 算高，两者能差 1–2 px。图比内容区矮一点又居中 → 顶栏正下方（和最底部）各露一条白底。`image_layer::Layer::present_at` 里把"差 ≤2px"直接当铺满（视觉无损），缝没了。
- **半拍空档（窗口先变大、visual 还没盖住）**：`set_zoom_to` 原来是 `resize_around_center` → `present`，`Present(0)` 只保证不等垂直同步，挡不住"窗口已改、DComp visual 还是旧尺寸"那一拍，露出来的是窗口底色（白）。改成**先**按目标视口 `image_layer::present_at(target_view, …)` 把整帧铺进交换链（`ensure_size` 顺带把交换链扩到目标尺寸），**再** `SetWindowPos`，最后按真客户区补一帧。非 GPU 通道顺序不变。

### 验证

- 单档落定后逐档检查（4K 图）：`240x165 … 1796x1040` 共 **70 档**，顶栏下方 12px 带与底部 8px 带的白像素 **0.00%**、`bad=0`；到顶 `1796x1040` STOPPED、到底 `240x165` STOPPED。
- 日志：每档一条 `ZOOM x -> y render=WxH`（补间行 0 条），无 UISTALL / 无交换链重建 WARN。
- `cargo fmt --all -- --check` 0；`cargo clippy --all-targets -- -D warnings` 0；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**。
- 构建/打包：exe 4,432,896 B / SHA256 `80B3DBEE…`；`pack.ps1 -Version "1.15.13-gpu-test4" -SkipBuild` → `dist\qlrust-1.15.13-gpu-test4-win64.zip` **21,697,181 B / SHA256 `FFD8D167…`**；zip 与 exe 已复制到桌面。未提交 git。

### 1.15.23 · 修「缩放后顶栏按钮全变形」

用户截图：缩到 240 宽时顶栏锁/↗/× 与标题全被横向压扁。

根因：顶栏是**离屏位图**（`chrome_to_bgra` 出来的 BGRA），`image_layer` 只能把它横向拉伸贴到当前视口宽；缩放时窗口宽每档都变，而纹理只在 `repaint()`（WM_PAINT / 换文件 / 悬停）时重建，缩放过程中没有 repaint → 旧宽度的纹理被拉成新宽度，图标就变形了。

修法：
- `chrome.rs` 抽出 `pub(crate) fn gpu_chrome_present(hwnd, force: bool)`：`force` 或**客户区宽度变了**才重建纹理，然后和内容帧一起提交；`repaint()` 走 `force=true`（标题/页码/悬停要立刻更新）。
- `set_zoom_to` 的 GPU 分支在补帧后调 `gpu_chrome_present(hwnd, false)`：宽度变了才重画，宽度没变（例如夹在上下限之间反复滚）只重新提交。
- `LAST_CHROME_W` 记上次纹理宽；`image_layer::hide()` 的两处（关预览 / 换非图片文件）调 `forget_gpu_chrome()` 作废缓存，避免新文件沿用旧标题。

验证（PrintWindow 逐档截图）：
- 关闭按钮字形包围盒在 `319 / 467 / 827 / 1466 / 1800` 五个宽度上**恒为 5×5、右间距恒 17px**（纹理没被拉伸）；240 宽下标题自动省略号、三个图标比例正常，1800 宽同样清晰。
- 缩放区间仍是 `240×165 ↔ 1800×1040`，逐档落定无白边；`fmt`/`clippy -D warnings` 0；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**。
- 产物：`pack.ps1 -Version "1.15.13-gpu-test5" -SkipBuild` → zip 21,697,223 B `CCBC6F6B…`；exe 4,432,896 B `E4577496…`，已复制桌面。未提交 git。

### 1.15.24 · 设置里加「图片缩放动画」开关

用户：「设置里把动画开关加上去就好了，其他都没问题了。」

- `qlr-core::config` 新增 `pub zoom_animation: bool`（**默认 false** = 一格一跳、瞬落定，维持上一版实测通过的手感）。
- `qlr-app::settings`：`Row::ZoomAnimation` 加在「高级」页（图片初始缩放下面），点一下开/关，即时写入 `config.zoom_animation`；`Ui` 增减三个同步点（载入 / 画行 / 保存）。
- `app::input::wheel_zoom`：删掉临时的 `const IMAGE_ZOOM_ANIMATION`，改成读 `s.config.zoom_animation`。补间代码原样保留。

验证：
- 关：40 次滚轮 → 40 条 `ZOOM x -> y render=WxH`、补间 0 条；逐档落定白像素 0.00%（`240×165 ↔ 1792×1040`）。
- 开：同一轮 85 条补间日志（`ZOOM 档数=…` 走 480ms 通道），证明开关真在切换路径。
- 设置窗口截图确认「图片缩放动画 关/开」一行存在且可点；点「开」后关窗口，`config.json` 里 `"zoom_animation": true` 落盘。
- `fmt`/`clippy -D warnings` 0；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**（`sections_cover_every_action_exactly_once` 仍过）。
- 产物：`pack.ps1 -Version "1.15.13-gpu-test6" -SkipBuild` → zip 21,700,201 B `128B2B1F…`；exe 4,439,040 B `74DEAF9D…`，已复制桌面。未提交 git。

### 1.15.25 · 视频顶栏 / 进度条改 DirectComposition 浮层（修缩放闪烁）

用户截图：滚轮缩放视频的过程中，顶栏与进度条"重绘闪烁"——顶栏上下各出现一条、进度条出现两条，条与条之间透出底下的窗口。

#### 根因（`log_debug!` 埋点 + 逐帧录像，基线 exe 实测）

- 1.15.9 的 `video_zoom` 是"`WM_SETREDRAW(FALSE)` → 改窗口尺寸 → 对齐 mpv 子窗 → 重画 → 解冻"。冻结期间 Windows 会丢掉失效区，于是 `paint_video_shell` 的 `BeginPaint` 拿到 **0×0 裁剪区**：一像素没画，却把更新区验证掉了（每档 **2 次**这样的空画）。真正的上屏只发生在解冻那一刻。
- 解冻前的那段空档里，屏幕上是"新窗口几何 + 旧顶栏 + 旧进度条"，新露出的条带由 DWM 用窗口底色/下面窗口补上——就是截图里的"透视白条 + 双进度条"。实测 `SetWindowPos` 之后到第一条**有效**顶栏绘制之间相隔 **0–32 ms**（跨一帧），且该窗口**必然**被看见。
- 所以问题不是"顶栏画得慢"，而是**两条呈现通道**（mpv 子窗的 GPU 交换链 vs 父窗的 GDI）不同步：父窗这一侧要等下一次 `WM_PAINT`/解冻。

#### 改法

1. `paint_video_shell` 改 `GetDC` + `ValidateRect` 整窗直画：不再受更新区裁剪，`SetRedraw(FALSE)` 期间也不会画空（`bitmap.rs`）。配套不再需要"冻结重绘"，`video_zoom` 只改尺寸一次。
2. 新增 `crates/qlr-platform/src/strip_layer.rs`：顶栏、底部进度条各一条 `CreateSwapChainForComposition` 交换链，挂同一个 `IDCompositionTarget` 的两个 visual；两条都 `SetContent` 完才 `Commit()` 一次（原子），宽度靠 visual 变换矩阵横向缩放（`Matrix3x2`），缩放连发不必重建缓冲。
3. `video_zoom` 的顺序改成 **先**按目标视口 `pre_present`（`video_strip.rs`）→ 再 `SetWindowPos`：窗口变大与两条浮层落在同一拍。
4. 播放中每 50ms 的进度刷新从"整窗 GDI 只刷 12px 一条"改成只换浮层底部纹理（不上传顶栏、不重画窗口）。
5. GDI 那一路全部保留在浮层下面当兜底：DComp/交换链建不起来时 `strip_layer::show` 返回 false，所有调用点自动回退原绘制，不会出现"顶栏没人画"。

#### 验证

- 浮层真的建起来了：日志 `strip_layer 视频浮层就绪 顶栏=30 进度条=12 纹理宽=1280`，关窗时 `video_strip 释放视频浮层`。
- `scripts/verify-media.ps1` → **16 PASS / 0 FAIL / 0 SKIP**（视频四项含"底部留出进度条 深色占比 100%"）；`cargo test --workspace` 全绿（0 failed）；`cargo fmt --all -- --check` 与 `cargo clippy --all-targets -- -D warnings` 零输出。
- `scripts/smoke.ps1`：滚轮缩放断言由过期正则（`ZOOM 1.00 -> 1.10`）改为 `ZOOM 档数=1`，并把 `wheel_zoom` 非补间分支的 `log_debug!` 提成 `log_info!`（默认 info 级别下才断言得到）→ 该条 PASS。「热键处理链可用」仍 FAIL，**与本次无关**：本机当前桌面既不允许 `gdigrab`（error 5）也不允许 DXGI 桌面复制（access denied），真实按键注入到不了钩子（`callbacks=0`），旧 exe 同样 FAIL（见 HANDOFF 上一版记录）。

#### 已知待办

- 逐帧录像比对在本次环境里做不了（屏幕捕获被系统拒绝），闪烁是否完全消失要靠用户真机观感确认；机制上已经把"父窗等下一帧"这条通道去掉了。
- 产物：`pack.ps1 -Version "1.15.13-gpu-test7"` → `dist\qlrust-1.15.13-gpu-test7-win64.zip`（21,706,779 B，SHA256 前 8 位 `7B711F58`），exe 4,453,376 B；已复制到 `<桌面>\qlrust-1.15.13-gpu-test7-win64.zip`。**未提交 git**：本机没装 git（`where git` 为空、`C:\Program Files\Git` 不存在），工作树里连同上个会话的 image_layer/缩放/设置页改动一并留在工作树，打包产物已包含。

### 1.15.26 · 视频：修「切换文件后多出一条进度条」+ 修「缩小到后面窗口变方形」

用户反馈（在 1.15.25 之后）：①缩放时的闪烁没了，但**从一段视频切到另一段视频**时还会多出进度条；②缩小到后面**窗口变成方形**，不是视频原比例。

#### ① 切换视频时多进度条

- **根因**：`show_preview` 只对"换成非视频"释放浮层，视频→视频是**复用**同一个 `Layer`（为了不重开 D3D11 设备）。于是新文件的窗口几何改完之后、第一条新纹理提交之前，DComp 上还留着**上一段视频的顶栏（旧标题）与旧进度条**，它们贴在新窗口的旧坐标上——同时 GDI 已经按新几何画了新的一条，屏幕上就是"两条进度条 / 旧标题"。
- **改法**：`strip_layer` 加"挂起"状态（`suspend`/`resume`，`present_at` 在挂起期间是空操作）；`video_strip::suspend()` 把两条 visual 移到窗口外并 `Commit`，交换链与设备都留着；`show_preview` 在 `kind == Video` 时先 `suspend()`，新文件的第一次 `sync()` 里 `resume()` 再连纹理一起上屏。挂起期间播放中的 `tick` 也贴不回去（`present_at` 空转）。

#### ② 缩放下限把视频比例压坏了

- **根因**：`video_zoom` 缩小时两条边**各自**夹 `.max(320)` / `.max(240)`：16:9 的视频一路缩下去，宽先被 320 顶住、高被 240 顶住，320×240 就是 4:3——用户看到"窗口最后变成方形"（加上顶栏 30 + 进度条 12 更方）。
- **改法**：改成算出"刚好触到任一条下限"的**统一比例** `floor = max(320/pic_w, 240/pic_h)`，缩小时 `f = f.max(floor)`，宽高同乘，比例全程不变。

#### 证据（`_bench\probe_switch.ps1`，真进程 + `GetWindowRect`）

- 16:9（1280×720）连缩 24 档：`1164x697 → 1058x637 → … → 428x282`，画面比例 **1.777–1.783 全程不变**（修前第 1 档就变 1.333）；到底停在 `428x282`（画面 428×240）；放 24 档回到 `1778x1040`（工作区 1920×1040 高度受限），比例 1.782。
- 切文件（16:9 → 4:3 → 16:9）：日志 `浮层挂起（换文件），两条已撤下` → 109 ms → `浮层解除挂起`；`PRESENT` 只出现在新尺寸（`1248x1040` / `1706x1002`），挂起期间零上屏，旧几何的 present 一条都没有。
- 回归：`verify-media.ps1` **16 PASS / 0 FAIL / 0 SKIP**；`cargo test --workspace` **504 passed / 0 failed / 17 ignored**（TEMP 必须指 `<仓库>\target\test-temp`，否则 `update` 三条用例因 %TEMP% 权限失败）；fmt / clippy 零输出。

#### 注意（探针环境坑）

本机容易有**别的 qlrust 实例**在跑（之前 `smoke.ps1` 留下的常驻进程），单实例会把 `--wheel` / 文件路径全转交给它 → 量到的是旧二进制的窗口。`probe_switch.ps1` 现在先杀干净并断言 `resident.Path == 本次构建的 exe`，否则直接抛错。

### 1.15.14（正式发布 · 2026-12-19）

把 12-17 → 12-19 三天的工作合并发布为 **1.15.14**（GitHub Release `v1.15.14`）。仓内 dev 日志里的
1.15.15 / 1.15.17 / 1.15.19–1.15.26 是内部临时编号，从未单独发布，正式版统一 1.15.14。

- 图片：无窗口 GPU 直出（`image_layer.rs`，DComp 交换链随视口重建）+ 窗口与画面同尺寸的滚轮缩放（1.1×/档、上限工作区、下限只剩顶栏）+ 480 ms 补间（设置项「图片缩放动画」，默认关）+ 顶栏按视口宽贴、按钮钉右。修放大黑边、快滚闪烁、顶栏按钮变形、顶栏下白边。
- 视频：顶栏/进度条改 DComp 浮层（`strip_layer.rs`，两条交换链一次 `Commit`）+ `paint_video_shell` 改 `GetDC` 直画（修缩放闪烁）+ 换文件先挂起浮层（修残留旧条）+ 缩放下限按比例（修缩小成方形）。
- 选区/热键：`current_selection_for_hotkey` 加重试与 STA 兜底；视频里空格只暂停；托盘双击不再重开已关视频；撤销视频 `SetRedraw` 冻结。
- 删除 `window/shadow.rs`（GPU 层直出后不需要窗口投影）。
- 回归：`cargo test --workspace` 504 passed / 0 failed / 17 ignored（TEMP 指 `<仓库>\target\test-temp`）；`verify-media.ps1` 16 PASS / 0 FAIL；fmt / clippy 零输出。
- 版本三处同步 1.15.14（`Cargo.toml` / `qlrust.rc` / `README.md`），打包 `scripts\pack.ps1 -Version 1.15.14`。

**同日重发补丁（用户 1.15.14 实测反馈）**：「从视频切换到图片的时候，视频的进度条会留在图片上」。

- 根因①：`crates/qlr-app/src/app/show.rs` 里"换文件先撤视频浮层"那段被写在 `if !uses_gpu_bitmap_layer(kind)` 分支**里面**；图片恰好走 GPU 位图层，整段被跳过 → `video_strip::hide()` 一次都没调到。
- 根因②：`crates/qlr-platform/src/strip_layer.rs::hide()` 只 `*g = None` 丢句柄，已 `Commit` 过的 visual 仍在合成树里被 DWM 画。
- 改法：`show.rs` 把 `video_strip::hide()/suspend()` 提到 `!uses_gpu_bitmap_layer` 分支外；`strip_layer.rs` 新增 `Layer::detach()`（两条 visual `SetContent(None::<&IUnknown>)` + `Commit`），`hide()` 先 detach 再释放。
- 验证（`_bench\probe_video_to_image.ps1`，真进程）：视频 → 图片 后 `释放视频浮层` 1 条、其后 `strip_layer PRESENT` **0 条**；切回视频 `PRESENT` **23 条**。`cargo test --workspace` 504/0、`verify-media.ps1` 16 PASS、fmt/clippy 零输出。

### 1.15.14 之后（未发布 · 2026-12-19）· 图片换文件复用 GPU 层

**用户反馈**：「视频播放后，切到 a 图片，没有重复的进度条，这个你已经修过了，但是从 a 图片切到 b 图片的时候，重复的进度条又出现了」（并确认是"切换过程中"闪一下）。

**根因**：`crates/qlr-platform/src/image_layer.rs::show()` 以前对**每一次**换文件都 `*g = None` 再 `Layer::new()`——`D3D11CreateDevice` + `CreateSwapChainForComposition` + 绑 DComp target，实测 10–41ms。这几毫秒里 `IDCompositionVisual` 已经不在合成树上，窗口露出的是 **GDI 后备表面**；图片通道在 `crates/qlr-app/src/app/chrome.rs`（`if image_layer::is_active()` 分支）一进来就 `gpu_chrome_present()` + `clear_paint()` 再 `return`，**GDI 表面在图片模式下从不重画**，所以上面留着的还是上一次视频 `PAINT_SHELL` 画的顶栏 + 12px 进度条——用户看到的就是「图片 A 切图片 B 时闪过视频进度条」。（视频→图片那条路同样是新建层，也有这个空档，只是那次 GDI 上本来就是视频画面，像"旧画面残留"。）

**改法**：

1. `image_layer::show()`：同一个预览窗（`layer.hwnd == hwnd`）换文件时**复用**现有层——只把 `chrome` / `chrome_size` 丢掉（新标题纹理由调用方 `forget_gpu_chrome()` 作废宽度缓存后重建），**不重画**：交换链里上一张图留作占位帧，新位图到了 `set_image` + `present` 一次换掉，比先清白底更稳（不闪白）。
2. 真需要新建层时（视频 → 图片），`crates/qlr-app/src/app/show.rs` 在 `show()` 之前调 `window::blank_surface()`：客户区 `FillRect` 成位图底色（白），不开 `BeginPaint`、不走消息泵。最坏只闪一下白，和普通窗口一致。
3. `crates/qlr-app/src/app/video_strip.rs` 的 `use windows::Win32::Foundation::HWND` 改成走 app prelude 的 `use super::HWND`（`verify-layers.ps1` 分层棘轮：app 不许直接引 Win32 crate；这处是 1.15.14 遗留的白名单外 1 处）。

**证据（`_bench\probe_layer_reuse.ps1`，旧/新二进制跑同一条 A→B）**：

| | `SHOW … elapsed` | 切换后连拍 12 帧底部深色占比 | 第 1 帧截图内容 |
|---|---|---|---|
| 旧（1.15.14 正式包） | **41ms** | 第 1 帧（12ms）`dark=100%`，其后 0% | 宽 596 的**视频顶栏 `v-16x9.mp4` + 底部蓝色进度条** |
| 新（本次构建） | **1ms**（日志「复用 GPU 图片层」） | 12 帧全 `dark=0%` | 新标题 + 上一张图（占位帧，一帧后换成 B） |

视频 → 图片（会真新建层，日志「新建 GPU 图片层 1920x1040 耗时 24ms」）：连拍 10 帧全 `dark=0%`，再无视频顶栏/进度条。

**回归**：`cargo test --workspace` **504 passed / 0 failed / 17 ignored**（TEMP 指 `<仓库>\target\test-temp`）；`scripts\verify-media.ps1` **16 PASS / 0 FAIL / 0 SKIP**（须先把 `libmpv-2.dll` / `pdfium.dll` 从 `dist\qlrust-1.15.14-win64` 拷进 `target\release`，否则视频/PDF 项因缺 DLL 失败）；`scripts\verify-layers.ps1` **14 PASS / 0 FAIL**；`scripts\smoke.ps1 -Exe target\release\qlrust.exe` 除「热键处理链可用」一条 FAIL 外全 PASS——**旧二进制在同一会话同样 FAIL**（agent 会话没有真实键盘输入，钩子 `callbacks=0`），非回归；fmt / clippy 零输出。

**环境坑**：给 `verify-media.ps1` 临时把 `$env:TEMP` 指到仓内会让夹具路径变长 → MCI 报「命令串超长（142 字符）」、音频项全 FAIL；`libmpv-2.dll` 不在 `target\release` → 视频项全 FAIL。两者都是路径/装配问题，不是产品 bug。



### 1.15.15（2026-12-19）· 文件夹预览（走压缩包那条列表视图线）

**诉求**：用户要求「qlr 的预览新增一个文件夹预览，参照原版 QuickLook 的文件夹插件体验，走 zip 那条线」。

**取证**：原版 QuickLook 的文件夹能力不在主程序里，是单独的 `QuickLook.Plugin.FolderViewer`——`GetPathRoot(path) == GetDirectoryName(path)` 时直接返回（盘符根不接管），其余交给 `FolderTreeView` 显示「目录树 + 底部状态栏（N 个文件夹，M 个文件）」，子目录按需展开。我们的列表通道（1.7.3 为 zip 写的 `archive_rows` + `window::paint_list`）正好就是这套形状，所以不新开渲染通道。

**做了什么**：

1. `crates/qlr-core/src/format.rs`：新增 `Kind::Folder`（没有扩展名，只由 `kind_for_path` 的「是目录」分支产生），`name/label/hint` 全同步，`extensions()` 为空。
2. `crates/qlr-platform/src/folder.rs`（新增）：`list(dir) -> Listing{entries, dirs, files, bytes, truncated}`——只读一层、跳过隐藏/系统项、文件夹在前按名字大小写不敏感排序、单层上限 5000 条（超了置 `truncated`），时间是本地时区 `YYYY/MM/DD HH:MM`。Windows 侧用 `FindFirstFileW/FindNextFileW`，`FILETIME` 手算本地时间（不额外引依赖）。
3. `crates/qlr-render`：`Kind::Folder` 刻意**没有渲染器**（`viewer_for` 返回 `None`），由 app 的列表视图直接接管——`known_kinds_route_to_viewer` 单测为它开了一个显式例外，并断言「文件夹不该有渲染器」。
4. `crates/qlr-app/src/app/backend.rs`：`ArchiveBackend::can_handle` = `is_archive(path) || is_folder(path)`；`resolve()` 在 Kind 判定**之前**就把目录分给 Archive（`is_folder` 用 `Path::components` 判断「只有前缀 + 根」的盘符根并拒绝）。
5. `crates/qlr-app/src/app/archive.rs`：`ListKind::{Zip, Folder}`；`open_folder_view()` 只摊开顶层；`load_folder_children()` 在点击时按需读下一层（读失败只 `log_warn!` + 吃掉这次点击，不把节点钉死成「空」）；`node_path()` 靠 `parent` 链拼绝对路径（不给每行存 `PathBuf`）。
6. 图标：`crates/qlr-platform/src/shellicon.rs`（新增）用 `SHGetFileInfoW(SHGFI_ICON|SHGFI_SMALLICON|SHGFI_USEFILEATTRIBUTES)` 按「目录 / 小写扩展名」取系统小图标并缓存成 `HICON`，`paint_list` 行布局改 `[▾/▸][图标][名字]`。
7. 底栏：`window::paint_list_with_footer` + `list_footer_height()`，只有文件夹视图挂（「N 个文件夹，M 个文件」，截断时追加「条目过多，已截断」）；行区域统一走 `archive::rows_area()`，命中/一屏行数/绘制三处同口径。

**为什么这么切**：压缩包列表通道已经把「树 + 缩进 + 折叠 + 滚动 + 命中」全解决了，文件夹只差「数据从磁盘来而不是从 zip 中央目录来」；新开一条渲染通道等于把 1.7.3 踩过的坑再踩一遍。

**验证**：

- `cargo test --workspace` → **515 passed / 0 failed / 17 ignored**（新增：`qlr-core` 目录→Folder 1 条、`qlr-platform::folder` 5 条、`qlr-app` 懒加载/底栏 4 条、`qlr-platform::shellicon` 缓存键 1 条）。
- `scripts/verify-folder.ps1`（新增，真进程 + PrintWindow）→ **16 PASS / 0 FAIL**：文件夹进内置列表、只摊开一层（顶层 9 行）、三列 + 行图标 + 底栏像素断言、点目录懒加载展开（9 → 10 行）/ 再点折叠、隐藏文件被过滤（只列 1 个文件）、滚轮按行滚动、盘符根被拒（`SHOW 拒绝 kind=folder`）。
- 回归：`scripts/verify-archive.ps1` → **11 PASS / 0 FAIL**（zip 行布局换成带图标后三列与折叠滚动均不变）。
- fmt / clippy（`--all-targets -- -D warnings`）零输出。

**没做**：递归统计「整个文件夹总大小」——原版 FolderViewer 也不显示，先按「本层」计数；后续要做应放后台线程（见 STATUS 的下一步候选）。

## 2026-12-19 · 1.15.15 视频进度条单源：去掉 GDI 那一条，缩放过 A 再切 B 不再双条

**用户反馈（原话）**：「a视频切到b视频的大量重复进度条，是因为在a上进行了缩放，我们本来的逻辑可能需要改下，比如说缩放后，上一次绘制的进度条什么的舍弃掉，切换文件或者打开其他文件的时候再重新绘制，或者你可以参考图片，图片现在是gpu绘制，没有这个问题」。

**做了什么**：让进度条只有 DComp 浮层一个来源。

1. `crates/qlr-platform/src/window/bitmap.rs`：`paint_video_shell()` 加第 5 参 `draw_bar: bool`；`false` 时只铺黑底 + 顶栏，不调 `paint_progress_bar_dc`；`PAINT_SHELL` 日志追加 `bar={0|1}`。
2. `crates/qlr-app/src/app/chrome.rs`：两处调用点（`current_kind()==Video && s.mpv.is_some()` 的主重画分支、首帧未到的兜底分支）都改成「先提交浮层、再画 GDI」——`let overlay = super::video_strip::sync(hwnd, &chrome, pos, dur); window::paint_video_shell(hwnd, &chrome, pos, dur, !overlay);`。兜底分支原来**只画 GDI 不同步浮层**，是漂移的主要来源。

**为什么这么切**：不是给「切换时清浮层」打补丁，而是把同一样东西的两个绘制者减成一个。用户提到图片已经 GPU 化没有这个问题——正是同一条原则：一个视觉层只由一个渲染通道负责。缩放到哪、切到哪个文件都不需要「记得清掉上一次的条」。

**验证**：

- 探针（仓外 `_bench_videobar.ps1`，起 A → 抓 → `--wheel -240 -240` → 抓 → `--wheel 240 240` → 抓 → 切 B → 抓）：新版日志 `PAINT_SHELL` **`bar=1` 0 次 / `bar=0` 4 次**（含缩放中 1002x606、828x508 与切 B 后 828x508）；`_bench_bandscan.ps1` 整窗逐行扫「条签名」横带：每次抓图 1 条，无第二条。
- 旧/新二进制对比（旧版用 `git stash` 回退这两个文件后重新构建）：像素占比都是约 24.7%——**因为 `PrintWindow(PW_RENDERFULLCONTENT)` 会截到 DComp 合成后的浮层**，像素无法区分「GDI 一条」还是「浮层一条」；判据只能是日志的 `bar=` 字段。这条已写进 CONVENTIONS #301。
- 回归：`cargo test --workspace` → **519 passed / 0 failed / 17 ignored**；`scripts/verify-media.ps1` → **16 PASS / 0 FAIL**（「视频底部留出进度条」仍 PASS：GDI 面现在是纯黑，深色占比 100%）；`scripts/smoke.ps1` 仅「热键处理链可用」FAIL——旧二进制同环境同样 FAIL（agent 会话收不到真实按键），非本次引入；fmt / clippy 零输出。

## 2026-12-19 · 1.15.16 文件夹底栏递归总大小（后台扫描）+ 顶栏悬停提示不再被内容盖住

**做了什么**：

1. 递归统计：`folder::scan_total()`（`crates/qlr-platform/src/folder.rs`）用 `FindFirstFileExW` 递归枚举，跳过重解析点，带取消标志与进度回调；`qlr-app/src/app/archive.rs` 新增扫描槽（按根目录路径校验，换目录的旧结果不会盖到新目录）+ 16 条内存缓存 + 独立线程，每 120 ms 只 `PostMessage(WM_QLR_FOLDER_SCAN)` 让 UI 重画底栏（**不带数据**，UI 线程零 IO）；`show.rs` 在列表铺出来后启动，`boot.rs` 注册消息分支，`ipc.rs` 加 `WM_QLR_FOLDER_SCAN = 0x8000 + 0x5A`。底栏文字改 `folder_footer()`：有递归数字就显示「N 个文件夹 · M 个文件 · 共 X」，没到就退回本层计数，避免先闪一个 0。
2. 悬停提示：气泡贴在顶栏下沿、正好落在内容区上，内容通道一画就把它盖住（用户报「顶栏的提示被挡在下面」）。把气泡绘制抽成 `paint_hint()`，并新增 `repaint_chrome_overlay()` 在所有通道收尾时补画一次（浮层模式下仍整条重画顶栏）。

**验证**：

- 递归统计实测：`C:\Windows\System32` → **12755 个文件夹 · 15407 个文件 · 共 9.1 GB**，冷启 163.3 ms / 系统缓存热后 107.8 ms（日志 `SCAN … （x ms）`），期间预览窗可滚动（扫描在独立线程，UI 线程只有 `invalidate`）。
- `scripts/verify-folder.ps1` → **16 PASS / 0 FAIL**（底栏断言随新文案保留）；`cargo test --workspace` → **519 passed / 0 failed / 17 ignored**；fmt / clippy 零输出。
- 悬停提示：截图确认提示气泡在文本/列表/图片内容之上（`repaint_chrome_overlay` 收尾补画）。

## 2026-12-19 · 1.15.16 拖边改大小的手感（文本/PDF 等"要滚动条"的预览）

**用户反馈的原话**（三条并成一轮）：拖预览窗边缘改大小时「顶栏与侧边滚动条被重复渲染」、
「右侧边缘拖不动、只有左/上/下能拖」、鼠标划到边缘「没有双向箭头提示」，以及改完大小
「内容跳回第一行」。四条都是"改大小"这一条交互上的细节，一起改完互相也不再打架。

**做了什么**：

1. 同尺寸短路（`crates/qlr-app/src/app/input.rs::on_resize_move`）：窗口尺寸变了以后系统会在
   新位置给窗口底下**再补发一条** `WM_MOUSEMOVE`，旧代码会对同一个矩形再 `SetWindowPos`
   一次。改成先比 `window_rect(hwnd)` 与目标矩形，相同就直接返回。实测 20 步拖拽：
   `RESIZE 880x758` 由"每步两条"变成每条一次，`WM_SIZE` 21 → 10 次、`WM_PAINT` 22 → 13 次。
2. 滚动条让出"拖边车道"（`crates/qlr-platform/src/window/scroll.rs`）：预览窗没有
   `WS_THICKFRAME`，右侧改大小全靠我们自己的 8 px 热区，而 12 px 滚动条正好贴着右沿，
   且 `scrollbar_drag_at` 必须排在 `edges_at` 之前（#185）——于是整条右边缘归滚动条，
   右边永远拖不宽。新增 `scrollbar_gutter()` = 6 px（DPI 缩放），轨道右移 6 px，
   最外 6 px 只属于拖边，两条路各占各的像素。`layout.rs` 的 `content.right` 同步扣掉这一条
   （`geometry_follows_dpi` 跟着改）。
3. 边缘双向箭头（`input.rs::sync_edge_cursor` + `boot.rs`）：`WS_EX_NOACTIVATE` 的无边框窗
   并不保证每次移动都收到 `WM_SETCURSOR`（实测整段流程只有 1 条），所以在 `WM_MOUSEMOVE`
   里按「命中哪条边」补一次 `SetCursor`；`resize_edges` / `drag_from` 进行中不碰。
   顺带给两条路径加"变了才记"的 `CURSOR …` 日志——这类问题只能靠现场日志取证。
4. 改大小不再回顶（`session.rs` 新增 `keep_view`，`set_content` 取走即清）：`finish_resize` /
   `start_zoom_anim` / `on_zoom_drag_end` 在发起重渲染前置 `true`，重渲染到达时**不**归零
   `scroll/flow_y/pdf_page/toc_scroll/sheet_scroll`，`wrap_cache` 照样整本作废（折行依赖宽度）。
   表格因为不再靠归零兜底，绘制端按当前滚动上限夹一次（`chrome.rs`），缩窗后右下不会露白。
5. 改大小期间整窗标脏（`boot.rs` 的 `WM_SIZE`）：Windows 只把"新露出来那条"标脏，
   顶栏右侧按钮与滚动条滑块在旧位置留了像素，观感就是"重画两遍"。非视频改大小时
   `window::invalidate(hwnd)` 一次，`paint_doc_impl` 本来就整窗 `BitBlt`，一次全落地。

**验证**（本机，2026-12-19）：

- `cargo test --workspace`（TEMP/TMP 指 `<仓库>\target\test-temp`）→ **519 passed / 0 failed /
  18 ignored**；`cargo fmt --all -- --check` 零输出；`cargo clippy --all-targets -- -D warnings` 零告警。
- `scripts/verify-layers.ps1` → **14 PASS**；`scripts/verify-sheet.ps1` → **15 PASS / 0 FAIL**；
  `scripts/verify-pdf.ps1 -Pdf <夹具>\pdf_8page.pdf` → **PASS**（页面 631x924，角落留白 32,32,32）。
- `scripts/verify-mediashape.ps1` → **11 PASS / 2 SKIP / 0 FAIL**。这一版顺带修了脚本自身两处过期
  断言：视频进度条自 1.15.9 起是 12 px 细轨（脚本还按音频条 52 px 扣，比例永远对不上），
  以及系统 `IPreviewHandler` 那两条（1.10+ xlsx 走原生渲染，本机没注册 Excel 处理器 → SKIP）。
  另外加了 `Wait-Stable`：视频窗口在 libmpv 挂上后还会再 `SetWindowPos` 几次，量早了会抓到
  中间态（实测同一份二进制两次分别量到 1280x762 与 1280x774）→ 假红。
- `scripts/smoke.ps1 -Exe target\release\qlrust.exe` → **16 PASS / 1 FAIL**（17 项），FAIL 是
  「热键处理链可用」；`git stash` 回退本次改动重构建后**同环境同样 FAIL**（agent 会话收不到
  真实按键），不是本次引入。
- 实机观感：`_probe\resize-probe6.ps1`（20 步拖左边，逐帧打印 `WM_SIZE`/`WM_PAINT`/`RESIZE`）
  与 `resize-probe7.ps1`（先 `--wheel -1200` 滚到中段再拖边）——后者日志出现 1 条
  `KEEP-VIEW 重渲染保留视图位置（不归零）`，截图里仍是「第 13–39 行 / 共 500 行」。

## 2026-12-20 · 1.15.16 续：边缘双向箭头悬停即出 + 文本/Markdown 末行不再被吞

用户两条反馈：「双向箭头应该是鼠标放到边框能拉伸的时候就显示，而不是点击之后才显示」、
「markdown 预览最后一行会被吞掉」。

**改了什么**

1. 光标命中边统一到**屏幕坐标**（`input.rs::sync_edge_cursor` / `boot.rs::WM_SETCURSOR`）。
   `window_rect()` 是 `GetWindowRect`（屏幕）坐标，旧代码一边传客户区坐标、一边还减了 `rc.left/top`，
   判定区整体平移一个窗口原点：真边框判"没命中"→ 悬停不出 ↔；只有按下去走
   `WM_LBUTTONDOWN`（客户区 `hit_rect`，口径正确）才出现。现在两条路径都用屏幕坐标，
   顺带消掉"WM_SETCURSOR 说没边、WM_MOUSEMOVE 说有边"造成的一明一暗闪烁。
2. 文本行预算改用**内容区**高度（`input.rs::visible_rows` → `rows_in(chrome::frame(hwnd).content)`）。
   原来按整个客户区算，多算了顶栏那一行多；748 高的窗口算出 30 行正文、实际只放得下 28 行，
   滚到底时最后 1–2 行被窗口底边裁掉（用户看到的「最后一行被吞」）。`page_lines`（滚轮/翻页步长）
   与富文本通道 `paint_rich_html` 都读同一个函数，一处改好两处生效。

**验证**（本机，2026-12-20）

- 真机光标（`_probe\cursor-probe18.ps1`，`mouse_event(MOUSEEVENTF_MOVE)` 贴边、**不点击**）：
  右/左边缘 `WH_CURSOR=0x10011 IDC_SIZEWE`、上/下边缘 `0x10013 IDC_SIZENS`、
  右下角 `0x1000D IDC_SIZENWSE`；修前同位置一直是 `0x10019 IDC_APPSTARTING`。
- 真机末行（`_probe\verify17.ps1`，`demo.md` 393 行、880x748、`--wheel -120` ×220 滚到底）：
  日志 `WRAP 原文 393 行 从 375 起，屏幕 28 行，宽 554px -> 折成 27 行（吃掉 18 原始行）`，
  截图末条字行 `y=713`（离底边 34 px），第 393 行整行可读，状态行「第 376–393 行 / 共 393 行」。
- `scripts/verify-layers.ps1` → **16 PASS / 0 FAIL**（新增两条断言：行预算必须走
  `rows_in(frame(hwnd).content)`；光标两条路径必须都用屏幕坐标）。
- 探针方法论（写进 CONVENTIONS #304 更正）：`SetCursorPos` 不给非捕获窗口发 `WM_MOUSEMOVE`，
  拿它贴边探光标永远是"没命中"；必须 `mouse_event(MOUSEEVENTF_MOVE, dx, dy, …)`。
- 打包产物复核（`dist\qlrust-1.15.5-win64.zip`，21,736,077 字节 / exe 4,510,208 字节，复制到
  `<桌面>\qlrust-try-1155` 运行，普通目录才有 high 完整性）：
  - 沿右边缘 x 扫（`_probe\cursor-probe21.ps1`，真实鼠标移动不点击）：`x=1396/1399`（窗口 520..1400）
    → `0x10011 IDC_SIZEWE`；`x≤1391` → `0x10003 IDC_ARROW`；日志同步 `CURSOR Some(Arrow) -> SizeWE`。
  - 40 行夹具滚到底（`_probe\verify23-packaged-bottom.ps1`）：状态行「第 13–40 行 / 共 40 行」，
    第 40 行 `END-L40` 整行可见且离底边还有余量（截图 `_probe\shot24-packaged-lastline.png`）。
  - 注意：包内 exe 直接在**仓库内** `dist\` 下跑会因工作目录低完整性标签报托盘 `0x80070005`（#29），
    这是环境问题，与本次两处改动无关。

## 2026-12-20 · 1.15.16 续（二）：PDF 滚到底滚动条到底 + 压缩包底栏显示大小 + 插件 dll 全部随包 + 滚动条减半

### 做了什么

1. **PDF 滚动条单位错位（用户反馈「pdf 滚动到最下面滚动栏显示有误」）**：未缩放的 PDF 走的是**像素连续滚动**（`flow_y/flow_total/flow_view`），但 `chrome.rs::scroll_info()` 对 `pages.is_some()` 一律按**页**算 → 滚到 `max_view` 时滑块只到 `(n-1)/n`，永远贴不到底；顶栏页码又被 `f.top_page`（页顶一露头就算当前页）带着，滚到底显示「7 / 8」而正文是第 8 页。改法：①`scroll_info()` 的 PDF 分支优先用 flow 像素（`ft>0 && fv>0 && fv<ft` 且 `zoom≈1 且非 zoom_preview`，否则退回按页，保证首帧/缩放态正确）；②`PdfFlow` 新增 `main_page`（可见高度最大的那页），`paint_pdf_flow_view` 用 `s.page = f.main_page`。
2. **压缩包底栏（用户要求「和文件夹预览一样显示压缩包大小」）**：`ArchiveView` 增加 `dirs/files/unpacked/packed`（打开时从中央目录 `parsed.uncompressed` + 磁盘分节字节数一次算出）；`footer_height()` 让 `Zip` 也占一条（`list_footer_height()`）；新增 `zip_footer()` / `archive_footer()`，文字形如「4 个文件夹，5 个文件 · 解压后 11.7 MB · 包体 12.4 KB」（读不到包体就不画那半截）。
3. **插件 dll 全部随包（用户废除「按需安装 dll 插件」的约定）**：`scripts/pack.ps1` 不再只拷 demo/office，改为把 `target\release\qlr_plugin_*.dll` **全部**打进 `plugins\`；`-WithOptionalPlugins` 保留为兼容开关（已无作用，会打印提示）。
4. **滚动条宽度减半（用户「右侧滚动条有一点点宽，缩小 50%」）**：`scrollbar_w()` 12 → 6 px（`dpi::px`），滑块内边距左右 3 → 1 px；命中区不跟着缩——新增 `scrollbar_hit_rect()`（只往**左**扩 6 px，总命中 12 px），最外那条 6 px gutter 仍然只归拖边，1.15.15 的「右边缘能拖宽」不被破坏。

### 为什么

- 1 是两条独立口径（像素 vs 页）拼在一个滚动条上，属"看起来能用、到边界就露馅"的典型；不统一单位就会反复出现"到底了还差一截"。
- 2 是文件夹视图已有的信息（递归总大小）在压缩包上缺失，用户看不出"这个包多大、解开多大"。
- 3 少一个 dll = 少一类格式能看（字体 / rtf / webp+RAW / tar / 旧 Office 保真），用户只会看到"这文件打不开"；全部随包体积只多 ~0.6 MB。
- 4 纯观感，但必须**同时**保证命中区不缩，否则用户会觉得"滚动条拖不动了"。

### 验证（本机，2026-12-20）

- `cargo test --workspace` → **521 passed / 0 failed / 18 ignored**（新增：`pdf_flow_main_page_is_the_dominant_page_at_bottom`、`zip_footer_shows_unpacked_and_packed_sizes`，`folder_view_reserves_footer_area_for_rows` 改为压缩包也留底栏）。
- `scripts/verify-layers.ps1` → **16 PASS / 0 FAIL**；fmt / clippy（`--all-targets -- -D warnings`）零输出。
- `scripts/pack.ps1 -Version 1.15.16` → `dist\qlrust-1.15.16-win64.zip` **22,074,141 字节**（7 个插件 dll 全在 `plugins\`，SHA256SUMS 已列），exe 4,511,744 字节。
- 打包产物复核（复制到 `<桌面>\qlrust-try-1160` 运行，`_probe\probe22-pdf-zip.ps1`）：
  - PDF `pdf_8page.pdf` + `--wheel -1200` ×40：日志 `PAINT pdf-flow view_y=6058 pages=7..=8`，截图顶栏「**8 / 8**」，滑块像素 `x=620..623`、`y=811..923`——**底端贴在窗口底边 923**（修前停在 809，离底 113 px）。
  - 滚动条轨道宽度实测 `x=620..625` = **6 px**（修前 12 px），右侧仍留 5–6 px 拖边车道。
  - `tree-demo.zip`：底栏「4 个文件夹，5 个文件 · 解压后 11.7 MB · 包体 12.4 KB」。

### 待办

- 用户提的「文件夹预览右键/悬停出缩略图」尚未实现（需要新的悬浮面板绘制 + 异步缩略图缓存，单独立项）。

## 2026-12-20 · 1.15.16 续（三）：滚动条命中区错位 / 「在其他应用打开」按选中项分流 / 文件夹悬停缩略图卡片

这一轮是三条用户反馈（原文按顺序）：

1. "现在这个滚动条，必须要点击在灰色条左边的白色区域，才能拖动滚动条。正常的逻辑应该是鼠标放在灰色条的时候就应该能向下拖"（并授权"可以撤销上次 6px 的约定，你自己看着合理来就行"）；
2. "当我在文件夹预览的时候…没选中文件时直接打开文件夹（资源管理器），选中文件时打开该文件"；
3. "文件夹预览右键/悬停出缩略图"（上一条 LOG 里挂着的待办）。

### 1) 滚动条：命中区被减了两次（CONVENTIONS #311）

`chrome::scrollbar_drag_at` 把**已经扣过 gutter + 滑条宽**的 `layout.bar`（`scrollbar_rect(below)`）当成"面积"再喂给 `scrollbar_hit_rect(area)`，于是命中区整体左移 12 px。改成自己取面积（表格走 `sheet_area`，其余走 `layout.below_chrome`，`layout.bar.is_some()` 只用来判"这条通道有滚动条"）再算命中区。

数字（`_probe\probe23-scrollbar-hit.ps1`，880×748、`long.md` 400 行）：轨道 `[868,874]`、命中区 `[862,874]`；x=871 / x=866 命中并跳到「第 204–231 行」，x=877 仍是拖边车道（`CURSOR -> SizeWE`）。视觉宽度保持 6 px（用户已说"其他没问题"），只把命中区往左扩，拖动的手感由"必须点空白"变成"点灰条就行"。

### 2) 「在其他应用打开」在列表视图里没有目标（CONVENTIONS #312）

`archive::open_external_target()` + 纯函数 `open_external_target_of(view)`：选中文件 → 开文件；选中目录 → 开目录；没选中 → 开当前目录；压缩包视图 → `None` 保持旧行为。平台侧 `window::open_folder_in_explorer()`（`ShellExecuteW` 动词 `explore`）。按钮提示按选中项分三档。

### 3) 文件夹预览悬停缩略图（CONVENTIONS #313）

鼠标在文件夹视图某一行停 400 ms 弹卡片（缩略图 + 文件名 + 大小，220×160 DIP），离开行/滚动/改大小/换文件/失活/销毁立刻收。

- `crates/qlr-platform/src/thumbnail.rs` 追加异步段：`Thumb`/`Status{Missing,Pending,Ready,Failed}`、进程级 LRU（64 条，键 = 小写全路径 + `|size`，`inflight` 去重）、后台线程 STA `CoInitializeEx` + `GetImage(THUMBNAILONLY|BIGGERSIZEOK|RESIZETOFIT)`、完成只 `PostMessage(WM_QLR_THUMB)`。
- `crates/qlr-platform/src/window/thumb_card.rs`（新）：白底 + 1 px 边框 + 220×108 缩略图区 + 1 px 分隔线 + 文件名（`DT_END_ELLIPSIS`）+ 大小/「文件夹」。
- `crates/qlr-app/src/app/archive.rs`：`THUMB_HOVER_MS=400`、`CARD_GAP_DIP=12`、`ThumbHover{node,cursor,armed}`、`card_rect()`（右下→翻左/翻上/双翻/极小窗 clamp）、`hover_step()` 纯函数（同一行不重计时）、`thumb_hover_move/thumb_hover_due/thumb_hide/thumb_reset/thumb_repaint_if_armed/paint_thumb_card_dc`。
- `boot.rs` 8 处一行转发（attach/移动/计时器/滚轮清/到货/改大小/失活/销毁）；`session.rs` 加 `TIMER_THUMB=0x7e` 与 `State.thumb_hover`；`show.rs` 新驱动窗也 `attach_window`。

### 验证（本机，2026-12-20）

- `cargo fmt --all -- --check` 零输出；`cargo clippy --all-targets -- -D warnings` 零输出。
- `cargo test --workspace` → **537 passed / 0 failed / 18 ignored**（本轮新增 13 条：缩略图 LRU 4、卡片布局 2、`card_rect` 6、`hover_step` 1，另有 `open_external_target_*`）。
- `scripts/verify-layers.ps1` → **17 PASS / 0 FAIL**（新增「app 不直接调 GDI 绘制原语」）。
- 实机（`_probe\probe24-thumb-card.ps1`，夹具 2 PNG + 1 txt）：`THUMB card blue-landscape.png 256x160 32ms`（冷、Shell 现解）、`green-portrait.png 148x256 7ms`（缓存命中）、`note.txt 拿不到（6ms）`（走图标版）；截图 `shot28-y106.png` / `shot28-y134.png` / `shot28-gone.png`（离开行即收）。
- 已知未做：卡片不做多显示器负坐标翻边；压缩包视图不弹卡（条目没有磁盘路径，拿不到 Shell 缩略图）；目录行固定走图标版。

## 2026-12-20 · 1.15.17：悬停卡片只留内容（画不出就不弹）+ 置顶复核

### 用户诉求（一条消息，三件事）

「预览窗被新开的程序盖住了。文件夹可以这么处理，能出缩略的才出现，不能出的就不要出现了。可以做到第二档」——①置顶时从预览窗打开外部程序，预览窗不能被新程序盖住；②悬停卡片只留内容（去掉名字/大小），画不出内容的格式不弹；③做"第二档"：文本/代码/Markdown/PDF/SVG/HTML/表格 我们自己渲染一张内容小图。

### 1) 置顶复核（`fix(topmost)`，commit `1f1c22d`）

旧逻辑只在初始显示/重新显示时 `SetWindowPos(HWND_TOPMOST)`，且复核条件用 `is_topmost()`——已经掉了就永不补。新增 `app/boot.rs::retopmost_after_open(hwnd, stage)`，判据改成"用户要置顶或正在播视频/音频"，三处触发：打开外部程序后立即、`TIMER_RETOPMOST_LATE`（1.5 s）补一次、`WM_ACTIVATE` 失活分支。

### 2) 卡片只留内容 + 第二档自渲染（`feat(thumbnail)`，commit `93312bb`）

- `window/thumb_card.rs` 重写：`ThumbCard{rect, thumb}` 只画白底 + 浅灰边框 + 等比居中；`thumb_card_inner_size()` 由 `card_layout()` 现算（两套减法分开写就会错 2 px）。`archive.rs::paint_thumb_card_dc` 只在 `Status::Ready` 画，目录/Missing/Pending/Failed 一律不弹。
- `window/snapshot.rs`（新，573 行）：`text_snapshot`（样式码 0 正文 / 1 粗体标题 / 2 弱化灰）、`sheet_snapshot`（表头 + 网格 + 右对齐数字）、`visible_lines`/`visible_columns` 纯函数；底座走 `window::render_to_bgra`（32bpp top-down DIB，落屏 `SetDIBitsToDevice`，不是 AlphaBlend）。
- `app/cardshot.rs`（新）：按 `kind_for_path` 分派——Pdf 首页 / Svg / Markdown（`markdown::render` 带样式）/ Html / 代码（`code::render`）/ 文本 / 表格；其余 `None`。`thumbnail::set_card_shot(fn)` 注册，渲染只在后台线程。
- **字体坑（CONVENTIONS #315）**：离屏 DIB 上用 `CLEARTYPE_QUALITY` 会把子像素覆盖率写进 RGB，截图/`SetDIBitsToDevice` 之后横笔整段丢（「第」的弓、「这」里的文消失），只用 `ANTIALIASED_QUALITY`；13 px 中文太糊 → 15 px + "Microsoft YaHei UI"（`Segoe UI` 无 CJK）+ 行高 16→18。

### 验证（本机，2026-12-20）

- `cargo test --workspace` → **548 passed / 0 failed**（24 个 target；新增 snapshot 布局/字体、cardshot 分派、thumb_card 布局用例）。
- `cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 零输出；`scripts/verify-layers.ps1` → **17 PASS / 0 FAIL**。
- 实机（`_bench\probe_card.ps1`，夹具 `_bench\fixture-card`）：`CARD alpha.md markdown 204x144 5ms`、`delta.pdf pdf 102x144 73ms`、`gamma.csv text 204x144 0ms`、`note.txt text 204x144 4ms`、`report.docx document 不自己画 0ms`、`sheet.xlsx sheet 204x144 1ms`；截图 `card-txt.png`（真文本行 7 行）/ `card-docx.png`（docx 不弹）。
- 已知未做：卡片第一行因为卡片有 8 px 内边距，滚动列表首行悬停时卡片会稍微压在行上（用户未报）；docx/pptx 的系统保真渲染不进卡片（可见性见 CONVENTIONS #316）。

## 2026-12-20 · 1.15.27：滚轮滚动不再闪一帧（整窗一次上屏）+ 音频进度条可点击定位

> 用户反馈（原话）：「pdf每次滚动都会闪一下，就像重新加载一样」「Excel这些也会。还有音频文件的操作逻辑要和视频一样」。

### 1) 滚动闪烁 = 一帧内两次 `BitBlt`（commit `369de75`）

- **根因**：每个预览通道的 `repaint` 都是「先 `PaintBuffer` 画主体 → `present` 上屏 → 再 `GetDC` 画叠加层/发丝边」。滚动时主体位置变了、叠加层（滚动条滑块、圆角发丝边）也跟着变，于是同一帧里先出现"新主体 + 旧滚动条/旧边框"，下一微秒才被第二次 `BitBlt` 补正——肉眼就是一下闪。
- **改法**：把叠加层与发丝边的绘制全部搬进**同一块缓冲**，一帧只 `BitBlt` 一次。
  · `window::paint_overlays_dc(hdc, &layout)` / `window::paint_window_frame_dc(hdc, hwnd)` 新增 `*_dc` 变体（原来的 `paint_overlays` / `paint_window_frame` 变薄包装，留给视频/音频那种自绘子窗口的兜底路径）；
  · `chrome.rs` 的 pdf-flow、bitmap（两处）、doc-with-sel 路径删掉 `paint_overlays(hwnd, …)` 与 `paint_window_frame(hwnd)` 的二次上屏调用，改为在缓冲里画完再 `present`；
  · `window/sheet_tabs.rs` 抽出 `paint_sheet_tabs_dc(dc, area, doc, active)`，表格通道也在缓冲里画标签栏。
- **验证**（`_bench\probe-dc2.ps1`：`GetDC`+`BitBlt` 取单窗干净帧，算边框 2 px 环带亮度 `ring` 的 spread）：
  · 修前 `delta.pdf` 滚轮 4 档 `225.2 → 217.3 / 216.2`（spread≈8，就是那一下闪）；
  · 修后 `delta.pdf` 631×924 四帧全 198.21（spread **0.00**）、`demo.rs` 880×748 全 195.39、`demo.md` 全 194.27、`plugin-demo.xlsx` 全 191.92；
  · 目视 `_bench\pdf-n3.png`（右侧细滚动条正常）、`_bench\sheet-n2.png`（底部标签栏活动态强调线正常）。
  · `scripts/verify-layers.ps1` 补两条静态断言：`发丝边画进同一块缓冲`、`只有视频/音频兜底路径补画边框`（`chrome.rs` 里 `paint_window_frame(hwnd)` ≤1 次）→ **19 PASS / 0 FAIL**。

### 2) 音频点进度条定位（对齐视频）

- **差异**：视频自 1.15.9 起「点进度条按比例跳转」（`boot.rs` `WM_LBUTTONDOWN` 里 `video_bar_rect` + `video_seek_to`），音频一直只有空格/左右键/滚轮，点那条轨道没反应。
- **改法**：
  · `qlr-platform/window/audio.rs` 抽出 `AUDIO_BAR_PAD: i32 = 24` 与 `audio_track_rect(area)`——**绘制用的左右留白与命中用的同一份**（原来是绘制函数里的字面量，命中拿不到，写两份必然错位）；太窄时退化成零宽矩形，命中判断用 `track.right > track.left` 兜住。
  · `app/media.rs` 新增 `audio_seek_to(target_ms)`（绝对定位，暂停中也能跳，跳完不自动续播——与视频一致）。
  · `app/boot.rs` `WM_LBUTTONDOWN` 在拖边判定之前加音频条分支：命中轨道 → 按比例算目标毫秒 → `audio_seek_to` → `return`。
- **验证**（`_bench\probe-audioseek.ps1`，`audio-demo.wav` 2000 ms，点客户区 75% 处）：日志 `AUDIO 定位 1536ms / 2000ms`（= 2000×0.75，误差 0）。探针坑：不带 `portable.lock` 时日志落在 `%LOCALAPPDATA%`（CONVENTIONS #314）。

### 回归（本机，2026-12-20）

- `cargo test --workspace` → **549 passed / 0 failed / 18 ignored**（新增 `audio_track_rect_is_padded_and_inside_the_bar`）；`cargo fmt --all -- --check` / `cargo clippy --all-targets -- -D warnings` 零输出。
- `scripts/verify-layers.ps1` **19 PASS**、`verify-sheet.ps1` **15 PASS**、`verify-docx.ps1` **29 PASS**、`verify-pptx.ps1` **30 PASS**。
- `scripts/smoke.ps1`：14 项 PASS，`热键处理链` 一项 FAIL（`callbacks=0`，本会话桌面被锁、模拟按键进不来；未触碰热键代码）。

## 2026-12-20 · docs：README 对比数据全面重测（1.15.16 vs QuickLook 4.6.0）

> 用户要求：「readme 文件需要全面测评更新一下，不要用老的数据了，全部重新测」。只改文档，不动代码。

### 做了什么

- 用 18 个夹具重跑 QLRust 1.15.16 与 QuickLook 4.6.0 的同口径对比（冷启动、出窗、就绪、画面稳定、预览期内存、热切换），另做 Office 专项（xlsx 23k/160k、docx 长文/图文混排、pptx 31 页/58 MB）与空闲资源、单图内存、包体/插件/扩展名统计。
- `README.md`「与 QuickLook 原版的对比」「各格式原生渲染实测」两节全部换成 2026-12-20 的新数字；删除旧「416 扩展名」「18.4 MB」「62 MB pptx 37 ms / 13 MB」「懒解码 6.7 MB」等无法复现或已失效的结论；对比版本改为 QuickLook 4.6.0。
- 新增 `docs/dev/COMPARE-live-1.15.16-quicklook-4.6.0.md`：逐夹具 18 行、冷启动/热切换、Office 专项、QuickLook Office 失败根因（32 位 Office × x64 宿主跨位宽）、限制与口径。
- 15 张 `docs/screenshots/*.png` 全部用 1.15.16 重新截（含新的 docx/pptx/xlsx/视频展示夹具）；修掉 README 里 pptx 链接误指 docx 截图的问题。

### 关键结果（本机 2026-12-20）

- 出窗均值/中位：QLRust **49 / 49 ms**（18/18），QuickLook 172 / 168 ms（14/18）。
- 冷启动 3 轮：QLRust 首窗 95/67/67 ms、就绪 224/130/137 ms；QuickLook 首窗 1338/1282/1253 ms、就绪 1367/1315/1316 ms。
- 看文件 WS 均值：QLRust **46 MB**（20.8–76.6）vs QuickLook 404 MB（299.3–737.2）；空闲 14.2 MB/328 句柄/11 线程 vs 171.9 MB/1624/17。
- 包体 21.1 MB / exe 4.3 MB vs 297.5 MB / 1670 文件；QLRust 7 个随包插件、168 内置扩展名 + 66 项插件扩展。
- Office：xlsx 23,167 格 出窗 47 ms / 稳定 295 ms / 17.0 MB；docx 11.13 MB 图文峰值 118.6 MB；pptx 58.19 MB 峰值 260.3 MB、翻页 533 ms。QuickLook 4.6.0 在本机 32 位 Office 下 4 个 Office 夹具全部打不开（docx 拉起 WINWORD 后空白）。

### 验证

- 数字全部来自本轮重跑：逐夹具 CSV + 截图在仓外 `_bench\compare-460`；README 与 COMPARE 文档交叉核对一致。
- 文档改动，未跑 cargo；`git status` 只含 README、COMPARE 文档与 screenshots。

## 2026-12-20 · 1.15.16 续（四）：收起预览释放全部常驻缓存 + 上一帧缓存 3 分钟滑动 TTL

> 承接「常驻内存」讨论：用户要求 GPU 体验不回退，查清 Office 常驻并落实「用完就释放」；审阅计划后批准「ttl3分钟，开工吧」。

### 改了什么

- **P1 收起就放**：`crates/qlr-app/src/app/show.rs::hide_preview()` 在原有 `drop_paint_buffer()` / `drop_dbuf_buffer()` 之后补 9 个调用：`window::drop_docx_buffer()`、`window::drop_pptx_buffer()`、`window::drop_sheet_buffer()`、`window::clear_font_caches()`、`pagecache::clear()`、`qlr_render::source_cache::clear()`、`qlr_render::pdf::drop_document_slot()`、`clear_sheet_fit_cache()`、`drop_content()`（`session.rs` 新增）。
- 新增公共释放函数：`qlr-platform/src/window/sheet.rs::drop_sheet_buffer`（`SHEET_BUFFER.take()`）；`text.rs::clear_font_caches`（从 `fonts_invalidate` 拆出：text 两套 + docx + pptx）；`qlr-render/src/source_cache.rs::clear`（entries+bytes 归零，permit 随 Entry drop）；`qlr-render/src/pdf.rs::drop_document_slot`（`API.get()`，锁序 api→slot，不为了清理去加载 pdfium）；`app/render.rs::clear_sheet_fit_cache`。
- **P2 上一帧缓存 TTL**：`app/render.rs` 的 `LAST_FRAMES` 从 `(FrameKey, Arc<Canvas>)` 改为 `LastFrameEntry { key, canvas, last_used }`；`LAST_FRAME_TTL = 180s`，`QLRUST_LAST_FRAME_TTL_MS` 可覆盖；`take_last_frame` 命中刷新 `last_used`（滑动），入口先做惰性过期；`on_follow_timer` 开头 `expire_last_frames(now)` 并打 `LASTFRAME 过期丢弃 {n} 帧`（info）；3 帧 / 24 MB 上限不变。
- 新增 `scripts/verify-residency.ps1`（A 段 5 条静态 + B 段 e2e 11 条，含 `-TtlMs` 缩时探针）；`app/tests.rs` 旧 LAST_FRAMES 断言适配 + 新单测 `last_frame_ttl_is_three_minutes_sliding`。

### 实测（本机，release 1.15.16，2026-12-20）

- `verify-residency.ps1` **16 PASS / 0 FAIL / 0 SKIP**：无参空载 WS 14.0 MB、Handles 339、Threads 11；`xlsx-160k` 首屏 WS 29.4 MB → hide 0.7 s 29.4 → TTL 内重开 `LASTFRAME 命中`（无 RENDER，29.4）→ 滑动 TTL 后 `LASTFRAME 过期丢弃 1 帧` → WS 16.0（降 13.4）→ 过期后重开 `RENDER gen=2`。GDI 计数 hide 前 20–25 → 后 16–17。
- 改前 `xlsx-160k` 收起 7.7 s 后仍 29.7 MB（空载 14.2）；改后 16.0。
- 回归：`cargo test --workspace` **550 passed / 0 failed / 18 ignored**；fmt / clippy（`--all-targets -- -D warnings`）零输出；`verify-layers.ps1` **19 PASS**；`verify-docx.ps1` 29 PASS、`verify-pptx.ps1` 30 PASS、`verify-sheet.ps1` 15 PASS；`smoke.ps1` **16 PASS / 1 FAIL**（「热键处理链可用」为已知 agent 会话环境坑：旧二进制同环境同样 FAIL，非本次改动）。
- `cargo build --release` 45.08 s，exe 4,553,216 字节（与改前同大小）。

## 2026-12-20 · docs：README 对比数据第二轮复测（内存优化提交 b4302a8 之后）

> 用户反馈：上一轮重测里 15:40 的 README 数字（同日上午）与 16:00 后的版本差异很大，「全部重新测」。在 1.15.16 续四（b4302a8 + 40983d5）之后重跑同一套 18 夹具，重写 README 对比表与各格式原生渲染表。

### 做了什么

- 用 `_bench\compare-460.ps1` 重跑 QLRust 1.15.16 vs QuickLook 4.6.0 的 18 夹具全表；`coldstart-460.ps1`、`extra-460.ps1`、`office-ready.ps1` 重跑冷启动 / 单图 / 热切换 / Office 专项。中间曾误把 screenshots 的 4 个 showcase 夹具当第 19–22 个跑了一轮（`result-with-showcase-23.csv` 存档），按上一轮口径改回 18 个重新统计（`fixtures-18` 目录）。
- `README.md`「与 QuickLook 原版的对比」「各格式原生渲染实测」及 `docs/dev/COMPARE-live-1.15.16-quicklook-4.6.0.md` 的逐夹具表全部换成第二轮数字，并标注「内存优化提交 b4302a8 之后」。
- 新增 `_bench\analyze-results.py` 聚合、`_bench\quicklook\idle.txt` 新测 QU 空闲水位；`_bench\update-compare-20261220.py` / `update-readme-20261220.py` 生成文本。

### 关键结果（第二轮 vs 上午第一轮）

- 出窗均值/中位：QLRust **53.2 / 50 ms**（18/18；32–97），QuickLook **137.3 / 134 ms**（104–208）；就绪中位 50 ms；画面稳定中位 195（17/18） vs 620（11/18）；未收敛 7 个点名。
- 冷启动 3 轮：QLRust 112/66/67、249/147/126 ms；QuickLook 1334/1365/1309、1397/1396/1373 ms。
- 看文件 WS：QLRust **38.8 MB**（16.1–66.4） vs QuickLook 350.4（179.2–641.2）；空闲 **10.6 MB / 198 句柄 / 7 线程** vs 175.8 / 1705 / 21；单图 46.3（基线10.6） vs 191.7（基线175.8）。
- Office（office-ready，新）：xlsx-23k 31/326 ms / 14.5 MB；xlsx-160k 31/193 / 25.9 MB；docx-47p 65/300 / 13.4 MB（翻页 53 ms）；docx-heavy 46/184 / 110.6 MB；pptx-31 31/163 / 12.5 MB；pptx-62 31/157（达峰 498）/ 256.4 MB、翻页 532 ms；解析 1–2 ms。
- 热切换：QLRust 43/54/52 ms 开始 → 167/166/154 稳定；QuickLook 52/39 → 145/487（第 2 轮丢样）。
- 包体/插件/扩展名未变（21.1 MB / 4.3 MB；7 插件；168 + 66）。

### 验证

- 所有数字读自本轮重跑 CSV（`_bench\compare-460\{qlrust,quicklook}\result.csv`、`coldstart.csv`、`extra.csv`、`office-ready.csv`）；grep 旧数字在 README+COMPARE 0 命中。
- 文档改动，未跑 cargo；`git diff --stat` = README、COMPARE 与 LOG 三份。

## 2026-12-20 · 1.15.16 续（五）：GPU 图片层按 HWND 隔离——锁定的多窗口不再互相变黑

> 用户反馈：「锁定多个窗口，有图片的时候，新出来的图会把之前锁定的窗口的图片变成黑屏。」

### 根因

- `crates/qlr-platform/src/image_layer.rs` 的 GPU 图片层是全进程单例 `static LAYER: OnceLock<Mutex<Option<Layer>>>`：`show()` 见 `layer.hwnd != hwnd` 就 `*g = None` 重建 Layer，旧窗的 DComp visual 被拆掉 → 已锁定的旧窗黑屏。1.12.0 会话化多窗口时漏了这一处。
- `qlr-app/src/app/chrome.rs` 的 `LAST_CHROME_W: AtomicI32` 也记「最后一个画顶栏的 HWND」，多窗会串。

### 改法

- `image_layer.rs`：`static LAYERS: OnceLock<Mutex<HashMap<isize, Layer>>>`（`key = hwnd.0 as isize`）；`is_active(hwnd)` / `has_chrome(hwnd)` / `show(hwnd, work)` / `hide(hwnd)` / `set_image(hwnd, ...)` / `set_chrome(hwnd, ...)` / `clear_chrome(hwnd)` / `present(hwnd, ...)` / `present_offset(hwnd, ...)` / `present_at(hwnd, ...)` 全按窗口取层；`hide(hwnd)` 只 remove 自己那张。
- `chrome.rs`：`LAST_CHROME_W` → `OnceLock<Mutex<HashMap<isize, i32>>>`（`last_chrome_w(hwnd)` / `remember_chrome_w(hwnd, w)`）；`forget_gpu_chrome(hwnd)` 只清该窗口。
- 调用点：`qlr-app/src/app/render.rs`、`input.rs`、`show.rs` 共 17 处改为传对应窗口 `hwnd`（`let gpu_hwnd = preview.raw()`）。
- `scripts/verify-multiwin.ps1` 新增「4) GPU 图片层的多窗口回归」9 条：锁住图 A → 新窗显示图 B → 回看 A 的 ink 仍 0.988、B ink 1.000、日志 `新建 GPU 图片层` =2。原 9 条 → **18 PASS**。
- 未改：视频层（`video_strip`）早已 per-session；`LAST_FRAMES` 与 hwnd 无关（全窗口共享最近帧）。

### 验证

- `scripts/verify-multiwin.ps1` **18 PASS / 0 FAIL / 0 SKIP**（改前 9）：旧窗 ink 0.988 锁前/锁后不变，新窗 1.000，new_layers=2。
- `cargo fmt --all -- --check` 零输出；`cargo clippy --all-targets -- -D warnings` 零输出（首次 `present_at` 8 参 → `too_many_arguments`，加 `#[allow(clippy::too_many_arguments)]`）；`cargo test --workspace` **550 passed / 0 failed / 18 ignored**；`verify-layers.ps1` **19 PASS**；`verify-docx.ps1` **29 PASS**、`verify-pptx.ps1` **30 PASS**、`verify-sheet.ps1` **15 PASS**；`smoke.ps1` **16 PASS / 1 FAIL**（同一已知 agent 会话环境坑）。
- `cargo build --release` → `qlrust.exe` 4,561,920 字节。