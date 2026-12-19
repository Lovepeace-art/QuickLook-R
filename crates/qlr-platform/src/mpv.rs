//! 内嵌 libmpv 播放后端（1.15.9）——动态加载，缺失时由调用方回退到 MF 路径。
//!
//! 设计要点（见 `docs/adr/` 与 1.15.9 计划）：
//! - 只做 FFI 薄封装，不含窗口/渲染业务；`libmpv-2.dll` 通过 `LoadLibraryW` 运行时加载，
//!   找不到就返回错误，绝不阻止预览（回退 `qlr-render::media` 的 MF 取帧）。
//! - 只使用 `mpv_*` 的稳定 C API；字符串、属性、命令全走 UTF-8。
//! - 所有方法都只是转发调用，libmpv 内部线程自行负责解码/渲染/音频，UI 线程不参与。

use std::ffi::{CString, c_char, c_int, c_void};
use std::path::Path;
use std::sync::OnceLock;

type FnCreate = unsafe extern "C" fn() -> *mut c_void;
type FnInt1 = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnSetStr = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnGetProp = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnCommand = unsafe extern "C" fn(*mut c_void, *mut *mut c_char) -> c_int;
type FnVoid = unsafe extern "C" fn(*mut c_void);

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_DOUBLE: c_int = 5;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

struct Api {
    create: FnCreate,
    initialize: FnInt1,
    terminate: FnVoid,
    set_option: FnSetStr,
    set_property: FnSetStr,
    get_property: FnGetProp,
    command: FnCommand,
}

// 函数指针都是 Copy + Send + Sync；模块句柄用 usize 存，进程期内不卸载。
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn sym<T: Copy>(module: *mut c_void, name: &[u8]) -> Option<T> {
    let p = unsafe { GetProcAddress(module, name.as_ptr()) };
    if p.is_null() {
        None
    } else {
        // SAFETY: p 是 GetProcAddress 返回的非 null 有效符号地址；T 恒为函数指针类型（大小与指针相同），
        // 且调用方已用 need() 探测确认该符号签名与 T 一致，transmute_copy 按位读成 T 是合法的。
        Some(unsafe { std::mem::transmute_copy(&p) })
    }
}

fn candidates() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var("QLRUST_MPV_DLL") {
        if !p.trim().is_empty() {
            out.push(p);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for rel in [
            "libmpv-2.dll",
            "mpv\\libmpv-2.dll",
            "plugins\\libmpv-2.dll",
            "UserData\\mpv\\libmpv-2.dll",
        ] {
            out.push(dir.join(rel).to_string_lossy().to_string());
        }
    }
    out
}

fn load() -> Result<Api, String> {
    let mut module: *mut c_void = std::ptr::null_mut();
    let mut tried = Vec::new();
    for path in candidates() {
        let w = wide(&path);
        let m = unsafe { LoadLibraryW(w.as_ptr()) };
        tried.push(path);
        if !m.is_null() {
            module = m;
            break;
        }
    }
    if module.is_null() {
        // 最后让系统按 PATH 搜一次（安装版把 dll 放 exe 旁即可走到上面分支）。
        let w = wide("libmpv-2.dll");
        module = unsafe { LoadLibraryW(w.as_ptr()) };
        tried.push("<PATH>libmpv-2.dll".into());
    }
    if module.is_null() {
        return Err(format!("找不到 libmpv-2.dll（试过：{}）", tried.join("; ")));
    }
    unsafe {
        let need = |name: &[u8]| -> Result<*mut c_void, String> {
            let p = GetProcAddress(module, name.as_ptr());
            if p.is_null() {
                Err(format!(
                    "libmpv 缺少符号 {}",
                    String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
                ))
            } else {
                Ok(p)
            }
        };
        // 先探一遍符号，缺一个就整体失败（避免半加载状态）。
        for n in [
            b"mpv_create\0".as_slice(),
            b"mpv_initialize\0".as_slice(),
            b"mpv_terminate_destroy\0".as_slice(),
            b"mpv_set_option_string\0".as_slice(),
            b"mpv_set_property_string\0".as_slice(),
            b"mpv_get_property\0".as_slice(),
            b"mpv_command\0".as_slice(),
        ] {
            need(n)?;
        }
        Ok(Api {
            create: sym(module, b"mpv_create\0").unwrap(),
            initialize: sym(module, b"mpv_initialize\0").unwrap(),
            terminate: sym(module, b"mpv_terminate_destroy\0").unwrap(),
            set_option: sym(module, b"mpv_set_option_string\0").unwrap(),
            set_property: sym(module, b"mpv_set_property_string\0").unwrap(),
            get_property: sym(module, b"mpv_get_property\0").unwrap(),
            command: sym(module, b"mpv_command\0").unwrap(),
        })
    }
}

