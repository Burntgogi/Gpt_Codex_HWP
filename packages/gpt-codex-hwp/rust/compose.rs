//! Author bounded sections. Only the trusted, locally built style shell
//! supplies XML. The worker parses literal Markdown and normalized image frames.
#[path = "edition.rs"]
mod edition;
#[path = "markdown.rs"]
mod markdown;
pub(crate) use edition::extend_schema;
#[path = "media.rs"]
mod media;
use super::geometry::fit;
use super::{Result, MIB};
use quick_xml::escape::escape;

use std::{
    fmt::Write as _,
    io::{BufWriter, Cursor, Read, Seek, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

// Decode an image for an existing PNG slot without changing its geometry.
pub(crate) fn replacement_png(args: &str, width: u32, height: u32) -> Result<Vec<u8>> {
    let source: media::Source = serde_json::from_str(args)?;
    if source.jpeg()? || source.width_mm.is_some() {
        return Err("image format".into());
    }
    let mut image = Image {
        w: 0,
        h: 0,
        jpeg: false,
    };
    let mut output = Vec::new();
    source.encode(&mut output, &mut image, 25 * MIB, &mut 40_000_000)?;
    if (image.w, image.h) != (width, height) {
        return Err("dimensions".into());
    }
    Ok(output)
}

#[derive(Clone)]
struct Paragraph {
    align: String,
    indent: i32,
    before: u32,
    after: u32,
}
impl Paragraph {
    fn customized(&self) -> bool {
        self.align != "JUSTIFY" || self.indent != 0 || self.before != 0 || self.after != 0
    }
}
#[derive(Clone)]
struct Layout {
    width: u32,
    height: u32,
    margins: [u32; 4],
    paragraph: Paragraph,
    ratio: u32,
    padding: [u32; 2],
    gap: u32,
    columns: u32,
    font: u32,
    spacing: u32,
    tracking: i32,
    faces: [Option<String>; 2],
}
enum Block {
    Text(String),
    Title(String),
    Heading(String),
    Equation {
        script: String,
        width: u32,
        height: u32,
        baseline: u32,
    },
    Table(Vec<Vec<String>>),
    Picture {
        image: usize,
        width: Option<u32>,
    },
    Page,
    Column,
}
struct Image {
    jpeg: bool,
    w: u32,
    h: u32,
}
struct Plan {
    book: edition::Book,
    layout: Layout,
    blocks: Vec<Block>,
    images: Vec<Image>,
}

fn frame_len(input: &mut impl Read, cap: usize) -> Result<usize> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let len = u32::from_le_bytes(size) as usize;
    if len == 0 || len > cap {
        return Err("frame size".into());
    }
    Ok(len)
}

fn frame(input: &mut impl Read, cap: usize) -> Result<Vec<u8>> {
    let len = frame_len(input, cap)?;
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}
// Stream parent-normalized PNG directly into the ZIP. For a raw BMP the
// Rust decoder owns normalization and enforces the pixel and output budgets.
fn copy_png_or_bitmap(
    pixels: &mut u32,
    input: &mut impl Read,
    output: &mut impl Write,
    image: &mut Image,
    budget: usize,
) -> Result<usize> {
    let len = frame_len(input, 25 * MIB)?;
    let mut header = [0u8; 24];
    if len < header.len() {
        return Err("short PNG".into());
    }
    input.read_exact(&mut header)?;
    if header.starts_with(b"BM") {
        let mut bytes = vec![0; len];
        bytes[..24].copy_from_slice(&header);
        input.read_exact(&mut bytes[24..])?;
        return media::bitmap(bytes, output, image, budget, pixels);
    }
    let w = u32::from_be_bytes(header[16..20].try_into()?);
    let h = u32::from_be_bytes(header[20..24].try_into()?);
    if len > budget
        || !header.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR")
        || w == 0
        || h == 0
        || w > 10000
        || h > 10000
        || w * h > 40_000_000
        || ((image.w, image.h) != (0, 0) && (image.w, image.h) != (w, h))
    {
        return Err("image header".into());
    }
    *image = Image { w, h, jpeg: false };
    output.write_all(&header)?;
    let rest = (len - header.len()) as u64;
    if std::io::copy(&mut input.take(rest), output)? != rest {
        return Err("short image".into());
    }
    Ok(len)
}

// Only the baseline JPEG frames emitted by the trusted parent are accepted.
// Inspect marker lengths and SOF dimensions before streaming the scan bytes.
fn copy_photo(
    input: &mut impl Read,
    output: &mut impl Write,
    image: &mut Image,
    budget: usize,
) -> Result<usize> {
    let len = frame_len(input, budget.min(25 * MIB))?;
    let mut frame = input.take(len as u64);
    let mut two = [0; 2];
    frame.read_exact(&mut two)?;
    if two != [0xff, 0xd8] {
        return Err("jpeg".into());
    }
    output.write_all(&two)?;
    let mut dimensions = None;
    let mut segment = Vec::new();
    for _ in 0..64 {
        let mut header = [0; 4];
        frame.read_exact(&mut header)?;
        let n = u16::from_be_bytes([header[2], header[3]]) as usize;
        if header[0] != 0xff || n < 2 {
            return Err("jpeg marker".into());
        }
        segment.resize(n - 2, 0);
        frame.read_exact(&mut segment)?;
        output.write_all(&header)?;
        output.write_all(&segment)?;
        match header[1] {
            0xdb | 0xc4 | 0xdd => {}
            0xe0 if segment.starts_with(b"JFIF\0") => {}
            0xc0 if dimensions.is_none() && segment.len() >= 6 && segment[0] == 8 => {
                let h = u16::from_be_bytes([segment[1], segment[2]]) as u32;
                let w = u16::from_be_bytes([segment[3], segment[4]]) as u32;
                if w == 0 || h == 0 || w > 10000 || h > 10000 || w * h > 40_000_000 {
                    return Err("jpeg size".into());
                }
                dimensions = Some((w, h));
            }
            0xda if frame.limit() > 2 => {
                (image.w, image.h) = dimensions.ok_or("missing jpeg dimensions")?;
                let remaining = frame.limit() - 2;
                if std::io::copy(&mut frame.by_ref().take(remaining), output)? != remaining {
                    return Err("short scan".into());
                }
                frame.read_exact(&mut two)?;
                if two != [0xff, 0xd9] {
                    return Err("jpeg end".into());
                }
                output.write_all(&two)?;
                return Ok(len);
            }
            _ => return Err("unexpected jpeg segment".into()),
        }
    }
    Err("jpeg header".into())
}

impl Layout {
    fn object_paragraph(&self) -> usize {
        if self.paragraph.customized() {
            8
        } else {
            0
        }
    }
    fn line_percent(&self, paragraph: usize) -> u32 {
        self.spacing + [0, 20, 10][paragraph]
    }
    fn advance(&self, size: u32) -> u32 {
        // Do not rely on negative tracking to make a cell fit.
        (size * (self.ratio.max(100) + self.tracking.max(0) as u32)).div_ceil(100)
    }

    fn column(&self) -> Result<u32> {
        let Self {
            width: w,
            height: h,
            margins: [left, right, top, bottom],
            gap: g,
            columns: n,
            font: f,
            ..
        } = *self;
        if !(1..=6).contains(&n)
            || !(14000..=284000).contains(&w)
            || !(14000..=284000).contains(&h)
            || self.margins.iter().any(|m| !(850..=43000).contains(m))
            || g > 14200
            || !(700..=3200).contains(&f)
            || !(110..=200).contains(&self.spacing)
            || h <= top + bottom + (3 * f).max(5000)
            || w <= left + right + (n - 1) * g + n * 5000
        {
            return Err("layout".into());
        }
        let width = (w - left - right - (n - 1) * g) / n;
        if self.paragraph.indent.unsigned_abs() + self.advance(f) > width {
            return Err("layout".into());
        }
        Ok(width)
    }
    fn body_height(&self) -> u32 {
        self.height - self.margins[2] - self.margins[3]
    }
    fn settings(&self, xml: &str) -> Result<String> {
        let section = xml
            .split_once("<hp:secPr ")
            .ok_or("settings")?
            .1
            .split_once("</hp:secPr>")
            .ok_or("settings")?
            .0;
        let (a, rest) = section.split_once("<hp:pagePr ").ok_or("paper")?;
        let (_, b) = rest.split_once("</hp:pagePr>").ok_or("paper")?;
        let (w, h) = (self.width, self.height);
        let orientation = if w > h { "NARROWLY" } else { "WIDELY" };
        let (w, h) = (w.min(h), w.max(h));
        let [left, right, top, bottom] = self.margins;
        let (n, g) = (self.columns, self.gap);
        let a = a.replace(r#"spaceColumns="1134""#, &format!(r#"spaceColumns="{g}""#));
        Ok(format!(
            r#"<hp:secPr {a}<hp:pagePr landscape="{orientation}" width="{w}" height="{h}" gutterType="LEFT_ONLY"><hp:margin header="0" footer="0" gutter="0" left="{left}" right="{right}" top="{top}" bottom="{bottom}"/></hp:pagePr>{b}</hp:secPr><hp:ctrl><hp:colPr id="" type="NEWSPAPER" layout="LEFT" colCount="{n}" sameSz="1" sameGap="{g}"/></hp:ctrl>"#
        ))
    }
}

fn row_height(row: &[String], available: u32, font: u32, advance_width: u32) -> u32 {
    let mut max_lines = 1;
    for cell in row {
        let (mut used, mut lines) = (0, 1);
        for c in cell.chars() {
            let advance = if c.is_ascii_alphanumeric() {
                advance_width * 2 / 3
            } else {
                advance_width
            };
            if used + advance > available || c == '\n' {
                lines += 1;
                used = 0;
            }
            if c != '\n' {
                used += advance
            }
        }
        max_lines = max_lines.max(lines);
    }
    max_lines * font * 16 / 10 + 560
}

// A narrow column and a long cell can overflow u32 before division.
fn adjusted_height(base: u32, spacing: u32) -> u32 {
    (u64::from(base.saturating_sub(560)) * u64::from(spacing.max(160)) / 160 + 560)
        .try_into()
        .unwrap_or(u32::MAX)
}

fn table(
    xml: &mut impl Write,
    rows: &[Vec<String>],
    width: u32,
    layout: &Layout,
    serial: &mut usize,
    used: &mut u32,
    capacity: u32,
) -> Result<()> {
    let cols = rows.first().ok_or("table")?.len();
    if cols == 0 || cols > 64 || rows.len() * cols > 100000 {
        return Err("table".into());
    }
    let cw = width / cols as u32;
    let [px, py] = layout.padding;
    let neutral = layout.object_paragraph();
    if cw < layout.advance(layout.font) + 2 * px {
        return Err("narrow cells".into());
    }
    let mut heights = Vec::new();
    for row in rows {
        if row.len() != cols || row.iter().any(|s| s.len() > 16384) {
            return Err("cells".into());
        }
        let h = adjusted_height(
            row_height(row, cw - 2 * px, layout.font, layout.advance(layout.font)),
            layout.spacing,
        );
        let h = h.saturating_sub(400).saturating_add(2 * py);
        if h > capacity {
            return Err("row too tall".into());
        }

        heights.push(h);
    }
    let mut start = 1;
    // Keep a header with at least one body row. When there is too little
    // space, let the inline object flow to the next column as a unit.
    if capacity.saturating_sub(*used) < heights[0] + heights.get(1).copied().unwrap_or(0) {
        *used = 0
    }
    loop {
        let mut end = start;
        let mut total = heights[0];
        while end < rows.len() && total + heights[end] <= capacity - *used {
            total += heights[end];
            end += 1;
        }
        if end == start && start < rows.len() {
            return Err("row and header too tall".into());
        }
        if start > 1 {
            let (page, col) = if layout.columns == 1 { (1, 0) } else { (0, 1) };
            write!(
                xml,
                r#"</hp:run></hp:p><hp:p paraPrIDRef="{neutral}" styleIDRef="0" pageBreak="{page}" columnBreak="{col}"><hp:run charPrIDRef="0">"#
            )?;
        }
        *serial += 1;
        let id = *serial;
        let count = 1 + end - start;
        write!(
            xml,
            r#"<hp:tbl id="{id}" zOrder="0" numberingType="TABLE" pageBreak="CELL" repeatHeader="1" rowCnt="{count}" colCnt="{cols}" cellSpacing="0" borderFillIDRef="2" noShading="0"><hp:sz width="{width}" widthRelTo="ABSOLUTE" height="{total}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="{px}" right="{px}" top="{py}" bottom="{py}"/>"#
        )?;
        for (r, index) in std::iter::once(0).chain(start..end).enumerate() {
            let (row, h) = (&rows[index], heights[index]);
            xml.write_all(b"<hp:tr>")?;
            for (c, value) in row.iter().enumerate() {
                let header = u8::from(r == 0);
                let w = if c + 1 == cols {
                    width - c as u32 * cw
                } else {
                    cw
                };
                let value = escape(value.as_str());
                write!(
                    xml,
                    r#"<hp:tc name="" header="{header}" hasMargin="0" protect="0" editable="1" dirty="0" borderFillIDRef="2"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p paraPrIDRef="{neutral}" styleIDRef="0"><hp:run charPrIDRef="{header}"><hp:t>{value}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="{w}" height="{h}"/><hp:cellMargin left="{px}" right="{px}" top="{py}" bottom="{py}"/></hp:tc>"#
                )?;
            }
            xml.write_all(b"</hp:tr>")?;
        }
        xml.write_all(b"</hp:tbl>")?;
        if end == rows.len() {
            *used += total;
            break;
        }
        *used = 0;
        start = end;
    }
    Ok(())
}

pub(crate) fn inline_picture(
    img_width: u32,
    img_height: u32,
    width: u32,
    height: u32,
    id: usize,
    asset: &str,
) -> Result<String> {
    if width == 0
        || height == 0
        || id > 1_000_000_000
        || asset.is_empty()
        || !asset
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return Err("image".into());
    }
    let mut xml = Vec::new();
    picture(
        &mut xml,
        &Image {
            jpeg: false,
            w: img_width,
            h: img_height,
        },
        1,
        id,
        width,
        height,
    )?;
    Ok(String::from_utf8(xml)?
        .replace(
            r#"binaryItemIDRef="image1""#,
            &format!(r#"binaryItemIDRef="{asset}""#),
        )
        .trim_end_matches("<hp:t/>")
        .to_string())
}

pub(crate) fn workspace_document(
    doc: &serde_json::Value,
    options: &serde_json::Value,
    template: Option<&crate::typography::Profile>,
    mut load: impl FnMut(usize) -> Result<Vec<u8>>,
    out: &mut std::fs::File,
) -> Result<()> {
    let input = serde_json::to_vec(doc)?;
    if input.len() > 24 * MIB {
        return Err("REQUEST_LIMIT".into());
    }
    let mut plan = markdown::parse_files(&input, template)?;
    plan.book = edition::Book::new(&plan, options, template)?;
    let large = options["large_images"].as_bool().unwrap_or(false);
    build(plan, Media::<std::io::Empty>::Local(&mut load), out, large)?;
    Ok(())
}

pub(crate) fn normalize_png(bytes: &[u8]) -> Result<Vec<u8>> {
    media::normalize_png(bytes)
}

fn picture(
    xml: &mut impl Write,
    img: &Image,
    index: usize,
    occurrence: usize,
    available: u32,
    height: u32,
) -> Result<()> {
    if img.w == 0 || img.h == 0 || img.w > 100000 || img.h > 100000 {
        return Err("pixels".into());
    }
    let (x, y) = (img.w * 75, img.h * 75);
    let (w, h) = fit(img.w, img.h, available, height);
    let id = 100000000 + occurrence * 2;
    let identity = r#"e1="1" e2="0" e3="0" e4="0" e5="1" e6="0""#;
    write!(
        xml,
        r#"<hp:pic id="{id}" instid="{}" zOrder="{occurrence}" numberingType="PICTURE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" reverse="0"><hp:offset x="0" y="0"/><hp:orgSz width="{x}" height="{y}"/><hp:curSz width="{w}" height="{h}"/><hp:flip horizontal="0" vertical="0"/><hp:rotationInfo angle="0" centerX="{}" centerY="{}" rotateimage="1"/><hp:renderingInfo><hc:transMatrix {identity}/><hc:scaMatrix e1="{}" e2="0" e3="0" e4="0" e5="{}" e6="0"/><hc:rotMatrix {identity}/></hp:renderingInfo><hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="{x}" y="0"/><hc:pt2 x="{x}" y="{y}"/><hc:pt3 x="0" y="{y}"/></hp:imgRect><hp:imgClip left="0" right="{x}" top="0" bottom="{y}"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:imgDim dimwidth="{x}" dimheight="{y}"/><hc:img binaryItemIDRef="image{index}" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/><hp:effects/><hp:sz width="{w}" widthRelTo="ABSOLUTE" height="{h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:shapeComment>그림 {index}</hp:shapeComment></hp:pic><hp:t/>"#,
        id + 1,
        w / 2,
        h / 2,
        w as f64 / x as f64,
        h as f64 / y as f64
    )?;
    Ok(())
}

// The limit applies to the entire uncompressed section, including tables.
struct Section<W> {
    target: W,
    remaining: usize,
}
impl<W: Write> Write for Section<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.remaining {
            return Err(std::io::Error::other("section budget"));
        }
        let n = self.target.write(buf)?;
        self.remaining -= n;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.target.flush()
    }
}

