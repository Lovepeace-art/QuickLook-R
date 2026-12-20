# Windows FFI 约定与坑清单（CONVENTIONS）

## 1. 代码约定

### 命名

- crate 内模块名用单数、短名：`window` / `tray` / `config`。
- platform 层函数一律 `动词_名词`：`create_preview_window` / `show_at` / `send_request`。
- 不做类型再包装：直接用 `windows` crate 的 `HWND`/`HDC`/`LRESULT`。唯一的例外是 `qlr-app` 里的 `Hwnd(isize)`——因为 `HWND` 不是 `Send`，要进 `Mutex<State>` 必须换成可 `Send` 的表示。

### 错误

- platform 层：返回 `windows::Result<T>` 或 `Option<T>`，**不吞错误**。
- 跨层：用 `qlr_platform::to_core(e)` 转成 `qlr_core::Error::Platform`（保留 `HRESULT=0x…`）。
- 降级策略写在调用点（app 层），不要藏在 platform 里。

### 日志

- 只有 `qlr_core::log_{error,warn,info,debug}!` 四个宏，形式 `(SCOPE, fmt...)`。
- `SCOPE` 用模块名小写（`"app"` / `"platform"`）。
- 级别纪律：`error` = 功能不可用且用户能感知；`warn` = 降级但仍可用（托盘失败、亚克力不可用）；`info` = 生命周期事件（启动/就绪/SHOW/HIDE/退出，**带毫秒耗时**）；`debug` = 排查用（消息 id、请求内容）。
- **禁止 `println!`/`eprintln!`**：`#![windows_subsystem = "windows"]` 下没有 stderr。

### 测试

- core 层每个模块都要有单测（配置默认值/钳制、路径便携判定、IPC 编解码、日志时间格式）。
- platform 层只测纯函数（`wide`、`acrylic::gradient_color`、`centered_rect`）。
- 涉及真实窗口/进程的用 `scripts/smoke.ps1`，不写成 `#[test]`。

## 2. 坑清单（都是本项目真实踩过的）

### #1 `DrawTextW` 传空字符串 → 进程直接 0xC0000005

`windows` crate 的包装是：

```rust
pub unsafe fn DrawTextW(hdc: HDC, lpchtext: &mut [u16], lprc: *mut RECT, format: DRAW_TEXT_FORMAT) -> i32 {
    DrawTextW(hdc, transmute(lpchtext.as_ptr()), lpchtext.len().try_into().unwrap(), lprc, format)
}
```

空切片 → `cchText = 0`，而 `cchText == 0` 在 user32 里表示"**自己去 `wcslen`**"，那个指针是空 `Vec` 的悬垂指针 → 访问违例。

现场特征（记下来，将来还会遇到同类）：进程在 `WM_PAINT` 后无声消失、Rust 的 panic hook **没有**输出、事件日志里是

```
错误模块名称: user32.dll
异常代码: 0xc0000005 / 0xc000041d
错误偏移量: 0x000000000001f16b
```

修法：绘制前 `if buf.is_empty() { y += line_height; continue; }`（空行只占高度不画字）。
**同类 API 都要注意**：凡是 `&[u16]` + 由长度推 `cch` 的 Win32 包装（`ExtTextOutW`、`TextOutW`、`SetWindowTextW` 等），空切片语义都和 C 侧不同。

### #2 windows 0.62 的模块归属（写错就是编译错误，别去猜）

| 项 | 所在模块 |
|---|---|
| `PCWSTR` / `BOOL`(部分) | `windows::core` |
| `HBRUSH` `MONITORINFO` `GetMonitorInfoW` `MonitorFromWindow` `BeginPaint` `EndPaint` `DrawTextW` | `windows::Win32::Graphics::Gdi` |
| `COPYDATASTRUCT` | `windows::Win32::System::DataExchange` |
| `CreateMutexW` | 需要 feature `Win32_Security` |
| `NOTIFYICONDATAW` `Shell_NotifyIconW` | `windows::Win32::UI::Shell` |

### #3 `HWND` 不是 `Send`

要放进全局 `Mutex<State>` 就包一层 `Hwnd(isize)`（app.rs 有现成实现），用时 `Hwnd::raw()` 取回。

### #4 持锁动窗口 = 死锁

`ShowWindow`/`SetWindowPos` 会**同步**重入 `wndproc` 派发 `WM_PAINT`。所以绘制内容必须先写 `LINES` 并放锁，再动窗口。参见 ARCH.md §4。

### #5 `Shell_NotifyIconW` 返回 `拒绝访问 (0x80070005)`

进程以管理员身份运行、explorer 非提权时，UIPI 会拦掉托盘消息。**这是环境限制，不是代码 bug**：代码按"降级不致命"处理（WARN + 继续），`scripts/smoke.ps1` 在检测到提权时把该项标成 `SKIP` 而不是 `FAIL`。

### #6 用 `Start-Process` 启动被测进程会挂住自动化

子进程继承当前 shell 的 stdio 句柄，在 CI/agent harness 这类"捕获输出"的环境里，调用方会一直等管道关闭 → 看起来像卡死（实测 120 s 超时）。
用 WMI：`Invoke-CimMethod -ClassName Win32_Process -MethodName Create`（见 `scripts/smoke.ps1` 的 `Start-Qlr`）。

### #7 PowerShell 脚本的两个小坑

- 文件首行不能写 `//` 注释（会被当成命令）。
- `pwsh -File x.ps1 -Fixtures @('a','b')` 会把数组当成一个字符串传进去；要传数组用 `pwsh -Command "& '.\x.ps1' -Fixtures @('a','b')"`。

### #8 `FindWindowW` 的类名必须和注册时完全一致

类名是硬编码常量（`qlr_core::ipc::HOST_WINDOW_CLASS`），改一处必须改另一处，冒烟脚本也按这个类名枚举窗口。

### #9 工作目录里的 exe 拿不到 Shell COM（`0x80070005`）

> 根因已在 **#29** 查明：文件被打了 Low 完整性标签。两节一起看。

**症状**：`--probe-selection` 永远是 `source=none count=0`，debug 日志里是
`创建 ShellWindows 失败：拒绝访问。 (0x80070005)`；而同一个 exe 复制到别处就正常。

**根因**（用最小复现程序打印进程令牌确认）：DSH 的文件沙箱给"工作目录内"的可执行文件一个**降了完整性级别的令牌**（实测 `il_rid=4096` = Medium；同一文件放到 `D:\` 或 `C:\Windows\Temp\` 下是 `il_rid=12288` = High）。完整性级别不足 → `CoCreateInstance(CLSID_ShellWindows)` 这类**跨进程 COM 激活**被拒。注意 `CoCreateInstance` 的 `CLSCTX` 不是原因（`1` 无 in-proc → `0x80040154`，`4/5/21/23` 在正常令牌下都 OK）。

**规避**：跑需要访问 Shell 的集成测试时，把 exe 复制到沙箱外（`scripts/probe-selection.ps1` 默认 `-ExeDir D:\qlrust-bin`）。**开发正常构建不受影响**，只有"要拿资源管理器选区"时才有这个问题。

### #10 复制到 `D:\` 的那份 exe 会变旧

因为 #9，集成测试跑的是 `D:\qlrust-bin\qlrust.exe` 这份**副本**。改完代码只 `cargo build` 而忘了重新复制，就会拿旧二进制测新代码——症状极其迷惑：日志格式像是新的，但某个新加的 debug 行就是不出现（本项目在这上面白绕了一轮，误判成 "`QLRUST_LOG` 不生效"）。
`scripts/probe-selection.ps1` 每次运行都会自动复制，手工验证时记得手动 `Copy-Item`。

### #11 `Add-Type` 定义的类型不跨 `pwsh` 进程

在工具调用 A 里 `Add-Type -TypeDefinition ... QlrWin`，在工具调用 B 里 `[QlrWin]::Frames()` 一定报 "找不到类型"——每次 `pwsh` 调用都是新进程。**枚举窗口、启动被测进程、读结果必须在同一次调用/同一个脚本内完成**。

### #12 资源管理器窗口数量不稳定，且"前台"必须是真前台

- `Start-Process explorer.exe "/select,<file>"` 会复用或关闭已有窗口，短时间内 `EnumWindows` 枚举到的 `CabinetWClass` 数量在 `0 / 1 / 多` 之间跳。脚本要**轮询等到窗口出现**，并逐个候选尝试，不能硬取第一个。
- `--probe-selection`（不带 hwnd）走 `GetForegroundWindow()`，而自动化里前台往往是宿主自己的终端窗口 → 必然 `source=none`。要么先 `SetForegroundWindow` 并**校验 `GetForegroundWindow()==目标`**，要么直接用 `--probe-selection-hwnd <HWND>` 把窗口钉死。`SetForegroundWindow` 本身受前台锁限制，返回值不可信，必须回读校验。

### #13 `InvalidateRect` 在 `Graphics::Gdi`，不在 `WindowsAndMessaging`

`windows` 0.62 把它归到了 GDI：`windows::Win32::Graphics::Gdi::InvalidateRect`。
按名字直觉往 `WindowsAndMessaging` 里加会得到 `no InvalidateRect in ...`。

### #14 `std::env::temp_dir()` 在本机不可写

单元测试里往 `%TEMP%` 写文件会得到
`Os { code: 5, kind: PermissionDenied, message: "拒绝访问。" }`。
`qlr-render` 的测试统一走 `crates/qlr-render/src/testutil.rs`（落到 `target/test-tmp/`）。

### #15 冒烟夹具必须有"第三档"兜底

`smoke.ps1` 原来只找仓库内的 `spike\fixtures\`，而本仓库的夹具在**上级目录**，
找不到就"用脚本自身当夹具"——于是渲染断言永远失败，还会让人误判成渲染坏了。
现在是三级：仓库内 → 上级 `spike\fixtures` → 用 `System.Drawing` 现场生成一张 JPEG。

### #16 文本行数：结尾换行不算一行

`"a\n"` 是 1 行不是 2 行。`split('\n')` 之后要判断原文是否以换行结尾，是则 pop 掉尾部空行，
否则行数统计、`tail` 模式取最后 N 行都会错位。

### #17 未文档化的合成开关影响的是**整窗内容**，不是背景

`SetWindowCompositionAttribute` + `ACCENT_ENABLE_ACRYLICBLURBEHIND` 会把整个窗口
（含我们画上去的位图）变成与壁纸混色的半透明。症状会被误判成"解码错/颜色空间错"：
实测纯灰 128,128,128 在屏上是 194,185,177，红块 255,0,0 变成 255,37,36。

排查口诀：**颜色不对时先分清"解码错"还是"合成错"** —— 造一张程序生成的纯色图
（`System.Drawing` 画色块），`PrintWindow`/`CopyFromScreen` 截屏后按坐标取像素，
对照"亚克力开 / 关"两组数字，比读解码代码快十倍。

结论：**显示位图时必须关亚克力**，并且自己 `FillRect` 刷一层不透明底色
（窗口类背景刷是空的，否则周围留白会露出桌面）。文字/占位状态才用亚克力。

### #18 `KEYBDINPUT.dwFlags` 的类型叫 `KEYBD_EVENT_FLAGS`

没有 `VIRTUAL_KEY_FLAGS` 这个名字。`SendInput` 的 `INPUT` 数组要按 `size_of::<INPUT>()`
传步长。重放按键要带 `dwExtraInfo` 标记（本项目 `REPLAY_MARKER = 0x514C_5452`），
否则将来做按键统计时分不清是用户按的还是自己重放的。

### #19 `WM_LBUTTONDBLCLK` 等消息常量不在已有的 import 列表里

`use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONUP, WM_RBUTTONUP, …}` 这种
逐项 import 很容易漏（本次就漏了 `WM_LBUTTONDBLCLK`，`E0425: cannot find value`）。
加消息分支时先确认常量已 import。

### #20 PowerShell 里构造"带标签的点"别用嵌套数组

`@(@($x,$y,'标签'))` 再 `$p[0]` 得到的是嵌套数组不是 `$x`。用哈希表
`@{n='标签';x=$x;y=$y}`，字段名即语义，取错会在屏幕上立刻看出来。


## 3. 提交规范

```
type(scope): 一句话摘要

为什么这么做（不是"改了什么"）。
验证：跑了什么命令、看到什么数字。
```

`type ∈ {feat, fix, docs, refactor, test, chore, perf}`；`scope` 用 crate 名或模块名（`core`/`platform`/`app`/`docs`）。

### #21 验证托盘图标前必须先"单实例 + 清僵尸图标"

`Stop-Process` 杀掉进程后，它的托盘图标**还留在任务栏上**（僵尸图标，
鼠标划过托盘区才消失）。如果直接截屏比对新旧图标位置，会得出
"`Shell_NotifyIconGetRect` 偏了 100 px"这种错误结论 —— 我们就这样误判过一次。

正确流程：杀光所有实例 → `SetCursorPos` 在托盘区来回扫几遍清僵尸 → 截屏确认没有残留
→ 启动一个实例 → 再截屏。`Shell_NotifyIconGetRect` 本身是准的（实测与截屏逐像素吻合，
只有高度报 40 含内边距、宽度 24 是图标本体）。

### #22 Windows 10 默认把新托盘图标塞进 `^` 溢出区

`Shell_NotifyIconW(NIM_ADD)` 返回 TRUE **不等于用户能看见**。新图标默认进溢出区，
要用户自己拖出来。所以"启动气泡"不能省 —— 它是唯一主动告诉用户"我在这儿"的手段。

### #23 exe 没有资源时 Windows 会显示"未知发布者"

没有 `VERSIONINFO`、没有 manifest、没有签名的 exe，运行时 Windows 会提示
"未知发布者 / 没有签名"，用户第一反应是"这程序是不是有毒/没编译成功"。
解决方案分两层：
- **能做**：`build.rs` + `.rc` 嵌入 `ICON` + `VERSIONINFO` + `RT_MANIFEST`，
  manifest 里声明 `asInvoker` / `PerMonitorV2` / `supportedOS`，文件属性里就有名字和版本。
- **做不到**：真签名需要代码签名证书（几千元/年），个人项目不买，只能在 README 写清楚
  "右键属性→解除锁定"或"更多信息→仍要运行"。

`.rc` 里写中文必须加 `#pragma code_page(65001)`，文件存 UTF-8 无 BOM；
否则 `rc.exe` 会按系统 ANSI 解，报 `RC2133: unexpected value in value data`。

### #24 manifest 里千万别声明 `requireAdministrator`

提权进程无法向非提权的 explorer 托盘注册图标（UIPI 拒绝，`0x80070005`）。
本项目读 Shell 选区、加托盘图标都不需要提权，manifest 固定用 `asInvoker`。
另外 `RT_MANIFEST` 的资源 ID **必须是 1**，否则系统不认。

### #25 桌面不在 `IShellWindows` 里，只能走 `SWC_DESKTOP`

`IShellWindows` 只枚举**资源管理器窗口**。桌面（`Progman`/`WorkerW`）经常根本不在列表里
（实测同一台机器上时有时无：`count=3` 全是被打开的文件夹窗口）。
所以"桌面上选中文件按空格没反应"的根因不是钩子、不是重放，而是**没有候选可查**。

正确做法：先判断前台根窗口类名是不是 `Progman`/`WorkerW`，是则走

```rust
shell_windows.FindWindowSW(
    &VARIANT::default(), &VARIANT::default(),
    SWC_DESKTOP,                       // ShellWindowTypeConstants(8)
    &mut resolved,
    SWFO_NEEDDISPATCH,                 // ShellWindowFindWindowOptions(1)
)
```

`SWC_DESKTOP` 在 `windows 0.62.2` 的 `Win32/UI/Shell/mod.rs:55807` 有导出
（**没有** 导出 `SWFO_FOREGROUND`，别照着 QuickLook 的 C++ 抄）。

桌面那一项的 `SIGDN_FILESYSPATH` 对真实文件是好的；只有回收站这类虚拟项会
`E_INVALIDARG`，靠"`PARENTRELATIVEPARSING` + 文件夹路径 join + `exists()`"兜底跳过。

### #26 `FindWindowSW` 会间歇性返回 S_OK + 空指针，必须重试

进程刚起来、或 Shell 的 desktop view 还没注册好时，`FindWindowSW(SWC_DESKTOP, …)`
返回 **S_OK 但 `*ppdisp` 是 NULL**，在 `windows` crate 里表现为 `Err(code=0x00000000)`
—— 看起来像"成功但没用"。实测同一状态下 `comtest` 能成、`qlrust` 报 `Err(0x0)`，
所以**必须带重试**：本项目用 3 轮 × 2 种 `ShellWindowFindWindowOptions`（`SWFO_NEEDDISPATCH`
与 `0`），每轮之间 `sleep(15ms)`。

### #27 `WM_COPYDATA` 处理期间不能调 COM（0x8001010D）

`WM_COPYDATA` 是别的进程 `SendMessage` 送来的，处理它时本线程处于
**输入同步呼叫**（input-synchronous call）状态。此时发起 COM 激活
（`CoCreateInstance(CLSID_ShellWindows)`）会被系统直接拒绝：

```
创建 ShellWindows 失败：因为应用程序正在发送一个输入同步呼叫，
所以无法执行传出的呼叫。 (0x8001010D) (HRESULT=0x8001010D)
```

正确做法是**只排队、不处理**：把请求塞进 `static PENDING: Mutex<Vec<Request>>`，
再 `PostMessage(hwnd, ipc::WM_QLR_INVOKE, 0, 0)`；等这条普通队列消息被取出时，
线程早已退出输入同步状态，COM / 渲染都能正常跑。
（真实按空格不受影响：那条路径是钩子线程 `PostMessage` 过来的，本来就不同步。）

### #28 跨进程给桌面 `SysListView32` 设选中状态无效

想自动化"选中桌面某个图标"，`LVM_SETITEMSTATE (0x102B)` 无论怎么发都不生效
（`LVM_GETITEMTEXT`/`LVM_GETITEMPOSITION` 也一样：要么名字为空，要么坐标都是 `20,20`）。
跨进程读写 `LVITEM` 需要 `VirtualAllocEx` + `WriteProcessMemory`，直接传本进程指针无效。

**可用手段**（按可靠性排序）：
1. `keybd_event` 发方向键：先点桌面空白，再点第一列图标，然后连按 `Down` 逐项移动；
2. `Ctrl+A` 全选（`keybd_event` 0x11 / 0x41）；
3. 鼠标点空白 + 回车打开。

不要指望首字母 type-ahead（按 `w` 选 `webwxgetmsgimg.jpg`）—— 桌面 ListView 上实测不生效。
### #29 DSH 工作目录里的 exe 会被打 Low 完整性标签

现象：同一份 exe，放在 `<工作区>\...` 里运行时
托盘图标加不上、Shell 选区读不到，双双 `0x80070005`；复制到 `D:\` 或桌面就正常。

自查（powershell）：
```powershell
icacls qlrust.exe | findstr Mandatory
# 有输出（Mandatory Label\Low Mandatory Level）→ 被降权
# 无输出 → 正常
```

原因：DSH 的文件沙箱给工作目录内的可执行文件打了 `Low Mandatory Level` 标签，
进程启动后继承低完整性；低完整性进程不能与 Medium 的 explorer 通信（UIPI），
于是 `Shell_NotifyIconW` 与 `CoCreateInstance(CLSID_ShellWindows)` 都返回 `0x80070005`。

**规矩**：
1. 任何"给用户试"的产物、以及所有 Shell COM / 托盘相关的自动化测试，
   exe 必须复制到工作目录之外（`D:\qlrust-bin\`、`D:\qlrust-try\`、桌面）再跑；
2. 程序侧不能自救（令牌是进程级的），能做的是**启动第一屏把完整性级别写进日志**，
   托盘失败时把原因一起打出来（0.1.5 已实现：`integrity::describe()` + `warn_box`）；
3. 排障顺序：先看 `令牌完整性=`，再看 `托盘图标创建失败`，再看 `创建 ShellWindows 失败`
   —— 三条一起出现就是这一个坑，不要再往程序逻辑里找。


### #30 FFI 里"借用调用方缓冲区"的 API：缓冲区必须由句柄结构体持有

`FPDF_LoadMemDocument64` **不拷贝**字节流，文档在整个生命周期内一直引用调用方内存。
第一版把 `Vec<u8>` 留在 `open_document()` 的栈上，函数一返回就释放 →
pdfium 读到已释放内存，表现是**某些页偶发 `LoadPage` 返回 NULL**、
且 `FPDF_GetLastError()` 返回 **0（"成功"）**，错误信息完全误导。
规矩：这类 API（pdfium load_mem、stb/图像库的"外部内存"入口等）
一律把 buffer 作为字段放进守卫结构体（`DocHandle { _data: Vec<u8> }`），
让所有权与句柄同寿。**错误码 0 + 指针为空 = 我们自己搞坏了内存**，别再怀疑文件。

### #31 渲染器基准要用"真 PDF"，手写生成器容易生成坏文件

`_bench/pdfium/makepdf.ps1` 手写 PDF 对象表时，`/Length` 少算 1 字节（漏了 stream 数据末尾的换行），
pdfium 不报错、直接把页面渲染成**全白**——看起来像"渲染器坏了"，其实是夹具坏了。
做 PDF 基准请用 Word 导出（`$doc.SaveAs($path, 17)`），或至少用像素断言
（`scripts/verify-pdf.ps1` 会检查"有白底 + 有深色内容"）而不是肉眼判断。

### #32 StretchDIBits 的源矩形 y 从位图**底部**量起（top-down DIB 也一样）

画位图用 top-down DIB（BITMAPINFOHEADER.biHeight 取负）是对的，但**源矩形**的坐标
仍按"从底部量"解释。想把"从顶部往下平移 N 像素"画出来，必须写 sy = bh - ch - N，
横向同理 sx = bw - cw - N。

写错的症状极隐蔽：**不裁剪时（位图完全装得进客户区）一切正常**，一旦位图比客户区大，
屏幕上是纯白一片（其实画的是页面/图片另一端），平移几步又会"偶然"露出一点内容——
很容易误判成"渲染器没渲染出东西"。定位手段：渲染日志里打 ink=（位图内非白像素数）
与 PAINT bitmap … pan=… client=…，两者对比就能确定是"内容没渲染"还是"画错了位置"。

---

## 33. `WS_EX_NOACTIVATE` 的窗口收不到 `WM_MOUSEWHEEL`

预览窗刻意用 `WS_EX_NOACTIVATE`（不抢焦点），代价是：系统把滚轮消息投给**前台窗口**
（资源管理器/桌面），我们永远收不到 `WM_MOUSEWHEEL`。想在"鼠标停在预览窗上时"缩放，
只能旁听低级鼠标钩子：

```rust
SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hmod, 0)   // 回调里
// 1) code < 0 → CallNextHookEx
// 2) !ACTIVE（预览窗没开）→ 放行
// 3) wparam != WM_MOUSEWHEEL → 放行
// 4) flags & LLMHF_INJECTED → 放行（不然自己 SendInput 会自激）
// 5) GetWindowRect(预览窗) 后判断 pt 是否落在矩形内 → 不在就放行
// 6) 以上全过：PostMessage(UI 线程, WM_QLR_WHEEL, 增量) 并 return LRESULT(1)
```

滚轮增量在 `MSLLHOOKSTRUCT.mouseData` 的高 16 位：`((mouseData >> 16) & 0xFFFF) as u16 as i16`。
一格 = `WHEEL_DELTA`(120)；**一次最多吃 4 格**，触控板会一口气甩几十格。

## 34. `SetCapture`/`ReleaseCapture` 在 `UI::Input::KeyboardAndMouse`

不在 `WindowsAndMessaging`（我第一版按 `WindowsAndMessaging` 写、第二版按 `Graphics::Gdi`
写，都报 `E0425: cannot find function ... in this scope`）。正确归属：

```rust
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
// SetCapture(hwnd) -> HWND；ReleaseCapture() -> Result<()>
```

拖拽平移必须 `SetCapture`，否则鼠标移出窗口就收不到 `WM_MOUSEMOVE`，拖到一半卡住。
`WM_LBUTTONUP` 里一定要 `ReleaseCapture()`，否则别的窗口点不动。

鼠标坐标（`lparam` 低/高 16 位）是**有符号**的：

```rust
let x = (lparam.0 as i32) as i16 as i32;          // 对
let y = ((lparam.0 >> 16) as i32) as i16 as i32;  // 对
// let x = lparam.0 & 0xFFFF   → 错：负坐标会读成 6 万多
```

---

## 35. PowerShell 改代码的三个静默陷阱（都实际踩过）

1. **多行 `Replace` 会因为是 CRLF / LF 不一致而静默失配**：`Get-Content -Raw` 拿到的换行
   与 here-string 里的换行不一致时，`$c.Replace(<多行>)` 返回原串、不报错。
   改代码块请用 `edit` 工具（按字面匹配），PowerShell 只做单行替换。
2. **`Set-Content -Encoding utf8NoBOM` 会把 `\0` 原样写进文件**：一次替换把注释里的 `0`
   写成了 NUL，`edit` 工具随即判定 "binary file" 拒绝编辑。
   自查：`[System.IO.File]::ReadAllBytes($p) | Where-Object { $_ -eq 0 } | Measure-Object`。
3. **`.NET` 的当前目录不跟随 PowerShell 的 `Set-Location`**：
   `[System.IO.File]::ReadAllText("crates\...")` 会去**进程启动目录**下找（实测报
   "Could not find a part of the path ...\DSH\crates\..."）。.NET 文件 API 一律传绝对路径。

## 36. 文本预览的三条底线（对齐上游踩过的坑）

- **读入有硬上限**：`READ_LIMIT = 8 MB`，超出只读前 8 MB 并标 `truncated`。
- **行数有硬上限**：`MAX_LINES = 200_000`（与读入上限一起把最坏内存钉死）。
- **只画可视区**：`repaint` 只把 `scroll..scroll+rows` 这几十行交给 `DrawTextW`。
  上游 QuickLook 在 64 KB 文本上滚屏吃掉 6.6 GB 内存，就是把整篇塞给了控件。

### #37 基准脚本：必须先把老宿主"请走"，否则日志看不到
`scripts/bench.ps1` 每轮会 `Remove-Item` 日志再起新实例。若上一轮的常驻实例还活着：
新实例 `FindWindowW` 找到它 → 把文件**转交**过去 → 新实例写自己的启动块到新日志、随即退出；
而老宿主握着的是**已删除的旧文件句柄**，它的 `RENDER` 行写进那个看不见的旧文件。
现象：每轮 `FAIL(无 RENDER)`、日志里只有"请求已转交"、`PeakRSS` 只有十几 MB（那是发送方）。
修法：每轮先 `qlrust.exe --quit` 并等进程真的消失，再删日志、再起宿主。
（2026-10-30 补了前置 `--quit`，但脚本仍未彻底稳定，M2 的数字改用手工流程实测。）

### #38 折行宽度必须等于绘制宽度
`window::paint_text` 每行 `RECT{ left: rc.left+24, right: rc.right-24 }`、字体 `DEFAULT_GUI_FONT`、
`line_height = 24`。所以：
- `window::Measurer` 必须 `SelectObject` **同一个** `DEFAULT_GUI_FONT`（换字体，量的宽度立刻失真）；
- 折行可用宽度 = `(rc.right - rc.left) - 48`；
- 状态行也占一行，正文行数 = `行数 - 1`。
不这么对齐的典型症状：明明折了行，右边还是出现 `…`（`DT_END_ELLIPSIS` 生效）。
另外 `Measurer` 这类新增类型**要放在 `#[cfg(test)] mod tests` 之前**，
否则 `clippy -D warnings` 会报 `items after a test module`。

### #39 工作区里的 exe 是 Low 完整性：连测试都不能往 %TEMP% 写
在 DSH 工作目录（`<工作区>`）内编译出来的 exe 带
`Mandatory Label\Low Mandatory Level:(I)(NW)` —— `NW` = no-write-up，**Low 进程写 Medium 对象一律 `ACCESS_DENIED(5)`**。
于是 `cargo test` 里任何"写临时文件"的用例都会挂，且症状有欺骗性：
- `create_dir_all(%TEMP%\xxx)` 被拒（被 `let _ =` 吞掉）→ 紧接着 `write` 报 **`NotFound(3)`**（父目录根本不存在）；
- 目录已存在时 `write` 直接报 **`AccessDenied(5)`**；
- 同样代码用 `rustc` 编到 `%TEMP%` 下再跑却正常（那个 exe 是 Medium），极易误判成"代码有问题"。
自查：`icacls <exe> | Select-String Mandatory`。
**规矩：测试夹具一律写 `<workspace>/target/…`（用 `env!("CARGO_MANIFEST_DIR")` 拼绝对路径），绝不写 `%TEMP%`。**
### #40 windows-rs 0.62 的 GDI 字体参数：三个 newtype 陷阱
用 `CreateFontW` + `SelectObject` 时连续踩三次，错误信息各不相同：
- `SelectObject(hdc, hfont)` → `expected HGDIOBJ, found HFONT`：`HFONT` 不自动转换，要 **`.into()`**。
  （`GetStockObject` 返回的 `HGDIOBJ` 则要反过来 `HFONT(x.0)` 才能塞进自己的结构体字段。）
- `CreateFontW(..., FW_BOLD, ...)` → `E0605: non-primitive cast: FONT_WEIGHT as i32`：
  `FW_BOLD` / `FW_NORMAL` 是 **`FONT_WEIGHT` newtype**，取 `.0`（本来就是 `i32`）。
- `DEFAULT_PITCH as u32` → 同样报错：`DEFAULT_PITCH` 在 `FONT_PITCH` 里是 **`u8`**，要 `DEFAULT_PITCH.0 as u32`。
另：批量文本替换时**别把 import 列表也替换掉**（把 `use ... DEFAULT_PITCH,` 改成 `DEFAULT_PITCH.0,`
会报 `expected one of ,/::/as/}, found .`）；改源码用 `edit` 工具定位，不要整段正则替换。

### #41 COLORREF 是 0x00BBGGRR，而 ClearType 让"截图判色"不可信
`SetTextColor` 要的是 `COLORREF(0x00BBGGRR)` —— **R 在最低字节**，和 HTML 的 `#RRGGBB` 正好反着写。
把 `#F0F0F0` 写成 `0x00F0F0F0` 恰好对称所以看不出来，一旦写彩色（标题金 `#FFD7A0` → `0x00A0D7FF`）就容易红蓝颠倒。
想验证颜色是否真的生效时，**不要靠截图取像素**：ClearType 次像素抗锯齿会把纯色文字混成
`(255,255,243)` 这类采样不到的值，亚克力背景本身又是 `(77,78,78)`，按精确 RGB 统计几乎全是漏检。
**以日志为准**（本项目每份内容绘制一次 `STYLED 屏幕 N 行（样式分布：…）`），截图只作留档。
### #42 GUI 程序的 `& $exe --quit` 会把脚本挂死，一律走 WMI Create
`& $exe --quit | Out-Null` 看着无害，但 **没有常驻实例时** qlrust 会自己抢到单实例、
进入消息循环不出来，PowerShell 的调用运算符就一直等它退出 —— 实测把安装/卸载脚本挂满
5 分钟被外部杀掉。正确写法：
```powershell
Invoke-CimMethod -ClassName Win32_Process -MethodName Create `
  -Arguments @{ CommandLine = '"' + $exe + '" --quit' } | Out-Null
Start-Sleep -Milliseconds 600
Get-Process qlrust -ErrorAction SilentlyContinue | ForEach-Object { $_.Kill() }
```
顺带：`$_.WaitForExit(3000)` **返回 bool**，不加 `[void]` 会往脚本输出里漏一个 `True`。

### #43 PowerShell 变量名大小写不敏感：`$AppKey` 被 `$appKey` 覆盖
脚本顶部定义 `$AppKey = 'HKCU:\Software\QLRust'`，后面又写
`$appKey = 'HKCU:\Software\Classes\Applications\qlrust.exe'` —— 这是**同一个变量**，
于是 Capabilities 全被写进了 `Applications\qlrust.exe\Capabilities` 下，
`HKCU:\Software\QLRust` 根本不存在，而脚本一路无错退出（因为每一步都"成功"了）。
命名要有区分度：`$RustKey` / `$appsKey` / `$uninstallKey`。

### #44 写注册表**默认值**必须用 `Set-Item`，不能 `New-ItemProperty -Name '(Default)'`
`New-ItemProperty -Path $k -Name '(Default)' -Value x` 会造出一个名字**字面叫 `(Default)`** 的值，
资源管理器读的是真正的默认值 —— 关联看起来注册成功了，双击却打不开。
默认值只能 `Set-Item -Path $k -Value x`；同理 `DefaultIcon` 这类子键要先 `New-Item` 建出来再 `Set-Item`。
### #45 基准脚本的两个"看不见的失败"：RENDER 行带 `ink=`、同文件二次投递是 Toggle

`scripts/bench.ps1` 曾经每轮都 `FAIL(无 RENDER)`，根因不是渲染坏了，而是正则漏了字段：

```text
RENDER gen=1 bitmap 1189x669 bytes=3181764 ink=198243 elapsed=28ms (请求 1190x748)
                              ^^^^^^^^^^^^^^^ 旧正则 bytes=(\d+) elapsed= 在这里匹配不上
```

正解：`RENDER gen=(\d+) (\w+).*?bytes=(\d+).*?elapsed=(\d+)ms`（用 `.*?` 跳过中间的 `ink=`）。

第二个坑：**对同一个文件再投一次是 Toggle（关窗）**，所以"第二轮冷却"永远等不到新 RENDER。
每轮先 `--hide`（或换文件）再投递。

### #46 PowerShell 参数名与局部变量大小写不敏感，会撞车

`param([switch]$Matrix)` 里再写 `$matrix = ...` 会报
`无法将值"System.String"转换为类型"System.Management.Automation.SwitchParameter"` ——
因为 `$matrix` 就是 `$Matrix`。改名（`$matrixDir`）即可。同理 `$AppKey`/`$appKey` 会互相覆盖且**脚本仍显示成功**。

### #47 测试夹具不能用 Windows 设备名

`nul.txt`、`con.txt`、`aux.txt`、`prn.txt` 是保留设备名：写进去等于丢进黑洞，读回 0 字节，
测试就会以"渲染空文件"的诡异方式失败。夹具名加前缀（`tbody_...`）或干脆不用这些名字。

### #48 带 BOM 的 UTF-16 是文本，不是二进制

PowerShell 的 `>` 重定向默认写 UTF-16LE+BOM，前 8 KB 里有一半是 `0x00`。
只按"含 NUL 即二进制"判会把整份日志判死。修法（两处都要）：

- `qlr-render/src/text.rs`：`looks_binary()` 开头 `if is_utf16_bom(bytes) { return false; }`
- `qlr-core/src/format.rs`：`looks_like_text()` 开头对 `FF FE` / `FE FF` 直接 `return true`

这个缺陷是 A6.7 的样本矩阵（不是单测）抓到的——所以**样本矩阵要真的喂真实文件**。

### #49 `WM_ERASEBKGND => 1` 等于承诺"我自己刷底"，不刷就是文字重影

`wndproc` 里返回 `LRESULT(1)` 表示背景已被处理，系统不再擦；而 `invalidate()` 走的是
`InvalidateRect(Some(hwnd), None, false)`（`bErase=false`），即"也别擦"。两条加起来 = 谁也不刷底。
再叠加 `SetBkMode(hdc, TRANSPARENT)`（只画字不刷底），滚动后**旧字形留在客户区**，
两屏文字叠成一片糊 —— 1.0.1 用户报的"翻页逻辑不对"的真身。

修法（`crates/qlr-platform/src/window.rs`）：

- `paint_styled` 每次先 `FillRect(hdc, &rc, CreateSolidBrush(COLORREF(TEXT_BACKGROUND_RGB)))`，用完 `DeleteObject`；
- 行起点从"内容垂直居中"改成 `rc.top + TEXT_PADDING_TOP` —— 居中会让行数一变整屏上下平移，看起来像错位。

判据：滚动一圈再滚回来，截图 `Ink` 像素必须**精确回到原值**（有残留就会单调累加）。

### #50 `WM_QLR_WHEEL` 绕过文本滚动 = 滚轮把文本当图片缩放

钩子把滚轮投成 `WM_QLR_WHEEL`，`wndproc` 曾经直接 `wheel_zoom(delta)`，
而 `Action::Wheel`（CLI `--wheel`）走的是"先 `scroll_text_by`，滚不动才缩放"。
两条入口必须汇到同一个 `fn on_wheel(delta)`，否则**鼠标滚轮在文本上会触发重渲染缩放**，
用户看到"画面错乱/翻页逻辑不对"，自动化却测不出来（测的是 CLI 那条正确路径）。

同理：`show_preview` 开头要把 `zoom`/`pan` 复位，否则下一个文件继承上一个文件的裁剪。

### #51 安装器"抢打开方式"的三个事实

1. **`HKCU\Software\Classes\.<ext>` 的默认值优先于 HKLM**：实测 `HKLM\.md=Nutstore.LightApp.md`、
   `HKCU\.md=Markdown`，`reg query HKCR\.md /ve` 给出 `Markdown`。往 HKCU 写扩展名默认值
   = 直接改掉用户的双击行为（ShellExecute 实测会拉起 qlrust 并渲染预览）。
2. **"只是登记候选"也会变成抢**：无条件写 ProgID + `Applications\<exe>` + 每个扩展名的
   `OpenWithProgids`，等于把自己塞进所有格式的"打开方式"候选；UserChoice 一旦失守就是唯一落点。
   正确做法：默认**零关联**；要登记候选必须显式 `-Associate`；写默认值必须 `-Associate -Default` 且先备份。
3. **PS 5.1 按 ANSI/GBK 读脚本文件**：`uninstall.ps1` 存成 UTF-8 **无 BOM** 时，
   由 `powershell.exe`（5.1）解析会报 `parseErrors=5`，控制面板"卸载"按钮点下去直接坏。
   凡被 5.1 调用的脚本一律 **UTF-8 with BOM**，命令行还得带 `-ExecutionPolicy Bypass`（本机默认 Restricted）。

补充：`Remove-ItemProperty -Name '(Default)'` 在 PS 5.1 / 7.6 下**都不生效**，
删默认值只能 `Microsoft.Win32.Registry.CurrentUser.OpenSubKey($path, $true).DeleteValue('', $false)`。

## 52. 弹簧式"套尺寸"必须一次算 scale，不能宽高各夹一次

`centered_rect_px` 曾经这么写：`w = min(w, work*0.92); h = min(h, work*0.92)`。
竖图 1279×1706 于是变成 1279×956 —— **宽高比被悄悄改掉**，预览位图却是等比适配的 717×956，
两边各留 260 px 黑边。用户看到的就是"窗口没自适应"。

规矩：任何"塞进某个框"的尺寸计算，先算一个 `scale = min(fit_w, fit_h, 1.0)`，再 `w*scale / h*scale`。
单纯 clamp 每个分量只有在**容器与内容同比例**时才等价，别赌。

## 53. 缩放的窗口跟手：基准是"开窗尺寸"，不是"原始像素"

`zoom = 1.0` 的语义是"适应窗口"。如果把自然尺寸当基准，
0.8× 对一张竖图仍然超过工作区 → 窗口原地不动、位图变大 → 用户觉得"缩小反而被裁了"。

正确做法：开窗时把实际窗口尺寸存进 `State.base`，缩放一律 `base × zoom`，
再等比夹进工作区；位图按同一个 `base × zoom` 渲染，于是"窗口顶满工作区 + 位图更大"天然等于可平移的放大。

## 54. 用户给的样本文件可能含隐私信息，别拿它生成演示截图

一次为了验证"黑边"给用户发来的图截了屏，那张图是身份证照片，截图直接落进工作目录。
之后一律：演示/截图用**自己生成的合成夹具**；用户文件只用来读日志与尺寸，不截屏、不复制、不 present。
## 55. 鼠标语义只有一处真相：左键=拖、右键=缩、滚轮=滚

用户 1.0.3 的明确要求：左键专用于拖动、PDF 用滚轮上下滑动。
落地时要防三种"半改"：

1. **入口分裂**：滚轮有两条入口（`WM_QLR_WHEEL`（钩子转投）与 CLI `--wheel`），
   任何一条直连具体动作就会出现"鼠标滚和脚本滚行为不一样"。两条都只调 `on_wheel`。
2. **动作重叠**：滚轮在"能滚"和"不能滚"时语义不同（PDF 页内滑动 vs 翻页、图片缩放 vs 滑动），
   所以 `scroll_page_by` 返回 `(是否真的动了, 是否顶到边界)` 两个布尔，
   由 `on_wheel` 统一决定收尾，别在滚轮里塞 if-else 森林。
3. **残留开关**：删掉"点一下关闭"时要把 `Config.hide_on_click` 一起删。
   留着不读的字段 = 用户改了配置却毫无效果，比没有这个选项更糟
   （`#[serde(default)]` 没开 `deny_unknown_fields`，老 config.json 里多出来的键会被忽略，不影响启动）。

