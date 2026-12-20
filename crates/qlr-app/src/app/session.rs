//! 会话状态：`State` 与它的全局槽（锁 / `OnceLock`）+ 访问器。
//!
//! 几何、渲染、输入都从这里取状态；本模块只回答"现在是什么"，不做业务判断。

use super::*;

pub(crate) const SCOPE: &str = "app";
pub(crate) const PREVIEW_CLASS: &str = "QLRust.PreviewWindow";
pub(crate) const TRAY_ID: u32 = 1;

/// 托盘注册失败、还没告诉过用户（1.8.3）。
///
/// 为什么用"待办标记"而不是当场弹窗：托盘失败发生在 `State` 还没建好、预览窗
/// 还没显示的时候（裸启动），此刻既没有可以挂 toast 的窗口，也不该阻塞启动。
/// 所以只记一笔，等第一次真的把窗口显示出来时用顶栏 toast 说一次，然后清掉——
/// 每次打开都提示会把预览变成噪音。
pub(crate) static TRAY_FAILURE_NOTICE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 托盘图标是否真的加上了（1.9.4）。
///
/// 托盘加不上时进程会**静默常驻后台**：双击 exe 没有任何窗口、任务栏也没有入口，
/// 用户唯一的感觉就是"点了没反应"（实测反馈 m07273）。所以这一位用来判断
/// "裸启动时要不要给一个可见的入口"——托盘正常时保持原来的纯后台语义，
/// 托盘不可用时裸启动/裸 Toggle 就把设置窗拉出来当入口。
pub(crate) static TRAY_OK: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// 跟随选中项的轮询定时器（1.0.10）。
///
/// 为什么轮询而不是等通知：资源管理器的选中项只有 `IShellWindows` 能问，
/// 而它没有可订阅的变更事件（`DShellWindowsEvents` 只报窗口的开关，不报选中项）。
/// 400 ms 是"跟得上手"和"别把 CPU 拖起来"的折中（每次只是一次类名比较，
/// 前台不是资源管理器时连 COM 都不碰）。
pub(crate) const TIMER_FOLLOW: usize = 0x71;
pub(crate) const FOLLOW_INTERVAL_MS: u32 = 400;
/// 渲染看门狗（1.2.0）：250 ms 看一眼"这一帧跑多久了"。
pub(crate) const TIMER_WATCHDOG: usize = 0x72;
pub(crate) const WATCHDOG_INTERVAL_MS: u32 = 250;
/// 顶栏一次性提示的擦除定时器（1.7.4）。
pub(crate) const TIMER_TOAST: usize = 0x73;
/// 接管系统预览处理器输入的延时定时器（1.7.4）。
pub(crate) const TIMER_SHELL_INPUT: usize = 0x74;
/// 换文件时"旧内容还要盖多久"（1.7.6）：到点卸掉旧的，露出新的第一帧。
pub(crate) const TIMER_SHELL_SWAP: usize = 0x75;
/// 音频进度条刷新（1.7.9）：只在播放时开着，暂停/收起就杀掉。
pub(crate) const TIMER_AUDIO: usize = 0x76;
/// 进度条刷新间隔（毫秒）。250 ms 对"看进度条"足够顺，又不会为了它整窗重画。
pub(crate) const AUDIO_TICK_MS: u32 = 250;
/// 视频逐帧播放的取帧定时器（1.7.9）。
pub(crate) const TIMER_VIDEO: usize = 0x77;
/// 顶栏自动隐藏的光标轮询定时器（2026-12-13）：每 100ms 看一次光标是否在窗口顶部。
pub(crate) const TIMER_CHROME: usize = 0x7B;
pub(crate) const CHROME_HOVER_MS: u32 = 100;
/// 「在其他应用打开」后补置顶的定时器（1.15.10）。
///
/// `ShellExecuteW` 起的新窗口如果也是置顶窗，会把本窗压到下面；立即补一次后
/// 再延迟 300 ms 补一次，覆盖"外部窗后落地"的情况。300 ms 是实测启动耗时与
/// "别让用户在 Settings 里刚关掉置顶又被拉回来"的折中。
pub(crate) const TIMER_RETOPMOST: usize = 0x7C;
pub(crate) const RETOPMOST_DELAY_MS: u32 = 300;
/// 打开外部程序后的**第二次**补置顶（1.15.17）。
///
/// 外部程序落地时间差得远：Explorer 几乎立刻，照片/Electron 类要 1 s 以上才抢到前台，
/// 300 ms 那一枪经常补早（补完它才上来）。所以再来一次 1.5 s 的，成本只是一次
/// `SetWindowPos`，用户看不见；关掉置顶的人两条都会被 `wanted` 判断挡回去。
pub(crate) const TIMER_RETOPMOST_LATE: usize = 0x7F;
pub(crate) const RETOPMOST_LATE_MS: u32 = 1500;
/// 表格 Ctrl+C 轮询定时器（1.9.4）。
///
/// 为什么不靠全局键盘钩子：预览窗是 `WS_EX_NOACTIVATE`，前台永远不是我们，
/// 钩子在这类环境里也不一定稳定拿到键；而按 Ctrl+C 时**光标一定在预览窗上**
/// （用户刚点过单元格），所以用"光标在预览 + Ctrl/C 按下"这一条判据轮询，
/// 既不会误伤别的程序，也不依赖钩子的生存状态。
pub(crate) const TIMER_SHEET_KEYS: usize = 0x78;
/// 裸启动提示窗的自动收起定时器（1.9.4）。
/// 裸启动提示窗显示时长（毫秒）。
/// Ctrl+C 轮询间隔（毫秒）。25 ms 足够抓到一次正常按键（人手按下通常 ≥80 ms）。
pub(crate) const SHEET_KEYS_POLL_MS: u32 = 25;
/// 文件变更自动重载轮询定时器（1.15.x）：默认常驻，`Config::auto_reload` 关着时空转返回。
pub(crate) const TIMER_RELOAD: usize = 0x79;
/// 自动重载轮询间隔（毫秒）：800 ms 足够"改完再存一眼就看到"，又不至于频繁读盘。
pub(crate) const RELOAD_POLL_MS: u32 = 800;
/// 视频取帧定时器间隔（毫秒）。用 winmm 多媒体定时器按 4 ms 触发（`start_frame_pacer`），
/// 60fps 才能稳定每 16.7 ms 贴一帧；落后就跳帧，见 `video_tick`。
pub(crate) const VIDEO_TICK_MS: u32 = 4;

/// libmpv 后端的进度条刷新定时器（1.15.9）：画面由 mpv 自绘，父窗口只按 50ms 刷顶栏+进度条。
pub(crate) const TIMER_MPV: usize = 0x7a;

/// 图片滚轮缩放补间的定时器 id（2026-12-19 按用户要求恢复）。
///
/// 走 winmm `timeSetEvent` 的**一次性**事件（`video::start_zoom_pacer`），回调只
/// `PostMessage(WM_TIMER)`；2ms 的粒度 `SetTimer` 给不了（实测被系统卡成 20–31ms）。
pub(crate) const TIMER_ZOOM_ANIM: usize = 0x7d;
/// 文件夹列表的悬停缩略图卡片（1.16.x）：每小时悬停满 400 ms 到点一次，
/// 到点才允许画卡片、才去问 Shell 要缩略图（`app::archive::THUMB_HOVER_MS`）。
/// 用一次性的：到点在 `thumb_hover_due` 里自己 `stop_timer`。
pub(crate) const TIMER_THUMB: usize = 0x7e;
/// 补间总时长（毫秒）。480ms 是 1.15.13 试出来的手感：再短像跳、再长像拖。
pub(crate) const ZOOM_ANIM_MS: u32 = 480;
/// 补间每帧间隔（毫秒）。一次一约，上一帧落完再约下一帧，不积压。
pub(crate) const ZOOM_ANIM_TICK_MS: u32 = 2;
/// 旧内容遮盖时长（毫秒）。实测 Word/PowerPoint 预览首帧在 120–260 ms 之间落地，
/// 取 260 让绝大多数情况"换的那一刻已经是新画面"。
pub(crate) const SHELL_SWAP_DELAY_MS: u32 = 260;

