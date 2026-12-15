//! 视频预览取帧定时器（winmm 高精度封装）。
//!
//! 1.15.10 起视频画面由内嵌 libmpv 输出；本模块只保留取帧节奏控制所需的
//! winmm 定时器：`begin_high_res_timer` / `end_high_res_timer` 把系统定时器
//! 精度提到 1 ms，`start_frame_pacer` / `stop_frame_pacer` 按 1 ms 精度周期
//! 向 UI 线程投 `WM_TIMER(TIMER_VIDEO)`，由 `video_tick` 照常处理。
//! 视频解码/音频不再经过本模块。

// 1.15.9：把系统定时器分辨率提到 1 ms。不这么做的话 `SetTimer(8ms)` 实际按 15.6 ms 触发，
// 60 fps（16.7 ms）就会出现"有时两帧一贴、有时一帧不贴"的节奏抖动（用户反馈"流畅度"）。
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}

/// 开始/结束高分辨率定时器（成对调用，进程内可重入计数）。
pub fn begin_high_res_timer() {
    unsafe {
        timeBeginPeriod(1);
    }
}

pub fn end_high_res_timer() {
    unsafe {
        timeEndPeriod(1);
    }
}

// 1.15.9：`SetTimer` 最小只有 ~15.6ms（即使 timeBeginPeriod(1)），60fps 会丢帧。
// 用 winmm 的多媒体定时器按 4ms 回调，回调里只投一条 `WM_TIMER`，由 UI 线程照常
// 走 `video_tick`——这样计时精度到 1ms，又不把解码/绘制放到别的线程。
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeSetEvent(
        delay: u32,
        resolution: u32,
        callback: Option<unsafe extern "system" fn(u32, u32, usize, usize, usize)>,
        user: usize,
        event_type: u32,
    ) -> u32;
    fn timeKillEvent(id: u32) -> u32;
}

/// 周期定时器事件类型（winmm `TIME_PERIODIC`）。
const TIME_PERIODIC: u32 = 1;
/// 一次性定时器事件类型（winmm `TIME_ONESHOT`）。
const TIME_ONESHOT: u32 = 0;

static PACER_TIMER_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe extern "system" fn pacer_callback(
    _id: u32,
    _msg: u32,
    user: usize,
    _dw1: usize,
    _dw2: usize,
) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_TIMER};
    let hwnd = HWND(user as *mut core::ffi::c_void);
    let id = PACER_TIMER_ID.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: 只投递消息，不碰窗口状态；窗口销毁后 PostMessage 返回失败，忽略即可。
    let _ = unsafe { PostMessageW(Some(hwnd), WM_TIMER, WPARAM(id as usize), LPARAM(0)) };
}

/// 启动视频取帧的高精度定时器（回调投 `WM_TIMER(timer_id)`）。返回句柄，0 表示失败。
pub fn start_frame_pacer(hwnd: isize, interval_ms: u32, timer_id: u32) -> u32 {
    PACER_TIMER_ID.store(timer_id, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: 回调只 PostMessage；user 存窗口句柄数值。
    unsafe {
        timeSetEvent(
            interval_ms,
            1,
            Some(pacer_callback),
            hwnd as usize,
            TIME_PERIODIC,
        )
    }
}

/// 关闭高精度定时器。
pub fn stop_frame_pacer(id: u32) {
    if id != 0 {
        // SAFETY: id 来自 timeSetEvent；重复关闭返回错误即可。
        unsafe {
            timeKillEvent(id);
        }
    }
}

// 1.15.14：图片滚轮缩放补间也要 1ms 精度的定时器。`SetTimer(16)` 实测被系统
// 定时器粒度卡成 20~31ms（140ms 只出了 5 个变化帧），和视频取帧同样走 timeSetEvent。
static ZOOM_PACER_TIMER_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

unsafe extern "system" fn zoom_pacer_callback(
    _id: u32,
    _msg: u32,
    user: usize,
    _dw1: usize,
    _dw2: usize,
) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_TIMER};
    let hwnd = HWND(user as *mut core::ffi::c_void);
    let id = ZOOM_PACER_TIMER_ID.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: 只投递消息，不碰窗口状态；窗口销毁后 PostMessage 返回失败，忽略即可。
    let _ = unsafe { PostMessageW(Some(hwnd), WM_TIMER, WPARAM(id as usize), LPARAM(0)) };
}

/// 启动图片缩放补间的**一次性**高精度定时器（回调投 `WM_TIMER(timer_id)`）。返回句柄，0 表示失败。
///
/// 1.15.14 修：之前用 `TIME_PERIODIC` 8ms。UI 线程每帧要改窗口+重画、忙不过来时，
/// 周期回调会积压成一簇（实测 0–2ms 内 3 条、簇间 19–25ms），画面一顿一顿。
/// 改成一次一约：`zoom_anim_tick` 落完这一帧再约下一帧，间隔由 UI 的节奏决定。
pub fn start_zoom_pacer(hwnd: isize, delay_ms: u32, timer_id: u32) -> u32 {
    ZOOM_PACER_TIMER_ID.store(timer_id, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: 回调只 PostMessage；user 存窗口句柄数值。
    unsafe {
        timeSetEvent(
            delay_ms.max(1),
            1,
            Some(zoom_pacer_callback),
            hwnd as usize,
            TIME_ONESHOT,
        )
    }
}

/// 关闭图片缩放补间的高精度定时器。
pub fn stop_zoom_pacer(id: u32) {
    if id != 0 {
        // SAFETY: id 来自 timeSetEvent；重复关闭返回错误即可。
        unsafe {
            timeKillEvent(id);
        }
    }
}
