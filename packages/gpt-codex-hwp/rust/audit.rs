//! Check package references independently of the Markdown projection.
//! The section pass is streaming and does not decode embedded image bytes.
use crate::{Result, MIB};
use quick_xml::{events::Event, Reader};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufReader, Read},
};
use zip::ZipArchive;

fn xml(zip: &mut ZipArchive<File>, key: &str) -> Result<String> {
    let entry = zip.by_name(key)?;
    if entry.size() > 8 * MIB as u64 {
        return Err("METADATA_LIMIT".into());
    }
    let mut s = String::new();
    entry.take(8 * MIB as u64 + 1).read_to_string(&mut s)?;
    if s.len() > 8 * MIB {
        return Err("METADATA_LIMIT".into());
    }
    Ok(s)
}
pub(crate) fn inspect(zip: &mut ZipArchive<File>) -> Result<Vec<Value>> {
    let names = zip
        .file_names()
        .map(|v| v.map(|x| x.into_owned()))
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    let manifest = xml(zip, "Contents/content.hpf")?;
    let doc = roxmltree::Document::parse_with_options(
        &manifest,
        roxmltree::ParsingOptions {
            nodes_limit: 150000,
            ..Default::default()
        },
    )?;
    let mut ids = HashMap::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("item")) {
        let id = node.attribute("id").ok_or("MISSING_ID")?;
        let path = node.attribute("href").ok_or("MISSING_TARGET")?;
        if ids.insert(id, path).is_some() {
            return Err("DUPLICATE_ID".into());
        }
        if !names.contains(path) && !names.contains(&format!("Contents/{path}")) {
            return Err("MISSING_TARGET".into());
        }
    }
    let mut warnings = Vec::new();
    let hdr = xml(zip, "Contents/header.xml")?;
    let header = roxmltree::Document::parse_with_options(
        &hdr,
        roxmltree::ParsingOptions {
            nodes_limit: 250000,
            ..Default::default()
        },
    )?;
    let mut styles = HashSet::new();
    for n in header.descendants().filter(|n| n.is_element()) {
        if let Some(id) = n.attribute("id") {
            let kind = n.tag_name().name();
            if matches!(kind, "charPr" | "paraPr" | "style" | "borderFill") {
                styles.insert((kind, id));
            }
        }
    }
    let mut sections = 0;
    for path in names
        .iter()
        .filter(|p| p.starts_with("Contents/section") && p.ends_with(".xml"))
    {
        sections += 1;
        let mut r = Reader::from_reader(BufReader::new(zip.by_name(path)?));
        let mut buf = Vec::new();
        let mut fields = HashMap::new();
        loop {
            match r.read_event_into(&mut buf)? {
                Event::Start(e) | Event::Empty(e) => {
                    for a in e.attributes() {
                        let a = a?;
                        let key = a.key.local_name();
                        let tag = match key.as_ref() {
                            b"binaryItemIDRef" => "image",
                            b"charPrIDRef" => "charPr",
                            b"paraPrIDRef" => "paraPr",
                            b"styleIDRef" => "style",
                            b"borderFillIDRef" => "borderFill",
                            _ => continue,
                        };
                        let id = quick_xml::escape::unescape(std::str::from_utf8(&a.value)?)?;
                        if tag == "image" {
                            if !ids.get(id.as_ref()).is_some_and(|x| {
                                x.starts_with("BinData/") || x.starts_with("../BinData/")
                            }) {
                                return Err("BROKEN_IMAGE_REFERENCE".into());
                            }
                        } else if id != "4294967295"
                            && !(tag == "borderFill" && id == "0")
                            && !styles.contains(&(tag, id.as_ref()))
                        {
                            return Err("BROKEN_STYLE_REFERENCE".into());
                        }
                    }
                    let attr = |name: &str| -> Result<String> {
                        Ok(e.try_get_attribute(name)?
                            .map(|a| String::from_utf8(a.value.into_owned()))
                            .transpose()?
                            .unwrap_or_default())
                    };
                    match e.local_name().as_ref() {
                        b"fieldBegin" if attr("type")? == "CLICK_HERE" => {
                            if fields.len() > 4096 {
                                return Err("FIELD_LIMIT".into());
                            }
                            fields.insert(attr("id")?, attr("name")?);
                        }
                        b"fieldEnd" => {
                            fields.remove(&attr("beginIDRef")?);
                        }
                        b"pos"
                            if attr("allowOverlap")? == "1"
                                && attr("treatAsChar")? == "0"
                                && warnings.len() < 32 =>
                        {
                            warnings.push(json!({"code":"CHECK_OVERLAP","section":path}))
                        }
                        _ => {}
                    }
                }
                Event::DocType(_) => return Err("DTD".into()),
                Event::Eof => break,
                _ => {}
            }
            buf.clear();
        }
        if !fields.is_empty() {
            return Err("UNPAIRED_FIELD".into());
        }
    }
    if header
        .root_element()
        .attribute("secCnt")
        .and_then(|s| s.parse::<usize>().ok())
        .is_some_and(|n| n != sections)
    {
        return Err("SECTION_COUNT".into());
    }
    Ok(warnings)
}
