//! 文本预览的鼠标选中与复制（1.15.6）。
//!
//! 纯文本（txt / log / md / csv …）走 `paint_styled` 的“可视行”通道：一行原文可能被
//! 折成好几条可视行，而且折行时会吞掉断点两侧的空白。为了让“拖选一段再 Ctrl+C”复制到
//! **原文**（而不是折行拼起来的近似串），这里在每次绘制纯文本时把“可视行 ↔ 原文字符”
//! 的映射（[`TextGeom`]）存进 `State`，鼠标选区记录的是「可视行下标 + 行内字符下标」，
//! 复制时再按源行归并、回到 `Canvas::Text::lines` 取原始子串。
//!
//! 范围：只有纯文本这条通道支持字符级选中；代码（`spans`）、HTML 富文本（`runs`）、
//! docx / pptx 走各自绘制通道，不在本模块范围（它们的 Ctrl+C 仍然只复制整篇兜底）。

use super::*;

/// 一条可视行在「原始行」里的位置。
#[derive(Clone, Debug)]
pub(crate) struct GeomRow {
    /// 原始逻辑行下标（`Canvas::Text::lines[i]`）。
    pub(crate) source_line: usize,
    /// 这条可视行在该原始行里的起始**字符**下标（unicode scalar）。
    pub(crate) char_start: usize,
    /// 这条可视行显示的字符数（不含末尾补的 `…`）。
    pub(crate) char_len: usize,
    /// 该行文本样式（与绘制时同一套 `TextStyle`，量宽用）。
    pub(crate) style: window::TextStyle,
}

/// 一次绘制留下的文本几何快照（1.15.6）。
#[derive(Clone, Debug)]
pub(crate) struct TextGeom {
    /// 内容区矩形（客户区坐标）。
    pub(crate) content: RECT,
    /// 第一条正文可视行的顶边 y（已含状态行偏移与顶部留白）。
    pub(crate) text_top: i32,
    /// 文字左边界（与 `paint_doc_with` 的 text_left 一致）。
    pub(crate) text_left: i32,
    /// 行高。
    pub(crate) line_height: i32,
    /// 可见的正文可视行（不含状态行）。
    pub(crate) body_rows: Vec<GeomRow>,
}

/// 文本选区（1.15.6）：body 行下标 + 行内字符下标。`anchor` 与 `focus` 构成选区，允许反向选择。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TextSel {
    pub(crate) anchor: (usize, usize),
    pub(crate) focus: (usize, usize),
}

impl TextSel {
    /// 归一化成 `(row_start, ch_start, row_end, ch_end)`，保证 start <= end。
    pub(crate) fn normalized(self) -> (usize, usize, usize, usize) {
        let (a, b) = (self.anchor, self.focus);
        if a.0 < b.0 || (a.0 == b.0 && a.1 <= b.1) {
            (a.0, a.1, b.0, b.1)
        } else {
            (b.0, b.1, a.0, a.1)
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        let (rs, cs, re, ce) = self.normalized();
        rs == re && cs == ce
    }

    /// 转成平台层绘制用的 [`window::TextSel`]（顺便加上状态行偏移）。
    pub(crate) fn to_window(self, status_offset: usize) -> window::TextSel {
        let (rs, cs, re, ce) = self.normalized();
        window::TextSel {
            row_start: rs + status_offset,
            ch_start: cs,
            row_end: re + status_offset,
            ch_end: ce,
        }
    }
}

/// 取 `s` 里第 `n` 个字符的字节下标（超出则返回长度）。
fn byte_at_char(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map(|(i, _)| i).unwrap_or(s.len())
}

/// 按**字符**下标切片。
fn slice_chars(s: &str, start: usize, end: usize) -> &str {
    let sb = byte_at_char(s, start);
    let eb = byte_at_char(s, end);
    if sb >= eb {
        return "";
    }
    &s[sb..eb]
}

/// 某条可视行对应的显示文本（从原始行按字符区间切片）。
fn row_text<'a>(lines: &'a [String], row: &GeomRow) -> &'a str {
    match lines.get(row.source_line) {
        Some(line) => slice_chars(line, row.char_start, row.char_start + row.char_len),
        None => "",
    }
}

/// 借出当前文本内容的原始行（不是文本内容则返回 `None`）。
fn with_text_lines<R>(f: impl FnOnce(&[String]) -> R) -> Option<R> {
    let content = get_content()?;
    match content.as_ref() {
        Canvas::Text(doc) => Some(f(&doc.lines)),
        _ => None,
    }
}

