//! 视频「浮层条」：顶栏与底部进度条的 DirectComposition 通道（1.15.13）。
//!
//! ## 为什么需要它
//!
//! 视频画面由 mpv 的**子窗口**自己用 GPU 呈现，而顶栏 / 进度条一直是父窗口用 GDI
//! 画的。两条呈现通道各走各的：缩放一档时窗口先变尺寸，父窗口的 `WM_PAINT` 要晚
//! 一拍甚至两拍才画上去（`SetRedraw(FALSE)` 期间的 `BeginPaint` 还会拿到 0×0 裁剪区，
//! 一个像素都没画却把更新区验证掉了）。中间那一两帧就是用户看到的
//! 「顶栏悬空 / 进度条出现两条 / 下面窗口透出来」。
//!
//! 这里的做法与图片的 [`crate::image_layer`] 同一套思路，但只做**两条浮层**：
//!
//! - 顶栏一条、底部进度条一条，各自一张 `CreateSwapChainForComposition` 交换链；
//! - 两条都提交完才 `IDCompositionDevice::Commit()` 一次 —— DComp 的一次 Commit 是
//!   原子的，两条不会"先到一条、后到一条"；
//! - 宽度靠 visual 的横向缩放搞定（整窗只有两三条小纹理，缩放一档不用重开缓冲）；
//! - 调用方**先**用目标几何 `present_at`，**再** `SetWindowPos` 改窗口/子窗，
//!   于是窗口变大和浮层到位落在同一次 DWM 合成里。
//!
//! GDI 通道仍在（`paint_video_shell` 照画一遍当底），浮层只是盖在它上面；所以本模块
//! 建不起来（旧显卡 / DComp 不可用）时直接返回 false，所有调用点回退到原来的 GDI 绘制，
//! 不会出现"顶栏没人画"的空窗。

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
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_THREADING_MODE_SINGLE_THREADED, D2D1_UNIT_MODE_PIXELS,
    D2D1CreateDeviceContext, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Image,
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
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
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
use windows::core::{IUnknown, Interface, Result};
use windows_numerics::Matrix3x2;

/// 交换链宽度向上取整的步长：缩放连发时不必每档都 `ResizeBuffers`。
const WIDTH_STEP: u32 = 128;
/// D3D11 纹理边的硬限。
const MAX_DIM: u32 = 16384;

/// 一条浮层（顶栏或进度条）。
struct Strip {
    visual: IDCompositionVisual,
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    /// 当前后备缓冲的 D2D 目标位图（`ResizeBuffers` 前必须先放掉）。
    back: Option<ID2D1Bitmap1>,
    /// 待贴的纹理（GDI 离屏画好的那一条）。
    bmp: Option<ID2D1Bitmap1>,
    bmp_size: (u32, u32),
    swap_size: (u32, u32),
    /// 内容有没有挂到 visual 上：第一帧纹理到位之前不挂，免得先闪一条空的。
    attached: bool,
}

struct Layer {
    hwnd: HWND,
    /// 只是持有：D2D/交换链都在它上面，丢了这个句柄一切都没了。
    _device: ID3D11Device,
    _context: ID3D11DeviceContext,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    top: Strip,
    bottom: Strip,
    /// 顶栏 / 进度条的理论高度（物理像素），present 时按它算位置。
    top_h: i32,
    bottom_h: i32,
    /// 挂起：换文件时窗口几何会变，旧浮层（旧标题、旧进度条）必须先撤下来，
    /// 在下一份新纹理到位之前不许再 present 回去（1.15.14 修"切视频时多进度条"）。
    suspended: bool,
}

// COM 接口不是 Send；这一层只在 UI 线程上用（与 `image_layer` 同一约定）。
unsafe impl Send for Layer {}

static LAYER: OnceLock<Mutex<Option<Layer>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<Layer>> {
    LAYER.get_or_init(|| Mutex::new(None))
}

/// 当前是不是走在浮层通道（调用点据此决定要不要再走 GDI 那套）。
pub fn is_active() -> bool {
    slot().lock().map(|g| g.is_some()).unwrap_or(false)
}

