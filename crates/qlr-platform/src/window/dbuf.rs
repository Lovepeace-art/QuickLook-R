//! 整窗离屏双缓冲（2026-11-29）。
//!
//! 给 `pdf.rs` 的「多页连续滚动」与 `bitmap.rs` 的「位图贴图」复用。这两处原先都是
//! `BeginPaint` 之后直接往窗口 DC 逐块 `FillRect` + `StretchDIBits`：一帧若超过 DWM 的
//! 合成节拍（大图 10ms 以上），桌面合成器会在「刚刷完纯白底、位图还没贴上去」的半成品
//! 阶段取一帧，用户看到的就是滚动频闪 / 图片处露一块空白页。改成先画进内存位图、最后
//! 一次性 `BitBlt` 上屏，白色底就再也不会单独露出。
//!
//! 与 `text.rs::PaintBuffer`、`docx.rs::DocxBuffer` 同构，只是抽成模块给两个绘制入口共用；
//! 都只在 UI 线程 `WM_PAINT` 里跑，所以用 `thread_local` 复用即可，不需要锁。

use super::*;

pub(crate) struct DblBuffer {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl DblBuffer {
    unsafe fn new(window_dc: HDC, rc: RECT) -> Option<Self> {
        let dc = unsafe { CreateCompatibleDC(Some(window_dc)) };
        if dc.0.is_null() {
            return None;
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let bitmap = unsafe { CreateCompatibleBitmap(window_dc, w, h) };
        if bitmap.0.is_null() {
            let _ = unsafe { DeleteDC(dc) };
            return None;
        }
        let old = unsafe { SelectObject(dc, bitmap.into()) };
        Some(Self {
            dc,
            bitmap,
            old,
            w,
            h,
        })
    }

    pub(crate) fn dc(&self) -> HDC {
        self.dc
    }
}

impl Drop for DblBuffer {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

thread_local! {
    static BUFFER: std::cell::RefCell<Option<DblBuffer>> =
        const { std::cell::RefCell::new(None) };
}

/// 取一块可复用的整窗离屏缓冲：尺寸变了就重建；建不起来返回 `None`，调用方直画窗口 DC。
pub(crate) fn acquire(window_dc: HDC, rc: RECT) -> Option<DblBuffer> {
    let w = (rc.right - rc.left).max(1);
    let h = (rc.bottom - rc.top).max(1);
    BUFFER.with(|slot| {
        let mut slot = slot.borrow_mut();
        match slot.take() {
            Some(buf) if buf.w == w && buf.h == h => Some(buf),
            _ => unsafe { DblBuffer::new(window_dc, rc) },
        }
    })
}

/// 把缓冲内容一次性 `BitBlt` 到窗口 DC，再把缓冲放回缓存复用（**必须在 `EndPaint` 之前调**）。
pub(crate) fn blit_and_release(window_dc: HDC, rc: RECT, buf: Option<DblBuffer>) {
    if let Some(b) = &buf {
        let _ = unsafe {
            BitBlt(
                window_dc,
                0,
                0,
                rc.right - rc.left,
                rc.bottom - rc.top,
                b.dc().into(),
                0,
                0,
                SRCCOPY,
            )
        };
    }
    if let Some(buf) = buf {
        BUFFER.with(|slot| *slot.borrow_mut() = Some(buf));
    }
}

/// 丢掉复用的离屏缓冲（收起预览 / 切换内容时调用，避免藏起来后仍占一块整窗位图）。
pub fn drop_buffer() {
    BUFFER.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
}