/// 轮询间隔（1.7.7）：等处理器"内容真的画出来"（见 `ShellPreview::visible_area`）。
///
/// 为什么不再死等固定 400 ms：Excel 的 `DoPreview` 实测要 **768 ms**，猜早了就露出占位页
/// （用户反馈"Excel 还有那个占位页"）。改成每 120 ms 看一眼，画出来就收尾，最多等 3 s。
pub(crate) const SHELL_POLL_MS: u32 = 120;
/// 最多轮询多少次（120 ms × 25 ≈ 3 s）——和渲染看门狗同一个数量级。
pub(crate) const SHELL_POLL_MAX: u32 = 25;
/// 内容区四周留给"拖边改大小"的那一圈像素（1.7.7，1.7.8 从 10 收到 4）。
///
/// 只有不接管输入的处理器（Word/Excel…）才内缩：子窗口让出这一圈，
/// 窗口四条边就归我们，拖动改大小照样能用，而内容区里的滚动条/选区仍是处理器自己的。
pub(crate) const SHELL_RING_DIP: i32 = 4;
/// 超过这个时间就认为"这帧不正常"，记一条 warn 并请求取消（协作式，见 `qlr_render::cancel`）。
/// 定 3 s 的理由：本机最慢的正常帧（200 页 PDF 首页、48MP JPEG）都在 100 ms 量级，
/// 3 s 已是 30 倍；再久基本就是解析器卡住或文件躺在慢速网络盘上。
pub(crate) const RENDER_TIMEOUT_MS: u128 = 3000;

/// 渲染线程"挂死"的判定阈值（1.8.3，自愈用）。
///
/// 和上面的 `RENDER_TIMEOUT_MS` 是两件事：3 s 那条只是"记 warn + 请求取消"（协作式，
/// 渲染器在阶段边界自己退出），线程本身还会接着做下一帧；这里回答的是"线程根本回不来了"。
///
/// 为什么是 10 s：本机最慢的正常帧（200 页 PDF 首页、48 MP JPEG）实测都在 100–400 ms，
/// 3 s 已经是 7–30 倍余量；真到 10 s 说明它卡死在某次不会返回的调用里（PDFium /
/// MediaFoundation / 插件 cdylib 的 FFI，或 COM）。阈值再短会把"慢速网络盘上读一个
/// 30 MB 扫描件"误判成挂死——每误判一次就白扔一条线程、重发一帧。
pub(crate) const RENDER_HANG_MS: u64 = 10_000;

/// 连续自愈的退避上限（1.8.3）：第 1 次 10 s、第 2 次 20 s、第 3 次起 40 s。
///
/// 为什么要退避：新线程如果也立刻挂死（PDFium 的全局锁还被旧线程攥着、插件里的静态锁
/// 没释放），固定 10 s 就变成"每 10 s spawn 一条死线程"的连环抖动。退避到 40 s 仍然会
/// 自愈，只是给旧线程留出"自己爬回来"的窗口；一旦有帧正常完成，计数立即清零（见
/// `end_lease`），退避不会累积到下一次偶发挂死上。
pub(crate) const RENDER_HANG_BACKOFF_MAX: u32 = 2;

/// 拖边改大小的热区宽度（DIP）。太小不好抓，太大会吃掉顶栏按钮。
pub(crate) const RESIZE_MARGIN_DIP: i32 = 6;
/// 图片滚轮缩放的补间动画（1.15.13 引入，2026-12-19 恢复）：ease-out cubic 从一个缩放值到另一个。
///
/// 只做图片；PDF/文本等仍一步到位（它们的位图和窗口尺寸强绑定，逐帧重排没有意义）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct ZoomAnim {
    pub(crate) from: f32,
    pub(crate) to: f32,
    pub(crate) started: std::time::Instant,
}

/// 拖边之后的窗口最小尺寸（DIP；再小就只剩顶栏，用户没法再拖回来）。
///
/// 1.8.3：这两个值改成"设计值 + DPI 换算"。200% 缩放下如果还按 240 物理像素算，
/// 最小窗口只有 120 DIP 宽——比顶栏上三个按钮还窄，拖到极限就再也拖不回来了。
pub(crate) const MIN_WINDOW_W_DIP: i32 = 240;
pub(crate) const MIN_WINDOW_H_DIP: i32 = 160;

/// 最小窗口宽（物理像素，随 DPI）。
pub(crate) fn min_window_w() -> i32 {
    dpi::px(MIN_WINDOW_W_DIP)
}

/// 最小窗口高（物理像素，随 DPI）。
pub(crate) fn min_window_h() -> i32 {
    dpi::px(MIN_WINDOW_H_DIP)
}

/// `HWND` 不是 `Send`，而全局状态需要 `Send`。项目是单线程 GUI，
/// 这个包装只用来把句柄跨函数传递，不代表可以在别的线程用。
#[derive(Clone, Copy)]
pub(crate) struct Hwnd(pub(crate) isize);

impl Hwnd {
    pub(crate) fn raw(self) -> HWND {
        HWND(self.0 as *mut core::ffi::c_void)
    }

    pub(crate) fn from_raw(hwnd: HWND) -> Self {
        Self(hwnd.0 as isize)
    }
}

/// 正在拖的表格分隔线（1.9.1）。
///
/// `extra` 存的是"比文件原样多出多少像素"，所以拖动过程只需要
/// `start_extra + 鼠标位移`；抬起来就停在那个值上，换文件/换表清空即回原样。
#[derive(Debug, Clone, Copy)]
pub(crate) struct SheetResize {
    /// `true` = 拖列宽（列号条上的竖线），`false` = 拖行高（行号条上的横线）。
    pub(crate) is_col: bool,
    /// 列的序号（`is_col` 为真）或行的序号。
    pub(crate) index: u32,
    /// 拖动起点（**客户区**坐标，列取 x、行取 y）：和 `WM_MOUSEMOVE` 的
    /// `lparam` 同一套坐标系，差值就是真实位移（别换成屏幕坐标，DPI 缩放下会翻倍）。
    pub(crate) anchor: i32,
    /// 起点时刻的额外像素（上次拖完留下的值，可能非 0）。
    pub(crate) start_extra: i32,
    /// 文件原样的宽度/高度，用来兜住"别拖成负数"。
    pub(crate) base: i32,
}

