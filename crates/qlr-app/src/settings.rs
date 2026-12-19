//! 设置窗口（1.0.7）：把快捷键按类别摊开，点一行就能改键。
//!
//! 为什么是**独立顶层窗口**而不是预览窗里的一页：设置要能拿键盘焦点（改键就是
//! "按一下新键"），而预览窗是 `WS_EX_NOACTIVATE`（绝不抢资源管理器的焦点），
//! 两者需求正好相反。所以这里另开一个普通窗口，样式见
//! `qlr_platform::window::create_settings_window`。
//!
//! 分工：
//! - 本模块负责**画 + 收键 + 写 `config.json`**；
//! - 宿主（`app.rs`）负责**读配置 + 热更新钩子绑定**，靠 `WM_QLR_SETTINGS_SAVED` 通知。
//!
//! 这样"配置只有一个写者"，而"谁装钩子"也仍然只有宿主一处。
//!
//! 2026-11-23：改成**左侧分类栏 + 右侧单页**两栏布局。旧版把所有分组拼成一张
//! 超长单栏，10 个分组把窗口撑到 1100+ 物理像素高，1080p 屏上底部被挤出屏幕且
//! 无法滚动。现在每次只画一个分类的若干行。
//!
//! 2026-12-04：分类重排为 5 组——快捷键（全局+浏览+放大镜+鼠标）、高级（预览+性能）、
//! 格式后端（新增搜索框，后端类型覆盖图片/文本/视频等全部可渲染族）、插件、
//! 更新与启动（更新+窗口+启动+内容缩放+自动重载）。窗口固定高度，内容多的分类用滚轮滚动。

use std::cell::RefCell;
use std::path::PathBuf;

use qlr_core::config::{BACKEND_KINDS, BackendPref, Config, Prewarm};
use qlr_core::keymap::{Action, Binding, Category, DISABLED, Hotkeys, is_disabled};
use qlr_core::{ipc, log_info, log_warn};
use qlr_platform::window;
// 1.8.3：设置窗也得进入自己的 DPI 上下文（否则 width()/行高会沿用"上一个窗口"的 DPI）。
use qlr_platform::dpi;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MOUSEWHEEL, WM_PAINT,
};

const SCOPE: &str = "settings";
const CLASS: &str = "QLRust.SettingsWindow";
const TITLE: &str = "QLRust 设置";

const VK_BACK: u16 = 0x08;
const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
/// 1.1.0：改键时按 Delete = 把这条快捷键设为"已禁用"。
const VK_DELETE: u16 = 0x2E;

/// 正在等用户按键的那一行。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Edit {
    Action(Action),
    /// 图片初始缩放百分比（1.0.9）：不是快捷键，但同属"改一个值"的交互。
    ImageZoom,
    /// 视频快进/后退步长（秒，1.15.9）。
    VideoSeek,
    /// 音量调整步长（百分比，1.15.9）。
    VolumeStep,
}

