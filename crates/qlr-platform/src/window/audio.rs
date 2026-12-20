//! 音频播放条 —— 从 window.rs 纯搬家拆出（2026-11-04）。
//!
//! 每块只多一行 `use super::*;`，函数体一字未改。

use super::*;

/// 音频进度条（1.7.9）：贴在内容区底部的一条。
///
/// 高度 52：上行放"0:05 / 0:15 · 播放中"，下行放轨道。再矮就挤成一团，
/// 再高就明显吃掉卡片正文的位置。
pub fn audio_bar_h() -> i32 {
    dpi::px(52)
}

pub const AUDIO_BAR_BG_RGB: u32 = 0x00F7_F7F7;

pub const AUDIO_TRACK_RGB: u32 = 0x00DC_DCDC;

// COLORREF 是 0x00BBGGRR（低字节是红）——这两个不对称的常量要按这个顺序写。
pub const AUDIO_FILL_RGB: u32 = 0x00D9_904A; // = #4A90D9 的蓝

pub const AUDIO_TEXT_RGB: u32 = 0x0040_4040;

pub const AUDIO_HINT_RGB: u32 = 0x0090_9090;

/// 音频条左右留白（绘制与"点轨道定位"共用，保证点哪跳哪与看到的轨道一致）。
///
/// 1.15.18：以前这个 24 是绘制函数里的字面量，点击命中也拿不到——只能靠空格/左右键，
/// 用户反馈"音频的操作逻辑要和视频一样"（视频点进度条就能定位）。
pub const AUDIO_BAR_PAD: i32 = 24;

/// 音频进度条**轨道**那一块（点击命中用；绘制也走这里，两边不会错位）。
pub fn audio_track_rect(area: RECT) -> RECT {
    let bar = audio_bar_rect(area);
    let left = bar.left + AUDIO_BAR_PAD;
    let right = bar.right - AUDIO_BAR_PAD;
    if right <= left {
        return RECT {
            left: bar.left,
            top: bar.top,
            right: bar.left,
            bottom: bar.top,
        };
    }
    RECT {
        left,
        top: bar.top + 30,
        right,
        bottom: bar.top + 36,
    }
}

/// 音频进度条占的那一块（内容区底部一条；内容区比它矮时就占满整个内容区）。
pub fn audio_bar_rect(area: RECT) -> RECT {
    let height = (area.bottom - area.top).max(0);
    let h = audio_bar_h().min(height);
    RECT {
        left: area.left,
        top: area.bottom - h,
        right: area.right,
        bottom: area.bottom,
    }
}

/// 内容区里"画面"该占的那一块 = 内容区去掉底部进度条。
///
/// 视频每帧都往窗口上贴像素，不留出这条就会被盖住（1.7.9 实测：播放结束后进度条消失）。
/// 内容区比进度条还矮时保留 1 px，避免出现空矩形。
pub fn picture_area(area: RECT) -> RECT {
    let bar = audio_bar_rect(area);
    RECT {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: bar.top.max(area.top + 1),
    }
}

/// 视频底部进度条高度（1.15.9）：比音频条矮得多，只放一条细轨，尽量不打扰画面。
pub fn video_bar_h() -> i32 {
    dpi::px(12)
}

/// 视频进度条占的那一块（内容区底部一条）。
pub fn video_bar_rect(area: RECT) -> RECT {
    let height = (area.bottom - area.top).max(0);
    let h = video_bar_h().min(height);
    RECT {
        left: area.left,
        top: area.bottom - h,
        right: area.right,
        bottom: area.bottom,
    }
}

/// 视频画面该占的那一块 = 内容区去掉底部细进度条。
pub fn video_picture_area(area: RECT) -> RECT {
    let bar = video_bar_rect(area);
    RECT {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: bar.top.max(area.top + 1),
    }
}

/// 进度条左右留白（绘制与点击命中共用，保证点哪跳哪与看到的轨道一致）。
pub const VIDEO_BAR_PAD: i32 = 16;