pub(crate) struct State {
    pub(crate) config: Config,
    pub(crate) host: Hwnd,
    pub(crate) preview: Hwnd,
    pub(crate) visible: bool,
    /// 顶栏自动隐藏（2026-12-13）：`true` = 顶栏显示（光标在顶部），`false` = 收起铺满。
    /// 未开 `config.auto_hide_chrome` 时恒为 `true`，行为与以前完全一致。
    pub(crate) chrome_hover: bool,
    pub(crate) last_path: Option<PathBuf>,
    /// 自动重载用：上次看到的 `(路径, mtime)`。文件变了就 `show_preview` 重开。
    pub(crate) reload_stamp: Option<(PathBuf, std::time::SystemTime)>,
    /// §7 第二刀：本次预览由哪个后端、以什么表面承载（`backend::resolve` 一处给出）。
    ///
    /// `repaint` 的顶层通道据此路由：`List`→压缩包列表、`ChildWindow`→系统处理器子窗口、
    /// `Bitmap`/`Text`→内置渲染内容。`None` = 尚未解析（占位/不支持）。
    pub(crate) surface: Option<backend::Surface>,
    /// 本次请求（热键/命令行/转交）开始处理的时刻。
    ///
    /// 注意这里**没有**"进程启动时刻"：常驻实例里那可能是几小时前，
    /// 拿它算"按下空格到出窗"的延迟会得到荒谬的数字（实测在常驻 6.5 s 的宿主上
    /// 报过 `elapsed=6583ms`）。延迟一律以这个字段为准；进程总运行时长用局部变量。
    pub(crate) request_started: Instant,
    /// 渲染代际号：每次请求自增。worker 结果带着它回来，代际不匹配就丢弃
    /// （用户连按空格翻文件时，上一张的解码结果不能盖掉当前这张）。
    pub(crate) render_gen: u64,
    /// 当前 PDF 页（0 起）；非 PDF 恒为 0。
    pub(crate) page: usize,
    /// PDF 总页数（非 PDF 为 None）。
    pub(crate) pages: Option<usize>,
    /// 缩放倍数：1.0 = 适应窗口。>1 时按放大后的像素尺寸重新渲染并允许平移。
    pub(crate) zoom: f32,
    /// 文本内容的滚动位置（顶部显示第几行，0 基）。
    pub(crate) scroll: usize,
    /// 下一次内容抵达时**保留视图位置**，别归零（1.15.15）。
    ///
    /// 归零本来是给"换文件"用的。但改大小 / 缩放也会走渲染线程 → `set_content`，
    /// 于是拖一次边、内容就自己跳回第一行——用户明确否掉的体验。
    /// 这两个入口在发起重渲染前置 `true`，`set_content` 取走即清（一次性）。
    pub(crate) keep_view: bool,
    /// 连续纵向滚动的视图偏移（物理像素，0 = 顶部）。docx/pptx 专用；翻页式内容不用。
    pub(crate) flow_y: f64,
    /// 连续视图的总高 / 视口高（物理像素），由壳层每帧回写，供滚动条按像素比例用。
    pub(crate) flow_total: f64,
    pub(crate) flow_view: f64,
    /// PDF 连续滚动：屏幕上这张 `Canvas::Bitmap` 代表第几页（0 基）。逐页贴图时靠它
    /// 区分"这张 b 是哪一页"——滚动时 `s.page` 会被改写成顶部页，不能再当"已渲染页"用。
    pub(crate) pdf_page: usize,
    /// 表格的滚动偏移（像素，`(x, y)`）：表格是二维滚动，跟文本的"第几行"不是一套。
    pub(crate) sheet_scroll: (i32, i32),
    /// 表格的视图内列宽调整（1.9.1）：`(列号, 额外像素)`。只影响这次预览，
    /// **不写回文件**——预览器不该悄悄改用户的东西。
    pub(crate) sheet_col_w: Vec<(u32, i32)>,
    /// 表格的视图内行高调整（1.9.1），语义同 `sheet_col_w`。
    pub(crate) sheet_row_h: Vec<(u32, i32)>,
    /// 正在拖的表格分隔线（1.9.1）：`None` = 没在拖。
    /// 裸启动提示窗模式（1.9.4）：标题固定 "QLRust"、正文按"排版文档"渲染（无行号栏）。
    pub(crate) sheet_resize: Option<SheetResize>,
    /// 选中的单元格（1.9.4）：`(row, col)`，本版只支持单选一格。
    pub(crate) sheet_sel: Option<(u32, u32)>,
    /// 选中区的另一端（1.9.4 多选）：按下时的格子是锚点 `sheet_sel`，
    /// 拖动/点第二个格子时更新这个焦点，两者构成矩形选区。
    pub(crate) sheet_sel_focus: Option<(u32, u32)>,
    /// 是否正在拖动扩选（按下后还没松手）。
    pub(crate) sheet_dragging: bool,
    /// 上次绘制时当前窗口吃掉了多少**原始行**（折行后一屏 ≠ 一屏原始行）。
    /// 翻页按它前进，否则折行会让 PageDown 漏掉大半屏内容。
    pub(crate) wrapped_consumed: usize,
    /// 鼠标拖拽平移的起点（屏幕无关的客户区坐标），`None` = 没在拖。
    pub(crate) drag_from: Option<(i32, i32)>,
    /// 这一次按下是否已经拖动过（1.0.2 前用来区分"点击关闭 / 拖拽"，1.0.3 起只用于日志）。
    pub(crate) dragged: bool,
    /// 文本拖拽滚动攒下的零头像素（不够一行的高度时先记着，攒够再滚一行）。
    pub(crate) drag_residual: i32,
    /// 右键缩放的锚点：`(按下时的 y, 按下时的缩放倍数)`，`None` = 没在右键拖。
    pub(crate) zoom_anchor: Option<(i32, f32)>,
    /// 右键拖动**滚动文本**的锚点（屏幕 y）。文本没有缩放概念，右键上下拖就是滚动。
    pub(crate) scroll_anchor: Option<i32>,
    /// 缩放后的位图还没渲染回来：这段时间先用旧位图**拉伸**顶住（1.0.5）。
    ///
    /// 为什么要这样：窗口尺寸是立刻能改的，但按新尺寸重新光栅化要时间（PDF 一页
    /// 几十毫秒）。以前拖动缩放时每一帧都去重渲染，画面一顿一顿，用户的原话是
    /// "右键缩放的时候卡顿比较强，按逻辑应该先缩放窗口"。现在拖动期间只改窗口 +
    /// 拉伸预览，松手才渲染一张高清的。
    pub(crate) zoom_preview: bool,
    /// 图片滚轮缩放的补间（2026-12-19 恢复）：`Some` = 正在补间，每个 `TIMER_ZOOM_ANIM`
    /// 走一步 `input::zoom_anim_tick`。`None` = 没在补间。
    pub(crate) zoom_anim: Option<ZoomAnim>,
    /// 平移偏移（位图像素，左上为原点的裁剪起点）。
    pub(crate) pan: (i32, i32),
    /// 当前内容的**自然尺寸**（图片像素 / PDF 首页像素），只用于日志与"原始尺寸"提示。
    pub(crate) natural: Option<(u32, u32)>,
    /// 开窗时的尺寸（= 自然尺寸等比缩进工作区之后的像素），**zoom 的基准**。
    ///
    /// 为什么要单独存一份：zoom = 1.0 的语义是"适应窗口"，不是"100% 原始像素"。
    /// 拿自然尺寸当基准会让 0.8× 这类缩小也超出工作区、结果窗口不变而画面被裁。
    pub(crate) base: Option<(u32, u32)>,
    /// 带样式的内容是否已经打过"样式分布"日志（每份内容只打一次，避免刷屏）。
    pub(crate) styled_logged: bool,
    /// 顶栏上鼠标悬停在哪个按钮上（决定底色与提示气泡）。
    pub(crate) hover_button: Option<window::ChromeButton>,
    /// 上一次 `WM_SETCURSOR` 判出来的光标形状（1.15.15）。
    ///
    /// 只为了"变了才记一行日志"：光标是最热的一条消息，每次移动都刷日志会淹掉
    /// 真正的问题；而用户报"边缘没有双向箭头"这类问题时，这行就是唯一的现场。
    pub(crate) cursor_kind: Option<window::CursorKind>,
    /// 页码输入框里正在输入的内容；`None` = 没在编辑。
    pub(crate) page_edit: Option<String>,
    /// 滚轮进量的"零头"（1.8.3）。
    ///
    /// 为什么需要：一格滚轮是 120，但**高分辨率滚轮和精密触控板每次只发 30/60**。
    /// 1.8.2 的算法是 `delta / 120`，零头直接扔掉 → 每一次都算出 0 档 → 滚轮在这类设备上
    /// **彻底没反应**（缩放开不了、正文不滚、目录不滚，而且日志里一条记录都没有）。
    /// 现在把零头攒起来：4 次 30 = 1 档。实测复现与修复见 `wheel_take` 的单测。
    pub(crate) wheel_acc: i32,
    /// 目录栏滚动到第几条（1.8.3：目录可以独立滚动，所以**不需要滚动条**）。
    pub(crate) toc_scroll: usize,
    /// 鼠标当前是否悬停在目录栏上（决定滚轮滚目录还是滚正文）。
    pub(crate) hover_toc: bool,
    /// 是否正在拖右侧滚动条。
    pub(crate) scroll_drag: bool,
    /// 文件夹列表的悬停缩略图卡片（1.16.x）。`Some` 分两段：
    /// `armed=false` = 已在某行停住、等 400 ms 计时器；`armed=true` = 卡片该显示了。
    ///
    /// 只放数据（节点下标 + 光标位置）：路径、像素都现查现取，换目录之后
    /// 迟到的旧状态不会画到新目录上。
    pub(crate) thumb_hover: Option<super::archive::ThumbHover>,
    /// 当前内容的目录（Markdown 才有）：`(级别, 标题, 显示行下标)`。
    ///
    /// 只保留这三样而不是整棵 AST：目录只需要"显示什么"和"跳到哪里"。
    pub(crate) toc: Vec<(u8, String, usize)>,
    /// 目录里鼠标悬停/选中的下标。
    pub(crate) toc_active: Option<usize>,
    /// PDF 大纲（目录）：`show_preview` 时算一次存这里；`set_content` 收到 PDF 的
    /// Bitmap 时用它回填 `toc`（否则会被当成普通图片清空）。`(级别, 标题, 0 基页下标)`。
    pub(crate) pdf_outline: Vec<(u8, String, usize)>,
    /// "阻止关闭"是否已开启（1.0.10）。开启后空格/Esc 都关不掉，且**不能取消**。
    pub(crate) pinned: bool,
    /// 正在拖哪几条边改窗口大小（1.0.10 把拖边改大小加回来）。
    pub(crate) resize_edges: Option<ResizeEdges>,
    /// 拖边开始时的 `(鼠标屏幕坐标, 窗口矩形)`：改大小必须按"原始矩形 + 累计位移"算，
    /// 不能每帧累加增量——一旦被最小尺寸夹住，增量就会丢，窗口跟不上鼠标。
    pub(crate) resize_from: Option<(i32, i32, RECT)>,
    /// 图片/视频预览的**长宽比**（`宽 / 高`，1.8.1）。
    ///
    /// 这两类不跟着窗口"拉伸缩放"：窗口本身锁成素材的比例（`clamp_media_resize` /
    /// `window_size_for` 都按它算），于是内容区永远是"铺满"，不会出现留白或变形。
    /// `None` = 当前不是图片/视频（PDF/文本/Office/SVG 照旧自由改大小）。
    pub(crate) media_aspect: Option<f64>,
    /// 上一次预览窗口的左上角屏幕坐标（1.0.13 位置记忆）。
    ///
    /// 显隐之间要跨越进程不重启，所以真正的持久化在 `persist_position()`（写 `config.json`）；
    /// 这里只是"当前会话里最后一次已知位置"，用于窗口还开着时换文件不跳位。
    pub(crate) last_pos: Option<(i32, i32)>,
    /// 本次会话里各格式的窗口尺寸（键 = `format::Kind::name()`；1.0.14 尺寸记忆）。
    ///
    /// 与 `config.window_sizes` 分开：这里是"现在的"，配置里是"上次落盘的"；
    /// 收起/退出时比对两者，没变就不写盘。
    pub(crate) last_sizes: std::collections::BTreeMap<String, (i32, i32)>,