fn section(plan: &Plan, template: &str, writer: &mut impl Write, part: usize) -> Result<()> {
    let spec = plan.book.parts.get(part);
    let layout = spec.map_or(&plan.layout, |s| &s.layout);
    let range = spec.map_or(0..plan.blocks.len(), |s| s.range.clone());
    let mut notes = [0u32; 2];
    let width = layout.column()?;
    let target = Section {
        target: writer,
        remaining: 96 * MIB,
    };
    let mut xml = std::io::BufWriter::with_capacity(64 * 1024, target);
    xml.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">"#,
    )?;
    let mut table_id = 1000 + part * 500_000;
    let mut used = 0;
    let capacity = layout
        .body_height()
        .checked_sub(2 * layout.font + spec.map_or(0, edition::Part::reserved))
        .filter(|h| *h >= layout.font)
        .ok_or("layout")?;
    let mut first = true;
    let mut pending = None;
    for i in range {
        let block = &plan.blocks[i];
        if matches!(block, Block::Page | Block::Column) {
            if first || pending.is_some() || matches!(block, Block::Column) && layout.columns == 1 {
                return Err("break".into());
            }
            pending = Some(matches!(block, Block::Page));
            continue;
        }
        let (page, col) = match pending.take() {
            Some(true) => (1, 0),
            Some(false) => (0, 1),
            None => (0, 0),
        };
        if page != 0 || col != 0 {
            used = 0
        }
        let (mut para, mut ch) = match block {
            Block::Title(_) => (1, 5),
            Block::Heading(_) => (2, 6),
            Block::Text(_) => (0, 0),
            _ => (layout.object_paragraph(), 0),
        };
        let mut style = 0;
        if let Block::Picture { image, .. } = block {
            para = match plan
                .book
                .pictures
                .get(image)
                .and_then(|p| p["align"].as_str())
            {
                Some("RIGHT") => 11,
                Some("CENTER") => 10,
                Some("LEFT") => 9,
                _ => para,
            };
        }
        if let Some(custom) = plan.book.items.get(&i) {
            (para, ch) = custom.style(para, ch);
        }
        if matches!(block, Block::Title(_) | Block::Heading(_)) {
            style = para
        }
        write!(
            xml,
            r#"<hp:p paraPrIDRef="{para}" styleIDRef="{style}" pageBreak="{page}" columnBreak="{col}"><hp:run charPrIDRef="{ch}">"#
        )?;
        if first {
            let mut settings = layout.settings(template)?;
            if let Some(spec) = spec {
                spec.configure(&mut settings, part)?;
            }
            xml.write_all(settings.as_bytes())?;
            xml.write_all(br#"</hp:run><hp:run charPrIDRef=""#)?;
            write!(xml, "{ch}\">")?;
            first = false;
        }
        if let Some(item) = plan.book.items.get(&i) {
            item.write(&mut xml, width, i, &mut notes)?;
            used = ((u64::from(used) + item.height(layout, width)) % u64::from(capacity)) as u32;
        } else {
            match block {
                Block::Title(s) | Block::Heading(s) | Block::Text(s) => {
                    let size = match block {
                        Block::Title(_) => 18,
                        Block::Heading(_) => 14,
                        _ => 10,
                    } * layout.font
                        / 10;
                    let available = if para == 0 {
                        width - layout.paragraph.indent.unsigned_abs()
                    } else {
                        width
                    };
                    let chars = (available / layout.advance(size)).max(1);
                    let lines = (s.chars().count() as u64).max(1).div_ceil(u64::from(chars));
                    let extra = if para == 0 {
                        layout.paragraph.before + layout.paragraph.after
                    } else {
                        0
                    };
                    let height = lines * u64::from(size) * u64::from(layout.line_percent(para))
                        / 100
                        + u64::from(extra);
                    used = ((u64::from(used) + height) % u64::from(capacity)) as u32;
                    // Bound XML events without splitting a UTF-8 scalar or an entity.
                    let mut rest = s.as_str();
                    loop {
                        let cut = rest.floor_char_boundary(rest.len().min(MIB));
                        write!(xml, "<hp:t>{}</hp:t>", escape(&rest[..cut]))?;
                        rest = &rest[cut..];
                        if rest.is_empty() {
                            break;
                        }
                    }
                }
                Block::Equation {
                    script,
                    width: w,
                    height: h,
                    baseline,
                } => {
                    if script.is_empty()
                        || script.len() > 2048
                        || *baseline > 100
                        || *w == 0
                        || *h == 0
                        || *w > 284000
                        || *h > 284000
                    {
                        return Err("equation".into());
                    }
                    let unit = layout
                        .font
                        .min((width - 112) * 1200 / w)
                        .min(capacity * 1200 / h);
                    if unit < 700 {
                        return Err("equation fit".into());
                    }
                    let x = (w * unit / 1200).max(1);
                    let y = (h * unit / 1200).max(1);
                    let id = 2_000_000_001 + i;
                    let formula = escape(script.as_str());
                    write!(
                        xml,
                        r##"<hp:equation id="{id}" zOrder="{i}" numberingType="EQUATION" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" version="Equation Version 60" baseLine="{baseline}" textColor="#000000" baseUnit="{unit}" lineMode="CHAR" font="HYhwpEQ"><hp:sz width="{x}" widthRelTo="ABSOLUTE" height="{y}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="56" right="56" top="0" bottom="0"/><hp:script>{formula}</hp:script></hp:equation>"##
                    )?;
                    used = if used + y > capacity { y } else { used + y };
                }
                Block::Picture {
                    image: n,
                    width: target,
                } => {
                    let img = plan.images.get(*n).ok_or("image")?;
                    let picture_opts = plan.book.pictures.get(n);
                    let mut buf = Vec::new();
                    picture(
                        &mut buf,
                        img,
                        *n + 1,
                        i + 1,
                        target.unwrap_or(width).clamp(1, width),
                        capacity,
                    )?;
                    let picture = String::from_utf8(buf)?;
                    if let Some(opts) = picture_opts {
                        xml.write_all(edition::picture(picture, opts, width, i)?.as_bytes())?;
                    } else {
                        xml.write_all(picture.as_bytes())?;
                    }
                    let (_, h) = fit(
                        img.w,
                        img.h,
                        target.unwrap_or(width).clamp(1, width),
                        capacity,
                    );
                    used = if used + h > capacity { h } else { used + h };
                }
                Block::Table(rows) => table(
                    &mut xml,
                    rows,
                    width,
                    layout,
                    &mut table_id,
                    &mut used,
                    capacity,
                )?,
                _ => unreachable!(),
            }
        }
        xml.write_all(b"</hp:run></hp:p>\n")?;
    }
    if first || pending.is_some() {
        return Err("empty or trailing break".into());
    }
    xml.write_all(b"</hs:sec>")?;
    xml.flush()?;
    Ok(())
}

