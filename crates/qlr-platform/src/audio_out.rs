//! WASAPI 共享模式音频输出（1.15.9：让视频出声）。
//!
//! 为什么不是 MCI：本机 MCI 打不开 mp4（`type mpegvideo` → MCIERROR=277，见 CONVENTIONS
//! #144），视频只能走 Media Foundation 解帧；出声就得自己解码 + 自己推给声卡。这里用
//! **WASAPI 共享模式**（`IAudioClient` + `IAudioRenderClient`）：不独占设备、不改变系统音量
//! 策略，和别的程序共存，是预览工具该有的形态。
//!
//! 分层：本文件是唯一碰 WASAPI 的地方（FFI 只进 platform）。解码在调用方给进来的
//! [`PcmSource`] 里做（`qlr-render` 的 `AudioStream`），本模块只负责"把 s16 交错 PCM
//! 转换成设备混音格式并写进渲染缓冲"。
//!
//! **线程模型**：WASAPI 客户端与解码都放在**本模块起的专用音频线程**里——COM 对象不能跨
//! 线程（UI 线程是 STA，音频线程要 MTA），跨线程传 `IMFSourceReader` 会 RPC_E_WRONG_THREAD。
//! 所以调用方只传一个**工厂闭包**（捕获路径），真正的解码器在音频线程里 `open`。UI 侧拿到的
//! [`AudioOut`] 只是几个原子量 + 线程句柄，`position_ms()` 随时可读。
//!
//! 约定：任何失败都返回 `None`/静音，不 panic——出声失败只该让视频变"无声播放"，不能影响
//! 预览窗口本身。

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};

/// `wFormatTag == 0xFFFE`（WAVEFORMATEXTENSIBLE）。windows crate 未在 Audio 模块导出该常量。
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
/// `wFormatTag == 1`（整数 PCM）。
const WAVE_FORMAT_PCM: u16 = 1;

/// 音频解码源：给设备混音格式（`sample_rate` × `channels`）解出 **s16le 交错** PCM。
///
/// 在音频线程里创建与使用；工厂闭包负责 `open`。`next_chunk` 到末尾返回 `None`。
pub trait PcmSource: Send {
    fn next_chunk(&mut self) -> Option<(Vec<u8>, u64)>;
    fn seek_ms(&mut self, ms: u64) -> bool;
    fn duration_ms(&self) -> u64;
}

/// 在音频线程里创建解码源的闭包（`(sample_rate, channels) -> source`）。
pub type SourceFactory = Box<dyn FnOnce(u32, u16) -> Option<Box<dyn PcmSource>> + Send>;

/// 一个正在出声的 WASAPI 会话。`Drop` 会停线程、放设备。
pub struct AudioOut {
    pos_ms: Arc<AtomicU64>,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    seek_req: Arc<Mutex<Option<u64>>>,
    ended: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
    duration_ms: u64,
    thread: Option<JoinHandle<()>>,
}

