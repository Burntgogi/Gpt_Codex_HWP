//! Only portable scalar typography crosses the template boundary. Never copy
//! XML, binary assets, paths or text from a sample document into the output.
use crate::{structure::Outline, Result, MIB};
use quick_xml::{
    events::{BytesStart, Event},
    name::ResolveResult,
    NsReader,
};
use serde::Serialize;
use std::{collections::BTreeMap, fs::File};

const HEAD: &[u8] = b"http://www.hancom.co.kr/hwpml/2011/head";
const LIMIT: usize = 8192;
type Pair = (u32, u32);
#[derive(Default, Serialize)]
pub struct Fields {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latin_font_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_padding_pt: Option<[f64; 2]>,
}

#[derive(Default, Serialize)]
pub struct Page {
    pub width_mm: f64,
    pub height_mm: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margins_mm: Option<[f64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_mm: Option<f64>,
}

#[derive(Default, Clone, Serialize)]
pub struct Role {
    pub height: Option<u32>,
    pub font: Option<String>,
    pub align: Option<String>,
    pub tracking: Option<i32>,
    pub line: Option<u32>,
    pub color: Option<String>,
}
#[derive(Serialize)]
pub struct Profile {
    pub roles: BTreeMap<usize, Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<Page>,
    pub layout: Fields,
    source: &'static str,
    characters: u64,
    char_pr_id: u32,
    para_pr_id: u32,
}

pub fn valid_face(s: &str) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= 64
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
}
#[derive(Default)]
struct Char {
    color: Option<String>,
    height: Option<u32>,
    ratio: Option<u32>,
    hangul: Option<u32>,
    latin: Option<u32>,
    spacing: Option<i32>,
}
#[derive(Default)]
struct Paragraph {
    level: usize,
    line: Option<u32>,
    outline: bool,
    align: Option<String>,
    gaps: [Option<i32>; 3],
}
#[derive(Default, PartialEq)]
enum Owner {
    Section,
    Control,
    Table,
    #[default]
    Other,
}
#[derive(Default)]
pub struct Scan {
    titles: BTreeMap<Pair, u64>,
    owner: Owner,
    fonts: BTreeMap<(bool, u32), String>,
    chars: BTreeMap<u32, Char>,
    paras: BTreeMap<u32, Paragraph>,
    styles: BTreeMap<u32, Pair>,
    normal: Option<u32>,
    counts: BTreeMap<Pair, u64>,
    body: bool,
    page: Option<Page>,
    page_depth: Option<usize>,
    padding: Option<[f64; 2]>,
    para: Pair,
    run: Option<Pair>,
}

