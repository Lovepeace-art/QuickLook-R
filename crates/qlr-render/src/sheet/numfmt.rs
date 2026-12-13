//! 数字格式子系统：numFmtId / 自定义格式串 -> 单元格显示文本。
//! 纯函数、无 I/O，从 sheet.rs 拆出以控制单文件体量（见 docs/dev/CONVENTIONS.md）。

// ---------------------------------------------------------------------------
// 数字格式
// ---------------------------------------------------------------------------

/// 内建 numFmtId → 格式串。没列出来的（地区/特殊格式，27–36 / 50–58）退回 General。
fn builtin_code(id: u32) -> Option<&'static str> {
    match id {
        0 => Some("General"),
        1 => Some("0"),
        2 => Some("0.00"),
        3 => Some("#,##0"),
        4 => Some("#,##0.00"),
        5 => Some("\"$\"#,##0_);(\"$\"#,##0)"),
        6 => Some("\"$\"#,##0_);[Red](\"$\"#,##0)"),
        7 => Some("\"$\"#,##0.00_);(\"$\"#,##0.00)"),
        8 => Some("\"$\"#,##0.00_);[Red](\"$\"#,##0.00)"),
        9 => Some("0%"),
        10 => Some("0.00%"),
        11 => Some("0.00E+00"),
        12 => Some("# ?/?"),
        13 => Some("# ??/??"),
        14 => Some("m/d/yyyy"),
        15 => Some("d-mmm-yy"),
        16 => Some("d-mmm"),
        17 => Some("mmm-yy"),
        18 => Some("h:mm AM/PM"),
        19 => Some("h:mm:ss AM/PM"),
        20 => Some("h:mm"),
        21 => Some("h:mm:ss"),
        22 => Some("m/d/yyyy h:mm"),
        37 => Some("_(* #,##0_);_(* \\(#,##0\\);_(* \"-\"_);_(@_)"),
        38 => Some("_(\"$\"* #,##0_);_(\"$\"* \\(#,##0\\);_(\"$\"* \"-\"_);_(@_)"),
        39 => Some("_(* #,##0.00_);_(* \\(#,##0.00\\);_(* \"-\"??_);_(@_)"),
        40 => Some("_(\"$\"* #,##0.00_);_(\"$\"* \\(#,##0.00\\);_(\"$\"* \"-\"??_);_(@_)"),
        45 => Some("mm:ss"),
        46 => Some("[h]:mm:ss"),
        47 => Some("mm:ss.0"),
        48 => Some("##0.0E+0"),
        49 => Some("@"),
        _ => None,
    }
}

pub(crate) fn num_format(id: u32, custom: &[(u32, String)]) -> NumFormat {
    if let Some((_, code)) = custom.iter().find(|(cid, _)| *cid == id) {
        return NumFormat::parse(code);
    }
    match builtin_code(id) {
        Some(code) => NumFormat::parse(code),
        None => NumFormat::general(),
    }
}

/// 日期/时间格式的一个片段。
#[derive(Clone, Copy, Debug, PartialEq)]
enum DateTok {
    /// 年份，`1`/`2` 位（2 = `yy`，否则四位）
    Year(u8),
    /// 月份数字（1/2 位）
    Month(u8),
    /// `mmm`
    MonthShort,
    /// `mmmm`
    MonthLong,
    /// 日（1/2 位）
    Day(u8),
    WeekdayShort,
    WeekdayLong,
    /// 12 小时制的小时（1/2 位）
    Hour12(u8),
    /// 24 小时制的小时（1/2 位）
    Hour24(u8),
    Minute(u8),
    Second(u8),
    /// `ss.0` 的十分之一秒
    Tenths,
    AmPm,
    /// 还没判定是"月"还是"分"的 `m` 段
    MonthOrMinute(u8),
    Lit(char),
}

/// 数字格式里"数字部分"的最小描述。
#[derive(Clone, Debug, Default, PartialEq)]
struct NumberSpec {
    /// 小数位数（`0.00` → 2）
    decimals: u8,
    /// 千分位（`#,##0`）
    thousands: bool,
    /// `%` 个数（每个 ×100）
    percent: u8,
    scientific: bool,
    /// 数字前面的字面量（含货币符号、会计左括号）
    prefix: String,
    /// 数字后面的字面量（含 `%`、会计右括号）
    suffix: String,
}

