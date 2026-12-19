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
//!
//! 但"这个文件夹一共多大"只能递归 —— 那是 [`scan_total`]：后台线程 + 多 worker
//! 并行 + **只靠 `FindFirstFileExW` 拿属性与大小**（一个条目一次系统调用，不再
//! 为每项 `metadata()`），扫到一半可以取消。它和 [`list`] 共用同一套枚举原语
//! [`for_each_raw`]，区别只在"要不要下钻"。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_SYSTEM, FIND_FIRST_EX_LARGE_FETCH, FileTimeToLocalFileTime, FindClose,
    FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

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
    let mut listing = Listing::default();
    for_each_raw(path, |raw| {
        if hidden_or_system(raw.attrs) {
            return true;
        }
        if listing.entries.len() >= MAX_ENTRIES {
            listing.truncated = true;
            return false; // 到上限就停，不白扫剩下几万项
        }
        let size = if raw.is_dir { 0 } else { raw.size };
        if raw.is_dir {
            listing.dirs += 1;
        } else {
            listing.files += 1;
            listing.bytes += size;
        }
        listing.entries.push(Entry {
            name: raw.name,
            is_dir: raw.is_dir,
            size,
            time: local_label(raw.filetime),
        });
        true
    })?;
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

/// 目录里的**一条原始记录**（`WIN32_FIND_DATAW` 的一个子集）。
///
/// 特意带着 `attrs` / `filetime` / `size` 一起出厂：扫描只要计数与求和，不需要
/// 再回系统问一次（`std::fs::Metadata` 每个条目都要额外开句柄，那是热路径里最贵的一步）。
#[derive(Clone, Debug)]
pub struct RawEntry {
    pub name: String,
    pub is_dir: bool,
    /// 重解析点（junction / 符号链接）：递归时**必须跳过**，否则会绕成环。
    pub reparse: bool,
    pub size: u64,
    /// `FILETIME` 原值（UTC，100 ns 自 1601），喂给 [`local_label`] 才变成显示串。
    pub filetime: u64,
    pub attrs: u32,
}

/// 枚举 `dir` 的**一层**内容（含 `.` / `..`？不含，已过滤）。
///
/// 用 `FindFirstFileExW` + `FindExInfoBasic` + `FIND_FIRST_EX_LARGE_FETCH`：
/// - `FindExInfoBasic` 不返回短名（8.3），比 `FindExInfoStandard` 少一次内核查表；
/// - `LARGE_FETCH` 让系统按大块缓冲拉取，目录条目多时吞吐明显更好。
///
/// 打开失败返回 `Err`（不是目录 / 没权限 / 已删除），单个条目异常则直接忽略。
/// 回调返回 `false` 表示"够了，别再往下读"（[`list`] 到 [`MAX_ENTRIES`] 就用它提前收工）。
pub fn for_each_raw(dir: &Path, mut f: impl FnMut(RawEntry) -> bool) -> Result<(), String> {
    let pattern = wide(&dir.join("*"));
    // SAFETY: `pattern` 是 NUL 结尾的宽串且在本栈上存活到调用结束；`data` 与句柄都在
    // 本函数内独占，`FindClose` 在两条退出路径上都会走到。
    unsafe {
        let mut data = WIN32_FIND_DATAW::default();
        let Ok(handle) = FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut std::ffi::c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        ) else {
            return Err("打不开目录".to_string());
        };
        loop {
            let name = wide_to_string(&data.cFileName);
            let keep_going = if name != "." && name != ".." {
                let attrs = data.dwFileAttributes;
                f(RawEntry {
                    name,
                    is_dir: attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
                    reparse: attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
                    size: ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64,
                    filetime: ((data.ftLastWriteTime.dwHighDateTime as u64) << 32)
                        | data.ftLastWriteTime.dwLowDateTime as u64,
                    attrs,
                })
            } else {
                true
            };
            if !keep_going || FindNextFileW(handle, &mut data).is_err() {
                break;
            }
        }
        let _ = FindClose(handle);
    }
    Ok(())
}

/// `Path` → NUL 结尾宽串（`FindFirstFileExW` 只认宽字符）。
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;
    let mut v: Vec<u16> = path.as_os_str().encode_wide().collect();
    v.push(0);
    v
}

/// `cFileName`（定长 `[u16; 260]`，NUL 结尾）→ `String`。
fn wide_to_string(raw: &[u16]) -> String {
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    String::from_utf16_lossy(&raw[..len])
}

/// 是不是"资源管理器默认不显示"的条目。
fn hidden_or_system(attrs: u32) -> bool {
    attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0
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

/// 递归统计的累计值（**不含**根目录自身）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// 所有文件的字节和。
    pub bytes: u64,
    /// 文件总数。
    pub files: u64,
    /// 子目录总数（不含根）。
    pub dirs: u64,
    /// 是否被取消 —— 这时拿到的是不完整数字。
    pub cancelled: bool,
}

