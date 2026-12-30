//! Operator-selected immutable snapshot for native inspection and conservative
//! HWPX edits. All replacement counts are checked before exclusive publication.
use crate::{compose, read_document, structure::Outline, text, Result, MIB};
use quick_xml::{events::Event, name::ResolveResult, NsReader};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const MAX: u64 = 512 * MIB as u64;
const SECTION: usize = 32 * MIB;

pub struct Snapshot {
    file: File,
    format: &'static str,
    size: u64,
    report: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    find: String,
    replace: String,
    expected: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    changes: Vec<Change>,
}

struct Rules {
    changes: Vec<Change>,
    hits: Vec<u32>,
    growth: usize,
}
fn valid(s: &str) -> bool {
    s.len() <= 8192
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{ffff}' | '\u{fffe}'))
}
impl Rules {
    fn parse(args: &str, form: bool) -> Result<Self> {
        if args.len() > 192 * 1024 {
            return Err("limit".into());
        }
        let Patch { mut changes } = serde_json::from_str(args)?;
        if changes.is_empty() || changes.len() > 64 {
            return Err("changes".into());
        }
        for item in &mut changes {
            if item.find.is_empty()
                || item.find.len() > 256
                || !valid(&item.find)
                || !valid(&item.replace)
                || !(1..=100000).contains(&item.expected)
            {
                return Err("change".into());
            }
            if form {
                if item.find.contains(['{', '}']) {
                    return Err("field".into());
                }
                item.find = format!("{{{{{}}}}}", item.find);
            }
        }
        for (i, c) in changes.iter().enumerate() {
            if changes[..i].iter().any(|other| other.find == c.find) {
                return Err("duplicate".into());
            }
        }
        Ok(Self {
            hits: vec![0; changes.len()],
            changes,
            growth: 16 * MIB,
        })
    }
    // Find matches on the original string only. Never run a replacement
    // through another rule. Refuse intersecting spans instead of guessing.
    fn apply(&mut self, raw: &str, out: &mut Vec<u8>) -> Result<bool> {
        if raw.contains('<') {
            return Ok(false);
        }
        let value = quick_xml::escape::unescape(raw)?;
        let mut spans = Vec::new();
        for (i, rule) in self.changes.iter().enumerate() {
            for (start, matched) in value.match_indices(rule.find.as_str()) {
                self.hits[i] += 1;
                if self.hits[i] > rule.expected || spans.len() >= 100000 {
                    return Err("count".into());
                }
                spans.push((start, start + matched.len(), i))
            }
        }
        if spans.is_empty() {
            return Ok(false);
        }
        spans.sort_unstable();
        let mut from = 0;
        for (start, end, i) in spans {
            if start < from {
                return Err("overlap".into());
            }
            out.extend_from_slice(quick_xml::escape::escape(&value[from..start]).as_bytes());
            let insert = quick_xml::escape::escape(&self.changes[i].replace);
            self.growth = self.growth.checked_sub(insert.len()).ok_or("expansion")?;
            out.extend_from_slice(insert.as_bytes());
            from = end;
        }
        out.extend_from_slice(quick_xml::escape::escape(&value[from..]).as_bytes());
        Ok(true)
    }
    fn section(&mut self, xml: &[u8]) -> Result<Vec<u8>> {
        let mut r = NsReader::from_reader(xml);
        let mut start = None;
        let mut from = 0;
        let mut out = Vec::new();
        let mut changed = Vec::new();
        loop {
            let pos = r.buffer_position() as usize;
            match r.read_event()? {
                Event::Start(e) => {
                    let (ns, local) = r.resolver().resolve_element(e.name());
                    if local.as_ref() == b"t"
                        && matches!(ns,ResolveResult::Bound(n) if n.as_ref()==text::PARA)
                    {
                        start = Some(r.buffer_position() as usize);
                    }
                }
                Event::End(e) if e.local_name().as_ref() == b"t" => {
                    let (ns, _) = r.resolver().resolve_element(e.name());
                    if !matches!(ns,ResolveResult::Bound(n) if n.as_ref()==text::PARA) {
                        continue;
                    }
                    if let Some(begin) = start.take() {
                        let old = out.len();
                        // Append the prefix only on a match, even for a long section.
                        changed.clear();
                        if self.apply(std::str::from_utf8(&xml[begin..pos])?, &mut changed)? {
                            if old + (begin - from) + changed.len() > SECTION {
                                return Err("section size".into());
                            }
                            out.extend_from_slice(&xml[from..begin]);
                            out.extend_from_slice(&changed);
                            from = pos;
                        }
                    }
                }
                Event::DocType(_) => return Err("DTD".into()),
                Event::Eof => break,
                _ => {}
            }
        }
        if out.len() + xml.len() - from > SECTION {
            return Err("section size".into());
        }
        out.extend_from_slice(&xml[from..]);
        Ok(out)
    }
}