    /// 上一次**真的显示出内容**的时刻（1.1.0）：自适应预渲染靠它判断"这人最近在用"。
    pub(crate) last_show_at: Option<Instant>,

    /// 预渲染的候选文件（1.1.0）：连续两拍都是同一个才动手预热，用户扫文件时不会抢 CPU。
    pub(crate) prewarm_candidate: Option<PathBuf>,

    /// 当前这一帧是什么时候交给渲染线程的（1.2.0）。`None` = 没有活在做。
    pub(crate) render_since: Option<Instant>,

    /// 这一帧是否已经报过"渲染很慢"（1.2.0）。只报一次，免得看门狗每 250 ms 刷一行日志。
    pub(crate) render_warned: bool,

    /// 已经交给渲染线程的那一帧的缓存 key（1.3.0）：算完回来按这个塞进页缓存。
    pub(crate) pending_key: Option<pagecache::PageKey>,

    /// 已经交给渲染线程的那一帧的"上一帧缓存" key（1.4.0）：算完回来顺手存成上一帧。
    pub(crate) pending_frame: Option<FrameKey>,

    /// 系统预览处理器（1.4.1）：Office 等格式优先交给它画真排版，失败退回插件卡片。
    pub(crate) shell_preview: Option<shellpreview::ShellPreview>,

    /// 顶栏一次性提示（1.7.4）：`(文字, 过期时刻)`。
    ///
    /// 为什么需要它：PPT 的翻页由我们接管（系统处理器没有"跳页"接口，只能投翻页键），
    /// 翻到最后一页再按就**不该**再投给 PowerPoint（它会切到"放映结束"的黑屏），
    /// 而是要在顶栏给一句"已是最后一页"。定时器 `TIMER_TOAST` 负责擦掉。
    pub(crate) toast: Option<(String, Instant)>,

    /// 接管了翻页的系统预览内容（目前只有 PPT）：`(当前页 1 基, 总页数)`。
    pub(crate) slide: Option<(usize, usize)>,

    /// 等着"关掉系统预览处理器的输入"（1.7.4）：等首帧画完再关，否则内容区是白的。
    pub(crate) shell_input_pending: bool,

    /// 换文件时把内容区"冻"在上一帧（1.7.6）。
    /// 背景：Office 预览要先跨进程 `DoPreview`（几十到几百毫秒），这期间旧处理器的子窗口
    /// 已经卸掉、新的一帧还没有，整窗重画就会露出那句"占位文字页"——用户说的"跳之前那个
    /// 占位的页面 / 割裂感"就是这个。冻住之后只更新顶栏（标题要立刻对），
    /// 内容区保持上一帧直到新内容覆盖上来（`TIMER_SHELL_INPUT` 到点解除）。
    pub(crate) hold_frame: bool,

    /// 换帧期间用来"盖住"的旧预览处理器（1.7.6）。
    ///
    /// 光冻我们自己的像素不够：新处理器的子窗口一建出来就是空白白板，立刻就把我们的像素盖掉了。
    /// 所以旧处理器先不卸，`SetWindowPos(HWND_TOP)` 顶到同级最上层继续盖着，
    /// `TIMER_SHELL_SWAP` 到点再卸——那一刻新的处理器已经画出首帧，切换看不出中间态。
    pub(crate) shell_cover: Option<shellpreview::ShellPreview>,

    /// 内容区是否"整块交给处理器、由我们接管输入"（1.7.7）。
    ///
    /// 只有 **PPT** 需要（翻页由我们计数，用户点一下处理器就会翻页让计数失准）。
    /// 其余 Office（Word/Excel）**不能接管**：接管等于禁用子窗口，Excel 的滚动条、
    /// 工作表标签、Word 的选区全都点不动——用户反馈"滚动栏都不可用"就是这个。
    /// 不接管时把子窗口**内缩一圈**，把窗口四条边留给我们做拖边改大小。
    pub(crate) shell_owns_input: bool,

