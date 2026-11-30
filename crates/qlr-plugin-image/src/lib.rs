//! QLRust 格式扩展插件：**现代图片（HEIC / HEIF / AVIF）与相机 RAW**，用 Windows 自带 WIC 解码。
//!
//! 为什么单独做插件：这些格式的解码器体积大 / 有授权问题，放进主程序会拖慢发布包。
//! WIC 是 Windows 自带的图像组件——系统装了 HEIF/AV1 扩展就能解；没装就优雅回退为
//! “不支持”（返回失败），不影响其它格式。
//!
//! 覆盖：`heic / heif / avif`。像素路径：WIC 解码 → 缩放 → 转 32bppRGBA → 直接交给宿主。

use std::os::windows::ffi::OsStrExt;

use qlr_plugin_api::{
    ABI_VERSION, MAX_PIXELS, QlrImage, QlrPluginFreeFn, QlrPluginInfo, QlrPluginInfoFn,
    QlrPluginRenderFn, RENDER_FAILED, RENDER_OK, RENDER_TOO_BIG,
};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICBitmapSource, IWICImagingFactory,
    IWICPalette, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::core::{Interface, PCWSTR};

const NAME: &[u8] = "格式扩展：现代图片（HEIC/HEIF/AVIF/RAW）".as_bytes();
// RAW 走系统 WIC（装了“Raw Image Extension”/相机厂商 WIC 编解码器才能解，否则回退失败）。
const EXTS: &[u8] = b"heic;heif;avif;cr2;cr3;nef;nrw;arw;srf;sr2;dng;raf;orf;rw2;pef;raw";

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
/// 宿主保证 `path` 指向 `path_len` 字节有效 UTF-8，`out` 可写；像素内存由本插件分配、
/// [`qlr_plugin_free`] 释放。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_render(
    path: *const u8,
    path_len: usize,
    max_width: u32,
    max_height: u32,
    out: *mut QlrImage,
) -> i32 {
    if out.is_null() || path.is_null() || path_len == 0 {
        return RENDER_FAILED;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, path_len) };
    let Ok(file) = std::str::from_utf8(bytes) else {
        return RENDER_FAILED;
    };
    let max_w = max_width.clamp(64, 8192);
    let max_h = max_height.clamp(64, 8192);
    if u64::from(max_w) * u64::from(max_h) > u64::from(MAX_PIXELS) {
        return RENDER_TOO_BIG;
    }

    // WIC 需要 COM。渲染线程可能已初始化过：S_OK/S_FALSE 都由我们收尾一次 CoUninitialize；
    // 若线程已是别的 apartment（RPC_E_CHANGED_MODE），直接复用，不收尾。
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let owned = hr.is_ok();
    let decoded = decode_wic(file, max_w, max_h);
    if owned {
        unsafe { CoUninitialize() };
    }

    match decoded {
        Some((w, h, rgba)) => {
            let mut boxed = rgba.into_boxed_slice();
            let ptr = boxed.as_mut_ptr();
            let len = boxed.len();
            std::mem::forget(boxed);
            unsafe {
                *out = QlrImage {
                    width: w,
                    height: h,
                    pixels: ptr,
                    len,
                };
            }
            RENDER_OK
        }
        None => RENDER_FAILED,
    }
}

/// # Safety
///
/// `image` 必须来自本插件、且只释放一次（也允许空指针）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_free(image: *mut QlrImage) {
    if image.is_null() {
        return;
    }
    let image = unsafe { &mut *image };
    if !image.pixels.is_null() && image.len > 0 {
        let slice = std::ptr::slice_from_raw_parts_mut(image.pixels, image.len);
        unsafe { drop(Box::from_raw(slice)) };
    }
    *image = QlrImage::empty();
}

const _: QlrPluginInfoFn = qlr_plugin_info;
const _: QlrPluginRenderFn = qlr_plugin_render;
const _: QlrPluginFreeFn = qlr_plugin_free;

/// 用 WIC 解码并缩放到 `max_w × max_h` 内；失败返回 `None`（多半是系统缺对应编解码器）。
fn decode_wic(file: &str, max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: 整个函数在 COM 已初始化的渲染线程上调用；所有 COM 调用失败都转成 None。
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;

        let wide: Vec<u16> = std::ffi::OsStr::new(file)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?;

        let frame = decoder.GetFrame(0).ok()?;
        let frame_src: IWICBitmapSource = frame.cast().ok()?;
        let (mut ow, mut oh) = (0u32, 0u32);
        frame_src.GetSize(&mut ow, &mut oh).ok()?;
        if ow == 0 || oh == 0 {
            return None;
        }

        // 等比缩到宿主预算内；小图不放大。
        let scale = f64::min(max_w as f64 / ow as f64, max_h as f64 / oh as f64).min(1.0);
        let tw = ((ow as f64 * scale).round() as u32).max(1);
        let th = ((oh as f64 * scale).round() as u32).max(1);

        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame_src, tw, th, WICBitmapInterpolationModeFant)
            .ok()?;
        let scaler_src: IWICBitmapSource = scaler.cast().ok()?;

        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &scaler_src,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None::<&IWICPalette>,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let conv_src: IWICBitmapSource = converter.cast().ok()?;

        let stride = tw.checked_mul(4)?;
        let len = (stride as usize).checked_mul(th as usize)?;
        let mut buffer = vec![0u8; len];
        conv_src
            .CopyPixels(std::ptr::null(), stride, &mut buffer)
            .ok()?;
        Some((tw, th, buffer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_reports_modern_image_extensions() {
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
        assert!(parsed.contains(&"heic".to_string()));
        assert!(parsed.contains(&"avif".to_string()));
        // RAW：至少认领常见相机格式（能否解码取决于系统 WIC 编解码器）。
        assert!(parsed.contains(&"cr2".to_string()));
        assert!(parsed.contains(&"dng".to_string()));
        assert!(parsed.contains(&"nef".to_string()));
    }

    #[test]
    fn null_out_is_rejected() {
        assert_eq!(
            unsafe { qlr_plugin_render(b"x.heic".as_ptr(), 6, 100, 100, core::ptr::null_mut()) },
            RENDER_FAILED
        );
    }

    #[test]
    fn missing_file_fails_gracefully() {
        let mut image = QlrImage::empty();
        let path = b"C:\\__qlr_nope__.heic";
        let code = unsafe { qlr_plugin_render(path.as_ptr(), path.len(), 256, 256, &mut image) };
        assert_eq!(code, RENDER_FAILED);
    }
}
