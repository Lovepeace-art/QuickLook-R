//! QLRust 格式扩展插件：**字幕 / 邮件 / 种子 / 快捷方式** 的文本大纲预览。
//!
//! 这些格式都不需要位图渲染，输出一段可分页、可滚动、可复制的等宽文本即可，
//! 所以只实现可选的 `qlr_plugin_text` 通道（宿主优先用它）。
//! 位图 `qlr_plugin_render` 仅作兜底符号占位，始终返回失败。
//!
//! 覆盖：`.srt/.vtt/.ass/.ssa/.sub/.smi`（字幕）、`.eml`（邮件）、`.torrent`（Bittorrent 种子）、
//! `.lnk`（Windows 快捷方式）。全部零外部依赖，坏文件一律优雅回退成占位文本。

use std::collections::BTreeMap;
use std::path::Path;

use qlr_plugin_api::{
    ABI_VERSION, QlrImage, QlrPluginFreeFn, QlrPluginInfo, QlrPluginInfoFn, QlrPluginRenderFn,
    QlrPluginTextFn, QlrPluginTextFreeFn, RENDER_FAILED, RENDER_OK,
};

const NAME: &[u8] = "格式扩展：字幕 / 邮件 / 种子 / 快捷方式".as_bytes();
const EXTS: &[u8] = b"srt;vtt;ass;ssa;sub;smi;eml;torrent;lnk";

/// 单个文件最多读 8 MB；超出就放弃（这些格式的正常文件都在这个量级内）。
const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;
/// 输出最多 4000 行，避免一个畸形文件把文本面板撑爆。
const MAX_OUT_LINES: usize = 4000;

// ---------------------------------------------------------------- 导出入口

#[unsafe(no_mangle)]
pub extern "C" fn qlr_plugin_info() -> QlrPluginInfo {
    QlrPluginInfo {
        abi_version: ABI_VERSION,
        name: NAME.as_ptr(),
        name_len: NAME.len() as u32,
        extensions: EXTS.as_ptr(),
        extensions_len: EXTS.len() as u32,
    }
}

/// 文本入口：把文件解析成 UTF-8 大纲文本。
///
/// # Safety
///
/// `path` 必须指向 `path_len` 字节的有效 UTF-8 路径；`out_ptr`/`out_len` 必须可写。
/// 成功后 `*out_ptr` 指向插件分配的缓冲，调用方拷走后必须用 [`qlr_plugin_text_free`] 释放。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_text(
    path: *const u8,
    path_len: usize,
    out_ptr: *mut *mut u8,
    out_len: *mut usize,
) -> i32 {
    if out_ptr.is_null() || out_len.is_null() || path.is_null() || path_len == 0 {
        return RENDER_FAILED;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, path_len) };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return RENDER_FAILED;
    };
    let Some(lines) = text_outline(Path::new(text)) else {
        return RENDER_FAILED;
    };
    let mut buffer = lines.join("\r\n").into_bytes();
    buffer.shrink_to_fit();
    let len = buffer.len();
    let raw = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    unsafe {
        *out_ptr = raw;
        *out_len = len;
    }
    RENDER_OK
}

/// # Safety
///
/// `ptr` 必须是 [`qlr_plugin_text`] 返回的指针，`len` 必须是它返回的长度；只能释放一次。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_text_free(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    unsafe {
        drop(Vec::from_raw_parts(ptr, len, len));
    }
}

/// 位图入口：本插件只走文本通道，位图恒失败（宿主会优先用文本）。
///
/// # Safety
///
/// 参数由宿主保证合法；本函数不读取 `path`，也不写 `out`。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_render(
    _path: *const u8,
    _path_len: usize,
    _max_width: u32,
    _max_height: u32,
    _out: *mut QlrImage,
) -> i32 {
    RENDER_FAILED
}

/// # Safety
///
/// `image` 必须来自本插件（位图路径不会填它），或为空。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlr_plugin_free(_image: *mut QlrImage) {}

// 钉住签名：导出函数和 ABI 定义对不上会在编译期报错。
const _: QlrPluginInfoFn = qlr_plugin_info;
const _: QlrPluginRenderFn = qlr_plugin_render;
const _: QlrPluginFreeFn = qlr_plugin_free;
const _: QlrPluginTextFn = qlr_plugin_text;
const _: QlrPluginTextFreeFn = qlr_plugin_text_free;

