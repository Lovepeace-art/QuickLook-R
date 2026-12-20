//! 1.15.13 test：图片的「无窗口」GPU 缩放层。
//!
//! 宿主仍是现有 preview HWND（它只负责收消息），不再每帧 `SetWindowPos` 改窗口大小、
//! 也不再用 GDI `StretchDIBits`。画面交给 DirectComposition visual 上的 DXGI swap chain：
//! 位图只上传一次，缩放只改 D2D `DrawBitmap` 的目标矩形，整帧原子提交，没有窗口擦除。

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_CREATION_PROPERTIES, D2D1_DEBUG_LEVEL_NONE, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_THREADING_MODE_SINGLE_THREADED, D2D1_UNIT_MODE_PIXELS, D2D1CreateDeviceContext,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Image,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice,
    IDXGISurface, IDXGISwapChain1,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Interface, Result};

struct Layer {
    hwnd: HWND,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    dcomp: IDCompositionDevice,
    _target: windows::Win32::Graphics::DirectComposition::IDCompositionTarget,
    visual: IDCompositionVisual,
    dc: ID2D1DeviceContext,
    /// 当前后备缓冲的 D2D 目标位图。重开交换链（`ResizeBuffers`）时必须先放掉。
    back: Option<ID2D1Bitmap1>,
    source: Option<ID2D1Bitmap1>,
    source_size: (u32, u32),
    chrome: Option<ID2D1Bitmap1>,
    chrome_size: (u32, u32),
    /// 交换链当前尺寸（= visual 覆盖的区域）。
    swap_size: (u32, u32),
}

// COM 接口不是 Send；这个层只在 UI 线程上被调用（整个 State 也是单线程 Mutex 状态）。
// 用 Mutex 只是给静态容器一个合法形态，绝不在别的线程碰这些接口。
unsafe impl Send for Layer {}

// 1.12.0 的锁定/多窗口模式下，两个预览窗会同时存在。这里原来是一个全局单例
// `Option<Layer>`——B 的 `show` 会把 A 的 DComp visual 拆走（A 黑屏），之后
// 全局的 `set_image`/`present_*` 又把 A 的帧塞进 B 的层。现在按 HWND 每个窗口
// 各持一份（`Layer.hwnd` 仍记自己的窗口，`client_size` 用它）。
static LAYERS: OnceLock<Mutex<HashMap<isize, Layer>>> = OnceLock::new();

fn layers() -> &'static Mutex<HashMap<isize, Layer>> {
    LAYERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

/// 这个窗口当前是否正在走无窗口 GPU 图片层。
pub fn is_active(hwnd: HWND) -> bool {
    layers()
        .lock()
        .map(|g| g.contains_key(&key(hwnd)))
        .unwrap_or(false)
}

/// 这个窗口的顶栏纹理是否已经有一份。没有的时候 present 出来是纯白，得让 `WM_PAINT` 补一次。
pub fn has_chrome(hwnd: HWND) -> bool {
    layers()
        .lock()
        .map(|g| g.get(&key(hwnd)).is_some_and(|l| l.chrome.is_some()))
        .unwrap_or(false)
}

/// 新建（或复用）层，并把 swap chain 绑到 preview HWND 的 DirectComposition target。
///
/// 初始交换链按工作区建（够日常开窗）；窗口一旦比它大，`draw` 会先 `ResizeBuffers`
/// 把后备缓冲补到客户区尺寸——visual 只覆盖交换链那么大，补不上就是一条没人画的黑边。
pub fn show(hwnd: HWND, work: RECT) -> bool {
    let w = (work.right - work.left).max(1);
    let h = (work.bottom - work.top).max(1);
    let slot_key = key(hwnd);
    let mut g = layers().lock().unwrap();
    // 同一个预览窗连着换文件：复用现有的层，只清一遍画面。
    //
    // 以前这里无条件 `*g = None` 再 `Layer::new`：重开要 `D3D11CreateDevice` +
    // `CreateSwapChainForComposition`（实测 10–30ms），这几毫秒里 DComp 视觉根本不
    // 在合成树上，窗口露出来的是 GDI 后备表面——里面还留着上一次视频 `PAINT_SHELL`
    // 画的顶栏 + 12px 进度条。用户报的「图片 A 切图片 B 时闪过重复进度条」就是这个
    // 空档：切视频那次没有可视化残留（视频本来就画在 GDI 上），切图片那次才露馅。
    if let Some(layer) = g.get_mut(&slot_key)
        && layer.hwnd == hwnd
    {
        // 换文件了：上一个文件的标题栏纹理不能留着（宽度缓存由调用方
        // `forget_gpu_chrome` 作废，这里只丢掉纹理本身）。
        // **不重画**：交换链里还是上一张图，留着它当"占位帧"——新位图到了
        // `set_image` + `present` 一次换掉，比先清成白底再等渲染更稳（不闪白）。
        layer.chrome = None;
        layer.chrome_size = (0, 0);
        qlr_core::log_debug!("image_layer", "复用 GPU 图片层（换文件不重建 D3D/DComp）");
        return true;
    }
    // 只替换/丢弃本窗口自己的旧层，别动别的窗口（多窗口各持一份）。
    g.remove(&slot_key);
    let started = std::time::Instant::now();
    match Layer::new(hwnd, w, h) {
        Ok(layer) => {
            qlr_core::log_debug!(
                "image_layer",
                "新建 GPU 图片层 {w}x{h} 耗时 {}ms",
                started.elapsed().as_millis()
            );
            g.insert(slot_key, layer);
            // 第一帧空画面也要提交一次，之后 set_image 才看得到。
            let ok = clear(g.get_mut(&slot_key).unwrap());
            if !ok {
                g.remove(&slot_key);
            }
            ok
        }
        Err(e) => {
            qlr_core::log_warn!("image_layer", "创建 GPU 图片层失败，回退旧绘制：{e}");
            false
        }
    }
}

