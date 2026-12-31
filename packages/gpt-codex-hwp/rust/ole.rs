//! HWP 5.0 FileHeader and BodyText sections, including nested cell paragraphs.
//! 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.
use super::{structure::Outline, Result, MIB};
use flate2::read::DeflateDecoder;
#[path = "hwp5.rs"]
mod hwp5;
#[path = "merged.rs"]
mod merged;
pub(crate) use hwp5::inspect_hwp5;
pub(crate) use merged::merged_table;
use std::collections::VecDeque;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
};

#[cfg(test)]
fn paragraph(data: &[u8], text: &mut String) -> Result<()> {
    decode(data, text, &mut |_, _| {})
}

// HWP tag 67 embeds an eight-word placeholder. The corresponding control
// records follow the whole paragraph, not the preceding text run.
fn decode(data: &[u8], text: &mut String, anchor: &mut impl FnMut([u8; 4], usize)) -> Result<()> {
    let mut hidden = 0;
    if !data.len().is_multiple_of(2) {
        return Err("odd UTF-16".into());
    }
    text.clear();
    text.reserve(data.len());
    let mut words = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| u16::from_le_bytes(b));
    while let Some(c) = words.next() {
        match c {
            1..=9 | 11..=12 | 14..=23 => {
                if c == 11 {
                    let i = data.len() - words.len() * 2;
                    let id = data.get(i..i + 4).ok_or("control")?;
                    anchor(id.try_into()?, i / 2 - 1 - hidden);
                }
                hidden += if c == 9 { 7 } else { 8 };
                if words.nth(6).is_none() {
                    return Err("control".into());
                }
                if c == 9 {
                    text.push('\t')
                }
            }
            10 | 13 => text.push('\n'),
            24 => text.push('-'),
            30 | 31 => text.push(' '),
            0..=31 => hidden += 1,
            0xd800..=0xdbff => {
                // A control word cannot occur inside a surrogate pair.
                let low = words.next().ok_or("incomplete UTF-16")?;
                let scalar = char::decode_utf16([c, low]).next().ok_or("UTF-16")??;
                text.push(scalar);
            }
            _ => text.push(char::from_u32(u32::from(c)).ok_or("invalid UTF-16")?),
        }
    }
    if !text.ends_with('\n') {
        text.push('\n')
    }
    Ok(())
}

#[cfg(test)]
fn records(input: impl Read, remaining: &mut u64, out: &mut impl Write) -> Result<()> {
    section(input, remaining, out, &mut Outline::default(), &mut 0)
}

struct TableScope {
    level: u32,
    rows: u32,
    cols: u32,
    cell: bool,
}

fn le(b: &[u8], i: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as u32)
}

