//! 列表视图（压缩包 + 文件夹，1.7.3 / 1.15.15）：目录树构建 / 展平 / 排序、
//! 行度量、命中、滚动、绘制入口。
//!
//! 两者共用同一套行/滚动/命中/绘制代码，只有"树怎么长出来"不同：
//! - 压缩包（[`ListKind::Zip`]）：打开时一次性把中央目录展成整棵树，目录默认全展开；
//! - 文件夹（[`ListKind::Folder`]）：**懒加载** —— 打开只读一层，用户点开某个目录时
//!   才去读它的下一层（`qlr_platform::folder::list`）。原版 FolderViewer 是后台整树递归 +
//!   进度条，我们刻意不走那条路：预览窗该是"按下空格就有东西看"，不是等一个进度条。

use super::*;

/// 这套列表装的是什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListKind {
    /// zip/cbz/jar/war：整棵目录树一次建好，默认全展开。
    Zip,
    /// 真实文件夹：读一层，点开才往下读。
    Folder,
}

/// 目录树里的一个节点（目录或文件）。兄弟顺序在打开时就排好，绘制时只做一次整型 DFS。
pub(crate) struct ArchiveNode {
    /// 显示名（目录不带 `/`，绘制时才补）。
    pub(crate) name: String,
    /// 是否是目录。
    pub(crate) is_dir: bool,
    /// 解压后字节数（目录恒 0）。
    pub(crate) size: u64,
    /// 修改时间（取不到是空串）。
    pub(crate) time: String,
    /// 是否展开（只有目录有意义）。
    pub(crate) expanded: bool,
    /// 子节点是否已经读过（文件夹视图的懒加载标记；压缩包恒为 true）。
    pub(crate) loaded: bool,
    /// 父节点下标（文件夹视图靠它拼出绝对路径；压缩包也顺手记上，便于日志/调试）。
    pub(crate) parent: Option<usize>,
    /// 子节点下标（打开时就排好序：目录在前，同类按名字小写排序）。
    pub(crate) children: Vec<usize>,
}

/// 内置压缩包视图：整棵目录树 + 滚动行号 + 选中节点。
///
/// 为什么打开时就建树：滚动/折叠/悬停每次都要重新展平，边展平边拼字符串会把大包拖成
/// 每帧毫秒级；预建树之后展平只是一次整型 DFS（几千条目也只是一趟数组遍历）。
pub(crate) struct ArchiveView {
    pub(crate) path: std::path::PathBuf,
    /// 装的是压缩包还是文件夹。
    pub(crate) kind: ListKind,
    pub(crate) nodes: Vec<ArchiveNode>,
    /// 根的直接子节点。
    pub(crate) roots: Vec<usize>,
    /// 第一行对应的行号（滚动偏移按"行"算）。
    pub(crate) scroll: usize,
    /// 选中的**节点下标**（不是行号：折叠/展开后行号会变，节点不会）。
    pub(crate) selected: Option<usize>,
    /// 本层被截断过（单层条目超过 `folder::MAX_ENTRIES`），底栏要能说清"这里没显示全"。
    pub(crate) truncated: bool,
    /// 整个视图的文件夹/文件数（压缩包 = 全树；文件夹 = 本层）。底栏显示用。
    pub(crate) dirs: usize,
    pub(crate) files: usize,
    /// 解压后总大小（压缩包 = 中央目录 ui_size 之和；文件夹 = 本层字节数）。
    pub(crate) unpacked: u64,
    /// 包体大小（只对压缩包有意义；文件夹恒 0）。
    pub(crate) packed: u64,
}

pub(crate) static ARCHIVE: OnceLock<Mutex<Option<ArchiveView>>> = OnceLock::new();

pub(crate) fn archive_slot() -> &'static Mutex<Option<ArchiveView>> {
    ARCHIVE.get_or_init(|| Mutex::new(None))
}

/// 递归统计（1.15.16）：一次文件夹预览对应一个后台扫描任务。
pub(crate) struct ScanState {
    /// 扫的是哪个根目录。**校验用**：换了目录之后旧任务迟到的数字不许盖上来。
    pub(crate) root: std::path::PathBuf,
    /// 最近一次的累计值（worker 每 120 ms 写一次，UI 只读）。
    pub(crate) totals: Mutex<qlr_platform::folder::Totals>,
    /// 取消标记：换目录 / 关预览时置位，worker 立刻收工（不 join，让它自己退）。
    pub(crate) cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// worker 已经收工，`totals` 是最终值。
    pub(crate) done: bool,
}

pub(crate) static SCAN: OnceLock<Mutex<Option<ScanState>>> = OnceLock::new();

/// 扫完的结果按根目录缓存：同一个文件夹再次预览直接出数字，不重扫。
///
/// 只留最近 [`SCAN_CACHE_CAP`] 个目录（顺序 LRU）：用户来回切两三个文件夹是常态，
/// 缓存无上限又会让长时间挂着的实例白占内存。
const SCAN_CACHE_CAP: usize = 16;
static SCAN_CACHE: OnceLock<Mutex<Vec<(std::path::PathBuf, qlr_platform::folder::Totals)>>> =
    OnceLock::new();

fn scan_slot() -> &'static Mutex<Option<ScanState>> {
    SCAN.get_or_init(|| Mutex::new(None))
}

fn scan_cache() -> &'static Mutex<Vec<(std::path::PathBuf, qlr_platform::folder::Totals)>> {
    SCAN_CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// 写一次进度；`root` 对不上（换目录了）或已经收工就丢弃，返回 `false`。
fn store_scan_totals(
    root: &Path,
    totals: qlr_platform::folder::Totals,
    final_totals: bool,
) -> bool {
    let Ok(mut slot) = scan_slot().lock() else {
        return false;
    };
    let Some(state) = slot.as_mut() else {
        return false;
    };
    if state.root != root || (state.done && !final_totals) {
        return false;
    }
    if let Ok(mut t) = state.totals.lock() {
        *t = totals;
    }
    if final_totals {
        state.done = true;
    }
    true
}

/// 记住一个目录的最终统计（命中缓存后直接落库给下次用）。
fn remember_scan(root: &Path, totals: qlr_platform::folder::Totals) {
    if totals.cancelled {
        return;
    }
    let Ok(mut cache) = scan_cache().lock() else {
        return;
    };
    cache.retain(|(p, _)| p != root);
    cache.insert(0, (root.to_path_buf(), totals));
    cache.truncate(SCAN_CACHE_CAP);
}

