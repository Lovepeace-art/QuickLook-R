//! 视频解码/播放（1.15.9）：alhazen-core 薄封装。
//!
//! 1.15.9 起视频预览不再走 Media Foundation 自写取帧 + WASAPI 音频，
//! 改用 `alhazen-core`：GPU/NV12 解码、帧队列、音画时钟都在里面，这里只暴露
//! 预览需要的极小子集（打开、播放/暂停、seek、音量、取当前帧、时长/尺寸）。
//!
//! 为什么放在 `qlr-platform`：它持有音频设备与解码线程（Windows/COM），
//! 符合"要句柄/设备的进 platform、只出像素的进 render"的分层约定。

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use alhazen_core::audio::AudioOutputConfig;
use alhazen_core::{FrameFormat, Player, PlayerConfig, PlayerState, Source, VideoFrame};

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

/// 一帧可直接贴屏的 BGRA（SDR）。
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// `width * 4` 字节/行，紧凑排列。
    pub bgra: Arc<[u8]>,
    /// 显示时间戳（毫秒，从片头算）。
    pub ts_ms: u64,
}

/// 预览用视频播放器。
pub struct VideoPlayer {
    player: Player,
    size: (u32, u32),
    duration_ms: u64,
    /// 最近一次设置的输出上限，避免每帧重复调用。
    out_size: std::sync::Mutex<Option<(u32, u32)>>,
}

impl VideoPlayer {
    /// 打开一个本地视频文件；不支持的容器/编码返回 `None`。
    pub fn open(path: &Path) -> Option<Self> {
        let source = Source::parse(&path.to_string_lossy()).ok()?;
        let config = PlayerConfig {
            audio_output: AudioOutputConfig::Default,
            frame_formats: vec![FrameFormat::Bgra],
            autoplay: false,
            ..PlayerConfig::default()
        };
        let player = match Player::open(source, config) {
            Ok(p) => p,
            Err(e) => {
                qlr_core::log_warn!("video", "VIDEO alhazen 打开失败：{e}");
                return None;
            }
        };
        let size = player.video_size().unwrap_or((0, 0));
        let duration_ms = player.duration().unwrap_or(Duration::ZERO).as_millis() as u64;
        Some(Self {
            player,
            size,
            duration_ms,
            out_size: std::sync::Mutex::new(None),
        })
    }

    /// 视频原始尺寸（宽, 高）。窗口按它锁比例。
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// 限制解码输出的最大尺寸（按内容区先缩放再转 BGRA，省 GPU 读回带宽）。
    /// 尺寸没变就什么都不做。
    pub fn set_output_size(&self, width: u32, height: u32) {
        let size = (width.max(1), height.max(1));
        if let Ok(mut cur) = self.out_size.lock() {
            if *cur == Some(size) {
                return;
            }
            *cur = Some(size);
        }
        self.player.set_max_output_size(Some(size));
    }

    pub fn play(&self) {
        self.player.play();
    }

    pub fn pause(&self) {
        self.player.pause();
    }

    pub fn seek_ms(&self, position_ms: u64) {
        self.player.seek(Duration::from_millis(position_ms));
    }

    pub fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume);
    }

    pub fn position_ms(&self) -> u64 {
        self.player.position().as_millis() as u64
    }

    pub fn is_ended(&self) -> bool {
        matches!(self.player.state(), PlayerState::Ended)
    }

    pub fn has_audio(&self) -> bool {
        self.player.has_audio()
    }

    /// 当前应显示的一帧。没有新帧时 alhazen 会返回它认为的当前帧（幂等），
    /// 调用方用 `ts_ms` 判断是否需要重贴。
    pub fn current_frame(&self) -> Option<Frame> {
        match self.player.current_frame()? {
            VideoFrame::Bgra {
                width,
                height,
                bgra,
                pts,
            } => Some(Frame {
                width,
                height,
                bgra,
                ts_ms: pts.as_millis() as u64,
            }),
            _ => None,
        }
    }
}
