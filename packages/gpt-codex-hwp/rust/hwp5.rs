//! HWP 5 DocInfo definitions and embedded picture references.
use crate::{Result, MIB};
use flate2::{Decompress, FlushDecompress, Status};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io::Read};

type Inspection = (Value, Vec<(String, Vec<u8>)>);

fn word(data: &[u8], i: usize) -> Result<u32> {
    super::le(data, i).ok_or_else(|| "short HWP field".into())
}
fn dword(data: &[u8], i: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(i..i + 4).ok_or("short HWP field")?.try_into()?,
    ))
}
fn string(data: &[u8], i: &mut usize) -> Result<String> {
    let n = word(data, *i)? as usize;
    if n > 2048 {
        return Err("HWP name length".into());
    }
    let bytes = data.get(*i + 2..*i + 2 + n * 2).ok_or("short HWP string")?;
    *i += 2 + n * 2;
    Ok(String::from_utf16(
        &bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&s| u16::from_le_bytes(s))
            .collect::<Vec<_>>(),
    )?)
}

// Require the final DEFLATE block. A read decoder alone can accept a
// truncated stream when the last decoded record happens to be complete.
fn read_data(
    input: impl Read,
    compressed: bool,
    limit: usize,
    budget: &mut usize,
) -> Result<Vec<u8>> {
    let limit = limit.min(*budget);
    let mut raw = Vec::new();
    input.take((limit + 1) as u64).read_to_end(&mut raw)?;
    if raw.len() > limit {
        return Err("HWP stream size".into());
    }
    let data = if compressed {
        let mut decoder = Decompress::new(false);
        let mut out = Vec::new();
        let mut block = [0; 32768];
        loop {
            let start = decoder.total_in() as usize;
            let status = decoder.decompress(&raw[start..], &mut block, FlushDecompress::None)?;
            let n = decoder.total_out() as usize - out.len();
            if out.len() + n > limit {
                return Err("HWP expansion".into());
            }
            out.extend_from_slice(&block[..n]);
            if status == Status::StreamEnd {
                break;
            }
            if n == 0 && decoder.total_in() as usize == start {
                return Err("short HWP deflate".into());
            }
        }
        out
    } else {
        raw
    };
    *budget -= data.len();
    Ok(data)
}

fn scan(mut bytes: &[u8], mut visit: impl FnMut(u32, &[u8]) -> Result<()>) -> Result<()> {
    while !bytes.is_empty() {
        let header = dword(bytes, 0)?;
        bytes = &bytes[4..];
        let mut size = header >> 20;
        if size == 4095 {
            size = dword(bytes, 0)?;
            bytes = &bytes[4..];
        }
        let (payload, rest) = bytes
            .split_at_checked(size as usize)
            .ok_or("short HWP record")?;
        visit(header & 1023, payload)?;
        bytes = rest;
    }
    Ok(())
}

