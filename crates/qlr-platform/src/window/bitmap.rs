//! 位图绘制 —— 从 window.rs 纯搬家拆出（2026-11-04）。
//!
//! 每块只多一行 `use super::*;`，函数体一字未改。

use super::*;

/// 把整张位图**等比拉伸**铺进客户区（1.0.5 的缩放预览）。
///
/// 为什么需要它：缩放时窗口尺寸是立刻能改的，但"按新尺寸重新光栅化"是要花时间的
/// （PDF 一页几十毫秒，拖动时每一帧都重渲染就会一顿一顿）。所以拖动期间先把**旧位图
/// 拉伸**铺上新窗口——画面立刻跟着手走，松手后再渲染一张清晰的换上。
/// 拉伸只是画一次，GDI 由显卡搬，不占渲染线程。
/// 把一张 BGRA 位图**等比**铺进内容区（1.7.8，图片专用）。
///
/// 为什么需要：用户要求"图片缩放定死长宽比，只支持等比缩放"——之前窗口一拉宽，
/// 画面就被横向拉伸（人物变胖）。这里按 `min(cw/w, ch/h)` 算缩放比、居中摆放，
/// 四周留我们的底色（图片本来就有留白，观感上是"适应窗口"而不是"黑边"）。
pub fn paint_bitmap_fit(
    hwnd: HWND,
    width: u32,
    height: u32,
    bgra: &[u8],
    chrome: Option<&Chrome<'_>>,
    reserve_bar: bool,
) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        let rc = client_rect(hwnd);
        // 双缓冲：先画进内存位图，最后一次性上屏，避免大图逐帧贴图时的白底频闪。
        let buf = super::dbuf::acquire(hdc, rc);
        let target = buf.as_ref().map(|b| b.dc()).unwrap_or(hdc);
        let brush = CreateSolidBrush(COLORREF(BITMAP_BACKGROUND_RGB));
        FillRect(target, &rc, brush);
        let _ = DeleteObject(brush.into());

        let content = match chrome {
            Some(spec) => paint_chrome(target, rc, spec),
            None => rc,
        };
        // 视频底部要留出进度条：不留的话每一帧都会把那条盖掉（1.7.9 实测）。
        let content = if reserve_bar {
            video_picture_area(content)
        } else {
            content
        };
        let (cw, ch) = (content.right - content.left, content.bottom - content.top);
        if cw <= 0 || ch <= 0 {
            super::dbuf::blit_and_release(hdc, rc, buf);
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        // 这条路径给图片/文档用，缩小时仍要 HALFTONE 保画质。
        paint_bitmap_fit_dc(target, content, width, height, bgra, false);
        // 浮层模式下内容铺满整块客户区，会把开头画的顶栏盖掉；正文画完补一次。
        if let Some(spec) = chrome {
            repaint_chrome_overlay(target, rc, spec);
        }
        super::dbuf::blit_and_release(hdc, rc, buf);
        let _ = EndPaint(hwnd, &ps);
    }
}