impl AudioOut {
    /// 打开默认输出设备并按设备格式启动一个音频线程。设备不可用/格式不支持返回 `None`。
    pub fn spawn(factory: SourceFactory) -> Option<Self> {
        let pos_ms = Arc::new(AtomicU64::new(0));
        let paused = Arc::new(AtomicBool::new(false));
        let volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let stop = Arc::new(AtomicBool::new(false));
        let seek_req = Arc::new(Mutex::new(None));
        let ended = Arc::new(AtomicBool::new(false));
        let (init_tx, init_rx) = mpsc::channel::<Result<(u32, u16, u64), String>>();

        let shared = Shared {
            pos_ms: pos_ms.clone(),
            paused: paused.clone(),
            volume: volume.clone(),
            stop: stop.clone(),
            seek_req: seek_req.clone(),
            ended: ended.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("qlrust-audio".into())
            .spawn(move || run_audio_thread(shared, factory, init_tx))
            .ok()?;

        // 等设备初始化（成功/失败）再返回，UI 才知道到底有没有声音。
        match init_rx.recv_timeout(Duration::from_millis(1500)) {
            Ok(Ok((sample_rate, channels, duration))) => Some(Self {
                pos_ms,
                paused,
                volume,
                stop,
                seek_req,
                ended,
                sample_rate,
                channels,
                duration_ms: duration,
                thread: Some(thread),
            }),
            _ => {
                stop.store(true, Ordering::Relaxed);
                let _ = thread.join();
                None
            }
        }
    }

    pub fn position_ms(&self) -> u64 {
        self.pos_ms.load(Ordering::Relaxed)
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// 设备混音采样率（Hz），仅用于日志/诊断。
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 设备声道数，仅用于日志/诊断。
    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn seek_ms(&self, ms: u64) {
        if let Ok(mut slot) = self.seek_req.lock() {
            *slot = Some(ms);
        }
    }

    /// 0.0–1.0。
    pub fn set_volume(&self, volume: f32) {
        let v = volume.clamp(0.0, 1.0);
        self.volume.store(v.to_bits(), Ordering::Relaxed);
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Shared {
    pos_ms: Arc<AtomicU64>,
    paused: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    seek_req: Arc<Mutex<Option<u64>>>,
    ended: Arc<AtomicBool>,
}

/// 音频线程主体：建 COM → 建设备客户端 → 建解码源 → 循环喂数据。
fn run_audio_thread(
    shared: Shared,
    factory: SourceFactory,
    init_tx: mpsc::Sender<Result<(u32, u16, u64), String>>,
) {
    // SAFETY: 音频线程自己 CoInitializeEx(MTA)；成功一次配一次 CoUninitialize（见尾部）。
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() {
        let _ = init_tx.send(Err(format!("CoInitializeEx 失败：0x{:08X}", hr.0)));
        return;
    }

    let result = (|| -> Result<(), String> {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| format!("建 IMMDeviceEnumerator 失败：{e}"))?;
        let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|e| format!("取默认输出设备失败：{e}"))?;
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|e| format!("激活 IAudioClient 失败：{e}"))?;

        let pwfx: *mut WAVEFORMATEX =
            unsafe { client.GetMixFormat() }.map_err(|e| format!("GetMixFormat 失败：{e}"))?;
        // SAFETY: GetMixFormat 返回 CoTaskMemAlloc 的块，读字段后要 CoTaskMemFree。
        let (rate, channels, bits, is_float, is_pcm) = unsafe { mix_format(pwfx) };
        let supported = (is_float && bits == 32) || (is_pcm && (bits == 16 || bits == 32));
        if rate == 0 || channels == 0 || !supported {
            unsafe { CoTaskMemFree(Some(pwfx as *const core::ffi::c_void)) };
            return Err(format!(
                "设备混音格式不支持：{rate}Hz/{channels}ch/{bits}bit float={is_float} pcm={is_pcm}"
            ));
        }

        // 200 ms 缓冲（100ns 单位）。
        let init =
            unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 200 * 10_000, 0, pwfx, None) };
        // SAFETY: Initialize 已复制格式内容，这块可以释放。
        unsafe { CoTaskMemFree(Some(pwfx as *const core::ffi::c_void)) };
        init.map_err(|e| format!("IAudioClient::Initialize 失败：{e}"))?;

        let buffer_frames =
            unsafe { client.GetBufferSize() }.map_err(|e| format!("GetBufferSize 失败：{e}"))?;
        let render: IAudioRenderClient = unsafe { client.GetService() }
            .map_err(|e| format!("取 IAudioRenderClient 失败：{e}"))?;
        let volume: Option<ISimpleAudioVolume> = unsafe { client.GetService() }.ok();

        // 解码源必须在音频线程里创建（COM 不能跨线程）。
        let mut source = factory(rate, channels as u16)
            .ok_or_else(|| "解码源打开失败（无音轨/缺解码器）".to_string())?;
        let _ = init_tx.send(Ok((rate, channels as u16, source.duration_ms())));

        unsafe { client.Start() }.map_err(|e| format!("Start 失败：{e}"))?;
        feed_loop(
            &shared,
            &client,
            &render,
            volume.as_ref(),
            source.as_mut(),
            buffer_frames,
            rate,
            channels,
            bits,
            is_float,
            is_pcm,
        );
        unsafe { client.Stop().ok() };
        Ok(())
    })();

    if let Err(e) = result {
        // 初始化失败时 init_tx 可能已经发过 Ok（源已建好但 Start 失败）；这里补发错误让
        // spawn 的 recv 拿到（若已返回则无人接收，无害）。
        let _ = init_tx.send(Err(e));
    }
    // SAFETY: 与开头的 CoInitializeEx 配对。
    unsafe { CoUninitialize() };
}

