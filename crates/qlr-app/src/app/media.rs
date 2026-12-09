//! 音频与视频播放：MCI 播放、Media Foundation 取帧、进度条、播放 / 暂停 / 跳转。

use super::*;

/// 把 `qlr_render::media::AudioStream` 适配成 platform 的 [`qlr_platform::audio_out::PcmSource`]
/// （1.16.0）。
///
/// 解码源由音频线程通过工厂闭包在这里 `open`，所以 `AudioStream` 的 COM 对象始终只属于
/// 音频线程——直接跨线程传 `IMFSourceReader` 会 `RPC_E_WRONG_THREAD`。
struct PcmAdapter {
    inner: qlr_render::media::AudioStream,
}

impl qlr_platform::audio_out::PcmSource for PcmAdapter {
    fn next_chunk(&mut self) -> Option<(Vec<u8>, u64)> {
        self.inner.next_chunk().map(|c| (c.pcm, c.ts_ms))
    }

    fn seek_ms(&mut self, ms: u64) -> bool {
        self.inner.seek(ms)
    }

    fn duration_ms(&self) -> u64 {
        self.inner.duration_ms()
    }
}

/// 给当前视频开一路声音（1.16.0）。无设备 / 无音轨 / 缺解码器都返回 `None`（静音播放）。
fn start_video_audio(path: &Path) -> Option<qlr_platform::audio_out::AudioOut> {
    let p = path.to_path_buf();
    let factory: qlr_platform::audio_out::SourceFactory = Box::new(move |rate, ch| {
        qlr_render::media::AudioStream::open(&p, rate, ch).map(|s| {
            Box::new(PcmAdapter { inner: s }) as Box<dyn qlr_platform::audio_out::PcmSource>
        })
    });
    match qlr_platform::audio_out::AudioOut::spawn(factory) {
        Some(audio) => {
            audio.set_volume(volume_level());
            log_info!(
                SCOPE,
                "AUDIO_OUT 打开 设备=默认 {}Hz/{}ch/16bit 时长={}ms",
                audio.sample_rate(),
                audio.channels(),
                audio.duration_ms()
            );
            Some(audio)
        }
        None => {
            log_info!(
                SCOPE,
                "AUDIO_OUT 不可用（无设备/无音轨/格式不支持），视频静音播放"
            );
            None
        }
    }
}

/// 打开音频并**自动播放**（1.7.9）。
///
/// 打不开就打不开：只在顶栏给一句提示，卡片（时长/格式）照常显示，用户至少知道文件是什么。
/// 自动播放是有意的——预览工具"点到一个声音文件就该出声"（原版 QuickLook 也是这个行为）；
/// 想静音按 P 暂停，收起窗口自动停（[`stop_audio`]）。
pub(crate) fn start_audio(path: &Path) {
    stop_audio();
    let hwnd = preview_raw();
    let Some(player) = qlr_platform::audio::AudioPlayer::open(path) else {
        log_warn!(
            SCOPE,
            "AUDIO 打不开（缺解码器或不支持的容器）：{}",
            path.display()
        );
        if let Some(hwnd) = hwnd {
            show_toast(hwnd, "这个音频打不开（缺解码器）");
        }
        return;
    };
    let duration = player.duration_ms();
    // 应用全局音量（1.16.0）：MCI 每次 open 都会把音量恢复到设备默认，跨文件要重新设一次。
    let _ = player.set_volume(volume_level());
    let played = player.play();
    log_info!(
        SCOPE,
        "AUDIO 打开 {} · 时长 {}ms · 播放={}",
        path.display(),
        duration,
        played
    );
    with_state(|s| {
        s.audio = Some(player);
        s.audio_ticking = played;
    });
    match hwnd {
        Some(hwnd) if played => {
            window::start_timer(hwnd, TIMER_AUDIO, AUDIO_TICK_MS);
            paint_audio_now(hwnd);
        }
        Some(hwnd) => show_toast(hwnd, "这个音频播不了（缺解码器）"),
        None => {}
    }
}

/// 停声并释放 MCI 设备（收起窗口 / 换文件 / 退出都走这里）。
///
/// 必须真的 drop `AudioPlayer`：它的 `Drop` 会 `MCI_CLOSE`。不关的话设备被占住，
/// 再预览同一个文件会拿到同一个 alias，表现成"第二次预览没声音"。
pub(crate) fn stop_audio() {
    let (had, ticking, hwnd) =
        with_state(|s| (s.audio.take().is_some(), s.audio_ticking, s.preview.raw())).unwrap_or((
            false,
            false,
            HWND::default(),
        ));
    with_state(|s| s.audio_ticking = false);
    if ticking && !hwnd.0.is_null() {
        window::stop_timer(hwnd, TIMER_AUDIO);
    }
    if had {
        log_debug!(SCOPE, "AUDIO 停止并释放设备");
    }
}