/// 格式串的一个分区（`;` 分隔）。
#[derive(Clone, Debug, PartialEq)]
enum Section {
    General,
    Text,
    /// 整段没有数字占位符（比如会计格式的零值区 `"-"`）→ 直接输出字面量
    Literal(String),
    Number(NumberSpec),
    Date(Vec<DateTok>),
}

/// 一条完整的数字格式：正/负/零三个分区 + 文本区。
#[derive(Clone, Debug)]
pub(crate) struct NumFormat {
    pos: Section,
    neg: Section,
    zero: Section,
    /// 负数分区是格式串里自己写的（自带了括号或负号），不要再补 `-`
    neg_from_code: bool,
    /// 整条就是 General：数值可以直接拿原文（省一次格式化成 String）
    pub(crate) plain_general: bool,
}

impl NumFormat {
    pub(crate) fn general() -> Self {
        Self {
            pos: Section::General,
            neg: Section::General,
            zero: Section::General,
            neg_from_code: false,
            plain_general: true,
        }
    }

    pub(crate) fn parse(code: &str) -> Self {
        if code.trim().is_empty() {
            return Self::general();
        }
        let sections = split_sections(code);
        let first = sections.first().map(|s| parse_section(s));
        let pos = first.unwrap_or(Section::General);
        let neg_sec = sections.get(1).map(|s| parse_section(s));
        let zero_sec = sections.get(2).map(|s| parse_section(s));
        let neg_from_code = neg_sec.is_some();
        let neg = neg_sec.unwrap_or_else(|| pos.clone());
        let zero = zero_sec.unwrap_or_else(|| pos.clone());
        let plain_general = sections.len() == 1 && matches!(pos, Section::General);
        Self {
            pos,
            neg,
            zero,
            neg_from_code,
            plain_general,
        }
    }

    /// 数值 → 显示文本。
    pub(crate) fn render(&self, v: f64) -> String {
        let negative = v.is_sign_negative() && v != 0.0;
        let section = if v == 0.0 {
            &self.zero
        } else if negative {
            &self.neg
        } else {
            &self.pos
        };
        match section {
            Section::General | Section::Text => general_number(v),
            Section::Literal(lit) => lit.clone(),
            Section::Date(toks) => render_date(v, toks),
            Section::Number(spec) => {
                let mut out = spec.prefix.clone();
                if negative && !self.neg_from_code {
                    out.push('-');
                }
                out.push_str(&render_numeric_body(v, spec));
                out.push_str(&spec.suffix);
                out
            }
        }
    }
}

