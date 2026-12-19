//! 列表行的文件类型图标（1.15.15 起给文件夹/压缩包列表用）。
//!
//! 走 `SHGetFileInfoW(SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES)`：
//!
//! - **不带 `SHGFI_USEFILEATTRIBUTES`** 会让 shell 真的去摸磁盘（网络路径上能卡几秒），
//!   而我们只按"文件夹 / 扩展名"取通用图标，用不到每个文件自己的图标；
//! - 拿到的 `HICON` 按缓存键缓存，**进程退出才回收**：预览窗随时可能重开，
//!   每次重开都去问一遍 shell 没有意义（单次 `SHGetFileInfoW` 约 0.3–1 ms）。
//!
//! 调用方只该在 UI 线程用它（`SHGetFileInfoW` 内部可能碰 COM/shell，别拿去后台）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HICON};

thread_local! {
    /// 缓存键 → 图标句柄（`None` = 问过 shell，它不给，别反复问）。
    static ICONS: RefCell<HashMap<String, Option<isize>>> = RefCell::new(HashMap::new());
}

/// 一行的图标（目录 = 文件夹图标，文件 = 按扩展名的默认图标）。
///
/// 只传名字（不带路径）就够：`SHGFI_USEFILEATTRIBUTES` 只看扩展名。
pub fn row_icon(name: &str, is_dir: bool) -> Option<HICON> {
    let key = cache_key(name, is_dir);
    let cached = ICONS.with(|cell| cell.borrow().get(&key).copied());
    let handle = match cached {
        Some(handle) => handle,
        None => {
            let handle = query(name, is_dir);
            ICONS.with(|cell| {
                cell.borrow_mut().insert(key, handle);
            });
            handle
        }
    };
    handle.map(|raw| HICON(raw as *mut std::ffi::c_void))
}

/// 把图标画到 `hdc` 的 `(x, y)`，边长 `size`（DPI 缩放后的像素）。
pub fn draw(hdc: windows::Win32::Graphics::Gdi::HDC, icon: HICON, x: i32, y: i32, size: i32) {
    // SAFETY: `icon` 是 `row_icon` 给的、进程级缓存里仍然有效的句柄；画到调用方
    // 正在用的内存 DC 上。`DrawIconEx` 失败只会少画一个图标，不影响整帧。
    unsafe {
        let _ = DrawIconEx(hdc, x, y, icon, size, size, 0, None, DI_NORMAL);
    }
}

/// 缓存键：目录统一一个，文件按小写扩展名（无扩展名用空串 = 通用文件图标）。
fn cache_key(name: &str, is_dir: bool) -> String {
    if is_dir {
        return "dir".to_string();
    }
    extension_of(name).to_ascii_lowercase()
}

/// 名字的扩展名（不带点；没有就空串）。不碰磁盘。
fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_string()
}

/// 真去问 shell 要图标；问不到返回 `None`。
fn query(name: &str, is_dir: bool) -> Option<isize> {
    // 造一个只用来"骗"扩展名的路径：目录给个固定名字，文件保留真实扩展名。
    let probe = if is_dir {
        "qlrust-folder".to_string()
    } else {
        let ext = extension_of(name);
        if ext.is_empty() {
            "qlrust-file".to_string()
        } else {
            format!("qlrust-file.{ext}")
        }
    };
    let wide: Vec<u16> = OsStr::new(&probe)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut info = SHFILEINFOW::default();
    let attrs = if is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    let flags = SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES;
    // SAFETY: `wide` 是以 NUL 结尾的宽字符串，`info` 是我们自己栈上的结构体，
    // 长度按它的真实大小给；返回非 0 只表示"填了文件信息"，图标还要自己检查非空。
    let ok = unsafe {
        SHGetFileInfoW(
            windows::core::PCWSTR(wide.as_ptr()),
            attrs,
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        )
    };
    if ok == 0 || info.hIcon.0.is_null() {
        return None;
    }
    Some(info.hIcon.0 as isize)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 扩展名解析不碰磁盘、大小写不敏感（缓存键要稳定）。
    #[test]
    fn cache_key_follows_extension_not_case() {
        assert_eq!(cache_key("readme.md", false), "md");
        assert_eq!(cache_key("README.MD", false), "md");
        assert_eq!(cache_key("noext", false), "");
        // 点开头的文件没有扩展名（`Path::extension` 的口径），走通用文件图标。
        assert_eq!(cache_key(".gitignore", false), "");
        // 目录一律同一个键：不按目录里有什么区分。
        assert_eq!(cache_key("src", true), "dir");
        assert_eq!(cache_key("照片", true), "dir");
    }
}