    /// `TIMER_SHELL_INPUT` 的轮询次数（1.7.7）：等"内容真的画出来"再收尾，不按固定毫秒猜。
    pub(crate) shell_poll: u32,

    /// 音频预览的播放器（1.7.9）：`Some` 就代表"当前这个预览是有声的"。
    ///
    /// 生命周期跟着预览走：`show_preview` 里打开（自动播放），`hide_preview` /
    /// 换文件 / 退出时 drop（`AudioPlayer::drop` 会 `MCI_CLOSE`，不关会把设备占住）。
    pub(crate) audio: Option<qlr_platform::audio::AudioPlayer>,
    /// 音频播放进度条的刷新计时器是否开着（1.7.9）：只在播放时开着，停就杀掉。
    pub(crate) audio_ticking: bool,

    /// 全局音量（0.0–1.0，1.15.9）：音频与视频共用，跨文件记忆，
    /// 上下方向键调整（`playback_volume`）。默认满音量。
    pub(crate) volume: f32,

    /// 视频预览的逐帧播放状态（1.7.9）：`Some` 就代表"当前预览是能放的视频"。
    pub(crate) video: Option<VideoPlay>,

    /// libmpv 内嵌后端（1.15.9）：`Some` 时画面由 mpv 子窗口自绘，`video` 保持 `None`。
    pub(crate) mpv: Option<super::media::MpvPlay>,

    /// 折行结果缓存（1.8.3-fix 批次四，结构评审 §6-6）：滚一格只有最后几行是新的，
    /// 其余行的折行（= GDI 量宽）结果可以复用。见 `crate::wrapcache`。
    pub(crate) wrap_cache: wrapcache::WrapCache,

    /// 纯文本预览的几何快照（1.1.0）：每次绘制纯文本时写入，供鼠标命中判定与复制用。
    /// `None` = 当前内容不是"可选中纯文本"（图片/表格/代码/HTML/docx/pptx 等）。
    pub(crate) text_geom: Option<textsel::TextGeom>,
    /// 文本选区（1.1.0）：`None` = 无选区。坐标见 [`textsel::TextSel`]。
    pub(crate) text_sel: Option<textsel::TextSel>,
    /// 是否正在用鼠标拖选文本（1.1.0）。
    pub(crate) text_dragging: bool,
}

impl State {
    /// 构造一个全新的会话状态（`boot` 启动时唯一调用点；单测也用它）。
    pub(crate) fn new(
        config: Config,
        host: Hwnd,
        preview: Hwnd,
        request_started: Instant,
    ) -> State {
        State {
            config,
            host,
            preview,
            visible: false,
            chrome_hover: true,
            last_path: None,
            reload_stamp: None,
            surface: None,
            request_started,
            render_gen: 0,
            page: 0,
            pages: None,
            zoom: 1.0,
            scroll: 0,
            flow_y: 0.0,
            flow_total: 0.0,
            flow_view: 0.0,
            pdf_page: 0,
            sheet_scroll: (0, 0),
            sheet_col_w: Vec::new(),
            sheet_row_h: Vec::new(),
            sheet_resize: None,
            sheet_sel: None,
            sheet_sel_focus: None,
            sheet_dragging: false,
            wrapped_consumed: 0,
            keep_view: false,
            natural: None,
            base: None,
            drag_from: None,
            dragged: false,
            drag_residual: 0,
            zoom_anchor: None,
            scroll_anchor: None,
            zoom_preview: false,
            zoom_anim: None,
            pan: (0, 0),
            styled_logged: false,
            hover_button: None,
            cursor_kind: None,
            page_edit: None,
            wheel_acc: 0,
            toc_scroll: 0,
            hover_toc: false,
            scroll_drag: false,
            thumb_hover: None,
            toc: Vec::new(),
            toc_active: None,
            pdf_outline: Vec::new(),
            pinned: false,
            resize_edges: None,
            resize_from: None,
            media_aspect: None,
            last_pos: None,
            last_sizes: std::collections::BTreeMap::new(),
            last_show_at: None,
            prewarm_candidate: None,
            render_since: None,
            render_warned: false,
            pending_key: None,
            pending_frame: None,
            shell_preview: None,
            toast: None,
            slide: None,
            shell_input_pending: false,
            hold_frame: false,
            shell_cover: None,
            shell_owns_input: false,
            shell_poll: 0,
            audio: None,
            audio_ticking: false,
            volume: 1.0,
            video: None,
            mpv: None,
            wrap_cache: wrapcache::WrapCache::default(),
            text_geom: None,
            text_sel: None,
            text_dragging: false,
        }
    }

    /// 收起预览时把"本次预览的瞬态状态"一次性清干净（§7 收尾，平台层完善第 7 项）。
    ///
    /// 以前这些赋值散在 `hide_preview` 的 `with_state` 闭包里：字段一多就漏清
    /// （`surface` 就是新加的——忘了清会让下一帧按旧表面路由）。集中到一处后，
    /// 新增瞬态字段只改这里 + `reset_for_hide_clears_transient_state` 单测。
    ///
    /// 为什么这些必须清：拖边/拖动的中间状态留着，下一次显示后第一条鼠标移动会拿
    /// "上一次的原始矩形 + 这一次的位移"把窗口瞬间跳回旧尺寸；页码输入状态留着，
    /// `CAPTURE_DIGITS` 会继续吞数字键，用户在别的程序里打不出字。
    ///
    /// 不收在此处的字段（`page`/`pages`/`scroll`/`zoom`/`toc` 等）由 `show_preview`
    /// 每次打开时重置，属于"内容态"而非"本次预览的瞬态"。
    pub(crate) fn reset_for_hide(&mut self) {
        self.visible = false;
        self.chrome_hover = true;
        self.pinned = false;
        self.resize_edges = None;
        self.resize_from = None;
        self.media_aspect = None;
        self.surface = None;
        self.drag_from = None;
        self.dragged = false;
        self.slide = None;
        self.toast = None;
        self.shell_input_pending = false;
        self.hold_frame = false;
        self.mpv = None;
        self.page_edit = None;
        self.text_geom = None;
        self.text_sel = None;
        self.text_dragging = false;
    }
}

/// 视频播放状态（1.7.9）。
///
/// 只有 UI 线程碰它（`TIMER_VIDEO` 也是在 UI 线程上来的），所以不需要锁。
pub(crate) struct VideoPlay {
    /// 后台解码线程（1.15.9 回退到 `qlr-render::media::FrameStream`）：解码在独立线程，
    /// UI 按时间戳从队列取“该显示的那一帧”，慢时自动丢帧。
    pub(crate) feed: super::media::VideoFeed,
    /// 最新拿到的一帧（窗口重画/改大小时重贴，不必再解码一次）。
    /// `Arc` 克隆只加引用计数，贴图在锁外做。
    pub(crate) last: Option<Arc<qlr_render::media::RawFrame>>,
    /// 视频音轨（1.15.9）：无设备/无音轨时为 `None`（静音播放）。
    pub(crate) audio: Option<qlr_platform::audio_out::AudioOut>,
    /// 播放时钟锚点：`anchor_pos_ms` 对应 `anchor_at` 这一刻。
    pub(crate) anchor_pos_ms: u64,
    pub(crate) anchor_at: Instant,
    pub(crate) playing: bool,
    /// 总时长（毫秒）：进度条与"到头"判断用。
    pub(crate) duration_ms: u64,
}

/// 正在拖的边（`true` 表示这一边跟着鼠标动）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ResizeEdges {
    pub(crate) left: bool,
    pub(crate) top: bool,
    pub(crate) right: bool,
    pub(crate) bottom: bool,
}