/// 把一张 BGRA 位图等比贴进窗口的内容区（1.7.9：视频逐帧播放用）。
///
/// 和 [`paint_bitmap_fit`] 的区别：这里**不开 `BeginPaint`**，直接 `GetDC` 画完就还。
/// 播放时一秒钟要画二十几帧，走 `BeginPaint/EndPaint` 会把 `WM_PAINT` 的顺序搅乱
/// （画完不 `EndPaint` 就等于没确认更新区）。底色先铺一遍，避免等比缩放留下的
/// 四周空白处残留上一帧的像素。
pub fn paint_bitmap_fit_window(hwnd: HWND, area: RECT, width: u32, height: u32, bgra: &[u8]) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    unsafe {
        let hdc: HDC = GetDC(Some(hwnd));
        if hdc.0.is_null() {
            return;
        }
        let brush = CreateSolidBrush(COLORREF(BITMAP_BACKGROUND_RGB));
        FillRect(hdc, &area, brush);
        let _ = DeleteObject(brush.into());
        paint_bitmap_fit_dc(hdc, area, width, height, bgra, true);
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// 把一张 BGRA 位图等比铺进 `area`（1.7.9：视频逐帧播放要直接画进内存/窗口 DC）。
///
/// 和 [`paint_bitmap_fit`] 同一个口径（`min(cw/w, ch/h)` + 居中），只是不自取 DC、
/// 不开 `BeginPaint`——播放时每帧只有这一块要更新，从 WM_TIMER 里 GetDC 画完即走。
pub fn paint_bitmap_fit_dc(
    hdc: HDC,
    area: RECT,
    width: u32,
    height: u32,
    bgra: &[u8],
    fast_downscale: bool,
) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    let (cw, ch) = (area.right - area.left, area.bottom - area.top);
    if cw <= 0 || ch <= 0 {
        return;
    }
    unsafe {
        let scale = (cw as f32 / width as f32).min(ch as f32 / height as f32);
        let (dw, dh) = (
            ((width as f32 * scale).round() as i32).max(1),
            ((height as f32 * scale).round() as i32).max(1),
        );
        let dx = area.left + (cw - dw) / 2;
        let dy = area.top + (ch - dh) / 2;

        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // 1:1 直贴不需要插值：COLORONCOLOR 省掉逐像素滤波（4K 一帧从十几毫秒降到几毫秒）。
        // 另外**大比例缩小**（任一边缩到一半以下）也走 COLORONCOLOR：HALFTONE 是逐像素
        // 软件滤波，4K→800px 一帧几十毫秒，正是“预览大文件很卡”的主因；视频预览对这点
        // 混叠不敏感，优先保证帧率。只有小比例缩放/放大才用 HALFTONE 保画质。
        // 视频（`fast_downscale`）一律走 COLORONCOLOR：HALFTONE 逐像素滤波在 1080p→窗口
        // 这种“不到 2 倍”的缩放下每帧要十几毫秒，是播放掉帧的主因；视频帧率高，画质让位于帧率。
        let big_downscale = fast_downscale;
        if (dw == width as i32 && dh == height as i32) || big_downscale {
            SetStretchBltMode(hdc, COLORONCOLOR);
        } else {
            SetStretchBltMode(hdc, HALFTONE);
            let _ = SetBrushOrgEx(hdc, 0, 0, None);
        }
        StretchDIBits(
            hdc,
            dx,
            dy,
            dw,
            dh,
            0,
            0,
            width as i32,
            height as i32,
            Some(bgra.as_ptr() as *const core::ffi::c_void),
            &bi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

/// 视频逐帧播放：把「背景 + 画面帧 + 底部进度条」画进同一块离屏缓冲，再一次上屏（1.15.9）。
///
/// 这是 1.7.9 频闪的根因修法：旧路径 `video_paint`（`paint_bitmap_fit_window`，GetDC 直绘
/// 内容区）+ `paint_audio_now`（`paint_audio_bar`，第二次 GetDC 直绘底部条）是**两次上屏**，
/// 且每帧先 `FillRect` 铺白再把帧贴上去——一帧超过 DWM 合成节拍时，桌面合成器会在
/// 「刚铺完白、帧还没贴」的半成品上取一帧，用户看到的就是闪白/频闪（与 `dbuf.rs` 顶部记录的
/// PDF/图片白底频闪同一机制）。
///
/// 现在：申请/复用 `dbuf::VIDEO` 内容区缓冲 → 全部画到内存 DC（局部坐标 0,0 起）→ 一次
/// `BitBlt` 到窗口的 `content` 位置。`content` 用绝对坐标（客户区去掉顶栏后的内容矩形）。
#[allow(clippy::too_many_arguments)]
pub fn paint_video_frame(
    hwnd: HWND,
    content: RECT,
    width: u32,
    height: u32,
    bgra: &[u8],
    pos_ms: u64,
    dur_ms: u64,
    _playing: bool,
) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    let (cw, ch) = (content.right - content.left, content.bottom - content.top);
    if cw <= 0 || ch <= 0 {
        return;
    }
    unsafe {
        let hdc: HDC = GetDC(Some(hwnd));
        if hdc.0.is_null() {
            return;
        }
        let local = RECT {
            left: 0,
            top: 0,
            right: cw,
            bottom: ch,
        };
        let mut buf = super::dbuf::acquire_video(hdc, local);
        // 有缓冲就画进内存 DC（局部坐标）；建不起来退化成直绘窗口 DC（绝对坐标）。
        let (target, area) = match buf.as_ref() {
            Some(b) => (b.dc(), local),
            None => (hdc, content),
        };
        let brush = CreateSolidBrush(COLORREF(VIDEO_BACKGROUND_RGB));
        FillRect(target, &area, brush);
        let _ = DeleteObject(brush.into());
        // 画面只占内容区去掉底部细进度条那一块，进度条单独画——否则每帧都会把条擦掉。
        let pic = video_picture_area(area);
        paint_bitmap_fit_dc(target, pic, width, height, bgra, true);
        // 视频底部只保留进度条（1.15.9），不画时间/键位提示。
        paint_progress_bar_dc(target, area, pos_ms, dur_ms);
        if let Some(b) = buf.take() {
            super::dbuf::blit_and_release_video(hdc, content.left, content.top, cw, ch, Some(b));
        }
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// 视频画面底色（1.15.9）：黑底，与 PotPlayer 一致——等比缩放/贴边时露出的边缘是黑的，
/// 不会像白底那样在“撑满屏幕”时出现一圈白边。
pub const VIDEO_BACKGROUND_RGB: u32 = 0x0000_0000;

/// 视频整窗重画（1.15.9）：顶栏 + 画面 + 底部进度条在**同一次** `BeginPaint` 离屏缓冲里合成，
/// 供滚轮缩放 / 改变窗口尺寸后调用。只重画内容（`paint_video_frame`）会留下旧顶栏像素 → 重影。
#[allow(clippy::too_many_arguments)]
pub fn paint_video_full(
    hwnd: HWND,
    chrome: &Chrome<'_>,
    width: u32,
    height: u32,
    bgra: &[u8],
    pos_ms: u64,
    dur_ms: u64,
) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        let rc = client_rect(hwnd);
        // 诊断（1.15.13）：`BeginPaint` 返回的 DC **被裁到更新区**，即便在 `WM_SIZE` /
        // 滚轮缩放里主动调用也一样。整窗 Blit 只有落在更新区里的部分会上屏，其余保持旧像素
        // ——「顶栏/进度条残影 + 半新半旧」的观感就是从这里来的。日志把裁剪矩形记下来，
        // 别靠猜（`clip` = GetClipBox，`paint` = 更新区的外接矩形）。
        let mut clip = RECT::default();
        let _ = GetClipBox(hdc, &mut clip);
        qlr_core::log_debug!(
            "video",
            "PAINT_VIDEO t={} paint=({},{},{},{}) clip=({},{},{},{}) client={}x{}",
            now_ms(),
            ps.rcPaint.left,
            ps.rcPaint.top,
            ps.rcPaint.right,
            ps.rcPaint.bottom,
            clip.left,
            clip.top,
            clip.right,
            clip.bottom,
            rc.right - rc.left,
            rc.bottom - rc.top
        );
        let buf = super::dbuf::acquire(hdc, rc);
        let target = buf.as_ref().map(|b| b.dc()).unwrap_or(hdc);
        let brush = CreateSolidBrush(COLORREF(VIDEO_BACKGROUND_RGB));
        FillRect(target, &rc, brush);
        let _ = DeleteObject(brush.into());
        let content = paint_chrome(target, rc, chrome);
        let pic = video_picture_area(content);
        paint_bitmap_fit_dc(target, pic, width, height, bgra, true);
        paint_progress_bar_dc(target, content, pos_ms, dur_ms);
        // 浮层模式下画面从客户区顶端铺下来，会盖掉顶栏；正文画完补一次。
        repaint_chrome_overlay(target, rc, chrome);
        super::dbuf::blit_and_release(hdc, rc, buf);
        let _ = EndPaint(hwnd, &ps);
    }
}

/// 视频「外壳」重画（1.15.9，libmpv 后端）：顶栏 + 底色（+ 可选进度条），**不画视频像素**
/// ——画面由 libmpv 的子窗口自己渲染，父窗口只需把顶栏与进度条画出来。
///
/// **进度条只有一条**（1.15.15）：`draw_bar=false` 表示这条由 DComp 浮层
/// （`strip_layer`）画，GDI 这边只铺底色与顶栏。两个通道都画时，只要窗口几何有一次不同步
/// （滚轮缩放、换文件重建窗口），屏幕上就会同时出现两条进度条。
///
/// **不用 `BeginPaint`（1.15.13）**：它的 DC 被裁到窗口更新区，而我们改窗口尺寸时更新区常常
/// 是空的（滚轮缩放还主动 `WM_SETREDRAW(FALSE)` 丢弃失效区域）→ 整窗 Blit 一个像素都落不下，
/// 屏幕上就留着旧顶栏 / 旧进度条，新露出来的窗口区域则透出底下的窗口。实测日志里滚动一档
/// 连发 3 次重画、前两次 `clip=(0,0,0,0)`。改成 `GetDC` 直接画整窗（不受更新区裁剪），
/// 画完 `ValidateRect` 把更新区收掉，语义就是"整窗立刻重画一次"。
pub fn paint_video_shell(
    hwnd: HWND,
    chrome: &Chrome<'_>,
    pos_ms: u64,
    dur_ms: u64,
    draw_bar: bool,
) {
    unsafe {
        let hdc: HDC = GetDC(Some(hwnd));
        if hdc.0.is_null() {
            return;
        }
        let rc = client_rect(hwnd);
        let buf = super::dbuf::acquire(hdc, rc);
        let target = buf.as_ref().map(|b| b.dc()).unwrap_or(hdc);
        let brush = CreateSolidBrush(COLORREF(VIDEO_BACKGROUND_RGB));
        let mut clip = RECT::default();
        let _ = GetClipBox(hdc, &mut clip);
        qlr_core::log_debug!(
            "video",
            "PAINT_SHELL t={} clip=({},{},{},{}) client={}x{} bar={}",
            now_ms(),
            clip.left,
            clip.top,
            clip.right,
            clip.bottom,
            rc.right - rc.left,
            rc.bottom - rc.top,
            if draw_bar { 1 } else { 0 }
        );
        FillRect(target, &rc, brush);
        let _ = DeleteObject(brush.into());
        let content = paint_chrome(target, rc, chrome);
        // 进度条只由**一个**通道画（1.15.15）：浮层（DComp）在就交给浮层，GDI 这里连条都不画。
        // 两个通道各画一条时，只要几何有一次不同步（滚轮缩放改窗口宽高、换文件重建窗口），
        // 屏幕上就会出现两条进度条；把 GDI 这条去掉，重复就不可能再出现。
        // 浮层不可用时（老系统 / D3D 建不起来）仍然走 GDI，行为不变。
        if draw_bar {
            paint_progress_bar_dc(target, content, pos_ms, dur_ms);
        }
        super::dbuf::blit_and_release(hdc, rc, buf);
        ReleaseDC(Some(hwnd), hdc);
        // 更新区必须自己收掉：不用 BeginPaint/EndPaint 就没人替它收，否则消息泵会一直重发 WM_PAINT。
        let _ = windows::Win32::Graphics::Gdi::ValidateRect(Some(hwnd), None);
    }
}

pub fn paint_bitmap_scaled(
    hwnd: HWND,
    width: u32,
    height: u32,
    bgra: &[u8],
    chrome: Option<&Chrome<'_>>,
) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }

        let rc = client_rect(hwnd);
        // 双缓冲：先画进内存位图，最后一次性上屏，避免大图逐帧贴图时的白底频闪。
        let buf = super::dbuf::acquire(hdc, rc);
        let target = buf.as_ref().map(|b| b.dc()).unwrap_or(hdc);
        let brush = CreateSolidBrush(COLORREF(BITMAP_BACKGROUND_RGB));
        FillRect(target, &rc, brush);
        let _ = DeleteObject(brush.into());

        let content = match chrome {
            Some(spec) => paint_chrome(target, rc, spec),
            None => rc,
        };
        let (cw, ch) = (content.right - content.left, content.bottom - content.top);
        if cw <= 0 || ch <= 0 {
            super::dbuf::blit_and_release(hdc, rc, buf);
            let _ = EndPaint(hwnd, &ps);
            return;
        }
        // 直接铺满内容区：预览帧本来就是"等清晰帧"的临时替代，宁可差一点比例，
        // 也不能在四周露出一圈底色（那和"黑边"是同一种观感缺陷）。
        let (dw, dh) = (cw, ch);
        let (dx, dy) = (content.left, content.top);

        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // 1:1 铺满（缩放预览帧尺寸正好等于内容区）就不需要插值：COLORONCOLOR 快得多。
        if dw == width as i32 && dh == height as i32 {
            SetStretchBltMode(target, COLORONCOLOR);
        } else {
            SetStretchBltMode(target, HALFTONE);
            let _ = SetBrushOrgEx(target, 0, 0, None);
        }
        StretchDIBits(
            target,
            dx,
            dy,
            dw,
            dh,
            0,
            0,
            width as i32,
            height as i32,
            Some(bgra.as_ptr() as *const core::ffi::c_void),
            &bi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );

        // 浮层模式下内容铺满整块客户区，会把开头画的顶栏盖掉；正文画完补一次。
        if let Some(spec) = chrome {
            repaint_chrome_overlay(target, rc, spec);
        }
        super::dbuf::blit_and_release(hdc, rc, buf);
        let _ = EndPaint(hwnd, &ps);
    }
}

