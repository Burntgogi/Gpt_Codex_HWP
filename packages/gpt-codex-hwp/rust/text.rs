//! Project text in spine order, with bounded XML events and output chunks.
use super::{structure::Outline, Result, MIB};
use quick_xml::{
    events::{BytesStart, Event},
    name::ResolveResult,
    NsReader, Reader,
};
use std::{
    collections::{HashMap, HashSet},
    io::{BufReader, Read, Seek, Write},
};
use zip::ZipArchive;

pub(crate) const PARA: &[u8] = b"http://www.hancom.co.kr/hwpml/2011/paragraph";
const SECTION: &[u8] = b"http://www.hancom.co.kr/hwpml/2011/section";

fn attr(e: &BytesStart<'_>, key: &[u8]) -> Result<String> {
    let a = e.try_get_attribute(key)?.ok_or("manifest attribute")?;
    Ok(std::str::from_utf8(&a.value)?.to_string())
}

pub(crate) fn section_name(name: &str) -> bool {
    name.strip_prefix("Contents/section")
        .and_then(|s| s.strip_suffix(".xml"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
fn spine(xml: &[u8]) -> Result<Vec<String>> {
    package(xml, false)
}
fn package(xml: &[u8], check_stamp: bool) -> Result<Vec<String>> {
    let mut stamps = 0;
    let mut r = Reader::from_reader(xml);
    let mut items = HashMap::new();
    let mut refs = Vec::new();
    r.config_mut().expand_empty_elements = true;
    let mut depth = 0usize;
    let mut group = None;
    loop {
        match r.read_event()? {
            Event::Start(e) => {
                depth += 1;
                if depth > 128 {
                    return Err("depth".into());
                }
                match (depth, e.local_name().as_ref()) {
                    (1, b"package") => {}
                    (1, _) => return Err("package".into()),
                    (2, b"manifest") => group = Some(false),
                    (2, b"spine") => group = Some(true),
                    (3, b"item") if group == Some(false) => {
                        let href = attr(&e, b"href")?;
                        if check_stamp && href == "BinData/signature.png" {
                            if attr(&e, b"media-type")? != "image/png"
                                || attr(&e, b"isEmbeded")? != "1"
                            {
                                return Err("signed".into());
                            }
                            stamps += 1;
                        }
                        if items.len() >= 4096 || items.insert(attr(&e, b"id")?, href).is_some() {
                            return Err("duplicate item".into());
                        }
                    }
                    (3, b"itemref") if group == Some(true) => {
                        if refs.len() >= 4096 {
                            return Err("refs".into());
                        }
                        refs.push(attr(&e, b"idref")?);
                    }
                    _ => {}
                }
            }
            Event::End(_) => {
                if depth == 2 {
                    group = None;
                }
                depth = depth.checked_sub(1).ok_or("depth")?;
            }
            Event::DocType(_) => return Err("DTD".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    if check_stamp && stamps != 1 {
        return Err("signed".into());
    }
    let mut order = Vec::new();
    for id in refs {
        let file = items.remove(&id).ok_or("missing reference")?;
        let file = if file.contains('/') {
            file
        } else {
            format!("Contents/{file}")
        };
        if section_name(&file) {
            order.push(file);
        } else if !matches!(
            file.as_str(),
            "Contents/header.xml" | "Scripts/headerScripts.js" | "Scripts/sourceScripts.js"
        ) {
            return Err("unsupported spine".into());
        }
    }
    if depth != 0 || order.is_empty() {
        return Err("empty spine".into());
    }
    Ok(order)
}

fn stream(input: impl Read, writer: &mut impl Write, outline: &mut Outline) -> Result<()> {
    let mut r = NsReader::from_reader(BufReader::with_capacity(65536, input).take(0));
    let mut buf = Vec::with_capacity(8192);
    let mut out = String::with_capacity(65536);
    r.config_mut().expand_empty_elements = true;
    let mut depth = 0usize;
    let mut in_text = None;
    let mut paragraph_ns = [false; 128];
    let mut seen = false;
    loop {
        buf.clear();
        r.get_mut().set_limit(8 * MIB as u64);
        let previous = out.len();
        // End tags are checked against their opening QName by quick-xml.
        // Resolve namespaces once per element, including shadowed prefixes.
        match r.read_event_into(&mut buf)? {
            Event::Start(e) => {
                let (ns, local) = r.resolver().resolve_element(e.name());
                let para = matches!(&ns,ResolveResult::Bound(n) if n.as_ref()==PARA);
                if matches!(ns, ResolveResult::Unknown(_)) {
                    return Err("namespace".into());
                }
                if depth == 0 {
                    if seen
                        || local.as_ref() != b"sec"
                        || !matches!(ns,ResolveResult::Bound(n) if n.as_ref()==SECTION)
                    {
                        return Err("root".into());
                    }
                    seen = true;
                }
                depth += 1;
                if depth > 128 {
                    return Err("depth".into());
                }
                paragraph_ns[depth - 1] = para;
                if depth <= 3 {
                    if let Some(scan) = outline.styles.as_mut() {
                        scan.start(&e, if para { local.as_ref() } else { b"" }, depth)?;
                    }
                }
                if (4..=6).contains(&depth) {
                    if let Some(scan) = outline.styles.as_mut() {
                        scan.settings(&e, if para { local.as_ref() } else { b"" }, depth)?;
                    }
                }
                if para {
                    if let Some(md) = outline.render.as_mut() {
                        if md.start(&e, local.as_ref(), depth, &mut out)?
                            && in_text.replace(depth).is_some()
                        {
                            return Err("nested text".into());
                        }
                    } else {
                        match local.as_ref() {
                            b"t" => {
                                if in_text.replace(depth).is_some() {
                                    return Err("nested text".into());
                                }
                            }
                            b"tbl" | b"footNote" | b"endNote" | b"header" | b"footer"
                            | b"subList" | b"p"
                                if !out.is_empty() && !out.ends_with('\n') =>
                            {
                                out.push('\n')
                            }
                            b"tab" => out.push('\t'),
                            b"lineBreak" => out.push('\n'),
                            b"nbSpace" | b"fwSpace" => out.push(' '),
                            _ => {}
                        }
                        if !matches!(local.as_ref(), b"p" | b"run" | b"t") {
                            outline.start(&e, &out);
                        }
                    }
                }
            }
            Event::End(e) => {
                if in_text == Some(depth) {
                    in_text = None;
                }
                depth = depth.checked_sub(1).ok_or("depth")?;
                if paragraph_ns[depth] {
                    let local = e.local_name();
                    if let Some(md) = outline.render.as_mut() {
                        md.end(local.as_ref(), depth + 1, &mut out);
                    } else {
                        match local.as_ref() {
                            b"p" => out.push('\n'),
                            name @ (b"tbl" | b"tc" | b"equation" | b"script") => {
                                outline.end(name, &out)
                            }
                            _ => {}
                        }
                    }
                }
            }
            Event::Text(e) if outline.script => outline.append(&e.xml10_content()?),
            Event::CData(e) if outline.script => outline.append(&e.decode()?),
            Event::Text(e) if in_text.is_some() => {
                // This build supports UTF-8 XML only. Keep XML 1.0's CR/CRLF
                // normalization path and validate long Korean runs in SIMD.
                if e.len() >= 64 && memchr::memchr(b'\r', e.as_ref()).is_none() {
                    let run = simdutf8::basic::from_utf8(e.as_ref())?;
                    if run.len() >= 65536 && outline.styles.is_none() && outline.render.is_none() {
                        if r.get_ref().limit() == 0 {
                            return Err("event too long".into());
                        }
                        // Borrow the XML event directly. Keep the final scalar
                        // for separator checks and preserve the outline cursor.
                        writer.write_all(out.as_bytes())?;
                        outline.flush(&out, out.len());
                        out.clear();
                        let cut = run.floor_char_boundary(run.len() - 1);
                        writer.write_all(&run.as_bytes()[..cut])?;
                        outline.flush(run, cut);
                        out.push_str(&run[cut..]);
                    } else {
                        out.push_str(run);
                    }
                } else {
                    out.push_str(&e.xml10_content()?)
                }
            }
            Event::CData(e) if in_text.is_some() => out.push_str(&e.decode()?),
            Event::GeneralRef(e) if in_text.is_some() || outline.script => {
                let mut scalar = [0; 4];
                let value = if let Some(c) = e.resolve_char_ref()? {
                    c.encode_utf8(&mut scalar) as &str
                } else {
                    quick_xml::escape::resolve_predefined_entity(&e.decode()?)
                        .ok_or("unknown reference")?
                };
                if outline.script {
                    outline.append(value)
                } else {
                    out.push_str(value)
                }
            }
            Event::DocType(_) => return Err("DTD".into()),
            Event::Eof => break,
            _ => {}
        }
        if r.get_ref().limit() == 0 {
            return Err("event too long".into());
        }
        if depth == 4 && in_text == Some(4) && out.len() > previous {
            if let Some(scan) = outline.styles.as_mut() {
                scan.record(&out[previous..])?;
            }
        }
        if out.len() >= 65536 {
            // Retain the last scalar so nested paragraphs still see whether
            // the previous output ended with a separator after a flush.
            let cut = out.floor_char_boundary(out.len() - 1);
            writer.write_all(&out.as_bytes()[..cut])?;
            outline.flush(&out, cut);
            out.drain(..cut);
        }
    }
    outline.flush(&out, out.len());
    writer.write_all(out.as_bytes())?;
    if !seen || depth != 0 {
        return Err("incomplete section".into());
    }
    Ok(())
}

fn small(zip: &mut ZipArchive<impl Read + Seek>, name: &str, max: usize) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    let file = zip.by_name(name)?;
    let expected = file.size();
    if expected > max as u64 || file.encrypted() {
        return Err("metadata limits".into());
    }
    file.take(expected + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 != expected {
        return Err("metadata size".into());
    }
    Ok(buf)
}

// The only exception to the reserved names is a manifest-bound raster.
// Accept a deliberately small subset: RGB/RGBA, 8-bit, non-interlaced.
fn stamp_png(bytes: &[u8]) -> bool {
    let Some(mut rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
        return false;
    };
    let mut shape = None;
    let mut pixels = Vec::new();
    let word = |s: &[u8]| u32::from_be_bytes(s[..4].try_into().unwrap()) as usize;
    while rest.len() >= 12 {
        let n = word(rest);
        if n > rest.len() - 12 || crc32fast::hash(&rest[4..8 + n]) as usize != word(&rest[8 + n..])
        {
            return false;
        }
        let data = &rest[8..8 + n];
        match &rest[4..8] {
            b"IHDR" if shape.is_none() && n == 13 => {
                let (w, h) = (word(data), word(&data[4..]));
                if w == 0
                    || h == 0
                    || w > 10000
                    || h > 10000
                    || w * h > 40_000_000
                    || data[8] != 8
                    || data[10..] != [0, 0, 0]
                {
                    return false;
                }
                let channels = match data[9] {
                    2 => 3,
                    6 => 4,
                    _ => return false,
                };
                shape = Some((w * channels + 1, h));
            }
            b"pHYs" if shape.is_some() && pixels.is_empty() && n == 9 => {}
            b"IDAT" if shape.is_some() => pixels.extend_from_slice(data),
            b"IEND" if n == 0 && rest.len() == 12 && !pixels.is_empty() => {
                let Some((stride, rows)) = shape else {
                    return false;
                };
                let mut reader = flate2::bufread::ZlibDecoder::new(pixels.as_slice());
                let mut row = vec![0; stride];
                return (0..rows).all(|_| reader.read_exact(&mut row).is_ok() && row[0] <= 4)
                    && matches!(reader.read(&mut [0]), Ok(0))
                    && reader.total_in() == pixels.len() as u64;
            }
            _ => return false,
        }
        rest = &rest[12 + n..];
    }
    false
}

fn protection(bytes: &[u8]) -> Result<()> {
    std::str::from_utf8(bytes)?;
    let mut xml = Reader::from_reader(bytes);
    let mut depth = 0usize;
    let mut root = false;
    xml.config_mut().expand_empty_elements = true;
    loop {
        match xml.read_event()? {
            Event::Start(e) => {
                if depth == 0 && root {
                    return Err("manifest roots".into());
                }
                root = true;
                depth += 1;
                if depth > 128 {
                    return Err("manifest depth".into());
                }
                match e.local_name().as_ref().to_ascii_lowercase().as_slice() {
                    b"encryption-data"
                    | b"encrypted-data"
                    | b"public-key-encryption"
                    | b"drm"
                    | b"distribution"
                    | b"distribution-protection"
                    | b"digital-signature"
                    | b"signature" => return Err("protected".into()),
                    _ => {}
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or("manifest")?,
            Event::DocType(_) => return Err("DTD".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    if !root || depth != 0 {
        return Err("manifest".into());
    }
    Ok(())
}

// Check the central directory size and actual entry count before the ZIP
// library allocates its index. Classic, single-disk ZIP only.
pub(crate) fn preflight(f: &mut (impl Read + Seek)) -> Result<()> {
    use std::io::SeekFrom;
    let size = f.seek(SeekFrom::End(0))?;
    let mut tail = vec![0; size.min(65557) as usize];
    f.seek(SeekFrom::End(-(tail.len() as i64)))?;
    f.read_exact(&mut tail)?;
    let n16 = |b: &[u8], i| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    let n32 = |b: &[u8], i| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
    let i = tail
        .windows(22)
        .enumerate()
        .rev()
        .find(|(i, b)| b.starts_with(b"PK\x05\x06") && i + 22 + n16(b, 20) == tail.len())
        .ok_or("eocd")?
        .0;
    let e = &tail[i..];
    let count = n16(e, 10);
    let len = n32(e, 12);
    let offset = n32(e, 16);
    if n32(e, 4) != 0
        || count != n16(e, 8)
        || count > 10000
        || len > 16 * MIB
        || offset + len != size as usize - tail.len() + i
    {
        return Err("index limits".into());
    }
    f.seek(SeekFrom::Start(offset as u64))?;
    let mut dir = vec![0; len];
    f.read_exact(&mut dir)?;
    let mut pos = 0;
    let mut total = 0u64;
    for _ in 0..count {
        let entry = dir
            .get(pos..)
            .filter(|b| b.len() >= 46 && b.starts_with(b"PK\x01\x02"))
            .ok_or("directory")?;
        let expanded = n32(entry, 24) as u64;
        total += expanded;
        if n16(entry, 8) & 1 != 0
            || n32(entry, 20) == u32::MAX as usize
            || n32(entry, 42) == u32::MAX as usize
            || expanded > 512 * MIB as u64
            || total > 1024 * MIB as u64
            || expanded > 1000 * n32(entry, 20) as u64
        {
            return Err("expansion limits".into());
        }
        pos += 46 + n16(entry, 28) + n16(entry, 30) + n16(entry, 32);
    }
    if pos != len {
        return Err("entry count".into());
    }
    f.rewind()?;
    Ok(())
}

pub fn extract(input: impl Read + Seek, out: &mut impl Write) -> Result<()> {
    inspect(input, out, &mut Outline::default())
}
pub fn inspect(
    mut input: impl Read + Seek,
    out: &mut impl Write,
    outline: &mut Outline,
) -> Result<()> {
    outline.available = true;
    preflight(&mut input)?;
    let mut zip = ZipArchive::new(input)?;
    let mut sections = HashSet::new();
    let mut names = HashSet::new();
    let mut manifest = None;
    let mut stamp = false;
    for entry in zip.file_names() {
        let name = entry?;
        let lower = name.to_lowercase();
        if name == "BinData/signature.png" {
            stamp = true;
        } else if lower.starts_with("_xmlsignatures/")
            || lower.split('/').any(|part| {
                matches!(
                    part.split('.').next(),
                    Some("signature" | "signatures" | "digitalsignature" | "digitalsignatures")
                )
            })
            || [".p7s", ".p7m", ".sig"]
                .iter()
                .any(|ext| lower.ends_with(ext))
        {
            return Err("signed".into());
        }
        if lower == "meta-inf/manifest.xml" {
            manifest = Some(name.to_string())
        }
        if !names.insert(lower) {
            return Err("ambiguous".into());
        }
        if section_name(&name) {
            sections.insert(name.into_owned());
        }
    }
    if let Some(m) = manifest {
        protection(&small(&mut zip, &m, 8 * MIB)?)?
    }
    if !names.contains("contents/header.xml")
        || small(&mut zip, "mimetype", 128)? != b"application/hwp+zip"
    {
        return Err("not hwpx".into());
    }
    let order = package(&small(&mut zip, "Contents/content.hpf", 4 * MIB)?, stamp)?;
    if stamp {
        let bytes = small(&mut zip, "BinData/signature.png", 25 * MIB)?;
        if !stamp_png(&bytes) {
            return Err("signed".into());
        }
    }
    if let Some(scan) = outline.styles.as_mut() {
        scan.header(&small(&mut zip, "Contents/header.xml", 8 * MIB)?)?;
    }
    for path in order {
        if !sections.remove(&path) {
            return Err("missing section".into());
        }
        let section = zip.by_name(&path)?;
        let expected = section.size();
        let mut limited = section.take(expected + 1);
        stream(&mut limited, out, outline)?;
        if limited.limit() != 1 {
            return Err("section length".into());
        }
    }
    if !sections.is_empty() {
        return Err("unreferenced section".into());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn project(xml: &[u8], out: &mut String) -> Result<()> {
    let mut bytes = Vec::new();
    stream(xml, &mut bytes, &mut Outline::default())?;
    *out = String::from_utf8(bytes)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn characters_runs_and_table_cells() {
        for n in 0..128 {
            let word = "한😀".repeat(n);
            let xml = format!(
                r#"<s:sec xmlns:s="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:tbl><p:tr><p:tc><p:p><p:t>{word}&amp;&#x41;&#65;</p:t><p:t><![CDATA[<끝>]]></p:t></p:p></p:tc></p:tr></p:tbl></s:sec>"#
            );
            let mut output = String::new();
            project(xml.as_bytes(), &mut output).unwrap();
            assert_eq!(output, format!("{word}&AA<끝>\n"));
        }
    }

    #[test]
    fn follows_manifest_order_and_rejects_broken_references() {
        for n in 1..50 {
            let items = (0..n)
                .map(|i| format!(r#"<item id="s{i}" href="Contents/section{i}.xml"/>"#))
                .collect::<String>();
            let refs = (0..n)
                .rev()
                .map(|i| format!(r#"<itemref idref="s{i}"/>"#))
                .collect::<String>();
            let xml =
                format!("<package><manifest>{items}</manifest><spine>{refs}</spine></package>");
            assert_eq!(
                spine(xml.as_bytes()).unwrap(),
                (0..n)
                    .rev()
                    .map(|i| format!("Contents/section{i}.xml"))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                spine(xml.replace("Contents/", "").as_bytes()).unwrap(),
                spine(xml.as_bytes()).unwrap()
            );
            assert!(spine(xml.replace("Contents/", "../").as_bytes()).is_err());
            assert!(spine(xml.replace("idref=\"s0\"", "idref=\"missing\"").as_bytes()).is_err());
            assert!(spine(
                xml.replace("</spine>", r#"<itemref idref="s0"/></spine>"#)
                    .as_bytes()
            )
            .is_err());
        }
        let with_scripts = r#"<package><manifest><item id="h" href="Contents/header.xml"/><item id="s0" href="Contents/section0.xml"/><item id="hs" href="Scripts/headerScripts.js"/><item id="ss" href="Scripts/sourceScripts.js"/></manifest><spine><itemref idref="h"/><itemref idref="s0"/><itemref idref="hs"/><itemref idref="ss"/></spine></package>"#;
        assert_eq!(
            spine(with_scripts.as_bytes()).unwrap(),
            vec!["Contents/section0.xml".to_string()]
        );
        assert!(spine(
            with_scripts
                .replace("Scripts/sourceScripts.js", "Scripts/other.xml")
                .as_bytes()
        )
        .is_err());
    }

    #[test]
    fn rejects_unsafe_xml() {
        let open = r#"<s:sec xmlns:s="http://www.hancom.co.kr/hwpml/2011/section">"#;
        for xml in [
            format!("<!DOCTYPE sec>{open}</s:sec>"),
            format!("{open}{}", "<x>".repeat(130)),
            format!("{open}<x:t>bad</x:t></s:sec>"),
            format!("{open}<p>"),
            "<sec/>".into(),
        ] {
            assert!(project(xml.as_bytes(), &mut String::new()).is_err())
        }
    }
}

#[test]
fn no_false_match_across_a_footnote() {
    let mut s = String::new();
    project(r#"<s:sec xmlns:s="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:t>A</p:t><p:footNote><p:p><p:t>B</p:t></p:p></p:footNote><p:t>C</p:t></p:p></s:sec>"#.as_bytes(),&mut s).unwrap();
    assert_eq!(s, "A\nB\nC\n");
}

#[test]
fn large_utf8_runs_validate_and_normalize_line_ends() {
    let prefix = "문서".repeat(100);
    let xml = format!(
        r#"<s:sec xmlns:s="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:t>{prefix}</p:t><p:t>{prefix}{}끝</p:t></p:p></s:sec>"#,
        "\r\n"
    );
    let mut actual = String::new();
    project(xml.as_bytes(), &mut actual).unwrap();
    assert_eq!(actual, format!("{prefix}{prefix}\n끝\n"));
    let start = xml.find(&prefix).unwrap();
    let mut invalid = xml.into_bytes();
    invalid[start + 85] = 0xff;
    assert!(project(&invalid, &mut String::new()).is_err());
}

#[test]
fn borrowed_text_runs_preserve_separator_and_outline_positions() -> Result<()> {
    for tail in ["😀", "\n", "한"] {
        let run = "한😀".repeat(10000) + tail;
        let xml = format!(
            r#"<s:sec xmlns:s="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:t>앞{run}</p:t><p:pic/><p:t>{run}</p:t><p:tbl/></p:p></s:sec>"#
        );
        let mut outline = Outline::default();
        outline.collect = true;
        let mut bytes = Vec::new();
        stream(xml.as_bytes(), &mut bytes, &mut outline)?;
        let sep = if tail == "\n" { "" } else { "\n" };
        assert_eq!(String::from_utf8(bytes)?, format!("앞{run}{run}{sep}\n"));
        let mut page = serde_json::json!({});
        outline.annotate(&mut page, true);
        let width = run.encode_utf16().count();
        assert_eq!(page["structure"]["pictures"][0], 1 + width);
        assert_eq!(
            page["structure"]["tables"][0]["offset"],
            1 + 2 * width + sep.len()
        );
    }
    Ok(())
}