/// 建层并把两条 visual 挂到一个以 preview 窗口为宿主的目标上。
///
/// `top_h` / `bottom_h` 由调用方给（顶栏高度、进度条高度），此后 `present_at` 只按
/// 视口算位置。失败返回 false，调用方继续用 GDI。
pub fn show(hwnd: HWND, top_h: i32, bottom_h: i32) -> bool {
    let top_h = top_h.max(0);
    let bottom_h = bottom_h.max(0);
    let mut g = slot().lock().unwrap();
    // 同一个预览窗连着换文件：复用已经建好的设备与交换链，只同步两条的高度
    // （重建要重开 D3D11 设备，视频开窗会明显变慢）。
    if let Some(layer) = g.as_mut() {
        if layer.hwnd == hwnd {
            layer.top_h = top_h;
            layer.bottom_h = bottom_h;
            layer.top.resize_height(top_h.max(1) as u32);
            layer.bottom.resize_height(bottom_h.max(1) as u32);
            return true;
        }
    }
    *g = None;
    match Layer::new(hwnd, top_h, bottom_h) {
        Ok(layer) => {
            *g = Some(layer);
            true
        }
        Err(e) => {
            qlr_core::log_warn!("strip_layer", "创建视频浮层失败，回退 GDI 绘制：{e}");
            false
        }
    }
}

/// 丢掉整层（关窗 / 换文件时调用）。
pub fn hide() {
    let mut g = match slot().lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    // 直接把 Rust 句柄丢掉是不够的：已经 Commit 过的 visual 仍然留在合成树里，
    // DWM 会一直把它画在窗口上——"视频切图片，进度条留在图片上"就是这么来的。
    // 必须显式解挂内容并 Commit 一次。
    if let Some(layer) = g.as_ref() {
        layer.detach();
    }
    *g = None;
}

/// 换顶栏纹理（宽度变了才需要重做，`None` 表示顶栏收起）。
pub fn set_top(w: u32, h: u32, bgra: &[u8]) -> bool {
    with_strip(|l| (l.top_h, &mut l.top), |strip| strip.upload(w, h, bgra)).unwrap_or(false)
}

/// 顶栏收起：把这一条藏起来（不销毁交换链，展开时还能复用）。
pub fn clear_top() -> bool {
    let mut g = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.as_mut() else {
        return false;
    };
    layer.top.hide();
    layer.commit()
}

/// 换底部进度条纹理（进度每 ~50ms 一次）。
pub fn set_bottom(w: u32, h: u32, bgra: &[u8]) -> bool {
    with_strip(
        |l| (l.bottom_h, &mut l.bottom),
        |strip| strip.upload(w, h, bgra),
    )
    .unwrap_or(false)
}

/// 换文件：把两条浮层先撤下来（交换链与设备都留着），直到新纹理 `resume` 回来。
///
/// 为什么需要挂起：同一个预览窗连着换视频时窗口几何会变，而旧浮层（旧标题、旧进度条）
/// 还停在新窗口上——用户看到的就是"多出来一条进度条/旧标题"。挂起期间 `present_at`
/// 是空操作，播放中的 `tick` 也不会把旧位置的那一条又贴回去。
pub fn suspend() -> bool {
    let mut g = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.as_mut() else {
        return false;
    };
    layer.suspended = true;
    layer.top.hide();
    layer.bottom.hide();
    qlr_core::log_debug!("strip_layer", "浮层挂起（换文件），两条已撤下");
    layer.commit()
}

/// 新纹理已就位：解除挂起，下次 `present_at` 正常上屏。
pub fn resume() {
    if let Ok(mut g) = slot().lock() {
        if let Some(layer) = g.as_mut() {
            if layer.suspended {
                layer.suspended = false;
                qlr_core::log_debug!("strip_layer", "浮层解除挂起");
            }
        }
    }
}

/// 按当前客户区提交一次。
pub fn present() -> bool {
    let mut g = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.as_mut() else {
        return false;
    };
    let view = layer.client_size();
    layer.present_at(view)
}