/// 当前音频进度：`(已播 ms, 总 ms)`。没有音频预览时 `None`。
pub(crate) fn audio_progress() -> Option<(u64, u64)> {
    with_state(|s| s.audio.as_ref().map(|p| (p.position_ms(), p.duration_ms()))).flatten()
}

/// 播放 / 暂停（P 键）。返回是否真的切了（没有音频预览时 `false`）。
///
/// 用 `audio_ticking`（刷新计时器是否开着）当"正在播"的判据：计时器只在播放时开，
/// 暂停就杀掉——比每帧去问 MCI 状态便宜，也不会因为 `status` 报错而误判。
pub(crate) fn audio_toggle() -> bool {
    let Some(playing_now) = with_state(|s| s.audio.as_ref().map(|_| s.audio_ticking)).flatten()
    else {
        return false;
    };
    let ok = with_state(|s| {
        s.audio
            .as_ref()
            .map(|p| if playing_now { p.pause() } else { p.resume() })
    })
    .flatten()
    .unwrap_or(false);
    if !ok {
        return false;
    }
    let playing = !playing_now;
    with_state(|s| s.audio_ticking = playing);
    if let Some(hwnd) = preview_raw() {
        if playing {
            window::start_timer(hwnd, TIMER_AUDIO, AUDIO_TICK_MS);
        } else {
            window::stop_timer(hwnd, TIMER_AUDIO);
        }
        show_toast(hwnd, if playing { "播放" } else { "暂停" });
        paint_audio_now(hwnd);
    }
    log_info!(SCOPE, "AUDIO {}", if playing { "继续播放" } else { "暂停" });
    true
}

/// 快进 / 快退 `delta_ms`（左右键、滚轮）。到两头就夹住，不报错。
pub(crate) fn audio_seek(delta_ms: i64) -> bool {
    let Some((pos, dur)) = audio_progress() else {
        return false;
    };
    let target = (pos as i64 + delta_ms).clamp(0, dur.max(1) as i64) as u64;
    let ok = with_state(|s| s.audio.as_ref().map(|p| p.seek(target)))
        .flatten()
        .unwrap_or(false);
    if ok {
        log_info!(SCOPE, "AUDIO 定位 {}ms / {}ms", target, dur);
        if let Some(hwnd) = preview_raw() {
            paint_audio_now(hwnd);
        }
    }
    ok
}

/// 立刻重画进度条那一条（只刷这一块，不整窗重画——音频每 250ms 刷一次，整窗重画太贵）。
pub(crate) fn paint_audio_now(hwnd: HWND) {
    let Some((pos, dur)) = playback_progress() else {
        return;
    };
    let playing = playback_playing();
    let content = window::chrome_rects(window::client_rect(hwnd)).content;
    window::paint_audio_bar(hwnd, content, pos, dur, playing);
}

/// 打开视频并开始逐帧播放（1.7.9）。
///
/// 打不开就只给一句提示（和音频一致）：卡片/首帧照旧显示，用户至少知道文件是什么。
pub(crate) fn start_video(path: &Path) {
    stop_video();
    let hwnd = preview_raw();
    let Some(mut stream) = qlr_render::media::FrameStream::open(path) else {
        log_warn!(
            SCOPE,
            "VIDEO 打不开（缺解码器或不支持的容器）：{}",
            path.display()
        );
        if let Some(hwnd) = hwnd {
            show_toast(hwnd, "这个视频打不开（缺解码器）");
        }
        return;
    };
    let duration = stream.duration_ms();
    let Some(first) = stream.next_frame() else {
        if let Some(hwnd) = hwnd {
            show_toast(hwnd, "这个视频解不出画面");
        }
        return;
    };
    // 提前解好第二帧：tick 里只判"时间戳到点没有"，解码不在 tick 里做（1.16.0 帧调度）。
    let next = stream.next_frame();
    let audio = start_video_audio(path);
    log_info!(
        SCOPE,
        "VIDEO 播放 {} · {}x{} · 时长 {}ms",
        path.display(),
        first.width,
        first.height,
        duration
    );
    with_state(|s| {
        s.video = Some(VideoPlay {
            stream,
            last: Some(Arc::new(first)),
            next,
            anchor_pos_ms: 0,
            anchor_at: std::time::Instant::now(),
            playing: true,
            duration_ms: duration,
            audio,
        });
    });
    if let Some(hwnd) = hwnd {
        video_paint(hwnd);
        window::start_timer(hwnd, TIMER_VIDEO, VIDEO_TICK_MS);
    }
}

