//! 顶栏与按钮 —— 从 window.rs 纯搬家拆出（2026-11-04）。
//!
//! 每块只多一行 `use super::*;`，函数体一字未改。

use super::*;
use windows::Win32::Graphics::Gdi::{
    Arc, CreatePen, CreateSolidBrush, DeleteObject, Ellipse, PS_NULL, PS_SOLID, Rectangle,
    RoundRect, SelectObject,
};

/// 顶栏高度（像素）。
pub fn chrome_height() -> i32 {
    dpi::px(30)
}

/// 顶栏底色：黑色。浅色内容区上面压一条黑边，一眼就是"这是预览器的框"。
pub const CHROME_BG_RGB: u32 = 0x0020_2020;

/// 顶栏主文字色。
pub const CHROME_FG_RGB: u32 = 0x00E8_E8E8;

/// 顶栏里"悬停提示"气泡的底色。
pub const CHROME_HINT_RGB: u32 = 0x0028_2828;

/// 顶栏按钮的悬停底色。
pub const CHROME_HOVER_RGB: u32 = 0x003C_3C3C;

/// 页码输入框的底色与边框。
pub const CHROME_BOX_RGB: u32 = 0x0032_3232;

pub const CHROME_BOX_BORDER_RGB: u32 = 0x005C_5C5C;

/// "阻止关闭"按钮开启后的底色（暗琥珀，和悬停灰一眼区分）。
pub const CHROME_PIN_RGB: u32 = 0x0050_4520;

/// 顶栏右侧每个按钮的宽度。
pub fn chrome_button_w() -> i32 {
    dpi::px(38)
}

/// PDF 页码框宽度。
pub fn page_box_w() -> i32 {
    dpi::px(84)
}

/// 顶栏上可以点的三个按钮。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChromeButton {
    /// 缩小正文字号（仅文本 / Office 顶栏显示，见 [`Chrome::zoom`]）。
    ZoomOut,
    /// 放大正文字号（仅文本 / Office 顶栏显示）。
    ZoomIn,
    /// 用系统默认程序打开这个文件（`ShellExecute`）。
    External,
    /// 关闭预览（备用入口：Esc 之外的鼠标路径）。
    Close,
    /// 阻止关闭（1.0.10）：按下后空格/Esc 都关不掉这个窗口，且**不能取消**
    /// （用户原话"不能取消阻止关闭"——防误触，开着就是开着，关窗可以走 × 或托盘）。
    Pin,
}

/// PDF 页码框：正常显示 `current / total`，`editing` 有值时显示正在输入的数字。
pub struct PageBox<'a> {
    pub current: u32,
    pub total: u32,
    pub editing: Option<&'a str>,
}

/// 顶栏内容（四种格式共用同一套结构）。
pub struct Chrome<'a> {
    /// 左侧标题（文件名）。
    pub title: &'a str,
    /// PDF 才有的页码框。
    pub page: Option<PageBox<'a>>,
    /// 鼠标停在哪个按钮上（决定按钮底色）。
    pub hover: Option<ChromeButton>,
    /// 悬停提示文字（画在按钮下方的小气泡里）。
    pub hint: Option<&'a str>,
    /// 一次性提示（1.7.4）：画在顶栏右侧的气泡里，由壳层计时清掉。
    /// 目前用于"已是最后一页/第一页"这类翻页反馈（系统预览处理器自己没有这个概念）。
    pub toast: Option<&'a str>,
    /// "阻止关闭"是否已开启（开启了就给按钮上高亮底色，用户能看出窗口被锁住）。
    pub pinned: bool,
    /// 是否显示"缩小 / 放大"两个字号按钮（文本 / Office 才显示；图片/PDF 不需要）。
    pub zoom: bool,
    /// 顶栏自动隐藏（2026-12-13）：`true` = 当前顶栏收起，内容铺满整个客户区，不画任何顶栏。
    pub compact: bool,
    /// 顶栏"浮层"模式（2026-12-13）：`true` = 顶栏画在内容之上、不挤占内容区，
    /// 收起/浮出只改变顶栏自己，内容的其它边一律不动（对齐 PotPlayer 的手感）。
    pub overlay: bool,
}

