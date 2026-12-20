//! 滚动条 —— 从 window.rs 纯搬家拆出（2026-11-04）。
//!
//! 每块只多一行 `use super::*;`，函数体一字未改。

use super::*;

/// 右侧竖滚动条宽度（文本 / PDF / Markdown 用）。
///
/// 1.15.16：12 px → 6 px。用户反馈"右边那条有点宽"，缩一半之后和顶栏按钮的
/// 观感更接近；命中区不跟着缩——见 [`scrollbar_hit_rect`]，拖不动比好看重要得多。
pub fn scrollbar_w() -> i32 {
    dpi::px(6)
}

/// 滚动条与窗口右外沿之间留的"拖边车道"宽度（1.15.15）。
///
/// 背景：预览窗没有 `WS_THICKFRAME`，右侧改大小完全靠我们自己 8 px 的热区，
/// 而滚动条 12 px 正好贴着右边缘——`scrollbar_drag_at` 必须排在 `edges_at`
/// 之前（否则滑条拖不动，见 #185），结果整条右边缘都归滚动条，右边永远拖不宽。
///
/// 让轨道离右沿 6 px：最外 6 px 只属于拖边，轨道与热区不再重叠，
/// 两边都能用（热区 8 px 里剩下的 2 px 落在轨道外侧的空白上，同样判拖边）。
pub fn scrollbar_gutter() -> i32 {
    dpi::px(6)
}

/// 滚动条槽底色与滑块色（`hover` 时用深一点的那个）。
pub const SCROLLBAR_TRACK_RGB: u32 = 0x00F2_F2F2;

pub const SCROLLBAR_THUMB_RGB: u32 = 0x00C0_C0C0;

pub const SCROLLBAR_THUMB_HOVER_RGB: u32 = 0x0090_9090;

/// 滚动条的位置信息，单位都是"内容单位"（文本是行、PDF 是页）。
///
/// 用比率而不是像素：绘制只需要知道"滑块多长、从哪儿开始"，
/// 把单位换算留给壳层，平台层不关心内容是什么。
#[derive(Clone, Copy, Debug)]
pub struct ScrollInfo {
    /// 顶部可见内容在整体里的位置（0.0–1.0）。
    pub start: f32,
    /// 一屏可见内容占整体的比例（0.0–1.0）。
    pub len: f32,
}

impl ScrollInfo {
    /// 全部内容都放得下时返回 `None`（不画滚动条）。
    pub fn new(start_units: f32, visible_units: f32, total_units: f32) -> Option<Self> {
        if total_units <= 0.0 || visible_units >= total_units {
            return None;
        }
        let len = (visible_units / total_units).clamp(0.02, 1.0);
        let travel = (total_units - visible_units).max(1.0);
        let start = (start_units / travel).clamp(0.0, 1.0);
        Some(Self { start, len })
    }
}

/// 滚动条占的那一条（内容区右侧）。
pub fn scrollbar_rect(area: RECT) -> RECT {
    let gutter = scrollbar_gutter();
    RECT {
        left: area.right - scrollbar_w() - gutter,
        top: area.top,
        right: area.right - gutter,
        bottom: area.bottom,
    }
}

/// 命中/拖拽用的矩形：轨道左侧再让出 `dpi::px(6)`，总宽保持在 12 px 左右。
///
/// 轨道只画 6 px，但 6 px 的鼠标目标太窄（连续两下都点不中会以为坏了）。
/// 让出的这一条落在内容区最右侧，本来就贴着轨道，视觉上看不出切割。
pub fn scrollbar_hit_rect(area: RECT) -> RECT {
    let bar = scrollbar_rect(area);
    RECT {
        left: bar.left - dpi::px(6),
        ..bar
    }
}

fn thumb_rect(track: RECT, info: ScrollInfo) -> RECT {
    let height = track.bottom - track.top;
    let thumb_h = ((info.len * height as f32).round() as i32).clamp(24, height.max(24));
    let travel = (height - thumb_h).max(0);
    let top = track.top + (info.start * travel as f32).round() as i32;
    RECT {
        left: track.left,
        top,
        right: track.right,
        bottom: top + thumb_h,
    }
}