/// 取消当前扫描（换文件 / 关预览时调）。不 join：worker 自己看到标记就退。
pub(crate) fn cancel_scan() {
    let Ok(mut slot) = scan_slot().lock() else {
        return;
    };
    if let Some(state) = slot.take() {
        state
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 开始统计 `root` 的总大小（1.15.16）。
///
/// 三条路：
/// 1. 缓存命中 → 直接给数字，一条线程都不起；
/// 2. 否则起一条后台线程跑 `qlr_platform::folder::scan_total`；
/// 3. 每 120 ms 把进度写进扫描槽并 `PostMessage(WM_QLR_FOLDER_SCAN)` 唤醒 UI 重画底栏。
///
/// **不在 UI 线程做任何 IO**：用户翻一个 40 万文件的目录时预览窗照样能滚。
pub(crate) fn start_scan(hwnd: HWND, root: &Path) {
    cancel_scan();
    let root_buf = root.to_path_buf();
    // 缓存命中：直接标成"已完成"，仍然投一次消息让底栏立刻刷新。
    let cached = scan_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.iter().find(|(p, _)| p == root).map(|(_, t)| *t));
    if let Some(totals) = cached {
        if let Ok(mut slot) = scan_slot().lock() {
            *slot = Some(ScanState {
                root: root_buf,
                totals: Mutex::new(totals),
                cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                done: true,
            });
        }
        log_debug!(
            SCOPE,
            "SCAN 命中缓存：{} 个文件夹 · {} 个文件 · {}",
            totals.dirs,
            totals.files,
            human_size(totals.bytes)
        );
        window::invalidate(hwnd);
        return;
    }

    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if let Ok(mut slot) = scan_slot().lock() {
        *slot = Some(ScanState {
            root: root_buf.clone(),
            totals: Mutex::new(qlr_platform::folder::Totals::default()),
            cancel: std::sync::Arc::clone(&cancel),
            done: false,
        });
    }
    // HWND 不是 Send：只把裸值搬进线程，在线程里重建（同 `update.rs` 的做法）。
    let hwnd_raw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
        let started = std::time::Instant::now();
        let root = root_buf;
        let totals = qlr_platform::folder::scan_total(&root, &cancel, |progress| {
            if store_scan_totals(&root, *progress, false) {
                window::post(hwnd, ipc::WM_QLR_FOLDER_SCAN);
            }
        });
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        if store_scan_totals(&root, totals, true) {
            window::post(hwnd, ipc::WM_QLR_FOLDER_SCAN);
        }
        if totals.cancelled {
            log_debug!(SCOPE, "SCAN 取消：{}", root.display());
            return;
        }
        remember_scan(&root, totals);
        log_info!(
            SCOPE,
            "SCAN {} -> {} 个文件夹 · {} 个文件 · 共 {}（{:.1} ms）",
            root.display(),
            totals.dirs,
            totals.files,
            human_size(totals.bytes),
            ms
        );
    });
}

/// 底栏文字（文件夹视图）：有递归数字就用递归的，没有就退回"本层"数字。
pub(crate) fn folder_footer(
    kind: ListKind,
    local_dirs: usize,
    local_files: usize,
    truncated: bool,
) -> Option<String> {
    if kind != ListKind::Folder {
        return None;
    }
    let scan = scan_slot().lock().ok().and_then(|slot| {
        slot.as_ref()
            .map(|s| (s.totals.lock().map(|t| *t).unwrap_or_default(), s.done))
    });
    let mut text = match scan {
        // 已经扫出东西来了：不管完没完都显示递归数字，扫完加"共"。
        Some((t, done)) if t.files + t.dirs > 0 => {
            if done {
                format!(
                    "{} 个文件夹，{} 个文件 · 共 {}",
                    t.dirs,
                    t.files,
                    human_size(t.bytes)
                )
            } else {
                format!(
                    "{} 个文件夹，{} 个文件 · {} · 统计中…",
                    t.dirs,
                    t.files,
                    human_size(t.bytes)
                )
            }
        }
        // 刚开始扫，还一条都没数到：先显示本层数字，别让底栏突然变空。
        Some((_, false)) => format!("{local_dirs} 个文件夹，{local_files} 个文件 · 统计中…"),
        None | Some((_, true)) => format!("{local_dirs} 个文件夹，{local_files} 个文件"),
    };
    if truncated {
        text.push_str(" · 条目过多，已截断");
    }
    Some(text)
}

/// 底栏文字（压缩包视图，1.15.16）：条目数 + 解压后大小 + 包体大小。
///
/// 用户要求"和文件夹预览一样在下面显示大小"。压缩包没有递归扫描这个环节，
/// 数字在打开时就从中央目录一次算好了（`parsed.uncompressed` + 磁盘上的分节字节数），
/// 所以这里不需要"统计中…"这种中间态。
pub(crate) fn zip_footer(
    dirs: usize,
    files: usize,
    unpacked: u64,
    packed: u64,
    truncated: bool,
) -> String {
    let mut text = format!(
        "{} 个文件夹，{} 个文件 · 解压后 {}",
        dirs,
        files,
        human_size(unpacked)
    );
    if packed > 0 {
        text.push_str(&format!(" · 包体 {}", human_size(packed)));
    }
    if truncated {
        text.push_str(" · 条目过多，已截断");
    }
    text
}

/// 底栏文字总入口：按视图类型分派（文件夹走递归扫描，压缩包走中央目录）。
pub(crate) fn archive_footer(
    kind: ListKind,
    dirs: usize,
    files: usize,
    truncated: bool,
    unpacked: u64,
    packed: u64,
) -> Option<String> {
    match kind {
        ListKind::Folder => folder_footer(kind, dirs, files, truncated),
        ListKind::Zip if dirs + files > 0 => {
            Some(zip_footer(dirs, files, unpacked, packed, truncated))
        }
        ListKind::Zip => None,
    }
}

pub(crate) fn is_archive(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "zip" | "cbz" | "jar" | "war"
    )
}

/// 是不是"文件夹预览"该接的路径。
///
/// 盘符根（`C:\`）**不接**：和原版 FolderViewer 一致（`Path.GetPathRoot(path) == path` 时返回 false）。
/// 读盘符根是"十万项 + 全是系统目录"的最坏情况，预览窗给不出有用信息，还容易卡住。
pub(crate) fn is_folder(path: &Path) -> bool {
    path.is_dir() && path.parent().is_some()
}

