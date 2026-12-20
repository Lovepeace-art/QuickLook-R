//! 音频与视频播放：MCI 播放、libmpv 视频解码/音频、进度条、播放 / 暂停 / 跳转。

use super::*;
use std::sync::atomic::Ordering;

/// MF 帧流（1.15.9 起已停用，视频只走 libmpv）。
///
/// 保留最小接口只为 `VideoPlay.feed` 字段编译；`start_video` 不再构造它，
/// 运行期 `s.video` 永远是 `None`，所以这里的方法不会被执行。
pub(crate) struct VideoFeed;

impl VideoFeed {
    fn duration_ms(&self) -> u64 {
        0
    }
    fn ended(&self) -> bool {
        true
    }
    fn ended_and_empty(&self) -> bool {
        true
    }
    fn take_until(
        &self,
        _target_ms: u64,
        _flush_all: bool,
    ) -> Option<Arc<qlr_render::media::RawFrame>> {
        None
    }
    fn request_seek(&self, _position_ms: u64) {}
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
    // 应用全局音量（1.15.9）：MCI 每次 open 都会把音量恢复到设备默认，跨文件要重新设一次。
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
    sync_media_keys();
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
    sync_media_keys();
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

/// 音频跳到绝对时间 `target_ms`（点进度条轨道，1.15.18）。
///
/// 视频自 1.15.9 起就能"点哪跳哪"，音频当时只有空格/左右键/滚轮——用户反馈两边操作
/// 逻辑不一致。这里补上同一条路径：暂停中也能定位（定位后不自动续播，和视频一致）。
pub(crate) fn audio_seek_to(target_ms: u64) -> bool {
    let Some((_, dur)) = audio_progress() else {
        return false;
    };
    let target = target_ms.min(dur.max(1));
    let ok = with_state(|s| s.audio.as_ref().map(|p| p.seek(target)))
        .flatten()
        .unwrap_or(false);
    if ok {
        log_info!(SCOPE, "AUDIO 定位 {target}ms / {dur}ms");
        if let Some(hwnd) = preview_raw() {
            paint_audio_now(hwnd);
        }
    }
    ok
}

/// 立刻重画进度条那一条（只刷这一块，不整窗重画——音频每 250ms 刷一次，整窗重画太贵）。
pub(crate) fn paint_audio_now(hwnd: HWND) {
    // 1.15.9：视频预览时绝不走音频条（52px 带文字），改画视频帧（14px 细条）。
    if with_state(|s| s.video.is_some() || s.mpv.is_some()).unwrap_or(false) {
        video_paint(hwnd);
        return;
    }
    let Some((pos, dur)) = playback_progress() else {
        return;
    };
    let playing = playback_playing();
    let content = content_rect(window::client_rect(hwnd));
    window::paint_audio_bar(hwnd, content, pos, dur, playing);
}

/// 打开视频并开始播放（1.15.9 起视频**只用 libmpv**；MF 路径已废弃，不再回退）。
pub(crate) struct MpvPlay {
    pub(crate) player: qlr_platform::mpv::MpvPlayer,
    pub(crate) surface: HWND,
    pub(crate) duration_ms: u64,
    pub(crate) last_rect: RECT,
    pub(crate) started: bool,
    /// 当前给子窗口设置的顶部裁剪像素（0=不裁）。只在变化时重设，避免每帧重建 HRGN。
    pub(crate) clip_top: i32,
}

// 子窗口句柄只在 UI 线程用；MpvPlayer 已声明 Send，这里仅为放进全局状态补一个 Send。
unsafe impl Send for MpvPlay {}

/// 尝试用 libmpv 起播；成功返回 true，失败（缺 dll/打不开）返回 false 交给 MF 路径。
fn start_video_mpv(path: &Path, hwnd: HWND) -> bool {
    if !qlr_platform::mpv::available() {
        log_info!(
            SCOPE,
            "VIDEO libmpv 不可用：{}",
            qlr_platform::mpv::unavailable_reason()
        );
        return false;
    }
    let content = content_rect(window::client_rect(hwnd));
    let pic = window::video_picture_area(content);
    if pic.right <= pic.left || pic.bottom <= pic.top {
        return false;
    }
    let Some(surface) = window::create_child_host(hwnd, pic) else {
        log_warn!(SCOPE, "VIDEO 建 mpv 画面子窗口失败");
        return false;
    };
    let player = match qlr_platform::mpv::MpvPlayer::open(surface.0 as isize, path) {
        Ok(p) => p,
        Err(e) => {
            log_warn!(SCOPE, "VIDEO mpv 打开失败，回退 MF：{e}");
            window::destroy(surface);
            return false;
        }
    };
    // 子窗口只负责显示：输入交给父窗口，双击/点进度条/滚轮仍走既有逻辑。
    window::set_child_input(surface, false);
    player.set_volume(with_state(|s| s.volume).unwrap_or(1.0));
    // 等第一帧（≤500ms），窗口显示时已有画面，不露黑帧。
    let deadline = Instant::now() + std::time::Duration::from_millis(500);
    while player.position_ms().is_none() && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    let duration = player.duration_ms().unwrap_or(0);
    with_state(|s| {
        s.mpv = Some(MpvPlay {
            player,
            surface,
            duration_ms: duration,
            last_rect: pic,
            started: false,
            clip_top: 0,
        });
    });
    // mpv 路径也要允许点击激活（1.15.9 只在 MF 分支设过，导致视频预览窗口无焦点）。
    window::set_activatable(hwnd, true);
    // 用户要求视频始终锁在最前端（2026-12-13）：预览窗默认 topmost=false，视频单独强制置顶。
    window::set_topmost(hwnd, true);
    window::start_timer(hwnd, TIMER_MPV, 50);
    log_info!(
        SCOPE,
        "VIDEO 播放(mpv) {} · 时长 {}ms · 子窗口 {:?}",
        path.display(),
        duration,
        surface
    );
    true
}

/// 让 mpv 子窗口跟父窗口内容区同步（改大小/滚轮缩放后调用；矩形没变就不动）。
pub(crate) fn sync_mpv_surface(hwnd: HWND) {
    // 顶栏自动隐藏时：子窗口**永远铺满整个客户区**，顶栏浮出时只用窗口区域裁掉顶部 30px，
    // 让父窗口把顶栏画在裁出来的那条上。这样视频不缩放、不产生左右黑边（用户实测反馈）。
    // 非自动隐藏：子窗口按顶栏之下的内容区摆放（常规布局）。
    let client = window::client_rect(hwnd);
    let auto = super::chrome::chrome_auto_hide();
    let content = if auto {
        client
    } else {
        window::chrome_rects(client).content
    };
    let pic = window::video_picture_area(content);
    let surface = with_state(|s| {
        s.mpv.as_mut().and_then(|m| {
            if m.last_rect.left != pic.left
                || m.last_rect.top != pic.top
                || m.last_rect.right != pic.right
                || m.last_rect.bottom != pic.bottom
            {
                m.last_rect = pic;
                Some(m.surface)
            } else {
                None
            }
        })
    })
    .flatten();
    if let Some(surface) = surface {
        window::move_child_host(surface, pic);
    }
    let clip_top = if auto && !super::chrome::chrome_compact() {
        window::chrome_height()
    } else {
        0
    };
    // `with_state` 返回 `Option<内层>`：先 flatten 掉“拿不到状态”，再把“没有 mpv”当 false。
    let changed = with_state(|s| s.mpv.as_ref().map(|m| m.clip_top != clip_top))
        .flatten()
        .unwrap_or(false);
    if changed {
        let surface = with_state(|s| {
            s.mpv.as_mut().map(|m| {
                m.clip_top = clip_top;
                m.surface
            })
        })
        .flatten();
        if let Some(surface) = surface {
            window::set_child_clip_top(surface, clip_top);
        }
    }
}

/// mpv 后端当前 `(已播 ms, 总 ms)`。
pub(crate) fn mpv_progress() -> Option<(u64, u64)> {
    with_state(|s| {
        s.mpv.as_ref().map(|m| {
            let ended = m.started && m.player.ended();
            let pos = m
                .player
                .position_ms()
                .unwrap_or(if ended { m.duration_ms } else { 0 });
            let pos = if m.duration_ms > 0 {
                pos.min(m.duration_ms)
            } else {
                pos
            };
            (pos, m.duration_ms)
        })
    })
    .flatten()
}

pub(crate) fn start_video(path: &Path) {
    stop_video();
    let Some(hwnd) = preview_raw() else {
        return;
    };
    if start_video_mpv(path, hwnd) {
        sync_media_keys();
        return;
    }
    // 用户明确要求：视频只用 libmpv，删掉 MF 回退。
    // MF（Media Foundation）在部分片源上表现为音画不同步、首帧慢、渲染失真、
    // 进度条点击跳转异常；这些不能再以"兜底"名义出现。缺 DLL 就明确报错。
    log_error!(
        SCOPE,
        "VIDEO 无法播放：libmpv 不可用且已禁用 MF 回退（{}）",
        path.display()
    );
    show_toast(hwnd, "视频需要 libmpv-2.dll，请用完整安装包");
    sync_media_keys();
}

/// 停视频并放掉解码器/音频设备（收起窗口 / 换文件 / 退出都走这里）。
pub(crate) fn stop_video() {
    // 先把播放状态从状态里取出来，**放锁后**再 drop（解码线程/音频线程/ mpv 都在 Drop 里收尾）。
    let (taken_video, taken_mpv) =
        with_state(|s| (s.video.take(), s.mpv.take())).unwrap_or((None, None));
    let had_video = taken_video.is_some();
    let mpv_surface = taken_mpv.as_ref().map(|m| m.surface);
    let had_mpv = taken_mpv.is_some();
    // 先显式 `stop`：mpv_terminate_destroy 是异步收尾，音频线程可能比窗口晚几十毫秒停，
    // 用户听到“预览关了还在响”。先停播再销毁，声音立刻断。
    if let Some(m) = taken_mpv.as_ref() {
        m.player.stop_playback();
    }
    drop(taken_video);
    drop(taken_mpv); // MpvPlayer::drop 先 terminate，再销毁子窗口
    if let Some(surface) = mpv_surface {
        window::destroy(surface);
    }
    if had_video || had_mpv {
        qlr_platform::video::end_high_res_timer();
        if let Some(hwnd) = preview_raw() {
            if had_video {
                stop_video_pacer();
            }
            if had_mpv {
                window::stop_timer(hwnd, TIMER_MPV);
            }
            window::set_activatable(hwnd, false);
            window::set_topmost(hwnd, with_state(|s| s.config.topmost).unwrap_or(false));
        }
        log_debug!(SCOPE, "VIDEO 停止并释放播放器");
    }
    sync_media_keys();
}

/// 画面播放到哪一毫秒了：mpv 直接问播放器；MF 有音轨跟音频时钟，无音轨按挂钟。
pub(crate) fn video_position_ms() -> Option<u64> {
    if let Some((pos, _)) = mpv_progress() {
        return Some(pos);
    }
    with_state(|s| {
        s.video.as_mut().map(|v| {
            // 用单调挂钟当播放时钟：WASAPI 报的位置是按音频缓冲块量化的（~10–20ms 一跳），
            // 直接拿它当帧时钟会让取帧忽有忽无、60fps 只显示成 ~52fps。这里挂钟平滑推进，
            // 只在和音频位置偏差超过 120ms 时校正一次锚点（防止长片累积漂移）。
            let mut p = if v.playing {
                v.anchor_pos_ms + v.anchor_at.elapsed().as_millis() as u64
            } else {
                v.anchor_pos_ms
            };
            if v.playing
                && let Some(a) = &v.audio
            {
                let ap = a.position_ms();
                if ap.abs_diff(p) > 120 {
                    v.anchor_pos_ms = ap;
                    v.anchor_at = Instant::now();
                    p = ap;
                }
            }
            if v.duration_ms > 0 {
                p.min(v.duration_ms)
            } else {
                p
            }
        })
    })
    .flatten()
}

/// 把当前这一帧贴到内容区（等比居中）。
///
/// 锁内只克隆一份 `Arc<Frame>`，贴图在锁外做（结构评审 §5.1-S5）。
pub(crate) fn video_paint(hwnd: HWND) {
    if with_state(|s| s.mpv.is_some()).unwrap_or(false) {
        sync_mpv_surface(hwnd);
        super::chrome::repaint(hwnd);
        return;
    }
    let content = content_rect(window::client_rect(hwnd));
    let Some((frame, dur, playing)) = with_state(|s| {
        s.video
            .as_ref()
            .and_then(|v| v.last.clone().map(|f| (f, v.duration_ms, v.playing)))
    })
    .flatten() else {
        return;
    };
    let pos = video_position_ms().unwrap_or(0);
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

/// 取帧定时器：从解码线程的队列里取"这一刻该显示的那一帧"贴上（丢帧不拖慢时间轴）。
pub(crate) fn video_tick(hwnd: HWND) {
    if with_state(|s| s.mpv.is_some()).unwrap_or(false) {
        let ended = with_state(|s| {
            s.mpv.as_mut().map(|m| {
                if !m.started && m.player.position_ms().is_some() {
                    m.started = true;
                }
                // 时长只在 mpv 真正读到文件头之后才可用：大文件/慢盘上 open 后立刻问
                // 可能是 0，随后再问就有了。此前只在 start_video 里问一次，
                // 结果 `duration_ms` 一直是 0 → 进度条点不动、seek 目标算成 0（m06972 的"点进度条后退失效"
                // 在部分文件上正是这个原因）。这里每 tick 补问一次，直到拿到为止。
                if m.duration_ms == 0 {
                    if let Some(d) = m.player.duration_ms() {
                        m.duration_ms = d;
                    }
                }
                m.started
                    && m.player.ended()
                    && m.player
                        .position_ms()
                        .map(|p| m.duration_ms == 0 || p + 300 >= m.duration_ms)
                        .unwrap_or(true)
            })
        })
        .flatten()
        .unwrap_or(false);
        sync_mpv_surface(hwnd);
        // mpv 自己渲染画面，父窗口每 50ms 只需要更新底部进度条；整窗 repaint 反而会拖慢 UI。
        if let Some((pos, dur)) = mpv_progress() {
            // 浮层通道可用时只更那一条纹理（不上传顶栏、不整窗重画）；不可用回退 GDI。
            if !super::video_strip::tick(hwnd, pos, dur) {
                window::paint_video_progress(hwnd, pos, dur);
            }
        }
        if ended {
            with_state(|s| {
                if let Some(m) = s.mpv.as_mut() {
                    m.player.set_pause(true);
                }
            });
            window::stop_timer(hwnd, TIMER_MPV);
            log_info!(SCOPE, "VIDEO 播放结束(mpv)");
            // 用户要求：预览完窗口要跟着结束（自动收起）。
            super::show::hide_preview();
        }
        return;
    }
    let Some((playing, dur)) =
        with_state(|s| s.video.as_ref().map(|v| (v.playing, v.duration_ms))).flatten()
    else {
        stop_video_pacer();
        return;
    };
    let target = video_position_ms().unwrap_or(0);
    let Some((painted, dur2, ended)) = with_state(|s| {
        let v = s.video.as_mut()?;
        let dur2 = if v.duration_ms == 0 {
            v.feed.duration_ms()
        } else {
            v.duration_ms
        };
        let at_end = dur2 > 0 && target >= dur2;
        let frame = if !v.playing {
            // 暂停中（通常是 seek 后补帧）：把下一帧拿出来贴上即可。
            v.feed.take_until(u64::MAX, false)
        } else if at_end && v.feed.ended() {
            v.feed.take_until(u64::MAX, true)
        } else {
            v.feed.take_until(target, false)
        };
        if let Some(f) = &frame {
            v.last = Some(f.clone());
        }
        let ended = v.playing && at_end && v.feed.ended_and_empty();
        Some((frame.is_some(), dur2, ended))
    })
    .flatten() else {
        stop_video_pacer();
        return;
    };
    if ended {
        with_state(|s| {
            if let Some(v) = s.video.as_mut() {
                v.playing = false;
                v.anchor_pos_ms = dur2;
                v.anchor_at = Instant::now();
                if let Some(a) = &v.audio {
                    a.set_paused(true);
                }
            }
        });
        stop_video_pacer();
        video_paint(hwnd);
        log_debug!(SCOPE, "VIDEO 播放结束（{}ms）", dur2.max(dur));
        // 用户要求：预览完窗口要跟着结束（自动收起）。
        super::show::hide_preview();
        return;
    }
    if painted {
        video_paint(hwnd);
        if !playing {
            stop_video_pacer();
        }
    }
}

static VIDEO_PACER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 启动/关闭视频取帧的 4ms 高精度定时器（投 `WM_TIMER(TIMER_VIDEO)`）。
fn start_video_pacer(hwnd: HWND) {
    stop_video_pacer();
    let id =
        qlr_platform::video::start_frame_pacer(hwnd.0 as isize, VIDEO_TICK_MS, TIMER_VIDEO as u32);
    VIDEO_PACER.store(id, Ordering::Relaxed);
}

fn stop_video_pacer() {
    let id = VIDEO_PACER.swap(0, Ordering::Relaxed);
    qlr_platform::video::stop_frame_pacer(id);
}

/// 视频播放 / 暂停（P 键）。停在末尾时再按 = 从头重放。
pub(crate) fn video_toggle() -> bool {
    let hwnd = preview_raw();
    if with_state(|s| s.mpv.is_some()).unwrap_or(false) {
        let Some((pos, dur, paused)) = with_state(|s| {
            s.mpv.as_ref().map(|m| {
                (
                    m.player.position_ms().unwrap_or(0),
                    m.duration_ms,
                    m.player.paused(),
                )
            })
        })
        .flatten() else {
            return false;
        };
        let now_playing = !paused;
        let ok = with_state(|s| {
            s.mpv
                .as_mut()
                .map(|m| {
                    if !now_playing && dur > 0 && pos + 200 >= dur {
                        m.player.seek_ms(0, true);
                        m.player.set_pause(false);
                        m.started = true;
                    } else {
                        m.player.set_pause(now_playing);
                    }
                    true
                })
                .unwrap_or(false)
        })
        .unwrap_or(false);
        if ok {
            if let Some(hwnd) = hwnd {
                video_paint(hwnd);
                show_toast(hwnd, if now_playing { "暂停" } else { "播放" });
            }
        }
        log_info!(
            SCOPE,
            "VIDEO(mpv) {}",
            if now_playing {
                "暂停"
            } else {
                "继续播放"
            }
        );
        return ok;
    }
    let Some(now_playing) = with_state(|s| s.video.as_ref().map(|v| v.playing)).flatten() else {
        return false;
    };
    let pos = video_position_ms().unwrap_or(0);
    let ok = with_state(|s| {
        let Some(v) = s.video.as_mut() else {
            return false;
        };
        if !now_playing && v.duration_ms > 0 && pos + 200 >= v.duration_ms {
            // 停在末尾时按 P = 从头重放。
            v.feed.request_seek(0);
            v.last = None;
            v.anchor_pos_ms = 0;
            v.anchor_at = Instant::now();
            if let Some(a) = &v.audio {
                a.seek_ms(0);
                a.set_paused(false);
            }
            v.playing = true;
        } else if now_playing {
            v.playing = false;
            v.anchor_pos_ms = pos;
            v.anchor_at = Instant::now();
            if let Some(a) = &v.audio {
                a.set_paused(true);
            }
        } else {
            v.playing = true;
            v.anchor_pos_ms = pos;
            v.anchor_at = Instant::now();
            if let Some(a) = &v.audio {
                a.set_paused(false);
            }
        }
        true
    })
    .unwrap_or(false);
    if !ok {
        return false;
    }
    if let Some(hwnd) = hwnd {
        if now_playing {
            stop_video_pacer();
        } else {
            start_video_pacer(hwnd);
        }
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

/// 视频跳到绝对时间 `target_ms`（点击进度条 / 相对 seek 共用核心，1.15.9）。
pub(crate) fn video_seek_to(target_ms: u64) -> bool {
    if let Some((_, dur)) = mpv_progress() {
        let target = target_ms.min(dur.max(1));
        let ok = with_state(|s| {
            s.mpv
                .as_mut()
                .map(|m| m.player.seek_ms(target as i64, true))
        })
        .flatten()
        .unwrap_or(false);
        if ok {
            log_info!(SCOPE, "VIDEO(mpv) 定位 {}ms / {}ms", target, dur);
            if let Some(hwnd) = preview_raw() {
                video_paint(hwnd);
            }
        }
        return ok;
    }
    let Some(dur) = with_state(|s| s.video.as_ref().map(|v| v.duration_ms)).flatten() else {
        return false;
    };
    let target = target_ms.min(dur.max(1));
    let mut was_playing = true;
    let ok = with_state(|s| {
        let Some(v) = s.video.as_mut() else {
            return false;
        };
        was_playing = v.playing;
        v.feed.request_seek(target);
        // 暂停中 seek 需要清掉旧帧，靠随后的 tick 补一帧。
        if !v.playing {
            v.last = None;
        }
        v.anchor_pos_ms = target;
        v.anchor_at = Instant::now();
        if let Some(a) = &v.audio {
            a.seek_ms(target);
        }
        true
    })
    .unwrap_or(false);
    if ok {
        log_info!(SCOPE, "VIDEO 定位 {}ms / {}ms", target, dur);
        if let Some(hwnd) = preview_raw() {
            if !was_playing {
                start_video_pacer(hwnd);
            }
            video_paint(hwnd);
        }
    }
    ok
}

/// 视频快进 / 快退 `delta_ms`（左右键、滚轮）。到两头就夹住。
pub(crate) fn video_seek(delta_ms: i64) -> bool {
    let Some(base) = video_position_ms() else {
        return false;
    };
    let target = (base as i64 + delta_ms).clamp(0, i64::MAX) as u64;
    video_seek_to(target)
}

/// 当前有没有"会动"的预览（音频或视频）：滚轮/左右键的语义就跟着它变。
///
/// 注意判据是"有没有这种东西"，不是"正在不在播"——暂停中的视频也归它管，
/// 否则暂停时滚轮会掉进下面的缩放/翻页分支。
pub(crate) fn playback_active() -> bool {
    with_state(|s| s.visible && (s.audio.is_some() || s.video.is_some() || s.mpv.is_some()))
        .unwrap_or(false)
}

/// 更新"播放控制键全局生效"开关（1.15.9）。
///
/// 预览窗 `WS_EX_NOACTIVATE` 永远拿不到键盘焦点，空格/方向键只能靠全局钩子旁听。
/// 钩子只在 `MEDIA_KEYS` 为真（即预览开着且确有音频/视频在播）时，才按"不依赖焦点"的宽松判据转发这些键——否则会把记事本/资源的空格、方向键抢走。
pub(crate) fn sync_media_keys() {
    let on =
        with_state(|s| s.visible && (s.audio.is_some() || s.video.is_some() || s.mpv.is_some()))
            .unwrap_or(false);
    qlr_platform::hotkey::set_media_keys(on);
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

/// 调整音量（上下方向键，1.15.9）。`delta` 为正=增大。返回是否真的调了。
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
    let is_video = with_state(|s| s.video.is_some() || s.mpv.is_some()).unwrap_or(false);
    let mut applied = false;
    with_state(|s| {
        if let Some(a) = &s.audio {
            applied = a.set_volume(v);
        }
        if let Some(vp) = &s.video {
            if let Some(a) = &vp.audio {
                a.set_volume(v);
            }
            applied = true;
        }
        if let Some(m) = &s.mpv {
            applied = m.player.set_volume(v);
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
    if let Some(p) = mpv_progress() {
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
    if with_state(|s| s.mpv.is_some()).unwrap_or(false) {
        return with_state(|s| {
            s.mpv
                .as_ref()
                .map(|m| !m.player.paused() && !(m.started && m.player.ended()))
        })
        .flatten()
        .unwrap_or(false);
    }
    with_state(|s| s.video.as_ref().map(|v| v.playing))
        .flatten()
        .unwrap_or(false)
}
