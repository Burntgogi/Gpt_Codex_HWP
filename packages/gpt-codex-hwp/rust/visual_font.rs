//! Shared font resolution, caching, and direct `rustybuzz` run shaping.
//! Shares `super::system_fonts()` with `usvg`/`resvg` so layout measurement
//! and SVG rendering select the exact same installed font faces and shaper.
use resvg::usvg::fontdb::{self, Database, Family, Query, Style as FaceStyle, Weight};
use std::{collections::HashMap, fmt::Write};

pub(super) const FALLBACK_COUNT: usize = 15;

pub(super) const FALLBACK_FAMILIES: [Family<'static>; FALLBACK_COUNT] = [
    Family::SansSerif,
    Family::Name("함초롬바탕"),
    Family::Name("Segoe UI Symbol"),
    Family::Name("Gulim"),
    Family::Name("Batang"),
    Family::Name("Cambria Math"),
    Family::Name("Arial Unicode MS"),
    Family::Name("Noto Sans CJK KR"),
    Family::Name("Noto Serif CJK KR"),
    Family::Name("NanumGothic"),
    Family::Name("NanumMyeongjo"),
    Family::Name("UnDotum"),
    Family::Name("Noto Sans Symbols2"),
    Family::Name("Noto Sans Math"),
    Family::Name("DejaVu Sans"),
];

pub(super) fn fallback_svg_family(slot: u8) -> Option<&'static str> {
    match slot {
        2 => Some("함초롬바탕"),
        3 => Some("Segoe UI Symbol"),
        4 => Some("Gulim"),
        5 => Some("Batang"),
        6 => Some("Cambria Math"),
        7 => Some("Arial Unicode MS"),
        8 => Some("Noto Sans CJK KR"),
        9 => Some("Noto Serif CJK KR"),
        10 => Some("NanumGothic"),
        11 => Some("NanumMyeongjo"),
        12 => Some("UnDotum"),
        13 => Some("Noto Sans Symbols2"),
        14 => Some("Noto Sans Math"),
        15 => Some("DejaVu Sans"),
        _ => None,
    }
}

pub(super) fn font_aliases(name: &str) -> &'static [&'static str] {
    match name {
        "한양신명조" | "신명조" | "휴먼명조" => &[
            "HY신명조",
            "함초롬바탕",
            "바탕",
            "Batang",
            "Noto Serif CJK KR",
            "NanumMyeongjo",
        ],
        "HY신명조" | "한양견명조" | "HY견명조" | "명조" => &[
            "함초롬바탕",
            "바탕",
            "Batang",
            "Noto Serif CJK KR",
            "NanumMyeongjo",
        ],
        "한컴바탕" | "함초롬바탕" => &[
            "함초롬바탕",
            "바탕",
            "Batang",
            "Noto Serif CJK KR",
            "NanumMyeongjo",
        ],
        "바탕" | "바탕체" | "궁서" | "궁서체" => {
            &["Batang", "Noto Serif CJK KR", "NanumMyeongjo", "UnBatang"]
        }
        "한양중고딕" | "휴먼고딕" => &[
            "HY중고딕",
            "함초롬돋움",
            "돋움",
            "Dotum",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "NanumGothic",
        ],
        "HY중고딕" | "한컴돋움" | "함초롬돋움" => &[
            "함초롬돋움",
            "돋움",
            "Dotum",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "NanumGothic",
        ],
        "한양견고딕" | "HY견고딕" | "고딕" | "산세리프" => &[
            "HY견고딕",
            "맑은 고딕",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "NanumGothic",
        ],
        "맑은 고딕" | "Malgun Gothic" | "돋움" | "돋움체" | "굴림" | "굴림체" => &[
            "Malgun Gothic",
            "Dotum",
            "Gulim",
            "Noto Sans CJK KR",
            "NanumGothic",
            "UnDotum",
        ],
        "HCI Poppy" | "HCI Hollyhock" => &[
            "Times New Roman",
            "함초롬바탕",
            "Noto Serif",
            "Liberation Serif",
            "DejaVu Serif",
        ],
        _ if name.contains("윤명조") || name.contains("나눔명조") => &[
            "바탕",
            "Batang",
            "함초롬바탕",
            "Noto Serif CJK KR",
            "NanumMyeongjo",
        ],
        _ if name.contains("윤고딕") || name.contains("나눔고딕") => &[
            "한컴 윤고딕 230",
            "맑은 고딕",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "NanumGothic",
        ],
        _ => &[],
    }
}

pub(super) fn svg_font_family(name: &str) -> String {
    let aliases = font_aliases(name);
    if aliases.is_empty() {
        name.to_owned()
    } else {
        let mut s = String::from(name);
        for a in aliases {
            s.push_str(", ");
            s.push_str(a);
        }
        s
    }
}