struct Embedded {
    storage: u32,
    ext: String,
    compressed: bool,
}
#[derive(Default)]
struct Definitions {
    bins: Vec<Option<Embedded>>,
    faces: Vec<Value>,
    chars: Vec<Value>,
    paras: Vec<Value>,
    styles: Vec<Value>,
    name_bytes: usize,
}
impl Definitions {
    fn record(&mut self, tag: u32, b: &[u8], compressed: bool) -> Result<()> {
        if self.faces.len()
            + self.chars.len()
            + self.paras.len()
            + self.styles.len()
            + self.bins.len()
            > 32768
            || self.name_bytes > 2 * MIB
        {
            return Err("HWP definitions limit".into());
        }
        match tag {
            18 => {
                let flags = word(b, 0)?;
                // The body indexes this record list (one-based), including
                // linked and OLE objects. Storage numbers can differ.
                let entry = if flags & 15 == 1 {
                    let ext = string(b, &mut 4)?.to_ascii_lowercase();
                    if ext.len() > 16 || !ext.bytes().all(|c| c.is_ascii_alphanumeric()) {
                        return Err("HWP binary extension".into());
                    }
                    Some(Embedded {
                        storage: word(b, 2)?,
                        ext,
                        compressed: match (flags >> 4) & 3 {
                            0 => compressed,
                            1 => true,
                            2 => false,
                            _ => return Err("HWP compression".into()),
                        },
                    })
                } else {
                    None
                };
                self.bins.push(entry);
            }
            19 => {
                let name = string(b, &mut 1)?;
                self.name_bytes += name.len();
                self.faces.push(json!({"id":self.faces.len(),"name":name}));
            }
            21 => {
                let flags = dword(b, 46)?;
                let color = dword(b, 52)?;
                let font_ids = (0..7).map(|i| word(b, 2 * i)).collect::<Result<Vec<_>>>()?;
                self.chars.push(json!({"id":self.chars.len(),"font_ids":font_ids,"size_pt":dword(b,42)? as f64/100.0,
                    "bold":flags&2!=0,"italic":flags&1!=0,"underline":(flags>>2)&3,
                    "color":format!("#{:02X}{:02X}{:02X}",color&255,(color>>8)&255,(color>>16)&255)}));
            }
            25 => {
                let flags = dword(b, 0)?;
                self.paras.push(json!({"id":self.paras.len(),"alignment":(flags>>2)&7,
                    "left":dword(b,4)? as i32,"right":dword(b,8)? as i32,"indent":dword(b,12)? as i32,
                    "before":dword(b,16)? as i32,"after":dword(b,20)? as i32,
                    "line_spacing":dword(b,if b.len()>=54 {50}else{24})? as i32}));
            }
            26 => {
                let mut i = 0;
                let name = string(b, &mut i)?;
                let english = string(b, &mut i)?;
                self.name_bytes += name.len() + english.len();
                let kind = word(b, i)?;
                self.styles.push(json!({"id":self.styles.len(),"name":name,"english_name":english,"type":kind&255,
                    "next_style_id":kind>>8,"para_shape_id":word(b,i+4)?,"char_shape_id":word(b,i+6)?}));
            }
            _ => {}
        }
        Ok(())
    }
}