/// 打开压缩包 / 文件夹并建目录树。失败返回 false，调用方退回"不支持"（响一声收起）。
pub(crate) fn open_archive_view(path: &Path) -> bool {
    if path.is_dir() {
        return open_folder_view(path);
    }
    let Ok(parsed) = qlr_render::archive::open(path) else {
        log_warn!(SCOPE, "压缩包解析失败：{}", path.display());
        return false;
    };
    let (nodes, roots) = build_archive_tree(&parsed.entries);
    log_info!(
        SCOPE,
        "ARCHIVE {} 个文件夹 · {} 个文件 · 解压后 {}（目录树 {} 个节点）",
        parsed.dirs,
        parsed.files,
        human_size(parsed.uncompressed),
        nodes.len()
    );
    if let Ok(mut slot) = archive_slot().lock() {
        let mut dirs = 0usize;
        let mut files = 0usize;
        for node in &nodes {
            if node.is_dir {
                dirs += 1;
            } else {
                files += 1;
            }
        }
        *slot = Some(ArchiveView {
            path: path.to_path_buf(),
            kind: ListKind::Zip,
            nodes,
            roots,
            scroll: 0,
            selected: None,
            truncated: false,
            dirs,
            files,
            unpacked: parsed.uncompressed,
            // 包体大小取磁盘上的真实字节数（比中央目录累加更直观，也含压缩包自身的元数据开销）。
            packed: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        });
    }
    true
}

/// 打开文件夹：只读**一层**，目录节点标 `loaded = false`，等用户点开再读。
fn open_folder_view(path: &Path) -> bool {
    let Ok(listing) = qlr_platform::folder::list(path) else {
        log_warn!(SCOPE, "文件夹读不到：{}", path.display());
        return false;
    };
    let (nodes, roots) = folder_nodes(&listing.entries, None);
    log_info!(
        SCOPE,
        "FOLDER {} 个文件夹 · {} 个文件 · 本层 {}（顶层 {} 行{}）",
        listing.dirs,
        listing.files,
        human_size(listing.bytes),
        roots.len(),
        if listing.truncated {
            "，已截断"
        } else {
            ""
        }
    );
    if let Ok(mut slot) = archive_slot().lock() {
        let mut dirs = 0usize;
        let mut files = 0usize;
        for node in &nodes {
            if node.is_dir {
                dirs += 1;
            } else {
                files += 1;
            }
        }
        *slot = Some(ArchiveView {
            path: path.to_path_buf(),
            kind: ListKind::Folder,
            nodes,
            roots,
            scroll: 0,
            selected: None,
            truncated: listing.truncated,
            dirs,
            files,
            unpacked: listing.bytes,
            packed: 0,
        });
    }
    true
}

/// 把一层目录条目变成节点（`parent` 给"展开子目录"用；顶层是 `None`）。
///
/// 排序在 `qlr_platform::folder::list` 里已经做过（文件夹在前、名字大小写不敏感），
/// 这里不再排一遍。
pub(crate) fn folder_nodes(
    entries: &[qlr_platform::folder::Entry],
    parent: Option<usize>,
) -> (Vec<ArchiveNode>, Vec<usize>) {
    let mut nodes = Vec::with_capacity(entries.len());
    let mut ids = Vec::with_capacity(entries.len());
    for entry in entries {
        ids.push(nodes.len());
        nodes.push(ArchiveNode {
            name: entry.name.clone(),
            is_dir: entry.is_dir,
            size: entry.size,
            time: entry.time.clone(),
            // 文件夹默认收起：预览窗先把"这一层有什么"摊开，用户再按需往下钻。
            expanded: false,
            loaded: false,
            parent,
            children: Vec::new(),
        });
    }
    (nodes, ids)
}

/// 节点在磁盘上的绝对路径（文件夹视图用；压缩包节点别调它，那路径不存在）。
///
/// 靠 `parent` 链往上走到顶，再把名字按顺序拼到 `view.path` 后面 —— 不用给每个节点
/// 存一份 `PathBuf`：一万个条目就是一万条重复前缀。
pub(crate) fn node_path(view: &ArchiveView, node: usize) -> Option<std::path::PathBuf> {
    let mut chain: Vec<&str> = Vec::new();
    let mut cur = Some(node);
    // 越深链越长，但目录深度不可能有一万个；上限只为防"parent 环"（不该存在）把界面卡死。
    while let Some(id) = cur {
        if chain.len() > 256 {
            return None;
        }
        let n = view.nodes.get(id)?;
        chain.push(n.name.as_str());
        cur = n.parent;
    }
    chain.reverse();
    let mut path = view.path.clone();
    for name in chain {
        path.push(name);
    }
    Some(path)
}

/// 读目录节点的下一层（文件夹视图的懒加载）。
///
/// 返回 `true` = 确实读过了（`loaded` 已置位）。读失败只记日志、保持"未加载"，
/// 用户再点一次还会重试 —— 网络盘掉线时不至于把节点永久钉死成"空"。
///
/// 注意：**在持锁状态下调用**（`archive_click` 里），所以这里只做文件 IO，
/// 绝不碰窗口/COM（见 AGENTS 5.1）。
pub(crate) fn load_folder_children(view: &mut ArchiveView, node: usize) -> bool {
    if view.nodes.get(node).is_none_or(|n| n.loaded) {
        return false;
    }
    let Some(dir) = node_path(view, node) else {
        return false;
    };
    let listed = qlr_platform::folder::list(&dir);
    let listing = match listed {
        Ok(listing) => listing,
        Err(e) => {
            log_warn!(SCOPE, "子目录读不到（{}）：{e}", dir.display());
            return false;
        }
    };
    let base = view.nodes.len();
    let (kids, ids) = folder_nodes(&listing.entries, Some(node));
    view.nodes.extend(kids);
    // 下标是"相对本层"的，平移到全局下标（`nodes` 是追加的，`base` 就是偏移）。
    let shifted: Vec<usize> = ids.into_iter().map(|i| i + base).collect();
    let n = &mut view.nodes[node];
    n.children = shifted;
    n.loaded = true;
    if listing.truncated {
        view.truncated = true;
    }
    log_debug!(
        SCOPE,
        "FOLDER 展开 {}：{} 个文件夹 · {} 个文件（本层 {}）",
        dir.display(),
        listing.dirs,
        listing.files,
        human_size(listing.bytes)
    );
    true
}