/// 按 `;` 切分区，但跳过引号里与 `[...]` 里的 `;`。
fn split_sections(code: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut in_bracket = false;
    let mut chars = code.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            '\\' => {
                cur.push(ch);
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            '[' if !in_quote => {
                in_bracket = true;
                cur.push(ch);
            }
            ']' if !in_quote => {
                in_bracket = false;
                cur.push(ch);
            }
            ';' if !in_quote && !in_bracket => out.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out
}

fn parse_section(code: &str) -> Section {
    let code = code.trim();
    if code.is_empty() {
        return Section::General;
    }
    if code.eq_ignore_ascii_case("general") {
        return Section::General;
    }
    if code == "@" {
        return Section::Text;
    }
    if looks_like_date(code) {
        return Section::Date(parse_date_tokens(code));
    }
    // 分数（`# ?/?`）不实现：按 General 输出小数，比输出 "0 /" 这种怪串强。
    if has_placeholder_slash(code) {
        return Section::General;
    }
    parse_number_section(code)
}

/// 判断格式串是不是日期/时间：**引号与 `[...]` 里的字母不算**。
///
/// 规则：出现 y/d/h/s 就是日期；只有 m 时要再确认"没有数字占位符"（`mmmm` 是月份名，
/// `#,##0` 不是月份）。
fn looks_like_date(code: &str) -> bool {
    let mut has_ydhs = false;
    let mut has_m = false;
    let mut has_placeholder = false;
    let bytes = code.as_bytes();
    let mut i = 0;
    let mut in_quote = false;
    while i < bytes.len() {
        let c = bytes.get(i).copied().unwrap_or(0);
        if c == b'"' {
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if in_quote {
            i += 1;
            continue;
        }
        match c {
            b'\\' | b'_' | b'*' => i += 2,
            b'[' => {
                i += 1;
                while i < bytes.len() && bytes.get(i) != Some(&b']') {
                    i += 1;
                }
                i += 1;
            }
            b'0' | b'#' | b'?' => {
                has_placeholder = true;
                i += 1;
            }
            _ => {
                match c.to_ascii_lowercase() {
                    b'y' | b'd' | b'h' | b's' => has_ydhs = true,
                    b'm' => has_m = true,
                    _ => {}
                }
                i += 1;
            }
        }
    }
    has_ydhs || (has_m && !has_placeholder)
}

/// 格式串里有没有"占位符之间的 `/`"（分数格式的特征）。
fn has_placeholder_slash(code: &str) -> bool {
    let mut seen_placeholder = false;
    let mut in_quote = false;
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes.get(i).copied().unwrap_or(0);
        if c == b'"' {
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if in_quote {
            i += 1;
            continue;
        }
        match c {
            b'\\' | b'_' | b'*' => i += 2,
            b'0' | b'#' | b'?' => {
                seen_placeholder = true;
                i += 1;
            }
            b'/' if seen_placeholder => return true,
            _ => i += 1,
        }
    }
    false
}

/// 解析"数字类"分区：把字面量拆到 prefix/suffix，把 `0`/`#`/`,`/`.`/`%`/`E+` 记成参数。
fn parse_number_section(code: &str) -> Section {
    let mut spec = NumberSpec::default();
    let mut seen_placeholder = false;
    let mut in_decimals = false;
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars.get(i).copied().unwrap_or(' ');
        match c {
            '"' => {
                i += 1;
                while i < chars.len() && chars.get(i) != Some(&'"') {
                    push_literal(
                        &mut spec,
                        seen_placeholder,
                        chars.get(i).copied().unwrap_or(' '),
                    );
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                if let Some(lit) = chars.get(i + 1).copied() {
                    push_literal(&mut spec, seen_placeholder, lit);
                }
                i += 2;
            }
            // `_x` = 留出一个字符的宽度；`*x` = 用 x 填充。两者都没有可见字面量。
            '_' | '*' => i += 2,
            '[' => {
                i += 1;
                let mut body = String::new();
                while i < chars.len() && chars.get(i) != Some(&']') {
                    body.push(chars.get(i).copied().unwrap_or(' '));
                    i += 1;
                }
                i += 1;
                // `[$$-409]` / `[$￥-804]` → 货币符号；`[Red]` / `[>=100]` / `[DBNum1]` → 丢
                for sym in currency_symbol(&body).chars() {
                    push_literal(&mut spec, seen_placeholder, sym);
                }
            }
            '0' | '#' | '?' => {
                seen_placeholder = true;
                if in_decimals {
                    spec.decimals = spec.decimals.saturating_add(1);
                }
                i += 1;
            }
            '.' => {
                if seen_placeholder {
                    in_decimals = true;
                } else {
                    push_literal(&mut spec, seen_placeholder, '.');
                }
                i += 1;
            }
            ',' => {
                if seen_placeholder && !in_decimals {
                    spec.thousands = true;
                } else if !seen_placeholder {
                    push_literal(&mut spec, seen_placeholder, ',');
                }
                i += 1;
            }
            '%' => {
                spec.percent = spec.percent.saturating_add(1);
                push_literal(&mut spec, seen_placeholder, '%');
                i += 1;
            }
            'E' | 'e' if matches!(chars.get(i + 1), Some('+' | '-')) => {
                spec.scientific = true;
                i += 2;
                while i < chars.len() && chars.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    i += 1;
                }
            }
            _ => {
                push_literal(&mut spec, seen_placeholder, c);
                i += 1;
            }
        }
    }
    if !seen_placeholder {
        // 整段没有数字占位符：纯字面量（会计格式的 `"-"` 零值区就是这种）。
        let lit = format!("{}{}", spec.prefix, spec.suffix);
        return Section::Literal(lit);
    }
    Section::Number(spec)
}

fn push_literal(spec: &mut NumberSpec, after_number: bool, ch: char) {
    if after_number {
        spec.suffix.push(ch);
    } else {
        spec.prefix.push(ch);
    }
}

/// `[$$-409]` → `$`；`[$￥-804]` → `￥`；`[$-409]` → 空；`[Red]` → 空。
pub(crate) fn currency_symbol(body: &str) -> String {
    let Some(rest) = body.strip_prefix('$') else {
        return String::new();
    };
    match rest.find('-') {
        Some(pos) => rest.get(..pos).unwrap_or("").to_string(),
        None => rest.to_string(),
    }
}

/// 解析日期/时间格式串 → 片段序列。
fn parse_date_tokens(code: &str) -> Vec<DateTok> {
    let upper = code.to_ascii_uppercase();
    let has_ampm = upper.contains("AM/PM") || upper.contains("A/P");
    let chars: Vec<char> = code.chars().collect();
    let mut toks: Vec<DateTok> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars.get(i).copied().unwrap_or(' ');
        match c {
            '"' => {
                i += 1;
                while i < chars.len() && chars.get(i) != Some(&'"') {
                    toks.push(DateTok::Lit(chars.get(i).copied().unwrap_or(' ')));
                    i += 1;
                }
                i += 1;
            }
            '\\' => {
                if let Some(lit) = chars.get(i + 1).copied() {
                    toks.push(DateTok::Lit(lit));
                }
                i += 2;
            }
            '_' | '*' => i += 2,
            '[' => {
                i += 1;
                let mut body = String::new();
                while i < chars.len() && chars.get(i) != Some(&']') {
                    body.push(chars.get(i).copied().unwrap_or(' '));
                    i += 1;
                }
                i += 1;
                let low = body.to_ascii_lowercase();
                match low.as_str() {
                    "h" | "hh" => toks.push(DateTok::Hour24(low.len().min(2) as u8)),
                    "m" | "mm" => toks.push(DateTok::Minute(low.len().min(2) as u8)),
                    "s" | "ss" => toks.push(DateTok::Second(low.len().min(2) as u8)),
                    // 颜色 / 条件 / 币种 / 历法：一律丢
                    _ => {}
                }
            }
            'y' | 'Y' => {
                let run = run_len(&chars, i, |c| c.eq_ignore_ascii_case(&'y'));
                toks.push(DateTok::Year(if run == 2 { 2 } else { 4 }));
                i += run;
            }
            'm' | 'M' => {
                let run = run_len(&chars, i, |c| c.eq_ignore_ascii_case(&'m'));
                toks.push(DateTok::MonthOrMinute(run.min(4) as u8));
                i += run;
            }
            'd' | 'D' => {
                let run = run_len(&chars, i, |c| c.eq_ignore_ascii_case(&'d'));
                toks.push(match run {
                    1 | 2 => DateTok::Day(run as u8),
                    3 => DateTok::WeekdayShort,
                    _ => DateTok::WeekdayLong,
                });
                i += run;
            }
            'h' | 'H' => {
                let run = run_len(&chars, i, |c| c.eq_ignore_ascii_case(&'h'));
                toks.push(if has_ampm {
                    DateTok::Hour12(run.min(2) as u8)
                } else {
                    DateTok::Hour24(run.min(2) as u8)
                });
                i += run;
            }
            's' | 'S' => {
                let run = run_len(&chars, i, |c| c.eq_ignore_ascii_case(&'s'));
                toks.push(DateTok::Second(run.min(2) as u8));
                i += run;
            }
            'a' | 'A' => {
                let rest: String = chars
                    .iter()
                    .skip(i)
                    .take(5)
                    .collect::<String>()
                    .to_ascii_uppercase();
                if rest.starts_with("AM/PM") {
                    toks.push(DateTok::AmPm);
                    i += 5;
                } else if rest.starts_with("A/P") {
                    toks.push(DateTok::AmPm);
                    i += 3;
                } else {
                    toks.push(DateTok::Lit(c));
                    i += 1;
                }
            }
            '.' => {
                let next_zero = chars.get(i + 1) == Some(&'0');
                if next_zero && matches!(toks.last(), Some(DateTok::Second(_))) {
                    toks.push(DateTok::Tenths);
                    i += 2;
                } else {
                    toks.push(DateTok::Lit('.'));
                    i += 1;
                }
            }
            _ => {
                toks.push(DateTok::Lit(c));
                i += 1;
            }
        }
    }
    // 把 m 段定成"月"还是"分"：看**最近的非字面量邻居**——`hh:mm:ss` 里的 `:` 是字面量，
    // 只盯紧邻元素会把 `mm` 判成月份。
    for idx in 0..toks.len() {
        if let DateTok::MonthOrMinute(run) = toks.get(idx).copied().unwrap_or(DateTok::Lit(' ')) {
            let prev = toks
                .get(..idx)
                .and_then(|before| before.iter().rev().find(|t| !matches!(t, DateTok::Lit(_))))
                .copied();
            let next = toks
                .get(idx + 1..)
                .and_then(|after| after.iter().find(|t| !matches!(t, DateTok::Lit(_))))
                .copied();
            let is_minute = matches!(
                prev,
                Some(DateTok::Hour12(_) | DateTok::Hour24(_) | DateTok::AmPm)
            ) || matches!(next, Some(DateTok::Second(_) | DateTok::Tenths));
            let tok = if is_minute {
                DateTok::Minute(run.min(2))
            } else {
                match run {
                    1 | 2 => DateTok::Month(run),
                    3 => DateTok::MonthShort,
                    _ => DateTok::MonthLong,
                }
            };
            if let Some(slot) = toks.get_mut(idx) {
                *slot = tok;
            }
        }
    }
    toks
}