/// 顶栏各块的位置。绘制与命中测试都从 [`chrome_rects`] 取，避免两处各算一遍。
pub struct ChromeRects {
    /// 扣掉顶栏后的内容区。
    pub content: RECT,
    pub page: RECT,
    pub external: RECT,
    pub close: RECT,
    pub pin: RECT,
}

/// 由客户区算出顶栏各块的位置（纯函数，便于单测）。
pub fn chrome_rects(rc: RECT) -> ChromeRects {
    let close = RECT {
        left: rc.right - chrome_button_w(),
        top: rc.top,
        right: rc.right,
        bottom: rc.top + chrome_height(),
    };
    let external = RECT {
        left: close.left - chrome_button_w(),
        right: close.left,
        top: rc.top,
        bottom: rc.top + chrome_height(),
    };
    // 页码框在最左、紧跟"阻止关闭"（锁）；两者都离 × 远一点，避免点错。
    let pin = RECT {
        left: external.left - chrome_button_w(),
        top: rc.top,
        right: external.left,
        bottom: rc.top + chrome_height(),
    };
    let page = RECT {
        left: pin.left - 10 - page_box_w(),
        top: rc.top + 5,
        right: pin.left - 10,
        bottom: rc.top + chrome_height() - 5,
    };
    ChromeRects {
        content: RECT {
            left: rc.left,
            top: rc.top + chrome_height(),
            right: rc.right,
            bottom: rc.bottom,
        },
        page,
        external,
        close,
        pin,
    }
}

/// 文本 / Office 顶栏的"缩小 / 放大"两个字号按钮位置，返回 `(缩小, 放大)`。
///
/// 贴在页码框左边（`has_page` 为真时）或"锁"按钮左边（无页码时）。两者紧挨成一
/// 组，跟右侧那排图标按钮区分开。绘制与命中测试共用本函数，避免各算一遍。
pub fn chrome_zoom_rects(rc: RECT, has_page: bool) -> (RECT, RECT) {
    let rects = chrome_rects(rc);
    let base_left = if has_page {
        rects.page.left
    } else {
        rects.pin.left
    };
    let right_edge = base_left - dpi::px(6);
    let zoom_in = RECT {
        left: right_edge - chrome_button_w(),
        top: rc.top,
        right: right_edge,
        bottom: rc.top + chrome_height(),
    };
    let zoom_out = RECT {
        left: zoom_in.left - chrome_button_w(),
        top: rc.top,
        right: zoom_in.left,
        bottom: rc.top + chrome_height(),
    };
    (zoom_out, zoom_in)
}

/// 只重画顶栏那一条，**内容区一个像素都不碰**（1.7.6）。
///
/// 用途：换文件时把内容区"冻"在上一帧，等新内容真的画出来再覆盖。中间那一两百毫秒
/// （Office 预览要跨进程 `DoPreview`）如果把整窗重画一遍，用户会看到"占位文字页"闪一下——
/// 这就是用户说的"Office 切换割裂感最重"。
///
/// 之所以"不碰就冻得住"：窗口类的背景刷是空的，`WM_ERASEBKGND` 又返回 1（不擦除），
/// 所以没画到的像素保持原样（位图通道当年就是靠这个避免闪烁）。
pub fn paint_chrome_strip(hwnd: HWND, chrome: &Chrome<'_>) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        let rc = client_rect(hwnd);
        paint_chrome(hdc, rc, chrome);
        let _ = EndPaint(hwnd, &ps);
    }
}

/// 把顶栏画到一块离屏 32bpp DIB，返回 `(宽, 高, BGRA)`，给 GPU 图片层当纹理贴上去。
/// 只看 `chrome.compact` 为 false 的当前这一帧：顶栏本来就用 `paint_chrome` 画，
/// 这里只是换一个 HDC，保证两块绘制永远同一套像素。
pub fn chrome_to_bgra(hwnd: HWND, chrome: &Chrome<'_>) -> Option<(u32, u32, Vec<u8>)> {
    if chrome.compact {
        return None;
    }
    let rc = client_rect(hwnd);
    let w = (rc.right - rc.left).max(1);
    let h = chrome_height().max(1);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let mut info = windows::Win32::Graphics::Gdi::BITMAPINFO::default();
        info.bmiHeader.biSize =
            core::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = windows::Win32::Graphics::Gdi::BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        let bmp = match windows::Win32::Graphics::Gdi::CreateDIBSection(
            Some(mem),
            &info,
            windows::Win32::Graphics::Gdi::DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        ) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return None;
            }
        };
        let old = SelectObject(mem, bmp.into());
        paint_chrome(
            mem,
            RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            chrome,
        );
        let _ = windows::Win32::Graphics::Gdi::GdiFlush();
        let len = (w as usize) * (h as usize) * 4;
        let out = std::slice::from_raw_parts(bits as *const u8, len).to_vec();
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        Some((w as u32, h as u32, out))
    }
}