pub(super) fn query_font_id(
    db: &Database,
    name: &str,
    weight: Weight,
    style: FaceStyle,
) -> Option<fontdb::ID> {
    db.query(&Query {
        families: &[Family::Name(name)],
        weight,
        style,
        ..Default::default()
    })
    .or_else(|| {
        name.strip_suffix(" Black").and_then(|base| {
            db.query(&Query {
                families: &[Family::Name(base)],
                weight: Weight::BLACK,
                style,
                ..Default::default()
            })
        })
    })
    .or_else(|| {
        font_aliases(name).iter().find_map(|alias| {
            db.query(&Query {
                families: &[Family::Name(alias)],
                weight,
                style,
                ..Default::default()
            })
        })
    })
}

#[derive(Default)]
pub(super) struct FontCache {
    resolved: HashMap<(u16, bool, bool), Option<fontdb::ID>>,
    fallbacks: HashMap<(bool, bool), Vec<(u8, fontdb::ID)>>,
}

impl FontCache {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn resolve(
        &mut self,
        db: &Database,
        faces: &[String],
        face: u16,
        bold: bool,
        italic: bool,
    ) -> Option<fontdb::ID> {
        *self
            .resolved
            .entry((face, bold, italic))
            .or_insert_with(|| {
                let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
                let style = if italic {
                    FaceStyle::Italic
                } else {
                    FaceStyle::Normal
                };
                if face == 0 {
                    db.query(&Query {
                        families: &[Family::SansSerif],
                        weight,
                        style,
                        ..Default::default()
                    })
                } else {
                    faces
                        .get(face as usize - 1)
                        .and_then(|name| query_font_id(db, name, weight, style))
                }
            })
    }

    pub(super) fn fallback_ids(
        &mut self,
        db: &Database,
        bold: bool,
        italic: bool,
    ) -> Vec<(u8, fontdb::ID)> {
        self.fallbacks
            .entry((bold, italic))
            .or_insert_with(|| {
                let weight = if bold { Weight::BOLD } else { Weight::NORMAL };
                let style = if italic {
                    FaceStyle::Italic
                } else {
                    FaceStyle::Normal
                };
                let mut out = Vec::with_capacity(FALLBACK_COUNT);
                for (idx, fam) in FALLBACK_FAMILIES.iter().enumerate() {
                    if let Some(id) = db.query(&Query {
                        families: &[*fam],
                        weight,
                        style,
                        ..Default::default()
                    }) {
                        if !out.iter().any(|&(_, prev)| prev == id) {
                            out.push(((idx + 1) as u8, id));
                        }
                    }
                }
                out
            })
            .clone()
    }

    pub(super) fn resolve_effective(
        &mut self,
        db: &Database,
        faces: &[String],
        face: u16,
        fallback_slot: u8,
        bold: bool,
        italic: bool,
    ) -> Option<fontdb::ID> {
        if fallback_slot > 0 {
            let fbs = self.fallback_ids(db, bold, italic);
            if let Some((_, id)) = fbs.into_iter().find(|&(slot, _)| slot == fallback_slot) {
                return Some(id);
            }
        }
        self.resolve(db, faces, face, bold, italic)
            .or_else(|| self.resolve(db, faces, 0, bold, italic))
    }
}

pub(super) fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{200D}'
            | '\u{FE00}'..='\u{FE0F}'
    )
}

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct ShapedCluster {
    pub advance_units: usize,
    pub glyph_count: u16,
}

/// Shape a contiguous UTF-8 text run using `rustybuzz` (HarfBuzz-compatible GPOS/GSUB)
/// and map per-cluster horizontal advances back to character indices.
pub(super) fn shape_run_advances(
    rb_face: &rustybuzz::Face<'_>,
    text: &str,
    byte_starts: &[usize],
) -> Vec<ShapedCluster> {
    let n = byte_starts.len();
    let mut out = vec![ShapedCluster::default(); n];
    if n == 0 || text.is_empty() {
        return out;
    }
    let mut buf = rustybuzz::UnicodeBuffer::new();
    buf.push_str(text);
    buf.set_direction(rustybuzz::Direction::LeftToRight);
    let shaped = rustybuzz::shape(rb_face, &[], buf);
    for (info, pos) in shaped
        .glyph_infos()
        .iter()
        .zip(shaped.glyph_positions().iter())
    {
        let cluster = info.cluster as usize;
        let idx = byte_starts
            .partition_point(|&b| b <= cluster)
            .saturating_sub(1);
        if let Some(slot) = out.get_mut(idx) {
            let mark_notdef = info.glyph_id == 0
                && (slot.glyph_count > 0
                    || text
                        .get(cluster..)
                        .and_then(|s| s.chars().next())
                        .is_some_and(is_combining_mark));
            if pos.x_advance > 0 && !mark_notdef {
                slot.advance_units = slot.advance_units.saturating_add(pos.x_advance as usize);
            }
            slot.glyph_count = slot.glyph_count.saturating_add(1);
        }
    }
    out
}