enum Media<'a, R> {
    Local(&'a mut dyn FnMut(usize) -> Result<Vec<u8>>),
    Frames(R),
    Inline(std::vec::IntoIter<media::Source>),
}

fn build<W: Write + Seek>(
    mut plan: Plan,
    mut input: Media<'_, impl Read>,
    target: W,
    streamed: bool,
) -> Result<(W, [u8; 8])> {
    let mut info = [0u8; 8];
    info[..4].copy_from_slice(&(plan.blocks.len() as u32).to_le_bytes());
    info[4..].copy_from_slice(&plan.layout.columns.to_le_bytes());

    let template = include_str!("styles/section0.xml");
    let mut manifest = include_str!("styles/manifest.xml").to_owned();
    let mut header = include_str!("styles/header.xml").to_owned();
    // Known project style shell. Fail if its ID contract changes.
    for (tag, id) in [
        ("paraPr", 0),
        ("paraPr", 1),
        ("paraPr", 2),
        ("borderFill", 2),
    ] {
        if header.matches(&format!(r#"<hh:{tag} id="{id}""#)).count() != 1 {
            return Err("style reference".into());
        }
    }
    for (id, base) in [(0, 1000), (1, 1000), (5, 1800), (6, 1400)] {
        let old = format!(r#"<hh:charPr id="{id}" height="{base}""#);
        let new = format!(
            r#"<hh:charPr id="{id}" height="{}""#,
            base * plan.layout.font / 1000
        );
        if header.matches(&old).count() != 1 {
            return Err("style".into());
        }
        header = header.replacen(&old, &new, 1);
    }
    // Limit edits to the intended record. A new value can equal another
    // record's old value (for example 180% on the body).
    for (id, base) in [160, 180, 170].into_iter().enumerate() {
        let tag = format!(r#"<hh:paraPr id="{id}""#);
        let start = header.find(&tag).ok_or("paragraph")?;
        let part = header[start..]
            .split_once("</hh:paraPr>")
            .ok_or("paragraph")?
            .0;
        let old = format!(r#"<hh:lineSpacing type="PERCENT" value="{base}"/>"#);
        let pos = start + part.find(&old).ok_or("line spacing")?;
        header.replace_range(
            pos..pos + old.len(),
            &format!(
                r#"<hh:lineSpacing type="PERCENT" value="{}"/>"#,
                plan.layout.line_percent(id)
            ),
        );
    }
    let paragraph = &plan.layout.paragraph;
    if paragraph.customized() {
        let start = header.find(r#"<hh:paraPr id="0""#).ok_or("body")?;
        let end =
            start + header[start..].find("</hh:paraPr>").ok_or("body")? + "</hh:paraPr>".len();
        let original = &header[start..end];
        let neutral = original.replacen(r#"id="0""#, r#"id="8""#, 1);
        let mut body = original.replacen(
            r#"horizontal="JUSTIFY""#,
            &format!(r#"horizontal="{}""#, paragraph.align),
            1,
        );
        for (name, value) in [
            ("intent", paragraph.indent),
            ("prev", paragraph.before as i32),
            ("next", paragraph.after as i32),
        ] {
            let marker = format!(r#"<hc:{name} value="0""#);
            if !body.contains(&marker) {
                return Err("paragraph".into());
            }
            body = body.replacen(&marker, &format!(r#"<hc:{name} value="{value}""#), 1);
        }
        header.replace_range(start..end, &body);
        let marker = r#"<hh:paraProperties itemCnt="8">"#;
        if !header.contains(marker) {
            return Err("paragraph".into());
        }
        header = header.replacen(marker, r#"<hh:paraProperties itemCnt="9">"#, 1);
        let pos = header.find("</hh:paraProperties>").ok_or("paragraph")?;
        header.insert_str(pos, &neutral);
    }
    if plan.layout.ratio != 100 {
        let value = plan.layout.ratio;
        // Only the body and table header use this width. Keep title widths unchanged.
        let old = r#"<hh:ratio hangul="100" latin="100""#;
        for id in [0, 1] {
            let tag = format!(r#"<hh:charPr id="{id}""#);
            let start = header.find(&tag).ok_or("char")?;
            let part = header[start..].split_once("</hh:charPr>").ok_or("char")?.0;
            let pos = start + part.find(old).ok_or("ratio")?;
            header.replace_range(
                pos..pos + old.len(),
                &format!(r#"<hh:ratio hangul="{value}" latin="{value}""#),
            );
        }
    }
    if plan.layout.tracking != 0 {
        for id in [0, 1, 5, 6] {
            let tag = format!(r#"<hh:charPr id="{id}""#);
            let start = header.find(&tag).ok_or("character")?;
            let part = header[start..]
                .split_once("</hh:charPr>")
                .ok_or("character")?
                .0;
            let old = r#"<hh:spacing hangul="0" latin="0""#;
            let pos = start + part.find(old).ok_or("tracking")?;
            let value = plan.layout.tracking;
            header.replace_range(
                pos..pos + old.len(),
                &format!(r#"<hh:spacing hangul="{value}" latin="{value}""#),
            );
        }
    }
    for (lang, face) in ["HANGUL", "LATIN"].into_iter().zip(&plan.layout.faces) {
        if let Some(face) = face {
            let tag = format!(r#"<hh:fontface lang="{lang}""#);
            let start = header.find(&tag).ok_or("language")?;
            let part = header[start..]
                .split_once("</hh:fontface>")
                .ok_or("fontface")?
                .0;
            let marker = r#"<hh:font id="0" face=""#;
            let pos = start + part.find(marker).ok_or("font")? + marker.len();
            let end = pos + header[pos..].find('"').ok_or("font")?;
            header.replace_range(pos..end, &escape(face));
        }
    }
    let count = plan.book.parts.len().max(1);
    edition::header(&mut header, &plan.book, plan.layout.paragraph.customized())?;
    for i in 1..count {
        let pos = manifest.find("</opf:manifest>").ok_or("manifest")?;
        manifest.insert_str(pos,&format!(r#"<opf:item id="section{i}" href="Contents/section{i}.xml" media-type="application/xml"/>"#));
        let pos = manifest.find("</opf:spine>").ok_or("spine")?;
        manifest.insert_str(
            pos,
            &format!(r#"<opf:itemref idref="section{i}" linear="yes"/>"#),
        );
    }
    let mut writer = ZipWriter::new(target);
    let compressed = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(1));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file("mimetype", stored)?;
    writer.write_all(b"application/hwp+zip")?;
    writer.start_file("META-INF/container.xml", compressed)?;
    writer.write_all(include_bytes!("styles/container.xml"))?;
    let mut items = String::new();
    let mut budget = if streamed { 384 } else { 64 } * MIB;
    let mut pixels = 100_000_000u32;
    for index in 1..=plan.images.len() {
        let image = &mut plan.images[index - 1];
        let (ext, mime) = if image.jpeg {
            ("jpg", "image/jpeg")
        } else {
            ("png", "image/png")
        };
        let href = format!("BinData/image{index}.{ext}");
        writer.start_file(href.as_str(), stored)?;
        budget -= match &mut input {
            Media::Local(load) => {
                // Only normalized PNG data from the granted workspace reaches this path.
                let bytes = load(index - 1)?;
                if bytes.len() > budget.min(25 * MIB)
                    || bytes.len() < 24
                    || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                {
                    return Err("IMAGE_TOO_LARGE".into());
                }
                let w = u32::from_be_bytes(bytes[16..20].try_into()?);
                let h = u32::from_be_bytes(bytes[20..24].try_into()?);
                if !(1..=10000).contains(&w) || !(1..=10000).contains(&h) || w * h > 40_000_000 {
                    return Err("IMAGE_TOO_LARGE".into());
                }
                pixels = pixels.checked_sub(w * h).ok_or("IMAGE_TOO_LARGE")?;
                *image = Image { w, h, jpeg: false };
                writer.write_all(&bytes)?;
                bytes.len()
            }
            Media::Frames(r) if image.jpeg => copy_photo(r, &mut writer, image, budget)?,
            Media::Frames(r) => copy_png_or_bitmap(&mut pixels, r, &mut writer, image, budget)?,
            Media::Inline(items) => items.next().ok_or("missing media")?.encode(
                &mut writer,
                image,
                budget,
                &mut pixels,
            )?,
        };
        write!(
            items,
            r#"<opf:item id="image{index}" href="{href}" media-type="{mime}" isEmbeded="1"/>"#
        )?;
    }
    let trailing = match input {
        Media::Local(_) => false,
        Media::Frames(mut r) => r.read(&mut [0u8; 1])? != 0,
        Media::Inline(mut items) => items.next().is_some(),
    };
    if trailing {
        return Err("trailing frame".into());
    }
    if manifest.matches("</opf:manifest>").count() != 1 {
        return Err("manifest".into());
    }
    manifest = manifest.replacen("</opf:manifest>", &(items + "</opf:manifest>"), 1);
    let mut preview = String::new();
    for block in &plan.blocks {
        match block {
            Block::Text(s) | Block::Heading(s) | Block::Title(s) => {
                preview.extend(s.chars().take(2048))
            }
            Block::Equation { script, .. } => preview.push_str(script),
            Block::Picture { .. } => preview.push_str("[그림]"),
            Block::Table(rows) => {
                for row in rows.iter().take(8) {
                    preview.push_str(&row.join("\t"));
                    preview.push('\n')
                }
            }
            _ => {}
        }
        preview.push('\n');
        if preview.len() >= 4096 {
            break;
        }
    }
    let preview = preview.chars().take(2048).collect::<String>();
    for (name, text) in [
        ("Contents/content.hpf", manifest),
        ("Contents/header.xml", header),
    ] {
        writer.start_file(name, compressed)?;
        writer.write_all(text.as_bytes())?;
    }
    for part in 0..count {
        writer.start_file(format!("Contents/section{part}.xml"), compressed)?;
        section(&plan, template, &mut writer, part)?;
    }
    writer.start_file("Preview/PrvText.txt", compressed)?;
    writer.write_all(preview.as_bytes())?;
    Ok((writer.finish()?, info))
}

// Public filter accepts document data only. Never resolve paths or accept XML.
pub fn standalone(
    input: impl Read,
    mut output: impl Write,
    template: Option<&crate::typography::Profile>,
) -> Result<()> {
    let buf = super::bounded_input(input, 24 * MIB)?;
    let (bytes, _) = compose_json(&buf, template)?;
    output.write_all(&bytes)?;
    Ok(())
}

pub(super) fn compose_json(
    buf: &[u8],
    template: Option<&crate::typography::Profile>,
) -> Result<(Vec<u8>, serde_json::Value)> {
    if buf.len() > 24 * MIB {
        return Err("input".into());
    }
    let (plan, images) = markdown::standalone(buf, template)?;
    let (mut tables, mut pictures, mut equations) = (0, 0, 0);
    for block in &plan.blocks {
        match block {
            Block::Table(_) => tables += 1,
            Block::Picture { .. } => pictures += 1,
            Block::Equation { .. } => equations += 1,
            _ => {}
        }
    }
    let counts = serde_json::json!({"tables":tables,"pictures":pictures,"equations":equations});
    let media = Media::<std::io::Empty>::Inline(images.into_iter());
    let (archive, _) = build(plan, media, Cursor::new(Vec::new()), false)?;
    Ok((archive.into_inner(), counts))
}

fn framed(mut input: impl Read) -> Result<(Plan, impl Read)> {
    let plan = markdown::parse(&frame(&mut input, 24 * MIB)?)?;
    Ok((plan, input))
}

pub fn write(input: impl Read, mut output: impl Write) -> Result<()> {
    let (plan, input) = framed(input)?;
    let (archive, info) = build(plan, Media::Frames(input), Cursor::new(Vec::new()), false)?;
    output.write_all(&info)?;
    output.write_all(archive.get_ref())?;
    Ok(())
}

#[test]
fn paper_and_rows() {
    assert!(adjusted_height(row_height(&["x".repeat(16384)], 3800, 3200, 3200), 200) > 284000);
    for columns in 1..=6 {
        let page = Layout {
            width: 84188,
            height: 119055,
            margins: [4000; 4],
            paragraph: Paragraph {
                align: "JUSTIFY".into(),
                indent: 0,
                before: 0,
                after: 0,
            },
            ratio: 100,
            padding: [300, 200],
            font: 1000,
            spacing: 160,
            tracking: 0,
            faces: [None, None],
            gap: 1400,
            columns,
        };
        let col = page.column().unwrap();
        let spare = page.width
            - page.margins[0]
            - page.margins[1]
            - (columns - 1) * page.gap
            - columns * col;
        assert!(spare < columns);
        assert!(row_height(&["글".repeat(80)], col, 1000, 1000) >= 2160);
    }
}

#[test]
fn large_paragraph_round_trip_and_flush_error() {
    let template = r#"<hp:secPr id=""><hp:pagePr id=""></hp:pagePr></hp:secPr>"#;
    let text = "가😀".repeat(1_300_000) + "끝<&>";
    let plan = Plan {
        book: Default::default(),
        layout: Layout {
            width: 59528,
            height: 84189,
            margins: [4252; 4],
            paragraph: Paragraph {
                align: "JUSTIFY".into(),
                indent: 0,
                before: 0,
                after: 0,
            },
            ratio: 100,
            padding: [300, 200],
            gap: 1701,
            columns: 1,
            font: 1000,
            spacing: 160,
            tracking: 0,
            faces: [None, None],
        },
        blocks: vec![Block::Text(text.clone())],
        images: vec![],
    };
    let mut xml = Vec::new();
    section(&plan, template, &mut xml, 0).unwrap();
    let mut actual = String::new();
    super::text::project(&xml, &mut actual).unwrap();
    assert_eq!(actual.len(), text.len() + 1);
    assert!(actual.strip_suffix('\n') == Some(text.as_str()));

    struct FailFlush;
    impl Write for FailFlush {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("disk"))
        }
    }
    assert_eq!(
        section(&plan, template, &mut FailFlush, 0)
            .unwrap_err()
            .to_string(),
        "disk"
    );
}

#[test]
fn section_budget_counts_only_written_bytes() {
    for limit in 0..128 {
        for chunk in 1..=16 {
            let mut output = Section {
                target: Vec::new(),
                remaining: limit,
            };
            let part = vec![1; chunk];
            for _ in 0..limit / chunk {
                output.write_all(&part).unwrap();
                assert_eq!(output.remaining + output.target.len(), limit);
            }
            assert!(output.write_all(&part).is_err());
            output.write_all(&part[..limit % chunk]).unwrap();
            assert_eq!(output.target.len(), limit);
            assert_eq!(output.remaining, 0);
        }
    }
}

#[test]
fn image_frames_respect_truncation_dimensions_and_next_frame() {
    let mut image = Image {
        w: 345,
        h: 678,
        jpeg: false,
    };
    let mut png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    png.extend(image.w.to_be_bytes());
    png.extend(image.h.to_be_bytes());
    png.extend(0u8..=255);
    let len = png.len();
    let mut packet = (len as u32).to_le_bytes().to_vec();
    packet.extend(&png);
    for end in 0..packet.len() {
        assert!(copy_png_or_bitmap(
            &mut 100_000_000,
            &mut &packet[..end],
            &mut Vec::new(),
            &mut image,
            len
        )
        .is_err());
    }
    for i in 4..28 {
        packet[i] ^= 1;
        assert!(copy_png_or_bitmap(
            &mut 100_000_000,
            &mut packet.as_slice(),
            &mut Vec::new(),
            &mut image,
            len
        )
        .is_err());
        packet[i] ^= 1;
    }
    assert!(copy_png_or_bitmap(
        &mut 100_000_000,
        &mut packet.as_slice(),
        &mut Vec::new(),
        &mut image,
        len - 1
    )
    .is_err());
    packet.extend(b"tail");
    let mut input = packet.as_slice();
    let mut output = Vec::new();
    assert_eq!(
        copy_png_or_bitmap(&mut 100_000_000, &mut input, &mut output, &mut image, len).unwrap(),
        len
    );
    assert_eq!(output, png);
    assert_eq!(input, b"tail");
}

// The parent owns the private spool. Check the real archive before returning
// a compact view of its XML and entry names for the parent's policy checks.
pub fn write_file(input: impl Read, file: std::fs::File, mut output: impl Write) -> Result<()> {
    let status = file.metadata()?;
    if !status.is_file() || status.len() != 0 {
        return Err("spool".into());
    }
    let (plan, input) = framed(input)?;
    let (mut writer, info) = build(
        plan,
        Media::Frames(input),
        BufWriter::with_capacity(256 * 1024, file),
        true,
    )?;
    writer.flush()?;
    let mut file = writer.into_inner()?;
    if file.metadata()?.len() > 512 * MIB as u64 {
        return Err("output size".into());
    }
    super::text::extract(&mut file, &mut std::io::sink())?;
    file.rewind()?;
    let mut zip = ZipArchive::new(file)?;
    let mut compact = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name()?.into_owned();
        if name.starts_with("BinData/") {
            // Read to EOF to verify the stored image's CRC, without retaining
            // the payload. The compact view is never published.
            let expected = entry.size();
            if std::io::copy(&mut entry, &mut std::io::sink())? != expected {
                return Err("image length".into());
            }
            compact.start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )?;
        } else {
            compact.raw_copy_file(entry)?;
        }
    }
    output.write_all(&info)?;
    output.write_all(&compact.finish()?.into_inner())?;
    Ok(())
}

#[test]
fn scales_with_exact_rounding_and_bounded_sides() {
    assert_eq!(fit(2, 1, 5015, 9000), (5015, 2508));
    for w in [1, 2, 3, 7, 511, 2048, 9999, 10000] {
        for h in [1, 2, 5, 29, 600, 4000, 10000] {
            for width in [1, 2, 5015, 8420, 284000] {
                for height in [1, 7, 4000, 9999, 284000] {
                    let (x, y) = fit(w, h, width, height);
                    assert!((1..=width).contains(&x) && (1..=height).contains(&y));
                    assert!(x == width || y == height);
                    assert_eq!(fit(h, w, height, width), (y, x));
                    let error = (i64::from(x) * i64::from(h) - i64::from(y) * i64::from(w)).abs();
                    let bound = i64::from(w.max(h));
                    assert!(error <= bound);
                    if x > 1 && y > 1 {
                        assert!(2 * error <= bound)
                    }
                }
            }
        }
    }
}

#[test]
fn short_writes_debit_only_committed_bytes() {
    for n in 0..=128 {
        let mut bytes = [0; 128];
        let mut section = Section {
            target: &mut bytes[..n],
            remaining: 128,
        };
        let result = section.write_all(&[7; 128]);
        assert_eq!(result.is_ok(), n == 128);
        assert_eq!(section.remaining, 128 - n);
        assert!(section.write_all(&[1]).is_err());
        assert_eq!(section.remaining, 128 - n);
        assert_eq!(bytes[..n], vec![7; n]);
    }
}
