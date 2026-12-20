//! Windows 缩略图（`IShellItemImageFactory::GetImage`）——给"大图首帧"当第一段用。
//!
//! 为什么需要它（1.8.3，见 `docs/dev/CONVENTIONS.md` #153）：48MP PNG 的全量解码
//! 实测 197 ms（DEFLATE 88.8 ms + 逐像素累加 ~105 ms），而 PNG 是**单条 zlib 流**，
//! 既不能并行也不能"只解一块"，所以"一次就出全清晰帧"进不了 30 ms。
//! 唯一能立刻出画面的来源是系统缩略图缓存/自有缩略图提供器：
//! 命中缓存时是一次内存拷贝（<5 ms），没命中时它自己做一次缩略解码，
//! 通常也比"我们解全图再缩"便宜（它只要 256~1024 那一档）。
//!
//! 约定：
//! - 调用线程必须已经 `CoInitializeEx(APARTMENTTHREADED)`（`selection::init_com()`）；
//! - 任何失败都返回 `None`：这只是"锦上添花的第一段"，拿不到就退回全量解码；
//! - 返回的像素是 **BGRA、top-down、alpha 全 255**（`Canvas::Bitmap` 要的格式）。
//!   `GetImage` 给的 HBITMAP 往往没有 alpha 通道，这里统一补成不透明。

use std::path::Path;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_INCACHEONLY,
    SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY,
};
use windows::core::PCWSTR;

use crate::wide::to_wide;

const SCOPE: &str = "thumbnail";

/// 一张缩略图：BGRA、top-down、`width * height * 4` 字节。
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// 向 Shell 要一张不超过 `max_px` 的缩略图。拿不到（没有处理器、COM 没初始化、
/// 文件不被认作图片……）一律 `None`。
///
/// `max_px` 是**长边**上限：窗口是 1589×924 时传 1589，Shell 会按比例缩到盒子里。
///
/// `cached_only = true` 时加 `SIIGBF_THUMBNAILONLY`：**只接受已有的缩略图缓存**，
/// 没缓存就直接失败（实测 <2 ms），不会替我们当场解码 —— 这才是第一段想要的行为。
/// 为什么要这个开关（1.8.3 实测）：不加它时 Shell 会自己解码 48MP PNG，
/// 冷文件 124–184 ms，比我们自己的全量解码（197 ms）只快一点点，还要多占一次解码时间；
/// 加了之后：有缓存 1–5 ms（用户真正想要的手感），没缓存 0 成本跳过。
pub fn shell_thumbnail(path: &Path, max_px: u32, cached_only: bool) -> Option<Thumbnail> {
    let started = std::time::Instant::now();
    let wide = to_wide(&path.to_string_lossy());
    // SHCreateItemFromParsingName 既要 COM 已经初始化，也允许返回"不支持该文件"的 E_FAIL。
    let factory: IShellItemImageFactory = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide.as_ptr()), None)
    }
    .ok()?;
    let size = SIZE {
        cx: max_px.max(1) as i32,
        cy: max_px.max(1) as i32,
    };
    // BIGGERSIZEOK：允许 Shell 直接给缓存里更大的那张（它自己会缩）。
    // RESIZETOFIT：保持比例塞进盒子，不会被拉变形（形状正确是第一段的唯一要求）。
    let mut flags = SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK;
    if cached_only {
        // 两个旗标都要：THUMBNAILONLY 排除"图标当缩略图"，
        // INCACHEONLY 才是"只读已经缓存的、绝不现解"。只加 THUMBNAILONLY 时
        // 系统仍会当场解码（实测 48MP PNG 144 ms），等于白等。
        flags |= SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY;
    }
    let hbmp = unsafe { factory.GetImage(size, flags) }.ok()?;
    let thumb = unsafe { bitmap_to_bgra(hbmp) };
    unsafe {
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
    }
    let elapsed = started.elapsed().as_millis();
    match thumb {
        Some(t) => {
            qlr_core::log_debug!(
                SCOPE,
                "SHELLTHUMB {}x{} elapsed={elapsed}ms cached_only={cached_only}",
                t.width,
                t.height
            );
            Some(t)
        }
        None => {
            qlr_core::log_debug!(SCOPE, "SHELLTHUMB 读像素失败 elapsed={elapsed}ms");
            None
        }
    }
}