拖拽滚动的**像素零头必须攒**：`LINE_HEIGHT = 24`，鼠标每帧只动 3–5 px，
逐帧取整会让慢速拖动完全不动（像"拖不动"）。`pixels_to_rows(&mut residual, px)` 就是干这个的，
且它是纯函数，可以直接单测。

## 56. 忘了 import 的 `WM_*` 常量会变成"绑定模式"，不是编译错误

`WM_RBUTTONDOWN` 漏在 `use windows::Win32::UI::WindowsAndMessaging::{...}` 之外时，
`match msg { WM_RBUTTONDOWN => ... }` 里它被当成**新的绑定变量**，于是这一臂匹配一切，
后面所有臂都成 `unreachable pattern`——`cargo build` 只给警告，行为却是"右键按下之后什么都不响应"。

症状记法：`match` 里出现 `unreachable pattern` 警告 + 后续分支全失效 = 先查 import。
同一类坑：`windows-rs` 的常量类型是 `u32`/newtype，不是 `const` 就一律当变量。

## 57. 拖动"内容"会频闪，拖动"窗口"不会

预览大图时把 `pan` 当成拖动目标，每帧都要 `InvalidateRect` + 重画一整张位图
（4K 一帧十几毫秒），桌面合成器在**半成品**上取一帧，用户看到的就是频闪。
`SetWindowPos(SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)` 挪窗口不产生任何重绘，
合成器搬现成的表面，成本接近 0（`window::move_by`）。

判据：拖动期间日志里应该**没有** `RENDER`/`PAINT`/`PAN`，但有 `MOVE (dx, dy)`。

## 58. 自己在挪窗口时，`WM_MOUSEMOVE` 的 client 坐标不能用

拖动时若用 client 坐标算位移，会与"窗口自己也在移动"互相抵消：鼠标走 90 px，
窗口只走 27 px（约 1/3），手感是"拖不动"。因为每挪一次窗口，下一次 client 坐标
就退回原点附近（`client = 屏幕坐标 - 窗口原点`，两者同向变化）。

正确做法：拖动一律取 `GetCursorPos()` 的**屏幕坐标**（`window::cursor_pos()`），
`WM_MOUSEMOVE` 的 `lparam` 只在拿不到光标位置时兜底。

同一类坑还有**右键拖动缩放**：缩放会改窗口位置（居中），锚点若用 client y 会漂，
表现为来回抖（`ZOOM 1.05 -> 0.87 -> 1.17 -> 0.91 …`）；锚点改用屏幕 y 后单调
`1.00 -> 1.05 -> 1.10 … -> 1.75`。
## 59. 缩放要用"窗口自身中心"当锚点，不能按工作区重新摆

`zoomed_rect(work, …)` 每次都把窗口摆到工作区中央：用户把窗口拖到右下角再缩放，
窗口会瞬移回中间——这就是"移动后再缩放，会回到初始打开的位置"。

正确做法：`resize_around_center(hwnd, w, h)` 先 `GetWindowRect` 取当前中心，
以中心摆新尺寸，再用 `clamp_into(&mut rc, work)` 只挪位置（尺寸不变）推回工作区。
判据：拖动后缩放，前后窗口中心偏移应 ≤ 1 px（含取整）。

## 60. 拖动期间不要重渲染，用"拉伸旧帧"顶住

PDF 右键拖动缩放，若每帧 `request_render`（pdfium 一页几十毫秒），鼠标一动画面就断续。
拆成两段：拖动期间只改窗口 + `StretchDIBits` 把**旧位图**拉伸铺满（`paint_bitmap_scaled`），
松手（`on_zoom_drag_end`）按最终尺寸补一次渲染。

判据：一次拖动 10+ 个 `ZOOM` 帧，`RENDER gen=` 只应出现 1 次，且日志里有
`（预览，松手再渲染）` 与 `ZOOM-DRAG 松手补渲染`。新帧到位后必须把 `zoom_preview`
复位（在 `on_render_done` 里做），否则窗口会一直显示放大的糊图。

## 61. 行号栏宽度必须是常数

行号宽度若按"当前最大行号的位数"动态算，折行量宽度和 `DrawTextW` 实际绘制会各自
量一遍，两边不一致 → 折了行的文本又被 `DT_END_ELLIPSIS` 吃掉（同 #38）。
固定 `TEXT_GUTTER = 64`（4 位数行号 + 右对齐余量），量宽与绘制都减同一个常数。
折行续行 `number = None`，只有源文件第一行带行号。

## 62. 去 Markdown 行内标记：三条否决条件 + 转义要先锁

朴素"找成对分隔符删掉"会毁掉普通文本：`2 * 3 * 4` 变 `2  3  4`、`snake_case_name`
变 `snakecasename`。`strip_pairs` 必须否决：中间为空或两头有空格、开头紧贴 ASCII
字母数字、结尾紧贴 ASCII 字母数字。注意 **CJK 不能算"词内"**——Rust 的
`char::is_alphanumeric()` 对汉字返回 true，直接用它会让 `这是**粗**体` 永远去不掉
（判据用 `is_ascii_alphanumeric()`）。

转义（`\*星号\*`）必须在**任何**去标记之前锁起来（换成私有区 `U+E000 + code`，
最后统一还原），否则反斜杠被当成成对分隔符的边界吃掉。

HTML 标签判定同理不能只看"有 `<` 有 `>`"：`#include <stdio.h>` 会被吃掉后半截。
要求标签名 `[A-Za-z][A-Za-z0-9-]*` 且紧跟 `>` 或空白。

## 63. 位图比客户区少 1 px 时**拉伸铺满**，不要居中——否则就是一条深色细线

渲染器按内容宽高比取整，出来的位图经常比客户区少 1 px（实测 `开窗尺寸 734x1040` 却是
`PAINT bitmap 734x1039 client=734x1040`）。`paint_bitmap_at` 原来在"位图不大于客户区"时
居中绘制（`dx = rc.left + (cw - bw) / 2`，整数除法再丢 1 px），于是边缘留下一条
`#1A1A1A` 的细线——用户反复反馈的"pdf 缩小后有一点黑边"就是它，而且**1 px 的线在不同缩放下
出现在不同边**，看起来像"到处都有黑边"。

规矩：**位图不大于客户区时，直接把目标矩形设成整个客户区**（`dw = cw, dh = ch`，源矩形仍是
整张位图）。差 1–2 px 的拉伸肉眼不可见，线彻底没了。判断标准：截图取窗口最后一行/最后一列，
底色像素必须为 0（`_bench/verify-lens.ps1` 的 A/E 组）。

顺带：缩放预览帧（`paint_bitmap_scaled`）也一律铺满，别等比留白——预览帧本来就是临时的，
露一圈底色比比例略差更难看。

## 65. 新增"启动时就该看见效果"的命令，必须同步 `startup_shows`

`run()` 里判断"启动后是否立刻处理首个请求"的条件原来只有
`request.path.is_some() || matches!(request.action, Action::Show)`，
其它请求会被当成"纯后台启动"直接丢掉。

加 `--settings` 时就踩了：日志里一条错误都没有，设置窗就是不出来（`settings::open` 压根没被调用）。
修法：把 `Action::Settings` 加进那个 `matches!`。教训——**新增任何"启动即生效"的命令，
不仅要加 CLI 分支，还要检查启动期的这一处白名单**；这类"静默丢弃"最难查，因为没有任何报错。

## 66. 设置页的行高常量必须"绘制"和"命中测试"共用一份

设置窗是自绘的：`paint_settings` 按 `SETTINGS_PADDING_TOP + i * SETTINGS_ROW_HEIGHT` 画，
点击也按同一个公式反算行号。两处各写一份数字，改一处就会"点一行改到邻居那一行"，
而且**看起来一切正常**（点得中、也能改键，只是改错了键）。

所以常量放 `qlr-platform/src/window.rs`（`SETTINGS_ROW_HEIGHT` / `SETTINGS_PADDING_TOP` /
`SETTINGS_PADDING_X`），上屏与 `settings.rs` 的 `layout()` / `on_click()` 都引用它；
再补一条单测把"layout 行数 × 行高 + 上下留白 = 客户区高度"钉住。

## 67. 键盘钩子回调里禁止写日志（300 ms 预算）

`WH_KEYBOARD_LL` 的回调累计超时（`LowLevelHooksTimeout`，默认 300 ms）会被系统静默摘钩。
日志一次要加锁、格式化、写文件，赶上磁盘抖动就可能吃掉几十毫秒。

所以钩子回调里只做"比较 vk + `PostMessageW`"，日志一律放在：
- `hotkey::set_bindings()` 里打一次全量 `按键绑定：打开 / 关闭预览=Space …`（配置变了才有）；
- 宿主线程收到 `WM_QLR_HOTKEY` 之后用 info 打 `HOTKEY vk=0x20`。

## 68. `ipc::Action` 与 `keymap::Action` 同名，必须写全路径

1.0.7 起有了两套 `Action`：`qlr_core::ipc::Action`（进程间命令：Show/Hide/Toggle/Quit/Settings…）
与 `qlr_core::keymap::Action`（可配置的按键动作：Toggle/Close/PageNext…）。名字有重叠。

在 `qlr-app` 里 `use qlr_core::ipc::Action;` 之后写 `Action::Toggle` 会被解析成 ipc 的那个，
编译错是 `expected qlr_core::keymap::Action, found qlr_core::ipc::Action`。
修法：涉及按键动作的地方一律 `qlr_core::keymap::Action::Toggle` 全路径（`HotkeyProbe` 分支就是这么修的）。

同时注意**语义不要串**：`ipc::Action::Toggle` 是"切换预览窗"，`keymap::Action::Toggle` 是
"打开/关闭预览这个按键动作"，两者靠 `on_hotkey(vk)` 串起来，别把 `Action::Settings` 也做成按键动作。

## 69. 改主题色会废掉所有"判色"脚本

1.0.8 把底色从 `#1A1A1A` 改成白色后，`_bench/shot.ps1` 的 `Ink`（"偏离旧底色 0x1A1A1A 的像素数"）
在白底上整屏都算墨，数字从 1.5 万跳到 32 万，指标彻底失效。

规矩：判色脚本**先取一个已知背景像素**（例如 `(0,0)`）当基准，或者干脆只信日志
（`STYLED` / `CODE` / `PAINT`）；主题一改就要重算阈值，不要把绝对像素数写死在断言里。

## 70. 行数预算必须扣掉顶部 padding

`visible_rows` 原来是 `(client_h / LINE_HEIGHT) - 1`（减 1 行给状态行），但 `paint_styled`
是从 `rc.top + TEXT_PADDING_TOP(16)` 开始画的：748 高的窗口算出 30 行正文 + 1 行状态行 =
16 + 31×24 = 760 > 748 → **最后一行被窗口裁掉**。

正确写法：`usable = h - TEXT_PADDING_TOP; rows = (usable / LINE_HEIGHT) - 1`。
判据：截图看"状态行 + 正文"最后一行是否完整（`_bench/v108-text.png` 第 29 行齐全）。

## 71. 新内容没到之前不要 `invalidate`

PDF 翻页曾经这样写：改占位文字 → `set_lines` → `invalidate` → `request_render`。
结果是"文字占位闪一下 → 新页再闪一下"，用户眼里就是**频闪**。

正确做法：只 `request_render`，**旧帧留在屏幕上**，等 `on_render_done` 里新内容到位再刷。
判据：一次翻页日志里只有 `PAGE n/m` + 一帧 `RENDER`，没有中间的占位写入。

## 72. 缩小态的清晰度靠"超采样再缩"

PDF 直接按目标像素渲染时，字符边缘只有 1 px 可用，缩到 0.6× 就糊。
做法：目标尺寸 ×2 渲染（`SUPERSAMPLE=2.0`，加 24 MP 预算上限兜住内存），再用
`image::imageops::thumbnail` 盒式缩到目标——代价是一次多渲染 4 倍像素（本例 3 ms → 8 ms），换肉眼可见的清晰度。

规矩：超采样要有**像素预算**（`SUPERSAMPLE_BUDGET`），不然一张大页面就能吃掉几百 MB。

## 73. 一行多段文字要自己量宽推进

`DrawTextW` 一次只画一段，代码着色的"关键字 + 空格 + 字符串"必须逐段画：
先用 `GetTextExtentPoint32W` 量这一段的宽，`rect.left += width` 再画下一段，且**每段都要
`SelectObject` 同一个字体**（字体不同宽度就对不上，段之间会出现缝隙）。

`paint_doc` 就是这么实现的；`paint_styled` 退化成"每行一段"的特例，保证只有一条绘制路径。

## 74. 热键前台判定要包含"自己进程的窗口"

`WH_KEYBOARD_LL` 里"只有资源管理器类窗口在前台才响应空格"这条旧规则，会漏掉
**我们自己的设置窗**（打开设置窗后按空格完全没反应）。

修法：`foreground_is_ours()`（`GetWindowThreadProcessId(GetForegroundWindow()) == GetCurrentProcessId()`）
与 shell 类白名单取**或**：`ours || shell`。同时白名单补上 `Shell_TrayWnd` /
`Shell_SecondaryTrayWnd` / `NotifyIconOverflowWindow` / `MultitaskingViewFrame`。


## 75. 窗口高度必须按"实际会画的行数"算

设置页 `create()` 用 `layout().len()` 算客户区高度，而 `paint()` 会多画一个空行 + 一行提示
（`+2` 行）。差的这两行不会报错、不会崩，只是**底部提示被客户区裁掉半截**——
看起来像"忘了画"，其实是算漏了。

规矩：绘制用多少行、窗口就开多高，两处从**同一个函数**取值（`settings::client_height()`），
并写一条单测把"放得下的行数 ≥ 要画的行数"钉住。同理适用于任何"动态行数 + 固定多一行页脚"的窗口。

## 76. 截自己的窗口用 PrintWindow，不要 CopyFromScreen

预览窗/设置窗**随时可能被别的程序盖住**（视频、浏览器、IDE）。`CopyFromScreen` 抓的是屏幕矩形，
于是截到的是别人的内容：既是错误截图，也是隐私事故（第一次重拍设置页就截到用户正在看的视频）。

正确做法：`PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT = 2)`，让窗口自己画到 DC 上，
与 z 序无关。脚本在 `_bench/shot3.ps1`；`_bench/shot2.ps1` 保留作"需要抓真实屏幕像素"的场合
（例如判断边框/底色，那时要的就是屏上像素）。
---

## 77. 叠层（目录栏 / 滚动条）必须在正文之后画

预览窗一次 `WM_PAINT` 里只能有一个 `BeginPaint`；目录栏与滚动条用 `GetDC` 直接往窗口上画。
于是顺序被写死：**先正文（把整块内容区刷成不透明底色）→ 再叠层**。
反过来做，正文的 `FillRect`/`StretchDIBits` 会把叠层整块盖掉，表现为"目录和滚动条时有时无"。
`app.rs::paint_overlays()` 就是这条顺序的唯一出口，任何新叠层都加在它里面。

## 78. 绘制入口必须显式接"内容矩形"，不能自己算

`chrome_rects()` 是顶栏、按钮、页码框、内容区的**唯一真值**；`frame()` 在此之上再扣目录与滚动条。
1.0.9 踩过：`paint_styled` 内部把 content 传成 `None`，正文从 `x = 0` 起画，左半截被目录栏盖住。
症状很误导——"文字左边缺一块"看着像排版 bug，其实是绘制原点错了。
所以 `paint_doc`/`paint_styled`/`paint_text`/`paint_bitmap_at`/`paint_bitmap_scaled` 全部要求传 content 矩形。

## 79. 预览窗要收键盘输入，只能借钩子；钩子里的输入分支必须放在"过滤注入键"之前

预览窗是 `WS_EX_NOACTIVATE`，永远拿不到键盘焦点 —— 顶栏页码框要输入数字，
只能 `hotkey::set_capture_digits(true)` 让 `WH_KEYBOARD_LL` 把数字/退格/回车/Esc 转给宿主。
关键顺序：**先判输入模式，再过滤 `LLKHF_INJECTED`**。反过来的话，自动化注入的按键永远进不了输入态，
测试脚本 100% 失败而真人手按一切正常 —— 这种"只有测试坏"的 bug 最难查。

## 80. 目录高亮要跟着滚动走，不能只跟鼠标

只按悬停/点击高亮时，用户滚动正文，目录却指着别处。正确做法是
`selected = hovered.or_else(|| 最后一个 line <= scroll 的条目)`（`app.rs::toc_following()`），
悬停时优先显示悬停项，否则显示"当前读到哪一节"。目录项的 `line` 用**显示行下标**（`TextDoc::lines`），
点一下直接设 `scroll`，不需要任何二次映射。

## 81. 数字型设置项必须给范围提示

"图片初始缩放 %"这类行，用户敲 1000 时如果静默忽略，会以为功能坏了。
`settings.rs::confirm_image_zoom()` 统一 `clamp(10, 400)` 并在越界时回一句
`1000% 超出范围，已改成 400%`；解析失败回 `请输入 10–400 之间的数字`（同一套写进 `message` 行）。

## 82. `MessageBeep` 不在 windows crate 里

想"叮"一声时本能写 `MessageBeep(MB_ICONWARNING)`，但 `windows` 0.62 的
`Win32::UI::WindowsAndMessaging` **没有导出 `MessageBeep`**（编译期直接报找不到）。
改用 `Win32::Media::Audio::PlaySoundW` 播系统别名：

```rust
PlaySoundW(PCWSTR(wide("SystemHand").as_ptr()), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM);
```

代价：`Cargo.toml` 的 windows features 要多开 `"Win32_Media_Audio"`。`window::beep()` 里也只在
`PlaySoundW` 失败时静默（声音不是功能，不该因为编译进不去的 API 让预览流程失败）。

## 83. 无边框弹窗没有系统投影，`CS_DROPSHADOW` 不可用

预览窗是 `WS_POPUP` + 无边框 + `WS_EX_TOOLWINDOW`，`WM_NCCALCSIZE` 返 0 之后**四条边都是客户区**：
既没有 `DwmExtendFrameIntoClientArea` 的暗边，也不会画系统投影。
试过的两条死路：

1. `SetClassLongPtrW(hwnd, GCL_STYLE, style | CS_DROPSHADOW.0)` —— 组合合法、调用成功，本机**完全看不见**。
2. 客户区里套几圈 `FrameRect`（#909090 / #C4C4C4 / #ECECEC）—— 在白底程序旁边像"塑料卡纸"，用户一眼否掉。

正解：**独立的分层窗口**做投影，`z 序` 压在预览窗之下：

- `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE`；
- 每像素 `alpha = SHADOW_ALPHA * t^2`（`t` = 到内框的归一化距离，平方让边缘更快消失）；
- `UpdateLayeredWindow` 上屏，窗口尺寸 = 目标窗口外扩 `SHADOW_MARGIN`；
- 预览窗移动/改尺寸时 `sync_shadow()` 跟一次。

客户区自己再画 **1 px `#C8C8C8` 发丝边**负责"边界清楚"，投影负责"立体感"，两件事分开做。

## 84. `UpdateLayeredWindow` 的 `pptDst` 必须传 `None`

`UpdateLayeredWindow` 的 `pptDst` 是"新的屏幕位置"。传 `Some(&POINT::default())` 会**把窗口挪到 (0,0)**，
症状是"预览窗好好的、阴影跑到屏幕左上角"。位置交给 `SetWindowPos` 摆好之后，`pptDst` 一律传 `None`。

## 85. 空格的"收起"有两条路径，拦一条会漏

1.0.10 加"阻止关闭"锁时只在 `toggle()` 里拦，实测 6b/6c 两条断言当场挂：
热键回调 `on_hotkey()` 在"当前没有选中项"时会**直接收起**，根本不走 `toggle()`。
规则：所有"收起预览"的入口必须收敛到同一个判定 `close_blocked(how)`——
`toggle` 的同文件分支、`toggle` 的空选中项分支、`on_hotkey` 的空选中项分支、`WM_QLR_ESCAPE`。
`×` 按钮与托盘「退出」是**显式意图**，不拦。

## 86. 跟随选中项的轮询要先问前台类名，再动 COM

`selection::current_selection()` 会走 COM（`IShellWindows` / `FindWindowSW`，桌面还要 3 轮重试），
400 ms 一次地调会在后台把 CPU 拉起来。正解是两级短路：

```rust
if !hotkey::foreground_is_shell() { return; }          // 前台不是资源管理器/桌面 → 直接跳过
let picked = selection::current_selection().first();   // 才动 COM
```

并且跟随中遇到**不支持的文件要静默跳过**（不响铃）：用户按住方向键扫过一串文件时，
每个不支持的文件都"叮"一次是不能接受的；响铃只在**用户主动按空格**时给。

## 87. 拖边改尺寸只认"按下时原始矩形 + 累计位移"

增量累加（`每次 dx` 直接叠加到当前矩形）看起来更自然，但会和"最小尺寸 clamp"打架：
把左边一路拖过右边之后，每次移动都先被 clamp 掉一部分，累计误差不可逆，窗口会"粘住"。
固定基准的算法：

```rust
let (x0, y0, r0) = state.resize_from;  // 按下时的鼠标屏幕坐标 + 窗口矩形
if edges.left   { r.left   = (r0.left   + (x - x0)).min(r.right - MIN_W); }
if edges.right  { r.right  = (r0.right  + (x - x0)).max(r.left  + MIN_W); }
// top/bottom 同理，最后 resize_to(hwnd, r.left, r.top, w, h)
```

松手（`finish_resize`）后必须把 `base` 更新成新客户区、`zoom` 复位 1.0，再 `request_render`——
否则位图会按旧基准缩放，看起来"改了窗口但内容比例还是老的"。

## 88. 热区要用"客户区坐标"，光标要用"屏幕坐标"

`WM_SETCURSOR` 与 `WM_LBUTTONDOWN` 里判热区用的是客户区坐标，但 `GetCursorPos()` 是屏幕坐标，
必须 `- window_rect().left/top` 换算；反向地，`resize_to` 只吃屏幕坐标。
混用一次的典型症状是"要精准点在边上才变指针，差十几像素就失效"。
## 89. 顶栏里"谁挨着谁"只能由 `chrome_rects()` 一处决定

1.0.11 只是把页码框和「锁」换个位置，却差点改三处：绘制顺序、点击命中、悬停判定。
规矩是**所有矩形只在 `chrome_rects()` 里算一次**，其余函数全部按名字取（`rects.pin` / `rects.page` / …）；
`paint_chrome` 的按钮循环只关心"画哪个字形"，不关心"排第几"。
换顺序时同步改两件事就够：`chrome_rects()` 里谁减谁的宽度，以及那条钉住顺序的单测断言。
## 90. 浮层窗口必须"谁改尺寸谁同步"，再加一道每帧兜底

投影是独立的分层窗口，它的矩形**不会**跟着预览窗自动变。1.0.10 只在显示/拖动/拖边时同步，
漏了"缩放改窗口尺寸"这条路径，于是缩小图片后外面留了一圈比窗口大的灰框
（中心不变 ⇒ 四边均匀露出，看起来像"多了一层边框"）。

两条规矩：

1. **改窗口矩形的函数，末尾立刻 `sync_shadow()`**（`set_zoom_to` / `finish_resize` / `move_window_by` / `show_preview`）；
2. 绘制入口（`repaint`）再兜一次。`sync_shadow` 内部按尺寸缓存 alpha 位图，
   尺寸没变时只是一次 `SetWindowPos`，代价可以忽略——"每帧调一次"比"记得在十个地方调"可靠得多。

## 91. 窗口位置记忆：只记位置不记尺寸，落盘只放在显隐边界上

用户量好一个窗口位置，最忌讳"下次打开又跑回屏幕中央"。三条要点：

1. **只记位置**。尺寸是内容的函数（原图 50% / 880 阅读宽度 / 用户拖边结果），
   位置是人的习惯。两者混在一起存，换文件时必然互相打架。
2. **"窗口开着"时一律以它现在的位置为准**，不要读存档——跟随选中项换文件、
   连按空格换内容都会重新走 `show_preview`，读存档就会跳回旧位置。
3. **落盘只放在显隐边界**（收起 / 退出）。拖动每帧调 `remember_position()` 只更新内存，
   写盘会变成拖一次写一次 JSON。
4. 存档坐标必须过 `clamp_into`：换显示器后记下的点可能在工作区外，直接用等于把窗口弄丢。

## 92. 尺寸记忆要按格式分开，且只记"用户改过"的

一条可以被用户当 bug 报的坑：窗口尺寸只记一份。

- 文本 880 px 阅读版式、图片原图 50%、PDF 页宽比例，三者差一个数量级；
  混成一份记忆就会看到"1200 宽的窗口里嵌着 631 宽的页面"（硬留白），
  或者"小图外面一圈白边"。**按 `format::Kind::name()` 分开记**。
- 只记"用户改过"的尺寸（拖边 / 缩放）。把"首次按内容算出来的尺寸"也记下来，
  一张 8000×6000 的大图就会把之后所有图片的初始尺寸顶到工作区上限，
  "按原图 50% 开窗"的设定等于失效。
- 读配置时丢掉手改坏的值（0、负数、比任何显示器都大），并夹回工作区。

## 93. 投机预渲染：闸门按"便宜的先过"排序，槽位只要一个

- 闸门顺序就是开销顺序：先 `foreground_is_shell()`（一次 `GetClassNameW`），
  再 `current_selection()`（COM 枚举，几毫秒），最后才是渲染。反过来写，
  一个只把程序挂在托盘的用户会每分钟被我们摸几十次 COM。
- **只留一个槽**：用户选中的永远只有一个文件；N 个槽 = 把内存花在不会被看到的文件上。
- **算前算后各查一次"还要不要"**：预热是几十毫秒的活，这期间用户完全可能已经换文件了；
  算完再查一次，过时就丢弃（日志 `PREWARM 丢弃（算完已过时）`）。
- **尺寸算术必须与开窗共用**（`window_size_for()`）：两边各写一份，只要有一处漂移几像素，
  预热结果就永远打不中槽 —— 而且失败得很安静（只是"没变快"）。
- 预热的对象只能是**内置查看器**：插件是第三方代码，不能在用户没要求时执行。

## 94. 日志级别断言要用 `-cmatch`：PowerShell 的 `-match` 不区分大小写

- 配置行里有 `prewarm=off`，用 `-match 'PREWARM'` 判断"关档后没有预热日志"会**假失败**。
- 同类坑：`-match 'HIDE'` 会被 `hide_on_click` 之类的小写词命中。凡是拿大写标记词做断言，一律 `-cnotmatch`。

## 95. 测量脚本不要删正在写入的日志，改用"行号切片"

- 宿主持着日志句柄，`Remove-Item` 之后它继续往**已删除的 inode** 里写，脚本只会读到空文件，
  所有测量都变成 `-1` / "数据不足"，看起来像功能没生效。
- 正确做法：`$mark = (Get-Content $log).Count`，之后只看 `$lines[$mark..]`。
  要清空就让宿主先退出（`--quit` / `Kill`），再删文件、再启动。

## 96. 枚举型配置项要自定义反序列化，别让一个拼写错误打回整份配置

- `#[serde(deserialize_with = ...)]` + 手动 match：未知值落到默认档并 `log_warn`，
  而不是让 `Config::load` 整体失败、静默把日志级别/窗口尺寸/快捷键全打回默认。
- 判据：手改 `config.json` 写一个 `"prewarm": "瞎写"`，其余字段必须原样保留（有单测钉住）。
## 97. `MessageBeep` 不在 windows crate 里，崩溃/提示音走 `PlaySoundW`

- `windows` crate 的 `Win32::UI::WindowsAndMessaging` 没有 `MessageBeep`（不在它的元数据里）。
- 用 `PlaySoundW(PCWSTR(w!("SystemHand")), None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM)`
  播系统"严重错误"音；要在 `Cargo.toml` 的 windows features 里加 `Win32_Media_Audio`。
- `SND_SYSTEM` 让声音走系统通知会话，不会因为前台静音而丢。

## 98. `MiniDumpWriteDump` 的 cfg 门要三个 feature 一起加

- 只加 `Win32_System_Diagnostics_Debug` 会报
  `no MiniDumpWriteDump in Win32::System::Diagnostics::Debug`（"found an item that was configured out"）。
- 必须同时有 `Win32_Storage_FileSystem` + `Win32_System_Kernel` + `Win32_System_Memory`
  （它的 cfg 是 `all(feature = "Win32_Storage_FileSystem", feature = "Win32_System_Kernel", feature = "Win32_System_Memory")`）。

## 99. 崩溃报告的文件名必须自己消毒

- `utc_timestamp()` 含 `:`，Windows 文件名非法 → `File::create` 直接失败，
  而异常路径里没人看返回值，于是**静默**没有报告（第一次验证时日志里 `dump=false` 就是这个）。
- 修法：白名单 `0-9 A-Z a-z - _`，其余一律换成 `-`；写失败要能在日志里看出来。

## 100. 只能有一个 panic hook：后装的会覆盖先装的

- 曾经在 `run()` 里有一条"把 panic 写进日志"的简易 hook，启动早期又装了带 minidump 的那个，
  结果后者被前者覆盖（或者反过来，取决于顺序）——现象是"日志里有 PANIC，但 crashes 目录空着"。
- 规矩：全程序只有 `crash::install_hook()` 一处；它同时负责日志、txt 报告、minidump。
  想在日志里保留 `PANIC: ...` 文案就在这个 hook 里打。

## 101. `panic = "abort"` 的进程会把日志缓冲带走

- release profile 是 `abort`：hook 里直接写文件（`std::fs`）能落地，但**日志缓冲可能丢**。
  所以崩溃证据不要只依赖 `log_*!`，必须落一份独立文件。
- 同理，`std::panic::catch_unwind` 在 release 里救不回进程（只有 dev/测试档有效），
  写代码时别把它当"沙箱"用；真正隔离要等进程外插件。

## 102. WMI 起进程不继承 PowerShell 的环境变量

- `Invoke-CimMethod Win32_Process::Create` 用的是 WMI provider 的环境，不是调用者的。
  所以要注入测试用环境变量，必须借 `cmd.exe`：`cmd /c "set X=1 && exe ..."`。
- **cmd 的引号有两层坑**：① `set X=1 && ...` 会把 `&&` 前的空格算进值里（值变 `"1 "`），
  代码里读环境变量必须 `trim()`；② `cmd /c "脚本.cmd" "arg"` 这种"第一个参数带引号"的形式
  偶发什么都不做就退出，稳定写法是**双层引号**：`cmd /c ""脚本.cmd" "arg1" "arg2""`。
- 最稳的是把 "设变量 + 启动" 写进一个 `.cmd` 批处理，只传参数进去。

## 103. 自动化验证"进程崩溃"类行为，要先保证没有残留实例

- 单实例转发会让"新进程"只把请求丢给老宿主然后以 0 退出：
  脚本看到的"进程消失了"是转发造成的，不是崩溃；此时日志/崩溃目录都不会有你想要的东西。
- 规矩：`Stop-Qlr` 必须**等到进程真的消失**（轮询 `Get-Process` 直到空，而不是 `Kill` + 睡 400 ms），
  并加一条 `C0 启动前没有残留实例` 的断言。
- 另外 `panic = abort` 的进程只活几十毫秒，150 ms 的轮询会整个漏掉——观察窗口要 ≤ 50 ms，
  或者干脆只看"崩溃目录有没有东西"。

## 104. 长稳压测的内存判据：看私有字节，别只看 RSS

- Windows 堆在密集分配/释放后会保留已提交页面，RSS 涨几 MB 不等于泄漏
  （实测 12.9 → 18.0 MB，重启后回到 12.9）。
- 真泄漏先体现在 **GDI / USER / 句柄**（`GetGuiResources` + `HandleCount`）与**私有字节**上。
  三条一起判，再加一条"重启后回到基线"，并允许 +8 MB 的堆保留余量。
- `GetGuiResources` 要 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)`，
  且进程可能有"转发请求"的短暂双实例，取进程时要 `Sort-Object StartTime | Select-Object -First 1`。

## 105. 直接依赖某个解码库时，版本必须与 `image` 依赖的那个一致

- 为了"逐行解码"直接 `use png`，锁文件里已经有一份 `png`（`image` 拉的）。
  自己写一个不同的 major/minor 会编译出**两份** `png`：体积翻倍、类型不兼容、
  而且很难看出为什么"用了新 API 却报找不到"。
- 做法：`cargo tree -i png` 看现有版本，`Cargo.toml` 里写同一个大版本（本例 `png = "0.18"`），
  并在注释里写明"版本必须与 image 依赖的一致"。

## 106. `png` 的 `info.color_type` 是**文件里写的**色型，不是解码后的色型

- 设了 `Transformations::EXPAND` 之后，索引色/低位深会被展开成 RGB(A)，
  但 `reader.info().color_type` 仍然是 `Indexed` —— 照它算"每像素多少字节"会整体错位，
  表现在画面上是斜条纹 / 颜色乱掉。
- 正确做法：`let (out_color, _) = reader.output_color_type();` 用输出色型算通道数。
- png 0.18 的 `Reader::next_row()` 直接借出一行切片（`Row::data()`），不再需要自己备缓冲；
  它的编码器**不能生成隔行 PNG**（没有 `set_interlaced`），所以"隔行拒绝"这条分支只能靠真实文件验，单测覆盖不到。

## 107. 大图降采样：宁可"逐行边解边缩"，不要"整图解码再缩"

- `image` 的解码器是整图解码：48MP PNG = 192 MB 缓冲，最后只留 4 MB 的预览图。
- 自己按行解码 + 面积平均累加到目标尺寸，常驻内存只与**目标尺寸**有关（4 MB 量级）。
- 累加器只要一行的宽度：读一行 → 累加进"当前目标行" → 目标行变了就 `flush` 并清零，
  这样连"整张目标图的 f32 累加缓冲"都不用备（否则 1200×900×4×4B ≈ 17 MB）。
- 判据：`_bench/measure-bigpng.ps1` 里"峰值 Private 增量"必须落在目标画布量级（个位数 MB），
  而且耗时不能比整图解码更慢（省掉两趟大内存搬运后通常更快）。

## 108. 页缓存的 key 必须与"渲染请求"逐字段一致

- 现象：缓存写进去了、命中率却是 0。日志里写的是 `631x924`、读的是 `631x894`——差 30 px 正是顶栏高度。
- 根因：开窗时按**整窗尺寸**投渲染请求，翻页时按 `view_size()`（客户区 − 顶栏）投请求，两条路各算一次尺寸。
- 规矩：**同一份"要渲染多大"只能有一个算法**。1.3.0 把开窗的请求尺寸改成 `(宽, 高 − reserve)`，
  与 `view_size()` 对齐，缓存 key 才对得上（`pagecache::PageKey` 是精确匹配，差 1 px 就不命中）。
- 判据：`_bench/verify-pagecache.ps1` 的 C1/E2 两项——开窗后再翻回来必须命中。

## 109. 页缓存要 LRU + 字节上限，且"单页超限就不进缓存"

- 一页 631×893 BGRA 是 2.25 MB，随手翻十几页就是几十 MB；没有上限的话"看个 PDF 吃掉 200 MB"。
- 上限 64 MB、`VecDeque` 头最久未用、`get()` 命中后挪到队尾。
- **单页大于上限时直接不缓存**：否则一页就把别人全挤掉，命中率反而更差。
- 换文件时 `pagecache::clear()`：缓存是按路径记的，旧文档的页继续占内存没有意义。

## 110. 预取要跟着"预渲染档位"走，缓存建档不跟

- 相邻页预取属于投机行为，用户把预渲染设成"关"就该完全不动；
  **但"当前页算完就存进缓存"不算投机**（那一页本来就要算），所以关档后翻回去仍然命中。
- 判据：`verify-pagecache.ps1` 的 E1（关档后无 `PAGECACHE 预取`）与 E2（关档后仍命中）。
- 预取只做前后各一页：用户翻页是循序的，一页够用；整本预取会跟"真正要看的那一帧"抢 CPU。

## 111. GPU 呈现（D3D11）在同机上量不出收益，先不做

- 五期原计划 5a 是 D3D11 flip-model + 关垂直同步 + `ALLOW_TEARING`。
- 实测数据（1.3.0，i5-12400F 集显）：631×893 页面 `PAINT` 与 `RENDER` 同一毫秒完成（< 1 ms），
  993×559 位图同样 0–1 ms；4K 图 `PAINT` 从未触发过"≥8 ms 才打印"的慢路径。
- 结论：**GDI 的 `StretchDIBits` 在我们这个尺寸上已经不是瓶颈**，GPU 呈现最多省下 0–1 ms，
  却要新增 D3D 设备/交换链、处理"分层阴影窗口 + 截图（`PrintWindow`）可能变黑"的兼容问题。
- 记录在这里是为了留证据：将来若真做 4K/8K 大图平滑平移，再回头看这条。

---

## #112 上一帧缓存的 key 必须带文件戳

`FrameKey` = 路径 + **mtime** + **文件大小** + 页号 + 渲染尺寸 + 放大标志。
少任何一个都会出错：

- 少了文件戳：编辑器保存后重开，会拿旧位图冒充新内容（用户会以为"预览不刷新"）。
- 少了渲染尺寸/放大标志：缩放态与适应态互相命中，画面会被裁一刀。
- 少了页号：PDF 第 1 页顶替第 5 页。

**同一个坑踩第二次（1.8.3-fix）**：`PageCache` 的 `PageKey` 当初就少了文件戳，预览中文件被覆盖后
翻页/翻回会直接命中旧像素（`crates/qlr-app/src/pagecache.rs`）。现已补 `mtime`/`len`，并有单测
`stale_stamp_does_not_hit` 钉住。**结论：凡是"缓存到磁盘内容"的 key，都必须带文件戳**——
`FrameKey`、`PageKey`、以及将来任何解码/排版缓存，一个都不能少。

## #113 `with_state` 不可重入：闭包里别再调 `with_state`

`with_state` 底层是普通 `std::sync::Mutex`，**在闭包里再调一次就是自己锁自己**（死锁，不 panic）。
症状：进程卡在某一步，日志停在上一行，看起来像"启动卡住"。
规矩：**进闭包之前把要用的值全部取出来**，闭包里只做写入。

## #114 标记抓取（`extract_between`）的 open 标记不要自带 `>`

`extract_between` 的实现是"找到 open → 跳到它后面第一个 `>` → 取到 close 之前"。
所以 open 要写成 `<v`（不带 `>`）；写成 `<v>` 时，跳过的那个 `>` 是 `</v>` 的 `>`，
结果整段被吞掉——表现为"xlsx 里字符串有、数字没有"。

## #115 xlsx 的两种字符串存法都要管

- Excel 自己写：`xl/sharedStrings.xml`，单元格是 `<c t="s"><v>下标</v></c>`。
- openpyxl 等库默认写：**行内字符串** `<c t="inlineStr"><is><t>文字</t></is></c>`，**没有 sharedStrings.xml**。

只读共享字符串表 → openpyxl 生成的文件在插件里显示成一张空表。
另外单元格分隔要按 `<c`（不带空格）切：`<c>` 没有属性、`<c r="A1">` 有。

## #116 插件导出函数的 clippy 硬要求

`crate-type = ["cdylib"]` + `#[unsafe(no_mangle)] pub unsafe extern "C" fn` 时：
- 每个 `unsafe fn` 都要有 `# Safety` 文档段（`clippy::missing_safety_doc`，`-D warnings` 会拦）。
- GDI 的 `DeleteDC` / `DeleteObject` 返回 `BOOL` 且 `#[must_use]`，要 `let _ = ...`。
- 声明 `const _: QlrPluginRenderFn = qlr_plugin_render;` 把签名钉在编译期（改 ABI 时立刻报错）。

