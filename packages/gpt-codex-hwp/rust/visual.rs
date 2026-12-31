//! In-memory, static SVG assets. All paths are opaque response metadata.
use crate::Result;
use resvg::{
    tiny_skia,
    usvg::{
        self,
        roxmltree::{Document, Node, ParsingOptions},
    },
};
use serde_json::{json, Value};
use std::{
    fmt::Write,
    sync::{Arc, OnceLock},
};

#[path = "visual_font.rs"]
mod visual_font;
#[path = "visual_preview.rs"]
mod visual_preview;
pub use visual_preview::preview;

const NS: &str = "http://www.w3.org/2000/svg";
const MAX_SVG: usize = 1_000_000;
const UNSAFE: &str = "UNSAFE_SVG";
const INVALID: &str = "INVALID_SVG_SPEC";

fn required<'a>(v: &'a Value, field: &str) -> Result<&'a str> {
    Ok(v[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("invalid visual arguments")?)
}

fn escape(s: &str) -> std::borrow::Cow<'_, str> {
    quick_xml::escape::escape(s)
}

fn number(n: f64) -> String {
    let s = format!("{n:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn bounded(v: &Value, min: f64, max: f64) -> Result<String> {
    Ok(number(
        v.as_f64()
            .filter(|n| (min..=max).contains(n))
            .ok_or(INVALID)?,
    ))
}

fn paint(v: &Value) -> Result<&str> {
    let s = v
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or(INVALID)?;
    let lower = s.to_ascii_lowercase();
    if s.bytes().all(|b| b.is_ascii_alphabetic())
        || s.strip_prefix('#')
            .is_some_and(|h| (3..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()))
        || lower
            .strip_prefix("rgb(")
            .or_else(|| lower.strip_prefix("rgba("))
            .and_then(|s| s.strip_suffix(')'))
            .is_some_and(|s| {
                !s.is_empty()
                    && s.bytes().all(|b| {
                        b.is_ascii_digit() || b.is_ascii_whitespace() || b".,%".contains(&b)
                    })
            })
    {
        Ok(s)
    } else {
        Err(INVALID.into())
    }
}

fn shape(s: &mut String, v: &Value) -> Result<()> {
    let kind = v["type"].as_str().ok_or(INVALID)?;
    let coords: &[&str] = match kind {
        "line" => &["x1", "y1", "x2", "y2"],
        "rect" | "text" => &["x", "y"],
        "circle" | "ellipse" => &["cx", "cy"],
        "path" | "polyline" => &[],
        _ => return Err(INVALID.into()),
    };
    write!(s, "<{kind}")?;
    for &k in coords {
        write!(s, " {k}=\"{}\"", bounded(&v[k], -100_000., 100_000.)?)?;
    }
    let sizes: &[&str] = match kind {
        "rect" if v.get("rx").is_some() => &["width", "height", "rx"],
        "rect" => &["width", "height"],
        "circle" => &["r"],
        "ellipse" => &["rx", "ry"],
        _ => &[],
    };
    for &k in sizes {
        write!(s, " {k}=\"{}\"", bounded(&v[k], 0.000001, 100_000.)?)?;
    }
    if kind == "text" {
        let font = bounded(v.get("fontSize").unwrap_or(&json!(16)), 0.000001, 100_000.)?;
        let anchor = match v.get("textAnchor") {
            None => "start",
            Some(a) => a
                .as_str()
                .filter(|a| matches!(*a, "start" | "middle" | "end"))
                .ok_or(INVALID)?,
        };
        write!(s, " font-size=\"{font}\" text-anchor=\"{anchor}\"")?;
    } else if matches!(kind, "path" | "polyline") {
        let k = if kind == "path" { "d" } else { "points" };
        let data = v[k]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 100_000)
            .ok_or(INVALID)?;
        if !data.bytes().all(|b| {
            b.is_ascii_whitespace()
                || b.is_ascii_digit()
                || b"eE+.,-".contains(&b)
                || (k == "d" && b"MmLlHhVvCcSsQqTtAaZz".contains(&b))
        }) {
            return Err(INVALID.into());
        }
        write!(s, " {k}=\"{data}\"")?;
    }
    for k in ["fill", "stroke"] {
        if let Some(p) = v.get(k) {
            write!(s, " {k}=\"{}\"", paint(p)?)?;
        }
    }
    if let Some(n) = v.get("strokeWidth") {
        write!(s, " stroke-width=\"{}\"", bounded(n, 0.000001, 100_000.)?)?;
    }
    if let Some(n) = v.get("opacity") {
        write!(s, " opacity=\"{}\"", bounded(n, 0., 1.)?)?;
    }
    if kind == "text" {
        let text = v["text"]
            .as_str()
            .filter(|s| s.encode_utf16().count() <= 10_000)
            .ok_or(INVALID)?;
        write!(s, ">{}</text>", escape(text))?;
    } else {
        s.push_str("/>");
    }
    Ok(())
}