/// 按**调用方给的视口**提交一次（缩放时用：先按目标几何上去，再改窗口尺寸）。
pub fn present_at(view: (i32, i32)) -> bool {
    let mut g = match slot().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    let Some(layer) = g.as_mut() else {
        return false;
    };
    layer.present_at(view)
}

fn with_strip(
    pick: impl FnOnce(&mut Layer) -> (i32, &mut Strip),
    f: impl FnOnce(&mut Strip) -> Result<()>,
) -> Option<bool> {
    let mut g = slot().lock().ok()?;
    let layer = g.as_mut()?;
    let (_, strip) = pick(layer);
    let ok = match f(strip) {
        Ok(()) => true,
        Err(e) => {
            qlr_core::log_warn!("strip_layer", "上传浮层纹理失败：{e}");
            false
        }
    };
    Some(ok)
}

impl Layer {
    fn new(hwnd: HWND, top_h: i32, bottom_h: i32) -> Result<Self> {
        let (device, context) = create_device()?;
        let dxgi: IDXGIDevice = device.cast()?;
        let adapter = unsafe { dxgi.GetAdapter()? };
        let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory2 =
            unsafe { adapter.GetParent()? };
        let dcomp: IDCompositionDevice = unsafe { DCompositionCreateDevice(&dxgi)? };
        let target = unsafe { dcomp.CreateTargetForHwnd(hwnd, true)? };
        let root = unsafe { dcomp.CreateVisual()? };
        // 起始宽度按当前客户区给一档；后面 `ensure_width` 会按需长。
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(hwnd, &mut rc) };
        let w = (rc.right - rc.left).max(WIDTH_STEP as i32) as u32;
        let top = Strip::new(&device, &factory, &dcomp, w, top_h.max(1) as u32)?;
        let bottom = Strip::new(&device, &factory, &dcomp, w, bottom_h.max(1) as u32)?;
        unsafe {
            root.AddVisual(&top.visual, true, None)?;
            root.AddVisual(&bottom.visual, false, None)?;
            target.SetRoot(&root)?;
            dcomp.Commit()?;
        }
        qlr_core::log_debug!(
            "strip_layer",
            "视频浮层就绪 顶栏={top_h} 进度条={bottom_h} 纹理宽={w}"
        );
        Ok(Self {
            hwnd,
            _device: device,
            _context: context,
            dcomp,
            _target: target,
            top,
            bottom,
            top_h,
            bottom_h,
            suspended: false,
        })
    }

    fn client_size(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        // SAFETY: 只读窗口客户区；窗口没了就按交换链宽兜底，宁可画大不画错位。
        if unsafe { GetClientRect(self.hwnd, &mut rc) }.is_err() {
            return (
                self.top.swap_size.0.max(1) as i32,
                (self.top_h + self.bottom_h).max(1),
            );
        }
        ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1))
    }

    /// 两条都更新完再统一 Commit —— 这是"顶栏和进度条同帧落地"的关键。
    fn commit(&mut self) -> bool {
        // SAFETY: 只操作本层自己的 DComp 对象。
        unsafe { self.dcomp.Commit() }.is_ok()
    }

    /// 解挂两条 visual 的内容并提交：合成树里不再有这两条，窗口上立刻消失。
    ///
    /// 只在整层要被丢掉时用（关窗 / 换成非视频）。`SetContent(None)` 之后即使
    /// Rust 侧句柄被释放，DWM 也没有可画的东西了。
    fn detach(&self) {
        // SAFETY: 只操作本层自己的两条 visual，随即 Commit 同一个 device。
        unsafe {
            let _ = self.top.visual.SetContent(None::<&IUnknown>);
            let _ = self.bottom.visual.SetContent(None::<&IUnknown>);
            let _ = self.dcomp.Commit();
        }
    }

    fn present_at(&mut self, view: (i32, i32)) -> bool {
        // 挂起期间（换文件、窗口几何即将改变）不上屏：旧纹理贴到新几何上就是"两条"。
        if self.suspended {
            qlr_core::log_debug!("strip_layer", "PRESENT 挂起中，跳过 view={:?}", view);
            return true;
        }
        let (vw, vh) = view;
        qlr_core::log_debug!(
            "strip_layer",
            "PRESENT view={}x{} top_h={} bottom_h={} swap={}x{}",
            vw,
            vh,
            self.top_h,
            self.bottom_h,
            self.top.swap_size.0,
            self.bottom.swap_size.1
        );
        let top_h = self.top_h;
        let bottom_h = self.bottom_h;
        // 顶栏贴在最上；进度条贴着客户区底边。窗口比两条还矮时也别画到窗口外。
        let top_y = 0.0f32;
        let bottom_y = (vh - bottom_h).max(0) as f32;
        let ok_top = if self.top.attached && top_h > 0 && vh > 0 {
            self.top.present(vw, top_y)
        } else {
            true
        };
        let ok_bottom = if self.bottom.attached && bottom_h > 0 && vh > 0 {
            self.bottom.present(vw, bottom_y)
        } else {
            true
        };
        let ok_commit = self.commit();
        ok_top && ok_bottom && ok_commit
    }
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device = None;
        let mut context = None;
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
        if r.is_ok() {
            if let (Some(device), Some(context)) = (device, context) {
                return Ok((device, context));
            }
        }
    }
    Err(windows::core::Error::new(
        windows::Win32::Foundation::E_FAIL,
        "D3D11CreateDevice failed",
    ))
}

