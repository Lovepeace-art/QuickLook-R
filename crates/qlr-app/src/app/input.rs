//! 输入：热键、鼠标、滚轮、拖动与改尺寸、页码输入、缩放与平移。
//!
//! 钩子回调只往这里投消息，真正的判定都在 UI 线程这一层做。

use super::*;

/// 翻页键 → 方向：PageDown/右 = +1，PageUp/左 = -1。
pub(crate) fn page_delta_for(vk: usize) -> Option<isize> {
    match vk as u32 {
        0x22 | 0x27 => Some(1),
        0x21 | 0x25 => Some(-1),
        _ => None,
    }
}

/// 缩放范围：0.25×–8×。再大 pdfium 会把内存吃爆，再小没意义。
pub(crate) const ZOOM_MIN: f32 = 0.25;
pub(crate) const ZOOM_MAX: f32 = 8.0;

pub(crate) fn scaled(value: u32, zoom: f32) -> u32 {
    layout::scaled(value, zoom)
}

/// 当前该按多大像素渲染：客户区尺寸（扣掉顶部状态条）× 缩放。
pub(crate) fn view_size(preview: HWND) -> (u32, u32) {
    // 渲染盒必须**等于绘制/命中用的内容区**（`frame().content`）。
    //
    // 以前这里用整窗客户区减顶栏，比 `frame().content` 多出一条滚动条的宽度：
    // 位图按全宽渲染、上屏却只铺在"扣掉滚动条"的内容区里，于是
    // ①页面右边那条被滚动条压住（96 DPI 下 12 px，200% 下 24 px）；
    // ②宽高都和内容区差几像素，`StretchDIBits` 只能拉伸 → 每帧重采样。
    // 现场日志就是这条：`STRETCH 位图 1044x1477 != 内容区 1020x1479`。
    //
    // 顶栏（1.0.9 起四种格式统一）也已经在 `chrome_rects().content` 里扣过了。
    // 1.8.3 起四套"内容区尺寸"统一由 `layout::Layout` 产出，这里直接取 `render_box`：
    // 它和 `frame().content × zoom` 是同一份算术，不会再各算一遍。
    frame(preview).render_box
}

/// 复位到"适应窗口"（100%）。
pub(crate) fn zoom_reset() {
    let current = with_state(|s| s.zoom).unwrap_or(1.0);
    set_zoom_to(1.0, current, true);
}

/// 按倍数缩放。
pub(crate) fn set_zoom(factor: f32) {
    let current = with_state(|s| s.zoom).unwrap_or(1.0);
    set_zoom_to((current * factor).clamp(ZOOM_MIN, ZOOM_MAX), current, true);
}

/// 图片缩放的上下限（2026-12-19 用户要求「窗口和图片是一个东西」）：
/// 上限 = 窗口刚好铺满工作区那一刻，下限 = 窗口刚到最小尺寸那一刻。
///
/// 为什么不直接夹 `zoom`：`zoom` 同时驱动窗口尺寸和位图尺寸，夹 `zoom` 只能得到
/// "窗口封顶、位图继续放大然后被裁掉"的效果——用户看到的是一张被裁掉的放大图，
/// 而不是"放不大了"。所以上下限要按**窗口的夹取规则**反解出允许的 zoom 区间，
/// 让位图恰好等于窗口内容区：`base × zoom = 窗口内容区`。
fn image_zoom_limits(preview: HWND, base: (u32, u32)) -> (f32, f32) {
    let bw = base.0.max(1) as f32;
    let bh = base.1.max(1) as f32;
    let work = window::work_area(preview);
    let ww = (work.right - work.left).max(1) as f32;
    let wh = (work.bottom - work.top).max(1) as f32;
    // 窗口额外的两条：顶栏（自动隐藏时为 0）与视频进度条（图片为 0）。
    let extra = (chrome_inset() + media_bar(current_kind().unwrap_or(format::Kind::Image))) as f32;
    // `media_window_size`：内容区宽先夹到工作区宽，高夹到"工作区高 - extra"再按比例反算宽。
    let hi = (ww / bw).min((wh - extra).max(1.0) / bh).min(ZOOM_MAX);
    // 下限：内容区宽不能小于 `min_window_w`（再小窗口就不跟着缩了，位图会比窗口小）。
    let lo = (super::min_window_w() as f32 / bw).max(ZOOM_MIN);
    (lo.min(hi), hi)
}

/// 改缩放并（可选）重渲染当前文件。
///
/// 1.0.2 起：**窗口跟着缩放走**（有自然尺寸的内容）。以前只在固定窗口里改渲染分辨率，
/// 放大后画面被裁掉、缩小后四周一圈黑边，用户反馈"窗口应该跟着缩放"。
/// 1.0.5 两处改动：
/// - 窗口尺寸变了以后**保持窗口中心不动**（`resize_around_center`），不再按工作区重新居中
///   ——用户把窗口拖到别处再缩放，画面"跳回屏幕中间"是很难受的；
/// - `render = false` 时**不重渲染**，只把旧位图拉伸铺上新窗口（GDI 通道靠 `zoom_preview`，
///   GPU 通道靠 `present` 的目标矩形）。右键拖动缩放时每一帧重渲染一页 PDF 是卡顿的根源。
/// - 文本/Markdown 没有自然尺寸（滚动是按行走的），保持原行为：只改渲染分辨率。
pub(crate) fn set_zoom_to(new: f32, old: f32, render: bool) {
    let Some((preview, path)) = with_state(|s| (s.preview, s.last_path.clone())) else {
        return;
    };
    // 图片的 zoom 先夹进「窗口与位图同尺寸」的区间（见 `image_zoom_limits`）。
    // 夹在写 `s.zoom` 之前，否则状态里会留下一个渲染不出来的值。
    let new = match with_state(|s| s.base).unwrap_or(None) {
        Some(base) if current_kind() == Some(format::Kind::Image) => {
            let (lo, hi) = image_zoom_limits(preview.raw(), base);
            new.clamp(lo, hi)
        }
        _ => new,
    };
    let (new, base) = with_state(|s| {
        s.zoom = new;
        // 缩放后原来的平移量不再有意义（渲染尺寸变了），直接回中。
        s.pan = (0, 0);
        (s.zoom, s.base)
    })
    .unwrap_or((new, None));
    if (old - new).abs() < f32::EPSILON {
        log_debug!(SCOPE, "缩放已在边界 {new:.2}×，忽略");
        return;
    }
    // 缩放会换折行宽度，旧的“可视行 → 原文字符”映射作废，清掉文本选区（1.15.6）。
    textsel::clear();
    // 有开窗基准尺寸：窗口跟着缩放走（1.0.2），位图按"基准 × zoom"渲染。
    // 窗口塞不进工作区时会被夹住，此时位图比窗口大 → 用户可以平移看局部。
    let gpu = qlr_platform::image_layer::is_active(preview.raw()) && base.is_some();
    let (width, height) = match base {
        Some((bw, bh)) => {
            // 渲染尺寸（位图像素）= `base × zoom`，**不被窗口上限影响**：窗口最多铺满工作区，
            // 再放大时位图比窗口大，用户靠平移看局部（1.0.2 的既定行为）。
            let cw = ((bw as f32) * new).round().max(1.0) as u32;
            let ch = ((bh as f32) * new).round().max(1.0) as u32;
            // base 记的是**内容区**尺寸：窗口还要多出顶栏（PDF 还有页码栏）的高度。
            let reserve = chrome_inset();
            // 窗口尺寸的上下限（2026-12-19 用户要求恢复；规则与开窗同一套 `media_window_size`）：
            // - 上限 = 工作区：窗口长/宽最大就是屏幕可用区，不再越界（越界后中心点跑到屏幕外，
            //   用户既看不到顶栏也摆不回来）；
            // - 下限 = `min_window_w/h`（240×160 DIP）：缩到底只剩顶栏信息和一条内容。
            let work = window::work_area(preview.raw());
            let aspect = bw as f64 / bh.max(1) as f64;
            let bar = media_bar(current_kind().unwrap_or(format::Kind::Unsupported));
            let (win_w, win_h) =
                super::show::media_window_size(work, aspect, cw as i32, bar, reserve);
            if gpu {
                // 顺序很关键（2026-12-19 用户报「缩放过程中顶栏下面有白边闪过」）：
                // **先**按目标视口把整帧铺进交换链，**再**改窗口尺寸。
                //
                // 反过来（先 `SetWindowPos` 后 present）会有半拍空档：窗口已经变大、DComp
                // visual 还只有旧尺寸，多出来那条露的是窗口底色（白）。`Present(0)` 只是
                // 不等垂直同步，挡不住这一拍。
                let _ = qlr_platform::image_layer::present_at(
                    preview.raw(),
                    (win_w.max(1), win_h.max(1)),
                    new,
                    bw,
                    bh,
                    reserve,
                    0,
                    0,
                );
                window::resize_around_center(preview.raw(), win_w.max(1), win_h.max(1));
                // 窗口可能被工作区夹过（`clamp_into` 只挪不缩，但几何仍以实际为准），
                // 改完再按真客户区补一帧，保证这一拍就是最终像素。
                let _ = qlr_platform::image_layer::present(preview.raw(), new, bw, bh, reserve);
                // 顶栏纹理宽度跟着客户区走：不重建就只能横向拉伸，按钮图标会变形
                // （用户报「缩放后顶栏按钮全变形」）。`force=false` → 宽度没变就不重画。
                super::chrome::gpu_chrome_present(preview.raw(), false);
            } else {
                window::resize_around_center(preview.raw(), win_w.max(1), win_h.max(1));
                // 非 GPU（PDF/SVG/表格）：改完窗口排一帧真渲染，`zoom_preview` 期间先按旧位图拉伸。
                with_state(|s| s.zoom_preview = true);
            }
            (cw, ch)
        }
        None => view_size(preview.raw()),
    };
    if render {
        if let Some(path) = path {
            let page = with_state(|s| s.page).unwrap_or(0);
            request_render(&path, width, height, page);
        }
    }
    let mut lines = get_lines();
    for line in lines.iter_mut() {
        if line.starts_with("缩放：") {
            *line = format!("缩放：{new:.0}%");
            break;
        }
    }
    set_lines(lines);
    // 位置记忆（1.0.13）：缩放按窗口中心改尺寸，左上角会跟着变，记下新位置。
    remember_position();
    // 尺寸记忆（1.0.14）：缩放也是用户对尺寸的决定（放大看细节后会保持这个大小）。
    remember_size();
    // GPU 层上面已经直接 present 了一整帧（图 + 顶栏同一次 D2D 提交），再 invalidate 只会
    // 让 WM_PAINT 把同一帧再 present 一次（外加一次 GDI 画顶栏），白花时间。
    if !gpu {
        window::invalidate(preview.raw());
    }
    // 用户可见的缩放（滚轮/快捷键）打 info，拖动预览帧打 debug：
    // 一次拖动几十帧，全打 info 会把日志刷爆；但冒烟脚本要能看到"滚轮真的缩放了"。
    if render {
        log_info!(SCOPE, "ZOOM {old:.2} -> {new:.2} render={width}x{height}");
    } else if old.abs() > f32::EPSILON && ((new - old) / old).abs() >= 0.02 {
        // 拖动预览帧/补间帧：一次拖动或一段补间有几十上百帧，全打 debug 也会刷爆日志，
        // 只在单步变化超过 2% 时留一条（补间每帧只有千分之几，等于不打）。
        log_debug!(
            SCOPE,
            "ZOOM {old:.2} -> {new:.2} render={width}x{height}（预览，松手再渲染）"
        );
    }
}

/// 文本滚动：当前内容不是文本时返回 false（调用方据此退回缩放/翻页/平移）。
pub(crate) fn scroll_text_by(lines: isize) -> bool {
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    if !matches!(get_content().as_deref(), Some(Canvas::Text(_))) {
        return false;
    }
    let span = page_lines(preview.raw());
    let total = text_total_lines();
    // 内容比一屏还短：什么都不用滚，但也算"已处理"，别再退回去缩放
    if total <= span {
        return true;
    }
    let current = with_state(|s| s.scroll).unwrap_or(0);
    // 注意：`span` 是"一屏能吃掉的**原始行**数"（折行后远小于屏行数）。
    // 以前这里传 `visible_rows`（屏行数）当步长上限，导致长段落折行后
    // "最多只能滚到 总行数-屏行数"，行尾永远露不出来——窗口越窄折行越多越明显（用户报"滚不下去"）。
    let next = scroll_clamp(current, lines, total, span);
    if next != current {
        with_state(|s| s.scroll = next);
        // 滚动了，行号映射整体错位，清掉文本选区（1.15.6）。
        textsel::clear();
        log_debug!(
            SCOPE,
            "SCROLL {current} -> {next}（共 {total} 行，一屏 {span} 原始行）"
        );
        window::invalidate(preview.raw());
    }
    true
}

