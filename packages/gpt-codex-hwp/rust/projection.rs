//! Markdown projection of the same validated event stream as the text reader.
//! Physical pagination depends on the fonts and renderer. Only explicit breaks
//! become page boundaries here.
use crate::{read_document, structure::Outline, Result, MIB};
use quick_xml::events::BytesStart;
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
};

#[derive(Default)]
pub struct Render {
    tables: Vec<(usize, usize)>,
    pictures: usize,
    title: Option<u32>,
}
fn number(e: &BytesStart, key: &str) -> Option<u32> {
    let attr = e.try_get_attribute(key).ok()??;
    std::str::from_utf8(&attr.value).ok()?.parse().ok()
}
fn newline(s: &mut String) {
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n')
    }
}
impl Render {
    pub fn start(
        &mut self,
        e: &BytesStart,
        local: &[u8],
        depth: usize,
        out: &mut String,
    ) -> Result<bool> {
        match local {
            b"p" if depth == 2 => {
                newline(out);
                if number(e, "pageBreak") == Some(1) {
                    out.push('\x0c')
                }
                self.title = number(e, "paraPrIDRef");
            }
            b"run" if depth == 3 => {
                let current = number(e, "charPrIDRef");
                if matches!(
                    (self.title, current),
                    (Some(1 | 5), Some(5)) | (Some(2 | 6), Some(6))
                ) {
                    self.title = current
                } else {
                    self.title = None
                }
            }
            b"t" => {
                if depth == 4 {
                    match self.title.take() {
                        Some(5) => out.push_str("# "),
                        Some(6) => out.push_str("## "),
                        _ => {}
                    }
                }
                return Ok(true);
            }
            b"tbl" => {
                newline(out);
                self.tables.push((0, 0));
            }
            b"tr" => {
                if let Some((_, n)) = self.tables.last_mut() {
                    *n = 0;
                    out.push('|');
                }
            }
            b"tc" => {
                if let Some((_, n)) = self.tables.last_mut() {
                    *n += 1;
                    out.push(' ');
                }
            }
            b"pic" => {
                self.pictures += 1;
                out.push_str(&format!(
                    "![그림 {}](image{}.png)",
                    self.pictures, self.pictures
                ));
            }
            b"script" => {
                out.push_str("$$");
                return Ok(true);
            }
            b"tab" => out.push('\t'),
            b"lineBreak" => out.push_str(if self.tables.is_empty() { "\n" } else { "<br>" }),
            b"nbSpace" | b"fwSpace" => out.push(' '),
            _ => {}
        }
        Ok(false)
    }
    pub fn end(&mut self, local: &[u8], depth: usize, out: &mut String) {
        match local {
            b"p" if depth == 2 => newline(out),
            b"script" => out.push_str("$$"),
            b"tc" if !self.tables.is_empty() => out.push_str(" |"),
            b"tr" => {
                if let Some((rows, n)) = self.tables.last_mut() {
                    out.push('\n');
                    if *rows == 0 && *n <= 1024 {
                        out.push('|');
                        for _ in 0..*n {
                            out.push_str(" --- |")
                        }
                        out.push('\n');
                    }
                    *rows += 1;
                }
            }
            b"tbl" => {
                self.tables.pop();
                newline(out);
            }
            _ => {}
        }
    }
}
struct Buffer(Vec<u8>);
impl Write for Buffer {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.0.len() + b.len() > 64 * MIB {
            return Err(io::Error::other("DOCUMENT_LIMIT"));
        }
        self.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub fn stream(mut file: File, plain: bool, output: &mut impl Write) -> Result<()> {
    file.rewind()?;
    let mut outline = Outline::default();
    if !plain {
        outline.render = Some(Render::default())
    }
    read_document(file, output, &mut outline)
}
pub fn render(file: File, plain: bool, pages: Option<&str>) -> Result<String> {
    let mut buf = Buffer(Vec::new());
    stream(file, plain, &mut buf)?;
    let text = String::from_utf8(buf.0)?;
    if let Some(spec) = pages {
        let total = text.split('\x0c').count();
        let mut chosen = std::collections::BTreeSet::new();
        for part in spec.split(',') {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            let lo: usize = a.trim().parse()?;
            let hi: usize = b.trim().parse()?;
            if lo == 0
                || lo > hi
                || hi > total
                || hi - lo > 10000
                || chosen.len() + hi - lo + 1 > 10000
            {
                return Err("INVALID_PAGES".into());
            }
            chosen.extend(lo..=hi);
        }
        return Ok(text
            .split('\x0c')
            .enumerate()
            .filter_map(|(i, s)| chosen.contains(&(i + 1)).then_some(s))
            .collect::<Vec<_>>()
            .join("\n"));
    }
    if text.contains('\x0c') {
        Ok(text.replace('\x0c', "\n"))
    } else {
        Ok(text)
    }
}
pub fn markdown(file: File) -> Result<String> {
    render(file, false, None)
}

pub fn kind(file: &mut File) -> Result<&'static str> {
    file.rewind()?;
    let mut magic = [0; 8];
    let n = file.read(&mut magic)?;
    file.rewind()?;
    Ok(if n >= 4 && magic.starts_with(b"PK\x03\x04") {
        "zip"
    } else if magic == [208, 207, 17, 224, 161, 177, 26, 225] {
        "ole2"
    } else {
        "unknown"
    })
}