pub(crate) fn inspect_hwp5(file: File, extract: bool) -> Result<Inspection> {
    if file.metadata()?.len() > 512 * MIB as u64 {
        return Err("HWP file size".into());
    }
    let mut ole = cfb::CompoundFile::open(file)?;
    let (flags, sections) = super::document(&mut ole)?;
    let compressed = flags & 1 != 0;
    let mut budget = 512 * MIB;
    let mut defs = Definitions::default();
    scan(
        &read_data(
            ole.open_stream("/DocInfo")?,
            compressed,
            32 * MIB,
            &mut budget,
        )?,
        |tag, b| defs.record(tag, b, compressed),
    )?;
    let mut refs = BTreeMap::<u32, Vec<usize>>::new();
    let mut count = 0;
    let mut usage = BTreeMap::<u8, usize>::new();
    for &section in &sections {
        let stream = ole.open_stream(format!("/BodyText/Section{section}"))?;
        scan(
            &read_data(stream, compressed, 128 * MIB, &mut budget)?,
            |tag, b| {
                if tag == 85 {
                    count += 1;
                    if count > 100000 {
                        return Err("HWP picture count".into());
                    }
                    // Border, four points, crop rectangle, inner margins,
                    // brightness, contrast and effect precede the WORD reference.
                    refs.entry(word(b, 71)?).or_default().push(section);
                } else if tag == 66 && b.len() >= 11 {
                    *usage.entry(b[10]).or_default() += 1;
                }
                Ok(())
            },
        )?;
    }
    let mut files = Vec::new();
    let mut pictures = Vec::new();
    let mut assets = BTreeMap::new();
    let mut image_budget = budget.min(128 * MIB);
    for (id, locations) in refs {
        let mut info = json!({"bin_data_id":id,"references":locations.len(),"sections":locations});
        if let Some(Some(bin)) = defs
            .bins
            .get(id.saturating_sub(1) as usize)
            .filter(|_| id != 0)
        {
            let path = format!("/BinData/BIN{:04X}.{}", bin.storage, bin.ext);
            info["storage_id"] = json!(bin.storage);
            info["compressed"] = json!(bin.compressed);
            if !assets.contains_key(&path) {
                let asset = if ole.is_stream(&path) {
                    let bytes = read_data(
                        ole.open_stream(&path)?,
                        bin.compressed,
                        32 * MIB,
                        &mut image_budget,
                    )?;
                    let ext = match image::guess_format(&bytes) {
                        Ok(image::ImageFormat::Png) => Some("png"),
                        Ok(image::ImageFormat::Jpeg) => Some("jpg"),
                        Ok(image::ImageFormat::Bmp) => Some("bmp"),
                        Ok(image::ImageFormat::Gif) => Some("gif"),
                        Ok(image::ImageFormat::Tiff) => Some("tif"),
                        Ok(image::ImageFormat::WebP) => Some("webp"),
                        _ => None,
                    };
                    if let Some(ext) = ext {
                        let name = format!("image{id}.{ext}");
                        let meta = json!({"name":name,"bytes":bytes.len(),"sha256":format!("{:x}",Sha256::digest(&bytes)),"status":"embedded"});
                        if extract {
                            files.push((name, bytes))
                        }
                        meta
                    } else {
                        json!({"status":"unsupported"})
                    }
                } else {
                    json!({"status":"missing"})
                };
                assets.insert(path.clone(), asset);
            }
            info.as_object_mut()
                .unwrap()
                .extend(assets[&path].as_object().unwrap().clone());
        } else {
            info["status"] = json!(if id == 0 || id as usize > defs.bins.len() {
                "unresolved"
            } else {
                "linked_or_storage"
            })
        }
        pictures.push(info);
    }
    Ok((
        json!({"format":"hwp5","compressed":compressed,"sections":sections.len(),"styles":defs.styles,
        "fonts":defs.faces,"char_shapes":defs.chars,"para_shapes":defs.paras,"style_usage":usage,
        "pictures":pictures,"picture_count":count}),
        files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};
    fn compressed(data: &[u8]) -> Result<Vec<u8>> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(data)?;
        Ok(encoder.finish()?)
    }
    fn add(buf: &mut Vec<u8>, tag: u32, data: &[u8]) {
        buf.extend((tag | ((data.len() as u32) << 20)).to_le_bytes());
        buf.extend(data);
    }
    #[test]
    fn expansion_and_truncation() -> Result<()> {
        let bytes = compressed(&[0; 65536])?;
        let mut budget = 65536;
        assert!(read_data(bytes.as_slice(), true, 65535, &mut budget).is_err());
        assert!(read_data(&bytes[..bytes.len() - 1], true, 65536, &mut budget).is_err());
        assert_eq!(
            read_data(bytes.as_slice(), true, 65536, &mut budget)?.len(),
            65536
        );
        assert_eq!(budget, 0);
        assert!(scan(&[85, 0, 16, 0], |_, _| Ok(())).is_err());
        Ok(())
    }
    #[test]
    fn referenced_picture_and_style() -> Result<()> {
        let mut file = tempfile::tempfile()?;
        let mut ole = cfb::CompoundFile::create(file.try_clone()?)?;
        let mut header = [0; 256];
        header[..17].copy_from_slice(b"HWP Document File");
        header[35] = 5;
        header[36] = 1;
        ole.create_stream("/FileHeader")?.write_all(&header)?;
        let mut doc = Vec::new();
        add(&mut doc, 18, &[0, 0]);
        add(
            &mut doc,
            18,
            &[1, 0, 10, 0, 3, 0, b'p', 0, b'n', 0, b'g', 0],
        );
        let mut style = vec![1, 0];
        style.extend(('가' as u16).to_le_bytes());
        style.extend([0; 12]);
        add(&mut doc, 26, &style);
        ole.create_stream("/DocInfo")?
            .write_all(&compressed(&doc)?)?;
        let mut body = Vec::new();
        let mut pic = [0; 73];
        pic[71] = 2;
        add(&mut body, 85, &pic);
        add(&mut body, 85, &pic);
        ole.create_storage("/BodyText")?;
        ole.create_stream("/BodyText/Section0")?
            .write_all(&compressed(&body)?)?;
        ole.create_storage("/BinData")?;
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 1, 1);
            encoder.set_color(png::ColorType::Grayscale);
            let mut writer = encoder.write_header()?;
            writer.write_image_data(&[42])?;
            writer.finish()?;
        }
        ole.create_stream("/BinData/BIN000A.png")?
            .write_all(&compressed(&png)?)?;
        drop(ole);
        file.rewind()?;
        let (meta, files) = inspect_hwp5(file, true)?;
        assert_eq!(meta["styles"][0]["name"], "가");
        assert_eq!(meta["pictures"][0]["references"], 2);
        assert_eq!(files, vec![("image2.png".to_owned(), png)]);
        Ok(())
    }
}
