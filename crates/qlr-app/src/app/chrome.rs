//! 顶栏 / 目录 / 滚动条 / 提示气泡的绘制与命中，以及 `repaint` 这条总绘制通道。
//!
//! 像素一律走 `qlr_platform::window` 的原语，这里只决定"画在哪、画什么"。

use super::*;

/// 顶栏自动隐藏是否开启（2026-12-13）。
pub(crate) fn chrome_auto_hide() -> bool {
    with_state(|s| s.config.auto_hide_chrome).unwrap_or(false)
}

/// 当前顶栏是否收起（自动隐藏开启 + 光标不在顶部）。
pub(crate) fn chrome_compact() -> bool {
    chrome_auto_hide() && !with_state(|s| s.chrome_hover).unwrap_or(true)
}

/// 顶栏是否走"浮层"模式：自动隐藏开启时顶栏画在内容之上，窗口大小不变、其它边不动。
pub(crate) fn chrome_overlay() -> bool {
    chrome_auto_hide()
}

/// 顶栏以下的内容区：自动隐藏时顶栏是浮层，不占位 → 内容区 = 整个客户区。
///
/// 1.15.9 的 auto-hide 只把开窗尺寸和视频/缩放这几条路改成了"不扣顶栏"，
/// 布局入口仍走 `chrome_rects().content`（恒扣 `chrome_height()`）→ 顶栏收起时
/// 顶部空出一条白带（用户反馈的「顶栏白边」）。
pub(crate) fn content_rect(client: RECT) -> RECT {
    if chrome_auto_hide() {
        client
    } else {
        window::chrome_rects(client).content
    }
}

/// 排版要扣掉的顶部高度：自动隐藏时是 0（顶栏浮在内容上）。
pub(crate) fn chrome_inset() -> i32 {
    if chrome_auto_hide() {
        0
    } else {
        window::chrome_height()
    }
}

/// 自动隐藏轮询：光标进/出窗口顶部时切换顶栏显隐并重画一次。
///
/// 只对「窗口可见 + 开了自动隐藏」生效；其它情况直接返回，不产生任何重绘。
pub(crate) fn on_chrome_hover_tick(hwnd: HWND) {
    let (visible, auto, hover) =
        with_state(|s| (s.visible, s.config.auto_hide_chrome, s.chrome_hover))
            .unwrap_or((false, false, true));
    if !visible || !auto {
        return;
    }
    // 双阈值做滞回，避免光标卡在边界时「显示→收起→显示」每 100ms 闪。
    // 顶栏是**浮层**：窗口大小/位置完全不动，只切换"画不画顶栏"，所以没有几何反馈。
    let band = if hover {
        window::chrome_height() + dpi::px(12)
    } else {
        dpi::px(12)
    };
    let top = window::cursor_in_client_top(hwnd, band);
    if top != hover {
        with_state(|s| s.chrome_hover = top);
        log_debug!(SCOPE, "顶栏自动隐藏：{}", if top { "显示" } else { "收起" });
        // 不能在 timer 上下文直接 repaint：绘制通道内部用 BeginPaint，
        // 没有合法失效区时它返回的 HDC 裁剪区为空，BitBlt 整块被丢弃，顶栏上不了屏
        // （只有浮出那次会中招，初始显示走真 WM_PAINT 有失效区所以正常）。
        // 改为让系统发 WM_PAINT，在真正的 WM_PAINT 里绘制。
        window::invalidate(hwnd);
    }
}

/// 文本重画时一行显示文字的所有权：来自折行缓存（`Arc<Vec<String>>` 里的一行，共享、零拷贝）
/// 或需要尾部补省略号时的临时拥有串。1.15.x 优化：用共享代替逐行 `String::clone`。
enum RowText {
    /// 折行缓存里的第 `usize` 行（`Arc` 只涨引用计数，不复制文字）。
    Shared(Arc<Vec<String>>, usize),
    /// 需要改写（补 `…`）时单独拥有的串。
    Owned(String),
}

impl RowText {
    fn as_str(&self) -> &str {
        match self {
            RowText::Shared(rows, idx) => rows[*idx].as_str(),
            RowText::Owned(s) => s.as_str(),
        }
    }
}

/// 渲染层的语义样式 → 平台层的像素样式。
///
/// 两边故意各有一份枚举：渲染层不依赖 windows，平台层不依赖渲染实现。
/// 中间这条转换是唯一耦合点，加新样式时**两边都要改**，编译器会提醒（match 是穷尽的）。
pub(crate) fn to_text_style(style: qlr_render::LineStyle) -> window::TextStyle {
    match style {
        qlr_render::LineStyle::Normal => window::TextStyle::Normal,
        qlr_render::LineStyle::Heading1 => window::TextStyle::Heading1,
        qlr_render::LineStyle::Heading2 => window::TextStyle::Heading2,
        qlr_render::LineStyle::Heading3 => window::TextStyle::Heading3,
        qlr_render::LineStyle::Code => window::TextStyle::Code,
        qlr_render::LineStyle::Quote => window::TextStyle::Quote,
        qlr_render::LineStyle::List => window::TextStyle::List,
        qlr_render::LineStyle::Rule => window::TextStyle::Rule,
        qlr_render::LineStyle::Table => window::TextStyle::Table,
    }
}

/// Markdown 块级底色（1.0.8）：代码块 / 引用块给一条浅灰底，视觉上和正文分开。
///
/// `COLORREF` 是 `0x00BBGGRR`（CONVENTIONS #41）：`#F6F8FA` → `0x00FA_F8F6`。
pub(crate) fn line_bg(style: qlr_render::LineStyle) -> Option<u32> {
    match style {
        qlr_render::LineStyle::Code => Some(0x00FA_F8F6),
        qlr_render::LineStyle::Quote => Some(0x00F7_F7F7),
        _ => None,
    }
}

/// HTML 富文本一行（拥有所有权的中间表示，最后再借出成 `window::RRow`）。
struct OwnedRow {
    spans: Vec<(String, window::Vis)>,
    align: u8,
    indent: i32,
    bg: Option<u32>,
    border: Option<(u32, i32)>,
    border_top: bool,
    border_bottom: bool,
    is_first: bool,
    is_last: bool,
}

fn rgb_to_colorref(rgb: u32) -> u32 {
    ((rgb & 0x0000_00FF) << 16) | (rgb & 0x0000_FF00) | ((rgb >> 16) & 0x0000_00FF)
}

/// 把一段内联样式叠到基础视觉参数上（HTML 行内样式 → 像素）。
fn apply_inline(mut v: window::Vis, s: &qlr_render::InlineStyle) -> window::Vis {
    if let Some(fg) = s.fg {
        v.color = rgb_to_colorref(fg);
    }
    let pct = if s.font_pct == 0 {
        100u32
    } else {
        s.font_pct as u32
    };
    if pct != 100 {
        v.size_px = (((v.size_px as u32) * pct) / 100).max(6) as i32;
    }
    if s.bold {
        v.weight = 700;
    }
    if s.italic {
        v.italic = true;
    }
    if s.underline {
        v.underline = true;
    }
    v
}

/// 把一"逻辑行"的 run 按可用宽度贪心折成若干可视行（逐字符量宽，简单可靠）。
fn wrap_rich_line(
    runs: &[qlr_render::RichRun],
    line: &str,
    base: qlr_render::LineStyle,
    boxi: &qlr_render::LineBox,
    width: u32,
    m: Option<&window::Measurer>,
    cap: usize,
) -> Vec<OwnedRow> {
    let base_vis = to_text_style(base).vis_base();
    let mk = |spans: Vec<(String, window::Vis)>, first: bool, last: bool| OwnedRow {
        spans,
        align: boxi.align,
        indent: boxi.indent,
        bg: boxi.bg,
        border: boxi.border,
        border_top: false,
        border_bottom: false,
        is_first: first,
        is_last: last,
    };
    // 展开成 (字符, 视觉参数) 流：有 runs 用 runs（带内联样式）；无 runs（表格行等）用
    // 纯文本 + 基础样式，保证这些行不会在富文本通道里"凭空消失"。
    let mut stream: Vec<(char, window::Vis)> = Vec::new();
    if runs.is_empty() {
        for ch in line.chars() {
            stream.push((ch, base_vis));
        }
    } else {
        for run in runs {
            let vis = apply_inline(base_vis, &run.style);
            for ch in run.text.chars() {
                stream.push((ch, vis));
            }
        }
    }
    if stream.is_empty() || cap == 0 {
        return vec![mk(Vec::new(), true, true)];
    }
    let avail = width.saturating_sub(boxi.indent.max(0) as u32).max(1);
    let mut out: Vec<OwnedRow> = Vec::new();
    let mut cur: Vec<(String, window::Vis)> = Vec::new();
    let mut cur_w = 0u32;
    'outer: for (ch, vis) in stream {
        let cw = m.map(|mm| mm.width_vis(vis, &ch.to_string())).unwrap_or(8);
        if cur_w + cw > avail && !cur.is_empty() {
            out.push(mk(std::mem::take(&mut cur), false, false));
            cur_w = 0;
            if ch == ' ' {
                continue;
            }
            if out.len() >= cap {
                break 'outer;
            }
        }
        match cur.last_mut() {
            Some(last) if last.1 == vis => last.0.push(ch),
            _ => cur.push((ch.to_string(), vis)),
        }
        cur_w += cw;
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(mk(cur, false, false));
    }
    let n = out.len();
    for (k, r) in out.iter_mut().enumerate() {
        r.is_first = k == 0;
        r.is_last = k + 1 == n;
    }
    out
}

/// HTML 富文本绘制：识别 `t.runs`/`t.boxes`，做逐段样式 + 盒模型近似渲染。
fn paint_rich_html(
    hwnd: HWND,
    chrome: &window::Chrome<'_>,
    layout: &Frame,
    t: &qlr_render::TextDoc,
) {
    let Some(runs_all) = &t.runs else {
        return;
    };
    let rows_cap = visible_rows(hwnd).max(1);
    let scroll = with_state(|s| s.scroll).unwrap_or(0).min(t.lines.len());
    let rc = layout.content;
    let width = ((rc.right - rc.left) - 48).max(1) as u32;
    let measurer = window::Measurer::new(hwnd);
    let mut owned: Vec<OwnedRow> = Vec::new();
    let mut consumed = 0usize;
    for i in scroll..t.lines.len() {
        if owned.len() >= rows_cap {
            break;
        }
        let base = t
            .styles
            .as_ref()
            .and_then(|a| a.get(i).copied())
            .unwrap_or_default();
        let boxi = t
            .boxes
            .as_ref()
            .and_then(|b| b.get(i).cloned())
            .unwrap_or_default();
        let runs_i: &[qlr_render::RichRun] = runs_all.get(i).map(|v| v.as_slice()).unwrap_or(&[]);
        let rows = wrap_rich_line(
            runs_i,
            &t.lines[i],
            base,
            &boxi,
            width,
            measurer.as_ref(),
            rows_cap - owned.len(),
        );
        consumed += 1;
        for mut r in rows {
            r.border_top = boxi.border_top && r.is_first;
            r.border_bottom = boxi.border_bottom && r.is_last;
            // block 的颜色是 0x00RRGGBB，绘制层要 COLORREF(0x00BBGGRR)，这里换一次。
            r.bg = boxi.bg.map(rgb_to_colorref);
            r.border = boxi.border.map(|(c, w)| (rgb_to_colorref(c), w));
            owned.push(r);
            if owned.len() >= rows_cap {
                break;
            }
        }
    }
    with_state(|s| s.wrapped_consumed = consumed);
    let span_rows: Vec<Vec<window::RSpan>> = owned
        .iter()
        .map(|r| {
            r.spans
                .iter()
                .map(|(txt, vis)| window::RSpan {
                    text: txt.as_str(),
                    vis: *vis,
                })
                .collect()
        })
        .collect();
    let rrows: Vec<window::RRow> = owned
        .iter()
        .zip(span_rows.iter())
        .map(|(r, sp)| window::RRow {
            spans: sp.as_slice(),
            align: r.align,
            indent: r.indent,
            bg: r.bg,
            border: r.border,
            border_top: r.border_top,
            border_bottom: r.border_bottom,
        })
        .collect();
    let overlay = |hdc: HDC, content: RECT| paint_overlays_dc(hdc, layout, content);
    window::paint_rich(
        hwnd,
        Some(chrome),
        Some(layout.content),
        &rrows,
        Some(&overlay),
    );
}