## #117 IPreviewHandler 必须给一块独立子宿主窗口

系统预览处理器拿到 `SetWindow(parent, rect)` 之后会 `GetClientRect(parent)` 自己铺满。
把**主窗口**交出去，它会把顶栏一起吃掉（症状：顶栏变白、标题消失）。
做法：`window::create_child_host(parent, rect)` 建一个 `WS_CHILD|WS_VISIBLE` 的子窗口，
只把这块区域交给处理器；窗口尺寸一变就 `move_child_host` + `SetRect`。

## #118 IPreviewHandler 的 DoPreview 必须等窗口可见

在隐藏窗口（`ShowWindow` 之前 / `SW_HIDE` 状态）上调用 `DoPreview()`，处理器会等一个
永远不会到来的激活消息，**UI 线程直接卡死**，任务管理器里是"未响应"的幽灵窗口，只能杀进程。
顺序必须是：`show_at(...)` → `open_shell_preview(...)` → `sync_shell_rect()`。

## #119 IInitializeWithFile 在 UI::Shell_PropertiesSystem

`windows` crate 里 `IInitializeWithFile` / `IInitializeWithStream` 在
`Win32::UI::Shell_PropertiesSystem`，不在 `Win32::UI::Shell`；查 CLSID 还要
`Win32_System_Registry`。该版本没有 `IInitializeWithItem`，只走文件路径这一条就够了。

## #120 预览处理器会自己吞滚轮

`IPreviewHandler` 是别人家的窗口，不认我们的 `WH_MOUSE_LL` 那套路由。
做法：`window_from_point(光标)` 拿到光标下的真实窗口，不是主窗口就
`post_wheel(target, delta, 屏幕坐标)` 转给它——`WM_MOUSEWHEEL` 的 lParam 是**屏幕**坐标，
不是客户区坐标（这一点和 `WM_MOUSEMOVE` 相反）。

## #121 1:1 拷贝不要用 HALFTONE

`SetStretchBltMode(HALFTONE)` 要做颜色修正，代价按**纹理大小**算；而拖动/平移每帧都在
`paint_bitmap_at` 里 1:1 贴图，等于每帧白烧一遍插值。
判断 `dw == sw && dh == sh` 就走 `COLORONCOLOR`（纯拷贝），只有真正缩放时才 `HALFTONE` + `SetBrushOrgEx(hdc,0,0,None)`。

## #122 CS_HREDRAW | CS_VREDRAW 会让每次改尺寸整窗重画

这两个类样式是给"用 GDI 直接画界面"的程序用的：尺寸一变就 `InvalidateRect` 整个客户区。
我们的客户区是几 MB 的位图，重画一次就是几十毫秒。预览窗不需要，`register_class` 一律传
`style: WNDCLASS_STYLES(0)`。

## #123 压缩包的目录条目可能不存在

`zip` 里"目录"只是**可选**条目：Windows 资源管理器压缩、python `zipfile` 都不写。
按 `entry.is_dir()` 统计目录数会得到"0 个文件夹"，而文件路径里明明有层级。
做法：目录数按**路径前缀**去重统计，目录树也从前缀推（见 `qlr-plugin-office` 的 `tree_lines`）。
## #124 IPreviewHandler 的 Unload 不能放在同步消息处理里

`ShellPreview::drop` 会 `Unload()` + `DestroyWindow`。如果这个 drop 发生在 `WM_COPYDATA`
（别的进程 `SendMessage` 同步等我们）的调用栈里，UI 线程会卡死：**窗口留在屏幕上、正文变白、日志断在
`收到请求`、进程还在但不响应**。
做法：`retire_shell_preview()` 把句柄挪进 `SHELL_TRASH`，`PostMessage(WM_QLR_INVOKE)` 回到自己的消息循环里再卸。
顺带：`hide_preview` 必须**先隐藏窗口**再交句柄，否则中间会闪一帧白窗。

## #125 跟随轮询会和拖动抢 UI 线程

`selection::current_selection()` 要枚举 `IShellWindows` 并重试 `FindWindowSW`，几十毫秒是常态。
它在 400 ms 计时器里跑、和拖动/改尺寸共用 UI 线程时，表现就是"窗口跟不上鼠标、过一会儿才追上来"。
做法：计时节流 + **拖动/改尺寸期间直接跳过轮询**，并给 >40 ms 的情况记 `SLOWSELECT`。

## #126 分层投影窗口要节流同步

投影是独立的 `WS_EX_LAYERED` 窗口，`SetWindowPos` 每次都要走 DWM。拖动时每帧同步会让主窗口掉队。
做法：拖动热路径最多 8 ms 同步一次，松手时强制对齐一次。

## #127 pwsh 里别用 -Command 传中文脚本

带中文注释的脚本塞进 `pwsh -Command` 会被控制台代码页搞坏（`ParserError` + 乱码，行号还对不上）。
一律 `WriteAllText` 成 `.ps1`（UTF-8 无 BOM）再 `pwsh -File` 跑。
## #128 持锁调"也要锁同一把锁"的函数 = 自锁死

1.7.3 的压缩包列表视图黑屏就是这个：`paint_archive()` 拿着 `archive_slot` 的 `MutexGuard`
去调 `archive_rows()`，后者第一行也要 `archive_slot().lock()`。`std::sync::Mutex` 不可重入，
于是 UI 线程**永久阻塞**——表现是窗口一片黑、点哪儿都没反应、日志停在最后一条 `wm=0x000F`。
做法：铁律改成"**锁内只拷字段，放锁之后再调下一层**"。读 `paint_archive` 的第一段代码当模板。
自查手法：`grep` 一遍被 `*_slot()` 包住的那几行，只要里面出现了另一个会加锁的函数名就有问题。

## #129 窗口在屏幕外时，`PrintWindow` 抓回来的是"混合帧"

排查黑屏时被这个坑了二十分钟：截图里名字列是新的、大小/时间列还是上一帧的。
根因不在绘制——窗口有一半在屏幕外（1920 屏，窗口 rect 1510..2390），Windows 只画**可见部分**，
`PrintWindow` 拿到的表面就是"新画的部分 + 陈旧的部分"。
判据：`GetWindowRect` 的 `right/bottom` 超出 `GetSystemMetrics(0/1)`，或 `WindowFromPoint` 在窗口内的点返回别家窗口。
做法：自动化截图前先把窗口挪回主屏（`scripts/verify-archive.ps1` 里的 `Normalize-Position`）；
看到"一半新一半旧"的截图先量窗口矩形，别先怀疑绘制代码。

## #130 GDI 的 `DrawTextW` 不做字体回退，彩色 emoji 会画成豆腐块

列表里的 📁/📄 在 `TextStyle::Normal` 下全是空框。做法：只用几何符号（▾ / ▸）与文本，
文件类型靠后缀区分；要真图标就得 `DrawIconEx` + 自备位图，别指望 emoji。

## #131 `WS_CLIPCHILDREN`：不写它，父窗口的底色会擦掉子窗口的像素

系统预览处理器（PowerPoint/Word）是画在**子窗口**上的。`create_preview_window` 少了
`WS_CLIPCHILDREN`，我们每次整窗填底色都会把子窗口的像素一起抹掉，然后处理器只在
真正"有脏区"时才重画——表现是"翻页后画面还停在第 1 页、只零星重画几块"，极像翻页失效。
做法：预览窗样式恒为 `WS_POPUP | WS_CLIPCHILDREN`（0x8000_0000 | 0x0200_0000）。
判据：用 `EnumChildWindows` 列出子窗口，若内容区明明有子窗口却"画不出来"，先查这个样式。

## #132 想吃掉处理器区域的鼠标，就 `EnableWindow(FALSE)`——但要等首帧落地

Office 预览的子窗口铺满内容区，鼠标在**窗口边缘**按下时事件会进到子窗口里，我们收不到，
于是"拖边改窗口大小"对 Office 文件彻底失效（用户反馈）。
做法：`DoPreview()` 之后约 400ms（等首帧画完）`EnableWindow(宿主子窗口, FALSE)`，
此后 `WindowFromPoint`/点击一律回落到预览窗自己；处理器**照样渲染**，也照样认
`PostMessage(WM_KEYDOWN, VK_NEXT)`（这就是 PPT 翻页能接管的物理基础）。
两个坑：① 立刻禁用会让内容区**一直是白的**（`DoPreview` 只是"开始准备"）；② 禁用后
`WindowFromPoint` 永远返回预览窗，靠它"判断光标在哪个子窗口上再转发"的代码全部失效，
滚轮必须改成直接投给处理器里"面积最大的那个后代窗口"。

## #133 顶栏标题错乱的根因是**时序**，不是取值

`show_preview` 里"记下文件名"必须发生在**显示窗口之前**。因为后面 `DoPreview()` 是跨进程
COM 调用，STA 上会泵消息，期间到达的 `WM_PAINT` 会真的跑一遍 `repaint()`；那时 `last_path`
还是上一个文件，顶栏就按旧名字画了一帧，而这之后没有任何 `invalidate` 去纠正它——
旧标题会一直留在屏幕上，直到用户滚动/缩放/碰顶栏。
做法：`with_state(|s| s.last_path = target.clone())` 放在 `window::show_at` 之前；
验证脚本靠日志顺序断言（`标题栏 ← X` 必须在 `SHELL 预览已接管` 之前）。
顺带：非 PDF 的长文件名曾被无条件扣掉页码框（约 220px）导致 `DT_END_ELLIPSIS` 截半、
窄窗（240px）甚至算出反向矩形让标题整条消失——页码框按 `chrome.page.is_some()` 才让位。

## #134 换文件时"不再需要处理器"也要收尸，否则旧子窗口盖在新内容上

`open_shell_preview()` 只在"这次也要用系统预览处理器"时才会把上一个处理器 retire 掉。
于是从 docx/pptx/xlsx 切到 zip / 图片 / 文本时，处理器的子窗口会**留在预览窗里继续盖着**：
用户看到的是「顶栏是新的文件名、正文还是上一个文件」；拖动/改大小时那片残留由别人的进程
按旧尺寸重绘，还会出现竖条纹（1.7.5 用户报的"拖动就这样"）。
做法：换文件时，只要这次不走处理器（`!shell_wanted`）就先 `drop_stale_shell_preview()`；
压缩包分支是**提前 return** 的，容易漏——那里也要调一次。
自查：`EnumChildWindows(预览窗)` 在"切到 zip 之后"必须为 0。

## #135 跟随选中项：90 ms 轮询 + 线程直接叫醒 UI

以前是"跟随线程先睡 300 ms 再查 → UI 侧 400 ms 计时器取结果"，最坏情况白等 **≈700 ms**
（实测 419 ms 平均 / 440 ms 最差）。两个数都要改：

- **发现**要快：窗口开着时线程每 **90 ms** 摸一次（收着时 250 ms，只为投机预热）；
  睡眠要扣掉本次查询的开销，否则查询 30 ms 就变成 120 ms 一圈。
- **通知**不要等计时器：线程一发现"UI 显示的不是这个文件"就 `PostMessage(WM_QLR_FOLLOW)`，
  UI 立刻切。计时器退化成兜底（同时负责预热）。
- 别对同一个路径反复通知：`last_path` 与"已通知过"两个条件都满足才投消息，
  否则"不支持"的文件会每 90 ms 抖一次消息。
- 查询本身也要省：`IShellWindows` 按线程缓存（`CoCreateInstance` 每次几毫秒），
  再用"上次命中的 browser"直接取一次选区（同一窗口里换文件的命中率极高），
  失效（切标签/窗口关了/空选区）才走完整枚举。

实测（真按键 `SendKeys Down` 改选中项，日志时间戳算差）：**平均 41 ms，最差 72 ms**（4 轮）；
同一脚本在旧二进制上是 **平均 419 ms、最差 440 ms**。

## #136 换文件的"装帧"：先冻像素，旧内容留一会儿

用户反馈"Office 预览切换时偶尔跳回那个占位页面、割裂感重"。原因是 `DoPreview` 是跨进程的，
要 130–260 ms，这期间旧处理器已经卸掉、新的还没画，整窗重画就露出我们自己的文字占位页。
两层处理：

1. `hold_frame`：换文件时只画顶栏那一条（`window::paint_chrome_strip`），内容区像素不碰
   ——窗口类背景刷是空的、`WM_ERASEBKGND` 返回 1，没画到的地方自然保持原样；
   `TIMER_SHELL_INPUT`（首帧落地）到点解除。
2. `shell_cover`：旧处理器先不卸，`SetWindowPos(HWND_TOP)` 顶到同级最上层继续盖着，
   `TIMER_SHELL_SWAP`（260 ms）到点再卸。

注意：Office→Office 时 Office **自己**会把旧处理器的窗口拆掉，所以那几十毫秒里剩下的白底
是 Office 的首帧延迟，不是我们的占位页了（抓帧对比：137 ms 一帧是空白 Word 窗，
199 ms 就是正文）。

## #137 `IPreviewHandler::DoPreview` 之后**不能立刻再进 COM**（Excel 直接卡死）

Excel 的预览器是 OLE 就地激活对象。`DoPreview()` 返回后我们马上去
`SetWindow(host, rect)` 去对齐尺寸 —— 实测**整个进程卡死**：`Responding=False`，
日志停在 "SHELL 预览已接管"，用户看到的就是"占位页不动 + 滚动条全废"。
Excel 在激活过程中要向容器（我们）同步请求，而我们是发出调用的那一方，自己等自己。
做法：**子窗口矩形在 `open()` 之前就算好**（内缩/铺满都提前定），打开之后不要碰
`SetWindow`；真要改尺寸（拖边、缩放）也只能等它画完（轮询 `visible_area` 之后）。
判据：`Get-Process qlrust | Select Responding` 为 False，且日志停在 takeover 那行。

## #138 Office 预览要"可激活"才有滚动条，但滚轮仍可能不动

Word/Excel 的预览对象只有**容器能被激活**时，滚动条拖动、选区这些才响应。
我们的预览窗是 `WS_EX_NOACTIVATE`（为了不抢资源管理器焦点），于是 Excel 的滚动条
"看得见、点不动"。做法：**只在打开不接管输入的系统预览前**清掉 `WS_EX_NOACTIVATE`
（`window::set_activatable`），图片/文本/压缩包/PPT 保持不抢焦点。
已解决：拖动滚动条（实测生效）。
**未解决**：Excel 的**滚轮**——钩子放行、`PostMessage(WM_MOUSEWHEEL)`、`WM_VSCROLL`、
`VK_NEXT` 全试过都不动；而资源管理器自己的预览窗格里同一个文件能滚
（对照截图 `_bench\drag\pane-after.png` 滚到了第 25–50 行），说明差在宿主激活状态/焦点，
下一步候选：把焦点交给 Excel 的子窗口，或读 UIA 的滚动条 range 后自己设值。

## #139 `SetFocus` 不能持锁调（焦点切换会把消息泵回自己 → 自锁死）

`WM_ACTIVATE` 里拿着 `STATE` 锁调 `SetFocus(子窗口)`，Word 预览实测**整个进程卡死**，
Windows 事件日志记 `Application Hang`（1002）后强杀。原因不是 `SetFocus` 本身跨进程失败，
而是焦点切换会同步把激活/焦点相关消息**泵回我们自己的窗口过程**，重入的处理器再去拿
同一把 `std::sync::Mutex` —— 非重入锁，自己等自己（和 #128 同一个根，换了入口）。
做法：**句柄只在锁内取出，`SetFocus` 在锁放开之后调**；再加一个 `thread_local` 重入闸门
（`IN_FOCUS_TRANSFER`）避免"激活 → 转交焦点 → 再激活"来回套娃。
判据：点一下 Office 预览窗 → `Get-Process qlrust | Select Responding` 变 False，
日志最后一行是 `wm=0x0006`（`WM_ACTIVATE`）。

## #140 `WM_MOUSEACTIVATE` 返回 2 = `MA_ACTIVATEANDEAT`，会吞掉第一次点击

实测：未激活的预览窗上第一次按下 → 只收到 `WM_MOUSEACTIVATE` + `WM_ACTIVATE`，
**收不到 `WM_LBUTTONDOWN`**，于是拖边改大小"第一次没用、第二次才行"。
`MA_ACTIVATEANDEAT(2)` 的语义就是"激活并**丢弃**这次鼠标消息"，我们要的是
`MA_ACTIVATE(1)`（激活，且消息照发）。四个值：1=`MA_ACTIVATE`、2=`MA_ACTIVATEANDEAT`、
3=`MA_NOACTIVATE`、4=`MA_NOACTIVATEANDEAT`。

## #141 `IMediaSourceReader::SetCurrentPosition` 的 `guidtimeformat` 不能传 NULL

MSDN 说传 NULL 表示"100 ns 单位"，但本机 `mfreadwrite` **直接解引用**它 →
`STATUS_ACCESS_VIOLATION`（`seek` 视频必崩）。传 `GUID::zeroed()`（等价 `GUID_NULL`）
即可，官方样例也是这么写的。二分定位靠临时探针 `examples/probe_stream.rs`（已删）：
零 `PROPVARIANT` + `GUID_NULL` 成功，`std::ptr::null()` 必崩。

## #142 COLORREF 是 `0x00BBGGRR`，写颜色别按 RGB 顺序想当然

`AUDIO_FILL_RGB` 第一版写 `0x004A90D9`（想表达 #4A90D9 蓝），实际画出来是**橙色**：
低位字节是红。要 #4A90D9 得写 `0x00D9904A`。写不对称的颜色常量时在注释里标明目标色值。

## #143 视频走"位图通道"时，进度条要留出来（`reserve_bar`）

`paint_bitmap_fit_window` 铺满整个内容区 → 每一帧都把底部 52 px 进度条擦掉
（表现为"进度条闪一下就没了"）。做法：`window::picture_area(area)` 先扣掉
`audio_bar_rect`，`paint_bitmap_fit(..., reserve_bar: bool)` 按需用它；
另外整窗重画（`paint_overlays`）也必须补画进度条，否则通道切换时又丢。

## #144 本机 MCI 播不了 mp4（视频只能出画面，没有声音）

实测三种类型名：`type mpegvideo` → `MCIERROR=277`（"初始化 MCI 时发生问题"）、
`avivideo` → `296`、auto → `277`；而 `type MPEGVideo` 打开 wav 是 OK 的（说明类型名有效）。
结论：**视频播放不能走 MCI**，只能用 Media Foundation 解帧自绘（1.7.9 的做法），
要出声得再上 `IMFMediaSession` + EVR 或 WASAPI。

## #145 改窗口大小：处理器要 SetRect，但**必须等输入同步呼叫退栈 + 全程不持锁**

症状（用户 1.8.0 报）：「窗口伸缩会引起白边」——把 docx/xlsx 预览拉宽，右边留一条空白。
根因：Office 预览是 OLE 就地激活对象，它自己建的子窗口（`EXCEL9 → EXCEL7`）不会跟着我们的
宿主长大；1.7.2 时代走插件位图渲染所以没这问题。
三个坑，按踩的顺序：
1. WM_SIZE / WM_LBUTTONUP 里直接调 IPreviewHandler::SetWindow/SetRect → 被拒
   `HRESULT(0x8001010D)` = `RPC_E_CANTCALLOUT_ININPUTSYNCCALL`（那时还在输入同步呼叫里）。
   做法：window::post(hwnd, ipc::WM_QLR_SHELLFIT)，等这条同步呼叫退栈再动 COM。
2. 投递消息里**持锁**调 SetRect → **整进程卡死**（事件日志 Id 1002 Application Hang）。
   SetRect 会把消息泵回我们自己的窗口过程，重入再拿同一把 `Mutex` = 自等（#139 那一族）。
   做法：`with_state(|s| s.shell_preview.take())` 取出句柄 → **锁外**调 → 再放回去。
3. 想改用"改完大小重开一次预览"绕开 → 能用但**不该用**（用户明确否掉：慢、费资源）。
   现在这条路只是让处理器重新排版，不 `DoPreview`、不丢页码、不闪。
验证：`big-sheet.xlsx` 拉宽 760→1040→1040x660，右缘纯白 78.5%（未改尺寸基线）/78.8%/79.7%
= 白边消失；`docx` 正文铺满整宽；进程 `Responding=True`、无新 1002 事件；
Excel 滚轮 / 横向滚动条拖动 / Shift+滚轮 全 True。

## #146 改窗口大小时投影窗口要自己跟一次

投影（`QLRust.ShadowWindow`）是另一个分层窗口，不会随预览窗的 `SetWindowPos` 自动走。
只改窗口不同步投影 → 用户看到"画框和阴影对不上"（1.8.0 用户截图）。
做法：`WM_SIZE` 里调 `sync_shadow_with(true)`（拖动中限流 8 ms），`finish_resize` 里
再 `sync_shadow()` 精确对齐一次。实测 1040x660 的窗口配 1072x692 / 偏移 -16 的投影 = 一致。

## #147 Excel 预览"看得见、点不动"：焦点只到 EXCEL9 容器，要用 `IPreviewHandler::SetFocus`

症状（用户 1.8.1 报）：「Excel 焦点聚焦到预览窗口的时候，鼠标左键无法选中目标单元格」。
排查：`EXCEL9/EXCEL7/NUIScrollbar/NetUIHWND` 全部 `en=True`（输入没被禁），`WindowFromPoint`
返回 `EXCEL7`，但日志里只有 `wm=0x0021`（WM_MOUSEACTIVATE）、之后没有 `WM_LBUTTONDOWN`；
`GetGUIThreadInfo` 显示线程焦点停在**容器层 `EXCEL9`**，画表格的 `EXCEL7` 从未拿到 UI 激活。
向 `EXCEL7` 投 `WM_LBUTTONDOWN`/`WM_LBUTTONUP` 也没用（点击前后像素差 0）——合成消息不行。
做法（`ShellPreview::set_com_focus()` → `IPreviewHandler::SetFocus()`）：
1. `WM_ACTIVATE` / `WM_SETFOCUS` 里调 → `0x8001010D`（输入同步呼叫里，COM 出不去）；
2. `WM_MOUSEACTIVATE` 里调能成功，但 COM 泵消息会**吃掉这一次点击**（用户要连点两下）；
3. 最终：`WM_MOUSEACTIVATE` 只 `LRESULT(1) // MA_ACTIVATE` 不抢焦点；在
   `TIMER_SHELL_INPUT`（处理器内容占到 50%、已退栈）里调一次 `focus_shell_content()`
   （内部先 COM SetFocus、失败再退回 `window::focus_child`）。**第一次点击就选中**。
另一个前提：`take_over_input()`（`EnableWindow(FALSE)`）只能给 PPT；给 Excel/Word 用会把
所有子窗口一起禁掉，同样点不动（1.8.1 起按 `shell_owns_input` 分流）。

## #148 图片/视频：锁**窗口比例**，不是给图片做等比留白

用户 1.8.1 原话：「图片类型取消窗口的拉伸缩放，且窗口比例固定预览图片比例，不能破坏图像撑满窗口」。
1.7.8 的做法（`paint_bitmap_fit` 等比居中留白）方向错了：用户要的是**窗口本身**只能按素材
比例改大小，内容永远铺满。做法：
- `State.media_aspect`（`宽/高`）：`show_preview` 对 `Image | Video` 记下来，`hide_preview` 清；
- `window_size_for` 走 `media_window_size(work, aspect, width, bar)`（超工作区先压高再反算宽）；
- `on_resize_move` 走 `clamp_media_resize(rc, edges, aspect, bar)`：只拖上下 → 高度驱动，
  其余宽度驱动；拖左/上边时对边不动，只拖上下时水平居中；
- `repaint` 的 `Canvas::Bitmap` 只对 `Svg | Video` 走 `paint_bitmap_fit`，**图片走铺满**。
- `bar` = 视频底部进度条 `window::AUDIO_BAR_H = 52`（算内容高必须扣掉，否则比例会偏 0.05+）。
实测（`scripts/verify-mediashape.ps1`）：图片 `1.778 → 1.777 → 1.778`、视频 `1.778 → 1.777 → 1.778`。

## #149 交给系统预览处理器时不要留文字占位页

用户 1.8.1 报：「Excel预览窗口打开的时候我还是看到了一个占位页面」。系统处理器冷启动要
几百毫秒到 1 秒多，这期间我们画的是"文件信息 + 正在渲染…"那一页，观感像卡住。
做法：`show_preview` 里 `if shell_candidate(target) { lines.clear(); }` —— 交给处理器的类型
连文件信息页都不画，窗口先空着等首帧（`SHELL_SWAP` 的 cover 机制保证不闪白）。

## #150 图片/视频：连"拖边改大小"也不要，缩放交给滚轮

用户 1.8.2 原话：「把图片和视频的窗口伸缩功能去掉，滚轮对窗口进行缩放就足够了」。
1.8.1 做的是"窗口比例锁成素材比例"（拖边仍可，但只能等比），用户觉得多余——
看细节用滚轮缩放就行，窗口每张图大小不一样反而烦。
做法：
- 新增 `resizable_kind(kind) -> bool`（`Image | Video` 为 false），`resize_margin()` 对它们
  **返回 0**；`edges_at()` 在 `margin <= 0` 时直接返回 `ResizeEdges::default()`
  （否则 `x <= left && x >= left` 在正好压线时还能抓到一个 0 宽的边）。
  `WM_SETCURSOR` 与 `WM_LBUTTONDOWN` 都用同一个 `resize_margin`，所以光标也不会变成双向箭头。
- 窗口大小只在打开时按素材比例定一次（`media_window_size`）；`clamp_media_resize` 留作兜底
  （系统 `SetWindowPos`/DPI 变化时别把内容拉变形），`on_resize_move` 里那条分支保留。
- **最大化**这类"外部改大小"仍会发生：图片在 `window_aspect_differs(hwnd, w, h)`（比例差 >2%）
  时退回 `paint_bitmap_fit` 等比居中，其余时候铺满。
验证：`_bench\noresize-probe.ps1` —— 图片 `707x428` 拖右/拖下后仍是 `707x428`，滚轮前后画面差
**56.48%**（能缩放）；视频 `1109x706` 拖边不变。`scripts\verify-mediashape.ps1` 新增两条
"拖右边/拖下边不改窗口大小"（`640x390 / 640x442` 前后一致），**13 PASS · 0 FAIL**。
注意：**视频的滚轮是快进/快退**（一格 5 秒，1.7.9 的既定行为），不是缩放。

## #151 MCI 不认带 `..` 的路径，单测夹具路径必须先 `canonicalize`

发布准备时把单测夹具回退路径换成 `env!("CARGO_MANIFEST_DIR")` 拼 `../../../../qlrust-dev/compare`
（为了不再写死开发机绝对路径），结果 `qlr-platform` 的 3 条 audio 测试（`aliases_are_unique_so_two_players_coexist`、
`open_reads_duration_of_wav_fixture`、`seek_and_position_are_milliseconds`）在**全量**运行里失败，
单独跑 `cargo test -p qlr-platform audio` 又全过；报错是 `AudioPlayer::open` 返回 `None`
（`第一个会话应能打开`），不是"文件不存在"。

根因：`mciSendString` 的 `open "<path>" alias ...` **不接受含 `..` 的路径**（同样的文件换成
`QLRUST_MEDIA_FIXTURES` 的绝对路径就能打开）。修法：`fixture()` 命中文件后先
`std::fs::canonicalize(&path).unwrap_or(path)` 再返回。
教训：**任何传给 MCI 的路径都必须是解析好的绝对路径**；顺便，`canonicalize` 也能消掉 8.3 短名与符号链接的差异。

## #152 拍视觉基线必须先把 exe 复制到"中性目录"，否则会拍到托盘失败的 toast

症状：同一套 exe、同一份夹具，`scripts\baseline-shot.ps1` 在仓库目录
（`<桌面>\DSH\quicklook-rs\target\release`）跑出来 **text 截图多一个顶栏气泡**
（「托盘图标没加上：后台常驻，qlrust.exe --quit 可退出」），`baseline-diff` 报
`text DIFF 7580 px 最大通道差 200`，看着像 1.8.3 的视觉回归；把 exe 复制到
`<桌面>\qlr-ab\base` 再拍就 5/5 SAME。

根因：仓库/工作目录里的可执行文件会被打上 **Low Mandatory Level** 标签，低完整性进程给 explorer
加托盘图标会被 UIPI 拒成 `0x80070005`；1.8.3 起"托盘失败"改成**第一次显示窗口时弹一条顶栏 toast**
（不再起线程弹模态框，见 `app.rs::notify_tray_failure_once`），而基线脚本第一张恰好是 text，于是
toast 进了基准图。这是环境噪音，不是绘制差异。

修法（脚本已内置，别绕开）：
- `scripts\baseline-shot.ps1` 默认把 `qlrust.exe` + `pdfium.dll` + 插件复制到
  `<桌面>\qlr-ab\base`（可用 `-NeutralDir` 改）再拍，并清掉该目录的 `UserData`；
  想复现"低完整性 + toast"的样子才加 `-NoNeutral`。
- 同时加了**尺寸稳定**判据：show 之后窗口还会被缩放/自然尺寸路径改一次大小，早 200 ms 截会拍到
  "小一号的中间态"（实测同一套 exe 两次跑出 `814x488` 与 `1589x924`）。现在要求连续两次
  `GetWindowRect` 一致才截；截完再比一次矩形，变了就丢掉重拍（最多 3 次），仍在变就直接报错——
  宁可脚本失败，也不往基准目录写中间态。
- 刷新基准的固定流程（1.8.3 起）：备份 `baseline\before` → 用脚本重拍 → 立刻再拍一次
  `baseline\after-check` → `baseline-diff -A baseline\before -B baseline\after-check` 必须 5/5 SAME。

教训：**跑任何"像素级"脚本之前先问一句"这个进程在当前目录里能不能加托盘"**；环境降级会通过
1.8.3 新增的 toast 混进画面。

### #52 `dpi::enter` 不许缓存 hwnd：`if CURRENT == hwnd { return }` 会自锁

症状：把一个窗口从 100% 屏拖到 150% 屏，字号/行高/顶栏高度全按旧 DPI 画，而且**永远**不恢复。
根因：缓存以 hwnd 为键，判断"同一个窗口就直接返回"。跨屏时 hwnd 没变、DPI 变了，于是永不重查；
而"该失效的条件"补不完（跨屏、改缩放、RDP 重连都会变）。
修法：`enter(hwnd)` 每次都调 `GetDpiForWindow`（用户态 O(1)，内核侧已有缓存），只缓存 **DPI 值**，
值变化时才清字体缓存（`FontSet::clear()`）并 invalidate。
数字：`GetDpiForWindow` 一帧几十次的成本在微秒级，`bench.ps1` 的连续 200 帧重绘项可作回归门禁。

### #53 `GetGUIThreadInfo` 的 `cbSize` 必须手填，否则失败长得像"没在打字"

症状：前台明明在输入框里打字，判据却返回 false，空格照样被吞。
根因：`GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() }` ——
若写成 `let mut gti = GUITHREADINFO::default(); gti.cbSize = ...`，clippy 会拦；
而**忘记填**（`cbSize = 0`）时 API 直接失败，返回 false，和"前台确实没在打字"完全无法区分。
规矩：这个结构体的 `cbSize` 与 `MONITORINFO` / `OSVERSIONINFO` 一样，是入参不是出参，
必须显式赋值并加注释；判失败时按"不在打字"处理（宁可吞键，也不能让钩子超时被摘）。

### #54 判断"在打字"不能用 `DirectUIHWND` / `SysListView32`

症状（若这么写）：资源管理器里所有预览都失效。
根因：Win11 文件列表本身就是 `DirectUIHWND`，且**永远处于焦点**；把它当"编辑框"就等于
把空格热键整体禁用。
规矩：只认真正的编辑框类（`Edit` / `RichEdit20W` / `RichEdit50W` / `RichEditD2DPT`）。
首选判据仍然是 caret（`hwndCaret` 非空），类名只作兜底；并记录"哪一级命中"（`text_focus_level`），
否则换一台系统版本就不知道退化到哪一级了。


## #153 早停省时间可以，但**不能让界面上显示的数字变成假的**

`markdown.rs` 加了 `layout_capped(lines, max_out)`：首屏只需要 400 行时不再把 8 MB 全文排版
一遍（356 ms → 16 ms）。但 `html.rs` 同一套改法**必须放弃**——HTML 的状态行报的是"全文共 N 行"
（**排版之后**的显示行数），排到一半就再也算不出 N；Markdown 报的是源文件行数（`raw.len()`），
才不受早停影响。试过 `total_lines = if capped { max_lines }` 硬凑，单测
`long_document_is_truncated_by_budget` 立刻红（断言 50、实得 10）——这条单测就是为这个坑留的。

判据：**早停之后凡是还要显示给用户看的"总量/总数"，必须来自不需要全量计算的源头**
（源文件行数、`metadata().len()`、索引计数）；拿不到就别早停，或者把界面措辞改成
"已显示前 N 行"。省几十毫秒不值得让预览开始撒谎。

## #154 热循环别按字节下标取像素，但也别急着上 SIMD

`scale.rs::downscale_exact` 原本逐字节 `src[...]` 取值再拼成像素，4K→3178 一档 51.4 ms。
改成整行切片 `&src[y*sw*4..(y+1)*sw*4]` + 按输出列的 `band` 切片 + `band.chunks_exact(4)`
+ 行内局部 `[u32; 4]` 累加器（原来每个源像素都要读改写一次输出缓冲），同一档 46.1 ms，
48MP→3178 100.6 → 71.2 ms。**纯标量，没有手写 SIMD。**

两条经验：

- **先量再猜**：这一档省 5 ms，而"少解码一档"省 105 ms——批次二的收益大头始终在缓存上，
  不在指令级。别一头扎进 SIMD。
- **朴素基线必须留着钉**：改写后要有"与另一种实现逐像素相同"的单测
  （`downscale_matches_image_crate` 对着 `image` 的 `thumbnail` 逐字节比），否则这类优化
  出问题只表现为"某些尺寸下颜色差一点"，肉眼基本发现不了。
- 累加器的量级心里要有数：`acc` 只在**一个源行的一个列带**内累加（≤ 带宽 × 255），
  跨行的 `sums` 是**一个输出像素覆盖的块内所有源像素**之和（≤ 块面积 × 255，块面积 =
  源像素数/输出像素数，真实图片只有个位到几百），`u32` 绰绰有余；末尾的 `.min(255)`
  是沿用原实现的防御性钳制，不是必需。

## #155 每处缓存各自的上限是**加法**，不是上限；要有一本总账

1.8.3 结束时进程里同时住着四笔内存，各自守着自己的常量、互不知情：