fn section(
    input: impl Read,
    remaining: &mut u64,
    out: &mut impl Write,
    outline: &mut Outline,
    position: &mut usize,
) -> Result<()> {
    let mut tables = Vec::<TableScope>::new();
    let mut pending = std::collections::BTreeMap::<u32, VecDeque<([u8; 4], usize)>>::new();
    let mut controls = Vec::<(u32, [u8; 4], Option<usize>)>::new();
    let mut anchors = 0usize;
    let mut stream = BufReader::with_capacity(65536, input.take(*remaining + 1));
    let mut word = [0; 4];
    let mut buf = Vec::new();
    let mut text = String::new();
    while !stream.fill_buf()?.is_empty() {
        stream.read_exact(&mut word)?;
        let head = u32::from_le_bytes(word);
        let mut n = (head >> 20) as u64;
        if n == 4095 {
            stream.read_exact(&mut word)?;
            n = u32::from_le_bytes(word) as u64;
        }
        if n > *remaining || n > 128 * MIB as u64 {
            return Err("record size".into());
        }
        let tag = head & 1023;
        let level = (head >> 10) & 1023;
        while tables
            .last()
            .is_some_and(|t| t.level > level || (level == t.level && tag == 77))
        {
            if tables.pop().unwrap().cell {
                outline.finish_cell(*position);
            }
            outline.finish_table(*position);
        }
        while controls.last().is_some_and(|(l, _, _)| *l >= level) {
            controls.pop();
        }
        // Retain only the record fields needed for a projection. The equation
        // length is a u16, so even the largest script fits in 131076 bytes.
        let take = match tag {
            67 => {
                if n > 8 * MIB as u64 {
                    return Err("paragraph size".into());
                }
                n
            }
            71 => n.min(4),
            72 => n.min(16),
            77 => n.min(8),
            88 if outline.collect => n.min(6 + 65535 * 2),
            _ => 0,
        };
        buf.resize(take as usize, 0);
        stream.read_exact(&mut buf)?;
        let mut skip = (n - take) as usize;
        while skip != 0 {
            let step = stream.fill_buf()?.len().min(skip);
            if step == 0 {
                return Err("short record".into());
            }
            stream.consume(step);
            skip -= step;
        }
        match tag {
            66 | 67 => {
                while pending.last_key_value().is_some_and(|(&k, _)| k >= level) {
                    anchors -= pending.pop_last().unwrap().1.len();
                }
                if tag == 66 {
                    continue;
                }
                decode(&buf, &mut text, &mut |id, at| {
                    if !outline.collect {
                        return;
                    }
                    if anchors < 2048 {
                        pending
                            .entry(level)
                            .or_default()
                            .push_back((id, *position + at));
                        anchors += 1;
                    } else {
                        outline.incomplete()
                    }
                })?;
                out.write_all(text.as_bytes())?;
                if outline.collect {
                    *position += super::search::units(&text)
                }
            }
            71 if buf.len() == 4 => {
                let id: [u8; 4] = buf[..].try_into()?;
                let at = pending.get_mut(&level).and_then(|queue| {
                    if queue.front()?.0 != id {
                        return None;
                    }
                    anchors -= 1;
                    queue.pop_front().map(|x| x.1)
                });
                controls.push((level, id, at));
            }
            77 => {
                let (rows, cols) = (le(&buf, 4), le(&buf, 6));
                if rows.unwrap_or(0) == 0 || cols.unwrap_or(0) == 0 {
                    outline.incomplete()
                }
                // Cell text follows the parent paragraph in record order.
                outline.table(*position, rows, cols);
                tables.push(TableScope {
                    level,
                    rows: rows.unwrap_or(0),
                    cols: cols.unwrap_or(0),
                    cell: false,
                });
            }
            72 if tables.last().is_some_and(|t| t.level == level) => {
                let table = tables.last_mut().unwrap();
                if table.cell {
                    outline.finish_cell(*position)
                }
                table.cell = true;
                // In Hancom files the list's common fields occupy eight
                // bytes. A caption list precedes the TABLE record.
                let coords = if let (Some(c), Some(r), Some(w), Some(h)) =
                    (le(&buf, 8), le(&buf, 10), le(&buf, 12), le(&buf, 14))
                {
                    if w > 0 && h > 0 && c + w <= table.cols && r + h <= table.rows {
                        Some([c, r, w, h])
                    } else {
                        None
                    }
                } else {
                    None
                };
                if coords.is_none() {
                    outline.incomplete()
                }
                outline.cell(*position, coords)
            }
            85 | 88 => {
                let kind = if tag == 85 { b" osg" } else { b"deqe" };
                let offset = controls
                    .iter()
                    .rev()
                    .find(|(_, id, _)| id == kind)
                    .and_then(|x| x.2);
                if offset.is_none() && outline.collect {
                    outline.incomplete()
                }
                let offset = offset.unwrap_or(*position);
                if tag == 85 {
                    outline.picture(offset);
                    continue;
                }
                outline.equation(offset);
                if !outline.collect {
                    continue;
                }
                if let Some(bytes) = le(&buf, 4).and_then(|len| buf.get(6..6 + 2 * len as usize)) {
                    match String::from_utf16(
                        &bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&s| u16::from_le_bytes(s))
                            .collect::<Vec<_>>(),
                    ) {
                        Ok(script) => outline.append(&script),
                        Err(_) => outline.incomplete(),
                    }
                } else {
                    outline.incomplete()
                }
                outline.end(b"equation", "");
            }
            _ => {}
        }
    }
    for t in tables.into_iter().rev() {
        if t.cell {
            outline.finish_cell(*position)
        }
        outline.finish_table(*position)
    }
    *remaining = stream
        .into_inner()
        .limit()
        .checked_sub(1)
        .ok_or("expansion")?;
    Ok(())
}

fn document(ole: &mut cfb::CompoundFile<File>) -> Result<(u32, Vec<usize>)> {
    let mut header = [0u8; 40];
    ole.open_stream("/FileHeader")?.read_exact(&mut header)?;
    if !header.starts_with(b"HWP Document File") || header[35] != 5 {
        return Err("header".into());
    }
    let flags = u32::from_le_bytes(header[36..40].try_into()?);
    if flags & 0x796 != 0 {
        return Err("protected".into());
    }
    let mut ids = Vec::new();
    for entry in ole.read_storage("/BodyText")? {
        if let Some(n) = entry.name().strip_prefix("Section") {
            if ids.len() >= 4096 {
                return Err("section count".into());
            }
            ids.push(n.parse::<usize>()?);
        }
    }
    ids.sort_unstable();
    if ids.is_empty() || !ids.iter().copied().eq(0..ids.len()) {
        return Err("section order".into());
    }
    Ok((flags, ids))
}