impl ResizeEdges {
    pub(crate) fn any(self) -> bool {
        self.left || self.top || self.right || self.bottom
    }

    /// 对应的鼠标指针形状。对角优先：两条边同时命中时是角。
    pub(crate) fn cursor(self) -> window::CursorKind {
        match (self.left || self.right, self.top || self.bottom) {
            (true, true) => {
                if self.left == self.top {
                    window::CursorKind::SizeNWSE
                } else {
                    window::CursorKind::SizeNESW
                }
            }
            (true, false) => window::CursorKind::SizeWE,
            (false, true) => window::CursorKind::SizeNS,
            (false, false) => window::CursorKind::Arrow,
        }
    }

    pub(crate) fn describe(self) -> String {
        let mut parts = Vec::new();
        if self.left {
            parts.push("左");
        }
        if self.top {
            parts.push("上");
        }
        if self.right {
            parts.push("右");
        }
        if self.bottom {
            parts.push("下");
        }
        format!("{}边", parts.join("/"))
    }
}

/// 一个预览窗口的完整会话：状态 + 两份与「绘制」强相关的旁挂数据。
///
/// 为什么 `State` 和 `lines/content` 仍分三把锁（而不是塞进 `State`）：`WM_PAINT` 可能在
/// `ShowWindow` 里同步重入，若那时还持有 `State` 就会死锁（历史 #128）。这个约束原样保留，
/// 只是从"进程级全局一套"变成"每窗口各一套"。
///
/// 多窗口（对比模式）：原来的单个 `STATE/LINES/CONTENT` 换成"按窗口句柄索引的会话"，
/// 见 `resolve()`。所有 `with_state/get_content/set_content` 调用点语义不变。
pub(crate) struct Session {
    pub(crate) state: Mutex<State>,
    pub(crate) lines: Mutex<Vec<String>>,
    pub(crate) content: Mutex<Option<Arc<Canvas>>>,
}

/// 预览窗口句柄（HWND 原始值 `isize`）→ 会话。
static SESSIONS: OnceLock<Mutex<std::collections::HashMap<isize, Arc<Session>>>> = OnceLock::new();
/// 当前"驱动窗"：空格/跟随/托盘/命令行都作用在它上面；被锁窗不在其列。
static DRIVER: OnceLock<Mutex<Option<isize>>> = OnceLock::new();
thread_local! {
    /// wndproc 入口写入"这条消息属于哪个窗口"，`resolve()` 据此选会话。
    /// 0 = 不在任何窗口的消息上下文里（后台线程），回退到 DRIVER。
    static CURRENT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn sessions() -> &'static Mutex<std::collections::HashMap<isize, Arc<Session>>> {
    SESSIONS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn driver_isize() -> Option<isize> {
    DRIVER
        .get()
        .and_then(|m| *m.lock().unwrap_or_else(|e| e.into_inner()))
        .filter(|v| *v != 0)
}

/// 选会话：CURRENT（当前消息窗口）有会话就用它，否则回退 DRIVER，最后兜底任一存活会话。
///
/// 关键：先把 `Arc<Session>` clone 出来**再**放掉会话表的锁，避免"持表锁再拿会话锁"。
fn resolve() -> Option<Arc<Session>> {
    let cur = CURRENT.with(|c| c.get());
    let drv = driver_isize().unwrap_or(0);
    let map = sessions().lock().unwrap_or_else(|e| e.into_inner());
    for key in [cur, drv] {
        if key != 0 {
            if let Some(session) = map.get(&key) {
                return Some(session.clone());
            }
        }
    }
    map.values().next().cloned()
}

/// 进入某窗口的消息上下文，返回守卫在 `drop` 时恢复上一层 CURRENT（支持重入）。
pub(crate) fn enter_session(hwnd: isize) -> SessionGuard {
    let prev = CURRENT.with(|c| c.replace(hwnd));
    SessionGuard { prev }
}

pub(crate) struct SessionGuard {
    prev: isize,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        CURRENT.with(|c| c.set(self.prev));
    }
}

/// 在"指定窗口"的会话上下文里跑一段代码（输入重定向用）。`hwnd` 为 0 时等价于默认。
pub(crate) fn with_session<R>(hwnd: isize, f: impl FnOnce() -> R) -> R {
    let _guard = enter_session(hwnd);
    f()
}

/// 新建一个窗口会话并登记（`boot` 建驱动窗、`pin_current` 建新窗都走它）。
pub(crate) fn new_session(
    preview: HWND,
    host: HWND,
    config: Config,
    started: Instant,
) -> Arc<Session> {
    let session = Arc::new(Session {
        state: Mutex::new(State::new(
            config,
            Hwnd::from_raw(host),
            Hwnd::from_raw(preview),
            started,
        )),
        lines: Mutex::new(vec!["QLRust".to_string()]),
        content: Mutex::new(None),
    });
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(preview.0 as isize, session.clone());
    session
}

/// 注销一个窗口会话（句柄销毁前调用；`Arc` 归零时 `State` 里的 audio/shell 等随之释放）。
pub(crate) fn drop_session(hwnd: isize) {
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&hwnd);
}

/// 设置/切换驱动窗（`None` = 暂无驱动窗）。
pub(crate) fn set_driver(hwnd: Option<isize>) {
    let slot = DRIVER.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = hwnd.filter(|v| *v != 0);
}

/// 当前驱动窗句柄。
pub(crate) fn driver() -> Option<isize> {
    driver_isize()
}

/// 所有存活预览窗的原始句柄（对比模式：驱动窗 + 所有被锁窗）。
/// 热键判定（光标是否在任一预览窗上）与命中测试用。
pub(crate) fn preview_keys() -> Vec<isize> {
    sessions()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .copied()
        .collect()
}
/// 渲染任务队列的发送端。worker 线程在 `run()` 里拉起后长期存活。
pub(crate) static JOB_TX: OnceLock<Mutex<Sender<RenderJob>>> = OnceLock::new();
/// worker 的产出槽：`(代际号, 结果)`。`PostMessage` 只能带两个整数，所以载荷走这里。
pub(crate) type RenderOutcome = (u64, Result<Canvas, qlr_core::Error>);
/// 每个窗口各自的结果槽：`(窗口裸句柄, (代际号, 结果))`。
///
/// 对比模式（1.12.0）起渲染结果按窗口分堆：渲染线程把结果投向**请求它的那个窗口**，
/// 而不再无条件投给驱动窗 —— 这样被锁住的旧窗翻页/缩放时，重渲染会落回它自己。
pub(crate) static RESULT: OnceLock<Mutex<Vec<(isize, RenderOutcome)>>> = OnceLock::new();

/// 渲染线程代号（1.8.3）：每 spawn 一条就换一个新的、更大的号。
///
/// 渲染结果异步回来，自愈换线程之后**旧线程仍可能从第三方代码里爬出来交活**（PDFium 的
/// 锁一放、COM 调用一返回）。结果槽只存"最后一帧"，旧线程的迟到结果要是写进去，就会顶掉
/// 新线程刚算好的那一帧（UI 看到过期代际 → 丢弃 → 画面永远不出现）。有了代号，"这条线程
/// 还是不是当前那条"就是一次原子读：旧线程在写槽/发通知之前先自报家门。
///
/// 初值 0 = "还没有渲染线程"；`spawn_render_worker` 成功换上新通道之后才把新号写进来。
pub(crate) static RENDER_EPOCH: AtomicU64 = AtomicU64::new(0);