/// 把中央目录的线性条目表搭成树（1.7.3）。
///
/// 两件事必须在这里做掉，绘制路径就不必再管：
/// 1. **补目录**：很多打包器（含 `python zipfile`、`Compress-Archive` 的部分路径）不写
///    目录条目，只靠条目的 `/` 前缀推断，否则树是散的；
/// 2. **排序**：目录在前、同类按名字小写排，跟资源管理器的习惯一致。
pub(crate) fn build_archive_tree(
    entries: &[qlr_render::archive::Entry],
) -> (Vec<ArchiveNode>, Vec<usize>) {
    let mut nodes: Vec<ArchiveNode> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut dirs: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    // 先建目录：这样 "src/" 一定排在 "src/main.rs" 前面，不依赖条目顺序。
    for entry in entries.iter().filter(|entry| entry.is_dir) {
        let path = entry.path.trim_end_matches('/');
        if !path.is_empty() {
            ensure_archive_dir(path, &entry.time, &mut nodes, &mut roots, &mut dirs);
        }
    }
    for entry in entries.iter().filter(|entry| !entry.is_dir) {
        let path = entry.path.trim_end_matches('/');
        if path.is_empty() {
            continue;
        }
        let id = nodes.len();
        nodes.push(ArchiveNode {
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            is_dir: false,
            size: entry.size,
            time: entry.time.clone(),
            expanded: false,
            loaded: true,
            parent: None,
            children: Vec::new(),
        });
        match path.rsplit_once('/') {
            Some((parent, _)) if !parent.is_empty() => {
                match ensure_archive_dir(parent, "", &mut nodes, &mut roots, &mut dirs) {
                    Some(pid) => {
                        nodes[id].parent = Some(pid);
                        nodes[pid].children.push(id);
                    }
                    None => roots.push(id),
                }
            }
            _ => roots.push(id),
        }
    }
    sort_archive_children(&mut nodes);
    sort_archive_ids(&mut roots, &nodes);
    (nodes, roots)
}

/// 确保目录 `full` 在树里，返回它的节点下标（父目录链递归补齐）。
///
/// `time` 只在"由目录条目本身建出来"时有值；补齐出来的中间目录没有时间戳。
///
/// 防御：`full` 末尾的 `/` 一律先去掉——条目表里目录路径本应已经去掉（`archive.rs` 的
/// `clean`），但这里再兜一次：`"a/"` 直接喂进来会 `rsplit_once('/')` 成 (`"a"`, `""`)，
/// 于是凭空多出一个名字为空的目录行（1.7.3 单测逮到过）。
pub(crate) fn ensure_archive_dir(
    full: &str,
    time: &str,
    nodes: &mut Vec<ArchiveNode>,
    roots: &mut Vec<usize>,
    dirs: &mut std::collections::HashMap<String, usize>,
) -> Option<usize> {
    let full = full.trim_end_matches('/');
    if full.is_empty() {
        return None;
    }
    if let Some(&id) = dirs.get(full) {
        return Some(id);
    }
    let (parent, name) = match full.rsplit_once('/') {
        Some((parent, name)) if !parent.is_empty() => (Some(parent), name),
        Some((_, name)) => (None, name),
        None => (None, full),
    };
    let id = nodes.len();
    nodes.push(ArchiveNode {
        name: name.to_string(),
        is_dir: true,
        size: 0,
        time: time.to_string(),
        expanded: true,
        loaded: true,
        parent: None,
        children: Vec::new(),
    });
    dirs.insert(full.to_string(), id);
    match parent {
        Some(parent) => {
            if let Some(pid) = ensure_archive_dir(parent, "", nodes, roots, dirs) {
                nodes[id].parent = Some(pid);
                nodes[pid].children.push(id);
            } else {
                roots.push(id);
            }
        }
        None => roots.push(id),
    }
    Some(id)
}

/// 目录在前，同类按名字小写排（大小写只用来打破平手，保证顺序稳定）。
pub(crate) fn cmp_archive_nodes(a: &ArchiveNode, b: &ArchiveNode) -> std::cmp::Ordering {
    b.is_dir
        .cmp(&a.is_dir)
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.name.cmp(&b.name))
}

pub(crate) fn sort_archive_ids(ids: &mut [usize], nodes: &[ArchiveNode]) {
    ids.sort_by(|a, b| cmp_archive_nodes(&nodes[*a], &nodes[*b]));
}

pub(crate) fn sort_archive_children(nodes: &mut [ArchiveNode]) {
    for i in 0..nodes.len() {
        // 先把子表搬出来再排：否则同时要 `&mut nodes[i]` 和 `&nodes[..]`。
        let mut kids = std::mem::take(&mut nodes[i].children);
        kids.sort_by(|a, b| cmp_archive_nodes(&nodes[*a], &nodes[*b]));
        nodes[i].children = kids;
    }
}

/// 按展开状态把树展平成"行"：`(节点下标, 缩进层级)`。
pub(crate) fn flatten_archive(nodes: &[ArchiveNode], roots: &[usize]) -> Vec<(usize, usize)> {
    fn walk(nodes: &[ArchiveNode], ids: &[usize], depth: usize, out: &mut Vec<(usize, usize)>) {
        for &id in ids {
            out.push((id, depth));
            let node = &nodes[id];
            if node.is_dir && node.expanded {
                walk(nodes, &node.children, depth + 1, out);
            }
        }
    }
    let mut out = Vec::with_capacity(nodes.len());
    walk(nodes, roots, 0, &mut out);
    out
}

pub(crate) fn clear_archive_view() {
    // 扫描任务跟着视图走：视图没了（换文件 / 关预览），后台还没数完的目录也没意义了。
    cancel_scan();
    if let Ok(mut slot) = archive_slot().lock() {
        *slot = None;
    }
}

/// 一行：已经展开成绘制/命中测试直接可用的一组值。
pub(crate) struct ArchiveRow {
    /// 树节点下标（点击折叠时用它定位节点：行号会随折叠变，节点不会）。
    pub(crate) node: usize,
    /// 缩进层级。
    pub(crate) depth: usize,
    pub(crate) is_dir: bool,
    pub(crate) expanded: bool,
    /// 显示名（目录补了 `/`）。
    pub(crate) name: String,
    /// 右列：大小（目录留空）。
    pub(crate) size: String,
    /// 右列：时间。
    pub(crate) time: String,
}