// ---------------------------------------------------------------------------
// 顶栏 / 内容区布局（1.0.9：四种格式统一）
// ---------------------------------------------------------------------------

/// 顶栏标题：文件名（不带路径）。
pub(crate) fn file_title() -> String {
    with_state(|s| {
        s.last_path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
    })
    .flatten()
    .unwrap_or_else(|| "QLRust".to_string())
}

/// 顶栏一次性提示（1.7.4）：写进状态并起一个 1.2s 的定时器擦掉。
///
/// 用在"翻页到边界"这种"用户按了但内容不会再动"的场合——不给反馈的话，
/// 用户会以为按键没生效（PPT 以前就是按到底直接切到 PowerPoint 自己的黑屏结束页）。
pub(crate) fn show_toast(hwnd: HWND, text: impl Into<String>) {
    show_toast_ms(hwnd, text, 1200);
}

/// 带时长的提示：[`show_toast`] 的通用版本。
///
/// 翻页到边界那种"按了但内容不再动"的瞬时反馈 1.2 s 够；而"托盘图标没加上、
/// 程序还在后台跑"这种需要读两遍的信息给 5 s，否则用户只看到一闪。
pub(crate) fn show_toast_ms(hwnd: HWND, text: impl Into<String>, ms: u64) {
    let until = Instant::now() + std::time::Duration::from_millis(ms);
    with_state(|s| s.toast = Some((text.into(), until)));
    window::start_timer(hwnd, TIMER_TOAST, ms as u32);
    window::invalidate(hwnd);
}

/// 托盘注册失败后的第一次"可见提示"（1.8.3）。
///
/// 必须在**窗口已经显示出来之后**调用：toast 画在顶栏上，窗口没显示时写进去
/// 谁也看不见，而且定时器一过就被擦掉了。所以 `show_preview` 在每次成功
/// `show_at` 之后都问一次这里，标记被取走之后就不再打扰。
pub(crate) fn notify_tray_failure_once(hwnd: HWND) {
    if !TRAY_FAILURE_NOTICE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    log_warn!(
        SCOPE,
        "托盘图标没加上（见启动日志）：已在预览窗顶栏提示一次，退出用 qlrust.exe --quit"
    );
    show_toast_ms(
        hwnd,
        "托盘图标没加上：后台常驻，qlrust.exe --quit 可退出",
        5000,
    );
}

/// 当前还该显示的那条提示（过期的不返回）。
pub(crate) fn current_toast() -> Option<String> {
    with_state(|s| {
        s.toast
            .as_ref()
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(text, _)| text.clone())
    })
    .flatten()
}

/// 当前内容的滚动位置（0.0–1.0）。文本按行、PDF 按页；放得下就返回 `None`。
///
/// 注意锁的顺序：先取内容（`CONTENT`）、再取状态（`STATE`），**不要**在持有
/// `STATE` 的时候去碰 `CONTENT`——`repaint` 是在 `WM_PAINT` 里跑的，那条路径
/// 已经证明过会重入。
pub(crate) fn scroll_info() -> Option<window::ScrollInfo> {
    let content = get_content()?;
    let (page, pages, scroll, consumed) =
        with_state(|s| (s.page, s.pages, s.scroll, s.wrapped_consumed)).unwrap_or((0, None, 0, 1));
    // 表格（1.9.0）：`pages` 在表格上表达的是"一共几张工作表"，**不能**当滚动条用
    // ——用户滚一格就换了一张表，只会以为数据错了。二维滚动的滚动条留给 P1.1。
    if matches!(&*content, Canvas::Sheet(_)) {
        return None;
    }
    // 连续纵向滚动（docx/pptx，1.15.0）：滚动条按**像素比例**走，而不是按页。
    // 壳层每帧把 flow_total/flow_view/flow_y 回写到 State，这里直接拿来用；
    // 首帧几何还没回写时退化为按页（>1 页才有条）。
    if matches!(&*content, Canvas::Document(_) | Canvas::Presentation(_)) {
        let (fy, ft, fv) =
            with_state(|s| (s.flow_y, s.flow_total, s.flow_view)).unwrap_or((0.0, 0.0, 0.0));
        if ft > 0.0 {
            return window::ScrollInfo::new(fy as f32, fv as f32, ft as f32);
        }
        if let Some(total) = pages
            && total > 1
        {
            return window::ScrollInfo::new(page as f32, 1.0, total as f32);
        }
        return None;
    }
    // PDF：滚动条只看**页数**，和"现在上屏的是占位文字还是真页面"无关。
    // 这一条必须放在 match 之前：`view_size()` 要靠它算出"内容区宽不宽"，
    // 而算渲染尺寸时上屏的往往还是那句"正在渲染…"——按占位文字算出来的
    // "没有滚动条"会让位图按全宽渲染，右边正好被滚动条压掉一条。
    if let Some(total) = pages {
        // 1.15.16（用户反馈"滚到最下面滚动条不对"）：未缩放的 PDF 走的是
        // **像素连续滚动**（见 `session.rs::is_flow_view`），位置在 `flow_y/flow_total/flow_view`
        // 里；这一支以前一律按页算，于是滚到 max_view 时滑块只到 total-1 页的比例
        // （8 页只剩 7/8 的高度），永远贴不到底。有 flow 数字就按像素，没有才退回按页。
        // 判断只看 flow 数字、不看 `Canvas`：首帧上屏的往往是占位文字，
        // 拿 `Canvas` 判断会让第一帧按页算、后面按像素算，滑块会跳一下。
        // 未缩放的 PDF 才有 flow 数字（缩放后走整页位图），缩放预览开始时旧数字已清。
        // 缩放中（`zoom_preview` 或倍率 ≠ 1）走整页位图，滚动条必须回到按页。
        let (fy, ft, fv, fit_zoom) = with_state(|s| {
            (
                s.flow_y,
                s.flow_total,
                s.flow_view,
                (s.zoom - 1.0).abs() < 0.01 && !s.zoom_preview,
            )
        })
        .unwrap_or((0.0, 0.0, 0.0, false));
        if fit_zoom && ft > 0.0 && fv > 0.0 && fv < ft {
            return window::ScrollInfo::new(fy as f32, fv as f32, ft as f32);
        }
        return window::ScrollInfo::new(page as f32, 1.0, total as f32);
    }
    match &*content {
        Canvas::Text(doc) => {
            let total = doc.lines.len() as f32;
            window::ScrollInfo::new(scroll as f32, consumed.max(1) as f32, total)
        }
        Canvas::Bitmap(_) => {
            let total = pages? as f32;
            window::ScrollInfo::new(page as f32, 1.0, total)
        }
        // 表格（1.9.0）：这里是**二维**滚动（x/y 都是像素偏移），右侧那条竖条
        // 表达不了"横向还剩多少"，硬塞进来只会误导；滚动条留给 `paint_sheet`
        // 自己按内容范围画（P1.1）。所以这里返回 `None`，内容区不为此让宽。
        Canvas::Sheet(_) => None,
        // 文档（1.10.0）：页数已在上面 `pages` 分支处理；走到这里说明页数还没补上，
        // 这一瞬不画滚动条（内容区先按全宽）。
        Canvas::Document(_) => None,
        // 幻灯片（1.11.0）：同文档，页数已在上面 `pages` 分支处理；走到这里说明页数还没补上，
        // 这一瞬不画滚动条。
        Canvas::Presentation(_) => None,
    }
}

/// 内容区布局。绘制与命中测试都从这里取，保证"看到的位置"和"点到的位置"一致。
///
/// 1.8.3 起它就是 `layout::Layout`：几何只在 `layout.rs` 里算一次，这里只负责
/// **把状态翻译成输入**（有没有目录、这一帧画不画滚动条），不再自己切矩形。
pub(crate) type Frame = layout::Layout;

/// #1：PDF 连续纵向滚动的绘制。算出可见页范围、把当前帧与页缓存里可见页的位图收集起来
/// 交给 `window::paint_pdf_flow` 逐页贴；缓存里没有的可见页投给预渲染线程异步补。
fn paint_pdf_flow_view(
    hwnd: HWND,
    chrome: &window::Chrome<'_>,
    layout: &Frame,
    b: &qlr_render::Bitmap,
    path: &std::path::Path,
    n: usize,
) {
    let content = layout.content;
    let page_w = b.width.max(1);
    let page_h = b.height.max(1);
    let vy0 = with_state(|s| s.flow_y).unwrap_or(0.0) as i32;
    let f = window::pdf_flow(page_w, page_h, n, content, vy0);
    let vy = vy0.clamp(0, (f.total_h - f.view_h).max(0));
    let rendered_page = with_state(|s| s.pdf_page).unwrap_or(0);
    with_state(|s| {
        s.flow_total = f.total_h as f64;
        s.flow_view = f.view_h as f64;
        s.flow_y = vy as f64;
        // 页码取"可见面积最大"的那页（1.15.16）：`top_page` 在滚到底时会停在上一页。
        s.page = f.main_page;
    });
    // 可见页里已渲染好的位图：当前屏幕这张 b 直接用，其余从页缓存取，缺的异步补。
    let mut cached: Vec<(usize, Arc<Canvas>)> = Vec::new();
    for p in f.first_page..=f.last_page {
        if p == rendered_page {
            continue;
        }
        let key = crate::pagecache::PageKey::new(
            path,
            p,
            page_w,
            page_h,
            super::render::file_stamp(path),
        );
        match crate::pagecache::get(&key) {
            Some(c) if matches!(c.as_ref(), Canvas::Bitmap(_)) => cached.push((p, c)),
            _ => super::render::request_flow_page(path, p, page_w, page_h),
        }
    }
    let mut refs: Vec<(usize, u32, u32, &[u8])> = Vec::new();
    if (f.first_page..=f.last_page).contains(&rendered_page) {
        refs.push((rendered_page, b.width, b.height, &b.bgra));
    }
    for (p, c) in &cached {
        if let Canvas::Bitmap(bm) = c.as_ref() {
            refs.push((*p, bm.width, bm.height, &bm.bgra));
        }
    }
    let overlay = |hdc: HDC, c: RECT| paint_overlays_dc(hdc, layout, c);
    window::paint_pdf_flow(
        hwnd,
        Some(chrome),
        content,
        page_w,
        page_h,
        n,
        &refs,
        vy,
        Some(&overlay),
    );
    log_debug!(
        SCOPE,
        "PAINT pdf-flow view_y={vy} pages={}..={} cur={rendered_page} content={}x{}",
        f.first_page + 1,
        f.last_page + 1,
        content.right - content.left,
        content.bottom - content.top
    );
}