pub fn extract(file: File, out: &mut impl Write, outline: &mut Outline) -> Result<()> {
    let mut position = 0;
    outline.available = true;
    let mut ole = cfb::CompoundFile::open(file)?;
    let (flags, ids) = document(&mut ole)?;
    let mut budget = 512 * MIB as u64;
    for id in ids {
        let stream = ole.open_stream(format!("/BodyText/Section{id}"))?;
        if flags & 1 != 0 {
            section(
                DeflateDecoder::new(stream),
                &mut budget,
                out,
                outline,
                &mut position,
            )?
        } else {
            section(stream, &mut budget, out, outline, &mut position)?
        }
    }
    Ok(())
}

#[test]
fn controls_and_extended_records() {
    let mut units = vec![0xac00u16, 9];
    units.extend([0; 7]);
    units.extend([0xd83d, 0xde00, 13]);
    let data = units
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let mut bytes = ((4095u32 << 20) | 67).to_le_bytes().to_vec();
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    let mut result = Vec::new();
    let mut budget = bytes.len() as u64;
    records(bytes.as_slice(), &mut budget, &mut result).unwrap();
    assert_eq!(budget, 0);
    assert_eq!(String::from_utf8(result).unwrap(), "가\t😀\n");
    assert!(paragraph(&[9, 0], &mut String::new()).is_err());
}