/// 滚动位置钳制（纯函数，便于单测）。
pub(crate) fn scroll_clamp(current: usize, delta: isize, total: usize, rows: usize) -> usize {
    let max = total.saturating_sub(rows);
    let raw = current as i64 + delta as i64;
    raw.clamp(0, max as i64) as usize
}

/// 状态行占一行，正文能用的行数要减 1。
/// 一屏能放几行正文（不含顶部留白与状态行）。
///
/// 1.0.8 修：以前按 `h / window::line_height() - 1` 算，**没扣顶部留白**，748 高的窗口算出
/// 30 行正文，加上状态行就是 `16 + 31*24 = 760 > 748` —— 最后一行被窗口裁掉半截，
/// 用户看到的就是"md 和文本最后一行显示不全"。
pub(crate) fn visible_rows(hwnd: HWND) -> usize {
    // 1.15.16 修：按**内容区**算，不能再按整个客户区。
    // 内容区已经扣掉顶栏（顶栏是窗口的一部分，但正文从它下面才开始），
    // 用客户区会多算顶栏那 1–2 行：状态行 + 正文比可见高度还高，
    // 最后一行被窗口底边裁掉半截——就是用户反馈的"md / 文本最后一行被吞"。
    rows_in(chrome::frame(hwnd).content)
}

/// 给定一块内容区，能放几行正文（不含顶部留白与状态行）。
///
/// 1.0.9 起顶栏、目录栏、滚动条都会吃掉内容区，所以行数必须按**内容区**算，
/// 否则文本最后一行会跑到顶栏下面去（或反过来多留一条空白）。
pub(crate) fn rows_in(content: RECT) -> usize {
    let usable = (content.bottom - content.top) - window::text_padding_top();
    let rows = (usable / window::line_height()).max(1) as usize;
    // 再让出一行给状态行（状态行画在正文之上，两行一起必须塞得下）。
    rows.saturating_sub(1).max(1)
}

/// 翻页：文本按"上次绘制实际吃掉多少原始行"滚动，其它内容（PDF/图片）换页或换张。
pub(crate) fn turn_page(delta: isize) {
    // PPT（1.7.4）：翻页由我们接管（数页、到头停住并提示）。放在最前面，
    // 因为这类内容既没有文本行也没有 `pages`，落到下面只会什么都不做。
    if step_slide(delta) {
        return;
    }
    let step = with_state(|s| s.preview)
        .map(|p| page_lines(p.raw()) as isize)
        .unwrap_or(10)
        .max(1);
    if !scroll_text_by(delta * step) {
        step_page(delta);
    }
}

/// 翻页步长：优先用上次绘制实际吃掉的**原始行数**（折行后一屏原始行更少），
/// 还没画过就退回屏幕行数。
pub(crate) fn page_lines(hwnd: HWND) -> usize {
    let consumed = with_state(|s| s.wrapped_consumed).unwrap_or(0);
    if consumed > 0 {
        consumed
    } else {
        visible_rows(hwnd)
    }
}

pub(crate) fn text_total_lines() -> usize {
    match get_content().as_deref() {
        Some(Canvas::Text(t)) => t.lines.len(),
        _ => 0,
    }
}

/// 滚轮总入口：文本先滚，其余（图片/PDF）才滑动/缩放。
///
/// **钩子投递的滚轮和 CLI 的 `--wheel` 必须走同一条路**（1.0.1 修）：
/// 之前 `WM_QLR_WHEEL` 直接调 `wheel_zoom`，导致鼠标滚轮在文本上不是滚动而是
/// "缩放重新渲染"——用户看到的是屏幕内容突然变形/错位（以为是翻页逻辑坏了）。
///
/// 1.0.3 起的约定（按用户要求）：
/// - **文本**：一格 3 行（折行后的显示行，滚到底自然停）。向上滚 = 看上面的内容。
/// - **PDF**：页内上下滑动，一格 1/4 屏；滑到页顶/页底还继续滚 = 翻到上一页/下一页。
/// - **图片**：放得下就保持老习惯（滚轮 = 缩放）；放大到超出窗口后可上下滑动。
/// - **缩放**：图片/PDF 都改用**右键上下拖**（`on_zoom_drag_*`），滚轮不再改缩放。
pub(crate) fn on_wheel(delta: i32) {
    // 对比模式：滚轮作用于"光标所在的预览窗"（被锁窗也能滚）；光标不在任何预览窗上时
    // 退回驱动窗。
    let target = preview_under_cursor().or_else(driver);
    match target {
        Some(key) => with_session(key, || on_wheel_inner(delta)),
        None => on_wheel_inner(delta),
    }
}

fn on_wheel_inner(delta: i32) {
    // 档数走**带零头累积**的入口（1.8.3）。这里有一个真实事故：
    // 高分辨率滚轮/触控板每次只发 30–60，`delta / 120` 永远是 0，
    // 于是"滚轮完全没反应"——图片不缩放、正文不滚、目录不滚，日志里也没有任何记录。
    let notches = take_wheel_notches(delta);
    // 这个函数有 8 条分支，出问题（"滚轮没反应"）时必须能一眼看出停在哪一支。
    log_debug!(
        SCOPE,
        "WHEEL 进入 delta={delta} 本次档数={notches} 累计零头={}",
        with_state(|s| s.wheel_acc).unwrap_or(0)
    );
    // 视频（1.15.9）：滚轮 = 窗口/画面缩放（用户明确要求，不再用来定位）。
    // 纯音频没有画面可缩放，滚轮仍是快进/快退。
    if playback_active() {
        let is_video = with_state(|s| s.video.is_some() || s.mpv.is_some()).unwrap_or(false);
        if is_video {
            if notches != 0 {
                video_zoom(notches);
            }
        } else if notches != 0 {
            // 往上滚 = 往回（与"翻到前面"同一方向约定）。
            playback_seek(-(notches.signum() as i64) * seek_step_ms());
        }
        return;
    }
    // PPT（1.7.4）：翻页由我们接管，滚轮 = 翻页（和 PDF 一致：往下滚 = 下一页）。
    // 必须放在 `forward_wheel_to_shell` 前面：那个函数会把滚轮转给处理器的子窗口，
    // 而它的翻页计数只有我们自己在维护，转出去就失准了。
    if with_state(|s| s.slide).flatten().is_some() {
        if notches != 0 {
            step_slide(if notches > 0 { -1 } else { 1 });
        }
        return;
    }
    // 零头还没攒够一整档：什么都不做，等下一发继续攒（**不要**在这里调 wheel_zoom，
    // 否则高分辨率滚轮会拿 delta=30 去缩放，一格变成十几次缩放）。
    if notches == 0 {
        return;
    }
    // 系统预览处理器接管时，滚轮归它（它自己有滚动条/翻页），我们不抢。
    if forward_wheel_to_shell(delta as i16) {
        return;
    }
    // 压缩包列表（1.7.3）：按行滚。放在文本/位图前面——列表视图的内容不在 `CONTENT` 里，
    // 继续往下走只会误伤（比如被当成"图片放得下"去缩放）。
    if archive_scroll_by(wheel_text_rows(notches)) {
        return;
    }
    // 目录栏（1.8.3）：鼠标悬停在目录上时，滚轮滚**目录**而不是正文。
    // 目录比窗口高的时候以前根本翻不到后面几条（没有滚动条，也没有滚轮），
    // 用户的原话："目录页可以不要滚动栏，支持鼠标滚动即可"。
    if with_state(|s| s.hover_toc).unwrap_or(false) && scroll_toc_by(notches) {
        return;
    }
    // 表格（1.9.0）：滚轮 = 上下滚（一格 = 3 行高）；Shift+滚轮 = 左右滚。
    // 必须放在 `scroll_text_by` 前面：表格内容不在 `CONTENT` 的行模型里，
    // 落到文本分支只会被判成"滚不动"，然后去缩放/翻页（用户看到的是画面乱跳）。
    if sheet_scroll_by_wheel(notches) {
        return;
    }
    // 文档/幻灯片 连续纵向滚动（1.15.0）：滚轮 = 上下滚动像素。放在文本/翻页前，
    // 且只要是 flow 内容就吃掉滚轮（哪怕零头不足），否则会落到下面的翻页分支乱跳。
    if flow_scroll_by(notches) {
        return;
    }
    // 文本：一格 3 行。滚得动就不缩放。
    if scroll_text_by(wheel_text_rows(notches)) {
        return;
    }
    let (moved, at_edge) = scroll_page_by(notches);
    if moved && !at_edge {
        return;
    }
    // PDF：一页看完继续滚 = 翻页（滚轮向下 = 下一页，和"往下读"一致）。
    if with_state(|s| s.pages).flatten().is_some() {
        step_page(if notches > 0 { -1 } else { 1 });
        return;
    }
    // 图片：本来就没得滚（整张放得下）→ 保留"滚轮缩放"的老习惯。
    if !moved {
        wheel_zoom(notches);
    }
}

/// 表格滚动（1.9.0）：滚轮一格 = 3 行高；Shift + 滚轮 = 3 列宽。
///
/// 二维滚动，偏移是**像素**（`State::sheet_scroll`），不是"第几行"——表格的行高
/// 逐行不同（Excel 允许单独调行高），按行号表达不了"滚到半行"。
/// 点底部工作表标签（1.9.2）。返回是否处理了这次点击。
pub(crate) fn sheet_tab_click(lparam: LPARAM) -> bool {
    let (mx, my) = client_xy(lparam);
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let layout = frame(preview.raw());
    let Some(area) = layout.tabs else {
        return false;
    };
    let Some(canvas) = get_content() else {
        return false;
    };
    let Canvas::Sheet(doc) = &*canvas else {
        return false;
    };
    let Some(index) = window::sheet_tab_at(doc, area, mx, my) else {
        return false;
    };
    let name = doc
        .sheets
        .get(index)
        .map(|s| s.name.as_str())
        .unwrap_or("?")
        .to_string();
    log_info!(SCOPE, "SHEET-TAB 切到第 {} 张：{}", index + 1, name);
    goto_sheet(index);
    true
}

/// 切到第 `index` 张工作表（0 基，1.9.2）。与翻页键共用同一条"重解析整包"的路径。
pub(crate) fn goto_sheet(index: usize) {
    let Some((preview, path, pages, page)) =
        with_state(|s| (s.preview, s.last_path.clone(), s.pages, s.page))
    else {
        return;
    };
    let Some(path) = path else { return };
    let target = match pages {
        Some(n) if n > 0 => index.min(n - 1),
        _ => index,
    };
    if target == page {
        return;
    }
    with_state(|s| {
        s.page = target;
        // 换表从左上角看起（跟翻页键一致），选中也一并清掉。
        s.sheet_scroll = (0, 0);
        s.sheet_sel = None;
        s.sheet_sel_focus = None;
        s.sheet_dragging = false;
    });
    let (width, height) = view_size(preview.raw());
    request_render(&path, width, height, target);
    log_info!(SCOPE, "PAGE {}/{}", target + 1, pages.unwrap_or(target + 1));
}

/// 点表格内容区选中一个单元格（1.9.4）。
///
/// 只接管"内容区里、落在真格子上"的点击；点表头/空白处清掉选中。
/// 非表格内容一律返回 `false`，让上层继续走原来的"拖动整窗"。
pub(crate) fn sheet_click(lparam: LPARAM) -> bool {
    let Some(canvas) = get_content() else {
        return false;
    };
    let Canvas::Sheet(doc) = &*canvas else {
        return false;
    };
    let Some(sheet) = doc.sheet() else {
        return false;
    };
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let (mx, my) = client_xy(lparam);
    let (sx, sy, col_extra, row_extra) = with_state(|s| {
        (
            s.sheet_scroll.0,
            s.sheet_scroll.1,
            s.sheet_col_w.clone(),
            s.sheet_row_h.clone(),
        )
    })
    .unwrap_or((0, 0, Vec::new(), Vec::new()));
    let sizes = window::SheetSizes {
        col_extra: &col_extra,
        row_extra: &row_extra,
    };
    let layout = frame(preview.raw());
    let px = mx - layout.content.left;
    let py = my - layout.content.top;
    // 行/列号表头点选（#10）：点列号条选整列、点行号条选整行（整条高亮）。
    if let Some(hit) = window::sheet_header_at(sheet, &sizes, sx, sy, px, py) {
        let (rows, cols) = (sheet.rows, sheet.cols);
        with_state(|s| {
            match hit {
                window::HeaderHit::Row(r) => {
                    s.sheet_sel = Some((r as u32, 0));
                    s.sheet_sel_focus = Some((r as u32, cols.saturating_sub(1)));
                }
                window::HeaderHit::Col(c) => {
                    s.sheet_sel = Some((0, c as u32));
                    s.sheet_sel_focus = Some((rows.saturating_sub(1), c as u32));
                }
            }
            s.sheet_dragging = false;
        });
        log_debug!(SCOPE, "SHEET-SEL 表头点选 {hit:?}");
        window::invalidate(preview.raw());
        return true;
    }
    let hit = window::sheet_cell_at(sheet, &sizes, sx, sy, px, py);
    with_state(|s| {
        s.sheet_sel = hit.map(|(r, c)| (r as u32, c as u32));
        s.sheet_sel_focus = s.sheet_sel;
        // 按在格子上就进入"拖动扩选"状态（松手前移动鼠标会更新焦点）。
        s.sheet_dragging = s.sheet_sel.is_some();
    });
    match hit {
        Some((row, col)) => log_debug!(SCOPE, "SHEET-SEL ({row},{col}) 内容区 ({px},{py})"),
        None => log_debug!(
            SCOPE,
            "SHEET-SEL 清空 内容区 ({px},{py}) 内容区原点 ({},{})",
            layout.content.left,
            layout.content.top
        ),
    }
    window::invalidate(preview.raw());
    true
}