/// 视频进度条轨道颜色（1.15.9）：暗灰，贴在黑底上尽量"无感"，不再像一条白线。
const VIDEO_TRACK_RGB: u32 = 0x0055_5555;

/// 毫秒 → `m:ss`（音频用；超过一小时给 `h:mm:ss`）。
fn fmt_time(ms: u64) -> String {
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// 画音频进度条（1.7.9）。直接画到窗口，供 `TIMER_AUDIO` 局部刷新（整窗不重画）。
pub fn paint_audio_bar(hwnd: HWND, area: RECT, pos_ms: u64, dur_ms: u64, playing: bool) {
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.0.is_null() {
            return;
        }
        paint_audio_bar_dc(hdc, area, pos_ms, dur_ms, playing);
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// 画到指定 DC（整窗重画时与正文共用内存 DC，避免两次上屏）。
#[allow(unused_unsafe)]
pub fn paint_audio_bar_dc(hdc: HDC, area: RECT, pos_ms: u64, dur_ms: u64, playing: bool) {
    unsafe {
        let bar = audio_bar_rect(area);
        if bar.right <= bar.left || bar.bottom <= bar.top {
            return;
        }
        fill_solid(hdc, bar, AUDIO_BAR_BG_RGB);
        // 顶边一条分隔线：让"进度条"和上面的卡片正文有明显分界。
        fill_solid(
            hdc,
            RECT {
                left: bar.left,
                top: bar.top,
                right: bar.right,
                bottom: bar.top + 1,
            },
            TOC_SEP_RGB,
        );
        let pad = AUDIO_BAR_PAD;
        let inner_left = bar.left + pad;
        let inner_right = bar.right - pad;
        if inner_right <= inner_left {
            return;
        }
        // 上行：时间与状态（左）+ 键位提示（右）。
        let text_top = bar.top + 5;
        let time = format!(
            "{} / {}  ·  {}",
            fmt_time(pos_ms),
            fmt_time(dur_ms),
            if playing { "播放中" } else { "已暂停" }
        );
        draw_line(
            hdc,
            RECT {
                left: inner_left,
                top: text_top,
                right: inner_right,
                bottom: text_top + 20,
            },
            &time,
            TextStyle::Normal,
            AUDIO_TEXT_RGB,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        draw_line(
            hdc,
            RECT {
                left: inner_left,
                top: text_top,
                right: inner_right,
                bottom: text_top + 20,
            },
            "P 播放/暂停 · ←/→ 快退/快进 · ↑/↓ 音量 · 滚轮 定位",
            TextStyle::LineNumber,
            AUDIO_HINT_RGB,
            DT_RIGHT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
        // 下行：轨道 + 已播部分（圆角不做，纯色块在浅色底上已经够看）。
        let track = RECT {
            left: inner_left,
            top: bar.top + 30,
            right: inner_right,
            bottom: bar.top + 36,
        };
        fill_solid(hdc, track, AUDIO_TRACK_RGB);
        let total = dur_ms.max(1) as f64;
        let ratio = (pos_ms as f64 / total).clamp(0.0, 1.0);
        let filled = track.left + ((track.right - track.left) as f64 * ratio).round() as i32;
        if filled > track.left {
            fill_solid(
                hdc,
                RECT {
                    left: track.left,
                    top: track.top,
                    right: filled.min(track.right),
                    bottom: track.bottom,
                },
                AUDIO_FILL_RGB,
            );
        }
        // 游标：6 px 宽的一小竖，位置超出轨道时夹在两端。
        let cursor = RECT {
            left: (filled - 3).clamp(track.left, (track.right - 6).max(track.left)),
            top: track.top - 2,
            right: (filled + 3).clamp(track.left + 6, track.right),
            bottom: track.bottom + 2,
        };
        if cursor.right > cursor.left {
            fill_solid(hdc, cursor, AUDIO_FILL_RGB);
        }
    }
}

/// 把视频底部进度条画成一张离屏 BGRA（宽 = 客户区宽，高 = `video_bar_h()`）。
///
/// 给视频的 GPU 浮层用：进度条每 ~50ms 就走一次，走 GDI 直接画窗口会和视频子窗口
/// 的呈现错开一帧（用户看到"进度条追着画面抖"），走浮层则和子窗口同一次合成上屏。
pub fn progress_to_bgra(hwnd: HWND, pos_ms: u64, dur_ms: u64) -> Option<(u32, u32, Vec<u8>)> {
    let rc = client_rect(hwnd);
    let w = (rc.right - rc.left).max(1);
    let h = video_bar_h().max(1);
    // 进度条在 `video_bar_rect(area)` 里按 area 的底部对齐；这里 area 就取整条高度，
    // 于是轨道恰好落在图片的 0..h，和 GDI 通道画的同一条。
    super::render_to_bgra(w, h, |hdc, area| {
        paint_progress_bar_dc(hdc, area, pos_ms, dur_ms)
    })
}

/// 视频底部进度条（1.15.9）：**只画轨道 + 已播 + 游标**，不画时间/键位提示文字。
///
/// 用户要求"下方只保留播放进度条即可"。纯音频预览仍用带文字的 [`paint_audio_bar_dc`]。
#[allow(unused_unsafe)]
pub fn paint_progress_bar_dc(hdc: HDC, area: RECT, pos_ms: u64, dur_ms: u64) {
    unsafe {
        let bar = video_bar_rect(area);
        if bar.right <= bar.left || bar.bottom <= bar.top {
            return;
        }
        // 视频条底色用黑（1.15.9）：和画面/黑边融为一体，撑满屏幕时不会在底部留一条白边。
        fill_solid(hdc, bar, VIDEO_BACKGROUND_RGB);
        let pad = VIDEO_BAR_PAD;
        let inner_left = bar.left + pad;
        let inner_right = bar.right - pad;
        if inner_right <= inner_left {
            return;
        }
        // 轨道贴底、3 px，尽量不占画面、不显眼（用户要求"进度条再低一点、无感"）。
        let th = 3;
        let track_top = (bar.bottom - th - 2).max(bar.top);
        let track = RECT {
            left: inner_left,
            top: track_top,
            right: inner_right,
            bottom: track_top + th,
        };
        fill_solid(hdc, track, VIDEO_TRACK_RGB);
        let total = dur_ms.max(1) as f64;
        let ratio = (pos_ms as f64 / total).clamp(0.0, 1.0);
        let filled = track.left + ((track.right - track.left) as f64 * ratio).round() as i32;
        if filled > track.left {
            fill_solid(
                hdc,
                RECT {
                    left: track.left,
                    top: track.top,
                    right: filled.min(track.right),
                    bottom: track.bottom,
                },
                AUDIO_FILL_RGB,
            );
        }
        let cursor = RECT {
            left: (filled - 3).clamp(track.left, (track.right - 6).max(track.left)),
            top: track.top - 2,
            right: (filled + 3).clamp(track.left + 6, track.right),
            bottom: track.bottom + 2,
        };
        if cursor.right > cursor.left {
            fill_solid(hdc, cursor, AUDIO_FILL_RGB);
        }
    }
}

/// 只重画视频底部进度条（1.15.9 性能）：mpv 自己渲染画面，父窗只需每 ~50ms 刷这一条轨道，
/// 不必整窗 `repaint`（整窗重绘会让 60fps 视频明显掉帧/卡顿）。
#[allow(unused_unsafe)]
pub fn paint_video_progress(hwnd: HWND, pos_ms: u64, dur_ms: u64) {
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.0.is_null() {
            return;
        }
        let content = chrome_rects(client_rect(hwnd)).content;
        paint_progress_bar_dc(hdc, content, pos_ms, dur_ms);
        ReleaseDC(Some(hwnd), hdc);
    }
}
