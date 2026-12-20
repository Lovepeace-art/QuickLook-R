//! 文件夹列表的「悬停缩略图卡片」（1.16.x）。
//!
//! 鼠标在文件夹列表的某一行上停 400 ms，右下角弹一张 220×160 的小卡片，里面
//! **只有内容**：图片就是图，文本就是前几行字，表格就是表头和头几行单元格。
//!
//! 1.15.17 起不再显示文件名和大小（用户原话：「预览的内容只需要内容，不需要文件名称、
//! 大小这种东西」）：列表行和顶栏都已经有名字了，卡片上再压一行只是噪声。
//!
//! 分工（AGENTS.md 3 / 5.3）：
//! - **这里只画**，不判断该不该画、什么时候画 —— 那是 `app::archive` 的状态机；
//! - **像素从哪来**也归别人 —— [`crate::thumbnail`] 负责后台取图（Shell 缩略图，
//!   或者用我们自己的渲染器现画一张），本模块只拿一张现成的 `&Thumb` 贴上去；
//! - 全部绘制走调用方给的内存 DC（卡片跟在列表的离屏缓冲里一起上屏），
//!   和 `paint_list_with_footer` 的 overlay 通道是同一套用法，**不 `GetDC`**。
//!
//! 版式（DIP，`dpi::px` 转物理像素）：
//!
//! ```text
//! ┌──────────────────────────────┐  ← 1 px 边框 d0d0d0
//! │ ┌──────────────────────────┐ │  ← 内容区 204×144（内边距 8），等比居中
//! │ │        content           │ │
//! │ └──────────────────────────┘ │
//! └──────────────────────────────┘
//! ```
//!
//! 拿不到内容就**不画卡片**：`docx`/视频这类既没有 Shell 缩略图、我们也不在悬停时
//! 现渲染的格式，悬停上去什么也不弹（用户明确要求「能出缩略的才出现，不能出的就不
//! 要出现了」），不再退回「大图标 + 文件名」那套版式。

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, FrameRect, HDC};

use crate::dpi;
use crate::thumbnail::{self, Thumb};

/// 卡片外框（DIP）：220×160，和 `app::archive` 的命中/定位算法共用同一个来源。
pub const CARD_W_DIP: i32 = 220;
pub const CARD_H_DIP: i32 = 160;
/// 内容内边距（DIP）。
const CARD_PAD_DIP: i32 = 8;

const CARD_BG_RGB: u32 = 0x00FF_FFFF; // 白底
const CARD_BORDER_RGB: u32 = 0x00D0_D0D0; // 1 px 外框

/// 卡片要画的东西。由 `app::archive` 组装，本模块不持有任何状态。
pub struct ThumbCard {
    /// 卡片外框（客户区坐标，已含 DPI 缩放）。
    pub rect: RECT,
    /// 已经备好的内容像素。**必填**：调用方拿不到图时根本不该调本函数
    /// （没有内容的空卡除了挡视线没有任何用）。
    pub thumb: std::sync::Arc<Thumb>,
}

/// 卡片外框尺寸（物理像素）。
pub fn thumb_card_size() -> (i32, i32) {
    (dpi::px(CARD_W_DIP), dpi::px(CARD_H_DIP))
}

/// 卡片**内容区**尺寸（物理像素）：给"自己渲染内容"的一方定画布大小（1.15.17）。
///
/// 直接由 [`card_layout`] 现算，不另写一套减法——两处各算一次迟早会错开 1 px，
/// 表现就是内容被边框切掉一条。
pub fn thumb_card_inner_size() -> (i32, i32) {
    let (w, h) = thumb_card_size();
    let inner = card_layout(RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    });
    (
        (inner.right - inner.left).max(1),
        (inner.bottom - inner.top).max(1),
    )
}

/// 把卡片外框切成「外框 + 内容区」：内容区 = 外框缩进内边距。
///
/// 抽成纯函数是为了单测：版式错位只会表现成"内容贴边/被边框切掉"，
/// 肉眼在 100%/150% 两档 DPI 下都不一定看得出来。
fn card_layout(rect: RECT) -> RECT {
    let pad = dpi::px(CARD_PAD_DIP);
    RECT {
        left: rect.left + pad,
        top: rect.top + pad,
        right: (rect.right - pad).max(rect.left + pad),
        bottom: (rect.bottom - pad).max(rect.top + pad),
    }
}

/// 画一张卡片。调用方保证 `rect` 已经算好（含翻边）且在窗口内。
pub fn paint_thumb_card(hdc: HDC, card: &ThumbCard) {
    let inner = card_layout(card.rect);

    // 白底 + 1 px 外框：卡片是浮在列表上的，必须有实底，否则下面的行文字会透上来。
    fill_solid(hdc, card.rect, CARD_BG_RGB);
    frame_solid(hdc, card.rect, CARD_BORDER_RGB);

    // 内容区：等比居中塞满（`thumbnail::draw` 内部按 `fit_into` 缩放并留发丝边）。
    thumbnail::draw(
        hdc,
        &card.thumb,
        inner.left,
        inner.top,
        inner.right - inner.left,
        inner.bottom - inner.top,
    );
}

/// 纯色填充（不用 `FillRect(hdc, ..., 系统画刷)`，颜色必须自己定）。
fn fill_solid(hdc: HDC, rect: RECT, rgb: u32) {
    let brush = unsafe { CreateSolidBrush(COLORREF(rgb)) };
    unsafe {
        FillRect(hdc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// 1 px 边框（`FrameRect` 画的是 1 px 且不吃掉内部像素，正好）。
fn frame_solid(hdc: HDC, rect: RECT, rgb: u32) {
    let brush = unsafe { CreateSolidBrush(COLORREF(rgb)) };
    unsafe {
        FrameRect(hdc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// 内容区必须**缩进、非空、不出框**；在 100% 与 150% 两档 DPI 下都成立。
    #[test]
    fn card_layout_is_inside_frame_at_both_dpis() {
        for fake in [96, 144] {
            dpi::seed_thread(fake);
            let (w, h) = thumb_card_size();
            let outer = r(100, 100, 100 + w, 100 + h);
            let inner = card_layout(outer);

            assert!(inner.left > outer.left, "内容不能贴外框（DPI {fake}）");
            assert!(inner.top > outer.top, "内容不能贴外框（DPI {fake}）");
            assert!(inner.right < outer.right, "内容不能贴外框（DPI {fake}）");
            assert!(inner.bottom < outer.bottom, "内容不能贴外框（DPI {fake}）");
            assert!(inner.right - inner.left > 0 && inner.bottom - inner.top > 0);
        }
    }

    /// 卡片尺寸就是需求里的 220×160（DIP）：改版式必须同时改断言，逼人看见。
    #[test]
    fn card_size_is_220x160_dip() {
        dpi::seed_thread(96);
        assert_eq!(thumb_card_size(), (220, 160));
    }

    /// 极小的外框也不能算出"负宽高"的内容区（会给 GDI 传反矩形）。
    #[test]
    fn degenerate_frame_stays_non_negative() {
        dpi::seed_thread(96);
        let inner = card_layout(r(0, 0, 4, 4));
        assert!(inner.right >= inner.left && inner.bottom >= inner.top);
    }
}
