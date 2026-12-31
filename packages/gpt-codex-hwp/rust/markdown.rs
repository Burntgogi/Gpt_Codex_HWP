//! Parse the deliberately small, literal Markdown dialect at the writer boundary.
//! Inline assets and trusted parent frames share the same placement checks.
use super::media::Source;
#[path = "formula.rs"]
mod formula;
use super::{Block, Image, Layout, Plan, Result};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Paper {
    preset: Option<String>,
    width_mm: Option<f64>,
    height_mm: Option<f64>,
    columns: Option<u32>,
    margin_mm: Option<f64>,
    margins_mm: Option<[f64; 4]>,
    inherit_page: bool,
    align: Option<String>,
    char_width: Option<u32>,
    indent_pt: Option<f64>,
    before_pt: Option<f64>,
    after_pt: Option<f64>,
    cell_padding_pt: Option<[f64; 2]>,
    gap_mm: Option<f64>,
    font_pt: Option<f64>,
    line_spacing: Option<u32>,
    font_name: Option<String>,
    latin_font_name: Option<String>,
    letter_spacing: Option<i32>,
    typography: Option<String>,
}
fn mm(n: f64) -> u32 {
    (n * 7200.0 / 25.4).round() as u32
}
impl Paper {
    fn inherit(&mut self, profile: &crate::typography::Profile) -> Result<()> {
        if self.inherit_page {
            let page = profile.page.as_ref().ok_or("layout")?;
            self.width_mm = self.width_mm.or(Some(page.width_mm));
            self.height_mm = self.height_mm.or(Some(page.height_mm));
            self.columns = self.columns.or(page.columns);
            self.gap_mm = self.gap_mm.or(page.gap_mm);
            if self.margin_mm.is_none() {
                self.margins_mm = self.margins_mm.or(page.margins_mm);
            }
            self.inherit_page = false;
        }
        let f = &profile.layout;
        self.char_width = self.char_width.or(f.char_width);
        self.align = self.align.take().or_else(|| f.align.clone());
        self.indent_pt = self.indent_pt.or(f.indent_pt);
        self.before_pt = self.before_pt.or(f.before_pt);
        self.after_pt = self.after_pt.or(f.after_pt);
        self.cell_padding_pt = self.cell_padding_pt.or(f.cell_padding_pt);
        self.font_pt = self.font_pt.or(f.font_pt);
        self.line_spacing = self.line_spacing.or(f.line_spacing);
        self.letter_spacing = self.letter_spacing.or(f.letter_spacing);
        self.font_name = self.font_name.take().or_else(|| f.font_name.clone());
        self.latin_font_name = self
            .latin_font_name
            .take()
            .or_else(|| f.latin_font_name.clone());
        Ok(())
    }
    fn layout(self) -> Result<Layout> {
        let (pt, line, tracking) = match self.typography.as_deref() {
            None => (10., 160, 0),
            Some("auto") => match self.preset.as_deref() {
                Some("exam") => (11.5, 150, 0),
                Some("newspaper") => (10., 140, -2),
                _ => (10., 160, 0),
            },
            _ => return Err("layout".into()),
        };
        if [&self.font_name, &self.latin_font_name]
            .into_iter()
            .flatten()
            .any(|s| !crate::typography::valid_face(s))
            || self
                .letter_spacing
                .is_some_and(|v| !(-20..=30).contains(&v))
        {
            return Err("layout".into());
        }

        let (w, h, n) = match self.preset.as_deref().unwrap_or("a4") {
            "a4" => (210., 297., 1),
            "a5" => (148., 210., 1),
            "a3" => (297., 420., 1),
            "b4" => (257., 364., 1),
            "exam" => (257., 364., 2),
            "newspaper" => (297., 420., 3),
            _ => return Err("layout".into()),
        };
        for (value, min, max) in [
            (self.width_mm, 50., 1000.),
            (self.height_mm, 50., 1000.),
            (self.margin_mm, 3., 150.),
            (self.gap_mm, 1., 50.),
            (self.font_pt, 7., 32.),
        ] {
            if value.is_some_and(|v| !(min..=max).contains(&v)) {
                return Err("layout".into());
            }
        }
        let margins = self
            .margins_mm
            .unwrap_or([self.margin_mm.unwrap_or(15.); 4]);
        let padding = self.cell_padding_pt.unwrap_or([3., 2.]);
        let align = self.align.unwrap_or_else(|| "JUSTIFY".into());
        if self.inherit_page
            || (self.margin_mm.is_some() && self.margins_mm.is_some())
            || !matches!(align.as_str(), "LEFT" | "CENTER" | "RIGHT" | "JUSTIFY")
            || !margins.iter().all(|v| (3.0..=150.0).contains(v))
            || !padding.iter().all(|v| (0.0..=20.0).contains(v))
            || !(-72.0..=72.0).contains(&self.indent_pt.unwrap_or(0.))
            || ![self.before_pt, self.after_pt]
                .into_iter()
                .flatten()
                .all(|v| (0.0..=72.0).contains(&v))
            || !(50..=200).contains(&self.char_width.unwrap_or(100))
        {
            return Err("layout".into());
        }
        let layout = Layout {
            width: mm(self.width_mm.unwrap_or(w)),
            height: mm(self.height_mm.unwrap_or(h)),
            columns: self.columns.unwrap_or(n),
            margins: margins.map(mm),
            paragraph: super::Paragraph {
                align,
                indent: (self.indent_pt.unwrap_or(0.) * 100.).round() as i32,
                before: (self.before_pt.unwrap_or(0.) * 100.).round() as u32,
                after: (self.after_pt.unwrap_or(0.) * 100.).round() as u32,
            },
            ratio: self.char_width.unwrap_or(100),
            padding: padding.map(|n| (n * 100.).round() as u32),
            gap: mm(self.gap_mm.unwrap_or(6.)),
            font: (self.font_pt.unwrap_or(pt) * 100.).round() as u32,
            spacing: self.line_spacing.unwrap_or(line),
            tracking: self.letter_spacing.unwrap_or(tracking),
            faces: [self.font_name, self.latin_font_name],
        };
        layout.column()?;
        Ok(layout)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    id: String,
    width_mm: Option<f64>,
    jpeg: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Formula {
    script: String,
    width: u32,
    height: u32,
    baseline: u32,
}
// A 24 MiB JSON payload may contain millions of tiny entries. Enforce
// the reference bitmap capacity while decoding, before growing the Vec.
fn images<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    struct Images<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Images<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("at most 64 images")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while items.len() < u64::BITS as usize {
                let Some(item) = seq.next_element()? else {
                    return Ok(items);
                };
                items.push(item);
            }
            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                return Err(serde::de::Error::custom("too many images"));
            }
            Ok(items)
        }
    }
    d.deserialize_seq(Images(std::marker::PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    markdown: String,
    #[serde(default)]
    layout: Paper,
    #[serde(deserialize_with = "images")]
    images: Vec<Binding>,
    formulas: Option<Vec<Formula>>,
}

// ECMAScript trim includes the byte-order mark but excludes NEXT LINE.
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
}
fn row(s: &str) -> Option<&str> {
    // JavaScript's non-dotall row pattern permits outer whitespace but
    // does not consume line/paragraph separators inside the pipes.
    let inner = trim(s).strip_prefix('|')?.strip_suffix('|')?;
    (!inner.contains(['\u{2028}', '\u{2029}'])).then_some(inner)
}
fn fields(line: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    line.match_indices('|')
        .filter(move |(i, _)| *i == 0 || line.as_bytes()[i - 1] != b'\\')
        .map(|(i, _)| i)
        .chain(std::iter::once(line.len()))
        .map(move |end| {
            let s = trim(&line[start..end]);
            start = end + 1;
            s
        })
}
fn separator(s: &str) -> bool {
    let s = s.strip_prefix(':').unwrap_or(s);
    let s = s.strip_suffix(':').unwrap_or(s);
    s.len() >= 3 && s.bytes().all(|c| c == b'-')
}
fn cells(line: &str, cols: usize) -> Result<Vec<String>> {
    let mut result = Vec::with_capacity(cols);
    for s in fields(line) {
        if result.len() >= cols || s.len() > 32768 {
            return Err("table".into());
        }
        let cell = s.replace("\\|", "|");
        if cell.len() > 16384 {
            return Err("table".into());
        }
        result.push(cell);
    }
    if result.len() != cols {
        return Err("table".into());
    }
    Ok(result)
}
fn picture(s: &str) -> Result<Option<(&str, Option<f64>)>> {
    if let Some(body) = s
        .strip_prefix("{{image:")
        .and_then(|s| s.strip_suffix("}}"))
    {
        if let Some((id, size)) = body.split_once(':') {
            let size = size.strip_suffix("mm").ok_or("width")?;
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            if !size
                .split_once('.')
                .map_or_else(|| digits(size), |(a, b)| digits(a) && digits(b))
            {
                return Err("width".into());
            }
            return Ok(Some((id, Some(size.parse()?))));
        }
        return Ok(Some((body, None)));
    }
    if let Some((alt, target)) = s
        .strip_prefix("![")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.split_once("]("))
    {
        if !alt.contains(']') {
            return Ok(Some((target.strip_suffix(".png").unwrap_or(target), None)));
        }
    }
    if s.contains("![") || s.contains("{{image:") {
        return Err("picture".into());
    }
    Ok(None)
}