/// 把 `(x, y)` 命中到 `(body_row, char)`。y 落在正文行之下时贴到末行末字符。
fn hit_in_geom(hwnd: HWND, geom: &TextGeom, x: i32, y: i32) -> Option<(usize, usize)> {
    let n = geom.body_rows.len();
    if n == 0 {
        return None;
    }
    let lh = geom.line_height.max(1);
    if y < geom.text_top {
        return None;
    }
    let bottom = geom.text_top + (n as i32) * lh;
    let row = if y >= bottom {
        n - 1
    } else {
        (((y - geom.text_top) / lh) as usize).min(n - 1)
    };
    let geom_row = &geom.body_rows[row];
    if y >= bottom {
        return Some((row, geom_row.char_len));
    }
    let ch = char_at_x(hwnd, geom, geom_row, x)
        .unwrap_or(0)
        .min(geom_row.char_len);
    Some((row, ch))
}

/// 在一条可视行里，按前缀宽找到 `x` 对应的字符下标。
fn char_at_x(hwnd: HWND, geom: &TextGeom, row: &GeomRow, x: i32) -> Option<usize> {
    let measurer = window::Measurer::new(hwnd)?;
    with_text_lines(|lines| {
        let text = row_text(lines, row);
        let target = x - geom.text_left;
        let bounds: Vec<usize> = text
            .char_indices()
            .map(|(b, _)| b)
            .chain(std::iter::once(text.len()))
            .collect();
        let mut prev_w = 0i32;
        for ci in 0..bounds.len().saturating_sub(1) {
            let w = measurer.width_styled(row.style, &text[..bounds[ci + 1]]) as i32;
            if geom.text_left + w >= x {
                let mid = prev_w + (w - prev_w) / 2;
                return if target <= mid { ci } else { ci + 1 };
            }
            prev_w = w;
        }
        text.chars().count()
    })
}

/// 左键按下：落在正文行范围内就接管为“开始选字”，否则返回 false 让左键继续拖窗口。
pub(crate) fn click_start(hwnd: HWND, lparam: LPARAM) -> bool {
    let Some(geom) = with_state(|s| s.text_geom.clone()).flatten() else {
        return false;
    };
    if geom.body_rows.is_empty() {
        return false;
    }
    let (x, y) = client_xy(lparam);
    let lh = geom.line_height.max(1);
    let bottom = geom.text_top + (geom.body_rows.len() as i32) * lh;
    if y < geom.text_top || y >= bottom {
        return false;
    }
    if x < geom.content.left || x > geom.content.right {
        return false;
    }
    let Some((row, ch)) = hit_in_geom(hwnd, &geom, x, y) else {
        return false;
    };
    with_state(|s| {
        s.text_sel = Some(TextSel {
            anchor: (row, ch),
            focus: (row, ch),
        });
        s.text_dragging = true;
    });
    window::set_capture(hwnd);
    window::invalidate(hwnd);
    true
}

/// 拖动中：更新选区焦点。正在拖字时一律返回 true（吞掉，避免变回拖窗口）。
pub(crate) fn drag_move(hwnd: HWND, lparam: LPARAM) -> bool {
    if !with_state(|s| s.text_dragging).unwrap_or(false) {
        return false;
    }
    let Some(geom) = with_state(|s| s.text_geom.clone()).flatten() else {
        return true;
    };
    let (x, y) = client_xy(lparam);
    if let Some((row, ch)) = hit_in_geom(hwnd, &geom, x, y) {
        with_state(|s| {
            if let Some(sel) = s.text_sel.as_mut() {
                sel.focus = (row, ch);
            }
        });
        window::invalidate(hwnd);
    }
    true
}

/// 左键抬起：结束选字。空选区（单击没拖）直接清掉，避免留一个看不见的锚点。
pub(crate) fn drag_end(hwnd: HWND) -> bool {
    let dragging = with_state(|s| {
        let d = s.text_dragging;
        s.text_dragging = false;
        d
    })
    .unwrap_or(false);
    if !dragging {
        return false;
    }
    with_state(|s| {
        if s.text_sel.map(|t| t.is_empty()).unwrap_or(false) {
            s.text_sel = None;
        }
    });
    window::release_capture();
    window::invalidate(hwnd);
    true
}

/// 清掉选区（滚动 / 换内容 / 缩放时调用，否则行号映射会错位）。
pub(crate) fn clear() {
    with_state(|s| {
        s.text_sel = None;
        s.text_dragging = false;
    });
}