#[derive(Default)]
struct Preview(Vec<u8>);
impl Write for Preview {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = (4096 - self.0.len()).min(bytes.len());
        self.0.extend_from_slice(&bytes[..n]);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn integrity(file: &mut File, edit: bool) -> Result<()> {
    file.rewind()?;
    let mut package = ZipArchive::new(file)?;
    for i in 0..package.len() {
        let entry = package.by_index(i)?;
        let name = entry.name()?;
        if entry.enclosed_name().is_none() || name.contains(['\\', ':']) || entry.is_symlink() {
            return Err("entry".into());
        }
        let lower = name.to_ascii_lowercase();
        if edit
            && (lower.starts_with("scripts/")
                || lower.starts_with("preview/") && name != "Preview/PrvText.txt"
                || lower.ends_with(".ole"))
        {
            return Err("unsupported edit".into());
        }
        let size = entry.size();
        if io::copy(&mut entry.take(size + 1), &mut io::sink())? != size {
            return Err("member".into());
        }
    }
    Ok(())
}

impl Snapshot {
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err("file".into());
        }
        let mut file = tempfile::tempfile()?;
        let size = io::copy(&mut File::open(path)?.take(MAX + 1), &mut file)?;
        if size > MAX {
            return Err("size".into());
        }
        file.rewind()?;
        let mut magic = [0; 8];
        file.read_exact(&mut magic)?;
        let format = if magic.starts_with(b"PK\x03\x04") {
            "zip"
        } else if magic == [208, 207, 17, 224, 161, 177, 26, 225] {
            "cfb"
        } else {
            "unknown"
        };
        Ok(Self {
            file,
            format,
            size,
            report: None,
        })
    }
    pub fn validate(&mut self) -> Result<Value> {
        if let Some(value) = &self.report {
            return Ok(value.clone());
        }
        self.file.rewind()?;
        let mut outline = Outline::default();
        read_document(self.file.try_clone()?, &mut io::sink(), &mut outline)?;
        let format = if self.format == "zip" {
            integrity(&mut self.file, false)?;
            "hwpx"
        } else {
            "hwp"
        };
        let result = json!({"format":format,"bytes":self.size,"counts":outline.counts,"sections_readable":true,"zip_crc_checked":format=="hwpx"});
        self.report = Some(result.clone());
        Ok(result)
    }
    pub fn edit(&mut self, name: &str, args: &str, path: &Path) -> Result<Value> {
        if self.format != "zip" || args.len() > 24 * MIB {
            return Err("input".into());
        }
        let photo = name == "hwp_replace_image_native";
        let mut rules = if photo {
            None
        } else {
            Some(Rules::parse(args, name == "hwp_fill_form_native")?)
        };
        let mut image_name = String::new();
        if photo {
            #[derive(Deserialize)]
            struct Target {
                id: String,
            }
            let target: Target = serde_json::from_str(args)?;
            if target.id.len() > 64
                || target.id.is_empty()
                || !target
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err("image".into());
            }
            image_name = format!("BinData/{}.png", target.id)
        }
        self.file.rewind()?;
        text::extract(&mut self.file, &mut io::sink())?;
        integrity(&mut self.file, true)?;
        self.file.rewind()?;
        let mut source = ZipArchive::new(&mut self.file)?;
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or("output")?)?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        let compressed =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut replaced = false;
        let mut preview = false;
        for i in 0..source.len() {
            let mut entry = source.by_index(i)?;
            let key = entry.name()?.into_owned();
            if key == "Preview/PrvText.txt" {
                preview = true;
                continue;
            }
            if photo && key == image_name {
                let mut head = [0; 24];
                entry.read_exact(&mut head)?;
                if !head.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
                    return Err("png".into());
                }
                let data = compose::replacement_png(
                    args,
                    u32::from_be_bytes(head[16..20].try_into()?),
                    u32::from_be_bytes(head[20..24].try_into()?),
                )?;
                zip.start_file(
                    key,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                )?;
                zip.write_all(&data)?;
                replaced = true;
            } else if let Some(rule) = rules.as_mut().filter(|_| text::section_name(&key)) {
                if entry.size() > SECTION as u64 {
                    return Err("section size".into());
                }
                let mut xml = Vec::new();
                entry.take(SECTION as u64 + 1).read_to_end(&mut xml)?;
                let changed = rule.section(&xml)?;
                zip.start_file(key, compressed)?;
                zip.write_all(&changed)?;
            } else {
                zip.raw_copy_file(entry)?;
            }
        }
        if photo && !replaced {
            return Err("image".into());
        }
        if let Some(ref rule) = rules {
            if rule
                .changes
                .iter()
                .zip(&rule.hits)
                .any(|(c, n)| c.expected != *n)
            {
                return Err("count".into());
            }
        }
        let file = zip.finish()?;
        if file.metadata()?.len() > MAX {
            return Err("size".into());
        }
        if preview {
            file.rewind()?;
            let mut summary = Preview::default();
            text::extract(&mut *file, &mut summary)?;
            file.rewind()?;
            let mut append = ZipWriter::new_append(&mut *file)?;
            append.start_file("Preview/PrvText.txt", compressed)?;
            let len = std::str::from_utf8(&summary.0).map_or_else(|e| e.valid_up_to(), str::len);
            append.write_all(&summary.0[..len])?;
            append.finish()?;
        }
        let bytes = file.metadata()?.len();
        if bytes > MAX {
            return Err("size".into());
        }
        file.rewind()?;
        text::extract(&mut *file, &mut io::sink())?;
        integrity(file, true)?;
        file.sync_all()?;
        tmp.persist_noclobber(path)?;
        Ok(
            json!({"saved":true,"bytes":bytes,"changes":rules.map(|r|r.hits),"image_replaced":replaced}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacement_spans_are_disjoint_nonrecursive_and_counted() {
        for count in 1..=50 {
            let payload = json!({"changes":[{"find":"가","replace":"나","expected":count},{"find":"나","replace":"<&>","expected":count}]});
            let mut rules = Rules::parse(&payload.to_string(), false).unwrap();
            let mut out = vec![];
            assert!(rules.apply(&"가나".repeat(count), &mut out).unwrap());
            assert_eq!(out, "나&lt;&amp;&gt;".repeat(count).as_bytes());
            assert_eq!(rules.hits, [count as u32, count as u32]);
            assert!(rules.apply("가", &mut out).is_err());
        }
        for second in ["나", "가", "나다", "가나다"] {
            let payload = json!({"changes":[{"find":"가나","replace":"","expected":1},{"find":second,"replace":"다","expected":1}]});
            let mut rules = Rules::parse(&payload.to_string(), false).unwrap();
            assert!(rules.apply("가나다", &mut vec![]).is_err());
        }
    }
}

#[path = "edit_legacy.rs"]
mod legacy_impl;
pub use legacy_impl::legacy;