| 谁 | 常量 | 位置 | 上限 |
|---|---|---|---|
| 源图档位缓存 | `CACHE_LIMIT_BYTES` | `crates/qlr-render/src/source_cache.rs` | 64 MB |
| PDF 页缓存 | `CACHE_LIMIT_BYTES` | `crates/qlr-app/src/pagecache.rs` | 64 MB |
| 上一帧位图 | `LAST_FRAME_MAX_BYTES` × `LAST_FRAME_CAP` | `crates/qlr-app/src/app/render.rs` | 24 MB |
| PDF 文档槽 | `DOC_SLOT_MAX_BYTES` | `crates/qlr-render/src/pdf.rs` | 256 MB |

加起来 ≈ 408 MB，再叠一帧 32 MP（`MAX_RENDER_PIXELS`，≈128 MB）就能摸到 500 MB——
而每个常量单独看都很合理。**症状**：用户报"预览器占内存"，谁都觉得"我这项没超"。

修法：`crates/qlr-render/src/budget.rs` —— 一本 256 MB 的账（`LIMIT_BYTES`），
`try_reserve(n) -> Option<Permit>`，`Permit` drop 即归还（**不要 `mem::forget`**）。
三处缓存的策略统一为：

1. 先满足自己的上限（保证"只有这一项在用时"能吃饱）；
2. 再向总账申请额度；
3. 拿不到就继续淘汰自家条目；自家空了还不给 → **不缓存**（缓存只影响快慢，不影响对错）。

细节：`pdf::with_document` 换文档时必须**先 `*held = None` 放掉旧文档再申请**，
否则"旧文档还占着额度"会把同尺寸的新文档挡在门外（自己挡自己）。
观测入口是日志每帧一行的 `MEM used=..MB cap=256MB`，别再加第二套计数。

## #156 单测别碰全局账——把账做成可实例化的 `Budget`，靠生命周期还账

`budget.rs` 第一版是 `static USED: AtomicUsize` + `reset_for_test()` + 一个测试互斥锁。
结果：并行跑的 `source_cache` 用例会**莫名**拿不到额度（`cargo test` 默认多线程），
报出来的原因看起来像"缓存逻辑坏了"。

改成结构体就能同时满足两边：

- `pub struct Budget { used: AtomicUsize, limit: usize }`；
- `pub fn try_reserve(&self, n) -> Option<Permit<'_>>`，`Permit<'a> { budget: &'a Budget, bytes }`，
  `Drop` 里 `fetch_sub` —— 归还靠**借用的生命周期**证明，不需要 `reset`；
- 生产代码用 `static GLOBAL: Budget = Budget::new(LIMIT_BYTES)` + 模块级薄包装；
- 单测各开一本 `Budget::new(小上限)`（如 `the_three_caches_fit_or_the_big_document_stays_out`
  直接 `Budget::new(233 MB)`），彼此完全不共享。

顺带一条：`checked_add` 写成 `let next = used.checked_add(bytes)?;` ——
先写 `if let Some(..) = .. else { return None }` 会被 clippy 的 `question_mark` 拦下。

## #157 先量再改：空闲 CPU 只有 0.05% 时，"降频优化"只是给自己加的风险

结构评审把"空闲唤醒降频"（`FOLLOW` 400→1500 ms、`WATCHDOG` 250→1000 ms）列为 P2。
实测量法：预览窗开着、什么都不做，30 s 后读进程 CPU 时间——**15.6 ms**（单核 0.05%），
而且这还是 debug 日志开着（30 s 记了 331 条 `wm=0x0113`）时量的。

结论：**不做**。省下的是零头，代价是"选中项跟随"变迟钝、挂死发现从 250 ms 拖到 1 s。
留下判据：**给"定时器/轮询"类优化立项前，先量住空闲 CPU 或唤醒次数**；
没有数字的"应该会更省"不算理由（对照 #154 的"先量再猜"）。
量法：`Get-Process` 的 CPU 秒数差值，或 `_inbox\idle-cpu.ps1` 这类探针（**不进仓库**）。

## #158 顺序消费的东西别先攒成 `Vec`；逐字符 `push` 是 8 MB 文档的隐形税

两处都是 1.8.3 遗留的"看起来没问题"的写法，8 MB 的 HTML 上合计吃掉 40+ ms 和 46 MB：

1. **词法先攒后消费**：`tokenize(src) -> Vec<Tok>` 把 96 万个 token 全建出来再交给排版。
   排版（`Builder`）严格顺序消费、从不回看，`Vec` 完全是多余的中间态：
   结构体本身 967933 × ~48 B ≈ 46 MB，每个标签名还要各 allocate 一个 `String`（近百万次小分配）。
   换成 `for_each_token(src, |tok| …)` + 复用一个标签名缓冲，**38.1 → 10.2 ms**。
   - 借用怎么给：`fn for_each_token<F>(src: &str, f: F) where F: for<'a> FnMut(Tok<'a>)`
     ——标签名借的是循环里的局部缓冲，必须 HRTB 才能过编译；`Tok` 的变体要用 `&'a str` 而不是 `String`。
   - 双缓冲/复用 `String` 的时候注意非 ASCII：`for b in raw.bytes() { push(b as char) }`
     会把 UTF-8 拆成 mojibake，先 `raw.is_ascii()` 分流。
2. **文本逐字符入缓冲**：`for c in s.chars() { self.buf.push(c) }` 对 8 MB 正文就是 800 万次
   `push`（每次都查容量）。改成按"非空白段"整段 `push_str`：ASCII 空白按字节判，
   遇到非 ASCII 字节才解一个 `char` 问 `is_whitespace()`（U+3000 全角空格也得算空白）。

**测量的纪律**：这台机器单次 `Instant` 测量抖动 ±6 ms，单独测第 2 项时数字落在噪声里。
所以：① 基准里每个阶段跑 3 遍取最好；② 只在"两项合起来"这一级下结论
（`layout 122.7 → 74.8 ms`、`render_with(head,400) 120.7 → 87.1 ms`）；
③ 别把一次跑出来的小差异写进提交说明（对照 #154 / #157）。

## #159 一行文字拼三次 = 每行三次分配；把它压成一次，8 MB 文档省 24%

**症状**：HTML 8 MB（23 万显示行）排版 `head` 400 行要 87 ms，其中"落行"这一段占了 56 ms，
比词法（10 ms）和预处理（9 ms）加起来还多五倍。

**根因**：`emit_line`/`flush` 每落一行做了三次分配 + 三次拷贝：

```rust
let body = std::mem::take(&mut self.buf);        // ① 把缓冲搬走，下一行要重新扩容
let text = body.trim().to_string();             // ② 再拷一份（只为去掉首尾空白）
let line = format!("{prefix}{text}");            // ③ 拼前缀，又一次拷贝
self.lines.push(clip(&line));                    // ④ truncate_chars 里 s.to_string() 再拷一次
```

23 万行 × 3～4 次分配 = 近 80 万次小分配，全在排版热路径上。

**改法**：

1. `trim()` 只借不拷——`let text: &str = self.buf.trim();`，靠字段级借用分离（`self.buf`
   不可变借、`self.lines` 可变借，编译器允许），落完行再 `self.buf.clear()` 复用容量，
   不要 `mem::take`（那会把容量丢掉，下一行又得扩容）。
2. 拼行只做一次分配：`clip_line(prefix, text)` 先用 `char_indices().nth(预算)` 算出截断点，
   `String::with_capacity(prefix.len() + cut)` 一次建成，超预算才补 `…`。
   **截断语义必须与 `text::truncate_chars` 逐字符一致**，为此留了 `clip_line_matches_truncate_chars`
   做等价性断言（含 `prefix` 自己就超长的边界）。
3. 表格行同理：`collect::<Vec<_>>().join()` 改成循环 `push_str`。

**实测**（release，8 MB 夹具）：layout 全量 74.8 → 51.2 ms，`render_with(head, 400)` 87.1 → 62.9 ms；
叠加 #158 的流式词法，这条路径从最初的 120.7 ms 降到 62.9 ms（−48%）。

**推广**：凡是"容器里存一堆 String、每行现拼"的地方（Markdown 的 `layout`、代码高亮的断行结果），
都按这个顺序检查：能不能借（trim/切片）→ 能不能复用缓冲（`clear()` 而非 `take()`）→
最后才是一次性 `with_capacity` 拼装。`Vec<String>` 的 `push` 本身不贵，贵的是每行那几次小分配。

## #160 `SLOWPAINT` 不含折行——"滚一下卡"要先给折行加计时，别急着猜离屏缓冲

**症状**：大文本滚动时肉眼可见地顿，但 `app.log` 里的 `SLOWPAINT` 一片安静（都是 3–6 ms）。

**根因**：绘制路径上是两段截然不同的工作——"把原始行折成显示行"（`wrap::push_wrapped`，
每行要多次 `GetTextExtentPoint32W` 量宽，单次约 21 µs）与"真正画字"（`DrawTextW`）。
`SLOWPAINT` 只包住后者。折行一帧能吃掉 12 ms，日志里却看不见，
于是很容易把锅甩给离屏缓冲、双缓冲、DWM——那些都不是原因。

**做法**：在绘制循环里就地量：

```rust
let wrap_started = Instant::now();
let measured = std::cell::Cell::new(0usize);// 量宽次数（闭包里累加）
// …折行…
let wrap_ms = wrap_started.elapsed();
log_debug!(SCOPE, "WRAP … · 量宽 {} 次 / {:.1} ms · 缓存命中 {}/{}（存 {} 条）");
if wrap_ms >= Duration::from_millis(4) { log_warn!(SCOPE, "SLOWWRAP …"); }
```

三个字段各有各的用处：**量宽次数**说明是不是"量得太多"（→ 二分/缓存），
**耗时**说明总量，**折出多少行 / 吃掉多少原始行**说明这次折行值不值（长段落 vs 短行差 7 倍）。

**推广**：任何"用户说卡、日志说没事"的场景，先补度量再动手——本项目已经因此否掉过两个方案
（§6-8 空闲唤醒降频：实测空闲 30 s 只有 15.6 ms CPU；批次二"PDF 每次重读全文件"：合成夹具上
重读只占 0.2 ms）。度量代码留在主路径上，下一个接手的人不用重新怀疑一遍。

## #161 折行缓存要连"只折一行"的结果一起存，否则短行文档命中率为零

**症状**：折行缓存做好了、命中率却一直是 0：

```
WRAP 原文 121425 行 从 20 起，屏幕 29 行 -> 折成 29 行（吃掉 29 原始行）· 量宽 29 次 · 缓存命中 0/203（存 0 条）
```

注意 **`存 0 条`**——不是"存了没命中"，是压根没进缓存。

**根因**：第一版为了省内存，只缓存"折成 2 行以上"的结果（理由听起来很合理：单行的只要 1 次量宽，
存它浪费）。可屏幕上一屏 29 行里 24 行都是"一行放得下"的短行，恰好一条都进不了缓存；
而真正折成多行的长段落，一行占 7 个显示行，一屏只装 4 个原始行，滚一格整屏换掉，
同样命中不了。于是两种情况都是 0%。

**做法**：单行结果也存。代价是每行多一次 `Vec<String>` 克隆（几十字节），
换来短行文档每帧量宽 **29 → 5 次**（`缓存命中 144/203`）；长段落文档依然是 0 命中，
那里的收益要靠算法本身（`fit_prefix` 二分，1359 → 243 次），缓存救不了。

**推广**：判断"要不要缓存"别看**单条命中**的概率，要看**整屏命中**的比例——
滚动重绘的场景里，重复的是"屏上没动的那些行"，它们绝大多数是"一行放得下"的。
调试这类问题一定要把 `存 N 条` 和 `命中 h/m` 一起打出来，否则分不清"没存"和"没命中"。

## #162 注入的键鼠事件会被钩子按设计丢掉——滚轮/键位验不了，只能人手点

**现象**：给 `qlr` 加了表格二维滚动后，想用脚本验"滚轮到底滚没滚"：`SetCursorPos` 到内容区中央 + `mouse_event(MOUSEEVENTF_WHEEL, ±120)`，截图前后 **sha256 完全一致**（`7b36d203…`），连 `SHEET-SCROLL` 日志都没有。

**根因**：`crates/qlr-platform/src/hotkey.rs` 的底层钩子按设计丢弃注入事件——`:589` 有 `if info.flags & LLMHF_INJECTED != 0 { CallNextHookEx }`，键盘侧同样过滤 `LLKHF_INJECTED=0x10` / `LLKHF_LOWER_IL_INJECTED=0x02`（`:765`）。这是**故意**的：防自激（我们重放按键时不希望钩子把自己重放的当成用户输入）。所以任何 `SendInput` 玩法都进不来。

**做法**：`scripts/verify-sheet.ps1` 只验"能出帧 / 解析耗时 / 不 panic / `.xls` 不误判成表格"，滚轮与键位留给人手确认，并在脚本注释里写明原因。别再花时间给自动化脚本加注入通道——要验就先改钩子的注入过滤，那是安全取舍，不是测试问题。

**推广**：凡是"钩子驱动的交互"（滚轮、方向键、拖拽选区、托盘点击）都不要指望注入式自动化；能自动验的是**纯函数**（`sheet_extent`/`sheet_cell_at`/`scroll_clamp` 都有单测）和**窗口首帧**（`PrintWindow` 截图）。

## #163 单测并行 + 固定文件名 = 偶发"一个读一个写"

**现象**：`cargo test -p qlr-render` 偶发失败，`sheet` 模块里 4 个用例都往 `%TEMP%\qlr-sheet-tests\sample.xlsx` 造夹具——`cargo test` 默认多线程并行，A 用例正在 `zip` 读，B 用例 `File::create` 把它截断，于是 `Failed to read from zip`。

**做法**：每个测试用**自己的文件名**（`sample_parse.xlsx`、`sample_styles.xlsx`…），别共用。测试函数里别依赖"上一个测试跑完了"。

**推广**：造夹具的测试一律"一测一文件"；要复用就用 `std::sync::OnceLock` + 全局唯一目录，且只读。

## #164 "看起来像数字"的启发式别把日期/时间吞进去——预览只读，宁给半截文本也不给 `####`

**现象**：`plugin-demo.xlsx` 的日期列是 `t="inlineStr"` 文本（`2026-10-01`），预览里整列显示 `#####`，用户根本看不到日期。

**根因**：绘制端 `looks_numeric()` 的旧实现允许 `-`/`:`/`/` 出现在任意位置（想兼容 `12-3` 这种），于是 `2026-10-01` 被判成"数字"，列宽不够就走 Excel 的 `####` 分支。

**做法**：`-` 只允许作**前导符号**（正负号），`:` 与 `/` 一律判非数字；日期/时间文本落回"文本"路径（右侧空则溢出、有内容则硬裁）。

**为什么与 Excel 不同**：Excel 里日期本质是数字、`####` 是"请拉宽列"的提示，而**预览窗口不能拉宽列**，`####` 等于什么都没给；给半截 `2026-10` 至少还能看出是哪个月。这条是有意为之，别"修正"回去。单测 `numeric_heuristic_matches_excel_intent` 里 `2024-01-05` / `12:30:45` / `2026/10/01` 都在 non-numeric 列表。

## #165 首帧渲染别写死 `page = 0`——状态改了、页号没传出去，看起来像"功能没生效"

**现象**：给表格加上"翻页键切工作表"（`pages` = 工作表数、`page` 初值 = `workbook.xml` 的 `activeTab`）后，
`cargo check` 干净、状态也确实写进了 `State`，但真窗口截图**仍是第 1 张表**，顶栏也没有 `4 / 5` 页码框。

**根因**：`crates/qlr-app/src/app/show.rs` 里两处**首帧渲染**都写死了 `request_render(p, render_w, render_h, 0)`
（正常路径与"系统处理器失败后回退"路径各一处）。`s.page` 后来确实被设成 3，但第一帧早就按 `page = 0`
渲完了，于是用户看到的是第 1 张；`pages` 同理没进到 chrome，页码框自然不画。

**做法**：首帧一律传 `first_page`（PDF 的 `first_page` 仍是 0，行为不变），别再写死常量。

**推广**：凡是"先置状态、再渲首帧"的活儿，**所有首帧入口都要用同一份初值**——本项目里这类入口不止一个
（正常路径、处理器回退、冻帧hold_frame、shell 预览接管）。改状态语义时 `grep request_render` 全过一遍，
别只改看起来"主"的那条路径。

## #166 测试夹具必须"单一真相源 + 幂等生成"，否则会把"文件不同"误诊成"代码 bug"

**现象**：条件格式做完，真机截图和 ignored 测试都显示"色阶跑到了隔壁列、方向还反了"，我据此给
teammate 报了两个 bug（`parse_sqref` 列号差一、`gradient_color` 端点反了）。

**真相**：两个人各写了一个生成 `condfmt-demo.xlsx` 的脚本，产物**同一个路径**；最后一次生成的
那份把色阶写在 `C2:C5`（不是我以为的 `D2:D5`），也没有 dxfs/cellIs。所以"串列""方向反"全是
**读了另一份文件**，解析代码一行没错。两小时排查的根因不是逻辑，是"我没确认磁盘上那份是谁写的"。

**做法**：① 一个夹具只留一个生成脚本（本项目定为 `_bench/condfmt/make_condfmt.py`，幂等重写同一路径）；
② 别人的旧产物改名留档（`condfmt-demo-mine.xlsx`），不再参与验证；
③ 报 bug 之前先 `Get-ChildItem` 看**字节数**是否与脚本输出一致、必要时把关键 XML 打出来。

**推广**：任何"fixture → 截图/断言"的验证链，第一步都是确认被测文件的身份（大小/时间/关键字段），
再谈现象。这与 #163（一测一文件）是同一条原则的两面：**别让同名文件决定结论**。

## #167 `cells` 行优先有序 ≠ 矩形区域连续——单列区域要逐格判列边界

**现象**：`C2:C5` 的数据条比例全偏——`98` 算出 0.0（应为 0.0 但 120 算成 0.0837 也偏）、
`361` 算出 1.0，中间的 143 落在 0.17。看着像"插值公式错"。

**根因**：`Cell` 列表按 `(row, col)` 升序（行优先），所以 `C2:C5` 在数组里**不连续**——
`C2` 后面紧跟的是 `D2`。用"二分找起点 + 连续扫描到终点"取区域，会把 `D2/D3/...` 也算进
min/max，于是分母（区间）被隔壁列的数字带偏。

**做法**：`each_in_range(cells, range)` —— 先按行窗口二分定位，再**逐格判列是否在 `[col0, col1]`**，
命中才收；受 `MAX_CF_CELLS = 100_000` 限制防止异常大区域卡死。

**推广**：凡是"行优先扁平数组 + 二维矩形区域"的场景（条件格式、合并区遍历、批量改样式），
都不能假设区域连续；要么逐格判边界，要么建 `(row, col) -> index` 的索引。

## #168 `<colorScale>` 的 `<color>` 与 `<cfvo>` 按下标一一对应，别按"红=最小"的直觉反转

**现象**：Excel 里 `min → 红、max → 绿` 的色阶，预览画成 `min → 绿、max → 红`，看着"反了"。

**根因**：`<colorScale>` 里 `<cfvo>`（min/percentile/max…）与 `<color rgb=…>` 是**同下标配对**的：
第 0 个 color 给第 0 个 cfvo 的取值点。所以"第一个 color 是红"就意味着"最小值是红"，与直觉的
"红=高/绿=低"无关。openpyxl 3.1.5 的 `ColorScaleRule(start_color, mid_color, end_color)` 也是这么
拼接的（可用 `_bench/condfmt/openpyxl-ref.xlsx` 的 XML 复核）。

**做法**：按 XML 顺序配对、按 `cfvo.resolve(lo, hi)` 得到实际取值点再做线性插值；
**不要**为了"看起来符合预期"反转插值方向——那会让所有真实 Excel 文件的色阶一律画反。

**推广**：OOXML 里凡是"一组取值点 + 一组颜色/样式"并列的结构（colorScale、dataBar 的 color、
渐变填充的 gsLst），默认都是**同序配对**，除非 schema 明确写了下标引用。

## #169 事后 `GetDC` 画的像素，`PrintWindow`/重绘都拿不到——要长期存在的绘制必须进 `WM_PAINT` 的双缓冲

**现象**：表格选中框第一版画在 `paint_sheet` 之后（`BeginPaint/EndPaint` 都结束了），另起 `GetDC` 直接在客户区画 1px 绿框。日志证明算出了正确矩形（`SEL rect (248,179,316,197) content (0,30,858,724)`），但截图与"没选中"时 **sha256 完全相同**（`a6d236dd…`），用户屏幕上也是一被遮挡就没了。

**根因**：`PrintWindow` 与系统的重绘都只重放 `WM_PAINT` 里 `BeginPaint` 拿到的 DC 内容。事后 `GetDC` 画的是"额外涂上去的像素"，既不在双缓冲里，也没有失效区域让它重画。

**做法**：把选中框搬进 `Painter`（`sel` 字段），在 `paint()` 的 `paint_region` 之后、`RestoreDC` 之前画，跟表格内容走同一块离屏位图。同理：任何"要一直看得见"的东西（边框、标尺、水印）都别用 `GetDC` 补画。

**推广**：调试时若截图对不上但日志说"画了"，先怀疑"画的不是同一块 DC"，而不是坐标算错。

## #170 裸启动提示窗别借"占位预览"——`show_preview(None)` 会被 `renderable=false` 直接拒绝

**现象**：双击 exe 想弹个提示窗，第一版实现是 `show_preview(None)` + 定时器收起。结果用户仍然"看不到任何东西"——日志是 `SHOW 拒绝 kind=unsupported target=-`，窗口矩形 `0x0`。

**根因**：`show_preview` 的入口有 `renderable` 闸门，没有目标文件时 `kind=Unsupported` → 直接 `SHOW 拒绝` 返回，既没建尺寸也没画内容；`start_timer` 只是让一个零尺寸窗口存活 3 秒。

**做法**：提示窗自己构造 `Canvas::Text`（`TextDoc{lines, total_lines}`）+ `set_content`，再用 `window::show_at(rect)` 显式给尺寸（`window::natural_rect(work, dpi::px(520), dpi::px(190))`）。

**配套坑**：文本预览会画行号栏和"第 X–Y 行 / 共 N 行"，提示窗里全是噪音。用 `State::tip_mode` 标记，让 `chrome.rs` 的 `plain_doc` 为真（照 HTML/音频那条"排版文档"路径走，gutter=0），并让 `file_title()` 固定返回 "QLRust"（否则标题栏显示借来的假文件名）。定时器收起时要把 `tip_mode` 复位，否则下次按空格会把提示再翻出来。

## #171 `RegisterHotKey` 才是不抢焦点的窗口收 Ctrl+C 的正解；注入的键只能验"投递链路"

**现象**：预览窗是 `WS_EX_NOACTIVATE`，键盘钩子在这类窗口上经常收不到键（用户实测 Ctrl+C 无效，日志里连 `按下` 都没有）。

**做法**：`RegisterHotKey(hwnd, COPY_HOTKEY_ID=0x4C52, MOD_CONTROL, 0x43)`，在 `show` 时注册、`hide` 时注销；`WM_HOTKEY` 里判"光标是否在预览窗内"——不在就把 Ctrl+C 用 `SendInput` 补发出去（`forward_ctrl_c()`），否则会把别的程序的复制吃掉。

**验法**：`keybd_event` 注入的 Ctrl+C 不一定会触发系统热键（取决于注入源与前台），所以自动化只能验"投递链路"——直接 `PostMessage(hwnd, WM_HOTKEY, 0x4C52, 0)` 走一遍 `HOTKEY → SHEET-COPY → 剪贴板`，真按键留给用户手验。


## #172 托盘图标 0x80070005 的真凶是"给 exe 打了 Medium 完整性标签"，不是 `Shell_NotifyIconW` 用法

**现象**：`qlrust.exe` 双击后托盘不出现，日志 `令牌完整性=medium` + `托盘图标创建失败（不影响预览）：platform: 拒绝访问。(0x80070005)`。把 `NIF_ICON`/`NIF_MESSAGE`/`NIF_TIP`、cbSize（936/956/968/976）、窗口样式（`WS_POPUP`/`WS_OVERLAPPEDWINDOW`/show/hide）、uID、`LoadIconW` 真图标、`schtasks /RL HIGHEST`、经 `explorer.exe` 启动……**全部 0x80070005**，一度怀疑 windows-rs 的 `Shell_NotifyIconW` 绑定坏了。

**根因**：托盘 `NIM_ADD` 走 UIPI——**进程完整性级别必须 ≥ 任务栏（Explorer）的级别**。这台机器的 Explorer 是 **High（0x3000）**，而部署脚本用 `icacls qlrust.exe /setintegritylevel Medium` 给 exe 打了 Medium 标签；**文件上的强制性完整性标签会把进程 IL 压到 Medium**（进程 IL = min(令牌 IL, 文件标签 IL)），于是托盘被拒。同一份二进制把标签改成 `High` 后立刻 `IL=0x3000` + `TRAY_OK`（`_bench\trayprobe` 实测）。

**做法**：
- 部署时**不要**给 `qlrust.exe`/插件 dll 设 Medium 标签；从低完整性目录（DSH 工作区是 Low）拷出来的文件，用 `icacls <exe> /setintegritylevel High`。
- 清单保持 `asInvoker`（改 `highestAvailable` 会在 UAC 开启的机器上弹提权框，用户明确不要弹窗）。
- 排查顺序应是"先量真实 IL"（`OpenProcessToken`+`TokenIntegrityLevel`，注意 `PSID` 里 SubAuthority[0] 在 +8 偏移），再怀疑 API 用法。别拿 PowerShell/C# 版 `Shell_NotifyIcon` 的返回值当证据——封送不对时 `hwnd=0` 都能返回 True。

**推广**：任何"系统级 UI（托盘/任务栏/通知）加不上、报拒绝访问"的场景，先查**两边的完整性级别**，而不是先改参数。

## #173 图片预览白边：根子在"开窗比图片大"，绘制端"居中留白"是最后一刀

**现象**：Win11 上"某些图片"预览四周一圈白边（不是纯色背景，是比内容区小的位图被居中放置后露出的 `BITMAP_BACKGROUND_RGB=0x00FFFFFF`）。

**根因链（三处叠加，缺一不可）**：
1. `natural_rect_scaled`（`qlr-platform/src/window/mod.rs:673`）把图片像素 `dpi::px` 放大（150% 屏 ×1.5），还有 `min_scale=max(240/cw,160/ch)` 把小图抬到 **240×160** 最小窗；`media_window_size` 又 `content_w.max(min_window_w())`。→ 客户区常大于位图。
2. 渲染端 `upscale = s.zoom>1.0`（`render.rs`），初始 `s.zoom=1.0` → 图片**不放大**，位图 = 素材像素或更小。
3. `paint_bitmap_at`（`bitmap.rs:233`）先整块 `FillRect` 刷白，再"内容-位图 > FILL_SLACK(4) → 居中 1:1 留白"。→ 白边现形。

**修法（方案B）**：客户区严格 = 图片真实像素 1:1（新 `window::natural_rect_raw`：不 dpi、正常尺寸不抬最小窗、只大图等比缩进工作区 86%）；`window_size_for`/`show_preview` 对 `Kind::Image` 走它；`paint_bitmap_at` 增 `fill:bool`，Image 传 `true`（小于内容也拉伸铺满、不居中）。删掉 `window_aspect_differs` 对图片的"等比居中"判定。（后续 1.15.x 复评又恢复了**极小图最小可读窗**：按短边等比抬到 240×160 口径、受工作区夹持，见 #175；不影响本节"不 dpi、绘制铺满"的结论。）

**验法**：`cargo test -p qlr-app` 的 `image_window_is_one_to_one_pixels_no_dpi_scale`（1280×720 图在 96/192 dpi 下宽都=1280、高=720+顶栏）、`image_large_scales_into_work_area_preserving_aspect`、`image_tiny_gets_min_readable_window_preserving_aspect`（100×80 抬到内容 240×192、保 100:80 比例）。**注意**：方案B 的代价是高 DPI 下窗口物理偏小；若哪天又想要"大图小窗也填满"，别回头改 `natural_rect_scaled`（会重新引入白边），应在绘制端保持 `fill=true` 的条件下只放大渲染盒。

## #174 表格自适应列宽要放平台层量、用 `SheetSizes.col_extra` 回写，别改 xlsx 存的 width

**背景**：表格预览列宽直接取 xlsx 的 `<col width>`（`col_width_px(chars)=chars*7+5`），与真实字体渲染宽度不符 → 文本被截（`2026-10`）、数字列 `####`。

**做法**：`qlr-platform::window::sheet::sheet_autofit(&Sheet)` 用绘制**同款字体**（`FONTS.with(...get(text_style_for(style)))`）+ `GetTextExtentPoint32W` 量每格文字宽，换算成 `col_extra: Vec<(u32,i32)>`（**额外像素**，只加宽不缩窄，`max(0, need-base)`，单列上限 **160**）。**所有非合并格（含 wrap、含表头）都参与列宽测量**（否则 wrap 表头会按窄列宽量高把表头行撑高）。`wrap` 格（**跳过第 0 行表头**）按"最终列宽"用 `DT_CALCRECT|DT_WORDBREAK` 量高给 `row_extra`（单行上限 **90**，表头不自动加高）。`qlr-app::app::render::apply_sheet_autofit` 在 **`set_content` 之后**、锁外算好写进 `s.sheet_col_w/s.sheet_row_h`——这正是 1.9.1 表头拖拽改宽用的同一通道，绘制端 `SheetSizes` 天然认它。

**坑**：
- 测量必须在**平台层**（只有这里有 GDI 字体与 `FONTS`）；`qlr-render` 不能碰 Win32，否则破坏分层（见 AGENTS §3）。
- 只量**存在且未被合并覆盖**的格：`merge_at(row,col).is_some()` 要连左上角一起跳过（`covered_by_merge` 只判"被别的合并区吃掉"，左上角会漏）。
- 只加宽不缩窄（`max(0, need-base)`）：缩窄会让本来正常的列变差；用户口径就是"只加宽不缩窄"。
- **`set_content` 会清空 `s.sheet_col_w`/`s.sheet_row_h`（换文件归零）**：autofit 必须在 `set_content` **之后**调用，否则先算的增量被清掉、`PAINT` 里 `resize=(0,0)`，自适应完全不生效（第一版就踩了这个：真机 `SHEETFIT` 日志有值但画面没变）。
- 图省事别去改 xlsx 存值或 `col_width_px` 常量——那会改变文件语义且影响所有非自适应路径。

## #175 表格自适应要移出 UI 线程并记忆化；极小图要兜最小可读窗

**背景**：`sheet_autofit` 原在 `on_render_done`（UI 线程，`WM_QLR_RENDER` → `boot.rs` 的 `wndproc` 分发）同步跑 GDI：2.3 万格 ~120ms、6 万格 ~300ms，且发生在首帧 `invalidate` 之前、每次松手 resize 重跑 → 卡 UI。

**做法（autofit 移出线程 + 记忆化）**：
- 结果只由「表内容 + 字体度量」决定、与窗口尺寸无关 → `qlr-app::app::render::cached_sheet_fit(&Sheet) -> SheetFit` 按 `FNV1a(内容) + dpi::cpx(1000)` 指纹缓存（`SHEET_FIT_CACHE`，`VecDeque` LRU 8）。
- `request_render`（UI 线程）记 `PREVIEW_DPI = dpi::current()`（`AtomicU32`）；渲染 worker 在 `RESULT.push` **之前**对 `Ok(Canvas::Sheet(doc))` `dpi::seed_thread(PREVIEW_DPI)` 再 `cached_sheet_fit` 预热 → UI 上屏只命中缓存。
- `apply_sheet_autofit` 改为查缓存（未命中回退 UI 内联计算=旧行为，正确性不回归）。DPI/内容缩放变化 → 指纹变 → 重算。

**坑**：
- 渲染 worker 线程默认 DPI=96（未 `seed_thread`），HiDPI 上量出的字宽偏窄 → 必须**先按窗口 DPI seed 再算**；UI 侧 `wndproc_body` 每条消息 `dpi::enter(hwnd)`，`on_render_done` 里 `current()` 就是窗口 DPI，两侧指纹才对得上。
- 预热必须在 `RESULT.push` **之前**：push 之后 UI 可能立刻上屏而缓存还没写，就退回内联计算（又卡）。
- 缓存必须放在 UI 与渲染线程都能访问的 `qlr-app::app::render`（不能塞平台层——平台层没有"窗口会话/当前 DPI"概念）。
- `set_content` 会清 `s.sheet_col_w/s.sheet_row_h`，autofit 仍必须在 `set_content` **之后**（见 #174）。

**图片极小图**：`window::natural_rect_raw` 需保留 `min_scale = max(240/cw,160/ch)` 等比放大（受工作区 `fit` 夹持），否则 16×16 图标开成针眼窗、极端长宽比成条状。仍不 `dpi::px`、客户区保持图片比例、`paint_bitmap_at(fill=true)` 铺满 → 不露白边。

## #176 折行缓存与文本重画：用 `Arc<Vec<String>>` 共享 + LRU 淘汰，别每帧 clone、别满本清空

**背景**：长文档滚动/缩放时 `crates/qlr-app/src/app/chrome.rs` 每帧把折行结果 `wrapped[k].clone()` 逐行克隆、未命中还 `put(...,fresh.clone())` 再整条克隆；`wrapcache.rs` 满 `CAP=512` 且新 key 时 `entries.clear()` 整本清空，超过 512 个折行 key 的大文档会周期性全量重折。

**做法**：缓存值改 `Arc<Vec<String>>`，`put` 返回 `Arc`；绘制侧用模块级 `enum RowText { Shared(Arc<Vec<String>>, usize), Owned(String) }`（`as_str()->&str`）表达"共享行/自有序"，每行 `RowText::Shared(Arc::clone(&wrapped), k)` 零拷贝，只有"预算截断补省略号"那一行才 `Owned`。淘汰改 `Entry{style,rows,used}`+`tick`，满时 `min_by_key(used)` 单条 LRU（`eviction_is_lru_not_whole_wipe` 单测）。

**坑**：`Arc::clone` 只增引用计数、不要 `(*wrapped).clone()` 复制 Vec；省略号行必须 `Owned`（内容与缓存不同，不能共享）；LRU 的 `used` 要在 `get` 命中时刷新，`tick` 保持单调。

## #177 `request_render` 里 `file_stamp()` 只取一次；图片整图解码上限设 50MP

**背景**：`fs::metadata` 是系统调用，`crates/qlr-app/src/app/render.rs` 的 `request_render` 里为了 `is_pdf`/`PageKey`/`frame_key` 各算一次，PDF 一次请求达 3 次；`image_view.rs` 曾设 `MAX_IMAGE_PIXELS=100MP`，整图解码约 7B/px、峰值 600–800MB，且发生在 `budget::try_reserve` 之前（绕开 256MB 预算）。

**做法**：`request_render` 顶部 `let stamp = file_stamp(path);` 复用；frame 用 `pub(crate) fn frame_key_stamped(path,&stamp,page,w,h,upscale)`（`frame_key` 委托它自取戳）。`MAX_IMAGE_PIXELS` 降 50MP（覆盖 4K/8K 截图同时把最坏峰值减半）。PNG>4MP 已走流式降采样，其余格式仍整图解码——这是护栏不是分块解码，极端单图仍可能几百 MB。

## #178 方案B 图片别在 `window_size_for` 里 early-return：会绕掉"尺寸/缩放记忆"

**背景**：1.15.x 图片"白边方案B"为客户区=真实像素 1:1，曾在 `crates/qlr-app/src/app/show.rs:window_size_for` 里对 `Kind::Image` 直接 `return natural_rect_raw(...)`。这样虽保住了 1:1，但**跳过了函数后半段的 `remembered` 尺寸夹取（1.0.14 尺寸/缩放记忆）和 `media_window_size` 比例锁定（1.8.1）**。用户滚轮/右键把图放大到 2×、关掉再开，又退回 100% 真实尺寸（用户报"缩放与记忆模块失效"）。

**做法**：图片只把 **`base`** 换成 `window::natural_rect_raw`（不 dpi 放大、保 1:1 与方案B 口径），**不要 early-return**；让它和别的格式一样继续走后面的 `remembered` 夹取 + `media_window_size(work, aspect, width, bar)` 比例锁定。即"把图片当作 normal 路径里的一个特殊 base"，而不是"单独一条返回路径"。

**坑**：
- `remembered` 由 `set_zoom_to`（滚轮/右键缩放）→`remember_size` 写入 `s.last_sizes`+`config.window_sizes`，是"用户改过的尺寸"，**显示时不算**（否则大图会把之后所有图顶到工作区上限）——`remember_size` 只在缩放/拖边路径调用是对的，别改成显示时也记。
- 恢复记忆后位图按记忆尺寸渲染（放大过的图会略糊，这是"缩放记忆"的应有代价，不是 bug）。
- 记忆按**格式**（`Image`）落盘、不按文件：一旦放大过某张图，之后所有图（含下次启动）都按那个尺寸开——1.0.14 既有语义，若改成按文件记要另设计。
- 改完必须保 `image_window_is_one_to_one_pixels_no_dpi_scale`（`remembered=None` 仍 1:1）、`image_tiny_gets_min_readable_window_preserving_aspect`（最小可读窗）、`image_large_scales_into_work_area_preserving_aspect`（大图 86%）三个断言不变，并新增 `image_remembers_user_zoom_size`。

## #179 滚动条"频闪"= 事后 GetDC 补画；叠加层必须进各路绘制的同一个双缓冲（且光标命中矩形要与绘制区同口径）

**背景**：用户报"拖动右侧滚动条时侧边栏频闪，像渲染问题"。根因=五类绘制入口 `paint_sheet`(sheet.rs)/`paint_page`(docx.rs)/`paint_slide`(pptx.rs)/`paint_bitmap_at`(bitmap.rs)/`paint_list`(text.rs) 都"先整窗铺底→BitBlt/直画→EndPaint"，而滚动条由 `crates/qlr-app/src/app/chrome.rs` 的 repaint 在 `EndPaint` **之后**用另一个 `GetDC` 的 `paint_scrollbar` 补画——两次不在同一帧缓冲，快速重绘（拖动）时槽区先被铺底刷白、再补滑块，肉眼即"频闪"。这就是 #169（"事后 GetDC 画的像素 `PrintWindow`/重绘拿不到，要长期存在的绘制必须进 `WM_PAINT` 双缓冲"）没贯彻到滚动条的后果。