/// 屏幕上的一行（属于某个 [`Section`]）。
///
/// 布局从"一张全局 `layout()` 大表"改成了"按分类分组"（见 [`sections`]），所以这里
/// 不再有 `Spacer` / `Header` —— 分组标题改由左栏和右侧标题承担。
#[derive(Clone, Copy)]
enum Row {
    /// 格式后端页顶部的搜索框：输入文字按类型名筛选下面的后端行。
    Search,
    Item(Action),
    ImageZoom,
    /// 视频快进/后退步长（秒）：点一下改成数字输入。
    VideoSeekStep,
    /// 音量调整步长（%）：点一下改成数字输入。
    VolumeStep,
    /// 投机预渲染档位（1.1.0）：点一下换一档，不用打字。
    Prewarm,
    /// 某个格式类别的后端（内置 / 保真，1.15.x）：`(kind.name(), 显示名)`，点一下换档。
    Backend(&'static str, &'static str),
    /// 紧跟在 `Backend` 下方的一行，列出该类别的扩展名（如 `.png .jpg …`）；不可点。
    BackendExt(&'static str),
    /// 未知格式是否也交给系统预览处理器（长尾格式"先套用原版"的开关）。
    ShellUnsupported,
    /// 启动时自动检查新版本（1.15.x）：点一下开关。
    UpdateCheck,
    /// 预览窗口是否置顶（点一下开/关）。写回 `Config::topmost`，下一次打开预览生效。
    Topmost,
    /// 是否启用全局热键（点一下开/关）。写回 `Config::hotkey_enabled`，重启后生效。
    HotkeyEnabled,
    /// 正文/列表内容缩放（点一下换档）。写回 `Config::content_scale_percent`，重启后生效。
    ContentScale,
    /// 文件被外部改动时自动重载（点一下开/关）。写回 `Config::auto_reload`。
    AutoReload,
    /// 顶栏自动隐藏（2026-12-13）：鼠标移到窗口顶部才显示顶栏。写回 `Config::auto_hide_chrome`。
    AutoHideChrome,
    /// 图片缩放补间动画（2026-12-19）：滚轮缩放时平滑过渡。写回 `Config::zoom_animation`。
    ZoomAnimation,
    /// 隐藏系统托盘图标（1.15.13）：写回 `Config::hide_tray`，重启后生效。
    HideTray,
    /// 开机自动启动（点一下开/关）。写回 `Config::auto_start`，即时增删注册表 Run 项。
    AutoStart,
    /// 某个已加载插件（按下标索引 `qlr_core::plugins::host().plugins()`）。点一下切换启用/禁用。
    Plugin(usize),
    /// 打开插件目录（点一下用资源管理器打开）。
    OpenPluginDir,
    Note(&'static str),
}

/// 一个分类 = 左栏一项 + 右侧一页的行。
struct Section {
    title: &'static str,
    rows: Vec<Row>,
}

/// 全部分类（未过滤）。顺序 = 左栏从上到下的顺序。
///
/// 说明性文字（鼠标手势等）**不占动作 id**：它们不是可改的键，写成 `Note`
/// 既不会误点也不会被当成配置项存进 `config.json`。
fn sections() -> Vec<Section> {
    sections_with("")
}

/// 全部分类，但「格式后端」页的后端行按 `query` 过滤（其它分类不受影响）。
///
/// 搜索框固定排在格式后端页最上面；只保留 label 或 kind 含 `query` 的后端行，
/// 没有任何匹配时补一行提示。`sections()` 就是 `query` 为空时的结果。
fn sections_with(query: &str) -> Vec<Section> {
    let mut secs: Vec<Section> = Vec::new();

    // 快捷键：全局 + 浏览的全部动作，外加放大镜开关与鼠标手势说明（同页展示）。
    let mut shortcut: Vec<Row> = Vec::new();
    for category in Category::ALL {
        shortcut.extend(category.actions().into_iter().map(Row::Item));
    }
    shortcut.push(Row::Note(
        "左键拖动 = 移动窗口（文本/图片/PDF 都能拖）；放大后的画面用方向键・PageUp·PageDown 平移",
    ));
    shortcut.push(Row::Note(
        "右键上下拖 = 文本/Markdown 按行滚动（图片/PDF 的右键缩放已取消）",
    ));
    shortcut.push(Row::Note(
        "滚轮 = 文本上下滚（一格 3 行）；图片放得下时缩放、放大后可上下滑；PDF 页内滚动、到边翻页",
    ));
    secs.push(Section {
        title: "快捷键",
        rows: shortcut,
    });

    // 高级：预览（图片初始缩放）+ 性能（预渲染）合成一页。
    secs.push(Section {
        title: "高级",
        rows: vec![
            Row::ImageZoom,
            Row::Note("图片按这个比例开窗（100% = 原图像素），窗口最大不超过工作区"),
            Row::ZoomAnimation,
            Row::Note("图片缩放动画：开 = 滚轮缩放时 480 ms 平滑过渡；关 = 一格一跳、瞬时落定（默认关）。"),
            Row::VideoSeekStep,
            Row::Note("视频快进 / 后退步长：左右方向键一次跳多少秒（默认 3 秒）。"),
            Row::VolumeStep,
            Row::Note("音量步长：上下方向键一次调多少百分比（默认 5%）。"),
            Row::Prewarm,
            Row::Note("预渲染：窗口收着时先把选中的文件画好，按空格更快（点这行换档）。"),
            Row::Note("自适应 = 最近 5 分钟用过才预热；总是 = 选中就预热；关 = 不预热。"),
        ],
    });

    // 格式后端：搜索框 + （过滤后）各格式后端 + 未知格式开关 + 说明。
    let q = query.trim().to_lowercase();
    let mut backend: Vec<Row> = vec![Row::Search];
    let mut matched = 0usize;
    for &(key, label) in BACKEND_KINDS {
        let ext_match = qlr_core::format::kind_from_name(key)
            .map(|kind| {
                qlr_core::format::extensions(kind)
                    .iter()
                    .any(|e| e.to_lowercase().contains(&q))
            })
            .unwrap_or(false);
        if q.is_empty()
            || key.to_lowercase().contains(&q)
            || label.to_lowercase().contains(&q)
            || ext_match
        {
            backend.push(Row::Backend(key, label));
            backend.push(Row::BackendExt(key));
            matched += 1;
        }
    }
    if matched == 0 && !q.is_empty() {
        backend.push(Row::Note("（没有匹配的文件类型）"));
    }
    backend.push(Row::ShellUnsupported);
    backend.push(Row::Note(
        "保真 = 交给系统预览处理器（IPreviewHandler，需装 Office 或对应程序）；点这行换档。",
    ));
    backend.push(Row::Note(
        "内置 = QLRust 自己渲染（快、省内存）；系统没处理器时自动回退内置。",
    ));
    secs.push(Section {
        title: "格式后端",
        rows: backend,
    });

    secs.push(Section {
        title: "插件",
        rows: plugin_rows(),
    });

    // 更新与启动：更新 + 窗口 + 启动 + 内容缩放 + 自动重载合成一页。
    secs.push(Section {
        title: "更新与启动",
        rows: vec![
            Row::UpdateCheck,
            Row::Note(
                "启动时检查新版本；发现后弹托盘提示，点『检查更新』会自动下载、校验并覆盖安装、重启完成升级（下载期间托盘提示进度）。",
            ),
            Row::Topmost,
            Row::Note("预览窗口是否置顶（下一次打开预览起生效）。"),
            Row::HotkeyEnabled,
            Row::Note("启用全局空格热键；关掉后只能用托盘 / 命令行触发（重启后生效）。"),
            Row::AutoStart,
            Row::Note("开机自动启动：登录后随系统启动 QLRust（托盘常驻；只写当前用户 Run 项）。"),
            Row::ContentScale,
            Row::Note(
                "正文/列表的内容缩放：自动 = 跟随系统 DPI，其余按百分比放大缩小（重启后生效）。",
            ),
            Row::AutoReload,
            Row::Note("预览的文件被外部改动时自动重新加载（800 ms 轮询；默认关）。"),
            Row::AutoHideChrome,
            Row::Note("顶栏自动隐藏：鼠标移到窗口顶部才显示顶栏，平时预览内容铺满整窗（下次打开预览生效）。"),
            Row::HideTray,
            Row::Note("隐藏系统托盘图标（重启后生效）。想恢复：手改配置文件里的 hide_tray 为 false 后重启，或运行 qlrust.exe --settings。"),
        ],
    });

    secs
}

/// “插件”分类的行：每个已加载插件一行 + “打开插件目录” + 说明。
///
/// 插件是进程内 DLL，运行时无法卸载，所以这里只控制**下次启动**是否加载
/// （写 `plugins.disabled.txt`）。行按下标引用 `qlr_core::plugins::host()` 的列表。
fn plugin_rows() -> Vec<Row> {
    let host = qlr_core::plugins::host();
    let mut rows: Vec<Row> = (0..host.plugins().len()).map(Row::Plugin).collect();
    if rows.is_empty() {
        rows.push(Row::Note(
            "（插件目录里没有加载到插件；把 DLL 放进 plugins\\ 后重启即可）",
        ));
    }
    rows.push(Row::OpenPluginDir);
    rows.push(Row::Note(
        "点插件行切换启用/禁用（写 plugins.disabled.txt，重启后生效）。",
    ));
    rows.push(Row::Note(
        "被禁用的插件启动时不再加载；删掉该行或该文件即恢复。",
    ));
    rows
}

/// 插件行的左右两列文字：`（DLL 文件名（接管几种扩展名）, 启用状态）`。
fn plugin_display(i: usize) -> (String, String) {
    let host = qlr_core::plugins::host();
    let Some(p) = host.plugins().get(i) else {
        return ("    （插件已卸载）".to_string(), String::new());
    };
    let fname = p
        .file()
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("（未知）");
    let disabled = qlr_core::plugins::load_disabled(host.dir())
        .iter()
        .any(|d| d.eq_ignore_ascii_case(fname));
    let state = if disabled {
        "已禁用 · 重启生效"
    } else {
        "已启用"
    };
    (
        format!("    {fname}（{} 种）", p.extensions().len()),
        state.to_string(),
    )
}

/// 设置窗客户区宽度（物理像素）：左栏 + 右侧内容区（够放左名称 + 172 DIP 值列）。
fn window_width() -> i32 {
    window::settings_sidebar_width() + dpi::px(560)
}

/// 设置窗客户区高度（物理像素）：**固定高度**（约可容 10 行），内容多的分类靠滚轮滚动，
/// 不再随设置项总数把窗口撑长（2026-12-09）。最终还会被 `create` 夹到工作区内。
fn window_height() -> i32 {
    dpi::px(430)
}

/// 右侧内容可视区高度（物理像素）：客户区高 − 顶部留白 − 标题区。
fn content_viewport(hwnd: HWND) -> i32 {
    let rc = window::client_rect(hwnd);
    ((rc.bottom - rc.top) - window::settings_padding_top() - window::settings_title_height()).max(0)
}

/// 当前分类实际绘制的内容行数（含末尾固定的空行 + 提示行，与 `paint` 追加的一致）。
fn current_rows_len() -> usize {
    UI.with(|cell| {
        let guard = cell.borrow();
        let Some(ui) = guard.as_ref() else {
            return 0;
        };
        let secs = sections_with(&ui.search_query);
        let idx = ui.section.min(secs.len().saturating_sub(1));
        secs.get(idx).map(|s| s.rows.len() + 2).unwrap_or(0)
    })
}

/// 最大滚动偏移 = 内容总高 − 可视区高（不小于 0）。
fn max_scroll(hwnd: HWND) -> i32 {
    let total = current_rows_len() as i32 * window::settings_row_height();
    (total - content_viewport(hwnd)).max(0)
}

/// 滚轮：一格滚 3 行。向上（正 delta）= 内容上移、看到更靠前的行。
fn on_wheel(hwnd: HWND, wparam: WPARAM) {
    let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    if delta == 0 {
        return;
    }
    let notches = delta / 120;
    let step = window::settings_row_height() * 3;
    let maxv = max_scroll(hwnd);
    UI.with(|cell| {
        if let Some(ui) = cell.borrow_mut().as_mut() {
            ui.scroll = (ui.scroll - notches * step).clamp(0, maxv);
        }
    });
    window::invalidate(hwnd);
}

struct Ui {
    hwnd: HWND,
    /// 宿主窗口（保存完成后往它发 `WM_QLR_SETTINGS_SAVED`）。
    host: HWND,
    path: PathBuf,
    draft: Hotkeys,
    editing: Option<Edit>,
    /// 图片初始缩放（%）。快捷键与预览参数都在这份草稿里，保存时一起写回。
    image_zoom: u32,
    /// 视频快进/后退步长（秒，1.15.9）。
    video_seek_step: u32,
    /// 音量调整步长（%，1.15.9）。
    volume_step: u32,
    /// 数字输入缓冲（图片缩放 / 视频步长 / 音量步长共用；同一时刻只编辑一行）。
    zoom_buffer: String,
    /// 投机预渲染档位草稿（1.1.0），保存时写回 `Config::prewarm`。
    prewarm: Prewarm,
    /// 每格式后端偏好草稿（1.15.x）：`kind.name()` → 内置/保真，保存时写回 `Config::backend_prefs`。
    backend_prefs: std::collections::BTreeMap<String, BackendPref>,
    /// 未知格式是否也交给系统预览处理器；保存时写回 `Config::shell_for_unsupported`。
    shell_for_unsupported: bool,
    /// 启动时自动检查更新；保存时写回 `Config::update_check`。
    update_check: bool,
    /// 预览窗口是否置顶；保存时写回 `Config::topmost`。
    topmost: bool,
    /// 是否启用全局热键；保存时写回 `Config::hotkey_enabled`。
    hotkey_enabled: bool,
    /// 正文/列表内容缩放（%）；保存时写回 `Config::content_scale_percent`。
    content_scale: u32,
    /// 文件被外部改动时自动重载；保存时写回 `Config::auto_reload`。
    auto_reload: bool,
    /// 顶栏自动隐藏（2026-12-13）；保存时写回 `Config::auto_hide_chrome`。
    auto_hide_chrome: bool,
    /// 图片缩放补间动画；保存时写回 `Config::zoom_animation`。
    zoom_animation: bool,
    /// 隐藏系统托盘图标（1.15.13）；保存时写回 `Config::hide_tray`。
    hide_tray: bool,
    /// 开机自动启动；保存时写回 `Config::auto_start` 并即时增删注册表 Run 项。
    auto_start: bool,
    /// 当前显示的分类（左栏选中项的下标，2026-11-23 两栏布局）。
    section: usize,
    /// 右侧内容的纵向滚动偏移（物理像素，≥0）。内容多的分类靠滚轮滚动（2026-12-09）。
    scroll: i32,
    /// 格式后端页搜索框里的文字（按类型名 / kind 过滤后端行）。
    search_query: String,
    /// 搜索框是否处于输入焦点（点一下激活，Esc/Enter 退出）。
    search_active: bool,
    /// 底部提示：按键冲突、保存失败、"已恢复默认"等。
    message: Option<String>,
}

thread_local! {
    /// 设置窗只有一个，所以状态放线程本地（与宿主同线程，不需要加锁）。
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// 打开（或前置）设置窗口。
///
/// `config` 是宿主当前的配置：每次打开都从它重新取一份草稿，
/// 免得上一次没保存的改动偷偷留在草稿里。
pub fn open(host: HWND, config: &Config) {
    let alive = UI.with(|cell| cell.borrow().as_ref().map(|ui| ui.hwnd));
    if let Some(hwnd) = alive {
        if window::is_window(hwnd) {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.draft = config.hotkeys.clone();
                    ui.image_zoom = config.image_zoom_percent;
                    ui.video_seek_step = config.video_seek_step_sec;
                    ui.volume_step = config.volume_step_percent;
                    ui.prewarm = config.prewarm;
                    ui.backend_prefs = config.backend_prefs.clone();
                    ui.shell_for_unsupported = config.shell_for_unsupported;
                    ui.update_check = config.update_check;
                    ui.topmost = config.topmost;
                    ui.hotkey_enabled = config.hotkey_enabled;
                    ui.content_scale = config.content_scale_percent;
                    ui.auto_reload = config.auto_reload;
                    ui.auto_hide_chrome = config.auto_hide_chrome;
                    ui.zoom_animation = config.zoom_animation;
                    ui.hide_tray = config.hide_tray;
                    ui.auto_start = config.auto_start;
                    ui.section = ui.section.min(sections().len().saturating_sub(1));
                    ui.scroll = 0;
                    ui.editing = None;
                    ui.search_query.clear();
                    ui.search_active = false;
                    ui.zoom_buffer.clear();
                    ui.message = None;
                }
            });
            window::show_foreground(hwnd);
            window::invalidate(hwnd);
            log_info!(SCOPE, "设置窗口已存在，前置");
            return;
        }
        // 句柄失效（上次被强杀之类）：清掉残留状态，重新建。
        UI.with(|cell| *cell.borrow_mut() = None);
    }