fn attr(e: &BytesStart, key: &str) -> Result<Option<String>> {
    e.try_get_attribute(key)?
        .map(|a| Ok(quick_xml::escape::unescape(std::str::from_utf8(&a.value)?)?.into_owned()))
        .transpose()
}
fn num<T: std::str::FromStr>(e: &BytesStart, key: &str) -> Result<Option<T>> {
    Ok(attr(e, key)?.and_then(|s| s.parse().ok()))
}
impl Scan {
    pub fn header(&mut self, xml: &[u8]) -> Result<()> {
        let mut r = NsReader::from_reader(xml);
        r.config_mut().expand_empty_elements = true;
        let (mut depth, mut seen) = (0usize, false);
        let mut margin_depth = None;
        let (mut font, mut ch, mut para) = (None, None, None);
        loop {
            match r.read_event()? {
                Event::Start(e) => {
                    depth += 1;
                    if depth > 128 {
                        return Err("depth".into());
                    }
                    let (ns, local) = r.resolver().resolve_element(e.name());
                    let head = matches!(&ns,ResolveResult::Bound(n) if n.as_ref()==HEAD);
                    if depth == 1 {
                        if seen || !head || local.as_ref() != b"head" {
                            return Err("head".into());
                        }
                        seen = true;
                    }
                    if matches!(&ns, ResolveResult::Bound(n) if n.as_ref()==b"http://www.hancom.co.kr/hwpml/2011/core")
                        && margin_depth == Some(depth - 1)
                    {
                        if let Some((_, id)) = para {
                            let slot = match local.as_ref() {
                                b"intent" | b"indent" => Some(0),
                                b"prev" => Some(1),
                                b"next" => Some(2),
                                _ => None,
                            };
                            if let Some(i) = slot {
                                if attr(&e, "unit")?.as_deref() == Some("HWPUNIT") {
                                    self.paras.get_mut(&id).ok_or("paragraph")?.gaps[i] =
                                        num(&e, "value")?;
                                }
                            }
                        }
                    }
                    if !head {
                        continue;
                    }
                    match local.as_ref() {
                        b"fontface" => {
                            font = match attr(&e, "lang")?.as_deref() {
                                Some("HANGUL") => Some((depth, false)),
                                Some("LATIN") => Some((depth, true)),
                                _ => None,
                            }
                        }
                        b"font" => {
                            if let (Some((d, latin)), Some(id), Some(face)) =
                                (font, num(&e, "id")?, attr(&e, "face")?)
                            {
                                if depth == d + 1 && valid_face(&face) {
                                    self.fonts.insert((latin, id), face);
                                }
                            }
                        }
                        b"charPr" => {
                            ch = num::<u32>(&e, "id")?.map(|id| (depth, id));
                            if let Some((_, id)) = ch {
                                self.chars.insert(
                                    id,
                                    Char {
                                        height: num(&e, "height")?,
                                        color: attr(&e, "textColor")?.filter(|v| {
                                            v.len() == 7
                                                && v.starts_with('#')
                                                && v.as_bytes()[1..]
                                                    .iter()
                                                    .all(u8::is_ascii_hexdigit)
                                        }),
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                        b"fontRef" | b"spacing" | b"ratio" => {
                            if let Some((d, id)) = ch {
                                if depth == d + 1 {
                                    let c = self.chars.get_mut(&id).ok_or("char")?;
                                    if local.as_ref() == b"fontRef" {
                                        c.hangul = num(&e, "hangul")?;
                                        c.latin = num(&e, "latin")?;
                                    } else if local.as_ref() == b"ratio" {
                                        c.ratio = num(&e, "hangul")?;
                                    } else {
                                        c.spacing = num(&e, "hangul")?;
                                    }
                                }
                            }
                        }
                        b"paraPr" => {
                            para = num::<u32>(&e, "id")?.map(|id| (depth, id));
                            if let Some((_, id)) = para {
                                self.paras.insert(id, Paragraph::default());
                            }
                        }
                        b"margin" if para.is_some() => margin_depth = Some(depth),
                        b"align" => {
                            if let Some((_, id)) = para {
                                self.paras.get_mut(&id).ok_or("paragraph")?.align =
                                    attr(&e, "horizontal")?.filter(|v| {
                                        matches!(
                                            v.as_str(),
                                            "LEFT" | "RIGHT" | "CENTER" | "JUSTIFY"
                                        )
                                    });
                            }
                        }
                        b"heading" => {
                            if let Some((_, id)) = para {
                                self.paras.get_mut(&id).ok_or("paragraph")?.level =
                                    num::<usize>(&e, "level")?.unwrap_or(0);
                                self.paras.get_mut(&id).ok_or("paragraph")?.outline =
                                    attr(&e, "type")?.as_deref() == Some("OUTLINE");
                            }
                        }
                        b"lineSpacing" => {
                            if let Some((_, id)) = para {
                                if attr(&e, "type")?.as_deref() == Some("PERCENT") {
                                    self.paras.get_mut(&id).ok_or("paragraph")?.line =
                                        num(&e, "value")?;
                                }
                            }
                        }
                        b"style" => {
                            if let Some(id) = num(&e, "id")? {
                                if attr(&e, "engName")?.as_deref() == Some("Normal")
                                    || attr(&e, "name")?.as_deref() == Some("바탕글")
                                {
                                    self.normal = Some(id);
                                }
                                self.styles.insert(
                                    id,
                                    (
                                        num(&e, "paraPrIDRef")?.unwrap_or(0),
                                        num(&e, "charPrIDRef")?.unwrap_or(0),
                                    ),
                                );
                            }
                        }
                        _ => {}
                    }
                    if self.fonts.len() + self.chars.len() + self.paras.len() + self.styles.len()
                        > LIMIT
                    {
                        return Err("style limit".into());
                    }
                }
                Event::End(_) => {
                    if margin_depth == Some(depth) {
                        margin_depth = None;
                    }
                    if font.is_some_and(|(d, _)| d == depth) {
                        font = None
                    }
                    if ch.is_some_and(|(d, _)| d == depth) {
                        ch = None
                    }
                    if para.is_some_and(|(d, _)| d == depth) {
                        para = None
                    }
                    depth = depth.checked_sub(1).ok_or("head")?;
                }
                Event::DocType(_) => return Err("DTD".into()),
                Event::Eof => break,
                _ => {}
            }
        }
        if !seen || depth != 0 {
            return Err("head".into());
        }
        Ok(())
    }
    fn normal(&self) -> Pair {
        self.styles
            .get(&self.normal.unwrap_or(0))
            .copied()
            .unwrap_or_default()
    }
    // Paper and column settings belong to the first section. Do not merge
    // later sections into a fabricated page geometry.
    pub fn settings(&mut self, e: &BytesStart, name: &[u8], depth: usize) -> Result<()> {
        // The same hp:inMargin name occurs in pictures and tables. Record
        // every sibling at this depth, including unknown namespaces.
        if depth == 4 {
            self.page_depth = None;
            self.owner = match name {
                b"secPr" => Owner::Section,
                b"ctrl" => Owner::Control,
                b"tbl" => Owner::Table,
                _ => Owner::Other,
            };
            return Ok(());
        }
        let mm = |v: u32| v as f64 * 25.4 / 7200.;
        if self.page_depth.is_some_and(|d| depth <= d) {
            self.page_depth = None
        }
        match name {
            b"pagePr"
                if self.owner == Owner::Section
                    && self.page.is_none()
                    && self.body
                    && depth == 5 =>
            {
                if let (Some(w), Some(h)) = (num::<u32>(e, "width")?, num::<u32>(e, "height")?) {
                    let (mut w, mut h) = (mm(w), mm(h));
                    if attr(e, "landscape")?.as_deref() == Some("NARROWLY") && w < h {
                        std::mem::swap(&mut w, &mut h)
                    }
                    if (49.998..=1000.002).contains(&w) && (49.998..=1000.002).contains(&h) {
                        self.page = Some(Page {
                            width_mm: w.clamp(50., 1000.),
                            height_mm: h.clamp(50., 1000.),
                            ..Default::default()
                        });
                        self.page_depth = Some(depth);
                    }
                }
            }
            b"margin" if self.page_depth == Some(depth - 1) => {
                let mut values = [0.; 4];
                for (i, key) in ["left", "right", "top", "bottom"].iter().enumerate() {
                    let Some(value) = num::<u32>(e, key)? else {
                        return Ok(());
                    };
                    let v = mm(value);
                    if !(2.998..=150.002).contains(&v) {
                        return Ok(());
                    }
                    values[i] = v.clamp(3., 150.);
                }
                if let Some(page) = &mut self.page {
                    page.margins_mm = Some(values)
                }
            }
            b"colPr" if self.owner == Owner::Control && depth == 5 && self.body => {
                if let Some(page) = self.page.as_mut().filter(|p| p.columns.is_none()) {
                    if attr(e, "sameSz")?.as_deref() != Some("0") {
                        page.columns = num::<u32>(e, "colCount")?.filter(|v| (1..=6).contains(v));
                        page.gap_mm = num::<u32>(e, "sameGap")?
                            .map(mm)
                            .filter(|v| (0.998..=50.002).contains(v))
                            .map(|v| v.clamp(1., 50.));
                    }
                }
            }
            b"inMargin" if self.owner == Owner::Table && depth == 5 && self.padding.is_none() => {
                if let (Some(x), Some(y)) = (num::<u32>(e, "left")?, num::<u32>(e, "top")?) {
                    if x <= 2000
                        && y <= 2000
                        && num(e, "right")? == Some(x)
                        && num(e, "bottom")? == Some(y)
                    {
                        self.padding = Some([x as f64 / 100., y as f64 / 100.])
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    // Count only sec/p/run/t. Ignore tables, text boxes, notes, and headers.
    pub fn start(&mut self, e: &BytesStart, name: &[u8], depth: usize) -> Result<()> {
        match depth {
            2 => {
                self.run = None;
                self.para = self.normal();
                self.body = name == b"p";
                if self.body {
                    if let Some(style) =
                        num::<u32>(e, "styleIDRef")?.and_then(|id| self.styles.get(&id))
                    {
                        self.para = *style
                    }
                    if let Some(id) = num(e, "paraPrIDRef")? {
                        self.para.0 = id
                    }
                }
            }
            3 => {
                self.run = if self.body && name == b"run" {
                    Some((self.para.0, num(e, "charPrIDRef")?.unwrap_or(self.para.1)))
                } else {
                    None
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn record(&mut self, text: &str) -> Result<()> {
        if let Some(pair) = self.run {
            let n = text.chars().filter(|c| !c.is_whitespace()).count() as u64;
            if n != 0 && self.paras.get(&pair.0).is_some_and(|pr| pr.outline) {
                *self.titles.entry(pair).or_default() += n;
                if self.titles.len() > LIMIT {
                    return Err("style limit".into());
                }
            }
            if n != 0
                && self.chars.contains_key(&pair.1)
                && !self.paras.get(&pair.0).is_some_and(|pr| pr.outline)
            {
                *self.counts.entry(pair).or_default() += n;
                if self.counts.len() > LIMIT {
                    return Err("style limit".into());
                }
            }
        }
        Ok(())
    }
    fn profile(self) -> Result<Profile> {
        let normal = self.normal();
        let ((p, c), n) = self
            .counts
            .iter()
            .map(|(&pair, &n)| (pair, n))
            .max_by_key(|&(pair, n)| (n, pair == normal, std::cmp::Reverse(pair)))
            .unwrap_or((normal, 0));
        let ch = self.chars.get(&c).ok_or("missing style")?;
        let paragraph = self.paras.get(&p);
        let gap = |i: usize, min: i32| {
            paragraph
                .and_then(|v| v.gaps[i])
                .filter(|v| *v != 0 && (min..=7200).contains(v))
                .map(|n| n as f64 / 100.)
        };
        let layout = Fields {
            char_width: ch.ratio.filter(|v| *v != 100 && (50..=200).contains(v)),
            align: paragraph
                .and_then(|p| p.align.clone())
                .filter(|v| v != "JUSTIFY"),
            indent_pt: gap(0, -7200),
            before_pt: gap(1, 0),
            after_pt: gap(2, 0),
            cell_padding_pt: self.padding.filter(|v| *v != [3., 2.]),
            font_name: ch
                .hangul
                .and_then(|id| self.fonts.get(&(false, id)).cloned()),
            latin_font_name: ch.latin.and_then(|id| self.fonts.get(&(true, id)).cloned()),
            font_pt: ch
                .height
                .filter(|v| (700..=3200).contains(v))
                .map(|v| v as f64 / 100.),
            letter_spacing: ch.spacing.filter(|v| (-20..=30).contains(v)),
            line_spacing: self
                .paras
                .get(&p)
                .and_then(|pr| pr.line)
                .filter(|v| (110..=200).contains(v)),
        };
        let mut roles = BTreeMap::new();
        for level in 0..2 {
            if let Some((&(p, c), _)) = self
                .titles
                .iter()
                .filter(|((p, _), _)| self.paras.get(p).is_some_and(|v| v.level == level))
                .max_by_key(|(_, n)| **n)
            {
                if let (Some(pr), Some(ch)) = (self.paras.get(&p), self.chars.get(&c)) {
                    roles.insert(
                        level + 1,
                        Role {
                            height: ch.height.filter(|v| (700..=7200).contains(v)),
                            font: ch
                                .hangul
                                .and_then(|id| self.fonts.get(&(false, id)).cloned()),
                            align: pr.align.clone(),
                            tracking: ch.spacing.filter(|v| (-20..=30).contains(v)),
                            line: pr.line.filter(|v| (100..=260).contains(v)),
                            color: ch.color.clone(),
                        },
                    );
                }
            }
        }
        Ok(Profile {
            roles,
            page: self.page,
            layout,
            source: if n > 0 { "body" } else { "normal" },
            characters: n,
            para_pr_id: p,
            char_pr_id: c,
        })
    }
}

pub fn inspect(file: File) -> Result<Profile> {
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > 512 * MIB as u64 {
        return Err("template".into());
    }
    let mut outline = Outline::default();
    outline.styles = Some(Box::default());
    crate::text::inspect(file, &mut std::io::sink(), &mut outline)?;
    outline.styles.ok_or("template")?.profile()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dominant_run_is_independent_of_event_splits_and_ties_prefer_normal() {
        for count in 0..=32 {
            for first in 0..=count {
                let mut scan = Scan::default();
                scan.header(include_bytes!("styles/header.xml")).unwrap();
                scan.run = Some((1, 5));
                scan.record(&"제목".repeat(40)).unwrap();
                scan.run = Some((5, 5));
                scan.record(&"제".repeat(first)).unwrap();
                scan.record(&"😀".repeat(count - first)).unwrap();
                scan.run = Some((0, 0));
                scan.record(&" 가\n".repeat(16)).unwrap();
                let selected = scan.profile().unwrap();
                assert_eq!(selected.char_pr_id, if count > 16 { 5 } else { 0 });
                assert_eq!(selected.characters, count.max(16) as u64);
            }
        }
    }

    #[test]
    fn body_typography_round_trips_for_every_supported_percentage() {
        use std::io::Write;
        for line in 110..=200 {
            let tracking = (line % 51) - 20;
            let doc = serde_json::json!({"layout":{"line_spacing":line,"letter_spacing":tracking,"font_pt":12.35,
                "font_name":"가<나> & 라","latin_font_name":"Example"},"markdown":"# 제목\n한글과 English"});
            let (bytes, _) =
                crate::compose::compose_json(&serde_json::to_vec(&doc).unwrap(), None).unwrap();
            let mut file = tempfile::NamedTempFile::new().unwrap();
            file.write_all(&bytes).unwrap();
            let result = inspect(file.reopen().unwrap()).unwrap();
            assert_eq!(serde_json::to_value(result.layout).unwrap(), doc["layout"]);
        }
    }
}

#[test]
fn padding_belongs_to_its_own_table() {
    for order in [false, true] {
        for pad in [0, 1, 200, 400, 2000] {
            let mut scan = Scan::default();
            for table in [order, !order] {
                let tag = if table { "tbl" } else { "pic" };
                scan.settings(&BytesStart::new(tag), tag.as_bytes(), 4)
                    .unwrap();
                let value = if table { pad } else { 777 }.to_string();
                let mut margin = BytesStart::new("inMargin");
                for key in ["left", "right", "top", "bottom"] {
                    margin.push_attribute((key, value.as_str()))
                }
                scan.settings(&margin, b"inMargin", 5).unwrap();
                if !table && !order {
                    assert!(scan.padding.is_none())
                }
            }
            assert_eq!(scan.padding, Some([pad as f64 / 100.; 2]));
        }
    }
}
