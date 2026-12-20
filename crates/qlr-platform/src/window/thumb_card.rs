//! 文件夹列表的「悬停缩略图卡片」（1.16.x）。
//!
//! 鼠标在文件夹列表的某一行上停 400 ms，右下角弹一张 220×160 的小卡片：
//! 缩略图（Shell 给的）+ 文件名（省略号截断）+ 文件大小 /「文件夹」。
//!
//! 分工（AGENTS.md 3 / 5.3）：
//! - **这里只画**，不判断该不该画、什么时候画 —— 那是 `app::archive` 的状态机；
//! - **像素从哪来**也归别人 —— [`crate::thumbnail`] 负责后台取图 + 缓存，
//!   本模块只拿一张现成的 `&Thumb` 贴上去；
//! - 全部绘制走调用方给的内存 DC（卡片跟在列表的离屏缓冲里一起上屏），
//!   和 `paint_list_with_footer` 的 overlay 通道是同一套用法，**不 `GetDC`**。
//!
//! 版式（DIP，`dpi::px` 转物理像素）：
//!
//! ```text
//! ┌──────────────────────────────┐  ← 1 px 边框 d0d0d0
//! │ ┌──────────────────────────┐ │  ← 缩略图区 204×108（内边距 8）
//! │ │        thumbnail         │ │
//! │ └──────────────────────────┘ │
//! ├──────────────────────────────┤  ← 1 px 分隔线 e4e7ec
//! │ photo_2024.png               │  ← 文件名，Normal，单行 + 省略号
//! │ 2.4 MB                       │  ← 大小 / 「文件夹」，LineNumber，灰色
//! └──────────────────────────────┘
//! ```
//!
//! 注意（#130）：`DrawTextW` 不做字体回退，这里**不许**出现 emoji（📁 会变豆腐块），
//! 文件夹用词「文件夹」表示，图标走 `shellicon`。

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DRAW_TEXT_FORMAT, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
    DT_TOP, DeleteObject, DrawTextW, FillRect, FrameRect, HDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};

use super::text::{FONTS, TextStyle};
use crate::thumbnail::{self, Thumb};
use crate::{dpi, shellicon};

const SCOPE: &str = "thumb_card";

/// 卡片外框（DIP）：220×160，和 `app::archive` 的命中/定位算法共用同一个来源。
pub const CARD_W_DIP: i32 = 220;
pub const CARD_H_DIP: i32 = 160;
/// 缩略图区高度（DIP）。剩下一行分隔线 + 两行文字 = 160 - 8 - 108 - 8 ≈ 36。
const CARD_IMAGE_H_DIP: i32 = 108;
/// 内容内边距（DIP）。
const CARD_PAD_DIP: i32 = 8;

const CARD_BG_RGB: u32 = 0x00FF_FFFF; // 白底
const CARD_BORDER_RGB: u32 = 0x00D0_D0D0; // 1 px 外框
const CARD_RULE_RGB: u32 = 0x00E4_E7EC; // 缩略图与文字之间的分隔线

/// 卡片要画的东西。由 `app::archive` 组装，本模块不持有任何状态。
pub struct ThumbCard<'a> {
    /// 卡片外框（屏幕/客户区坐标，已含 DPI 缩放）。
    pub rect: RECT,
    /// 文件名（调用方已按需截断到「仅文件名」，不带目录）。
    pub name: &'a str,
    /// 第二行：人类可读的大小，或者「文件夹」。
    pub detail: &'a str,
    /// 目录：没有缩略图，画 Shell 文件夹图标。
    pub is_dir: bool,
    /// 已缓存的缩略图。`None` 时说"这个文件没有缩略图"，走「大图标」版式。
    ///
    /// 注意这**不是**"还没取到"：还没取到时调用方根本不该调本函数
    /// （半成品空卡比不画更难看，也更费一次重绘）。
    pub thumb: Option<std::sync::Arc<Thumb>>,
}

/// 卡片外框尺寸（物理像素）。
pub fn thumb_card_size() -> (i32, i32) {
    (dpi::px(CARD_W_DIP), dpi::px(CARD_H_DIP))
}

/// 把卡片外框切成「缩略图区 / 分隔线 / 文件名 / 大小」四块。
///
/// 抽成纯函数是为了单测：版式错位只会表现成"文字压到图上"，
/// 肉眼在 100%/150% 两档 DPI 下都不一定看得出来。
fn card_layout(rect: RECT) -> (RECT, i32, RECT, RECT) {
    let pad = dpi::px(CARD_PAD_DIP);
    let image_h = dpi::px(CARD_IMAGE_H_DIP);
    let inner_left = rect.left + pad;
    let inner_right = rect.right - pad;
    let image = RECT {
        left: inner_left,
        top: rect.top + pad,
        right: inner_right,
        bottom: rect.top + pad + image_h,
    };
    let rule_y = image.bottom + dpi::px(6);
    let name_h = dpi::px(20);
    let name = RECT {
        left: inner_left,
        top: rule_y + 1,
        right: inner_right,
        bottom: rule_y + 1 + name_h,
    };
    let detail = RECT {
        left: inner_left,
        top: name.bottom,
        right: inner_right,
        // 不越过卡片底（内边距留 2 px，避免文字贴边）
        bottom: (rect.bottom - dpi::px(2)).max(name.bottom),
    };
    (image, rule_y, name, detail)
}