    if let Err(e) = create(host, config, qlr_core::paths::config_path()) {
        log_warn!(SCOPE, "创建设置窗口失败：{e}");
    }
}

fn create(host: HWND, config: &Config, path: PathBuf) -> windows::core::Result<()> {
    // 类注册失败通常只是"已经注册过"，不致命。
    let _ = window::register_class(CLASS, Some(wndproc));
    let hwnd = window::create_settings_window(CLASS, TITLE)?;

    // 高度按最长分类算，但不超过工作区（work_area 已排除任务栏），小屏不至于顶出屏幕。
    let wa = window::work_area(hwnd);
    let max_h = (wa.bottom - wa.top) - dpi::px(8);
    let height = window_height().min(max_h).max(dpi::px(320));
    window::set_client_size(hwnd, window_width(), height);
    window::center_on_work_area(hwnd);
    // Win11：设置窗是固定尺寸（无 WS_THICKFRAME），系统默认不自动圆角，显式让 DWM 圆角。
    qlr_platform::win11::round_corners(hwnd);

    UI.with(|cell| {
        *cell.borrow_mut() = Some(Ui {
            hwnd,
            host,
            path,
            draft: config.hotkeys.clone(),
            editing: None,
            image_zoom: config.image_zoom_percent,
            video_seek_step: config.video_seek_step_sec,
            volume_step: config.volume_step_percent,
            prewarm: config.prewarm,
            backend_prefs: config.backend_prefs.clone(),
            shell_for_unsupported: config.shell_for_unsupported,
            update_check: config.update_check,
            topmost: config.topmost,
            hotkey_enabled: config.hotkey_enabled,
            content_scale: config.content_scale_percent,
            auto_reload: config.auto_reload,
            auto_hide_chrome: config.auto_hide_chrome,
            zoom_animation: config.zoom_animation,
            hide_tray: config.hide_tray,
            auto_start: config.auto_start,
            section: 0,
            scroll: 0,
            search_query: String::new(),
            search_active: false,
            zoom_buffer: String::new(),
            message: None,
        })
    });

    window::show_foreground(hwnd);
    window::invalidate(hwnd);
    log_info!(
        SCOPE,
        "设置窗口已打开 {} 个分类 client={}x{}",
        sections().len(),
        window_width(),
        window_height()
    );
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        // 1.8.3：每条消息都对齐到本窗口的 DPI（`enter` 内部是 O(1) 的 GetDpiForWindow）。
        dpi::enter(hwnd);
        match msg {
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            // 背景由 `paint_settings_two_pane` 自己刷。
            WM_ERASEBKGND => LRESULT(1),
            WM_LBUTTONDOWN => {
                on_click(hwnd, lparam);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                on_key(hwnd, wparam.0 as u16);
                LRESULT(0)
            }
            WM_CHAR => {
                on_char(hwnd, wparam.0 as u32);
                LRESULT(0)
            }
            // 滚轮：右侧内容多时上下滚动（2026-12-09）。
            WM_MOUSEWHEEL => {
                on_wheel(hwnd, wparam);
                LRESULT(0)
            }
            WM_CLOSE => {
                // 关窗 = 保存（用户已经改完、直接点右上角是常见操作）。
                save_and_close(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                UI.with(|cell| *cell.borrow_mut() = None);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn paint(hwnd: HWND) {
    // 先把内容整理成"拥有字符串"的中间层，再借给平台层画：`SettingsRow`/`SidebarItem`
    // 只持 `&str`，直接在闭包里构造会活不过 `paint_settings_two_pane` 的调用。
    let (specs, sidebar, title, scroll) = UI.with(|cell| {
        let guard = cell.borrow();
        let Some(ui) = guard.as_ref() else {
            return (Vec::new(), Vec::new(), String::new(), 0);
        };
        let secs = sections_with(&ui.search_query);
        let idx = ui.section.min(secs.len().saturating_sub(1));
        let mut out: Vec<(String, String, window::TextStyle, window::TextStyle, bool)> = Vec::new();
        if let Some(sec) = secs.get(idx) {
            for &row in &sec.rows {
                match row {
                    Row::Search => out.push((
                        "    搜索文件类型".to_string(),
                        if ui.search_active || !ui.search_query.is_empty() {
                            ui.search_query.clone()
                        } else {
                            "输入类型名快速筛选…".to_string()
                        },
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        ui.search_active,
                    )),
                    Row::Item(action) => out.push((
                        format!("    {}", action.label()),
                        value_text(ui, Edit::Action(action)),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        ui.editing == Some(Edit::Action(action)),
                    )),
                    Row::ImageZoom => out.push((
                        "    图片初始缩放".to_string(),
                        value_text(ui, Edit::ImageZoom),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        ui.editing == Some(Edit::ImageZoom),
                    )),
                    Row::VideoSeekStep => out.push((
                        "    视频快进步长".to_string(),
                        value_text(ui, Edit::VideoSeek),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        ui.editing == Some(Edit::VideoSeek),
                    )),
                    Row::VolumeStep => out.push((
                        "    音量步长".to_string(),
                        value_text(ui, Edit::VolumeStep),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        ui.editing == Some(Edit::VolumeStep),
                    )),
                    Row::Prewarm => out.push((
                        "    投机预渲染".to_string(),
                        ui.prewarm.label().to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::Backend(key, label) => out.push((
                        format!("    {label}"),
                        ui.backend_prefs
                            .get(key)
                            .copied()
                            .unwrap_or_default()
                            .label()
                            .to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::BackendExt(key) => out.push((
                        format!("       {}", extensions_hint(key)),
                        String::new(),
                        window::TextStyle::Quote,
                        window::TextStyle::Normal,
                        false,
                    )),
                    Row::ShellUnsupported => out.push((
                        "    其他格式（未知）".to_string(),
                        if ui.shell_for_unsupported {
                            "系统处理器"
                        } else {
                            "不支持"
                        }
                        .to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::UpdateCheck => out.push((
                        "    自动检查更新".to_string(),
                        if ui.update_check { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::Topmost => out.push((
                        "    窗口置顶".to_string(),
                        if ui.topmost { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::HotkeyEnabled => out.push((
                        "    启用全局热键".to_string(),
                        if ui.hotkey_enabled { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::ContentScale => out.push((
                        "    内容缩放".to_string(),
                        content_scale_label(ui.content_scale),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::AutoReload => out.push((
                        "    自动重载".to_string(),
                        if ui.auto_reload { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::AutoHideChrome => out.push((
                        "    顶栏自动隐藏".to_string(),
                        if ui.auto_hide_chrome { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::ZoomAnimation => out.push((
                        "    图片缩放动画".to_string(),
                        if ui.zoom_animation { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::HideTray => out.push((
                        "    隐藏系统托盘".to_string(),
                        if ui.hide_tray { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::AutoStart => out.push((
                        "    开机自启".to_string(),
                        if ui.auto_start { "开" } else { "关" }.to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::Plugin(i) => {
                        let (left, right) = plugin_display(i);
                        out.push((
                            left,
                            right,
                            window::TextStyle::Normal,
                            window::TextStyle::Code,
                            false,
                        ));
                    }
                    Row::OpenPluginDir => out.push((
                        "    打开插件目录".to_string(),
                        "打开".to_string(),
                        window::TextStyle::Normal,
                        window::TextStyle::Code,
                        false,
                    )),
                    Row::Note(text) => out.push((
                        format!("  {text}"),
                        String::new(),
                        window::TextStyle::Quote,
                        window::TextStyle::Normal,
                        false,
                    )),
                }
            }
        }
        // 底部空行 + 提示行（固定追加，所有分类都一样）。
        out.push((
            String::new(),
            String::new(),
            window::TextStyle::Normal,
            window::TextStyle::Normal,
            false,
        ));
        let hint = ui.message.clone().unwrap_or_else(|| {
            "点击一行后直接按新键 · Delete 禁用 · Backspace 恢复默认 · Enter 保存 · Esc 取消"
                .to_string()
        });
        out.push((
            format!("  {hint}"),
            String::new(),
            window::TextStyle::Quote,
            window::TextStyle::Normal,
            false,
        ));
        let sidebar: Vec<(String, bool)> = secs
            .iter()
            .enumerate()
            .map(|(i, s)| (s.title.to_string(), i == idx))
            .collect();
        let title = secs
            .get(idx)
            .map(|s| s.title.to_string())
            .unwrap_or_default();
        (out, sidebar, title, ui.scroll)
    });

    let rows: Vec<window::SettingsRow<'_>> = specs
        .iter()
        .map(
            |(left, right, style, value_style, highlight)| window::SettingsRow {
                left,
                right,
                style: *style,
                value_style: *value_style,
                highlight: *highlight,
            },
        )
        .collect();
    let items: Vec<window::SidebarItem<'_>> = sidebar
        .iter()
        .map(|(text, selected)| window::SidebarItem {
            text,
            selected: *selected,
        })
        .collect();
    window::paint_settings_two_pane(hwnd, &items, &title, &rows, scroll);
}

/// 某格式类别支持的扩展名，拼成 `.png .jpg …`；未知类别返回空串。
///
/// 用于在「格式后端」页每条后端名下方补一行扩展名（1.15.7）。
fn extensions_hint(key: &str) -> String {
    let Some(kind) = qlr_core::format::kind_from_name(key) else {
        return String::new();
    };
    let exts = qlr_core::format::extensions(kind);
    if exts.is_empty() {
        return String::new();
    }
    // 文本/源码类扩展名可能有近百个，取前 12 个 + 总数，避免一行过长被省略号吞掉尾巴。
    const SHOW: usize = 12;
    let mut s = exts
        .iter()
        .take(SHOW)
        .map(|e| format!(".{e}"))
        .collect::<Vec<_>>()
        .join("  ");
    if exts.len() > SHOW {
        s.push_str(&format!("  …等 {} 种", exts.len()));
    }
    s
}

/// 值那一列显示什么：正在改键的行显示提示语，其余显示当前绑定。
fn value_text(ui: &Ui, target: Edit) -> String {
    if ui.editing == Some(target) {
        // 数字是"逐位输入"的，所以编辑中显示输入缓冲而不是"按新键…"。
        match target {
            Edit::ImageZoom => return format!("{}%", ui.zoom_buffer),
            Edit::VideoSeek => return format!("{} 秒", ui.zoom_buffer),
            Edit::VolumeStep => return format!("{}%", ui.zoom_buffer),
            _ => {}
        }
        return "按新键…".to_string();
    }
    match target {
        Edit::Action(action) => {
            let raw = ui.draft.get(action);
            if is_disabled(raw) {
                "（已禁用）".to_string()
            } else {
                raw.to_string()
            }
        }
        Edit::ImageZoom => format!("{}%", ui.image_zoom),
        Edit::VideoSeek => format!("{} 秒", ui.video_seek_step),
        Edit::VolumeStep => format!("{}%", ui.volume_step),
    }
}

/// 内容缩放档位的显示文本：0 视为「自动」（跟随系统 DPI）。
fn content_scale_label(percent: u32) -> String {
    if percent == 0 {
        "自动".to_string()
    } else {
        format!("{percent}%")
    }
}

/// 内容缩放的固定档位（自动 / 100 / 125 / 150 / 200），点一下循环。
const CONTENT_SCALE_PRESETS: &[u32] = &[0, 100, 125, 150, 200];

fn cycle_content_scale(cur: u32) -> u32 {
    match CONTENT_SCALE_PRESETS.iter().position(|&v| v == cur) {
        Some(i) => CONTENT_SCALE_PRESETS[(i + 1) % CONTENT_SCALE_PRESETS.len()],
        None => CONTENT_SCALE_PRESETS[0],
    }
}

fn on_click(hwnd: HWND, lparam: LPARAM) {
    // WM_LBUTTONDOWN 的 lparam：低 16 位 x、高 16 位 y，**都是有符号**的。
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;

    // ---- 左栏：点分类切换 ----
    if x < window::settings_sidebar_width() {
        let idx =
            (y - window::settings_sidebar_padding_top()) / window::settings_sidebar_item_height();
        if idx >= 0 {
            let idx = idx as usize;
            if idx < sections().len() {
                UI.with(|cell| {
                    if let Some(ui) = cell.borrow_mut().as_mut() {
                        ui.section = idx;
                        ui.scroll = 0;
                        ui.editing = None;
                        ui.search_active = false;
                        ui.message = None;
                    }
                });
                window::invalidate(hwnd);
            }
        }
        return;
    }

    // ---- 右侧：点当前分类里的某一行 ----
    let scroll = UI.with(|cell| cell.borrow().as_ref().map(|ui| ui.scroll).unwrap_or(0));
    let local_y = y - (window::settings_padding_top() + window::settings_title_height()) + scroll;
    let index = local_y / window::settings_row_height();
    if index < 0 {
        return;
    }
    let query = UI.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|ui| ui.search_query.clone())
            .unwrap_or_default()
    });
    let secs = sections_with(&query);
    let section = UI
        .with(|cell| cell.borrow().as_ref().map(|ui| ui.section).unwrap_or(0))
        .min(secs.len().saturating_sub(1));
    let Some(row) = secs
        .get(section)
        .and_then(|s| s.rows.get(index as usize))
        .copied()
    else {
        return;
    };
    let target = match row {
        // 搜索框：点一下进入输入焦点（不是改键，字符走 WM_CHAR）。
        Row::Search => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.search_active = true;
                    ui.editing = None;
                    ui.message = None;
                }
            });
            window::invalidate(hwnd);
            return;
        }
        Row::Item(action) => Edit::Action(action),
        Row::ImageZoom => Edit::ImageZoom,
        Row::VideoSeekStep => Edit::VideoSeek,
        Row::VolumeStep => Edit::VolumeStep,
        // 预渲染是"点一下换一档"，不是等待按键，所以不走 `editing` 那条路。
        Row::Prewarm => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.prewarm = ui.prewarm.cycle();
                    ui.editing = None;
                    ui.message = Some(format!("预渲染：{}", ui.prewarm.label()));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 格式后端：点一下在内置 / 保真之间换档，不走 `editing`。
        Row::Backend(key, label) => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    let next = ui
                        .backend_prefs
                        .get(key)
                        .copied()
                        .unwrap_or_default()
                        .cycle();
                    ui.backend_prefs.insert(key.to_string(), next);
                    ui.editing = None;
                    ui.message = Some(format!("{label}：{}", next.label()));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 未知格式：点一下在"不支持 / 系统处理器"之间切换。
        Row::ShellUnsupported => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.shell_for_unsupported = !ui.shell_for_unsupported;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "其他格式：{}",
                        if ui.shell_for_unsupported {
                            "系统处理器"
                        } else {
                            "不支持"
                        }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 自动检查更新：点一下开/关。
        Row::UpdateCheck => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.update_check = !ui.update_check;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "自动检查更新：{}",
                        if ui.update_check { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 窗口置顶：点一下开/关。
        Row::Topmost => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.topmost = !ui.topmost;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "窗口置顶：{}",
                        if ui.topmost { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 启用全局热键：点一下开/关。
        Row::HotkeyEnabled => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.hotkey_enabled = !ui.hotkey_enabled;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "全局热键：{}",
                        if ui.hotkey_enabled { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 内容缩放：点一下换一档（自动 / 100 / 125 / 150 / 200）。
        Row::ContentScale => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.content_scale = cycle_content_scale(ui.content_scale);
                    ui.editing = None;
                    ui.message = Some(format!(
                        "内容缩放：{}",
                        content_scale_label(ui.content_scale)
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 自动重载：点一下开/关。
        Row::AutoReload => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.auto_reload = !ui.auto_reload;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "自动重载：{}",
                        if ui.auto_reload { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 顶栏自动隐藏：点一下开/关（下一次打开预览生效）。
        Row::AutoHideChrome => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.auto_hide_chrome = !ui.auto_hide_chrome;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "顶栏自动隐藏：{}",
                        if ui.auto_hide_chrome { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 图片缩放动画：点一下开/关（下一次滚动就生效）。
        Row::ZoomAnimation => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.zoom_animation = !ui.zoom_animation;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "图片缩放动画：{}",
                        if ui.zoom_animation { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 隐藏系统托盘：点一下开/关（重启后生效）。
        Row::HideTray => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.hide_tray = !ui.hide_tray;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "隐藏系统托盘：{}（重启后生效；恢复改 config.json 的 hide_tray=false）",
                        if ui.hide_tray { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 开机自启：点一下开/关，保存时立即增删 HKCU Run 项。
        Row::AutoStart => {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.auto_start = !ui.auto_start;
                    ui.editing = None;
                    ui.message = Some(format!(
                        "开机自启：{}",
                        if ui.auto_start { "开" } else { "关" }
                    ));
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 插件：点一下切换启用/禁用（写 plugins.disabled.txt，重启后生效）。
        Row::Plugin(i) => {
            let host = qlr_core::plugins::host();
            let dir = host.dir().to_path_buf();
            if let Some(p) = host.plugins().get(i) {
                let fname = p
                    .file()
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let cur = qlr_core::plugins::load_disabled(&dir)
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(&fname));
                let res = qlr_core::plugins::set_plugin_disabled(&dir, &fname, !cur);
                let next = if cur { "已启用" } else { "已禁用" };
                UI.with(|cell| {
                    if let Some(ui) = cell.borrow_mut().as_mut() {
                        ui.editing = None;
                        ui.message = Some(match res {
                            Ok(()) => format!("插件「{fname}」：{next}（重启后生效）"),
                            Err(e) => format!("写入插件禁用清单失败：{e}"),
                        });
                    }
                });
            }
            window::invalidate(hwnd);
            return;
        }
        // 打开插件目录：用资源管理器打开 `plugins\`。
        Row::OpenPluginDir => {
            let dir = qlr_core::plugins::host()
                .dir()
                .to_string_lossy()
                .into_owned();
            let ok = qlr_platform::net::open_url(&dir);
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.editing = None;
                    ui.message = Some(if ok {
                        format!("已打开插件目录：{dir}")
                    } else {
                        format!("打不开插件目录：{dir}")
                    });
                }
            });
            window::invalidate(hwnd);
            return;
        }
        // 扩展名说明行（跟在每个后端名下面）：纯展示，点了什么都不做。
        Row::BackendExt(_) => return,
        Row::Note(_) => return,
    };
    UI.with(|cell| {
        if let Some(ui) = cell.borrow_mut().as_mut() {
            ui.editing = Some(target);
            ui.message = None;
            // 进编辑就把当前值填进缓冲，否则"改一位数"还得先退格清空。
            match target {
                Edit::ImageZoom => ui.zoom_buffer = ui.image_zoom.to_string(),
                Edit::VideoSeek => ui.zoom_buffer = ui.video_seek_step.to_string(),
                Edit::VolumeStep => ui.zoom_buffer = ui.volume_step.to_string(),
                _ => {}
            }
        }
    });
    window::invalidate(hwnd);
}

fn on_key(hwnd: HWND, vk: u16) {
    let mut wants_save = false;
    let mut wants_close = false;
    UI.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(ui) = guard.as_mut() else {
            return;
        };
        // 格式后端搜索框输入态：Esc/Enter 退出，Backspace 退格；其它可打印字符走 WM_CHAR。
        if ui.search_active {
            match vk {
                VK_ESCAPE | VK_RETURN => {
                    ui.search_active = false;
                    ui.message = None;
                }
                VK_BACK => {
                    ui.search_query.pop();
                    ui.scroll = 0;
                }
                _ => {}
            }
            return;
        }
        let Some(target) = ui.editing else {
            match vk {
                VK_RETURN => wants_save = true,
                VK_ESCAPE => wants_close = true,
                _ => {}
            }
            return;
        };
        // 数字输入（图片缩放 / 视频步长 / 音量步长），跟"按新键"不是一回事，单独一条路径。
        if matches!(target, Edit::ImageZoom | Edit::VideoSeek | Edit::VolumeStep) {
            match vk {
                VK_ESCAPE => {
                    ui.editing = None;
                    ui.zoom_buffer.clear();
                    ui.message = None;
                }
                VK_RETURN => confirm_numeric(ui, target),
                VK_BACK => {
                    ui.zoom_buffer.pop();
                }
                // 主键区与数字小键盘：两边都收，用户按哪边都行。
                0x30..=0x39 | 0x60..=0x69 => {
                    let digit = if vk >= 0x60 { vk - 0x60 } else { vk - 0x30 };
                    if ui.zoom_buffer.len() < 3 {
                        ui.zoom_buffer.push(char::from(b'0' + digit as u8));
                    }
                }
                _ => {}
            }
            return;
        }
        match vk {
            // 改键过程中 Esc = 放弃这一行（不是关窗口）。
            VK_ESCAPE => {
                ui.editing = None;
                ui.message = None;
            }
            VK_RETURN => {
                ui.editing = None;
            }
            // 1.1.0：Delete = 禁用这条快捷键（Backspace 仍恢复默认）。
            VK_DELETE => {
                if let Edit::Action(_) = target {
                    apply_binding(ui, target, DISABLED);
                    ui.message = Some("已禁用该快捷键（Backspace 恢复默认）".to_string());
                } else {
                    ui.message = Some("该行不支持禁用".to_string());
                }
                ui.editing = None;
            }
            VK_BACK => {
                let default = match target {
                    Edit::Action(action) => action.default_binding().to_string(),
                    // 走不到：数字输入有自己的一条路径（见上面 `matches!(target, ...)`）。
                    Edit::ImageZoom | Edit::VideoSeek | Edit::VolumeStep => return,
                };
                apply_binding(ui, target, &default);
                ui.editing = None;
                ui.message = Some(format!("已恢复默认：{default}"));
            }
            _ => {
                if is_modifier(vk) {
                    ui.message = Some("请按主键（修饰键可以先按住）".to_string());
                    return;
                }
                let (ctrl, alt, shift) = window::modifier_state();
                let binding = Binding {
                    vk,
                    ctrl,
                    alt,
                    shift,
                };
                if let Some(other) = conflict_of(ui, target, binding) {
                    ui.message = Some(format!("这个组合已给「{other}」了"));
                    return;
                }
                apply_binding(ui, target, &binding.text());
                ui.editing = None;
                ui.message = None;
            }
        }
    });

    if wants_save {
        save_and_close(hwnd);
        return;
    }
    if wants_close {
        // Esc = 放弃全部改动（所以不写文件，直接销毁窗口）。
        log_info!(SCOPE, "设置已取消（未保存）");
        window::destroy(hwnd);
        return;
    }
    window::invalidate(hwnd);
}

/// 搜索框的字符输入：只收可打印字符（含中文，靠 IME 走 WM_CHAR），控制字符忽略。
fn on_char(hwnd: HWND, ch: u32) {
    let Some(c) = char::from_u32(ch) else {
        return;
    };
    if c.is_control() {
        return;
    }
    UI.with(|cell| {
        if let Some(ui) = cell.borrow_mut().as_mut() {
            if ui.search_active && ui.search_query.chars().count() < 60 {
                ui.search_query.push(c);
                ui.scroll = 0;
            }
        }
    });
    window::invalidate(hwnd);
}

/// 确认数字输入：解析失败就提示范围；越界夹到合法区间。
///
/// 图片缩放 [10,400]%；视频步长 [1,60] 秒；音量步长 [1,100]%。
fn confirm_numeric(ui: &mut Ui, target: Edit) {
    match ui.zoom_buffer.trim().parse::<u32>() {
        Ok(value) => match target {
            Edit::ImageZoom => {
                let c = value.clamp(10, 400);
                ui.image_zoom = c;
                ui.message = Some(if c == value {
                    format!("图片初始缩放 = {c}%")
                } else {
                    format!("{value}% 超出范围，已改成 {c}%")
                });
            }
            Edit::VideoSeek => {
                let c = value.clamp(1, 60);
                ui.video_seek_step = c;
                ui.message = Some(if c == value {
                    format!("视频快进步长 = {c} 秒")
                } else {
                    format!("{value} 秒超出范围，已改成 {c} 秒")
                });
            }
            Edit::VolumeStep => {
                let c = value.clamp(1, 100);
                ui.volume_step = c;
                ui.message = Some(if c == value {
                    format!("音量步长 = {c}%")
                } else {
                    format!("{value}% 超出范围，已改成 {c}%")
                });
            }
            _ => {}
        },
        Err(_) => {
            ui.message = Some(match target {
                Edit::VideoSeek => "请输入 1–60 之间的秒数".to_string(),
                Edit::VolumeStep => "请输入 1–100 之间的数字".to_string(),
                _ => "请输入 10–400 之间的数字".to_string(),
            });
        }
    }
    ui.zoom_buffer.clear();
    ui.editing = None;
    log_info!(SCOPE, "{} 已更新", describe(target));
}

fn apply_binding(ui: &mut Ui, target: Edit, text: &str) {
    match target {
        Edit::Action(action) => ui.draft.set(action, text.to_string()),
        Edit::ImageZoom | Edit::VideoSeek | Edit::VolumeStep => {}
    }
    log_info!(SCOPE, "改键 {} = {text}", describe(target));
}

fn conflict_of(ui: &Ui, target: Edit, binding: Binding) -> Option<&'static str> {
    for action in Action::ALL {
        if target == Edit::Action(action) {
            continue;
        }
        if ui.draft.binding(action) == binding {
            return Some(action.label());
        }
    }
    None
}

fn describe(target: Edit) -> &'static str {
    match target {
        Edit::Action(action) => action.label(),
        Edit::ImageZoom => "图片初始缩放",
        Edit::VideoSeek => "视频快进步长",
        Edit::VolumeStep => "音量步长",
    }
}

fn is_modifier(vk: u16) -> bool {
    // Shift/Ctrl/Alt/Win 与它们的左右变体。
    (0x10..=0x12).contains(&vk) || (0x5B..=0x5C).contains(&vk) || (0xA0..=0xA5).contains(&vk)
}

fn save_and_close(hwnd: HWND) {
    let saved = UI.with(|cell| {
        let mut guard = cell.borrow_mut();
        let ui = guard.as_mut()?;
        Some((
            ui.path.clone(),
            ui.draft.clone(),
            ui.host,
            ui.hwnd,
            ui.image_zoom,
            ui.video_seek_step,
            ui.volume_step,
            ui.prewarm,
            ui.backend_prefs.clone(),
            ui.shell_for_unsupported,
            ui.update_check,
            ui.topmost,
            ui.hotkey_enabled,
            ui.content_scale,
            ui.auto_reload,
            ui.auto_hide_chrome,
            ui.zoom_animation,
            ui.hide_tray,
            ui.auto_start,
        ))
    });
    let Some((
        path,
        hotkeys,
        host,
        own,
        image_zoom,
        video_seek_step,
        volume_step,
        prewarm,
        backend_prefs,
        shell_for_unsupported,
        update_check,
        topmost,
        hotkey_enabled,
        content_scale,
        auto_reload,
        auto_hide_chrome,
        zoom_animation,
        hide_tray,
        auto_start,
    )) = saved
    else {
        return;
    };
    // 重新读一次再写：这期间用户可能手改过配置文件，整份覆盖会吃掉别的字段。
    let (mut config, _) = Config::load(&path);
    config.hotkeys = hotkeys;
    config.image_zoom_percent = image_zoom;
    config.video_seek_step_sec = video_seek_step;
    config.volume_step_percent = volume_step;
    config.prewarm = prewarm;
    config.backend_prefs = backend_prefs;
    config.shell_for_unsupported = shell_for_unsupported;
    config.update_check = update_check;
    config.topmost = topmost;
    config.hotkey_enabled = hotkey_enabled;
    config.content_scale_percent = content_scale;
    config.auto_reload = auto_reload;
    config.auto_hide_chrome = auto_hide_chrome;
    config.zoom_animation = zoom_animation;
    config.hide_tray = hide_tray;
    config.auto_start = auto_start;
    match config.save(&path) {
        Ok(()) => {
            // 同步开机自启注册表项（打开设置原样保存也会校正一次 exe 路径）。
            let auto_ok = qlr_platform::autostart::set_auto_start(auto_start);
            if !auto_ok && auto_start {
                log_warn!(SCOPE, "开机自启：写注册表 Run 项失败");
            }
            log_info!(
                SCOPE,
                "设置已保存 → {} ({})",
                path.display(),
                config.hotkeys.summary()
            );
            // 宿主会重读配置并热更新钩子绑定。
            window::post(host, ipc::WM_QLR_SETTINGS_SAVED);
            window::destroy(own);
        }
        Err(e) => {
            log_warn!(SCOPE, "设置保存失败：{e}");
            UI.with(|cell| {
                if let Some(ui) = cell.borrow_mut().as_mut() {
                    ui.message = Some(format!("保存失败：{e}"));
                }
            });
            window::invalidate(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_cover_every_action_exactly_once() {
        let secs = sections();
        for action in Action::ALL {
            let count = secs
                .iter()
                .flat_map(|s| s.rows.iter())
                .filter(|row| matches!(row, Row::Item(a) if *a == action))
                .count();
            assert_eq!(count, 1, "动作 {:?} 应该正好出现一次", action);
        }
    }

    #[test]
    fn sections_have_a_row_for_each_backend_kind() {
        let secs = sections();
        for &(key, _) in BACKEND_KINDS {
            let seen = secs
                .iter()
                .flat_map(|s| s.rows.iter())
                .filter(|row| matches!(row, Row::Backend(k, _) if *k == key))
                .count();
            assert_eq!(seen, 1, "后端类别 {key} 应恰好出现一次");
        }
        assert!(
            secs.iter()
                .flat_map(|s| s.rows.iter())
                .any(|row| matches!(row, Row::ShellUnsupported))
        );
    }

    #[test]
    fn content_scale_cycles_through_presets_and_labels() {
        assert_eq!(content_scale_label(0), "自动");
        assert_eq!(content_scale_label(150), "150%");
        // 从第一档出发走完整一圈回到第一档。
        let mut v = CONTENT_SCALE_PRESETS[0];
        for _ in 0..CONTENT_SCALE_PRESETS.len() {
            v = cycle_content_scale(v);
        }
        assert_eq!(v, CONTENT_SCALE_PRESETS[0]);
        // 未知值（如旧配置里的 133）回落第一档。
        assert_eq!(cycle_content_scale(133), CONTENT_SCALE_PRESETS[0]);
    }

    #[test]
    fn modifier_keys_are_recognised() {
        assert!(is_modifier(0x10)); // Shift
        assert!(is_modifier(0x11)); // Ctrl
        assert!(is_modifier(0xA2)); // 左 Ctrl
        assert!(!is_modifier(0x20)); // 空格
        assert!(!is_modifier(0x0D)); // 回车
    }

    #[test]
    fn sidebar_and_content_hit_math() {
        // 左栏：第 1 个条目（含留白 + 一个条目高 + 半个条目高）应命中下标 1。
        let top = window::settings_sidebar_padding_top();
        let ih = window::settings_sidebar_item_height();
        let y = top + ih + ih / 2;
        assert_eq!((y - top) / ih, 1);
        // 右侧内容区：第一行在 padding_top + title_height 处。
        let ctop = window::settings_padding_top() + window::settings_title_height();
        let rh = window::settings_row_height();
        let y2 = ctop + rh + 3;
        assert_eq!((y2 - ctop) / rh, 1);
    }

    #[test]
    fn backend_section_has_search_and_filters() {
        // 未过滤：搜索框在最前，后端行数 = BACKEND_KINDS 全部。
        let all = sections_with("");
        let backend = all
            .iter()
            .find(|s| s.title == "格式后端")
            .expect("应有格式后端分类");
        assert!(matches!(backend.rows.first(), Some(Row::Search)));
        let n_all = backend
            .rows
            .iter()
            .filter(|r| matches!(r, Row::Backend(..)))
            .count();
        assert_eq!(n_all, BACKEND_KINDS.len());
        // 过滤 "pdf"：只剩 PDF 一行。
        let filtered = sections_with("pdf");
        let backend = filtered.iter().find(|s| s.title == "格式后端").unwrap();
        let n_pdf = backend
            .rows
            .iter()
            .filter(|r| matches!(r, Row::Backend(..)))
            .count();
        assert_eq!(n_pdf, 1);
        // 按扩展名也能搜到对应类型（输入 "png" 应命中 image）。
        let by_ext = sections_with("png");
        let backend = by_ext.iter().find(|s| s.title == "格式后端").unwrap();
        assert!(
            backend
                .rows
                .iter()
                .any(|r| matches!(r, Row::Backend(k, _) if *k == "image")),
            "按扩展名 png 应筛出图片行"
        );
        // 过滤不存在的东西：仍保留搜索框，后端行 0，并有提示。
        let none = sections_with("zzz-not-a-kind");
        let backend = none.iter().find(|s| s.title == "格式后端").unwrap();
        assert!(matches!(backend.rows.first(), Some(Row::Search)));
        assert_eq!(
            backend
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Backend(..)))
                .count(),
            0
        );
    }

    #[test]
    fn sections_group_into_five_pages() {
        let titles: Vec<&str> = sections().iter().map(|s| s.title).collect();
        assert_eq!(
            titles,
            vec!["快捷键", "高级", "格式后端", "插件", "更新与启动"]
        );
    }
}