pub(super) fn parse(bytes: &[u8]) -> Result<Plan> {
    let request: Input = serde_json::from_slice(bytes)?;
    plan(request, false)
}

pub(super) fn parse_files(
    bytes: &[u8],
    template: Option<&crate::typography::Profile>,
) -> Result<Plan> {
    let mut request: Input = serde_json::from_slice(bytes)?;
    // Typed formulas are never accepted on the public workspace path.
    request.formulas = None;
    if let Some(profile) = template {
        request.layout.inherit(profile)?;
    }
    plan(request, true)
}

pub(super) fn standalone(
    input: &[u8],
    template: Option<&crate::typography::Profile>,
) -> Result<(Plan, Vec<Source>)> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Document {
        markdown: String,
        #[serde(default)]
        layout: Paper,
        #[serde(default, deserialize_with = "images")]
        images: Vec<Source>,
        equations: Option<String>,
    }
    let Document {
        markdown,
        mut layout,
        images,
        equations,
    } = serde_json::from_slice(input)?;
    if let Some(t) = template {
        layout.inherit(t)?;
    }
    let latex = match equations.as_deref() {
        Some("latex") => true,
        None | Some("literal") => false,
        _ => return Err("equations".into()),
    };
    let bindings = images
        .iter()
        .map(|s| {
            Ok(Binding {
                id: s.id.clone(),
                width_mm: s.width_mm,
                jpeg: s.jpeg()?,
            })
        })
        .collect::<Result<_>>()?;
    Ok((
        plan(
            Input {
                markdown,
                layout,
                images: bindings,
                formulas: None,
            },
            latex,
        )?,
        images,
    ))
}

