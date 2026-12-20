//! 悬停卡片的「内容像素」：用我们自己的渲染器现画一张（1.15.17）。
//!
//! 背景：文件夹悬停卡片原来只有图片有内容（Shell 的缩略图处理器），文本/代码/
//! Markdown/PDF/表格悬停上去是一片空白（`SIIGBF_THUMBNAILONLY` 明确告诉我们
//! "没有缩略图"）。用户的要求是「预览的内容只需要内容」，所以我们不再等 Shell，
//! 自己按扩展名挑渲染器画一张小图：
//!
//! | 类型 | 取像素的方式 | 典型耗时 |
//! |---|---|---|
//! | txt / log / ini / 源码 | `text` / `code` 解析 → [`window::text_snapshot`] 画前几行 | 1–3 ms |
//! | md | `markdown` 解析 → 同上（标题加粗、引用灰） | 1–3 ms |
//! | html | `html` 解析 → 同上 | 2–5 ms |
//! | pdf | `pdf::render_page` 第一页（PDFium 直接出 BGRA） | 2–5 ms |
//! | svg | `svg::render` 白底栅格化 | 1–5 ms |
//! | xlsx / xls | `sheet::parse_sheet` → [`window::sheet_snapshot`] 画表头 + 前几行 | 5–30 ms |
//! | 其他（docx/pptx/视频/音频/目录） | 交回 Shell（拿不到就没有卡片） | — |
//!
//! 为什么放在 `qlr-app`：`qlr-platform` 不依赖 `qlr-render`（AGENTS 第 3 节），
//! 而"哪个格式用哪个渲染器"只有这一层同时看得见两边。平台侧只留一个注册钩子
//! （[`qlr_platform::thumbnail::set_card_shot`]），UI 线程完全不碰这些工作——
//! 全部发生在 `thumbnail::request` 起的后台线程里。

use std::path::Path;

use qlr_core::format::{Kind, kind_for_path};
use qlr_platform::thumbnail::Thumb;
use qlr_platform::window;

const SCOPE: &str = "cardshot";

/// 渲染器画出来的最大边长上限（像素）。
///
/// 卡片内容区在 150% DPI 下也就 306×216，超过这个数纯属浪费（PDF 渲染是纯 CPU
/// 光栅化，A4 全文渲染一页要几十毫秒）。这里给一个宽松上限，够 200% DPI 用。
const MAX_SIDE: u32 = 512;

/// 注册进 `thumbnail` 的钩子实现：给一张卡片画内容，画不出就 `None`。
pub(crate) fn card_shot(path: &Path, _size: i32) -> Option<Thumb> {
    let started = std::time::Instant::now();
    let (inner_w, inner_h) = window::thumb_card_inner_size();
    let w = (inner_w.max(1) as u32).min(MAX_SIDE);
    let h = (inner_h.max(1) as u32).min(MAX_SIDE);
    let kind = kind_for_path(path);
    let shot = match kind {
        Kind::Pdf => {
            let canvas = qlr_render::pdf::render_page(path, 0, w, h).ok()?;
            bitmap_thumb(canvas)
        }
        Kind::Svg => bitmap_thumb(qlr_render::svg::render(path, w, h)?),
        Kind::Markdown => text_thumb(qlr_render::markdown::render(path, true).ok()?, w, h),
        Kind::Html => text_thumb(qlr_render::html::render(path, true).ok()?, w, h),
        Kind::Text if qlr_render::code::is_code(path) => {
            text_thumb(qlr_render::code::render(path, true).ok()?, w, h)
        }
        Kind::Text => text_thumb(qlr_render::text::render(path, true).ok()?, w, h),
        Kind::Sheet => {
            let doc = qlr_render::sheet::parse_sheet(path).ok()?;
            let (pw, ph, px) = window::snapshot::sheet_snapshot(&doc, w, h)?;
            Thumb::from_bgra(pw as i32, ph as i32, px)
        }
        // 图片走 Shell（它认得 HEIC/RAW 这类我们不一定支持的编码）；
        // docx/pptx/视频/音频/目录一律不自己画：要么重，要么画出来也看不懂。
        _ => None,
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let ms = started.elapsed().as_millis();
    match &shot {
        Some(t) => qlr_core::log_debug!(
            SCOPE,
            "CARD {} {} {}x{} {ms}ms",
            name,
            kind.name(),
            t.w,
            t.h
        ),
        None => qlr_core::log_debug!(SCOPE, "CARD {} {} 不自己画（{ms}ms）", name, kind.name()),
    }
    shot
}

/// 位图类（PDF/SVG）直接搬像素。
fn bitmap_thumb(canvas: qlr_render::Canvas) -> Option<Thumb> {
    let qlr_render::Canvas::Bitmap(b) = canvas else {
        return None;
    };
    Thumb::from_bgra(b.width as i32, b.height as i32, b.bgra)
}

/// 文本类（txt/代码/md/html）：把 `TextDoc` 摊平成平台层认识的形状再画。
///
/// 样式码约定（与 `window::text_snapshot` 对齐）：0=正文，1=标题（加粗），2=弱化（灰）。
fn text_thumb(canvas: qlr_render::Canvas, w: u32, h: u32) -> Option<Thumb> {
    let qlr_render::Canvas::Text(doc) = canvas else {
        return None;
    };
    if doc.lines.is_empty() {
        // 空文件不出卡片：一张纯白小框比不上什么都不弹（#1：也不要拿空切片去 DrawTextW）。
        return None;
    }
    let styles: Option<Vec<u8>> = doc
        .styles
        .as_ref()
        .map(|s| s.iter().map(|st| style_code(*st)).collect());
    let (pw, ph, px) =
        window::snapshot::text_snapshot(&doc.lines, styles.as_deref(), doc.spans.is_some(), w, h)?;
    Thumb::from_bgra(pw as i32, ph as i32, px)
}

/// 行样式 → 快照样式码。
fn style_code(style: qlr_render::LineStyle) -> u8 {
    use qlr_render::LineStyle as S;
    match style {
        S::Heading1 | S::Heading2 | S::Heading3 => 1,
        S::Code | S::Quote | S::Rule => 2,
        S::Normal | S::List | S::Table => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_codes_match_snapshot_contract() {
        use qlr_render::LineStyle as S;
        assert_eq!(style_code(S::Normal), 0);
        assert_eq!(style_code(S::List), 0);
        assert_eq!(style_code(S::Table), 0);
        assert_eq!(style_code(S::Heading1), 1);
        assert_eq!(style_code(S::Heading3), 1);
        assert_eq!(style_code(S::Code), 2);
        assert_eq!(style_code(S::Quote), 2);
        assert_eq!(style_code(S::Rule), 2);
    }
}