**做法**：给上述五个绘制函数加末参 `overlay: Option<&dyn Fn(HDC, RECT)>`，在 `BitBlt` 前（`paint_bitmap_at` 在 `EndPaint` 前、同一次 `BeginPaint`）用**同一块内存 DC** 回调 `draw(hdc, content)` 把叠加层（滚动条/目录 toc）画进去，整窗一次上屏。调用侧由 `chrome.rs`/`archive.rs` 传 `|hdc,content| paint_overlays_dc(hdc,&layout,content)`（`paint_overlays_dc` 画 toc+滚动条+音视频进度条、不含窗框），叠加后再单独 `window::paint_window_frame(hwnd)` 补 1px 发丝边。文本分支早就是这么做的（`paint_styled_with`/`paint_text_with` 的 `overlay`，1.5.2 注释"消掉侧栏闪"），照抄即可。

**坑**：
- 光标命中矩形必须与**绘制**同口径：表格滚动条画在 `sheet_area(&layout)`（`below_chrome` 扣底部标签栏），`on_chrome_click`/`apply_scroll_y` 也必须用 `sheet_area(&layout)`，否则"滑块按 682px 画、命中/拖动按 718px 算"→滑块偏长、拖到底还差一截。
- `paint_bitmap_at` 无离屏缓冲（直接 `BeginPaint` 的 window_dc），叠加层在同一次 `BeginPaint` 内画即可，别为它单开 `GetDC`。
- 新增 `overlay` 参数后，所有旧调用点（含 `paint_bitmap` 便利函数）都要补 `None` 或实际闭包；PDF 走 `paint_bitmap_at` 时必须传真实 overlay 才能画翻页滚动条。
- 叠加层画进缓冲后，窗框（三条灰边）不在 `paint_overlays_dc` 里，必须另调 `paint_window_frame`。

## #180 「内置/保真」后端偏好别塞进会话锁：用进程级 `OnceLock<Mutex<RuntimePrefs>>`，resolve 各处线程都能无锁冲突地读

**背景**：要做「每格式 内置/保真」开关，最直觉是在 `backend::resolve` 里 `with_state(|s| s.config.backend_prefs…)`。但 `resolve` 被 UI 线程、渲染 worker、预热线程到处调用——在持着 `State` 锁的调用栈里再拿同一把 std `Mutex` 会死锁（不可重入），且后台线程可能根本没有会话。

**做法**：`crates/qlr-app/src/app/backend.rs` 加 `static PREFS: OnceLock<Mutex<RuntimePrefs>>`（只放 `shell_kinds: HashSet<String>` + `shell_for_unsupported: bool`，小、只读）。`pub(crate) fn apply_config(&Config)` 在每次 `Config::load` 后调用（`boot.rs` 启动一次、`on_settings_saved` 热更新一次）覆盖写入；`resolve` 只在 `prefers_shell(kind) && shellpreview::has_handler(path)` 时抢在 Native 前返回 `&SHELL`，无处理器自动回落原生（不留空白窗）。`RuntimePrefs::from_config` 写成纯函数，单测不碰全局、避免并行测试互相污染。

**坑**：
- 偏好配置字段必须宽容反序列化（`de_backend_prefs` 只认 `native`/`shell`，其余跳过），否则手改错一个 kind 会把整份配置打回默认（同 `de_prewarm` 的理由）。
- 别在 `resolve` 里加 `&Config` 参数顺着 7 处调用点传——渲染/预热路径拿不到会话配置；进程级只读缓存最省事。
- `Row::Backend(key,label)` 在 `paint`（`for row in rows`，`row: Row` 拥有）拿到的是 `&'static str`；在 `on_click`（`rows.get()` → `row: &Row`）经 match 人体工学拿到的是 `&&'static str`，取值时要 `*key`/`*label` 再 `get`/`format!`。

## #181 自动更新只「提示 + 打开下载页」，绝不静默自替换；HWND 不进后台线程，搬 `isize` 重建

**背景**：加「检查更新」。当前无代码签名 + 进程内渲染，静默下载并替换正在运行的 exe 风险极高（文件占用写不进去、被 SmartScreen 拦、坏包无法回滚）。所以只做「后台查清单 → 托盘气泡 → 用户点了用默认浏览器打开下载页」，替换仍由用户手动完成。

**做法**：
- 纯逻辑（解析清单/比版本/判到期）放 `qlr-core/src/update.rs`，可单测、零 windows 依赖；网络与打开网址放 `qlr-platform/src/net.rs`（FFI 薄封装）；「何时查、怎么提示」放 `qlr-app/src/app/update.rs`。
- 网络层**手写 `winhttp.dll` 导出**做 GET，不开 `windows` crate 的 `Win32_Networking_WinHttp` feature（为一个几 KB 的清单不值得）；响应体封顶 1MB、默认 8s 超时。
- 清单字段全 `serde(default)` + 别名（`version|tag_name`、`url|html_url`、`notes|body`），自建清单与 GitHub Releases 两种形状都能解析；URL 支持 `http(s)://host[:port]/path?query`。

**坑**：
- `HWND` 不是 `Send`，不能直接 move 进 `std::thread::spawn`。做法：进线程前 `let host_raw = host.0 as isize;`，线程内 `HWND(host_raw as *mut core::ffi::c_void)` 重建（托盘 `notify` 要用）。
- 后台线程别 `with_state` 改会话态（会抢锁、且可能无会话）；记录「上次检查时间」直接 `Config::load(&paths::config_path())` → 改 `last_update_check` → `config.save()`，让「配置只有一个写者」的约定在磁盘层成立。
- `update_manifest_url` 默认空 = 惰性：不填地址就永远「未配置更新源」，发布前必须维护者填或让用户设环境变量 `QLRUST_UPDATE_URL`。
- 别信「查到就自动装」：无签名自替换是更新器最危险的一档；本项目明确只做「提示 + 打开下载页」。

## #182 把既有 `Config` 字段补进设置页时，UI 的「生效时机」说明必须与实际一致

**背景**：补设置项时最容易犯的错，是把一个「启动时读一次」的字段（`hotkey_enabled` 决定是否装热键、`content_scale_percent` 在 `boot.rs` 启动时 `dpi::set_content_percent`）当成「点一下立即生效」展示。用户点完看不到变化，会以为开关坏了。

**做法**：先弄清每个字段真正在哪读：
- `topmost` 每次 `show.rs` `show_at(...,config.topmost)` 都读 → 下一次打开预览即生效，标注「下一次打开预览起生效」。
- `hotkey_enabled` / `content_scale_percent` 只在 `boot.rs` 启动读一次 → 标注「重启后生效」（想 live 生效得改启动路径，别只想当然）。
- 设置页的新增行统一走 `Row` 枚举 + `layout()` + `paint` + `on_click` + `save_and_close` 五处，缺一处要么不显示、要么点了不保存。
- `save_and_close` 是「重新 `Config::load` 再逐字段覆盖」，新字段必须同时出现在 ①Ui 字段 ②saved 元组 ③destruct ④`config.xxx=` 四处，漏一处就静默丢改动。

**坑**：
- 数值档位（如内容缩放 自动/100/125/150/200）做成「点一下换档」比自由输入更省心；用 `const PRESETS` + `cycle` + `label` 三个小函数，配一个「走一圈回到起点」的单测。
- 加 Header 会改变 `layout_has_one_row_per_category_header` 的期望值（`Category::ALL.len()+N`），别忘同步 +1。

## #183 文件变更自动重载＝轮询 mtime → show_preview 重开，不要另写增量刷新

**背景**：给「自动重载」做增量刷新要按格式各自处理（文本改行、sheet 重算、docx 重排……），代价大且易不一致。

**做法**：`TIMER_RELOAD`（800 ms）只在 `Config::auto_reload && visible` 时读当前 `last_path` 的 mtime，变了就 `show_preview(Some(path))` 整个重开——复用既有完整预览管线，各格式天然一致。

**坑**：
- 首次看到某文件只记基线（`State.reload_stamp`）、不重载，否则每次开预览都白重画一次。
- 重开会回首页（PDF/pptx 翻页状态丢失）——这是 MVP 取舍，要保留状态得另存 viewport 再恢复，别指望 `show_preview` 自动保。
- 定时器常驻（`start_timer` 一次），靠 handler 判 `config.auto_reload` 空转，别在开关里动态 start/kill timer（多线程/句柄时序易错）。

## #184 设置页两栏＝左分类 + 右单页；超长单栏必须改，别靠滚动条

**背景**：设置项一多（10 个分组）就把单栏窗口撑到 1100+ px，1080p 屏装不下、底部够不到，且原本没有滚动条。

**做法**：`qlr-app/src/settings.rs` 用 `Section{title,rows}` + `sections()` 把分组拆成一页页；平台 `window::paint_settings_two_pane(hwnd,&[SidebarItem],title,&[SettingsRow])` 只画当前一个分类（左栏分类 + 右侧单页）。窗口固定高 `dpi::px(430)`、宽 `sidebar_width()+dpi::px(560)`，不再随项数增长。

**坑**：
- 左栏与内容区命中要各减各的偏移：左栏 `(y - settings_sidebar_padding_top()) / settings_sidebar_item_height()`；内容区 `(y - (settings_padding_top()+settings_title_height())) / settings_row_height()`，否则点错行。
- `Row` 去掉 Spacer/Header 后要 `#[derive(Clone,Copy)]`，命中测试才能 `rows[index].copied()` 再 match。
- 平台 hex 颜色常量不能写 `0x00FA_F8_F7` 这类不等分组（clippy `unusual_byte_groupings` 报错），写成 `0x00FAF8F7`。

## #185 滚动条命中必须优先于「拖边改大小」热区
- 现象：滚动条能滚（滚轮 OK），但鼠标拖滑条"拖不动"。根因：客户区右侧滚动条只有 12px（`scrollbar_w()`），而窗口"拖边改大小"热区 `resize_margin` 默认 8px（`dpi::scaled(hwnd,8).max(dpi::px(6))`），两者在最右侧 8px 重叠。`WM_LBUTTONDOWN` 先 `edges_at` 再 `on_chrome_click`，于是滑条中段（cw-6）被当成拖窗口，只剩内侧 4px 能拖。
- 规矩：命中滚动条要**先于**拖边判断。用 `chrome::scrollbar_drag_at(hwnd,lparam)`（命中区与绘制区同口径：表格用 `sheet_area` 扣掉标签栏），`WM_LBUTTONDOWN` 在 `edges_at` 之前调用它，命中即开始 `scroll_drag` 并 `return`。
- 代价与取舍：可滚动格式不再支持"从右边缘拖宽"，改从左/上/下/角拖；这是有意的（滚动条优先）。
- 验证：`target/shot-scroll.ps1 -File <f> -XOff 6`（点击点落在原来拖不动的滑条中点），看 hash 变化 + 目视页码/行号；pdf/md/toml/docx/xlsx 均通过。

## #186 HTML 富文本：样式在 qlr-render 解析成 runs/boxes，qlr-platform 只负责像素
- **分层**：解析（`html_style.rs` + `html.rs`）只在 `qlr-render`，产出 `TextDoc.runs/boxes`（`InlineStyle`/`LineBox`），可无 windows 单测；绘制（`window::text::paint_rich` + `app/chrome.rs::paint_rich_html`）只在 `qlr-platform`/`qlr-app`。`Canvas::Text` 开头若 `t.runs` 非空即走富文本，否则回退旧的按 `LineStyle` 整行画，二者共存不破坏老路径。
- **颜色**：CSS/`InlineStyle` 的颜色是 `0x00RRGGBB`，Win32 的 `COLORREF` 是 `0x00BBGGRR`。所有送 `CreateSolidBrush`/`CreatePen`/`SetTextColor` 的值必须过 `rgb_to_colorref()`（`(r&FF)<<16 | g | b<<8`），否则红蓝互换（曾把浅黄底画成浅蓝）。
- **坑**：①富文本通道只认 `runs`，表格行等 `runs` 为空的逻辑行会"消失"——`wrap_rich_line` 必须收 `line` 原文、runs 空时用 base 样式画纯文本。②行高仍固定 `cpx(24)`（与旧滚动行数口径一致），不要因字号变化改行高，否则 `wrapped_consumed`/滚动定位全乱。③clippy：`thread_local` 初始化用 `const { RefCell::new(Vec::new()) }`（否则 `thread_local_initializer_can_be_made_const`）；hex 字面量分组要等宽（`0x0000_FF00` 不能写 `0x00FF_00`）；`BlockProps`/`LineBox` 等尽量用结构体初始化而非 `let mut x=Default::default(); x.f=..`（`field_reassign_with_default`）。

## #187 “禁用快捷键”用哨兵字符串 + `Binding::plain(0)`，别用空串/null
- 现象：想把某快捷键调成“关闭”，但 `Hotkeys::binding`/`sanitized` 都把空/非法串回退默认，永远禁不掉。
- 做法：`DISABLED="None"` + `is_disabled(text)`（认 None/无/disabled）；`Hotkeys::binding` 对禁用返 `Binding::plain(0)`，`packed()`→0；`sanitized()` 只在 `!is_disabled(raw) && parse(raw).is_none()` 时才恢复默认。平台 `action_hits` 已用 `Binding::unpack`（`unpack(0)=None`），故 pack=0 天然=“关闭”，**不用改钩子**。
- 坑：设置 UI 要区分三态——`Delete`=禁用、`Backspace`=恢复默认、按新键=改绑；`value_text` 对禁用显示“（已禁用）”，只允许 `Edit::Action` 行被禁用。

## #188 字符切片 `end` 越界会 panic：用 `char_prefix_byte` + 空区间守卫
- 现象：选中整段 span 后预览一点就崩；事件日志 `0xc0000409`，crash 报 `window/text.rs byte range starts at 37 but ends at 0`（release `panic=abort` 直接 abort，`std::panic::set_hook` 被 `crash.rs::install_hook` 覆盖，只能看 `UserData/crashes/crash-*.txt`）。
- 根因：旧 `char_slice(s,start,end)` 用 `end_byte = s.len() - char_prefix(s,end).len()`；`end>=字符总数` 时 `char_prefix` 返回整串 → `end_byte=0`，而 `start_byte>0` → `&s[start_byte..0]` panic。选中整段（`hi==span 字符数`）必触发。
- 做法：`char_prefix_byte(s,chars)=s.char_indices().nth(chars).map(|(i,_)|i).unwrap_or(s.len())`；`char_slice` 取 start/end 两字节，`start_byte>=end_byte` 返 `""`。补越界/Unicode 单测。

## #189 文本选区“可视行→原文字符”在折行文本上是近似；高亮必须画在文字下面
- `qlr-render/src/wrap.rs::push_wrapped_fit` 折行处 `trim_end`/`trim_start` 吞空白，可视行拼回会丢行间空格；故 `GeomRow{char_start,char_len}`（每段在源行 `find` 得）是近似映射。复制按“同一 `source_line` 的折行合并取原文连续子串、跨行用 `\n`”还原较稳（`build_selected_text`）。
- 高亮**不能**用 overlay（`overlay` 在正文之后画会盖住字）；必须让 `paint_doc_impl` 在 `DrawTextW` 前按字符区间 `FillRect` 铺底色（`paint_doc_with_sel`/`paint_styled_with_sel`）。
- 只有纯文本（`t.spans`/`t.runs` 为空）走字符级；code(span)/HTML(run)/docx/pptx 不接字符选区，Ctrl+C 仅整篇兜底。
- 文本区左键拖动语义变了：命中正文→选字（`textsel::click_start` 返回 true 并 set_capture），未命中才 `on_drag_start` 拖窗；改前“文本也能整窗拖动”（1.0.5）注意回归。

## #190 格式扩展插件：新插件 crate 用 `cdylib`+`rlib`，导出符号靠 `const _: Fn = fn;` 钉签名
- 新插件都在 `crates/qlr-plugin-*`，`[lib] crate-type=["cdylib","rlib"]`（rlib 便于单测直接调 `qlr_plugin_*`），仅依赖 `qlr-plugin-api`（`qlr-plugin-image` 另加 `windows` 的 `Win32_Graphics_Imaging`）。`qlr_plugin_info/render/free` 用 `#[unsafe(no_mangle)] pub extern "C"`，再 `const _: QlrPluginInfoFn = qlr_plugin_info;` 等钉死签名（ABI 不匹配编译期就报错）。文本类插件额外导出 `qlr_plugin_text`/`qlr_plugin_text_free`（`Vec<u8>` `as_mut_ptr`+`mem::forget` 交出，free 用 `Vec::from_raw_parts(ptr,len,len)`）。
- 根 `Cargo.toml` `members` 必须补上新 crate，否则 `cargo build -p qlr-plugin-xxx` 报 `package ID specification ... did not match any packages`（本次踩过）。
- 插件目录默认 `<exe>\plugins`，`QLRUST_PLUGIN_DIR` 可覆盖（`plugins::plugin_dir()`）；装载 `PluginHost::scan(dir)` 只扫 `*.dll`、需 3 个符号且 ABI 版本严格相等，`text` 可选。

## #191 让一个格式走“系统保真(IPreviewHandler)”只需插件认领扩展名，不要搬 shellpreview
- `ShellBackend.can_handle = viewer_for(kind).is_none() && plugins::host().find_for_path(path).is_some() && shellpreview::has_handler(path)`。所以“旧 Office 保真”插件是一个**空 render、只提供 EXTENSIONS** 的 dll——它把扩展名 `doc/dot/ppt/...` 认领后，宿主就用系统 `IPreviewHandler`（prevhost 进程）画；无处理器则回退。
- **插件 ABI 无法托管子窗口**（CreateWindow/SetWindow/SetRect/SetFocus 必须宿主侧），所以 `shellpreview` 这层永远留在 `qlr-platform`，不能搬进 dll。

## #192 现代图片用 Windows WIC，不新增 Rust 解码依赖
- `CoCreateInstance::<_,IWICImagingFactory>(&CLSID_WICImagingFactory,None,CLSCTX_INPROC_SERVER)` → `CreateDecoderFromFilename(PCWSTR,None,GENERIC_READ,WICDecodeMetadataCacheOnLoad)` → `GetFrame(0).cast::<IWICBitmapSource>()` → `GetSize` → `CreateBitmapScaler.Initialize(&frame_src,tw,th,WICBitmapInterpolationModeFant)` → `CreateFormatConverter.Initialize(&scaler_src,&GUID_WICPixelFormat32bppRGBA,WICBitmapDitherTypeNone,None::<&IWICPalette>,0.0,WICBitmapPaletteTypeCustom)` → `cast::<IWICBitmapSource>()` → `CopyPixels(null,stride=tw*4,&mut buffer)`。windows 0.62 里子接口须显式 `cast::<IWICBitmapSource>()` 再传 `&src`（`Param<IWICBitmapSource>` 不接受子类型引用）。
- COM 记账：`CoInitializeEx(None,COINIT_APARTMENTTHREADED)` 的 `hr.is_ok()` 含 `S_FALSE`——**S_FALSE 也要 `CoUninitialize`**；`RPC_E_CHANGED_MODE`（已是别的 apartment）则复用且**不**收尾。

## #193 tar 解析：目录名自带尾 `/`，别再补一个
- ustar 里目录项 `name` 常以 `/` 结尾（如 `dir/`），若 `format!("d  {full}/")` 会得到 `dir//`。用 `full.trim_end_matches('/')` 再补一个 `/`。八进制尺寸字段可能被空格/NUL 包围（`parse_size` 要 skip 再 take_while）；GNU 大文件走 base-256（首字节 `&0x80`）。

## #194 可选格式插件不随正式包发布【1.15.16 起作废】
- ~~格式扩展插件（font/textfmt/image/tar/fidelity）源码在仓库 `crates/qlr-plugin-*`，但**正式发布包默认不带**这些 dll（体积/依赖考量）。~~ 用户 2026-12-20 明确废除这条约定：少一个 dll = 少一类格式能看，用户只会看到"这文件打不开"，而全部随包只多 ~0.6 MB。现在 `scripts/pack.ps1` 把 `target\release\qlr_plugin_*.dll` **全部**打进 `plugins\`；`-WithOptionalPlugins` 仅为兼容旧命令保留（已无作用，会打印提示）。仍然不做"格式扩展包"单独 zip。

## #195 `.rtf` 被 sniff 成 Text 时如何强制走系统保真（带失败回退）
- `.rtf` 是纯 ASCII 标记，`sniff` 会判成 `Kind::Text`，`NativeBackend`（`viewer_for(Text)`）会抢在 `ShellBackend` 前，导致只能看原始标记。要保真：在 `crates/qlr-app/src/app/backend.rs::resolve` 里对“legacy 扩展名且本机 `shellpreview::has_handler`”直接返回 `SHELL`（本文件用 `legacy_fidelity_ext()`，当前仅 `rtf`）。
- 必须留回退：`crates/qlr-app/src/app/show.rs` 里 `open_shell_preview` 失败时调 `backend::mark_shell_unavailable(path)`（写进程级 `SHELL_BROKEN` 集合）再 `request_render`，`resolve` 对该扩展名不再强求保真 → 回落原生文本。否则处理器起不来会留空白/插件失败卡片。
- 与 #191 的区别：那些格式（doc/ppt/xps）`viewer_for` 为空、天然落到 `ShellBackend`；`.rtf` 是**已有原生 viewer** 的格式，需专门豁免。

## #196 设置页行高是绘制与命中测试的公共基准
- `crates/qlr-platform/src/window/settings.rs::settings_row_height()` 同时被绘制与 `crates/qlr-app/src/settings.rs::on_click` 的 `index = local_y / settings_row_height()` 使用，**不能只改一处**，否则点击错位。改行高两处都走该函数（现状已如此）。
- 设置页按“设置项(style Normal) + 其后说明行(style Quote)”成组画浅色圆角卡片，空行（`left` 空）结束分组；卡片只做视觉内缩（`inset_x = dpi::px(10)`），不改变行高与命中几何。
- 圆角卡片用 `CreateSolidBrush` + `CreatePen(PS_SOLID,1)` + `RoundRect` 画；在 edition 2024 里 unsafe 调用要显式 `unsafe {}` 块（`unsafe fn` 体内也不例外），因此 `fill_round_rect` 做成安全 `fn`、内部包 `unsafe`。

## #197 顶栏按钮图标用 GDI 矢量画，不要用汉字/符号硬凑
- `crates/qlr-platform/src/window/chrome.rs::draw_pin_lock()` 用 `RoundRect`(锁体) + `Arc`(锁梁) + `Ellipse`/`Rectangle`(钥匙孔) 画“阻止关闭”的锁形图标，替代原来的汉字 `锁`。
- GDI 细节：`Arc(hdc,l,t,r,b, x1,y1,x2,y2)` 从起始点到终点**逆时针**画椭圆弧——要上半圈就从“右中(右,中y)”到“左中(左,中y)”；画钢笔线用 `CreatePen(PS_SOLID,w,color)` `SelectObject` 后 `Arc`，用完 `SelectObject` 还原并 `DeleteObject`。
- 钥匙孔用**按钮当前底色** `bg` 填（`fill_solid`/`Ellipse`），这样在普通黑底、悬停灰 `CHROME_HOVER_RGB`、锁定琥珀 `CHROME_PIN_RGB` 上都像“被掏空”，不会出现白洞。

## #198 开机自启只写 HKCU Run，不做计划任务/不请求管理员
- `crates/qlr-platform/src/autostart.rs` 只操作 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 的 `QLRust` 值（REG_SZ，数据为**带引号的 exe 路径**，防目录含空格）。
- 取消时 `RegDeleteValueW` 返回 `ERROR_FILE_NOT_FOUND(2)` 属正常（本来没设），按成功处理。
- 设置保存时即时增删；启动时再按 `Config::auto_start` 校正一次 exe 路径（换目录/升级后指向新 exe）。`windows` crate 需开 `Win32_System_Registry` feature（`RegOpenKeyExW` 的 `uloptions`、`RegSetValueExW` 的 `reserved` 在 0.62 是 `Option<u32>`，传 `Some(0)`）。

## #199 插件禁用靠"启动时跳过清单"，运行时无法卸载
- 进程内 DLL `LoadLibrary` 后被占住，改不了名/删不掉；`plugins.disabled.txt`（每行一个 dll 文件名，`#` 注释）在 `PluginHost::scan` 启动时读一次，命中即跳过（不报错、不占 MAX_PLUGINS）。设置页写/删该文件，提示重启生效。

## #200 设置页"插件"分类行按下标引用 `plugins::host()`
- `Row::Plugin(usize)` 下标索引 `qlr_core::plugins::host().plugins()`（`host()` 进程级 OnceLock，只扫一次）；禁用状态每次 `load_disabled(host.dir())` 现读，保证点完立即反映。别在 `sections()` 里缓存行内容（会与 host 不同步）。

## #201 自动更新只“下载到 updates 目录”，绝不静默自替换
- 本项目无代码签名、预览内容是 in-process 的，进程内替换 exe/被占 dll 会坏。`crates/qlr-app/src/app/update.rs` 只下载安装包到 `qlr_core::paths::data_dir()/updates/`、校验、打开目录，让用户退出后手动解压覆盖。
- 下载走 `crates/qlr-platform/src/net.rs::download_to_file`：WinHttp 流式写盘（64KB/块），必须 `WinHttpSetOption(req, WINHTTP_OPTION_REDIRECT_POLICY(108), &WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS(0))` 才能跟随 GitHub 资产 302；超 `max_bytes` 中止并 `remove_file` 半成品。

## #202 GitHub releases/latest 的资产解析
- `assets[].browser_download_url` 才是直链，`html_url` 只是发布页；挑资产优先 `name` 含 `win64` 的 `.zip`，退化到任意 `.zip`、再退化到首个有 url 的资产。`digest` 字段形如 `"sha256:<hex>"`，剥前缀转小写进 `sha256`。`sha256_hex` 为自写纯 Rust 实现（不引第三方）。

