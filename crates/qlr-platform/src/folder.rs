//! 文件夹枚举（1.15.15）：读**一层**目录，产出给列表通道用的条目。
//!
//! 为什么在 `qlr-platform` 而不是 `qlr-render`：
//! - 判断"隐藏/系统"要读 `FILE_ATTRIBUTE_*`（Win32 属性位）；
//! - 显示时间要 `FileTimeToLocalFileTime`（改成用户本地时区，不是 UTC）。
//!
//! 这两件都是**平台差异**，不是排版逻辑，所以落在这里；`qlr-render` 只管像素与解析。
//! 和 `selection.rs`（枚举资源管理器选中项）同理，只做"读目录"这一件事，不做 UI 决策。
//!
//! **只读一层**：调用方（`qlr-app::archive`）在用户点开某个子目录时才调 [`list`]，
//! 所以 `C:\Windows` 这种十万项的目录也是毫秒级打开 —— 原版 FolderViewer 插件是
//! 后台整树递归 + 进度条，我们刻意不走那条路。

use std::path::Path;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;

/// 单层最多返回多少条。超过就截断（`Listing::truncated`），防止一个目录
/// （`node_modules`、`WinSxS`）把列表撑到几万行、滚动条算不动。
pub const MAX_ENTRIES: usize = 5_000;

/// 目录里的一个条目（`depth` 恒为 0：层级由列表视图自己算）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// 名字（不带路径）。
    pub name: String,
    /// 是不是文件夹。
    pub is_dir: bool,
    /// 字节数（文件夹恒为 0，和压缩包条目一致）。
    pub size: u64,
    /// 修改时间，本地时区 `YYYY/MM/DD HH:MM`；取不到就是空串。
    pub time: String,
}

/// 一层目录的读取结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// 文件夹数量（本层）。
    pub dirs: usize,
    /// 文件数量（本层）。
    pub files: usize,
    /// 本层文件的字节和（不含子目录里的东西 —— 递归总和由壳层后台算）。
    pub bytes: u64,
    /// 是否因为 [`MAX_ENTRIES`] 被截断。
    pub truncated: bool,
}

/// 读一个目录的**一层**内容：文件夹在前，然后按名字（大小写不敏感）排序。
///
/// - 跳过带 `HIDDEN` / `SYSTEM` 属性的条目 —— 和资源管理器默认显示一致；
/// - 单个条目读属性失败就跳过它，不让整层失败；
/// - `path` 不是目录 / 没权限时返回 `Err`，由调用方决定提示什么。
pub fn list(path: &Path) -> Result<Listing, String> {
    let read = std::fs::read_dir(path).map_err(|e| format!("读不到目录：{e}"))?;
    let mut listing = Listing::default();
    for item in read {
        let Ok(item) = item else { continue };
        let Ok(md) = item.metadata() else { continue };
        if is_hidden_or_system(&md) {
            continue;
        }
        if listing.entries.len() >= MAX_ENTRIES {
            listing.truncated = true;
            break;
        }
        let is_dir = md.is_dir();
        let size = if is_dir { 0 } else { md.len() };
        if is_dir {
            listing.dirs += 1;
        } else {
            listing.files += 1;
            listing.bytes += size;
        }
        listing.entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            is_dir,
            size,
            time: time_label(&md),
        });
    }
    // 目录在前，再按名字（大小写不敏感，平局按原名）—— 和资源管理器观感一致。
    listing.entries.sort_by(|a, b| {
        b.is_dir.cmp(&a.is_dir).then_with(|| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        })
    });
    Ok(listing)
}

