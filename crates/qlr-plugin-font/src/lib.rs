//! QLRust 插件：字体文件（ttf/otf/ttc/otc）预览。
//!
//! 做法：
//! 1. 纯 Rust 解析 sfnt `name` 表，拿到字体家族名（`ttc`/`otc` 集合取第一个字体）。
//! 2. `AddFontResourceExW(FR_PRIVATE)` 把该字体文件临时载入本进程（不写注册表、不永久安装）。
//! 3. 用 GDI 画一张"字号阶梯样张"到 DIB，再抄成 RGBA 交给宿主。
//! 4. 用完 `RemoveFontResourceExW` 卸载。
//!
//! 不引入任何新解码依赖：字体表是手写解析，绘制用系统 GDI（与 `qlr-plugin-office` 同法）。

use std::path::Path;

use qlr_plugin_api::{
    ABI_VERSION, MAX_PIXELS, QlrImage, QlrPluginFreeFn, QlrPluginInfo, QlrPluginInfoFn,
    QlrPluginRenderFn, RENDER_FAILED, RENDER_OK, RENDER_TOO_BIG,
};

const NAME: &str = "字体预览（ttf/otf/ttc/otc）";
const EXTENSIONS: &str = "ttf;otf;ttc;otc";

/// 字体文件最大读取尺寸：字体通常几 MB，超过这个数一定是异常文件，直接放弃。
const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;

// ---------------------------------------------------------------- sfnt 解析

/// 从 `name` 表里取出的字体名片信息。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FontMeta {
    /// 家族名（nameID = 1，退化时用全名 nameID = 4）。
    pub family: String,
    /// 子族名（nameID = 2，如 Regular / Bold），取不到为空。
    pub subfamily: String,
    /// 全名（nameID = 4），取不到为空。
    pub full: String,
}

fn be_u16(b: &[u8], off: usize) -> Option<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
}

fn be_u32(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// 找到真正的 sfnt 表目录起点。`ttcf`（字体集合）返回第一个字体的偏移。
fn sfnt_offset(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 12 {
        return None;
    }
    let tag = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if tag == 0x7474_6366 {
        // 'ttcf'
        let off = be_u32(bytes, 12)? as usize;
        if off + 12 <= bytes.len() {
            Some(off)
        } else {
            None
        }
    } else if tag == 0x0001_0000 || tag == 0x4F54_544F || tag == 0x7472_7565 || tag == 0x7479_7031 {
        // TrueType / 'OTTO' / 'true' / 'typ1'
        Some(0)
    } else {
        None
    }
}

fn utf16be_to_string(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .collect()
}

fn decode_name(ntab: &[u8], start: usize, len: usize, platform: u16) -> Option<String> {
    let raw = ntab.get(start..start + len)?;
    match platform {
        // 0 = Unicode，3 = Windows：都是 UTF-16BE
        0 | 3 => Some(utf16be_to_string(raw)),
        // 1 = Macintosh：按单字节拉丁近似
        1 => Some(raw.iter().map(|&c| c as char).collect()),
        _ => None,
    }
}

fn platform_score(p: u16) -> u8 {
    match p {
        3 => 3, // Windows
        0 => 2, // Unicode
        1 => 1, // Mac
        _ => 0,
    }
}

/// 解析字体文件里的 `name` 表，取家族名/子族名/全名。非字体或损坏返回 `None`。
pub fn read_font_meta(bytes: &[u8]) -> Option<FontMeta> {
    let base = sfnt_offset(bytes)?;
    let num_tables = be_u16(bytes, base + 4)? as usize;
    if num_tables == 0 || num_tables > 4096 {
        return None;
    }
    let mut name_off = None;
    let mut name_len = None;
    for i in 0..num_tables {
        let rec = base.checked_add(12)?.checked_add(i.checked_mul(16)?)?;
        let tag = bytes.get(rec..rec + 4)?;
        if tag == b"name" {
            name_off = Some(be_u32(bytes, rec + 8)? as usize);
            name_len = Some(be_u32(bytes, rec + 12)? as usize);
            break;
        }
    }
    let noff = name_off?;
    let nlen = name_len?;
    if nlen < 6 {
        return None;
    }
    let ntab = bytes.get(noff..noff.checked_add(nlen)?)?;
    let count = be_u16(ntab, 2)? as usize;
    let str_off = be_u16(ntab, 4)? as usize;

    let mut family: (u8, String) = (0, String::new());
    let mut subfamily: (u8, String) = (0, String::new());
    let mut full: (u8, String) = (0, String::new());
    for i in 0..count.min(1024) {
        let r = 6 + i * 12;
        let (Some(platform), Some(name_id), Some(len), Some(off)) = (
            be_u16(ntab, r),
            be_u16(ntab, r + 6),
            be_u16(ntab, r + 8),
            be_u16(ntab, r + 10),
        ) else {
            continue;
        };
        let Some(start) = str_off.checked_add(off as usize) else {
            continue;
        };
        let Some(s) = decode_name(ntab, start, len as usize, platform) else {
            continue;
        };
        let score = platform_score(platform);
        match name_id {
            1 if score > family.0 => family = (score, s),
            2 if score > subfamily.0 => subfamily = (score, s),
            4 if score > full.0 => full = (score, s),
            _ => {}
        }
    }
    let family = if !family.1.is_empty() {
        family.1
    } else if !full.1.is_empty() {
        full.1.clone()
    } else {
        return None;
    };
    Some(FontMeta {
        family,
        subfamily: subfamily.1,
        full: full.1,
    })
}

// ---------------------------------------------------------------- 绘制样张

fn render_font(path: &Path, max_w: u32, max_h: u32) -> Option<(u32, u32, Vec<u8>)> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_FONT_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let meta = read_font_meta(&bytes)?;
    // SAFETY：draw_sample 全程用过即删 GDI 对象，不把句柄带出作用域。
    Some(unsafe { draw_sample(path, &meta, max_w, max_h) })
}