impl Strip {
    fn new(
        device: &ID3D11Device,
        factory: &windows::Win32::Graphics::Dxgi::IDXGIFactory2,
        dcomp: &IDCompositionDevice,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width.max(1),
            Height: height.max(1),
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
        // SAFETY: 只创建本层自己的交换链 / D2D 上下文 / visual。
        let swap: IDXGISwapChain1 =
            unsafe { factory.CreateSwapChainForComposition(device, &desc, None)? };
        let surface: IDXGISurface = unsafe { swap.GetBuffer(0)? };
        let cprops = D2D1_CREATION_PROPERTIES {
            threadingMode: D2D1_THREADING_MODE_SINGLE_THREADED,
            debugLevel: D2D1_DEBUG_LEVEL_NONE,
            options: D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
        };
        let dc: ID2D1DeviceContext = unsafe { D2D1CreateDeviceContext(&surface, Some(&cprops)) }?;
        unsafe { dc.SetUnitMode(D2D1_UNIT_MODE_PIXELS) };
        let back = unsafe { back_target(&dc, &surface)? };
        unsafe { dc.SetTarget(&back) };
        let visual = unsafe { dcomp.CreateVisual()? };
        Ok(Self {
            visual,
            swap,
            dc,
            back: Some(back),
            bmp: None,
            bmp_size: (0, 0),
            swap_size: (width.max(1), height.max(1)),
            attached: false,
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
        if self.swap_size.1 != h {
            self.resize_height(h);
        }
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
        self.bmp = Some(bmp);
        self.bmp_size = (w, h);
        self.attach();
        Ok(())
    }

    /// 内容挂到 visual 上（只挂一次）：没内容时 visual 会让交换链的底色露出来，
    /// 那是一条纯黑，比"不显示"更像 bug。
    fn attach(&mut self) {
        if self.attached {
            return;
        }
        // SAFETY: 交换链仍归本结构体所有。
        if unsafe { self.visual.SetContent(&self.swap) }.is_ok() {
            self.attached = true;
        }
    }

    fn hide(&mut self) {
        // 移到窗口上方之外：比 SetContent(None) 省一次重建，展开时直接 present 回来。
        let m = Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: 0.0,
            M32: -(self.swap_size.1 as f32 + 16.0),
        };
        // SAFETY: 只改本 visual 的变换矩阵。
        let _ = unsafe { self.visual.SetTransform2(&m) };
    }

    fn resize_height(&mut self, h: u32) {
        let h = h.max(1);
        if h == self.swap_size.1 {
            return;
        }
        // SAFETY: 只操作本 strip 自己的 D2D / DXGI 对象。
        unsafe {
            self.dc.SetTarget(None::<&ID2D1Image>);
            self.back = None;
            if let Err(e) = self.swap.ResizeBuffers(
                0,
                self.swap_size.0,
                h,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            ) {
                qlr_core::log_warn!("strip_layer", "浮层高度改成 {h} 失败：{e}");
                let _ = self.rebind_target();
                return;
            }
        }
        self.swap_size.1 = h;
        self.rebind_target();
        // SAFETY: 内容尺寸变了，visual 要重新认一次内容。
        unsafe {
            let _ = self.visual.SetContent(&self.swap);
        }
        self.attached = true;
    }

    fn ensure_width(&mut self, need: i32) -> bool {
        let need = need.max(1) as u32;
        if need <= self.swap_size.0 {
            return true;
        }
        let nw = need.next_multiple_of(WIDTH_STEP).min(MAX_DIM);
        // SAFETY: 只操作本 strip 自己的对象。
        unsafe {
            self.dc.SetTarget(None::<&ID2D1Image>);
            self.back = None;
            if let Err(e) = self.swap.ResizeBuffers(
                0,
                nw,
                self.swap_size.1,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            ) {
                qlr_core::log_warn!("strip_layer", "浮层宽度改成 {nw} 失败：{e}");
                let _ = self.rebind_target();
                return false;
            }
        }
        self.swap_size.0 = nw;
        if !self.rebind_target() {
            return false;
        }
        // SAFETY: 重新认内容，visual 才会按新宽度铺开。
        unsafe {
            let _ = self.visual.SetContent(&self.swap);
        }
        true
    }

    fn rebind_target(&mut self) -> bool {
        // SAFETY: 只读本 strip 交换链的后备缓冲并建目标位图。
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
                qlr_core::log_warn!("strip_layer", "重绑浮层后备缓冲失败：{e}");
                false
            }
        }
    }

    /// 画一帧并提交：纹理按**交换链宽度**铺满，再靠 visual 的横向缩放贴到视口宽。
    ///
    /// 为什么用缩放而不是每档 `ResizeBuffers`：缩放一档（滚一格）就要重开一次缓冲，
    /// 换缓冲本身要等 GPU 空闲，正好把"缩放卡顿"搬回来。纹理内容只是顶栏/一条细轨，
    /// 横向拉伸 1–2 px 看不出来（和 `image_layer` 里顶栏的处理一致）。
    fn present(&mut self, view_w: i32, y: f32) -> bool {
        if !self.ensure_width(view_w) {
            return false;
        }
        let sw = self.swap_size.0 as f32;
        let sh = self.swap_size.1 as f32;
        let result = (|| -> Result<()> {
            unsafe { self.dc.BeginDraw() };
            let bg = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
            unsafe { self.dc.Clear(Some(&bg)) };
            if let Some(bmp) = &self.bmp {
                let dst = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: sw,
                    bottom: sh,
                };
                unsafe {
                    self.dc.DrawBitmap(
                        bmp,
                        Some(&dst as *const _),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                }
            }
            unsafe { self.dc.EndDraw(None, None)? };
            // SyncInterval=0：不等垂直同步，提交即返回（和 `image_layer::draw` 同理）。
            let _ = unsafe {
                self.swap
                    .Present(0, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0))
            }
            .ok();
            Ok(())
        })();
        if result.is_err() {
            return false;
        }
        // 横向缩放把纹理钉到视口宽：窗口变窄时按钮不会被裁到视口外。
        let sx = if self.swap_size.0 == 0 {
            1.0
        } else {
            view_w.max(1) as f32 / self.swap_size.0 as f32
        };
        let m = Matrix3x2 {
            M11: sx,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: 0.0,
            M32: y,
        };
        // SAFETY: 只改本 visual 的变换矩阵。
        let _ = unsafe { self.visual.SetTransform2(&m) };
        true
    }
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