/// 拖动扩选（1.9.4）：按住左键在表格里移动时更新选区焦点。
pub(crate) fn sheet_drag_move(lparam: LPARAM) -> bool {
    if !with_state(|s| s.sheet_dragging).unwrap_or(false) {
        return false;
    }
    let Some(canvas) = get_content() else {
        return false;
    };
    let Canvas::Sheet(doc) = &*canvas else {
        return false;
    };
    let Some(sheet) = doc.sheet() else {
        return false;
    };
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let (mx, my) = client_xy(lparam);
    let (sx, sy, col_extra, row_extra) = with_state(|s| {
        (
            s.sheet_scroll.0,
            s.sheet_scroll.1,
            s.sheet_col_w.clone(),
            s.sheet_row_h.clone(),
        )
    })
    .unwrap_or((0, 0, Vec::new(), Vec::new()));
    let sizes = window::SheetSizes {
        col_extra: &col_extra,
        row_extra: &row_extra,
    };
    let layout = frame(preview.raw());
    let px = mx - layout.content.left;
    let py = my - layout.content.top;
    let Some((row, col)) = window::sheet_cell_at(sheet, &sizes, sx, sy, px, py) else {
        return true;
    };
    let (row, col) = (row as u32, col as u32);
    let changed = with_state(|s| {
        let before = s.sheet_sel_focus;
        s.sheet_sel_focus = Some((row, col));
        before != s.sheet_sel_focus
    })
    .unwrap_or(false);
    if changed {
        window::invalidate(preview.raw());
    }
    true
}

/// 松开左键：结束拖动扩选（1.9.4）。
pub(crate) fn sheet_drag_end() -> bool {
    let dragging = with_state(|s| s.sheet_dragging).unwrap_or(false);
    if dragging {
        with_state(|s| s.sheet_dragging = false);
    }
    dragging
}

/// Ctrl+C：把选中区放进剪贴板（1.9.4）。
///
/// 单格 → 纯文本；多格 → TSV（行用 `\r\n`、列用 `\t`），直接粘到 Excel/表格软件
/// 就是一块区域。复制的是**显示文本**（已按数字格式化成 `1,234.5`、`23.70%`），
/// 不是 XML 原始值——用户复制就是要能贴出去的东西。
pub(crate) fn sheet_copy_selection(hwnd: HWND) -> bool {
    let Some(canvas) = get_content() else {
        return false;
    };
    let Canvas::Sheet(doc) = &*canvas else {
        return false;
    };
    let Some(sheet) = doc.sheet() else {
        return false;
    };
    let Some((r0, c0)) = with_state(|s| s.sheet_sel).flatten() else {
        show_toast_ms(hwnd, "先在表格里点一下要复制的单元格", 1600);
        return true;
    };
    let (r1, c1) = with_state(|s| s.sheet_sel_focus)
        .flatten()
        .unwrap_or((r0, c0));
    let (top, bottom) = (r0.min(r1), r0.max(r1));
    let (left, right) = (c0.min(c1), c0.max(c1));
    let mut out = String::new();
    for row in top..=bottom {
        for col in left..=right {
            if col > left {
                out.push('\t');
            }
            if let Some(cell) = sheet.cell(row, col) {
                out.push_str(&cell.text);
            }
        }
        if row < bottom {
            out.push_str("\r\n");
        }
    }
    let cells = (bottom - top + 1) as usize * (right - left + 1) as usize;
    if clipboard::set_text(&out) {
        let label = if cells == 1 {
            format!("已复制 {}{}", column_name(left), top + 1)
        } else {
            format!(
                "已复制 {}{}:{}{}（{cells} 格）",
                column_name(left),
                top + 1,
                column_name(right),
                bottom + 1
            )
        };
        log_info!(SCOPE, "SHEET-COPY {label} 字符数 {}", out.chars().count());
        show_toast_ms(hwnd, &label, 1400);
    } else {
        log_warn!(SCOPE, "SHEET-COPY 剪贴板被占用，复制失败");
        show_toast_ms(hwnd, "剪贴板被别的程序占着，稍后再试", 2000);
    }
    true
}

/// 光标是否在预览窗的窗口矩形里（1.9.4）。
///
/// 用壳层自己的 `State::preview` 句柄算，不依赖 `hotkey` 模块里的全局
/// `PREVIEW_HWND`（那个在"钩子没装上/被重建"时可能是 0）。
pub(crate) fn preview_cursor_inside() -> bool {
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let (Some((cx, cy)), rect) = (window::cursor_pos(), window::window_rect(preview.raw())) else {
        return false;
    };
    cx >= rect.left && cx < rect.right && cy >= rect.top && cy < rect.bottom
}

/// 25 ms 轮询一次 Ctrl+C（1.9.4）：只在"光标在预览窗上"时认这个键。
pub(crate) fn sheet_poll_ctrl_c(hwnd: HWND) {
    let over = preview_cursor_inside();
    let (ctrl, c) = hotkey::ctrl_c_state();
    // 诊断：每 2 秒最多一条，用来判断"轮询有没有在跑 / 键状态读没读到"。
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let last = LAST.load(Ordering::Relaxed);
        if now.saturating_sub(last) > 2000 {
            LAST.store(now, Ordering::Relaxed);
            log_debug!(SCOPE, "CTRLCPOLL over={over} ctrl={ctrl} c={c}");
        }
    }
    if !over {
        return;
    }
    if hotkey::poll_ctrl_c() {
        log_debug!(SCOPE, "CTRLCPOLL 命中 Ctrl+C");
        // 1.15.6：文本预览优先复制选中文字/全文，否则回退到表格单元格复制。
        if !textsel::copy_command(hwnd) {
            sheet_copy_selection(hwnd);
        }
    }
}