/// 画一张卡片。调用方保证 `rect` 已经算好（含翻边）且在窗口内。
pub fn paint_thumb_card(hdc: HDC, card: &ThumbCard<'_>) {
    let (image, rule_y, name_rect, detail_rect) = card_layout(card.rect);

    // 白底 + 1 px 外框：卡片是浮在列表上的，必须有实底，否则下面的行文字会透上来。
    fill_solid(hdc, card.rect, CARD_BG_RGB);
    frame_solid(hdc, card.rect, CARD_BORDER_RGB);

    // 缩略图区：有图贴图（内部自己留 1 px 发丝边），没图就把 Shell 图标放大居中。
    match &card.thumb {
        Some(t) => thumbnail::draw(
            hdc,
            t,
            image.left,
            image.top,
            image.right - image.left,
            image.bottom - image.top,
        ),
        None => draw_big_icon(hdc, card, image),
    }

    // 分隔线：1 px，横贯内边距之间（不顶到外框，视觉上更轻）。
    let rule = RECT {
        left: image.left,
        top: rule_y,
        right: image.right,
        bottom: rule_y + 1,
    };
    fill_solid(hdc, rule, CARD_RULE_RGB);

    // 文件名：单行 + 尾部省略号（DT_END_ELLIPSIS，和列表行同一套截断方式）。
    draw_text(
        hdc,
        name_rect,
        card.name,
        TextStyle::Normal,
        DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    // 第二行：大小 /「文件夹」，用行号那种浅灰，弱化层级。
    draw_text(
        hdc,
        detail_rect,
        card.detail,
        TextStyle::LineNumber,
        DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

/// 没有缩略图时的大图标版式（目录、或 Shell 明确表示没有缩略图）。
fn draw_big_icon(hdc: HDC, card: &ThumbCard<'_>, image: RECT) {
    let side = dpi::px(48);
    let icon = shellicon::row_icon(card.name, card.is_dir);
    match icon {
        Some(icon) => {
            let x = image.left + ((image.right - image.left) - side) / 2;
            let y = image.top + ((image.bottom - image.top) - side) / 2;
            shellicon::draw(hdc, icon, x, y, side);
        }
        None => {
            // 拿不到图标不是错误：卡片照样有文件名 + 大小，只是图像区留白。
            qlr_core::log_debug!(SCOPE, "THUMB card 图标拿不到，只画文字");
        }
    }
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

/// 单行文字。空字符串**直接返回**：`DrawTextW` 拿到空切片会踩 `#1`（0xC0000005）。
fn draw_text(hdc: HDC, rect: RECT, text: &str, style: TextStyle, flags: DRAW_TEXT_FORMAT) {
    if text.is_empty() || rect.bottom <= rect.top || rect.right <= rect.left {
        return;
    }
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    FONTS.with(|cell| {
        let mut fonts = cell.borrow_mut();
        let font = fonts.get(style);
        unsafe {
            let old = SelectObject(hdc, font.into());
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(style.color()));
            let mut r = rect;
            DrawTextW(hdc, &mut wide, &mut r, flags);
            SelectObject(hdc, old);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// 版式四块必须**有序、不重叠、不出框**；在 100% 与 150% 两档 DPI 下都成立。
    #[test]
    fn card_layout_is_ordered_and_inside_frame() {
        for fake in [96, 144] {
            dpi::seed_thread(fake);
            let (w, h) = thumb_card_size();
            let outer = r(100, 100, 100 + w, 100 + h);
            let (image, rule_y, name, detail) = card_layout(outer);

            assert!(image.top > outer.top, "图像不能贴外框（DPI {fake}）");
            assert!(image.bottom < name.top, "分隔线要落图和文件名之间");
            assert_eq!(rule_y, image.bottom + dpi::px(6), "分隔线紧跟在图下方");
            assert_eq!(name.bottom, detail.top, "两行文字首尾相接、不重叠");
            assert!(detail.bottom <= outer.bottom, "第二行不能溢出卡片");
            assert!(
                name.left > outer.left && name.right < outer.right,
                "左右留内边距"
            );
            assert!(image.right - image.left > 0 && image.bottom - image.top > 0);
        }
    }

    /// 卡片尺寸就是需求里的 220×160（DIP）：改版式必须同时改断言，逼人看见。
    #[test]
    fn card_size_is_220x160_dip() {
        dpi::seed_thread(96);
        assert_eq!(thumb_card_size(), (220, 160));
    }
}