/// 停视频并放掉解码器（收起窗口 / 换文件 / 退出都走这里）。
pub(crate) fn stop_video() {
    // 先把 `VideoPlay`（含音频线程句柄）从状态里取出来，**放锁后**再 drop：
    // `AudioOut::drop` 会 join 音频线程（可能等一个 4–10 ms 的循环），不能占着 state 锁做。
    let taken = with_state(|s| s.video.take()).flatten();
    let had = taken.is_some();
    drop(taken);
    if had {
        if let Some(hwnd) = preview_raw() {
            window::stop_timer(hwnd, TIMER_VIDEO);
        }
        log_debug!(SCOPE, "VIDEO 停止并释放解码器");
    }
}

/// 画面播放到哪一毫秒了（暂停时就是暂停的那个点）。
pub(crate) fn video_position_ms() -> Option<u64> {
    with_state(|s| {
        s.video.as_ref().map(|v| {
            let dur = v.duration_ms;
            let clamp = |p: u64| if dur > 0 { p.min(dur) } else { p };
            // 有声音时以**音频时钟**为准：画面跟着声卡实际播出的位置走，音画才不会各走各的。
            // 暂停时 `position_ms()` 是冻结值；音频先播完就停在末尾。
            if let Some(a) = &v.audio {
                if a.ended() {
                    return dur;
                }
                return clamp(a.position_ms());
            }
            if v.playing {
                let elapsed = v.anchor_at.elapsed().as_millis() as u64;
                clamp(v.anchor_pos_ms.saturating_add(elapsed))
            } else {
                v.anchor_pos_ms
            }
        })
    })
    .flatten()
}

/// 把当前这一帧贴到内容区（等比居中）。
///
/// **锁内只取一份 `Arc`，贴图在锁外做**（结构评审 §5.1-S5 / §7-1）：
/// `paint_bitmap_fit_window` 只做 GDI、不会回调进 state，所以以前为了省一次拷贝
/// 直接在锁里贴——但那一帧 720p 是 3.6 MB，`StretchDIBits` 搬它的这 1–3 ms 里
/// 热键线程、渲染 worker、`--hide` 全都在等这把锁（播放时每秒几十次）。
/// 现在 `last` 是 `Arc<RawFrame>`，锁内克隆只加一次引用计数，锁外贴完就放手。
pub(crate) fn video_paint(hwnd: HWND) {
    let content = window::chrome_rects(window::client_rect(hwnd)).content;
    // 锁内只取一份 `Arc` + 时长/播放状态，贴图在锁外做（结构评审 §5.1-S5）。
    let Some((frame, dur, playing)) = with_state(|s| {
        s.video
            .as_ref()
            .and_then(|v| v.last.clone().map(|f| (f, v.duration_ms, v.playing)))
    })
    .flatten() else {
        return;
    };
    let pos = video_position_ms().unwrap_or(0);
    // 背景 + 帧 + 进度条一次性画进离屏缓冲、一次上屏（1.16.0，消频闪）。
    window::paint_video_frame(
        hwnd,
        content,
        frame.width,
        frame.height,
        &frame.bgra,
        pos,
        dur,
        playing,
    );
}