fn api() -> Result<&'static Api, &'static str> {
    match API.get_or_init(load) {
        Ok(a) => Ok(a),
        Err(e) => Err(e.as_str()),
    }
}

/// libmpv 是否可用（动态库能加载且符号齐全）。
pub fn available() -> bool {
    api().is_ok()
}

/// 初始化失败时给日志用的一句话原因。
pub fn unavailable_reason() -> String {
    match api() {
        Ok(_) => "libmpv 可用".into(),
        Err(e) => e.into(),
    }
}

/// 一个 libmpv 播放实例（对应一次视频预览）。
pub struct MpvPlayer {
    handle: *mut c_void,
}

// libmpv 的 C API 本身线程安全；实例只在 UI 线程使用，这里仅为放进全局状态而声明 Send。
unsafe impl Send for MpvPlayer {}

impl MpvPlayer {
    /// 在 `wid` 指定的宿主窗口里打开并播放 `path`。
    pub fn open(wid: isize, path: &Path) -> Result<Self, String> {
        let api = api()?;
        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err("mpv_create 返回空句柄".into());
        }
        let player = Self { handle };
        player.set_option("wid", &wid.to_string());
        // 渲染与硬解：gpu-next + d3d11 在 Win10/11 上最稳；失败交给 mpv 自己回退。
        //
        // `QLRUST_MPV_VO` / `QLRUST_MPV_FLIP` 是两个**诊断开关**（1.15.13 查闪烁用）：
        // 窗口缩放时的"透视/残影"疑在 DXGI flip swap chain 上，把这两项换掉就能做 A/B。
        // 不设就完全走原来的默认值，不影响正式行为。
        let vo = std::env::var("QLRUST_MPV_VO").unwrap_or_else(|_| "gpu-next".to_string());
        let flip = std::env::var("QLRUST_MPV_FLIP").ok();
        player.set_option("vo", &vo);
        if let Some(f) = &flip {
            player.set_option("d3d11-flip", if f == "0" { "no" } else { "yes" });
        }
        for (k, v) in [
            ("gpu-api", "d3d11"),
            ("hwdec", "auto-safe"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("keep-open", "no"),
            ("terminal", "no"),
            ("config", "no"),
            ("load-scripts", "no"),
            ("sub-auto", "no"),
            ("audio-display", "no"),
            ("volume-max", "100"),
            ("cache", "yes"),
        ] {
            player.set_option(k, v);
        }
        let rc = unsafe { (api.initialize)(handle) };
        if rc < 0 {
            return Err(format!("mpv_initialize 失败 rc={rc}"));
        }
        let rc = player.command(&["loadfile", &path.to_string_lossy()]);
        if rc < 0 {
            return Err(format!("mpv loadfile 失败 rc={rc}"));
        }
        Ok(player)
    }

    fn set_option(&self, name: &str, value: &str) {
        if let Ok(api) = api() {
            if let (Ok(n), Ok(v)) = (CString::new(name), CString::new(value)) {
                unsafe { (api.set_option)(self.handle, n.as_ptr(), v.as_ptr()) };
            }
        }
    }

    fn set_property(&self, name: &str, value: &str) -> bool {
        if let Ok(api) = api()
            && let (Ok(n), Ok(v)) = (CString::new(name), CString::new(value))
        {
            return unsafe { (api.set_property)(self.handle, n.as_ptr(), v.as_ptr()) } >= 0;
        }
        false
    }