/// 把一张 BGRA 位图等比居中贴到窗口客户区（不放大）。
///
/// 用 `StretchDIBits` 而不是 D3D11：这是 A8.5 的装载裁剪选择——零额外 dll、零 GPU 依赖，
/// 大图拖动掉帧的问题等 T2（A9.1）再换 flip 模型。`HALFTONE` + `SetBrushOrgEx(0,0)`
/// 是 `StretchDIBits` 的经典搭配，否则缩放会出现条纹。
pub fn paint_bitmap(hwnd: HWND, width: u32, height: u32, bgra: &[u8]) {
    paint_bitmap_at(hwnd, width, height, bgra, 0, 0, None, false, None);
}

/// 画位图，但按 offset 裁剪左上角（放大后用方向键平移时用）。
///
/// 语义：
/// - 位图某一维**不大于**客户区 → 该维铺满（和 fit 行为一致，留白是底色）；
/// - 位图某一维**大于**客户区 → 从 offset 处开始裁出客户区大小的一块，
///   offset 会被夹到 [0, 位图尺寸 - 客户区尺寸]，所以平移不会拖出黑边。
///
/// `header` 有值时先在顶部画一条状态条（PDF 显示页码），内容区从状态条下方开始。
///
/// 放大时**不改绘制缩放**，而是让渲染线程按放大后的像素尺寸重新出图（1:1 上屏），
/// 这样放大看到的是重新光栅化的清晰图，不是把位图拉伸。
#[allow(clippy::too_many_arguments)]
pub fn paint_bitmap_at(
    hwnd: HWND,
    width: u32,
    height: u32,
    bgra: &[u8],
    offset_x: i32,
    offset_y: i32,
    chrome: Option<&Chrome<'_>>,
    fill: bool,
    overlay: Option<&dyn Fn(HDC, RECT)>,
) {
    if width == 0 || height == 0 || bgra.len() < (width as usize * height as usize * 4) {
        return;
    }
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        if hdc.0.is_null() {
            let _ = EndPaint(hwnd, &ps);
            return;
        }

        let rc = client_rect(hwnd);
        // 双缓冲：先画进内存位图，最后一次性上屏，避免大图逐帧贴图时的白底频闪。
        let buf = super::dbuf::acquire(hdc, rc);
        let target = buf.as_ref().map(|b| b.dc()).unwrap_or(hdc);
        // 显示位图时亚克力是关掉的，而窗口类背景刷是空的（为了在文字状态下透出模糊），
        // 所以这里必须自己刷一层实色背景，否则图片四周的留白会露出桌面。
        let brush = CreateSolidBrush(COLORREF(BITMAP_BACKGROUND_RGB));
        FillRect(target, &rc, brush);
        let _ = DeleteObject(brush.into());

        let content = match chrome {
            Some(spec) => paint_chrome(target, rc, spec),
            None => rc,
        };
        let (cw, ch) = (content.right - content.left, content.bottom - content.top);
        let (bw, bh) = (width as i32, height as i32);

        // 每一维独立决策：比客户区大就裁（可平移），小就**拉伸铺满**。
        //
        // 为什么要铺满而不是居中：渲染器按内容的宽高比取整，出来的位图经常比客户区
        // 少 1 px（实测 `render=734x1040` 却是 `bitmap 734x1039`）。居中绘制会在
        // 上下各留半像素，合成一条深色细线——用户看到的就是"pdf 缩小后有一点黑边"。
        // 差 1 px 的拉伸肉眼看不出来，却能把那条线彻底抹掉。
        //
        // 1.8.3：但"少一大截"是另一回事。PDF 页面有自己的宽高比，比内容区矮几十像素
        // 是**正常留白**；把它拉伸到铺满则是每帧整张重采样（HALFTONE），页面还会
        // 被纵向拉长几毫米。所以只有"差几像素"才铺满，差得多就居中 1:1（不重采样）。
        const FILL_SLACK: i32 = 4;
        // `fill=true`（图片方案B）：小于内容区的维度也**拉伸铺满**，不居中留白——白边上屏的
        // 根治手段；裁剪分支（位图大于内容区，放大后平移）两种模式都保留。
        let (dw, dx, sx, sw) = if bw > cw {
            let pan = offset_x.clamp(0, bw - cw);
            // 坑：本函数的 DIB 是 top-down（biHeight 取负），但 StretchDIBits 的
            // **源矩形 y 仍然从位图底部量起**。直接把"从顶部算的偏移"塞进去会取到
            // 图像的另一端——实测表现是"放大后窗口里一片纯白"（其实画的是页面底部
            // 的空白），平移几步才偶然露出一点字。所以这里换算成从底部量。
            (cw, content.left, bw - cw - pan, cw)
        } else if !fill && cw - bw > FILL_SLACK {
            // 居中 1:1：目的尺寸 = 源尺寸，不插值。
            (bw, content.left + (cw - bw) / 2, 0, bw)
        } else {
            (cw, content.left, 0, bw)
        };
        let (dh, dy, sy, sh) = if bh > ch {
            let pan = offset_y.clamp(0, bh - ch);
            (ch, content.top, bh - ch - pan, ch)
        } else if !fill && ch - bh > FILL_SLACK {
            (bh, content.top + (ch - bh) / 2, 0, bh)
        } else {
            (ch, content.top, 0, bh)
        };

        // biHeight 取负 = top-down DIB（第一行就是图像顶行），和我们的 BGRA 缓冲顺序一致。
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        // 1:1 拷贝不需要插值（拖动/平移每帧都走这里，HALFTONE 会明显发卡）。
        // 顺带：位图和内容区只差几个像素（"页面比例所限"的留白填充、按宽高比取整）
        // 也不值得上 HALFTONE——3% 以内的补边肉眼分不出，HALFTONE 却要整张重采样一遍，
        // 每一帧都来一次就是"滚动频闪 + 拖动掉帧"。真正需要插值的是缩放预览/缩放视频，
        // 那种差距远超 3%。
        let near = (dw - sw).abs() * 32 <= cw.abs() && (dh - sh).abs() * 32 <= ch.abs();
        if near {
            SetStretchBltMode(target, COLORONCOLOR);
        } else {
            SetStretchBltMode(target, HALFTONE);
            let _ = SetBrushOrgEx(target, 0, 0, None);
        }
        StretchDIBits(
            target,
            dx,
            dy,
            dw,
            dh,
            sx,
            sy,
            sw,
            sh,
            Some(bgra.as_ptr() as *const core::ffi::c_void),
            &bi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );

        // 叠加层（PDF 翻页滚动条）与正文同在一次 BeginPaint 内画完，
        // 不再事后 GetDC 补画——那是"正文先上屏、侧栏后补"的频闪来源。
        if let Some(draw) = overlay {
            draw(target, content);
        }

        // 浮层模式下位图从客户区顶端铺下来，会把开头画的顶栏整条盖掉；正文画完补一次。
        if let Some(spec) = chrome {
            repaint_chrome_overlay(target, rc, spec);
        }
        super::dbuf::blit_and_release(hdc, rc, buf);
        let _ = EndPaint(hwnd, &ps);
    }
}
