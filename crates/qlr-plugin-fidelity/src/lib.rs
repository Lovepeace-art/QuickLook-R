//! QLRust 格式扩展插件：**旧版 Office / 系统预览处理器保真**。
//!
//! 这个插件本身**不渲染任何像素**。它的唯一职责是"认领"一批扩展名，让宿主把预览
//! 交给系统已注册的预览处理器（`IPreviewHandler`）——Office / WPS 等安装后会为
//! `doc/ppt/rtf/xps` 等注册处理器，宿主据此用保真渲染（在 `prevhost.exe` 里画）。
//!
//! 为什么需要它：宿主的 `ShellBackend` 只在"某个插件认领了该扩展名 + 系统确实有处理器"
//! 时才走系统处理器。所以把扩展名交给这个插件，就能让这些原本不支持的格式进入保真路线，
//! 而插件按需单独分发，不进主包。
//!
//! 若目标机没装 Office / WPS（没有处理器），系统处理器不存在，这些格式会回退为"不支持"，
//! 不影响其它格式。

use qlr_plugin_api::{
    ABI_VERSION, QlrImage, QlrPluginFreeFn, QlrPluginInfo, QlrPluginInfoFn, QlrPluginRenderFn,
    RENDER_FAILED,
};

const NAME: &[u8] = "格式扩展：旧 Office / 系统预览处理器".as_bytes();
const EXTS: &[u8] = b"doc;dot;ppt;pot;pps;rtf;xps;oxps";

#[unsafe(no_mangle)]
pub extern "C" fn qlr_plugin_info() -> QlrPluginInfo {
    QlrPluginInfo {
        abi_version: ABI_VERSION,
        name: NAME.as_ptr(),
        name_len: NAME.len() as u32,
        extensions: EXTS.as_ptr(),
        extensions_len: EXTS.len() as u32,
    }
}

/// # Safety
///
/// 本插件不渲染像素，恒失败（真正的保真渲染由宿主用系统处理器完成）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_render(
    _path: *const u8,
    _path_len: usize,
    _max_width: u32,
    _max_height: u32,
    _out: *mut QlrImage,
) -> i32 {
    RENDER_FAILED
}

/// # Safety
///
/// 位图路径不会填 `image`，忽略。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_free(_image: *mut QlrImage) {}

const _: QlrPluginInfoFn = qlr_plugin_info;
const _: QlrPluginRenderFn = qlr_plugin_render;
const _: QlrPluginFreeFn = qlr_plugin_free;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_lists_legacy_office_extensions() {
        let info = qlr_plugin_info();
        assert_eq!(info.abi_version, ABI_VERSION);
        let exts = unsafe {
            core::str::from_utf8(core::slice::from_raw_parts(
                info.extensions,
                info.extensions_len as usize,
            ))
        }
        .unwrap();
        let parsed = qlr_plugin_api::parse_extensions(exts);
        assert!(parsed.contains(&"doc".to_string()));
        assert!(parsed.contains(&"rtf".to_string()));
        assert!(parsed.contains(&"xps".to_string()));
    }

    #[test]
    fn render_is_always_failed() {
        let mut image = QlrImage::empty();
        assert_eq!(
            unsafe { qlr_plugin_render(b"a.doc".as_ptr(), 5, 100, 100, &mut image) },
            RENDER_FAILED
        );
    }
}