/// 渲染线程的"租约"（1.8.3）：渲染线程领活时登记，交活时注销。
///
/// 为什么需要它：渲染线程是**单例**，一旦它卡在第三方 FFI 里就永不返回，之后所有任务
/// 排队无人消费 —— 本会话预览永久不出图，只能重启。租约让 UI 线程能回答"这一帧从什么
/// 时候开始跑、跑的是哪个文件"，从而判挂并换一条线程。
///
/// 另外三个字段的含义：`epoch` 领这条租约的渲染线程代号，`generation` 任务代际
/// （防止 A 的完成把 B 的租约清掉），`job` 留着自愈之后原样重发。
pub(crate) struct Lease {
    pub(crate) epoch: u64,
    pub(crate) generation: u64,
    pub(crate) started: Instant,
    pub(crate) job: RenderJob,
}

/// 预览会话的后端状态（进程内四态）。任一时刻会话处于 `Idle`/`Active`/`Reclaiming`/`Crashed`
/// 之一；转换只在 `RenderTrack` 的锁里发生，并打一行 debug 日志（见 `RenderTrack::set_state`）。
///
/// 这是 ADR-0010 说的"后端会话可诊断"的进程内第一步：不引入进程，只把"现在这套渲染会话
/// 活到哪一步"显式化。将来真做 pdfium sidecar 时，这套四态可直接复用给进程外后端。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionState {
    /// 没有在跑的帧。
    Idle,
    /// 有一条租约正在渲染。
    Active,
    /// 判挂，正在换线程/回收。
    Reclaiming,
    /// 回收失败（重建起不来）。
    Crashed,
}

impl SessionState {
    /// 稳定标签（进日志、可 grep）。
    pub(crate) fn label(self) -> &'static str {
        match self {
            SessionState::Idle => "idle",
            SessionState::Active => "active",
            SessionState::Reclaiming => "reclaiming",
            SessionState::Crashed => "crashed",
        }
    }
}

/// 租约 + 自愈状态（1.8.3）。**一把锁**，因为这三件事每次都要一起看。
///
/// 为什么不塞进 `State`：`State` 是 UI 线程的大锁（里面的字段牵着窗口/COM 句柄的生命
/// 周期），渲染线程绝不能去碰它。这把锁只在三处各拿几微秒：派发时登记、交活时注销、
/// 250 ms 看门狗判挂 —— UI 线程读它不会等渲染，渲染线程写它也不会等 UI。
pub(crate) struct RenderTrack {
    pub(crate) lease: Option<Lease>,
    /// 自上次有帧真正完成以来，连续自愈了几次（成功后清零，用于退避）。
    pub(crate) consecutive: u32,
    /// 本会话累计重建次数（写进日志，便于判断"是不是一直在自愈"）。
    pub(crate) total: u32,
    /// 有重建在飞：从判挂到换完发送端之间置位，保证任何时刻最多一个重建。
    pub(crate) healing: bool,
    /// 当前后端会话状态（四态）。
    pub(crate) state: SessionState,
    /// 当前/最近一次租约的后端 id（诊断用；无后端时 `"none"`）。
    pub(crate) backend: &'static str,
}

impl RenderTrack {
    /// 状态转换 + 一行 debug 日志（只在状态真的变了、或活跃后端换了才打，避免每 250 ms 刷屏）。
    pub(crate) fn set_state(&mut self, next: SessionState, backend: &'static str) {
        if self.state != next || (next == SessionState::Active && self.backend != backend) {
            self.state = next;
            self.backend = backend;
            qlr_core::log_debug!(
                "render",
                "SESSION backend={} state={}",
                backend,
                next.label()
            );
        }
    }
}

pub(crate) static RENDER_TRACK: OnceLock<Mutex<RenderTrack>> = OnceLock::new();

pub(crate) fn render_track() -> &'static Mutex<RenderTrack> {
    RENDER_TRACK.get_or_init(|| {
        Mutex::new(RenderTrack {
            lease: None,
            consecutive: 0,
            total: 0,
            healing: false,
            state: SessionState::Idle,
            backend: "none",
        })
    })
}

/// 从 `WM_COPYDATA` 收到、还没处理的请求。
/// 不能在 `WM_COPYDATA` 里直接处理：那会儿线程处于输入同步呼叫状态，调 COM 会被拒。
pub(crate) static PENDING: OnceLock<Mutex<Vec<Request>>> = OnceLock::new();

/// 一帧渲染任务。只带不可变输入 + 显示预算，不碰任何窗口句柄。
///
/// `Clone` 只为租约服务（1.8.3）：自愈之后要把"卡住的那一帧"原样重发给新线程。
#[derive(Clone)]
pub(crate) struct RenderJob {
    pub(crate) generation: u64,
    pub(crate) path: PathBuf,
    pub(crate) max_width: u32,
    pub(crate) max_height: u32,
    /// PDF 要第几页（其他格式忽略）。
    pub(crate) page: usize,
    /// 允许放大渲染（缩放到 100% 以上时为 `true`，否则位图封顶在原始像素）。
    pub(crate) upscale: bool,
    /// 这一帧属于哪个预览窗（裸 `HWND` 整数）。结果回传给**这个窗口**，而不是驱动窗
    /// （对比模式 1.12.0）。预渲染/预取任务用 0（它们不走结果槽）。
    pub(crate) target: isize,
}

/// 取 `STATE` 锁并跑闭包。
///
/// **中毒不再静默哑火**（结构评审 §5.1-S2 / §6-1）：解开后照常继续，并记一行 error。
/// 以前这里是 `.lock().ok()?`——持锁 panic 一次，之后**所有** `with_state` 都返回 `None`，
/// 表现为"空格没反应、界面停在上一帧、托盘退出也点不动"，日志里却一个字都没有；
/// 同一个仓库里 `last_hide_slot()` 用的又是 `into_inner`，两套策略并存。
///
/// 为什么敢带着中毒的状态继续：release 是 `panic = "abort"`，中毒只可能来自
/// dev/测试里的 unwind；那种时候"状态可能差半个字段"比"整个界面哑掉"轻得多。
pub(crate) fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let session = resolve()?;
    let mut guard = match session.state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log_error!(SCOPE, "STATE 锁已中毒（持锁 panic 过），取回继续");
            poisoned.into_inner()
        }
    };
    Some(f(&mut guard))
}

pub(crate) fn set_lines(lines: Vec<String>) {
    if let Some(session) = resolve()
        && let Ok(mut guard) = session.lines.lock()
    {
        *guard = lines;
    }
}

pub(crate) fn get_lines() -> Vec<String> {
    resolve()
        .and_then(|session| session.lines.lock().ok().map(|guard| guard.clone()))
        .unwrap_or_default()
}

