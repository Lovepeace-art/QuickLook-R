//! 设置面板 —— 从 window.rs 纯搬家拆出（2026-11-04）。
//!
//! 每块只多一行 `use super::*;`，函数体一字未改。
//!
//! 2026-11-23：新增左「分类侧栏 + 右侧单页」两栏布局（[`paint_settings_two_pane`]），
//! 解决"行数太多、整窗比屏幕还高、底部设置项够不到"的显示问题。

use super::*;
use windows::Win32::Graphics::Gdi::{
    CreatePen, IntersectClipRect, PS_SOLID, RestoreDC, RoundRect, SaveDC,
};

/// 设置页的行高（像素）。比预览页的 24 大一点：设置项要能用鼠标点，热区太小难点。
/// 2026-12-04：28 → 32，让每条设置上下更透气（命中测试与绘制共用本函数，仍然对齐）。
pub fn settings_row_height() -> i32 {
    dpi::px(32)
}

/// 设置页内容距客户区顶部的留白。
pub fn settings_padding_top() -> i32 {
    dpi::px(18)
}

/// 设置页左右留白。
pub fn settings_padding_x() -> i32 {
    dpi::px(28)
}

/// 左侧分类栏宽度。
pub fn settings_sidebar_width() -> i32 {
    dpi::px(190)
}

/// 左侧分类栏每个条目的高度。
pub fn settings_sidebar_item_height() -> i32 {
    dpi::px(38)
}

/// 左侧分类栏顶部留白。
pub fn settings_sidebar_padding_top() -> i32 {
    dpi::px(16)
}

/// 右侧页面标题区的高度（标题画在这一条里，正文从它下面开始）。
pub fn settings_title_height() -> i32 {
    dpi::px(44)
}

/// 设置页高亮行的底色（比白色背景略深的浅灰，1.0.8 起浅色主题）。
pub const SETTINGS_HIGHLIGHT_RGB: u32 = 0x00E8_E8E8;

/// 左栏背景（比白色略深的浅灰）。
const SIDEBAR_BG_RGB: u32 = 0x00FAF8F7;
/// 左栏选中项底色（浅蓝）。
const SIDEBAR_SEL_BG_RGB: u32 = 0x00FEF0E8;
/// 左栏选中项左侧强调条（品牌蓝 #2F6FEB → COLORREF 0x00EB6F2F）。
const SIDEBAR_ACCENT_RGB: u32 = 0x00EB6F2F;
/// 左右分栏之间的细分隔线。
const SIDEBAR_DIVIDER_RGB: u32 = 0x00E6E4E3;

// 2026-12-04：设置项之间用「浅色卡片」分隔，每张卡片 = 一条设置 + 它下面的说明。
// 卡片只在视觉上内缩，行高与命中测试不变（`qlr-app` 仍按 `settings_row_height()` 换算）。
const CARD_BG_RGB: u32 = 0x00F7F8FA;
const CARD_BORDER_RGB: u32 = 0x00E4E7EC;
const CARD_EDIT_BG_RGB: u32 = 0x00EAF2FE;
const VALUE_CHIP_BG_RGB: u32 = 0x00EFF4FF;
const VALUE_CHIP_BORDER_RGB: u32 = 0x00D4E0F3;
/// 设置项名称用更深的字色，比说明文字更"跳"出来。
const ITEM_TEXT_RGB: u32 = 0x001F2329;

/// 一条设置的"起始行"（名称行）；它后面紧跟的说明行（`Quote`）归属同一张卡片。
fn is_setting_starter(row: &SettingsRow<'_>) -> bool {
    !row.left.is_empty() && row.style.as_index() != TextStyle::Quote.as_index()
}

/// 空行（尾部的占位行）用来结束当前卡片，避免把底部提示也框进去。
fn is_blank_row(row: &SettingsRow<'_>) -> bool {
    row.left.is_empty()
}