const MAX_OUTLINE_CMDS: usize = 16_384;

struct SvgPathBuilder<'a> {
    out: &'a mut String,
    ox: f64,
    oy: f64,
    sx: f64,
    sy: f64,
    cmds: usize,
    overflowed: bool,
}

impl SvgPathBuilder<'_> {
    fn tx(&self, x: f32) -> f64 {
        self.ox + x as f64 * self.sx
    }
    fn ty(&self, y: f32) -> f64 {
        self.oy - y as f64 * self.sy
    }
    fn step(&mut self) -> bool {
        if self.cmds >= MAX_OUTLINE_CMDS {
            self.overflowed = true;
            return false;
        }
        self.cmds += 1;
        true
    }
}

impl ttf_parser::OutlineBuilder for SvgPathBuilder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.step() {
            let _ = write!(self.out, "M{:.2} {:.2}", self.tx(x), self.ty(y));
        }
    }
    fn line_to(&mut self, x: f32, y: f32) {
        if self.step() {
            let _ = write!(self.out, "L{:.2} {:.2}", self.tx(x), self.ty(y));
        }
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        if self.step() {
            let _ = write!(
                self.out,
                "Q{:.2} {:.2} {:.2} {:.2}",
                self.tx(x1),
                self.ty(y1),
                self.tx(x),
                self.ty(y)
            );
        }
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        if self.step() {
            let _ = write!(
                self.out,
                "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                self.tx(x1),
                self.ty(y1),
                self.tx(x2),
                self.ty(y2),
                self.tx(x),
                self.ty(y)
            );
        }
    }
    fn close(&mut self) {
        if self.step() {
            self.out.push('Z');
        }
    }
}

/// Optional exact glyph-outline SVG `<path d="...">` data shaped by `rustybuzz`.
/// Returns `None` if the face cannot be loaded, has zero advance, or exceeds command limits.
pub(super) fn shape_run_to_svg_path_d(
    db: &Database,
    id: fontdb::ID,
    text: &str,
    x_px: f64,
    baseline_px: f64,
    font_size_px: f64,
    target_span_px: f64,
) -> Option<String> {
    if text.is_empty()
        || !x_px.is_finite()
        || !baseline_px.is_finite()
        || !font_size_px.is_finite()
        || font_size_px <= 0.0
    {
        return None;
    }
    let mut result = None;
    db.with_face_data(id, |data, index| {
        let Ok(ttf_face) = ttf_parser::Face::parse(data, index) else {
            return;
        };
        let Some(rb_face) = rustybuzz::Face::from_slice(data, index) else {
            return;
        };
        let upem = ttf_face.units_per_em() as f64;
        if upem <= 0.0 {
            return;
        }
        let mut buf = rustybuzz::UnicodeBuffer::new();
        buf.push_str(text);
        buf.set_direction(rustybuzz::Direction::LeftToRight);
        let shaped = rustybuzz::shape(&rb_face, &[], buf);
        let total_adv: i64 = shaped
            .glyph_positions()
            .iter()
            .map(|p| p.x_advance.max(0) as i64)
            .sum();
        let sy = font_size_px / upem;
        let nat_w = total_adv as f64 * sy;
        let sx = if target_span_px > 0.0 && nat_w > 0.0 {
            sy * (target_span_px / nat_w).clamp(0.25, 4.0)
        } else {
            sy
        };
        let mut d = String::new();
        let mut pen_x = 0.0f64;
        let mut cmds = 0usize;
        for (info, pos) in shaped
            .glyph_infos()
            .iter()
            .zip(shaped.glyph_positions().iter())
        {
            let gid = ttf_parser::GlyphId(info.glyph_id as u16);
            let src_char = text
                .get(info.cluster as usize..)
                .and_then(|s| s.chars().next());
            // Never bake `.notdef` tofu boxes into vector `<path>`s when a host font lacks
            // the script (e.g. headless Linux without Korean fonts); fall back to `<text>`.
            if info.glyph_id == 0 && src_char.is_some_and(|c| !c.is_whitespace()) {
                return;
            }
            let mut builder = SvgPathBuilder {
                out: &mut d,
                ox: x_px + pen_x + pos.x_offset as f64 * sx,
                oy: baseline_px - pos.y_offset as f64 * sy,
                sx,
                sy,
                cmds,
                overflowed: false,
            };
            let outlined = ttf_face.outline_glyph(gid, &mut builder);
            if builder.overflowed {
                return;
            }
            // If a non-whitespace glyph has no vector outline (e.g. missing/bitmap-only),
            // bail cleanly so the caller falls back to <text> instead of dropping it.
            if outlined.is_none() && src_char.is_some_and(|c| !c.is_whitespace()) {
                return;
            }
            cmds = builder.cmds;
            pen_x += pos.x_advance as f64 * sx;
        }
        result = Some(d);
    });
    result
}