fn structured(v: &Value) -> Result<String> {
    let width = bounded(&v["width"], 1., 4096.)?;
    let height = bounded(&v["height"], 1., 4096.)?;
    let view = if let Some(view) = v.get("viewBox") {
        let mut parts = view.as_str().ok_or(INVALID)?.split_whitespace();
        let mut values = Vec::new();
        for i in 0..4 {
            let n = parts
                .next()
                .and_then(|p| p.parse::<f64>().ok())
                .filter(|n| n.is_finite() && (i < 2 || *n >= 0.000001))
                .ok_or(INVALID)?;
            values.push(number(n));
        }
        if parts.next().is_some() {
            return Err(INVALID.into());
        }
        values.join(" ")
    } else {
        format!("0 0 {width} {height}")
    };
    let mut s = format!(r#"<svg xmlns="{NS}" width="{width}" height="{height}" viewBox="{view}">"#);
    if let Some(p) = v.get("background") {
        write!(
            s,
            r#"<rect x="0" y="0" width="100%" height="100%" fill="{}"/>"#,
            paint(p)?
        )?;
    }
    if let Some(elements) = v.get("elements") {
        for item in elements
            .as_array()
            .filter(|a| a.len() <= 1000)
            .ok_or(INVALID)?
        {
            shape(&mut s, item)?;
            if s.len() > MAX_SVG {
                return Err(UNSAFE.into());
            }
        }
    }
    s.push_str("</svg>");
    Ok(s)
}

fn vocabulary(tag: &str) -> Result<&'static str> {
    Ok(match tag {
        "svg" => "width height viewBox preserveAspectRatio",
        "g" | "title" | "desc" => "",
        "rect" => "x y width height rx ry",
        "circle" => "cx cy r",
        "ellipse" => "cx cy rx ry",
        "line" => "x1 y1 x2 y2",
        "text" | "tspan" => {
            "x y dx dy font-size font-family font-weight font-style text-anchor dominant-baseline"
        }
        "path" => "d pathLength",
        "polyline" | "polygon" => "points pathLength",
        _ => return Err(UNSAFE.into()),
    })
}

const GLOBAL: &str = "id class transform fill stroke stroke-width opacity fill-opacity stroke-opacity stroke-linecap stroke-linejoin stroke-dasharray stroke-dashoffset vector-effect";

// Re-emit decoded XML from an allowlist. No raw declaration, qualified name,
// namespace alias, stylesheet or entity declaration survives this boundary.
fn sanitize(input: &str) -> Result<String> {
    if input.len() > MAX_SVG || input.contains("<!") {
        return Err(UNSAFE.into());
    }
    let doc = Document::parse_with_options(
        input,
        ParsingOptions {
            nodes_limit: 10_000,
            ..Default::default()
        },
    )
    .map_err(|_| UNSAFE)?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err(UNSAFE.into());
    }
    for key in ["width", "height"] {
        let dim = root.attribute(key).ok_or(UNSAFE)?;
        let raw = dim.strip_suffix("px").unwrap_or(dim);
        if !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.')
            || !raw
                .parse::<f64>()
                .is_ok_and(|n| (1.0..=4096.0).contains(&n))
        {
            return Err(UNSAFE.into());
        }
    }
    let mut s = String::new();
    for child in doc.root().children() {
        emit(child, &mut s, 1, &mut 0)?;
    }
    Ok(s)
}