/// 隐藏：丢掉这个窗口的层（下次 show 重新建）。调用方先 window::hide。
/// 绝不动别的窗口的层（1.12.0 锁定窗共存的场景）。
pub fn hide(hwnd: HWND) {
    if let Ok(mut g) = layers().lock() {
        g.remove(&key(hwnd));
    }
}

/// 上传新位图（只有渲染完成回调调用）。`bgra` 是 `Canvas::Bitmap` 的 BGRA 缓冲。
pub fn set_image(hwnd: HWND, width: u32, height: u32, bgra: &[u8]) -> bool {
    let mut g = match layers().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.get_mut(&key(hwnd)) else {
        return false;
    };
    match layer.upload(width, height, bgra) {
        Ok(()) => true,
        Err(e) => {
            qlr_core::log_warn!("image_layer", "上传图片位图失败：{e}");
            false
        }
    }
}

/// 上传顶栏的 BGRA 位图（由 `window::chrome_to_bgra` 离屏 GDI 画好）。
/// DComp visual 在 HWND 的 GDI 内容之上，普通 `paint_chrome_strip` 会被它盖住；
/// 所以 GPU 图片模式把顶栏也当纹理，和当前帧在同一次 D2D 提交里画。
pub fn set_chrome(hwnd: HWND, width: u32, height: u32, bgra: &[u8]) -> bool {
    let mut g = match layers().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.get_mut(&key(hwnd)) else {
        return false;
    };
    match layer.upload_chrome(width, height, bgra) {
        Ok(()) => true,
        Err(e) => {
            qlr_core::log_warn!("image_layer", "上传顶栏位图失败：{e}");
            false
        }
    }
}

/// 顶栏收起（自动隐藏）时把旧的顶栏纹理丢掉，避免它残留在画面上。
pub fn clear_chrome(hwnd: HWND) -> bool {
    let mut g = match layers().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.get_mut(&key(hwnd)) else {
        return false;
    };
    layer.chrome = None;
    layer.chrome_size = (0, 0);
    true
}

/// 显示一帧：在窗口视口里，把 `base_w × base_h`（100% 时内容区像素）× `zoom` 居中。
/// `top_inset` 是视口顶部留给旧窗口顶栏的像素（chrome_inset()），其下才是内容区。
///
/// 视口每次现读客户区（不再由调用方 `set_view` 同步）：窗口刚被 `SetWindowPos` 改过的
/// 这一拍就按新几何上屏。缓存视口会晚一帧——窗口先变大、内容后到，新长出来的那条
/// 就是上一帧的黑底，用户看到"放大时露出黑色/半截"（1.15.19 修）。
pub fn present(hwnd: HWND, zoom: f32, base_w: u32, base_h: u32, top_inset: i32) -> bool {
    present_offset(hwnd, zoom, base_w, base_h, top_inset, 0, 0)
}