/// 扫描过程中每隔多久回一次进度（毫秒）。120 ms 约等于人眼"看起来连续"的上限，
/// 再密只是白烧 CPU（每次回调都要重画窗口）。
pub const SCAN_TICK_MS: u64 = 120;

/// 递归统计 `root` 下所有文件的字节和、文件数、目录数。
///
/// 设计要点（每一条都是为了"不让预览卡住、也不把机器拖死"）：
/// - **并行**：`available_parallelism().clamp(1, 8)` 个 worker 抢一个目录队列。
///   机械盘上并行不会更快，SSD 上快很多；上限 8 是为了不跟用户的其他程序抢 IO；
/// - **省系统调用**：目录枚举一次就拿到大小与属性（[`for_each_raw`]），
///   不像 `metadata()` 那样每个文件再开一次句柄；
/// - **防环**：跳过 `REPARSE_POINT`（junction / 符号链接），否则 `AppData` 这类
///   目录能绕出无限深度；
/// - **可取消**：`cancel` 置位后所有 worker 立刻收工，返回的 `Totals::cancelled` 为真；
/// - **进度**：`tick` 由**主线程**每 [`SCAN_TICK_MS`] 毫秒调一次（单线程回调，
///   调用方不必自己对它加锁）。
pub fn scan_total(root: &Path, cancel: &AtomicBool, mut tick: impl FnMut(&Totals)) -> Totals {
    /// 工作队列：`in_flight` 与队列放同一把锁 —— "队列空 + 有人在干活" 才继续等，
    /// 否则会误判收工、漏掉别人还没塞进来的子目录。
    struct Work {
        queue: Vec<PathBuf>,
        in_flight: usize,
    }
    enum Step {
        Work(PathBuf),
        Idle,
        Done,
    }

    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);
    let work = Mutex::new(Work {
        queue: vec![root.to_path_buf()],
        in_flight: 0,
    });
    let bytes = AtomicU64::new(0);
    let files = AtomicU64::new(0);
    let dirs = AtomicU64::new(0);
    // "还有几个 worker 没退出"——用 Condvar 等它归零，而不是死睡到下一个 tick：
    // 死睡的写法会让**任何**目录都至少耗时一个 tick（小目录从 0.2 ms 变 120 ms，
    // 实测时全套数字都被这个下限污染过）。
    let living = Mutex::new(workers);
    let finished = Condvar::new();

    let progress = || Totals {
        bytes: bytes.load(Ordering::Relaxed),
        files: files.load(Ordering::Relaxed),
        dirs: dirs.load(Ordering::Relaxed),
        cancelled: cancel.load(Ordering::Relaxed),
    };

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut subs: Vec<PathBuf> = Vec::new();
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let step = {
                        let Ok(mut w) = work.lock() else { break };
                        match w.queue.pop() {
                            Some(dir) => {
                                w.in_flight += 1;
                                Step::Work(dir)
                            }
                            None if w.in_flight == 0 => Step::Done,
                            None => Step::Idle,
                        }
                    };
                    let dir = match step {
                        Step::Work(dir) => dir,
                        Step::Idle => {
                            std::thread::yield_now();
                            continue;
                        }
                        Step::Done => break,
                    };
                    let mut add = Totals::default();
                    let _ = for_each_raw(&dir, |e| {
                        if e.reparse {
                            return true;
                        }
                        if e.is_dir {
                            add.dirs += 1;
                            subs.push(dir.join(&e.name));
                        } else {
                            add.files += 1;
                            add.bytes += e.size;
                        }
                        true
                    });
                    bytes.fetch_add(add.bytes, Ordering::Relaxed);
                    files.fetch_add(add.files, Ordering::Relaxed);
                    dirs.fetch_add(add.dirs, Ordering::Relaxed);
                    // 放锁、登记自己的产出，再把自己从 in_flight 里摘掉：
                    // 顺序不能反，否则别人可能看到"没人干活"提前收工。
                    if let Ok(mut w) = work.lock() {
                        w.in_flight -= 1;
                        w.queue.append(&mut subs);
                    }
                }
                let left = match living.lock() {
                    Ok(mut n) => {
                        *n -= 1;
                        *n
                    }
                    Err(_) => 0,
                };
                if left == 0 {
                    finished.notify_all();
                }
            });
        }
        // 主线程只做节流上报，不参与扫描（这样 tick 天然是单线程的）。
        // 有人退出会立刻唤醒；否则等到下一个 tick 报一次进度。
        loop {
            // 判断"是否全部收工"时短暂持锁，回调（tick）必须在锁外调 ——
            // 它要发窗口消息，持锁等于把 UI 线程也拖进来。
            let all_done = {
                let Ok(left) = living.lock() else { return };
                if *left == 0 {
                    true
                } else {
                    let Ok((left, _)) =
                        finished.wait_timeout(left, Duration::from_millis(SCAN_TICK_MS))
                    else {
                        return;
                    };
                    *left == 0
                }
            };
            tick(&progress());
            if all_done {
                break;
            }
        }
    });
    progress()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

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

    /// 实测用（默认不跑）：`QLR_SCAN_BENCH="C:\Windows;C:\Program Files"` 后
    /// `cargo test -p qlr-platform bench_scan_real_dirs -- --ignored --nocapture`。
    #[test]
    #[ignore = "要真实目录才有意义，默认不跑"]
    fn bench_scan_real_dirs() {
        let Ok(list) = std::env::var("QLR_SCAN_BENCH") else {
            eprintln!("设置 QLR_SCAN_BENCH 为用 ; 分隔的目录再跑");
            return;
        };
        for p in list.split(';').filter(|s| !s.trim().is_empty()) {
            let cancel = AtomicBool::new(false);
            let t0 = std::time::Instant::now();
            let t = scan_total(Path::new(p), &cancel, |_| {});
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            eprintln!(
                "{p} -> {} 文件 / {} 目录 / {:.2} GB / {:.1} ms（{:.0} 条目/ms）",
                t.files,
                t.dirs,
                t.bytes as f64 / 1e9,
                ms,
                (t.files + t.dirs) as f64 / ms.max(0.001)
            );
        }
    }

    /// 递归统计：跨层求和、目录计数、根自身不算目录。
    #[test]
    fn scan_total_sums_nested_tree() {
        let dir = scratch("scan-nested");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("root.bin"), vec![0u8; 4]).unwrap();
        std::fs::write(dir.join("a").join("one.bin"), vec![0u8; 10]).unwrap();
        std::fs::write(dir.join("a").join("b").join("two.bin"), vec![0u8; 100]).unwrap();

        let cancel = AtomicBool::new(false);
        let t = scan_total(&dir, &cancel, |_| {});
        assert_eq!(t.bytes, 114, "跨层字节和");
        assert_eq!(t.files, 3);
        assert_eq!(t.dirs, 2, "a + a/b，根不算");
        assert!(!t.cancelled);
    }

    /// 一开始就被取消：一条都不该扫，返回 `cancelled`。
    #[test]
    fn scan_total_honours_cancel() {
        let dir = scratch("scan-cancel");
        for i in 0..20 {
            let d = dir.join(format!("d{i}"));
            std::fs::create_dir_all(&d).unwrap();
            for j in 0..10 {
                std::fs::write(d.join(format!("f{j}.bin")), vec![0u8; 64]).unwrap();
            }
        }
        let cancel = AtomicBool::new(true);
        let t = scan_total(&dir, &cancel, |_| {});
        assert!(t.cancelled);
        assert_eq!(t.bytes, 0, "取消后不应再计入任何字节");
    }

    /// 目录符号链接（重解析点）必须跳过：它既是"同名子目录"，也是绕环的入口。
    #[test]
    fn scan_total_skips_reparse_points() {
        let dir = scratch("scan-link");
        std::fs::write(dir.join("real.bin"), vec![0u8; 4]).unwrap();
        let sub = dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("inner.bin"), vec![0u8; 2]).unwrap();
        let link = dir.join("link");
        // 没权限建符号链接的机器（未开开发者模式）直接跳过这条断言，不算失败。
        if std::os::windows::fs::symlink_dir(&sub, &link).is_err() {
            eprintln!("跳过：本机不允许创建目录符号链接");
            return;
        }

        let cancel = AtomicBool::new(false);
        let t = scan_total(&dir, &cancel, |_| {});
        assert_eq!(t.bytes, 6, "link 指向 sub，不应被再数一遍");
        assert_eq!(t.files, 2);
        assert_eq!(t.dirs, 1, "只有 sub；link 是重解析点，计数也跳过");
    }

    /// `for_each_raw` 与 `list` 的字段一致：大小、时间、目录位都对得上。
    #[test]
    fn raw_entries_match_listing() {
        let dir = scratch("raw");
        std::fs::create_dir(dir.join("d")).unwrap();
        std::fs::write(dir.join("f.bin"), vec![0u8; 7]).unwrap();

        let mut saw: Vec<(String, bool, u64, u64)> = Vec::new();
        for_each_raw(&dir, |e| {
            saw.push((e.name, e.is_dir, e.size, e.filetime));
            true
        })
        .unwrap();
        saw.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(saw.len(), 2);
        assert_eq!((saw[0].0.as_str(), saw[0].1, saw[0].2), ("d", true, 0));
        assert_eq!((saw[1].0.as_str(), saw[1].1, saw[1].2), ("f.bin", false, 7));
        assert!(
            saw.iter().all(|e| e.3 > 0),
            "修改时间应从 find data 直接拿到"
        );
    }
}