    fn get_double(&self, name: &str) -> Option<f64> {
        let api = api().ok()?;
        let n = CString::new(name).ok()?;
        let mut v: f64 = 0.0;
        let rc = unsafe {
            (api.get_property)(
                self.handle,
                n.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut v as *mut f64 as *mut c_void,
            )
        };
        (rc >= 0).then_some(v)
    }

    fn get_flag(&self, name: &str) -> Option<bool> {
        let api = api().ok()?;
        let n = CString::new(name).ok()?;
        let mut v: c_int = 0;
        let rc = unsafe {
            (api.get_property)(
                self.handle,
                n.as_ptr(),
                MPV_FORMAT_FLAG,
                &mut v as *mut c_int as *mut c_void,
            )
        };
        (rc >= 0).then_some(v != 0)
    }

    fn command(&self, args: &[&str]) -> c_int {
        let Ok(api) = api() else { return -1 };
        let c_args: Vec<CString> = match args.iter().map(|a| CString::new(*a)).collect() {
            Ok(v) => v,
            Err(_) => return -1,
        };
        let mut ptrs: Vec<*mut c_char> = c_args.iter().map(|c| c.as_ptr() as *mut c_char).collect();
        ptrs.push(std::ptr::null_mut());
        unsafe { (api.command)(self.handle, ptrs.as_mut_ptr()) }
    }

    pub fn play(&self) {
        let _ = self.set_property("pause", "no");
    }

    pub fn set_pause(&self, paused: bool) -> bool {
        self.set_property("pause", if paused { "yes" } else { "no" })
    }

    pub fn paused(&self) -> bool {
        self.get_flag("pause").unwrap_or(false)
    }

    /// 是否已播到结尾（没有文件/进入 idle 也算）。
    pub fn ended(&self) -> bool {
        self.get_flag("idle-active").unwrap_or(false)
            || self.get_flag("eof-reached").unwrap_or(false)
    }

    /// 当前播放位置（毫秒）。没有可用位置时返回 `None`。
    pub fn position_ms(&self) -> Option<u64> {
        let s = self.get_double("time-pos")?;
        if s < 0.0 {
            return None;
        }
        Some((s * 1000.0).round() as u64)
    }

    pub fn duration_ms(&self) -> Option<u64> {
        let s = self.get_double("duration")?;
        if s <= 0.0 {
            return None;
        }
        Some((s * 1000.0).round() as u64)
    }

    /// 绝对/相对跳转（毫秒）。
    pub fn seek_ms(&self, ms: i64, absolute: bool) -> bool {
        let secs = ms as f64 / 1000.0;
        let arg = format!("{secs:.3}");
        self.command(&["seek", &arg, if absolute { "absolute" } else { "relative" }]) >= 0
    }

    /// 音量 0.0–1.0 → mpv 的 0–100。
    pub fn set_volume(&self, v: f32) -> bool {
        let pct = (v.clamp(0.0, 1.0) * 100.0).round() as i32;
        self.set_property("volume", &pct.to_string())
    }

    pub fn volume(&self) -> f32 {
        (self.get_double("volume").unwrap_or(100.0) / 100.0) as f32
    }

    pub fn width_height(&self) -> Option<(u32, u32)> {
        let w = self.get_double("width")?;
        let h = self.get_double("height")?;
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        Some((w as u32, h as u32))
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            if let Ok(api) = api() {
                // 先 stop 再 terminate：只 terminate 时音频输出线程可能比视频晚关闭，
                // 表现成“预览窗口关了，声音还在放”。stop 会立刻停掉播放与音频。
                let _ = self.command(&["stop"]);
                unsafe { (api.terminate)(self.handle) };
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

impl MpvPlayer {
    /// 立刻停止播放（含音频），用于收起预览前，不等异步 terminate。
    pub fn stop_playback(&self) {
        let rc = self.command(&["stop"]);
        let paused = self.set_property("pause", "yes");
        qlr_core::log_debug!(
            "MPV",
            "stop_playback: stop rc={rc} pause={paused}（关预览必须立刻断声）"
        );
    }
}