fn plan(input: Input, latex: bool) -> Result<Plan> {
    let Input {
        markdown,
        layout,
        images,
        formulas,
    } = input;
    let layout = layout.layout()?;
    if formulas.as_ref().is_some_and(|v| v.len() > 256)
        || markdown.encode_utf16().count() > 5_000_000
        || markdown
            .chars()
            .any(|c| matches!(c,'\0'..='\x08'|'\x0b'|'\x0c'|'\x0e'..='\x1f'|'\u{fffe}'|'\u{ffff}'))
    {
        return Err("input".into());
    }
    let mut refs = HashMap::new();
    for (i, img) in images.iter().enumerate() {
        if img.id.len() > 32
            || !img.id.starts_with(|c: char| c.is_ascii_alphabetic())
            || !img
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || refs.insert(img.id.as_str(), i).is_some()
        {
            return Err("binding".into());
        }
    }
    let mut seen = 0u64;
    let mut math = formulas.map(Vec::into_iter);
    let (mut equations, mut units) = (0, 0);
    let mut blocks = Vec::new();
    // Treat CRLF as a single break even when looking ahead for a table.
    let normalized = if markdown.contains('\r') {
        markdown.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        markdown
    };
    let mut lines = normalized.split('\n').peekable();
    while let Some(raw) = lines.next() {
        let line = trim(raw);
        if line.is_empty() {
            continue;
        }
        if blocks.len() >= 200_000 {
            return Err("blocks".into());
        }
        let block = if line == "{{page}}" {
            Block::Page
        } else if line == "{{column}}" {
            Block::Column
        } else if let Some((id, width)) = picture(line)? {
            let image = *refs.get(id).ok_or("unknown image")?;
            seen |= 1u64 << image;
            let width = width.or(images[image].width_mm);
            if width.is_some_and(|w| !(1.0..=1000.0).contains(&w)) {
                return Err("width".into());
            }
            Block::Picture {
                image,
                width: width.map(mm),
            }
        } else if let Some((head, sep)) = row(line)
            .zip(lines.peek().and_then(|s| row(s)))
            .filter(|(_, sep)| fields(sep).all(separator))
        {
            let cols = fields(sep).count();
            if cols > 64 {
                return Err("table".into());
            }
            let mut rows = vec![cells(head, cols)?];
            lines.next();
            while let Some(line) = lines.peek().and_then(|s| row(s)) {
                if (rows.len() + 1) * cols > 100_000 {
                    return Err("table".into());
                }
                rows.push(cells(line, cols)?);
                lines.next();
            }
            Block::Table(rows)
        } else if let Some(title) = line.strip_prefix("# ") {
            Block::Title(title.into())
        } else if let Some(title) = line.strip_prefix("## ") {
            Block::Heading(title.into())
        } else if latex && line.starts_with("$$") {
            equations += 1;
            units += line.len();
            if equations > 256 || units > 64000 {
                return Err("equations".into());
            }
            formula::equation(line).map_err(|_| "equations")?
        } else if let Some(list) = math.as_mut().filter(|_| line.starts_with("$$")) {
            let Formula {
                script,
                width,
                height,
                baseline,
            } = list.next().ok_or("formula")?;
            // Preserve the converter's broader dialect, but use unambiguous
            // grouping for supported radicals and fractions on both paths.
            let script = if line.contains(r"\frac")
                || line.contains(r"\sqrt")
                || line.contains(['+', '-'])
            {
                match formula::equation(line) {
                    Ok(Block::Equation { script, .. }) => script,
                    _ => script,
                }
            } else {
                script
            };
            Block::Equation {
                script,
                width,
                height,
                baseline,
            }
        } else {
            Block::Text(raw.into())
        };
        blocks.push(block);
    }
    if blocks.is_empty() {
        return Err("empty markdown".into());
    }
    if seen.count_ones() as usize != images.len() || math.is_some_and(|mut it| it.next().is_some())
    {
        return Err("bindings".into());
    }
    let images = images
        .into_iter()
        .map(|b| Image {
            w: 0,
            h: 0,
            jpeg: b.jpeg,
        })
        .collect();
    Ok(Plan {
        book: Default::default(),
        layout,
        images,
        blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_separator_and_newline_preserves_escaped_cells() {
        for count in 1..=64 {
            let values: Vec<_> = (0..count).map(|i| format!("표😀{i}\\|A")).collect();
            let row = format!("| {} |", values.join(" | "));
            for nl in ["\n", "\r", "\r\n"] {
                for rule in ["---", ":---:", "---:", ":-----"] {
                    let sep = format!("|{}|", vec![rule; count].join("|"));
                    let input = json!({"markdown":([row.as_str(),sep.as_str(),row.as_str()].join(nl)),"images":[]});
                    let p = parse(&serde_json::to_vec(&input).unwrap()).unwrap();
                    let [Block::Table(rows)] = p.blocks.as_slice() else {
                        panic!("table")
                    };
                    assert_eq!(rows.len(), 2);
                    assert_eq!(rows[0], rows[1]);
                    assert_eq!(rows[0].len(), count);
                    for (i, v) in rows[0].iter().enumerate() {
                        assert_eq!(v, &format!("표😀{i}|A"))
                    }
                }
            }
        }
    }
    #[test]
    fn bindings_allow_repeated_references_but_never_missing_or_duplicate_ids() {
        for n in 1..=64 {
            let mut imgs: Vec<_> = (0..n)
                .map(|i| json!({"id":format!("a{i}"),"jpeg":false}))
                .collect();
            let mut lines: Vec<_> = (0..n).rev().map(|i| format!("![설명](a{i}.png)")).collect();
            lines.push("{{image:a0:12.5mm}}".into());
            let decode = |lines: &[String], images: &[serde_json::Value]| {
                parse(
                    &serde_json::to_vec(&json!({"markdown":lines.join("\n"),"images":images}))
                        .unwrap(),
                )
            };
            let p = decode(&lines, &imgs).unwrap();
            assert_eq!(p.images.len(), n);
            assert_eq!(p.blocks.len(), n + 1);
            assert!(matches!(
                p.blocks.last(),
                Some(Block::Picture {
                    image: 0,
                    width: Some(3543)
                })
            ));
            assert!(decode(&lines[..n - 1], &imgs).is_err());
            assert!(decode(&lines, &imgs[..n - 1]).is_err());
            imgs.push(imgs[0].clone());
            assert!(decode(&lines, &imgs).is_err());
        }
    }
    #[test]
    fn all_block_variants_obey_the_limit_even_for_breaks() {
        for token in ["x\n", "{{page}}\n", "{{column}}\n"] {
            let mut input = json!({"markdown":token.repeat(200000),"images":[]});
            assert_eq!(
                parse(&serde_json::to_vec(&input).unwrap())
                    .unwrap()
                    .blocks
                    .len(),
                200000
            );
            input["markdown"] = json!(token.repeat(200001));
            assert!(parse(&serde_json::to_vec(&input).unwrap()).is_err());
        }
    }
    #[test]
    fn image_limit_precedes_trailing_json_and_accepts_the_high_bit() {
        let mut doc = json!({"markdown":"", "images":[]});
        for n in 0..64 {
            doc["images"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id":format!("i{n}"),"png_base64":"AA=="}));
        }
        doc["markdown"] = json!((0..64)
            .rev()
            .map(|n| format!("{{{{image:i{n}}}}}"))
            .collect::<Vec<_>>()
            .join("\n"));
        let (plan, sources) = standalone(&serde_json::to_vec(&doc).unwrap(), None).unwrap();
        assert_eq!((plan.images.len(), sources.len()), (64, 64));
        for n in [65, 66, 1024] {
            let input = format!(r#"{{"images":[{}BROKEN"#, r#"{"id":"x"},"#.repeat(n));
            assert!(standalone(input.as_bytes(), None)
                .err()
                .unwrap()
                .to_string()
                .contains("too many images"));
        }
    }

    #[test]
    fn standalone_rejects_invalid_inputs_before_output() {
        for bad in [
            json!({"markdown":"a","images":[{"id":"q","image_path":"foo"}]}),
            json!({"markdown":"a","formulas":[]}),
            json!({"markdown":"a","layout":{"width_mm":49.99}}),
            json!({"markdown":"{{image:x}}"}),
            json!({"markdown":"a\n{{column}}"}),
            json!({"markdown":"|a|b|\n|---|---|\n|c|"}),
            json!({"markdown":"a\u{1}b"}),
            json!({"markdown":"{{page}}\nend"}),
        ] {
            let mut out = Vec::new();
            assert!(super::super::standalone(
                serde_json::to_vec(&bad).unwrap().as_slice(),
                &mut out,
                None
            )
            .is_err());
            assert!(out.is_empty());
        }
    }

    fn parsed(markdown: &str) -> Result<Plan> {
        parse(&serde_json::to_vec(
            &json!({"markdown":markdown,"images":[]}),
        )?)
    }

    #[test]
    fn legacy_row_boundaries_and_trimming() {
        for outer in ["", " ", "\u{feff}", "\u{2028}", "\u{2029}"] {
            let line = format!("{outer}| 문서 |{outer}");
            assert_eq!(row(&line), Some(" 문서 "));
        }
        assert_eq!(trim("\u{85}내용\u{85}"), "\u{85}내용\u{85}");
        for c in ['\u{2028}', '\u{2029}'] {
            assert!(row(&format!("|a{c}b|")).is_none());
        }
        for n in 0..=5 {
            for side in ["", ":"] {
                let line = format!("|가|\n|{side}{}{side}|\n|나|", "-".repeat(n));
                assert_eq!(
                    matches!(parsed(&line).unwrap().blocks[0], Block::Table(_)),
                    n >= 3
                );
            }
        }
        for c in ['\u{fffe}', '\u{ffff}'] {
            assert!(parsed(&format!("문서{c}")).is_err())
        }
        assert!(parsed("내용\u{fffd}").is_ok());
    }
    #[test]
    fn table_limits_apply_after_unescaping_and_count_the_header() {
        for n in [16383, 16384, 16385] {
            for cell in [
                "a".repeat(n),
                "\\|".repeat(n),
                format!("{}{}", "한".repeat(n / 3), "x".repeat(n % 3)),
            ] {
                assert_eq!(
                    parsed(&format!("|필드|\n|---|\n|{cell}|")).is_ok(),
                    n <= 16384
                );
            }
        }
        for rows in [9999, 10000, 10001] {
            let text = format!(
                "|{}\n|{}\n{}",
                "a|".repeat(10),
                "---|".repeat(10),
                "|x|x|x|x|x|x|x|x|x|x|\n".repeat(rows - 1)
            );
            assert_eq!(parsed(&text).is_ok(), rows <= 10000);
        }
        // In table bodies the old dialect treats picture markers as literal text.
        let plan = parsed("|제목|\n|---|\n| {{image:x}} |").unwrap();
        let Block::Table(rows) = &plan.blocks[0] else {
            panic!("table")
        };
        assert_eq!(rows[1][0], "{{image:x}}");
        assert!(parsed("| {{image:x}} |\n|---|\n|값|").is_err());
    }
    #[test]
    fn image_and_font_limits_before_rounding() {
        for width in ["0.999", "1", "1.001", "999.999", "1000", "1000.001"] {
            let marker = format!("{{{{image:a:{width}mm}}}}");
            let data = json!({"markdown":marker,"images":[{"id":"a","jpeg":false}]});
            assert_eq!(
                parse(&serde_json::to_vec(&data).unwrap()).is_ok(),
                (1.0..=1000.0).contains(&width.parse::<f64>().unwrap())
            );
        }
        assert!(picture("![a]b](a)").is_err());
        assert_eq!(picture("![가](a)").unwrap(), Some(("a", None)));
        for font in [6.999, 7., 7.001, 31.999, 32., 32.001] {
            let data = json!({"markdown":"문서","images":[],"layout":{"font_pt":font}});
            assert_eq!(
                parse(&serde_json::to_vec(&data).unwrap()).is_ok(),
                (7.0..=32.0).contains(&font)
            );
        }
    }
}