## #203 下载失败必须删掉半成品文件
- `crates/qlr-platform/src/net.rs::download_to_file` 的每个失败分支（open/connect/send/status/超 `max_bytes`/读写出错）都要 `let _ = std::fs::remove_file(dest);` 再返回 `Err`，别把 0 字节或半截安装包留在 `data_dir\updates\`，否则用户会误以为下载成功。

## #204 稳定性四类护栏的落点（别再重复造）
- 多显示器：`crates/qlr-platform/src/window/mod.rs::work_area()`（`MonitorFromWindow(MONITOR_DEFAULTTONEAREST)` + `GetMonitorInfoW` 的 `rcWork`）+ `clamp_into`；高 DPI：`crates/qlr-platform/src/dpi.rs`（PerMonitorV2，`enter()` 真查 `GetDpiForWindow`）；长路径：`crates/qlr-app/resources/qlrust.manifest` 的 `longPathAware=true`；超大文件：`format::kind_for_path` 512B 有界 sniff、`crates/qlr-render/src/text.rs` READ_LIMIT=8MB/MAX_LINES=200_000、`crates/qlr-render/src/image_view.rs` MAX_IMAGE_PIXELS=50_000_000。新增读取路径时先看这四处是否覆盖。

## #205 视频逐帧贴图必须走“独立视频双缓冲”，不能直写窗口 DC

**症状**：视频播放时白闪/条纹（用户原话“频闪”），截图偶发空白。
**根因**：`paint_bitmap_fit_window`（`crates/qlr-platform/src/window/bitmap.rs`）每帧 `GetDC` 两趟：先 `FillRect` 白底、再 `StretchDIBits` 贴帧；底部进度条又是另一趟 `GetDC`。DWM 在“已刷白、帧还没贴”的半成品帧上取样 → 白闪。这正是 #169/#179 之后 PDF/图片已修、唯独视频逐帧路径漏掉的老坑。
**修法**：`dbuf.rs` 加独立 `thread_local` 视频缓冲（`acquire_video`/`blit_and_release_video`，与整窗 `BUFFER` 分开，避免客户区/内容区尺寸互相判“变了”每帧重建）；新增 `paint_video_frame(hwnd, area, w, h, bgra, pos, dur, playing)`：`BeginPaint` → 离屏 DC 里画背景 + 帧 + 进度条 → 一次 `BitBlt` 上屏。`paint_bitmap_fit_dc` 在 `dest 尺寸 == 素材尺寸` 时用 `COLORONCOLOR`（1:1 不重采样）。
**数字**：`verify-media.ps1` 16 PASS / 0 FAIL；视频两帧差异采样 1487（画面在动），进度条行浅色占比 83%（画面未盖进度条）。

## #206 视频出声不能指望 MCI：MF 解码 + WASAPI 渲染，且解码必须放音频线程

**症状**：视频只有画面没有声音。
**根因**：本机 MCI 打不开 mp4（`type mpegvideo` → `MCIERROR=277`，见 #144）；且原 `show_preview` 对 `Video` 分支 `start_video` 后直接 `stop_audio`，属设计缺失。
**修法**：`qlr-render::media::AudioStream`（`IMFSourceReader`，`MF_SOURCE_READER_ENABLE_AUDIO_PROCESSING=1`，协商 `MFAudioFormat_PCM` / 16bit / 交错）；`qlr-platform::audio_out`（WASAPI 共享模式 `IAudioClient`+`IAudioRenderClient`，200ms 缓冲，支持设备混音格式 float32/pcm16/pcm32）。**COM 不能跨线程**：`IMFSourceReader` 必须在音频线程里 `open`，所以 UI 只传工厂闭包（`SourceFactory`），音频线程 `CoInitializeEx(MTA)` 后建设备与解码器。
**数字**：真机 `AudioStream` 40 段 / 178,192 字节 / 非零；WASAPI 48000Hz/2ch，播 600ms 位置 590ms。

## #207 视频结束判据：`target >= duration` 时必须把余帧放完（末帧 ts 可能 > 时长）

**症状**：3 秒视频播到 `3000/3000` 就停住，`playing` 仍为 true，永远不出“播放结束”。
**根因**：`video_tick` 只按 `f.ts_ms <= target` 判“到点”，而末帧时间戳可能是 3033（> 时长 3000），target 已夹到 3000 后该帧永远“没到点”，`next` 一直是 `Some`，既不上屏也取不到 `None`，`ended` 分支永不进入。
**修法**：加 `let at_end = target >= v.duration_ms;`，`due = at_end || f.ts_ms <= target`。到末尾后把余帧一次性放完，`next_frame()` 返回 `None` 即正常收尾（停 timer、进度满格、`audio.set_paused(true)`、toast“播放结束”）。
**数字**：修复后 3 秒视频在 `pos=3000/3000 playing=false` 当帧打出 `VIDEO 播放结束（3000ms）`；`verify-media.ps1`“视频播完”由 FAIL 转 PASS。

## #208 音量两条腿：WASAPI 实时可调，MCI `waveaudio` 常常根本不支持

**症状**：想给预览加“↑/↓ 调音量”，视频好办，音频没反应。
**根因/事实**：视频走 `AudioOut`，底层 `IAudioClient::GetService::<ISimpleAudioVolume>` 可把音量实时写到 0..1（`AudioOut::set_volume` 已在音频线程每轮读取 `AtomicU32` 的 `f32` 位并 `SetMasterVolume`）；音频走 MCI，只能发 `setaudio <alias> volume to <0..1000>`——**`waveaudio` 设备大量不支持该命令**（本机 `audio-demo.wav` 三条 `set_volume` 全返回 false），只有 `mpegvideo`（mp3/mp4）通常支持。
**修法**：全局 `State.volume: f32`（默认 1.0、跨文件记忆），`playback_volume(±0.1)` 同时作用于当前音频/视频；`AudioPlayer::set_volume` 返回 bool，`playback_volume` 发现“音频且 applied=false”时 toast `这个音频设备不支持调音量`（不误报成功、不影响播放）。`paint_audio_bar` 提示同步加 `↑/↓ 音量`。
**数字**：`volume_command_does_not_panic` 打印 `set_volume 0.5=false 0.0=false 1.0=false`（本机 wav 设备不支持，属预期）；视频侧 WASAPI 音量由真机试听确认。教训：**别把“返回 bool”当“成功”写断言**，设备能力差异要用“不 panic + 不阻断播放”兜住。

## #209 视频预览的键鼠语义要和音频分开，且必须判 `video.is_some()`
- 视频：空格/左键双击 = 播放暂停、←/→ 可配快退步长、↑/↓ 可配音量步长、滚轮 = 窗口等比缩放、Esc/关闭热键被拦下（只能点顶栏 `×`）。
- 音频：保持旧行为（空格关、滚轮定位、无“仅 ×”限制）。
- 落点：`crates/qlr-app/src/app/input.rs` 的 `on_wheel_inner` / 播放态按键 / `on_hotkey_toggle` 守卫都先 `with_state(|s| s.video.is_some())`；`playback_active()` 只表示“在播”，不区分音视频，别拿它当视频判据。

## #210 `WM_LBUTTONDBLCLK` 依赖窗口类样式 `CS_DBLCLKS`，与 `WS_EX_NOACTIVATE` 无关
- 双击消息由系统按**窗口类**是否带 `CS_DBLCLKS` 合成，不需要窗口被激活；预览窗是 `WS_EX_NOACTIVATE` 照样收得到。
- `crates/qlr-platform/src/window/mod.rs::register_class` 里 `WNDCLASSW.style` 原为 `0`，要改成 `WNDCLASS_STYLES(0x0008)`；否则只会连收两次 `WM_LBUTTONDOWN`，双击分支永不触发。
- 双击前可能先来一次单击（`on_drag_start`），只要没移动就不影响播放/暂停。

## #212 视频播放键要"全局"可用，必须走低级键盘钩子，不能靠窗口焦点

**症状**：预览视频时点画面后按空格/←/→/↑/↓ 没反应，必须先把焦点弄到预览窗上。
**根因**：预览窗是 `WS_EX_NOACTIVATE`（永不激活），`WM_KEYDOWN` 根本投不到它；而 `WH_KEYBOARD_LL` 里 `WATCHED` 只旁听了翻页/缩放四键，方向键与 P 完全没有入口，空格只在"前台是我们/资源管理器/光标在预览"时才吞。
**修法**：`crates/qlr-platform/src/hotkey.rs` 新增 `MEDIA_KEYS`(AtomicBool) + `MEDIA_DOWN`(AtomicU32) + `set_media_keys()`；app `media::sync_media_keys()` 在 `start_audio/stop_audio/start_video/stop_video` 后置位（`visible && (audio||video)`）。钩子里按"是否在用预览"分档：空格/P 允许 `ours||cursor||shell`；←/→/↑/↓ 只允许 `ours||cursor`（不含 shell，避免抢资源管理器选中项导航）；`!foreground_is_text_entry()`；长按用 `MEDIA_DOWN.swap(vk)` 去重只触发一次；命中 `post_action(NOTIFY_MSG,vk)` + `LRESULT(1)` 吞掉。
**数字**：改前这些键在 app 侧 `on_hotkey_view` 里本有分支，但键根本没送到；改后 `cargo check` 通过、全量测试 498 passed。

## #213 进度条点击命中要用"客户端坐标 + 内缩后的条矩形"

**症状**：想把底部进度条做细、且点击任意位置跳转。
**根因/要点**：`WM_LBUTTONDOWN` 的 `lparam` 是**客户端坐标**，而进度条矩形要由 `content = window::chrome_rects(client_rect).content` 再 `window::video_bar_rect(content)` 算；细条（14px）如果按整宽命中，用户点在左右极边缘会误触缩放手感——所以命中区左右各内缩 `VIDEO_BAR_PAD=24`，进度用 `frac=(vx-left)/(right-left)`。
**修法**：`crates/qlr-app/src/app/boot.rs` `WM_LBUTTONDOWN` 在 edges 判定之后、`on_chrome_click` 之前：`if s.visible && s.video.is_some()` 且 `y∈[bar.top,bar.bottom)`、`x∈[left+24,right-24)` → `video_seek_to((dur*frac).round())` → `LRESULT(0)`。`media::video_seek_to` 内部同时 seek 视频 `FrameStream` 与音频 `AudioStream`、重置 `anchor_at`。
**数字**：单测 `video_bar_is_thinner_than_audio_bar_and_reserves_bottom` 断言 `video_bar_h() < audio_bar_h()` 且 `video_picture_area.bottom == video_bar_rect.top`。

## #214 视频改窗口尺寸后必须整窗重绘（顶栏 + 画面 + 条一次合成），只重画内容会留顶栏重影

**症状**：视频滚轮缩放时顶栏出现重影/残影，内容区换了但顶部标题栏还是旧尺寸的像素。
**根因**：`video_zoom` 改完窗口只调 `video_paint`（只贴内容区），顶栏没有重画；而且 `chrome.rs` 的 Video 分支走 `paint_bitmap_fit` 只画画面、不画进度条，重绘后条会消失。
**修法**：`crates/qlr-platform/src/window/bitmap.rs` 新增 `paint_video_full(hwnd, chrome, w, h, bgra, pos, dur)`：一次 `BeginPaint` + `dbuf::acquire` 铺底 → `paint_chrome` → `paint_bitmap_fit_dc(画面区)` → `paint_progress_bar_dc` → `blit_and_release`。`video_zoom` 改完窗口调 `super::chrome::repaint()`；`chrome.rs` Video 分支走 `paint_video_full`。
**数字**：`cargo test --workspace` 499 passed；`verify-media.ps1` 16 PASS。

## #215 视频缩放要按“画面区”算尺寸，不能按整个客户区（顶栏固定高 → 比例漂移/白边）

**症状**：视频窗口放大到接近撑满屏幕时，画面比例漂移、四周露出白边。
**根因**：顶栏高度固定不随缩放变化；若按整个客户区（含顶栏 + 进度条）等比缩放，画面区比例会随尺寸漂移；且底色是白（`BITMAP_BACKGROUND_RGB`），露出的边就是白边。
**修法**：`video_zoom` 取 `content = window::chrome_rects(client).content`，画面区高 = 客户区高 − 顶栏 − `video_bar_h()`；按画面区等比缩放，`新窗口高 = 新画面高 + 顶栏 + 条高`；最大 = 工作区（宽或高先到先夹），放到最大正好撑满一维。视频底色改 `VIDEO_BACKGROUND_RGB=0x0000_0000`（黑），与 PotPlayer 一致，露边是黑不是白。
**数字**：`verify-media.ps1` 16 PASS（底部条深色占比 100%）。

## #211 设置页数值项的 7 处联动，漏一处就点不开或保存不回写
新增一个可编辑数值设置要同时改 `crates/qlr-app/src/settings.rs` 的：`Row` 变体 + `Edit` 变体 + `value_text`（显示）+ `on_click`（进入编辑/清空缓冲）+ `on_key` 数字分支与 `confirm_numeric`（夹取范围）+ `apply_binding`/`describe`（写回/说明）+ `save_and_close`（拼进元组并写 `Config`）。复用 `Ui.zoom_buffer` 当通用数字缓冲即可，别为每项新开字段。

## #216 视频“大文件很卡”的两个 UI 线程热点：无上限解码循环 + 每帧 HALFTONE 缩放

**症状**：720p 小视频播放正常，稍大的文件（1080p+ / 高码率）整体卡顿、拖窗口/按键都迟钝。
**根因**：①`crates/qlr-app/src/app/media.rs::video_tick` 在 `with_state` 锁内 `loop` 连续 `next_frame()`，把积压的“到点帧”一次性解完；单帧解码一旦超过 `VIDEO_TICK_MS=15`，这一轮就无限延长，消息泵回不来。②`crates/qlr-render/src/media.rs::request_rgb32` 只协商 `RGB32` 不求尺寸，播放时 `paint_bitmap_fit_dc` 每帧把整幅大图 `HALFTONE` 软件缩到窗口，4K 一帧 8M 像素，几十毫秒起。
**修法**：`video_tick` 每 tick 最多解 3 帧；`start_video` 不再预解第二帧；`paint_bitmap_fit_dc` 增 `fast_downscale` 参数，视频路径对大比例缩小（任一边缩到一半以下）用 `COLORONCOLOR`，不再逐像素 HALFTONE。**弯路（#218）**：试过用 `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING` + `MF_MT_FRAME_SIZE` 让 MF 直接输出窗口尺寸，本机 `MFCreateSourceReaderFromURL` 回 `E_INVALIDARG 0x80070057`，视频打不开，已回退。
**数字**：`verify-media.ps1` 16 PASS；`cargo test --workspace` 499 passed。720p 1:1 仍走 `COLORONCOLOR`；大分辨率缩小改走 `COLORONCOLOR`（快速、轻微混叠），只有小比例缩放/放大仍用 HALFTONE。

## #217 预览窗要能“点击取焦”时用 `set_activatable`，别全局去掉 `WS_EX_NOACTIVATE`

**症状**：视频预览时按键仍依赖全局钩子；用户希望点一下画面就能用键盘。
**根因**：预览窗为不抢资源管理器焦点一直是 `WS_EX_NOACTIVATE`，永远拿不到键盘焦点；但视频没有编辑控件，点一下取焦不会影响输入。
**修法**：`crates/qlr-platform/src/window/mod.rs::set_activatable(hwnd,true)` 只对**视频**清 `WS_EX_NOACTIVATE`（打开仍 `SW_SHOWNOACTIVATE`），`stop_video` 恢复 `false`；`crates/qlr-app/src/app/boot.rs` 加 `WM_KEYDOWN|WM_SYSKEYDOWN` 兜底（仅播放 6 键）调 `on_hotkey`。**别**对图片/文本/Office 全局放开——会抢焦点、打断跟随选中项。
**数字**：`verify-media.ps1` 16 PASS；`cargo test --workspace` 499 passed。

## #218 MF `ADVANCED_VIDEO_PROCESSING` 在本机会让视频打不开（弯路，勿再试）

**症状**：想让 MF 把解码直接缩到窗口尺寸，设 `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING` + `MF_MT_FRAME_SIZE` 后，`MFCreateSourceReaderFromURL` 回 `E_INVALIDARG (0x80070057)`，视频完全打不开；`MFSTARTUP_FULL` 也救不了。
**修法**：全部回退，`FrameStream` 只走 `open()` 出原生分辨率，缩放交给绘制层。**数字**：回退后 `verify-media.ps1` 16 PASS。

## #219 视频卡顿的正解是“后台线程解码 + 有界帧队列”，不是在 UI 线程调小每 tick 帧数

**症状**：1080p 视频播放整体卡、拖窗/按键迟钝；把 `video_tick` 每 tick 解 3 帧仍不够。
**根因**：UI 线程解码 1080p 实测 **24.06 ms/帧**（`bench_frame_stream_decode`，41.6 fps），无论每 tick 解几帧都喂不动 15ms 定时器，且解码期间消息泵被占。
**修法**：`crates/qlr-app/src/app/media.rs` 新增 `VideoFeed`：独立解码线程用 `FrameStream` 预解、`Condvar` 有界队列（`FEED_MAX=4`），UI 线只 `take_until(target)` 取帧上屏（ffmpeg 式解耦）。`session.rs` `VideoPlay` 用 `feed` 取代 `stream/next`。**必须**把 `FrameStream` 的创建/使用限定在解码线程（`unsafe impl Send` 注释已更新）。
**数字**：`cargo test --workspace` 499 passed；`verify-media.ps1` 16 PASS；1080p 基准 24.06 ms/帧。

## #220 PrintWindow 截到空白/一半：窗口必须在主屏内且完整可见

**症状**：缩放探针 `zoom-after.png` 全白，误以为产品缩放后不画。
**根因**：窗口 `320,160-1600,924` 一半在 1536 宽屏幕外，`PrintWindow` 只拿到可见部分/空白（同 #129）。**修法**：截图前先 `SetWindowPos` 把窗口完整挪回主屏再抓。**数字**：`zoom-before.png` 正常，属探针问题非产品 bug。

## #221 视频重画时被 52px 音频条盖住（暂停后“进度条上方还有文字”）

**症状**：视频暂停/重画后，底部出现 52px 浅灰条，左侧 `0:03 / 0:27 · 已暂停`、右侧键位提示；明明视频只用 14px 细进度条。
**根因**：`crates/qlr-app/src/app/chrome.rs::paint_overlays` 与 `paint_overlays_dc` 末尾都无条件 `if let Some((pos,dur))=playback_progress(){ window::paint_audio_bar[_dc](...) }`；视频的 `playback_progress()` 同样返回值，于是整窗重画（暂停 toast→invalidate、缩放、改大小）就把音频条覆盖到视频细条上。`media.rs::paint_audio_now` 也是同一坑。
**修法**：两处守卫改为 `!with_state(|s| s.video.is_some()) && let Some(...)`；`paint_audio_now` 在 `s.video.is_some()` 时转 `video_paint`。视频进度条只由 `paint_video_full` / `paint_video_frame`（`paint_progress_bar_dc`，14px 无文字）画。
**数字**：实机暂停探针 `_bench\media\paused-1174.png` 仅剩深色细条；`verify-media.ps1` 16 PASS；`cargo test` 499 passed。

## #222 后台解码线程必须拿 UI 目标时间戳丢帧/追帧，否则音画越放越不同步

**症状**：视频播放声音正常，但画面逐渐落后于声音（1080p/60fps 明显）。
**根因**：`crates/qlr-app/src/app/media.rs::video_feed_thread` 只按“队列满等待”，不比较 UI 当前播放位置；解码 24ms/帧喂不动 60fps，队列始终落后，`take_until(target)` 只能拿到旧帧。
**修法**：`FeedQueue` 加 `target_ms`，`VideoFeed::set_target()` 由 `video_tick` 每 tick 用 `video_position_ms()`（音频时钟）更新；解码线程丢弃 `frame.ts_ms + 100 < target` 的过期帧，落后 >800ms 时 `stream.seek(target)` 并清队列追上（ffmpeg drop + catch-up）。
**数字**：`cargo test` 499 passed；`verify-media.ps1` 16 PASS（画面在动/播完）。

## #223 解码线程逐帧丢“过期帧”会掏空队列 → 画面冻结；应整段 seek 追帧

**症状**：1.15.9 后声音正常、画面很快停住；刚打开也停一会才动。
**根因**：`crates/qlr-app/src/app/media.rs::video_feed_thread` 按 `frame.ts_ms + 100 < target` 逐帧丢弃过期帧。解码略慢于播放（1080p/60fps）时每帧都过期 → 全部丢弃、`frames` 被掏空，UI 无帧可上屏 = 冻结；声音在音频线程照常。另 `spawn` 在解出首帧前就置 `ready`，音频先响、画面等首帧 → 开头停顿。
**修法**：每帧都 `push_back`；仅当 `last_ts_ms + 600 < target` 时整段 `stream.seek(target)` 并清队列追上；`spawn` 先 `next_frame()` 拿首帧再 `ready`。
**数字**：30s testsrc2 测试片 11–27s 帧差均 >800（持续在动）；`cargo test` 499 passed；`verify-media.ps1` 16 PASS。

## #224 MF 默认 RGB32 的软件颜色转换会拖垮 1080p60：改要原生 NV12

**症状**：1080p60 视频解码 23ms/帧（约 40fps），播放持续落后时钟，UI 端 `seek` 追帧落在更早关键帧 → 用户看到“中间重复播放某一帧”；开头首帧解码阻塞开窗 1–2s。
**根因**：`IMFSourceReader` 在开了视频处理后默认输出 `MFVideoFormat_RGB32`，其颜色转换走 MF 软件转换器：1080p 实测 `read≈18.4ms`、copy 1.3ms、norm 2.1ms。同一片 ffmpeg 解码 1934fps（≈0.5ms/帧），证实瓶颈是 MF 的 RGB32 转换而非解码。
**修法**：`crates/qlr-render/src/media.rs` 要 `MFVideoFormat_NV12`，自写 `nv12_to_bgra`（BT.601/709 limited，`stride` 处理填充）做颜色转换；RGB32 仅回退。`crates/qlr-app/src/app/media.rs` 的 `CATCHUP_LAG_MS` 600→1500 只留极端兜底。
**数字**：解码 23ms→**7–8ms/帧**（read 18.4ms→0.19ms，copy 2.1ms，norm 5.6ms）；`追帧 seek`=0；40s 帧差全程非零；`cargo test` 499 passed；`verify-media.ps1` 16 PASS。

## #225 视频“先 ShowWindow 后解首帧”会闪一帧空白/占位页

**症状**：预览视频时窗口出现后闪一帧白色/空白（用户报“一帧的空白”）。
**根因**：`crates/qlr-app/src/app/show.rs` 先 `window::show_at`（show.rs:836）再 `start_video`（882-884）；首帧到达前的 `repaint` 用 `lines` 里的 `正在渲染…`，DWM 先把这帧未绘制/占位内容合成上屏。
**修法**：视频也清掉占位行（`lines.clear()`）；`ShowWindow` 前 `qlr_platform::window::fill_client_black(hwnd)` 先涂黑客户区；`crates/qlr-app/src/app/chrome.rs` 在 `current_kind()==Video` 且首帧未到时也整窗画黑底+细进度条，不露白。
**数字**：`_bench\blankcheck.ps1` 首采样 `white=0% black=97%`；`cargo test` 499 passed；`verify-media.ps1` 16 PASS。

## #226 视频预览整体切 alhazen-core：`Player` 必须定时拉 `current_frame()`，帧是 Arc 零拷贝

**背景**：1.15.9 按用户决定去掉 MF，改用 `alhazen-core 0.7.3`（features `native`/`media-foundation`/`audio-output`/`native-aac`）统一解码与出声。
**要点**：`Player::open(Source, PlayerConfig{audio_output:Default, frame_formats:vec![FrameFormat::Bgra], autoplay:false,..})` 后要显式 `play()`；`current_frame()` 返回 `VideoFrame::Bgra{width,height,bgra:Arc<[u8]>,pts}`，只在**有新帧**时上屏（用 `ts_ms` 变化判重），不要每 tick 重画同一帧。`position()/duration()/has_audio()/seek()/pause()/set_volume()` 直接映射。封成 `crates/qlr-platform/src/video.rs::VideoPlayer`，`Frame.bgra` 是 `Arc<[u8]>`，`video_paint` 直接借 `&frame.bgra`，不复制。
**坑**：构建需要 `nasm` 在 PATH（libav 汇编）；`rust-version` 别抬到 1.92（会触发无关 crate 的 clippy MSRV lint），保持 1.85，构建机 Rust 1.99 可满足。

## #227 旧 `AUDIO_OUT` 日志断言在 alhazen 下失效 → 视频出声改用 `音轨=true`

**症状**：切 alhazen 后 `verify-media.ps1` 报 `视频有声音（WASAPI 已打开）FAIL` 且 `视频画面在动 FAIL 差异采样点 0`。
**根因**：alhazen 内置音频不再打 `AUDIO_OUT 打开 …`；旧断言 `Wait-Log` 白等满 3s，3s 短片已播到片尾，两张截图都停在末帧所以“画面在动”也 FAIL。
**修法**：`scripts/verify-media.ps1` 改为 `Check "视频有声音（检测到音轨）" (Wait-Log "VIDEO 播放 .*音轨=true" 3000)`；断言即时返回后立刻截图。修后 **16 PASS / 0 FAIL / 0 SKIP**。

## #228 视频暂停后的“冻结”验证要排除顶栏 toast，否则截图像素会误判

**症状**：暂停后两次截图文件哈希不同，疑似没冻住。
**根因**：暂停瞬间顶栏会画 `暂停` toast（会淡出），画面区其实是静止的；整图哈希把 toast 差异算进去。
**修法**：探针比较时裁掉顶栏（y>30）和底部条（h-24），只比画面区；实测暂停两帧改像素 **0/1404676**，播放/续播各约 6%。`_bench/alhazen-keys.ps1` 即按此口径。

## #229 `SetTimer` 最小约 15.6ms，视频 60fps 必须用 winmm `timeSetEvent`

**症状**：视频逻辑上按帧时间戳推进，但实际只贴到 50–53fps（60fps 素材轻微丢帧）。
**根因**：`SetTimer` 受系统时钟节拍限制，最小间隔约 15.6ms（`timeBeginPeriod(1)` 也压不到 4ms）；`VIDEO_TICK_MS=4/8` 实际触发只有 ~64Hz/15.6ms，60fps 需要 16.67ms 一帧，抖动就丢。
**修法**：`crates/qlr-platform/src/video.rs` 用 `timeSetEvent(4, 0, cb, 0, TIME_PERIODIC | TIME_KILL_SYNCHRONOUS)`，回调里 `PostMessageW(hwnd, WM_TIMER, WPARAM(timer_id), 0)`；app 侧 `start_frame_pacer` / `stop_frame_pacer` 成对，`Drop`/暂停/结束时务必 `timeKillEvent` + `timeEndPeriod(1)`。
**数字**：`VIDEO TICK 250Hz`，1080p60 实测 **59.9–60.0fps**，CPU 0.82 核。

## #230 alhazen-core 0.7.3 在用户 1080p 素材上：画面暗约 3× + 底部 ~72 行绿条 + 仅 50fps

**症状**：1.15.9/1.15.9 用 alhazen-core 解码，用户 1920x1080 h264 60fps 文件整体偏暗、底部约 72 行（H=1008/1080）发绿；同文件 1.15.9（MF `IMFSourceReader`）颜色、亮度、帧率均正确。
**根因**：alhazen 自建 MFT + 自家 `yuv_to_bgra`/color 路径在该素材上输出错误（POC 单测同一帧比 ffmpeg 低约 3×，YUV 平面本身底部也带绿）；初步判断其 native/software 转换或 stride/height 对齐 bug，非我们 app 层。
**修法/决定**：视频解码回退 `qlr-render::media::FrameStream`（MF RGB32/NV12），保留 `VideoFeed` 后台队列 + WASAPI + 挂钟音画时钟；alhazen 依赖保留在 workspace 但不再被 qlr-app 使用。
**数字**：1.15.9 截图 `_bench\media\v177-big.png` 正确；1.18 `_bench\media\v179-big.png` 暗+绿；回退后 60fps、CPU 0.82 核、verify-media 16 PASS。

## #231 mpv 子窗口必须在父窗口「尺寸就位」后再建

**症状**：接入 libmpv 后日志一直只有 `VIDEO 播放 …`（MF），没有 `VIDEO 播放(mpv)`，且没有任何 warn。
**根因**：`show.rs` 在 `show_at` 之前调 `start_video`，此时隐藏的多媒体窗客户区仍是 0×0；`start_video_mpv` 用 `window::video_picture_area(content)` 得到空矩形后直接 `return false`（静默），于是回退 MF。
**修法**：`start_video` 前先 `window::set_client_size(preview_hwnd, rect.w, rect.h)`（无边框 popup 客户区=整窗）；`show_at` 会再设一次同样尺寸，无害。
**数字**：修后日志立即出现 `VIDEO 播放(mpv) ... 子窗口 HWND(0x...)`。

## #232 播放动作判据必须同时包含 `s.mpv`

**症状**：mpv 视频能播，但空格/暂停、←→ seek、↑↓ 音量、点底部进度条全无反应；日志无 `VIDEO(mpv) 暂停/定位`。
**根因**：`boot.rs`（WM_LBUTTONDOWN 进度条点击、WM_KEYDOWN 兜底）、`input.rs`（滚轮/切换保护）、`media.rs`（`paint_audio_now` 转视频）里判据写的是 `s.video.is_some()`；mpv 路径状态在 `s.mpv`，判据全部为假。
**修法**：全部改为 `s.video.is_some() || s.mpv.is_some()`；进度条 seek 的 `duration_ms` 取 `s.video` 或 `s.mpv` 任一。
**数字**：修后 `mpvkeys.ps1`：暂停两帧时间码均 2.812s、续播→6.567s、→ 键 6.567s、点 75% → 30.318s。

## #233 libmpv 是随包 123 MB 的 DLL，pack 脚本必须显式复制

**症状**：本地 `target\release` 能播（dll 在 `_bench\mpv\dev`），但打出来的绿色包没有 `libmpv-2.dll`，用户机器上视频静默回退 MF（无声音）。
**根因**：`scripts/pack.ps1` 原来只复制 `qlrust.exe` + `pdfium.dll` + 插件。
**修法**：`pack.ps1` 加 `-MpvDll` 参数，默认在 `..\_bench\mpv\dev\libmpv-2.dll` / `_bench\mpv\dev\libmpv-2.dll` 找，找到复制为 `libmpv-2.dll`，找不到只 warning（视频回退 MF）。
**数字**：`libmpv-2.dll` 123,267,584B；含它后发布 zip 约 46 MB。

## #234 Windows 自编译精简 libmpv（MSYS2 + mpv-build）

**症状**：想让 `libmpv-2.dll` 从 117.6MB 瘦身；裸编 mpv 0.42 连续失败。
**根因与修法**（逐条）：
1. `ccache: Permission denied` → `export CCACHE_DISABLE=1; export CCACHE_DIR=<workspace>\_bench\ccache`。
2. `No module named 'jinja2'`（libplacebo `tools/glsl_preproc/main.py`）→ `pacman -S mingw-w64-x86_64-python-jinja mingw-w64-x86_64-python-mako`（包名不是 `python-jinja2`）。
3. `mpv 0.42` 强制依赖 `libass` 与 `libavfilter`（`meson.build:1068` 等）→ 必须编 libass（autoconf/automake/libtool），ffmpeg 不能 `--disable-avfilter`。
4. `ffmpeg --disable-postproc` 报 unknown option（新版移除）→ 删掉。
5. `d3d11` 需要 shaderc **且** spirv-cross（`mpv/meson.build:1068-1072`）→ `-Dshaderc=enabled`，并静态编 spirv-cross。
6. `spirv_cross_c.h` 找不到：自定义 pc `prefix=/mingw64` 生成 `-I/mingw64/...` 在 Windows gcc 下无效 → `C_INCLUDE_PATH=<msys>\mingw64\include;<msys>\mingw64\include\spirv_cross`。
7. 静态 spirv-cross 只给 `-lspirv-cross-c` 链接大量 undefined → pc 的 Libs 聚合 `-lspirv-cross-c -lspirv-cross-core -lspirv-cross-cpp -lspirv-cross-glsl -lspirv-cross-hlsl -lspirv-cross-msl -lspirv-cross-reflect -lspirv-cross-util -lstdc++`。
8. `mpv_options` 用 PowerShell 写会带 CRLF，meson 把 `release\r` 当非法值 → **必须 LF**。

**数字**：strip 后 48.2MB→35.27MB；发行 zip 22.1MB；解压 50.1MB。

## #235 "多条顶栏/多条进度条"先别改渲染，先数窗口

**症状**：用户截图里一个视频预览窗出现多条标题栏和进度条叠在一起，像渲染递归。
**根因**：`_bench\wincount.ps1` 数到只有 1 个 `QLRust.PreviewWindow`；`userfile-screen.png` 单窗口干净——用户预览的 mp4 本身是**旧 bug 的屏幕录制**，画面里的多条就是录像内容。
**修法/教训**：遇到"重复 UI"先 `EnumWindows` 数窗口 + `CopyFromScreen` 看真实桌面，再怀疑绘制代码；不要被内容里的录像骗了。真正的 bug 是播完不关、空格不能切换、无焦点。

## #236 视频打开后空格失效是 `on_hotkey_view` 先吃掉了

**症状**：视频打开后按空格无法切换到资源管理器里新选中的文件。
**根因**：`input.rs::on_hotkey_view` 在 `playback_active()` 时无条件把 `0x20/0x50` 变成播放/暂停并 `return true`，`on_hotkey_toggle` 永远收不到。
**修法**：`vk==0x20` 且 `video_selected_differs()`（资源管理器选中项 ≠ 当前 `last_path`）时返回 `false` 继续往下走；`on_hotkey_toggle` 的早退条件同步加 `!video_selected_differs()`。

## #237 mpv 播放时父窗口别每帧整窗 repaint

**症状**：视频播放"本身也很卡"。
**根因**：mpv 自己渲染画面，父窗口 50ms 一次的 `chrome::repaint` 会整窗重绘，和子窗口 D3D 合成抢带宽。
**修法**：新增 `window::paint_video_progress(hwnd,pos,dur)` 只刷底部 12px 进度条；真机 CPU 1.3%、内存 112MB、开窗 69ms。

## #238 视频进度条点击先于"拖边改大小"判定

**症状**：点视频底部进度条（尤其左右两端）不跳转、没反应。
**根因**：进度条贴在客户区最底 12px，正好落在 `WM_LBUTTONDOWN` 的拖边热区内；代码先判 `edges_at()`，命中的点击被当成"改大小"吞掉，后面的进度条分支永远到不了。
**修法**：在 `boot.rs::WM_LBUTTONDOWN` 里把"视频进度条命中 → `video_seek_to`"提到 `edges_at()` **之前**（紧跟 `scrollbar_drag_at`）；命中区用整条 `bar.left..bar.right`（含 `VIDEO_BAR_PAD`）。真机 `2025_12_20 14_40_20.mp4`：点 25% → 3980ms、点最左 x=3 → 133ms，`VIDEO(mpv) 定位` 均正常。

## #239 播放键旁听要给"前台=资源管理器"放行

**症状**：视频预览打开后，鼠标不在预览窗上时按 ←/→ 快退快进无效。
**根因**：`hotkey.rs` 的播放键分支原为 `toggle → ours||cursor||shell`，但方向键只允许 `ours||cursor`；预览窗不抢焦点，光标在资源管理器上时方向键被放行给资源管理器。
**修法**：播放键（空格/P/方向键）统一 `allowed = ours || cursor || shell`；`MEDIA_KEYS` 只在音视频预览开着时为真，不影响普通资源管理器导航。`WM_KEYDOWN` 内部路径另测：右键 6469→9472、左键 6475→3472 正常。

## #240 "前台资源管理器没有选区"时枚举所有 browser 兜底

**症状**：点预览顶栏 × 关闭后，再按空格"预览不了任何文件"，日志 `HOTKEY ... source=none count=0`。
**根因**：`selection::current_selection()` 只查 `GetForegroundWindow()` 对应的 browser；× 关窗后焦点可能落到**另一个没有选区的资源管理器窗口**，真正有选区的窗口在后台。
**修法**：`query_shell(前台)` 为空且前台是 shell 类时，`collect_browsers` 枚举所有 browser，取第一个 `paths_from_browser` 非空的选区并 `remember_browser`，返回 `Source::Tab`；日志 `前台 {:?} 无选区，回退到 browser ...`。
**后续（#242）**：这段只留在严格 `current_selection()` 里；空格热键改用 `current_selection_for_hotkey()` 的"同一窗口最近选区"记忆，避免跟随线程/预热拿旧选区。
**2026-12-13 修正（#248）**：枚举所有 browser 的兜底已从严格 `current_selection()` 移到 `current_selection_for_hotkey()`（只给空格热键）；严格函数不再枚举其它窗口，否则跟随线程会把别的窗口的选区当成当前选中。

## #241 mpv 的 duration 刚 open 可能是 0，必须在 tick 里补问

**症状**：部分视频进度条不动、点进度条 seek 目标算成 0。
**根因**：`MpvPlay.duration_ms` 只在 `start_video` 里问一次；大文件/慢盘上 `mpv_get_property("duration")` 在 open 后立即返回 0。
**修法**：`media.rs::video_tick` 的 mpv 分支每 tick 若 `duration_ms == 0` 就 `m.player.duration_ms()` 补问一次。真机 `big40.mp4`（2.7GB）此路径仍 0，但用户常规 15.9s 文件 `时长 15919ms` 正常、点击/快捷键 seek 全部生效。

## #242 选区兜底不能污染跟随线程
症状：点 × 关窗后按空格打不开任何文件；或反过来，空格总弹旧文件、跟随轮询每 90ms 把旧选区当"当前选中"。
根因：`current_selection()` 同时服务热键、跟随轮询、投机预热；在其中用 `LAST_SELECTION`/枚举所有 browser 兜底，会把没有选区的资源管理器也返回旧文件。
修法：严格函数只认真实选区（空就空）+ `GetFocusedItem` 焦点项；另开 `current_selection_for_hotkey()` 只给空格热键，`LAST_SELECTION` 带 `root_key(前台)` 且 5 分钟内才算。（2026-12-13 #248：严格函数里残留的「枚举所有 browser」兜底也一并删掉。）`Win32_UI_Shell_Common` feature 提供 `IFolderView::Item`、`SHGetPathFromIDListW`。
数字：无选区时热键 `source=remembered` 能重开同一视频；跟随线程不再出现 `回退到最近一次选区`。

## #243 视频不要再回退 MF
症状：同一台机器上视频"音画不同步/进度条点击异常快进/首帧延迟/渲染失真"，换个 exe 又好了。
根因：`start_video` 在 `libmpv` 不可用（多为漏拷 `libmpv-2.dll`）时静默回退 Media Foundation；MF 在部分片源上就是上述四个症状，排查时很容易误判成"改坏了"。
修法：删除视频 MF 回退，`start_video` 只调 `start_video_mpv`；失败就 `log_error` + 顶栏提示缺 DLL。MF 的 `VideoFeed` 解码线程一并删除，`VideoPlay.feed` 仅保留不构造的占位类型。
数字：缺 DLL 日志为 `VIDEO 无法播放：libmpv 不可用且已禁用 MF 回退`；完整目录里为 `VIDEO 播放(mpv)`。

## #244 compact 模式下内容区必须用整个客户区
症状：开启「顶栏自动隐藏」后，视频顶部仍有一条 30px 黑边。
根因：内容区仍是「客户区 − chrome_height」算出来的，窗口尺寸里也预留了顶栏。
修法：`chrome_compact()` 为真时 `content` 直接取整个 client rect；`window_size_for` 的 `chrome_reserve` 置 0；`media_window_size` 新增 `chrome_h` 参数并由调用方按设置传 0 或 `chrome_height()`。
数字：big40.mp4 真机截图视频从 y=0 铺满整窗（1589×906），鼠标进顶部才出现 30px 顶栏。

## #245 视频窗口的置顶会被 `show_at` 覆盖，判定还要认 libmpv 字段

**症状**：预览视频时窗口没锁在最前端，点别的窗口就被盖住。
**根因**：`start_video` 里 `set_topmost(true)` 置过顶，但 `show.rs` 紧接着 `window::show_at(...)` 按 `config.topmost` 走 `HWND_NOTOPMOST` 覆盖掉；而且补判定的代码只写 `s.video.is_some()`——那是 MF 后端的字段，libmpv 路径用 `s.mpv`，恒为 `None` → 永不置顶。
**修法**：`show_at` **之后**再 `window::set_topmost(preview_hwnd.raw(), true)`，条件 `s.video.is_some() || s.mpv.is_some()`。
**数字**：真机 `DIMS compact/hover window=1589x906 client=1589x906 topmost=True`，两态都置顶。

## #246 mpv 只 `terminate` 不会立刻断声

**症状**：关掉预览窗（× / 空格 / Esc）后，视频声音还在继续响。
**根因**：`stop_video()` 直接 drop `MpvPlay` → `mpv_terminate_destroy` 只停播放器线程，音频输出线程关得晚。
**修法**：`qlr-platform/src/mpv.rs` 加 `MpvPlayer::stop_playback()`（`command(["stop"])` + `set_property("pause","yes")`），`stop_video()` 在 drop **之前**先调，`Drop` 里 terminate 前也补一次。
**数字**：发 `WM_QLR_ESCAPE` 后 `after-hide visible=False`、子窗口全销毁，日志 `VIDEO 停止并释放播放器` + `MPV stop_playback: stop rc=0 pause=true`。

## #247 顶栏浮出不能重设 mpv 子窗口尺寸，只能裁区域

**症状**：开启「顶栏自动隐藏」后，鼠标移到顶部浮出顶栏时，视频画面整体缩小并出现左右黑边。
**根因**：浮出时按 `chrome_rects().content` 重设 mpv 子窗口 rect，mpv 会按新尺寸重新渲染 → 缩放 + 黑边。
**修法**：自动隐藏开启时子窗口**始终铺满客户区**；顶栏浮出只用 `window::set_child_clip_top(hwnd, top)`（`CreateRectRgn(0, top, rc.right, rc.bottom)` + `SetWindowRgn`，`top<=0` 清区域；`SetWindowRgn` 失败/区域未过户时自己 `DeleteObject`）裁掉顶部 `chrome_height()`。`MpvPlay.clip_top` 记住上次值，只在变化时重设；`input.rs::video_zoom` 自动隐藏时 `content = rc`、`chrome_h = 0`，避免窗口高度重复计入顶栏。
**数字**：`KID hover` 两态子窗口均 `1589x894`；像素统计 `videoCols=0..1588`、`videoRows=40..903`；`compact` 顶部 30 行 mean=125.6 sd=58.7（画面），`hover` mean=39.9 sd=35.3（顶栏覆盖）。

## #248 跨窗口选区兜底只能给空格热键，跟随线程/预热一律不许

**症状**：预览图片时按空格，预览会跳到**另一个资源管理器窗口**里选中的视频；日志里每 ~90 ms 一条 `前台 "CabinetWClass" 无选区，回退到 browser 0x… 的选区（1 项）`。
**根因**：`qlr-platform/src/selection.rs::current_selection()`（`selection.rs:172-216`）在 `query_shell(前台)` 为空且前台是 shell 类时 `collect_browsers` 枚举**所有** browser 取第一个非空选区（`Source::Tab`）。这个函数同时服务跟随线程（`qlr-app/src/app/show.rs:67`）、投机预热（`qlr-app/src/app/render.rs:1522`）、`--probe-selection`（`qlr-app/src/app/boot.rs:80`）→ 前台没选区时预览自己跳到别的窗口的文件。#240/#242 只把 `LAST_SELECTION` 记忆搬去热键，枚举那段还留在严格函数里。
**修法**：`current_selection()` 删掉跨窗口枚举，只认前台窗口自己的选区；枚举搬进 `current_selection_for_hotkey()`（`selection.rs:222` 起），顺序＝严格选区 → 兜底1 枚举其它 browser（`Source::Tab`，日志 `热键兜底：前台 {:?} 无选区，改用 browser 0x{:X} 的选区（{} 项）`）→ 兜底2 `last_selection_fresh(root_key(fg).0)`（`Source::Remembered`）。
**数字**：`_bench/spacefix.ps1` 同脚本对照——修复版 S1/S2/S3 全 PASS（S2 跟随切换=False、跨窗口兜底=False）；1.15.9 基线 S2 FAIL（每 ~90 ms 兜底日志）。S3 `HOTKEY vk=0x20 fg=CabinetWClass … source=tab count=1` 证明 × 关窗后空格兜底没回归。
**教训**：一个「兜底」函数被多条链路共用时，宽松兜底必须按调用方拆函数，不能靠调用方自觉；断言要看「兜底有没有触发」的日志，不能只看「有没有跳转」——不支持的选中项（如目录）会把 bug 掩盖成 PASS。

## #249 浮层顶栏必须在正文之后补画

**症状**：开启「顶栏自动隐藏」后，鼠标浮出时视频有顶栏，图片/PDF 的顶栏始终不显示。
**根因**：`paint_chrome` 在浮层模式（`overlay=true`）下返回**整块客户区**而不是"扣掉顶栏的内容区"。位图通道（`paint_bitmap_at` / `paint_bitmap_fit` / `paint_bitmap_scaled` / `paint_video_full`）先画顶栏再把正文铺满客户区，正文把刚画的顶栏整条盖掉；视频走 mpv 子窗口 + `set_child_clip_top` 裁顶，所以只有图片/PDF 中招。
**修法**：`qlr-platform/src/window/chrome.rs` 加 `repaint_chrome_overlay(hdc, rc, chrome)`（`overlay && !compact` 才画），在四个绘制函数 blit 前补画一次。文档/文本/Office/PDF-flow 路径因为给绘制函数传的是 `Some(layout.content)`（顶栏以下）或已在末尾补画，不受影响，不要一起改。
**数字**：修复前浮出态图片顶栏像素全被正文覆盖；修复后顶栏文字与按钮在正文之上（待真机截图复核）。

## #250 「在其他应用打开」后必须补置顶

**症状**：顶栏点「在其他应用打开」，新程序起来后预览窗就不再是置顶窗，被别的窗口盖住。
**根因**：`open_external()` 只调 `ShellExecuteW` 就结束了；外部程序若是置顶窗，会排到本窗前面（本窗 `WS_EX_TOPMOST` 样式仍在，只是 Z 序被压）。
**修法**：`open_external(hwnd)` 成功后用 `window::is_topmost(hwnd)`（读 `GWL_EXSTYLE & WS_EX_TOPMOST`）判断"本窗本该置顶"：立即 `set_topmost(hwnd, true)`，再起 `TIMER_RETOPMOST`（0x7C / 300 ms）在 `boot.rs` 补一次，覆盖慢启动的外部程序。判据用样式而不是无条件补，避免把用户主动关掉的置顶又拉回来。
**数字**：日志 `在其他应用打开：… ok=true` 后应出现 `在其他应用打开后重新置顶`（debug 级）。

## #251 新建"第二窗口"必须挂齐初始窗口的全部计时器，尤其 TIMER_CHROME

**症状**：开「自动隐藏顶栏」后，预览图片 → 锁 → 关闭被锁窗 → 再打开预览，顶栏永久不显示（鼠标移到顶部也不浮出）。
**根因**：`pin_current()`（`qlr-app/src/app/show.rs:1239`）新建空驱动窗时挂了 `TIMER_FOLLOW` / `TIMER_WATCHDOG` / `TIMER_SHEET_KEYS` / `TIMER_RELOAD`，唯独漏了 `TIMER_CHROME`。自动隐藏开启时 `show_preview` 把全局 `chrome_hover` 置 false（`show.rs:704/938`），此后只有 `chrome.rs::on_chrome_hover_tick`（`chrome.rs:25-49`）的双阈值轮询能在光标回顶部时把状态翻回 true 并 `invalidate`——漏挂计时器则再无人轮询，顶栏从此收起。全局 `chrome_hover` 初始值 true，所以只有走过「自动隐藏 + 锁 + 关闭 + 再开」这条路径才触发；用户正式包 config 实测 `auto_hide_chrome:true`（默认 false）。
**修法**：`show.rs:1280` 补 `window::start_timer(new, TIMER_CHROME, CHROME_HOVER_MS)`。凡 `boot.rs` 初始驱动窗挂的计时器，`pin_current()` 新建的驱动窗都要逐一对照挂齐（RELOAD 已挂，CHROME 曾漏）；以后新增计时器同理，两处同步。
**数字**：E2E `_bench/verify-chrome-pin.ps1`（仓外）修复后 5 PASS / 0 FAIL；注释掉 `show.rs:1280` 重编后 4 PASS / 1 FAIL（第 5 步日志无「顶栏自动隐藏：显示」），恢复后回到 5 PASS。全量 499 passed / 0 failed / 17 ignored。
**教训**：顶栏自动隐藏把「是否显示顶栏」变成由轮询驱动的全局状态，任何新建窗口路径漏挂轮询计时器 = 该窗顶栏永久收起。多窗口/锁窗类功能要建「初始窗计时器清单」逐项核对，不能靠逐个想起来。

## #252 自动隐藏顶栏：所有「顶栏以下内容区」的入口都必须走 content_rect，不能只改开窗尺寸

**症状**：开「顶栏自动隐藏」后，窗口顶部空出约 30 DIP 一条白带（150% 屏截图像素白 52px），内容整体下移；只有图片/PDF/文本/表格（只要走 layout）中招。
**根因**：1.15.9/1.15.10 的 auto-hide 只改了 `show.rs::window_size_for`/视频/缩放中的 chrome_h，**`app/chrome.rs::frame()` 仍 `window::chrome_rects(client).content`（恒扣 chrome_height）**，`layout::from_client` 也走同一个 → auto-hide 收起时 geometry 仍留顶栏位置。另外 1.15.10 的 `repaint_chrome_overlay` 只补在 bitmap.rs 的四个绘制函数，text/pdf/sheet 的 paint 没有，浮出时顶栏被正文盖。
**修法**：`app/chrome.rs` 新增 `pub(crate) fn content_rect(client) -> RECT`（`chrome_auto_hide()` → client；否则 `chrome_rects(client).content`）和 `chrome_inset() -> i32`（auto-hide → 0，否则 `chrome_height()`）；`frame()`、`layout::from_client`/`content_size_of`/`reserve_for_window`、input 的 `set_zoom_to`/`clamp_media_resize`、media/boot/shell 的 content 统一替换。`text.rs` 三处、`pdf.rs::paint_pdf_flow`、`sheet.rs::paint_sheet` 在正文后补 `repaint_chrome_overlay`。
**教训**：auto-hide 不是只在开窗时扣一次——所有「client→content」的入口（布局/命中/尺寸/滚动条）都要统一。全仓 grep `chrome_rects` 逐点确认。

## #253 `sheet_autofit` 的列宽/行高上限是 DIP，必须 `dpi::cpx(MAX_COL_W)`

**症状**：150% 缩放下 Excel 最后一列被硬裁（列宽全部恰好 160px），文字只显示一半。
**根因**：`qlr-platform/src/window/sheet.rs::sheet_autofit` 里 `MAX_COL_W=160`、`MAX_ROW_H=90` 被直接当物理像素用；同文件 `Metrics::current()` 的 header/pad 用 `dpi::cpx` 已缩过。150% 时 `cpx(160)=196`，实际把列 clamp 在 160 物理=107 DIP。
**修法**：`let max_col_w = dpi::cpx(MAX_COL_W); let max_row_h = dpi::cpx(MAX_ROW_H);`，三处 `.min(...)` 改用它。测试线程 DPI=96 无回归。
**数字**：截图列界 61/178/338/498/.../1735，11 列宽 117/160×7/118/160/159 → 全 160 上限；修后 150% 上限 196。

## #254 大 Excel：64MB 的 `MAX_ENTRY_BYTES` 挡了合法 worksheet；失败态不清 pages 会「滚一下又出来」

**症状**：打开大 xlsx 报 `渲染失败：xl/worksheets/sheet9.xml 解压后有 215196793 字节，超过单条目上限 67108864`；「实际点击一下或者滚动一下就出来了」。
**根因 A**：`qlr-render/src/sheet.rs::read_part` 的 declared 检查用全 zip 的 `MAX_ENTRY_BYTES=64MB`，大表 worksheet 合法却被拒。**根因 B**：`app/render.rs::on_render_done` Err 分支没有清 `s.pages`/`s.page`（上次文档留下的），`on_wheel_inner` 走 `step_page` 拿旧 page 再次 `request_render` → 又画出成功画面。
**修法**：`sheet.rs` 新增 `MAX_WORKSHEET_BYTES = 512*1024*1024`、`SheetWindow`（1MiB 窗口缓冲）+ `parse_worksheet_stream`（逐 `<row>` 流式读，内存只跟一行成正比），`read_worksheet` 走它、不占 MAX_TOTAL_BYTES；`on_render_done` Err 里 `with_state(|s| { s.pages=None; s.page=0; })`。
**验证**：`streaming_worksheet_matches_the_string_parser`、`worksheet_over_64mb_streams_instead_of_being_rejected`；`cargo test -p qlr-render` 189 passed。
**教训**：任何「渲染失败」都要把与旧内容相关的 state（pages/page/scroll）一起清掉，否则滚轮/点击会重入旧路径。

## #255 jpeg-decoder 的 `scale` 只保证**至少一维**不小于请求，另一维会小 1 像素 → 发虚

**症状**：4K/大 JPEG 预览模糊，和 Photos 观感差。
**根因**：`render_jpeg_scaled` 用 `fit_within_opt` 算 `want_w×want_h`，`decoder.scale(want_w, want_h)` 在 5000×4000 → want 1251×1000 时 1/4 档只解出 1250×1000（宽少 1 px）→ `scale_rgba_to_bgra` 撞「一维放一维缩」返回 None → `image::thumbnail` 再缩一次再被 `fill` 拉伸。
**修法**：`render_jpeg_scaled` 拿到 dw/dh 后 `while dw < want_w || dh < want_h { decoder.scale(dw+1, dh+1) ... }` 把档位往上抬到两维都够（到原尺寸即停，防死循环 `nw==dw&&nh==dh` break）。
**教训**：第三方库的「scale」语义（at least one axis）不能按直觉当「至少 cover」。

## #256 #8 极端高图「最小宽 240 兜底」把内容区拉变形后，位图也要按整盒出帧（别按等比缩回136）

**症状**：1080×8000 超长图：窗口 240×1010（#8 把内容区宽从 136 抬到 240）但位图仍按等比 136×1010 → `paint_bitmap_at(fill=true)` 每帧 GDI HALFTONE 横拉 1.78× → 糊、缩放/移动卡顿、黑边观感。
**根因**：`qlr-render/src/image_view.rs` 的 `fit_within_opt` / `thumbnail_dims_for` 都按原图等比算出 136×1010，不知道调用方是有意拉宽的变形盒。
**修法**：新增 `box_is_distorted(src_w,src_h,max_w,max_h)`：`src_aspect < 0.25 && box_aspect/src_aspect > 1.05`；`render_target_size` → distorted 时返回整盒 `(max_w,max_h)`，`render_via_image`/`finish_rgba` 对 distorted 用 `image::imageops::resize(..., Triangle)` 到整盒（不 thumbnail），`render_png_boxed` distorted 放大档返回 None 退回整解（否则流式降采样稀疏→花屏）。
**数字/判据**：1080×8000 → 240×1010 被认（1.78×），1080×5000→240×1010 也认（1.10×）——阈值不能取 1.5；1920×1080→1588×894/880×748 不认。单测 `distorted_box_renders_the_whole_box`。
**代价**：zoom 大时按整盒出帧（24MP @ zoom=8）可能更慢；未做可见区局部绘制。

## #257 PDF 签名 Widget 注释的 AP 外观要 FPDF_FFLDraw 才能画（FPDF_ANNOT 不够）

**症状**：`光明致优DHA鲜牛奶195ml (1).pdf` 首页预览「差别很大」：顶部 CMA 红标 / ilac-MRA / CNAS 蓝标和右缘红章全没有（一大片白），正文正常。
**根因**：这些彩色图标不是页面 XObject（底图只有水印），是 `/Annots` 4 个 `/Widget /FT /Sig` 签名域的 `/AP /N` Form XObject；`FPDF_RenderPageBitmap` 的 `FPDF_ANNOT(0x01)` 只画普通注释，签名表单外观必须 `FPDFDOC_InitFormFillEnvironment(doc, &FPDF_FORMFILLINFO{version:2})` 后 `FPDF_FFLDraw(form, bitmap, page, 0,0,w,h,0, FPDF_ANNOT)`。
**修法**：`qlr-render/src/pdf.rs` 动态加载 optional 的 `FPDFDOC_InitFormFillEnvironment`、`FPDF_FFLDraw`、`FPDFDOC_ExitFormFillEnvironment` + `#[repr(C)] FormFillInfo{version:c_int,_reserved:c_int,callbacks:[usize;128]}`（置 version=2）；`render_page` 在 `FPDF_RenderPageBitmap` 后接 FFLDraw；缺符号退回原行为。
**数字**：630×890 直调：修前 sat 659（顶 150 行 0）→ 修后 12568（顶 7121）；参考图 18872（7165）；ctypes FFLDraw 12595（7112）。`cargo test -p qlr-render` 189 passed/10 ignored，clippy 0。

