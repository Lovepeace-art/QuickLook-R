//! 悬停小卡片用的离屏快照：文本 / 表格 → 纯白底的小位图（BGRA，行序自顶向下）。
//!
//! 为什么单独一个文件、且是"固定版式"：
//! - 这些图是给鼠标悬停小卡片用的（尺寸由调用方给，通常 200×150 上下），
//!   不是预览窗口，所以**不读全局 DPI / zoom**（卡片跟随时会抖）；
//! - 只画"内容"，**不画卡片外框**——外框/圆角/阴影由调用方合成时画；
//! - 底层复用 [`super::render_to_bgra`]：它给一块内存 DC + `RECT{0,0,w,h}`，
//!   本模块只负责往里 `FillRect` + `DrawTextW`，像素格式与 DComp 浮层一致。
//!
//! 硬约束（见 AGENTS §5.3 / CONVENTIONS #1）：
//! - **绝不**给 `DrawTextW` 传空字符串/空切片（`cchText == 0` 会去 `wcslen` 悬垂指针，
//!   直接 `0xC0000005`）：空行只占高度、不画字；
//! - GDI 对象（画刷、字体）用完立刻 `DeleteObject`，失败路径也不漏；
//! - 所有失败（尺寸为 0、没有可画的行、取不到 sheet）一律返回 `None`，调用方不弹卡片。

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP, DT_VCENTER,
    DeleteObject, DrawTextW, FW_BOLD, FW_NORMAL, FillRect, HDC, HFONT, OUT_TT_PRECIS, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::core::PCWSTR;

use qlr_core::sheet::SheetDoc;

use crate::wide::to_wide;

/// 日志 scope（AGENTS §7：模块级常量）。
const SCOPE: &str = "snapshot";

/// 文本行高（像素）。写死：卡片尺寸固定，跟 DPI/zoom 走只会让卡片抖动。
///
/// 15 px 字 + 18 px 行：13 px 时中文的横笔会糊成一片（「第」的弓、「这」里的文
/// 都认不出），小一号换来的"多显示两行"不值。
pub const SNAPSHOT_LINE_H: i32 = 18;
/// 字号（像素，负值 = 字符高度）。见上面的理由。
const SNAPSHOT_FONT_PX: i32 = 15;
/// 正文字体。**必须选带中文的**：`Segoe UI` 没有 CJK 字形，靠 GDI 的字体链接
/// 兜底时小字号下笔画会缺一块。`Microsoft YaHei UI` 从 Win7 起就有（中文系统
/// 叫"微软雅黑"），拉丁与中文都是同一套设计，混排不会跳。
const TEXT_FONT: &str = "Microsoft YaHei UI";
/// 等宽字体（代码/表格）。
const CODE_FONT: &str = "Consolas";
/// 文本左右/上下留白（像素）。
const PAD_X: i32 = 10;
const PAD_Y: i32 = 8;
/// 表格列宽 / 行高 / 列字母表头条高（像素）。
const SNAP_COL_W: i32 = 96;
const SNAP_ROW_H: i32 = 18;
const SNAP_HEADER_H: i32 = 18;

/// 白底 / 表头浅灰 / 网格线（`COLORREF` = 0x00BBGGRR；这里三通道相同，直接写）。
const BG_RGB: u32 = 0x00FF_FFFF;
const HEADER_BG_RGB: u32 = 0x00F2_F2F2;
const GRID_RGB: u32 = 0x00E0_E0E0;
/// 正文 / 标题 / 弱化（引用、代码块）文字色。
const TEXT_RGB: u32 = 0x0020_2020;
const HEADING_RGB: u32 = 0x0010_1010;
const MUTED_RGB: u32 = 0x006E_6E6E;
/// 单元格表头字母（列字母 A/B/C…）的颜色，比正文浅一档。
const HEADER_FG_RGB: u32 = 0x0055_5555;
/// 单元格内边距（像素）。
const CELL_PAD: i32 = 3;

/// 文本行的绘制标志：单行、左侧、顶部、尾部省略号；**不加** `DT_NOCLIP`（不许画出框）。
const TEXT_FLAGS: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT =
    windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(
        DT_LEFT.0 | DT_TOP.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
    );

/// 表格单元格的标志：单行、垂直居中、左侧、尾部省略号。
const CELL_FLAGS: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT =
    windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT(
        DT_LEFT.0 | DT_VCENTER.0 | DT_SINGLELINE.0 | DT_NOPREFIX.0 | DT_END_ELLIPSIS.0,
    );