/// 当前可见行（按展开状态把树展平）。
pub(crate) fn archive_rows() -> Vec<ArchiveRow> {
    let Ok(slot) = archive_slot().lock() else {
        return Vec::new();
    };
    let Some(view) = slot.as_ref() else {
        return Vec::new();
    };
    flatten_archive(&view.nodes, &view.roots)
        .into_iter()
        .map(|(node, depth)| {
            let entry = &view.nodes[node];
            ArchiveRow {
                node,
                depth,
                is_dir: entry.is_dir,
                expanded: entry.expanded,
                // 压缩包沿用 "dir/" 的老观感；文件夹不补斜杠 —— 资源管理器就不补，
                // 而且文件夹行将来要带图标，`名字/` 看着像路径不像条目。
                name: if entry.is_dir && view.kind == ListKind::Zip {
                    format!("{}/", entry.name)
                } else {
                    entry.name.clone()
                },
                size: if entry.is_dir {
                    String::new()
                } else {
                    human_size(entry.size)
                },
                time: entry.time.clone(),
            }
        })
        .collect()
}

/// 点 `y` 落在第几行（已加上当前滚动偏移）。落在内容区之外返回 `None`。
///
/// 口径必须和 `window::paint_list` 完全一致：起点同样加 `window::text_padding_top()`，
/// 行高同样用 `window::list_row_height()`，否则"看到的行"和"点到的行"会差一行。
pub(crate) fn archive_row_index(content: RECT, scroll: usize, y: i32) -> Option<usize> {
    let top = content.top + window::text_padding_top();
    if y < top || y >= content.bottom {
        return None;
    }
    Some(scroll + ((y - top) / window::list_row_height()) as usize)
}

/// 底栏占的高度：只有文件夹视图有（压缩包保持老观感，0 = 没有底栏）。
pub(crate) fn footer_height(kind: ListKind) -> i32 {
    match kind {
        // 1.15.16：压缩包也加一条（用户要求"压缩包预览最下方显示压缩包大小"），
        // 两条底栏高度一致，行区域、命中测试、一屏行数三处继续共用同一个数。
        ListKind::Folder | ListKind::Zip => window::list_footer_height(),
    }
}

/// 真正给行用的区域：内容区减掉底栏。命中测试、一屏行数、绘制三处必须同口径。
pub(crate) fn rows_area(content: RECT, kind: ListKind) -> RECT {
    RECT {
        bottom: content.bottom - footer_height(kind),
        ..content
    }
}

/// 压缩包列表的点击（1.7.3）：选中这一行；目录再翻转展开。
///
/// 返回 `true` = 这次点击被列表吃掉了。不的话会落到 `on_drag_start`，
/// 用户点一下目录就等于把整个窗口拖走。
pub(crate) fn archive_click(hwnd: HWND, lparam: LPARAM) -> bool {
    if !has_archive_view() {
        return false;
    }
    let (x, y) = client_xy(lparam);
    let layout = frame(hwnd);
    if !point_in(x, y, layout.content) {
        return false;
    }
    let Ok(mut slot) = archive_slot().lock() else {
        return false;
    };
    let Some(view) = slot.as_mut() else {
        return false;
    };
    let rows = rows_area(layout.content, view.kind);
    // 点在底栏上：吃掉，别落成"拖窗口"。
    if y >= rows.bottom {
        return true;
    }
    let Some(index) = archive_row_index(rows, view.scroll, y) else {
        return false;
    };
    let flat = flatten_archive(&view.nodes, &view.roots);
    let Some(&(node, _)) = flat.get(index) else {
        // 点在最后一行下面的空白：吃掉，别变成拖窗口。
        return true;
    };
    view.selected = Some(node);
    let (name, is_dir) = (view.nodes[node].name.clone(), view.nodes[node].is_dir);
    if is_dir {
        // 文件夹视图：展开前先把这一层读出来（懒加载）。读失败就保持收起，
        // 只把这次点击吃掉 —— 不然后面会当成拖窗口，用户点一下目录窗口就跑了。
        if view.kind == ListKind::Folder
            && !view.nodes[node].expanded
            && !view.nodes[node].loaded
            && !load_folder_children(view, node)
        {
            drop(slot);
            window::invalidate(hwnd);
            return true;
        }
        view.nodes[node].expanded = !view.nodes[node].expanded;
    }
    // 折叠之后行数变少，滚动位置可能越界：按"一屏几行"重新夹一次。
    let total = flatten_archive(&view.nodes, &view.roots).len();
    let per_screen = archive_rows_per_screen_for(layout.content, view.kind);
    view.scroll = view.scroll.min(total.saturating_sub(per_screen));
    let (scroll, expanded) = (view.scroll, view.nodes[node].expanded);
    drop(slot);
    if is_dir {
        log_debug!(
            SCOPE,
            "ARCHIVE 点击 {name}/ 展开={expanded}（共 {total} 行，第 {index} 行，scroll={scroll}）"
        );
    }
    window::invalidate(hwnd);
    true
}

/// 压缩包列表的滚轮（1.7.3）：按行滚，到头就停。
///
/// 无论有没有真的动，都返回 `true`（"这个滚轮我处理了"）——否则会继续往下走成
/// 图片缩放或 PDF 翻页。
pub(crate) fn archive_scroll_by(rows: isize) -> bool {
    if !has_archive_view() {
        return false;
    }
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let hwnd = preview.raw();
    let layout = frame(hwnd);
    let per_screen = archive_rows_per_screen(layout.content);
    let Ok(mut slot) = archive_slot().lock() else {
        return false;
    };
    let Some(view) = slot.as_mut() else {
        return false;
    };
    let total = flatten_archive(&view.nodes, &view.roots).len();
    let max = total.saturating_sub(per_screen);
    let next = (view.scroll as isize + rows).clamp(0, max as isize) as usize;
    let moved = next != view.scroll;
    view.scroll = next;
    drop(slot);
    if moved {
        log_debug!(
            SCOPE,
            "ARCHIVE 滚动 {next}/{max}（一屏 {per_screen} 行，共 {total} 行）"
        );
        window::invalidate(hwnd);
    }
    true
}

/// 压缩包列表的滚动条信息（内容单位 = 行）。放得下返回 `None`。
pub(crate) fn archive_scroll_info(area: RECT) -> Option<window::ScrollInfo> {
    let per_screen = archive_rows_per_screen(area) as f32;
    let slot = archive_slot().lock().ok()?;
    let view = slot.as_ref()?;
    let total = flatten_archive(&view.nodes, &view.roots).len() as f32;
    window::ScrollInfo::new(view.scroll as f32, per_screen, total)
}

