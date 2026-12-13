//! 开机自启（登录后随系统启动 QLRust）。
//!
//! 只写当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，
//! 不写计划任务、不需要管理员权限。值名固定 `QLRust`，数据是**带引号的 exe 路径**
//! （防安装目录含空格）。关闭时删掉该项；该项本来就不存在也视为成功。
//!
//! 这一层只做 FFI 薄封装：是否该开由 `qlr-app` 根据 `Config::auto_start` 决定。

use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::core::{PCWSTR, w};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE_NAME: PCWSTR = w!("QLRust");
/// `RegDeleteValueW` 在值不存在时返回 `ERROR_FILE_NOT_FOUND(2)`，这不算失败。
const ERROR_FILE_NOT_FOUND: u32 = 2;

/// 纯函数：注册表 Run 项该写的命令行。带引号，防路径含空格。抽出来方便单测。
pub fn run_value(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn open_run_key() -> Option<HKEY> {
    let mut key = HKEY::default();
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if rc.0 == 0 { Some(key) } else { None }
}

/// 设置（`true`）或取消（`false`）开机自启。返回是否成功。
///
/// 取消时"本来就没有"也算成功；`current_exe()` 取不到时返回 `false`（不写空值）。
pub fn set_auto_start(enabled: bool) -> bool {
    let Some(key) = open_run_key() else {
        return false;
    };
    let ok = if enabled {
        match std::env::current_exe() {
            Ok(exe) => {
                let wide: Vec<u16> = run_value(&exe)
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                // REG_SZ 的数据是 UTF-16LE 字节序列（含结尾 0）。
                // SAFETY: wide 是仍在作用域内的 Vec<u16>；把它按 wide.len()*2 字节当作 u8 切片是合法的
                // 字节视图（对齐/别名均允许），且该视图只在紧随其后的 RegSetValueExW 调用期间使用。
                let bytes = unsafe {
                    std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
                };
                let rc = unsafe { RegSetValueExW(key, VALUE_NAME, Some(0), REG_SZ, Some(bytes)) };
                rc.0 == 0
            }
            Err(_) => false,
        }
    } else {
        let rc = unsafe { RegDeleteValueW(key, VALUE_NAME) };
        rc.0 == 0 || rc.0 == ERROR_FILE_NOT_FOUND
    };
    unsafe {
        let _ = RegCloseKey(key);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn run_value_quotes_path_with_spaces() {
        let p = PathBuf::from(r"C:\Program Files\QLRust\qlrust.exe");
        assert_eq!(run_value(&p), r#""C:\Program Files\QLRust\qlrust.exe""#);
    }

    #[test]
    fn run_value_quotes_plain_path() {
        let p = PathBuf::from(r"C:\QLRust\qlrust.exe");
        assert_eq!(run_value(&p), r#""C:\QLRust\qlrust.exe""#);
    }
}