/// 是不是"资源管理器默认不显示"的条目。
fn is_hidden_or_system(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0000_0002;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0000_0004;
    md.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

/// 修改时间 → 本地时区 `YYYY/MM/DD HH:MM`（取不到返回空串，列表就不画这一列）。
fn time_label(md: &std::fs::Metadata) -> String {
    use std::os::windows::fs::MetadataExt as _;
    local_label(md.last_write_time())
}

/// `FILETIME`（UTC，100 ns 自 1601）→ 本地时区 `YYYY/MM/DD HH:MM`。
///
/// 分两步：`FileTimeToLocalFileTime` 换成"本地墙上时间"的 FILETIME，再自己把它
/// 折算成 1970 起的秒。**故意不用 `FileTimeToSystemTime`**：那个在
/// `Win32_System_Time` 里，本仓还没开这个 feature；自己算日历只要二十行，
/// 也省得为格式化时间再加一条平台依赖（见 `docs/dev/CONVENTIONS.md`）。
pub fn local_label(filetime: u64) -> String {
    let ft = FILETIME {
        dwLowDateTime: filetime as u32,
        dwHighDateTime: (filetime >> 32) as u32,
    };
    let mut local = FILETIME::default();
    // SAFETY: 两个参数都是本栈上的有效 `FILETIME`，函数只写第二个。
    if unsafe { FileTimeToLocalFileTime(&ft, &mut local) }.is_err() {
        return String::new();
    }
    let ticks = ((local.dwHighDateTime as u64) << 32) | local.dwLowDateTime as u64;
    // 1601-01-01 → 1970-01-01 的 100 ns 数。
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let Some(secs) = ticks.checked_sub(EPOCH_DIFF).map(|t| t / 10_000_000) else {
        // 1970 年之前的文件时间（极少见）：不画时间，别显示成 1601 年。
        return String::new();
    };
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}/{m:02}/{d:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// 1970-01-01 起的天数 → 公历年月日（Howard Hinnant 的 `civil_from_days`）。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 夹具目录放 `target/` 而不是 `%TEMP%`：本机 DSH 给工作区内的 exe 打了
    /// Low 完整性标签，往 `%TEMP%` 写会 ACCESS_DENIED（同 `qlr-core::format` 的注释）。
    fn scratch(tag: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/qlrust-folder-test")
            .join(tag);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建夹具目录");
        dir
    }

    #[test]
    fn lists_one_layer_dirs_first() {
        let dir = scratch("layer");
        std::fs::create_dir(dir.join("b_dir")).unwrap();
        std::fs::create_dir(dir.join("A_dir")).unwrap();
        std::fs::write(dir.join("z.txt"), b"12345").unwrap();
        std::fs::write(dir.join("C.txt"), b"12").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("deep.txt"), b"999999").unwrap();

        let l = list(&dir).expect("列目录");
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        // 目录在前、大小写不敏感排序；只读一层（deep.txt 不出现）。
        assert_eq!(names, vec!["A_dir", "b_dir", "sub", "C.txt", "z.txt"]);
        assert_eq!((l.dirs, l.files), (3, 2));
        // 本层字节和只算直接子文件。
        assert_eq!(l.bytes, 7);
        assert!(!l.truncated);
        assert!(
            l.entries.iter().all(|e| e.time.len() == 16),
            "时间格式应为 YYYY/MM/DD HH:MM"
        );
        // 文件夹不显示体积（和压缩包条目一致）。
        assert!(l.entries.iter().filter(|e| e.is_dir).all(|e| e.size == 0));
    }

    #[test]
    fn skips_hidden_and_system() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = scratch("hidden");
        std::fs::write(dir.join("visible.txt"), b"ok").unwrap();
        let hidden = dir.join("desktop.ini");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .attributes(0x2) // FILE_ATTRIBUTE_HIDDEN
            .open(&hidden)
            .expect("建隐藏文件");
        drop(f);

        let l = list(&dir).expect("列目录");
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["visible.txt"], "隐藏/系统条目应被跳过");
    }

    #[test]
    fn empty_dir_is_ok_and_missing_dir_errs() {
        let dir = scratch("empty");
        let l = list(&dir).expect("空目录也算成功");
        assert!(l.entries.is_empty());
        assert_eq!((l.dirs, l.files, l.bytes), (0, 0, 0));
        assert!(list(&dir.join("nope")).is_err(), "不存在的目录要报错");
    }

    #[test]
    fn big_dir_is_truncated() {
        let dir = scratch("big");
        for i in 0..(MAX_ENTRIES + 10) {
            std::fs::write(dir.join(format!("f{i:05}.bin")), b"x").unwrap();
        }
        let l = list(&dir).expect("列目录");
        assert_eq!(l.entries.len(), MAX_ENTRIES);
        assert!(l.truncated, "超过上限要打截断标记");
    }

    #[test]
    fn local_label_formats_known_instant() {
        // 2024-01-02 03:04:05 UTC → 本地 = UTC+8 → 2024/01/02 11:04。
        // 本机时区固定 Asia/Shanghai（部署环境），DST 无关，可以硬断言。
        let secs = 1_704_164_645u64; // 1970 起秒
        let ft = secs * 10_000_000 + 116_444_736_000_000_000;
        assert_eq!(local_label(ft), "2024/01/02 11:04");
        // 1970 之前（FILETIME 小于 epoch 差）不显示时间，但不 panic。
        assert_eq!(local_label(0), "");
    }
}