/// 解析设备混音格式为 `(rate, channels, bits, is_float, is_pcm)`。
unsafe fn mix_format(pwfx: *const WAVEFORMATEX) -> (u32, u32, u16, bool, bool) {
    // SAFETY: 调用方保证 pwfx 非空且指向有效 WAVEFORMATEX。
    let wfx = unsafe { *pwfx };
    let rate = wfx.nSamplesPerSec;
    let channels = wfx.nChannels as u32;
    let bits = wfx.wBitsPerSample;
    if wfx.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
        // SAFETY: EXTENSIBLE 时实际是 WAVEFORMATEXTENSIBLE，SubFormat 在尾部。
        let ext = pwfx as *const WAVEFORMATEXTENSIBLE;
        let sub = unsafe { (*ext).SubFormat };
        // KSDATAFORMAT_SUBTYPE_* 的 data1：1=PCM、3=IEEE float；data2=0、data3=0x0010。
        let tail_ok = sub.data2 == 0 && sub.data3 == 0x0010;
        (
            rate,
            channels,
            bits,
            tail_ok && sub.data1 == 3,
            tail_ok && sub.data1 == 1,
        )
    } else {
        (
            rate,
            channels,
            bits,
            false,
            wfx.wFormatTag == WAVE_FORMAT_PCM,
        )
    }
}