/// 给定位图高度，最多能放下几行文本（纯函数，单测覆盖）。
pub fn visible_lines(height: u32) -> usize {
    let usable = i64::from(height) - 2 * i64::from(PAD_Y);
    if usable <= 0 {
        0
    } else {
        (usable / i64::from(SNAPSHOT_LINE_H)) as usize
    }
}

/// 给定位图宽度，最多能放下几列（纯函数，单测覆盖）。
pub fn visible_columns(width: u32) -> usize {
    let usable = i64::from(width) - i64::from(PAD_X);
    if usable <= 0 {
        0
    } else {
        (usable / i64::from(SNAP_COL_W)) as usize
    }
}

/// 一帧里能放下的表格数据行数（表头带下方）。
fn visible_sheet_rows(height: u32) -> usize {
    let usable = i64::from(height) - i64::from(SNAP_HEADER_H);
    if usable <= 0 {
        0
    } else {
        (usable / i64::from(SNAP_ROW_H)) as usize
    }
}

/// 文本行长度的粗估上限（字符数）。
///
/// 13 px 字体按平均 6 px/字符估一个上界，再交给 `DT_END_ELLIPSIS` 做真正的裁剪——
/// 这里只是为了避免把整篇 `Vec<String>` 里的超长行原样塞给 user32。
fn text_char_budget(width: u32) -> usize {
    let usable = i64::from(width) - 2 * i64::from(PAD_X);
    if usable <= 0 {
        0
    } else {
        (usable / 6) as usize + 8
    }
}