## #258 WinHTTP 的 DEFAULT_PROXY 不读系统代理设置

**症状**：用户开代理，ql 自动更新仍慢/走直连。
**根因**：`WinHttpOpen` 传 `WINHTTP_ACCESS_TYPE_DEFAULT_PROXY(0)` 只读 WinHTTP 自己的静态配置（`netsh winhttp`），不继承 Windows 设置里的代理/PAC。
**修法**：改传 `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY = 4`（Win10/11），`qlr-platform/src/net.rs` 的 `get_string` 与下载两处都改；不要只改其中一处。

## #259 改 config 后不调用 setter，当前窗口不会变；别用 is_topmost(hwnd) 当用户意图

**症状**：设置里关「窗口置顶」后当前窗还置顶；「用其他应用打开」后取消的置顶又回来了。
**根因**：`on_settings_saved` 只 `s.config = config.clone()`，没对当前 host 调 `window::set_topmost`；`chrome.rs::open_external` 用 `window::is_topmost(hwnd)`（当前样式）而不是 `config.topmost` 做判据并 `set_topmost(true)`。
**修法**：`on_settings_saved` 里 `window::set_topmost(h.raw(), config.topmost || video)`（video 强制置顶）；`open_external` 的 wanted 读 `config.topmost || video`。窗口样式类设置保存后要立即 apply。

## #260 拖窗手形光标用 WM_SETCURSOR 的 drag_from 分支

**症状**：按住拖动窗口位置时还是箭头（用户要小手）；改大小箭头也要保。
**修法**：`qlr-platform/src/window/mod.rs` `CursorKind` 加 `Hand`（`IDC_HAND`）→ `boot.rs::WM_SETCURSOR` 先判 `dragging.any() → dragging.cursor()`，再 `drag_from.is_some() → Hand`，否则 `over.cursor()`；`input.rs::on_drag_start` 在 `set_capture(hwnd)` 后 `window::set_cursor(Hand)`。

## #261 winmm timeSetEvent 的周期回调会积压，补间要 TIME_ONESHOT 逐帧续

**症状**：320ms 补间的 ZOOM 记录出现 0–2ms 三连发 + 19–25ms 空档的 burst（同一宽度重复 16 次）。
**根因**：`timeSetEvent(..., TIME_PERIODIC)` 的回调在 UI 线程忙时积压，醒来补发多个 WM_TIMER。
**修法**：`qlr-platform/src/video.rs` 用 `TIME_ONESHOT` 的 `start_zoom_pacer(hwnd, delay_ms, timer_id)`，每帧 `zoom_anim_tick` 再约下一帧；tick 16ms。修后 19 条 ZOOM / 304ms，Δ15–20ms 均匀。

## #262 补间中不要拿旧位图 HALFTONE 拉伸；预渲染终点帧别被 on_render_done 清掉

**症状**：320ms 补间全程发糊（旧位图被 `paint_bitmap_scaled` 拉伸），放大后直到高清帧到前都模糊。
**根因**：新尺寸的 `request_render` 要 30–47ms 才回；正常回调 `on_render_done` 会把 `zoom_preview` 清掉，提前预渲染的终点帧会被当 1:1 裁剪。
**修法**：`start_zoom_anim` 先按终点尺寸 `request_render`；`render.rs::on_render_done` 仅 `zoom_anim.is_none()` 才清 `zoom_preview`。修后 32ms 时收到的 `1089x612` 帧覆盖剩余 17 帧。

## #263 回退按用户点名的特性粒度，不要按迭代时间整段倒带

**症状**：用户说只撤回 1.61 和步长时按时间线整段回退，把已经认可并想保留的「图片缩放动画」开关也删掉了（用户：「设置项都不见了，开关需要保留」）。
**修法**：回退前逐项列清保留/撤回表（开关是保留项），回退后查 `settings.rs` 的 Row 与 `config.rs` 字段是否还在。本次最终状态：21:59 同版补丁 + 只补回 `Config.zoom_animation` 开关（默认 true），`zoom_wheel_limit_*` 与累乘不恢复。

## #264 高频采样的 tick 可以在 TIME_ONESHOT 下缩到 4ms；不能用回 TIME_PERIODIC

**症状**：320ms/16ms 的补间被评价「滚轮还是快」；想靠更高频采样、降滚轮速度改善。
**根因/边界**：每帧重绘本身约 15ms（4K 图），4ms tick 只比 8ms 多 3 条，不能把渲染提速；#261 的 burst 来自 `TIME_PERIODIC` 回调积压，不是 8ms 这个间隔本身。
**修法**：仍用 `TIME_ONESHOT` 一帧一约，`ZOOM_ANIM_MS` 320→480、`ZOOM_ANIM_TICK_MS` 16→8→4。4K png 单次 `--wheel 120`：基线 17 条/319ms/均19.9ms；8ms 28/475/17.6；4ms 31/474/15.8（复测30/478/16.5），min4 max22–23、无≥30ms空档，终点1.10。测量含最终静止帧。

## #265 2ms 的 TIME_ONESHOT 不会让帧数再翻倍：瓶颈是每帧 ~15ms 重绘，不是 tick

**症状**：4ms 基础上按用户要求把 `ZOOM_ANIM_TICK_MS` 再减半到 2，预期帧数/帧间隔再线性改善。
**实测**：2ms 两跑 30 条/481ms/均16.6ms（min2 max25）、34 条/482ms/均14.6ms（min2 max26），与 4ms 的 31/474/15.8、30/478/16.5 基本同档（平均15.6 vs16.2ms，差0.5ms）；<10ms gap 只6/11个，其余仍16–24ms，无≥30ms，终点1.10。
**结论**：`timeSetEvent` 的 2ms 间隔本身能触发，但每帧 `set_zoom_to` 重绘约15ms占主导；2ms 只能作为试验值（用户要求试），不要把“高频采样”宣传成翻倍提速。

## #266 同日多轮试验的“1.15.14”临时号对外统一改为 1.15.13

**症状**：2026-12-15 晚多轮内部迭代都沿用 1.15.14，用户最后要按 1.15.13 发版并清理多余版本。
**修法**：对外版本号只认 `Cargo.toml`/`Cargo.lock`/`qlrust.rc`/`README.md` 的 1.15.13；文档保留旧条目并在顶部/末节说明“1.15.14 是内部试验临时号，并入 1.15.13 发布”，不追改历史数字以免误读测量记录。`dist` 只留 `qlrust-1.15.13-win64{,.zip}`。

## #267 GPU 图片层启用后 repaint 必须用 BeginPaint/EndPaint 早退，不能直接 return

**症状**：接上 `image_layer` 后窗口不住收 `WM_PAINT`（日志 `wm=0x000F` 几秒 20 万行），画面空白。
**根因**：`chrome.rs::repaint` 的 GPU 早退只 `return`，没有 `BeginPaint/EndPaint`；原 GDI 绘制又走 `InvalidateRect`，形成 WM_PAINT 风暴。
**修法**：`window::clear_paint(hwnd)` 做 BeginPaint/EndPaint；`repaint()` 在 `image_layer::is_active()` 时 `clear_paint(hwnd); return;`。`wm=0x000F` 从 2361→3 条，截图层正常。

## #268 无窗口图片层用 DComp over HWND，没有新窗口；shadow 全删后不再有任何窗口阴影

**设计**：D3D11（HARDWARE→WARP fallback）→`CreateSwapChainForComposition`→`DCompositionCreateDevice`→`CreateTargetForHwnd(preview_hwnd,true)`；`CreateSwapChainForComposition` 不绑定 HWND，目标是现有 preview HWND 的 DComp tree。D2D `DrawBitmap` 用 HIGH_QUALITY_CUBIC，位图 `set_image` 只在 render 完成时上传，缩放只换目标矩形；`show/hide` 每次重建/丢弃整层。删除 window/shadow.rs 后窗口没有阴影，属预期。

## #269 无窗口 GPU 图片层必须恢复旧窗口几何：初始用 window_size_for rect，缩放每帧仍 resize_around_center

**症状**：GPU test 版图片开窗铺满工作区（大黑框），用户说「我要的是原来有窗口的时候，那种大小，区别只是没有窗口了」。
**根因**：`show.rs` GPU 分支初值直接用了 `work`；`input.rs::set_zoom_to` 的 GPU 早退只改 `s.zoom`，不调 `resize_around_center`。
**修法**：初始 `window::show_at(preview_hwnd.raw(), rect, config.topmost)`（`window_size_for`）+ `image_layer::set_view(width,height)`；删早退，每帧先 `window::resize_around_center(cw,ch+reserve)` 再 `set_view(cw,ch+reserve)` + `present(new,bw,bh,reserve)`（`present` 在 view 内居中，`top_inset` 留 30）。4K 实测 1589x924→1748x1013，截图 bbox 1589x894/1748x983（窗高−30，无黑框），旧日志同 `开窗尺寸1589x924`。

## #270 with_state 的闭包里不能再调会 with_state 的 helper（非重入 Mutex 自锁）

**症状**：修 GPU 顶栏后 WM_PAINT 进去就挂死，Event 1002 Application Hang 30s 被杀、app.log 停在 RENDER 后无后续。
**根因**：`with_state(|s| (s.zoom, chrome_inset()))` 里 `chrome_inset→chrome_auto_hide→with_state` 再锁同一 std::sync::Mutex。
**修法**：先 `let zoom=with_state(|s| s.zoom)...; let inset=chrome_inset();` 分两步。

## #271 DComp visual 在 HWND 的 GDI 内容之上：GPU 图片模式的 chrome 也要当 D2D 纹理画
**症状**：GPU test 版顶栏按钮看不见但仍能点（截图顶部黑条）。**根因**：repaint 的 image_layer 早退只 clear_paint，GDI chrome 被 DComp swapchain 盖住。**修法**：`window::chrome_to_bgra` 离屏 DIB 走原 `paint_chrome`，`image_layer::set_chrome` 在 `draw` 和图片同 frame DrawBitmap（top 0），每次 repaint 调一次。

## #272 WH_MOUSE_LL 的滚轮命中只看 GetWindowRect 会穿透设置窗
**症状**：设置窗在图片预览上面仍被滚轮滚动图片缩放。**根因**：`mouse_proc` 只凭 preview 窗的矩形包含 cursor 就 PostMessage(WM_QLR_WHEEL)。**修法**：再 `WindowFromPoint(pt)` + `GetAncestor(GA_ROOT)==hwnd` 才转发。验证：设置窗前景滚 3 格→设置列表从快捷键到高级，WHEEL/ZOOM 计数不动。

## #273 无窗口 GPU 层的缩放上限必须按工作区 `min(宽,高−顶栏)` 算，不能只看 ZOOM_MAX
**症状**：图片放大到 8× 超出工作区，屏幕被裁、感觉异常。**根因**：`set_zoom`/`wheel_zoom` 只夹 ZOOM_MAX=8，窗口尺寸直接跟 zoom。**修法**：`zoom_work_cap(work_w,work_h,base_w,base_h,reserve)` 用 min 比并向下取 0.01，`max_zoom_fit()` 仅图片 GPU 层启用；`set_zoom`/`wheel_zoom` 同夹。验证：1920x1040 1200x600 60→1.60，2000x700→1.13；单测 `work_area_zoom_cap_stops_at_both_edges`。

## #274 GPU 静态位图分支要提前写页状态（page/pages/pdf_outline），GPU 顶栏要带 PageBox
**症状**：把 GPU 分支从 Image 扩到 PDF/SVG 时，若照原早退，翻页/目录/页码框都读不到当前文件状态；`Chrome.page=None` 会无页码。**修法**：`uses_gpu_bitmap_layer(kind)=Image|Pdf|Svg`；在 GPU 分支前先写 page/pdf_page/pages/pdf_outline/toc，GPU repaint 的 `Chrome.page` 照普通分支构造 PageBox。`if !uses_gpu_bitmap_layer` 才 `image_layer::hide()`。验证：pdf_8page/svg/png 三份 smoke RENDER 成功、`PAINT bitmap=0`（全走 GPU）。

## #275 GPU 分支整帧早退不能接 PDF/SVG：会吞掉 flow view、目录与滚动条
**症状**：PDF 的滚动栏、翻页、目录全部消失（只剩单页位图）。**根因**：`uses_gpu_bitmap_layer` 扩成 Image|Pdf|Svg，`show_preview` GPU 分支先早退，没走 `paint_pdf_flow_view`/`paint_overlays`。**修法**：回退为仅 `Kind::Image`，并加 `gpu_bitmap_layer_only_for_raster_image` 单测。**验证**：pdf_8page.pdf `SHOW ... kind=pdf` → `RENDER gen=1 bitmap 619x876`。

## #276 已可见视频切窗口尺寸前要 WM_SETREDRAW 冻结，否则旧帧先按新客户区重画
**症状**：MP4 默认尺寸和记忆尺寸不同时闪一帧。**根因**：`set_client_size` 时窗口已可见，旧帧被按新客户区重画。**修法**：`show_preview` 在 `kind==Video && visible` 时先 `set_redraw(false)`，`shown_at` 后 `set_redraw(true)`（RDW_UPDATENOW）；`video_zoom` 原有同款冻结保留。

## #277 对可见窗口 `set_redraw(false)` 再改尺寸，会变成「透明窗口从小到大」
**症状**：切换视频时窗口像透明层由小变大，底部旧进度条与顶部新进度条同时可见，用户明确说“看到动画了”。**根因**：`freeze_video_switch` 在 `set_client_size` 前 `set_redraw(false)`，窗口无内容可合成，DWM 在尺寸变化期间显示透明/残留层。**修法**：撤销该冻结（2026-12-18），视频先保持原行为；后续若要防闪，必须避免在可见窗口上做“改客户区再重绘”，改为先隐藏/一次性 `SetWindowPos` 或 DComp 整体提交。

## #278 视频预览后 UI 线程的 IShellWindows 全空：要在新 STA 线程重查
**症状**：视频预览后按空格 `HOTKEY vk=0x20 fg=CabinetWClass source=none count=0` 连刷 80+ 次，什么文件都打不开；同一时刻 `跟随选中项 →` 的跟随线程还能正常拿到选区。**根因**：长驻 UI 线程的 COM/ShellWindows 状态在视频预览后失效（缓存实例、`shell_windows_new()`、枚举 browser 全空），与选区是否真存在无关。**修法**：`selection.rs::current_selection_for_hotkey` 末级 `selection_on_fresh_thread(fg)`：新建线程 `init_com()`（STA）+ `selection_of_hwnd(fg)` + `uninit_com()`。教训：STA 的线程局部 `IShellWindows` 不能跨线程共享，新线程要自己 CoInitializeEx。

## #279 视频预览里空格变「关闭预览」：`video_selected_differs` 空选区不能算「变了」
**症状**：视频预览后按空格会 `HIDE` 而不是暂停；`on_hotkey_toggle` 的 visible 分支走了 `hide_preview()`。**根因**：12-18 把 `video_selected_differs()` 的空选区改成 `.unwrap_or(true)`，空选区被当成“选的是别的文件”，0x20 放回 `on_hotkey_toggle`（该路径 visible 即 hide）。**修法**：回 `.unwrap_or(false)`：视频预览里空格只播放/暂停，关只能点顶栏 ×。**另**：托盘双击不能 `show_preview(None)`——`path.or(last)` 会把已关闭的 `last_path` 视频重新弹出；改 `toggle(None)`（未显示 no-op）。

## #280 GPU 图片缩放要“滚轮只改 GPU transform，手势结束才落窗口/补高清”，不能每档 SetWindowPos + request_render

**症状**：缩放像旧 GDI 体验，放大时右边/下边先黑、画面跟不上；撤补间、先 present 再 resize 都“没改进”。**根因**：每档滚轮都 `resize_around_center`+`request_render`（DWM 会在新帧前暴露新露出的黑区；每帧解码重出图也慢）。**修法**：`set_zoom_to` 的 `gpu_direct` 分支只 `image_layer::present(new,bw,bh,reserve)`（D2D DrawBitmap 目标矩形、GPU 的高质量采样、swapchain `Present(1)` vsync），`start_timer(TIMER_ZOOM_SETTLE=0x7e,140ms)` 重置 debounce；`input::zoom_settle_tick` 停手后一次 `set_view→present→resize_around_center→present→request_render(cw,ch)` 并 `log_info "ZOOM 落定 …"`；hide_preview 的 stop_timers 含它。**验证**：4K png 8 wheel@35ms → `ZOOM 9 / RENDER 2`（gen2 1644x924 40ms），此前每档 `RENDER gen=138..139`。**坑**：新定时器 id 0x7e 必须收进 hide_preview 的 stop_timers，否则隐藏后残留。

## #281 GPU 图片缩放要「每帧旧窗口尺寸 set_rect + DComp 只替代 GDI」，不是只改 transform 也不 resize（1.15.15 的结论被用户否定）
**症状**：1.15.15 的“滚轮只改 GPU transform、停手 140ms 一次性放大窗口”被用户说成「像多了一个窗口」；用户给出的 12-17 路线是「初始按旧逻辑尺寸 show_at；缩放动画每帧仍调用旧的那套窗口尺寸计算并 set_rect，让可见画面的外边界和以前窗口一模一样；DComp 只负责替代原来的 GDI 绘制；画面大小、缩放节奏、手感和旧版一致」。**根因**：我们把 `WHEEL_ZOOM_ANIMATION` 写死 false + gpu_direct 不 resize + 自创 settle 定时器，三处都偏离既定路线。**修法**：恢复 `zoom_animation && Image` 补间；gpu_direct 分支 `resize_around_center(cw,ch+reserve)`→`image_layer::set_view(cw,ch+reserve)`→`present(new,bw,bh,reserve)`→（render=true 才）`request_render`；删 TIMER_ZOOM_SETTLE/zoom_settle_tick。**验证**：4K probe RENDER gen2..10 逐帧到 716x403、无 UISTALL。教训：#280 的结论只适用于「窗口不变、纯 GPU transform」的异想方案，用户要的是旧几何的动画。

## #282 DComp swapchain 尺寸是**硬边界**：视口/目标矩形超出就画不出来，必须按视口重建

**症状**：GPU 图片层里滚轮放大，右边和下边一块纯黑；窗口明明变大了，画面却只在新区域里露出一部分，用户说“像退回 GDI”。**根因**：`image_layer::show()` 只用工作区尺寸创建了一次 swapchain（1796x1040），`set_view()` 只改我们的画布坐标系，而 D2D 的 `DrawBitmap` 目标矩形一旦超出交换链表面，超出部分**被裁剪丢弃**（DComp visual 的面积 = swapchain 面积，不是窗口面积）。**修法**：`draw()` 入口 `ensure_size(视口)`——`SetTarget(None)` 先摘目标 → `ResizeBuffers` → 按新 surface 重建 back bitmap → `SetContent`+`Commit`（尺寸向上取 128 倍数避免每 1px 重建，上限 16384 是 D3D11 纹理硬限）。**数字**：修前 4 档滚轮黑像素 11.44%/26.60%/39.19%/49.67%，修后全 0.00%。

## #283 `Present(1)` + 缩放前 `set_view` 的组合会让“放大”看起来迟一拍

**症状**：放大后总要再滚一下才跟上，画面比窗口慢。**根因**：两件事叠加——(a) 每帧 `Present(1)` 等 vsync，占用消息泵；(b) 缩放动画把真正的高清帧推迟到 480ms 后的 `request_render`，中间几帧靠放大旧位图。**修法**：`Present(0)`（合成器自己排队）+ 滚轮每档直接 `set_zoom` 并**同拍** `resize_around_center` + `present_offset`，不再补间；`on_render_done` 在 GPU 帧成功后不再 `invalidate`（同一帧别画两遍）。代价是每档一次解码重出图（1080p 16–24ms，4K 40–77ms），但手感是“立刻跟上”。

## #284 `ID2D1DeviceContext::SetTarget(None)` 必须在 `ResizeBuffers` 之前，否则拿到 `DXGI_ERROR_INVALID_CALL`

**症状**：视口变大后 `ResizeBuffers` 返回失败，日志一行 `交换链重建失败`，画面停在旧尺寸继续黑。**根因**：D2D 设备上下文仍持有 swapchain 后缓冲的 `ID2D1Bitmap1` 引用，交换链有未释放的 buffer 引用时 `ResizeBuffers` 直接 `INVALID_CALL`。**修法**：`self.dc.SetTarget(None::<&ID2D1Image>);` + `self.back = None;` 再 `ResizeBuffers`，成功后用新 surface 重新 `CreateBitmapFromDxgiSurface` 并 `SetTarget`。**另**：`windows` crate 里 `SetTarget` 返回 `()`（clippy `let_unit_value`），`CreateBitmapFromDxgiSurface` 在 rust 2024 的 unsafe fn 内仍要显式 `unsafe {}`；`DXGI_FORMAT_UNKNOWN` 在 `Dxgi::Common`、`GetClientRect` 在 `WindowsAndMessaging`，别在 `Gdi` 里找。

## #285 缩放"上限"必须作用在**窗口**上，位图尺寸只跟 `base×zoom` 走

症状：想给放大加个上限，第一反应是把 switch 里的 `zoom` 夹到一个"窗口能装下"的值。结果上限悄悄变成了"位图分辨率上限"——用户放到 8× 看到的是模糊的放大，而不是"窗口满屏 + 更清晰的局部"。

根因：`set_zoom_to` 一份 `zoom` 同时驱动两件事——窗口尺寸与位图尺寸。夹 `zoom` 会同时夹住两者。

修法：`zoom` 只按 `ZOOM_MIN..=ZOOM_MAX` 夹；**窗口**尺寸走 `show::media_window_size(work_area, …)`（上限工作区、下限 `min_window_w/h`）；位图仍按 `base×zoom` 渲染。窗口铺满后位图比窗口大 → 平移看局部（1.0.2 的既定行为）。

数字：1920x1080 工作区、16:9 4K 图，窗口 1.0× 时 1589x924 → 封顶 `1795x1040`（高度先到顶，宽度受 16:9 约束），继续放大窗口不动、`RENDER` 的位图尺寸继续按 1.1 倍增长。

## #286 缩放的"跳动"要用**一次性**高精度定时器，别用周期回调

症状：2ms 的 `timeSetEvent(TIME_PERIODIC)` 做补间时，UI 忙起来回调就积压，恢复时一次簇发 3 条、簇间 19–25ms，画面一顿一顿。

根因：周期回调不关心上一帧有没有落完；`SetTimer` 的 2ms 又会被系统卡到 20–31ms。

修法：`TIME_ONESHOT` + `zoom_anim_tick` 落完这一帧再约下一帧（`video::start_zoom_pacer`），回调只 `PostMessage(WM_TIMER)`。窗口宽实测 `1589→1630→1680→1709→1728→1740→1746→1748`（~480ms，单调、无簇发）。

## #287 窗口尺寸封顶在工作区 ⇒ swapchain 永不重建 ⇒ 快滚不闪

症状：滚轮连滚时偶发一闪（露出窗口底色）。

根因：`image_layer` 的交换链在 `show()` 时按工作区建；旧逻辑窗口随 zoom 长到 5637x3200，视口超过交换链 ⇒ `ResizeBuffers` 重建，重建期交换链没有已提交内容，DWM 露底。

修法：见 #285，窗口 ≤ 工作区。日志断言：缩放全程 `image_layer` 重建条目 0 条；15 档 @30ms 连发抓 28 帧，黑像素全 0.00%。

## #288 补间期间的 `set_zoom_to` 日志要按步长阈值过滤

症状：加了 2ms 补间后，`ZOOM x -> y` 一条补间就 200+ 行，日志 4MB 很快滚掉真错误。

根因：`set_zoom_to` 的 `render=false` 分支原本只在右键拖动时走（一次拖动几十帧），现在补间每帧也走。

修法：`render=false` 时只在单步相对变化 ≥2% 打 debug；滚轮每档打一条 info `ZOOM 档数=N（补间 → x.xx×）`（冒烟脚本靠它断言滚轮生效）。

## #289 缩放"上限"要夹 **zoom**，只夹窗口会得到"图放大了但窗口没动"

症状：按"窗口封顶工作区"实现后，用户继续滚，窗口不动而画面继续被裁着放大——看着像图片还在一块块变大，而不是"到顶了、放不大了"。用户原话：「窗口和图片是一个东西，要放大就一起放大，要缩小就一起缩小」。

根因：`zoom` 同时驱动窗口和位图。夹窗口 = 位图继续长，`DrawBitmap` 目标超出视口 → 只能看到中间一块被裁的放大图。

修法：按窗口的夹取规则反解允许的 zoom 区间（`input.rs::image_zoom_limits`），在**写 `s.zoom` 之前**夹住：

```
hi = min(工作区宽 / base_w, (工作区高 − 顶栏) / base_h)
lo = min_window_w / base_w
```

数字：4K 图 1920x1040 工作区，`hi` 落在 `1797x1040`（16:9 高度先到顶、宽 1797 给足比例），第 21 档起 `STOPPED`；`lo` 落在 `240x165`，第 27 档起 `STOPPED`。

## #290 GPU 顶栏纹理必须按**视口宽**贴，并在补间落定后重建

症状：窗口缩小时右上角的锁/↗/× 一个个消失（顶栏 110px 区的图标像素比例 5.36% → 2.18%）。

根因：顶栏是离屏纹理，按 `chrome_size` 1:1 贴；缩放途中纹理还是上一帧宽度，`DrawBitmap` 目标右边界超出视口，最右边的按钮被裁掉。另外 `request_render` 命中缓存时不会回调 `on_render_done`，所以"等渲染完再重建纹理"也不可靠。

修法：`image_layer::draw` 的顶栏矩形 `right` 取当前视口宽（横向拉伸，按钮钉右）；`zoom_anim_tick` 结束时**无条件** `chrome::repaint` 重建一次。修后全程 5.00%。

## #291 缩放时的"白边"有两个来源：圆整缝 + 窗口先改、visual 后到

症状：缩放过程中顶栏正下方（以及右侧/底部）有一条白边闪过。

根因：①窗口内容区高度是 `round(cw/aspect)`、位图高度是 `round(base×zoom)`，能差 1–2 px；图比内容区矮一点又居中 → 顶栏下方、最底部各露一条白。②`set_zoom_to` 先 `SetWindowPos` 再 `present`，窗口已经变大、DComp visual 还是旧尺寸，多出来那条露的是窗口底色；`Present(0)` 只是不等垂直同步，挡不住这一拍。

修法：①`present_at` 里"可用区 − 目标 ≤2px"直接当铺满；②先 `present_at(target_view)` 把交换链扩到目标尺寸并铺好整帧，再 `SetWindowPos`，最后按真客户区补一帧。

数字：4K 图 70 档（240x165 ↔ 1796x1040）逐档检查，顶栏下方 12px 与底部 8px 白像素 0.00%。

## #292 离屏顶栏纹理必须跟客户区同宽，否则按钮被拉扁

症状：缩放后顶栏的锁/↗/× 与标题横向变形（窗口越窄越明显）。

根因：顶栏画成离屏 BGRA 位图交给 `image_layer` 贴到视口宽；纹理只在 `repaint()` 时重建，缩放过程没有 repaint，旧宽度纹理被拉成新宽度。

修法：抽出 `gpu_chrome_present(hwnd, force)`（`force` 或客户区宽度变化才重建），`repaint()` 用 `force=true`，缩放每档用 `force=false`；`LAST_CHROME_W` 缓存宽度，`image_layer::hide()` 时 `forget_gpu_chrome()` 作废。

数字：关闭按钮字形包围盒在 319/467/827/1466/1800 五档恒为 5×5、右间距 17px。

## #293 `SetRedraw(FALSE)` 期间 `BeginPaint` 会拿到 0×0 裁剪区，把更新区"画"没

症状：视频缩放过程中顶栏/进度条重绘闪烁——顶栏上下各一条、进度条重影，条间透出底下的窗口；日志里 `PAINT kind=Video` 却量不到 `HEADER`/`BAR` 矩形。

根因：`WM_SETREDRAW(FALSE)` 期间窗口不累积失效区，`BeginPaint` 返回的 `ps.rcPaint` 是 **0×0**；`paint_video_shell` 在该裁剪区里画等于什么都没画，但 `BeginPaint` 已经把整窗更新区验证掉了 → 解冻后也不会再补一次画。每档缩放开两次这样的空画，`SetWindowPos` 到第一条**有效**顶栏绘制之间隔 0–32 ms，这段时间屏幕上就是"新窗口几何 + 旧顶栏 + 旧进度条"，DWM 用窗口底色/下面窗口补缝。

修法：这类"父窗 GDI 给 GPU 子窗画外框"的场合一律 `GetDC` + 直接画 + `ValidateRect(hwnd, None)`，不经过 `BeginPaint` 的裁剪区；也只是这样 `SetRedraw(FALSE)` 才真的只用来压闪烁而不是把绘制吞掉。

数字：baseline 空画 2 次/档、有效顶栏绘制延迟 0–32 ms；改后日志里 `PAINT` 不再出现 0×0 裁剪。

## #294 视频的顶栏/进度条要走 DComp 浮层，且**先提交再 `SetWindowPos`**

症状：即使父窗绘制已修好，缩放时顶栏与进度条仍会比视频画面"晚一帧到位"，快速连滚时肉眼可见错位/重影。

根因：mpv 画面是 GPU 子窗交换链，顶栏/进度条是父窗 GDI，两条通道各自等自己的下一拍（`WM_PAINT` / 子窗重定位），窗口几何一改就必然有先后。

修法：`crates/qlr-platform/src/strip_layer.rs` 给顶栏、进度条各建一条 `CreateSwapChainForComposition` 交换链，挂同一个 `IDCompositionTarget` 的两个 visual，两条都 `SetContent` 完才 `Commit()` 一次（原子），宽度靠 `IDCompositionVisual::SetTransform2(&Matrix3x2)` 横向缩放（缩放连发不必重建缓冲，`ResizeBuffers` 只在跨 128 倍档时发生）；`video_zoom` 的顺序必须是**先** `video_strip::pre_present(新视口)` **再** `SetWindowPos`。GDI 那一路保留作兜底（`strip_layer::show` 返回 false 就回退），否则 DComp 建不起来时就是"顶栏没人画"。

坑：`windows` 0.62 里没有 `D2D_MATRIX_3X2_F`，也没有 `windows::Foundation::Numerics`；矩阵来自独立 crate **`windows-numerics = "0.3"`**（`use windows_numerics::Matrix3x2`，字段 `M11/M12/M21/M22/M31/M32`），visual 的 setter 叫 `SetTransform2(*const Matrix3x2)`（`SetTransform` 是收 `IDCompositionTransform` 的另一重载）。

数字：`verify-media.ps1` 16 PASS；日志 `strip_layer 视频浮层就绪 顶栏=30 进度条=12 纹理宽=1280`。


## #295 缩放下限要按"比例比例"夹，不能两条边各自 `.max()`

症状：16:9 视频一路缩小，最后窗口变成 320×282 / 320×240 这种方形，用户看到"窗口变成方形，不是视频原比例"。

根因：`video_zoom` 里 `npw = (pic_w * f).max(320.0); nph = (pic_h * f).max(240.0)`——两条边各自撞下限，先撞的那条被顶住、另一条继续缩，比例就坏了（16:9 缩到 320 宽时高早已被 240 顶住 → 320×240 = 4:3）。

修法：先算"刚好触到任一下限"的统一缩放比例 `floor = (MIN_PIC_W / pic_w).max(MIN_PIC_H / pic_h)`，缩小时 `f = f.max(floor)` 再 `npw = pic_w * f; nph = pic_h * f;`；放大到工作区封顶同理只夹一个统一比例 `s`。任何"锁比例的窗口"都按这个套路夹，别分别 max 两条边。

数字：`_bench\probe_switch.ps1` 24 档连缩 `1164x697 → 428x282`，`pic_ratio` 1.777–1.783 全程不变（修前第 1 档 1.333）。

## #296 复用 DComp 浮层时，换文件前必须先"挂起"