// ---------------------------------------------------------------- 总入口

/// 按扩展名分派到对应解析器；不认识的扩展名返回 `None`。
pub fn text_outline(path: &Path) -> Option<Vec<String>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "srt" | "vtt" | "ass" | "ssa" | "sub" | "smi" => {
            let text = read_text(path)?;
            Some(subtitle_outline(&ext, &text))
        }
        "eml" => {
            let text = read_text(path)?;
            Some(eml_outline(&text))
        }
        "torrent" => {
            let bytes = read_bytes(path)?;
            Some(torrent_outline(&bytes))
        }
        "lnk" => {
            let bytes = read_bytes(path)?;
            Some(lnk_outline(&bytes))
        }
        _ => None,
    }
}

fn read_bytes(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > MAX_FILE_BYTES {
        return None;
    }
    Some(bytes)
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = read_bytes(path)?;
    // 字幕/邮件多数是 UTF-8；老文件可能是 GBK，这里宽松解码，坏字节变替换符。
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

// ---------------------------------------------------------------- 字幕

fn subtitle_outline(ext: &str, text: &str) -> Vec<String> {
    let mut cues: Vec<(String, String, String)> = Vec::new();
    if ext == "ass" || ext == "ssa" {
        for line in text.lines() {
            let Some(rest) = line.trim_start().strip_prefix("Dialogue:") else {
                continue;
            };
            let fields: Vec<&str> = rest.splitn(10, ',').collect();
            if fields.len() < 10 {
                continue;
            }
            cues.push((
                fields[1].trim().to_string(),
                fields[2].trim().to_string(),
                clean_ass(fields[9]),
            ));
        }
    } else {
        let mut block: Vec<&str> = Vec::new();
        for line in text.lines() {
            if line.trim().is_empty() {
                flush_block(&mut block, &mut cues);
            } else {
                block.push(line);
            }
        }
        flush_block(&mut block, &mut cues);
    }

    if cues.is_empty() {
        let mut out = vec![format!(
            "── {} 字幕文件（未识别到时间轴，按纯文本显示）──",
            ext.to_uppercase()
        )];
        for line in text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(MAX_OUT_LINES)
        {
            out.push(line.trim_end().to_string());
        }
        return out;
    }

    let mut out = vec![format!(
        "── 字幕预览 · {} · 共 {} 条 ──",
        ext.to_uppercase(),
        cues.len()
    )];
    for (idx, (start, end, body)) in cues.iter().take(MAX_OUT_LINES).enumerate() {
        out.push(format!("{:>4}  {} → {}  {}", idx + 1, start, end, body));
    }
    if cues.len() > MAX_OUT_LINES {
        out.push(format!("… 其余 {} 条已省略", cues.len() - MAX_OUT_LINES));
    }
    out
}

fn flush_block(block: &mut Vec<&str>, cues: &mut Vec<(String, String, String)>) {
    if block.is_empty() {
        return;
    }
    if let Some(pos) = block.iter().position(|l| l.contains("-->")) {
        let (start, end) = split_timing(block[pos]);
        let body = strip_markup(&block[pos + 1..].join(" "));
        if !body.trim().is_empty() {
            cues.push((start, end, body));
        }
    }
    block.clear();
}

/// `00:00:01,000 --> 00:00:04,000 align:start` → ("00:00:01,000", "00:00:04,000")
fn split_timing(timing: &str) -> (String, String) {
    let mut it = timing.split("-->");
    let start = it.next().unwrap_or("").trim().to_string();
    let end = it
        .next()
        .unwrap_or("")
        .split([' ', '\t'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    (start, end)
}

/// ass/ssa 自由文本里的 `\N`/`\n` 换行改成分隔符，并去掉 `{...}` 覆盖标签。
fn clean_ass(text: &str) -> String {
    strip_markup(&text.replace("\\N", " / ").replace("\\n", " / "))
}

/// 去掉 `{...}`（ass 覆盖）和 `<...>`（vtt 标签）内的内容，保留可见文字。
fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut in_brace = false;
    let mut in_angle = false;
    for ch in s.chars() {
        match ch {
            '{' => in_brace = true,
            '}' => in_brace = false,
            '<' => in_angle = true,
            '>' => in_angle = false,
            _ if !in_brace && !in_angle => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

// ---------------------------------------------------------------- 邮件 (.eml)

fn eml_outline(text: &str) -> Vec<String> {
    let (head, body) = split_headers_body(text);
    let headers = parse_headers(head);
    let get = |key: &str| {
        headers
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    };

    let mut out = vec!["── 邮件 ──".to_string()];
    for (label, key) in [
        ("主题", "subject"),
        ("发件人", "from"),
        ("收件人", "to"),
        ("抄送", "cc"),
        ("日期", "date"),
    ] {
        if let Some(v) = get(key) {
            if !v.trim().is_empty() {
                out.push(format!("{label}: {}", v.trim()));
            }
        }
    }
    if let Some(ct) = get("content-type") {
        out.push(format!("内容类型: {}", ct.trim()));
    }
    out.push(String::new());

    let decoded = decode_mime_body(body, &headers);
    for line in decoded.lines().take(MAX_OUT_LINES) {
        out.push(line.trim_end().to_string());
    }
    while out.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
        out.pop();
    }
    out
}

/// 用第一个空行把头部和正文分开。
fn split_headers_body(text: &str) -> (&str, &str) {
    if let Some(pos) = text.find("\r\n\r\n") {
        (&text[..pos], &text[pos + 4..])
    } else if let Some(pos) = text.find("\n\n") {
        (&text[..pos], &text[pos + 2..])
    } else {
        (text, "")
    }
}

/// 解析邮件头；处理折叠行（以空白开头的续行拼到上一字段）。
fn parse_headers(head: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in head.lines() {
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = out.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    out
}

fn decode_mime_body(body: &str, headers: &[(String, String)]) -> String {
    let cte = headers
        .iter()
        .find(|(k, _)| k == "content-transfer-encoding")
        .map(|(_, v)| v.to_ascii_lowercase());
    match cte.as_deref() {
        Some(v) if v.contains("base64") => String::from_utf8_lossy(&b64decode(body)).into_owned(),
        Some(v) if v.contains("quoted-printable") => qp_decode(body),
        _ => {
            if let Some((_, ct)) = headers.iter().find(|(k, _)| k == "content-type") {
                if ct.to_ascii_lowercase().contains("multipart/") {
                    if let Some(boundary) = extract_boundary(ct) {
                        if let Some(part) = first_text_part(body, &boundary) {
                            return part;
                        }
                    }
                }
            }
            body.to_string()
        }
    }
}

fn extract_boundary(content_type: &str) -> Option<String> {
    for piece in content_type.split(';') {
        let piece = piece.trim();
        if let Some(rest) = piece.strip_prefix("boundary=") {
            return Some(rest.trim().trim_matches('"').to_string());
        }
    }
    None
}

/// 从 multipart 正文里找出第一个 text/plain 部分并解码。
fn first_text_part(body: &str, boundary: &str) -> Option<String> {
    let marker = format!("--{boundary}");
    for chunk in body.split(&marker) {
        let chunk = chunk.trim_start_matches(['\r', '\n']);
        if chunk.is_empty() || chunk.starts_with("--") {
            continue;
        }
        let (head, part_body) = split_headers_body(chunk);
        let headers = parse_headers(head);
        let is_text = headers
            .iter()
            .find(|(k, _)| k == "content-type")
            .map(|(_, v)| v.to_ascii_lowercase().contains("text/plain"))
            .unwrap_or(true);
        if is_text {
            return Some(decode_mime_body(part_body, &headers));
        }
    }
    None
}

fn b64decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

fn qp_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' {
            if i + 2 < bytes.len() && bytes[i + 1] == b'\r' && bytes[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < bytes.len() {
                if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push(h * 16 + l);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------- Bittorrent

#[derive(Debug)]
enum BVal {
    Int(i64),
    Str(Vec<u8>),
    List(Vec<BVal>),
    Dict(BTreeMap<String, BVal>),
}

fn parse_bencode(b: &[u8], i: &mut usize) -> Option<BVal> {
    let c = *b.get(*i)?;
    match c {
        b'i' => {
            let start = *i + 1;
            let end = start + b[start..].iter().position(|&x| x == b'e')?;
            let v = std::str::from_utf8(&b[start..end])
                .ok()?
                .parse::<i64>()
                .ok()?;
            *i = end + 1;
            Some(BVal::Int(v))
        }
        b'l' => {
            *i += 1;
            let mut items = Vec::new();
            while *b.get(*i)? != b'e' {
                items.push(parse_bencode(b, i)?);
            }
            *i += 1;
            Some(BVal::List(items))
        }
        b'd' => {
            *i += 1;
            let mut map = BTreeMap::new();
            while *b.get(*i)? != b'e' {
                let key = match parse_bencode(b, i)? {
                    BVal::Str(k) => String::from_utf8_lossy(&k).into_owned(),
                    _ => return None,
                };
                let val = parse_bencode(b, i)?;
                map.insert(key, val);
            }
            *i += 1;
            Some(BVal::Dict(map))
        }
        b'0'..=b'9' => {
            let start = *i;
            let colon = start + b[start..].iter().position(|&x| x == b':')?;
            let len = std::str::from_utf8(&b[start..colon])
                .ok()?
                .parse::<usize>()
                .ok()?;
            let s0 = colon + 1;
            let s1 = s0 + len;
            if s1 > b.len() {
                return None;
            }
            let v = b[s0..s1].to_vec();
            *i = s1;
            Some(BVal::Str(v))
        }
        _ => None,
    }
}

fn torrent_outline(bytes: &[u8]) -> Vec<String> {
    let mut i = 0;
    let Some(BVal::Dict(top)) = parse_bencode(bytes, &mut i) else {
        return vec![
            "── Bittorrent 种子 ──".to_string(),
            "（无法解析 bencode，文件可能已损坏）".to_string(),
        ];
    };
    let Some(BVal::Dict(info)) = top.get("info") else {
        return vec![
            "── Bittorrent 种子 ──".to_string(),
            "（缺少 info 字典）".to_string(),
        ];
    };

    let mut out = vec!["── Bittorrent 种子 ──".to_string()];
    if let Some(BVal::Str(name)) = info.get("name") {
        out.push(format!("名称: {}", String::from_utf8_lossy(name)));
    }
    if let Some(pl) = as_int(info.get("piece length")) {
        out.push(format!("分块大小: {}", human_size(pl as u64)));
    }

    let mut total: u64 = 0;
    let mut files: Vec<String> = Vec::new();
    if let Some(BVal::List(fs)) = info.get("files") {
        for f in fs {
            if let BVal::Dict(fd) = f {
                let len = as_int(fd.get("length")).unwrap_or(0).max(0) as u64;
                total += len;
                files.push(format!(
                    "{}  ({})",
                    as_path(fd.get("path")),
                    human_size(len)
                ));
            }
        }
    } else if let Some(l) = as_int(info.get("length")) {
        total = l.max(0) as u64;
    }
    out.push(format!("总大小: {}", human_size(total)));
    if !files.is_empty() {
        out.push(format!("文件数: {}", files.len()));
    }
    if let Some(BVal::Str(a)) = top.get("announce") {
        out.push(format!("Tracker: {}", String::from_utf8_lossy(a)));
    }
    if let Some(BVal::Str(a)) = top.get("comment") {
        out.push(format!("备注: {}", String::from_utf8_lossy(a)));
    }
    if let Some(BVal::Str(a)) = top.get("created by") {
        out.push(format!("创建者: {}", String::from_utf8_lossy(a)));
    }
    if !files.is_empty() {
        out.push(String::new());
        out.push("文件列表:".to_string());
        for f in files.iter().take(200) {
            out.push(f.clone());
        }
        if files.len() > 200 {
            out.push(format!("… 其余 {} 个文件已省略", files.len() - 200));
        }
    }
    out
}

fn as_int(v: Option<&BVal>) -> Option<i64> {
    match v {
        Some(BVal::Int(n)) => Some(*n),
        _ => None,
    }
}

fn as_path(v: Option<&BVal>) -> String {
    match v {
        Some(BVal::List(parts)) => parts
            .iter()
            .map(|p| match p {
                BVal::Str(s) => String::from_utf8_lossy(s).into_owned(),
                _ => String::new(),
            })
            .collect::<Vec<_>>()
            .join("/"),
        _ => String::new(),
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

// ---------------------------------------------------------------- Windows .lnk

fn lnk_outline(bytes: &[u8]) -> Vec<String> {
    let mut out = vec!["── Windows 快捷方式 ──".to_string()];
    out.push(format!("文件大小: {} 字节", bytes.len()));
    if bytes.len() < 76 || bytes[0] != 0x4C {
        out.push("（不是可解析的 .lnk，按二进制显示）".to_string());
        return out;
    }

    let header_size = u32le(bytes, 0).unwrap_or(76).max(76) as usize;
    let flags = u32le(bytes, 20).unwrap_or(0);
    let mut off = header_size.min(bytes.len());
    let mut target = String::new();

    // HasLinkInfo
    if flags & 0x1 != 0 {
        if let Some((path, next)) = parse_link_info(bytes, off) {
            target = path;
            off = next;
        }
    }

    let is_unicode = flags & 0x80 != 0;
    for (bit, label) in [
        (0x4u32, "名称"),
        (0x8, "相对路径"),
        (0x10, "工作目录"),
        (0x20, "参数"),
        (0x40, "图标"),
    ] {
        if flags & bit == 0 {
            continue;
        }
        let Some((value, next)) = read_string_data(bytes, off, is_unicode) else {
            break;
        };
        off = next;
        if !value.is_empty() {
            if label == "参数" {
                target.push(' ');
                target.push_str(&value);
            } else {
                out.push(format!("{label}: {value}"));
            }
        }
    }

    if !target.trim().is_empty() {
        out.insert(1, format!("目标: {}", target.trim()));
    } else {
        out.push("（未解析到目标路径，可能需要同机上下文）".to_string());
    }
    out
}

fn parse_link_info(bytes: &[u8], li_off: usize) -> Option<(String, usize)> {
    let li_size = u32le(bytes, li_off)? as usize;
    let header_size = u32le(bytes, li_off + 4)? as usize;
    let li_flags = u32le(bytes, li_off + 8)?;
    let local_off = u32le(bytes, li_off + 16)? as usize;
    let suffix_off = u32le(bytes, li_off + 24)? as usize;

    let mut path = String::new();
    if li_flags & 0x1 != 0 && local_off != 0 {
        path.push_str(&cstr_ansi(bytes, li_off + local_off));
    }
    if suffix_off != 0 {
        path.push_str(&cstr_ansi(bytes, li_off + suffix_off));
    }
    // 有 unicode 版本就优先用（header >= 0x24）。
    if header_size >= 0x24 {
        let lbu = u32le(bytes, li_off + 28).unwrap_or(0) as usize;
        let su = u32le(bytes, li_off + 32).unwrap_or(0) as usize;
        let mut uni = String::new();
        if lbu != 0 {
            uni.push_str(&cstr_utf16(bytes, li_off + lbu));
        }
        if su != 0 {
            uni.push_str(&cstr_utf16(bytes, li_off + su));
        }
        if !uni.is_empty() {
            path = uni;
        }
    }
    Some((path, li_off + li_size))
}

fn read_string_data(bytes: &[u8], off: usize, unicode: bool) -> Option<(String, usize)> {
    let count = u16le(bytes, off)? as usize;
    let start = off + 2;
    if unicode {
        let end = start + count * 2;
        let slice = bytes.get(start..end)?;
        let units: Vec<u16> = slice
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some((String::from_utf16_lossy(&units), end))
    } else {
        let end = start + count;
        let slice = bytes.get(start..end)?;
        Some((String::from_utf8_lossy(slice).into_owned(), end))
    }
}

fn u32le(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn u16le(bytes: &[u8], off: usize) -> Option<u16> {
    let s = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn cstr_ansi(bytes: &[u8], off: usize) -> String {
    if off >= bytes.len() {
        return String::new();
    }
    let end = bytes[off..]
        .iter()
        .position(|&x| x == 0)
        .map(|p| off + p)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[off..end]).into_owned()
}

fn cstr_utf16(bytes: &[u8], off: usize) -> String {
    let mut units = Vec::new();
    let mut i = off;
    while i + 1 < bytes.len() {
        let u = u16::from_le_bytes([bytes[i], bytes[i + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        i += 2;
    }
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_reports_abi_and_extensions() {
        let info = qlr_plugin_info();
        assert_eq!(info.abi_version, ABI_VERSION);
        let exts = unsafe {
            core::str::from_utf8(core::slice::from_raw_parts(
                info.extensions,
                info.extensions_len as usize,
            ))
        }
        .expect("扩展名必须是 UTF-8");
        let parsed = qlr_plugin_api::parse_extensions(exts);
        assert!(parsed.contains(&"srt".to_string()));
        assert!(parsed.contains(&"eml".to_string()));
        assert!(parsed.contains(&"torrent".to_string()));
        assert!(parsed.contains(&"lnk".to_string()));
    }

    #[test]
    fn srt_is_parsed_into_timed_cues() {
        let srt = "1\n00:00:01,000 --> 00:00:04,000\n你好\n世界\n\n2\n00:00:05,000 --> 00:00:06,500\n第二句\n";
        let out = subtitle_outline("srt", srt);
        assert!(out[0].contains("共 2 条"));
        assert!(out.iter().any(|l| l.contains("你好")));
        assert!(out.iter().any(|l| l.contains("第二句")));
    }

    #[test]
    fn ass_strips_override_tags_and_newlines() {
        let ass = "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\i1}Hello\\Nworld\n";
        let out = subtitle_outline("ass", ass);
        assert!(out.iter().any(|l| l.contains("Hello / world")), "{out:?}");
    }

    #[test]
    fn vtt_strips_inline_tags() {
        let vtt = "WEBVTT\n\n00:00.000 --> 00:02.000\n<v Bob>Hi there</v>\n";
        let out = subtitle_outline("vtt", vtt);
        assert!(out.iter().any(|l| l.contains("Hi there")), "{out:?}");
    }

    #[test]
    fn eml_headers_and_base64_body() {
        let eml = "From: a@b.com\r\nTo: c@d.com\r\nSubject: Test Subject\r\nContent-Transfer-Encoding: base64\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSGVsbG8gRU1M\r\n";
        let out = eml_outline(eml);
        assert!(out.iter().any(|l| l == "主题: Test Subject"), "{out:?}");
        assert!(out.iter().any(|l| l.contains("Hello EML")), "{out:?}");
    }

    #[test]
    fn torrent_metadata_is_extracted() {
        let torrent =
            b"d8:announce8:http://t4:infod6:lengthi1234e4:name4:Test12:piece lengthi16384eee";
        let out = torrent_outline(torrent);
        assert!(out.iter().any(|l| l == "名称: Test"), "{out:?}");
        assert!(
            out.iter().any(|l| l.contains("Tracker: http://t")),
            "{out:?}"
        );
        assert!(out.iter().any(|l| l.contains("总大小")), "{out:?}");
    }

    #[test]
    fn lnk_short_input_falls_back() {
        let out = lnk_outline(b"xx");
        assert!(out.iter().any(|l| l.contains("文件大小")));
        assert!(out.iter().any(|l| l.contains("不是可解析")));
    }

    #[test]
    fn lnk_header_only_reports_no_target() {
        let mut bytes = vec![0u8; 76];
        bytes[0] = 0x4C; // HeaderSize = 76
        let out = lnk_outline(&bytes);
        assert!(out.iter().any(|l| l.contains("快捷方式")));
        assert!(out.iter().any(|l| l.contains("未解析到目标路径")));
    }

    #[test]
    fn text_entry_reads_a_temp_srt_file() {
        let path = std::env::current_dir()
            .unwrap()
            .join(format!("qlr_textfmt_{}.srt", std::process::id()));
        std::fs::write(&path, "1\n00:00:00,000 --> 00:00:01,000\nHi\n").unwrap();
        let p = path.to_str().unwrap();
        let mut ptr: *mut u8 = core::ptr::null_mut();
        let mut len: usize = 0;
        let code = unsafe { qlr_plugin_text(p.as_ptr(), p.len(), &mut ptr, &mut len) };
        assert_eq!(code, RENDER_OK);
        let text = unsafe { String::from_utf8_lossy(core::slice::from_raw_parts(ptr, len)) };
        assert!(text.contains("Hi"), "{text}");
        unsafe { qlr_plugin_text_free(ptr, len) };
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn render_is_always_failed_for_text_plugin() {
        let mut image = QlrImage::empty();
        let code = unsafe { qlr_plugin_render(b"a.unknown".as_ptr(), 10, 100, 100, &mut image) };
        assert_eq!(code, RENDER_FAILED);
    }
}
