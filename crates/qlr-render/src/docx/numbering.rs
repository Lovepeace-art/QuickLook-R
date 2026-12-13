//! numbering.xml 解析：bullet / decimal / 字母 / 罗马数字（近似）。
//! 从 docx.rs 拆出以控制单文件体量（见 docs/dev/CONVENTIONS.md）。

use super::*;

#[derive(Clone)]
pub(crate) struct NumberingLevel {
    pub(crate) fmt: String,
    pub(crate) start: i32,
    pub(crate) text: String,
}

pub(crate) type Numbering = HashMap<u32, Vec<NumberingLevel>>;

// ---------------------------------------------------------------------------
// numbering.xml
// ---------------------------------------------------------------------------

pub(crate) fn parse_numbering(xml: &str) -> Numbering {
    let mut abstracts: HashMap<u32, Vec<NumberingLevel>> = HashMap::new();
    let mut nums: HashMap<u32, u32> = HashMap::new();
    let mut r = Reader::new(xml);
    loop {
        match r.next() {
            Ev::Start { name, attrs, empty } => match local(name) {
                "abstractNum" => {
                    if !empty {
                        let id =
                            attrs_get(attrs, "w:abstractNumId").and_then(|v| v.parse::<u32>().ok());
                        let levels = parse_abstract_num(&mut r);
                        if let Some(id) = id {
                            abstracts.insert(id, levels);
                        }
                    }
                }
                "num" if !empty => {
                    let id = attrs_get(attrs, "w:numId").and_then(|v| v.parse::<u32>().ok());
                    let abs = parse_num(&mut r);
                    if let (Some(id), Some(abs)) = (id, abs) {
                        nums.insert(id, abs);
                    }
                }
                _ => {
                    // 根元素 <w:numbering> 及不关心的包装层：**向下走**而不是整段跳过，
                    // 否则第一个 Start 就会把整篇吞掉（踩过：numbering 全空）。
                }
            },
            Ev::Eof => break,
            _ => {}
        }
    }
    let mut out = HashMap::new();
    for (num_id, abs_id) in nums {
        if let Some(levels) = abstracts.get(&abs_id) {
            out.insert(num_id, levels.clone());
        }
    }
    out
}

fn parse_abstract_num(r: &mut Reader) -> Vec<NumberingLevel> {
    let mut levels: Vec<NumberingLevel> = Vec::new();
    loop {
        match r.next() {
            Ev::Start { name, attrs, empty } => match local(name) {
                "lvl" => {
                    if !empty {
                        let ilvl = attrs_get(attrs, "w:ilvl")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(levels.len());
                        let level = parse_lvl(r);
                        while levels.len() < ilvl {
                            levels.push(NumberingLevel {
                                fmt: "decimal".into(),
                                start: 1,
                                text: String::new(),
                            });
                        }
                        if levels.len() == ilvl {
                            levels.push(level);
                        } else {
                            levels[ilvl] = level;
                        }
                    }
                }
                _ => {
                    if !empty {
                        skip_element(r);
                    }
                }
            },
            Ev::End(_) => break,
            Ev::Eof => break,
            _ => {}
        }
    }
    levels
}

fn parse_lvl(r: &mut Reader) -> NumberingLevel {
    let mut level = NumberingLevel {
        fmt: "decimal".into(),
        start: 1,
        text: String::new(),
    };
    loop {
        match r.next() {
            Ev::Start { name, attrs, empty } => match local(name) {
                "start" => {
                    level.start = attrs_get(attrs, "w:val")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1);
                }
                "numFmt" => {
                    level.fmt = attrs_get(attrs, "w:val").unwrap_or("decimal").to_string();
                }
                "lvlText" => {
                    level.text = decode_entities(attrs_get(attrs, "w:val").unwrap_or(""));
                }
                _ => {
                    if !empty {
                        skip_element(r);
                    }
                }
            },
            Ev::End(_) => break,
            Ev::Eof => break,
            _ => {}
        }
    }
    level
}

fn parse_num(r: &mut Reader) -> Option<u32> {
    let mut abs = None;
    loop {
        match r.next() {
            Ev::Start { name, attrs, empty } => {
                if local(name) == "abstractNumId" {
                    abs = attrs_get(attrs, "w:val").and_then(|v| v.parse::<u32>().ok());
                }
                if !empty {
                    skip_element(r);
                }
            }
            Ev::End(_) => break,
            Ev::Eof => break,
            _ => {}
        }
    }
    abs
}