/// 画滚动条。用 `GetDC` 而不是 `BeginPaint`：内容是用 `BeginPaint` 画的，
/// 同一块窗口一次 `BeginPaint` 只能有一个（第二次会拿到空 DC）。
pub fn paint_scrollbar(hwnd: HWND, area: RECT, info: ScrollInfo, hover: bool) {
    unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.0.is_null() {
            return;
        }
        paint_scrollbar_dc(hdc, area, info, hover);
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// 画到指定 DC（1.5.2：和正文共用内存 DC，避免两次上屏）。
#[allow(unused_unsafe)]
pub fn paint_scrollbar_dc(hdc: HDC, area: RECT, info: ScrollInfo, hover: bool) {
    unsafe {
        let track = scrollbar_rect(area);
        fill_solid(hdc, track, SCROLLBAR_TRACK_RGB);
        let thumb = thumb_rect(track, info);
        let colour = if hover {
            SCROLLBAR_THUMB_HOVER_RGB
        } else {
            SCROLLBAR_THUMB_RGB
        };
        // 缩到 6 px 宽之后左右各留 1 px 就够了；原来是给 12 px 轨道留的 3 px。
        let inner = RECT {
            left: thumb.left + 1,
            top: thumb.top + 2,
            right: thumb.right - 1,
            bottom: thumb.bottom - 2,
        };
        if inner.right > inner.left && inner.bottom > inner.top {
            fill_solid(hdc, inner, colour);
        }
        // DC 由调用方持有/释放（1.5.2）
    }
}

/// 鼠标在轨道上的 y 位置 → 期望的 `start`（0.0–1.0）。拖滑块与点轨道共用。
pub fn scroll_start_at(area: RECT, y: i32, info: ScrollInfo) -> f32 {
    let track = scrollbar_rect(area);
    let height = track.bottom - track.top;
    let thumb_h = ((info.len * height as f32).round() as i32).clamp(24, height.max(24));
    let travel = (height - thumb_h).max(1);
    let offset = (y - track.top - thumb_h / 2) as f32;
    (offset / travel as f32).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> RECT {
        RECT {
            left: 0,
            top: 26,
            right: 880,
            bottom: 748,
        }
    }

    /// 命中区必须**整条盖住**画出来的轨道（1.15.16 回归：拿轨道矩形再算一次
    /// `scrollbar_hit_rect` 会再减一次 `w + gutter`，命中区整体左移 12 px，
    /// 用户把鼠标放在灰条上却拖不动）。
    #[test]
    fn hit_rect_covers_the_painted_track() {
        let a = area();
        let track = scrollbar_rect(a);
        let hit = scrollbar_hit_rect(a);
        assert!(hit.left <= track.left, "命中区左沿要包住轨道左沿");
        assert!(hit.right >= track.right, "命中区右沿要包住轨道右沿");
        // 右侧不越过轨道右沿：最外那条 gutter 仍然只归"拖窗宽"。
        assert_eq!(hit.right, track.right);
        // 总宽 = 轨道宽 + 左侧让出的 6 px。
        assert_eq!(hit.right - hit.left, scrollbar_w() + dpi::px(6));
    }

    /// 轨道中段（用户真正会点的位置）必须命中，不能只在轨道左边那半命中。
    #[test]
    fn track_centre_is_inside_the_hit_rect() {
        let a = area();
        let track = scrollbar_rect(a);
        let hit = scrollbar_hit_rect(a);
        let (cx, cy) = (
            (track.left + track.right) / 2,
            (track.top + track.bottom) / 2,
        );
        assert!(
            cx >= hit.left && cx < hit.right && cy >= hit.top && cy < hit.bottom,
            "轨道中点 ({cx}, {cy}) 不在命中区 {hit:?} 内"
        );
        // 轨道最右一列像素同样要能拖（用户最容易点到灰条外沿）。
        assert!(track.right - 1 < hit.right);
    }
}