/// 取帧定时器：追上"此刻应该显示的那一帧"，落后就跳帧（宁可丢帧也不放慢）。
pub(crate) fn video_tick(hwnd: HWND) {
    let Some(target) = video_position_ms() else {
        window::stop_timer(hwnd, TIMER_VIDEO);
        return;
    };
    let mut ended = false;
    let mut painted = false;
    let _ = with_state(|s| {
        let Some(v) = s.video.as_mut() else {
            return;
        };
        if !v.playing {
            return;
        }
        // 按帧时间戳上屏：下一帧到点就贴并继续，没到就什么都不画（1.16.0）。
        loop {
            if v.next.is_none() {
                match v.stream.next_frame() {
                    Some(f) => v.next = Some(f),
                    None => {
                        ended = true;
                        break;
                    }
                }
            }
            // 到了末尾（target 已夹到时长）就把剩余帧放完：最后一帧的时间戳可能略大于
            // 时长（例如 3033 > 3000），只按 `ts <= target` 判会永远"没到点"，卡在
            // 3000/3000 不结束（2026-12-09 实测：日志停在 pos=3000 playing=true）。
            let at_end = target >= v.duration_ms;
            let due = v
                .next
                .as_ref()
                .map(|f| at_end || f.ts_ms <= target)
                .unwrap_or(false);
            if !due {
                break;
            }
            let frame = v.next.take().expect("next 刚判断过非空（上方分支填充）");
            v.last = Some(Arc::new(frame));
            painted = true;
        }
    });
    if ended {
        let dur = with_state(|s| s.video.as_ref().map(|v| v.duration_ms))
            .flatten()
            .unwrap_or(0);
        with_state(|s| {
            if let Some(v) = s.video.as_mut() {
                v.playing = false;
                // 停在末尾：进度条显示满格，再按 P 就从头重放（`video_toggle` 里判断）。
                v.anchor_pos_ms = dur;
                // 声音也停住：视频流先结束、音频还有尾巴时不能继续响。
                if let Some(a) = &v.audio {
                    a.set_paused(true);
                }
            }
        });
        window::stop_timer(hwnd, TIMER_VIDEO);
        // 结束后也要重画一帧：进度条切到"已暂停/满格"，不能只留最后一帧。
        video_paint(hwnd);
        show_toast(hwnd, "播放结束");
        log_debug!(SCOPE, "VIDEO 播放结束（{}ms）", dur);
        return;
    }
    if painted {
        video_paint(hwnd);
    }
}

/// 视频播放 / 暂停（P 键）。停在末尾时再按 = 从头重放。
pub(crate) fn video_toggle() -> bool {
    let hwnd = preview_raw();
    let Some(now_playing) = with_state(|s| s.video.as_ref().map(|v| v.playing)).flatten() else {
        return false;
    };
    let pos = video_position_ms().unwrap_or(0);
    let ok = with_state(|s| {
        let Some(v) = s.video.as_mut() else {
            return false;
        };
        if !now_playing && v.duration_ms > 0 && pos + 200 >= v.duration_ms {
            // 已经到末尾了：再按 P 就是"重放"。
            let _ = v.stream.seek(0);
            v.last = v.stream.next_frame().map(Arc::new);
            v.next = v.stream.next_frame();
            v.anchor_pos_ms = 0;
            if let Some(a) = &v.audio {
                a.seek_ms(0);
                a.set_paused(false);
            }
        } else {
            v.anchor_pos_ms = pos;
            // 音频跟着一起暂停/继续（`now_playing`=真 = 现在要暂停）。
            if let Some(a) = &v.audio {
                a.set_paused(now_playing);
            }
        }
        v.anchor_at = std::time::Instant::now();
        v.playing = !now_playing;
        true
    })
    .unwrap_or(false);
    if !ok {
        return false;
    }
    if let Some(hwnd) = hwnd {
        if now_playing {
            window::stop_timer(hwnd, TIMER_VIDEO);
        } else {
            window::start_timer(hwnd, TIMER_VIDEO, VIDEO_TICK_MS);
        }
        // 暂停/继续都要重画一帧：进度条上"播放中/已暂停"要跟着变。
        video_paint(hwnd);
        show_toast(hwnd, if now_playing { "暂停" } else { "播放" });
    }
    log_info!(
        SCOPE,
        "VIDEO {}",
        if now_playing {
            "暂停"
        } else {
            "继续播放"
        }
    );
    true
}

/// 视频快进 / 快退 `delta_ms`（左右键、滚轮）。到两头就夹住。
pub(crate) fn video_seek(delta_ms: i64) -> bool {
    let base = video_position_ms();
    let (Some(base), Some(dur)) = (
        base,
        with_state(|s| s.video.as_ref().map(|v| v.duration_ms)).flatten(),
    ) else {
        return false;
    };
    let target = (base as i64 + delta_ms).clamp(0, dur.max(1) as i64) as u64;
    let ok = with_state(|s| {
        let Some(v) = s.video.as_mut() else {
            return false;
        };
        if !v.stream.seek(target) {
            return false;
        }
        // 跳完立刻解一帧：不然画面还停在原处，看起来像"没生效"。
        v.last = v.stream.next_frame().map(Arc::new);
        v.next = v.stream.next_frame();
        v.anchor_pos_ms = target;
        // 声音同步跳。
        if let Some(a) = &v.audio {
            a.seek_ms(target);
        }
        v.anchor_at = std::time::Instant::now();
        true
    })
    .unwrap_or(false);
    if ok {
        log_info!(SCOPE, "VIDEO 定位 {}ms / {}ms", target, dur);
        if let Some(hwnd) = preview_raw() {
            video_paint(hwnd);
        }
    }
    ok
}