/// 画顶栏，返回扣掉顶栏后的内容区。
pub fn paint_chrome(hdc: HDC, rc: RECT, chrome: &Chrome<'_>) -> RECT {
    // 自动隐藏生效且当前收起：不画顶栏，内容区 = 整个客户区。
    if chrome.compact {
        return rc;
    }
    let overlay = chrome.overlay;
    let rects = chrome_rects(rc);
    let band = RECT {
        left: rc.left,
        top: rc.top,
        right: rc.right,
        bottom: rc.top + chrome_height(),
    };
    fill_solid(hdc, band, CHROME_BG_RGB);

    // 标题右边界：有页码框才让位，没有就一路顶到"锁"按钮左边 12px。
    // 1.7.4 修：以前**无条件**按页码框的位置收，非 PDF（Office/图片/文本）白扣
    // 94+10+12 ≈ 116px —— 窄窗里长文件名必被 `DT_END_ELLIPSIS` 截成半截，
    // 240px 宽的窗口甚至算出反向矩形（`right < left`，DrawTextW 什么都不画）。
    // 缩放按钮（仅文本/Office）：两个按钮挂在页码框（无页码则锁按钮）左侧。
    let zoom_rects = if chrome.zoom {
        Some(chrome_zoom_rects(rc, chrome.page.is_some()))
    } else {
        None
    };
    let title_right = if let Some((zoom_out, _)) = zoom_rects {
        zoom_out.left - 12
    } else if chrome.page.is_some() {
        rects.page.left - 12
    } else {
        rects.pin.left - 12
    };
    let title = RECT {
        left: rc.left + 14,
        top: band.top,
        // 再窄也留 10px：反向矩形是"整条标题消失"，比截断难查得多。
        right: title_right.max(rc.left + 24),
        bottom: band.bottom,
    };
    draw_line(
        hdc,
        title,
        chrome.title,
        TextStyle::Normal,
        CHROME_FG_RGB,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
    );

    if let Some(page) = &chrome.page {
        fill_solid(hdc, rects.page, CHROME_BOX_RGB);
        frame_solid(hdc, rects.page, CHROME_BOX_BORDER_RGB);
        let label = match page.editing {
            // 正在输入：光标用 `|` 顶替，用户一眼看出"这里可以打字"。
            Some(text) => format!("{text}|"),
            None => format!("{} / {}", page.current, page.total),
        };
        draw_line(
            hdc,
            rects.page,
            &label,
            TextStyle::Code,
            CHROME_FG_RGB,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }

    if let Some((zoom_out, zoom_in)) = zoom_rects {
        for (button, rect, glyph) in [
            (ChromeButton::ZoomOut, zoom_out, "-"),
            (ChromeButton::ZoomIn, zoom_in, "+"),
        ] {
            if chrome.hover == Some(button) {
                fill_solid(hdc, rect, CHROME_HOVER_RGB);
            }
            draw_line(
                hdc,
                rect,
                glyph,
                TextStyle::Normal,
                CHROME_FG_RGB,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
        }
    }

    for (button, rect, glyph) in [
        (ChromeButton::Pin, rects.pin, ""),
        (ChromeButton::External, rects.external, "↗"),
        (ChromeButton::Close, rects.close, "×"),
    ] {
        // 锁按钮的底色表示"锁定状态"而不是悬停（开着就一直亮着）。
        let bg = if chrome.hover == Some(button) {
            fill_solid(hdc, rect, CHROME_HOVER_RGB);
            CHROME_HOVER_RGB
        } else if button == ChromeButton::Pin && chrome.pinned {
            fill_solid(hdc, rect, CHROME_PIN_RGB);
            CHROME_PIN_RGB
        } else {
            CHROME_BG_RGB
        };
        if button == ChromeButton::Pin {
            // 画一把真正的锁（矢量），不再拿汉字"锁"当图标。
            draw_pin_lock(hdc, rect, CHROME_FG_RGB, bg, chrome.pinned);
        } else {
            draw_line(
                hdc,
                rect,
                glyph,
                TextStyle::Normal,
                CHROME_FG_RGB,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
        }
    }

    // 悬停提示：见 [`paint_hint`]。这里先画一次（单通道调用方直接就有提示），
    // 多通道（列表/文本/位图）在内容画完之后还会再补一次，保证它压在最上层。
    paint_hint(hdc, rc, chrome);

    // 一次性提示（1.7.4）：画在顶栏右侧、贴着"锁"左边的气泡，1.2s 后由壳层清掉。
    // 为什么不复用上面那个悬停气泡：那个贴在按钮下方、会压在内容上；翻页提示
    // 需要"扫一眼就有"，放在顶栏里既不挡内容也不用等鼠标。
    if let Some(toast) = chrome.toast.filter(|t| !t.is_empty()) {
        let text_w = measure_line(hdc, toast, TextStyle::Normal);
        let width = text_w + 18;
        let right = rects.pin.left - 6;
        let bubble = RECT {
            // 允许盖住标题右端：标题本来就是"看一眼就知道是什么文件"，
            // 提示只有 1.2s，压一下不影响；不让盖的话窄窗里会挤成 0 宽（踩过）。
            left: (right - width).max(rc.left + 60),
            top: rc.top + 5,
            right,
            bottom: rc.top + chrome_height() - 5,
        };
        fill_solid(hdc, bubble, CHROME_BOX_RGB);
        frame_solid(hdc, bubble, CHROME_BOX_BORDER_RGB);
        draw_line(
            hdc,
            bubble,
            toast,
            TextStyle::Normal,
            CHROME_FG_RGB,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }

    if overlay {
        // 浮层模式：顶栏压在内容之上，内容区仍是整块客户区，其它方向不位移。
        return rc;
    }
    rects.content
}

/// 浮层模式下正文铺满客户区后，**在同一 DC 上补画一次顶栏**（1.15.10）。
///
/// 历史 bug：`paint_bitmap_at` / `paint_bitmap_fit` / `paint_bitmap_scaled` /
/// `paint_video_full` 都是先 `paint_chrome` 再把内容铺满整块客户区。普通模式下内容区
/// 被顶栏扣掉，互不干扰；但自动隐藏开启且顶栏展开时是浮层模式（`overlay=true`），
/// `paint_chrome` 返回的仍是**整块客户区**，正文会把刚画的顶栏整条盖掉——
/// 用户看到的现象就是"图片/PDF 的顶栏不显示，但视频正常"（视频走 mpv 子窗口、裁顶）。
/// 收起态（`compact`）本来就不画顶栏，这里也不补画。
pub fn repaint_chrome_overlay(hdc: HDC, rc: RECT, chrome: &Chrome<'_>) {
    if chrome.overlay && !chrome.compact {
        paint_chrome(hdc, rc, chrome);
        return;
    }
    // 非浮层模式：顶栏在内容之前就画过了，而悬停提示的气泡贴在顶栏下沿、正好落在
    // **内容区**上——内容一画就把气泡盖住（用户报「顶栏的提示被挡在下面」）。
    // 提示必须是画面最上层的东西，所以所有通道（列表/文本/位图/PDF/表格）在收尾时
    // 都调这个函数，这里补画一次气泡即可。
    paint_hint(hdc, rc, chrome);
}

/// 只画顶栏的**悬停提示气泡**（贴在按钮下方、压在内容区上）。
///
/// 自己做而不是用原生 tooltip：`TOOLTIPS_CLASS` 要额外窗口与消息转发，而预览窗本来
/// 就不激活（tooltip 也不一定弹得出来）。
fn paint_hint(hdc: HDC, rc: RECT, chrome: &Chrome<'_>) {
    let (Some(button), Some(hint)) = (chrome.hover, chrome.hint) else {
        return;
    };
    let rects = chrome_rects(rc);
    let anchor = match button {
        ChromeButton::External => rects.external,
        ChromeButton::Close => rects.close,
        ChromeButton::Pin => rects.pin,
        ChromeButton::ZoomIn | ChromeButton::ZoomOut => {
            let (zoom_out, zoom_in) = chrome_zoom_rects(rc, chrome.page.is_some());
            if button == ChromeButton::ZoomIn {
                zoom_in
            } else {
                zoom_out
            }
        }
    };
    let text_w = measure_line(hdc, hint, TextStyle::Normal);
    let width = text_w + 18;
    let left = (anchor.right - width).max(rc.left + 4);
    let bubble = RECT {
        left,
        top: rc.top + chrome_height() + 4,
        right: left + width,
        bottom: rc.top + chrome_height() + 26,
    };
    fill_solid(hdc, bubble, CHROME_HINT_RGB);
    frame_solid(hdc, bubble, CHROME_BOX_BORDER_RGB);
    draw_line(
        hdc,
        bubble,
        hint,
        TextStyle::Normal,
        CHROME_FG_RGB,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
}

/// 画"阻止关闭/锁定"按钮上的**锁形图标**（矢量，替代原来的汉字"锁"）。
///
/// `bg` 是当前按钮底色：钥匙孔用底色"掏空"，这样在悬停灰/锁定琥珀上都干净。
/// `locked` 决定锁梁闭合程度：未锁画偏右的开口梁（提示"可点"），已锁画闭合梁。
fn draw_pin_lock(hdc: HDC, rect: RECT, fg: u32, bg: u32, locked: bool) {
    unsafe {
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2 + dpi::px(1);
        let body_w = dpi::px(13);
        let body_h = dpi::px(9);
        let bl = cx - body_w / 2;
        let br = cx + body_w / 2;
        let bt = cy - dpi::px(1);
        let bb = bt + body_h;

        // 锁体：填充圆角矩形，无边框。
        let brush = CreateSolidBrush(COLORREF(fg));
        let null_pen = CreatePen(PS_NULL, 0, COLORREF(0));
        let old_b = SelectObject(hdc, brush.into());
        let old_p = SelectObject(hdc, null_pen.into());
        let _ = RoundRect(hdc, bl, bt, br, bb, dpi::px(2), dpi::px(2));
        SelectObject(hdc, old_b);
        SelectObject(hdc, old_p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(null_pen.into());

        // 锁梁：半圆（GDI `Arc` 用当前画笔画描边）。
        let shackle_w = dpi::px(8);
        let shackle_h = dpi::px(6);
        let shift = if locked { 0 } else { dpi::px(3) };
        let sl = cx - shackle_w / 2 + shift;
        let sr = cx + shackle_w / 2 + shift;
        let s_top = bt - shackle_h;
        let s_bot = bt + shackle_h;
        let pen_w = dpi::px(2).max(1);
        let arc_pen = CreatePen(PS_SOLID, pen_w, COLORREF(fg));
        let old_p2 = SelectObject(hdc, arc_pen.into());
        // 从"右中"(sr,bt) 逆时针经顶部到"左中"(sl,bt)：只画上半圈。
        let _ = Arc(hdc, sl, s_top, sr, s_bot, sr, bt, sl, bt);
        SelectObject(hdc, old_p2);
        let _ = DeleteObject(arc_pen.into());

        // 钥匙孔：小圆 + 竖槽，用底色掏空。
        let kr = dpi::px(2);
        let key_cy = bt + body_h / 2 - dpi::px(1);
        let key_brush = CreateSolidBrush(COLORREF(bg));
        let key_pen = CreatePen(PS_NULL, 0, COLORREF(0));
        let kb = SelectObject(hdc, key_brush.into());
        let kp = SelectObject(hdc, key_pen.into());
        let _ = Ellipse(hdc, cx - kr, key_cy - kr, cx + kr, key_cy + kr);
        let _ = Rectangle(
            hdc,
            cx - dpi::px(1),
            key_cy,
            cx + dpi::px(1),
            bb - dpi::px(2),
        );
        SelectObject(hdc, kb);
        SelectObject(hdc, kp);
        let _ = DeleteObject(key_brush.into());
        let _ = DeleteObject(key_pen.into());
    }
}