fn run_len(chars: &[char], from: usize, pred: impl Fn(char) -> bool) -> usize {
    let mut n = 0;
    while let Some(c) = chars.get(from + n) {
        if !pred(*c) {
            break;
        }
        n += 1;
    }
    n.max(1)
}

// ----- 数值/日期渲染 -----

fn render_numeric_body(v: f64, spec: &NumberSpec) -> String {
    let mut x = v.abs();
    for _ in 0..spec.percent {
        x *= 100.0;
    }
    if !x.is_finite() {
        return general_number(x);
    }
    if spec.scientific {
        return scientific(x, spec.decimals);
    }
    let rounded = round_to(x, spec.decimals);
    let mut out = format!("{:.*}", usize::from(spec.decimals), rounded);
    if spec.thousands {
        out = group_thousands(&out);
    }
    out
}

/// Excel 的舍入是"四舍五入、远离零"（`(x*m).round()` 对正数就是这个行为）。
fn round_to(x: f64, decimals: u8) -> f64 {
    let scale = 10f64.powi(i32::from(decimals));
    let scaled = x * scale;
    if !scaled.is_finite() {
        return x;
    }
    scaled.round() / scale
}

fn group_thousands(s: &str) -> String {
    let (int_part, frac) = match s.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let (sign, digits) = match int_part.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", int_part),
    };
    let mut out = String::with_capacity(s.len() + digits.len() / 3 + 1);
    out.push_str(sign);
    let n = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (n - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    out
}