/// 按**字符**（不是字节）截断到 `max_chars`，返回原串的切片。
fn clip_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Excel 风格的列字母：0→A、25→Z、26→AA、27→AB（纯函数，单测覆盖）。
fn column_label(mut index: usize) -> String {
    let mut bytes = Vec::with_capacity(3);
    loop {
        bytes.push(b'A' + (index % 26) as u8);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    bytes.iter().rev().map(|b| *b as char).collect()
}

/// 文本快照。
///
/// - `lines`：要显示的行（调用方已按滚动位置挑好；这里只取前 `visible_lines(height)` 行）；
/// - `styles`：样式码，0=正文、1=标题（加粗+深色）、2=弱化（引用/注释，灰）。
///   长度与 `lines` 不一致时缺的按 0 处理，**不越界、不 panic**；
/// - `code`：true 用等宽 `Consolas`，false 用 `Segoe UI`。
///
/// 返回 `(宽, 高, BGRA)`；没有可画的行、或尺寸为 0 时返回 `None`。
pub fn text_snapshot(
    lines: &[String],
    styles: Option<&[u8]>,
    code: bool,
    width: u32,
    height: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let rows = visible_lines(height);
    if rows == 0 || lines.is_empty() {
        return None;
    }
    // 宽度小到连一个字符的预算都没有：宁可不弹卡片，也不让 `DrawTextW` 收到空串（#1）。
    if text_char_budget(width) == 0 {
        return None;
    }
    let w = i32::try_from(width).ok()?;
    let h = i32::try_from(height).ok()?;
    let face = if code { CODE_FONT } else { TEXT_FONT };
    let need_bold = styles.is_some_and(|s| s.iter().take(rows).any(|&c| c == 1));
    qlr_core::log_debug!(
        SCOPE,
        "SNAP text {}x{} lines={} code={}",
        width,
        height,
        lines.len(),
        code
    );

    super::render_to_bgra(w, h, |hdc, rc| {
        fill_rect(hdc, rc, BG_RGB);

        // 字体必须活到绘制结束；`Font` 的 Drop 负责 DeleteObject（失败路径也不漏）。
        let Some(normal) = create_font(face, false) else {
            return;
        };
        let bold = if need_bold {
            create_font(face, true)
        } else {
            None
        };
        let old = unsafe { SelectObject(hdc, normal.0.into()) };
        unsafe { SetBkMode(hdc, TRANSPARENT) };

        let budget = text_char_budget(width);
        let right = (rc.right - PAD_X).max(PAD_X + 1);
        for (i, line) in lines.iter().take(rows).enumerate() {
            // 空行只占高度，绝不调 DrawTextW（CONVENTIONS #1）。
            if line.is_empty() {
                continue;
            }
            let style = styles.and_then(|s| s.get(i)).copied().unwrap_or(0);
            let font = if style == 1 {
                bold.as_ref().unwrap_or(&normal)
            } else {
                &normal
            };
            let top = PAD_Y + i as i32 * SNAPSHOT_LINE_H;
            let mut wide: Vec<u16> = clip_chars(line, budget).encode_utf16().collect();
            unsafe {
                SelectObject(hdc, font.0.into());
                SetTextColor(hdc, COLORREF(text_color(style)));
                let mut r = RECT {
                    left: PAD_X,
                    top,
                    right,
                    bottom: top + SNAPSHOT_LINE_H,
                };
                DrawTextW(hdc, &mut wide, &mut r, TEXT_FLAGS);
            }
        }
        unsafe { SelectObject(hdc, old) };
    })
}

/// 表格快照：列字母表头带 + 网格线 + 单元格文字，最多画满可见区域。
///
/// 取不到当前表、或表里没有任何单元格时返回 `None`（调用方不弹卡片）。
pub fn sheet_snapshot(doc: &SheetDoc, width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return None;
    }
    let sheet = doc.sheet()?;
    if sheet.cells.is_empty() {
        return None;
    }
    let cols = visible_columns(width);
    let rows = visible_sheet_rows(height);
    if cols == 0 || rows == 0 {
        return None;
    }
    let w = i32::try_from(width).ok()?;
    let h = i32::try_from(height).ok()?;
    qlr_core::log_debug!(
        SCOPE,
        "SNAP sheet {}x{} cells={} cols={} rows={}",
        width,
        height,
        sheet.cells.len(),
        cols,
        rows
    );

    super::render_to_bgra(w, h, |hdc, rc| {
        fill_rect(hdc, rc, BG_RGB);
        let Some(font) = create_font("Segoe UI", false) else {
            return;
        };
        let old = unsafe { SelectObject(hdc, font.0.into()) };
        unsafe { SetBkMode(hdc, TRANSPARENT) };

        // 表头带：浅灰底 + 列字母（A/B/C…，超过 26 列就是 AA/AB…）。
        let band = RECT {
            left: 0,
            top: 0,
            right: rc.right,
            bottom: (rc.bottom).min(SNAP_HEADER_H),
        };
        fill_rect(hdc, band, HEADER_BG_RGB);
        for (c, label) in (0..cols).map(|c| (c, column_label(c))) {
            let left = c as i32 * SNAP_COL_W + CELL_PAD;
            let mut wide: Vec<u16> = label.encode_utf16().collect();
            unsafe {
                SetTextColor(hdc, COLORREF(HEADER_FG_RGB));
                let mut r = RECT {
                    left,
                    top: 0,
                    right: (left + SNAP_COL_W - 2 * CELL_PAD).min(rc.right),
                    bottom: SNAP_HEADER_H,
                };
                DrawTextW(hdc, &mut wide, &mut r, CELL_FLAGS);
            }
        }

        // 网格线：1 px 浅灰；先竖后横（横线盖住交点，视觉上更整齐）。
        for c in 0..=cols {
            let x = (c as i32 * SNAP_COL_W).min(rc.right - 1);
            vline(hdc, x, SNAP_HEADER_H, rc.bottom);
        }
        for r in 0..=rows {
            let y = (SNAP_HEADER_H + r as i32 * SNAP_ROW_H).min(rc.bottom - 1);
            hline(hdc, y, 0, rc.right);
        }

        // 单元格文字：只画可见区域内的，空文本跳过（#1）。
        let budget = (SNAP_COL_W / 6) as usize;
        for cell in &sheet.cells {
            if cell.row as usize >= rows || cell.col as usize >= cols || cell.text.is_empty() {
                continue;
            }
            let left = cell.col as i32 * SNAP_COL_W + CELL_PAD;
            let top = SNAP_HEADER_H + cell.row as i32 * SNAP_ROW_H;
            let mut wide: Vec<u16> = clip_chars(&cell.text, budget).encode_utf16().collect();
            unsafe {
                SetTextColor(hdc, COLORREF(TEXT_RGB));
                let mut r = RECT {
                    left,
                    top,
                    right: (left + SNAP_COL_W - 2 * CELL_PAD).min(rc.right),
                    bottom: top + SNAP_ROW_H,
                };
                DrawTextW(hdc, &mut wide, &mut r, CELL_FLAGS);
            }
        }
        unsafe { SelectObject(hdc, old) };
    })
}

/// 文字颜色：0=正文、1=标题（更深）、2=弱化（灰）。
fn text_color(style: u8) -> u32 {
    match style {
        1 => HEADING_RGB,
        2 => MUTED_RGB,
        _ => TEXT_RGB,
    }
}