症状：预览视频 A 切到视频 B，B 的顶栏/进度条位置同时出现"旧的一条"和"新的一条"，旧标题还残留；单看一次是偶发，连切必现。

根因：视频→视频为了不重开 D3D11 设备而复用同一个 `Layer`；`show_preview` 改了窗口几何、但**第一条新纹理提交之前**，composition 树里还挂着上一段视频的旧纹理，它们按旧布局（`top` 贴顶、`bottom` 贴底）重新贴到新窗口上，同时 GDI 已按新几何画了新条 → 屏幕两条。

修法：`strip_layer` 加 `suspended` 状态——`suspend()` 把两条 visual 移到窗口外（`(w+1000, y)`）并 `Commit()`，`Layer::present_at` 在挂起期间直接返回（播放 tick 也贴不回去），交换链与设备保留；`show_preview` 遇到 `Kind::Video` 先 `suspend()`，新文件第一次 `sync()` 里 `resume()` 把新纹理连位置一起上屏。等价地，任何"复用视口/设备但换内容"的路径都要先摘再挂。

数字：日志 `浮层挂起（换文件），两条已撤下` → 109 ms → `浮层解除挂起`；挂起窗口内 `PRESENT` 零条，旧几何（1248x1040 前）无上屏。


## #297 丢掉 DComp 浮层不能只丢 Rust 句柄，且"换文件释放"不能嵌在别的 kind 判断里

症状：从视频切到图片，视频的进度条（带蓝色进度）盖在图片上不走；关窗再开才消失。

根因（两条，叠在一起才复现）：①`show_preview` 里那段"换文件先撤视频浮层"被写在 `if !uses_gpu_bitmap_layer(kind)` 里面，而图片正好走 GPU 位图层，整个分支被跳过——`video_strip::hide()` 一次都没调到；②即便调到，原来的 `strip_layer::hide()` 只是 `*g = None`，`IDCompositionVisual` 一旦 `Commit` 过就留在合成树里，DWM 继续画，句柄释放不会让它消失。

修法：①把 `video_strip::hide()/suspend()` 提到 `!uses_gpu_bitmap_layer` 分支外面，和 `image_layer::hide()` 彻底解耦（撤不撤浮层只看新文件的 kind）；②`strip_layer::hide()` 先 `Layer::detach()`——两条 visual `SetContent(None::<&IUnknown>)` 然后 `dcomp.Commit()`，再释放设备/交换链。任何"按句柄释放 DComp 对象"的路径都要先解挂内容并提交。

数字：`_bench\probe_video_to_image.ps1` 修后 视频→图片 `释放视频浮层` 1 条、其后 `PRESENT` 0 条；切回视频 `PRESENT` 23 条；修前 `PRESENT` 仍在涨（浮层从没释放）。

## #298 换文件别重建 DComp/GPU 层，GDI 后备表面在 GPU 通道里是不会被重画的

症状：视频预览过、再连续切两张静态图片（A→B），切换**过程中**一闪而现视频的顶栏 + 12px 进度条；切一次视频→图片偶尔也看到"旧画面"。换成第三张图、关窗重开都不再出现。

根因：`crates/qlr-platform/src/image_layer.rs::show()` 对每次换文件都 `*g = None` 再 `Layer::new()`（`D3D11CreateDevice` + `CreateSwapChainForComposition`，实测 10–41ms）。重建期间 `IDCompositionVisual` 不在合成树上，露出来的是窗口的 **GDI 后备表面**；而图片通道（`crates/qlr-app/src/app/chrome.rs` 的 `if image_layer::is_active()` 分支）一进来就 `gpu_chrome_present()` + `clear_paint()` 再 `return`——**图片模式下 GDI 表面永远不重画**，上面还是上一次视频 `PAINT_SHELL` 画的顶栏 + 进度条。窗口没有 `hbrBackground`（`window/mod.rs` 的 `hbrBackground: HBRUSH::default()`），所以这块陈旧像素会一直留到有人画它。

修法：

1. 同一个 HWND 换文件时**复用**层（只丢 `chrome`/`chrome_size`），交换链里上一张图当占位帧——新位图 `set_image` + `present` 一次换掉，不闪白。换文件后必须 `forget_gpu_chrome()` 作废顶栏宽度缓存，否则新标题的顶栏纹理不会重建。
2. 真需要新建层（别的 kind 切进来）时，先 `window::blank_surface(hwnd)`（`GetDC` + `CreateSolidBrush(BITMAP_BACKGROUND_RGB)` + `FillRect`）把陈旧像素刷掉：最坏闪一下白，符合普通窗口预期。
3. 判断"要不要刷"用 `image_layer::is_active()`——层还活着就说明复用分支会走到，不必刷（否则白白闪一下）。

数字：`_bench\probe_layer_reuse.ps1` 旧包 `SHOW elapsed=41ms`、切换后第 1 帧底部 `dark=100%` 且截图就是视频顶栏 + 蓝进度条；新包 `复用 GPU 图片层`、`elapsed=1ms`、12 帧全 `dark=0%`。视频→图片（新建层 24ms）10 帧全 `dark=0%`。

附：`crates/qlr-app` 里 **不许** 直接 `use windows::…`（`use super::HWND` 走 prelude），`scripts/verify-layers.ps1` 的白名单只许缩不许扩。


## #299 WMI 拼命令行时，路径结尾的反斜杠会"吃掉"引号

症状：`scripts/verify-folder.ps1` 里 `Start-Qlr -ArgList @("C:\")` 想测"盘符根被拒绝"，日志里却是 `收到请求 action=Toggle path=Some("C:\\windows\\system32\\\"")`、`SHOW 拒绝 kind=unsupported`——测的是一条根本不存在的路径，断言看似 FAIL、其实是传参就错了。

根因：`Invoke-CimMethod -ClassName Win32_Process -MethodName Create` 的 `CommandLine` 是我们自己拼的字符串（`'"' + $app + '" ' + '"' + $arg + '"'`），Windows 的命令行解析规则里 `\"` 是转义引号，所以参数 `C:\` 拼成 `"C:\"` 后，那个反斜杠把结尾引号转义掉了，引号消失、参数继续吞后面内容；进程拿到的就是一个相对 cwd（system32）的怪路径。

修法：测试里改用 `"C:/"`（Windows 路径解析接受正斜杠，`Path::components` 依然给出 Prefix + RootDir，测到的就是真正的前缀根分支）；需要在生产代码里拼命令行时，给结尾反斜杠再补一个（`C:\\` → `"C:\\"`）。

数字：改前日志 `kind=unsupported target=C:\windows\system32\"`，改后 `SHOW 拒绝 kind=folder`；`verify-folder.ps1` 16 PASS。

## #300 持锁时调 `archive_rows_per_screen()` 会自锁

症状：给文件夹视图加底栏后，点目录行窗口无响应（日志停在 `ARCHIVE 点击 …` 之前），没有 panic、事件日志里是 Application Hang。

根因：`archive_rows_per_screen(content)` 为了知道"这是不是文件夹视图"自己去 `archive_slot().lock()` 读 `kind`；而 `archive_click()` 在调用它的同一段代码里**已经持着**这把锁（`std::sync::Mutex` 不可重入）→ 自等死锁。加底栏之前这个函数不读 kind，所以老代码没有这个隐患。

修法：拆出纯函数 `archive_rows_per_screen_for(content, kind)`（不碰锁）；`archive_rows_per_screen` 只在"调用方没持锁"的路径上用（`archive_scroll_by` / `archive_scroll_info` / `paint_archive` 都是先算后锁，安全）。规矩：任何"顺带读一下全局状态"的辅助函数，只要可能被持锁路径调用，就必须提供一个显式传参的 `_for` 变体。

数字：`verify-folder.ps1` 点目录行展开/折叠 4 条全 PASS（9 → 10 行），无卡死。

## #301 视频通道两套绘制各画一条进度条：「缩放过 A 再切 B」同屏两条

症状：在视频 A 上滚轮缩放几下，再切到视频 B，窗口底部出现「大量重复进度条」——新旧几何各一条，横向长度不同。

根因：视频有**两套并行绘制**——GDI `paint_video_shell()`（顶栏 + 12px 进度条，`crates/qlr-platform/src/window/bitmap.rs`）与 DComp 浮层 `strip_layer` / `video_strip`。`media.rs` 本来只在「浮层 tick 失败」才回退 GDI，但 `chrome.rs` 里那条「首帧还没到」的兜底分支无条件画 GDI 条；只要窗口几何有一拍不同步（滚轮缩放改窗口、换文件重建窗口），GDI 面里画下的条就留在后备表面上，浮层再画一条新的 → 同屏两条。

修法：进度条只留浮层一个来源。`paint_video_shell(hwnd, chrome, pos_ms, dur_ms, draw_bar)` 加第 5 个参数，`draw_bar == false` 时只铺黑底 + 顶栏、**不调** `paint_progress_bar_dc`；`chrome.rs` 两处调用点（主重画分支 + 首帧兜底分支）统一先 `let overlay = video_strip::sync(...)` 再 `paint_video_shell(..., !overlay)`。`PAINT_SHELL` 日志追加 `bar=0/1`，用于断言。

数字：旧 / 新二进制各跑一遍探针（起 A → 抓 → `--wheel -240 -240` → 抓 → `--wheel 240 240` → 抓 → 切 B 抓）：新版日志 `PAINT_SHELL` 里 **`bar=1` 0 次、`bar=0` 4 次**（含缩放中的 1002x606 / 828x508 与切到 B 后的 828x508），整窗扫带每次抓图只有 1 条横带。

附带坑两条：① `PrintWindow(PW_RENDERFULLCONTENT)` 在 Win10/11 **也会截到 DComp 合成后的浮层**，所以「GDI 面上还有没有条」用像素判断不可靠，要读日志；② 缩放探针必须「先缩再放」——窗口尺寸会被 `remember_size` 记住且常已夹到工作区上限，只放大往往是 `nw == cw` 的空操作，测不出任何变化。

## #302 窗口尺寸一变，系统会在新位置补发一条 `WM_MOUSEMOVE`：拖边改大小别对同一矩形再 `SetWindowPos`

症状：拖预览窗边缘改大小时，顶栏与右侧滚动条看起来"被重画两遍"（有时还能看到一闪的旧滑块位置）；滚动条滑块在拖动过程中发虚。

根因：`on_resize_move` 里 `SetWindowPos` 之后，鼠标相对**新**窗口的客户区坐标变了，Windows 会给窗口底下补发一条 `WM_MOUSEMOVE`，带着和新窗口一致的坐标再来一次；旧代码不判重，于是对**同一个矩形**再 `SetWindowPos` 一遍 → 每移动一格做两次"重排 + 整窗重绘"。

修法：改之前先取 `window::window_rect(hwnd)`，与算出来的目标矩形四边都相等就直接 `return`（`crates/qlr-app/src/app/input.rs::on_resize_move`）。

数字（`_probe\resize-probe6.ps1`，20 步拖左边，release）：`WM_SIZE` **21 → 10** 次、`WM_PAINT` **22 → 13** 次，日志里 `RESIZE 880x758` 从"每步两条"变成一条。

## #303 贴在右沿的滚动条会把"右边缘拖宽"整条吃掉：给它让一条 `scrollbar_gutter()`

症状：文本/PDF/表格预览窗只有左、上、下（和左下/左上角）能拖大，右边缘怎么拖都没反应。

根因：预览窗没有 `WS_THICKFRAME`，边缘热区是我们自己画的 8 px；而 `scrollbar_rect` 的右边界正好等于内容区右边界、宽 12 px，且 `scrollbar_drag_at` 必须排在 `edges_at` 之前（否则滑条拖不动，#185）。两条叠加 → 右沿 12 px 全归滚动条，8 px 拖边热区被完全覆盖。

修法：`crates/qlr-platform/src/window/scroll.rs` 加 `scrollbar_gutter()` = `dpi::px(6)`，`scrollbar_rect` 的左右边界同时减 6 px；`layout.rs` 的 `content.right` 扣掉 `scrollbar_w() + scrollbar_gutter()`（`geometry_follows_dpi` 单测同步改）。最外 6 px 只归拖边，剩下 2 px 热区落在轨道外侧空白上，也判拖边。

注意：`scrollbar_gutter()` 与 `scrollbar_w()` 都必须走 `dpi::px`，否则 200% 下"车道"会缩成 3 px，边缘又拖不动了。

## #304 `WS_EX_NOACTIVATE` 的无边框窗收不到稳定的 `WM_SETCURSOR`：光标要在 `WM_MOUSEMOVE` 里兜一次

症状：鼠标划到预览窗边缘，系统光标一直是普通箭头，用户完全看不出"这里能拖"。

根因：只在 `WM_SETCURSOR` 里 `SetCursor` 不够——实测（真进程 + `SetCursorPos` 逐个位置探）整段流程只收到 **1** 条 `WM_SETCURSOR`。这类无激活窗口的光标更新并不保证每次移动都发生。

修法：新增 `input.rs::sync_edge_cursor(hwnd, lparam)`，在 `WM_MOUSEMOVE` 里按 `edges_at(...).cursor()` 补一次 `SetCursor`；`resize_edges` / `drag_from` 进行中直接返回（那两个手势自己有形状）。两条路径都只在**形状变化**时记一行 `CURSOR …` 日志。

坑：`resize_margin()` 内部会进 `STATE` 锁，**必须**在 `with_state(|s| …)` 闭包外先取值，否则自等死锁（#128 家族）。

取证限制：agent 会话里 `GetCursorInfo` 永远拿到 `other(0x10007)` / appstarting 状态，`SendMessage(WM_MOUSEMOVE)` 注入也只产生 1 条日志 —— 光标形状只能靠日志 + 用户实机确认，别指望探针拍下箭头。

## #305 改大小/缩放会走"重渲染"同一个入口：`set_content` 一律归零视图位置，于是拖边就跳回第一行

症状：文本/PDF/Markdown 预览滚到中段，拖一次边改大小（或滚轮缩放），内容跳回第一行/第一页。

根因：`session::set_content` 同时服务"换文件"和"改大小重渲染"，它无条件把 `scroll` / `flow_y` / `pdf_page` / `toc_scroll` / `sheet_scroll` 归零。

修法：`State::keep_view`（一次性，`std::mem::replace` 取走即清）由 `finish_resize` / `start_zoom_anim` / `on_zoom_drag_end` 在发起 `request_render` 前置 `true`；`set_content` 见到就跳过归零，但 `wrap_cache` 仍要整本作废（折行结果依赖宽度）。表格因为不再靠归零兜底，绘制端要按**当前**滚动上限夹一次 `sheet_scroll`，否则缩窗后右下露白。

数字（`_probe\resize-probe7.ps1`：`--wheel -1200` 滚到中段再拖左边 8 步）：日志 1 条 `KEEP-VIEW 重渲染保留视图位置（不归零）`，全程 `WRAP 原文 500 行 从 12 起`，截图仍是「第 13–39 行 / 共 500 行」。

## #306 verify 脚本量窗口尺寸要等稳定：视频窗口在 libmpv 挂上后还会再 `SetWindowPos` 几次

症状：同一份二进制、同一份夹具，`verify-mediashape.ps1` 两次跑分别量到视频窗 `1280x762` 与 `1280x774`，于是「比例 = 1.778」和「拖边不改大小」随机假红。

根因：视频窗不是"开完就不动"——libmpv 挂子窗口、进度条预留、`media_window_size` 比例锁都会在随后几百毫秒里再调几次 `SetWindowPos`。脚本 `Start-Sleep 1200` 之后立刻量，可能抓到中间态。

修法：脚本加 `Wait-Stable`（连续 4 次采样同尺寸才算稳定，最多等 8 s），开窗前与每次 `Drag-Edge` 之后都调一次。

顺带修掉的两处过期断言：① 视频进度条自 1.15.9 起是 12 px 细轨（`window/audio.rs::video_bar_h`），脚本还按音频条的 52 px 扣，算出的比例永远差 6%；② 系统 `IPreviewHandler` 那两条（`SHELL 就绪` / 点选单元格）属于 1.10 之前的系统路线，xlsx 现在走原生渲染——本机没注册 Excel 处理器时应 SKIP 而不是 FAIL（原生表格只高亮一格，占窗口不到 0.1%，照搬 0.3% 阈值必然假红）。

## #307 光标热区拿客户区坐标去比屏幕矩形：真边框上"没命中"，于是非点一下不出双向箭头

症状（1.15.5 用户反馈）：「双向箭头应该是鼠标放到边框能拉伸的时候就显示，而不是点击之后才显示」——鼠标停在边框上光标还是普通箭头，按下去拖才变成 ↔。

根因：`window_rect()` 是 `GetWindowRect`（**屏幕**坐标，见 `window/mod.rs:332` 的注释），而 `input.rs::sync_edge_cursor` 传的是 `client_xy(lparam)`（**客户区** 0..w/0..h），`boot.rs` 的 `WM_SETCURSOR` 又减了一次 `rc.left/top` 再拿去比屏幕矩形。判定区整体平移一个窗口左上角：屏幕上的"左边缘"落到 `x ≈ 2*left`，真正的边框反而判成"无边缘"。点击路径（`WM_LBUTTONDOWN` 用客户区 `hit_rect`）坐标是对的，所以只有点下去才出现 ↔。

修法：两条路径都统一到屏幕坐标——`WM_MOUSEMOVE` 里 `edges_at(rc, x + rc.left, y + rc.top, margin)`，`WM_SETCURSOR` 里 `edges_at(rc, cx, cy, margin)`（`cursor_pos()` 本来就是屏幕坐标，别再减）。

数字（`_probe\cursor-probe18.ps1`，真机 `mouse_event(MOVE)` 贴边，不点击）：右/左边缘 `0x10011 IDC_SIZEWE`、上/下 `0x10013 IDC_SIZENS`、右下角 `0x1000D IDC_SIZENWSE`；修前同位置是 `0x10019 IDC_APPSTARTING`（即根本没换）。

顺带更正 #304 的取证限制：`GetCursorInfo` 在 agent 会话里**能**拿到正确形状，只要用 `mouse_event(MOUSEEVENTF_MOVE)` 做真实的相对移动；`SetCursorPos` 不会给非捕获窗口发 `WM_MOUSEMOVE`，拿它贴着边探永远是"没命中"。

## #308 文本行预算按整个客户区算：状态行 + 正文比可见高度多 1–2 行，最后一行被窗口底边裁掉

症状（1.15.5 用户反馈）：「markdown 预览最后一行会被吞掉」——状态行显示「第 375–393 行 / 共 393 行」，第 393 行只剩上半截贴在窗口底边。

根因：`input.rs::visible_rows` 用 `rows_in(window::client_rect(hwnd))`（整个客户区，含顶栏高度），而正文是从 `layout.content.top`（顶栏以下）开始画的。748 高的窗口算出 30 行正文，实际只能放 28 行，多出来的两行画到内容区外面被裁掉。折行后的行预算、`page_lines`（滚轮/翻页步长）全都吃这个数，所以"滚到底也看不全最后一行"。

修法：`visible_rows` 改成 `rows_in(chrome::frame(hwnd).content)`——和 `paint_code`（`chrome.rs:1921`）同一个口径；`rows_in` 本来就留了状态行那一行。富文本 HTML 通道（`paint_rich_html`）也读同一个函数，一并修好。

数字（`_probe\verify17.ps1`，`demo.md` 393 行、880x748、`--wheel -120` × 220 滚到底）：日志 `WRAP 原文 393 行 从 375 起，屏幕 28 行 -> 折成 27 行`，截图上末条字行 `y=713`（离底边 34 px），第 393 行整行可读；修前同条件末行被切。

## #309 同一个滚动条上两套单位：PDF 按像素滚、滚动条按页算 → 滚到底滑块永远差一截

症状（1.15.5 用户反馈）：「pdf 滚动栏滚动到最下边的时候，滚动栏显示有误」——8 页 PDF 滚到底，正文已经是第 8 页，滑块却停在约 7/8 处（离底 113 px），顶栏页码显示「7 / 8」。

根因：未缩放的 PDF 走**像素连续滚动**（`session.rs::is_flow_view` 命中 `Canvas::Bitmap` + `pages` + `zoom≈1`；位置存在 `flow_y/flow_total/flow_view`，由 `paint_pdf_flow_view` 每帧回写），但 `chrome.rs::scroll_info()` 的 PDF 分支写的是 `ScrollInfo::new(page as f32, 1.0, total as f32)`（**按页**）。两套单位混在一条滑块上：滚到 `max_view` 时按页算的 start 只有 `(n-1)/n`；表现就是"到底了但滑块没到底"。页码另外还取 `f.top_page`（页顶露 1 px 就算当前页），滚到底时上一页在顶上挂着一条边，页码就停在前一页。

修法：
1. `scroll_info()` 的 PDF 分支先看 flow 数字：`ft > 0 && fv > 0 && fv < ft` 且 `zoom≈1 且 !zoom_preview` → `ScrollInfo::new(fy, fv, ft)`；否则退回按页（首帧 / 缩放态仍正确）。判断只看数字不看 `Canvas`：首帧上屏的常是占位文字，按 `Canvas` 判会让第一帧按页、第二帧按像素，滑块跳一下。
2. `PdfFlow` 增加 `main_page`（可见高度最大的那页，相等取更靠前的），顶栏页码用 `s.page = f.main_page`。滚到底 8 页即显示「8 / 8」。
3. 拖拽映射也要跟着统一：`apply_scroll_y` 本来就先判 `is_flow_view()` 走像素分支，无需改；但 `scrollbar_drag_at` 的命中矩形要一起改成 `scrollbar_hit_rect`（见 #310）。

数字（`_probe\probe22-pdf-zip.ps1`，包内 exe，`pdf_8page.pdf`，`--wheel -1200` ×40）：日志 `PAINT pdf-flow view_y=6058 pages=7..=8`，截图顶栏「8 / 8」，滑块像素 `x=620..623 / y=811..923`——底端 = 窗口底边 923（修前 `y=702..809`）。单测 `pdf_flow_main_page_is_the_dominant_page_at_bottom` 钉住"滚到底 main_page = 最后一页"。

## #310 滚动条"缩窄一半"不能顺手缩命中区：命中区往左扩，别碰最外那条拖边车道

1.15.15 已经定过一条边界（见 #303）：轨道给右侧拖边让出 `scrollbar_gutter()`(6 px) 的车道，`scrollbar_drag_at` 必须排在 `edges_at` 之前判。1.15.16 把轨道从 12 px 收到 6 px 时，如果把命中区也收成 6 px，连续点不中会像"坏了"；如果把命中区往**右**扩，又会重新吃掉拖边车道。

修法：新增 `window::scrollbar_hit_rect(area)` = 轨道**只往左**扩 6 px（总命中 12 px、右边界不变），`scrollbar_drag_at` 用它（表格分支同样改）；绘制仍走 `scrollbar_rect`。滑块内边距同时从左右 3 px 收到 1 px——给 12 px 轨道留的内缩在 6 px 上会把滑块挤成一条线。

数字：打包产物截图像素扫描，轨道 `x=620..625`（6 px），右侧 `x=626..630` 仍是拖边车道；`_probe\cursor-probe21.ps1` 同款贴边扫仍能得到 `0x10011 IDC_SIZEWE`。

## #311 命中区只许"从面积算"一次：拿已画出的轨道矩形再去问 `scrollbar_hit_rect` 会缩两遍

1.15.16 加 `scrollbar_hit_rect(area)` 之后，`chrome::scrollbar_drag_at` 还是老写法：先从 `layout.bar`（`Some(scrollbar_rect(below))`，**已经**扣过 `scrollbar_w()+scrollbar_gutter()` 的轨道矩形）判"有没有条"，再把这个矩形当 `area` 传给 `scrollbar_hit_rect` —— 于是 gutter 与滑条宽度被**减了两次**，命中区整体左移 12 px。

表现（用户原话）："必须要点击在灰色条左边的白色区域，才能拖动滚动条"。缩窄到 6 px 之后更明显：灰条正中点不中，要点到灰条左侧 6 px 的空白里。

修法：`scrollbar_drag_at` 自己取**面积**——`is_sheet_view()` 时 `layout::sheet_area(&layout)`，否则 `layout.below_chrome`（前提 `layout.bar.is_some()`，它只表示"这条通道有滚动条"）——再调 `scrollbar_hit_rect(area)`。口径只有一处：绘制 `scrollbar_rect(area)`、命中 `scrollbar_hit_rect(area)`、拖拽映射都吃同一个 `area`。

数字（`_probe\probe23-scrollbar-hit.ps1`，880×748 窗、`long.md` 400 行）：轨道 `[868,874]`、命中区 `[862,874]`；x=871（灰条正中）与 x=866（灰条左 2 px）都命中并跳到「第 204–231 行」，x=877（拖边车道）不命中、`CURSOR -> SizeWE`。单测 `scroll.rs::tests::hit_rect_covers_the_painted_track` 钉住 `hit.right == track.right`。

探针坑（同一条脚本里踩到的）：`mouse_event` 的 wheel delta 在 PowerShell 里按 `uint` 传会溢出（`-120` 报"值太大或太小"），要发滚轮就用 CLI `qlrust --wheel -1200` 转发；开测前必须 `Get-Process qlrust | Stop-Process`，否则新进程只把请求转给旧实例，`MainWindowHandle` 永远是 0（"="窗口没起来"，其实是转发成功了）。

## #312 「在其他应用打开」在列表视图里没有"目标"概念：原来无论选中谁都只开当前目录

文件夹/压缩包视图是 `archive.rs` 自己画的列表，顶栏那颗按钮走的还是"打开当前文件"的旧路径：`view.path` 永远是"正在预览的那个目录"，用户在列表里点了 `a.png` 再点按钮，打开的还是目录。

修法：新增 `archive::open_external_target()`（锁内只拷路径，`ShellExecuteW` 在锁外调，见 #128）+ 纯函数 `open_external_target_of(view)`：

- 选中项是文件 → `(node_path, false)`，用其他应用打开它；
- 选中项是目录 → `(node_path, true)`，交给资源管理器；
- 没选中 → `(view.path, true)`，开当前目录（用户要的"打开资源管理器"）；
- 压缩包视图 → `None`，保持旧行为（开包文件本身）。

按钮提示同时按选中项分三档（`sel_is_file` 从 `paint_archive` 的 tuple 里带出）：「用其他应用打开选中的文件」/「在资源管理器中打开」/「在其他应用打开」。平台侧新增 `window::open_folder_in_explorer(dir)`（`ShellExecuteW` 动词 `explore`）。

## #313 悬停缩略图：Shell 会给"图标当缩略图"，卡片路径必须异步 + 失败也缓存

`thumbnail::shell_thumbnail()`（1.8.3，给"大图首帧"用）不带 `SIIGBF_THUMBNAILONLY`：Shell 对没有缩略图的文件会退化成返回图标。用在悬停卡片上会有两个毛病——图标被放大到 220×108 又糊又丑，而且我们**无法区分**"真有缩略图"和"只有图标"，图标版式就没法用自己画的那套（大图标 + 文件名 + 大小）。

所以卡片另走一条：`thumbnail::request()` 起独立线程（STA `CoInitializeEx`）→ `GetImage(THUMBNAILONLY|BIGGERSIZEOK|RESIZETOFIT)` → 像素落进进程级 LRU（64 条，键 = 小写全路径 + `|size`，`inflight` 去重）→ 只 `PostMessage(WM_QLR_THUMB)` 通知，UI 线程自己决定重画谁。

三条硬要求：

- **失败也写缓存**（`None`）：悬停是高频动作，3 GB 的 `.iso` 每扫过一次就现解一次谁也受不了；
- **在飞时不画**：`Status::Pending` 时卡片**什么都不画**，半成品空卡比不画更难看（闪一下再变）；
- **悬停不重启计时器**：同一节点上继续移动既不收卡也不重计时（`hover_step` 纯函数，5 条转移各有单测）——手一抖就永远弹不出来是最常见的写法错误。

数字（`_probe\probe24-thumb-card.ps1`，夹具 2 张 PNG + 1 个 txt）：`THUMB card blue-landscape.png 256x160 32ms`（冷，Shell 现解）、`green-portrait.png 148x256 7ms`（缓存）、`note.txt 拿不到（6ms）`；截图见 `shot28-y106.png`（缩略图版）/`shot28-y134.png`（图标版）/`shot28-gone.png`（离开行即收）。

## #314 探针脚本不带 `portable.lock` 时日志落在 `%LOCALAPPDATA%`，别以为"没打日志"

`portable.lock` 存在才走便携模式（`<exe目录>\UserData\logs\app.log`）；没有它就装到 `%LOCALAPPDATA%\QLrust\logs\app.log`。这一轮写探针时忘了建锁文件，结果按 `<exe目录>` 找日志、`Test-Path` 为假、`Select-String` 一条都匹配不到，被误判成"新功能完全没跑"——实际日志里 `THUMB card ... 32ms` 都在。

另外两块同源的坑：`_probe` 脚本里 `SetCursorPos`（或 `mouse_event(MOVE)`）只对**有鼠标捕获或在同一输入队列**的窗口投 `WM_MOUSEMOVE`，跨进程合成移动可能只换来一条 `WM_SETCURSOR`；真要驱动自己得用真机鼠标或 CLI 入口（`--wheel` 等）。

## #315 离屏 DIB 上不能用 `CLEARTYPE_QUALITY`，中文横笔会整段丢

症状：悬停卡片里的文本"缺笔画"——「第」的下半截弓、「这」字里的"文"看不见，放大 3 倍看像素，笔画位置是**比正文更浅的一层**而不是没有。同一段字符串用 `DrawTextW` 直接画在窗口上完全正常。

根因：ClearType 做子像素抗锯齿，把每个像素的覆盖率写进 R/G/B 三个通道（各自对应一个子像素的覆盖），alpha 不变。我们画在 **32bpp 离屏 DIB** 上，再 `SetDIBitsToDevice`（**不做 alpha 混合**）直接落屏、或转成 bitmaps 给 DComp，RGB 里那份"子像素覆盖率"就被当成颜色用——细笔画只剩 1/3 覆盖，视觉上整段消失、粗笔画发虚。

修法：离屏排版只用 `ANTIALIASED_QUALITY`（灰度抗锯齿，覆盖率落在 alpha 与 RGB 的平均亮度上，落屏不变形）。`snapshot.rs::create_font` 里那句 `out_quality` 改一处即可。**不要**改成 `CLEARTYPE_QUALITY` 再配 `AlphaBlend`——缩略图通道仍然要 `SetDIBitsToDevice`（见 #313），改一边就得全改。

同源的第二个坑：`Segoe UI` 没有 CJK 字形，靠字体链接在小字号下**缺笔画**（13 px 「邯郸」只剩一半）。中文卡片必须显式指定 `"Microsoft YaHei UI"`，代码用 `"Consolas"`；字号 13 px 太糊，15 px 才分辨得出「第 1 行」这种锚点。

## #316 悬停类探针：`SetCursorPos` 不投 `WM_MOUSEMOVE`，`PrintWindow` 在这窗上全黑

症状一：写脚本 `SetCursorPos(x, y)` 停在某行上，400 ms 过去卡片不弹，日志里连 `cursor_over` 都没到。

根因：`SetCursorPos` 只改系统光标位置，**不会**给没有鼠标捕获、也不在同一输入队列的窗口投 `WM_MOUSEMOVE`；我们靠 `WM_MOUSEMOVE` 里的客户区坐标算"悬停在哪一行"，于是永远等不到。`WM_SETCURSOR` 偶尔会来一条（`SendMessage` 语义不同），但那条里没有可靠的客户区坐标。

修法：探针改用 `mouse_event(MOUSEEVENTF_MOVE, dx, dy, 0, 0)` 合成**相对移动**（跨进程也能投递），先移到窗口中心再移到目标行；`thumbnail` 侧则额外用 `GetCursorPos` + `WindowFromPoint` 判"光标真在这窗上"，两条都满足才起 400 ms 计时（真机手抖挪出窗口就取消）。

症状二：`PrintWindow(PW_RENDERFULLCONTENT)` 抓这个窗口得到**全黑**，`Graphics.CopyFromScreen` 才拿到内容。

根因：窗口是 `WS_EX_LAYERED | WS_EX_NOACTIVATE`，内容一部分在 DComp 视觉层（独立合成树），`PrintWindow` 的重定向绘制只走 GDI 那一层。这不是新坑（#54 的 `PW_RENDERFULLCONTENT` 对纯 GDI 窗仍然有效），但**分层/合成窗口**必须用屏幕拷贝；屏幕拷贝的代价是会抓到别的窗口——抓图前先 `SetWindowPos` 到已知位置并确认它没被盖住，抓完裁固定矩形。

## #317 同一帧里"主体一次 BitBlt + 叠加层再一次 BitBlt"= 滚动时看见旧滚动条闪一下

- **症状**：PDF / Excel 滚轮每滚一格，整窗像"重新加载"闪一下；截单帧看不出来，只有连续滚动才看得出来。
- **根因**：每个通道的 `repaint` 都是「`PaintBuffer` 画主体 → 上屏 → 再 `GetDC` 画叠加层（滚动条滑块/翻页箭头）与发丝边」。滚动后主体位置变了，第一次 `BitBlt` 里滑块还是旧的 y，第二次 `BitBlt` 才补正——两次上屏之间那一帧就是"新内容 + 旧装饰"。
- **修法**：叠加层与边框全部画进**同一块缓冲**（`paint_overlays_dc` / `paint_window_frame_dc` / `paint_sheet_tabs_dc`），一帧只 `BitBlt` 一次；原 `paint_overlays(hwnd, …)` / `paint_window_frame(hwnd)` 保留给视频/音频这种画面由子窗口自绘、我们只补装饰的通道。
- **量**：`GetDC`+`BitBlt` 取单窗帧、算边框 2 px 环带亮度 spread——修前 pdf 四帧 `225.2 → 217.3 / 216.2`（spread≈8），修后全 198.21（0.00）。静态断言进 `scripts/verify-layers.ps1`：`chrome.rs` 里 `paint_window_frame(hwnd)` 至多 1 次。

## #318 "画的时候是 24 px 留白、点的时候不知道"——绘制与命中必须共用同一份几何

- **症状**：音频条画得很清楚，点那条轨道却没反应（只能空格/左右键），用户以为"音频不能点"。
- **根因**：轨道左右留白 `24` 写在绘制函数内部当字面量，命中侧拿不到；而视频那边有 `video_bar_rect()` 统一给两边用，所以视频能点。
- **修法**：把常量与矩形提到 `qlr-platform/window/audio.rs`（`AUDIO_BAR_PAD` / `audio_track_rect(area)`），绘制也用同一份；命中先用 `track.right > track.left` 挡掉超窄窗（否则除零）。
- **量**：`audio-demo.wav`（2000 ms）点客户区 75% → 日志 `AUDIO 定位 1536ms / 2000ms`，误差 0；新增单测 `audio_track_rect_is_padded_and_inside_the_bar`。

## #319 收起预览只清了两种缓冲：9 个静态缓存还把内存焊死（29.7 → 16.0 MB）

- **症状**：`xlsx-160k` 收起 7.7 s 后 WorkingSet 仍 29.7 MB（空载 14.2）；改前 `hide_preview` 只调了 `drop_paint_buffer` / `drop_dbuf_buffer`，其它常驻全没动。
- **根因**：`hide_preview` 没收 `window::docx::BUFFER` / `pptx::BUFFER` / `sheet::SHEET_BUFFER`（各自 thread_local 的整窗 DIB）、`window::text` 的四份字体缓存、`pagecache::CACHE`、`source_cache::CACHE`、`pdf::DOCUMENT_SLOT`、`render::SHEET_FIT_CACHE`、`Session.content`；`LAST_FRAMES`（3 帧 ≤24 MB）也没有时间上界，永远留着。
- **修法**：`show.rs::hide_preview()` 补 9 个调用（drop_docx/pptx/sheet_buffer、clear_font_caches、pagecache::clear、source_cache::clear、pdf::drop_document_slot、clear_sheet_fit_cache、drop_content）；`LAST_FRAMES` 每项加 `last_used: Instant`、`LAST_FRAME_TTL=180s`，`take_last_frame` 命中刷新（滑动），`on_follow_timer` 每 400 ms `expire_last_frames`（隐藏时也转）→ 只丢过期帧。`QLRUST_LAST_FRAME_TTL_MS` 可缩 TTL 做 e2e。
- **量**：改前 xlsx-160k hide 7.7 s WS 29.7 → 改后 hide 0.7 s 29.4 → 过期 16.0（降 13.4 MB，空载 14.0）；TTL 内重开仍 `LASTFRAME 命中` 无 RENDER，过期后 `RENDER gen=2`；GDI 计数 hide 前 20–25 → 16–17。`scripts/verify-residency.ps1` **16 PASS / 0 FAIL**。

## #320 锁住多窗后新图把旧窗变黑：GPU 图片层还是全进程单例

- **症状**：锁住一个图片预览窗（`--pin`）后再显示另一张图，**已锁定的旧窗立即变黑**（窗口还在，InkRatio 0）。
- **根因**：`crates/qlr-platform/src/image_layer.rs` 的 `static LAYER: OnceLock<Mutex<Option<Layer>>>` 是单例；`show(hwnd, work)` 发现 `layer.hwnd != hwnd` 就 `*g = None` 重建 Layer，旧窗口的 DComp visual 被拆掉，于是黑屏。1.12.0 会话化多窗口时 session/preview 都按窗口了，只有图片 layer 还是全局；`qlr-app/src/app/chrome.rs` 的 `LAST_CHROME_W: AtomicI32` 同理。
- **修法**：`static LAYERS: OnceLock<Mutex<HashMap<isize, Layer>>>`（`key = hwnd.0 as isize`），`is_active/has_chrome/hide/set_image/set_chrome/clear_chrome/present/present_offset/present_at/show` 全部加 `hwnd` 入口参数；`hide(hwnd)` 只删自己的 map 项；`chrome.rs` 改 `LAST_CHROME_W: OnceLock<Mutex<HashMap<isize, i32>>>` 并让 `forget_gpu_chrome(hwnd)` 只清自己；app 侧 17 处调用点传对应窗口。
- **量**：`scripts/verify-multiwin.ps1` 新增 9 条（ImageA→pin→ImageB→回看旧窗），从 9 PASS 到 **18 PASS / 0 FAIL**；旧窗 ink 0.988 锁前/锁后不变，新窗 1.000，`新建 GPU 图片层` 日志 =2。