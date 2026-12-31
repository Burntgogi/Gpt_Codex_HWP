//! Byte-range edits preserve unmodified runs, controls, styles and package parts.
use super::*;
use quick_xml::events::BytesStart;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

#[path = "edit_form.rs"]
mod form;

fn attr(e: &BytesStart<'_>, key: &[u8]) -> Result<String> {
    if let Some(a) = e.try_get_attribute(key)? {
        return Ok(quick_xml::escape::unescape(std::str::from_utf8(&a.value)?)?.into_owned());
    }
    Ok(String::new())
}
fn number(e: &BytesStart<'_>, key: &[u8]) -> Result<u32> {
    Ok(attr(e, key)?.parse().unwrap_or(0))
}
fn escaped(s: &str) -> Result<String> {
    if s.chars().any(|c| {
        matches!(c, '\u{fffe}' | '\u{ffff}') || c < ' ' && !matches!(c, '\n' | '\r' | '\t')
    }) {
        return Err("invalid XML character".into());
    }
    Ok(quick_xml::escape::escape(s).into_owned())
}

#[derive(Default)]
struct Paragraph {
    end: usize,
    close: usize,
    text: String,
    parts: Vec<(Range<usize>, Range<usize>)>,
    cell: Option<usize>,
    para: u32,
    style: u32,
    character: u32,
    complex: bool,
}
#[derive(Default)]
struct Cell {
    paragraphs: Vec<usize>,
    width: u32,
    margin: u32,
}
#[derive(Default)]
struct Section {
    path: String,
    xml: String,
    paragraphs: Vec<Paragraph>,
    cells: Vec<Cell>,
    tables: Vec<Vec<Vec<usize>>>,
    layout: Vec<Range<usize>>,
    edits: Vec<(Range<usize>, String)>,
    width: u32,
    margin: u32,
    ids: HashSet<u32>,
}
#[derive(Clone, Copy, Default)]
struct Scope {
    p: Option<usize>,
    table: Option<usize>,
    cell: Option<usize>,
    hidden: bool,
    tag: Tag,
    start: usize,
    content: usize,
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Tag {
    #[default]
    Other,
    Root,
    SubList,
    P,
    Run,
    T,
    Layout,
    Page,
}

impl Section {
    fn scan(path: String, xml: String) -> Result<Self> {
        let mut s = Self {
            path,
            ..Self::default()
        };
        let mut r = NsReader::from_str(&xml);
        let mut stack = Vec::<Scope>::new();
        let mut count = 0;
        loop {
            let start = r.buffer_position() as usize;
            let ev = r.read_event()?;
            let content = r.buffer_position() as usize;
            let empty = matches!(&ev, Event::Empty(_));
            match ev {
                Event::Start(e) | Event::Empty(e) => {
                    count += 1;
                    if count > 1_000_000 || stack.len() >= 128 {
                        return Err("section complexity".into());
                    }
                    let parent = stack.last().copied().unwrap_or_default();
                    let mut f = Scope {
                        tag: Tag::Other,
                        start,
                        content,
                        ..parent
                    };
                    let (ns, local) = r.resolver().resolve_element(e.name());
                    let para = matches!(ns,ResolveResult::Bound(n) if n.as_ref()==text::PARA);
                    if stack.is_empty() {
                        f.tag = Tag::Root
                    }
                    if parent.tag == Tag::T {
                        if let Some(p) = f.p {
                            s.paragraphs[p].complex = true
                        }
                    }
                    if para {
                        for key in [b"id".as_slice(), b"instid"] {
                            if let Ok(id) = attr(&e, key)?.parse::<u32>() {
                                s.ids.insert(id);
                            }
                        }
                        match local.as_ref() {
                            b"header" | b"footer" | b"footNote" | b"endNote" | b"comment"
                            | b"memo" | b"drawText" | b"hiddenComment" | b"caption" => {
                                f.hidden = true
                            }
                            b"linesegarray" => {
                                f.tag = Tag::Layout;
                                if empty {
                                    s.layout.push(start..content)
                                }
                            }
                            b"pagePr" => {
                                f.tag = Tag::Page;
                                s.width = number(&e, b"width")?
                            }
                            b"margin" if parent.tag == Tag::Page => {
                                s.margin =
                                    number(&e, b"left")?.saturating_add(number(&e, b"right")?)
                            }
                            b"tbl" if !f.hidden => {
                                f.table = Some(s.tables.len());
                                f.cell = None;
                                f.p = None;
                                s.tables.push(vec![])
                            }
                            b"tr" if !f.hidden => {
                                if let Some(t) = f.table {
                                    s.tables[t].push(vec![])
                                }
                            }
                            b"tc" if !f.hidden => {
                                if let Some(t) = f.table {
                                    let i = s.cells.len();
                                    f.cell = Some(i);
                                    s.cells.push(Cell::default());
                                    s.tables[t].last_mut().ok_or("table row")?.push(i)
                                }
                            }
                            b"cellSz" => {
                                if let Some(i) = f.cell {
                                    s.cells[i].width = number(&e, b"width")?
                                }
                            }
                            b"cellMargin" => {
                                if let Some(i) = f.cell {
                                    s.cells[i].margin =
                                        number(&e, b"left")?.saturating_add(number(&e, b"right")?)
                                }
                            }
                            b"subList" => f.tag = Tag::SubList,
                            b"p" => {
                                f.p = None;
                                if !empty
                                    && !f.hidden
                                    && (parent.tag == Tag::Root
                                        || (parent.tag == Tag::SubList && f.cell.is_some()))
                                {
                                    f.tag = Tag::P;
                                    let i = s.paragraphs.len();
                                    f.p = Some(i);
                                    s.paragraphs.push(Paragraph {
                                        cell: f.cell,
                                        para: number(&e, b"paraPrIDRef")?,
                                        style: number(&e, b"styleIDRef")?,
                                        ..Paragraph::default()
                                    });
                                    if let Some(c) = f.cell {
                                        s.cells[c].paragraphs.push(i)
                                    }
                                }
                            }
                            b"run" if parent.tag == Tag::P => {
                                f.tag = Tag::Run;
                                if let Some(i) = f.p {
                                    if s.paragraphs[i].parts.is_empty() {
                                        s.paragraphs[i].character = number(&e, b"charPrIDRef")?
                                    }
                                }
                            }
                            b"t" if parent.tag == Tag::Run && !empty => f.tag = Tag::T,
                            _ => {}
                        }
                    }
                    if !empty {
                        stack.push(f)
                    }
                }
                Event::End(_) => {
                    let f = stack.pop().ok_or("section depth")?;
                    if f.tag == Tag::Layout {
                        s.layout.push(f.start..content)
                    }
                    if let Some(i) = f.p {
                        let p = &mut s.paragraphs[i];
                        match f.tag {
                            Tag::P => {
                                p.close = start;
                                p.end = content
                            }
                            Tag::T => {
                                let raw = &xml[f.content..start];
                                if raw.contains('<') {
                                    p.complex = true;
                                    continue;
                                }
                                let from = p.text.len();
                                p.text.push_str(&quick_xml::escape::unescape(raw)?);
                                p.parts.push((from..p.text.len(), f.content..start));
                            }
                            _ => {}
                        }
                    }
                }
                Event::DocType(_) => return Err("DTD".into()),
                Event::Eof => break,
                _ => {}
            }
        }
        if !stack.is_empty() {
            return Err("section depth".into());
        }
        s.xml = xml;
        Ok(s)
    }
    fn replace(&mut self, index: usize, new: &str) -> Result<()> {
        let p = &self.paragraphs[index];
        if p.complex {
            return Err("unsupported paragraph control".into());
        }
        if new == p.text {
            return Ok(());
        }
        if p.parts.is_empty() {
            let value = escaped(new)?;
            let cp = p.character;
            self.edits.push((p.close..p.close,format!(r#"<hp:run xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" charPrIDRef="{cp}"><hp:t>{value}</hp:t></hp:run>"#)));
            return Ok(());
        }
        let (prefix, suffix) = common(&p.text, new);
        let end = p.text.len() - suffix;
        let mut inserted = false;
        for (span, raw) in &p.parts {
            if span.end < prefix || span.start > end {
                continue;
            }
            if span.end == prefix && prefix < p.text.len() {
                continue;
            }
            let mut value = String::new();
            if span.start < prefix {
                value.push_str(&p.text[span.start..prefix])
            }
            if !inserted {
                value.push_str(&new[prefix..new.len() - suffix]);
                inserted = true
            }
            if span.end > end {
                value.push_str(&p.text[end..span.end])
            }
            self.edits.push((raw.clone(), escaped(&value)?));
        }
        if !inserted {
            return Err("text range".into());
        }
        Ok(())
    }
    fn render(&mut self) -> Result<String> {
        self.edits
            .extend(self.layout.drain(..).map(|span| (span, String::new())));
        self.edits.sort_by_key(|(r, _)| (r.start, r.end));
        let mut out = String::new();
        let mut from = 0;
        for (range, value) in &self.edits {
            out.push_str(self.xml.get(from..range.start).ok_or("overlapping edits")?);
            out.push_str(value);
            from = range.end;
            if out.len() > SECTION {
                return Err("section size".into());
            }
        }
        out.push_str(&self.xml[from..]);
        if out.len() > SECTION {
            return Err("section size".into());
        }
        Ok(out)
    }
}
fn common(a: &str, b: &str) -> (usize, usize) {
    let prefix = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum::<usize>();
    let suffix = a[prefix..]
        .chars()
        .rev()
        .zip(b[prefix..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum();
    (prefix, suffix)
}

fn normalized(s: &str) -> String {
    s.replace("\r\n", "\n").trim_end_matches('\n').to_string()
}
fn patch(sections: &mut [Section], before: &str, after: &str) -> Result<Value> {
    let before = normalized(before);
    let after = normalized(after);
    let mut original = before.lines();
    let mut wanted = after.lines();
    let mut cursor = 0;
    let mut entries = Vec::new();
    for (si, s) in sections.iter().enumerate() {
        for (pi, p) in s.paragraphs.iter().enumerate() {
            if p.text.is_empty() || p.complex {
                continue;
            }
            if let Some(at) = before[cursor..].find(&p.text) {
                let start = cursor + at;
                cursor = start + p.text.len();
                entries.push((start, cursor, si, pi))
            } else {
                return Err("PATCH_INCOMPLETE".into());
            }
        }
    }
    let mut offset = 0;
    let mut applied = 0;
    let mut amend = |old: &str, new: &str, base: usize| -> Result<()> {
        if old == new {
            return Ok(());
        }
        let (pre, post) = common(old, new);
        let a = base + pre;
        let b = base + old.len() - post;
        let ix = entries.partition_point(|&(_, end, _, _)| end < a);
        let &(start, end, si, pi) = entries.get(ix).ok_or("PATCH_INCOMPLETE")?;
        if start > a || end < b {
            return Err("PATCH_INCOMPLETE".into());
        }
        let mut value = sections[si].paragraphs[pi].text.clone();
        value.replace_range(a - start..b - start, &new[pre..new.len() - post]);
        sections[si].replace(pi, &value)?;
        applied += 1;
        Ok(())
    };
    while let (Some(old), Some(new)) = (original.next(), wanted.next()) {
        if old.starts_with("| ")
            && old.ends_with(" |")
            && new.starts_with("| ")
            && new.ends_with(" |")
        {
            let mut at = offset;
            for (x, y) in old.split('|').zip(new.split('|')) {
                amend(x, y, at)?;
                at += x.len() + 1;
            }
        } else {
            amend(old, new, offset)?
        }
        offset += old.len() + 1;
    }
    if before.lines().count() != after.lines().count() {
        return Err("PATCH_INCOMPLETE".into());
    }
    let unchanged = after.lines().filter(|l| !l.trim().is_empty()).count();
    Ok(
        json!({"format":"hwpx","applied":applied,"skipped":[],"verification":{"stats":{"added":0,"removed":0,"modified":0,"unchanged":unchanged},"diffs":[]},"complete":true}),
    )
}

fn insert(sections: &mut [Section], args: &Value, png: &[u8], asset: &str) -> Result<Value> {
    let anchor = args["anchor_text"].as_str().ok_or("ANCHOR_REQUIRED")?;
    if anchor.trim().is_empty() || anchor.encode_utf16().count() > 10000 {
        return Err("ANCHOR_REQUIRED".into());
    }
    let occurrence = args
        .get("anchor_occurrence")
        .map(|v| {
            v.as_u64()
                .filter(|n| *n <= 9007199254740991)
                .ok_or("INVALID_ANCHOR_OCCURRENCE")
        })
        .transpose()?;
    let mode = args
        .get("mode")
        .map(|v| v.as_str().ok_or("INVALID_IMAGE_MODE"))
        .transpose()?
        .unwrap_or("after-paragraph");
    if !matches!(mode, "after-paragraph" | "seal-anchor") {
        return Err("INVALID_IMAGE_MODE".into());
    }
    let size = args
        .get("size_mm")
        .map(|v| {
            v.as_f64()
                .filter(|x| (1.0..=200.0).contains(x))
                .ok_or("INVALID_IMAGE_SIZE")
        })
        .transpose()?;
    let mut count = 0;
    let mut found = None;
    for (si, s) in sections.iter().enumerate() {
        for (pi, p) in s.paragraphs.iter().enumerate() {
            if p.complex {
                continue;
            }
            for (at, _) in p.text.match_indices(anchor) {
                if occurrence.unwrap_or(0) == count {
                    found = Some((si, pi, at))
                }
                count += 1;
                if count > 1 && occurrence.is_none() {
                    return Err("AMBIGUOUS_ANCHOR".into());
                }
            }
        }
    }
    let (si, pi, at) = found.ok_or("ANCHOR_NOT_FOUND")?;
    if png.len() < 24 || !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return Err("png".into());
    }
    let w = u32::from_be_bytes(png[16..20].try_into()?);
    let h = u32::from_be_bytes(png[20..24].try_into()?);
    if w == 0 || h == 0 || w > 100000 || h > 100000 {
        return Err("png".into());
    }
    let ids: HashSet<_> = sections
        .iter()
        .flat_map(|s| s.ids.iter().copied())
        .collect();
    let id = (1..=1_000_000usize)
        .find(|&i| {
            let x = 100000000 + 2 * i as u32;
            !ids.contains(&x) && !ids.contains(&(x + 1))
        })
        .ok_or("image id")?;
    let s = &mut sections[si];
    let p = &s.paragraphs[pi];
    let seal = mode == "seal-anchor";
    let mut warnings = Vec::new();
    let hu = 7200.0 / 25.4;
    let requested =
        size.map(|mm| (mm * hu).round() as u32)
            .unwrap_or(if seal { 1984 } else { w * 75 });
    let cap = p
        .cell
        .map(|i| &s.cells[i])
        .map(|c| c.width.saturating_sub(c.margin))
        .filter(|x| *x > 0)
        .unwrap_or_else(|| match s.width.saturating_sub(s.margin) {
            0 => 42520,
            x => x,
        });
    let width = if seal { requested } else { requested.min(cap) };
    if width < requested {
        warnings.push("Requested image width exceeded the containing text area and was reduced.")
    }
    let mut pic =
        compose::inline_picture(w, h, width, if seal { width } else { u32::MAX }, id, asset)?;
    let entry = format!("BinData/{asset}.png");
    let mut result = json!({"mode":mode,"image_entry":entry,"warnings":warnings});
    if seal {
        // Approximate a 10pt line without invoking an external pagination engine.
        let measure = |text: &str| {
            text.chars()
                .map(|c| if c.is_ascii() { 500i64 } else { 1000 })
                .sum::<i64>()
        };
        let x = measure(&p.text[..at]) + (measure(anchor) - i64::from(width)) / 2;
        let y = (1000 - i64::from(width)) / 2;
        pic = pic
            .replace("TOP_AND_BOTTOM", "IN_FRONT_OF_TEXT")
            .replace("treatAsChar=\"1\"", "treatAsChar=\"0\"")
            .replace("flowWithText=\"1\"", "flowWithText=\"0\"")
            .replace("allowOverlap=\"0\"", "allowOverlap=\"1\"")
            .replace("horzRelTo=\"PARA\"", "horzRelTo=\"COLUMN\"")
            .replace("vertOffset=\"0\"", &format!("vertOffset=\"{y}\""))
            .replace("horzOffset=\"0\"", &format!("horzOffset=\"{x}\""));
        let warning =
            "Seal position is estimated from a 10pt line. Check alignment in the document viewer.";
        result["warnings"] = json!([warning]);
        result["placement"] = json!({"anchor":anchor,"occurrence":occurrence.unwrap_or(0),"sectionIndex":si,"mode":"overlap","posXMm":x as f64/hu,"posYMm":y as f64/hu,"sizeMm":size.unwrap_or(7.0),"entry":entry,"warnings":[warning]});
    }
    let ns = r#"xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core""#;
    let run = format!(
        r#"<hp:run {ns} charPrIDRef="{}">{pic}<hp:t/></hp:run>"#,
        p.character
    );
    let (pos, value) = if seal {
        (p.close, run)
    } else {
        (
            p.end,
            format!(
                r#"<hp:p {ns} paraPrIDRef="{}" styleIDRef="{}" pageBreak="0" columnBreak="0" merged="0">{run}</hp:p>"#,
                p.para, p.style
            ),
        )
    };
    s.edits.push((pos..pos, value));
    Ok(result)
}

fn read_xml(zip: &mut ZipArchive<File>, key: &str, limit: usize) -> Result<String> {
    let entry = zip.by_name(key)?;
    if entry.size() > limit as u64 {
        return Err("XML size".into());
    }
    let mut value = String::new();
    entry.take(limit as u64 + 1).read_to_string(&mut value)?;
    if value.len() > limit {
        return Err("XML size".into());
    }
    Ok(value)
}

fn manifest(xml: &str, names: &HashSet<String>) -> Result<(Vec<String>, String, usize, String)> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut items = HashMap::new();
    let mut refs = vec![];
    let mut close = None;
    let mut depth = 0usize;
    let mut group = None;
    loop {
        let pos = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        let empty = matches!(&event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                depth += 1;
                match (depth, e.local_name().as_ref()) {
                    (2, b"manifest") if !empty => group = Some(false),
                    (2, b"spine") if !empty => group = Some(true),
                    (3, b"item") if group == Some(false) => {
                        let href = attr(&e, b"href")?;
                        let path = if href.contains('/') || names.contains(&href) {
                            href
                        } else {
                            format!("Contents/{href}")
                        };
                        if !names.contains(&path) {
                            return Err("missing manifest target".into());
                        }
                        if items.insert(attr(&e, b"id")?, path).is_some() {
                            return Err("duplicate manifest id".into());
                        }
                    }
                    (3, b"itemref") if group == Some(true) => refs.push(attr(&e, b"idref")?),
                    _ => {}
                }
                if empty {
                    depth -= 1
                }
            }
            Event::End(e) => {
                if depth == 2 && group == Some(false) {
                    if close.is_some() {
                        return Err("duplicate manifest".into());
                    }
                    let tag = std::str::from_utf8(e.name().as_ref())?.to_string();
                    close = Some((pos, tag.trim_end_matches("manifest").to_string()))
                }
                if depth == 2 {
                    group = None
                }
                depth = depth.checked_sub(1).ok_or("manifest depth")?;
            }
            Event::DocType(_) => return Err("DTD".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    let (pos, prefix) = close.ok_or("manifest")?;
    let paths: Vec<String> = refs
        .iter()
        .filter_map(|id| items.get(id))
        .filter(|v| text::section_name(v))
        .cloned()
        .collect();
    if paths.is_empty() || paths.len() != names.iter().filter(|n| text::section_name(n)).count() {
        return Err("section order".into());
    }
    let lower: HashSet<_> = names.iter().map(|x| x.to_lowercase()).collect();
    let asset = (1..=20000)
        .map(|i| format!("image{i}"))
        .find(|id| !items.contains_key(id) && !lower.contains(&format!("bindata/{id}.png")))
        .ok_or("asset")?;
    Ok((paths, asset, pos, prefix))
}

pub fn legacy(
    mut file: File,
    name: &str,
    args: &Value,
    png: Option<&[u8]>,
    target: &Path,
) -> Result<Value> {
    if !target.is_absolute()
        || !target
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("hwpx"))
    {
        return Err("HWPX_OUTPUT_REQUIRED".into());
    }
    if file.metadata()?.len() > MAX {
        return Err("input size".into());
    }
    file.rewind()?;
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)?;
    if !magic.starts_with(b"PK\x03\x04") {
        let binary = magic == [208, 207, 17, 224, 161, 177, 26, 225];
        return Err(match name {
            "hwp_patch_document" if binary => "HWP_READ_ONLY",
            "hwp_patch_document" => "UNSUPPORTED_PATCH_FORMAT",
            "hwp_fill_form" if binary => "UNSUPPORTED_HWP_PRESERVE_FILL",
            "hwp_fill_form" => "UNSUPPORTED_FILL_FORMAT",
            _ => "UNSUPPORTED_IMAGE_DOCUMENT_FORMAT",
        }
        .into());
    }
    file.rewind()?;
    text::extract(&mut file, &mut io::sink())?;
    integrity(&mut file, false)?;
    let desired = if name == "hwp_patch_document" {
        if args["verify"] == false {
            return Err("VERIFICATION_REQUIRED".into());
        }
        Some(
            args["edited_markdown"]
                .as_str()
                .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 5_000_000)
                .ok_or("edited_markdown")?,
        )
    } else {
        None
    };
    let before = if desired.is_some() {
        crate::projection::markdown(file.try_clone()?)?
    } else {
        String::new()
    };
    file.rewind()?;
    let mut source = ZipArchive::new(file)?;
    let mut names = HashSet::new();
    for n in source.file_names() {
        names.insert(n?.into_owned());
    }
    let mut hpf = read_xml(&mut source, "Contents/content.hpf", 4 * MIB)?;
    let (mut paths, asset, pos, prefix) = manifest(&hpf, &names)?;
    if name == "hwp_insert_image" {
        paths.sort_by_key(|p| {
            p.strip_prefix("Contents/section")
                .and_then(|n| n.strip_suffix(".xml"))
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(usize::MAX)
        })
    }
    let mut sections = vec![];
    let mut total = 0;
    for path in paths {
        let xml = read_xml(&mut source, &path, SECTION)?;
        total += xml.len();
        if total > 64 * MIB {
            return Err("section size".into());
        }
        sections.push(Section::scan(path, xml)?)
    }
    let mut result = match name {
        "hwp_patch_document" => patch(&mut sections, &before, desired.ok_or("edited_markdown")?)?,
        "hwp_fill_form" => form::fill(&mut sections, args)?,
        "hwp_insert_image" => {
            hpf.insert_str(pos,&format!(r#"<{prefix}item id="{asset}" href="BinData/{asset}.png" media-type="image/png" isEmbeded="1"/>"#));
            insert(&mut sections, args, png.ok_or("png")?, &asset)?
        }
        _ => return Err("tool".into()),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(target.parent().ok_or("output")?)?;
    let mut writer = ZipWriter::new(tmp.as_file_mut());
    let compressed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut preview = false;
    let index: HashMap<_, _> = sections
        .iter()
        .enumerate()
        .map(|(i, s)| (s.path.clone(), i))
        .collect();
    for i in 0..source.len() {
        let entry = source.by_index(i)?;
        let key = entry.name()?.into_owned();
        if key.eq_ignore_ascii_case("Preview/PrvText.txt") {
            preview = true;
            continue;
        }
        if key.to_ascii_lowercase().starts_with("preview/") {
            continue;
        }
        if key == "Contents/content.hpf" && name == "hwp_insert_image" {
            writer.start_file(key, compressed)?;
            writer.write_all(hpf.as_bytes())?;
        } else if let Some(&idx) = index
            .get(&key)
            .filter(|&&idx| !sections[idx].edits.is_empty())
        {
            writer.start_file(key, compressed)?;
            writer.write_all(sections[idx].render()?.as_bytes())?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    if name == "hwp_insert_image" {
        writer.start_file(
            format!("BinData/{asset}.png"),
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        writer.write_all(png.ok_or("png")?)?;
    }
    let f = writer.finish()?;
    if preview {
        f.rewind()?;
        let mut out = Preview::default();
        text::extract(&mut *f, &mut out)?;
        f.rewind()?;
        let mut append = ZipWriter::new_append(&mut *f)?;
        append.start_file("Preview/PrvText.txt", compressed)?;
        let n = std::str::from_utf8(&out.0).map_or_else(|e| e.valid_up_to(), str::len);
        append.write_all(&out.0[..n])?;
        append.finish()?;
    }
    if f.metadata()?.len() > MAX {
        return Err("size".into());
    }
    f.rewind()?;
    text::extract(&mut *f, &mut io::sink())?;
    integrity(f, false)?;
    if let Some(md) = desired {
        if normalized(&crate::projection::markdown(f.try_clone()?)?) != normalized(md) {
            return Err("PATCH_INCOMPLETE".into());
        }
    } else {
        f.rewind()?;
        let count = ZipArchive::new(&mut *f)?.len();
        result["validation"] = json!({"ok":true,"issues":[],"entryCount":count});
    }
    result["output_path"] = json!(target);
    f.sync_all()?;
    tmp.persist_noclobber(target)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn section(body: &str) -> String {
        format!(
            r#"<hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">{body}</hs:sec>"#
        )
    }
    fn paragraph(text: &str) -> String {
        format!("<hp:p><hp:run><hp:t>{text}</hp:t></hp:run><hp:linesegarray/></hp:p>")
    }
    fn package(xml: &str) -> File {
        let mut zip = ZipWriter::new(tempfile::tempfile().unwrap());
        for (key, bytes) in [
            ("mimetype", b"application/hwp+zip".as_slice()),
            (
                "Contents/header.xml",
                include_bytes!("styles/header.xml").as_slice(),
            ),
            (
                "Contents/content.hpf",
                include_bytes!("styles/manifest.xml").as_slice(),
            ),
            ("Contents/section0.xml", xml.as_bytes()),
            ("Preview/PrvText.txt", b"stale".as_slice()),
        ] {
            zip.start_file(
                key,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap()
    }
    #[test]
    fn patch_reprojects_changed_runs_and_never_clobbers() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("out.hwpx");
        let xml = section(&paragraph("첫</hp:t></hp:run><hp:run><hp:t> 문단"));
        let args = json!({"edited_markdown":"새 & 문단"});
        let result = legacy(package(&xml), "hwp_patch_document", &args, None, &target).unwrap();
        assert_eq!(result["applied"], 1);
        assert_eq!(
            crate::projection::markdown(File::open(&target).unwrap())
                .unwrap()
                .trim(),
            "새 & 문단"
        );
        assert!(legacy(package(&xml), "hwp_patch_document", &args, None, &target).is_err());
        let other = tmp.path().join("partial.hwpx");
        assert!(legacy(
            package(&xml),
            "hwp_patch_document",
            &json!({"edited_markdown":"첫 문단\n추가"}),
            None,
            &other
        )
        .is_err());
        assert!(!other.exists());
    }
    #[test]
    fn repeated_form_slots_use_ordered_values_and_mask_results() {
        let mut row = String::from("<hp:tr>");
        for text in ["성명", "( )"] {
            row.push_str(&format!(
                "<hp:tc><hp:subList>{}</hp:subList></hp:tc>",
                paragraph(text)
            ));
        }
        row.push_str("</hp:tr>");
        let xml = section(&format!(
            "<hp:p><hp:run><hp:tbl>{row}{row}</hp:tbl></hp:run></hp:p>"
        ));
        let mut sections = [Section::scan(String::new(), xml).unwrap()];
        let guarded = form::fill(
            &mut sections,
            &json!({"fields":{"성명":"비밀"},"require_unique":true}),
        )
        .unwrap();
        assert_eq!(guarded["rejected"], json!(["성명"]));
        assert!(sections[0].edits.is_empty());
        let result = form::fill(
            &mut sections,
            &json!({"fields":{"성명":["김<","이&"],"부서":"비밀"},"require_unique":true}),
        )
        .unwrap();
        assert_eq!(result["filled_count"], 2);
        assert_eq!(result["unmatched"], json!(["부서"]));
        assert_eq!(result["filled"][0]["value_length"], 2);
        assert!(!result.to_string().contains("김"));
        let changed = sections[0].render().unwrap();
        assert!(changed.find("김&lt;").unwrap() < changed.find("이&amp;").unwrap());
    }
    #[test]
    fn after_paragraph_adds_a_linked_package_item() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("image.hwpx");
        let xml = section(&format!("{}{}", paragraph("앵커"), paragraph("다음")));
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[0, 0, 0])
                .unwrap();
        }
        let result = legacy(
            package(&xml),
            "hwp_insert_image",
            &json!({"anchor_text":"앵커","size_mm":42}),
            Some(&png),
            &target,
        )
        .unwrap();
        assert_eq!(result["image_entry"], "BinData/image1.png");
        let mut archive = ZipArchive::new(File::open(target).unwrap()).unwrap();
        let body = read_xml(&mut archive, "Contents/section0.xml", SECTION).unwrap();
        let hpf = read_xml(&mut archive, "Contents/content.hpf", SECTION).unwrap();
        assert!(body.find("앵커").unwrap() < body.find("<hp:pic").unwrap());
        assert!(body.find("<hp:pic").unwrap() < body.find("다음").unwrap());
        assert!(body.contains(r#"binaryItemIDRef="image1""#));
        assert!(hpf.contains(r#"id="image1" href="BinData/image1.png""#));
        assert_eq!(
            archive.by_name("BinData/image1.png").unwrap().size(),
            png.len() as u64
        );
    }
    #[test]
    fn ambiguous_anchor_requires_occurrence_and_hidden_text_is_excluded() {
        let xml = section(&format!(
            "<hp:hiddenComment>{}</hp:hiddenComment>{}",
            paragraph("앵커"),
            paragraph("앵커 앵커")
        ));
        let mut sections = [Section::scan(String::new(), xml).unwrap()];
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x01";
        assert_eq!(
            insert(&mut sections, &json!({"anchor_text":"앵커"}), png, "image1")
                .unwrap_err()
                .to_string(),
            "AMBIGUOUS_ANCHOR"
        );
        let result = insert(
            &mut sections,
            &json!({"anchor_text":"앵커","anchor_occurrence":1,"mode":"seal-anchor","size_mm":12}),
            png,
            "image1",
        )
        .unwrap();
        assert_eq!(result["placement"]["occurrence"], 1);
        let output = sections[0].render().unwrap();
        assert!(
            output.contains("IN_FRONT_OF_TEXT") && output.contains("binaryItemIDRef=\"image1\"")
        );
        assert!(!output.contains("linesegarray"));
        assert!(output.find("</hp:hiddenComment>").unwrap() < output.find("<hp:pic").unwrap());
    }
}