/// 当前是否有内置压缩包视图（`repaint` 用它决定走列表通道还是文本通道）。
pub(crate) fn has_archive_view() -> bool {
    archive_slot()
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false)
}

/// 「在其他应用打开」在文件夹/压缩包视图里应该打开谁（1.15.16）。
///
/// 返回 `(路径, 是否目录)`：
///
/// - 选中的是**文件**（文件夹视图里点了某一行文件） → 那个文件；
/// - 选中的是**目录**（点了子目录那一行） → 那个目录，交给资源管理器；
/// - **没选中** → 正在预览的这个文件夹，交给资源管理器；
/// - 压缩包视图（节点在包内、磁盘上没有对应路径）→ `None`，调用方保持旧行为
///   （打开包文件本身）。
///
/// 锁内只拷路径，`ShellExecuteW` 由调用方在锁外调（#128：持锁不许碰 COM/窗口）。
pub(crate) fn open_external_target() -> Option<(std::path::PathBuf, bool)> {
    let slot = archive_slot().lock().ok()?;
    slot.as_ref().and_then(open_external_target_of)
}

/// [`open_external_target`] 的纯函数版本（单测直接喂一个 `ArchiveView`，不碰全局槽）。
pub(crate) fn open_external_target_of(view: &ArchiveView) -> Option<(std::path::PathBuf, bool)> {
    if view.kind != ListKind::Folder {
        return None;
    }
    match view.selected {
        Some(node) => {
            let is_dir = view.nodes.get(node)?.is_dir;
            node_path(view, node).map(|p| (p, is_dir))
        }
        None => Some((view.path.clone(), true)),
    }
}

/// 一屏能放下几行。绘制与滚轮/命中测试共用同一份口径，否则"看到的行"和"点到的行"会错位。
pub(crate) fn archive_rows_per_screen(content: RECT) -> usize {
    // 文件夹视图的底栏要从行区域里减掉，否则最后一行会被底栏压住。
    let kind = archive_slot()
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|v| v.kind))
        .unwrap_or(ListKind::Zip);
    archive_rows_per_screen_for(content, kind)
}

/// 同上，但 kind 由调用方给：**持锁时**调这个，别调上面那个（会自锁）。
pub(crate) fn archive_rows_per_screen_for(content: RECT, kind: ListKind) -> usize {
    let rows = rows_area(content, kind);
    ((rows.bottom - rows.top) / window::list_row_height()).max(1) as usize
}

/// 画压缩包列表（1.7.3）。
pub(crate) fn paint_archive(hwnd: HWND) {
    // 一次性把要用的字段拷出来、**立刻放锁**再往下走。
    // 铁律：`archive_rows()` 自己也要锁 `archive_slot`，在持有该锁时调用它 = 自锁死
    // （表现：窗口一片黑、界面卡住）。1.7.3 踩过，别再把读取塞回锁里。
    #[allow(clippy::type_complexity)]
    let (
        title,
        selected,
        sel_is_file,
        scroll,
        kind,
        local_dirs,
        local_files,
        truncated,
        unpacked,
        packed,
    ) = {
        let Ok(slot) = archive_slot().lock() else {
            return;
        };
        let Some(view) = slot.as_ref() else {
            return;
        };
        let title = view
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        // 条目数与大小在打开时就记在视图里（1.15.16）：压缩包的底栏要显示全树口径，
        // 不能像以前那样只数第一层。
        (
            title,
            view.selected,
            // 「在其他应用打开」按钮的提示要看选中项：选的是文件就开文件，
            // 否则开资源管理器（1.15.16）。
            view.selected
                .and_then(|n| view.nodes.get(n))
                .map(|n| !n.is_dir)
                .unwrap_or(false),
            view.scroll,
            view.kind,
            view.dirs,
            view.files,
            view.truncated,
            view.unpacked,
            view.packed,
        )
    };
    // 末尾这句必须**出了视图锁**再取：`folder_footer` 要锁扫描槽，别在持锁时跨模块自锁
    // （1.15.15 的 #300 就是这么踩的）。
    let footer = archive_footer(kind, local_dirs, local_files, truncated, unpacked, packed);
    // 顶栏的悬停/锁状态和文本通道共用一份（1.7.3）：列表视图的顶栏也是同一套按钮。
    let hover = with_state(|s| s.hover_button).flatten();
    let pinned = with_state(|s| s.pinned).unwrap_or(false);
    let hint = hover.map(|button| match button {
        window::ChromeButton::External => {
            if sel_is_file {
                "用其他应用打开选中的文件"
            } else if kind == ListKind::Folder {
                "在资源管理器中打开"
            } else {
                "在其他应用打开"
            }
        }
        window::ChromeButton::Close => "关闭预览",
        window::ChromeButton::Pin => {
            if pinned {
                "已阻止关闭（Esc/空格关不掉）"
            } else {
                "阻止关闭（开了就不能取消）"
            }
        }
        window::ChromeButton::ZoomIn => "放大文字",
        window::ChromeButton::ZoomOut => "缩小文字",
    });
    let rows = archive_rows();
    let layout = frame(hwnd);
    let rows_per_screen = archive_rows_per_screen_for(layout.content, kind);
    let path_name = title;
    let start = scroll.min(rows.len());
    let end = (start + rows_per_screen).min(rows.len());
    let page: Vec<window::ListRow<'_>> = rows[start..end]
        .iter()
        .map(|row| window::ListRow {
            depth: row.depth,
            is_dir: row.is_dir,
            expanded: row.expanded,
            name: &row.name,
            size: &row.size,
            time: &row.time,
            selected: selected == Some(row.node),
        })
        .collect();
    let toast = current_toast();
    let chrome = window::Chrome {
        title: &path_name,
        page: None,
        hover,
        hint,
        toast: toast.as_deref(),
        pinned,
        zoom: false,
        compact: super::chrome::chrome_compact(),
        overlay: super::chrome::chrome_overlay(),
    };
    // 滚动条（1.7.3）：`paint_overlays` 里的那条按 `scroll_info()`（文本行/PDF 页）算，
    // 压缩包的"内容单位"是展平后的行，所以单独画一条；并和列表内容画进同一块内存 DC、
    // 整窗一次上屏（1.5.2 同款修法，消除侧栏频闪）。最外圈发丝边另画。
    let overlay = |hdc: HDC, content: RECT| {
        if layout.bar.is_some()
            && let Some(info) = archive_scroll_info(layout.below_chrome)
        {
            window::paint_scrollbar_dc(hdc, layout.below_chrome, info, false);
        }
        paint_overlays_dc(hdc, &layout, content);
        // 悬停缩略图卡片（1.16.x）：**最后**画，盖在滚动条与提示之上。
        paint_thumb_card_dc(hdc, layout.content);
    };
    window::paint_list_with_footer(
        hwnd,
        Some(&chrome),
        Some(layout.content),
        &page,
        footer.as_deref(),
        Some(&overlay),
    );
    window::paint_window_frame(hwnd);
}