/// 画一张字号阶梯样张。任何 GDI 失败都退回白底图（仍带文件名），不 panic。
unsafe fn draw_sample(path: &Path, meta: &FontMeta, max_w: u32, max_h: u32) -> (u32, u32, Vec<u8>) {
    use std::os::windows::ffi::OsStrExt;

    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::{
        AddFontResourceExW, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS,
        CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
        DEFAULT_PITCH, DEFAULT_QUALITY, DIB_RGB_COLORS, DeleteDC, DeleteObject,
        FONT_RESOURCE_CHARACTERISTICS, FW_BOLD, FW_NORMAL, FillRect, GetDC, HFONT, HGDIOBJ,
        OUT_TT_PRECIS, ReleaseDC, RemoveFontResourceExW, SelectObject, SetBkMode, SetTextColor,
        TRANSPARENT, TextOutW,
    };
    use windows::core::PCWSTR;

    let width = max_w.clamp(360, 2400);
    let height = max_h.clamp(220, 3200);
    let mut rgba = vec![255u8; (width as usize) * (height as usize) * 4];

    // 私有载入字体文件（不进注册表）。失败也继续，用系统字体兜底把名字画出来。
    let file_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let loaded = unsafe {
        AddFontResourceExW(
            PCWSTR(file_wide.as_ptr()),
            FONT_RESOURCE_CHARACTERISTICS(0x10),
            None,
        )
    };

    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        if mem.0.is_null() {
            if loaded > 0 {
                let _ = RemoveFontResourceExW(PCWSTR(file_wide.as_ptr()), 0x10, None);
            }
            ReleaseDC(None, screen);
            return (width, height, rgba);
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = core::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width as i32;
        // 负高度 = top-down DIB，像素顺序与 RGBA 缓冲一致，省一次翻转。
        info.bmiHeader.biHeight = -(height as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem);
            if loaded > 0 {
                let _ = RemoveFontResourceExW(PCWSTR(file_wide.as_ptr()), 0x10, None);
            }
            ReleaseDC(None, screen);
            return (width, height, rgba);
        };
        if bits.is_null() {
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(mem);
            if loaded > 0 {
                let _ = RemoveFontResourceExW(PCWSTR(file_wide.as_ptr()), 0x10, None);
            }
            ReleaseDC(None, screen);
            return (width, height, rgba);
        }
        let old = SelectObject(mem, bitmap.into());
        let brush = CreateSolidBrush(COLORREF(0x00FF_FFFF));
        let client = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        FillRect(mem, &client, brush);
        let _ = DeleteObject(brush.into());
        SetBkMode(mem, TRANSPARENT);

        let mk_font = |face: &str, h: i32, weight: i32| -> HFONT {
            let fw: Vec<u16> = face.encode_utf16().chain(std::iter::once(0)).collect();
            CreateFontW(
                -h,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                DEFAULT_QUALITY,
                DEFAULT_PITCH.0 as u32,
                PCWSTR(fw.as_ptr()),
            )
        };

        let mut fonts: Vec<HFONT> = Vec::new();
        let f_title = mk_font("Microsoft YaHei", 24, FW_BOLD.0 as i32);
        fonts.push(f_title);
        let f_info = mk_font("Microsoft YaHei", 15, FW_NORMAL.0 as i32);
        fonts.push(f_info);

        let title = format!("{} · 字体样张", meta.family);
        SelectObject(mem, HGDIOBJ(f_title.0));
        SetTextColor(mem, COLORREF(0x0020_2020));
        let _ = TextOutW(mem, 24, 20, &title.encode_utf16().collect::<Vec<u16>>());

        let sub = if meta.subfamily.is_empty() {
            "Regular".to_string()
        } else {
            meta.subfamily.clone()
        };
        let fname = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let info_line = format!("{fname}   ·   {sub}");
        SelectObject(mem, HGDIOBJ(f_info.0));
        SetTextColor(mem, COLORREF(0x0060_6060));
        let _ = TextOutW(mem, 24, 54, &info_line.encode_utf16().collect::<Vec<u16>>());

        let mut y = 86i32;
        let sample = "Aa Bb Cc 0123456789   敏捷的棕色狐狸";
        for sz in [18i32, 22, 28, 34, 44, 56, 72] {
            let need = (sz as f32 * 1.4) as i32 + 10;
            if y + need > height as i32 - 18 {
                break;
            }
            let f = mk_font(&meta.family, sz, FW_NORMAL.0 as i32);
            fonts.push(f);
            let label = format!("{sz}px");
            SelectObject(mem, HGDIOBJ(f_info.0));
            SetTextColor(mem, COLORREF(0x0090_9090));
            let _ = TextOutW(
                mem,
                24,
                y + sz / 2,
                &label.encode_utf16().collect::<Vec<u16>>(),
            );
            SelectObject(mem, HGDIOBJ(f.0));
            SetTextColor(mem, COLORREF(0x0010_1010));
            let _ = TextOutW(mem, 96, y, &sample.encode_utf16().collect::<Vec<u16>>());
            y += need;
        }

        // 从 DIB 抄出来：BGRA → RGBA，alpha 一律 255。
        let pixels =
            std::slice::from_raw_parts(bits as *const u8, (width as usize) * (height as usize) * 4);
        for (dst, src) in rgba.chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }

        let _ = SelectObject(mem, old);
        let _ = DeleteObject(bitmap.into());
        for f in fonts {
            let _ = DeleteObject(f.into());
        }
        if loaded > 0 {
            let _ = RemoveFontResourceExW(PCWSTR(file_wide.as_ptr()), 0x10, None);
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }

    (width, height, rgba)
}