/// 纯色填充（自己建画刷、立刻删）。
fn fill_rect(hdc: HDC, rect: RECT, rgb: u32) {
    let brush = unsafe { CreateSolidBrush(COLORREF(rgb)) };
    if brush.0.is_null() {
        return;
    }
    unsafe {
        FillRect(hdc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// 1 px 竖线（用填充代替 `MoveToEx`/`LineTo`，不受画笔状态影响）。
fn vline(hdc: HDC, x: i32, top: i32, bottom: i32) {
    if bottom <= top {
        return;
    }
    fill_rect(
        hdc,
        RECT {
            left: x,
            top,
            right: x + 1,
            bottom,
        },
        GRID_RGB,
    );
}

/// 1 px 横线。
fn hline(hdc: HDC, y: i32, left: i32, right: i32) {
    if right <= left {
        return;
    }
    fill_rect(
        hdc,
        RECT {
            left,
            top: y,
            right,
            bottom: y + 1,
        },
        GRID_RGB,
    );
}

/// `CreateFontW` 出来的字体；Drop 时归还 GDI（失败路径也不会漏）。
struct Font(HFONT);

impl Drop for Font {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
}

/// 建一个 13 px 高的字体：**只用普通抗锯齿，绝不用 ClearType**（两者都失败返回 `None`）。
///
/// 字号用负值（`-13` = 字符高度，不是单元格高度）。
///
/// 为什么不和主窗口一样用 `CLEARTYPE_QUALITY`：ClearType 是**子像素**渲染，它假定
/// 目标是屏幕上的不透明表面、并且由 GDI 自己做合成。我们这里是离屏 32bpp DIB 段，
/// GDI 把每个像素的覆盖率写进 RGB 三条通道（并按 alpha=0 处理），取出来的像素
/// 在笔画边缘只剩"竖笔浓、横笔丢"，实测中文的横笔/斜笔整段消失（「第」的弓底、
/// 「这」里的文都看不见）。换成 `ANTIALIASED_QUALITY` 后字形完整，代价只是没有
/// 子像素那点锐度——卡片里 13 px 的正文根本看不出差别。
fn create_font(face: &str, bold: bool) -> Option<Font> {
    let face = to_wide(face);
    let weight = if bold { FW_BOLD } else { FW_NORMAL };
    let pitch = DEFAULT_PITCH.0 as u32;
    let new = |quality| unsafe {
        CreateFontW(
            -SNAPSHOT_FONT_PX,
            0,
            0,
            0,
            weight.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            quality,
            pitch,
            PCWSTR(face.as_ptr()),
        )
    };
    let font = new(ANTIALIASED_QUALITY);
    if font.0.is_null() {
        None
    } else {
        Some(Font(font))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qlr_core::sheet::{Cell, CellStyle, Sheet};

    /// 布局纯函数：0 / 极小 / 正常值都不许 panic、不许溢出。
    #[test]
    fn visible_lines_handles_boundaries() {
        assert_eq!(visible_lines(0), 0);
        assert_eq!(visible_lines(1), 0);
        assert_eq!(visible_lines(2 * PAD_Y as u32), 0);
        assert_eq!(visible_lines(2 * PAD_Y as u32 + 1), 0);
        assert_eq!(visible_lines(2 * PAD_Y as u32 + SNAPSHOT_LINE_H as u32), 1);
        // 220×160 的卡片：可用高 144、行高 18 → 8 行（1.15.17 前是 16 行高、9 行）
        assert_eq!(visible_lines(160), 8);
        // 极大值不能溢出 usize/i64
        assert!(visible_lines(u32::MAX) > 0);
    }

    #[test]
    fn visible_columns_handles_boundaries() {
        assert_eq!(visible_columns(0), 0);
        assert_eq!(visible_columns(PAD_X as u32), 0);
        assert_eq!(visible_columns(PAD_X as u32 + SNAP_COL_W as u32), 1);
        // 220 宽的卡片：可用宽 210 → 2 列
        assert_eq!(visible_columns(220), 2);
        assert!(visible_columns(u32::MAX) > 0);
    }

    #[test]
    fn sheet_rows_leave_room_for_header_band() {
        assert_eq!(visible_sheet_rows(0), 0);
        assert_eq!(visible_sheet_rows(SNAP_HEADER_H as u32), 0);
        assert_eq!(
            visible_sheet_rows(SNAP_HEADER_H as u32 + SNAP_ROW_H as u32),
            1
        );
        // 160 - 18 = 142 → 7 行
        assert_eq!(visible_sheet_rows(160), 7);
    }

    #[test]
    fn column_labels_follow_excel_letters() {
        assert_eq!(column_label(0), "A");
        assert_eq!(column_label(25), "Z");
        assert_eq!(column_label(26), "AA");
        assert_eq!(column_label(27), "AB");
        assert_eq!(column_label(51), "AZ");
        assert_eq!(column_label(52), "BA");
        assert_eq!(column_label(701), "ZZ");
    }

    #[test]
    fn clip_chars_counts_chars_not_bytes() {
        assert_eq!(clip_chars("abcdef", 3), "abc");
        assert_eq!(clip_chars("abcdef", 0), "");
        assert_eq!(clip_chars("abcdef", 99), "abcdef");
        // 多字节字符不能切成半个
        assert_eq!(clip_chars("中文测试", 2), "中文");
    }

    /// 文本快照：返回 Some、尺寸一致、长度 = w*h*4、且确实画了东西（非全白）。
    ///
    /// 需要能拿屏幕 DC 的桌面会话；CI/无桌面下若 `render_to_bgra` 拿不到 DC，
    /// 这条会失败——那时把它和下面的表格用例一起加 `#[ignore]`，
    /// 跑法：`cargo test -p qlr-platform -- --ignored`（需真实桌面会话）。
    #[test]
    fn text_snapshot_renders_non_white_pixels() {
        let lines: Vec<String> = vec![
            "# 标题".to_string(),
            "正文一行：Hello, QuickLook!".to_string(),
            "> 引用".to_string(),
        ];
        let (w, h) = (160u32, 64u32);
        let out = text_snapshot(&lines, None, false, w, h);
        let Some((ow, oh, pixels)) = out else {
            panic!("text_snapshot 返回 None（无桌面会话时属环境限制）");
        };
        assert_eq!((ow, oh), (w, h));
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let non_white = pixels
            .chunks_exact(4)
            .filter(|p| p[0] != 0xFF || p[1] != 0xFF || p[2] != 0xFF)
            .count();
        assert!(non_white > 0, "文本快照是全白的，什么都没画上");
    }

    /// `styles` 比 `lines` 短/长都不许 panic（越界按正文处理）。
    #[test]
    fn text_snapshot_tolerates_short_styles() {
        let lines: Vec<String> = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let styles = [1u8]; // 只有第一行的样式
        let out = text_snapshot(&lines, Some(&styles), false, 120, 80);
        assert!(out.is_some());
        // 空行列表：返回 None（调用方不弹卡片），且绝不进 DrawTextW
        assert!(text_snapshot(&[], None, false, 120, 80).is_none());
        // 高度小到放不下一行：None
        assert!(text_snapshot(&lines, None, false, 120, 10).is_none());
        // 宽度小到没有字符预算：None（否则 DrawTextW 会收到空串，CONVENTIONS #1）
        assert!(text_snapshot(&lines, None, false, 5, 40).is_none());
    }

    /// 表格快照：直接构造 `SheetDoc`，断言尺寸/长度/非白。
    #[test]
    fn sheet_snapshot_renders_non_white_pixels() {
        let mut doc = SheetDoc::default();
        doc.sheets.push(Sheet {
            name: "t".to_string(),
            cols: 3,
            rows: 3,
            col_widths: vec![96, 96, 96],
            row_heights: vec![20, 20, 20],
            cells: vec![
                Cell {
                    row: 0,
                    col: 0,
                    text: "名称".to_string(),
                    style: CellStyle::default(),
                    numeric: false,
                    data_bar: None,
                },
                Cell {
                    row: 1,
                    col: 1,
                    text: "12345".to_string(),
                    style: CellStyle::default(),
                    numeric: true,
                    data_bar: None,
                },
            ],
            merges: Vec::new(),
            frozen_rows: 0,
            frozen_cols: 0,
        });
        let (w, h) = (220u32, 100u32);
        let Some((ow, oh, pixels)) = sheet_snapshot(&doc, w, h) else {
            panic!("sheet_snapshot 返回 None（无桌面会话时属环境限制）");
        };
        assert_eq!((ow, oh), (w, h));
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let non_white = pixels
            .chunks_exact(4)
            .filter(|p| p[0] != 0xFF || p[1] != 0xFF || p[2] != 0xFF)
            .count();
        assert!(non_white > 0, "表格快照是全白的，什么都没画上");
    }

    /// 空工作簿 / 空表：返回 None，不 panic。
    #[test]
    fn sheet_snapshot_rejects_empty_document() {
        assert!(sheet_snapshot(&SheetDoc::default(), 220, 100).is_none());
        let mut doc = SheetDoc::default();
        doc.sheets.push(Sheet::default());
        assert!(sheet_snapshot(&doc, 220, 100).is_none());
    }
}