// ---------------------------------------------------------------------------
// 悬停缩略图卡片（1.16.x）
// ---------------------------------------------------------------------------
//
// 交互只有一条：鼠标在**文件夹视图**的某一行上停 400 ms，右下角弹一张卡片
// （缩略图 + 文件名 + 大小）；离开行、滚动、改大小、换文件、失活、销毁立刻收。
//
// 为什么状态机放这儿而不是 `boot.rs`：
// - "这一行是哪个文件"是列表自己的知识（`rows_area` / `archive_row_index` /
//   `node_path` 全在这里），放 `boot.rs` 就得把三个私有口径再暴露一遍；
// - `boot.rs` 只留"消息到事件"的一行转发，符合它"只分派、不判断"的定位。
//
// 铁律：
// - **状态里只存数据**（节点下标 + 光标位置 + 是否到点），路径/像素都现查现取，
//   换目录之后迟到的旧状态不会画到新目录上；
// - 持锁时只读字段，`SetTimer`/`InvalidateRect`/起线程一律**放锁之后**（#128）。

/// 悬停多久才弹卡片（ms）。太短会变成"鼠标扫过就闪一片"，太长用户以为没功能。
pub(crate) const THUMB_HOVER_MS: u32 = 400;

/// 卡片离光标的间距（DIP）：贴太近会挡着用户正在看的那一行。
const CARD_GAP_DIP: i32 = 12;

/// 当前悬停的卡片状态。
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThumbHover {
    /// 悬停的树节点下标（不是行号：折叠/展开后行号会变，节点不会）。
    pub(crate) node: usize,
    /// 光标位置（**客户区**坐标）。弹卡时记一次，之后卡片不再跟着鼠标动
    /// ——跟着动会晃，也没人想一边读一边躲。
    pub(crate) cursor: (i32, i32),
    /// 计时器是否已经到点（到点才允许画卡片；没到点只算"预约"）。
    pub(crate) armed: bool,
}

/// 卡片该放在哪：光标右下 12 px；放不下就翻到左侧/上方；窗口比卡片还小就夹进去。
///
/// 纯函数（不读全局/不碰窗口），四种翻边各写一条单测钉住 —— 这类几何在
/// 100%/150% 两档 DPI 下都不容易用肉眼看出"少翻了 2 px"。
///
/// `bounds` = `(left, top, right, bottom)`，一般传列表内容区（别盖住顶栏/底栏）。
pub(crate) fn card_rect(
    cursor: (i32, i32),
    size: (i32, i32),
    bounds: (i32, i32, i32, i32),
) -> (i32, i32, i32, i32) {
    let gap = qlr_platform::dpi::px(CARD_GAP_DIP);
    let (cw, ch) = size;
    let (bl, bt, br, bb) = bounds;
    // 默认右下。
    let mut left = cursor.0 + gap;
    let mut top = cursor.1 + gap;
    // 右边放不下 → 翻到光标左侧（不是"贴右边界"，那样卡片会盖住光标）；
    // 下边放不下 → 翻到光标上方。两轴独立翻，不搞"右下都翻才翻"。
    if left + cw > br {
        left = cursor.0 - gap - cw;
    }
    if top + ch > bb {
        top = cursor.1 - gap - ch;
    }
    // 两侧都放不下（窗口比卡片还窄/矮）：夹回可见范围，宁可盖住光标也别画到窗口外。
    let max_left = (br - cw).max(bl);
    let max_top = (bb - ch).max(bt);
    left = left.clamp(bl, max_left);
    top = top.clamp(bt, max_top);
    (left, top, left + cw, top + ch)
}

/// `lparam` 落在文件夹列表的哪一行上（返回**节点下标**）。
///
/// 压缩包视图不参与（卡片只给真实文件系统里的文件用：压缩包条目没有自己的路径，
/// 也拿不到 Shell 缩略图）。
fn thumb_node_at(hwnd: HWND, lparam: LPARAM) -> Option<usize> {
    let (scroll, kind) = {
        let slot = archive_slot().lock().ok()?;
        let view = slot.as_ref()?;
        (view.scroll, view.kind)
    };
    if kind != ListKind::Folder {
        return None;
    }
    let layout = frame(hwnd);
    let (x, y) = client_xy(lparam);
    // 顶栏/底栏/内容区外都不算悬停（否则在底栏上也会弹卡）。
    if !point_in(x, y, layout.content) {
        return None;
    }
    let rows = rows_area(layout.content, kind);
    let index = archive_row_index(rows, scroll, y)?;
    // `archive_rows()` 自己要锁视图槽：上面那把锁必须已经放了（否则自锁）。
    archive_rows().get(index).map(|r| r.node)
}

/// 悬停目标：节点 → （绝对路径, 是否目录）。
fn thumb_target(node: usize) -> Option<(std::path::PathBuf, bool)> {
    let slot = archive_slot().lock().ok()?;
    let view = slot.as_ref()?;
    let n = view.nodes.get(node)?;
    Some((node_path(view, node)?, n.is_dir))
}

/// `WM_MOUSEMOVE`：命中某行就（重新）起 400 ms 计时器；移到别的行/行外就收卡片。
///
/// 同一个节点上继续移动**不重启**计时器：不然用户手一抖就永远弹不出来。
pub(crate) fn thumb_hover_move(hwnd: HWND, lparam: LPARAM) {
    let (x, y) = client_xy(lparam);
    let node = thumb_node_at(hwnd, lparam);
    let current = with_state(|s| s.thumb_hover.map(|h| h.node)).flatten();
    let (hide, arm) = hover_step(current, node);
    if hide {
        // 换行/出界：旧卡片先收掉，再按新行重新计时（滚动中也走这条路径）。
        thumb_hide(hwnd);
    }
    if arm && let Some(node) = node {
        with_state(|s| {
            s.thumb_hover = Some(ThumbHover {
                node,
                cursor: (x, y),
                armed: false,
            })
        });
        // `SetTimer` 在锁外（#128）：同一个 id 再设一次就是"重置到期时间"。
        window::start_timer(hwnd, TIMER_THUMB, THUMB_HOVER_MS);
    }
}