fn emit(n: Node<'_, '_>, s: &mut String, depth: usize, text_bytes: &mut usize) -> Result<()> {
    if n.is_element() {
        let tag = n.tag_name().name();
        if depth > 32
            || n.namespaces()
                .any(|ns| ns.name().is_some() || ns.uri() != NS)
            || n.tag_name().namespace().is_some_and(|ns| ns != NS)
        {
            return Err(UNSAFE.into());
        }
        let local = vocabulary(tag)?;
        write!(s, "<{tag}")?;
        if depth == 1 {
            write!(s, " xmlns=\"{NS}\"")?;
        }
        for a in n.attributes() {
            let name = a.name();
            let value = a.value();
            if a.namespace().is_some()
                || !GLOBAL
                    .split_whitespace()
                    .chain(local.split_whitespace())
                    .any(|k| k == name)
                || value.len() > 100_000
                || value.contains([':', '\\'])
                || value.contains("//")
                || value.contains("/*")
                || value
                    .split_whitespace()
                    .collect::<String>()
                    .to_ascii_lowercase()
                    .contains("url(")
            {
                return Err(UNSAFE.into());
            }
            write!(s, " {name}=\"{}\"", escape(value))?;
        }
        s.push('>');
        for child in n.children() {
            emit(child, s, depth + 1, text_bytes)?;
        }
        write!(s, "</{tag}>")?;
    } else if n.is_text() {
        let text = n.text().unwrap_or("");
        *text_bytes += text.len();
        if *text_bytes > 128_000 {
            return Err(UNSAFE.into());
        }
        s.push_str(&escape(text));
    } else {
        return Err(UNSAFE.into());
    }
    if s.len() > MAX_SVG {
        return Err(UNSAFE.into());
    }
    Ok(())
}
fn system_fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            #[cfg(windows)]
            {
                for root in [r"C:\Program Files (x86)\Hnc", r"C:\Program Files\Hnc"] {
                    let base = std::path::Path::new(root);
                    if !base.is_dir() {
                        continue;
                    }
                    let utils = base.join("HncUtils");
                    if utils.is_dir() {
                        db.load_fonts_dir(&utils);
                    }
                    if let Ok(entries) = std::fs::read_dir(base) {
                        for entry in entries.flatten().take(32) {
                            let path = entry.path();
                            if !path.is_dir() {
                                continue;
                            }
                            if let Ok(subs) = std::fs::read_dir(&path) {
                                for sub in subs.flatten().take(32) {
                                    let ttf = sub.path().join("Shared").join("TTF");
                                    if ttf.is_dir() {
                                        db.load_fonts_dir(&ttf);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            fn pick<'a>(db: &usvg::fontdb::Database, candidates: &[&'a str]) -> Option<&'a str> {
                candidates.iter().copied().find(|name| {
                    db.faces()
                        .any(|f| f.families.iter().any(|(n, _)| n.as_str() == *name))
                })
            }
            if let Some(name) = pick(
                &db,
                &[
                    "Malgun Gothic",
                    "맑은 고딕",
                    "Noto Sans CJK KR",
                    "Noto Sans KR",
                    "NanumGothic",
                    "나눔고딕",
                    "NanumBarunGothic",
                    "UnDotum",
                    "Apple SD Gothic Neo",
                    "Baekmuk Dotum",
                    "WenQuanYi Zen Hei",
                    "DejaVu Sans",
                    "Liberation Sans",
                    "Arial",
                ],
            ) {
                db.set_sans_serif_family(name);
            }
            if let Some(name) = pick(
                &db,
                &[
                    "Batang",
                    "바탕",
                    "함초롬바탕",
                    "Noto Serif CJK KR",
                    "Noto Serif KR",
                    "NanumMyeongjo",
                    "나눔명조",
                    "UnBatang",
                    "AppleMyungjo",
                    "Baekmuk Batang",
                    "DejaVu Serif",
                    "Liberation Serif",
                    "Times New Roman",
                ],
            ) {
                db.set_serif_family(name);
            }
            if let Some(name) = pick(
                &db,
                &[
                    "D2Coding",
                    "Noto Sans Mono CJK KR",
                    "NanumGothicCoding",
                    "Consolas",
                    "DejaVu Sans Mono",
                    "Liberation Mono",
                    "Courier New",
                ],
            ) {
                db.set_monospace_family(name);
            }
            Arc::new(db)
        })
        .clone()
}
fn parse(svg: &str) -> Result<usvg::Tree> {
    let mut opts = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    if svg.contains("<text") {
        opts.fontdb = system_fonts();
        opts.font_family = opts
            .fontdb
            .family_name(&usvg::fontdb::Family::SansSerif)
            .to_owned();
    }
    let tree = usvg::Tree::from_str(svg, &opts).map_err(|_| UNSAFE)?;
    check_layers(tree.root(), &mut 40_000_000, &mut 256_000_000)?;
    Ok(tree)
}

// A small viewport alone does not bound allocation. Opacity and clipping
// can create intermediate surfaces much larger than the visible canvas.
fn check_layers(group: &usvg::Group, layers: &mut u64, paint: &mut u64) -> Result<()> {
    if group.should_isolate() {
        let b = group.abs_layer_bounding_box();
        let pixels = (b.width().ceil() as u64)
            .saturating_add(4)
            .saturating_mul((b.height().ceil() as u64).saturating_add(4));
        *layers = layers.checked_sub(pixels).ok_or(UNSAFE)?;
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => check_layers(g, layers, paint)?,
            usvg::Node::Text(t) => check_layers(t.flattened(), layers, paint)?,
            usvg::Node::Image(_) => return Err(UNSAFE.into()),
            usvg::Node::Path(p) => {
                let b = p.abs_stroke_bounding_box();
                let pixels =
                    (b.width().ceil().min(4096.) as u64) * (b.height().ceil().min(4096.) as u64);
                *paint = paint.checked_sub(pixels).ok_or(UNSAFE)?;
            }
        }
    }
    Ok(())
}