// ---------------------------------------------------------------- 插件入口

/// # Safety
///
/// 无参数、无副作用，宿主加载后调用即可；可安全重复调用。
#[unsafe(no_mangle)]
pub extern "C" fn qlr_plugin_info() -> QlrPluginInfo {
    QlrPluginInfo {
        abi_version: ABI_VERSION,
        name: NAME.as_ptr(),
        name_len: NAME.len() as u32,
        extensions: EXTENSIONS.as_ptr(),
        extensions_len: EXTENSIONS.len() as u32,
    }
}

/// # Safety
///
/// - `path` 必须指向 `path_len` 字节的有效 UTF-8 路径，调用期间有效。
/// - `out` 必须指向可写的 [`QlrImage`]；成功时像素由 [`qlr_plugin_free`] 释放。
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
    let path: &Path = match std::str::from_utf8(bytes) {
        Ok(text) => Path::new(text),
        Err(_) => return RENDER_FAILED,
    };
    let max_w = max_width.clamp(64, 8192);
    let max_h = max_height.clamp(64, 8192);
    if u64::from(max_w) * u64::from(max_h) > u64::from(MAX_PIXELS) {
        return RENDER_TOO_BIG;
    }

    match render_font(path, max_w, max_h) {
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
/// `image` 必须是 [`qlr_plugin_render`] 填过、且只释放一次的容器（也允许空指针）。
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
    image.pixels = core::ptr::null_mut();
    image.len = 0;
    image.width = 0;
    image.height = 0;
}