/// 悬停状态机的一次迁移（**纯函数**，单测直接喂输入）：
/// 返回 `(要不要收卡片, 要不要重新计时)`。
///
/// 四种迁移各管一件事，写错任意一条的表现都是"卡片该出不出 / 该收不收"：
/// - 同一行继续动：**既收也不重计时**（重计时 = 手一抖就永远弹不出来）；
/// - 换一行：先收旧卡，再给新行重新计时；
/// - 移到行外/底栏/内容区外：只收；
/// - 从来没命中过、这次也没命中：什么都不做。
pub(crate) fn hover_step(current: Option<usize>, hit: Option<usize>) -> (bool, bool) {
    match (current, hit) {
        (Some(a), Some(b)) if a == b => (false, false),
        (_, None) => (current.is_some(), false),
        (_, Some(_)) => (current.is_some(), true),
    }
}

/// 400 ms 到点：把状态标成"可以画了"，并请求缩略图。
///
/// 请求本身是异步的（`thumbnail::request` 只起线程），所以这里不会卡 UI；
/// 拿到之后 `WM_QLR_THUMB` 会让我们再重画一次。
pub(crate) fn thumb_hover_due(hwnd: HWND) {
    window::stop_timer(hwnd, TIMER_THUMB);
    let Some(hover) = with_state(|s| s.thumb_hover).flatten() else {
        return;
    };
    // 到点时再确认一次"光标还在窗口里"：鼠标一路甩到别的窗口时，我们只会收到
    // 最后一个**窗口内**的位置，没有这条就会在窗外留下一张僵尸卡片。
    if !cursor_over(hwnd) {
        thumb_hide(hwnd);
        return;
    }
    with_state(|s| {
        if let Some(h) = s.thumb_hover.as_mut() {
            h.armed = true;
        }
    });
    // 取图放锁后：起线程 + COM 都在后台线程里，UI 线程只负责"下单"。
    if let Some((path, is_dir)) = thumb_target(hover.node)
        && !is_dir
    {
        qlr_platform::thumbnail::request(&path, window::thumb_card_size().0);
    }
    window::invalidate(hwnd);
}

/// 光标此刻是否还在这个窗口里（屏幕坐标直接比 `window_rect`，两套坐标系一致）。
fn cursor_over(hwnd: HWND) -> bool {
    let Some((cx, cy)) = window::cursor_pos() else {
        return false;
    };
    let rc = window::window_rect(hwnd);
    cx >= rc.left && cx < rc.right && cy >= rc.top && cy < rc.bottom
}

/// 立刻收卡片（并停计时器）。重复调用无害。
pub(crate) fn thumb_hide(hwnd: HWND) {
    window::stop_timer(hwnd, TIMER_THUMB);
    let had = with_state(|s| s.thumb_hover.take().is_some()).unwrap_or(false);
    if had {
        // 卡片是画在内容上的，收掉必须重画一次，否则原地留一张白框。
        window::invalidate(hwnd);
    }
}

/// 内容换了（换文件/重渲染）：只清状态、不重画（调用方马上会整窗重画）。
pub(crate) fn thumb_reset() {
    let hwnd = with_state(|s| s.thumb_hover.take().map(|_| s.preview.raw())).flatten();
    if let Some(hwnd) = hwnd {
        window::stop_timer(hwnd, TIMER_THUMB);
    }
}

/// 缩略图到货（`WM_QLR_THUMB`）：只有在等卡片时才值得重画。
pub(crate) fn thumb_repaint_if_armed(hwnd: HWND) {
    let armed = with_state(|s| s.thumb_hover.map(|h| h.armed))
        .flatten()
        .unwrap_or(false);
    if armed {
        window::invalidate(hwnd);
    }
}

/// 画卡片（在 `paint_archive` 的 overlay 里、列表画完之后调）。
///
/// 三种情况：
/// - 缩略图**还没到**（在飞/刚下单）→ **什么都不画**。半成品空卡比不画更难看，
///   而且会闪一下再变；
/// - 已缓存 `Ready` → 缩略图版；
/// - 已缓存 `Failed`（Shell 明确没有）或目标是目录 → 大图标版（图标 + 文件名 + 大小）。
pub(crate) fn paint_thumb_card_dc(hdc: HDC, bounds: RECT) {
    let Some(hover) = with_state(|s| s.thumb_hover).flatten() else {
        return;
    };
    if !hover.armed {
        return;
    }
    let Some((path, is_dir)) = thumb_target(hover.node) else {
        return;
    };
    // 文件名/大小现查（锁内只拷字符串，放锁再画）。
    let (name, size_text) = {
        let Ok(slot) = archive_slot().lock() else {
            return;
        };
        let Some(view) = slot.as_ref() else {
            return;
        };
        let Some(node) = view.nodes.get(hover.node) else {
            return;
        };
        (node.name.clone(), human_size(node.size))
    };
    let size = window::thumb_card_size();
    let rect = card_rect(
        hover.cursor,
        size,
        (bounds.left, bounds.top, bounds.right, bounds.bottom),
    );
    let rect = RECT {
        left: rect.0,
        top: rect.1,
        right: rect.2,
        bottom: rect.3,
    };
    let thumb = if is_dir {
        None
    } else {
        match qlr_platform::thumbnail::status(&path, size.0) {
            qlr_platform::thumbnail::Status::Ready(t) => Some(t),
            qlr_platform::thumbnail::Status::Failed => None,
            // 还没到：补一次请求（幂等），这次先不画。
            qlr_platform::thumbnail::Status::Missing => {
                qlr_platform::thumbnail::request(&path, size.0);
                return;
            }
            qlr_platform::thumbnail::Status::Pending => return,
        }
    };
    let detail = if is_dir {
        "文件夹".to_string()
    } else {
        size_text
    };
    let card = window::ThumbCard {
        rect,
        name: &name,
        detail: &detail,
        is_dir,
        thumb,
    };
    window::paint_thumb_card(hdc, &card);
}