/// 列号 → Excel 列名（0 → A、25 → Z、26 → AA）。只给提示文案用。
fn column_name(mut col: u32) -> String {
    let mut out = String::new();
    loop {
        out.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.chars().rev().collect()
}

pub(crate) fn sheet_scroll_by_wheel(notches: isize) -> bool {
    let (row_h, col_w) = (
        qlr_core::sheet::DEFAULT_ROW_HEIGHT as i32,
        qlr_core::sheet::DEFAULT_COL_WIDTH as i32,
    );
    if window::shift_down() {
        sheet_scroll_by(-(notches as i32) * col_w * 3, 0)
    } else {
        sheet_scroll_by(0, -(notches as i32) * row_h * 3)
    }
}

/// 按像素滚动表格（1.9.0）。返回是否处理了（内容不是表格时 false）。
///
/// 上限由 `window::sheet_extent` 给出（它已保证"不小于视口"），所以这里
/// 直接 `extent - view` 当 `max`，不需要再补表头宽高——两者都算在 extent 里了。
pub(crate) fn sheet_scroll_by(dx: i32, dy: i32) -> bool {
    let Some(canvas) = get_content() else {
        return false;
    };
    let Canvas::Sheet(doc) = &*canvas else {
        return false;
    };
    let Some(sheet) = doc.sheet() else {
        return false;
    };
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let layout = frame(preview.raw());
    let view_w = (layout.content.right - layout.content.left).max(1);
    let view_h = (layout.content.bottom - layout.content.top).max(1);
    // 视图内拖过列宽/行高之后，内容范围跟着变（1.9.1）：拷一份小 vec 再算上限。
    let (col_extra, row_extra) =
        with_state(|s| (s.sheet_col_w.clone(), s.sheet_row_h.clone())).unwrap_or_default();
    let sizes = window::SheetSizes {
        col_extra: &col_extra,
        row_extra: &row_extra,
    };
    let (extent_w, extent_h) = window::sheet_extent(sheet, &sizes, view_w, view_h);
    let max_x = (extent_w - view_w).max(0);
    let max_y = (extent_h - view_h).max(0);
    let (cur_x, cur_y) = with_state(|s| s.sheet_scroll).unwrap_or((0, 0));
    let next_x = (cur_x + dx).clamp(0, max_x);
    let next_y = (cur_y + dy).clamp(0, max_y);
    if (next_x, next_y) == (cur_x, cur_y) {
        // 已经到边了：仍然算"处理了"，否则会掉进下面的缩放/翻页分支。
        return true;
    }
    with_state(|s| s.sheet_scroll = (next_x, next_y));
    log_debug!(
        SCOPE,
        "SHEET-SCROLL ({cur_x},{cur_y}) -> ({next_x},{next_y}) 上限 ({max_x},{max_y})"
    );
    window::invalidate(preview.raw());
    true
}

/// 滚动目录栏（1.8.3）。返回是否处理了这次滚轮。
///
/// 目录一屏放不下时，滚轮在目录上就滚目录；放得下就返回 false，让给正文
/// （否则"目录只有 5 条"的文件滚轮会失效，看起来像坏了）。
/// 表格列宽/行高拖拽（1.9.1）：按下时先看有没有落在表头分隔线上。
///
/// 只有真落在分隔线（`window::DIVIDER_GRAB` 像素内）才接管，否则返回 `false`，
/// 让上层继续走"拖动整窗"——用户按在表头中间是想挪窗口，不是想改列宽。
pub(crate) fn sheet_resize_start(hwnd: HWND, lparam: LPARAM) -> bool {
    let Some(canvas) = get_content() else {
        return false;
    };
    let Canvas::Sheet(doc) = &*canvas else {
        return false;
    };
    let Some(sheet) = doc.sheet() else {
        return false;
    };
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let (mx, my) = client_xy(lparam);
    let (sx, sy, col_extra, row_extra) = with_state(|s| {
        (
            s.sheet_scroll.0,
            s.sheet_scroll.1,
            s.sheet_col_w.clone(),
            s.sheet_row_h.clone(),
        )
    })
    .unwrap_or((0, 0, Vec::new(), Vec::new()));
    let sizes = window::SheetSizes {
        col_extra: &col_extra,
        row_extra: &row_extra,
    };
    // 命中测试用的是**客户区坐标**，而 `paint_sheet` 画的是内容区：内容区左上
    // 就是客户区左上（顶栏在内容区之上，`layout.content.top` 已经是顶栏下沿），
    // 所以这里只需减掉内容区原点。
    let layout = frame(preview.raw());
    let px = mx - layout.content.left;
    let py = my - layout.content.top;
    // 1.9.1 埋点：拖列宽/行高"点了没反应"时看这一条——是坐标算错了还是没命中分隔线。
    let (hw, hh) = window::sheet_header_size();
    log_debug!(
        SCOPE,
        "SHEET-RESIZE 候选 客户区 ({},{}) 内容 ({},{}) 表头 {w}x{h} 行0高 {} 行0底 {} 滚动 ({},{})",
        mx,
        my,
        px,
        py,
        sizes.row_height(sheet, 0),
        sheet.row_y(1),
        sx,
        sy,
        w = hw,
        h = hh
    );
    let Some(divider) = window::sheet_divider_at(sheet, &sizes, sx, sy, px, py) else {
        return false;
    };
    // 文件原样的宽/高（不含用户拖出来的额外像素）：拖拽下限要用它。
    let base = if divider.is_col {
        px_of(sheet.col_x(divider.index + 1) - sheet.col_x(divider.index))
    } else {
        px_of(sheet.row_y(divider.index + 1) - sheet.row_y(divider.index))
    };
    let current = if divider.is_col {
        sizes.col_width(sheet, divider.index)
    } else {
        sizes.row_height(sheet, divider.index)
    };
    let start_extra = current - base;
    // 起点与后续位移都用**客户区坐标**（`lparam`）：两处同一套坐标系，
    // 差值才是真实位移。1.9.1 曾用 `cursor_pos()` 取屏幕坐标，碰上 DPI 缩放
    // 屏（GetCursorPos 与 SetCursorPos 走的不是同一套物理/逻辑像素）差出 3 倍，
    // 拖 90 px 会变成 +268 px。
    let anchor = if divider.is_col { mx } else { my };
    with_state(|s| {
        s.sheet_resize = Some(crate::app::session::SheetResize {
            is_col: divider.is_col,
            index: divider.index,
            anchor,
            start_extra,
            base,
        });
    });
    window::set_capture(hwnd);
    log_debug!(
        SCOPE,
        "SHEET-RESIZE 开始 {} {} base={} extra={} anchor={}",
        if divider.is_col { "列宽" } else { "行高" },
        divider.index,
        base,
        start_extra,
        anchor
    );
    true
}

/// 拖动中：按鼠标位移改 `(列号, 额外像素)`。返回是否在拖表格分隔线。
pub(crate) fn sheet_resize_move(lparam: LPARAM) -> bool {
    let Some(resize) = with_state(|s| s.sheet_resize).flatten() else {
        return false;
    };
    // 与 `sheet_resize_start` 同一套坐标系（客户区），别换成 `cursor_pos()`。
    let (mx, my) = client_xy(lparam);
    let pos = if resize.is_col { mx } else { my };
    // 下限：留 `MIN_SHEET_SIZE` 像素，否则列被拖到 0 之后就再也点不到分隔线了。
    let extra = (resize.start_extra + (pos - resize.anchor)).max(MIN_SHEET_SIZE - resize.base);
    with_state(|s| {
        let list = if resize.is_col {
            &mut s.sheet_col_w
        } else {
            &mut s.sheet_row_h
        };
        set_extra(list, resize.index, extra);
    });
    if let Some(preview) = with_state(|s| s.preview) {
        window::invalidate(preview.raw());
    }
    true
}

/// 拖动结束：记住最终尺寸（已经在 state 里），松开鼠标捕获。
pub(crate) fn sheet_resize_end() -> bool {
    let resize = with_state(|s| s.sheet_resize.take()).flatten();
    let Some(resize) = resize else {
        return false;
    };
    window::release_capture();
    let extra = with_state(|s| {
        let list = if resize.is_col {
            &s.sheet_col_w
        } else {
            &s.sheet_row_h
        };
        list.iter()
            .find(|(index, _)| *index == resize.index)
            .map(|(_, extra)| *extra)
            .unwrap_or(0)
    })
    .unwrap_or(0);
    log_debug!(
        SCOPE,
        "SHEET-RESIZE 结束 {} {} 额外 {} px（文件原样 {}）",
        if resize.is_col { "列宽" } else { "行高" },
        resize.index,
        extra,
        resize.base
    );
    true
}

/// 写入一条 `(索引, 额外像素)`：有就改、没有就按索引插到合适位置（保持升序）。
/// `i64` 像素差 → `i32`（越界按 0 处理，表头的宽高不可能是负的）。
fn px_of(v: i64) -> i32 {
    v.clamp(0, i32::MAX as i64) as i32
}

/// 列宽/行高的下限：拖到 0 就再也点不到分隔线了，留一条缝。
const MIN_SHEET_SIZE: i32 = 12;

fn set_extra(list: &mut Vec<(u32, i32)>, index: u32, extra: i32) {
    match list.binary_search_by_key(&index, |(i, _)| *i) {
        Ok(at) => list[at].1 = extra,
        Err(at) => list.insert(at, (index, extra)),
    }
}

pub(crate) fn scroll_toc_by(notches: isize) -> bool {
    let Some(preview) = with_state(|s| s.preview) else {
        return false;
    };
    let layout = frame(preview.raw());
    let Some(toc) = layout.toc else {
        return false;
    };
    let visible = window::toc_visible_rows(layout.below_chrome).max(1);
    let total = with_state(|s| s.toc.len()).unwrap_or(0);
    let max = total.saturating_sub(visible);
    if max == 0 {
        return false;
    }
    let cur = with_state(|s| s.toc_scroll).unwrap_or(0);
    let step = wheel_text_rows(notches); // 一格 3 条，与正文手感一致
    let next = (cur as i64 + step as i64).clamp(0, max as i64) as usize;
    if next != cur {
        with_state(|s| s.toc_scroll = next);
        window::invalidate(preview.raw());
        log_debug!(
            SCOPE,
            "TOCSCROLL {cur} -> {next}（共 {total} 条，可见 {visible} 条）"
        );
    }
    let _ = toc;
    true
}

/// 滚轮档数 → 文本滚动行数（纯函数，便于单测）。
///
/// 1.0.4 修方向：**往上滚必须看上面的内容**。1.0.3 写成了 `notches * 3`，
/// 结果向上滚反而往下翻（和拖拽、PageUp 全反着），用户一眼就看出来了。
pub(crate) fn wheel_text_rows(notches: isize) -> isize {
    -notches * 3
}

/// 页内上下滑动（位图比窗口高才有意义）。
///
/// 返回 `(这次是否真的动了, 是否已经顶到边界)`：PDF 用第二个值判断"该翻页了"。
pub(crate) fn scroll_page_by(notches: isize) -> (bool, bool) {
    let Some((preview, content_h)) = with_state(|s| s.preview).zip(bitmap_height()) else {
        return (false, false);
    };
    let rc = window::client_rect(preview.raw());
    let ch = (rc.bottom - rc.top).max(1);
    let max = (content_h - ch).max(0);
    if max == 0 {
        return (false, false);
    }
    // 一格 = 1/4 屏；滚轮向下（notches < 0）→ 看更下面的内容（pan.1 增大）。
    let step = (ch / 4).max(48) * -(notches as i32);
    let (cur, next) = with_state(|s| {
        let cur = s.pan.1;
        let next = (cur + step).clamp(0, max);
        s.pan.1 = next;
        (cur, next)
    })
    .unwrap_or((0, 0));
    let at_edge = if notches > 0 { next == 0 } else { next == max };
    if next != cur {
        window::invalidate(preview.raw());
        log_debug!(
            SCOPE,
            "VSCROLL pan.y {cur} -> {next}（内容 {content_h}px / 窗口 {ch}px）"
        );
    }
    (next != cur, at_edge)
}

/// 当前位图的高度（像素）；文本/占位内容返回 `None`。
pub(crate) fn bitmap_height() -> Option<i32> {
    match get_content().as_deref() {
        Some(Canvas::Bitmap(b)) => Some(b.height as i32),
        _ => None,
    }
}

/// 滚轮缩放：一格（`WHEEL_DELTA`=120）放大 1.1 倍，负向缩小。
///
/// 入参是**档数**（已经过 `take_wheel_notches` 的零头累积），不是原始 delta：
/// 高分辨率滚轮单发只有 30，再在这里除一次 120 就又变回 0 —— 1.8.3 前就是这个问题。
pub(crate) fn wheel_zoom(notches: isize) {
    if notches == 0 {
        return;
    }
    let factor = if notches > 0 { 1.1_f32 } else { 1.0 / 1.1_f32 };
    // 图片走补间（设置里的"图片缩放动画"，默认关）。开：480ms ease-out，终点按档数一次算好；
    // 关：每一档直接 `set_zoom` → `set_zoom_to(render=true)`，窗口与画面同拍落定，手感和旧版
    // "一格一跳"一致。非图片（PDF/文本/表格）始终一格到底——它们的位图和窗口尺寸强绑定，
    // 逐帧重排没有意义。
    //
    // 补间不会回到"放大时画面模糊"的老状态：`set_zoom_to` 的 GPU 分支每一帧都
    // `Present(0)` 提交整帧，终点尺寸的清晰帧由渲染线程预渲染好一路跟着补间走。
    if with_state(|s| s.config.zoom_animation).unwrap_or(false)
        && current_kind() == Some(format::Kind::Image)
        && preview_raw().is_some_and(qlr_platform::image_layer::is_active)
    {
        let mut target = with_state(|s| s.zoom).unwrap_or(1.0);
        for _ in 0..notches.abs() {
            target = (target * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        }
        // 到上下限就停：窗口和位图是同一样东西，位图不再单独放大/缩小。
        if let Some((preview, Some(base))) = with_state(|s| (s.preview, s.base)) {
            let (lo, hi) = image_zoom_limits(preview.raw(), base);
            target = target.clamp(lo, hi);
        }
        start_zoom_anim(target);
        // 冒烟脚本靠这条日志断言"滚轮真的缩放了"（补间每帧不打日志，只在起手留一条）。
        log_info!(SCOPE, "ZOOM 档数={notches}（补间 → {target:.2}×）");
        return;
    }
    for _ in 0..notches.abs() {
        set_zoom(factor);
    }
    // 与补间分支同一条日志形状：冒烟脚本（`scripts/smoke.ps1`）靠它断言"滚轮真的缩放了"，
    // 打 debug 的话在默认 info 级别下就断言不到（1.15.13 修）。
    log_info!(SCOPE, "ZOOM 档数={notches}");
}

/// 图片缩放补间用的一次性高精度定时器 id（0 = 没在跑）。
///
/// 不用 `SetTimer`：2ms 的粒度它给不了（实测被卡到 20–31ms）。改用 winmm `timeSetEvent`
/// 且**一次一约**——`zoom_anim_tick` 落完这一帧再约下一帧，忙的时候自动降频，不会积压成簇。
static ZOOM_ANIM_TIMER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 收掉补间定时器（不清 `Session::zoom_anim`；要连动画一起停的调用方自己清）。
pub(crate) fn stop_zoom_anim_timer() {
    let id = ZOOM_ANIM_TIMER.swap(0, std::sync::atomic::Ordering::Relaxed);
    qlr_platform::video::stop_zoom_pacer(id);
}

/// 启动/替换一次图片缩放补间（2026-12-19 恢复）：480ms ease-out 到 `target`。
///
/// `from` 永远取**当前屏上的值**——用户连滚时每一档都从画面当下停的位置开始，不会回跳；
/// 上一段没跑完就被新的覆盖，所以只有终点在变、节奏不变。
pub(crate) fn start_zoom_anim(target: f32) {
    let target = target.clamp(ZOOM_MIN, ZOOM_MAX);
    let Some((current, base)) = with_state(|s| (s.zoom, s.base)) else {
        return;
    };
    let Some((bw, bh)) = base else {
        // 还没有渲染基准（第一帧都没出）：没有可补间的东西，直接定格。
        with_state(|s| {
            s.zoom = target;
            s.zoom_anim = None;
        });
        return;
    };
    if (target - current).abs() < 1e-4_f32 {
        return;
    }
    // 终点帧先排上：渲染线程会把还没开始的旧请求换掉，补间过程中就能拿到清晰帧。
    let path = with_state(|s| s.last_path.clone()).flatten();
    if let Some(path) = path {
        let cw = ((bw as f32) * target).round().max(1.0) as u32;
        let ch = ((bh as f32) * target).round().max(1.0) as u32;
        // 滚轮缩放同理：保留视图位置（1.15.15）。
        with_state(|s| s.keep_view = true);
        request_render(&path, cw, ch, 0);
    }
    with_state(|s| {
        s.zoom_anim = Some(super::session::ZoomAnim {
            from: current,
            to: target,
            started: std::time::Instant::now(),
        });
    });
    // 已经在跑就不重置节奏（上一帧落完会自己约下一帧）。
    if ZOOM_ANIM_TIMER.load(std::sync::atomic::Ordering::Relaxed) != 0 {
        return;
    }
    let Some(preview) = with_state(|s| s.preview) else {
        return;
    };
    let id = qlr_platform::video::start_zoom_pacer(
        preview.raw().0 as isize,
        super::session::ZOOM_ANIM_TICK_MS,
        super::session::TIMER_ZOOM_ANIM as u32,
    );
    if id == 0 {
        // 高精度定时器拿不到（极少见）：退成一步到位，别留一个永远不会动的 zoom_anim。
        log_warn!(SCOPE, "ZOOM 补间定时器创建失败，退成一步到位");
        with_state(|s| {
            s.zoom_anim = None;
            s.zoom = target;
        });
        return;
    }
    ZOOM_ANIM_TIMER.store(id, std::sync::atomic::Ordering::Relaxed);
}

/// 补间的一帧（`WM_TIMER(TIMER_ZOOM_ANIM)`）：算这一步的缩放值 → 改窗口 + 提交整帧 →
/// 约下一帧。窗口隐藏/换文件把 `zoom_anim` 清掉后，这里自然收尾。
pub(crate) fn zoom_anim_tick(hwnd: HWND) {
    let Some(Some(anim)) = with_state(|s| s.zoom_anim) else {
        stop_zoom_anim_timer();
        return;
    };
    let elapsed = anim.started.elapsed().as_millis() as f32;
    let t = (elapsed / super::session::ZOOM_ANIM_MS as f32).min(1.0);
    // ease-out cubic：起手快、收尾稳（线性看起来像"匀速推机器"）。
    let k = 1.0 - (1.0 - t).powi(3);
    let next = anim.from + (anim.to - anim.from) * k;
    let current = with_state(|s| s.zoom).unwrap_or(next);
    if t >= 1.0 {
        with_state(|s| s.zoom_anim = None);
        stop_zoom_anim_timer();
        set_zoom_to(anim.to, current, true);
        // 补间途中顶栏纹理是"拉伸"的（宽度对不上视口，见 `image_layer::draw`），
        // 落定后必须按最终宽度重建一次，否则图标一直是压扁的、直到下一次重绘。
        // 这里**无条件**重建：`request_render` 可能命中缓存不回调 `on_render_done`。
        super::chrome::repaint(hwnd);
        return;
    }
    set_zoom_to(next, current, false);
    // 落完这一帧再约下一帧（一次一约，不积压）。
    let id = qlr_platform::video::start_zoom_pacer(
        hwnd.0 as isize,
        super::session::ZOOM_ANIM_TICK_MS,
        super::session::TIMER_ZOOM_ANIM as u32,
    );
    ZOOM_ANIM_TIMER.store(id, std::sync::atomic::Ordering::Relaxed);
}

/// 视频滚轮缩放（1.15.9）：按档改变**窗口**尺寸，画面随窗口等比缩放。
///
/// 窗口比例已锁（见 `show::media_window_size`），这里等比改宽高、中心不动，手感与图片
/// `set_zoom` 一致；不动渲染分辨率（视频帧本就是源分辨率，由 `paint_video_frame` 贴）。
pub(crate) fn video_zoom(notches: isize) {
    if notches == 0 {
        return;
    }
    let Some(preview) = preview_raw() else {
        return;
    };
    let rc = window::client_rect(preview);
    let cw = rc.right - rc.left;
    let ch = rc.bottom - rc.top;
    if cw <= 0 || ch <= 0 {
        return;
    }
    // 用**画面区**（客户区去掉顶栏和底部细进度条）计算缩放，保持视频本身比例不变。
    // 以前按整块客户区缩放，顶栏高度固定不跟着变，放大到后面画面比例漂移、四周露白边。
    // 自动隐藏顶栏时，画面区就是整个客户区（顶栏浮在画面上，不占高度）；
    // 否则按顶栏之下的内容区算。否则缩放会把浮出的顶栏高度重复计进窗口高度，画面越缩越小/露黑边。
    let auto = super::chrome::chrome_auto_hide();
    let content = if auto {
        rc
    } else {
        window::chrome_rects(rc).content
    };
    let chrome_h = if auto {
        0
    } else {
        (ch - (content.bottom - content.top)).max(0)
    };
    let bar_h = window::video_bar_h();
    let pic_w = cw;
    let pic_h = (ch - chrome_h - bar_h).max(1);
    let factor = if notches > 0 { 1.1_f32 } else { 1.0 / 1.1_f32 };
    let mut f = 1.0_f32;
    for _ in 0..notches.abs() {
        f *= factor;
    }
    // 缩小下限必须**按比例**夹：1.15.13 之前是两条边各自 `.max(320)` / `.max(240)`，
    // 16:9 的视频缩到 320×240 时就变成了 4:3——用户看到的是"窗口最后变成方形"。
    // 现在算出"刚好触到任一条下限"的统一比例，宽高同乘，视频原比例全程不变。
    const MIN_PIC_W: f32 = 320.0;
    const MIN_PIC_H: f32 = 240.0;
    if f < 1.0 {
        let floor = (MIN_PIC_W / pic_w as f32).max(MIN_PIC_H / pic_h as f32);
        f = f.max(floor);
    }
    let wa = window::work_area(preview);
    // 画面区最大 = 工作区减去顶栏与进度条：放到最大时窗口正好撑满屏幕宽度或高度（PotPlayer 手感）。
    let max_pic_w = (wa.right - wa.left) as f32;
    let max_pic_h = (((wa.bottom - wa.top) - chrome_h - bar_h) as f32).max(240.0);
    let mut npw = pic_w as f32 * f;
    let mut nph = pic_h as f32 * f;
    if npw > max_pic_w || nph > max_pic_h {
        let s = (max_pic_w / npw).min(max_pic_h / nph);
        npw *= s;
        nph *= s;
    }
    let nw = npw.round() as i32;
    let nh = (nph.round() as i32) + chrome_h + bar_h;
    if nw == cw && nh == ch {
        return;
    }
    // 缩放一步（1.15.13 重写）：**不再 `WM_SETREDRAW(FALSE)` 冻结重绘**。
    //
    // 1.15.9 的做法是：冻结 → 改窗口尺寸 → 移 mpv 子窗 → 重画 → 解冻(RDW_UPDATENOW)。
    // 问题在"冻结"：Windows 会丢弃冻结期间的失效区域，于是 `BeginPaint` 拿到空裁剪区，
    // 那两次重画**一个像素都没上屏**；真正的更新只发生在最后的解冻，所以每档缩放期间
    // 屏幕上是"新窗口几何 + 旧顶栏 + 旧进度条"，新露出的区域还透出底下的窗口。
    // 现在重画走 `GetDC` 整窗直接画（不受更新区裁剪），只需要改尺寸这一次，
    // WM_SIZE 里跟着对齐子窗并整窗重画，一档内不再有"中间态"。
    let t0 = window::now_ms();
    // 浮层条先按**目标视口**贴到位，再改窗口尺寸：窗口变大与两条浮层落在同一拍
    // （纹理按新宽度横向拉伸，按钮图标一帧内略变形，比"整条悬空/重影"好）。
    if nw > 0 && nh > 0 {
        let wr = window::window_rect(preview);
        let inset_w = (wr.right - wr.left) - cw;
        let inset_h = (wr.bottom - wr.top) - ch;
        super::video_strip::pre_present(((nw - inset_w).max(1), (nh - inset_h).max(1)));
    }
    window::resize_around_center(preview, nw, nh);
    let t1 = window::now_ms();
    remember_position();
    remember_size();
    let t2 = window::now_ms();
    log_debug!(
        SCOPE,
        "VIDEO ZOOM {}x{} -> {}x{} t0={} resize={}ms remember={}ms",
        cw,
        ch,
        nw,
        nh,
        t0,
        t1.wrapping_sub(t0),
        t2.wrapping_sub(t1)
    );
}

/// 滚轮增量 → 档数（一格 `WHEEL_DELTA`=120，一次最多 4 档）。
pub(crate) fn wheel_notches(delta: i32) -> i32 {
    (delta / 120).clamp(-4, 4)
}

/// 把滚轮增量攒成"档"（1.8.3）：**零头不再扔掉**。
///
/// 一格滚轮 = 120，但高分辨率滚轮 / 精密触控板每次只发 30–60。
/// 1.8.2 直接 `delta / 120`，零头被丢 → 这类设备上每一发都算出 0 档 →
/// 图片不缩放、正文不滚、目录不滚，**而且日志里一条都不留**（看起来像"功能消失了"）。
///
/// 纯函数便于单测：`acc` 是跨事件累积的零头，本次拿走整档后把余数写回。
pub(crate) fn wheel_take(acc: &mut i32, delta: i32) -> i32 {
    *acc = acc.saturating_add(delta);
    let notches = (*acc / 120).clamp(-4, 4);
    if notches != 0 {
        if notches.abs() == 4 {
            // 触控板一次甩出几百，别把余数留成巨款（否则停止后还会继续滚）。
            *acc = 0;
        } else {
            *acc -= notches * 120;
        }
    }
    // 长时间不滚时零头可能慢慢攒；夹一下防止异常设备把它撑爆。
    *acc = (*acc).clamp(-119, 119);
    notches
}

/// 取本次滚轮对应的档数（带零头累积，见 [`wheel_take`]）。
pub(crate) fn take_wheel_notches(delta: i32) -> isize {
    with_state(|s| wheel_take(&mut s.wheel_acc, delta)).unwrap_or_else(|| wheel_notches(delta))
        as isize
}

/// 客户区坐标（`lparam` 的低/高 16 位是**有符号**的，别直接用 `& 0xFFFF`）。
pub(crate) fn client_xy(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 as i32) as i16 as i32;
    let y = ((lparam.0 >> 16) as i32) as i16 as i32;
    (x, y)
}

/// 按下：记录起点，开始拖拽（内容比窗口大才有意义，但捕获总是设上，
/// 否则鼠标移出窗口后 `WM_MOUSEMOVE` 就断了）。
pub(crate) fn on_drag_start(hwnd: HWND, lparam: LPARAM) {
    trace_drag_start();
    let (x, y) = drag_origin(lparam);
    with_state(|s| {
        s.drag_from = Some((x, y));
        s.dragged = false;
        s.drag_residual = 0;
    });
    window::set_capture(hwnd);
    // 1.15.13：拖动窗口位置时换成手型（WM_SETCURSOR 也按 drag_from 判）。
    window::set_cursor(window::CursorKind::Hand);
}

/// 拖动用的坐标：**屏幕坐标优先**。
///
/// 1.0.4 踩的坑：拖动时我们一边挪窗口、一边用 client 坐标算位移，两者互相抵消——
/// 鼠标走 90 px，窗口只走 27 px（约 1/3），手感是"拖不动"。改用 `GetCursorPos`
/// 的屏幕坐标后，位移与鼠标 1:1。
pub(crate) fn drag_origin(lparam: LPARAM) -> (i32, i32) {
    window::cursor_pos().unwrap_or_else(|| client_xy(lparam))
}

/// 边缘双向箭头光标（1.15.15）。
///
/// 为什么不能只在 `WM_SETCURSOR` 里设：实测（`cursor-probe10b.ps1`，真进程 +
/// `SetCursorPos` 逐个位置探）整个流程只收到 **1** 条 `WM_SETCURSOR`——无激活
/// （`WS_EX_NOACTIVATE`）的无边框窗口并不保证每次移动都收到它，于是鼠标划到边缘
/// 时系统光标一直是默认箭头，用户看到的就是"没有双向箭头提示"。
/// `WM_MOUSEMOVE` 是**一定**会到的（拖边本身就靠它改大小），所以在这里兜一次：
/// 只按"命中哪条边"决定形状，不在边缘就恢复箭头。
///
/// 拖边/拖窗进行中不碰：那两个手势自己有形状（`ResizeEdges::cursor` / 手型）。
pub(crate) fn sync_edge_cursor(hwnd: HWND, lparam: LPARAM) {
    let busy = with_state(|s| s.resize_edges.is_some() || s.drag_from.is_some()).unwrap_or(true);
    if busy {
        return;
    }
    // 1.15.16 修：`client_xy` 给的是**客户区**坐标，`window_rect` 是**屏幕**坐标，
    // 两者直接比等于把判定区平移了一个窗口左上角——屏幕上的"左边缘"落到 x≈2*left，
    // 真正的边框反而判成"没命中"，于是悬停永远不出双向箭头（用户 1.15.5 反馈：
    // "要点一下才显示"）。点击路径 `WM_LBUTTONDOWN` 用的是客户区 `hit_rect`，所以只有
    // 点下去才正常。这里换算到屏幕坐标后再判。
    let (x, y) = client_xy(lparam);
    let rc = window::window_rect(hwnd);
    let edges = edges_at(rc, x + rc.left, y + rc.top, resize_margin(hwnd));
    let kind = edges.cursor();
    // 变了才记一行：光标消息太热，每次移动都刷日志会把现场淹掉。
    with_state(|s| {
        if s.cursor_kind != Some(kind) {
            log_debug!(
                SCOPE,
                "CURSOR {:?} -> {:?}（移动 {:?}）",
                s.cursor_kind,
                kind,
                edges
            );
            s.cursor_kind = Some(kind);
        }
    });
    window::set_cursor(kind);
}

/// 移动：累积位移超过 3 px 才算"拖动"，之后每帧把增量交给平移 / 滚动。
pub(crate) fn on_drag_move(lparam: LPARAM) {
    let (x, y) = drag_origin(lparam);
    let mut step: Option<(i32, i32)> = None;
    with_state(|s| {
        if let Some((fx, fy)) = s.drag_from {
            let (dx, dy) = (x - fx, y - fy);
            if !s.dragged && (dx.abs() + dy.abs()) >= 3 {
                s.dragged = true;
            }
            if s.dragged {
                s.drag_from = Some((x, y));
                step = Some((dx, dy));
            }
        }
    });
    if let Some((dx, dy)) = step {
        // 1.0.5：左键拖动在**所有内容**上都是"移动窗口"（用户要求文本也能整窗拖动）。
        //
        // 1.0.3 语义：挪的是位图的绘制偏移，实测会频闪——每帧重画一整张位图，
        // 4K 一帧十几毫秒，桌面合成器在半成品上取帧就是闪烁。挪窗口由合成器搬
        // 现成的表面，零重绘，手感也更像"拖一张纸"。
        // 文本的滚动改由滚轮/右键拖动/PageUp·PageDown 承担（见 `on_zoom_drag_*`）。
        move_window_by(dx, dy);
    }
}

/// 拖动窗口：位移直接跟随鼠标（不重绘任何内容）。
pub(crate) fn move_window_by(dx: i32, dy: i32) {
    if dx == 0 && dy == 0 {
        return;
    }
    let Some(preview) = with_state(|s| s.preview) else {
        return;
    };
    // 拖动是"每次鼠标移动都调一次"的热路径：任何一步慢都会直接表现为"窗口追不上鼠标"。
    // 这里量每一步的耗时，超过 5 ms 就记一条 warn（平时不打，免得日志爆炸）。
    let started = Instant::now();
    window::move_by(preview.raw(), dx, dy);
    // 位置记忆（1.0.13）：拖完立刻记，收起时统一落盘。
    remember_position();
    let ms = started.elapsed().as_millis();
    trace_drag_moved(dx, dy);
    trace_drag_cost(ms);
    trace_drag_msg();
    if ms >= 5 {
        log_warn!(
            SCOPE,
            "SLOWMOVE ({dx}, {dy}) {ms}ms —— 拖动跟不上鼠标就查这里"
        );
    }
    log_debug!(SCOPE, "MOVE ({dx}, {dy})");
}

/// 鼠标落在窗口**客户区**的哪几条边（`margin` 像素以内算命中）。纯函数，便于单测。
///
/// 只算客户区：预览窗无边框、`WM_NCCALCSIZE` 返回 0 把整块窗口都当客户区，
/// 所以两者等价，不必再去问 `GetWindowRect`（拖动过程中它每帧都在变）。
///
/// `margin` 由调用方按 DPI 算（1.7.4）：PMv2 下坐标是物理像素，固定 6 px 在
/// 125%/150% 屏上只有 4~5 DIP，"贴不准就拖不动"。
pub(crate) fn edges_at(rc: RECT, x: i32, y: i32, margin: i32) -> ResizeEdges {
    // 1.8.2：图片/视频不允许拖边改大小（`resize_margin` 会返回 0），这里直接短路，
    // 免得 `x <= left && x >= left` 在正好压线时还能抓到一个 0 宽的边。
    if margin <= 0 {
        return ResizeEdges::default();
    }
    let inside = x >= rc.left - margin
        && x <= rc.right + margin
        && y >= rc.top - margin
        && y <= rc.bottom + margin;
    if !inside {
        return ResizeEdges::default();
    }
    // 顶栏也算窗口的一部分：用户要求"顶栏也能拖动改大小"以外的位置本来就该能拖。
    ResizeEdges {
        left: x <= rc.left + margin,
        right: x >= rc.right - margin,
        top: y <= rc.top + margin,
        bottom: y >= rc.bottom - margin,
    }
}

/// 这类预览**不允许拖边改大小**（1.8.2，用户要求）：
/// 「把图片和视频的窗口伸缩功能去掉，滚轮对窗口进行缩放就足够了」——
/// 图片/视频靠滚轮缩放看细节，窗口本身只在打开时按素材比例定一次大小。
pub(crate) fn resizable_kind(kind: Option<format::Kind>) -> bool {
    !matches!(kind, Some(format::Kind::Image) | Some(format::Kind::Video))
}

/// 这台机器/这个窗口上的边缘热区宽度（DIP 8 → 物理像素，最少 6）。
///
/// Excel/Word 预览（1.8.1）：处理器收到鼠标事件后，它的子窗口会盖住内容区，只留下
/// 我们 `SHELL_RING_DIP` 那一圈。这时热区不能还是 8 DIP——超出的部分落到子窗口上，
/// 用户就"抓不到边"。所以把热区收进那一圈里（同时保证 ≥ 正常最小值的 1/2）。
///
/// 图片/视频（1.8.2）：返回 0 = 四条边都不响应，窗口大小固定（缩放交给滚轮）。
pub(crate) fn resize_margin(hwnd: HWND) -> i32 {
    if !resizable_kind(current_kind()) {
        return 0;
    }
    let ring = dpi::scaled(hwnd, SHELL_RING_DIP);
    let live_shell =
        with_state(|s| s.shell_preview.is_some() && !s.shell_owns_input).unwrap_or(false);
    if live_shell {
        return ring.max(dpi::px(RESIZE_MARGIN_DIP) / 2);
    }
    dpi::scaled(hwnd, 8).max(dpi::px(RESIZE_MARGIN_DIP))
}

/// 按下：命中边缘就进入"改大小"模式（否则交给移动窗口）。
pub(crate) fn begin_resize(hwnd: HWND, edges: ResizeEdges, lparam: LPARAM) {
    let (x, y) = drag_origin(lparam);
    let rc = window::window_rect(hwnd);
    with_state(|s| {
        s.resize_edges = Some(edges);
        s.resize_from = Some((x, y, rc));
        // 改大小期间不移动窗口，别让 `on_drag_move` 也跟着跑。
        s.drag_from = None;
        s.dragged = false;
    });
    window::set_capture(hwnd);
    window::set_cursor(edges.cursor());
    log_debug!(SCOPE, "RESIZE 开始（{}）", edges.describe());
}

/// 图片/视频预览改大小（1.8.1）：把"想改到的矩形"夹成**素材的比例**。
///
/// 用户口径：「图片、视频类都不需要拉伸缩放窗口，设计和图片一样的」——即窗口本身按素材
/// 比例长，内容永远铺满，既不拉伸也不留白。`bar` 是视频底部进度条的高度（图片传 0）。
///
/// 哪一维在拖就由哪一维驱动（只拖上下 → 高度驱动；其余 → 宽度驱动），
/// 对面那条边（或中线）保持不动，手感才自然。
///
/// **1.8.2 起这条路径在 UI 上已经走不到了**：图片/视频的 `resize_margin` 返回 0，
/// 拖边不再进入改大小（用户：「把图片和视频的窗口伸缩功能去掉，滚轮缩放就足够了」）。
/// 保留为兜底（别的路径真的改大小时也不会变形），单测照旧覆盖。
pub(crate) fn clamp_media_resize(rc: RECT, edges: ResizeEdges, aspect: f64, bar: i32) -> RECT {
    if !(aspect.is_finite() && aspect > 0.0) {
        return rc;
    }
    let extra = chrome_inset() + bar;
    let mut out = rc;
    let vertical_only = (edges.top || edges.bottom) && !(edges.left || edges.right);
    let (content_w, content_h) = if vertical_only {
        let ch = ((out.bottom - out.top) - extra).max(min_window_h());
        let cw = (ch as f64 * aspect).round().max(min_window_w() as f64) as i32;
        (cw, ch)
    } else {
        let cw = (out.right - out.left).max(min_window_w());
        let ch = (cw as f64 / aspect).round().max(min_window_h() as f64) as i32;
        (cw, ch)
    };
    // 水平：拖左边 → 右边不动；拖右边 → 左边不动（两种都拖 = 右边不动）；
    // 只拖上下 → 保持水平居中。
    if !(edges.left || edges.right) {
        let center = (out.left + out.right) / 2;
        out.left = center - content_w / 2;
    } else if edges.left {
        out.left = out.right - content_w;
    }
    out.right = out.left + content_w;
    // 垂直：同理（上下两条边的坐标含顶栏与进度条，所以按"内容高 + 附加高"算总高）。
    let total_h = content_h + extra;
    if !(edges.top || edges.bottom) {
        let center = (out.top + out.bottom) / 2;
        out.top = center - total_h / 2;
    } else if edges.top {
        out.top = out.bottom - total_h;
    }
    out.bottom = out.top + total_h;
    out
}

/// 拖动：按"按下时的原始矩形 + 累计位移"重算，而不是每帧累加增量。
///
/// 为什么：一旦某一维被最小尺寸夹住，增量就丢了；之后往回拖，窗口跟不上鼠标，
/// 手感是"卡住一截"。用原始矩形算，怎么夹都不会漂。
pub(crate) fn on_resize_move(lparam: LPARAM) {
    let (x, y) = drag_origin(lparam);
    let (Some((x0, y0, original)), Some(edges)) = (
        with_state(|s| s.resize_from).flatten(),
        with_state(|s| s.resize_edges).flatten(),
    ) else {
        return;
    };
    let (dx, dy) = (x - x0, y - y0);
    let mut rc = original;
    if edges.left {
        rc.left = (original.left + dx).min(original.right - min_window_w());
    }
    if edges.right {
        rc.right = (original.right + dx).max(original.left + min_window_w());
    }
    if edges.top {
        rc.top = (original.top + dy).min(original.bottom - min_window_h());
    }
    if edges.bottom {
        rc.bottom = (original.bottom + dy).max(original.top + min_window_h());
    }
    // 图片/视频（1.8.1）：窗口比例锁死素材比例——无论拖哪条边，先夹回等比再落地。
    // （1.8.2 起拖边这条路对图片/视频已关闭，这里保留兜底：万一别处真的在改大小，
    //  也不会把素材拉变形。）
    if let Some(aspect) = with_state(|s| s.media_aspect).flatten() {
        let bar = current_kind().map(media_bar).unwrap_or(0);
        rc = clamp_media_resize(rc, edges, aspect, bar);
    }
    let hwnd = with_state(|s| s.preview)
        .map(|h| h.raw())
        .unwrap_or_default();
    // 同尺寸短路（1.15.15）：窗口尺寸一变，系统会在新位置给窗口底下**再补发一条**
    // `WM_MOUSEMOVE`；不短路的话这一步会对**同一个矩形**再 `SetWindowPos` 一次，
    // 于是每移动一格都做两次"重排 + 整窗重绘"（实测 20 步拖拽 = 21 次 WM_SIZE /
    // 22 次 WM_PAINT，且每步 `RESIZE 880x758` 出现两条），观感就是拖边时顶栏和
    // 滚动条被反复重画。
    let now = window::window_rect(hwnd);
    if now.left == rc.left && now.top == rc.top && now.right == rc.right && now.bottom == rc.bottom
    {
        return;
    }
    window::resize_to(
        hwnd,
        rc.left,
        rc.top,
        rc.right - rc.left,
        rc.bottom - rc.top,
    );
    log_debug!(
        SCOPE,
        "RESIZE {}x{}",
        rc.right - rc.left,
        rc.bottom - rc.top
    );
}

/// 窗口客户区尺寸 → 内容区尺寸（扣掉顶栏，下限 1）。
///
/// 全局约定：`request_render` 与 `s.base` 都用**内容区**尺寸（见 `view_size()`、
/// `show_preview` 里 `layout::reserve_for_window`、`set_zoom_to` 里 `+ reserve`）。
/// 拖边结束时以前把整窗高度当内容高度传下去，于是位图比内容区高 30px →
/// 上屏走拉伸（图片/PDF 拖完发虚），`base` 也高 30px → 之后每缩放一次高度再漂 30px。
pub(crate) fn content_size_of(client: RECT) -> (u32, u32) {
    layout::content_size_of(client)
}

/// 内容区尺寸 → 渲染盒（已扣掉滚动条、已按缩放放大）。
///
/// 跟 `view_size()` 同一个口径：`view_size` 是"窗口已经有了，直接量绘制用的内容区"，
/// 这里是"窗口还没开，按算出来的尺寸推"。两边算出来的必须是同一个数，
/// 否则页缓存 key 对不上、预热也永远打不中（1.3.0 的坑）。
///
/// 1.8.3 起两边都由 `layout::Layout` 产出：这里只是"没有窗口时"的入口。
///
/// `reserve` 是"整窗高里有多少不属于内容"（按素材尺寸开窗的格式是顶栏，
/// 文本/Markdown 是 0）。**上屏（`show_preview`）与预热（`maybe_prewarm`）必须传同一个值**，
/// 否则两个渲染盒差一条 `chrome_height`，预热结果永远对不上缓存键（±2 px 容差），
/// 就变成"白烧 CPU 却没有任何加速"——1.8.3 修过一次（见 `docs/dev/LOG.md`）。
pub(crate) fn render_box(
    kind: format::Kind,
    pages: Option<usize>,
    width: i32,
    height: i32,
    reserve: i32,
    zoom: f32,
) -> (u32, u32) {
    layout::from_window_size(
        width,
        height,
        reserve,
        layout::Opts {
            kind,
            pages,
            zoom,
            toc: false,
            bar: layout::Bar::Auto,
            tabs: false,
        },
    )
    .render_box
}

/// 抬起：结束改大小，并按新尺寸重画（位图内容需要重新光栅化到新尺寸）。
pub(crate) fn finish_resize(edges: ResizeEdges) {
    window::release_capture();
    let Some((preview, path, page)) = with_state(|s| (s.preview, s.last_path.clone(), s.page))
    else {
        return;
    };
    let size = window::client_rect(preview.raw());
    let (width, height) = content_size_of(size);
    log_info!(
        SCOPE,
        "RESIZE 结束 {}x{}（{}）",
        width,
        height,
        edges.describe()
    );
    // 窗口尺寸变了，原来的"zoom 基准"就不成立了：把新尺寸当成新的 1.0×。
    with_state(|s| {
        s.base = Some((width, height));
        s.zoom = 1.0;
        s.pan = (0, 0);
        s.zoom_preview = false;
    });
    if let Some(path) = path {
        // 改大小不是换文件：重渲染完别把视图位置归零（1.15.15）。
        with_state(|s| s.keep_view = true);
        request_render(&path, width, height, page);
    }
    // 位置记忆（1.0.13）：拖左边/上边会同时移动位置，一并记下。
    remember_position();
    // 尺寸记忆（1.0.14）：拖边改出来的大小下次照用。
    remember_size();
    // 拖边过程中 `WM_SIZE` 故意不同步内容（每像素重开一次太慢），松手补一次；
    // 同样只能投递（`WM_LBUTTONUP` 也在输入同步呼叫里）。
    window::post(preview.raw(), ipc::WM_QLR_SHELLFIT);
    window::invalidate(preview.raw());
}

/// 文本拖拽滚动：把像素位移折算成"行"。
///
/// 攒零头是必须的：`window::line_height()` = 24 px，鼠标一次只动 3–5 px，
/// 每帧取整会让慢速拖动完全不动（体验上像"拖不动"）。
pub(crate) fn scroll_text_by_pixels(pixels: i32) -> bool {
    if !matches!(get_content().as_deref(), Some(Canvas::Text(_))) {
        return false;
    }
    let rows = with_state(|s| pixels_to_rows(&mut s.drag_residual, pixels)).unwrap_or(0);
    if rows != 0 {
        scroll_text_by(rows);
    }
    // 是文本内容就一律"已处理"，别退回平移（文本没有可平移的位图）。
    true
}

/// 像素位移 + 零头 → 要滚几行（负数 = 向上）。纯函数，便于单测。
pub(crate) fn pixels_to_rows(residual: &mut i32, pixels: i32) -> isize {
    *residual += pixels;
    let rows = *residual / window::line_height();
    *residual -= rows * window::line_height();
    rows as isize
}

/// 抬起：**只结束拖拽**。1.0.3 起左键不再关闭窗口（用户要求：左键专用于拖动，
/// 长文件靠拖拽下滑；关窗用 Esc / 再次按空格 / 托盘菜单）。
pub(crate) fn on_drag_end() {
    let dragged = with_state(|s| {
        let d = s.dragged;
        s.drag_from = None;
        s.dragged = false;
        s.drag_residual = 0;
        d
    })
    .unwrap_or(false);
    window::release_capture();
    trace_drag_end();
    if dragged {
        log_debug!(SCOPE, "拖拽结束");
    }
}

/// 右键按下（1.0.5，1.0.8 收窄）：
/// - **PDF**：记住缩放锚点，上下拖 = 缩放；
/// - **文本/Markdown**：记住滚动锚点，上下拖 = 滚动（左键专职挪窗口）；
/// - **图片**：什么都不做——用户反馈"图片的右键缩放可以取消掉"（图片用滚轮就够，
///   右键拖动留着空，免得误触把窗口尺寸改了）。
///
/// 锚点用**屏幕 y**：缩放会改窗口位置，client y 会跟着漂，
/// 1.0.4 之前用 client y 时右拖缩放会来回抖（1.05 → 0.87 → 1.17 …）。
pub(crate) fn on_zoom_drag_start(hwnd: HWND, lparam: LPARAM) {
    let (_, y) = drag_origin(lparam);
    window::set_capture(hwnd);
    if matches!(get_content().as_deref(), Some(Canvas::Text(_))) {
        with_state(|s| {
            s.scroll_anchor = Some(y);
            s.drag_residual = 0;
        });
        return;
    }
    // 1.0.9：PDF 的右键缩放先整体关掉（用户原话"pdf 先关闭右键缩放的逻辑"）。
    // 缩放改由顶栏/快捷键做，右键只保留文本滚动；图片的右键缩放 1.0.8 已撤。
    window::release_capture();
}

/// 右键拖动：图像往上是放大（每 60 px 一档 1.25×）；文本往上是往上滚。
pub(crate) fn on_zoom_drag_move(lparam: LPARAM) {
    let (_, y) = drag_origin(lparam);
    // 文本：右键上下拖 = 按行滚动。
    if let Some(anchor_y) = with_state(|s| s.scroll_anchor).flatten() {
        let dy = y - anchor_y;
        if dy != 0 {
            with_state(|s| s.scroll_anchor = Some(y));
            scroll_text_by_pixels(-dy);
        }
        return;
    }
    let Some((anchor_y, anchor_zoom)) = with_state(|s| s.zoom_anchor).flatten() else {
        return;
    };
    let dy = (anchor_y - y) as f32; // 往上拖为正
    let target = zoom_drag_target(anchor_zoom, dy);
    let current = with_state(|s| s.zoom).unwrap_or(1.0);
    // 变化不到 2% 就别动：省下无意义的窗口重排。
    if (target / current - 1.0).abs() < 0.02 {
        return;
    }
    // 拖动期间只改窗口、不重渲染（1.0.5）：每一帧重渲染一页 PDF 就是"卡顿"的来源。
    set_zoom_to(target, current, false);
    // 缩放后重新锚定：增量式拖动，松手回拖不会"跳"。
    with_state(|s| s.zoom_anchor = Some((y, target)));
}

/// 右键拖动 → 目标缩放（纯函数，便于单测）。
///
/// 往上拖（`dy > 0`）放大、往下拖缩小，每 60 px 一档 1.25×——和老滚轮手感一致。
pub(crate) fn zoom_drag_target(anchor_zoom: f32, dy: f32) -> f32 {
    (anchor_zoom * 1.25_f32.powf(dy / 60.0)).clamp(ZOOM_MIN, ZOOM_MAX)
}

/// 右键抬起：结束缩放/滚动，**缩放这时候才真正渲染**（1.0.5）。
///
/// 拖动期间只改窗口 + 拉伸旧位图，松手才按最终尺寸出一张高清图：一次渲染，
/// 而不是每一帧一次。
pub(crate) fn on_zoom_drag_end() {
    let (zooming, scrolling) = with_state(|s| {
        let zooming = s.zoom_anchor.take().is_some();
        let scrolling = s.scroll_anchor.take().is_some();
        s.drag_residual = 0;
        (zooming, scrolling)
    })
    .unwrap_or((false, false));
    window::release_capture();
    if scrolling && !zooming {
        log_debug!(
            SCOPE,
            "右键滚动结束 scroll={}",
            with_state(|s| s.scroll).unwrap_or(0)
        );
        return;
    }
    if !zooming {
        return;
    }
    let zoom = with_state(|s| s.zoom).unwrap_or(1.0);
    // 预览态还没被新帧顶掉 → 补一次真正的渲染。
    let pending = with_state(|s| s.zoom_preview).unwrap_or(false);
    if pending && let Some((preview, Some(path))) = with_state(|s| (s.preview, s.last_path.clone()))
    {
        let (width, height) = view_size(preview.raw());
        let page = with_state(|s| s.page).unwrap_or(0);
        // 缩放不是换文件：保留视图位置（1.15.15）。
        with_state(|s| s.keep_view = true);
        request_render(&path, width, height, page);
        log_debug!(SCOPE, "ZOOM-DRAG 松手补渲染 {width}x{height}");
    }
    log_info!(SCOPE, "ZOOM-DRAG 结束 zoom={zoom:.2}");
}

/// `WM_MOUSEMOVE` 分流：右键（缩放/滚动）优先，否则左键拖动（挪窗口）。
pub(crate) fn on_mouse_move(lparam: LPARAM) {
    // 正在拖边改大小（1.0.10）：这时只改窗口矩形，不挪窗口、不平移画面。
    if with_state(|s| s.resize_edges.is_some()).unwrap_or(false) {
        on_resize_move(lparam);
        return;
    }
    // 正在拖滚动条（1.0.9）：这时只改滚动位置，不挪窗口、不平移画面。
    if with_state(|s| s.scroll_drag).unwrap_or(false) {
        let (_, y) = client_xy(lparam);
        if let Some(preview) = with_state(|s| s.preview) {
            apply_scroll_y(preview.raw(), y);
        }
        return;
    }
    let (zooming, scrolling) = with_state(|s| (s.zoom_anchor.is_some(), s.scroll_anchor.is_some()))
        .unwrap_or((false, false));
    if zooming || scrolling {
        on_zoom_drag_move(lparam);
    } else {
        on_drag_move(lparam);
    }
}

/// 平移（像素）。只有位图大于客户区时才有视觉效果。
pub(crate) fn pan_by(dx: i32, dy: i32) {
    let Some((preview, rc, zoom, base)) = with_state(|s| {
        (
            s.preview,
            window::client_rect(s.preview.raw()),
            s.zoom,
            s.base,
        )
    }) else {
        return;
    };
    let (cw, ch) = ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
    // 每一步挪 1/12 屏，和缩放倍数无关（用户按的是"屏"的直觉，不是像素）。
    let (step_x, step_y) = ((cw / 12).max(8), (ch / 12).max(8));
    if qlr_platform::image_layer::is_active(preview.raw()) {
        // 1.15.16：GPU 图片缩放时窗口不变大，`present_offset` 的偏移是**相对居中**的：
        // 0 = 居中，±(放大后的图 − 视口)/2 = 贴两边。旧的 0..bw−cw 语义只适合 GDI 的
        // “从左上角裁”，这里要允许向上/向左移。
        let (bw, bh) = base
            .map(|(w, h)| {
                (
                    (w as f32 * zoom).round() as i32,
                    (h as f32 * zoom).round() as i32,
                )
            })
            .unwrap_or((
                scaled(cw as u32, zoom) as i32,
                scaled(ch as u32, zoom) as i32,
            ));
        let avail_h = (ch - chrome_inset()).max(1);
        let max_x = ((bw - cw) / 2).max(0);
        let max_y = ((bh - avail_h) / 2).max(0);
        with_state(|s| {
            s.pan.0 = (s.pan.0 + dx * step_x).clamp(-max_x, max_x);
            s.pan.1 = (s.pan.1 + dy * step_y).clamp(-max_y, max_y);
        });
    } else {
        with_state(|s| {
            let (bw, bh) = (
                scaled(cw as u32, zoom) as i32,
                scaled(ch as u32, zoom) as i32,
            );
            s.pan.0 = (s.pan.0 + dx * step_x).clamp(0, (bw - cw).max(0));
            s.pan.1 = (s.pan.1 + dy * step_y).clamp(0, (bh - ch).max(0));
        });
    }
    window::invalidate(preview.raw());
    log_info!(
        SCOPE,
        "PAN {:?} zoom={zoom:.2}",
        with_state(|s| s.pan).unwrap_or((0, 0))
    );
}

/// 连续纵向滚动：鼠标滚轮（按像素）。是 flow 内容就恒 return true（吃掉滚轮以免翻页）。
fn flow_scroll_by(notches: isize) -> bool {
    if !is_flow_view() {
        return false;
    }
    if notches == 0 {
        return true;
    }
    let step = notches as f64 * 120.0; // 一格约 120px
    with_state(|s| {
        let max = (s.flow_total - s.flow_view).max(0.0);
        // 与文本/表格方向一致：滚轮往上（notches>0）= 看上面的内容 = flow_y 减小。
        // （原来写成 `+ step`，方向反了，用户实测"滚轮逻辑反了"。）
        s.flow_y = (s.flow_y - step).clamp(0.0, max);
    });
    if let Some(preview) = preview_raw() {
        window::invalidate(preview);
    }
    true
}

/// 连续纵向滚动：PageUp/Down = 按约一屏滚动。`delta>0` 向下。
fn flow_scroll_screen(delta: isize) {
    with_state(|s| {
        let max = (s.flow_total - s.flow_view).max(0.0);
        let step = (s.flow_view * 0.9).max(120.0);
        s.flow_y = (s.flow_y + delta as f64 * step).clamp(0.0, max);
    });
    if let Some(preview) = preview_raw() {
        window::invalidate(preview);
    }
}

/// 连续纵向滚动：跳到第 `page`（1 基）页 → 让该页顶对齐视口顶。
fn flow_goto_page(hwnd: HWND, page: usize) {
    let content = super::chrome::frame(hwnd).content;
    let Some(canvas) = get_content() else { return };
    let offset = match canvas.as_ref() {
        Canvas::Document(doc) => window::docx_page_offset(doc, content, page.saturating_sub(1)),
        Canvas::Presentation(doc) => {
            window::pptx_slide_offset(doc, content, page.saturating_sub(1))
        }
        // PDF（#1）：连续纵向滚动里跳页 = 让目标页顶对齐视口顶。
        Canvas::Bitmap(b) => {
            let n = with_state(|s| s.pages).flatten().unwrap_or(1);
            if n <= 1 {
                return;
            }
            window::pdf_page_offset(b.width, b.height, n, content, page.saturating_sub(1))
        }
        _ => return,
    };
    with_state(|s| {
        let max = (s.flow_total - s.flow_view).max(0.0);
        s.flow_y = (offset as f64).clamp(0.0, max);
        s.page = page.saturating_sub(1);
    });
    window::invalidate(hwnd);
}

/// 在当前文档里翻 delta 页（目前只有 PDF 有页的概念）。
pub(crate) fn step_page(delta: isize) {
    // 文档/幻灯片 连续纵向滚动：PageUp/Down = 按一屏滚动（不是整页翻转）。
    if is_flow_view() {
        flow_scroll_screen(delta);
        return;
    }
    let Some((preview, path, pages, page)) =
        with_state(|s| (s.preview, s.last_path.clone(), s.pages, s.page))
    else {
        return;
    };
    let Some(pages) = pages.filter(|n| *n > 1) else {
        return;
    };
    let Some(path) = path else { return };
    let target = (page as isize + delta).clamp(0, pages as isize - 1) as usize;
    if target == page {
        log_debug!(SCOPE, "已经在第 {} 页，忽略翻页", page + 1);
        return;
    }
    with_state(|s| {
        s.page = target;
        // 换页从页顶看起（滚轮滚到页底再往下滚就翻页，1.0.3）。
        s.pan = (0, 0);
        // 表格（1.9.0）：这里的"翻页"就是切工作表，新表必须从左上角看起。
        s.sheet_scroll = (0, 0);
    });

    // docx（1.10.0）：整篇模型已经在内存里，翻页只要改页码重画即可——
    // 不必再投一次渲染任务把整篇重新解析一遍（那会白花十几毫秒还会闪一下）。
    if matches!(
        get_content().as_deref(),
        Some(Canvas::Document(_) | Canvas::Presentation(_))
    ) {
        window::invalidate(preview.raw());
        log_info!(SCOPE, "PAGE {}/{}（文档翻页）", target + 1, pages);
        return;
    }

    let (width, height) = view_size(preview.raw());
    request_render(&path, width, height, target);

    // 1.0.8 修"翻页频闪"：以前这里立刻把内容改成占位文字再 invalidate，
    // 新位图回来之前窗口就闪一下白底+文字。现在**什么都不动**——旧的一页继续留在
    // 屏幕上，等 `on_render_done` 拿到新页再整帧换掉（顶部页码也一起更新）。
    log_info!(SCOPE, "PAGE {}/{}", target + 1, pages);
}

/// 跳到第 `page` 页（1 基，越界会被夹住）。
pub(crate) fn goto_page(page: usize) {
    let (preview, path, pages) = match with_state(|s| (s.preview, s.last_path.clone(), s.pages)) {
        Some(triple) => triple,
        None => return,
    };
    // 文档/幻灯片 连续纵向滚动：页码框跳转 = 把目标页顶对齐到视口顶部。
    if is_flow_view() {
        let total = pages.unwrap_or(1).max(1);
        flow_goto_page(preview.raw(), page.clamp(1, total));
        return;
    }
    let (Some(path), Some(total)) = (path, pages) else {
        return;
    };
    let target = page.clamp(1, total);
    let changing = with_state(|s| {
        let changed = s.page + 1 != target;
        s.page = target - 1;
        s.pan = (0, 0);
        s.zoom_preview = false;
        changed
    })
    .unwrap_or(false);
    if !changing {
        return;
    }
    // docx（1.10.0）：同上，文档翻页直接重画，不重新解析。
    if matches!(
        get_content().as_deref(),
        Some(Canvas::Document(_) | Canvas::Presentation(_))
    ) {
        window::invalidate(preview.raw());
        log_info!(SCOPE, "PAGE {}/{}（文档跳转）", target, total);
        return;
    }
    let (width, height) = view_size(preview.raw());
    request_render(&path, width, height, target - 1);
    window::invalidate(preview.raw());
    log_info!(SCOPE, "PAGE {}/{}（跳转）", target, total);
}

/// 退出页码编辑模式（`submit` 为真时先按输入内容跳页）。
pub(crate) fn finish_page_edit(submit: bool) {
    let text = with_state(|s| s.page_edit.take()).flatten();
    hotkey::set_capture_digits(false);
    let Some(text) = text else { return };
    if submit && let Ok(page) = text.trim().parse::<usize>() {
        goto_page(page);
    }
    if let Some(preview) = with_state(|s| s.preview) {
        window::invalidate(preview.raw());
    }
}

/// 页码输入模式下的按键（数字/退格/回车/Esc）。返回 `true` 表示这个键被吃掉了。
///
/// 为什么要单独处理：预览窗是 `WS_EX_NOACTIVATE`，永远拿不到键盘焦点，
/// 数字键是 `WH_KEYBOARD_LL` 钩子转进来的（`hotkey::set_capture_digits`）。
pub(crate) fn page_edit_key(vk: usize) -> bool {
    let digit = match vk as u32 {
        0x30..=0x39 => Some((vk as u32 - 0x30) as u8),
        0x60..=0x69 => Some((vk as u32 - 0x60) as u8),
        _ => None,
    };
    if let Some(digit) = digit {
        with_state(|s| {
            if let Some(text) = s.page_edit.as_mut()
                && text.len() < 6
            {
                text.push(char::from(b'0' + digit));
            }
        });
    } else {
        match vk as u32 {
            0x08 => {
                with_state(|s| {
                    if let Some(text) = s.page_edit.as_mut() {
                        text.pop();
                    }
                });
            }
            0x0D => {
                finish_page_edit(true);
                return true;
            }
            0x1B => {
                finish_page_edit(false);
                return true;
            }
            _ => return false,
        }
    }
    if let Some(preview) = with_state(|s| s.preview) {
        window::invalidate(preview.raw());
    }
    true
}

/// 空格热键命中（由钩子线程 `PostMessage` 过来，跑在 UI 线程上，所以能安全调 COM）。
///
/// `vk` = 虚拟键码，`pressed_at` 是钩子按下时记的 tick（`GetTickCount`），
/// 用来量"钩子 → 到手"这段延迟——它应该是个位数毫秒，涨上去说明 UI 线程被什么阻塞了。
pub(crate) fn on_hotkey(vk: usize, pressed_at: u32) {
    // 真实空格/翻页键从钩子线程过来，不经过 `apply_request`，延迟起点要在这里重置。
    begin_request();
    // 对比模式：查看类动作（翻页/缩放/平移/复制/页码输入/音频）作用于"光标所在预览窗"，
    // 打开/收起（空格）始终作用于"驱动窗"——两者在对比模式下可能不是同一个窗口。
    let look = preview_under_cursor().or_else(driver);
    let handled = match look {
        Some(key) => with_session(key, || on_hotkey_view(vk, pressed_at)),
        None => on_hotkey_view(vk, pressed_at),
    };
    if handled {
        return;
    }
    // 剩下的是"打开/收起"（空格）：交给驱动窗。
    match driver() {
        Some(key) => with_session(key, || on_hotkey_toggle(vk, pressed_at)),
        None => on_hotkey_toggle(vk, pressed_at),
    }
}

/// 查看类动作（作用于光标所在窗）。返回 true 表示已处理。
fn on_hotkey_view(vk: usize, pressed_at: u32) -> bool {
    let _ = pressed_at;
    // 页码输入（1.0.9）：预览窗没有键盘焦点，数字键是钩子转发过来的。
    if with_state(|s| s.page_edit.is_some()).unwrap_or(false) && page_edit_key(vk) {
        return true;
    }
    // 音频/视频：空格 或 P = 播放/暂停（1.15.9 起空格不再关窗），左右键按设置步长快退/快进，
    // 上下键按设置步长调音量。
    if playback_active() {
        match vk as u32 {
            0x20 | 0x50 => {
                // 空格：如果资源管理器里选中的已经是别的文件，交给下面的"打开/切换"逻辑，
                // 否则视频一开就永远切不走（用户反馈"切换视频显示不出来"）。
                if vk == 0x20 && video_selected_differs() {
                    return false;
                }
                playback_toggle();
                return true;
            }
            0x25 => {
                playback_seek(-seek_step_ms());
                return true;
            }
            0x27 => {
                playback_seek(seek_step_ms());
                return true;
            }
            // 上下方向键：调音量。播放态下不参与平移，吃掉这两个键。
            0x26 => {
                playback_volume(volume_step());
                return true;
            }
            0x28 => {
                playback_volume(-volume_step());
                return true;
            }
            _ => {}
        }
    }
    // 翻页键（PageDown/PageUp/右/左）：钩子只旁听不吞，走到这里就直接翻页。
    if let Some(delta) = page_delta_for(vk) {
        turn_page(delta);
        return true;
    }
    match vk as u32 {
        // Ctrl+C（1.9.4）：复制选中的单元格。必须放在方向键/缩放之前。
        0x43 => {
            if let Some(preview) = preview_raw() {
                // 1.15.6：文本预览优先复制选中文字/全文，其余（表格）回退到单元格复制。
                if !textsel::copy_command(preview) {
                    sheet_copy_selection(preview);
                }
            }
            return true;
        }
        // + / = 放大，- 缩小，0 复位；上下方向键纵向平移（放大后才有意义）。
        0xBB | 0x6B => {
            set_zoom(1.25);
            return true;
        }
        0xBD | 0x6D => {
            set_zoom(0.8);
            return true;
        }
        0x30 | 0x60 => {
            zoom_reset();
            return true;
        }
        0x28 => {
            // 表格（1.9.0）：一行一行挪，和 Excel 的手感一致；不是表格时落到文本/位图分支。
            if !sheet_scroll_by(0, qlr_core::sheet::DEFAULT_ROW_HEIGHT as i32) && !scroll_text_by(1)
            {
                pan_by(0, 1);
            }
            return true;
        }
        0x26 => {
            if !sheet_scroll_by(0, -(qlr_core::sheet::DEFAULT_ROW_HEIGHT as i32))
                && !scroll_text_by(-1)
            {
                pan_by(0, -1);
            }
            return true;
        }
        _ => {}
    }
    false
}

/// 资源管理器当前选中的文件，是否已经不是正在预览的那个视频。
///
/// 空选区返回 false（= 视为没变）：视频预览里空格只做播放/暂停，要关闭只能用顶栏 ×。
/// 空选区时若当"已变"放行，空格会掉到 `on_hotkey_toggle` 的 visible 分支把视频窗关掉
/// （1.15.13 回归，用户 12-18 反馈"视频预览后空格会关闭预览"）。
fn video_selected_differs() -> bool {
    let Some(cur) = with_state(|s| s.last_path.clone()).flatten() else {
        return false;
    };
    selection::current_selection()
        .first()
        .map(|p| p.as_path() != cur.as_path())
        .unwrap_or(false)
}

/// 打开/收起（空格）：作用于驱动窗。
fn on_hotkey_toggle(vk: usize, pressed_at: u32) {
    // 1.15.9：视频预览里空格已改为播放/暂停；按用户要求"只能点击 × 关闭窗口"，
    // 其它键（Esc 等）不再收起视频窗，避免误关。
    // 视频正在放、并且资源管理器选中的还是同一个文件时，空格只做播放/暂停；
    // 选中项已经换成别的文件时放行到下面的 toggle，让空格能切换预览。
    if playback_active()
        && with_state(|s| s.video.is_some() || s.mpv.is_some()).unwrap_or(false)
        && !video_selected_differs()
    {
        log_info!(SCOPE, "HOTKEY vk=0x{:02X} 视频预览中：仅顶栏 × 可关闭", vk);
        return;
    }
    // 空格键在"窗口开着"时永远是收起当前预览（对齐 QuickLook 手感）；
    // 这条必须在选区查询之前判，否则资源管理器选中项一变就会跳到别的文件（m07902）。
    if with_state(|s| s.visible).unwrap_or(false) {
        if close_blocked("空格") {
            return;
        }
        hide_preview();
        return;
    }
    let now = window::now_ms();
    let hook_to_handler = now.wrapping_sub(pressed_at);
    let found = selection::current_selection_for_hotkey();
    log_info!(
        SCOPE,
        "HOTKEY vk=0x{:02X} fg={} hook_to_handler={}ms {}",
        vk,
        hotkey::foreground_class().unwrap_or_else(|| "(无)".to_string()),
        hook_to_handler,
        found.summary()
    );
    match found.first().cloned() {
        Some(path) => toggle(Some(path)),
        None => {
            // 没有选中项：窗口开着就当"再按一次空格收起"；否则**把空格还回去**。
            if with_state(|s| s.visible).unwrap_or(false) {
                if !close_blocked("空格") {
                    hide_preview();
                }
            } else {
                log_debug!(SCOPE, "热键命中但没有选中项，重放按键让系统继续处理");
                hotkey::replay(vk as u32);
            }
        }
    }
}
