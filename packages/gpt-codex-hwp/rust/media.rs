//! Untrusted inline pictures. Decode and re-encode one at a time, retaining
//! neither metadata nor the original compressed payload in the document.
use super::{Image, Result, Section, MIB};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{
    codecs::{
        bmp::BmpDecoder,
        jpeg::{JpegDecoder, JpegEncoder},
        png::PngDecoder,
    },
    DynamicImage, ImageDecoder, Limits,
};
use serde::Deserialize;
use std::io::{Cursor, Write};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub id: String,
    pub width_mm: Option<f64>,
    png_base64: Option<String>,
    jpeg_base64: Option<String>,
    bmp_base64: Option<String>,
    encoding: Option<String>,
}

impl Source {
    pub fn jpeg(&self) -> Result<bool> {
        match (&self.jpeg_base64, &self.png_base64, &self.bmp_base64) {
            (Some(_), None, None) | (None, Some(_), None) | (None, None, Some(_)) => {
                match self.encoding.as_deref() {
                    Some("jpeg") if self.jpeg_base64.is_some() => Ok(true),
                    None | Some("png") => Ok(false),
                    _ => Err("image format".into()),
                }
            }
            _ => Err("image format".into()),
        }
    }

    pub fn encode(
        self,
        target: impl Write,
        img: &mut Image,
        budget: usize,
        pixels: &mut u32,
    ) -> Result<usize> {
        let jpeg_input = self.jpeg_base64.is_some();
        let bmp = self.bmp_base64.is_some();
        let encoded = self
            .png_base64
            .or(self.jpeg_base64)
            .or(self.bmp_base64)
            .ok_or("image")?;
        let data = STANDARD.decode(encoded).map_err(|_| "base64")?;
        if bmp {
            return bitmap(data, target, img, budget, pixels);
        }
        let end: &[u8] = if jpeg_input {
            b"\xff\xd9"
        } else {
            b"\0\0\0\0IEND\xaeB\x60\x82"
        };
        if !data.ends_with(end) {
            return Err("image boundary".into());
        }
        let buf = Cursor::new(data);
        let limits = image_limits();
        let decoded = if jpeg_input {
            let mut decoder = JpegDecoder::new(buf)?;
            decoder.set_limits(limits)?;
            decode(decoder, pixels)?
        } else {
            let decoder = PngDecoder::with_limits(buf, limits)?;
            if decoder.is_apng()? {
                return Err("animation".into());
            }
            decode(decoder, pixels)?
        };
        encode(decoded, target, img, budget)
    }
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(10000);
    limits.max_image_height = Some(10000);
    limits.max_alloc = Some(160_000_000);
    limits
}

pub(super) fn bitmap(
    data: Vec<u8>,
    target: impl Write,
    img: &mut Image,
    budget: usize,
    pixels: &mut u32,
) -> Result<usize> {
    if !data.starts_with(b"BM") {
        return Err("bitmap".into());
    }
    let mut decoder = BmpDecoder::new(Cursor::new(data))?;
    decoder.set_limits(image_limits())?;
    encode(decode(decoder, pixels)?, target, img, budget)
}

fn encode(
    decoded: DynamicImage,
    target: impl Write,
    img: &mut Image,
    budget: usize,
) -> Result<usize> {
    img.w = decoded.width();
    img.h = decoded.height();
    let cap = budget.min(25 * MIB);
    let mut out = Section {
        target,
        remaining: cap,
    };
    if img.jpeg {
        JpegEncoder::new_with_quality(&mut out, 90).encode_image(&decoded)?;
    } else {
        let (color, pixels) = if decoded.color().has_alpha() {
            (png::ColorType::Rgba, decoded.into_rgba8().into_raw())
        } else {
            (png::ColorType::Rgb, decoded.into_rgb8().into_raw())
        };
        // Require an explicit IEND write. An encoder finalized only by
        // Drop can hide a failed final write at the byte budget.
        let mut png = png::Encoder::new(&mut out, img.w, img.h);
        png.set_color(color);
        png.set_compression(png::Compression::Fast);
        png.set_filter(png::Filter::Adaptive);
        let mut writer = png.write_header()?;
        writer.write_image_data(&pixels)?;
        writer.finish()?;
    }
    out.flush()?;
    Ok(cap - out.remaining)
}

fn decode(mut decoder: impl ImageDecoder, pixels: &mut u32) -> Result<DynamicImage> {
    let (w, h) = decoder.dimensions();
    if !(1..=10000).contains(&w)
        || !(1..=10000).contains(&h)
        || w * h > 40_000_000
        || decoder.total_bytes() > 160_000_000
    {
        return Err("dimensions".into());
    }
    *pixels = pixels.checked_sub(w * h).ok_or("pixel budget")?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

#[test]
fn exact_byte_and_pixel_budgets_for_every_aspect_ratio() {
    use image::{codecs::png::PngEncoder, ImageEncoder};
    for (w, h) in [(1, 1), (1, 31), (33, 1), (16, 16), (99, 2)] {
        let bytes: Vec<_> = (0..w * h * 4).map(|n| (n * 73) as u8).collect();
        let mut source = vec![];
        PngEncoder::new(&mut source)
            .write_image(&bytes, w, h, image::ExtendedColorType::Rgba8)
            .unwrap();
        let encode = |cap, remaining: &mut u32, out: &mut Vec<u8>| {
            let mut img = Image {
                w: 0,
                h: 0,
                jpeg: false,
            };
            let s = Source {
                id: "p".into(),
                width_mm: None,
                png_base64: Some(STANDARD.encode(&source)),
                jpeg_base64: None,
                bmp_base64: None,
                encoding: None,
            };
            s.encode(out, &mut img, cap, remaining)
        };
        let mut out = vec![];
        let mut pixels = w * h;
        let size = encode(MIB, &mut pixels, &mut out).unwrap();
        assert_eq!(pixels, 0);
        assert_eq!(size, out.len());
        assert_eq!(
            image::load_from_memory(&out).unwrap().into_rgba8().as_raw(),
            &bytes
        );
        assert!(encode(size, &mut (w * h - 1), &mut vec![]).is_err());
        for missing in 1..=16 {
            assert!(encode(size - missing, &mut (w * h), &mut vec![]).is_err());
        }
        assert_eq!(encode(size, &mut (w * h), &mut vec![]).unwrap(), size);
    }
}

pub(super) fn normalize_png(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut img = Image {
        w: 0,
        h: 0,
        jpeg: false,
    };
    let mut pixels = 40_000_000;
    let mut output = Vec::new();
    if bytes.starts_with(b"BM") {
        bitmap(bytes.to_vec(), &mut output, &mut img, 25 * MIB, &mut pixels)?;
        return Ok(output);
    }
    let decoded = if bytes.starts_with(b"\xff\xd8") && bytes.ends_with(b"\xff\xd9") {
        let mut dec = JpegDecoder::new(Cursor::new(bytes))?;
        dec.set_limits(image_limits())?;
        decode(dec, &mut pixels)?
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
    {
        let dec = PngDecoder::with_limits(Cursor::new(bytes), image_limits())?;
        if dec.is_apng()? {
            return Err("animation".into());
        }
        decode(dec, &mut pixels)?
    } else {
        return Err("image format".into());
    };
    encode(decoded, &mut output, &mut img, 25 * MIB)?;
    Ok(output)
}