/// 画一个浅色圆角卡片（填充 + 1px 边框）。
fn fill_round_rect(hdc: HDC, rc: &RECT, bg: u32, border: u32) {
    unsafe {
        let brush = CreateSolidBrush(COLORREF(bg));
        let pen = CreatePen(PS_SOLID, 1, COLORREF(border));
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, pen.into());
        let _ = RoundRect(
            hdc,
            rc.left,
            rc.top,
            rc.right,
            rc.bottom,
            dpi::px(10),
            dpi::px(10),
        );
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

/// 右侧细滚动条：轨道 + 滑块。位置按 `scroll/max_scroll` 的比例摆放。
#[allow(clippy::too_many_arguments)]
fn draw_scrollbar(
    hdc: HDC,
    right: i32,
    top: i32,
    bottom: i32,
    viewport_h: i32,
    total_h: i32,
    scroll: i32,
    max_scroll: i32,
) {
    unsafe {
        let track_x = right - dpi::px(7);
        let track = RECT {
            left: track_x,
            top,
            right: right - dpi::px(3),
            bottom,
        };
        let tb = CreateSolidBrush(COLORREF(0x00ED_EDED));
        FillRect(hdc, &track, tb);
        let _ = DeleteObject(tb.into());
        let ratio = (viewport_h as f32 / total_h as f32).clamp(0.08, 1.0);
        let thumb_h = ((viewport_h as f32) * ratio).max(dpi::px(24) as f32) as i32;
        let travel = (viewport_h - thumb_h).max(0);
        let pos = if max_scroll > 0 {
            (scroll as f32 / max_scroll as f32 * travel as f32) as i32
        } else {
            0
        };
        let thumb = RECT {
            left: track_x,
            top: top + pos,
            right: right - dpi::px(3),
            bottom: top + pos + thumb_h,
        };
        let tbb = CreateSolidBrush(COLORREF(0x00C6_C6C6));
        FillRect(hdc, &thumb, tbb);
        let _ = DeleteObject(tbb.into());
    }
}

/// 设置页的一行：左边是名称，右边是值（右对齐）。
///
/// 两列而不是拼成一个字符串：值要能被眼睛快速扫到、也要能单独上色，
/// 拼接后就没法右对齐了。
pub struct SettingsRow<'a> {
    pub left: &'a str,
    pub right: &'a str,
    pub style: TextStyle,
    /// 值那一列用的样式（通常是 `Code`：等宽、淡青，像"键帽"）。
    pub value_style: TextStyle,
    /// 是否高亮（当前选中/正在改键的那一行）。
    pub highlight: bool,
}

/// 左侧分类栏的一项。
pub struct SidebarItem<'a> {
    pub text: &'a str,
    pub selected: bool,
}