#[cfg(test)]
pub(super) fn font_covers_char(db: &Database, id: fontdb::ID, c: char) -> bool {
    let mut covered = false;
    db.with_face_data(id, |data, index| {
        if let Ok(face) = ttf_parser::Face::parse(data, index) {
            covered = face
                .glyph_index(c)
                .and_then(|gid| face.glyph_hor_advance(gid))
                .is_some_and(|w| w > 0);
        }
    });
    covered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_fontdb_and_cross_platform_aliases_handle_missing_korean_fonts() {
        let empty_db = Database::new();
        let mut cache = FontCache::new();
        let faces = vec!["한양신명조".to_owned(), "맑은 고딕".to_owned()];
        assert!(cache.resolve(&empty_db, &faces, 1, false, false).is_none());
        assert!(cache.resolve(&empty_db, &faces, 0, false, false).is_none());
        assert!(cache.fallback_ids(&empty_db, false, false).is_empty());

        for (korean, win_fb, linux_fb) in [
            ("한양신명조", "Batang", "Noto Serif CJK KR"),
            ("한컴바탕", "Batang", "NanumMyeongjo"),
            ("한양중고딕", "Malgun Gothic", "Noto Sans CJK KR"),
            ("맑은 고딕", "Malgun Gothic", "NanumGothic"),
            ("바탕", "Batang", "Noto Serif CJK KR"),
        ] {
            let aliases = font_aliases(korean);
            assert!(
                aliases.contains(&win_fb) && aliases.contains(&linux_fb),
                "{korean} aliases must include Windows ({win_fb}) and Linux ({linux_fb}): {aliases:?}"
            );
        }

        // Unmapped private-use character must bail out of glyph_paths instead of emitting `.notdef`.
        let db = super::super::system_fonts();
        let mut sys_cache = FontCache::new();
        if let Some(id) = sys_cache.resolve(&db, &[], 0, false, false) {
            if !font_covers_char(&db, id, '\u{F8FF}') {
                assert!(
                    shape_run_to_svg_path_d(&db, id, "\u{F8FF}", 10.0, 30.0, 16.0, 16.0).is_none(),
                    "missing glyph must return None instead of drawing .notdef tofu path"
                );
            }
        }
    }

    #[test]
    fn rustybuzz_shapes_runs_and_maps_combining_clusters() {
        let db = super::super::system_fonts();
        let mut cache = FontCache::new();
        let Some(id) = cache.resolve(&db, &[], 0, false, false) else {
            return;
        };
        let mut checked = false;
        db.with_face_data(id, |data, index| {
            let Some(rb) = rustybuzz::Face::from_slice(data, index) else {
                return;
            };
            let text = "AV To 가나다";
            let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
            let clusters = shape_run_advances(&rb, text, &starts);
            assert_eq!(clusters.len(), starts.len());
            assert!(clusters.iter().all(|c| c.glyph_count >= 1));
            assert!(clusters[0].advance_units > 0);

            // Combining mark stays attached to base cluster or yields zero-advance mark cleanly.
            let comb = "e\u{0301}x";
            let c_starts: Vec<usize> = comb.char_indices().map(|(i, _)| i).collect();
            let c_clusters = shape_run_advances(&rb, comb, &c_starts);
            assert_eq!(c_clusters.len(), 3);
            assert!(c_clusters[0].advance_units > 0);
            assert!(c_clusters[2].advance_units > 0);
            checked = true;
        });
        assert!(checked);
    }

    #[test]
    fn glyph_outline_path_emits_bounded_svg_path() {
        let db = super::super::system_fonts();
        let mut cache = FontCache::new();
        let Some(id) = cache.resolve(&db, &[], 0, false, false) else {
            return;
        };
        let d = shape_run_to_svg_path_d(&db, id, "AB12", 10.0, 30.0, 16.0, 40.0)
            .expect("system sans face should outline ASCII glyphs");
        assert!(d.starts_with('M'));
        assert!(d.contains('Z'));
        assert!(!d.contains("NaN"));
    }
}