pub(crate) fn frame(hwnd: HWND) -> Frame {
    let client = window::client_rect(hwnd);
    // 问滚动条信息要一块"顶栏以下"的区域（纯函数，代价可忽略）；几何本身交给
    // `layout::from_client` 统一算，这里不切矩形。自动隐藏时顶栏是浮层，内容区 = 客户区。
    let below = content_rect(client);
    // 目录、缩放、页数一次锁里取完（布局的输入必须是"同一瞬间"的状态）。
    let (has_toc, zoom, pages) =
        with_state(|s| (!s.toc.is_empty(), s.zoom, s.pages)).unwrap_or((false, 1.0, None));
    // 压缩包列表（1.7.3）：内容单位是"展平后的行"，和文本/PDF 的 `scroll_info()` 不是一套，
    // 所以这里单独问一次；命中测试和绘制都读同一个 `Frame`，两边才不会错位。
    let visible_bar = if has_archive_view() {
        archive_scroll_info(below).is_some()
    } else if is_sheet_view() {
        // 表格的滚动条按**像素**算（1.9.1）：竖直方向还能滚就要占一条宽度，
        // 否则滑块会压在真正的内容上。可见高度要扣掉底部标签栏（1.9.2）。
        let mut area = below;
        area.bottom -= window::sheet_tabs_height();
        sheet_scroll_info(area).is_some()
    } else {
        scroll_info().is_some()
    };
    layout::from_client(
        client,
        layout::Opts {
            kind: current_kind().unwrap_or(format::Kind::Unsupported),
            pages,
            zoom,
            toc: has_toc,
            bar: layout::Bar::from_visible(visible_bar),
            // 表格预览有底部工作表标签栏（1.9.2）：内容区要为它让出高度。
            tabs: is_sheet_view(),
        },
    )
}

/// 用系统默认程序打开当前文件（顶栏的「在其他应用打开」）。
pub(crate) fn open_external(hwnd: HWND) {
    // 1.15.16：文件夹预览里"打开谁"要看选中项 —— 选中文件就打开文件，没选中
    // （或选中的是目录）就打开资源管理器，而不是永远把文件夹本身丢给 shell
    // （那样会开一个新的预览窗/资源管理器，用户还得再点一次）。
    let (target, is_dir) = match crate::app::archive::open_external_target() {
        Some((path, is_dir)) => (path, is_dir),
        None => {
            let Some(path) = with_state(|s| s.last_path.clone()).flatten() else {
                return;
            };
            (path, false)
        }
    };
    let shown = target.to_string_lossy().to_string();
    let ok = if is_dir {
        window::open_folder_in_explorer(&shown)
    } else {
        window::open_external(&shown)
    };
    log_info!(SCOPE, "在其他应用打开：{shown} 目录={is_dir} ok={ok}");
    // 1.15.13：只认 `config.topmost` 这个唯一真源，不再拿「窗口此刻是否置顶」
    // 当用户意愿——两者脱节时（设置里关掉置顶但当前窗还顶着）会出现
    // “取消预览窗口置顶仍然存在”。视频始终置顶（见 show.rs 的强制置顶）。
    let wanted =
        with_state(|s| s.config.topmost || s.video.is_some() || s.mpv.is_some()).unwrap_or(false);
    if ok && wanted {
        // 外部程序（尤其是自带置顶窗的播放器/阅读器）启动后会抢到 Z 序顶层，
        // 本窗虽然还是 WS_EX_TOPMOST，却会被压在它下面——用户看到的就是
        // "用其他应用打开后，预览窗就不置顶了"。立即补一次，再用定时器补一次，
        // 防外部窗在 ShellExecute 返回之后才落地。关了置顶的用户不会被拉回来。
        window::set_topmost(hwnd, true);
        window::start_timer(hwnd, TIMER_RETOPMOST, RETOPMOST_DELAY_MS);
    }
}

/// 命中滚动条就开始拖动；命中区与绘制区同口径（表格用 `sheet_area`，扣掉底部标签栏）。
///
/// **必须在 `edges_at` 之前调用**：若先判边缘，贴在右沿的滑条中段会被当成"拖窗口/
/// 改大小"，表现就是用户说的"滚动条拖不动"。
///
/// 1.15.15 起轨道不再贴着右外沿：`window::scrollbar_rect` 给它让出
/// [`window::scrollbar_gutter`] 宽的车道，最外 6 px 只归拖边。于是滚动条优先
/// 不会再把"右侧拖宽"整条吃掉——两条路各占各的像素，不再互相抢。
///
/// 1.15.16 修：命中区必须由**内容区**（`below_chrome` / `sheet_area`）现算，
/// 不能拿 `layout.bar`（那已经是画出来的轨道矩形）再喂给 `scrollbar_hit_rect`——
/// 后者会再减一次 `w + gutter`，命中区整体左移 12 px，落到轨道左边的白区里，
/// 表现就是"鼠标放在灰条上拖不动，得往左挪一点才行"。
pub(crate) fn scrollbar_drag_at(hwnd: HWND, lparam: LPARAM) -> bool {
    let (x, y) = client_xy(lparam);
    let layout = frame(hwnd);
    // 命中区与绘制区同源：绘制用的也是这块 area（`paint_scrollbar_dc` 内部再切轨道）。
    let (area, shown) = if is_sheet_view() {
        (sheet_area(&layout), true)
    } else {
        (layout.below_chrome, layout.bar.is_some())
    };
    if !shown {
        return false;
    }
    let bar = window::scrollbar_hit_rect(area);
    if !point_in(x, y, bar) {
        return false;
    }
    qlr_core::log_debug!(
        "CHROME",
        "SCROLLBAR 拖拽命中 x={x} y={y} 轨道 {bar:?}（内容区 {area:?}）"
    );
    with_state(|s| s.scroll_drag = true);
    window::set_capture(hwnd);
    apply_scroll_y(hwnd, y);
    true
}