/// HBITMAP → 32bpp top-down BGRA。失败返回 `None`（调用方继续走全量解码）。
unsafe fn bitmap_to_bgra(hbmp: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<Thumbnail> {
    // 先问尺寸：GetDIBits 需要知道高度，而 HBITMAP 的尺寸只有 GetObject 能给。
    let mut bm = windows::Win32::Graphics::Gdi::BITMAP::default();
    let got = unsafe {
        windows::Win32::Graphics::Gdi::GetObjectW(
            HGDIOBJ(hbmp.0),
            core::mem::size_of::<windows::Win32::Graphics::Gdi::BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut core::ffi::c_void),
        )
    };
    if got == 0 {
        return None;
    }
    let (width, height) = (bm.bmWidth, bm.bmHeight);
    if width <= 0 || height <= 0 {
        return None;
    }
    let (w, h) = (width as u32, height as u32);
    let mut bgra = vec![0u8; w as usize * h as usize * 4];

    let dc = unsafe { CreateCompatibleDC(None) };
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // 负数 = top-down：与 `Canvas::Bitmap` 的行序一致，省一次翻转
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let copied = unsafe {
        GetDIBits(
            dc,
            hbmp,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    unsafe {
        let _ = DeleteDC(dc);
    }
    if copied == 0 {
        return None;
    }
    // Shell 的 HBITMAP 基本都不带 alpha（32bpp 的第 4 字节是 0），直接用会整张透明。
    for px in bgra.chunks_exact_mut(4) {
        px[3] = 255;
    }
    Some(Thumbnail {
        width: w,
        height: h,
        bgra,
    })
}

// ---------------------------------------------------------------------------
// 悬停缩略图卡片（1.16.x）
// ---------------------------------------------------------------------------
//
// 和上面的 `shell_thumbnail` 是同桌的两件事：
// - `shell_thumbnail` 是**同步**的，只给"大图首帧"当第一段用（UI 线程等得起 1–5 ms）；
// - 这里的是**异步 + 缓存**的：鼠标在一行上停 400 ms 才动手，用户可能一路扫过去，
//   所以绝不能占 UI 线程（Shell 冷文件要 100 ms 量级）。失败也要缓存，否则每动一下
//   鼠标就去问一次 Shell，CPU 白烧。
//
// 规矩（AGENTS.md 5.1 / #128）：
// - 后台线程里**只**做 COM + 像素转换，不碰 `State`、不碰任何 UI 状态；
// - 完成时只 `PostMessage(WM_QLR_THUMB)`，由 UI 线程自己决定重画谁。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, FrameRect, HALFTONE, HDC, SRCCOPY, SetBrushOrgEx, SetStretchBltMode,
    StretchDIBits,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

/// 缓存条目上限。卡片只有"当前悬停那几行"会用到，64 条足够覆盖一次连续的鼠标扫动，
/// 再多只是白占内存（一张 220×108 的 BGRA 约 95 KB，64 条 ≈ 6 MB）。
pub(crate) const CACHE_CAP: usize = 64;

/// 一张自持的缩略图：BGRA、top-down、`w * h * 4` 字节。
///
/// **不带 GDI 句柄**：HBITMAP 属于"进程资源、要记得删"，而卡片是后台线程产出的，
/// 句柄跨线程传就得有人负责释放；转成像素缓冲之后就没有生命周期问题了。
pub struct Thumb {
    pub w: i32,
    pub h: i32,
    pub bgra: Vec<u8>,
}

impl Thumb {
    /// 从 `shell_thumbnail` 的结果转过来（两者像素格式一致）。
    fn from_thumbnail(t: Thumbnail) -> Self {
        Self {
            w: t.width as i32,
            h: t.height as i32,
            bgra: t.bgra,
        }
    }

    /// 从"我们自己的渲染器"产出的像素建一张（1.15.17）。
    ///
    /// 尺寸必须与像素缓冲自洽，否则 [`draw`] 里的 `StretchDIBits` 会按位图信息越界读；
    /// 这里显式兜住——宁可返回 `None`（就不出卡片），也不把坏数据塞进缓存。
    pub fn from_bgra(w: i32, h: i32, bgra: Vec<u8>) -> Option<Self> {
        if w <= 0 || h <= 0 || bgra.len() < (w as usize) * (h as usize) * 4 {
            return None;
        }
        Some(Self { w, h, bgra })
    }
}

/// 自定义取图钩子（1.15.17）：让上层用**我们自己的渲染器**给卡片画内容。
///
/// 为什么做成钩子而不是在这里直接调渲染器：`qlr-platform` 不依赖 `qlr-render`
/// （AGENTS 第 3 节的分层约定），而"这个格式该用哪个渲染器、怎么把 `TextDoc`
/// 摊平成像素"只有 `qlr-app` 知道。注册函数是进程级一次性的，线程里只读。
pub type CardShot = fn(&Path, i32) -> Option<Thumb>;

static CARD_SHOT: Mutex<Option<CardShot>> = Mutex::new(None);

/// 注册卡片取图实现（进程内只登记一次；重复调用以后来的为准，测试可换实现）。
pub fn set_card_shot(f: CardShot) {
    if let Ok(mut slot) = CARD_SHOT.lock() {
        *slot = Some(f);
    }
}

/// 调一次注册的钩子（没注册就是 `None`，走原来的 Shell 缩略图）。
fn custom_shot(path: &Path, size: i32) -> Option<Thumb> {
    let f = CARD_SHOT.lock().ok().and_then(|slot| *slot)?;
    f(path, size)
}

/// 一条缓存的三种落地状态。卡片绘制靠它区分"再等等"和"Shell 就是不给"：
/// 前者**什么都不画**（避免空卡闪烁），后者画"大图标 + 文件名 + 大小"。
#[derive(Clone)]
pub enum Status {
    /// 没问过 Shell（也没有在飞的请求）。
    Missing,
    /// 已经有线程在问。
    Pending,
    /// 拿到了。
    Ready(Arc<Thumb>),
    /// 问过了，Shell 明确给不出来（没有处理器 / 不是图片 / 读失败）。
    Failed,
}

#[derive(Default)]
struct Cache {
    /// 键 → 结果。`None` 也存：Shell 说没有就是没有，别反复问。
    map: HashMap<String, Option<Arc<Thumb>>>,
    /// LRU 顺序，最旧在前。
    order: Vec<String>,
    /// 在飞的键：同一个文件只起一个线程（鼠标在同一行抖动不该开十个）。
    inflight: HashSet<String>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

/// 已挂上来的预览窗（多窗口/对比模式各一个）：后台线程取到图后按这个表投消息。
///
/// 为什么不用"最后一个窗口"：对比模式下同时开着好几个文件夹预览，谁先悬停不一定，
/// 投错窗口就会"卡片等半天不出来"。挂表 + 广播最省事，收到消息的窗口重画一次而已。
static WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// 缓存键：**小写全路径 + 请求尺寸**。
///
/// 为什么小写：Windows 文件系统不区分大小写，`C:\A\1.png` 和 `c:\a\1.png` 是同一个文件，
/// 不归一化就会缓存两份、还可能一份命中一份不命中。
fn cache_key(path: &Path, size: i32) -> String {
    format!("{}|{}", path.to_string_lossy().to_lowercase(), size)
}

/// LRU 记一次访问：把 `key` 挪到最新，返回该被淘汰的键（没有就是 `None`）。
///
/// 抽成纯函数是为了能单测——真正的缓存是全局静态，测试之间会互相污染。
fn lru_touch(order: &mut Vec<String>, key: &str, cap: usize) -> Option<String> {
    if let Some(pos) = order.iter().position(|k| k == key) {
        order.remove(pos);
    }
    order.push(key.to_string());
    if order.len() > cap {
        Some(order.remove(0))
    } else {
        None
    }
}

/// 把这张缩略图挂到这个窗口上（投完成消息用）。窗口销毁时要 [`detach_window`]。
pub fn attach_window(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if let Ok(mut list) = WINDOWS.lock()
        && !list.contains(&raw)
    {
        list.push(raw);
    }
}

/// 窗口销毁：从广播表里摘掉（不摘的话线程会往一个死句柄投消息，虽然无害但很脏）。
pub fn detach_window(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if let Ok(mut list) = WINDOWS.lock() {
        list.retain(|&h| h != raw);
    }
}

/// 告诉所有预览窗"缩略图有变化了"。
///
/// 只投消息、不直接 `InvalidateRect`：后台线程不该碰窗口状态（#128 的同一条道理），
/// 而且重画必须发生在 UI 线程的消息循环里。
fn notify_windows() {
    let windows: Vec<isize> = WINDOWS.lock().map(|l| l.clone()).unwrap_or_default();
    for raw in windows {
        crate::window::post(
            HWND(raw as *mut core::ffi::c_void),
            qlr_core::ipc::WM_QLR_THUMB,
        );
    }
}

/// 查缓存。`Missing` / `Pending` 都表示"还没拿到"。
pub fn status(path: &Path, size: i32) -> Status {
    let key = cache_key(path, size);
    let Ok(c) = cache().lock() else {
        return Status::Missing;
    };
    if let Some(slot) = c.map.get(&key) {
        return match slot {
            Some(t) => Status::Ready(t.clone()),
            None => Status::Failed,
        };
    }
    if c.inflight.contains(&key) {
        Status::Pending
    } else {
        Status::Missing
    }
}

/// 只要"已经拿到的那张"。没拿到（在飞 / 失败 / 没问过）一律 `None`。
///
/// 卡片绘制用这个：`None` 时再看 [`status`] 决定"等"还是"画图标版"。
pub fn cached(path: &Path, size: i32) -> Option<Arc<Thumb>> {
    match status(path, size) {
        Status::Ready(t) => Some(t),
        _ => None,
    }
}

/// 请求一张缩略图。**幂等**：命中缓存、已经失败过、或者已经有线程在飞，都直接返回。
///
/// 失败也写进缓存（`None`）：卡片悬停是高频动作，一个 3 GB 的 .iso 悬上去就现解一次
/// 谁也受不了。
pub fn request(path: &Path, size: i32) {
    let key = cache_key(path, size);
    {
        let Ok(mut c) = cache().lock() else {
            return;
        };
        if c.map.contains_key(&key) || c.inflight.contains(&key) {
            return;
        }
        c.inflight.insert(key.clone());
    }
    let path = path.to_path_buf();
    // 线程起不来时要回滚 `inflight`，但 `key` 已经 move 进闭包了，留一份副本。
    let spawned_key = key.clone();
    // 起线程失败（系统资源耗尽）时不能把键永远留在 `inflight` 里，否则这个文件
    // 这辈子都不会再被请求。
    let spawned = std::thread::Builder::new()
        .name("qlr-thumb".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let got = fetch_thumb(&path, size);
            let ms = started.elapsed().as_millis();
            // 日志只写文件名（AGENTS.md 第 7 节：不许出现完整用户路径）。
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            match &got {
                Some(t) => {
                    qlr_core::log_debug!(SCOPE, "THUMB card {name} {0}x{1} {ms}ms", t.w, t.h)
                }
                None => qlr_core::log_debug!(SCOPE, "THUMB card {name} 拿不到（{ms}ms）"),
            }
            {
                let Ok(mut c) = cache().lock() else {
                    return;
                };
                c.inflight.remove(&key);
                if let Some(evicted) = lru_touch(&mut c.order, &key, CACHE_CAP) {
                    c.map.remove(&evicted);
                }
                c.map.insert(key, got.map(Arc::new));
            }
            notify_windows();
        });
    if spawned.is_err() {
        if let Ok(mut c) = cache().lock() {
            c.inflight.remove(&spawned_key);
        }
        qlr_core::log_warn!(SCOPE, "THUMB 线程起不来，跳过这张");
    }
}

/// 线程里真正干活：COM 初始化 → Shell 取图 → 转像素 → 反初始化。
fn fetch_thumb(path: &Path, size: i32) -> Option<Thumb> {
    // Shell 的缩略图处理器要求 STA。工作线程默认是"未初始化"，必须自己来一次；
    // 已经初始化过时 `CoInitializeEx` 返回 S_FALSE（`is_ok()` 为真），不用特殊处理。
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let ok = hr.is_ok();
    if !ok {
        qlr_core::log_warn!(SCOPE, "THUMB CoInitializeEx 失败：0x{:08X}", hr.0);
    }
    // 先问我们自己的渲染器（文本/代码/Markdown/HTML/PDF/SVG/表格现画一张，
    // 比 Shell 的"没有缩略图"可靠得多）；它说不会画，再回落到 Shell 缩略图。
    let got = custom_shot(path, size).or_else(|| {
        if ok {
            fetch_image_thumbnail_only(path, size)
        } else {
            None
        }
    });
    if ok {
        unsafe { CoUninitialize() };
    }
    got
}

/// `GetImage` + `THUMBNAILONLY`：只要真正的缩略图。
///
/// 为什么不复用 `shell_thumbnail`：那个函数不带 `THUMBNAILONLY`，Shell 对没有缩略图
/// 的文件会退化成"给它一个图标"——图标放大到 220×108 又糊又丑，还让我们无法区分
/// "有缩略图"和"只有图标"（后者我们要走自己的"大图标 + 文件名"版式）。
fn fetch_image_thumbnail_only(path: &Path, size: i32) -> Option<Thumb> {
    let wide = to_wide(&path.to_string_lossy());
    let factory: IShellItemImageFactory = unsafe {
        SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(PCWSTR(wide.as_ptr()), None)
    }
    .ok()?;
    let px = size.max(1);
    let hbmp = unsafe {
        factory.GetImage(
            SIZE { cx: px, cy: px },
            // THUMBNAILONLY：不要"图标当缩略图"。BIGGERSIZEOK：缓存里更大的那张直接拿来
            // （Shell 自己会缩）。RESIZETOFIT：保持比例塞进盒子，卡片里再按自己的框裁。
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT,
        )
    }
    .ok()?;
    let thumb = unsafe { bitmap_to_bgra(hbmp) };
    unsafe {
        let _ = DeleteObject(HGDIOBJ(hbmp.0));
    }
    thumb.map(Thumb::from_thumbnail)
}

/// 等比塞进盒子（保持比例、居中）。返回 `(dx, dy, dw, dh)`，相对盒子左上角。
///
/// 抽成纯函数是为了单测：卡片里"图片不糊、不变形、居中"全靠它，而它出错时
/// 只会表现为"看起来有点歪"，肉眼很难断言。
fn fit_into(box_w: i32, box_h: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    if w <= 0 || h <= 0 || box_w <= 0 || box_h <= 0 {
        return (0, 0, 0, 0);
    }
    let scale = (box_w as f64 / w as f64).min(box_h as f64 / h as f64);
    let dw = ((w as f64 * scale).round() as i32).clamp(1, box_w);
    let dh = ((h as f64 * scale).round() as i32).clamp(1, box_h);
    ((box_w - dw) / 2, (box_h - dh) / 2, dw, dh)
}

/// 把一张缩略图贴到 `(x, y, w, h)` 这个盒子里：等比、居中、四周留 1 px 边框。
///
/// 只 `StretchDIBits` 到**调用方给的内存 DC**（卡片跟在列表的离屏缓冲里一起上屏，
/// 不走 `GetDC`，见 AGENTS.md 5.3）。
pub fn draw(hdc: HDC, thumb: &Thumb, x: i32, y: i32, w: i32, h: i32) {
    // 留 1 px 给边框：图像画在 (x+1, y+1, w-2, h-2) 里。
    let (ox, oy, dw, dh) = fit_into(w - 2, h - 2, thumb.w, thumb.h);
    if dw <= 0 || dh <= 0 {
        return;
    }
    let (dx, dy) = (x + 1 + ox, y + 1 + oy);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: thumb.w,
            // 负数 = top-down，和缓冲的行序一致（省一次翻转）。
            biHeight: -thumb.h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        // HALFTONE + 归零 brush origin：缩小大图时不出现网点/斜纹（和 bitmap.rs 同一套）。
        SetStretchBltMode(hdc, HALFTONE);
        let _ = SetBrushOrgEx(hdc, 0, 0, None);
        StretchDIBits(
            hdc,
            dx,
            dy,
            dw,
            dh,
            0,
            0,
            thumb.w,
            thumb.h,
            Some(thumb.bgra.as_ptr() as *const core::ffi::c_void),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
    // 图像四周那 1 px 发丝边：白底上不描边的话，浅色照片会和卡片背景糊成一片。
    let border = RECT {
        left: dx - 1,
        top: dy - 1,
        right: dx + dw + 1,
        bottom: dy + dh + 1,
    };
    let brush = unsafe { CreateSolidBrush(COLORREF(THUMB_BORDER_RGB)) };
    unsafe {
        FrameRect(hdc, &border, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// 缩略图边框颜色（COLORREF = 0x00BBGGRR）。
const THUMB_BORDER_RGB: u32 = 0x00D0_D0D0;

#[cfg(test)]
mod cache_tests {
    use super::*;

    /// 缓存键必须把路径归一化成小写：Windows 文件系统不区分大小写，不归一化就会
    /// 同一张图缓存两份。
    #[test]
    fn cache_key_lowercases_path_and_keeps_size() {
        let a = cache_key(Path::new(r"C:\Users\Someone\Pictures\A.PNG"), 220);
        let b = cache_key(Path::new(r"c:\users\someone\pictures\a.png"), 220);
        assert_eq!(a, b, "大小写不同的同一路径必须同键");
        assert_ne!(
            a,
            cache_key(Path::new(r"C:\Users\Someone\Pictures\A.PNG"), 256),
            "尺寸不同必须分键（同一个文件的两档缓存不能互相顶掉）"
        );
        assert!(a.ends_with("|220"), "键里要带尺寸：{a}");
    }

    /// LRU：重复访问把键挪到最新；超过上限淘汰**最旧**的那条，而不是随便一条。
    #[test]
    fn lru_touch_evicts_oldest_beyond_cap() {
        let mut order: Vec<String> = Vec::new();
        for k in ["a", "b", "c"] {
            assert_eq!(lru_touch(&mut order, k, 3), None);
        }
        // 再摸一次 a：它变成最新的，b 才是下一个被淘汰的。
        assert_eq!(lru_touch(&mut order, "a", 3), None);
        assert_eq!(order, vec!["b", "c", "a"]);
        // 插入 d 挤掉 b。
        assert_eq!(lru_touch(&mut order, "d", 3).as_deref(), Some("b"));
        assert_eq!(order, vec!["c", "a", "d"]);
        // 重复插入同一个键不该让队列变长（否则容量会被自己挤爆）。
        assert_eq!(lru_touch(&mut order, "d", 3), None);
        assert_eq!(order.len(), 3);
    }

    /// 上限就是文档里写的 64：调小/调大都得改这条测试，逼人看见内存预算。
    #[test]
    fn cache_capacity_is_64() {
        assert_eq!(CACHE_CAP, 64);
    }

    /// `fit_into`：等比、居中、不越界。四个断言各钉住一种失败方式。
    #[test]
    fn fit_into_keeps_aspect_and_centers() {
        // 宽图（4:3）塞进 218×106：按高受限，两侧留白居中。
        let (dx, dy, dw, dh) = fit_into(218, 106, 400, 300);
        assert_eq!((dw, dh), (141, 106), "按高度受限");
        assert_eq!(dx, (218 - 141) / 2, "水平居中");
        assert_eq!(dy, 0, "高度正好填满");
        // 高图塞进 218×106：按宽受限，上下留白。
        let (_, dy, dw, dh) = fit_into(218, 106, 100, 400);
        // 100 * (106/400) = 26.5 → 四舍五入 27（宁可多 1 px 也别留一条缝）。
        assert_eq!((dw, dh), (27, 106));
        assert_eq!(dy, 0);
        // 小图放大：不裁、不越界。
        let (_, _, dw, dh) = fit_into(218, 106, 32, 32);
        assert!(dw <= 218 && dh <= 106, "不能超出盒子");
        assert_eq!(dw, dh, "方形图放大后仍是方形");
        // 退化输入不许 panic / 不许返回负尺寸。
        assert_eq!(fit_into(0, 0, 10, 10), (0, 0, 0, 0));
        assert_eq!(fit_into(218, 106, 0, 10), (0, 0, 0, 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真实桌面下量一次 48MP PNG 的缩略图耗时（`#[ignore]`：要真 Shell + 真夹具）。
    ///
    /// 跑法：`cargo test -p qlr-platform shell_thumbnail -- --ignored --nocapture`
    /// 判据：命中缩略图缓存时要 <10 ms；冷缓存几十毫秒也算合格（比 197 ms 的全量解码快）。
    #[test]
    #[ignore]
    fn shell_thumbnail_48mp_timing() {
        let Some(dir) = std::env::var_os("QLRUST_FIXTURES")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE").map(|p| {
                    std::path::PathBuf::from(p)
                        .join("Desktop")
                        .join("qlrust-dev")
                })
            })
        else {
            return;
        };
        let path = dir.join("48mp_8000x6000.png");
        if !path.exists() {
            eprintln!("缺夹具，跳过：{}", path.display());
            return;
        }
        // 同一文件夹里的其它图也量一下：Explorer 看过的文件也许已经进了缩略图缓存。
        for name in ["png_1920x1080.png", "4k_3840x2160.png", "8mp_3840x2160.jpg"] {
            let p = dir.join(name);
            if !p.exists() {
                continue;
            }
            if !crate::selection::init_com() {
                return;
            }
            let t = std::time::Instant::now();
            let got = shell_thumbnail(&p, 256, true);
            eprintln!(
                "{name} cached_only=256 -> {:?} {} ms",
                got.map(|t| (t.width, t.height)),
                t.elapsed().as_millis()
            );
            crate::selection::uninit_com();
        }
        assert!(crate::selection::init_com(), "需要 STA");
        // 把"建 shell item"和"取图"分开量：两者一个是 COM 开销、一个是解码开销。
        {
            let t = std::time::Instant::now();
            let wide = to_wide(&path.to_string_lossy());
            let f: Option<IShellItemImageFactory> = unsafe {
                SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(
                    PCWSTR(wide.as_ptr()),
                    None,
                )
            }
            .ok();
            eprintln!("SHCreateItemFromParsingName {} us", t.elapsed().as_micros());
            if let Some(f) = f {
                for (label, flags) in [
                    ("THUMBNAILONLY", SIIGBF_THUMBNAILONLY),
                    ("INCACHEONLY", SIIGBF_THUMBNAILONLY | SIIGBF_INCACHEONLY),
                ] {
                    let t = std::time::Instant::now();
                    let got = unsafe { f.GetImage(SIZE { cx: 1589, cy: 1589 }, flags) };
                    eprintln!(
                        "GetImage({label}) {} us ok={}",
                        t.elapsed().as_micros(),
                        got.is_ok()
                    );
                    if let Ok(b) = got {
                        unsafe {
                            let _ = DeleteObject(HGDIOBJ(b.0));
                        }
                    }
                }
            }
        }
        // 冷/热缓存各量一次，另外再看小尺寸（系统缩略图缓存通常只存 ≤256）能不能命中。
        for max_px in [256u32, 1024, 1589] {
            for cached_only in [true, false] {
                let t = std::time::Instant::now();
                let got = shell_thumbnail(&path, max_px, cached_only);
                let ms = t.elapsed().as_millis();
                match got {
                    Some(t) => {
                        assert_eq!(t.bgra.len(), t.width as usize * t.height as usize * 4);
                        assert!(
                            t.bgra.chunks_exact(4).all(|px| px[3] == 255),
                            "alpha 必须补满"
                        );
                        eprintln!(
                            "max_px={max_px} cached_only={cached_only} -> {0}x{1} {ms}ms",
                            t.width, t.height
                        );
                    }
                    None => eprintln!(
                        "max_px={max_px} cached_only={cached_only} 拿不到缩略图（{ms}ms）"
                    ),
                }
            }
        }
        crate::selection::uninit_com();
    }
}