/// 主循环：把 PCM 推满 WASAPI 渲染缓冲；同时响应暂停/seek/音量。
#[allow(clippy::too_many_arguments)]
fn feed_loop(
    shared: &Shared,
    client: &IAudioClient,
    render: &IAudioRenderClient,
    volume: Option<&ISimpleAudioVolume>,
    source: &mut dyn PcmSource,
    buffer_frames: u32,
    rate: u32,
    channels: u32,
    bits: u16,
    is_float: bool,
    is_pcm: bool,
) {
    let block = (channels as usize) * 2; // 源帧字节数（s16 交错）
    let mut pending: Vec<u8> = Vec::new();
    let mut submitted_frames: u64 = 0;
    let mut eof = false;
    let mut last_paused = false;
    let mut last_vol = f32::NAN;

    while !shared.stop.load(Ordering::Relaxed) {
        // 音量（0.0–1.0）。
        let v = f32::from_bits(shared.volume.load(Ordering::Relaxed));
        if v != last_vol {
            if let Some(vol) = volume {
                unsafe { vol.SetMasterVolume(v, std::ptr::null()).ok() };
            }
            last_vol = v;
        }

        // seek。
        if let Some(ms) = shared.seek_req.lock().ok().and_then(|mut s| s.take()) {
            unsafe { client.Stop().ok() };
            unsafe { client.Reset().ok() };
            let _ = source.seek_ms(ms);
            pending.clear();
            eof = false;
            submitted_frames = ms * rate as u64 / 1000;
            shared.pos_ms.store(ms, Ordering::Relaxed);
            if !shared.paused.load(Ordering::Relaxed) {
                unsafe { client.Start().ok() };
            }
            last_paused = shared.paused.load(Ordering::Relaxed);
        }

        // 暂停。
        if shared.paused.load(Ordering::Relaxed) {
            if !last_paused {
                unsafe { client.Stop().ok() };
                last_paused = true;
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        } else if last_paused {
            unsafe { client.Start().ok() };
            last_paused = false;
        }

        let padding = match unsafe { client.GetCurrentPadding() } {
            Ok(p) => p,
            Err(_) => break,
        };
        let avail = buffer_frames.saturating_sub(padding);
        if avail == 0 {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }

        // 备够 avail 帧（不够就继续向解码源要）。
        let need = avail as usize * block;
        while pending.len() < need && !eof {
            match source.next_chunk() {
                Some((mut bytes, _ts)) => pending.append(&mut bytes),
                None => eof = true,
            }
        }
        let can = pending.len().min(need);
        let frames = (can / block) as u32;

        let ptr = match unsafe { render.GetBuffer(avail) } {
            Ok(p) => p,
            Err(_) => break,
        };
        unsafe { write_chunk(ptr, &pending[..can], bits, is_float, is_pcm) };
        if frames < avail {
            // 不够的帧写静音（0），否则会放出上一轮的残响。设备帧宽 = 声道数 × 每样本字节。
            let dev_block = channels as usize * (bits as usize / 8);
            unsafe {
                std::ptr::write_bytes(
                    ptr.add(frames as usize * dev_block),
                    0,
                    (avail - frames) as usize * dev_block,
                )
            };
        }
        unsafe { render.ReleaseBuffer(avail, 0).ok() };
        pending.drain(..can);
        submitted_frames += avail as u64;

        // 已播 = 已提交 - 还在缓冲里的。
        let pad2 = unsafe { client.GetCurrentPadding() }.unwrap_or(0);
        let played = submitted_frames.saturating_sub(pad2 as u64);
        shared
            .pos_ms
            .store(played * 1000 / rate.max(1) as u64, Ordering::Relaxed);

        if eof && pending.is_empty() && pad2 == 0 {
            shared.ended.store(true, Ordering::Relaxed);
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

/// 把 s16le 交错源写进设备缓冲（支持 float32 / pcm16 / pcm32）。
unsafe fn write_chunk(dst: *mut u8, src: &[u8], bits: u16, is_float: bool, is_pcm: bool) {
    let samples = src.len() / 2;
    if is_float && bits == 32 {
        // SAFETY: dst 是调用方按协商格式（f32）分配的设备缓冲，容量恰为 samples 个 f32；
        // samples = src.len()/2 与 s16le 帧数一致，故这里构造长度正确的 &mut [f32]。
        let out = unsafe { std::slice::from_raw_parts_mut(dst as *mut f32, samples) };
        for (i, ch) in src.chunks_exact(2).enumerate() {
            let s = i16::from_le_bytes([ch[0], ch[1]]);
            out[i] = s as f32 / 32768.0;
        }
    } else if is_pcm && bits == 16 {
        unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
    } else if is_pcm && bits == 32 {
        // SAFETY: 同上，dst 按 pcm32 格式分配，容量为 samples 个 i32，与 src 帧数一致。
        let out = unsafe { std::slice::from_raw_parts_mut(dst as *mut i32, samples) };
        for (i, ch) in src.chunks_exact(2).enumerate() {
            let s = i16::from_le_bytes([ch[0], ch[1]]);
            out[i] = (s as i32) << 16;
        }
    } else {
        // 走到了说明格式判定有漏：写静音，至少不炸。
        unsafe { std::ptr::write_bytes(dst, 0, src.len()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 无限 440 Hz 正弦，用来验证 WASAPI 链路真的在往前播。
    struct Sine {
        rate: u32,
        channels: u16,
        frames: u64,
    }

    impl PcmSource for Sine {
        fn next_chunk(&mut self) -> Option<(Vec<u8>, u64)> {
            let ch = self.channels.max(1) as usize;
            let frames = (self.rate as usize / 20).max(1);
            let mut buf = Vec::with_capacity(frames * ch * 2);
            for f in 0..frames {
                let n = self.frames + f as u64;
                let t = n as f32 / self.rate as f32;
                let s = ((t * 440.0 * std::f32::consts::TAU).sin() * 0.2 * 32767.0) as i16;
                for _ in 0..ch {
                    buf.extend_from_slice(&s.to_le_bytes());
                }
            }
            self.frames += frames as u64;
            Some((buf, self.frames * 1000 / self.rate.max(1) as u64))
        }

        fn seek_ms(&mut self, ms: u64) -> bool {
            self.frames = ms * self.rate as u64 / 1000;
            true
        }

        fn duration_ms(&self) -> u64 {
            600_000
        }
    }

    /// 真机用例（`cargo test -p qlr-platform -- --ignored wasapi_plays_sine`）：
    /// 打开默认输出设备播 600ms 正弦，断言播放位置前进。
    #[test]
    #[ignore = "需要真实音频输出设备（WASAPI 默认渲染端点）"]
    fn wasapi_plays_sine() {
        let out = match AudioOut::spawn(Box::new(|rate, ch| {
            Some(Box::new(Sine {
                rate,
                channels: ch.max(1),
                frames: 0,
            }) as Box<dyn PcmSource>)
        })) {
            Some(o) => o,
            None => {
                eprintln!("无可用音频设备/格式不支持，跳过");
                return;
            }
        };
        eprintln!("设备 {}Hz/{}ch", out.sample_rate(), out.channels());
        std::thread::sleep(Duration::from_millis(600));
        let pos = out.position_ms();
        eprintln!("播放 600ms 后 position={pos}ms ended={}", out.ended());
        assert!(pos > 100 || out.ended(), "播放位置应前进，实际 {pos}ms");
    }
}
