//! 视频浮层条的 app 侧胶水（1.15.13）。
//!
//! 视频的顶栏 / 进度条改由 [`qlr_platform::strip_layer`]（DirectComposition）呈现，
//! 与 mpv 子窗口在同一帧里合成；GDI 那一路照旧画在下面当兜底。这里只负责：
//!
//! - 按当前客户区把两条纹理刷成与 GDI 完全一致的像素并提交（[`sync`]）；
//! - 播放中只刷进度条那一条（[`tick`]）；
//! - 缩放时**先**按目标视口提交、调用方随后改窗口尺寸（[`pre_present`]），
//!   这样窗口变大与浮层到位落在同一拍，不会出现"顶栏悬空 / 进度条两条"。

use qlr_platform::strip_layer;
use qlr_platform::window;
// 走 app prelude 的再导出（分层棘轮：app 里不许直接引 Win32 crate，见 verify-layers.ps1）。
use super::HWND;

const SCOPE: &str = "video_strip";

/// 按当前客户区刷两条浮层并提交。返回 false 表示浮层不可用（调用方继续用 GDI）。
pub(crate) fn sync(hwnd: HWND, chrome: &window::Chrome<'_>, pos_ms: u64, dur_ms: u64) -> bool {
    let rc = window::client_rect(hwnd);
    let view = ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
    let top_h = if chrome.compact {
        0
    } else {
        window::chrome_height()
    };
    let bar_h = window::video_bar_h();
    if !strip_layer::is_active() && !strip_layer::show(hwnd, top_h.max(1), bar_h) {
        return false;
    }
    // 换文件的挂起在这里解除：新文件的顶栏/进度条纹理马上就会上传（下面是同一次提交）。
    strip_layer::resume();
    if top_h > 0 {
        if let Some((w, h, bgra)) = window::chrome_to_bgra(hwnd, chrome) {
            strip_layer::set_top(w, h, &bgra);
        }
    } else {
        strip_layer::clear_top();
    }
    if let Some((w, h, bgra)) = window::progress_to_bgra(hwnd, pos_ms, dur_ms) {
        strip_layer::set_bottom(w, h, &bgra);
    }
    strip_layer::present_at(view)
}

/// 播放中只推进度条（每秒数次）：不上传顶栏，也没有整窗重画。
pub(crate) fn tick(hwnd: HWND, pos_ms: u64, dur_ms: u64) -> bool {
    if !strip_layer::is_active() {
        return false;
    }
    if let Some((w, h, bgra)) = window::progress_to_bgra(hwnd, pos_ms, dur_ms) {
        if !strip_layer::set_bottom(w, h, &bgra) {
            return false;
        }
    }
    let rc = window::client_rect(hwnd);
    strip_layer::present_at(((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1)))
}

/// 缩放前按**目标视口**提交：纹理不动、横向拉伸到新宽度，位置按新视口算好。
///
/// 调用方随后 `resize_around_center` —— 窗口变大和浮层到位落在同一拍。
pub(crate) fn pre_present(view: (i32, i32)) -> bool {
    if !strip_layer::is_active() {
        return false;
    }
    strip_layer::present_at((view.0.max(1), view.1.max(1)))
}

/// 关窗 / 换文件：丢掉浮层（交换链与 DComp 目标一起释放）。
pub(crate) fn hide() {
    if strip_layer::is_active() {
        qlr_core::log_debug!(SCOPE, "释放视频浮层");
    }
    strip_layer::hide();
}

/// 换到另一个视频：窗口几何会变，先把旧浮层（旧标题、旧进度条）撤下来。
///
/// 不释放设备/交换链（重建要重开 D3D11，开窗会明显变慢），只是藏起来 + 挂起，
/// 等新文件第一次 [`sync`] 时再连纹理一起回来。否则加载新视频的这几百毫秒里，
/// 旧顶栏和旧进度条会停在新窗口上（用户报的"切换到另一个还有多进度条"）。
pub(crate) fn suspend() -> bool {
    if !strip_layer::is_active() {
        return false;
    }
    strip_layer::suspend()
}