const _: QlrPluginInfoFn = qlr_plugin_info;
const _: QlrPluginRenderFn = qlr_plugin_render;
const _: QlrPluginFreeFn = qlr_plugin_free;

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个最小 sfnt：1 个 `name` 表，仅含 Windows 平台的家族名 "TestFont"。
    /// `base` 是这份 sfnt 在整文件里的起始偏移（`ttc` 集合里非 0）；表目录里的偏移是**绝对**的。
    fn build_font_at(base: u32) -> Vec<u8> {
        let family_units: Vec<u16> = "TestFont".encode_utf16().collect();
        let mut name_strings: Vec<u8> = Vec::new();
        for u in &family_units {
            name_strings.extend_from_slice(&u.to_be_bytes());
        }
        let str_off: u16 = 6 + 12; // 一条记录
        let mut name_table = Vec::new();
        name_table.extend_from_slice(&0u16.to_be_bytes()); // format
        name_table.extend_from_slice(&1u16.to_be_bytes()); // count
        name_table.extend_from_slice(&str_off.to_be_bytes()); // stringOffset
        name_table.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
        name_table.extend_from_slice(&1u16.to_be_bytes()); // encodingID
        name_table.extend_from_slice(&0x0409u16.to_be_bytes()); // languageID
        name_table.extend_from_slice(&1u16.to_be_bytes()); // nameID = family
        name_table.extend_from_slice(&(name_strings.len() as u16).to_be_bytes()); // length
        name_table.extend_from_slice(&0u16.to_be_bytes()); // offset
        name_table.extend_from_slice(&name_strings);

        let mut font = Vec::new();
        font.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // sfntVersion
        font.extend_from_slice(&1u16.to_be_bytes()); // numTables
        font.extend_from_slice(&0u16.to_be_bytes()); // searchRange
        font.extend_from_slice(&0u16.to_be_bytes()); // entrySelector
        font.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
        font.extend_from_slice(b"name");
        font.extend_from_slice(&0u32.to_be_bytes()); // checksum
        let table_off: u32 = base + 12 + 16;
        font.extend_from_slice(&table_off.to_be_bytes());
        font.extend_from_slice(&(name_table.len() as u32).to_be_bytes());
        font.extend_from_slice(&name_table);
        font
    }

    fn build_font() -> Vec<u8> {
        build_font_at(0)
    }

    #[test]
    fn parses_family_from_name_table() {
        let meta = read_font_meta(&build_font()).expect("应能解析出字体名");
        assert_eq!(meta.family, "TestFont");
        assert!(meta.full.is_empty());
    }

    #[test]
    fn rejects_non_font_bytes() {
        assert!(read_font_meta(b"not a font at all").is_none());
        assert!(read_font_meta(&[]).is_none());
    }

    #[test]
    fn ttcf_collection_uses_first_offset() {
        // ttcf 头（16 字节）+ 偏移指向紧随其后的 sfnt（绝对偏移 16）
        let inner = build_font_at(16u32);
        let mut out = Vec::new();
        out.extend_from_slice(b"ttcf");
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // version
        out.extend_from_slice(&1u32.to_be_bytes()); // numFonts
        out.extend_from_slice(&16u32.to_be_bytes()); // offset of first font
        out.extend_from_slice(&inner);
        let meta = read_font_meta(&out).expect("集合应能取第一个字体");
        assert_eq!(meta.family, "TestFont");
    }

    #[test]
    fn info_reports_abi_and_extensions() {
        let info = qlr_plugin_info();
        assert_eq!(info.abi_version, ABI_VERSION);
        let exts =
            unsafe { core::slice::from_raw_parts(info.extensions, info.extensions_len as usize) };
        let exts = core::str::from_utf8(exts).expect("扩展名必须是 UTF-8");
        let parsed = qlr_plugin_api::parse_extensions(exts);
        for want in ["ttf", "otf", "ttc", "otc"] {
            assert!(parsed.contains(&want.to_string()), "缺少 {want}");
        }
    }

    #[test]
    fn null_out_is_rejected() {
        assert_eq!(
            unsafe { qlr_plugin_render(b"x.ttf".as_ptr(), 5, 100, 100, core::ptr::null_mut()) },
            RENDER_FAILED
        );
    }

    /// 用系统里的真实字体跑一遍完整渲染（GDI 私有载入 + 画样张 + BGRA→RGBA）。
    /// 依赖真实桌面/字体，默认忽略；`cargo test -p qlr-plugin-font -- --ignored` 手动跑。
    #[test]
    #[ignore]
    fn renders_real_font_nonblank() {
        let candidates = [
            "C:\\Windows\\Fonts\\arial.ttf",
            "C:\\Windows\\Fonts\\msyh.ttc",
            "C:\\Windows\\Fonts\\simsun.ttc",
            "C:\\Windows\\Fonts\\seguiemj.ttf",
        ];
        let path = candidates
            .iter()
            .find(|p| std::path::Path::new(p).exists())
            .expect("系统里应至少有一个字体");
        let bytes = path.as_bytes();
        let mut img = QlrImage::empty();
        let code = unsafe { qlr_plugin_render(bytes.as_ptr(), bytes.len(), 900, 700, &mut img) };
        assert_eq!(code, RENDER_OK, "渲染真实字体应成功");
        assert!(img.width > 0 && img.height > 0);
        let slice = unsafe { core::slice::from_raw_parts(img.pixels, img.len) };
        let non_white = slice
            .chunks_exact(4)
            .filter(|p| !(p[0] > 250 && p[1] > 250 && p[2] > 250))
            .count();
        assert!(non_white > 500, "样张应有可见文字像素，实际 {non_white}");
        unsafe { qlr_plugin_free(&mut img) };
        assert!(img.pixels.is_null());
    }
}