fn png(tree: &usvg::Tree) -> Result<Vec<u8>> {
    let size = tree.size().to_int_size();
    if size.width() > 4096 || size.height() > 4096 {
        return Err(UNSAFE.into());
    }
    let mut pix = tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("PNG_RENDER_FAILED")?;
    resvg::render(tree, tiny_skia::Transform::identity(), &mut pix.as_mut());
    let data = pix.encode_png()?;
    if data.len() > 25 * crate::MIB {
        return Err("PNG_RENDER_FAILED".into());
    }
    Ok(data)
}

pub fn rasterize(svg: &[u8]) -> Result<Vec<u8>> {
    let clean = sanitize(std::str::from_utf8(svg).map_err(|_| UNSAFE)?)?;
    png(&parse(&clean)?)
}

pub fn asset(args: &Value) -> Result<(Vec<u8>, Option<Vec<u8>>, Value)> {
    let output = required(args, "output_svg_path")?;
    let raw = required(args, "prompt_or_spec")?;
    if raw.len() > MAX_SVG {
        return Err(UNSAFE.into());
    }
    let input = raw.trim().trim_start_matches('\u{feff}').trim();
    let svg = if input.starts_with('<') {
        sanitize(input)?
    } else {
        sanitize(&structured(
            &serde_json::from_str(input).map_err(|_| INVALID)?,
        )?)?
    };
    let tree = parse(&svg)?;
    let mut result = json!({"svg_path":output,"warnings":[]});
    let mut bytes = None;
    if args.get("output_png_path").is_some() {
        let path = required(args, "output_png_path")?;
        match png(&tree) {
            Ok(p) => {
                bytes = Some(p);
                result["png_path"] = json!(path);
            }
            Err(e) => result["warnings"] = json!([format!("PNG rendering failed: {e}")]),
        }
    }
    Ok((svg.into_bytes(), bytes, result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_asset_and_actual_png() -> Result<()> {
        let args = json!({"prompt_or_spec":r#"<svg width="9px" height="6"><rect width="9" height="6" fill="red"/></svg>"#,
            "output_svg_path":"asset.svg","output_png_path":"asset.png"});
        let (svg, png, meta) = asset(&args)?;
        assert!(std::str::from_utf8(&svg)?.starts_with("<svg xmlns="));
        let png = png.unwrap();
        let pixels = image::load_from_memory(&png)?.to_rgba8();
        assert_eq!(pixels.dimensions(), (9, 6));
        assert_eq!(pixels.get_pixel(3, 3).0, [255, 0, 0, 255]);
        assert_eq!(meta["png_path"], "asset.png");
        assert_eq!(png, rasterize(&svg)?);
        Ok(())
    }

    #[test]
    fn structured_spec_escapes_text_and_limits_paint() -> Result<()> {
        let mut spec = json!({"width":100,"height":60,"background":"#fff","elements":[
            {"type":"text","x":10,"y":20,"text":"매출 <증가> & 안전","textAnchor":"middle"},
            {"type":"path","d":"M0 0 L1 2","strokeWidth":2,"opacity":0.5}]});
        let s = sanitize(&structured(&spec)?)?;
        assert!(s.contains("매출 &lt;증가&gt; &amp; 안전"));
        assert!(s.contains("stroke-width=\"2\""));
        spec["elements"][1]["stroke"] = json!("url(#ref)");
        assert!(structured(&spec).is_err());
        Ok(())
    }

    #[test]
    fn reject_external_active_and_oversize_svg() {
        for bad in [
            r#"<script/>"#,
            r#"<image href="file:///x"/>"#,
            r#"<g onload="x"/>"#,
            r#"<g fill="u&#114;l(&#35;x)"/>"#,
            r#"<g stroke="javas&#99;ript:x"/>"#,
            r#"<g xmlns:q="urn:x" q:id="y"/>"#,
            r#"<style/>"#,
            "<?test x?>",
            "<![CDATA[x]]>",
        ] {
            let s = format!("<svg width='2' height='2'>{bad}</svg>");
            assert!(rasterize(s.as_bytes()).is_err(), "{bad}");
        }
        assert!(rasterize(b"<!DOCTYPE svg><svg width='2' height='2'/>").is_err());
        assert!(rasterize(b"<svg width='4097' height='2'/>").is_err());
        assert!(rasterize(&vec![b' '; MAX_SVG + 1]).is_err());
    }
}