/// Exercise the CFB and record readers on disk. This is a record-level test
/// container, not a document for distribution or rendering.
#[test]
#[ignore = "writes a temporary 300 MiB CFB container"]
fn large_body_on_disk() -> Result<()> {
    for compressed in [false, true] {
        large_body(compressed)?
    }
    Ok(())
}
#[cfg(test)]
fn large_body(compressed: bool) -> Result<()> {
    use std::fs::OpenOptions;
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../build")
        .join(format!("large-{}.hwp", std::process::id()));
    std::fs::create_dir_all(path.parent().unwrap())?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _cleanup = Cleanup(path.clone());
    let mut ole = cfb::CompoundFile::create(file)?;
    let mut header = [0u8; 256];
    header[..17].copy_from_slice(b"HWP Document File");
    header[35] = 5;
    header[36] = u8::from(compressed);
    ole.create_stream("/FileHeader")?.write_all(&header)?;
    ole.create_storage("/BodyText")?;
    let mut body = ole.create_stream("/BodyText/Section0")?;
    let text = "가나다라".repeat(8191) + "\r";
    let bytes = text
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let mut record = ((4095u32 << 20) | 67).to_le_bytes().to_vec();
    record.extend((bytes.len() as u32).to_le_bytes());
    record.extend(bytes);
    let count = 300 * MIB / record.len() + 1;
    if compressed {
        let mut encoder =
            flate2::write::DeflateEncoder::new(&mut body, flate2::Compression::fast());
        for _ in 0..count {
            encoder.write_all(&record)?;
        }
        encoder.finish()?;
    } else {
        for _ in 0..count {
            body.write_all(&record)?;
        }
    }
    body.flush()?;
    drop(body);
    drop(ole);
    struct Check(usize);
    impl Write for Check {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            assert!(bytes.starts_with("가나다라".as_bytes()) && bytes.ends_with(b"\n"));
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Check(0);
    let start = std::time::Instant::now();
    extract(File::open(&path)?, &mut output, &mut Default::default())?;
    assert_eq!(output.0, count * text.len());
    eprintln!(
        "CFB compressed={compressed} {} bytes, {} records, {:?} read",
        std::fs::metadata(path)?.len(),
        count,
        start.elapsed()
    );
    Ok(())
}

#[test]
fn separated_surrogates_are_not_a_character() {
    for control in [0u16, 25, 26, 27, 28, 29] {
        let data = [0xd83d, control, 0xde00]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut input = (((data.len() as u32) << 20) | 67).to_le_bytes().to_vec();
        input.extend(data);
        assert!(records(input.as_slice(), &mut (input.len() as u64), &mut Vec::new()).is_err());
    }
}

#[test]
fn reusing_paragraph_storage_preserves_unicode_and_controls() -> Result<()> {
    let mut text = String::new();
    for n in 0..256 {
        let sample = "한글😀𠀋문서".repeat((n * 37) % 113);
        let mut words = sample.encode_utf16().collect::<Vec<_>>();
        words.extend([9, 0xdead, 0xdfff, 0, 0, 0, 0, 9, 24, 30, 31]);
        if n % 2 == 0 {
            words.push(13)
        }
        let bytes = words
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        paragraph(&bytes, &mut text)?;
        assert_eq!(text, format!("{sample}\t-  \n"));
    }
    for c in 0xd800u16..=0xdfff {
        assert!(paragraph(&c.to_le_bytes(), &mut text).is_err());
    }
    Ok(())
}

#[cfg(test)]
mod structure_tests {
    use super::*;

    fn record(buf: &mut Vec<u8>, tag: u32, level: u32, payload: &[u8]) {
        let size = payload.len() as u32;
        buf.extend((tag | level << 10 | size.min(4095) << 20).to_le_bytes());
        if size >= 4095 {
            buf.extend(size.to_le_bytes());
        }
        buf.extend(payload);
    }
    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    fn paragraph_with_object(pre: &str, id: &[u8; 4]) -> Vec<u8> {
        let mut b = utf16(pre);
        b.extend([11, 0]);
        b.extend(id);
        b.extend([0; 8]);
        b.extend([11, 0]);
        b.extend(utf16("끝\r"));
        b
    }
    fn parse(data: &[u8]) -> Result<(String, serde_json::Value)> {
        let mut outline = Outline::default();
        outline.collect = true;
        let mut out = Vec::new();
        let mut pos = 0;
        section(
            data,
            &mut (data.len() as u64),
            &mut out,
            &mut outline,
            &mut pos,
        )?;
        let text = String::from_utf8(out)?;
        assert_eq!(pos, text.encode_utf16().count());
        Ok((text, serde_json::to_value(outline)?))
    }
    #[test]
    fn mixed_anchors_survive_controls_astral_text_and_extended_headers() -> Result<()> {
        for n in [0, 1, 17, 999, 2047, 7000] {
            let pre = "나🧭".repeat(n);
            let mut b = Vec::new();
            let mut p = vec![9, 0];
            p.extend([0; 14]);
            p.extend(paragraph_with_object(&pre, b"deqe"));
            record(&mut b, 67, 1, &p);
            record(&mut b, 71, 1, b"deqe");
            let mut eq = vec![0; 4];
            let formula = "가🙂 + x";
            eq.extend((formula.encode_utf16().count() as u16).to_le_bytes());
            eq.extend(utf16(formula));
            record(&mut b, 88, 2, &eq);
            record(&mut b, 67, 1, &paragraph_with_object("앞", b" osg"));
            record(&mut b, 71, 1, b" osg");
            record(&mut b, 85, 3, &[1; 12]);
            let (text, obj) = parse(&b)?;
            assert_eq!(text, format!("\t{pre}끝\n앞끝\n"));
            assert_eq!(obj["equations"][0]["script"], formula);
            assert_eq!(obj["equations"][0]["offset"], 1 + 3 * n);
            assert_eq!(obj["pictures"][0], 4 + 3 * n);
            assert_eq!(obj["truncated"], false);
            for cut in 1..=16 {
                assert!(parse(&b[..b.len() - cut]).is_err() || cut == 16);
            }
        }
        Ok(())
    }
    #[test]
    fn cell_offsets_handle_captions_nested_tables_and_spans() -> Result<()> {
        for cols in 1..=16u8 {
            let mut b = Vec::new();
            record(&mut b, 72, 2, &[0; 24]); // caption
            record(&mut b, 77, 2, &[0, 0, 0, 0, 1, 0, cols, 0]);
            let mut cell = [0; 47];
            cell[12] = cols;
            cell[14] = 1;
            record(&mut b, 72, 2, &cell);
            record(&mut b, 67, 3, &utf16("가\r"));
            record(&mut b, 77, 4, &[0, 0, 0, 0, 1, 0, 1, 0]);
            cell[12] = 1;
            record(&mut b, 72, 4, &cell);
            record(&mut b, 67, 5, &utf16("나😀\r"));
            record(&mut b, 67, 3, &utf16("다\r"));
            record(&mut b, 67, 1, &utf16("후기\r"));
            let (text, obj) = parse(&b)?;
            assert_eq!(text, "가\n나😀\n다\n후기\n");
            assert_eq!(obj["counts"]["cells"], 2);
            let outer = &obj["tables"][0]["cells"][0];
            let inner = &obj["tables"][1]["cells"][0];
            assert_eq!(outer["col_span"], cols);
            assert_eq!(outer["end"], 8);
            assert_eq!(inner["offset"], 2);
            assert_eq!(inner["end"], 6);
        }
        Ok(())
    }
}