/// 同 [`present`]，另外把图从居中位置平移 `(dx, dy)` 像素。
///
/// 1.15.16 起缩放时窗口不变大，放大后的图会超出视口——方向键 `pan_by` 改的就是
/// 这里的偏移。偏移由调用方夹在 `[-(dw-vw)/2, (dw-vw)/2]`（y 同理，扣顶栏）。
pub fn present_offset(
    hwnd: HWND,
    zoom: f32,
    base_w: u32,
    base_h: u32,
    top_inset: i32,
    dx: i32,
    dy: i32,
) -> bool {
    let mut g = match layers().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.get_mut(&key(hwnd)) else {
        return false;
    };
    let view = layer.client_size();
    layer.present_at(view, zoom, base_w, base_h, top_inset, dx, dy)
}

/// 按**调用方给的视口**提交一帧（不读客户区）。
///
/// 用途：缩放时先按"目标视口"把整帧铺好、再 `SetWindowPos`（见 `set_zoom_to`）。
/// 顺序反过来会有一拍空档：窗口已经变大、DComp visual 还只有旧尺寸，多出来的那条
/// 就是窗口底色（白）——用户看到"缩放过程中顶栏下面/右边有白边闪过"。
// hwnd 是为多窗口隔离新增的入口参数，其余形状沿用 `Layer::present_at`。
#[allow(clippy::too_many_arguments)]
pub fn present_at(
    hwnd: HWND,
    view: (i32, i32),
    zoom: f32,
    base_w: u32,
    base_h: u32,
    top_inset: i32,
    dx: i32,
    dy: i32,
) -> bool {
    let mut g = match layers().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.get_mut(&key(hwnd)) else {
        return false;
    };
    layer.present_at(view, zoom, base_w, base_h, top_inset, dx, dy)
}

impl Layer {
    // 参数就是"一帧图片"的完整描述（视口/缩放/基准/顶栏/平移），拆成结构体反而要在
    // 三处调用点构造同一份数据；这里按 clippy 建议之外的写法保留 7 个参数。
    #[allow(clippy::too_many_arguments)]
    fn present_at(
        &mut self,
        view: (i32, i32),
        zoom: f32,
        base_w: u32,
        base_h: u32,
        top_inset: i32,
        dx: i32,
        dy: i32,
    ) -> bool {
        let (vw, vh) = view;
        let mut dw = (base_w as f32 * zoom).round().max(1.0) as i32;
        let mut dh = (base_h as f32 * zoom).round().max(1.0) as i32;
        let top_inset = top_inset.clamp(0, vh - 1);
        // 圆整误差补平（用户报「缩放过程中顶栏下面有白边闪过」）：窗口内容区是
        // `media_window_size` 按 `round(cw/aspect)` 算的，位图是 `round(base×zoom)` 算的，
        // 两者能差 1–2 px。差这一点点时图比内容区矮一条，居中后顶栏正下方（以及最底部）
        // 就露出一条白底。这里把"差 ≤2px"直接当铺满处理——视觉上无损，缝没了。
        let avail_w = vw;
        let avail_h = (vh - top_inset).max(1);
        if (0..=2).contains(&(avail_w - dw)) {
            dw = avail_w;
        }
        if (0..=2).contains(&(avail_h - dh)) {
            dh = avail_h;
        }
        let max_dx = (dw - vw).max(0) / 2;
        let max_dy = (dh - (vh - top_inset)).max(0) / 2;
        let left = ((vw - dw) as f32 / 2.0).round() + dx.clamp(-max_dx, max_dx) as f32;
        let top = top_inset as f32
            + ((vh - top_inset - dh) as f32 / 2.0).round()
            + dy.clamp(-max_dy, max_dy) as f32;
        let dst = D2D_RECT_F {
            left,
            top,
            right: left + dw as f32,
            bottom: top + dh as f32,
        };
        self.draw((vw, vh), Some(&dst))
    }
}

fn clear(layer: &mut Layer) -> bool {
    let view = layer.client_size();
    layer.draw(view, None)
}

/// 从交换链的后备缓冲建一张 D2D 目标位图。
///
/// # Safety
/// `surface` 必须是 `dc` 所属设备的交换链后备缓冲，且调用期间不会被 `ResizeBuffers` 换掉。
unsafe fn back_target(dc: &ID2D1DeviceContext, surface: &IDXGISurface) -> Result<ID2D1Bitmap1> {
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        colorContext: ManuallyDrop::new(None),
    };
    // SAFETY: 调用方保证 dc/surface 来自同一设备且仍然存活。
    unsafe { dc.CreateBitmapFromDxgiSurface(surface, Some(&props)) }
}