pub(crate) fn scientific(v: f64, decimals: u8) -> String {
    if v == 0.0 {
        return format!("{:.*}E+00", usize::from(decimals), 0.0);
    }
    let mut exp = v.abs().log10().floor() as i32;
    let mut mant = v / 10f64.powi(exp);
    if mant.abs() >= 10.0 {
        mant /= 10.0;
        exp += 1;
    }
    let mut digits = format!("{:.*}", usize::from(decimals), mant.abs());
    trim_trailing_zeros(&mut digits);
    format!(
        "{}{digits}E{}{:02}",
        if v < 0.0 { "-" } else { "" },
        if exp < 0 { '-' } else { '+' },
        exp.abs()
    )
}

/// Excel 的 General 格式：最多 11 位有效数字，整数不带小数点，超大/超小走科学计数。
fn general_number(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "∞" } else { "-∞" }.to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    let abs = v.abs();
    if abs >= 1e11 || abs < 1e-9 {
        return scientific(v, 5);
    }
    let mut s = if abs >= 1.0 {
        let int_digits = abs.log10().floor() as i32 + 1;
        let decimals = (11 - int_digits).clamp(0, 10) as usize;
        format!("{v:.decimals$}")
    } else {
        let exp = abs.log10().floor() as i32;
        let decimals = (10 - exp).clamp(0, 15) as usize;
        format!("{v:.decimals$}")
    };
    trim_trailing_zeros(&mut s);
    s
}

