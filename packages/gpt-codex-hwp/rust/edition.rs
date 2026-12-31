//! Native paragraph controls. All text passes through XML escaping. Layout and
//! style IDs are generated here, never copied as XML from a template.
use super::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ops::Range;

pub(crate) fn extend_schema(g: &mut Value) {
    let text = json!({"type":"string","maxLength":512});
    let mut paper = g["layout"].clone();
    let fields = paper["properties"].as_object_mut().unwrap();
    fields.retain(|k, _| {
        matches!(
            k.as_str(),
            "width_mm" | "height_mm" | "columns" | "gap_mm" | "margins_mm" | "margin_mm"
        )
    });
    for k in ["header", "footer"] {
        fields.insert(k.into(), text.clone());
    }
    fields.insert("page_number".into(), json!({"type":"boolean"}));
    fields.insert(
        "start_page".into(),
        json!({"type":"integer","minimum":1,"maximum":65535}),
    );
    fields.insert("hide_first".into(), json!({"type":"boolean"}));
    g["sections"] = json!({"type":"array","minItems":1,"maxItems":64,"items":paper,"description":"Separate sections with {{section}} on a line."});
    let span = json!({"type":"integer","minimum":1,"maximum":1000});
    let cell = json!({"type":"string","maxLength":16384});
    g["tables"] = json!({"type":"object","description":"{{table:id}}. Omit cells covered by an earlier span.","additionalProperties":{"type":"object","required":["rows"],"additionalProperties":false,"properties":{
 "rows":{"type":"array","minItems":1,"maxItems":10000,"items":{"type":"array","maxItems":64,"items":{"anyOf":[cell,{"type":"object","additionalProperties":false,"required":["text"],"properties":{"text":cell,"row_span":span,"col_span":span}}]}}},
 "widths":{"type":"array","maxItems":64,"items":span},"header_rows":{"type":"integer","minimum":0,"maximum":64},"repeat_header":{"type":"boolean"},"caption":text}}});
    let image = &mut g["images"]["items"]["properties"];
    image["caption"] = text;
    image["align"] = json!({"type":"string","enum":["LEFT","CENTER","RIGHT"]});
    image["wrap"] = json!({"type":"string","enum":["inline","square","front","behind"]});
    image["width_mm"]["maximum"] = json!(1000);
}
#[derive(Default)]
pub(super) struct Book {
    pub parts: Vec<Part>,
    pub items: BTreeMap<usize, Item>,
    pub pictures: BTreeMap<usize, Value>,
    roles: BTreeMap<usize, crate::typography::Role>,
}
pub(super) struct Part {
    pub layout: Layout,
    pub range: Range<usize>,
    props: Value,
}
fn safe(text: &str) -> Result<String> {
    if text
        .chars()
        .any(|c| c.is_control() && c != '\t' || matches!(c, '\u{ffff}' | '\u{fffe}'))
    {
        return Err("INVALID_TEXT".into());
    }
    Ok(escape(text).into_owned())
}
fn mm(v: &Value, old: u32) -> u32 {
    v.as_f64()
        .map_or(old, |x| (x * 7200. / 25.4).round() as u32)
}
impl Part {
    fn new(base: &Layout, range: Range<usize>, p: &Value) -> Result<Self> {
        if range.is_empty() {
            return Err("EMPTY_SECTION".into());
        }
        let mut l = base.clone();
        l.width = mm(&p["width_mm"], l.width);
        l.height = mm(&p["height_mm"], l.height);
        l.columns = p["columns"].as_u64().unwrap_or(l.columns as u64) as u32;
        l.gap = mm(&p["gap_mm"], l.gap);
        if p.get("margins_mm").is_some() && p.get("margin_mm").is_some() {
            return Err("layout".into());
        }
        for (i, m) in l.margins.iter_mut().enumerate() {
            *m = mm(&p["margins_mm"][i], mm(&p["margin_mm"], *m));
        }
        l.column()?;
        Ok(Self {
            layout: l,
            range,
            props: p.clone(),
        })
    }
    pub fn reserved(&self) -> u32 {
        ["header", "footer"]
            .iter()
            .filter(|k| self.props[**k].is_string())
            .count() as u32
            * 1800
    }
    pub fn configure(&self, s: &mut String, index: usize) -> Result<()> {
        let p = &self.props;
        if p["hide_first"] == true {
            for k in ["hideFirstHeader", "hideFirstFooter", "hideFirstPageNum"] {
                *s = s.replace(&format!("{k}=\"0\""), &format!("{k}=\"1\""));
            }
        }
        if let Some(n) = p["start_page"].as_u64() {
            *s = s.replacen("page=\"0\"", &format!("page=\"{n}\""), 1)
        }
        for (j, k) in ["header", "footer"].iter().enumerate() {
            if let Some(t) = p[k].as_str() {
                let text = safe(t)?;
                let id = 800_000_000 + index * 2 + j;
                *s = s.replace(&format!("{k}=\"0\""), &format!("{k}=\"1800\""));
                write!(
                    s,
                    r#"<hp:ctrl><hp:{k} id="{id}" applyPageType="BOTH"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p></hp:subList></hp:{k}></hp:ctrl>"#
                )?;
            }
        }
        if p["page_number"] == true {
            s.push_str(r#"<hp:ctrl><hp:pageNum pos="BOTTOM_CENTER" formatType="DIGIT" sideChar=""/></hp:ctrl>"#)
        }
        Ok(())
    }
}
pub(super) enum Item {
    Table(String, u32),
    List(usize, String),
    Keep(String),
    Field(String, String),
    Note(bool, String, String),
}
fn caption(text: &str, kind: &str, width: u32, i: usize) -> Result<String> {
    let label = if kind == "TABLE" { "표" } else { "그림" };
    let t = safe(text)?;
    Ok(format!(
        r#"<hp:caption side="BOTTOM" fullSz="0" width="{width}" gap="300" lastWidth="{width}"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="{width}" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p id="{i}" paraPrIDRef="10" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>{label} </hp:t><hp:ctrl><hp:autoNum num="1" numType="{kind}"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar="" supscript="0"/></hp:autoNum></hp:ctrl><hp:t> {t}</hp:t></hp:run></hp:p></hp:subList></hp:caption>"#
    ))
}
pub(super) fn picture(mut xml: String, p: &Value, width: u32, i: usize) -> Result<String> {
    if let Some(t) = p["caption"].as_str() {
        let at = xml.find("<hp:shapeComment>").ok_or("picture")?;
        xml.insert_str(at, &caption(t, "PICTURE", width, i)?);
    }
    let wrap = match p["wrap"].as_str() {
        Some("square") => "SQUARE",
        Some("front") => "IN_FRONT_OF_TEXT",
        Some("behind") => "BEHIND_TEXT",
        _ => return Ok(xml),
    };
    Ok(xml
        .replacen("TOP_AND_BOTTOM", wrap, 1)
        .replacen("treatAsChar=\"1\"", "treatAsChar=\"0\"", 1)
        .replacen(
            "horzAlign=\"LEFT\"",
            &format!("horzAlign=\"{}\"", p["align"].as_str().unwrap_or("LEFT")),
            1,
        ))
}
impl Item {
    pub fn height(&self, layout: &Layout, width: u32) -> u64 {
        let chars = (width / layout.advance(layout.font)).max(1) as usize;
        let lines = |s: &str| s.chars().count().max(1).div_ceil(chars) as u64;
        let n = match self {
            Self::Table(_, h) => return u64::from(*h),
            Self::List(_, s) | Self::Keep(s) | Self::Field(_, s) => lines(s),
            Self::Note(end, body, note) => lines(body) + if *end { 0 } else { lines(note) },
        };
        n * u64::from(layout.font) * u64::from(layout.spacing) / 100
    }
    pub fn style(&self, para: usize, ch: usize) -> (usize, usize) {
        match self {
            Self::List(level, _) => (13 + level, 0),
            Self::Keep(_) => (12, 0),
            Self::Table(..) => (9, 0),
            _ => (para, ch),
        }
    }
    pub fn write(
        &self,
        xml: &mut impl Write,
        _width: u32,
        i: usize,
        counts: &mut [u32; 2],
    ) -> Result<()> {
        let id = 600_000_000 + i;
        match self {
            Self::Table(s, _) => xml.write_all(s.as_bytes())?,
            Self::List(_, s) | Self::Keep(s) => write!(xml, "<hp:t>{}</hp:t>", safe(s)?)?,
            Self::Field(key, value) => {
                let k = safe(key)?;
                let v = safe(value)?;
                write!(
                    xml,
                    r#"<hp:ctrl><hp:fieldBegin id="{id}" type="CLICK_HERE" name="{k}" editable="1" dirty="0" zorder="-1" fieldid="{id}"><hp:parameters cnt="1" name=""><hp:stringParam name="ClickHereStr">{v}</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t>{v}</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="{id}" fieldid="{id}"/></hp:ctrl><hp:t/>"#
                )?;
            }
            Self::Note(end, body, note) => {
                let (tag, kind) = if *end {
                    ("endNote", "ENDNOTE")
                } else {
                    ("footNote", "FOOTNOTE")
                };
                let count = &mut counts[*end as usize];
                *count += 1;
                let b = safe(body)?;
                let n = safe(note)?;
                write!(
                    xml,
                    r#"<hp:t>{b}</hp:t><hp:ctrl><hp:{tag} number="{count}" suffixChar=")" instId="{id}"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p paraPrIDRef="9" styleIDRef="0"><hp:run charPrIDRef="0"><hp:ctrl><hp:autoNum num="{count}" numType="{kind}"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar=")" supscript="0"/></hp:autoNum></hp:ctrl><hp:t> {n}</hp:t></hp:run></hp:p></hp:subList></hp:{tag}></hp:ctrl><hp:t/>"#
                )?;
            }
        }
        Ok(())
    }
}

impl Book {
    pub fn new(
        plan: &Plan,
        args: &Value,
        template: Option<&crate::typography::Profile>,
    ) -> Result<Self> {
        let mut book = Self::default();
        if let Some(profile) = template {
            book.roles.clone_from(&profile.roles)
        }
        for (i, img) in args["images"].as_array().into_iter().flatten().enumerate() {
            book.pictures.insert(i, img.clone());
        }
        let mut start = 0;
        let mut tables = std::collections::HashSet::new();
        let mut remaining = 64 * MIB;
        for i in 0..=plan.blocks.len() {
            if i == plan.blocks.len()
                || matches!(&plan.blocks[i],Block::Text(s) if s.trim()=="{{section}}")
            {
                let n = book.parts.len();
                if n >= 64 {
                    return Err("SECTION_LIMIT".into());
                }
                let part = Part::new(&plan.layout, start..i, &args["sections"][n])?;
                for j in start..i {
                    let Block::Text(line) = &plan.blocks[j] else {
                        continue;
                    };
                    let line = line.trim();
                    let arg =
                        |prefix: &str| line.strip_prefix(prefix).and_then(|s| s.strip_suffix("}}"));
                    let item = if let Some(k) = arg("{{table:") {
                        if !tables.insert(k) {
                            return Err("DUPLICATE_TABLE".into());
                        }
                        let mut spec = args["tables"].get(k).ok_or("MISSING_TABLE")?.clone();
                        let cap = spec.as_object_mut().ok_or("table")?.remove("caption");
                        let width = part.layout.column()?;
                        let (mut xml, height) =
                            crate::ole::merged_table(&spec, width, 400_000_000 + j as u32)?;
                        if let Some(Value::String(t)) = cap {
                            let at = xml.find("<hp:tr>").ok_or("table")?;
                            xml.insert_str(at, &caption(&t, "TABLE", width, j)?);
                        }
                        remaining = remaining.checked_sub(xml.len()).ok_or("TABLE_LIMIT")?;
                        Item::Table(xml, height)
                    } else if let Some(s) = arg("{{field:") {
                        let (key, v) = s.split_once('|').unwrap_or((s, s));
                        if key.is_empty() || key.chars().count() > 128 || v.is_empty() {
                            return Err("INVALID_FIELD".into());
                        }
                        Item::Field(key.into(), v.into())
                    } else if let Some(s) = line.strip_prefix("{{keep}} ") {
                        Item::Keep(s.into())
                    } else if let Some(s) = line.strip_prefix("{{list:") {
                        let (level, t) = s.split_once("}} ").ok_or("INVALID_LEVEL")?;
                        let level = level.parse::<usize>()?;
                        if !(1..=7).contains(&level) {
                            return Err("INVALID_LEVEL".into());
                        }
                        Item::List(level - 1, t.into())
                    } else if let Some((t, n)) = line
                        .strip_suffix("}}")
                        .and_then(|s| s.rsplit_once("{{footnote:"))
                    {
                        Item::Note(false, t.into(), n.into())
                    } else if let Some((t, n)) = line
                        .strip_suffix("}}")
                        .and_then(|s| s.rsplit_once("{{endnote:"))
                    {
                        Item::Note(true, t.into(), n.into())
                    } else {
                        continue;
                    };
                    book.items.insert(j, item);
                }
                book.parts.push(part);
                start = i + 1;
            }
        }
        if args["sections"]
            .as_array()
            .is_some_and(|p| p.len() != book.parts.len())
            || args["tables"]
                .as_object()
                .is_some_and(|m| m.len() != tables.len())
        {
            return Err("UNUSED_BINDING".into());
        }
        Ok(book)
    }
}
// Only operate on the compiled, fixed header shell.
fn record(xml: &str, key: &str, id: usize) -> Result<Range<usize>> {
    let a = xml
        .find(&format!("<hh:{key} id=\"{id}\""))
        .ok_or("missing style")?;
    let end = format!("</hh:{key}>");
    Ok(a..a + xml[a..].find(&end).ok_or("style end")? + end.len())
}
fn set(s: &mut String, tag: &str, key: &str, value: &str) -> Result<()> {
    let i = s.find(tag).ok_or("tag")?;
    let key = format!(" {key}=\"");
    let a = i + s[i..].find(&key).ok_or("attribute")? + key.len();
    let b = a + s[a..].find('"').ok_or("value")?;
    s.replace_range(a..b, &escape(value));
    Ok(())
}
pub(super) fn header(h: &mut String, book: &Book, custom: bool) -> Result<()> {
    let count = book.parts.len().max(1);
    set(h, "<hh:head ", "secCnt", &count.to_string())?;
    for id in 0..=2 {
        let r = record(h, "paraPr", id)?;
        let mut p = h[r.clone()].to_owned();
        set(&mut p, "<hh:breakSetting", "widowOrphan", "1")?;
        if id != 0 {
            set(&mut p, "<hh:breakSetting", "keepWithNext", "1")?;
            set(&mut p, "<hh:breakSetting", "keepLines", "1")?;
        }
        if let Some(role) = book.roles.get(&id) {
            if let Some(a) = &role.align {
                set(&mut p, "<hh:align", "horizontal", a)?;
            }
            if let Some(line) = role.line {
                set(&mut p, "<hh:lineSpacing", "value", &line.to_string())?;
            }
        }
        h.replace_range(r, &p);
    }
    let mut names = String::new();
    for (id, name, eng, c) in [(1, "제목", "Title", 5), (2, "소제목", "Heading 1", 6)] {
        write!(
            names,
            r#"<hh:style id="{id}" type="PARA" name="{name}" engName="{eng}" paraPrIDRef="{id}" charPrIDRef="{c}" nextStyleIDRef="0" langIDRef="1042" lockForm="0"/>"#
        )?;
        if let Some(role) = book.roles.get(&id) {
            let range = record(h, "charPr", c)?;
            let mut ch = h[range.clone()].to_owned();
            if let Some(pt) = role.height {
                set(&mut ch, "<hh:charPr", "height", &pt.to_string())?;
            }
            if let Some(sp) = role.tracking {
                for k in ["hangul", "latin"] {
                    set(&mut ch, "<hh:spacing", k, &sp.to_string())?;
                }
            }
            if let Some(color) = &role.color {
                set(&mut ch, "<hh:charPr", "textColor", color)?;
            }
            if let Some(face) = &role.font {
                let fid = 2 + id;
                set(&mut ch, "<hh:fontRef", "hangul", &fid.to_string())?;
                let pos = h.find("</hh:fontface>").ok_or("font")?;
                let new = format!(
                    r#"<hh:font id="{fid}" face="{}" type="TTF" isEmbedded="0"/>"#,
                    escape(face)
                );
                h.insert_str(pos, &new);
                let n = h[..pos + new.len()].matches("<hh:font ").count();
                set(h, "<hh:fontface ", "fontCnt", &n.to_string())?;
            }
            h.replace_range(record(h, "charPr", c)?, &ch);
        }
    }
    h.insert_str(h.find("</hh:styles>").ok_or("styles")?, &names);
    set(h, "<hh:styles ", "itemCnt", "3")?;
    let base = &h[record(h, "paraPr", if custom { 8 } else { 0 })?];
    let mut extras = String::new();
    for id in (if custom { 9 } else { 8 })..20 {
        let mut p = if id >= 12 {
            h[record(h, "paraPr", 0)?].to_owned()
        } else {
            base.to_owned()
        };
        set(&mut p, "<hh:paraPr ", "id", &id.to_string())?;
        if (9..12).contains(&id) {
            set(
                &mut p,
                "<hh:align",
                "horizontal",
                ["LEFT", "CENTER", "RIGHT"][id - 9],
            )?;
        }
        if id == 12 {
            set(&mut p, "<hh:breakSetting", "keepWithNext", "1")?;
            set(&mut p, "<hh:breakSetting", "keepLines", "1")?;
        }
        if id >= 13 {
            set(&mut p, "<hh:heading", "type", "NUMBER")?;
            set(&mut p, "<hh:heading", "idRef", "2")?;
            set(&mut p, "<hh:heading", "level", &(id - 13).to_string())?;
            set(&mut p, "<hc:left", "value", &((id - 13) * 1400).to_string())?;
        }
        extras.push_str(&p);
    }
    h.insert_str(h.find("</hh:paraProperties>").ok_or("paras")?, &extras);
    set(h, "<hh:paraProperties ", "itemCnt", "20")?;
    let mut sequence = String::from(r#"<hh:numbering id="2" start="1">"#);
    for (i, fmt) in [
        "ROMAN_CAPITAL",
        "DIGIT",
        "HANGUL_SYLLABLE",
        "DIGIT",
        "HANGUL_SYLLABLE",
        "DIGIT",
        "HANGUL_SYLLABLE",
    ]
    .iter()
    .enumerate()
    {
        let n = i + 1;
        let label = match n {
            1..=3 => format!("^{n}."),
            4 | 5 => format!("^{n})"),
            _ => format!("(^{n})"),
        };
        write!(
            sequence,
            r#"<hh:paraHead start="1" level="{n}" align="LEFT" useInstWidth="1" autoIndent="1" widthAdjust="0" textOffsetType="PERCENT" textOffset="50" numFormat="{fmt}" charPrIDRef="4294967295" checkable="0">{label}</hh:paraHead>"#
        )?;
    }
    sequence.push_str("</hh:numbering>");
    h.insert_str(h.find("</hh:numberings>").ok_or("numberings")?, &sequence);
    set(h, "<hh:numberings ", "itemCnt", "2")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_section_retains_geometry_numbering_and_escaped_notes() -> Result<()> {
        for cols in 1..=6 {
            let doc = json!({"markdown":"# 연구\n본문\n{{section}}\n{{list:3}} 항목\n자료{{footnote:한<&>}}\n끝{{endnote:해설}}","images":[]});
            let options = json!({"sections":[{"hide_first":true},{"width_mm":420,"height_mm":297,"columns":cols,"start_page":1,"page_number":true,"header":"<부록>"}]});
            let mut file = tempfile::tempfile()?;
            workspace_document(
                &doc,
                &options,
                None,
                |_| Err("unexpected image".into()),
                &mut file,
            )?;
            let mut zip = ZipArchive::new(file)?;
            crate::audit::inspect(&mut zip)?;
            let mut xml = String::new();
            zip.by_name("Contents/section1.xml")?
                .read_to_string(&mut xml)?;
            let tree = roxmltree::Document::parse(&xml)?;
            for name in ["header", "pageNum", "footNote", "endNote"] {
                assert_eq!(
                    tree.descendants().filter(|n| n.has_tag_name(name)).count(),
                    1
                );
            }
            assert!(
                xml.contains("&lt;부록&gt;")
                    && xml.contains("한&lt;&amp;&gt;")
                    && xml.contains(&format!("colCount=\"{cols}\""))
            );
        }
        Ok(())
    }
    #[test]
    fn invalid_bindings_do_not_produce_an_archive() {
        for text in [
            "{{section}}",
            "a\n{{section}}",
            "{{table:x}}",
            "{{list:0}} bad",
            "{{field:}}",
        ] {
            let mut f = tempfile::tempfile().unwrap();
            let input = json!({"markdown":text,"images":[]});
            assert!(workspace_document(
                &input,
                &json!({}),
                None,
                |_| Err("unexpected image".into()),
                &mut f
            )
            .is_err());
            assert_eq!(f.metadata().unwrap().len(), 0)
        }
    }
}