/// 顶栏是否显示"缩小 / 放大"按钮：**只有文本类**（文本/Markdown/HTML/代码，它们都是
/// `Canvas::Text`）才按字号真缩放。图片/PDF/Office 不再在顶栏给按钮（窗口大小用鼠标拖边即可）。
fn zoom_available() -> bool {
    with_state(|s| {
        s.last_path
            .as_deref()
            .map(format::kind_for_path)
            .map(|k| {
                matches!(
                    k,
                    format::Kind::Text | format::Kind::Markdown | format::Kind::Html
                )
            })
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

/// 顶栏"放大/缩小文字"：只改文本类字号（窗口不变），改完清折行缓存并按新宽度重排。
///
/// 字号由 `window::set_text_zoom_permille` 全局持有（文本绘制与折行测量同源读它），
/// 这里只需调整倍数；折行缓存按"行号"存且量宽按旧字号算过，必须先清掉再重绘。
fn adjust_text_zoom(hwnd: HWND, factor: f32) {
    let before = window::text_zoom_permille();
    let target = (before as f32 * factor).round() as u32;
    let after = window::set_text_zoom_permille(target);
    if after != before {
        with_state(|s| s.wrap_cache.clear());
        window::invalidate(hwnd);
    }
}

/// 顶栏/目录/滚动条的点击。返回 `true` 表示这次点击已被消费（不要再去拖窗口）。
pub(crate) fn on_chrome_click(hwnd: HWND, lparam: LPARAM) -> bool {
    let (x, y) = client_xy(lparam);
    // 顶栏收起时顶部不是按钮区，点击应该落到内容上（例如图片拖动）。
    if chrome_compact() {
        return false;
    }
    let client = window::client_rect(hwnd);
    let rects = window::chrome_rects(client);

    if y < rects.content.top {
        // ---- 顶栏 ----
        if point_in(x, y, rects.close) {
            // 现场报障："md 有时候第一次点 × 没反应"。这一行留在 info：
            // 有它就说明点击**确实到了**关闭按钮（窗口却还在 = 收起后又被谁 SHOW 回来，
            // 见 `show_preview` 里那条 HIDE→SHOW 追踪）；没有它就要往别处查
            // （命中区不对 / 被非客户区当成改大小吞掉）。
            log_info!(SCOPE, "顶栏：关闭（{x},{y}）");
            close_window(hwnd.0 as isize);
            return true;
        }
        // 挨着 × 却没点中：记一条，专门用来抓"差几像素"的命中问题。
        // 顶栏 + 内容区都没命中时才会走到，不会刷屏（只有真的贴边点才触发）。
        let near_close = x >= rects.close.left - 6
            && x < rects.close.right + 6
            && y >= rects.close.top - 6
            && y < rects.close.bottom + 6;
        if near_close {
            log_info!(
                SCOPE,
                "顶栏：点击 ({x},{y}) 贴着关闭按钮但没命中，close=({},{})-({},{})",
                rects.close.left,
                rects.close.top,
                rects.close.right,
                rects.close.bottom
            );
        }
        if point_in(x, y, rects.external) {
            open_external(hwnd);
            return true;
        }
        if point_in(x, y, rects.pin) {
            // 单向锁：点一次就开，**再点也不关**（用户原话"不能取消阻止关闭"）。
            // 防的就是"手忙脚乱时随手又点一下把锁关了"。
            let already = with_state(|s| s.pinned).unwrap_or(false);
            if already {
                log_debug!(SCOPE, "顶栏：该窗已被锁（不能重复锁）");
                window::beep();
            } else {
                // 对比模式：把当前驱动窗摘下成被锁窗，并另开一个空驱动窗。
                pin_current();
            }
            window::invalidate(hwnd);
            return true;
        }
        // 文本 / Office：顶栏的"缩小 / 放大"字号按钮（挂在页码框/锁按钮左侧）。
        if zoom_available() {
            let has_page = with_state(|s| s.pages.is_some()).unwrap_or(false);
            let (zoom_out, zoom_in) = window::chrome_zoom_rects(client, has_page);
            if point_in(x, y, zoom_in) {
                adjust_text_zoom(hwnd, 1.25);
                return true;
            }
            if point_in(x, y, zoom_out) {
                adjust_text_zoom(hwnd, 0.8);
                return true;
            }
        }
        let has_page = with_state(|s| s.pages.is_some()).unwrap_or(false);
        if has_page && point_in(x, y, rects.page) {
            // 点页码框 = 开始输入（窗口不激活，输入靠键盘钩子转发数字键）。
            with_state(|s| s.page_edit = Some(String::new()));
            hotkey::set_capture_digits(true);
            log_debug!(SCOPE, "页码输入：开始");
            window::invalidate(hwnd);
            return true;
        }
        // 点顶栏空白处（1.0.10）：结束页码输入，并且**像正文一样拖窗口**。
        // 用户要求"鼠标左键拖拽窗口的作用域增加到顶栏上"——以前顶栏是"死"的，
        // 想挪窗口只能抓内容区，而图片/PDF 撑满时内容区反而不好抓。
        finish_page_edit(false);
        on_drag_start(hwnd, lparam);
        return true;
    }

    let layout = frame(hwnd);
    // 滚动条优先于"拖边改大小"：右侧滚动条 12px 与外层拖边热区（8px）重叠，
    // 若先判边缘，滑条中段会被当成拖窗口/改大小（用户反馈"拖不动"）。命中区与绘制区同口径。
    if scrollbar_drag_at(hwnd, lparam) {
        return true;
    }
    if let Some(toc) = layout.toc
        && point_in(x, y, toc)
    {
        let index = window::toc_item_at(
            layout.below_chrome,
            y,
            with_state(|s| s.toc_scroll).unwrap_or(0),
        );
        if let Some(index) = index {
            let target = with_state(|s| s.toc.get(index).map(|item| item.2)).flatten();
            if let Some(line) = target {
                // PDF 的目录第三字段是 **0 基页下标** → 跳页；文本/Markdown 是显示行下标 → 滚正文。
                let is_pdf = with_state(|s| {
                    s.last_path
                        .as_deref()
                        .map(format::kind_for_path)
                        .is_some_and(|k| k == format::Kind::Pdf)
                })
                .unwrap_or(false);
                if is_pdf {
                    with_state(|s| s.toc_active = Some(index));
                    window::invalidate(hwnd);
                    log_debug!(SCOPE, "目录跳转：第 {} 页", line + 1);
                    super::input::goto_page(line + 1);
                } else {
                    with_state(|s| {
                        s.scroll = line;
                        s.toc_active = Some(index);
                    });
                    window::invalidate(hwnd);
                    log_debug!(SCOPE, "目录跳转：第 {} 行", line + 1);
                }
            }
        }
        return true;
    }
    false
}

/// 点/拖滚动条：把鼠标 y 换成"滚到哪儿"。
pub(crate) fn apply_scroll_y(hwnd: HWND, y: i32) {
    let layout = frame(hwnd);
    // 表格（1.9.1）：滑块走"像素"，比例 × 最大偏移就是目标 scroll_y。
    if is_sheet_view() {
        let Some(info) = sheet_scroll_info(sheet_area(&layout)) else {
            return;
        };
        let Some((_, max_y)) = sheet_scroll_max(sheet_area(&layout)) else {
            return;
        };
        // 滑块长/位置都按 sheet_area（扣掉底部标签栏）算，拖动映射也必须用同一块，
        // 否则按 below_chrome 的轨道反推会和画出来的滑块错位（拖不到底、滑块不跟手）。
        let ratio = window::scroll_start_at(sheet_area(&layout), y, info);
        let target = (ratio * max_y as f32).round() as i32;
        with_state(|s| {
            s.sheet_scroll.1 = target.clamp(0, max_y);
        });
        window::invalidate(hwnd);
        return;
    }
    // 连续纵向滚动（docx/pptx，1.15.0）：滑块比例 × 最大偏移 = 目标 view_y（像素）。
    if is_flow_view() {
        let (Some(_bar), Some(info)) = (layout.bar, scroll_info()) else {
            return;
        };
        let ratio = window::scroll_start_at(layout.below_chrome, y, info);
        let (ft, fv) = with_state(|s| (s.flow_total, s.flow_view)).unwrap_or((0.0, 0.0));
        let max = (ft - fv).max(0.0);
        with_state(|s| {
            s.flow_y = ((ratio as f64) * max).clamp(0.0, max);
        });
        window::invalidate(hwnd);
        return;
    }
    let (Some(_bar), Some(info)) = (layout.bar, scroll_info()) else {
        return;
    };
    let ratio = window::scroll_start_at(layout.below_chrome, y, info);
    let is_pdf = with_state(|s| s.pages.is_some()).unwrap_or(false);
    if is_pdf {
        let total = with_state(|s| s.pages).flatten().unwrap_or(1);
        let page = (ratio * (total.saturating_sub(1)) as f32).round() as usize + 1;
        goto_page(page);
    } else {
        let total = text_total_lines();
        let visible = with_state(|s| s.wrapped_consumed).unwrap_or(1).max(1);
        let max = total.saturating_sub(visible);
        let scroll = (ratio * max as f32).round() as usize;
        with_state(|s| s.scroll = scroll.min(max));
        window::invalidate(hwnd);
    }
}

/// 表格"内容 + 滚动条"那片区域：顶栏以下，但要扣掉底部标签栏（1.9.2）。
///
/// 滚动条与滚动上限都按这块算——直接用 `below_chrome` 会让滑块长度按 718 px 算，
/// 而真正能看内容的地方只有 682 px，滑块会偏长、拖到底还会差一截。
pub(crate) fn sheet_area(layout: &Frame) -> RECT {
    let mut area = layout.below_chrome;
    if let Some(tabs) = layout.tabs {
        area.bottom = tabs.top;
    }
    area
}

/// 当前内容是表格吗（`frame`/滚动条走不同通道）。
pub(crate) fn is_sheet_view() -> bool {
    matches!(get_content().as_deref(), Some(Canvas::Sheet(_)))
}

/// 表格竖直方向的最大滚动像素（0 = 不用滚，1.9.1）。
pub(crate) fn sheet_scroll_max(content: RECT) -> Option<(i32, i32)> {
    let canvas = get_content()?;
    let Canvas::Sheet(doc) = &*canvas else {
        return None;
    };
    let sheet = doc.sheet()?;
    let (col_extra, row_extra) =
        with_state(|s| (s.sheet_col_w.clone(), s.sheet_row_h.clone())).unwrap_or_default();
    let sizes = window::SheetSizes {
        col_extra: &col_extra,
        row_extra: &row_extra,
    };
    let view_w = (content.right - content.left).max(1);
    let view_h = (content.bottom - content.top).max(1);
    let (extent_w, extent_h) = window::sheet_extent(sheet, &sizes, view_w, view_h);
    Some(((extent_w - view_w).max(0), (extent_h - view_h).max(0)))
}

/// 表格的竖直滚动条信息（1.9.1）。
///
/// 单位是**像素**（不是行号）：表格的行高逐行不同，按行号画出来的滑块长度会骗人。
/// `content` 传"顶栏以下"那块区域——滑块长度要跟可见高度成比例。
pub(crate) fn sheet_scroll_info(content: RECT) -> Option<window::ScrollInfo> {
    let canvas = get_content()?;
    let Canvas::Sheet(doc) = &*canvas else {
        return None;
    };
    let sheet = doc.sheet()?;
    let (col_extra, row_extra) =
        with_state(|s| (s.sheet_col_w.clone(), s.sheet_row_h.clone())).unwrap_or_default();
    let sizes = window::SheetSizes {
        col_extra: &col_extra,
        row_extra: &row_extra,
    };
    let view_h = (content.bottom - content.top).max(1);
    let (_, extent_h) = window::sheet_extent(sheet, &sizes, content.right - content.left, view_h);
    let (_, scroll_y) = with_state(|s| s.sheet_scroll).unwrap_or((0, 0));
    window::ScrollInfo::new(scroll_y as f32, view_h as f32, extent_h as f32)
}

/// 鼠标是否落在某个矩形里。
pub(crate) fn point_in(x: i32, y: i32, rect: RECT) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

/// 鼠标移动时更新"悬停在哪"（顶栏按钮 / 滚动条 / 目录），变化了才重绘。
pub(crate) fn update_hover(hwnd: HWND, lparam: LPARAM) -> bool {
    let (x, y) = client_xy(lparam);
    let client = window::client_rect(hwnd);
    let rects = window::chrome_rects(client);
    let button = if y < rects.content.top {
        if point_in(x, y, rects.close) {
            Some(window::ChromeButton::Close)
        } else if point_in(x, y, rects.external) {
            Some(window::ChromeButton::External)
        } else if point_in(x, y, rects.pin) {
            Some(window::ChromeButton::Pin)
        } else if zoom_available() {
            let has_page = with_state(|s| s.pages.is_some()).unwrap_or(false);
            let (zoom_out, zoom_in) = window::chrome_zoom_rects(client, has_page);
            if point_in(x, y, zoom_in) {
                Some(window::ChromeButton::ZoomIn)
            } else if point_in(x, y, zoom_out) {
                Some(window::ChromeButton::ZoomOut)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    let layout = frame(hwnd);
    let toc_active = layout.toc.filter(|toc| point_in(x, y, *toc)).and_then(|_| {
        window::toc_item_at(
            layout.below_chrome,
            y,
            with_state(|s| s.toc_scroll).unwrap_or(0),
        )
    });
    let hover_toc = layout.toc.is_some_and(|toc| point_in(x, y, toc));
    let changed = with_state(|s| {
        let changed =
            s.hover_button != button || s.toc_active != toc_active || s.hover_toc != hover_toc;
        s.hover_button = button;
        s.toc_active = toc_active;
        // 滚轮落点：悬停在目录栏上就滚目录，否则滚正文（1.8.3）。
        s.hover_toc = hover_toc;
        changed
    })
    .unwrap_or(false);
    if changed {
        window::invalidate(hwnd);
    }
    changed
}

// ---------------------------------------------------------------- 压缩包列表视图（1.7.3）

/// 顶栏纹理上一次重建时的客户区宽度（0 = 还没建过），按预览窗分开缓存。
///
/// 顶栏纹理是**离屏位图**，宽度必须等于当前客户区宽；否则 `image_layer` 只能横向拉伸
/// 贴上去，按钮图标就变形（用户报「缩放后顶栏按钮全变形」）。缩放每一档都重建一次太
/// 贵（GDI 画一条 + D2D 上传一张），所以宽度没变就只重新提交、不重画。
static LAST_CHROME_W: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<isize, i32>>> =
    std::sync::OnceLock::new();

fn last_chrome_w() -> &'static std::sync::Mutex<std::collections::HashMap<isize, i32>> {
    LAST_CHROME_W.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn chrome_width_key(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn remember_chrome_w(hwnd: HWND, w: i32) {
    if let Ok(mut g) = last_chrome_w().lock() {
        g.insert(chrome_width_key(hwnd), w);
    }
}

/// GPU 层被拆掉（关预览 / 换文件重建）时作废宽度缓存：下一帧必须重画顶栏，
/// 否则新文件标题会沿用上一张纹理。
pub(crate) fn forget_gpu_chrome(hwnd: HWND) {
    if let Ok(mut g) = last_chrome_w().lock() {
        g.remove(&chrome_width_key(hwnd));
    }
}

/// 按当前状态重建顶栏纹理（`force` 或客户区宽度变了才重画），再和当前内容帧一起提交。
///
/// 两条调用路径：
/// - `repaint()`（WM_PAINT / 换文件 / hover 变化）→ `force=true`，标题、页码、悬停都必须立刻更新；
/// - 缩放每一档（`set_zoom_to`）→ `force=false`，只有宽度真的变了才重画，避免每档一次
///   GDI 画条 + D2D 上传。
pub(crate) fn gpu_chrome_present(hwnd: HWND, force: bool) {
    let rc = window::client_rect(hwnd);
    let cw = (rc.right - rc.left).max(0);
    let last_w = last_chrome_w()
        .lock()
        .ok()
        .and_then(|g| g.get(&chrome_width_key(hwnd)).copied())
        .unwrap_or(0);
    let stale_width = last_w != cw;
    if force || (stale_width && cw > 0) {
        let title = file_title();
        let (page_now, page_total, editing) =
            with_state(|s| (s.page + 1, s.pages, s.page_edit.clone())).unwrap_or((1, None, None));
        let page = page_total.map(|total| window::PageBox {
            current: page_now as u32,
            total: total as u32,
            editing: editing.as_deref(),
        });
        let hover = with_state(|s| s.hover_button).unwrap_or(None);
        let hint = hover.map(|button| match button {
            window::ChromeButton::External => "在其他应用打开",
            window::ChromeButton::Close => "关闭预览",
            window::ChromeButton::Pin => "阻止关闭",
            window::ChromeButton::ZoomIn => "放大文字",
            window::ChromeButton::ZoomOut => "缩小文字",
        });
        let toast = current_toast();
        let chrome = window::Chrome {
            title: &title,
            page,
            hover,
            hint,
            toast: toast.as_deref(),
            pinned: with_state(|s| s.pinned).unwrap_or(false),
            zoom: zoom_available(),
            compact: chrome_compact(),
            overlay: chrome_overlay(),
        };
        if chrome.compact {
            let _ = qlr_platform::image_layer::clear_chrome(hwnd);
            remember_chrome_w(hwnd, cw);
        } else if let Some((w, h, bgra)) = window::chrome_to_bgra(hwnd, &chrome) {
            if qlr_platform::image_layer::set_chrome(hwnd, w, h, &bgra) {
                remember_chrome_w(hwnd, w as i32);
            }
        } else {
            let _ = qlr_platform::image_layer::clear_chrome(hwnd);
        }
    }
    if let Some((bw, bh)) = with_state(|s| s.base).unwrap_or(None) {
        // chrome_inset() 自己会 with_state：不能放进 with_state 的闭包里（非重入锁会自锁）。
        let zoom = with_state(|s| s.zoom).unwrap_or(1.0);
        let pan = with_state(|s| s.pan).unwrap_or((0, 0));
        let inset = chrome_inset();
        let _ = qlr_platform::image_layer::present_offset(hwnd, zoom, bw, bh, inset, pan.0, pan.1);
    }
}

pub(crate) fn repaint(hwnd: HWND) {
    // 1.15.13 test：图片走 DirectComposition swap chain，旧 GDI/WM_PAINT 的内容通道让位。
    // 但 DComp visual 在 HWND 的 GDI 内容之上：普通 paint_chrome_strip 会被它整条盖住
    // （用户反馈「顶栏按钮看不到但能点」）。这里把顶栏也画成一张离屏 BGRA 位图，
    // 交给 image_layer 和当前帧同一次 D2D 提交；GDI 的 WM_PAINT 只负责把无效区吃掉。
    if qlr_platform::image_layer::is_active(hwnd) {
        gpu_chrome_present(hwnd, true);
        window::clear_paint(hwnd);
        return;
    }
    if with_state(|s| s.drag_from.is_some()).unwrap_or(false) {
        trace_drag_paint();
    }
    // 换文件时的"冻帧"（1.7.6）：只更新顶栏（标题必须立刻对），内容区保持上一帧。
    // 这样 Office 预览那几十到几百毫秒的 `DoPreview` 期间不会闪出占位文字页。
    if with_state(|s| s.hold_frame).unwrap_or(false) {
        let title = file_title();
        let hover = with_state(|s| s.hover_button).unwrap_or(None);
        let hint = hover.map(|button| match button {
            window::ChromeButton::External => "在其他应用打开",
            window::ChromeButton::Close => "关闭预览",
            window::ChromeButton::Pin => "阻止关闭",
            window::ChromeButton::ZoomIn => "放大文字",
            window::ChromeButton::ZoomOut => "缩小文字",
        });
        let toast = current_toast();
        let chrome = window::Chrome {
            title: &title,
            page: None,
            hover,
            hint,
            toast: toast.as_deref(),
            pinned: with_state(|s| s.pinned).unwrap_or(false),
            zoom: zoom_available(),
            compact: chrome_compact(),
            overlay: chrome_overlay(),
        };
        if !chrome_compact() {
            window::paint_chrome_strip(hwnd, &chrome);
        }
        return;
    }
    // §7 第二刀：顶层通道按后端解析出的 `Surface` 路由，不再各自探测状态。
    let surface = with_state(|s| s.surface).unwrap_or(None);
    // 压缩包（1.7.3）：内置列表视图，不走文本/位图通道。
    // 仍配 `has_archive_view()` 运行时守卫：列表槽没就绪时退回占位/内容通道，不画空树。
    if surface == Some(backend::Surface::List) && has_archive_view() {
        paint_archive(hwnd);
        return;
    }
    // 系统预览处理器接管内容时（1.4.1）：正文由它的子窗口自己画，我们只画顶栏。
    // 同样保留 `shell_preview.is_some()` 守卫（处理器就绪前退回占位页）。
    if surface == Some(backend::Surface::ChildWindow)
        && with_state(|s| s.shell_preview.is_some()).unwrap_or(false)
    {
        let title = file_title();
        let (page_now, page_total, editing) =
            with_state(|s| (s.page, s.pages, s.page_edit.clone())).unwrap_or((0, None, None));
        let page = page_total.map(|total| window::PageBox {
            current: (page_now + 1) as u32,
            total: total as u32,
            editing: editing.as_deref(),
        });
        let hover = with_state(|s| s.hover_button).unwrap_or(None);
        let hint = hover.map(|button| match button {
            window::ChromeButton::External => "在其他应用打开",
            window::ChromeButton::Close => "关闭预览",
            window::ChromeButton::Pin => "阻止关闭",
            window::ChromeButton::ZoomIn => "放大文字",
            window::ChromeButton::ZoomOut => "缩小文字",
        });
        let toast = current_toast();
        let chrome = window::Chrome {
            title: &title,
            page,
            hover,
            hint,
            toast: toast.as_deref(),
            pinned: with_state(|s| s.pinned).unwrap_or(false),
            zoom: zoom_available(),
            compact: chrome_compact(),
            overlay: chrome_overlay(),
        };
        // 传空 rows：只把底色和顶栏画出来，内容区留给子窗口。
        window::paint_doc(hwnd, Some(&chrome), None, &[]);
        return;
    }
    // 顶栏（1.0.9）：四种格式共用一套。标题=文件名、PDF 多一个页码框、
    // 右侧三个按钮（阻止关闭 / 在其他应用打开 / 关闭）。
    let title = file_title();
    let (page_now, page_total, editing) =
        with_state(|s| (s.page + 1, s.pages, s.page_edit.clone())).unwrap_or((1, None, None));
    let hover = with_state(|s| s.hover_button).flatten();
    let pinned = with_state(|s| s.pinned).unwrap_or(false);
    let hint = hover.map(|button| match button {
        window::ChromeButton::External => "在其他应用打开",
        window::ChromeButton::Close => "关闭预览",
        // 锁是单向的：开着就告诉用户"已经锁了、关不掉"，没开就说清点它会怎样。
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
    let page = page_total.map(|total| window::PageBox {
        current: page_now as u32,
        total: total as u32,
        editing: editing.as_deref(),
    });
    let toast = current_toast();
    let chrome = window::Chrome {
        title: &title,
        page,
        hover,
        hint,
        toast: toast.as_deref(),
        pinned,
        zoom: zoom_available(),
        compact: chrome_compact(),
        overlay: chrome_overlay(),
    };
    let layout = frame(hwnd);

    // 优先画渲染好的内容；还没到位就画占位文字。
    if let Some(canvas) = get_content() {
        match &*canvas {
            Canvas::Bitmap(b) => {
                let pan = with_state(|s| s.pan).unwrap_or((0, 0));
                // 缩放后新位图还没回来 → 把旧位图拉伸铺满窗口（1.0.5），
                // 画面立刻跟着手走；按 1:1 裁剪的话窗口一变就是大半屏底色。
                let preview = with_state(|s| s.zoom_preview).unwrap_or(false);
                let rc = window::client_rect(hwnd);
                log_debug!(
                    SCOPE,
                    "PAINT bitmap {}x{} pan={:?} client={}x{} ink={}{}",
                    b.width,
                    b.height,
                    pan,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    canvas.ink_pixels(),
                    if preview {
                        "（缩放预览，拉伸）"
                    } else {
                        ""
                    }
                );
                // SVG / 视频首帧：**只等比缩放**（1.7.8 用户要求"定死长宽比"）。
                // 图片（1.15.x 方案B）：开窗时客户区就是图片真实像素 1:1，内容区恒等于位图；
                // 走"铺满"分支并带 `fill`——即使最大化/系统改大小把内容区和位图拉开一点，
                // 也是拉伸铺满而不是居中留白，**永不露白边**（代价：极端比例下略有拉伸）。
                // PDF/文本/Office 是"页面"语义，继续铺满内容区（比例由渲染尺寸保证）。
                let kind = with_state(|s| s.last_path.clone())
                    .flatten()
                    .map(|p| format::kind_for_path(&p));
                let fit_bitmap =
                    matches!(kind, Some(format::Kind::Svg) | Some(format::Kind::Video));
                // 图片：小于内容区的维度也拉伸铺满，绝不居中留白（方案B 的核心）。
                let fill = matches!(kind, Some(format::Kind::Image));
                // #1（2026-11-25）：PDF 连续纵向滚动。多页、未缩放、非预览态时，把可见页
                // 竖向堆叠逐页贴图（缺页异步渲染、先露灰底），滚动只改 `s.flow_y`。
                if matches!(kind, Some(format::Kind::Pdf))
                    && !preview
                    && with_state(|s| (s.zoom - 1.0).abs() < 0.01).unwrap_or(false)
                {
                    let info = with_state(|s| (s.pages, s.last_path.clone()))
                        .and_then(|(n, p)| Some((n?, p?)));
                    if let Some((n, path)) = info {
                        if n > 1 {
                            paint_pdf_flow_view(hwnd, &chrome, &layout, b, &path, n);
                            return;
                        }
                    }
                }
                if current_kind() == Some(format::Kind::Video)
                    && with_state(|s| s.mpv.is_some()).unwrap_or(false)
                {
                    // 1.15.9 libmpv 后端：视频像素由 mpv 子窗口自己渲染，父窗口只画顶栏 + 进度条。
                    super::media::sync_mpv_surface(hwnd);
                    let (pos, dur) = super::media::mpv_progress().unwrap_or((0, 0));
                    // **先**把 DComp 浮层（顶栏 + 进度条）提交到位，**再**画 GDI 底色与顶栏。
                    // 浮层在就通知 GDI「别画进度条」：全程序只有浮层这一处在画条，
                    // 滚轮缩放改窗口宽高、换文件重建窗口时都不可能出现"两条进度条"（1.15.15）。
                    let overlay = super::video_strip::sync(hwnd, &chrome, pos, dur);
                    window::paint_video_shell(hwnd, &chrome, pos, dur, !overlay);
                    paint_overlays(hwnd, &layout);
                    return;
                }
                if fit_bitmap {
                    // 视频（1.7.9）：播放时 `s.video` 里有"当前这一帧"，它比渲染出来的首帧新。
                    // 用帧画（而不是首帧位图），窗口改大小/被别的窗口盖住后重画才不会"倒带"。
                    let painted_frame =
                        with_state(|s| s.video.as_ref().and_then(|v| v.last.clone())).flatten();
                    // 视频（1.15.9）：顶栏 + 画面 + 底部细进度条整窗一次合成，滚轮缩放后不留旧顶栏重影；
                    // 黑底贴图，撑满屏幕时不会有白边。
                    if current_kind() == Some(format::Kind::Video) {
                        let (fw, fh, fbgra): (u32, u32, &[u8]) = match painted_frame.as_ref() {
                            Some(f) => (f.width, f.height, &f.bgra),
                            None => (b.width, b.height, &b.bgra),
                        };
                        let dur = with_state(|s| s.video.as_ref().map(|v| v.duration_ms))
                            .flatten()
                            .unwrap_or(0);
                        let pos = super::media::video_position_ms().unwrap_or(0);
                        window::paint_video_full(hwnd, &chrome, fw, fh, fbgra, pos, dur);
                        paint_overlays(hwnd, &layout);
                        return;
                    }
                    let reserve_bar = false;
                    match painted_frame {
                        Some(frame) => window::paint_bitmap_fit(
                            hwnd,
                            frame.width,
                            frame.height,
                            &frame.bgra,
                            Some(&chrome),
                            reserve_bar,
                        ),
                        None => window::paint_bitmap_fit(
                            hwnd,
                            b.width,
                            b.height,
                            &b.bgra,
                            Some(&chrome),
                            reserve_bar,
                        ),
                    }
                    return;
                }
                if preview {
                    window::paint_bitmap_scaled(hwnd, b.width, b.height, &b.bgra, Some(&chrome));
                    return;
                } else {
                    // 1.4.3：位图尺寸和内容区尺寸不一致时 `paint_bitmap_at` 会**拉伸**，
                    // 每一帧都要重采样整张图 —— 表现就是"画面发虚 + 拖动跟不上 + 滚动频闪"。
                    // 这里量一次并记 warn，同时把尺寸对不上的事实写进日志（便于定位）。
                    let content = layout.content;
                    let (cw, ch) = (
                        (content.right - content.left).max(1),
                        (content.bottom - content.top).max(1),
                    );
                    // 只统计"真的差很多"的情况：位图按宽高比取整，和内容区常常差 1–2 px，
                    // 那种拉伸肉眼看不出来、代价也可以忽略，不该刷日志。
                    //
                    // 判据只认**宽度**：宽度对不上说明"渲染口径"和"绘制口径"又不一致了
                    // （1.8.3 修过一次：渲染盒多了滚动条宽，右边被压住 24 px）。
                    // 高度对不上是正常的——PDF 页面有固定宽高比，比内容区矮的那一截
                    // 就是留白，不该被当成 bug 报警（现场日志里那 3 行 STRETCH 就是这么来的）。
                    let off_w = (b.width as i32 - cw).abs();
                    if off_w > 16 && !with_state(|s| s.zoom_preview).unwrap_or(false) {
                        log_warn!(
                            SCOPE,
                            "STRETCH 位图宽 {} != 内容区 {cx}（渲染口径不一致，上屏要拉伸）",
                            b.width,
                            cx = cw
                        );
                    } else if (b.height as i32 - ch).abs() > 16 {
                        log_debug!(
                            SCOPE,
                            "LETTERBOX 位图高 {} < 内容区 {cy}（页面比例所限，正常留白）",
                            b.height,
                            cy = ch
                        );
                    }
                    // 内容 + 滚动条画进同一次 BeginPaint，消除"正文先上屏、侧栏后补"的频闪。
                    let overlay =
                        |hdc: HDC, content: RECT| paint_overlays_dc(hdc, &layout, content);
                    window::paint_bitmap_at(
                        hwnd,
                        b.width,
                        b.height,
                        &b.bgra,
                        pan.0,
                        pan.1,
                        Some(&chrome),
                        fill,
                        Some(&overlay),
                    );
                    return;
                }
            }
            // 表格（1.9.0）：帧里只有数据，每次重画都按当前滚动偏移逐格现画。
            // 这样"滚一行"只花几毫秒，也不需要把整张表渲成一张大位图（2 万行的表
            // 按像素铺开是几十万像素宽，位图路线根本走不通）。
            Canvas::Sheet(doc) => {
                // 改大小后滚动上限会变（1.15.15：视图位置现在会保留，不再靠归零兜底），
                // 这里按**当前**上限夹一次，否则缩窗后右下会露出空白。
                let (sx, sy) = with_state(|s| s.sheet_scroll).unwrap_or((0, 0));
                let (sx, sy) = match sheet_scroll_max(sheet_area(&layout)) {
                    Some((max_x, max_y)) => (sx.clamp(0, max_x), sy.clamp(0, max_y)),
                    None => (sx, sy),
                };
                // 视图内列宽/行高调整（1.9.1）：每帧拷一份小 vec（正常是 0 条）。
                // 绘制要跑几十毫秒，绝不能拿着 `STATE` 去画（CONVENTIONS #128/#139）。
                let (col_extra, row_extra) =
                    with_state(|s| (s.sheet_col_w.clone(), s.sheet_row_h.clone()))
                        .unwrap_or_default();
                let sizes = window::SheetSizes {
                    col_extra: &col_extra,
                    row_extra: &row_extra,
                };
                // 选中单元格（1.9.4）：必须进 `paint_sheet` 的双缓冲，事后用 `GetDC`
                // 画的像素 `PrintWindow` 和系统重绘都看不到（CONVENTIONS #169）。
                let sel = with_state(|s| match (s.sheet_sel, s.sheet_sel_focus) {
                    (Some(a), Some(b)) => Some((a.0, a.1, b.0, b.1)),
                    (Some(a), None) => Some((a.0, a.1, a.0, a.1)),
                    _ => None,
                })
                .flatten();
                let fallback;
                let sheet = match doc.sheet() {
                    Some(s) => s,
                    None => {
                        fallback = qlr_core::sheet::Sheet::default();
                        &fallback
                    }
                };
                log_debug!(
                    SCOPE,
                    "PAINT sheet {}x{} scroll=({},{}) resize=({}, {}) content={}x{}",
                    sheet.cols,
                    sheet.rows,
                    sx,
                    sy,
                    col_extra.len(),
                    row_extra.len(),
                    layout.content.right - layout.content.left,
                    layout.content.bottom - layout.content.top
                );
                log_debug!(SCOPE, "PAINT sel={sel:?}");
                // 竖直滚动条（1.9.1）：滑块按**像素**算。和表格内容画进同一块内存 DC、
                // 整窗一次上屏，拖动/滚动时侧栏不再"先白一下再补滑块"（1.5.2 同款修法）。
                // 1.15.18：滚动条 + 底部标签栏都画进**同一块**内存 DC（`paint_sheet` 内整窗
                // 一次 BitBlt）。以前标签栏和发丝边是 BitBlt 之后用 GetDC 补画的，两次上屏，
                // 滚动那一帧会被桌面合成器抓到"标签栏还在旧位置"，整窗看起来闪一下。
                let active_tab = with_state(|s| s.page).unwrap_or(0);
                let sheet_overlay = |hdc: HDC, _content: RECT| {
                    if let Some(info) = sheet_scroll_info(sheet_area(&layout)) {
                        window::paint_scrollbar_dc(hdc, sheet_area(&layout), info, false);
                    }
                    if let Some(tabs) = layout.tabs {
                        window::paint_sheet_tabs_dc(hdc, tabs, doc, active_tab);
                    }
                };
                window::paint_sheet(
                    hwnd,
                    Some(&chrome),
                    Some(layout.content),
                    sheet,
                    &sizes,
                    sx,
                    sy,
                    sel,
                    Some(&sheet_overlay),
                );
                return;
            }
            // 文档（1.15.0）：连续纵向滚动。单页按内容宽缩放、多页纵向堆叠，
            // 只画与视口相交的那几页；滚动只改 `s.flow_y`，不重新解析/排版。
            Canvas::Document(doc) => {
                let vy0 = with_state(|s| s.flow_y).unwrap_or(0.0) as i32;
                let f = window::docx_flow(doc, layout.content, vy0);
                let vy = vy0.clamp(0, (f.total_h - f.view_h).max(0));
                with_state(|s| {
                    s.flow_total = f.total_h as f64;
                    s.flow_view = f.view_h as f64;
                    s.flow_y = vy as f64;
                    s.page = f.top_page;
                });
                for p in f.first_page..=f.last_page {
                    qlr_render::docx::ensure_page_images(doc, p);
                }
                log_debug!(
                    SCOPE,
                    "PAINT docx view_y={vy} pages={}..={} content={}x{}",
                    f.first_page + 1,
                    f.last_page + 1,
                    layout.content.right - layout.content.left,
                    layout.content.bottom - layout.content.top
                );
                // 滚动条/目录叠进同一块内存 DC 一次上屏（消侧栏频闪）；最外圈发丝边另画。
                let overlay = |hdc: HDC, content: RECT| paint_overlays_dc(hdc, &layout, content);
                window::paint_page(
                    hwnd,
                    Some(&chrome),
                    Some(layout.content),
                    doc,
                    vy,
                    Some(&overlay),
                );
                return;
            }
            // 幻灯片（1.15.0）：连续纵向滚动。单张按内容宽缩放、多张纵向堆叠，
            // 只画与视口相交的那几张；滚动只改 `s.flow_y`，不重新解析。
            Canvas::Presentation(doc) => {
                let vy0 = with_state(|s| s.flow_y).unwrap_or(0.0) as i32;
                let f = window::pptx_flow(doc, layout.content, vy0);
                let vy = vy0.clamp(0, (f.total_h - f.view_h).max(0));
                with_state(|s| {
                    s.flow_total = f.total_h as f64;
                    s.flow_view = f.view_h as f64;
                    s.flow_y = vy as f64;
                    s.page = f.top_slide;
                });
                for p in f.first_slide..=f.last_slide {
                    qlr_render::pptx::ensure_slide_images(doc, p);
                }
                log_debug!(
                    SCOPE,
                    "PAINT pptx view_y={vy} slides={}..={} content={}x{}",
                    f.first_slide + 1,
                    f.last_slide + 1,
                    layout.content.right - layout.content.left,
                    layout.content.bottom - layout.content.top
                );
                // 滚动条/目录叠进同一块内存 DC 一次上屏（消侧栏频闪）；最外圈发丝边另画。
                let overlay = |hdc: HDC, content: RECT| paint_overlays_dc(hdc, &layout, content);
                window::paint_slide(
                    hwnd,
                    Some(&chrome),
                    Some(layout.content),
                    doc,
                    vy,
                    Some(&overlay),
                );
                return;
            }
            Canvas::Text(t) => {
                // 只有下面的“纯文本”分支才会重建文本几何；其余通道直接清掉，
                // 免得上一次文本内容留下的几何把鼠标命中算错。
                with_state(|s| s.text_geom = None);
                // HTML 富文本（含行内样式/盒模型）：走专用富文本绘制通道。
                if t.runs.as_ref().is_some_and(|r| !r.is_empty()) {
                    paint_rich_html(hwnd, &chrome, &layout, t);
                    return;
                }
                // 代码预览（1.0.8）：不折行、一行一源行，走 paint_doc 的"一行多色"通道。
                if let Some(spans) = &t.spans {
                    // 1.15.18：叠加层与发丝边都进同一块内存 DC（`paint_doc_with` 整窗一次上屏）。
                    // 以前代码分支是"正文 BitBlt 完再用 GetDC 补滚动条/边框"，两次上屏，
                    // 滚轮滚动时整窗会闪一帧（用户报的最明显的一路）。
                    let overlay =
                        |hdc: HDC, content: RECT| paint_overlays_dc(hdc, &layout, content);
                    paint_code(hwnd, &chrome, &layout, t, spans, Some(&overlay));
                    return;
                }
                // 可视区虚拟化：只把当前窗口该显示的那几十行交给 GDI。
                // 上游 QuickLook 在 64 KB 文本上滚屏吃掉 6.6 GB，就是因为把整篇都塞给了控件。
                let rows = visible_rows(hwnd);
                let scroll = with_state(|s| s.scroll).unwrap_or(0).min(t.lines.len());
                // paint_styled 左边留 24 px 边距 + 一条行号栏，右边留 24 px。
                // 折行可用宽度必须把这几块减掉（CONVENTIONS #38：量宽 != 画宽就会"折了行还被吃字"）。
                // 排版宽度必须等于**绘制用的**内容区宽度（CONVENTIONS #38）：
                // 内容区已经扣掉了顶栏、目录栏、滚动条，这里照着它算。
                let rc = layout.content;
                // HTML（1.7.9）是"排版出来的文档"，不是源码：行号栏和"第 X–Y 行"都是噪音，
                // 排出来的效果应该像一篇网页而不是带行号的文本。音频卡片同理（就几行元信息）。
                let plain_doc = matches!(
                    current_kind(),
                    Some(format::Kind::Html) | Some(format::Kind::Audio)
                );
                let gutter = if plain_doc { 0 } else { window::text_gutter() };
                let width = ((rc.right - rc.left) - 48 - gutter).max(0) as u32;
                // 折行需要"这段文字有多宽"，只能问 GDI：抓一次 DC 量一屏，
                // 量不到（拿 DC 失败）就退回不折行 —— 宁可不折行也不能画错。
                let measurer = window::Measurer::new(hwnd);
                // 每行记 `(文本, 样式, 行号)`：折行产生的续行不带行号，只有源行首行带。
                let mut body: Vec<(RowText, qlr_render::LineStyle, Option<u32>)> = Vec::new();
                // 与 body 一一对应的“可视行 ↔ 原文字符”映射（鼠标选中 + 复制用，1.15.6）。
                let mut geom_rows: Vec<GeomRow> = Vec::new();
                let mut consumed = 0usize;
                // 折行阶段也要计时：`SLOWPAINT` 只覆盖真正的绘制，
                // "滚一下卡"很可能是折行里的 GDI 量宽，而不是 DrawText。
                let wrap_started = Instant::now();
                let measured = std::cell::Cell::new(0usize);
                let fitted = std::cell::Cell::new(0usize);
                // 换宽度（拖窗/缩放）会让所有折行结果失效，缓存自己会发现。
                with_state(|s| s.wrap_cache.set_width(width));
                if let Some(m) = &measurer {
                    // 逐原始行量、逐行记样式（Markdown 每行样式不同：标题字号更大、代码等宽）。
                    for (i, line) in t.lines.iter().enumerate().skip(scroll) {
                        if body.len() >= rows {
                            break;
                        }
                        let style = t
                            .styles
                            .as_ref()
                            .and_then(|all| all.get(i).copied())
                            .unwrap_or_default();
                        let style_idx = style.as_index() as u8;
                        let budget = rows - body.len();
                        // 先问折行缓存：滚一格只有最后几行是新的，前 20 多行完全一样。
                        // 命中直接拿到 `Arc<Vec<String>>`，显示时共享引用、不再逐行 String::clone。
                        let cached = with_state(|s| s.wrap_cache.get(i, style_idx)).flatten();
                        let wrapped: Arc<Vec<String>> = match cached {
                            Some(rows) => rows,
                            None => {
                                let mut fresh: Vec<String> = Vec::new();
                                let measure = |s: &str| {
                                    measured.set(measured.get() + 1);
                                    m.width_styled(to_text_style(style), s)
                                };
                                let fit = |s: &str, w: u32| {
                                    fitted.set(fitted.get() + 1);
                                    m.fit_width_styled(to_text_style(style), s, w) as usize
                                };
                                qlr_render::wrap::push_wrapped_fit(
                                    line,
                                    width,
                                    &measure,
                                    &fit,
                                    &mut fresh,
                                    qlr_render::wrap::MAX_ROWS_PER_LINE,
                                );
                                // 单行的也存：短行只要一次量宽，但滚一格会有 20 多行重复，
                                // 存下来等于把那 20 多次量宽全省掉（日志/代码类文档都吃这个）。
                                // put 直接把 fresh 移进缓存并返回同一个 Arc，避免再 clone 一整条折行。
                                with_state(|s| s.wrap_cache.put(i, style_idx, fresh))
                                    .unwrap_or_default()
                            }
                        };
                        if wrapped.is_empty() {
                            continue;
                        }
                        consumed += 1;
                        let take = budget.min(wrapped.len());
                        let wrapped_len = wrapped.len();
                        // 在这条源行里，沿字节游标把每条可视行定位回原文（折行会吞空白，
                        // 所以要 find + 跳空白，不能简单按长度累加）。
                        let mut char_cursor = 0usize;
                        for k in 0..take {
                            // 没显示完（预算用完）：末尾补省略号，与旧的"边折边停"一个观感。
                            // 只有这一行需要拥有串，其余行共享缓存里的文字（零拷贝）。
                            let text = if take < wrapped_len && k + 1 == take {
                                let mut s = String::with_capacity(wrapped[k].len() + 3);
                                s.push_str(&wrapped[k]);
                                s.push('…');
                                RowText::Owned(s)
                            } else {
                                RowText::Shared(Arc::clone(&wrapped), k)
                            };
                            let number = if plain_doc {
                                None
                            } else if k == 0 {
                                Some((i + 1) as u32)
                            } else {
                                None
                            };
                            body.push((text, style, number));

                            // 记录这条可视行 → 原文字符的映射。片段取 `wrapped[k]`（不含补的 `…`）。
                            let piece: &str = &wrapped[k];
                            let from = char_cursor.min(line.len());
                            let start_byte = line[from..]
                                .find(piece)
                                .map(|p| from + p)
                                .unwrap_or(char_cursor);
                            let char_start = line[..start_byte].chars().count();
                            let char_len = piece.chars().count();
                            char_cursor = (start_byte + piece.len()).min(line.len());
                            while char_cursor < line.len() {
                                let ch = line[char_cursor..].chars().next().unwrap();
                                if ch.is_whitespace() {
                                    char_cursor += ch.len_utf8();
                                } else {
                                    break;
                                }
                            }
                            geom_rows.push(GeomRow {
                                source_line: i,
                                char_start,
                                char_len,
                                style: to_text_style(style),
                            });
                        }
                    }
                } else {
                    let end = (scroll + rows).min(t.lines.len());
                    for i in scroll..end {
                        let style = t
                            .styles
                            .as_ref()
                            .and_then(|all| all.get(i).copied())
                            .unwrap_or_default();
                        body.push((
                            RowText::Owned(t.lines[i].clone()),
                            style,
                            if plain_doc {
                                None
                            } else {
                                Some((i + 1) as u32)
                            },
                        ));
                        // 没有 DC 时退回不折行：一条源行就是一条可视行。
                        geom_rows.push(GeomRow {
                            source_line: i,
                            char_start: 0,
                            char_len: t.lines[i].chars().count(),
                            style: to_text_style(style),
                        });
                    }
                    consumed = end - scroll;
                }
                with_state(|s| s.wrapped_consumed = consumed);
                let wrap_ms = wrap_started.elapsed();
                let (hits, misses, entries, _) =
                    with_state(|s| s.wrap_cache.stats()).unwrap_or((0, 0, 0, 0));
                log_debug!(
                    SCOPE,
                    "WRAP 原文 {} 行 从 {} 起，屏幕 {} 行，宽 {}px -> 折成 {} 行（吃掉 {} 原始行）{} · 量宽 {} 次 / 适配 {} 次 / {:.1} ms · 缓存命中 {}/{}（存 {} 条）",
                    t.lines.len(),
                    scroll,
                    rows,
                    width,
                    body.len(),
                    consumed,
                    if t.styles.is_some() {
                        "（带样式）"
                    } else {
                        ""
                    },
                    measured.get(),
                    fitted.get(),
                    wrap_ms.as_secs_f64() * 1000.0,
                    hits,
                    hits + misses,
                    entries
                );
                // 折行超过 4 ms 会让滚动"发黏"，单独打一条 warn 方便现场日志直接指认。
                if wrap_ms.as_millis() >= 4 {
                    log_warn!(
                        SCOPE,
                        "SLOWWRAP text {}ms（量宽 {} 次 / 适配 {} 次，折出 {} 行 / 吃掉 {} 原始行，宽 {}px）",
                        wrap_ms.as_millis(),
                        measured.get(),
                        fitted.get(),
                        body.len(),
                        consumed,
                        width
                    );
                }
                let last = scroll + consumed;
                let status = format!(
                    "── 第 {}–{} 行 / 共 {} 行{} ──",
                    scroll + 1,
                    last.max(scroll + 1),
                    t.lines.len(),
                    if t.truncated {
                        "，文件被截断"
                    } else {
                        ""
                    }
                );
                let mut styled: Vec<window::StyledRow<'_>> = Vec::with_capacity(body.len() + 1);
                if !plain_doc {
                    styled.push(window::StyledRow {
                        number: None,
                        text: &status,
                        style: window::TextStyle::Normal,
                        bg: None,
                    });
                }
                for (text, style, number) in &body {
                    styled.push(window::StyledRow {
                        number: *number,
                        text: text.as_str(),
                        style: to_text_style(*style),
                        bg: line_bg(*style),
                    });
                }
                // 保存“可视行 ↔ 原文字符”映射 + 屏幕几何，供鼠标拖选与复制回原文（1.15.6）。
                let status_offset = if plain_doc { 0 } else { 1 };
                with_state(|s| {
                    s.text_geom = Some(TextGeom {
                        content: rc,
                        text_top: rc.top
                            + window::text_padding_top()
                            + status_offset as i32 * window::line_height(),
                        text_left: rc.left + 12 + gutter,
                        line_height: window::line_height(),
                        body_rows: geom_rows,
                    });
                });
                // 每份内容打一次样式分布（INFO 级）：渲染样式是"看不见的"东西，
                // 出问题时只有这条日志能证明"确实是按样式画的、各占几行"。
                let first_time = with_state(|s| {
                    let first = !s.styled_logged;
                    s.styled_logged = true;
                    first
                })
                .unwrap_or(false);
                if first_time && !body.is_empty() {
                    let mut tally = [0usize; qlr_render::LineStyle::COUNT];
                    for (_, style, _) in &body {
                        tally[style.as_index()] += 1;
                    }
                    let mut parts: Vec<String> = Vec::new();
                    for style in [
                        qlr_render::LineStyle::Heading1,
                        qlr_render::LineStyle::Heading2,
                        qlr_render::LineStyle::Heading3,
                        qlr_render::LineStyle::Code,
                        qlr_render::LineStyle::Quote,
                        qlr_render::LineStyle::List,
                        qlr_render::LineStyle::Rule,
                        qlr_render::LineStyle::Table,
                        qlr_render::LineStyle::Normal,
                    ] {
                        let n = tally[style.as_index()];
                        if n > 0 {
                            parts.push(format!("{}={n}", style.name()));
                        }
                    }
                    log_info!(
                        SCOPE,
                        "STYLED 屏幕 {} 行（样式分布：{}）行号栏={}px",
                        styled.len() - 1,
                        parts.join(" "),
                        window::text_gutter()
                    );
                }
                let _ = t.encoding;
                // 量一帧的绘制耗时：滚动"频闪/卡"时这条日志能直接指认是绘制太慢。
                let paint_started = Instant::now();
                // 正文和叠加层画进同一块内存 DC，整窗只上屏一次（1.5.2，消掉侧栏闪）。
                let overlay = |hdc: HDC, content: RECT| paint_overlays_dc(hdc, &layout, content);
                // 文本选区高亮（1.15.6）：把 body 行号映射到 styled 行号（补状态行偏移）。
                let sel = with_state(|s| s.text_sel.map(|t| t.to_window(status_offset))).flatten();
                window::paint_styled_with_sel(
                    hwnd,
                    Some(&chrome),
                    Some(layout.content),
                    &styled,
                    Some(&overlay),
                    sel,
                );
                let ms = paint_started.elapsed().as_millis();
                if ms >= 8 {
                    log_warn!(SCOPE, "SLOWPAINT text {ms}ms（{} 行）", styled.len());
                }
                return;
            }
        }
    }
    if current_kind() == Some(format::Kind::Video) {
        // 视频（1.15.9）：首帧还没到时也不能露白/露占位页——铺一块黑底 + 细进度条，
        // 首帧一上屏就无缝替换（用户报“预览时会有一帧空白”）。
        if with_state(|s| s.mpv.is_some()).unwrap_or(false) {
            super::media::sync_mpv_surface(hwnd);
            let (pos, dur) = super::media::mpv_progress().unwrap_or((0, 0));
            // 首帧没到也先把浮层（顶栏 + 进度条）提交上去，GDI 只铺黑底与顶栏。
            let overlay = super::video_strip::sync(hwnd, &chrome, pos, dur);
            window::paint_video_shell(hwnd, &chrome, pos, dur, !overlay);
        } else {
            let black = [0u8; 4];
            let dur = with_state(|s| s.video.as_ref().map(|v| v.duration_ms))
                .flatten()
                .unwrap_or(0);
            let pos = super::media::video_position_ms().unwrap_or(0);
            window::paint_video_full(hwnd, &chrome, 1, 1, &black, pos, dur);
        }
        paint_overlays(hwnd, &layout);
        return;
    }
    let lines = get_lines();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let overlay = |hdc: HDC, content: RECT| paint_overlays_dc(hdc, &layout, content);
    window::paint_text_with(
        hwnd,
        Some(&chrome),
        Some(layout.content),
        &refs,
        Some(&overlay),
    );
}

/// 目录里"当前读到哪一节"：取最后一个起始行 ≤ 滚动位置的小节。
pub(crate) fn toc_following(items: &[(u8, String, usize)], scroll: usize) -> Option<usize> {
    let mut found = None;
    for (index, (_, _, line)) in items.iter().enumerate() {
        if *line <= scroll {
            found = Some(index);
        }
    }
    found
}

/// 在内容之上叠加目录栏与滚动条（1.0.9）。
///
/// 为什么单独画：这两块用 `GetDC` 直接往窗口上画（一次 `BeginPaint` 只能有一个），
/// 所以必须在正文绘制**之后**调用，否则会被正文的 `FillRect` 盖掉。
/// 把目录栏与滚动条画到**给定 DC** 上（1.5.2：和正文共用内存 DC，整窗一次上屏）。
pub(crate) fn paint_overlays_dc(hdc: HDC, layout: &Frame, content: RECT) {
    if layout.toc.is_some() {
        let (items, hovered, scroll) = with_state(|s| (s.toc.clone(), s.toc_active, s.scroll))
            .unwrap_or_else(|| (Vec::new(), None, 0));
        let refs: Vec<window::TocItem<'_>> = items
            .iter()
            .map(|(level, text, _)| window::TocItem {
                level: *level,
                text: text.as_str(),
            })
            .collect();
        let selected = hovered.or_else(|| toc_following(&items, scroll));
        let first_toc = with_state(|s| s.toc_scroll).unwrap_or(0);
        window::paint_toc_dc(hdc, layout.below_chrome, &refs, selected, first_toc);
    }
    if layout.bar.is_some()
        && let Some(info) = scroll_info()
    {
        window::paint_scrollbar_dc(hdc, layout.below_chrome, info, false);
    }
    // 音频/视频进度条（1.7.9）：整窗重画时也要画一次，否则拖动窗口/改大小之后那条就没了
    // （`TIMER_AUDIO`/`TIMER_VIDEO` 只在播放时刷，暂停状态下不会有第二次机会补上）。
    // 1.15.9：视频不能走这里——视频的 14px 无文字进度条已由 `paint_video_full` 画好，
    // 这里再画会盖成 52px 带文字的音频条（用户反馈“暂停后进度条上方还有文字”）。
    if !with_state(|s| s.video.is_some() || s.mpv.is_some()).unwrap_or(false)
        && let Some((pos, dur)) = playback_progress()
    {
        let playing = playback_playing();
        window::paint_audio_bar_dc(hdc, content, pos, dur, playing);
    }
    let _ = content;
}

pub(crate) fn paint_overlays(hwnd: HWND, layout: &Frame) {
    if layout.toc.is_some() {
        let (items, hovered, scroll) =
            with_state(|s| (s.toc.clone(), s.toc_active, s.scroll)).unwrap_or_default();
        // 悬停优先，否则跟着当前滚动位置高亮（像阅读器那样，滚到哪里目录指到哪里）。
        let selected = hovered.or_else(|| toc_following(&items, scroll));
        let first_toc = with_state(|s| s.toc_scroll).unwrap_or(0);
        let refs: Vec<window::TocItem<'_>> = items
            .iter()
            .map(|(level, text, _)| window::TocItem {
                level: *level,
                text: text.as_str(),
            })
            .collect();
        window::paint_toc(hwnd, layout.below_chrome, &refs, selected, first_toc);
    }
    if layout.bar.is_some()
        && let Some(info) = scroll_info()
    {
        // 这条是文本/PDF 的通用路径：表格有自己的分支（`Canvas::Sheet` 里早早 return），
        // 走不到这里，所以直接用 `below_chrome`。
        window::paint_scrollbar(hwnd, layout.below_chrome, info, false);
    }
    // 音频/视频进度条（1.7.9）：位图通道（图片/视频/SVG）走的是这里而不是 `_dc` 版本，
    // 而贴图会把整块内容区先铺一遍底色——不补这一笔，进度条就会在重画时消失。
    // 1.15.9：视频的进度条已由 `paint_video_full` 画过，这里跳过，避免 52px 音频条覆盖。
    if !with_state(|s| s.video.is_some() || s.mpv.is_some()).unwrap_or(false)
        && let Some((pos, dur)) = playback_progress()
    {
        let playing = playback_playing();
        window::paint_audio_bar(hwnd, layout.below_chrome, pos, dur, playing);
    }
    // 最外圈那三条灰边（1.0.10）：必须**最后**画，否则会被正文/位图的整块填充盖掉。
    // 用户要求"窗口周围新增一圈灰色阴影，方便边边和其他程序的白色区分"。
    window::paint_window_frame(hwnd);
}

/// `WM_COPYDATA` 是 `SendMessage` 送来的，处理它时本线程处于"输入同步呼叫"状态。
///
/// 这个状态下调用 COM（`CoCreateInstance(ShellWindows)`）会被系统直接拒成
/// `RPC_E_CANTCALLOUT_ININPUTSYNCCALL (0x8001010D)` —— 实测踩到过：
/// 第二个实例转交 `--simulate-hotkey` 时，主实例拿不到选中项。
/// 所以这里**只排队**，用 `PostMessage` 转成一条普通队列消息再处理，
/// 那时输入同步状态已经退出，COM 与渲染都能正常跑。
pub(crate) fn on_copy_data(hwnd: HWND, lparam: LPARAM) {
    let Some(bytes) = instance::copy_data_payload(lparam) else {
        log_warn!(SCOPE, "收到无法识别的 WM_COPYDATA，已忽略");
        return;
    };
    let Some(request) = Request::from_bytes(&bytes) else {
        log_warn!(SCOPE, "WM_COPYDATA 载荷解析失败（{} 字节）", bytes.len());
        return;
    };
    if let Ok(mut pending) = pending_requests().lock() {
        pending.push(request);
    }
    window::post(hwnd, ipc::WM_QLR_INVOKE);
}

/// 代码预览上屏（1.0.8）：不折行、一行一个源行，按 token 分段着色。
///
/// 为什么不折行：VSCode 默认也不折行；折行会让"一行代码变两行"，行号对不上，
/// 也会打乱缩进语义。超长行由 `paint_doc` 在右边界截断。
pub(crate) fn paint_code(
    hwnd: HWND,
    chrome: &window::Chrome<'_>,
    layout: &Frame,
    t: &qlr_render::TextDoc,
    spans: &[Vec<qlr_render::Span>],
    overlay: Option<&dyn Fn(HDC, RECT)>,
) {
    let rows = rows_in(layout.content);
    let scroll = with_state(|s| s.scroll).unwrap_or(0).min(t.lines.len());
    let end = (scroll + rows).min(t.lines.len()).min(spans.len());

    let status = format!(
        "── 第 {}–{} 行 / 共 {} 行{} · 源码 ──",
        scroll + 1,
        end.max(scroll + 1),
        t.lines.len(),
        if t.truncated {
            "，文件被截断"
        } else {
            ""
        }
    );
    // 先把 token 段映射成平台层样式（`paint_doc` 只认 `&[window::Span]`）。
    let mut lane: Vec<Vec<window::Span<'_>>> = Vec::with_capacity(end - scroll + 1);
    lane.push(vec![window::Span {
        text: &status,
        style: window::TextStyle::Normal,
    }]);
    for row in &spans[scroll..end] {
        lane.push(
            row.iter()
                .map(|s| window::Span {
                    text: s.text.as_str(),
                    style: to_token_style(s.token),
                })
                .collect(),
        );
    }
    let mut doc: Vec<window::DocRow<'_>> = Vec::with_capacity(lane.len());
    doc.push(window::DocRow {
        number: None,
        spans: &lane[0],
        bg: None,
    });
    for (k, spans_for_row) in lane.iter().enumerate().skip(1) {
        doc.push(window::DocRow {
            number: Some((scroll + k) as u32),
            spans: spans_for_row,
            bg: None,
        });
    }
    with_state(|s| s.wrapped_consumed = end - scroll);
    // 着色是"看不见的"东西，出问题时只有这条日志能证明各 token 各占几段。
    let first_time = with_state(|s| {
        let first = !s.styled_logged;
        s.styled_logged = true;
        first
    })
    .unwrap_or(false);
    if first_time {
        let mut tally = [0usize; qlr_render::Token::COUNT];
        for row in &spans[scroll..end] {
            for s in row {
                tally[s.token.as_index()] += 1;
            }
        }
        log_info!(
            SCOPE,
            "CODE 屏幕 {} 行 token 段：plain={} keyword={} str={} comment={} number={} 行号栏={}px",
            end - scroll,
            tally[0],
            tally[1],
            tally[2],
            tally[3],
            tally[4],
            window::text_gutter()
        );
    }
    window::paint_doc_with(hwnd, Some(chrome), Some(layout.content), &doc, overlay);
}

/// 渲染层 token → 平台层字体/颜色。
pub(crate) fn to_token_style(token: qlr_render::Token) -> window::TextStyle {
    match token {
        qlr_render::Token::Plain => window::TextStyle::Code,
        qlr_render::Token::Keyword => window::TextStyle::Keyword,
        qlr_render::Token::Str => window::TextStyle::Str,
        qlr_render::Token::Comment => window::TextStyle::Comment,
        qlr_render::Token::Number => window::TextStyle::Number,
    }
}