/// 画一整页设置内容（单栏旧版，保留给旧测试/兼容）。
///
/// 行从顶部开始、每行 [`settings_row_height()`]，与 `qlr-app` 的命中测试共用同一组
/// 常量，保证"看到的行"和"点到的行"永远是同一行。
pub fn paint_settings(hwnd: HWND, rows: &[SettingsRow<'_>]) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        SetBkMode(hdc, TRANSPARENT);

        let rc = client_rect(hwnd);
        let background = CreateSolidBrush(COLORREF(TEXT_BACKGROUND_RGB));
        FillRect(hdc, &rc, background);
        let _ = DeleteObject(background.into());

        let mut y = rc.top + settings_padding_top();
        let highlight = CreateSolidBrush(COLORREF(SETTINGS_HIGHLIGHT_RGB));

        FONTS.with(|cell| {
            let mut set = cell.borrow_mut();
            for row in rows {
                if row.highlight && !row.left.is_empty() {
                    let band = RECT {
                        left: rc.left + 8,
                        top: y,
                        right: rc.right - 8,
                        bottom: y + settings_row_height(),
                    };
                    FillRect(hdc, &band, highlight);
                }
                if !row.left.is_empty() {
                    let font = set.get(row.style);
                    let old = SelectObject(hdc, font.into());
                    SetTextColor(hdc, COLORREF(row.style.color()));
                    let mut buf: Vec<u16> = row.left.encode_utf16().collect();
                    let right_edge = if row.right.is_empty() {
                        rc.right - settings_padding_x()
                    } else {
                        rc.right - settings_padding_x() - 180
                    };
                    let mut rect = RECT {
                        left: rc.left + settings_padding_x(),
                        top: y,
                        right: right_edge,
                        bottom: y + settings_row_height(),
                    };
                    DrawTextW(
                        hdc,
                        &mut buf,
                        &raw mut rect,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(hdc, old);
                }
                if !row.right.is_empty() {
                    let font = set.get(row.value_style);
                    let old = SelectObject(hdc, font.into());
                    SetTextColor(hdc, COLORREF(row.value_style.color()));
                    let mut buf: Vec<u16> = row.right.encode_utf16().collect();
                    let mut rect = RECT {
                        left: rc.right - settings_padding_x() - 172,
                        top: y,
                        right: rc.right - settings_padding_x(),
                        bottom: y + settings_row_height(),
                    };
                    DrawTextW(
                        hdc,
                        &mut buf,
                        &raw mut rect,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(hdc, old);
                }
                y += settings_row_height();
            }
        });
        let _ = DeleteObject(highlight.into());

        let _ = EndPaint(hwnd, &ps);
    }
}

/// 画「左侧分类栏 + 右侧单页」两栏设置界面（2026-11-23）。
///
/// 每次只显示**一个分类**的若干行（调用方只传当前分类的行），所以整窗高度不再随
/// 设置项总数线性增长，不会超出屏幕；分类间切换由 `qlr-app` 的命中测试负责。
///
/// 2026-12-09：右侧内容超出可视区时，按 `scroll_y`（物理像素，≥0）整体上移并在
/// 标题下方裁剪，右侧画细滚动条；标题与左栏不随滚动移动。
pub fn paint_settings_two_pane(
    hwnd: HWND,
    sidebar: &[SidebarItem<'_>],
    title: &str,
    rows: &[SettingsRow<'_>],
    scroll_y: i32,
) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        SetBkMode(hdc, TRANSPARENT);

        let rc = client_rect(hwnd);
        // 整窗白底
        let background = CreateSolidBrush(COLORREF(TEXT_BACKGROUND_RGB));
        FillRect(hdc, &rc, background);
        let _ = DeleteObject(background.into());

        // 左栏底色 + 分栏竖线
        let sw = settings_sidebar_width();
        let side = RECT {
            left: rc.left,
            top: rc.top,
            right: rc.left + sw,
            bottom: rc.bottom,
        };
        let sidebar_bg = CreateSolidBrush(COLORREF(SIDEBAR_BG_RGB));
        FillRect(hdc, &side, sidebar_bg);
        let _ = DeleteObject(sidebar_bg.into());
        let divider = CreateSolidBrush(COLORREF(SIDEBAR_DIVIDER_RGB));
        let vline = RECT {
            left: rc.left + sw - 1,
            top: rc.top,
            right: rc.left + sw,
            bottom: rc.bottom,
        };
        FillRect(hdc, &vline, divider);
        let _ = DeleteObject(divider.into());

        FONTS.with(|cell| {
            let mut set = cell.borrow_mut();

            // ---- 左栏条目 ----
            let ih = settings_sidebar_item_height();
            let mut y = rc.top + settings_sidebar_padding_top();
            let sel_bg = CreateSolidBrush(COLORREF(SIDEBAR_SEL_BG_RGB));
            let accent = CreateSolidBrush(COLORREF(SIDEBAR_ACCENT_RGB));
            for item in sidebar {
                let band = RECT {
                    left: rc.left,
                    top: y,
                    right: rc.left + sw - 1,
                    bottom: y + ih,
                };
                if item.selected {
                    FillRect(hdc, &band, sel_bg);
                    let bar = RECT {
                        left: rc.left,
                        top: y + dpi::px(7),
                        right: rc.left + dpi::px(3),
                        bottom: y + ih - dpi::px(7),
                    };
                    FillRect(hdc, &bar, accent);
                }
                if !item.text.is_empty() {
                    let font = set.get(TextStyle::Normal);
                    let old = SelectObject(hdc, font.into());
                    let color = if item.selected {
                        0x0020_2020
                    } else {
                        0x005A_5A5A
                    };
                    SetTextColor(hdc, COLORREF(color));
                    let mut buf: Vec<u16> = item.text.encode_utf16().collect();
                    let mut rect = RECT {
                        left: rc.left + settings_padding_x() / 2 + dpi::px(4),
                        top: y,
                        right: rc.left + sw - settings_padding_x() / 2,
                        bottom: y + ih,
                    };
                    DrawTextW(
                        hdc,
                        &mut buf,
                        &raw mut rect,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(hdc, old);
                }
                y += ih;
            }
            let _ = DeleteObject(sel_bg.into());
            let _ = DeleteObject(accent.into());

            // ---- 右侧标题 ----
            let cx = rc.left + sw + settings_padding_x();
            let cy = rc.top + settings_padding_top();
            let right_full = rc.right - settings_padding_x();
            if !title.is_empty() {
                let font = set.get(TextStyle::Heading3);
                let old = SelectObject(hdc, font.into());
                SetTextColor(hdc, COLORREF(TextStyle::Heading3.color()));
                let mut buf: Vec<u16> = title.encode_utf16().collect();
                let mut rect = RECT {
                    left: cx,
                    top: cy,
                    right: right_full,
                    bottom: cy + settings_title_height(),
                };
                DrawTextW(
                    hdc,
                    &mut buf,
                    &raw mut rect,
                    DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                SelectObject(hdc, old);
            }

            // ---- 右侧卡片（每条设置一张浅色圆角卡片做分隔）----
            let row_h = settings_row_height();
            let content_top = cy + settings_title_height();
            // 内容超出可视区时用滚动：把内容裁到标题以下、并按 scroll_y 上移。
            let content_bottom = rc.bottom - dpi::px(6);
            let viewport_h = (content_bottom - content_top).max(0);
            let total_h = rows.len() as i32 * row_h;
            let max_scroll = (total_h - viewport_h).max(0);
            let scroll = scroll_y.clamp(0, max_scroll);
            let saved_dc = SaveDC(hdc);
            let clip = RECT {
                left: rc.left + sw,
                top: content_top,
                right: rc.right,
                bottom: content_bottom,
            };
            let _ = IntersectClipRect(hdc, clip.left, clip.top, clip.right, clip.bottom);
            let row_top = |i: usize| content_top + i as i32 * row_h - scroll;
            let inset_x = dpi::px(10);
            let mut groups: Vec<(usize, usize)> = Vec::new();
            let mut gi = 0usize;
            while gi < rows.len() {
                if is_setting_starter(&rows[gi]) {
                    let s = gi;
                    let mut e = gi + 1;
                    while e < rows.len() && !is_setting_starter(&rows[e]) && !is_blank_row(&rows[e])
                    {
                        e += 1;
                    }
                    groups.push((s, e));
                    gi = e;
                } else {
                    gi += 1;
                }
            }
            for (s, e) in groups {
                let top = row_top(s) + dpi::px(3);
                let bottom = row_top(e) - dpi::px(3);
                if bottom - top < dpi::px(6) {
                    continue;
                }
                let card = RECT {
                    left: cx - inset_x,
                    top,
                    right: right_full + inset_x,
                    bottom,
                };
                let editing = rows[s..e].iter().any(|r| r.highlight);
                let (bg, border) = if editing {
                    (CARD_EDIT_BG_RGB, VALUE_CHIP_BORDER_RGB)
                } else {
                    (CARD_BG_RGB, CARD_BORDER_RGB)
                };
                fill_round_rect(hdc, &card, bg, border);
            }

            // ---- 右侧行文本（名称更深色；值做成"键帽"胶囊）----
            let mut ry = content_top - scroll;
            for row in rows {
                let starter = is_setting_starter(row);
                if !row.left.is_empty() {
                    let font = set.get(row.style);
                    let old = SelectObject(hdc, font.into());
                    let color = if starter {
                        ITEM_TEXT_RGB
                    } else {
                        row.style.color()
                    };
                    SetTextColor(hdc, COLORREF(color));
                    let mut buf: Vec<u16> = row.left.encode_utf16().collect();
                    let right_edge = if row.right.is_empty() {
                        right_full
                    } else {
                        right_full - dpi::px(180)
                    };
                    let mut rect = RECT {
                        left: cx + if starter { dpi::px(8) } else { 0 },
                        top: ry,
                        right: right_edge,
                        bottom: ry + row_h,
                    };
                    DrawTextW(
                        hdc,
                        &mut buf,
                        &raw mut rect,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(hdc, old);
                }
                if !row.right.is_empty() {
                    let font = set.get(row.value_style);
                    let old = SelectObject(hdc, font.into());
                    let mut buf: Vec<u16> = row.right.encode_utf16().collect();
                    let mut sz = SIZE::default();
                    let _ = GetTextExtentPoint32W(hdc, &buf, &mut sz);
                    let pad = dpi::px(8);
                    let chip_w = (sz.cx + pad * 2).max(dpi::px(48));
                    let chip = RECT {
                        left: right_full - chip_w,
                        top: ry + dpi::px(4),
                        right: right_full,
                        bottom: ry + row_h - dpi::px(4),
                    };
                    fill_round_rect(hdc, &chip, VALUE_CHIP_BG_RGB, VALUE_CHIP_BORDER_RGB);
                    SetTextColor(hdc, COLORREF(row.value_style.color()));
                    let mut rect = RECT {
                        left: chip.left + pad,
                        top: ry,
                        right: right_full - pad,
                        bottom: ry + row_h,
                    };
                    DrawTextW(
                        hdc,
                        &mut buf,
                        &raw mut rect,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(hdc, old);
                }
                ry += row_h;
            }

            let _ = RestoreDC(hdc, saved_dc);

            // ---- 右侧滚动条（内容超出可视区时）----
            if max_scroll > 0 {
                draw_scrollbar(
                    hdc,
                    rc.right,
                    content_top,
                    content_bottom,
                    viewport_h,
                    total_h,
                    scroll,
                    max_scroll,
                );
            }
        });

        let _ = EndPaint(hwnd, &ps);
    }
}