fn trim_trailing_zeros(s: &mut String) {
    if !s.contains('.') {
        return;
    }
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
}

/// Excel 序列号（1900 日期系统）→ (年, 月, 日, 星期)。
///
/// **1900 闰年补偿**：Excel 认为 1900 年是闰年（为了兼容 Lotus 1-2-3），所以序列号 60
/// 对应一个根本不存在的 1900-02-29。于是 1–59 用 `1899-12-31` 起算，60 特判，≥61 用
/// `1899-12-30` 起算（这样序列号 25569 正好是 1970-01-01）。
fn serial_to_ymd(days: i64) -> (i32, u32, u32, usize) {
    let unix_days = if days < 61 {
        days - 25_568
    } else {
        days - 25_569
    };
    let (y, m, d) = civil_from_days(unix_days);
    // 1970-01-01 是周四：0 = 周日
    let weekday = ((unix_days + 4).rem_euclid(7)) as usize;
    if days == 60 {
        (1900, 2, 29, weekday)
    } else {
        (y as i32, m, d, weekday)
    }
}

/// Howard Hinnant 的 civil_from_days（与 `qlr_core::log` 里同一算法；那边是 private，
/// 这里不能引 `qlr-core` 的私有函数，所以复制一份 15 行纯算术）。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const WEEKDAYS_LONG: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn render_date(v: f64, toks: &[DateTok]) -> String {
    if !v.is_finite() || v < 0.0 {
        // 负日期 / 非数：Excel 显示 `#####`，这里退回数字本身，信息量更大。
        return general_number(v);
    }
    let days = v.trunc();
    let mut day_index = days as i64;
    let mut secs = ((v - days) * 86_400.0).round() as i64;
    if secs >= 86_400 {
        secs -= 86_400;
        day_index += 1;
    }
    let (year, month, day, weekday) = serial_to_ymd(day_index);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    let second = secs % 60;
    let tenths = (((v - days) * 864_000.0).round() as i64).rem_euclid(10);

    let mut out = String::new();
    for tok in toks {
        match *tok {
            DateTok::Year(digits) => {
                if digits == 2 {
                    out.push_str(&format!("{:02}", year.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{year:04}"));
                }
            }
            DateTok::Month(digits) => {
                if digits >= 2 {
                    out.push_str(&format!("{month:02}"));
                } else {
                    out.push_str(&format!("{month}"));
                }
            }
            DateTok::MonthShort => out.push_str(
                MONTHS_SHORT
                    .get(month.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or(""),
            ),
            DateTok::MonthLong => out.push_str(
                MONTHS_LONG
                    .get(month.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or(""),
            ),
            DateTok::Day(digits) => {
                if digits >= 2 {
                    out.push_str(&format!("{day:02}"));
                } else {
                    out.push_str(&format!("{day}"));
                }
            }
            DateTok::WeekdayShort => {
                out.push_str(WEEKDAYS_SHORT.get(weekday).copied().unwrap_or(""))
            }
            DateTok::WeekdayLong => out.push_str(WEEKDAYS_LONG.get(weekday).copied().unwrap_or("")),
            DateTok::Hour12(digits) => {
                let h = if hour % 12 == 0 { 12 } else { hour % 12 };
                if digits >= 2 {
                    out.push_str(&format!("{h:02}"));
                } else {
                    out.push_str(&format!("{h}"));
                }
            }
            DateTok::Hour24(digits) => {
                if digits >= 2 {
                    out.push_str(&format!("{hour:02}"));
                } else {
                    out.push_str(&format!("{hour}"));
                }
            }
            DateTok::Minute(digits) => {
                if digits >= 2 {
                    out.push_str(&format!("{minute:02}"));
                } else {
                    out.push_str(&format!("{minute}"));
                }
            }
            DateTok::Second(digits) => {
                if digits >= 2 {
                    out.push_str(&format!("{second:02}"));
                } else {
                    out.push_str(&format!("{second}"));
                }
            }
            DateTok::Tenths => out.push_str(&format!("{tenths}")),
            DateTok::AmPm => out.push_str(if hour < 12 { "AM" } else { "PM" }),
            DateTok::MonthOrMinute(_) => {}
            DateTok::Lit(ch) => out.push(ch),
        }
    }
    out
}