/// 按选区从原文取子串：跨折行归并同一源行、跨源行用 `\n` 连接。
fn build_selected_text(lines: &[String], body_rows: &[GeomRow], sel: TextSel) -> String {
    if sel.is_empty() {
        return String::new();
    }
    let (rs, cs, re, ce) = sel.normalized();
    let n = body_rows.len();
    if n == 0 || rs >= n {
        return String::new();
    }
    let re = re.min(n - 1);
    let mut segments: Vec<(usize, usize, usize)> = Vec::new();
    for r in rs..=re {
        let Some(g) = body_rows.get(r) else {
            continue;
        };
        let lo = (if r == rs { cs } else { 0 }).min(g.char_len);
        let hi = (if r == re { ce } else { g.char_len }).min(g.char_len);
        if hi < lo {
            continue;
        }
        let abs_start = g.char_start + lo;
        let abs_end = g.char_start + hi;
        if let Some(last) = segments.last_mut() {
            if last.0 == g.source_line {
                last.1 = last.1.min(abs_start);
                last.2 = last.2.max(abs_end);
                continue;
            }
        }
        segments.push((g.source_line, abs_start, abs_end));
    }
    let mut out = String::new();
    for (i, (src, s, e)) in segments.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if let Some(line) = lines.get(*src) {
            out.push_str(slice_chars(line, *s, *e));
        }
    }
    out
}

/// 当前选区对应的原文（无选区返回 `None`）。
fn selection_text() -> Option<String> {
    let sel = with_state(|s| s.text_sel).flatten()?;
    if sel.is_empty() {
        return None;
    }
    let geom = with_state(|s| s.text_geom.clone()).flatten()?;
    let content = get_content()?;
    let Canvas::Text(doc) = content.as_ref() else {
        return None;
    };
    Some(build_selected_text(&doc.lines, &geom.body_rows, sel))
}

/// 整篇文本（纯文本内容才有）。
fn whole_text() -> Option<String> {
    let content = get_content()?;
    match content.as_ref() {
        Canvas::Text(doc) => Some(doc.lines.join("\n")),
        _ => None,
    }
}

/// Ctrl+C 的统一入口：有选区复制选区，纯文本无选区复制全文，否则返回 false 让调用方回退到表格复制。
pub(crate) fn copy_command(hwnd: HWND) -> bool {
    if let Some(text) = selection_text() {
        if !text.is_empty() {
            if clipboard::set_text(&text) {
                show_toast(hwnd, "已复制选中内容");
            }
            return true;
        }
    }
    if let Some(text) = whole_text() {
        if !text.is_empty() && clipboard::set_text(&text) {
            show_toast(hwnd, "已复制全文");
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom_row(source_line: usize, char_start: usize, char_len: usize) -> GeomRow {
        GeomRow {
            source_line,
            char_start,
            char_len,
            style: window::TextStyle::Normal,
        }
    }

    #[test]
    fn text_sel_normalizes_backwards() {
        let s = TextSel {
            anchor: (3, 5),
            focus: (1, 2),
        };
        assert_eq!(s.normalized(), (1, 2, 3, 5));
        assert!(
            TextSel {
                anchor: (1, 2),
                focus: (1, 2)
            }
            .is_empty()
        );
        assert!(
            !TextSel {
                anchor: (1, 2),
                focus: (1, 3)
            }
            .is_empty()
        );
    }

    #[test]
    fn build_selected_text_single_line() {
        let lines = vec!["hello world".to_string()];
        let rows = vec![geom_row(0, 0, 11)];
        let sel = TextSel {
            anchor: (0, 0),
            focus: (0, 5),
        };
        assert_eq!(build_selected_text(&lines, &rows, sel), "hello");
    }

    #[test]
    fn build_selected_text_merges_wrapped_rows_of_one_source_line() {
        // 源行 "abcdef" 折成两可视行 "abc" / "def"（char_start 0 和 3）。
        let lines = vec!["abcdef".to_string()];
        let rows = vec![geom_row(0, 0, 3), geom_row(0, 3, 3)];
        let sel = TextSel {
            anchor: (0, 1),
            focus: (1, 2),
        };
        // 跨折行应拼回原文 "bcde"，而不是 "bc\nde"。
        assert_eq!(build_selected_text(&lines, &rows, sel), "bcde");
    }

    #[test]
    fn build_selected_text_across_lines_joins_newline() {
        let lines = vec!["one".to_string(), "two".to_string()];
        let rows = vec![geom_row(0, 0, 3), geom_row(1, 0, 3)];
        let sel = TextSel {
            anchor: (0, 1),
            focus: (1, 2),
        };
        assert_eq!(build_selected_text(&lines, &rows, sel), "ne\ntw");
    }
}