impl Layer {
    fn new(hwnd: HWND, width: i32, height: i32) -> Result<Self> {
        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];
        let mut device = None;
        let mut context = None;
        let mut ok = false;
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let r = unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            };
            if r.is_ok() && device.is_some() && context.is_some() {
                ok = true;
                break;
            }
            device = None;
            context = None;
        }
        if !ok {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                "D3D11CreateDevice failed",
            ));
        }
        let device: ID3D11Device = device.unwrap();
        let context: ID3D11DeviceContext = context.unwrap();
        let dxgi: IDXGIDevice = device.cast()?;
        let adapter = unsafe { dxgi.GetAdapter()? };
        let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory2 =
            unsafe { adapter.GetParent()? };
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width as u32,
            Height: height as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE(DXGI_USAGE_RENDER_TARGET_OUTPUT.0),
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap: IDXGISwapChain1 =
            unsafe { factory.CreateSwapChainForComposition(&device, &desc, None)? };
        let surface: IDXGISurface = unsafe { swap.GetBuffer(0)? };
        let dcomp: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi)? };
        let target = unsafe { dcomp.CreateTargetForHwnd(hwnd, true)? };
        let visual = unsafe { dcomp.CreateVisual()? };
        unsafe {
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;
        }

        let cprops = D2D1_CREATION_PROPERTIES {
            threadingMode: D2D1_THREADING_MODE_SINGLE_THREADED,
            debugLevel: D2D1_DEBUG_LEVEL_NONE,
            options: D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
        };
        let dc: ID2D1DeviceContext = unsafe { D2D1CreateDeviceContext(&surface, Some(&cprops)) }?;
        unsafe {
            dc.SetUnitMode(D2D1_UNIT_MODE_PIXELS);
        }
        let back = unsafe { back_target(&dc, &surface)? };
        unsafe {
            dc.SetTarget(&back);
        }
        Ok(Self {
            hwnd,
            device,
            context,
            swap,
            dcomp,
            _target: target,
            visual,
            dc,
            back: Some(back),
            source: None,
            source_size: (0, 0),
            chrome: None,
            chrome_size: (0, 0),
            swap_size: (width as u32, height as u32),
        })
    }

    fn upload(&mut self, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
        if w == 0 || h == 0 || bgra.len() < (w as usize * h as usize * 4) {
            return Ok(());
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let bmp = unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(bgra.as_ptr().cast()),
                w * 4,
                &props,
            )?
        };
        self.source = Some(bmp);
        self.source_size = (w, h);
        Ok(())
    }

    /// 当前客户区尺寸——画布必须按它居中/裁剪，窗口一变就得重新读。
    fn client_size(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        // SAFETY: 只读窗口矩形；窗口没了就退回交换链尺寸，宁可画大也不画错位。
        if unsafe { GetClientRect(self.hwnd, &mut rc) }.is_err() {
            return (
                self.swap_size.0.max(1) as i32,
                self.swap_size.1.max(1) as i32,
            );
        }
        ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1))
    }

    /// 视口比交换链大时重开后备缓冲。
    ///
    /// visual 的大小跟内容（交换链）走，交换链不跟着长，超出部分就没有人画——用户放大
    /// 图片把窗口撑出工作区后，右侧/下侧就是一条黑边（1.15.19 修）。
    fn ensure_size(&mut self, w: i32, h: i32) -> bool {
        let (w, h) = (w.max(1) as u32, h.max(1) as u32);
        if w <= self.swap_size.0 && h <= self.swap_size.1 {
            return true;
        }
        // 向上取 128 的整数倍留一档余量：连续放大时不必每一档都重开缓冲。
        // 16384 是 D3D11 纹理边的硬限，再大 `ResizeBuffers` 必然失败。
        let nw = w.next_multiple_of(128).min(16384).max(self.swap_size.0);
        let nh = h.next_multiple_of(128).min(16384).max(self.swap_size.1);
        if (nw, nh) == self.swap_size {
            return true;
        }
        // SAFETY: 只操作本层自己的 D3D/D2D 对象。
        unsafe {
            // 目标位图引用着后备缓冲：不先放掉，ResizeBuffers 会被 DXGI 拒绝。
            self.dc.SetTarget(None::<&ID2D1Image>);
            self.back = None;
            if let Err(e) =
                self.swap
                    .ResizeBuffers(0, nw, nh, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))
            {
                qlr_core::log_warn!("image_layer", "重开交换链 {nw}x{nh} 失败：{e}");
                return self.rebind_target();
            }
        }
        self.swap_size = (nw, nh);
        if !self.rebind_target() {
            return false;
        }
        // 内容尺寸变了：visual 要重新认一次内容才会按新尺寸铺开。
        // SAFETY: 只操作本层自己的 DComp 对象。
        unsafe {
            let _ = self.visual.SetContent(&self.swap);
            let _ = self.dcomp.Commit();
        }
        qlr_core::log_debug!("image_layer", "交换链重建 {}x{}（视口 {w}x{h}）", nw, nh);
        true
    }

    /// 把 D2D 目标重新绑到交换链**当前**的后备缓冲上。
    fn rebind_target(&mut self) -> bool {
        // SAFETY: 只读本层交换链的后备缓冲并建 bitmap。
        let r = unsafe {
            self.swap.GetBuffer(0).and_then(|surface: IDXGISurface| {
                back_target(&self.dc, &surface).inspect(|back| {
                    self.dc.SetTarget(back);
                })
            })
        };
        match r {
            Ok(back) => {
                self.back = Some(back);
                true
            }
            Err(e) => {
                qlr_core::log_warn!("image_layer", "重绑后备缓冲失败：{e}");
                false
            }
        }
    }

    fn upload_chrome(&mut self, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
        if w == 0 || h == 0 || bgra.len() < (w as usize * h as usize * 4) {
            return Ok(());
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS_NONE,
            colorContext: ManuallyDrop::new(None),
        };
        let bmp = unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(bgra.as_ptr().cast()),
                w * 4,
                &props,
            )?
        };
        self.chrome = Some(bmp);
        self.chrome_size = (w, h);
        Ok(())
    }

    fn draw(&mut self, view: (i32, i32), dst: Option<&D2D_RECT_F>) -> bool {
        if !self.ensure_size(view.0, view.1) {
            return false;
        }
        let result = (|| -> Result<()> {
            unsafe {
                self.dc.BeginDraw();
            }
            // 底色跟 GDI 通道的 `window::BITMAP_BACKGROUND_RGB`（白）。以前这里是纯黑：
            // 只要有一处没画到（放大过程中、或交换链没盖住的区域）就是一块黑。
            let bg = D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            };
            unsafe {
                self.dc.Clear(Some(&bg));
            }
            if let (Some(src), Some(d)) = (&self.source, dst) {
                // 放大用线性：目标比源大，多出来的像素本来没有信息，三次插值只多花时间
                // （缩放过程帧全靠它，一秒几十次）。缩小仍用高质量三次插值，细节更稳。
                let (sw, sh) = self.source_size;
                let upscale =
                    (d.right - d.left) > sw as f32 + 0.5 || (d.bottom - d.top) > sh as f32 + 0.5;
                let mode = if upscale {
                    D2D1_INTERPOLATION_MODE_LINEAR
                } else {
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
                };
                unsafe {
                    self.dc
                        .DrawBitmap(src, Some(d as *const _), 1.0, mode, None, None);
                }
            }
            if let Some(chrome) = &self.chrome {
                let sz = self.chrome_size;
                // 顶栏按**当前视口宽**贴：窗口比顶栏纹理窄时，纹理右边的锁/↗/× 会被裁到
                // 视口外（用户报「缩小的时候顶栏右边的按钮会消失」）。缩放途中纹理还是上一
                // 帧的宽度，这里横向拉伸一次把按钮钉在右边；补间结束时 `repaint` 会按新宽度
                // 重建纹理，恢复 1:1。窗口变宽时同理（按钮不会跑到屏幕中间）。
                let right = (view.0.max(1)) as f32;
                let r = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right,
                    bottom: sz.1 as f32,
                };
                // 顶栏是 1:1 贴，线性足够（插值模式只在采样时有区别）。
                unsafe {
                    self.dc.DrawBitmap(
                        chrome,
                        Some(&r as *const _),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
            }
            unsafe {
                self.dc.EndDraw(None, None)?;
            }
            let _ = &self.device;
            let _ = &self.context;
            // SyncInterval=0：提交即返回，不占 UI 线程等垂直同步。
            //
            // 以前是 Present(1)：窗口先被 `SetWindowPos` 放大、内容要等下一次 vblank 才提交，
            // 两拍错开 ⇒ 放大瞬间新长出来的区域只有上一帧的黑底（用户报"缩放时不实时渲染"）。
            // 一次滚轮最多三处 present（缩放 / 渲染完成 / WM_PAINT），各等一次 vblank，
            // 实测每档 25–40ms。改成 0 之后窗口与内容同一拍落地，UI 线程也不再被阻塞。
            let _ = unsafe {
                self.swap
                    .Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0))
            }
            .ok();
            let _ = &self.dcomp;
            Ok(())
        })();
        result.is_ok()
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        let _ = &self.device;
        let _ = &self.context;
    }
}