/// 当前有没有"会动"的预览（音频或视频）：滚轮/左右键的语义就跟着它变。
///
/// 注意判据是"有没有这种东西"，不是"正在不在播"——暂停中的视频也归它管，
/// 否则暂停时滚轮会掉进下面的缩放/翻页分支。
pub(crate) fn playback_active() -> bool {
    with_state(|s| s.visible && (s.audio.is_some() || s.video.is_some())).unwrap_or(false)
}

/// 播放/暂停（P 键），音频与视频共用。
pub(crate) fn playback_toggle() -> bool {
    if with_state(|s| s.audio.is_some()).unwrap_or(false) {
        audio_toggle()
    } else {
        video_toggle()
    }
}

/// 快进/快退步长（毫秒）：读设置 `video_seek_step_sec`，缺省 3 秒（1.15.9）。
pub(crate) fn seek_step_ms() -> i64 {
    with_state(|s| s.config.video_seek_step_sec as i64 * 1000).unwrap_or(3_000)
}

/// 音量调整步长（0.0–1.0）：读设置 `volume_step_percent`，缺省 5%（1.15.9）。
pub(crate) fn volume_step() -> f32 {
    with_state(|s| s.config.volume_step_percent as f32 / 100.0).unwrap_or(0.05)
}

/// 快进/快退（左右键、滚轮），音频与视频共用。
pub(crate) fn playback_seek(delta_ms: i64) -> bool {
    if with_state(|s| s.audio.is_some()).unwrap_or(false) {
        audio_seek(delta_ms)
    } else {
        video_seek(delta_ms)
    }
}

/// 当前全局音量（0.0–1.0）。
pub(crate) fn volume_level() -> f32 {
    with_state(|s| s.volume).unwrap_or(1.0)
}

/// 调整音量（上下方向键，1.16.0）。`delta` 为正=增大。返回是否真的调了。
///
/// 音量是**全局记忆**的：换文件、换音频/视频都沿用；调整后立刻应用到当前播放器并刷新进度条。
pub(crate) fn playback_volume(delta: f32) -> bool {
    if !playback_active() {
        return false;
    }
    let v = with_state(|s| {
        let next = (s.volume + delta).clamp(0.0, 1.0);
        s.volume = next;
        next
    })
    .unwrap_or(1.0);
    let is_video = with_state(|s| s.video.is_some()).unwrap_or(false);
    let mut applied = false;
    with_state(|s| {
        if let Some(a) = &s.audio {
            applied = a.set_volume(v);
        }
        if let Some(vp) = &s.video
            && let Some(a) = &vp.audio
        {
            a.set_volume(v);
            applied = true;
        }
    });
    if let Some(hwnd) = preview_raw() {
        // 视频的进度条是和画面一起画的，单独刷那一块会把画面盖掉，所以整帧重画。
        if is_video {
            video_paint(hwnd);
        } else {
            paint_audio_now(hwnd);
        }
        // MCI 的 waveaudio 设备可能根本不支持 `setaudio volume`（返回 false）：
        // 这种只提示"不支持"，别让用户以为按了没反应。
        if !applied && !is_video {
            show_toast(hwnd, "这个音频设备不支持调音量");
        } else {
            show_toast(hwnd, format!("音量 {}%", (v * 100.0).round() as u32));
        }
    }
    log_info!(SCOPE, "VOLUME {}%", (v * 100.0).round() as u32);
    true
}

/// 进度条要显示的 `(已播 ms, 总 ms)`：音频优先，其次视频。
pub(crate) fn playback_progress() -> Option<(u64, u64)> {
    if let Some(p) = audio_progress() {
        return Some(p);
    }
    let pos = video_position_ms()?;
    let dur = with_state(|s| s.video.as_ref().map(|v| v.duration_ms)).flatten()?;
    Some((pos, dur))
}

/// 进度条上该显示"播放中"还是"已暂停"。
pub(crate) fn playback_playing() -> bool {
    if with_state(|s| s.audio.is_some()).unwrap_or(false) {
        return with_state(|s| s.audio_ticking).unwrap_or(false);
    }
    with_state(|s| s.video.as_ref().map(|v| v.playing))
        .flatten()
        .unwrap_or(false)
}