pub(crate) fn set_content(content: Option<Arc<Canvas>>) {
    // 换内容了，上一份文本的选区/几何全部作废（1.1.0）。
    textsel::clear();
    // 悬停缩略图卡片（1.16.x）：内容一换，卡片指的那一行已经不存在了，立刻收掉。
    // 只清状态、不重画 —— 这条路径下面马上就要整窗重画。
    super::archive::thumb_reset();
    // 目录要在**换内容时**算一次：Markdown 可能有十几万行，每次重绘都抽一遍太浪费。
    let mut toc = match content.as_deref() {
        Some(Canvas::Text(doc)) => match &doc.styles {
            Some(styles) => qlr_render::markdown::outline(&doc.lines, styles)
                .into_iter()
                .map(|entry| (entry.level, entry.text, entry.line))
                .collect(),
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    // PDF：内容抵达时（Bitmap）保留 `show_preview` 预先算好的大纲，别被当成普通图片清空。
    let is_pdf = with_state(|s| {
        s.last_path
            .as_deref()
            .map(format::kind_for_path)
            .is_some_and(|k| k == format::Kind::Pdf)
    })
    .unwrap_or(false);
    if is_pdf {
        toc = with_state(|s| s.pdf_outline.clone()).unwrap_or_default();
    }
    // §7 收尾（平台层完善第 7 项）：内容抵达时用**实际 Canvas** 校准表面，
    // 让 `State.surface` 与 `get_content()` 始终一致（`show_preview` 的预算是按 Kind 猜的）。
    let surface = content.as_deref().map(backend::Surface::from_canvas);
    // docx（1.10.0）：页数只有**解析完**才知道，开窗时 `show_preview` 只能先给 `None`。
    // 内容一到这里就把总页数补进 `State.pages`，翻页/页码框/滚动条立刻可用。
    let doc_pages = match content.as_deref() {
        Some(Canvas::Document(doc)) => Some(doc.len()),
        Some(Canvas::Presentation(doc)) => Some(doc.len()),
        _ => None,
    };
    if let Some(session) = resolve()
        && let Ok(mut guard) = session.content.lock()
    {
        *guard = content;
    }
    // 改大小 / 缩放引起的重渲染不是换文件：视图位置要留住（1.15.15）。
    // 取走即清，只在这一次生效——开窗与换文件仍走归零路径。
    let keep_view = with_state(|s| std::mem::replace(&mut s.keep_view, false)).unwrap_or(false);
    if keep_view {
        log_debug!(SCOPE, "KEEP-VIEW 重渲染保留视图位置（不归零）");
    }
    // 换了内容就把文本滚动位置归零，否则打开新文件还停在上一个文件的中段
    with_state(|s| {
        if !keep_view {
            s.scroll = 0;
            // 连续纵向滚动（docx/pptx）：换文件把视图偏移/几何一起归零。
            s.flow_y = 0.0;
            s.flow_total = 0.0;
            s.flow_view = 0.0;
            s.pdf_page = 0;
            // 1.8.3：目录的滚动位置也要跟着新文件归零（否则换文件后目录停在半截）。
            s.toc_scroll = 0;
            // 1.9.0：表格是二维像素滚动，换文件同样归零（否则新表从上一张表滚到的位置开始）。
            s.sheet_scroll = (0, 0);
        }
        s.styled_logged = false;
        s.toc = toc;
        s.toc_active = None;
        // 1.9.1：视图内拖过的列宽/行高只属于上一个文件，换文件一律回原样。
        s.sheet_col_w.clear();
        s.sheet_row_h.clear();
        s.sheet_resize = None;
        // 折行缓存是按"行号"存的，换内容必须整本作废（否则会拿旧文件的折行结果画新文件）。
        // 保留视图位置时同样要作废：折行结果依赖宽度，宽度变了缓存就全错。
        s.wrap_cache.clear();
        // docx：拿到实际页数后补进 `State.pages`，并把当前页码夹到合法范围。
        if let Some(total) = doc_pages {
            s.pages = Some(total.max(1));
            if s.page >= s.pages.unwrap_or(1) {
                s.page = 0;
            }
        }
        if let Some(surface) = surface {
            s.surface = Some(surface);
        }
    });
}

pub(crate) fn get_content() -> Option<Arc<Canvas>> {
    resolve().and_then(|session| session.content.lock().ok().and_then(|guard| guard.clone()))
}

/// 收起预览时放下当前内容帧：只清 `content` 这一个槽，不走 `set_content` 的换内容重活。
///
/// `LAST_FRAMES` 还留着的帧是另一份引用，由 TTL 管；这里放掉的只是「当前显示」这份。
pub(crate) fn drop_content() {
    if let Some(session) = resolve()
        && let Ok(mut guard) = session.content.lock()
    {
        *guard = None;
    }
}

/// 当前内容是不是**连续纵向滚动**视图（vs 整页翻转）。
///
/// docx/pptx 恒为 flow；PDF（#1）在多页、未缩放、非缩放预览时也按 flow 处理。
pub(crate) fn is_flow_view() -> bool {
    match get_content().as_deref() {
        Some(Canvas::Document(_) | Canvas::Presentation(_)) => true,
        Some(Canvas::Bitmap(_)) => {
            with_state(|s| s.pages.is_some() && (s.zoom - 1.0).abs() < 0.01 && !s.zoom_preview)
                .unwrap_or(false)
        }
        _ => false,
    }
}

/// 当前预览的文件类型（没有预览或路径未知时 `None`）。
pub(crate) fn current_kind() -> Option<format::Kind> {
    with_state(|s| s.last_path.clone())
        .flatten()
        .map(|p| format::kind_for_path(&p))
}

/// 预览窗句柄（还没建过就是 `None`）。
pub(crate) fn preview_raw() -> Option<HWND> {
    with_state(|s| s.preview.raw())
}

#[cfg(test)]
mod reset_tests {
    use super::*;

    fn blank_state() -> State {
        State::new(
            crate::app::Config::default(),
            Hwnd(0),
            Hwnd(0),
            std::time::Instant::now(),
        )
    }

    /// `reset_for_hide` 必须把每个"本次预览的瞬态字段"清干净（§7 收尾，防止漏清）。
    #[test]
    fn reset_for_hide_clears_transient_state() {
        let mut s = blank_state();
        s.visible = true;
        s.pinned = true;
        s.surface = Some(crate::app::backend::Surface::List);
        s.drag_from = Some((3, 4));
        s.dragged = true;
        s.slide = Some((2, 9));
        s.toast = Some(("x".to_string(), std::time::Instant::now()));
        s.shell_input_pending = true;
        s.hold_frame = true;
        s.page_edit = Some("12".to_string());
        s.media_aspect = Some(1.5);
        s.reset_for_hide();
        assert!(!s.visible, "visible 应收起");
        assert!(!s.pinned, "pinned 应清");
        assert!(s.surface.is_none(), "surface 应清");
        assert!(s.drag_from.is_none(), "drag_from 应清");
        assert!(!s.dragged, "dragged 应清");
        assert!(s.slide.is_none(), "slide 应清");
        assert!(s.toast.is_none(), "toast 应清");
        assert!(!s.shell_input_pending, "shell_input_pending 应清");
        assert!(!s.hold_frame, "hold_frame 应清");
        assert!(s.page_edit.is_none(), "page_edit 应清");
        assert!(s.media_aspect.is_none(), "media_aspect 应清");
        assert!(s.resize_edges.is_none(), "resize_edges 应清");
        assert!(s.resize_from.is_none(), "resize_from 应清");
    }

    #[test]
    fn session_state_transitions_and_labels() {
        let mut t = RenderTrack {
            lease: None,
            consecutive: 0,
            total: 0,
            healing: false,
            state: SessionState::Idle,
            backend: "none",
        };
        assert_eq!(t.state, SessionState::Idle);
        t.set_state(SessionState::Active, "native");
        assert_eq!((t.state, t.backend), (SessionState::Active, "native"));
        t.set_state(SessionState::Reclaiming, "native");
        assert_eq!(t.state, SessionState::Reclaiming);
        t.set_state(SessionState::Crashed, "native");
        assert_eq!(t.state, SessionState::Crashed);
        t.set_state(SessionState::Idle, "native");
        assert_eq!(t.state, SessionState::Idle);
        // 同是 Active 但后端变了，也要更新 backend 并记日志。
        t.set_state(SessionState::Active, "shell");
        assert_eq!((t.state, t.backend), (SessionState::Active, "shell"));
        for (state, label) in [
            (SessionState::Idle, "idle"),
            (SessionState::Active, "active"),
            (SessionState::Reclaiming, "reclaiming"),
            (SessionState::Crashed, "crashed"),
        ] {
            assert_eq!(state.label(), label);
        }
    }
}
