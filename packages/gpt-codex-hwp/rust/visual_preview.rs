//! Paginated, searchable SVG projection of the bounded native document reader.
use super::visual_font::{
    fallback_svg_family, is_combining_mark, shape_run_advances, shape_run_to_svg_path_d,
    svg_font_family, FontCache,
};
use super::{escape, required, NS};
use crate::{Result, MIB};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fmt::Write,
    fs::File,
    io::{self, Seek},
};

const WIDTH: usize = 794;
const HEIGHT: usize = 1123;
const GAP: usize = 20;
const MARGIN: usize = 65;
#[cfg(test)]
const BODY: usize = WIDTH - 2 * MARGIN;
#[path = "visual_layout.rs"]
mod visual_layout;
#[path = "visual_math.rs"]
mod visual_math;
use visual_layout::{
    hu_to_px, Align, GroupChildKind, HeadingKind, Layout, NoteItem, NumFormat, ParaHead, ParaStyle,
    ShapeKind, ShapeStroke, Style, TabKind, TabLeader, HU_PER_PX, SCRIPT_COUNT,
};
const LIMIT: &str = "INPUT_TOO_LARGE";

#[derive(Default)]
struct Text(Vec<u8>);
impl io::Write for Text {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.len() > 4 * MIB - self.0.len() {
            return Err(io::Error::other(LIMIT));
        }
        self.0.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fmt_px(hu: usize) -> String {
    if hu.is_multiple_of(HU_PER_PX) {
        (hu / HU_PER_PX).to_string()
    } else {
        let s = format!("{:.2}", hu as f64 / HU_PER_PX as f64);
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn terms(args: &Value) -> Result<Vec<String>> {
    let Some(values) = args.get("highlight") else {
        return Ok(vec![]);
    };
    let list = values.as_array().filter(|a| a.len() <= 256).ok_or(LIMIT)?;
    let mut total = 0;
    let mut out = Vec::new();
    for v in list {
        let s = v.as_str().ok_or(LIMIT)?;
        let n = s.encode_utf16().count();
        total += n;
        if !(1..=256).contains(&n) || total > 16_384 {
            return Err(LIMIT.into());
        }
        out.push(s.chars().flat_map(char::to_lowercase).collect::<String>());
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

#[derive(Deserialize)]
struct Table {
    offset: usize,
    end: usize,
    rows: Option<usize>,
    cols: Option<usize>,
    cells: Vec<Cell>,
}
#[derive(Deserialize)]
struct Cell {
    offset: usize,
    end: usize,
    row: Option<usize>,
    col: Option<usize>,
    row_span: Option<usize>,
    col_span: Option<usize>,
}
#[derive(Deserialize)]
struct Equation {
    offset: usize,
    script: String,
}
#[derive(Deserialize)]
struct Outline {
    tables: Vec<Table>,
    pictures: Vec<usize>,
    equations: Vec<Equation>,
    truncated: bool,
}

fn continues_cluster(prev: char, cur: char) -> bool {
    is_combining_mark(cur) || (prev == '\u{200D}' && !matches!(cur, '\n' | '\r' | ' ' | '\t'))
}

fn char_script(c: char, use_font_space: bool) -> usize {
    match c {
        ' ' if !use_font_space => 0,
        '\u{0020}'..='\u{007E}'
        | '\u{00C0}'..='\u{00D6}'
        | '\u{00D8}'..='\u{00F6}'
        | '\u{00F8}'..='\u{024F}'
        | '\u{1E00}'..='\u{1EFF}' => 1,
        '\u{AC00}'..='\u{D7A3}'
        | '\u{1100}'..='\u{11FF}'
        | '\u{3130}'..='\u{318F}'
        | '\u{A960}'..='\u{A97F}'
        | '\u{D7B0}'..='\u{D7FF}' => 0,
        '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' => 2,
        '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' => 3,
        '\u{00B1}'
        | '\u{00D7}'
        | '\u{00F7}'
        | '\u{0370}'..='\u{03FF}'
        | '\u{2190}'..='\u{23FF}'
        | '\u{2500}'..='\u{27BF}' => 5,
        '\u{2000}'..='\u{218F}'
        | '\u{2400}'..='\u{24FF}'
        | '\u{3000}'..='\u{303F}'
        | '\u{FF00}'..='\u{FFEF}' => 4,
        '\u{E000}'..='\u{F8FF}' => 6,
        _ => 0,
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    c: char,
    marked: bool,
    keep_next: bool,
    para: ParaStyle,
    note: u16,
    font: u8,
    picture: u16,
    math: u16,
    shape: u16,
    tab_idx: u16,
    advance_hu: u32,
    fallback_font: u8,
    shaped: bool,
    block: bool,
    overlay: bool,
    skip: bool,
    align: Align,
    style: Style,
}
impl Glyph {
    fn lang(self) -> usize {
        char_script(self.c, self.style.use_font_space || self.style.units == 0)
    }
    fn face(self) -> u16 {
        let lang = self.lang();
        let f = self.style.faces[lang];
        if f != 0 {
            f
        } else if lang >= 2 {
            self.style.faces[0]
        } else {
            0
        }
    }
    fn layout_units_hu(self) -> usize {
        let mut u = if self.style.units == 0 {
            self.font as usize * HU_PER_PX
        } else {
            self.style.units as usize
        };
        let rel = self.style.rel_sz_or_100(self.lang()) as usize;
        if rel != 100 {
            u = ((u * rel + 50) / 100).max(HU_PER_PX);
        }
        u
    }
    fn units_hu(self) -> usize {
        let mut u = self.layout_units_hu();
        if self.style.supscript || self.style.subscript {
            u = ((u * 58 + 50) / 100).max(HU_PER_PX);
        }
        u
    }
    fn adjusted_hu(self, units: usize, em: usize) -> u32 {
        let lang = self.lang();
        let ratio = self.style.ratio_or_100(lang) as i64;
        let space = self.style.spacing[lang] as i64;
        let em = em.max(1) as i64;
        let size = self.units_hu() as i64;
        let scaled = (units as i64 * ratio + space * em) * size;
        ((scaled + 50 * em) / (100 * em)).clamp(HU_PER_PX as i64, 4096 * HU_PER_PX as i64) as u32
    }
    fn proportional_hu(self, units: usize, em: usize) -> u32 {
        let lang = self.lang();
        let ratio = self.style.ratio_or_100(lang) as i64;
        let space = self.style.spacing[lang] as i64;
        let em = em.max(1) as i64;
        let size = self.units_hu() as i64;
        let scaled = (units as i64 * (ratio + space)) * size;
        ((scaled + 50 * em) / (100 * em)).clamp(HU_PER_PX as i64, 4096 * HU_PER_PX as i64) as u32
    }
    fn width_hu(self) -> usize {
        if self.overlay {
            return 0;
        }
        if self.shaped || self.advance_hu != 0 {
            return self.advance_hu as usize;
        }
        if self.c == ' ' && self.style.units != 0 && !self.style.use_font_space {
            // HWP default space (useFontSpace=0): half-em adjusted by Hangul ratio/spacing.
            let ratio = self.style.ratio_or_100(0) as i64;
            let space = self.style.spacing[0] as i64;
            let size = self.units_hu() as i64;
            return ((size * (ratio + space) + 100) / 200)
                .clamp(HU_PER_PX as i64, 4096 * HU_PER_PX as i64) as usize;
        }
        let units = match self.c {
            '\t' => 32,
            c if is_combining_mark(c) => 0,
            ' ' | 'i' | 'l' | '!' | '.' | ',' | ':' | ';' | '\'' | '|' => 5,
            'M' | 'W' | 'm' | '@' => 13,
            ' '..='~' => 9,
            _ => 16,
        };
        if units == 0 {
            0
        } else if self.style.units == 0 {
            hu_to_px(self.adjusted_hu(units, 16) as usize) * HU_PER_PX
        } else {
            self.proportional_hu(units, 16) as usize
        }
    }
}

fn equation(script: &str) -> String {
    let mut out = String::new();
    let mut chars = script.chars().peekable();
    while let Some(c) = chars.next() {
        if matches!(c, '^' | '_') {
            let mut trial = chars.clone();
            let brace = trial.next_if_eq(&'{').is_some();
            let digits = if c == '^' {
                "⁰¹²³⁴⁵⁶⁷⁸⁹"
            } else {
                "₀₁₂₃₄₅₆₇₈₉"
            };
            let mut mapped = String::new();
            while let Some(d) = trial.next_if(char::is_ascii_digit) {
                mapped.push(digits.chars().nth((d as u8 - b'0') as usize).unwrap());
            }
            if !mapped.is_empty() && (!brace || trial.next_if_eq(&'}').is_some()) {
                out.push_str(&mapped);
                chars = trial;
                continue;
            }
        }
        out.push(c)
    }
    out
}

fn format_number(n: usize, kind: NumFormat) -> String {
    match kind {
        NumFormat::RomanCapital | NumFormat::RomanSmall => {
            let mut rem = n.clamp(1, 3999);
            let mut out = String::new();
            for (v, s) in [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ] {
                while rem >= v {
                    out.push_str(s);
                    rem -= v;
                }
            }
            if kind == NumFormat::RomanSmall {
                out.to_ascii_lowercase()
            } else {
                out
            }
        }
        NumFormat::HangulSyllable => {
            const SYL: [char; 14] = [
                '가', '나', '다', '라', '마', '바', '사', '아', '자', '차', '카', '타', '파', '하',
            ];
            SYL[(n.saturating_sub(1)) % SYL.len()].to_string()
        }
        NumFormat::LatinCapital => {
            ((b'A' + ((n.saturating_sub(1)) % 26) as u8) as char).to_string()
        }
        NumFormat::LatinSmall => ((b'a' + ((n.saturating_sub(1)) % 26) as u8) as char).to_string(),
        NumFormat::Digit => n.to_string(),
    }
}

fn format_para_head(head: &ParaHead, heads: &[ParaHead], counters: &[usize; 10]) -> String {
    if head.template.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let mut chars = head.template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '^' {
            if let Some(d) = chars.next_if(|c| ('1'..='9').contains(c)) {
                let lv = if d == '1' && chars.next_if_eq(&'0').is_some() {
                    9usize
                } else {
                    (d as u8 - b'1') as usize
                };
                let target = heads.iter().find(|h| h.level == lv as u8 + 1);
                let start = target.map_or(head.start, |h| h.start).max(1);
                let fmt = target.map_or(head.format, |h| h.format);
                let n = counters[lv].max(start);
                out.push_str(&format_number(n, fmt));
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn project(
    text: &str,
    info: &Outline,
    terms: &[String],
    layout: &Layout,
    formulas: &[Option<visual_math::Formula>],
) -> Result<(Vec<Glyph>, Vec<usize>)> {
    let mut inserts: Vec<_> = info
        .equations
        .iter()
        .enumerate()
        .map(|(i, eq)| {
            if formulas[i].is_some() {
                (eq.offset, "\u{fffc}".into(), 0u16, (i + 1) as u16, 0u16)
            } else {
                (eq.offset, equation(&eq.script), 0, 0, 0)
            }
        })
        .chain(info.pictures.iter().enumerate().filter_map(|(i, &at)| {
            if layout.images.get(i).is_some_and(|p| p.in_group) {
                return None;
            }
            if layout.images.get(i).is_some_and(|p| !p.data.is_empty()) {
                Some((at, "\u{fffc}".into(), (i + 1) as u16, 0, 0))
            } else {
                let mut label = String::from("[그림]");
                if let Some(c) = layout.captions.get(&(true, i)) {
                    label.push_str(&c.text);
                }
                Some((at, label, 0, 0, 0))
            }
        }))
        .chain(
            layout
                .shapes
                .iter()
                .enumerate()
                .map(|(i, sh)| (sh.offset, "\u{fffc}".into(), 0u16, 0u16, (i + 1) as u16)),
        )
        .collect();
    inserts.sort_by_key(|p| p.0);
    let mut inserts = inserts.into_iter().peekable();
    let mut paras = layout.paras.iter().peekable();
    let mut para = ParaStyle::default();
    let mut tab_events = layout.tab_events.iter().enumerate().peekable();
    let mut hidden = layout.hidden.iter().peekable();
    let mut notes = layout.notes.iter().enumerate().peekable();
    let mut fonts = layout.fonts.iter().peekable();
    let mut style = Style::default();
    let mut keeps = layout.keep_next.iter().copied().peekable();
    let mut leads = layout.leading.iter().peekable();
    let mut lead = 0;
    let mut aligns = layout.aligns.iter().peekable();
    let mut align = Align::Left;
    let mut offsets = Vec::new();
    let mut glyphs = Vec::new();
    for c in text.chars().map(Some).chain([None]) {
        offsets.push(glyphs.len());
        let at = offsets.len() - 1;
        while let Some(&(_, v)) = paras.next_if(|p| p.0 <= at) {
            para = v;
        }
        while hidden.next_if(|p| p.1 <= at).is_some() {}
        while let Some((idx, _)) = notes.next_if(|(_, n)| n.offset <= at) {
            if let Some(prev) = glyphs.last_mut() {
                let prev: &mut Glyph = prev;
                prev.note = (idx + 1) as u16;
            }
        }
        while let Some(&(_, size)) = fonts.next_if(|p| p.0 < offsets.len()) {
            style = size
        }
        while let Some(&(_, v)) = leads.next_if(|p| p.0 < offsets.len()) {
            lead = v;
        }
        style.line = lead;
        let font = if style.size == 0 { 16 } else { style.size };
        while let Some(&(_, a)) = aligns.next_if(|p| p.0 < offsets.len()) {
            align = a
        }
        while keeps.next_if(|&at| at + 1 < offsets.len()).is_some() {}
        let keep_next = keeps.peek().is_some_and(|&at| at + 1 == offsets.len());
        while let Some((_, s, picture, math, shape)) = inserts.next_if(|p| p.0 < offsets.len()) {
            let pic = picture
                .checked_sub(1)
                .and_then(|i| layout.images.get(i as usize));
            let sh = shape
                .checked_sub(1)
                .and_then(|i| layout.shapes.get(i as usize));
            let overlay = pic.is_some_and(|p| p.overlay) || sh.is_some_and(|v| v.overlay);
            let block = pic.is_some_and(|p| !p.inline && !p.overlay)
                || sh.is_some_and(|v| !v.inline && !v.overlay);
            let advance_hu = if math != 0 {
                let eq = layout.equations.get(math as usize - 1).copied();
                if let Some(e) = eq.filter(|e| e.width_hu > 0) {
                    (e.width_hu + e.out_margin_hu[0] + e.out_margin_hu[1]).min(4096 * HU_PER_PX)
                } else {
                    (formulas[math as usize - 1].as_ref().unwrap().width + 4) * HU_PER_PX
                }
            } else if let Some(v) = sh {
                v.width_hu.min(4096 * HU_PER_PX)
            } else {
                pic.map_or(0, |p| p.hu_width().min(4096 * HU_PER_PX))
            };
            glyphs.extend(s.chars().map(|c| Glyph {
                c,
                marked: false,
                para,
                note: 0,
                keep_next,
                font,
                picture,
                math,
                shape,
                tab_idx: 0,
                advance_hu: advance_hu as u32,
                fallback_font: 0,
                shaped: false,
                block,
                overlay,
                skip: false,
                style,
                align,
            }));
        }
        if let Some(c) = c {
            if c.len_utf16() == 2 {
                offsets.push(glyphs.len())
            }
            if hidden.peek().is_some_and(|p| p.0 <= at) {
                continue;
            }
            let tab_idx = if c == '\t' {
                while tab_events.next_if(|(_, te)| te.offset < at).is_some() {}
                tab_events
                    .next_if(|(_, te)| te.offset == at)
                    .map_or(0, |(idx, _)| (idx + 1).min(u16::MAX as usize) as u16)
            } else {
                0
            };
            glyphs.push(Glyph {
                c,
                marked: false,
                para,
                note: 0,
                keep_next,
                font,
                picture: 0,
                math: 0,
                shape: 0,
                tab_idx,
                advance_hu: 0,
                fallback_font: 0,
                shaped: false,
                block: false,
                overlay: false,
                skip: false,
                style,
                align,
            })
        }
    }
    for g in &mut glyphs {
        if (g.c < ' ' && !matches!(g.c, '\t' | '\n')) || matches!(g.c, '\u{fffe}' | '\u{ffff}') {
            g.c = '\u{fffd}';
        }
    }
    if !terms.is_empty() {
        let lower: String = glyphs.iter().flat_map(|g| g.c.to_lowercase()).collect();
        let mut marks = vec![false; lower.len()];
        let mut budget = 16 * MIB;
        for term in terms {
            for (pos, m) in lower.match_indices(term.as_str()) {
                budget = budget.checked_sub(m.len()).ok_or(LIMIT)?;
                marks[pos..pos + m.len()].fill(true);
            }
        }
        let mut pos = 0;
        for g in &mut glyphs {
            let n = g.c.to_lowercase().map(char::len_utf8).sum::<usize>();
            g.marked = marks[pos..pos + n].contains(&true);
            pos += n;
        }
    }
    Ok((glyphs, offsets))
}

fn resolve_tab_advance(
    line: &[Glyph],
    idx: usize,
    cur_x_hu: usize,
    max_hu: usize,
    layout: &Layout,
) -> (usize, TabLeader) {
    let g = line[idx];
    let ev = g
        .tab_idx
        .checked_sub(1)
        .and_then(|i| layout.tab_events.get(i as usize))
        .copied();
    let stop = layout
        .tab_defs
        .get(&g.para.tab_pr_id)
        .and_then(|stops| stops.iter().find(|s| s.pos_hu > cur_x_hu).copied());
    if ev.is_none() && stop.is_none() {
        return (g.width_hu(), TabLeader::None);
    }
    let kind = ev
        .and_then(|e| e.kind)
        .or_else(|| stop.map(|s| s.kind))
        .unwrap_or(TabKind::Left);
    let leader = ev
        .filter(|e| e.leader != TabLeader::None)
        .map(|e| e.leader)
        .or_else(|| stop.map(|s| s.leader))
        .unwrap_or(TabLeader::None);
    let trail_w = if matches!(kind, TabKind::Right | TabKind::Center) {
        let mut tw = 0usize;
        let lim = line.len().min(idx + 1 + 512);
        for nxt in &line[idx + 1..lim] {
            if nxt.c == '\t' || nxt.c == '\n' || nxt.block || nxt.skip {
                break;
            }
            tw = tw.saturating_add(nxt.width_hu());
        }
        tw
    } else {
        0
    };
    let xml_w = ev.map_or(0, |e| e.width_hu);
    let target = if let Some(st) = stop {
        let stop_x = st.pos_hu.min(max_hu);
        match kind {
            TabKind::Left => stop_x.saturating_sub(cur_x_hu),
            TabKind::Center => stop_x.saturating_sub(cur_x_hu + trail_w / 2),
            TabKind::Right => stop_x.saturating_sub(cur_x_hu + trail_w),
        }
    } else if xml_w > 0 {
        if matches!(kind, TabKind::Right) && cur_x_hu + xml_w + trail_w > max_hu {
            max_hu.saturating_sub(cur_x_hu + trail_w)
        } else {
            xml_w.min(max_hu.saturating_sub(cur_x_hu))
        }
    } else {
        g.width_hu()
    };
    let min_adv = (4 * HU_PER_PX).min(max_hu.saturating_sub(cur_x_hu + trail_w));
    (target.max(min_adv), leader)
}

// Consume one visual line in HWPUNITs and report whether a hard newline ended it.
fn take_line<'a>(rest: &mut &'a [Glyph], max_hu: usize, layout: &Layout) -> (&'a [Glyph], bool) {
    let src = *rest;
    if src[0].skip {
        let mut k = 1;
        while k < src.len() && src[k].skip {
            k += 1;
        }
        *rest = &src[k..];
        return (&[], false);
    }
    if src[0].block {
        let hard = src
            .get(1)
            .is_some_and(|g| g.c == '\n' && !g.block && !g.skip);
        *rest = &src[1 + usize::from(hard)..];
        return (&src[..1], hard);
    }
    let mut width_hu = 0usize;
    let mut space_w_hu = 0usize;
    let mut space_cap_hu = 0usize;
    let mut n = 0usize;
    let mut last_space: Option<(usize, usize)> = None;
    let mut hit_limit = false;
    let condense_pct = if max_hu < usize::MAX / 2 {
        src[0].para.condense.min(25) as usize
    } else {
        0
    };
    let limit = src.len().min(512);
    while n < limit {
        let g = src[n];
        if g.block || g.c == '\n' || g.skip {
            break;
        }
        let gw = if g.c == '\t' && max_hu < usize::MAX / 2 {
            resolve_tab_advance(&src[..limit], n, width_hu, max_hu, layout).0
        } else {
            g.width_hu()
        };
        let shrink_hu = if condense_pct > 0 && space_cap_hu > 0 && !matches!(g.c, ' ' | '\t') {
            (space_w_hu * condense_pct / 100).min(space_cap_hu)
        } else {
            0
        };
        if n != 0 && width_hu + gw > max_hu.saturating_add(shrink_hu) {
            hit_limit = true;
            break;
        }
        width_hu += gw;
        if g.c == ' ' {
            space_w_hu += gw;
            space_cap_hu += gw.saturating_sub(HU_PER_PX);
        }
        n += 1;
        if matches!(g.c, ' ' | '\t') {
            let mut vis = n;
            while vis > 0 && matches!(src[vis - 1].c, ' ' | '\t') {
                vis -= 1;
            }
            if vis > 0 {
                last_space = Some((vis, n));
            }
        }
    }
    if hit_limit {
        let next_g = src[n];
        if matches!(next_g.c, ' ' | '\t') {
            let mut next_start = n;
            while next_start < src.len() && matches!(src[next_start].c, ' ' | '\t') {
                next_start += 1;
            }
            let hard =
                next_start < src.len() && src[next_start].c == '\n' && !src[next_start].block;
            if hard {
                next_start += 1;
            }
            *rest = &src[next_start..];
            return (&src[..n], hard);
        }
        let wb = if next_g.c.is_ascii() {
            src[0].para.word_break_latin
        } else {
            src[0].para.word_break_non_latin
        };
        if wb {
            if let Some((vis, mut next_start)) = last_space {
                while next_start < src.len() && matches!(src[next_start].c, ' ' | '\t') {
                    next_start += 1;
                }
                *rest = &src[next_start..];
                return (&src[..vis], false);
            }
        }
    }
    // Never split a combining-mark or ZWJ cluster across wrapped lines.
    while n > 0
        && n < src.len()
        && !src[n].block
        && !src[n].skip
        && continues_cluster(src[n - 1].c, src[n].c)
    {
        n += 1;
    }
    // Do not strand closing punctuation at the start of a wrapped line.
    if n > 1
        && src.get(n).is_some_and(|v| {
            matches!(
                v.c,
                '.' | ',' | '!' | '?' | ')' | ']' | '。' | '、' | '」' | '』'
            )
        })
        && src[n - 1].c.is_alphanumeric()
        && !(n >= 2 && continues_cluster(src[n - 2].c, src[n - 1].c))
    {
        n -= 1;
    }
    let hard = src.get(n).is_some_and(|g| g.c == '\n' && !g.block);
    *rest = &src[n + usize::from(hard)..];
    (&src[..n], hard)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OverflowKind {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
struct OverflowEvent {
    kind: OverflowKind,
    table: Option<usize>,
    cell: Option<usize>,
    page: usize,
    natural_hu: usize,
    available_hu: usize,
}

const MAX_COL_BORROW_HU: usize = 2 * HU_PER_PX;

fn max_single_glyph_hu(slice: &[Glyph]) -> usize {
    slice
        .iter()
        .filter(|g| {
            !g.skip
                && g.picture == 0
                && g.math == 0
                && g.shape == 0
                && !g.overlay
                && !matches!(g.c, ' ' | '\t' | '\n')
        })
        .map(|g| g.width_hu())
        .max()
        .unwrap_or(0)
}

fn adjust_narrow_col_edges(
    edges_hu: &mut [usize],
    t: &Table,
    g: &[Glyph],
    offsets: &[usize],
    meta: Option<&visual_layout::TableMeta>,
    cell_children: &[Vec<usize>],
) {
    let cols = edges_hu.len().saturating_sub(1);
    if cols < 2 {
        return;
    }
    let mut locked_edge = vec![false; cols + 1];
    let mut col_need = vec![0usize; cols];
    let mut col_min_donor = vec![24 * HU_PER_PX; cols];
    for (ci, c) in t.cells.iter().enumerate() {
        let Some(col) = c.col else { continue };
        let cs = c.col_span.unwrap_or(1);
        if col + cs > cols {
            continue;
        }
        if cs > 1 {
            for slot in &mut locked_edge[col..=col + cs] {
                *slot = true;
            }
            continue;
        }
        if cell_children.get(ci).is_some_and(|v| !v.is_empty()) {
            continue;
        }
        let slice = &g[offsets[c.offset]..offsets[c.end]];
        let max_g = max_single_glyph_hu(slice);
        col_need[col] = col_need[col].max(max_g);
        let raw_m = meta
            .and_then(|m| m.cells.get(ci))
            .map_or([6 * HU_PER_PX; 4], |m| m.margin_hu);
        let h_pad = raw_m[0] + raw_m[1];
        let min_req = (max_g + h_pad + 12 * HU_PER_PX).max(24 * HU_PER_PX);
        col_min_donor[col] = col_min_donor[col].max(min_req);
    }
    for col in 0..cols {
        let w = edges_hu[col + 1].saturating_sub(edges_hu[col]);
        let need = col_need[col].saturating_sub(w);
        if need == 0 || need > MAX_COL_BORROW_HU {
            continue;
        }
        let left_spare = if col > 0 && !locked_edge[col] {
            let lw = edges_hu[col].saturating_sub(edges_hu[col - 1]);
            let keep = col_min_donor[col - 1].max(col_need[col - 1]);
            lw.saturating_sub(keep)
        } else {
            0
        };
        let right_spare = if col + 1 < cols && !locked_edge[col + 1] {
            let rw = edges_hu[col + 2].saturating_sub(edges_hu[col + 1]);
            let keep = col_min_donor[col + 1].max(col_need[col + 1]);
            rw.saturating_sub(keep)
        } else {
            0
        };
        if left_spare + right_spare < need {
            continue;
        }
        let half = need / 2;
        let mut dl = half.min(left_spare);
        let mut dr = (need - dl).min(right_spare);
        if dl + dr < need {
            let rem = need - dl - dr;
            dl += rem.min(left_spare - dl);
            dr = need - dl;
        }
        edges_hu[col] -= dl;
        edges_hu[col + 1] += dr;
    }
}

fn clamp_cell_margin(
    margin: [usize; 4],
    cell_w: usize,
    room_hu: usize,
    min_glyph_hu: usize,
) -> [usize; 4] {
    let mut min_inner = (12 * HU_PER_PX).min(cell_w * 3 / 4).max(HU_PER_PX);
    if min_glyph_hu > min_inner && min_glyph_hu <= cell_w {
        min_inner = min_glyph_hu;
    }
    let max_h = cell_w.saturating_sub(min_inner);
    let (mut l, mut r) = (margin[0], margin[1]);
    if l + r > max_h {
        let sum = (l + r).max(1);
        l = (l as u64 * max_h as u64 / sum as u64) as usize;
        r = max_h.saturating_sub(l);
    }
    let min_body = (24 * HU_PER_PX).min(room_hu / 2);
    let max_v = room_hu.saturating_sub(min_body);
    let (mut t, mut b) = (margin[2], margin[3]);
    if t + b > max_v {
        let sum = (t + b).max(1);
        t = (t as u64 * max_v as u64 / sum as u64) as usize;
        b = max_v.saturating_sub(t);
    }
    [l, r, t, b]
}

fn empty_line_height_hu(lead: Glyph) -> usize {
    if lead.para.line_zero {
        0
    } else if lead.para.line_fixed_hu > 0 {
        (lead.para.line_fixed_hu as usize).max(HU_PER_PX)
    } else if lead.style.units > 0 {
        if lead.para.line_between_hu > 0 {
            lead.units_hu() + lead.para.line_between_hu as usize
        } else {
            let pct = match lead.style.line {
                0 => 150,
                v => v as usize,
            };
            ((lead.units_hu() * pct + 50) / 100).max(HU_PER_PX)
        }
    } else {
        24 * HU_PER_PX
    }
}

type CellLine<'a> = (&'a [Glyph], usize, usize, Glyph);

fn wrap_cell_lines<'a>(
    mut slice: &'a [Glyph],
    inner_w: usize,
    layout: &Layout,
    mut budget: Option<&mut PlanBudget>,
) -> Result<Vec<CellLine<'a>>> {
    let mut out = Vec::new();
    let mut first = true;
    while !slice.is_empty() {
        if slice[0].skip {
            slice = &slice[1..];
            continue;
        }
        if out.len() >= 41_000 {
            return Err(LIMIT.into());
        }
        let g0 = slice[0];
        let para = g0.para;
        let left_m = para.left_hu.min(inner_w / 2);
        let right_m = para.right_hu.min((inner_w - left_m) / 2);
        let para_w = inner_w.saturating_sub(left_m + right_m).max(HU_PER_PX);
        let ind = if g0.align == Align::Left && g0.picture == 0 && g0.math == 0 && g0.shape == 0 {
            if first && para.indent_hu > 0 {
                (para.indent_hu as usize).min(para_w / 2)
            } else if !first && para.indent_hu < 0 {
                (para.indent_hu.unsigned_abs() as usize).min(para_w / 2)
            } else {
                0
            }
        } else {
            0
        };
        let room = para_w.saturating_sub(ind).max(HU_PER_PX);
        let (line, hard) = take_line(&mut slice, room, layout);
        if let Some(b) = budget.as_deref_mut() {
            charge_vec_push(&mut out, (line, left_m + ind, room, g0), 0, b)?;
        } else {
            out.push((line, left_m + ind, room, g0));
        }
        first = hard;
    }
    Ok(out)
}

fn make_glyphs(
    text: &str,
    style: Style,
    align: Align,
    layout: &Layout,
    cache: &mut FontCache,
) -> Vec<Glyph> {
    let font = if style.size == 0 { 16 } else { style.size };
    let mut glyphs: Vec<_> = text
        .chars()
        .map(|c| Glyph {
            c,
            marked: false,
            keep_next: false,
            para: ParaStyle::default(),
            note: 0,
            font,
            picture: 0,
            math: 0,
            shape: 0,
            tab_idx: 0,
            advance_hu: 0,
            fallback_font: 0,
            shaped: false,
            block: false,
            overlay: false,
            skip: false,
            align,
            style,
        })
        .collect();
    measure(&mut glyphs, layout, cache);
    glyphs
}

#[derive(Default)]
struct Pages {
    section: usize,
    section_start: usize,
    page_has_content: bool,
    collapse_prev_hu: usize,
    note_height_hu: usize,
    col_notes: Vec<NoteItem>,
    page_top: usize,
    extent: usize,
    widest: usize,
    svg: String,
    pages: usize,
    column: usize,
    y_hu: usize,
    lines: usize,
    highlights: usize,
    tables: usize,
    merged: usize,
    repeated_headers: usize,
    kept_headings: usize,
    pictures: usize,
    wrapped: usize,
    overflow: usize,
    overflow_events: Vec<OverflowEvent>,
    cur_table_cell: Option<(usize, usize)>,
    scaled: usize,
    reflow: bool,
    glyph_paths: bool,
    layout: Layout,
    formulas: Vec<Option<visual_math::Formula>>,
    shape_texts: Vec<Vec<Glyph>>,
    font_cache: FontCache,
    counters: HashMap<usize, [usize; 10]>,
    front: String,
    back: String,
    layer_start: usize,
}
impl Pages {
    fn record_overflow(&mut self, kind: OverflowKind, natural_hu: usize, available_hu: usize) {
        self.overflow += 1;
        if self.overflow_events.len() < 128 {
            self.overflow_events.push(OverflowEvent {
                kind,
                table: self.cur_table_cell.map(|(t, _)| t),
                cell: self.cur_table_cell.map(|(_, c)| c),
                page: self.pages,
                natural_hu,
                available_hu,
            });
        }
    }
    fn check_budget(&self) -> Result<()> {
        if self.svg.len() + self.front.len() + self.back.len() > 128 * MIB - 128 * 1024 {
            return Err(LIMIT.into());
        }
        Ok(())
    }
    fn note_item_height_hu(note: &NoteItem) -> usize {
        if note.style.units > 0 {
            note.style.units as usize
        } else {
            20 * HU_PER_PX
        }
    }
    fn pending_notes_height_hu(&self, line: &[Glyph]) -> usize {
        let fn_line = self
            .layout
            .decor
            .get(self.section)
            .map(|d| d.footnote_line)
            .unwrap_or_default();
        let mut added = 0usize;
        for (count, g) in (self.col_notes.len()..).zip(line.iter().filter(|v| v.note != 0)) {
            let note = &self.layout.notes[g.note as usize - 1];
            let nh = Self::note_item_height_hu(note);
            if count == 0 {
                if fn_line.enabled && note.style.units > 0 {
                    added += fn_line.above_line_hu + fn_line.below_line_hu;
                }
            } else if note.style.units > 0 {
                added += fn_line.between_hu;
            }
            added += nh;
        }
        added
    }
    fn flush_column_notes(&mut self) -> Result<()> {
        if self.col_notes.is_empty() {
            return Ok(());
        }
        let notes = std::mem::take(&mut self.col_notes);
        self.note_height_hu = 0;
        let fn_line = self
            .layout
            .decor
            .get(self.section)
            .map(|d| d.footnote_line)
            .unwrap_or_default();
        let col_left_hu = self.left_hu();
        let body_hu = self.layout.sheet.body_hu();
        let col_bottom_hu = self
            .layout
            .sheet
            .hu_height()
            .saturating_sub(self.layout.sheet.hu_bottom());
        let styled = notes.iter().any(|n| n.style.units > 0);
        let between = if styled { fn_line.between_hu } else { 0 };
        let total_text_hu: usize = notes
            .iter()
            .map(Self::note_item_height_hu)
            .sum::<usize>()
            .saturating_add(between.saturating_mul(notes.len().saturating_sub(1)));
        let block_top_hu = col_bottom_hu.saturating_sub(total_text_hu);
        if styled && fn_line.enabled {
            self.check_budget()?;
            let line_y_hu = block_top_hu.saturating_sub(fn_line.below_line_hu);
            let lx1 = hu_to_px(col_left_hu);
            let lx2 = hu_to_px(col_left_hu + fn_line.length_hu.min(body_hu));
            let ly = self.page_top + hu_to_px(line_y_hu);
            write!(
                self.svg,
                r##"<line x1="{lx1}" y1="{ly}" x2="{lx2}" y2="{ly}" stroke="#000000" stroke-width="1"/>"##
            )?;
        }
        let mut cur_y_hu = block_top_hu;
        for note in notes {
            let nh = Self::note_item_height_hu(&note);
            if note.style.units > 0 {
                let ascent = (note.style.units as usize * 90 + 50) / 100;
                self.emit_styled_text(
                    &note.text,
                    note.style,
                    col_left_hu,
                    cur_y_hu + ascent,
                    Align::Left,
                    body_hu,
                )?;
            } else {
                self.check_budget()?;
                write!(
                    self.svg,
                    r#"<text x="{}" y="{}" font-size="12">{}</text>"#,
                    hu_to_px(col_left_hu),
                    self.page_top + hu_to_px(cur_y_hu) + 14,
                    escape(&note.text)
                )?;
            }
            cur_y_hu += nh + between;
        }
        Ok(())
    }
    fn flush_layers(&mut self) -> Result<()> {
        self.flush_column_notes()?;
        if !self.back.is_empty() {
            self.svg.insert_str(self.layer_start, &self.back);
            self.back.clear()
        }
        self.svg.push_str(&self.front);
        self.front.clear();
        Ok(())
    }
    fn emit_glyphs(
        &mut self,
        glyphs: &[Glyph],
        x_hu: usize,
        baseline_hu: usize,
        align: Align,
        room_hu: usize,
    ) -> Result<()> {
        if glyphs.is_empty() {
            return Ok(());
        }
        let widths: Vec<_> = glyphs.iter().map(|g| g.width_hu()).collect();
        let total: usize = widths.iter().sum::<usize>().max(1);
        let origin_hu = x_hu + align.shift(room_hu.saturating_sub(total));
        let fit = |v: usize| ((v as u128 * total.min(room_hu) as u128) / total as u128) as usize;
        let baseline_px = self.page_top + hu_to_px(baseline_hu);
        let mut left_hu = 0usize;
        let mut index = 0usize;
        self.page_has_content = true;
        let mut run_start = 0usize;
        while run_start < glyphs.len() {
            let mut run_end = run_start + 1;
            let a = glyphs[run_start];
            while run_end < glyphs.len() {
                let b = glyphs[run_end];
                if a.style == b.style
                    && ((continues_cluster(glyphs[run_end - 1].c, b.c)
                        && a.fallback_font == b.fallback_font)
                        || (a.face() == b.face()
                            && a.fallback_font == b.fallback_font
                            && a.units_hu() == b.units_hu()))
                {
                    run_end += 1;
                } else {
                    break;
                }
            }
            let run = &glyphs[run_start..run_end];
            run_start = run_end;
            self.check_budget()?;
            let g = run[0];
            let start_hu = left_hu;
            left_hu += widths[index..index + run.len()].iter().sum::<usize>();
            index += run.len();
            let pos = hu_to_px(origin_hu + fit(start_hu));
            let end_pos = hu_to_px(origin_hu + fit(left_hu));
            let span = end_pos.saturating_sub(pos).max(1);
            let s: String = run.iter().map(|r| r.c).collect();
            self.emit_text_or_path(&s, g, pos, baseline_px, span)?;
        }
        Ok(())
    }
    fn emit_text_or_path(
        &mut self,
        text: &str,
        g: Glyph,
        pos: usize,
        baseline_px: usize,
        span: usize,
    ) -> Result<()> {
        let base_hu = g.layout_units_hu();
        let baseline_px = if g.style.supscript {
            baseline_px.saturating_sub(hu_to_px((base_hu * 33 + 50) / 100))
        } else if g.style.subscript {
            baseline_px + hu_to_px((base_hu * 15 + 50) / 100)
        } else {
            baseline_px
        };
        if self.glyph_paths {
            let db = super::system_fonts();
            if let Some(fid) = self.font_cache.resolve_effective(
                &db,
                &self.layout.faces,
                g.face(),
                g.fallback_font,
                g.style.bold,
                g.style.italic,
            ) {
                let fsz_px = g.units_hu() as f64 / HU_PER_PX as f64;
                if let Some(d) = shape_run_to_svg_path_d(
                    &db,
                    fid,
                    text,
                    pos as f64,
                    baseline_px as f64,
                    fsz_px,
                    span as f64,
                ) {
                    if !d.is_empty() {
                        if self.svg.len() + self.front.len() + self.back.len() + d.len() + 64
                            > 128 * MIB
                        {
                            return Err(LIMIT.into());
                        }
                        write!(self.svg, r#"<path d="{d}""#)?;
                        if let Some(color) = g.style.color {
                            write!(self.svg, r##" fill="#{color:06x}""##)?;
                        } else {
                            self.svg.push_str(r##" fill="#1d2939""##);
                        }
                        self.svg.push_str("/>");
                    }
                    if g.style.underline {
                        let uy = baseline_px + 2;
                        let color = g.style.color.unwrap_or(0x1d2939);
                        write!(
                            self.svg,
                            r##"<line x1="{pos}" y1="{uy}" x2="{}" y2="{uy}" stroke="#{color:06x}" stroke-width="1"/>"##,
                            pos + span
                        )?;
                    }
                    return Ok(());
                }
            }
        }
        let fsz = fmt_px(g.units_hu());
        write!(
            self.svg,
            r#"<text x="{pos}" y="{baseline_px}" font-size="{fsz}" textLength="{span}" lengthAdjust="spacingAndGlyphs""#
        )?;
        if g.fallback_font > 0 {
            if let Some(fb) = fallback_svg_family(g.fallback_font) {
                write!(self.svg, r#" font-family="{}""#, escape(fb))?;
            }
        } else if g.face() != 0 {
            write!(
                self.svg,
                r#" font-family="{}""#,
                escape(&svg_font_family(&self.layout.faces[g.face() as usize - 1]))
            )?;
        }
        if g.style.bold {
            self.svg.push_str(r#" font-weight="bold""#);
        }
        if g.style.italic {
            self.svg.push_str(r#" font-style="italic""#);
        }
        if g.style.underline {
            self.svg.push_str(r#" text-decoration="underline""#);
        }
        if let Some(color) = g.style.color {
            write!(self.svg, r##" fill="#{color:06x}""##)?;
        }
        write!(self.svg, ">{}</text>", escape(text))?;
        Ok(())
    }
    fn emit_styled_text(
        &mut self,
        text: &str,
        style: Style,
        x_hu: usize,
        baseline_hu: usize,
        align: Align,
        room_hu: usize,
    ) -> Result<()> {
        let glyphs = make_glyphs(text, style, align, &self.layout, &mut self.font_cache);
        self.emit_glyphs(&glyphs, x_hu, baseline_hu, align, room_hu)
    }
    fn advance(&mut self, page: bool) -> Result<()> {
        self.flush_column_notes()?;
        let s = self.layout.sheet;
        self.collapse_prev_hu = 0;
        self.y_hu = s.hu_top();
        if !page && self.column + 1 < s.columns {
            self.column += 1;
            return Ok(());
        }
        self.flush_layers()?;
        if self.pages >= 1000 {
            return Err(LIMIT.into());
        }
        let top = if self.pages == 0 {
            0
        } else {
            self.extent + GAP
        };
        self.page_top = top;
        self.page_has_content = false;
        self.extent = top + s.height;
        self.widest = self.widest.max(s.width);
        self.pages += 1;
        self.column = 0;
        write!(
            self.svg,
            r#"<rect x="0" y="{top}" width="{}" height="{}" fill="white"/>"#,
            s.width, s.height
        )?;
        if let Some(d) = self.layout.decor.get(self.section) {
            let first = self.pages == self.section_start + 1;
            let header = d.header.clone();
            let footer = d.footer.clone();
            let numbering = d.numbering;
            let page_body_hu = s.hu_width().saturating_sub(s.hu_left() + s.hu_right());
            if let Some(item) = header {
                if !(item.text.is_empty() || item.hide && first) {
                    if item.style.units > 0 {
                        let indent_hu = item.para.indent_hu.max(0) as usize;
                        let x_hu = s.hu_left() + item.para.left_hu + indent_hu;
                        let ascent = (item.style.units as usize * 90 + 50) / 100;
                        let base_hu = s.hu_margin_top() + ascent;
                        self.emit_styled_text(
                            &item.text,
                            item.style,
                            x_hu,
                            base_hu,
                            item.para.align,
                            page_body_hu.saturating_sub(item.para.left_hu + indent_hu),
                        )?;
                    } else {
                        write!(
                            self.svg,
                            r#"<text x="{}" y="{}" font-size="13">{}</text>"#,
                            s.left,
                            top + s.top.saturating_sub(10),
                            escape(&item.text)
                        )?;
                    }
                }
            }
            if let Some(item) = footer {
                if !(item.text.is_empty() || item.hide && first) {
                    if item.style.units > 0 {
                        let indent_hu = item.para.indent_hu.max(0) as usize;
                        let x_hu = s.hu_left() + item.para.left_hu + indent_hu;
                        let base_hu = s.hu_height().saturating_sub(s.hu_bottom() / 2);
                        self.emit_styled_text(
                            &item.text,
                            item.style,
                            x_hu,
                            base_hu,
                            item.para.align,
                            page_body_hu.saturating_sub(item.para.left_hu + indent_hu),
                        )?;
                    } else {
                        write!(
                            self.svg,
                            r#"<text x="{}" y="{}" font-size="13">{}</text>"#,
                            s.left,
                            top + s.height - s.bottom / 2,
                            escape(&item.text)
                        )?;
                    }
                }
            }
            if let Some((start, hide)) = numbering {
                if !(first && hide) {
                    let number = if start == 0 {
                        self.pages
                    } else {
                        start + self.pages - self.section_start - 1
                    };
                    write!(
                        self.svg,
                        r#"<text x="{}" y="{}" font-size="13" text-anchor="middle">{number}</text>"#,
                        s.width / 2,
                        top + s.height - s.bottom / 2
                    )?;
                }
            }
        }
        self.layer_start = self.svg.len();
        Ok(())
    }
    fn reserve_hu(&mut self, h_hu: usize) -> Result<()> {
        let s = self.layout.sheet;
        if self.y_hu + h_hu + self.note_height_hu > s.hu_height() - s.hu_bottom() {
            self.advance(false)?
        }
        if self.svg.len() + self.front.len() + self.back.len() > 128 * MIB - 128 * 1024 {
            return Err(LIMIT.into());
        }
        Ok(())
    }
    fn left_hu(&self) -> usize {
        let s = self.layout.sheet;
        s.hu_left() + self.column * (s.body_hu() + s.hu_gap())
    }
    fn dimensions_hu(&self, id: u16, max_hu: usize) -> (usize, usize) {
        let p = &self.layout.images[id as usize - 1];
        let (pw, ph) = (p.hu_width(), p.hu_height());
        let room_hu = self.layout.sheet.room_hu().saturating_sub(20 * HU_PER_PX);
        let (w, h) = crate::geometry::fit(
            pw.min(u32::MAX as usize) as u32,
            ph.min(u32::MAX as usize) as u32,
            max_hu.min(pw).min(u32::MAX as usize) as u32,
            room_hu.min(ph).min(u32::MAX as usize) as u32,
        );
        (w as usize, h as usize)
    }
    #[allow(clippy::too_many_arguments)]
    fn picture_rect_hu(
        &self,
        id: u16,
        align: Align,
        x_hu: usize,
        y_hu: usize,
        baseline_hu: usize,
        pos_hu: usize,
        max_hu: usize,
    ) -> (usize, usize, usize, usize) {
        let (w_hu, h_hu) = self.dimensions_hu(id, max_hu);
        let pic = &self.layout.images[id as usize - 1];
        let s = self.layout.sheet;
        let mut px_hu = pos_hu;
        let mut py_hu = baseline_hu.saturating_sub(h_hu);
        if !pic.inline {
            let (base, room) = if pic.paper_x {
                (0, s.hu_width())
            } else if pic.page_x {
                (s.hu_left(), s.hu_width() - s.hu_left() - s.hu_right())
            } else {
                (x_hu, max_hu)
            };
            px_hu = (base + pic.align.unwrap_or(align).shift(room.saturating_sub(w_hu)))
                .saturating_add_signed(pic.hu_dx() as isize)
                .clamp(base, base + room.saturating_sub(w_hu));
            let (top_r, room_y) = if pic.paper_y {
                (0, s.hu_height())
            } else if pic.page_y {
                (s.hu_top(), s.room_hu())
            } else {
                (y_hu + 4 * HU_PER_PX, s.room_hu())
            };
            let shift = if pic.paper_y || pic.page_y {
                pic.vertical.shift(room_y.saturating_sub(h_hu))
            } else {
                0
            };
            py_hu = (top_r + shift)
                .saturating_add_signed(pic.hu_dy() as isize)
                .clamp(0, s.hu_height().saturating_sub(h_hu));
        }
        (px_hu, py_hu, w_hu, h_hu)
    }
    fn shape_dimensions_hu(&self, id: u16, max_hu: usize) -> (usize, usize) {
        let sh = &self.layout.shapes[id as usize - 1];
        if sh.overlay || sh.width_hu == 0 || sh.height_hu == 0 {
            return (
                sh.width_hu.min(self.layout.sheet.hu_width()),
                sh.height_hu.min(self.layout.sheet.hu_height()),
            );
        }
        let room_hu = self.layout.sheet.room_hu().saturating_sub(20 * HU_PER_PX);
        let (w, h) = crate::geometry::fit(
            sh.width_hu.min(u32::MAX as usize) as u32,
            sh.height_hu.min(u32::MAX as usize) as u32,
            max_hu.min(sh.width_hu).min(u32::MAX as usize) as u32,
            room_hu.min(sh.height_hu).min(u32::MAX as usize) as u32,
        );
        (w as usize, h as usize)
    }
    fn emit_shape_stroke_line(
        target: &mut String,
        coords: [usize; 4],
        stroke: ShapeStroke,
    ) -> Result<()> {
        if !stroke.visible {
            return Ok(());
        }
        let [x1, y1, x2, y2] = coords;
        let sw = (stroke.width_hu as f64 / HU_PER_PX as f64).clamp(0.8, 12.0);
        write!(
            target,
            r##"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" stroke="#{c:06x}" stroke-width="{sw:.1}"/>"##,
            c = stroke.color
        )?;
        Ok(())
    }
    fn emit_shape_rect(
        target: &mut String,
        rect: [usize; 4],
        stroke: ShapeStroke,
        fill: Option<u32>,
    ) -> Result<()> {
        let [x, y, w, h] = rect;
        if let Some(rgb) = fill {
            write!(
                target,
                r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#{rgb:06x}"/>"##
            )?;
        }
        if stroke.visible {
            let sw = (stroke.width_hu as f64 / HU_PER_PX as f64).clamp(0.8, 12.0);
            write!(
                target,
                r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="none" stroke="#{c:06x}" stroke-width="{sw:.1}"/>"##,
                c = stroke.color
            )?;
        }
        Ok(())
    }
    fn caption_metrics_hu(&self, pic: bool, index: usize) -> Option<(usize, usize)> {
        let cap = self.layout.captions.get(&(pic, index))?;
        if cap.style.units > 0 {
            let units = cap.style.units as usize;
            let asc = (units * 90 + 50) / 100;
            let baseline = cap.gap_hu + asc;
            let advance = if pic {
                let pct = match cap.style.line {
                    0 => 155,
                    v => v as usize,
                };
                cap.gap_hu + (units * pct + 50) / 100
            } else {
                let inline_tbl = self
                    .layout
                    .table_meta
                    .get(index)
                    .is_some_and(|m| m.treat_as_char);
                if inline_tbl {
                    let pct = match cap.style.line {
                        0 => 155,
                        v => v as usize,
                    };
                    cap.gap_hu + (units * pct + 50) / 100
                } else {
                    cap.gap_hu + units
                }
            };
            Some((baseline, advance.max(baseline)))
        } else {
            let h = if pic { 24 * HU_PER_PX } else { 22 * HU_PER_PX };
            Some((17 * HU_PER_PX, h))
        }
    }
    fn metrics_hu(&self, line: &[Glyph], max_hu: usize) -> (usize, usize) {
        let mut up = 0usize;
        let mut down = 0usize;
        let mut text_h = 0usize;
        let mut text_up = 0usize;
        let mut has_text = false;
        for g in line {
            if g.math != 0 {
                let eq = self.layout.equations.get(g.math as usize - 1).copied();
                let (a, b) = if let Some(e) = eq.filter(|e| e.height_hu > 0) {
                    let h = e.height_hu;
                    let u = (h * e.base_line as usize + 50) / 100;
                    let mut d = h.saturating_sub(u);
                    if !e.affect_lspacing && g.style.line > 100 {
                        d += g.units_hu() * (g.style.line as usize - 100) / 100;
                    }
                    (u + e.out_margin_hu[2], d + e.out_margin_hu[3])
                } else {
                    let f = self.formulas[g.math as usize - 1].as_ref().unwrap();
                    ((f.up + 3) * HU_PER_PX, (f.down + 3) * HU_PER_PX)
                };
                up = up.max(a);
                down = down.max(b);
            } else if g.shape != 0 {
                let sh = &self.layout.shapes[g.shape as usize - 1];
                if !sh.overlay {
                    let (_, sh_h) = self.shape_dimensions_hu(g.shape, max_hu);
                    up = up.max(sh_h + sh.out_margin_hu[2]);
                    down = down.max(sh.out_margin_hu[3]);
                }
            } else if g.picture != 0 {
                let pic = &self.layout.images[g.picture as usize - 1];
                if !pic.overlay {
                    let (_, ph) = self.dimensions_hu(g.picture, max_hu);
                    let extra_y = if pic.paper_y || pic.page_y {
                        0
                    } else {
                        (pic.hu_dy().max(0) as usize).min(
                            self.layout
                                .sheet
                                .room_hu()
                                .saturating_sub(ph + 8 * HU_PER_PX),
                        )
                    };
                    let line_below = if pic.width_hu > 0 && pic.inline && g.style.line > 100 {
                        g.units_hu() * (g.style.line as usize - 100) / 100
                    } else {
                        0
                    };
                    let top_pad = if pic.width_hu > 0 {
                        pic.out_margin_hu[2]
                    } else {
                        4 * HU_PER_PX
                    };
                    let cap_h = self
                        .caption_metrics_hu(true, g.picture as usize - 1)
                        .map_or(0, |(_, total)| total);
                    let bot = if cap_h > 0 {
                        cap_h + pic.out_margin_hu[3]
                    } else if pic.width_hu > 0 {
                        pic.out_margin_hu[3] + line_below
                    } else {
                        4 * HU_PER_PX
                    };
                    up = up.max(ph + top_pad + extra_y);
                    down = down.max(bot);
                }
            } else {
                has_text = true;
                let pct = match g.style.line {
                    0 => 150,
                    v => v as usize,
                };
                if g.style.units == 0 {
                    let h_px = (g.font as usize * pct + 50) / 100;
                    let asc_px = h_px * 3 / 4;
                    text_h = text_h.max(h_px * HU_PER_PX);
                    text_up = text_up.max(asc_px * HU_PER_PX);
                } else {
                    let units = g.layout_units_hu();
                    let h = if g.para.line_fixed_hu > 0 {
                        (g.para.line_fixed_hu as usize).max(HU_PER_PX)
                    } else if g.para.line_between_hu > 0 {
                        units + g.para.line_between_hu as usize
                    } else {
                        (units * pct + 50) / 100
                    };
                    // HWP places text baselines at 85% of the line's font height (lineseg.baseline / vertsize == 0.85).
                    let mut asc = ((units * 85 + 50) / 100).min(h);
                    let mut eff_h = h;
                    if g.style.supscript {
                        let sup_top = (units * 33 + 50) / 100 + (g.units_hu() * 85 + 50) / 100;
                        if sup_top > asc {
                            let extra = sup_top - asc;
                            asc = sup_top;
                            eff_h += extra;
                        }
                    } else if g.style.subscript {
                        let sub_bot = (units * 15 + 50) / 100 + (g.units_hu() * 20 + 50) / 100;
                        let cur_desc = eff_h.saturating_sub(asc);
                        if sub_bot > cur_desc {
                            eff_h += sub_bot - cur_desc;
                        }
                    }
                    text_h = text_h.max(eff_h);
                    text_up = text_up.max(asc);
                }
            }
        }
        if has_text {
            up = up.max(text_up);
            down = down.max(text_h.saturating_sub(text_up));
        }
        (up, down)
    }
    fn height_hu(&self, line: &[Glyph], max_hu: usize) -> usize {
        if line.is_empty() {
            return 24 * HU_PER_PX;
        }
        let (up, down) = self.metrics_hu(line, max_hu);
        up + down
    }
    fn visual_line_height_hu(&self, line: &[Glyph], max_hu: usize) -> usize {
        if line.is_empty() {
            return 0;
        }
        if line
            .iter()
            .any(|g| g.picture != 0 || g.math != 0 || g.shape != 0)
        {
            return self.height_hu(line, max_hu);
        }
        if line.iter().all(|g| g.style.units > 0) {
            let (up, _) = self.metrics_hu(line, max_hu);
            let mut vis_down = 0usize;
            for g in line {
                let d = if g.style.subscript {
                    (g.layout_units_hu() * 15 + 50) / 100 + (g.units_hu() * 20 + 50) / 100
                } else if g.style.supscript {
                    0
                } else {
                    g.layout_units_hu()
                        .saturating_sub((g.layout_units_hu() * 85 + 50) / 100)
                };
                vis_down = vis_down.max(d);
            }
            return up + vis_down;
        }
        line.iter().map(|g| g.layout_units_hu()).max().unwrap_or(0)
    }
    fn draw(
        &mut self,
        line: &[Glyph],
        x_hu: usize,
        y_hu: usize,
        max_hu: usize,
        scale_y: Option<f64>,
    ) -> Result<()> {
        if line.is_empty() {
            return Ok(());
        }
        self.page_has_content = true;
        let (up_hu, down_hu) = self.metrics_hu(line, max_hu);
        let height_hu = up_hu + down_hu;
        let baseline_hu = y_hu + up_hu;
        let y_px = self.page_top + hu_to_px(y_hu);
        let height_px = hu_to_px(height_hu).max(1);
        let baseline_px = self.page_top + hu_to_px(baseline_hu);
        if let Some(sy) = scale_y {
            write!(
                self.svg,
                r#"<g transform="translate(0 {y_px}) scale(1 {sy:.8}) translate(0 -{y_px})">"#
            )?;
        }
        let mut widths = Vec::with_capacity(line.len());
        let mut leaders = Vec::with_capacity(line.len());
        let mut cur_x_hu = 0usize;
        for (i, g) in line.iter().enumerate() {
            let (w, ldr) = if g.overlay {
                (0, TabLeader::None)
            } else if g.shape != 0 {
                (self.shape_dimensions_hu(g.shape, max_hu).0, TabLeader::None)
            } else if g.picture != 0 {
                (self.dimensions_hu(g.picture, max_hu).0, TabLeader::None)
            } else if g.c == '\t' {
                resolve_tab_advance(line, i, cur_x_hu, max_hu, &self.layout)
            } else {
                (g.width_hu(), TabLeader::None)
            };
            widths.push(w);
            leaders.push(ldr);
            cur_x_hu += w;
        }
        let mut width_hu = widths.iter().sum::<usize>().max(1);
        let mut condensed_spaces = false;
        if width_hu > max_hu && line[0].para.condense > 0 {
            let condense_pct = line[0].para.condense.min(25) as usize;
            let (space_w_hu, space_cap_hu) = line
                .iter()
                .zip(widths.iter())
                .filter(|(g, _)| g.c == ' ')
                .fold((0usize, 0usize), |(sw, cap), (_, &w)| {
                    (sw + w, cap + w.saturating_sub(HU_PER_PX))
                });
            let max_shrink = (space_w_hu * condense_pct / 100).min(space_cap_hu);
            let excess = width_hu - max_hu;
            if space_cap_hu > 0 && excess <= max_shrink {
                let mut remaining = excess;
                let mut rem_space = space_w_hu;
                for (g, w) in line.iter().zip(widths.iter_mut()) {
                    if g.c == ' ' && *w > HU_PER_PX && remaining > 0 {
                        let cut = ((*w as u64 * remaining as u64 + rem_space as u64 / 2)
                            / rem_space.max(1) as u64) as usize;
                        let max_cut = (*w - HU_PER_PX).min(remaining);
                        let actual = cut.min(max_cut);
                        rem_space = rem_space.saturating_sub(*w);
                        *w -= actual;
                        remaining -= actual;
                        if actual > 0 {
                            condensed_spaces = true;
                        }
                    }
                }
                if remaining > 0 {
                    for (g, w) in line.iter().zip(widths.iter_mut()) {
                        if g.c == ' ' && *w > HU_PER_PX && remaining > 0 {
                            let actual = (*w - HU_PER_PX).min(remaining);
                            *w -= actual;
                            remaining -= actual;
                            if actual > 0 {
                                condensed_spaces = true;
                            }
                        }
                    }
                }
                width_hu = widths.iter().sum::<usize>().max(1);
            }
        }
        if width_hu > max_hu {
            self.record_overflow(OverflowKind::Horizontal, width_hu, max_hu);
        }
        let fit =
            |v: usize| ((v as u128 * width_hu.min(max_hu) as u128) / width_hu as u128) as usize;
        let origin_hu = x_hu + line[0].align.shift(max_hu.saturating_sub(width_hu));
        let note_indices: Vec<_> = line
            .iter()
            .enumerate()
            .filter(|(_, v)| v.note != 0)
            .map(|(i, v)| (i, v.note as usize - 1))
            .collect();
        for (i, nidx) in note_indices {
            let note = self.layout.notes[nidx].clone();
            let marker = note
                .text
                .split_once(' ')
                .unwrap_or((&note.text, ""))
                .0
                .to_owned();
            let fn_line = self
                .layout
                .decor
                .get(self.section)
                .map(|d| d.footnote_line)
                .unwrap_or_default();
            let nh = Self::note_item_height_hu(&note);
            if self.col_notes.is_empty() {
                if fn_line.enabled && note.style.units > 0 {
                    self.note_height_hu += fn_line.above_line_hu + fn_line.below_line_hu;
                }
            } else if note.style.units > 0 {
                self.note_height_hu += fn_line.between_hu;
            }
            self.note_height_hu += nh;
            self.col_notes.push(note);
            let marker_x = hu_to_px(origin_hu + fit(widths[..=i].iter().sum()));
            self.check_budget()?;
            write!(
                self.svg,
                r#"<text x="{marker_x}" y="{}" font-size="10">{}</text>"#,
                baseline_px.saturating_sub(6),
                escape(&marker)
            )?;
        }
        let mut left_hu = 0usize;
        let mut index = 0usize;
        for run in line.chunk_by(|a, b| a.marked == b.marked) {
            let start_hu = left_hu;
            left_hu += widths[index..index + run.len()].iter().sum::<usize>();
            index += run.len();
            if run[0].marked {
                let rx = hu_to_px(origin_hu + fit(start_hu));
                let re = hu_to_px(origin_hu + fit(left_hu));
                write!(
                    self.svg,
                    r##"<rect x="{rx}" y="{y_px}" width="{}" height="{height_px}" fill="#ffe58a"/>"##,
                    re.saturating_sub(rx).max(1)
                )?;
                self.highlights += 1;
            }
        }
        left_hu = 0;
        index = 0;
        let smart_tabs: Vec<bool> = line
            .iter()
            .map(|g| {
                g.c == '\t'
                    && (g.tab_idx != 0 || self.layout.tab_defs.contains_key(&g.para.tab_pr_id))
            })
            .collect();
        let mut run_start_idx = 0usize;
        while run_start_idx < line.len() {
            let mut run_end_idx = run_start_idx + 1;
            let a = line[run_start_idx];
            if a.math == 0
                && a.picture == 0
                && a.shape == 0
                && !smart_tabs[run_start_idx]
                && !(condensed_spaces && a.c == ' ')
            {
                while run_end_idx < line.len() {
                    let b = line[run_end_idx];
                    if a.style == b.style
                        && b.math == 0
                        && b.picture == 0
                        && b.shape == 0
                        && !smart_tabs[run_end_idx]
                        && !(condensed_spaces && b.c == ' ')
                        && ((continues_cluster(line[run_end_idx - 1].c, b.c)
                            && a.fallback_font == b.fallback_font)
                            || (a.face() == b.face()
                                && a.fallback_font == b.fallback_font
                                && a.units_hu() == b.units_hu()))
                    {
                        run_end_idx += 1;
                    } else {
                        break;
                    }
                }
            }
            let run = &line[run_start_idx..run_end_idx];
            let run_idx = run_start_idx;
            run_start_idx = run_end_idx;
            if self.svg.len() + self.front.len() + self.back.len() > 128 * MIB - 128 * 1024 {
                return Err(LIMIT.into());
            }
            let g = run[0];
            let start_hu = left_hu;
            left_hu += widths[index..index + run.len()].iter().sum::<usize>();
            index += run.len();
            if condensed_spaces && run.len() == 1 && g.c == ' ' {
                continue;
            }
            let pos_hu = origin_hu + fit(start_hu);
            let end_hu = origin_hu + fit(left_hu);
            let pos = hu_to_px(pos_hu);
            let span = hu_to_px(end_hu).saturating_sub(pos).max(1);
            if smart_tabs[run_idx] {
                let ldr = leaders[run_idx];
                if ldr != TabLeader::None && span >= 4 {
                    let ly = baseline_px.saturating_sub(3);
                    let lx1 = pos + 2;
                    let lx2 = (pos + span).saturating_sub(2);
                    if lx2 > lx1 {
                        let color = g.style.color.unwrap_or(0x1d2939);
                        let dash = match ldr {
                            TabLeader::Dot => r#" stroke-dasharray="1 3""#,
                            TabLeader::Dash => r#" stroke-dasharray="4 3""#,
                            TabLeader::Solid | TabLeader::None => "",
                        };
                        write!(
                            self.svg,
                            r##"<line x1="{lx1}" y1="{ly}" x2="{lx2}" y2="{ly}" stroke="#{color:06x}" stroke-width="0.8"{dash}/>"##
                        )?;
                    }
                }
                continue;
            }
            if g.shape != 0 {
                let sidx = g.shape as usize - 1;
                let sh = self.layout.shapes[sidx].clone();
                let (w_hu, h_hu) = self.shape_dimensions_hu(g.shape, max_hu);
                let s = self.layout.sheet;
                let mut px_hu = pos_hu;
                let mut py_hu = baseline_hu.saturating_sub(h_hu);
                if !sh.inline {
                    let (base, room) = if sh.paper_x {
                        (0, s.hu_width())
                    } else if sh.page_x {
                        (s.hu_left(), s.hu_width() - s.hu_left() - s.hu_right())
                    } else {
                        (x_hu, max_hu)
                    };
                    px_hu = (base + sh.align.unwrap_or(g.align).shift(room.saturating_sub(w_hu)))
                        .saturating_add_signed(sh.dx_hu as isize)
                        .clamp(base, base + room.saturating_sub(w_hu));
                    let (top_r, room_y) = if sh.paper_y {
                        (0, s.hu_height())
                    } else if sh.page_y {
                        (s.hu_top(), s.room_hu())
                    } else {
                        (y_hu + sh.out_margin_hu[2], s.room_hu())
                    };
                    let shift = if sh.paper_y || sh.page_y {
                        sh.vertical.shift(room_y.saturating_sub(h_hu))
                    } else {
                        0
                    };
                    py_hu = (top_r + shift)
                        .saturating_add_signed(sh.dy_hu as isize)
                        .clamp(0, s.hu_height().saturating_sub(h_hu));
                }
                match sh.kind {
                    ShapeKind::Line {
                        x1_hu,
                        y1_hu,
                        x2_hu,
                        y2_hu,
                        stroke,
                    } => {
                        let sx = if sh.width_hu > 0 {
                            w_hu as f64 / sh.width_hu as f64
                        } else {
                            1.0
                        };
                        let sy = if sh.height_hu > 0 {
                            h_hu as f64 / sh.height_hu as f64
                        } else {
                            1.0
                        };
                        let ax1 = hu_to_px(
                            px_hu.saturating_add_signed((x1_hu as f64 * sx).round() as isize),
                        );
                        let ay1 = self.page_top
                            + hu_to_px(
                                py_hu.saturating_add_signed((y1_hu as f64 * sy).round() as isize),
                            );
                        let ax2 = hu_to_px(
                            px_hu.saturating_add_signed((x2_hu as f64 * sx).round() as isize),
                        );
                        let ay2 = self.page_top
                            + hu_to_px(
                                py_hu.saturating_add_signed((y2_hu as f64 * sy).round() as isize),
                            );
                        let layer = if sh.behind {
                            &mut self.back
                        } else if sh.overlay {
                            &mut self.front
                        } else {
                            &mut self.svg
                        };
                        Self::emit_shape_stroke_line(layer, [ax1, ay1, ax2, ay2], stroke)?;
                    }
                    ShapeKind::Rect {
                        stroke,
                        fill,
                        text_margin_hu,
                        vert_align,
                        ..
                    } => {
                        let has_text = self.shape_texts.get(sidx).is_some_and(|v| !v.is_empty());
                        let rx = hu_to_px(px_hu);
                        let ry = self.page_top + hu_to_px(py_hu);
                        let rw = hu_to_px(px_hu + w_hu).saturating_sub(rx).max(1);
                        let rh = hu_to_px(py_hu + h_hu).saturating_sub(ry).max(1);
                        // Paint text-bearing rects into main SVG before their text so fill never obscures text.
                        let layer = if sh.behind {
                            &mut self.back
                        } else if sh.overlay && !has_text {
                            &mut self.front
                        } else {
                            &mut self.svg
                        };
                        Self::emit_shape_rect(layer, [rx, ry, rw, rh], stroke, fill)?;
                        if has_text {
                            let inner_w = w_hu
                                .saturating_sub(text_margin_hu[0] + text_margin_hu[1])
                                .max(HU_PER_PX);
                            let owned = self.shape_texts[sidx].clone();
                            let lines = wrap_cell_lines(&owned, inner_w, &self.layout, None)?;
                            let mut content_h = 0usize;
                            for (li, &(l, _, lroom, lead)) in lines.iter().enumerate() {
                                if li + 1 == lines.len() {
                                    content_h += if l.is_empty() {
                                        if lead.style.units > 0 {
                                            lead.units_hu()
                                        } else {
                                            12 * HU_PER_PX
                                        }
                                    } else {
                                        self.visual_line_height_hu(l, lroom)
                                    };
                                } else {
                                    content_h += self.cell_line_height_hu(l, lroom, lead);
                                }
                            }
                            let avail_v =
                                h_hu.saturating_sub(text_margin_hu[2] + text_margin_hu[3]);
                            let shift = vert_align.shift(avail_v.saturating_sub(content_h));
                            let mut top_hu = py_hu + text_margin_hu[2] + shift;
                            for &(l, x_off, lroom, lead) in &lines {
                                if l.is_empty() {
                                    top_hu += empty_line_height_hu(lead);
                                } else {
                                    self.draw(
                                        l,
                                        px_hu + text_margin_hu[0] + x_off,
                                        top_hu,
                                        lroom,
                                        None,
                                    )?;
                                    top_hu += self.height_hu(l, lroom);
                                }
                            }
                        }
                    }
                    ShapeKind::FlowBox { stroke, fill } => {
                        if stroke.visible || fill.is_some() {
                            let rx = hu_to_px(px_hu);
                            let ry = self.page_top + hu_to_px(py_hu);
                            let rw = hu_to_px(px_hu + w_hu).saturating_sub(rx).max(1);
                            let rh = hu_to_px(py_hu + h_hu).saturating_sub(ry).max(1);
                            let layer = if sh.behind {
                                &mut self.back
                            } else {
                                &mut self.svg
                            };
                            Self::emit_shape_rect(layer, [rx, ry, rw, rh], stroke, fill)?;
                        }
                        if py_hu > self.y_hu {
                            self.y_hu = py_hu;
                        }
                    }
                    ShapeKind::Group { children } => {
                        let sx = if sh.width_hu > 0 {
                            w_hu as f64 / sh.width_hu as f64
                        } else {
                            1.0
                        };
                        let sy = if sh.height_hu > 0 {
                            h_hu as f64 / sh.height_hu as f64
                        } else {
                            1.0
                        };
                        let scaled_down = sx < 0.995 || sy < 0.995;
                        for ch in children {
                            self.check_budget()?;
                            match ch.kind {
                                GroupChildKind::Pic { image_idx } => {
                                    let Some(pic) = self.layout.images.get(image_idx) else {
                                        continue;
                                    };
                                    if pic.data.is_empty() {
                                        continue;
                                    }
                                    let cx_hu = px_hu.saturating_add_signed(
                                        (ch.x_hu as f64 * sx).round() as isize,
                                    );
                                    let cy_hu = py_hu.saturating_add_signed(
                                        (ch.y_hu as f64 * sy).round() as isize,
                                    );
                                    let cw_hu =
                                        ((ch.width_hu as f64 * sx).round() as usize).max(HU_PER_PX);
                                    let ch_hu = ((ch.height_hu as f64 * sy).round() as usize)
                                        .max(HU_PER_PX);
                                    let cx = hu_to_px(cx_hu);
                                    let cy = self.page_top + hu_to_px(cy_hu);
                                    let cw = hu_to_px(cx_hu + cw_hu).saturating_sub(cx).max(1);
                                    let ch_px = hu_to_px(cy_hu + ch_hu)
                                        .saturating_sub(hu_to_px(cy_hu))
                                        .max(1);
                                    let layer = if sh.behind {
                                        &mut self.back
                                    } else if sh.overlay {
                                        &mut self.front
                                    } else {
                                        &mut self.svg
                                    };
                                    write!(
                                        layer,
                                        r#"<image x="{cx}" y="{cy}" width="{cw}" height="{ch_px}" preserveAspectRatio="none" href="data:image/png;base64,{}"/>"#,
                                        pic.data
                                    )?;
                                    self.pictures += 1;
                                    if scaled_down {
                                        self.scaled += 1;
                                    }
                                }
                                GroupChildKind::Rect { stroke, fill } => {
                                    let cx_hu = px_hu.saturating_add_signed(
                                        (ch.x_hu as f64 * sx).round() as isize,
                                    );
                                    let cy_hu = py_hu.saturating_add_signed(
                                        (ch.y_hu as f64 * sy).round() as isize,
                                    );
                                    let max_w = (px_hu + w_hu).saturating_sub(cx_hu);
                                    let max_h = (py_hu + h_hu).saturating_sub(cy_hu);
                                    let cw_hu = ((ch.width_hu as f64 * sx).round() as usize)
                                        .min(max_w)
                                        .max(HU_PER_PX);
                                    let ch_hu = ((ch.height_hu as f64 * sy).round() as usize)
                                        .min(max_h)
                                        .max(HU_PER_PX);
                                    let cx = hu_to_px(cx_hu);
                                    let cy = self.page_top + hu_to_px(cy_hu);
                                    let cw = hu_to_px(cx_hu + cw_hu).saturating_sub(cx).max(1);
                                    let ch_px = hu_to_px(cy_hu + ch_hu)
                                        .saturating_sub(hu_to_px(cy_hu))
                                        .max(1);
                                    let layer = if sh.behind {
                                        &mut self.back
                                    } else if sh.overlay {
                                        &mut self.front
                                    } else {
                                        &mut self.svg
                                    };
                                    Self::emit_shape_rect(
                                        layer,
                                        [cx, cy, cw, ch_px],
                                        stroke,
                                        fill,
                                    )?;
                                }
                                GroupChildKind::Line {
                                    x1_hu,
                                    y1_hu,
                                    x2_hu,
                                    y2_hu,
                                    stroke,
                                } => {
                                    let ax1 = hu_to_px(px_hu.saturating_add_signed(
                                        (x1_hu as f64 * sx).round() as isize,
                                    ));
                                    let ay1 = self.page_top
                                        + hu_to_px(py_hu.saturating_add_signed(
                                            (y1_hu as f64 * sy).round() as isize,
                                        ));
                                    let ax2 = hu_to_px(px_hu.saturating_add_signed(
                                        (x2_hu as f64 * sx).round() as isize,
                                    ));
                                    let ay2 = self.page_top
                                        + hu_to_px(py_hu.saturating_add_signed(
                                            (y2_hu as f64 * sy).round() as isize,
                                        ));
                                    let layer = if sh.behind {
                                        &mut self.back
                                    } else if sh.overlay {
                                        &mut self.front
                                    } else {
                                        &mut self.svg
                                    };
                                    Self::emit_shape_stroke_line(
                                        layer,
                                        [ax1, ay1, ax2, ay2],
                                        stroke,
                                    )?;
                                }
                            }
                        }
                    }
                }
                continue;
            }
            if g.picture != 0 {
                let (px_hu, py_hu, w_hu, h_hu) = self.picture_rect_hu(
                    g.picture,
                    g.align,
                    x_hu,
                    y_hu,
                    baseline_hu,
                    pos_hu,
                    max_hu,
                );
                let pic = &self.layout.images[g.picture as usize - 1];
                let w_px = hu_to_px(w_hu).max(1);
                let h_px = hu_to_px(h_hu).max(1);
                let span_px = if pic.overlay { w_px } else { span };
                if w_hu < pic.hu_width() || h_hu < pic.hu_height() {
                    self.scaled += 1
                }
                let px = hu_to_px(px_hu);
                let py = self.page_top + hu_to_px(py_hu);
                let layer = if pic.behind {
                    &mut self.back
                } else if pic.overlay {
                    &mut self.front
                } else {
                    &mut self.svg
                };
                write!(
                    layer,
                    r#"<image x="{px}" y="{py}" width="{span_px}" height="{h_px}" preserveAspectRatio="none" href="data:image/png;base64,{}"/>"#,
                    pic.data
                )?;
                if let Some(cap) = self
                    .layout
                    .captions
                    .get(&(true, g.picture as usize - 1))
                    .cloned()
                {
                    if cap.style.units > 0 && !pic.behind && !pic.overlay {
                        if let Some((base_off_hu, _)) =
                            self.caption_metrics_hu(true, g.picture as usize - 1)
                        {
                            self.emit_styled_text(
                                &cap.text,
                                cap.style,
                                x_hu,
                                py_hu + h_hu + base_off_hu,
                                cap.align,
                                max_hu,
                            )?;
                        }
                    } else {
                        write!(
                            layer,
                            r#"<text x="{}" y="{}" text-anchor="middle" font-size="13">{}</text>"#,
                            px + span_px / 2,
                            py + h_px + 17,
                            escape(&cap.text)
                        )?;
                    }
                }
                self.pictures += 1;
                continue;
            }
            if g.math != 0 {
                let f = self.formulas[g.math as usize - 1].as_ref().unwrap();
                let eq = self.layout.equations.get(g.math as usize - 1).copied();
                if let Some(e) = eq.filter(|e| e.width_hu > 0 && e.height_hu > 0) {
                    let box_w = e.width_hu as f64 / HU_PER_PX as f64;
                    let box_h = e.height_hu as f64 / HU_PER_PX as f64;
                    let nat_w = (f.width.max(1) + 4) as f64;
                    let nat_h = (f.up + f.down).max(1) as f64;
                    let sx = (span as f64 / nat_w).min(box_w / nat_w);
                    let sy = (box_h / nat_h).min(sx * 1.25);
                    let s = sx.min(sy).clamp(0.25, 4.0);
                    let eq_up_hu = (e.height_hu * e.base_line as usize + 50) / 100;
                    let box_top_px = self.page_top as f64
                        + baseline_hu.saturating_sub(eq_up_hu) as f64 / HU_PER_PX as f64;
                    let base_px = self.page_top as f64 + baseline_hu as f64 / HU_PER_PX as f64;
                    let min_ty = box_top_px + f.up as f64 * s;
                    let max_ty = (box_top_px + box_h - f.down as f64 * s).max(min_ty);
                    let tx = pos as f64 + e.out_margin_hu[0] as f64 / HU_PER_PX as f64;
                    let ty = base_px.clamp(min_ty, max_ty);
                    write!(
                        self.svg,
                        r#"<g transform="translate({tx:.2} {ty:.2}) scale({s:.5} {s:.5}) translate(2 0)" font-family="Cambria Math, STIX Two Math, serif">{}</g>"#,
                        f.svg
                    )?;
                } else {
                    let scale = span as f64 / (f.width + 4) as f64;
                    write!(
                        self.svg,
                        r#"<g transform="translate({pos} {baseline_px}) scale({scale:.5} 1) translate(2 0)" font-family="Cambria Math, STIX Two Math, serif">{}</g>"#,
                        f.svg
                    )?;
                }
                continue;
            }
            let mut text = String::new();
            for glyph in run {
                if glyph.c == '\t' {
                    text.push_str("    ")
                } else {
                    text.push(glyph.c)
                }
            }
            self.emit_text_or_path(&text, g, pos, baseline_px, span)?;
        }
        if scale_y.is_some() {
            self.svg.push_str("</g>");
        }
        if !line[0].block {
            self.lines += 1
        }
        Ok(())
    }
    fn heading_prefix(&mut self, g: Glyph) -> (Option<String>, usize) {
        let p = g.para;
        if p.heading_kind == HeadingKind::None || g.picture != 0 || g.math != 0 || g.shape != 0 {
            return (None, 0);
        }
        let num_id = if p.heading_id != 0 {
            p.heading_id
        } else if p.heading_kind == HeadingKind::Outline {
            self.layout
                .decor
                .get(self.section)
                .map_or(0, |d| d.outline_id)
        } else {
            0
        };
        let Some(heads) = self.layout.numberings.get(&num_id) else {
            return (None, 0);
        };
        let Some(head) = heads.iter().find(|h| h.level == p.heading_level + 1) else {
            return (None, 0);
        };
        let offset_hu = if head.offset_percent {
            (g.units_hu() * head.text_offset + 50) / 100
        } else {
            head.text_offset
        };
        if p.heading_kind == HeadingKind::Outline && head.template.is_empty() {
            return (None, offset_hu);
        }
        let entry = self.counters.entry(num_id).or_insert([0; 10]);
        let lv = (p.heading_level as usize).min(9);
        entry[lv] = if entry[lv] == 0 {
            head.start.max(1)
        } else {
            entry[lv].saturating_add(1)
        };
        for slot in &mut entry[lv + 1..] {
            *slot = 0;
        }
        let label = format_para_head(head, heads, entry);
        if label.is_empty() {
            (None, offset_hu)
        } else {
            (Some(label), offset_hu)
        }
    }
    fn paragraph(&mut self, mut g: &[Glyph]) -> Result<()> {
        let max_hu = self.layout.sheet.body_hu();
        let mut first = true;
        let mut side: Option<(usize, usize, usize, usize)> = None;
        while !g.is_empty() {
            if g[0].skip {
                g = &g[1..];
                continue;
            }
            // Never carry an exclusion into a new column, table or picture.
            if let Some((x_hu, room_hu, top_hu, bottom_hu)) = side {
                if self.y_hu >= bottom_hu {
                    side = None;
                } else {
                    let para = g[0].para;
                    let pre_hu = if first && self.y_hu > self.layout.sheet.hu_top() {
                        para.prev_hu.saturating_sub(self.collapse_prev_hu)
                    } else {
                        0
                    };
                    let mut probe = g;
                    let (probe_line, _) = take_line(&mut probe, max_hu, &self.layout);
                    let probe_vis = if probe_line.is_empty() {
                        empty_line_height_hu(g[0])
                    } else {
                        let (up_hu, _) = self.metrics_hu(probe_line, max_hu);
                        up_hu.max(self.visual_line_height_hu(probe_line, max_hu))
                    };
                    if self.y_hu + pre_hu + probe_vis > top_hu {
                        let mut rest = g;
                        let (line, hard) = take_line(&mut rest, room_hu, &self.layout);
                        let h_hu = if line.is_empty() {
                            empty_line_height_hu(g[0])
                        } else {
                            self.height_hu(line, room_hu)
                        };
                        let fit_hu = if line.is_empty() {
                            if g[0].style.units > 0 {
                                g[0].units_hu().min(h_hu)
                            } else {
                                h_hu
                            }
                        } else if line.iter().any(|c| c.style.units > 0) {
                            self.visual_line_height_hu(line, room_hu).min(h_hu)
                        } else {
                            h_hu
                        };
                        let notes_hu = self.pending_notes_height_hu(line);
                        let col_limit =
                            self.layout.sheet.hu_height().saturating_sub(
                                self.layout.sheet.hu_bottom() + self.note_height_hu,
                            );
                        let cand_y = self.y_hu + pre_hu;
                        if cand_y + fit_hu <= bottom_hu
                            && cand_y + fit_hu + notes_hu <= col_limit
                            && (notes_hu == 0 || bottom_hu + notes_hu <= col_limit)
                            && line
                                .iter()
                                .all(|c| c.picture == 0 && c.shape == 0 && c.width_hu() <= room_hu)
                        {
                            self.y_hu = cand_y;
                            self.collapse_prev_hu = 0;
                            self.reserve_hu(fit_hu + notes_hu)?;
                            self.draw(line, x_hu, self.y_hu, room_hu, None)?;
                            first = hard;
                            if first {
                                self.y_hu += para.next_hu;
                            }
                            self.y_hu += h_hu;
                            g = rest;
                            continue;
                        }
                        self.y_hu = self.y_hu.max(bottom_hu).min(col_limit);
                        side = None;
                    }
                }
            }
            let para = g[0].para;
            let left_m = para.left_hu.min(max_hu / 2);
            let right_m = para.right_hu.min((max_hu - left_m) / 2);
            let para_max = max_hu.saturating_sub(left_m + right_m).max(HU_PER_PX);
            let limit = if self.reflow { para_max } else { usize::MAX };
            // Look ahead only inside this flow segment. Explicit column/page
            // breaks, tables and floating objects remain hard boundaries.
            if g[0].keep_next && self.y_hu > self.layout.sheet.hu_top() {
                let mut rest = g;
                let mut total = 0usize;
                while !rest.is_empty() {
                    let (part, hard) = take_line(&mut rest, limit, &self.layout);
                    if part.iter().any(|c| c.picture != 0) {
                        break;
                    }
                    total += self.height_hu(part, para_max);
                    if total > self.layout.sheet.room_hu() {
                        break;
                    }
                    if hard {
                        if !rest.is_empty() {
                            let (next, _) = take_line(&mut rest, limit, &self.layout);
                            let required = total + self.height_hu(next, para_max);
                            if !next.is_empty()
                                && !next.iter().any(|c| c.picture != 0)
                                && required <= self.layout.sheet.room_hu()
                                && self.y_hu + required
                                    > self.layout.sheet.hu_height() - self.layout.sheet.hu_bottom()
                            {
                                self.advance(false)?;
                                self.kept_headings += 1;
                            }
                        }
                        break;
                    }
                }
            }
            let start = first;
            let mut prefix_glyphs = None;
            let mut line_indent_hu = 0usize;
            if g[0].align == Align::Left && g[0].picture == 0 && g[0].math == 0 && g[0].shape == 0 {
                if start {
                    let (label, offset_hu) = self.heading_prefix(g[0]);
                    if let Some(lbl) = label {
                        let lbl_glyphs = make_glyphs(
                            &lbl,
                            g[0].style,
                            Align::Left,
                            &self.layout,
                            &mut self.font_cache,
                        );
                        let lbl_w: usize = lbl_glyphs.iter().map(|c| c.width_hu()).sum();
                        line_indent_hu = (lbl_w + offset_hu).min(para_max / 2);
                        prefix_glyphs = Some(lbl_glyphs);
                    } else if offset_hu > 0 {
                        line_indent_hu = offset_hu.min(para_max / 2);
                    } else if para.indent_hu > 0 {
                        line_indent_hu = (para.indent_hu as usize).min(para_max / 2);
                    }
                } else if para.indent_hu < 0 {
                    line_indent_hu = (para.indent_hu.unsigned_abs() as usize).min(para_max / 2);
                }
            }
            let line_max = if limit == usize::MAX {
                usize::MAX
            } else {
                limit.saturating_sub(line_indent_hu).max(HU_PER_PX)
            };
            let lead_g = g[0];
            let (line, hard) = take_line(&mut g, line_max, &self.layout);
            first = hard;
            let h_hu = if line.is_empty() {
                empty_line_height_hu(lead_g)
            } else {
                self.height_hu(line, para_max.saturating_sub(line_indent_hu))
            };
            // In HWP, trailing inter-line spacing below a line does not trigger a page break:
            // a line fits on the current page when its visual body fits within the bottom margin.
            let fit_hu = if line.is_empty() {
                if lead_g.style.units > 0 {
                    lead_g.units_hu().min(h_hu)
                } else {
                    h_hu
                }
            } else if line.iter().any(|g| g.style.units > 0) {
                self.visual_line_height_hu(line, para_max.saturating_sub(line_indent_hu))
                    .min(h_hu)
            } else {
                h_hu
            };
            let notes_hu = self.pending_notes_height_hu(line);
            if start {
                self.y_hu += para.prev_hu.saturating_sub(self.collapse_prev_hu);
            }
            self.collapse_prev_hu = 0;
            let col_bottom = self
                .layout
                .sheet
                .hu_height()
                .saturating_sub(self.layout.sheet.hu_bottom());
            if line.is_empty()
                && prefix_glyphs.is_none()
                && self.y_hu + fit_hu + self.note_height_hu > col_bottom
                && g.iter().all(|c| {
                    c.skip
                        || (matches!(c.c, '\n' | ' ' | '\t')
                            && c.picture == 0
                            && c.math == 0
                            && c.shape == 0
                            && c.note == 0
                            && c.para.heading_kind == HeadingKind::None)
                })
            {
                break;
            }
            let prior_page = (self.pages, self.column);
            self.reserve_hu(fit_hu + notes_hu)?;
            if (self.pages, self.column) != prior_page {
                side = None;
                if start && para.prev_hu > 0 {
                    let max_prev = col_bottom.saturating_sub(self.y_hu + fit_hu + notes_hu);
                    self.y_hu += para.prev_hu.min(max_prev);
                }
            }
            if let Some(lbl_glyphs) = prefix_glyphs {
                let up_hu = if line.is_empty() {
                    empty_line_height_hu(lead_g) * 3 / 4
                } else {
                    self.metrics_hu(line, para_max.saturating_sub(line_indent_hu))
                        .0
                };
                self.emit_glyphs(
                    &lbl_glyphs,
                    self.left_hu() + left_m,
                    self.y_hu + up_hu,
                    Align::Left,
                    line_indent_hu,
                )?;
            }
            let line_x_hu = self.left_hu() + left_m + line_indent_hu;
            let line_room_hu = para_max.saturating_sub(line_indent_hu);
            let line_y_hu = self.y_hu;
            self.draw(line, line_x_hu, line_y_hu, line_room_hu, None)?;
            if first {
                self.y_hu += para.next_hu;
            }
            if self.reflow && line.len() == 1 && line[0].block && line[0].picture != 0 {
                let id = line[0].picture;
                let pic = &self.layout.images[id as usize - 1];
                if pic.square
                    && !pic.page_x
                    && !pic.paper_x
                    && !pic.page_y
                    && !pic.paper_y
                    && pic.hu_dy() >= 0
                {
                    let up_hu = self.metrics_hu(line, line_room_hu).0;
                    let (px_hu, py_hu, w_hu, pic_h_hu) = self.picture_rect_hu(
                        id,
                        line[0].align,
                        line_x_hu,
                        line_y_hu,
                        line_y_hu + up_hu,
                        line_x_hu,
                        line_room_hu,
                    );
                    let col_left = self.left_hu();
                    let left_hu = px_hu.saturating_sub(col_left);
                    let right_hu = max_hu.saturating_sub(left_hu + w_hu);
                    // Flow through the larger contiguous side, with an 8px gutter.
                    let gutter = 8 * HU_PER_PX;
                    let room_hu = left_hu.max(right_hu).saturating_sub(gutter);
                    if room_hu >= 64 * HU_PER_PX && !g.is_empty() {
                        let x_hu = col_left
                            + if right_hu > left_hu {
                                left_hu + w_hu + gutter
                            } else {
                                0
                            };
                        let pic_top_hu = py_hu;
                        let pic_bot_hu = (py_hu + pic_h_hu).min(col_bottom);
                        side = Some((x_hu, room_hu, pic_top_hu, pic_bot_hu));
                        first = true;
                        self.y_hu = line_y_hu;
                        self.wrapped += 1;
                        continue;
                    }
                }
            }
            self.y_hu += h_hu;
        }
        if let Some((_, _, _, bottom_hu)) = side {
            self.y_hu = self.y_hu.max(bottom_hu);
        }
        Ok(())
    }
    fn emit_cell_box(
        &mut self,
        rect: [usize; 4],
        bf_id: u16,
        draw_top: bool,
        draw_bottom: bool,
    ) -> Result<()> {
        let [x_px, y_px, w_px, h_px] = rect;
        self.check_budget()?;
        self.page_has_content = true;
        if let Some(bf) = self.layout.border_fills.get(&bf_id).copied() {
            if let Some(rgb) = bf.fill {
                write!(
                    self.svg,
                    r##"<rect x="{x_px}" y="{y_px}" width="{w_px}" height="{h_px}" fill="#{rgb:06x}"/>"##
                )?;
            }
            let [l, r, t, b] = bf.sides;
            let top_on = draw_top && t.visible;
            let bot_on = draw_bottom && b.visible;
            if l.visible
                && r.visible
                && top_on
                && bot_on
                && l.color == r.color
                && l.color == t.color
                && l.color == b.color
                && l.width_tenth_px == r.width_tenth_px
                && l.width_tenth_px == t.width_tenth_px
                && l.width_tenth_px == b.width_tenth_px
            {
                let sw = l.width_tenth_px as f64 / 10.0;
                write!(
                    self.svg,
                    r##"<rect x="{x_px}" y="{y_px}" width="{w_px}" height="{h_px}" fill="none" stroke="#{c:06x}" stroke-width="{sw:.1}"/>"##,
                    c = l.color
                )?;
                return Ok(());
            }
            let edges = [
                (l.visible, l, x_px, y_px, x_px, y_px + h_px),
                (r.visible, r, x_px + w_px, y_px, x_px + w_px, y_px + h_px),
                (top_on, t, x_px, y_px, x_px + w_px, y_px),
                (bot_on, b, x_px, y_px + h_px, x_px + w_px, y_px + h_px),
            ];
            for (on, side, x1, y1, x2, y2) in edges {
                if on {
                    let sw = side.width_tenth_px as f64 / 10.0;
                    write!(
                        self.svg,
                        r##"<line x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}" stroke="#{c:06x}" stroke-width="{sw:.1}"/>"##,
                        c = side.color
                    )?;
                }
            }
            return Ok(());
        }
        if draw_top && draw_bottom {
            write!(
                self.svg,
                r##"<rect x="{x_px}" y="{y_px}" width="{w_px}" height="{h_px}" fill="none" stroke="#000000"/>"##
            )?;
        } else {
            let top_edge = if draw_top {
                format!("M{x_px} {y_px}h{w_px}")
            } else {
                String::new()
            };
            let bottom_edge = if draw_bottom {
                format!("M{x_px} {}h{w_px}", y_px + h_px)
            } else {
                String::new()
            };
            write!(
                self.svg,
                r##"<path d="M{x_px} {y_px}v{h_px}M{} {y_px}v{h_px}{top_edge}{bottom_edge}" fill="none" stroke="#000000"/>"##,
                x_px + w_px
            )?;
        }
        Ok(())
    }
    fn cell_line_height_hu(&self, line: &[Glyph], line_room: usize, lead: Glyph) -> usize {
        if line.is_empty() {
            empty_line_height_hu(lead)
        } else {
            self.height_hu(line, line_room)
        }
    }
    fn plan_table<'a>(
        &self,
        index: usize,
        max_hu: usize,
        ctx: &TableCtx<'a>,
        budget: &mut PlanBudget,
    ) -> Result<Option<TablePlan<'a>>> {
        let t = &ctx.info.tables[index];
        let Some(grid) = ctx.hierarchy.grids[index] else {
            return Ok(None);
        };
        let meta = self.layout.table_meta.get(index);
        let has_xml = meta.is_some_and(|m| !m.cells.is_empty());
        let nested = ctx.hierarchy.depth[index] > 0;
        let min_avg = if nested && has_xml {
            4 * HU_PER_PX
        } else {
            18 * HU_PER_PX
        };
        if max_hu / grid.cols < min_avg {
            return Ok(None);
        }
        // Pre-charge all fixed per-table vectors (including edges_hu, heights_hu, cut, ys_hu, cells)
        // before any allocation occurs.
        let base_bytes = std::mem::size_of::<TablePlan>()
            .saturating_add((grid.cols + 1).saturating_mul(std::mem::size_of::<usize>()))
            .saturating_add(
                (grid.rows.saturating_mul(2) + 2).saturating_mul(std::mem::size_of::<usize>()),
            )
            .saturating_add((grid.rows + 1).saturating_mul(std::mem::size_of::<bool>()))
            .saturating_add(
                t.cells
                    .len()
                    .saturating_mul(std::mem::size_of::<CellPlan>()),
            );
        budget.charge(1, base_bytes)?;
        let mut edges_hu: Vec<_> = (0..=grid.cols).map(|i| max_hu * i / grid.cols).collect();
        if let Some(widths) = meta
            .map(|m| &m.col_widths_hu)
            .filter(|w| w.len() == grid.cols)
        {
            let total: usize = widths.iter().sum();
            let target = total.min(max_hu);
            let min_col = if has_xml {
                HU_PER_PX as u64
            } else {
                18 * HU_PER_PX as u64
            };
            if total > 0
                && widths
                    .iter()
                    .all(|&w| w as u64 * target as u64 >= min_col * total as u64)
            {
                let mut at = 0u64;
                for (i, &w) in widths.iter().enumerate() {
                    at += w as u64;
                    edges_hu[i + 1] =
                        ((at * target as u64 + total as u64 / 2) / total as u64) as usize;
                }
            }
        }
        adjust_narrow_col_edges(
            &mut edges_hu,
            t,
            ctx.glyphs,
            ctx.offsets,
            meta,
            &ctx.hierarchy.cell_children[index],
        );
        let table_w_hu = *edges_hu.last().unwrap_or(&max_hu);
        let room_hu = self.layout.sheet.room_hu();
        let mut heights_hu = vec![12 * HU_PER_PX; grid.rows];
        let mut cut = vec![true; grid.rows + 1];
        let mut cells = Vec::with_capacity(t.cells.len());
        let mut has_page_break = false;
        for (ci, c) in t.cells.iter().enumerate() {
            let (r, col) = (c.row.unwrap(), c.col.unwrap());
            let end = r + c.row_span.unwrap_or(1);
            let right_hu = edges_hu[col + c.col_span.unwrap_or(1)];
            let left_hu = edges_hu[col];
            let cmeta = meta.and_then(|m| m.cells.get(ci));
            let raw_margin = cmeta.map_or([6 * HU_PER_PX; 4], |m| m.margin_hu);
            let g_start = ctx.offsets[c.offset];
            let g_end = ctx.offsets[c.end];
            let direct_kids = &ctx.hierarchy.cell_children[index][ci];
            let max_g = if direct_kids.is_empty() {
                max_single_glyph_hu(&ctx.glyphs[g_start..g_end])
            } else {
                0
            };
            let margin = clamp_cell_margin(raw_margin, right_hu - left_hu, room_hu, max_g);
            let vert_align = cmeta.map_or(Align::Left, |m| m.vert_align);
            let xml_h = cmeta.map_or(0, |m| m.height_hu);
            let bf_id = cmeta.map_or(0, |m| m.border_fill_id);
            let inner_w = (right_hu - left_hu)
                .saturating_sub(margin[0] + margin[1])
                .max(HU_PER_PX);

            // Partition cell range into ordered Text, nested Table, and PageBreak blocks.
            let mut blocks: Vec<CellBlock<'a>> = Vec::new();
            let mut pb_idx = ctx.pb_glyphs.partition_point(|&p| p < g_start);
            let push_text_with_breaks = |blocks: &mut Vec<CellBlock<'a>>,
                                         pb_idx: &mut usize,
                                         budget: &mut PlanBudget,
                                         mut from: usize,
                                         to: usize|
             -> Result<()> {
                while let Some(&pb) = ctx.pb_glyphs.get(*pb_idx) {
                    if pb >= to {
                        break;
                    }
                    if pb > from {
                        let lines = wrap_cell_lines(
                            &ctx.glyphs[from..pb],
                            inner_w,
                            &self.layout,
                            Some(budget),
                        )?;
                        if !lines.is_empty() {
                            charge_vec_push(blocks, CellBlock::Text(lines), 1, budget)?;
                        }
                    }
                    charge_vec_push(blocks, CellBlock::PageBreak, 1, budget)?;
                    from = pb;
                    *pb_idx += 1;
                }
                if from < to {
                    let lines = wrap_cell_lines(
                        &ctx.glyphs[from..to],
                        inner_w,
                        &self.layout,
                        Some(budget),
                    )?;
                    if !lines.is_empty() {
                        charge_vec_push(blocks, CellBlock::Text(lines), 1, budget)?;
                    }
                }
                Ok(())
            };
            let mut pos = g_start;
            for &child_idx in direct_kids {
                let ct = &ctx.info.tables[child_idx];
                let c_start = ctx.offsets[ct.offset];
                let c_cell0 = ct
                    .cells
                    .first()
                    .map_or(c_start, |c0| ctx.offsets[c0.offset]);
                let c_end = ctx.offsets[ct.end];
                if c_start < pos || c_end > g_end {
                    continue;
                }
                if let Some(child_plan) = self.plan_table(child_idx, inner_w, ctx, budget)? {
                    let pre_end = trim_pre_table_anchor(ctx.glyphs, pos, c_cell0);
                    push_text_with_breaks(&mut blocks, &mut pb_idx, budget, pos, pre_end)?;
                    // Preserve any explicit cell pageBreak positioned right on or before the child table.
                    while let Some(&pb) = ctx.pb_glyphs.get(pb_idx) {
                        if pb > c_cell0 {
                            break;
                        }
                        charge_vec_push(&mut blocks, CellBlock::PageBreak, 1, budget)?;
                        pb_idx += 1;
                    }
                    // Advance pb_idx past breaks already inside the child table (handled by child_plan).
                    while ctx.pb_glyphs.get(pb_idx).is_some_and(|&pb| pb < c_end) {
                        pb_idx += 1;
                    }
                    let c_meta = self.layout.table_meta.get(child_idx);
                    let (x_off_hu, top_pad_hu, bot_pad_hu) =
                        if let Some(cm) = c_meta.filter(|_| child_plan.has_xml) {
                            let al = if cm.treat_as_char {
                                cm.para_align
                            } else {
                                cm.horz_align
                            };
                            let x_off = al.shift(inner_w.saturating_sub(child_plan.table_w_hu));
                            (x_off, cm.out_margin_hu[2], cm.out_margin_hu[3])
                        } else {
                            (0, 0, 4 * HU_PER_PX)
                        };
                    let child_w_hu = child_plan.table_w_hu;
                    if child_plan.has_page_break {
                        has_page_break = true;
                    }
                    charge_vec_push(
                        &mut blocks,
                        CellBlock::Table {
                            index: child_idx,
                            plan: Box::new(child_plan),
                            x_off_hu,
                            top_pad_hu,
                            bot_pad_hu,
                        },
                        1,
                        budget,
                    )?;
                    let child_same_line_room =
                        c_meta.filter(|cm| cm.treat_as_char).map_or(0, |cm| {
                            inner_w.saturating_sub(
                                x_off_hu + child_w_hu + cm.out_margin_hu[0] + cm.out_margin_hu[1],
                            )
                        });
                    pos = skip_post_table_anchor(
                        ctx.glyphs,
                        c_end,
                        ctx.pb_glyphs,
                        child_same_line_room,
                    )
                    .min(g_end);
                }
            }
            push_text_with_breaks(&mut blocks, &mut pb_idx, budget, pos, g_end)?;
            // Preserve explicit pageBreak placed at the exact start of the cell.
            if blocks.is_empty() && g_start < g_end {
                let lines = wrap_cell_lines(
                    &ctx.glyphs[g_start..g_end],
                    inner_w,
                    &self.layout,
                    Some(budget),
                )?;
                if !lines.is_empty() {
                    charge_vec_push(&mut blocks, CellBlock::Text(lines), 1, budget)?;
                }
            }
            if cell_has_pb(&blocks) {
                has_page_break = true;
            }
            let has_table = blocks
                .iter()
                .any(|b| matches!(b, CellBlock::Table { .. } | CellBlock::PageBreak));
            let content_h = if blocks.is_empty() {
                if has_xml {
                    0
                } else {
                    12 * HU_PER_PX
                }
            } else {
                let mut sum = 0usize;
                for (bi, blk) in blocks.iter().enumerate() {
                    let is_last_block = bi + 1 == blocks.len();
                    match blk {
                        CellBlock::Text(lines) => {
                            for (li, &(line, _, line_room, lead)) in lines.iter().enumerate() {
                                if has_xml && is_last_block && !has_table && li + 1 == lines.len() {
                                    sum += if line.is_empty() {
                                        if lead.style.units > 0 {
                                            lead.units_hu()
                                        } else {
                                            12 * HU_PER_PX
                                        }
                                    } else {
                                        self.visual_line_height_hu(line, line_room)
                                    };
                                } else {
                                    sum += self.cell_line_height_hu(line, line_room, lead);
                                }
                            }
                        }
                        CellBlock::Table {
                            plan,
                            top_pad_hu,
                            bot_pad_hu,
                            ..
                        } => {
                            sum += top_pad_hu + *plan.ys_hu.last().unwrap_or(&0) + bot_pad_hu;
                        }
                        CellBlock::PageBreak => {}
                    }
                }
                if has_xml {
                    sum
                } else {
                    sum.max(12 * HU_PER_PX)
                }
            };
            let min_h = content_h + margin[2] + margin[3];
            let height_hu = if has_xml && xml_h > 0 {
                xml_h.max(min_h)
            } else {
                min_h
            };
            cut[r + 1..end].fill(false);
            cells.push(CellPlan {
                r,
                end,
                left_hu,
                right_hu,
                margin,
                vert_align,
                content_h,
                height_hu,
                bf_id,
                blocks,
            });
        }
        // Size ordinary rows first. Merged cells add only the missing height.
        for merged in [false, true] {
            for cp in &cells {
                if (cp.end - cp.r > 1) == merged {
                    let used: usize = heights_hu[cp.r..cp.end].iter().sum();
                    heights_hu[cp.end - 1] += cp.height_hu.saturating_sub(used);
                }
            }
        }
        let mut ys_hu = Vec::with_capacity(grid.rows + 1);
        ys_hu.push(0);
        for h in heights_hu {
            ys_hu.push(ys_hu.last().unwrap() + h);
        }
        let requested = self.layout.header_rows.get(index).copied().unwrap_or(0);
        let raw_header = (requested..grid.rows).find(|&r| cut[r]).unwrap_or(0);
        // Repeating headers cannot contain forced page breaks; route such rows through the split loop.
        let header_has_pb = (0..raw_header).any(|rr| {
            cells
                .iter()
                .any(|cp| cp.r <= rr && rr < cp.end && cell_has_pb(&cp.blocks))
        });
        let header = if ys_hu[raw_header] < room_hu && !header_has_pb {
            raw_header
        } else {
            0
        };
        Ok(Some(TablePlan {
            index,
            rows: grid.rows,
            ys_hu,
            cut,
            header,
            has_xml,
            has_page_break,
            table_w_hu,
            cells,
        }))
    }
    fn draw_table_rows(
        &mut self,
        plan: &TablePlan<'_>,
        ctx: &TableCtx<'_>,
        rows: (usize, usize),
        origin: (usize, usize),
        repeat: bool,
    ) -> Result<()> {
        let (start, end) = rows;
        let (origin_x_hu, origin_y_hu) = origin;
        let t = &ctx.info.tables[plan.index];
        for (ci, (cell, cp)) in t.cells.iter().zip(&plan.cells).enumerate() {
            if !(start..end).contains(&cp.r) {
                continue;
            }
            let x_hu = origin_x_hu + cp.left_hu;
            let y_hu = origin_y_hu + plan.ys_hu[cp.r] - plan.ys_hu[start];
            let w_hu = cp.right_hu - cp.left_hu;
            let h_hu = plan.ys_hu[cp.end] - plan.ys_hu[cp.r];
            let x_px = hu_to_px(x_hu);
            let y_px = self.page_top + hu_to_px(y_hu);
            let x2_px = hu_to_px(x_hu + w_hu);
            let y2_px = self.page_top + hu_to_px(y_hu + h_hu);
            self.emit_cell_box(
                [
                    x_px,
                    y_px,
                    x2_px.saturating_sub(x_px).max(1),
                    y2_px.saturating_sub(y_px).max(1),
                ],
                cp.bf_id,
                true,
                true,
            )?;
            if !repeat && (cp.end - cp.r > 1 || cell.col_span.unwrap_or(1) > 1) {
                self.merged += 1;
            }
            let avail_v = h_hu.saturating_sub(cp.margin[2] + cp.margin[3]);
            let first_text_line = cp.blocks.first().and_then(|b| match b {
                CellBlock::Text(lines) => lines.first().copied(),
                _ => None,
            });
            let mut top_hu = if plan.has_xml {
                let shift = cp.vert_align.shift(avail_v.saturating_sub(cp.content_h));
                let first_adj = first_text_line.map_or(0, |(l, _, line_room, _)| {
                    if l.is_empty() {
                        return 0;
                    }
                    let (u, _) = self.metrics_hu(l, line_room);
                    let vis = self.visual_line_height_hu(l, line_room);
                    let cap_offset = if cp.vert_align == Align::Center {
                        vis.saturating_sub((vis * 85 + 50) / 100)
                    } else {
                        0
                    };
                    u.saturating_sub(vis) + cap_offset
                });
                (y_hu + cp.margin[2] + shift).saturating_sub(first_adj)
            } else {
                y_hu + cp.margin[2]
            };
            let prev_ctx = self.cur_table_cell.replace((plan.index, ci));
            for blk in &cp.blocks {
                match blk {
                    CellBlock::Text(lines) => {
                        for &(line, x_off, line_room, lead) in lines {
                            if line.is_empty() {
                                top_hu += empty_line_height_hu(lead);
                            } else {
                                self.draw(
                                    line,
                                    x_hu + cp.margin[0] + x_off,
                                    top_hu,
                                    line_room,
                                    None,
                                )?;
                                top_hu += self.height_hu(line, line_room);
                            }
                        }
                    }
                    CellBlock::Table {
                        plan: child_plan,
                        x_off_hu,
                        top_pad_hu,
                        bot_pad_hu,
                        ..
                    } => {
                        top_hu += top_pad_hu;
                        self.draw_table_rows(
                            child_plan,
                            ctx,
                            (0, child_plan.rows),
                            (x_hu + cp.margin[0] + x_off_hu, top_hu),
                            repeat,
                        )?;
                        if !repeat {
                            self.tables += 1;
                        }
                        top_hu += *child_plan.ys_hu.last().unwrap_or(&0) + bot_pad_hu;
                    }
                    CellBlock::PageBreak => {}
                }
            }
            self.cur_table_cell = prev_ctx;
        }
        Ok(())
    }
    fn draw_table_row_slice(
        &mut self,
        plan: &TablePlan<'_>,
        ctx: &TableCtx<'_>,
        row_r: usize,
        origin: (usize, usize),
        edges: (bool, bool),
        state: &mut SplitState,
    ) -> Result<RowSliceResult> {
        let (origin_x_hu, origin_y_hu) = origin;
        let (at_slice_top, at_slice_bottom) = edges;
        let t = &ctx.info.tables[plan.index];
        let h_hu = plan.ys_hu[row_r + 1].saturating_sub(plan.ys_hu[row_r]);
        let mut res = RowSliceResult::default();
        for (ci, (cell, cp)) in t.cells.iter().zip(&plan.cells).enumerate() {
            if !(cp.r <= row_r && row_r < cp.end) {
                continue;
            }
            let x_hu = origin_x_hu + cp.left_hu;
            let y_hu = origin_y_hu;
            let w_hu = cp.right_hu - cp.left_hu;
            let x_px = hu_to_px(x_hu);
            let y_px = self.page_top + hu_to_px(y_hu);
            let x2_px = hu_to_px(x_hu + w_hu);
            let y2_px = self.page_top + hu_to_px(y_hu + h_hu);
            let draw_top = (cp.r == row_r) || at_slice_top;
            let draw_bottom = (cp.end == row_r + 1) || at_slice_bottom;
            self.emit_cell_box(
                [
                    x_px,
                    y_px,
                    x2_px.saturating_sub(x_px).max(1),
                    y2_px.saturating_sub(y_px).max(1),
                ],
                cp.bf_id,
                draw_top,
                draw_bottom,
            )?;
            let mut cur = *state.cursors.entry((plan.index, ci)).or_default();
            cur = advance_empty_blocks(&cp.blocks, cur);
            if cp.r == row_r
                && cur.block == 0
                && cur.item == 0
                && (cp.end - cp.r > 1 || cell.col_span.unwrap_or(1) > 1)
                && state.counted_merges.insert((plan.index, ci))
            {
                self.merged += 1;
            }
            let top_pad = if cp.r == row_r || at_slice_top {
                cp.margin[2]
            } else {
                0
            };
            let bot_pad = if cp.end == row_r + 1 || at_slice_bottom {
                cp.margin[3]
            } else {
                0
            };
            let inner_h = h_hu.saturating_sub(top_pad + bot_pad);
            let mut used = 0usize;
            let mut cell_drew = false;
            let prev_ctx = self.cur_table_cell.replace((plan.index, ci));
            let has_table_blk = cp
                .blocks
                .iter()
                .any(|b| matches!(b, CellBlock::Table { .. } | CellBlock::PageBreak));
            while cur.block < cp.blocks.len() {
                cur = advance_empty_blocks(&cp.blocks, cur);
                let Some(blk) = cp.blocks.get(cur.block) else {
                    break;
                };
                match blk {
                    CellBlock::PageBreak => {
                        res.hit_page_break = true;
                        res.remaining_on_row = true;
                        break;
                    }
                    CellBlock::Text(lines) => {
                        let &(line, x_off, line_room, lead) = &lines[cur.item];
                        let is_last_line = plan.has_xml
                            && !has_table_blk
                            && cur.block + 1 == cp.blocks.len()
                            && cur.item + 1 == lines.len();
                        let lh = if is_last_line {
                            if line.is_empty() {
                                if lead.style.units > 0 {
                                    lead.units_hu()
                                } else {
                                    12 * HU_PER_PX
                                }
                            } else {
                                self.visual_line_height_hu(line, line_room)
                            }
                        } else {
                            self.cell_line_height_hu(line, line_room, lead)
                        }
                        .max(HU_PER_PX);
                        if used + lh > inner_h {
                            if cell_drew || cp.end > row_r + 1 {
                                if cp.end == row_r + 1 {
                                    res.remaining_on_row = true;
                                }
                                break;
                            }
                            let scale = if inner_h > 0 && lh > inner_h {
                                self.record_overflow(OverflowKind::Vertical, lh, inner_h);
                                Some(inner_h as f64 / lh as f64)
                            } else {
                                None
                            };
                            if !line.is_empty() {
                                self.draw(
                                    line,
                                    x_hu + cp.margin[0] + x_off,
                                    y_hu + top_pad + used,
                                    line_room,
                                    scale,
                                )?;
                            }
                            cur.item += 1;
                            res.progressed = true;
                            break;
                        }
                        if !line.is_empty() {
                            self.draw(
                                line,
                                x_hu + cp.margin[0] + x_off,
                                y_hu + top_pad + used,
                                line_room,
                                None,
                            )?;
                        }
                        used += lh;
                        cur.item += 1;
                        cell_drew = true;
                        res.progressed = true;
                    }
                    CellBlock::Table {
                        plan: child_plan,
                        x_off_hu,
                        top_pad_hu,
                        bot_pad_hu,
                        ..
                    } => {
                        if child_plan.has_page_break {
                            let cr = cur.item;
                            let pad_t = if cr == 0 { *top_pad_hu } else { 0 };
                            let pad_b = if cr + 1 == child_plan.rows {
                                *bot_pad_hu
                            } else {
                                0
                            };
                            let cr_h =
                                child_plan.ys_hu[cr + 1].saturating_sub(child_plan.ys_hu[cr]);
                            if used + pad_t + cr_h + pad_b > inner_h
                                && (cell_drew || cp.end > row_r + 1)
                            {
                                if cp.end == row_r + 1 {
                                    res.remaining_on_row = true;
                                }
                                break;
                            }
                            let sub = self.draw_table_row_slice(
                                child_plan,
                                ctx,
                                cr,
                                (
                                    x_hu + cp.margin[0] + x_off_hu,
                                    y_hu + top_pad + used + pad_t,
                                ),
                                (at_slice_top && !cell_drew, at_slice_bottom),
                                state,
                            )?;
                            if cr == 0 && state.counted_tables.insert(child_plan.index) {
                                self.tables += 1;
                            }
                            res.progressed |= sub.progressed;
                            res.hit_page_break |= sub.hit_page_break;
                            if sub.remaining_on_row || sub.hit_page_break {
                                res.remaining_on_row = true;
                                break;
                            }
                            used += pad_t + cr_h + pad_b;
                            cur.item += 1;
                            cell_drew = true;
                        } else {
                            let ch =
                                *top_pad_hu + *child_plan.ys_hu.last().unwrap_or(&0) + *bot_pad_hu;
                            if used + ch > inner_h && (cell_drew || cp.end > row_r + 1) {
                                if cp.end == row_r + 1 {
                                    res.remaining_on_row = true;
                                }
                                break;
                            }
                            self.draw_table_rows(
                                child_plan,
                                ctx,
                                (0, child_plan.rows),
                                (
                                    x_hu + cp.margin[0] + x_off_hu,
                                    y_hu + top_pad + used + *top_pad_hu,
                                ),
                                false,
                            )?;
                            if state.counted_tables.insert(child_plan.index) {
                                self.tables += 1;
                            }
                            used += ch;
                            cur.block += 1;
                            cur.item = 0;
                            cell_drew = true;
                            res.progressed = true;
                        }
                    }
                }
            }
            cur = advance_empty_blocks(&cp.blocks, cur);
            state.cursors.insert((plan.index, ci), cur);
            if row_r + 1 == cp.end && cur.block < cp.blocks.len() {
                res.remaining_on_row = true;
            }
            self.cur_table_cell = prev_ctx;
        }
        Ok(res)
    }
    fn next_cell_step_hu(
        &self,
        blocks: &[CellBlock<'_>],
        cur: CellCursor,
        avail_room: usize,
    ) -> Option<(usize, usize, usize, bool)> {
        match blocks.get(cur.block)? {
            CellBlock::Text(lines) => {
                let &(line, _, line_room, lead) = lines.get(cur.item)?;
                let nat = self
                    .cell_line_height_hu(line, line_room, lead)
                    .max(HU_PER_PX);
                Some((nat.min(avail_room).max(HU_PER_PX), nat, cur.item + 1, false))
            }
            CellBlock::Table {
                plan,
                top_pad_hu,
                bot_pad_hu,
                ..
            } => {
                if cur.item >= plan.rows {
                    return None;
                }
                let group_end = (cur.item + 1..=plan.rows)
                    .find(|&r| plan.cut[r])
                    .unwrap_or(plan.rows);
                let pad_t = if cur.item == 0 { *top_pad_hu } else { 0 };
                let pad_b = if group_end == plan.rows {
                    *bot_pad_hu
                } else {
                    0
                };
                let group_nat =
                    (pad_t + plan.ys_hu[group_end].saturating_sub(plan.ys_hu[cur.item]) + pad_b)
                        .max(HU_PER_PX);
                let mid_merge = !plan.cut[cur.item];
                let group_has_pb = plan.has_page_break
                    && (cur.item..group_end).any(|rr| table_row_has_pb(plan, rr));
                let split_merge = mid_merge
                    || group_has_pb
                    || (group_end > cur.item + 1 && group_nat > avail_room);
                let (row_end, nat) = if split_merge {
                    let re = cur.item + 1;
                    let pb = if re == plan.rows { *bot_pad_hu } else { 0 };
                    let n = (pad_t + plan.ys_hu[re].saturating_sub(plan.ys_hu[cur.item]) + pb)
                        .max(HU_PER_PX);
                    (re, n)
                } else {
                    (group_end, group_nat)
                };
                Some((
                    nat.min(avail_room).max(HU_PER_PX),
                    nat,
                    row_end,
                    split_merge,
                ))
            }
            CellBlock::PageBreak => None,
        }
    }
    // Prefer intact row groups. Split only groups taller than a column or containing cell page breaks.
    // Returns Some(remaining_same_line_room_hu) when rendered as a table, or None to fall back to text flow.
    fn table(&mut self, index: usize, ctx: &TableCtx<'_>) -> Result<Option<usize>> {
        let max_hu = self.layout.sheet.body_hu();
        let mut budget = PlanBudget::new();
        let Some(plan) = self.plan_table(index, max_hu, ctx, &mut budget)? else {
            return Ok(None);
        };
        let t = &ctx.info.tables[index];
        let meta = self.layout.table_meta.get(index).cloned();
        let has_xml = plan.has_xml;
        let table_w_hu = plan.table_w_hu;
        let (table_abs_x, table_x_off) = if let Some(m) = meta.as_ref().filter(|_| has_xml) {
            if m.treat_as_char {
                let left_m = m.para_left_hu.min(max_hu / 2);
                (
                    None,
                    left_m
                        + m.para_align
                            .shift(max_hu.saturating_sub(left_m + table_w_hu)),
                )
            } else if m.horz_rel_paper || m.horz_rel_page {
                let (base, room) = if m.horz_rel_paper {
                    (0, self.layout.sheet.hu_width())
                } else {
                    (
                        self.layout.sheet.hu_left(),
                        self.layout.sheet.hu_width().saturating_sub(
                            self.layout.sheet.hu_left() + self.layout.sheet.hu_right(),
                        ),
                    )
                };
                let abs_x = (base + m.horz_align.shift(room.saturating_sub(table_w_hu)))
                    .saturating_add_signed(m.horz_offset_hu as isize);
                (Some(abs_x), 0)
            } else {
                let off = m
                    .horz_align
                    .shift(max_hu.saturating_sub(table_w_hu))
                    .saturating_add_signed(m.horz_offset_hu as isize);
                (None, off)
            }
        } else {
            (None, 0)
        };
        let same_line_room = meta
            .as_ref()
            .filter(|m| has_xml && m.treat_as_char)
            .map_or(0, |m| {
                max_hu.saturating_sub(
                    table_x_off + table_w_hu + m.out_margin_hu[0] + m.out_margin_hu[1],
                )
            });
        let room_hu = self.layout.sheet.room_hu();
        let header = plan.header;
        let total_tbl_h = *plan.ys_hu.last().unwrap_or(&0);
        let any_cell_pb = plan.has_page_break;
        if let Some(m) = meta.as_ref().filter(|m| {
            has_xml
                && !m.treat_as_char
                && (m.vert_rel_paper || m.vert_rel_page)
                && total_tbl_h <= room_hu
                && !any_cell_pb
        }) {
            let base_y = if m.vert_rel_paper {
                0
            } else {
                self.layout.sheet.hu_top()
            };
            let target_y = base_y.saturating_add_signed(m.vert_offset_hu as isize).min(
                self.layout
                    .sheet
                    .hu_height()
                    .saturating_sub(total_tbl_h.max(HU_PER_PX)),
            );
            let saved_y = self.y_hu;
            self.y_hu = target_y;
            let ox = table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off);
            self.draw_table_rows(&plan, ctx, (0, plan.rows), (ox, self.y_hu), false)?;
            self.y_hu += total_tbl_h;
            self.tables += 1;
            self.y_hu = if m.overlay {
                saved_y
            } else {
                self.y_hu.max(saved_y) + m.out_margin_hu[3]
            };
            return Ok(Some(same_line_room));
        }
        if let Some(m) = meta.as_ref().filter(|_| has_xml) {
            self.y_hu += m.out_margin_hu[2];
        }
        let mut start = 0;
        if header > 0 {
            let first = (header + 1..=plan.rows).find(|&r| plan.cut[r]).unwrap();
            self.reserve_hu(if plan.ys_hu[first] <= room_hu {
                plan.ys_hu[first]
            } else {
                plan.ys_hu[header]
            })?;
            let ox = table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off);
            self.draw_table_rows(&plan, ctx, (0, header), (ox, self.y_hu), false)?;
            self.y_hu += plan.ys_hu[header];
            start = header;
        }
        for end in header + 1..=plan.rows {
            if !plan.cut[end] {
                continue;
            }
            let h_hu = plan.ys_hu[end] - plan.ys_hu[start];
            let group_has_pb = plan
                .cells
                .iter()
                .any(|cp| (start..end).contains(&cp.r) && cell_has_pb(&cp.blocks));
            if h_hu > room_hu || group_has_pb {
                let mut active = vec![Vec::new(); end - start];
                for (i, cp) in plan.cells.iter().enumerate() {
                    if (start..end).contains(&cp.r) {
                        for row in &mut active[cp.r - start..cp.end - start] {
                            row.push((i, cp.end));
                        }
                        if cp.end - cp.r > 1 || t.cells[i].col_span.unwrap_or(1) > 1 {
                            self.merged += 1;
                        }
                    }
                }
                let mut next = vec![CellCursor::default(); plan.cells.len()];
                let mut split_state = SplitState::default();
                for (offset, row) in active.iter().enumerate() {
                    let r = start + offset;
                    let mut first = true;
                    loop {
                        // Normalize cursors and handle any leading explicit cell page breaks
                        // (including inside depth-1 child and depth-2 grandchild tables).
                        let mut hit_leading_pb = false;
                        for &(i, _) in row {
                            next[i] = advance_empty_blocks(&plan.cells[i].blocks, next[i]);
                            while matches!(
                                plan.cells[i].blocks.get(next[i].block),
                                Some(CellBlock::PageBreak)
                            ) {
                                next[i].block += 1;
                                next[i].item = 0;
                                hit_leading_pb = true;
                                next[i] = advance_empty_blocks(&plan.cells[i].blocks, next[i]);
                            }
                            if let Some(CellBlock::Table { plan: cplan, .. }) =
                                plan.cells[i].blocks.get(next[i].block)
                            {
                                if cplan.has_page_break
                                    && consume_nested_leading_pb(
                                        cplan,
                                        next[i].item,
                                        &mut split_state.cursors,
                                    )
                                {
                                    hit_leading_pb = true;
                                }
                            }
                        }
                        if hit_leading_pb
                            && (self.page_has_content || self.y_hu > self.layout.sheet.hu_top())
                        {
                            self.advance(true)?;
                            if header > 0 && plan.ys_hu[header] < room_hu {
                                let ox =
                                    table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off);
                                self.draw_table_rows(
                                    &plan,
                                    ctx,
                                    (0, header),
                                    (ox, self.y_hu),
                                    true,
                                )?;
                                self.y_hu += plan.ys_hu[header];
                                self.repeated_headers += 1;
                            }
                        }
                        if !first
                            && row
                                .iter()
                                .filter(|&&(_, bottom)| bottom == r + 1)
                                .all(|&(i, _)| next[i].block >= plan.cells[i].blocks.len())
                        {
                            break;
                        }
                        let mut needed = 24 * HU_PER_PX;
                        for &(i, _) in row {
                            let cp = &plan.cells[i];
                            let vpad = cp.margin[2] + cp.margin[3];
                            let avail_room = room_hu.saturating_sub(vpad).max(HU_PER_PX);
                            if let Some((step_h, _, _, _)) =
                                self.next_cell_step_hu(&cp.blocks, next[i], avail_room)
                            {
                                needed = needed.max(step_h + vpad);
                            }
                        }
                        needed = needed.min(room_hu);
                        let prior = (self.pages, self.column);
                        self.reserve_hu(needed)?;
                        if header > 0
                            && prior != (self.pages, self.column)
                            && plan.ys_hu[header] + needed <= room_hu
                        {
                            let ox = table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off);
                            self.draw_table_rows(&plan, ctx, (0, header), (ox, self.y_hu), true)?;
                            self.y_hu += plan.ys_hu[header];
                            self.repeated_headers += 1;
                        }
                        let available = self.layout.sheet.hu_height().saturating_sub(
                            self.layout.sheet.hu_bottom() + self.note_height_hu + self.y_hu,
                        );
                        let mut height = needed.min(available.max(needed));
                        let mut more = false;
                        for &(i, bottom) in row {
                            if bottom != r + 1 {
                                continue;
                            }
                            let cp = &plan.cells[i];
                            let vpad = cp.margin[2] + cp.margin[3];
                            let avail_room = room_hu.saturating_sub(vpad).max(HU_PER_PX);
                            let mut cur = next[i];
                            let mut used = vpad;
                            let mut drew_any = false;
                            while cur.block < cp.blocks.len() {
                                cur = advance_empty_blocks(&cp.blocks, cur);
                                let Some(blk) = cp.blocks.get(cur.block) else {
                                    break;
                                };
                                if matches!(blk, CellBlock::PageBreak) {
                                    more = true;
                                    break;
                                }
                                let mut extra_hdr = 0usize;
                                if !drew_any {
                                    if let CellBlock::Table { plan: cplan, .. } = blk {
                                        if cplan.header > 0 && cur.item > 0 {
                                            let hh = cplan.ys_hu[cplan.header];
                                            if let Some((sh, _, _, _)) =
                                                self.next_cell_step_hu(&cp.blocks, cur, avail_room)
                                            {
                                                if hh + sh <= available.saturating_sub(used) {
                                                    extra_hdr = hh;
                                                }
                                            }
                                        }
                                    }
                                }
                                let Some((step_h, _, next_item, _)) =
                                    self.next_cell_step_hu(&cp.blocks, cur, avail_room)
                                else {
                                    break;
                                };
                                if extra_hdr + step_h > available.saturating_sub(used) {
                                    more = true;
                                    break;
                                }
                                used += extra_hdr + step_h;
                                drew_any = true;
                                cur.item = next_item;
                                cur = advance_empty_blocks(&cp.blocks, cur);
                            }
                            height = height.max(used);
                        }
                        let mut progressed = false;
                        let mut hit_nested_pb = false;
                        for &(i, bottom) in row {
                            let cp = &plan.cells[i];
                            let x_hu = table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off)
                                + cp.left_hu;
                            let y_hu = self.y_hu;
                            let w_hu = cp.right_hu - cp.left_hu;
                            let x_px = hu_to_px(x_hu);
                            let y_px = self.page_top + hu_to_px(y_hu);
                            let w_px = hu_to_px(x_hu + w_hu).saturating_sub(x_px).max(1);
                            let h_px = hu_to_px(y_hu + height)
                                .saturating_sub(hu_to_px(y_hu))
                                .max(1);
                            let draw_top =
                                (first && cp.r == r) || self.y_hu == self.layout.sheet.hu_top();
                            let draw_bottom = more || bottom == r + 1;
                            self.emit_cell_box(
                                [x_px, y_px, w_px, h_px],
                                cp.bf_id,
                                draw_top,
                                draw_bottom,
                            )?;
                            let vpad = cp.margin[2] + cp.margin[3];
                            let avail_room = room_hu.saturating_sub(vpad).max(HU_PER_PX);
                            let mut used = cp.margin[2];
                            let mut drew_any = false;
                            let prev_ctx = self.cur_table_cell.replace((index, i));
                            while next[i].block < cp.blocks.len() {
                                next[i] = advance_empty_blocks(&cp.blocks, next[i]);
                                let Some(blk) = cp.blocks.get(next[i].block) else {
                                    break;
                                };
                                match blk {
                                    CellBlock::PageBreak => {
                                        more = true;
                                        break;
                                    }
                                    CellBlock::Text(lines) => {
                                        let &(line, x_off, line_room, lead) = &lines[next[i].item];
                                        let natural = self
                                            .cell_line_height_hu(line, line_room, lead)
                                            .max(HU_PER_PX);
                                        let lh = natural.min(avail_room).max(HU_PER_PX);
                                        if lh > height.saturating_sub(used + cp.margin[3]) {
                                            break;
                                        }
                                        let scale = if natural > lh {
                                            self.record_overflow(
                                                OverflowKind::Vertical,
                                                natural,
                                                lh,
                                            );
                                            Some(lh as f64 / natural as f64)
                                        } else {
                                            None
                                        };
                                        if !line.is_empty() {
                                            self.draw(
                                                line,
                                                x_hu + cp.margin[0] + x_off,
                                                y_hu + used,
                                                line_room,
                                                scale,
                                            )?;
                                        }
                                        used += lh;
                                        next[i].item += 1;
                                        drew_any = true;
                                        progressed = true;
                                    }
                                    CellBlock::Table {
                                        plan: cplan,
                                        x_off_hu,
                                        top_pad_hu,
                                        ..
                                    } => {
                                        let Some((step_h, natural, row_end, split_merge)) =
                                            self.next_cell_step_hu(&cp.blocks, next[i], avail_room)
                                        else {
                                            break;
                                        };
                                        let row_start = next[i].item;
                                        let pad_t = if row_start == 0 { *top_pad_hu } else { 0 };
                                        let mut hdr_h = 0usize;
                                        if !drew_any && cplan.header > 0 && row_start > 0 {
                                            let hh = cplan.ys_hu[cplan.header];
                                            if hh + step_h
                                                <= height.saturating_sub(used + cp.margin[3])
                                            {
                                                hdr_h = hh;
                                            }
                                        }
                                        if hdr_h + step_h
                                            > height.saturating_sub(used + cp.margin[3])
                                        {
                                            break;
                                        }
                                        let cx = x_hu + cp.margin[0] + x_off_hu;
                                        if hdr_h > 0 {
                                            self.draw_table_rows(
                                                cplan,
                                                ctx,
                                                (0, cplan.header),
                                                (cx, y_hu + used),
                                                true,
                                            )?;
                                            self.repeated_headers += 1;
                                            used += hdr_h;
                                        }
                                        let will_break_after = if split_merge
                                            && row_end < cplan.rows
                                        {
                                            let next_cur = CellCursor {
                                                block: next[i].block,
                                                item: row_end,
                                            };
                                            self.next_cell_step_hu(&cp.blocks, next_cur, avail_room)
                                                .is_some_and(|(nh, _, _, _)| {
                                                    nh > height.saturating_sub(
                                                        used + step_h + cp.margin[3],
                                                    )
                                                })
                                        } else {
                                            false
                                        };
                                        let mut row_res = RowSliceResult::default();
                                        if natural > step_h {
                                            self.record_overflow(
                                                OverflowKind::Vertical,
                                                natural,
                                                step_h,
                                            );
                                            let sy = step_h as f64 / natural as f64;
                                            let gy = self.page_top + hu_to_px(y_hu + used);
                                            write!(
                                                self.svg,
                                                r#"<g transform="translate(0 {gy}) scale(1 {sy:.8}) translate(0 -{gy})">"#
                                            )?;
                                            if split_merge {
                                                row_res = self.draw_table_row_slice(
                                                    cplan,
                                                    ctx,
                                                    row_start,
                                                    (cx, y_hu + used + pad_t),
                                                    (!drew_any, will_break_after),
                                                    &mut split_state,
                                                )?;
                                            } else {
                                                self.draw_table_rows(
                                                    cplan,
                                                    ctx,
                                                    (row_start, row_end),
                                                    (cx, y_hu + used + pad_t),
                                                    false,
                                                )?;
                                            }
                                            self.svg.push_str("</g>");
                                        } else if split_merge {
                                            row_res = self.draw_table_row_slice(
                                                cplan,
                                                ctx,
                                                row_start,
                                                (cx, y_hu + used + pad_t),
                                                (!drew_any, will_break_after),
                                                &mut split_state,
                                            )?;
                                        } else {
                                            self.draw_table_rows(
                                                cplan,
                                                ctx,
                                                (row_start, row_end),
                                                (cx, y_hu + used + pad_t),
                                                false,
                                            )?;
                                        }
                                        if row_start == 0
                                            && split_state.counted_tables.insert(cplan.index)
                                        {
                                            self.tables += 1;
                                        }
                                        used += step_h;
                                        drew_any = true;
                                        if split_merge {
                                            progressed |= row_res.progressed;
                                            hit_nested_pb |= row_res.hit_page_break;
                                            if row_res.remaining_on_row || row_res.hit_page_break {
                                                more = true;
                                                break;
                                            }
                                            next[i].item = row_end;
                                            progressed = true;
                                        } else {
                                            next[i].item = row_end;
                                            progressed = true;
                                        }
                                    }
                                }
                                next[i] = advance_empty_blocks(&cp.blocks, next[i]);
                            }
                            self.cur_table_cell = prev_ctx;
                        }
                        self.y_hu += height;
                        if !more {
                            break;
                        }
                        if !progressed && !hit_nested_pb {
                            // Defense-in-depth: guarantee forward progress even if an unexpected block stalls.
                            let mut broke_pb = false;
                            for &(i, _) in row {
                                if matches!(
                                    plan.cells[i].blocks.get(next[i].block),
                                    Some(CellBlock::PageBreak)
                                ) {
                                    broke_pb = true;
                                }
                            }
                            if !broke_pb {
                                self.layout.partial = true;
                                break;
                            }
                        }
                        first = false;
                        self.y_hu =
                            self.layout.sheet.hu_height().saturating_sub(
                                self.layout.sheet.hu_bottom() + self.note_height_hu,
                            );
                    }
                }
            } else {
                let prior = (self.pages, self.column);
                self.reserve_hu(h_hu)?;
                if header > 0
                    && prior != (self.pages, self.column)
                    && plan.ys_hu[header] + h_hu <= room_hu
                {
                    let ox = table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off);
                    self.draw_table_rows(&plan, ctx, (0, header), (ox, self.y_hu), true)?;
                    self.y_hu += plan.ys_hu[header];
                    self.repeated_headers += 1;
                }
                let ox = table_abs_x.unwrap_or_else(|| self.left_hu() + table_x_off);
                self.draw_table_rows(&plan, ctx, (start, end), (ox, self.y_hu), false)?;
                self.y_hu += h_hu;
            }
            start = end;
        }
        self.tables += 1;
        if let Some(m) = meta.filter(|_| has_xml) {
            if m.treat_as_char {
                let lead_half = ctx
                    .glyphs
                    .get(ctx.offsets[t.cells[0].offset])
                    .filter(|g0| g0.style.units > 0 && g0.style.line > 100)
                    .map_or(0, |g0| g0.units_hu() * (g0.style.line as usize - 100) / 200);
                self.y_hu += m.out_margin_hu[3] + lead_half;
            } else {
                self.y_hu += m.out_margin_hu[3];
            }
        } else {
            self.y_hu += 8 * HU_PER_PX;
        }
        Ok(Some(same_line_room))
    }
}

#[derive(Clone, Copy)]
struct Grid {
    cols: usize,
    rows: usize,
}

const MAX_PLAN_BLOCKS: usize = 65_536;
const MAX_PLAN_BYTES: usize = 32 * MIB;

struct PlanBudget {
    blocks: usize,
    bytes: usize,
    max_blocks: usize,
    max_bytes: usize,
}
impl PlanBudget {
    fn new() -> Self {
        Self::with_limits(MAX_PLAN_BLOCKS, MAX_PLAN_BYTES)
    }
    fn with_limits(max_blocks: usize, max_bytes: usize) -> Self {
        Self {
            blocks: 0,
            bytes: 0,
            max_blocks,
            max_bytes,
        }
    }
    fn charge(&mut self, blocks: usize, bytes: usize) -> Result<()> {
        let nb = self.blocks.saturating_add(blocks);
        let ny = self.bytes.saturating_add(bytes);
        if nb > self.max_blocks || ny > self.max_bytes {
            return Err(LIMIT.into());
        }
        self.blocks = nb;
        self.bytes = ny;
        Ok(())
    }
}

fn charge_vec_push<T>(
    vec: &mut Vec<T>,
    item: T,
    blocks_inc: usize,
    budget: &mut PlanBudget,
) -> Result<()> {
    let old_cap = vec.capacity();
    let next_cap = if vec.len() == old_cap {
        if old_cap == 0 {
            4
        } else {
            old_cap.saturating_mul(2)
        }
    } else {
        old_cap
    };
    let est_delta = next_cap
        .saturating_sub(old_cap)
        .saturating_mul(std::mem::size_of::<T>());
    budget.charge(blocks_inc, est_delta)?;
    vec.push(item);
    let actual_cap = vec.capacity();
    if actual_cap > next_cap {
        budget.charge(
            0,
            actual_cap
                .saturating_sub(next_cap)
                .saturating_mul(std::mem::size_of::<T>()),
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct CellCursor {
    block: usize,
    item: usize,
}

enum CellBlock<'a> {
    Text(Vec<CellLine<'a>>),
    Table {
        #[allow(dead_code)]
        index: usize,
        plan: Box<TablePlan<'a>>,
        x_off_hu: usize,
        top_pad_hu: usize,
        bot_pad_hu: usize,
    },
    PageBreak,
}

struct CellPlan<'a> {
    r: usize,
    end: usize,
    left_hu: usize,
    right_hu: usize,
    margin: [usize; 4],
    vert_align: Align,
    content_h: usize,
    height_hu: usize,
    bf_id: u16,
    blocks: Vec<CellBlock<'a>>,
}

#[derive(Default)]
struct SplitState {
    cursors: HashMap<(usize, usize), CellCursor>,
    counted_tables: std::collections::HashSet<usize>,
    counted_merges: std::collections::HashSet<(usize, usize)>,
}

#[derive(Default)]
struct RowSliceResult {
    hit_page_break: bool,
    remaining_on_row: bool,
    progressed: bool,
}

fn cell_has_pb(blocks: &[CellBlock<'_>]) -> bool {
    blocks.iter().any(|b| match b {
        CellBlock::PageBreak => true,
        CellBlock::Table { plan, .. } => plan.has_page_break,
        CellBlock::Text(_) => false,
    })
}

fn table_row_has_pb(plan: &TablePlan<'_>, r: usize) -> bool {
    plan.cells
        .iter()
        .any(|cp| cp.r <= r && r < cp.end && cell_has_pb(&cp.blocks))
}

fn consume_nested_leading_pb(
    plan: &TablePlan<'_>,
    row_r: usize,
    cursors: &mut HashMap<(usize, usize), CellCursor>,
) -> bool {
    let mut consumed = false;
    for (ci, cp) in plan.cells.iter().enumerate() {
        if !(cp.r <= row_r && row_r < cp.end) {
            continue;
        }
        let mut cur = *cursors.entry((plan.index, ci)).or_default();
        cur = advance_empty_blocks(&cp.blocks, cur);
        while matches!(cp.blocks.get(cur.block), Some(CellBlock::PageBreak)) {
            cur.block += 1;
            cur.item = 0;
            consumed = true;
            cur = advance_empty_blocks(&cp.blocks, cur);
        }
        if let Some(CellBlock::Table { plan: sub_plan, .. }) = cp.blocks.get(cur.block) {
            if sub_plan.has_page_break && consume_nested_leading_pb(sub_plan, cur.item, cursors) {
                consumed = true;
            }
        }
        cursors.insert((plan.index, ci), cur);
    }
    consumed
}

struct TablePlan<'a> {
    index: usize,
    rows: usize,
    ys_hu: Vec<usize>,
    cut: Vec<bool>,
    header: usize,
    has_xml: bool,
    has_page_break: bool,
    table_w_hu: usize,
    cells: Vec<CellPlan<'a>>,
}

struct TableHierarchy {
    grids: Vec<Option<Grid>>,
    cell_children: Vec<Vec<Vec<usize>>>,
    owned: Vec<bool>,
    depth: Vec<u8>,
}

struct TableCtx<'a> {
    info: &'a Outline,
    glyphs: &'a [Glyph],
    offsets: &'a [usize],
    hierarchy: &'a TableHierarchy,
    pb_glyphs: &'a [usize],
}

fn advance_empty_blocks(blocks: &[CellBlock<'_>], mut cur: CellCursor) -> CellCursor {
    while let Some(blk) = blocks.get(cur.block) {
        let done = match blk {
            CellBlock::Text(lines) => cur.item >= lines.len(),
            CellBlock::Table { plan, .. } => cur.item >= plan.rows,
            CellBlock::PageBreak => false,
        };
        if done {
            cur.block += 1;
            cur.item = 0;
        } else {
            break;
        }
    }
    cur
}

fn skip_post_table_anchor(
    glyphs: &[Glyph],
    mut cursor: usize,
    boundaries: &[usize],
    same_line_room_hu: usize,
) -> usize {
    if glyphs.get(cursor).is_some_and(|g| {
        g.c == '\n' && g.picture == 0 && g.math == 0 && g.shape == 0 && g.note == 0 && !g.skip
    }) && boundaries.binary_search(&cursor).is_err()
    {
        return cursor + 1;
    }
    if same_line_room_hu == 0 {
        return cursor;
    }
    let mut scan = cursor;
    let mut ws_w = 0usize;
    while let Some(g) = glyphs.get(scan) {
        if matches!(g.c, ' ' | '\t')
            && g.picture == 0
            && g.math == 0
            && g.shape == 0
            && g.note == 0
            && !g.skip
            && boundaries.binary_search(&scan).is_err()
        {
            ws_w = ws_w.saturating_add(g.width_hu());
            if ws_w > same_line_room_hu {
                return cursor;
            }
            scan += 1;
        } else {
            break;
        }
    }
    if glyphs.get(scan).is_some_and(|g| {
        g.c == '\n' && g.picture == 0 && g.math == 0 && g.shape == 0 && g.note == 0 && !g.skip
    }) && boundaries.binary_search(&scan).is_err()
    {
        cursor = scan + 1;
    }
    cursor
}

fn trim_pre_table_anchor(glyphs: &[Glyph], start: usize, end: usize) -> usize {
    if end <= start {
        return end;
    }
    let mut trim = end;
    if glyphs[trim - 1].c == '\n'
        && glyphs[trim - 1].picture == 0
        && glyphs[trim - 1].math == 0
        && glyphs[trim - 1].note == 0
        && trim - 1 > start
        && matches!(glyphs[trim - 2].c, ' ' | '\t')
    {
        trim -= 1;
    }
    while trim > start
        && matches!(glyphs[trim - 1].c, ' ' | '\t')
        && glyphs[trim - 1].picture == 0
        && glyphs[trim - 1].math == 0
        && glyphs[trim - 1].note == 0
    {
        trim -= 1;
    }
    if trim == start || glyphs[trim - 1].c == '\n' {
        trim
    } else {
        end
    }
}

fn build_table_hierarchy(tables: &[Table], offsets: &[usize]) -> TableHierarchy {
    let n = tables.len();
    let grids: Vec<Option<Grid>> = tables.iter().map(|t| grid(t, offsets)).collect();
    let mut cell_children: Vec<Vec<Vec<usize>>> = tables
        .iter()
        .map(|t| vec![Vec::new(); t.cells.len()])
        .collect();
    let mut owned = vec![false; n];
    let mut depth = vec![0u8; n];
    let mut stack: Vec<(usize, u8)> = Vec::new();
    for (ti, t) in tables.iter().enumerate() {
        while let Some(&(top, _)) = stack.last() {
            if tables[top].end <= t.offset {
                stack.pop();
            } else {
                break;
            }
        }
        if let Some(&(parent_idx, parent_depth)) = stack.last() {
            let pt = &tables[parent_idx];
            if t.offset >= pt.offset && t.end <= pt.end && t.offset < t.end {
                if parent_depth < 2 && grids[ti].is_some() {
                    if let Some(ci) = pt
                        .cells
                        .iter()
                        .position(|c| c.offset <= t.offset && t.end <= c.end)
                    {
                        let non_overlap = cell_children[parent_idx][ci]
                            .last()
                            .is_none_or(|&prev| tables[prev].end <= t.offset);
                        if non_overlap && offsets[t.offset] <= offsets[t.end] {
                            cell_children[parent_idx][ci].push(ti);
                            owned[ti] = true;
                            depth[ti] = parent_depth + 1;
                            stack.push((ti, parent_depth + 1));
                            continue;
                        }
                    }
                }
                // Unsupported depth (>2), invalid child grid, or overlapping range:
                // keep unowned inside parent cell so parent flattens its text without loss.
                continue;
            }
        }
        if grids[ti].is_some() {
            stack.push((ti, 0));
        }
    }
    TableHierarchy {
        grids,
        cell_children,
        owned,
        depth,
    }
}
fn grid(t: &Table, offsets: &[usize]) -> Option<Grid> {
    let cols = t.cols.filter(|&n| (1..=32).contains(&n))?;
    if t.cells.is_empty() || t.end >= offsets.len() {
        return None;
    }
    let mut at = t.cells.first()?.offset;
    if at < t.offset {
        return None;
    }
    let mut rows = 0;
    let mut used = vec![false; 1024 * cols];
    for c in &t.cells {
        let (r, col) = (c.row?, c.col?);
        let (rs, cs) = (c.row_span.unwrap_or(1), c.col_span.unwrap_or(1));
        let (bottom, right) = (r.checked_add(rs)?, col.checked_add(cs)?);
        if rs == 0
            || cs == 0
            || bottom > 1024
            || right > cols
            || c.offset != at
            || c.end < c.offset
            || c.end > t.end
        {
            return None;
        }
        for row in r..bottom {
            let slots = &mut used[row * cols + col..row * cols + right];
            if slots.contains(&true) {
                return None;
            }
            slots.fill(true)
        }
        rows = rows.max(bottom);
        at = c.end
    }
    (at == t.end && t.rows.is_none_or(|n| n == rows) && !used[..rows * cols].contains(&false))
        .then_some(Grid { cols, rows })
}

// Open each local face once and shape contiguous runs directly via `rustybuzz`.
// Header names only select installed families, never file paths or document-supplied font bytes.
fn measure(glyphs: &mut [Glyph], layout: &Layout, cache: &mut FontCache) -> (usize, usize, usize) {
    use resvg::usvg::fontdb;
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<(u16, bool, bool), Vec<usize>> = BTreeMap::new();
    let mut was_requested = vec![false; glyphs.len()];
    let mut requested = 0usize;
    for (i, g) in glyphs.iter().enumerate() {
        if g.picture != 0 || g.math != 0 || g.shape != 0 || g.c.is_control() {
            continue;
        }
        if g.c == ' ' && g.style.units != 0 && !g.style.use_font_space {
            continue;
        }
        if g.face() == 0 || g.width_hu() == 0 {
            continue;
        }
        was_requested[i] = true;
        requested += 1;
        let key = (g.face(), g.style.bold, g.style.italic);
        if groups.len() < 512 || groups.contains_key(&key) {
            groups.entry(key).or_default().push(i);
        }
    }
    let db = super::system_fonts();

    // Pass 1: resolve exact installed fontdb::ID per glyph (primary face, then fallback chain).
    let mut assigned: Vec<Option<(fontdb::ID, u8)>> = vec![None; glyphs.len()];
    let mut combining_attached = vec![false; glyphs.len()];
    let mut substituted = 0usize;
    let check_coverage =
        |assigned: &mut [Option<(fontdb::ID, u8)>], id: fontdb::ID, slot: u8, indices: &[usize]| {
            db.with_face_data(id, |data, index| {
                let Ok(font) = ttf_parser::Face::parse(data, index) else {
                    return;
                };
                for &i in indices {
                    if assigned[i].is_some() {
                        continue;
                    }
                    if font
                        .glyph_index(glyphs[i].c)
                        .and_then(|gid| font.glyph_hor_advance(gid))
                        .is_some_and(|w| w > 0)
                    {
                        assigned[i] = Some((id, slot));
                    }
                }
            });
        };
    for (&(face, bold, italic), indices) in &groups {
        if let Some(id) = cache.resolve(&db, &layout.faces, face, bold, italic) {
            check_coverage(&mut assigned, id, if face == 0 { 1 } else { 0 }, indices);
        }
    }
    let mut fallbacks: BTreeMap<(bool, bool), Vec<usize>> = BTreeMap::new();
    for ((_, bold, italic), indices) in groups {
        let unresolved = indices.into_iter().filter(|&i| assigned[i].is_none());
        fallbacks
            .entry((bold, italic))
            .or_default()
            .extend(unresolved);
    }
    for ((bold, italic), indices) in fallbacks {
        if indices.is_empty() {
            continue;
        }
        let fb_ids = cache.fallback_ids(&db, bold, italic);
        for (slot, fid) in fb_ids {
            if !indices.iter().any(|&i| assigned[i].is_none()) {
                break;
            }
            check_coverage(&mut assigned, fid, slot, &indices);
        }
    }
    // Keep combining marks / ZWJ / variation selectors and ZWJ-joined base characters
    // attached to their cluster head's resolved font face so `rustybuzz` shapes the full cluster.
    for i in 1..glyphs.len() {
        let g = glyphs[i];
        if g.picture == 0
            && g.math == 0
            && g.shape == 0
            && !g.block
            && !g.skip
            && continues_cluster(glyphs[i - 1].c, g.c)
            && glyphs[i - 1].style == g.style
        {
            if let Some(prev_assigned) = assigned[i - 1] {
                if assigned[i].is_none() || glyphs[i - 1].c == '\u{200D}' {
                    assigned[i] = Some(prev_assigned);
                    combining_attached[i] = true;
                }
            } else if glyphs[i - 1].c == '\u{200D}' || is_combining_mark(g.c) {
                assigned[i] = None;
            }
        }
    }

    // Pass 2: group contiguous runs sharing the same resolved face & scaling parameters,
    // then shape each face's runs directly with `rustybuzz::shape`.
    let mut runs_by_face: BTreeMap<fontdb::ID, Vec<(usize, usize)>> = BTreeMap::new();
    let mut i = 0usize;
    while i < glyphs.len() {
        let Some((fid, _)) = assigned[i] else {
            i += 1;
            continue;
        };
        let a = glyphs[i];
        let a_lang = a.lang();
        let a_key = (
            a.style.units,
            a.style.bold,
            a.style.italic,
            a_lang,
            a.style.ratio_or_100(a_lang),
            a.style.spacing[a_lang],
            a.style.rel_sz_or_100(a_lang),
            a.style.supscript,
            a.style.subscript,
        );
        let mut end = i + 1;
        while end < glyphs.len() && (end - i < 256 || combining_attached[end]) {
            let Some((nfid, _)) = assigned[end] else {
                break;
            };
            if nfid != fid {
                break;
            }
            if !combining_attached[end] {
                let b = glyphs[end];
                let b_lang = b.lang();
                let b_key = (
                    b.style.units,
                    b.style.bold,
                    b.style.italic,
                    b_lang,
                    b.style.ratio_or_100(b_lang),
                    b.style.spacing[b_lang],
                    b.style.rel_sz_or_100(b_lang),
                    b.style.supscript,
                    b.style.subscript,
                );
                if b_key != a_key {
                    break;
                }
            }
            end += 1;
        }
        runs_by_face.entry(fid).or_default().push((i, end));
        i = end;
    }

    let mut measured = 0usize;
    let mut run_str = String::new();
    let mut byte_starts = Vec::new();
    for (fid, runs) in runs_by_face {
        db.with_face_data(fid, |data, index| {
            let Ok(ttf_face) = ttf_parser::Face::parse(data, index) else {
                return;
            };
            let Some(rb_face) = rustybuzz::Face::from_slice(data, index) else {
                return;
            };
            let em = ttf_face.units_per_em() as usize;
            if em == 0 {
                return;
            }
            for (start, end) in runs {
                run_str.clear();
                byte_starts.clear();
                for g in &glyphs[start..end] {
                    byte_starts.push(run_str.len());
                    run_str.push(g.c);
                }
                let clusters = shape_run_advances(&rb_face, &run_str, &byte_starts);
                for (k, cluster) in clusters.into_iter().enumerate() {
                    let idx = start + k;
                    let prev_faces = if combining_attached[idx] && idx > start {
                        Some(glyphs[idx - 1].style.faces)
                    } else {
                        None
                    };
                    let g = &mut glyphs[idx];
                    if cluster.advance_units > 0 {
                        let mut adv_units = cluster.advance_units;
                        // HWP compresses full-width CJK corner brackets and curly quotes (~0.6em).
                        if g.style.units > 0
                            && cluster.glyph_count == 1
                            && matches!(g.c, '「' | '」' | '『' | '』' | '‘' | '’' | '“' | '”')
                            && adv_units * 10 >= em * 9
                        {
                            adv_units = (adv_units * 60 + 50) / 100;
                        }
                        g.advance_hu = if g.style.units == 0 {
                            hu_to_px(g.adjusted_hu(adv_units, em) as usize) as u32
                                * HU_PER_PX as u32
                        } else {
                            g.proportional_hu(adv_units, em)
                        };
                    } else {
                        g.advance_hu = 0;
                    }
                    g.shaped = true;
                    if let Some((_, slot)) = assigned[idx] {
                        if slot > 0 {
                            g.fallback_font = slot;
                            if let Some(pf) = prev_faces {
                                g.style.faces = pf;
                            } else {
                                let lang = g.lang();
                                if lang < SCRIPT_COUNT {
                                    g.style.faces[lang] = 0;
                                }
                            }
                            if was_requested[idx] {
                                substituted += 1;
                            }
                        }
                    }
                    if was_requested[idx] {
                        measured += 1;
                    }
                }
            }
        });
    }

    (measured, requested.saturating_sub(measured), substituted)
}

fn render(
    text: &str,
    info: Outline,
    args: &Value,
    terms: &[String],
    reflow: bool,
    mut layout: Layout,
) -> Result<(Vec<u8>, Value)> {
    let formulas: Vec<_> = info
        .equations
        .iter()
        .map(|e| visual_math::parse(&e.script))
        .collect();
    let math_count = formulas.iter().flatten().count();
    let (mut glyphs, offsets) = project(text, &info, terms, &layout, &formulas)?;
    let mut font_cache = FontCache::new();
    let (measured, missing, substituted) = measure(&mut glyphs, &layout, &mut font_cache);
    // Extract drawText glyph slices for Rect shapes and mark those source glyphs skipped
    // so text renders solely inside its owning shape box without duplication.
    let mut shape_texts = vec![Vec::new(); layout.shapes.len()];
    for (si, sh) in layout.shapes.iter().enumerate() {
        if let ShapeKind::Rect {
            text_range: Some((u0, u1)),
            ..
        } = sh.kind
        {
            if let (Some(&g0), Some(&g1)) = (offsets.get(u0), offsets.get(u1)) {
                if g0 < g1 && g1 <= glyphs.len() {
                    let mut owned = Vec::new();
                    for item in &mut glyphs[g0..g1] {
                        if item.shape != 0 {
                            continue;
                        }
                        if !item.skip {
                            owned.push(*item);
                            item.skip = true;
                        }
                    }
                    if u0 > 0
                        && owned.first().is_some_and(|g| {
                            g.c == '\n' && g.picture == 0 && g.math == 0 && g.shape == 0
                        })
                    {
                        owned.remove(0);
                    }
                    shape_texts[si] = owned;
                }
            }
        }
    }
    let sheet = layout.sheet;
    let mut sections = std::mem::take(&mut layout.sections).into_iter().peekable();
    let breaks = std::mem::take(&mut layout.breaks);
    let cell_pb_raw = std::mem::take(&mut layout.cell_page_breaks);
    let mut pb_glyphs: Vec<usize> = cell_pb_raw
        .into_iter()
        .filter_map(|u| offsets.get(u).copied())
        .collect();
    pb_glyphs.sort_unstable();
    pb_glyphs.dedup();
    let hierarchy = build_table_hierarchy(&info.tables, &offsets);
    let table_ctx = TableCtx {
        info: &info,
        glyphs: &glyphs,
        offsets: &offsets,
        hierarchy: &hierarchy,
        pb_glyphs: &pb_glyphs,
    };
    let pages = breaks.iter().filter(|p| p.1).count();
    let columns = breaks.len() - pages;
    let boundaries: Vec<_> = breaks.iter().map(|p| offsets[p.0]).collect();
    let mut breaks = breaks.into_iter().peekable();
    let glyph_paths = match args.get("glyph_paths") {
        None => false,
        Some(v) => v.as_bool().ok_or("invalid glyph_paths")?,
    };
    let mut doc = Pages {
        layout,
        formulas,
        shape_texts,
        font_cache,
        reflow,
        glyph_paths,
        ..Default::default()
    };
    doc.advance(true)?;
    let mut cursor = 0;
    let mut flow = |doc: &mut Pages, cursor: &mut usize, end: usize| -> Result<()> {
        while let Some((at, page)) = breaks.next_if(|p| offsets[p.0] <= end) {
            let pos = offsets[at];
            if pos < *cursor {
                doc.layout.partial = true;
                continue;
            }
            doc.paragraph(&glyphs[*cursor..pos])?;
            let mut sec_changed = false;
            if let Some((_, new_sheet)) = sections.next_if(|(a, _)| *a == at) {
                doc.section += 1;
                doc.section_start = doc.pages;
                doc.layout.sheet = new_sheet;
                sec_changed = true;
            }
            if page
                && !sec_changed
                && !doc.page_has_content
                && doc.pages > 0
                && doc.column == 0
                && doc.col_notes.is_empty()
            {
                doc.y_hu = doc.layout.sheet.hu_top();
                doc.collapse_prev_hu = 0;
            } else {
                doc.advance(page)?;
            }
            *cursor = pos;
        }
        doc.paragraph(&glyphs[*cursor..end])?;
        *cursor = end;
        Ok(())
    };
    for (index, t) in info.tables.iter().enumerate() {
        if hierarchy.owned[index] {
            continue;
        }
        // A later section may have narrower columns than the first.
        if hierarchy.grids[index].is_none() {
            continue;
        }
        if offsets[t.offset] < cursor {
            continue;
        }
        let pre_end = trim_pre_table_anchor(&glyphs, cursor, offsets[t.cells[0].offset]);
        flow(&mut doc, &mut cursor, pre_end)?;
        cursor = offsets[t.cells[0].offset];
        let rendered_room = doc.table(index, &table_ctx)?;
        if rendered_room.is_none() {
            flow(&mut doc, &mut cursor, offsets[t.end])?;
        }
        if let Some(cap) = doc.layout.captions.get(&(false, index)).cloned() {
            if let Some((base_off_hu, total_hu)) = doc.caption_metrics_hu(false, index) {
                doc.reserve_hu(total_hu)?;
                if cap.style.units > 0 {
                    doc.emit_styled_text(
                        &cap.text,
                        cap.style,
                        doc.left_hu(),
                        doc.y_hu + base_off_hu,
                        cap.align,
                        doc.layout.sheet.body_hu(),
                    )?;
                    doc.y_hu += total_hu;
                    let floating = doc
                        .layout
                        .table_meta
                        .get(index)
                        .is_some_and(|m| !m.treat_as_char);
                    if floating {
                        doc.collapse_prev_hu = cap.gap_hu;
                    }
                } else {
                    doc.check_budget()?;
                    write!(
                        doc.svg,
                        r#"<text x="{}" y="{}" text-anchor="middle" font-size="13">{}</text>"#,
                        hu_to_px(doc.left_hu() + doc.layout.sheet.body_hu() / 2),
                        doc.page_top + hu_to_px(doc.y_hu + base_off_hu),
                        escape(&cap.text)
                    )?;
                    doc.y_hu += total_hu;
                }
            }
        }
        cursor = skip_post_table_anchor(
            &glyphs,
            offsets[t.end],
            &boundaries,
            rendered_room.unwrap_or(0),
        );
    }
    flow(&mut doc, &mut cursor, glyphs.len())?;
    doc.flush_layers()?;
    let height = doc.extent;
    let width = doc.widest;
    let mut svg = format!(
        r##"<svg xmlns="{NS}" width="{width}" height="{height}" viewBox="0 0 {width} {height}" font-family="Malgun Gothic, Noto Sans CJK KR, NanumGothic, Apple SD Gothic Neo, DejaVu Sans, sans-serif" font-size="16" fill="#1d2939" xml:space="preserve"><rect width="100%" height="100%" fill="#e2e6ec"/>"##
    );
    svg.push_str(&doc.svg);
    svg.push_str("</svg>");
    if svg.len() > 128 * MIB {
        return Err(LIMIT.into());
    }
    let mut warnings=vec!["Native preview estimates glyph widths and pagination. Fonts, spacing and floating object placement may differ."];
    if substituted > 0 {
        warnings
            .push("Unavailable fonts or glyphs were measured using the system sans-serif fallback.")
    }
    if missing > 0 {
        warnings.push("Some requested fonts or glyphs are unavailable. Estimated widths used.")
    }
    if !reflow {
        warnings.push("Reflow disabled. Long source lines are fitted to the column width.")
    }
    if doc.pictures < info.pictures.len() {
        warnings.push("Unavailable, unsupported or over-budget pictures use placeholders.")
    }
    if doc.scaled > 0 {
        warnings.push("Oversized pictures were scaled to fit the available space.")
    }
    if doc.overflow > 0 {
        warnings
            .push("Layout overflow. Oversized lines were compressed to fit the available space.")
    }
    if !info.equations.is_empty() {
        warnings.push("Equation layout is approximate. Unsupported scripts use text.")
    }
    if info.tables.len() > doc.tables {
        warnings.push("Complex or incomplete tables are shown in reading order.")
    }
    if info.truncated || doc.layout.partial {
        warnings.push(
            "Some layout or structural annotations were unavailable or exceeded preview limits.",
        )
    }
    Ok((
        svg.into_bytes(),
        json!({
        "output_svg_path":args["output_svg_path"],"page_count":doc.pages,
        "dimensions":{"width":width,"height":height},"degraded_font_metrics":true,"warnings":warnings,
        "layout":{"page_width":width,"page_height":sheet.height,"columns":sheet.columns,"column_gap":sheet.gap,"column_width":sheet.body(),"estimated":true},
        "stats":{"lines":doc.lines,"tables":doc.tables,"merged_cells":doc.merged,"repeated_headers":doc.repeated_headers,"kept_headings":doc.kept_headings,"highlights":doc.highlights,
        "pictures":info.pictures.len(),"measured_glyphs":measured,"fallback_measured_glyphs":substituted,"unmeasured_glyphs":missing,"square_wraps":doc.wrapped,"embedded_pictures":doc.pictures,"scaled_pictures":doc.scaled,
        "equations":info.equations.len(),"typeset_equations":math_count,"page_breaks":pages,"column_breaks":columns,"overflow":doc.overflow}
        }),
    ))
}

pub fn preview(mut file: File, args: &Value) -> Result<(Vec<u8>, Value)> {
    required(args, "output_svg_path")?;
    let terms = terms(args)?;
    let reflow = match args.get("reflow") {
        None => true,
        Some(v) => v.as_bool().ok_or("invalid reflow")?,
    };
    let mut text = Text::default();
    let mut outline = crate::structure::Outline::default();
    outline.collect = true;
    file.rewind()?;
    crate::read_document(file.try_clone()?, &mut text, &mut outline).map_err(
        |e| -> Box<dyn std::error::Error> {
            if e.to_string() == "unsupported" {
                "UNSUPPORTED_PREVIEW_FORMAT".into()
            } else {
                e
            }
        },
    )?;
    render(
        std::str::from_utf8(&text.0)?,
        serde_json::from_value(serde_json::to_value(outline)?)?,
        args,
        &terms,
        reflow,
        visual_layout::read(file, std::str::from_utf8(&text.0)?).unwrap_or_else(|_| Layout {
            partial: true,
            ..Default::default()
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn empty() -> Outline {
        Outline {
            tables: vec![],
            pictures: vec![],
            equations: vec![],
            truncated: false,
        }
    }

    #[test]
    fn section_controls_preserve_utf16_and_visibility() -> Result<()> {
        for hide in [false, true] {
            let mut layout = Layout::default();
            layout.decor.push(visual_layout::Decor {
                header: Some(visual_layout::DecorItem {
                    text: "A<&".into(),
                    hide,
                    ..Default::default()
                }),
                footer: None,
                numbering: Some((7, hide)),
                ..Default::default()
            });
            layout.hidden.push((0, 3));
            layout.breaks.push((5, true));
            let (svg, _) = render("😀\n가\n나", empty(), &json!({}), &[], true, layout)?;
            let s = std::str::from_utf8(&svg)?;
            assert_eq!(s.matches("A&lt;&amp;").count(), if hide { 1 } else { 2 });
            assert_eq!(s.contains(">7</text>"), !hide);
            assert!(
                s.contains(">8</text>")
                    && !s.contains('😀')
                    && s.contains('가')
                    && s.contains('나')
            );
        }
        Ok(())
    }

    #[test]
    fn highlight_across_wrap_and_escape() -> Result<()> {
        let args = json!({"output_svg_path":"p.svg","highlight":["aBc"]});
        let text = format!(
            "{}AbC <script>& 한글\n{}",
            "x".repeat(BODY / 9 - 1),
            "줄\n".repeat(80)
        );
        let (svg, result) = render(
            &text,
            empty(),
            &args,
            &terms(&args)?,
            true,
            Layout::default(),
        )?;
        let svg = std::str::from_utf8(&svg)?;
        resvg::usvg::roxmltree::Document::parse(svg)?;
        assert!(svg.contains("&lt;script&gt;&amp;"));
        assert_eq!(result["stats"]["highlights"], 2);
        assert!(result["page_count"].as_u64().unwrap() > 1);
        assert!(result.get("svg").is_none());
        Ok(())
    }

    #[test]
    fn table_offsets_use_utf16() -> Result<()> {
        let mut info = empty();
        info.tables.push(Table {
            offset: 3,
            end: 7,
            rows: Some(1),
            cols: Some(2),
            cells: (0..2)
                .map(|i| Cell {
                    offset: 3 + 2 * i,
                    end: 5 + 2 * i,
                    row: Some(0),
                    col: Some(i),
                    row_span: None,
                    col_span: None,
                })
                .collect(),
        });
        let (svg, result) = render(
            "😀\n가\n나\n",
            info,
            &json!({}),
            &[],
            true,
            Layout::default(),
        )?;
        assert_eq!(result["stats"]["tables"], 1);
        let svg = std::str::from_utf8(&svg)?;
        assert!(svg.contains(">가</text>") && svg.contains(">나</text>"));
        Ok(())
    }

    #[test]
    fn enforce_highlight_limits() {
        assert!(terms(&json!({"highlight":[""]})).is_err());
        assert!(terms(&json!({"highlight":["😀".repeat(129)]})).is_err());
        assert!(terms(&json!({"highlight":vec!["x";257]})).is_err());
        assert!(terms(&json!({"highlight":vec!["x".repeat(256);65]})).is_err());
    }

    #[test]
    fn merged_grid_rejects_overlap_and_preserves_content() -> Result<()> {
        let mut t: Table =
            serde_json::from_value(json!({"offset":0,"end":6,"rows":2,"cols":2,"cells":[
 {"offset":0,"end":2,"row":0,"col":0,"row_span":2},
 {"offset":2,"end":4,"row":0,"col":1},
 {"offset":4,"end":6,"row":1,"col":0}]}))?;
        assert!(grid(&t, &[0; 7]).is_none());
        t.cells[2].col = Some(1);
        let mut info = empty();
        info.tables.push(t);
        let (svg, result) = render("a\nb\nc\n", info, &json!({}), &[], true, Layout::default())?;
        assert_eq!(result["stats"]["merged_cells"], 1);
        assert_eq!(
            String::from_utf8(svg)?
                .matches("stroke=\"#000000\"")
                .count(),
            3
        );
        Ok(())
    }
    #[test]
    fn oversized_spans_preserve_each_line_and_column() -> Result<()> {
        for columns in 1..=2 {
            for room in [144, 167, 204, 241] {
                for counts in [[31, 2, 3], [1, 23, 19], [27, 11, 32]] {
                    let mut layout = Layout::default();
                    layout.sheet.columns = columns;
                    layout.sheet.height = 2 * MARGIN + room;
                    let sheet = layout.sheet;
                    let mut info = empty();
                    let mut text = String::new();
                    let mut cells = Vec::new();
                    for (i, n) in counts.into_iter().enumerate() {
                        let offset = text.len();
                        for j in 0..n {
                            writeln!(text, "C{i}L{j}")?;
                        }
                        cells.push(Cell {
                            offset,
                            end: text.len(),
                            row: Some(i.saturating_sub(1)),
                            col: Some(i.min(1)),
                            row_span: Some(if i == 0 { 2 } else { 1 }),
                            col_span: None,
                        });
                    }
                    info.tables.push(Table {
                        offset: 0,
                        end: text.len(),
                        rows: Some(2),
                        cols: Some(2),
                        cells,
                    });
                    let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
                    assert_eq!(meta["stats"]["merged_cells"], 1);
                    assert_eq!(meta["stats"]["overflow"], 0);
                    let svg = String::from_utf8(svg)?;
                    let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
                    let mut seen = [0; 3];
                    for node in doc.descendants().filter(|n| n.has_tag_name("text")) {
                        let label = node.text().unwrap();
                        let i = usize::from(label.as_bytes()[1] - b'0');
                        assert_eq!(label, format!("C{i}L{}", seen[i]));
                        seen[i] += 1;
                        let x = node.attribute("x").unwrap().parse::<usize>()?;
                        let y =
                            node.attribute("y").unwrap().parse::<usize>()? % (sheet.height + GAP);
                        assert_eq!(
                            (x - MARGIN) % (sheet.body() + sheet.gap),
                            6 + i.min(1) * (sheet.body() / 2)
                        );
                        assert!((MARGIN + 18..=MARGIN + room - 6).contains(&y));
                    }
                    assert_eq!(seen, counts);
                }
            }
        }
        Ok(())
    }
    #[test]
    fn oversized_single_line_fits_and_continuations_repeat_headers() -> Result<()> {
        let mut layout = Layout::default();
        layout.sheet.height = 2 * MARGIN + 144;
        layout.header_rows.push(1);
        layout.fonts.push((
            2,
            Style {
                size: 80,
                ..Default::default()
            },
        ));
        layout.fonts.push((4, Style::default()));
        layout.leading.extend([(2, 500), (4, 150)]);
        let mut info = empty();
        let text = format!("H\nX\n{}", "b\n".repeat(15));
        info.tables.push(serde_json::from_value(json!({
            "offset":0,"end":text.len(),"cols":2,"rows":2,"cells":[
            {"offset":0,"end":2,"row":0,"col":0,"col_span":2},
            {"offset":2,"end":text.len(),"row":1,"col":0,"col_span":2}]
        }))?);
        let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        assert_eq!(meta["stats"]["overflow"], 1);
        assert_eq!(svg.matches(">X</text>").count(), 1);
        assert_eq!(svg.matches(">b</text>").count(), 15);
        let repeats = meta["stats"]["repeated_headers"].as_u64().unwrap() as usize;
        assert!(repeats > 0);
        assert_eq!(svg.matches(">H</text>").count(), repeats + 1);
        assert!(svg.contains("scale(1 0.33000000)"));
        Ok(())
    }
    #[test]
    fn merged_headers_repeat_without_duplicating_body() -> Result<()> {
        for capacity in 3..=7 {
            for columns in 1..=2 {
                let mut layout = Layout::default();
                layout.sheet.height = 2 * MARGIN + capacity * 36;
                layout.sheet.columns = columns;
                layout.header_rows.push(1);
                let mut info = empty();
                let mut cells = Vec::new();
                let mut text = String::new();
                for (i, c) in "가나다라마바사아자차카타파하".chars().enumerate() {
                    text.push(c);
                    text.push('\n');
                    let (r, col, rs, cs) = match i {
                        0 => (0, 0, 2, 1),
                        1 => (0, 1, 1, 1),
                        2 => (1, 1, 1, 1),
                        _ => (i - 1, 0, 1, 2),
                    };
                    cells.push(Cell {
                        offset: i * 2,
                        end: i * 2 + 2,
                        row: Some(r),
                        col: Some(col),
                        row_span: Some(rs),
                        col_span: Some(cs),
                    });
                }
                info.tables.push(Table {
                    offset: 0,
                    end: 28,
                    rows: Some(13),
                    cols: Some(2),
                    cells,
                });
                let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
                let svg = String::from_utf8(svg)?;
                let groups = 11usize.div_ceil(capacity - 2);
                assert_eq!(meta["page_count"], groups.div_ceil(columns));
                assert_eq!(meta["stats"]["repeated_headers"], groups - 1);
                assert_eq!(meta["stats"]["merged_cells"], 12);
                for (i, c) in text.chars().filter(|&c| c != '\n').enumerate() {
                    assert_eq!(
                        svg.matches(&format!(">{c}</text>")).count(),
                        if i < 3 { groups } else { 1 }
                    );
                }
            }
        }
        Ok(())
    }

    #[test]
    fn keep_next_moves_wrapped_heading_with_first_body_line() -> Result<()> {
        for rows in 3..=20 {
            let mut layout = Layout::default();
            layout.sheet.height = 2 * MARGIN + rows * 24;
            let mut text = "글\n".repeat(rows - 2);
            layout.keep_next.push(text.encode_utf16().count());
            text.push_str(&"제".repeat(BODY / 16 + 1));
            text.push_str("\n본문");
            let (_, meta) = render(&text, empty(), &json!({}), &[], true, layout)?;
            assert_eq!(meta["stats"]["kept_headings"], 1);
            assert_eq!(meta["page_count"], 2);
            assert_eq!(meta["stats"]["lines"], rows + 1);
        }
        Ok(())
    }

    #[test]
    fn hwpx_picture_columns_breaks_and_size() -> Result<()> {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let png = resvg::tiny_skia::Pixmap::new(2, 1).unwrap().encode_png()?;
        let entries:[(&str,&[u8]);5]=[
 ("mimetype",b"application/hwp+zip"),
 ("Contents/content.hpf",br#"<package><manifest><item id="sec" href="Contents/section0.xml"/><item id="fig" href="BinData/x.png"/></manifest><spine><itemref idref="sec"/></spine></package>"#),
 ("Contents/header.xml",br#"<head><charPr id="2" height="1800"/></head>"#),
 ("Contents/section0.xml",br#"<sec xmlns="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph">
 <p:p><p:run charPrIDRef="2"><p:ctrl><p:colPr colCount="2" sameGap="1500"/></p:ctrl><p:t>A</p:t></p:run></p:p>
 <p:p columnBreak="1"><p:run><p:pic><p:img binaryItemIDRef="fig"/><p:sz width="7500" height="3750"/></p:pic></p:run></p:p>
 <p:p pageBreak="1"><p:run><p:t>B</p:t></p:run></p:p></sec>"#),
 ("BinData/x.png",&png)];
        for (name, bytes) in entries {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(bytes)?
        }
        let (svg, result) = preview(zip.finish()?, &json!({"output_svg_path":"p.svg"}))?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let pic = doc.descendants().find(|n| n.has_tag_name("image")).unwrap();
        assert_eq!(pic.attribute("x"), Some("407"));
        assert!(pic
            .attribute("href")
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert!(svg.contains("font-size=\"24\""));
        assert_eq!(result["page_count"], 2);
        assert_eq!(result["stats"]["embedded_pictures"], 1);
        Ok(())
    }
    #[test]
    fn typography_uses_ratio_tracking_leading_and_unavailable_font_fallback() -> Result<()> {
        for ratio in [50, 100, 150, 200] {
            for spacing in [-20, 0, 25] {
                let mut layout = Layout::default();
                layout.faces.push("AbsentTestFace012345".into());
                layout.leading.push((0, 200));
                let mut faces = [0; SCRIPT_COUNT];
                faces[0] = 1;
                let mut ratios = [100; SCRIPT_COUNT];
                ratios[0] = ratio;
                let mut spacings = [0; SCRIPT_COUNT];
                spacings[0] = spacing;
                layout.fonts.push((
                    0,
                    Style {
                        size: 20,
                        faces,
                        ratio: ratios,
                        spacing: spacings,
                        ..Default::default()
                    },
                ));
                let (svg, meta) = render("한\n글", empty(), &json!({}), &[], true, layout)?;
                let stats = &meta["stats"];
                assert_eq!(
                    stats["unmeasured_glyphs"].as_u64().unwrap()
                        + stats["fallback_measured_glyphs"].as_u64().unwrap(),
                    2
                );
                assert_eq!(stats["measured_glyphs"], stats["fallback_measured_glyphs"]);
                let svg = String::from_utf8(svg)?;
                let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
                let lines: Vec<_> = doc
                    .descendants()
                    .filter(|n| n.has_tag_name("text"))
                    .collect();
                let width = (ratio as i32 + spacing as i32) * 20 / 100;
                let actual = lines[0].attribute("textLength").unwrap().parse::<i32>()?;
                if stats["unmeasured_glyphs"] == 2 {
                    assert_eq!(actual, width);
                } else {
                    assert!(actual > 0);
                    assert!(lines[0].attribute("font-family").is_none());
                }
                let y = |i: usize| lines[i].attribute("y").unwrap().parse::<usize>().unwrap();
                assert_eq!(y(1) - y(0), 40);
            }
        }
        Ok(())
    }

    #[test]
    fn square_flow_clears_image_and_restores_width() -> Result<()> {
        for align in [Align::Left, Align::Right, Align::Center] {
            let mut info = empty();
            info.pictures = vec![0];
            let mut layout = Layout::default();
            layout.images.push(visual_layout::Picture {
                square: true,
                align: Some(align),
                width: 180,
                height: 100,
                data: "image".into(),
                ..Default::default()
            });
            let (svg, meta) = render(
                &"신문 본문 ".repeat(130),
                info,
                &json!({}),
                &[],
                true,
                layout,
            )?;
            assert_eq!(meta["stats"]["square_wraps"], 1);
            let svg = String::from_utf8(svg)?;
            let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
            let pic = doc.descendants().find(|n| n.has_tag_name("image")).unwrap();
            let num = |n: resvg::usvg::roxmltree::Node, k: &str| {
                n.attribute(k).unwrap().parse::<usize>().unwrap()
            };
            let x = num(pic, "x");
            let mut beside = false;
            let mut after = false;
            for n in doc.descendants().filter(|n| n.has_tag_name("text")) {
                if num(n, "y") < num(pic, "y") + 100 {
                    assert!(num(n, "x") >= x + 188 || num(n, "x") + num(n, "textLength") + 8 <= x);
                    beside = true;
                } else if num(n, "x") == MARGIN {
                    after = true;
                }
            }
            assert!(beside && after);
        }
        Ok(())
    }

    #[test]
    fn placement_layers_and_inline_flow() -> Result<()> {
        let mut info = empty();
        info.pictures = vec![1, 1, 1];
        let mut layout = Layout::default();
        for (inline, behind, align, data) in [
            (false, true, Align::Center, "back"),
            (true, false, Align::Left, "inline"),
            (false, false, Align::Right, "front"),
        ] {
            layout.images.push(visual_layout::Picture {
                inline,
                behind,
                overlay: !inline,
                align: Some(align),
                width: 100,
                height: 50,
                data: data.into(),
                ..Default::default()
            });
        }
        let (svg, meta) = render("AB", info, &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let positions: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("image"))
            .map(|n| n.attribute("x").unwrap())
            .collect();
        assert_eq!(positions, ["347", "74", "629"]);
        assert!(svg.find("base64,back") < svg.find(">A</text>"));
        assert!(svg.find("base64,front") > svg.find(">B</text>"));
        assert_eq!(meta["stats"]["lines"], 1);
        Ok(())
    }
    #[test]
    fn equation_and_styled_text_share_line() -> Result<()> {
        let mut info = empty();
        info.equations.push(Equation {
            offset: 1,
            script: "{{x_i} over {sqrt {y}}}".into(),
        });
        let mut layout = Layout::default();
        layout.fonts.push((
            0,
            Style {
                size: 18,
                bold: true,
                italic: true,
                underline: true,
                color: Some(0x123abc),
                ..Default::default()
            },
        ));
        layout.aligns.push((0, Align::Center));
        let (svg, meta) = render("가나", info, &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let text = doc.descendants().find(|n| n.has_tag_name("text")).unwrap();
        assert_eq!(text.attribute("fill"), Some("#123abc"));
        assert_eq!(text.attribute("font-weight"), Some("bold"));
        assert_eq!(text.attribute("font-style"), Some("italic"));
        assert_eq!(text.attribute("text-decoration"), Some("underline"));
        assert!(text.attribute("x").unwrap().parse::<usize>()? > MARGIN);
        assert_eq!(meta["stats"]["typeset_equations"], 1);
        assert_eq!(meta["stats"]["lines"], 1);
        Ok(())
    }
    #[test]
    fn equation_and_overflow_warning() -> Result<()> {
        assert_eq!(equation("x^{12}+y_3+z^{a}"), "x¹²+y₃+z^{a}");
        let (_, meta) = render(
            &"w".repeat(128),
            empty(),
            &json!({}),
            &[],
            false,
            Layout::default(),
        )?;
        assert_eq!(meta["stats"]["overflow"], 1);
        Ok(())
    }
    #[test]
    fn word_wrap_preserves_words_and_numbering_prefixes() -> Result<()> {
        let mut layout = Layout::default();
        layout.sheet.width = 2 * MARGIN + 180;
        layout.numberings.insert(
            2,
            vec![
                ParaHead {
                    start: 1,
                    level: 1,
                    text_offset: 50,
                    offset_percent: true,
                    format: NumFormat::RomanCapital,
                    template: "^1.".into(),
                },
                ParaHead {
                    start: 1,
                    level: 2,
                    text_offset: 50,
                    offset_percent: true,
                    format: NumFormat::Digit,
                    template: "^1.^2)".into(),
                },
            ],
        );
        layout.paras.push((
            0,
            ParaStyle {
                word_break_latin: true,
                word_break_non_latin: true,
                heading_kind: HeadingKind::Number,
                heading_id: 2,
                heading_level: 0,
                ..Default::default()
            },
        ));
        layout.paras.push((
            14,
            ParaStyle {
                word_break_latin: true,
                word_break_non_latin: true,
                heading_kind: HeadingKind::Number,
                heading_id: 2,
                heading_level: 1,
                ..Default::default()
            },
        ));
        layout.fonts.push((
            0,
            Style {
                size: 15,
                units: 1150,
                ..Default::default()
            },
        ));
        let (svg, meta) = render(
            "대출량 계산과 증가율 비교\n세부 항목",
            empty(),
            &json!({}),
            &[],
            true,
            layout,
        )?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let texts: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect();
        assert_eq!(texts.iter().filter(|&&t| t == "I.").count(), 1);
        assert_eq!(texts.iter().filter(|&&t| t == "I.1)").count(), 1);
        // Word-break must keep "대출량", "계산과", "증가율", "비교" intact across wrapped lines.
        let body: String = texts
            .iter()
            .copied()
            .filter(|&t| t != "I." && t != "I.1)")
            .collect();
        assert!(body.contains("대출량") && body.contains("계산과") && body.contains("증가율"));
        assert!(meta["stats"]["lines"].as_u64().unwrap() >= 3);
        Ok(())
    }
    #[test]
    fn multiple_footnotes_stack_without_overlap() -> Result<()> {
        let mut layout = Layout::default();
        layout.decor.push(visual_layout::Decor {
            footnote_line: visual_layout::FootNoteLine {
                enabled: true,
                length_hu: 14_173,
                below_line_hu: 567,
                above_line_hu: 850,
                between_hu: 283,
            },
            ..Default::default()
        });
        let note_style = Style {
            size: 15,
            units: 1150,
            ..Default::default()
        };
        layout.notes.push(NoteItem {
            offset: 2,
            text: "1) 첫째 각주".into(),
            style: note_style,
        });
        layout.notes.push(NoteItem {
            offset: 5,
            text: "2) 둘째 각주".into(),
            style: note_style,
        });
        let (svg, _) = render("가나\n다라", empty(), &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        assert_eq!(
            doc.descendants().filter(|n| n.has_tag_name("line")).count(),
            1
        );
        let y_of = |needle: &str| {
            doc.descendants()
                .find(|n| n.has_tag_name("text") && n.text().is_some_and(|t| t.contains(needle)))
                .unwrap()
                .attribute("y")
                .unwrap()
                .parse::<usize>()
                .unwrap()
        };
        let y1 = y_of("첫째");
        let y2 = y_of("둘째");
        assert!(
            y2 >= y1 + 15,
            "expected stacked footnotes, got y1={y1} y2={y2}"
        );
        Ok(())
    }
    #[test]
    fn extreme_cell_margins_preserve_positive_split_scale() -> Result<()> {
        let mut layout = Layout::default();
        layout.sheet.height = 2 * MARGIN + 150;
        layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![20_000],
            cells: vec![visual_layout::CellMeta {
                height_hu: 0,
                margin_hu: [100, 100, 20_000, 20_000],
                vert_align: Align::Left,
                ..Default::default()
            }],
            ..Default::default()
        });
        let text = "줄\n".repeat(12);
        let mut info = empty();
        info.tables.push(Table {
            offset: 0,
            end: text.len(),
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: text.len(),
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let (svg, _) = render(&text, info, &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        assert!(!svg.contains("scale(1 0.00000000)"));
        assert_eq!(svg.matches(">줄</text>").count(), 12);
        Ok(())
    }
    #[test]
    fn equation_baseline_aligns_with_tall_text_and_hanging_indent_and_scripts() -> Result<()> {
        // M6: all 7 script buckets.
        assert_eq!(char_script('한', false), 0);
        assert_eq!(char_script(' ', false), 0);
        assert_eq!(char_script(' ', true), 1);
        assert_eq!(char_script('é', false), 1);
        assert_eq!(char_script('漢', false), 2);
        assert_eq!(char_script('あ', false), 3);
        assert_eq!(char_script('①', false), 4);
        assert_eq!(char_script('α', false), 5);
        assert_eq!(char_script('∑', false), 5);
        assert_eq!(char_script('\u{E000}', false), 6);

        // M4: equation box aligns to taller sibling glyph baseline.
        let mut info = empty();
        info.equations.push(Equation {
            offset: 1,
            script: "{a over b}".into(),
        });
        let mut layout = Layout::default();
        layout.equations.push(visual_layout::EquationMeta {
            width_hu: 2000,
            height_hu: 1200,
            base_line: 60,
            affect_lspacing: false,
            out_margin_hu: [0; 4],
        });
        layout.fonts.push((
            0,
            Style {
                size: 40,
                units: 3000,
                ..Default::default()
            },
        ));
        let (svg, _) = render("가", info, &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let text_y: f64 = doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("가"))
            .unwrap()
            .attribute("y")
            .unwrap()
            .parse()?;
        let eq_tr = doc
            .descendants()
            .find(|n| n.has_tag_name("g") && n.attribute("font-family").is_some())
            .unwrap()
            .attribute("transform")
            .unwrap();
        let eq_y: f64 = eq_tr
            .split("translate(")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()?;
        assert!((eq_y - text_y).abs() <= 6.0, "eq_y={eq_y} text_y={text_y}");

        // M5: negative indent_hu applies hanging indent to continuation lines.
        let mut hang_layout = Layout::default();
        hang_layout.sheet.width = 2 * MARGIN + 160;
        hang_layout.paras.push((
            0,
            ParaStyle {
                indent_hu: -900,
                word_break_non_latin: true,
                ..Default::default()
            },
        ));
        hang_layout.fonts.push((
            0,
            Style {
                size: 16,
                units: 1200,
                ..Default::default()
            },
        ));
        let (svg, _) = render(
            "첫째 줄의 긴 한국어 문장이 이어집니다",
            empty(),
            &json!({}),
            &[],
            true,
            hang_layout,
        )?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let xs: Vec<usize> = doc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .map(|n| n.attribute("x").unwrap().parse().unwrap())
            .collect();
        assert!(xs.len() >= 2);
        assert_eq!(xs[0], MARGIN);
        assert!(xs.iter().skip(1).any(|&x| x == MARGIN + 12));
        Ok(())
    }
    #[test]
    fn split_table_and_square_wrap_respect_footnote_zone_and_cell_indent_and_level10() -> Result<()>
    {
        // M2: split table must not intrude into reserved footnote region on the same column.
        let mut layout = Layout::default();
        layout.sheet.height = 2 * MARGIN + 180;
        layout.decor.push(visual_layout::Decor {
            footnote_line: visual_layout::FootNoteLine {
                enabled: true,
                length_hu: 14_173,
                below_line_hu: 567,
                above_line_hu: 850,
                between_hu: 283,
            },
            ..Default::default()
        });
        layout.notes.push(NoteItem {
            offset: 2,
            text: "1) 하단 각주".into(),
            style: Style {
                size: 16,
                units: 1200,
                ..Default::default()
            },
        });
        let prefix = "본문\n";
        let cell_body = "셀\n".repeat(12);
        let text = format!("{prefix}{cell_body}");
        let mut info = empty();
        info.tables.push(Table {
            offset: prefix.encode_utf16().count(),
            end: text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: prefix.encode_utf16().count(),
                end: text.encode_utf16().count(),
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
        assert!(meta["page_count"].as_u64().unwrap() >= 2);
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let fn_line_y: usize = doc
            .descendants()
            .find(|n| n.has_tag_name("line"))
            .unwrap()
            .attribute("y1")
            .unwrap()
            .parse()?;
        // Page-1 table cells must stay above the footnote divider line.
        for n in doc
            .descendants()
            .filter(|n| n.has_tag_name("text") && n.text() == Some("셀"))
        {
            let y: usize = n.attribute("y").unwrap().parse()?;
            if y < 2 * MARGIN + 180 {
                assert!(
                    y < fn_line_y,
                    "cell text y={y} crossed footnote line {fn_line_y}"
                );
            }
        }

        // M2: square-wrap side line carrying footnotes must not overlap the picture's bottom.
        let mut sq = Layout::default();
        sq.sheet.height = 2 * MARGIN + 144;
        sq.images.push(visual_layout::Picture {
            square: true,
            align: Some(Align::Left),
            width: 180,
            height: 120,
            data: "image".into(),
            ..Default::default()
        });
        sq.notes.push(NoteItem {
            offset: 1,
            text: "1) 첫째각주".into(),
            style: Style::default(),
        });
        sq.notes.push(NoteItem {
            offset: 2,
            text: "2) 둘째각주".into(),
            style: Style::default(),
        });
        let mut sq_info = empty();
        sq_info.pictures = vec![0];
        let (sq_svg, sq_meta) = render(&"본문 ".repeat(60), sq_info, &json!({}), &[], true, sq)?;
        assert!(sq_meta["page_count"].as_u64().unwrap() >= 2);
        let sq_svg = String::from_utf8(sq_svg)?;
        let sq_doc = resvg::usvg::roxmltree::Document::parse(&sq_svg)?;
        let img = sq_doc
            .descendants()
            .find(|n| n.has_tag_name("image"))
            .unwrap();
        let img_y: usize = img.attribute("y").unwrap().parse()?;
        let img_h: usize = img.attribute("height").unwrap().parse()?;
        let img_bottom = img_y + img_h;
        let p1_end = 2 * MARGIN + 144;
        let mut found_notes = 0usize;
        for n in sq_doc
            .descendants()
            .filter(|n| n.has_tag_name("text") && n.text().is_some_and(|t| t.contains("각주")))
        {
            found_notes += 1;
            let ny: usize = n.attribute("y").unwrap().parse()?;
            // Footnote baseline minus ascent (~12px) must not overlap the page-1 image.
            if ny < p1_end {
                assert!(
                    ny.saturating_sub(12) >= img_bottom,
                    "footnote y={ny} overlapped square picture bottom={img_bottom}"
                );
            }
        }
        assert_eq!(found_notes, 2);

        // Also verify when a single footnote DOES fit below the square picture on page 1,
        // its top remains strictly below the picture bottom.
        let mut sq_fit = Layout::default();
        sq_fit.sheet.height = 2 * MARGIN + 200;
        sq_fit.images.push(visual_layout::Picture {
            square: true,
            align: Some(Align::Left),
            width: 180,
            height: 100,
            data: "image".into(),
            ..Default::default()
        });
        sq_fit.notes.push(NoteItem {
            offset: 2,
            text: "1) 적합각주".into(),
            style: Style::default(),
        });
        let mut sq_fit_info = empty();
        sq_fit_info.pictures = vec![0];
        let (sq_fit_svg, _) = render(
            &"본문 ".repeat(20),
            sq_fit_info,
            &json!({}),
            &[],
            true,
            sq_fit,
        )?;
        let sq_fit_svg = String::from_utf8(sq_fit_svg)?;
        let sq_fit_doc = resvg::usvg::roxmltree::Document::parse(&sq_fit_svg)?;
        let fit_img = sq_fit_doc
            .descendants()
            .find(|n| n.has_tag_name("image"))
            .unwrap();
        let fit_img_bottom = fit_img.attribute("y").unwrap().parse::<usize>()?
            + fit_img.attribute("height").unwrap().parse::<usize>()?;
        let fit_note = sq_fit_doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text().is_some_and(|t| t.contains("적합각주")))
            .unwrap();
        let fit_note_y: usize = fit_note.attribute("y").unwrap().parse()?;
        assert!(fit_note_y < 2 * MARGIN + 200);
        assert!(
            fit_note_y.saturating_sub(12) >= fit_img_bottom,
            "page-1 footnote y={fit_note_y} overlapped picture bottom={fit_img_bottom}"
        );

        // M5: table cell per-paragraph indent and hanging indent.
        let mut cell_layout = Layout::default();
        cell_layout.sheet.width = 2 * MARGIN + 220;
        let p1 = "첫째 문단 길게 이어지는 내용\n";
        let p2 = "둘째 문단 내어쓰기 이어지는 내용\n";
        let cell_text = format!("{p1}{p2}");
        cell_layout.paras.push((
            0,
            ParaStyle {
                indent_hu: 900,
                word_break_non_latin: true,
                ..Default::default()
            },
        ));
        cell_layout.paras.push((
            p1.encode_utf16().count(),
            ParaStyle {
                indent_hu: -600,
                word_break_non_latin: true,
                ..Default::default()
            },
        ));
        cell_layout.fonts.push((
            0,
            Style {
                size: 16,
                units: 1200,
                ..Default::default()
            },
        ));
        cell_layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![220 * HU_PER_PX],
            cells: vec![visual_layout::CellMeta {
                height_hu: 0,
                margin_hu: [300, 300, 200, 200],
                vert_align: Align::Left,
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut cinfo = empty();
        cinfo.tables.push(Table {
            offset: 0,
            end: cell_text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: cell_text.encode_utf16().count(),
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let (csvg, _) = render(&cell_text, cinfo, &json!({}), &[], true, cell_layout)?;
        let csvg = String::from_utf8(csvg)?;
        let cdoc = resvg::usvg::roxmltree::Document::parse(&csvg)?;
        let cxs: Vec<usize> = cdoc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .map(|n| n.attribute("x").unwrap().parse().unwrap())
            .collect();
        // Margin=65 + cell left margin 4px = 69; p1 first line +12px=81, p2 first line=69, p2 wrap +8px=77.
        assert!(cxs.contains(&(MARGIN + 4 + 12)), "cxs={cxs:?}");
        assert!(cxs.contains(&(MARGIN + 4)), "cxs={cxs:?}");
        assert!(cxs.contains(&(MARGIN + 4 + 8)), "cxs={cxs:?}");

        // M8: level-10 (^10) numbering template formatting.
        let mut heads = Vec::new();
        for lv in 1..=10u8 {
            heads.push(ParaHead {
                start: 1,
                level: lv,
                text_offset: 50,
                offset_percent: true,
                format: if lv == 10 {
                    NumFormat::LatinCapital
                } else {
                    NumFormat::Digit
                },
                template: "^1-^10.".into(),
            });
        }
        let mut counters = [0usize; 10];
        counters[0] = 2;
        counters[9] = 3;
        assert_eq!(format_para_head(&heads[9], &heads, &counters), "2-C.");
        Ok(())
    }
    #[test]
    fn border_fill_floating_table_and_line_spacing_modes() -> Result<()> {
        // Test 1: borderFill background fill + NONE borders + floating vertRelTo="PAPER" table.
        let mut layout = Layout::default();
        layout.border_fills.insert(
            9,
            visual_layout::BorderFill {
                sides: [visual_layout::BorderSide::default(); 4],
                fill: Some(0xAA0000),
            },
        );
        layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![30_000],
            table_width_hu: 30_000,
            horz_align: Align::Left,
            horz_rel_paper: true,
            horz_offset_hu: 750, // 10px, strictly inside left margin (65px)
            vert_rel_paper: true,
            vert_offset_hu: 22_500, // 300px
            cells: vec![visual_layout::CellMeta {
                height_hu: 3_000,
                margin_hu: [150, 150, 150, 150],
                vert_align: Align::Center,
                border_fill_id: 9,
            }],
            ..Default::default()
        });
        let text = "표지제목\n";
        let mut info = empty();
        info.tables.push(Table {
            offset: 0,
            end: text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: text.encode_utf16().count(),
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let (svg, _) = render(text, info, &json!({}), &[], true, layout)?;
        let svg = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg)?;
        let fill_rect = doc
            .descendants()
            .find(|n| n.has_tag_name("rect") && n.attribute("fill") == Some("#aa0000"))
            .expect("cell fill rect missing");
        assert_eq!(fill_rect.attribute("x"), Some("10"));
        assert_eq!(fill_rect.attribute("y"), Some("300"));
        assert!(
            doc.descendants()
                .all(|n| n.attribute("stroke") != Some("#000000")),
            "NONE borders must not emit black stroke"
        );

        // Test 2: PERCENT 0 empty paragraph takes 0 height; FIXED lineSpacing overrides PERCENT.
        let mut ls_layout = Layout::default();
        ls_layout.paras.push((
            0,
            ParaStyle {
                line_zero: true,
                ..Default::default()
            },
        ));
        ls_layout.paras.push((
            1,
            ParaStyle {
                line_fixed_hu: 3_000, // 40px
                ..Default::default()
            },
        ));
        ls_layout.fonts.push((
            0,
            Style {
                size: 16,
                units: 1200,
                ..Default::default()
            },
        ));
        let (lsvg, _) = render(
            "\n첫줄\n둘째줄\n",
            empty(),
            &json!({}),
            &[],
            true,
            ls_layout,
        )?;
        let lsvg = String::from_utf8(lsvg)?;
        let ldoc = resvg::usvg::roxmltree::Document::parse(&lsvg)?;
        let ys: Vec<usize> = ldoc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .map(|n| n.attribute("y").unwrap().parse().unwrap())
            .collect();
        assert_eq!(ys.len(), 2);
        // Zero-height anchor paragraph must not push line 1 down; FIXED 3000hu = 40px between lines.
        assert!(ys[0] < MARGIN + 25, "ys={ys:?}");
        assert_eq!(ys[1] - ys[0], 40, "ys={ys:?}");

        // Test 3: trailing blank newlines at page bottom do not spawn an empty page,
        // while an empty numbered paragraph IS preserved and rendered on page 2.
        let mut bp_layout = Layout::default();
        bp_layout.sheet.height = 2 * MARGIN + 72; // 3 lines of 24px
        let (_, bp_meta) = render(
            "첫줄\n둘째줄\n셋째줄\n\n\n\n",
            empty(),
            &json!({}),
            &[],
            true,
            bp_layout,
        )?;
        assert_eq!(bp_meta["page_count"].as_u64(), Some(1));

        let mut num_bp = Layout::default();
        num_bp.sheet.height = 2 * MARGIN + 72;
        num_bp.numberings.insert(
            1,
            vec![ParaHead {
                start: 1,
                level: 1,
                text_offset: 50,
                offset_percent: true,
                format: NumFormat::Digit,
                template: "^1.".into(),
            }],
        );
        let num_text = "첫줄\n둘째줄\n셋째줄\n\n";
        num_bp.paras.push((
            "첫줄\n둘째줄\n셋째줄\n".encode_utf16().count(),
            ParaStyle {
                heading_kind: HeadingKind::Number,
                heading_id: 1,
                heading_level: 0,
                ..Default::default()
            },
        ));
        let (nsvg, nmeta) = render(num_text, empty(), &json!({}), &[], true, num_bp)?;
        assert_eq!(nmeta["page_count"].as_u64(), Some(2));
        assert!(String::from_utf8(nsvg)?.contains("1."));

        // Test 4: whitespace-only anchor (" \n") right before a real table does not push it down.
        let ws_text = " \n표셀\n";
        let mut ws_info = empty();
        let cell_off = " \n".encode_utf16().count();
        ws_info.tables.push(Table {
            offset: cell_off,
            end: ws_text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: cell_off,
                end: ws_text.encode_utf16().count(),
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let (wsvg, _) = render(ws_text, ws_info, &json!({}), &[], true, Layout::default())?;
        let wsvg = String::from_utf8(wsvg)?;
        let wdoc = resvg::usvg::roxmltree::Document::parse(&wsvg)?;
        let tbl_rect = wdoc
            .descendants()
            .find(|n| n.has_tag_name("rect") && n.attribute("stroke") == Some("#000000"))
            .unwrap();
        assert_eq!(tbl_rect.attribute("y"), Some(MARGIN.to_string().as_str()));

        // Test 5: section change on an empty page still emits the new section's header.
        let mut sec_layout = Layout::default();
        sec_layout.decor.push(visual_layout::Decor {
            header: Some(visual_layout::DecorItem {
                text: "구역1".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        sec_layout.decor.push(visual_layout::Decor {
            header: Some(visual_layout::DecorItem {
                text: "구역2".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        sec_layout.breaks.push((0, true));
        sec_layout
            .sections
            .push((0, visual_layout::Sheet::default()));
        let (ssvg, smeta) = render("본문\n", empty(), &json!({}), &[], true, sec_layout)?;
        let ssvg = String::from_utf8(ssvg)?;
        assert_eq!(smeta["page_count"].as_u64(), Some(2));
        assert!(ssvg.contains("구역2"));

        // Test 6: symbol fallback chain and CJK corner bracket width compression.
        let mut sym_layout = Layout::default();
        sym_layout.faces.push("한양신명조".into());
        sym_layout.fonts.push((
            0,
            Style {
                size: 16,
                units: 1200,
                faces: [1; SCRIPT_COUNT],
                ..Default::default()
            },
        ));
        let mut cache = FontCache::new();
        let sym_glyphs = make_glyphs(
            "❍「가」",
            sym_layout.fonts[0].1,
            Align::Left,
            &sym_layout,
            &mut cache,
        );
        #[cfg(windows)]
        assert!(
            sym_glyphs[0].advance_hu > 0,
            "bullet should be measured via fallback chain on Windows"
        );
        if sym_glyphs[1].advance_hu > 0 && sym_glyphs[2].advance_hu > 0 {
            assert!(
                sym_glyphs[1].advance_hu < sym_glyphs[2].advance_hu,
                "corner bracket 「 should be narrower than full-width Hangul 가"
            );
        }
        Ok(())
    }

    #[test]
    fn m2_1_narrow_cell_shrinks_margins_without_compressing_glyph() -> Result<()> {
        let mut layout = Layout::default();
        let style = Style {
            size: 19,
            units: 1440,
            ..Default::default()
        };
        layout.fonts.push((0, style));
        layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![10_000, 1_586, 10_000],
            table_width_hu: 21_586,
            cells: vec![
                visual_layout::CellMeta {
                    margin_hu: [510, 510, 141, 141],
                    ..Default::default()
                };
                3
            ],
            ..Default::default()
        });
        let text = "가\n⇨\n나\n";
        let mut info = empty();
        info.tables.push(Table {
            offset: 0,
            end: text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(3),
            cells: vec![
                Cell {
                    offset: 0,
                    end: 2,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 2,
                    end: 4,
                    row: Some(0),
                    col: Some(1),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 4,
                    end: 6,
                    row: Some(0),
                    col: Some(2),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        let (svg, meta) = render(text, info, &json!({}), &[], true, layout)?;
        assert_eq!(meta["stats"]["overflow"], 0);
        let svg_str = String::from_utf8(svg)?;
        assert!(svg_str.contains(">⇨</text>"));
        Ok(())
    }

    #[test]
    fn m2_1_narrow_cell_borrows_bounded_width_from_adjacent_cols() -> Result<()> {
        let mut b_layout = Layout::default();
        let style = Style {
            size: 19,
            units: 1440,
            ..Default::default()
        };
        b_layout.fonts.push((0, style));
        b_layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![9_000, 1_298, 9_000],
            table_width_hu: 19_298,
            cells: vec![
                visual_layout::CellMeta {
                    margin_hu: [28, 28, 28, 28],
                    ..Default::default()
                };
                3
            ],
            ..Default::default()
        });
        let b_text = "좌\n⇒\n우\n";
        let mut b_info = empty();
        b_info.tables.push(Table {
            offset: 0,
            end: b_text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(3),
            cells: vec![
                Cell {
                    offset: 0,
                    end: 2,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 2,
                    end: 4,
                    row: Some(0),
                    col: Some(1),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 4,
                    end: 6,
                    row: Some(0),
                    col: Some(2),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        let (_, b_meta) = render(b_text, b_info, &json!({}), &[], true, b_layout)?;
        assert_eq!(b_meta["stats"]["overflow"], 0);
        Ok(())
    }

    #[test]
    fn m2_1_genuine_overflow_refuses_borrow_past_cap() -> Result<()> {
        let mut o_layout = Layout::default();
        let style = Style {
            size: 19,
            units: 1440,
            ..Default::default()
        };
        o_layout.fonts.push((0, style));
        o_layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![9_000, 900, 9_000],
            table_width_hu: 18_900,
            cells: vec![
                visual_layout::CellMeta {
                    margin_hu: [28, 28, 28, 28],
                    ..Default::default()
                };
                3
            ],
            ..Default::default()
        });
        let b_text = "좌\n⇒\n우\n";
        let mut o_info = empty();
        o_info.tables.push(Table {
            offset: 0,
            end: b_text.encode_utf16().count(),
            rows: Some(1),
            cols: Some(3),
            cells: vec![
                Cell {
                    offset: 0,
                    end: 2,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 2,
                    end: 4,
                    row: Some(0),
                    col: Some(1),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 4,
                    end: 6,
                    row: Some(0),
                    col: Some(2),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        let (_, o_meta) = render(b_text, o_info, &json!({}), &[], true, o_layout)?;
        assert_eq!(o_meta["stats"]["overflow"], 1);
        Ok(())
    }

    #[test]
    fn m2_1_merge_boundary_refuses_column_borrow() -> Result<()> {
        let mut m_layout = Layout::default();
        let style = Style {
            size: 19,
            units: 1440,
            ..Default::default()
        };
        m_layout.fonts.push((0, style));
        m_layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![9_000, 1_298, 9_000],
            table_width_hu: 19_298,
            cells: vec![
                visual_layout::CellMeta {
                    margin_hu: [28, 28, 28, 28],
                    ..Default::default()
                };
                4
            ],
            ..Default::default()
        });
        let m_text = "병합\n좌\n⇒\n우\n";
        let mut m_info = empty();
        m_info.tables.push(Table {
            offset: 0,
            end: m_text.encode_utf16().count(),
            rows: Some(2),
            cols: Some(3),
            cells: vec![
                Cell {
                    offset: 0,
                    end: 3,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(3),
                },
                Cell {
                    offset: 3,
                    end: 5,
                    row: Some(1),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 5,
                    end: 7,
                    row: Some(1),
                    col: Some(1),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: 7,
                    end: 9,
                    row: Some(1),
                    col: Some(2),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        let (_, m_meta) = render(m_text, m_info, &json!({}), &[], true, m_layout)?;
        assert_eq!(m_meta["stats"]["overflow"], 1);
        Ok(())
    }

    #[test]
    fn m2_2_nested_26_children_and_cell_page_break_split_across_pages() -> Result<()> {
        let mut text = String::new();
        let mut tables = Vec::new();
        tables.push(Table {
            offset: 0,
            end: 0,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: 0,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let mut cell_pb_off = 0usize;
        for k in 0..26usize {
            if k == 13 {
                cell_pb_off = text.encode_utf16().count();
            }
            let t_off = text.encode_utf16().count();
            let mut cells = Vec::new();
            for c in 0..3usize {
                let c_off = text.encode_utf16().count();
                writeln!(text, "K{k}C{c}")?;
                let c_end = text.encode_utf16().count();
                cells.push(Cell {
                    offset: c_off,
                    end: c_end,
                    row: Some(0),
                    col: Some(c),
                    row_span: Some(1),
                    col_span: Some(1),
                });
            }
            let t_end = text.encode_utf16().count();
            tables.push(Table {
                offset: t_off,
                end: t_end,
                rows: Some(1),
                cols: Some(3),
                cells,
            });
            text.push('\n');
        }
        let total_u16 = text.encode_utf16().count();
        tables[0].end = total_u16;
        tables[0].cells[0].end = total_u16;
        let mut layout = Layout::default();
        layout.sheet.height = 2 * MARGIN + 180;
        layout.cell_page_breaks.push(cell_pb_off);
        layout.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![BODY * HU_PER_PX],
            table_width_hu: BODY * HU_PER_PX,
            cells: vec![visual_layout::CellMeta {
                height_hu: 282,
                margin_hu: [150, 150, 150, 150],
                ..Default::default()
            }],
            ..Default::default()
        });
        for _ in 0..26 {
            layout.table_meta.push(visual_layout::TableMeta {
                col_widths_hu: vec![12_000, 12_000, 12_000],
                table_width_hu: 36_000,
                cells: vec![visual_layout::CellMeta::default(); 3],
                ..Default::default()
            });
        }
        let mut info = empty();
        info.tables = tables;
        let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
        let svg_str = String::from_utf8(svg)?;
        assert!(meta["page_count"].as_u64().unwrap() >= 3);
        assert_eq!(meta["stats"]["tables"].as_u64(), Some(27));
        for k in 0..26 {
            for c in 0..3 {
                assert_eq!(
                    svg_str.matches(&format!(">K{k}C{c}</text>")).count(),
                    1,
                    "missing/duplicated K{k}C{c}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn m2_2_side_by_side_nested_tables_split_in_parallel() -> Result<()> {
        let mut s_text = String::new();
        let mut s_tables = Vec::new();
        s_tables.push(Table {
            offset: 0,
            end: 0,
            rows: Some(1),
            cols: Some(2),
            cells: Vec::new(),
        });
        for side in 0..2usize {
            let p_off = s_text.encode_utf16().count();
            let mut c_cells = Vec::new();
            for rr in 0..20usize {
                for cc in 0..4usize {
                    let co = s_text.encode_utf16().count();
                    writeln!(s_text, "S{side}R{rr}C{cc}")?;
                    let ce = s_text.encode_utf16().count();
                    c_cells.push(Cell {
                        offset: co,
                        end: ce,
                        row: Some(rr),
                        col: Some(cc),
                        row_span: Some(1),
                        col_span: Some(1),
                    });
                }
            }
            let c_end = s_text.encode_utf16().count();
            s_tables.push(Table {
                offset: p_off,
                end: c_end,
                rows: Some(20),
                cols: Some(4),
                cells: c_cells,
            });
            s_text.push('\n');
            let p_end = s_text.encode_utf16().count();
            s_tables[0].cells.push(Cell {
                offset: p_off,
                end: p_end,
                row: Some(0),
                col: Some(side),
                row_span: Some(1),
                col_span: Some(1),
            });
        }
        s_tables[0].end = s_text.encode_utf16().count();
        let mut s_layout = Layout::default();
        s_layout.sheet.height = 2 * MARGIN + 320;
        let mut s_info = empty();
        s_info.tables = s_tables;
        let (s_svg, s_meta) = render(&s_text, s_info, &json!({}), &[], true, s_layout)?;
        let s_svg_str = String::from_utf8(s_svg)?;
        let s_doc = resvg::usvg::roxmltree::Document::parse(&s_svg_str)?;
        assert!(s_meta["page_count"].as_u64().unwrap() >= 2);
        assert_eq!(s_meta["stats"]["tables"].as_u64(), Some(3));
        let lx: usize = s_doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("S0R0C0"))
            .unwrap()
            .attribute("x")
            .unwrap()
            .parse()?;
        let rx: usize = s_doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("S1R0C0"))
            .unwrap()
            .attribute("x")
            .unwrap()
            .parse()?;
        assert!(
            rx > lx + 200,
            "side-by-side nested tables overlapped: lx={lx}, rx={rx}"
        );
        assert_eq!(s_svg_str.matches(">S0R19C3</text>").count(), 1);
        assert_eq!(s_svg_str.matches(">S1R19C3</text>").count(), 1);
        Ok(())
    }

    #[test]
    fn m2_2_nested_table_tall_vertical_merge_slices_without_overflow() -> Result<()> {
        let mut text = String::new();
        let mut c_cells = Vec::new();
        let rows = 18usize;
        // Col 0 vertically merged across all 18 rows inside a child table taller than 1 page.
        let m_off = text.encode_utf16().count();
        writeln!(text, "병합열")?;
        c_cells.push(Cell {
            offset: m_off,
            end: text.encode_utf16().count(),
            row: Some(0),
            col: Some(0),
            row_span: Some(rows),
            col_span: Some(1),
        });
        for r in 0..rows {
            let co = text.encode_utf16().count();
            writeln!(text, "행{r}")?;
            c_cells.push(Cell {
                offset: co,
                end: text.encode_utf16().count(),
                row: Some(r),
                col: Some(1),
                row_span: Some(1),
                col_span: Some(1),
            });
        }
        let end = text.encode_utf16().count();
        let mut info = empty();
        info.tables.push(Table {
            offset: 0,
            end,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        info.tables.push(Table {
            offset: 0,
            end,
            rows: Some(rows),
            cols: Some(2),
            cells: c_cells,
        });
        let mut layout = Layout::default();
        layout.sheet.height = 2 * MARGIN + 220;
        let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
        let svg_str = String::from_utf8(svg)?;
        assert_eq!(meta["stats"]["overflow"], 0);
        assert!(meta["page_count"].as_u64().unwrap() >= 2);
        assert_eq!(svg_str.matches(">병합열</text>").count(), 1);
        assert_eq!(svg_str.matches(">행17</text>").count(), 1);
        Ok(())
    }

    #[test]
    fn m2_2_two_level_nesting_interleaved_text_and_depth3_fallback() -> Result<()> {
        let d_text = "앞글\n손자A\n손자B\n깊이3\n뒷글\n";
        let off = |needle: &str| {
            d_text[..d_text.find(needle).unwrap()]
                .encode_utf16()
                .count()
        };
        let end_of = |needle: &str| {
            let p = d_text.find(needle).unwrap() + needle.len();
            d_text[..p].encode_utf16().count()
        };
        let d_end = d_text.encode_utf16().count();
        let mut d_info = empty();
        d_info.tables.push(Table {
            offset: 0,
            end: d_end,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: d_end,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let t1_start = off("손자A");
        let t1_end = end_of("깊이3\n");
        d_info.tables.push(Table {
            offset: t1_start,
            end: t1_end,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: t1_start,
                end: t1_end,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let t2_mid = off("손자B");
        d_info.tables.push(Table {
            offset: t1_start,
            end: t1_end,
            rows: Some(1),
            cols: Some(2),
            cells: vec![
                Cell {
                    offset: t1_start,
                    end: t2_mid,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: t2_mid,
                    end: t1_end,
                    row: Some(0),
                    col: Some(1),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        let t3_start = off("깊이3");
        d_info.tables.push(Table {
            offset: t3_start,
            end: t1_end,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: t3_start,
                end: t1_end,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let (d_svg, d_meta) = render(d_text, d_info, &json!({}), &[], true, Layout::default())?;
        let d_svg_str = String::from_utf8(d_svg)?;
        assert_eq!(d_meta["stats"]["tables"].as_u64(), Some(3));
        for token in ["앞글", "손자A", "손자B", "깊이3", "뒷글"] {
            assert_eq!(
                d_svg_str.matches(&format!(">{token}</text>")).count(),
                1,
                "token {token} lost or duplicated"
            );
        }
        Ok(())
    }

    #[test]
    fn m2_3_picture_group_container_reserves_height_once_side_by_side() -> Result<()> {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let png = resvg::tiny_skia::Pixmap::new(4, 4).unwrap().encode_png()?;
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let entries: [(&str, &[u8]); 6] = [
            ("mimetype", b"application/hwp+zip"),
            (
                "Contents/content.hpf",
                br#"<package><manifest><item id="sec" href="Contents/section0.xml"/><item id="i1" href="BinData/a.png"/><item id="i2" href="BinData/b.png"/></manifest><spine><itemref idref="sec"/></spine></package>"#,
            ),
            (
                "Contents/header.xml",
                br#"<head><charPr id="1" height="1200"/></head>"#,
            ),
            (
                "Contents/section0.xml",
                br#"<sec xmlns="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph">
                <p:p><p:run charPrIDRef="1">
                  <p:container textWrap="TOP_AND_BOTTOM">
                    <p:offset x="0" y="0"/><p:orgSz width="48000" height="24000"/>
                    <p:renderingInfo><transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><scaMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></p:renderingInfo>
                    <p:pic><p:offset x="0" y="0"/><p:orgSz width="30000" height="24000"/><p:curSz width="0" height="0"/>
                      <p:renderingInfo><transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><scaMatrix e1="0.8" e2="0" e3="0" e4="0" e5="1" e6="0"/></p:renderingInfo>
                      <p:img binaryItemIDRef="i1"/>
                    </p:pic>
                    <p:pic><p:offset x="22000" y="0"/><p:orgSz width="30000" height="24000"/><p:curSz width="0" height="0"/>
                      <p:renderingInfo><transMatrix e1="1" e2="0" e3="22000" e4="0" e5="1" e6="0"/><scaMatrix e1="0.8" e2="0" e3="2000" e4="0" e5="1" e6="0"/></p:renderingInfo>
                      <p:img binaryItemIDRef="i2"/>
                    </p:pic>
                    <p:sz width="48000" height="24000"/>
                    <p:pos treatAsChar="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>
                  </p:container>
                </p:run></p:p></sec>"#,
            ),
            ("BinData/a.png", &png),
            ("BinData/b.png", &png),
        ];
        for (name, bytes) in entries {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(bytes)?;
        }
        let (svg, meta) = preview(zip.finish()?, &json!({"output_svg_path":"grp.svg"}))?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert_eq!(meta["page_count"].as_u64(), Some(1));
        assert_eq!(meta["stats"]["embedded_pictures"].as_u64(), Some(2));
        let imgs: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("image"))
            .collect();
        assert_eq!(imgs.len(), 2);
        let x0: usize = imgs[0].attribute("x").unwrap().parse()?;
        let x1: usize = imgs[1].attribute("x").unwrap().parse()?;
        assert_eq!(imgs[0].attribute("y"), imgs[1].attribute("y"));
        assert!(
            x1 > x0 + 250,
            "pic[1] should sit right of pic[0]: x0={x0}, x1={x1}"
        );
        Ok(())
    }

    #[test]
    fn m2_3_height_zero_line_and_rect_draw_text_without_duplication() -> Result<()> {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let entries: [(&str, &[u8]); 4] = [
            ("mimetype", b"application/hwp+zip"),
            (
                "Contents/content.hpf",
                br#"<package><manifest><item id="sec" href="Contents/section0.xml"/></manifest><spine><itemref idref="sec"/></spine></package>"#,
            ),
            (
                "Contents/header.xml",
                br#"<head><charPr id="1" height="1200"/></head>"#,
            ),
            (
                "Contents/section0.xml",
                r##"<sec xmlns="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph">
                <p:p><p:run charPrIDRef="1">
                  <p:line textWrap="SQUARE">
                    <p:lineShape color="#000000" width="150" style="SOLID"/>
                    <p:startPt x="0" y="0"/><p:endPt x="30000" y="0"/>
                    <p:sz width="30000" height="0"/>
                    <p:pos treatAsChar="0" vertRelTo="PAPER" horzRelTo="PAPER" vertAlign="TOP" horzAlign="LEFT" vertOffset="30000" horzOffset="4500"/>
                  </p:line>
                  <p:rect textWrap="SQUARE">
                    <p:lineShape color="#112233" width="75" style="SOLID"/>
                    <p:fillBrush><winBrush faceColor="#eeeeee"/></p:fillBrush>
                    <p:drawText><p:subList vertAlign="CENTER"><p:p><p:run charPrIDRef="1"><p:t>도형본문</p:t></p:run></p:p></p:subList><p:textMargin left="0" right="0" top="0" bottom="0"/></p:drawText>
                    <p:sz width="30000" height="3000"/>
                    <p:pos treatAsChar="0" vertRelTo="PAPER" horzRelTo="PAPER" vertAlign="TOP" horzAlign="LEFT" vertOffset="33000" horzOffset="4500"/>
                  </p:rect>
                </p:run></p:p></sec>"##.as_bytes(),
            ),
        ];
        for (name, bytes) in entries {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(bytes)?;
        }
        let (svg, meta) = preview(zip.finish()?, &json!({"output_svg_path":"lr.svg"}))?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert_eq!(meta["page_count"].as_u64(), Some(1));
        assert!(doc.descendants().any(|n| n.has_tag_name("line")
            && n.attribute("y1") == Some("400")
            && n.attribute("y2") == Some("400")));
        assert_eq!(svg_str.matches(">도형본문</text>").count(), 1);
        let dt_y: usize = doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("도형본문"))
            .unwrap()
            .attribute("y")
            .unwrap()
            .parse()?;
        assert!(
            (440..=480).contains(&dt_y),
            "drawText y out of rect box: {dt_y}"
        );
        Ok(())
    }

    #[test]
    fn m2_3_flowbox_rect_with_table_and_inline_checkbox_container() -> Result<()> {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let entries: [(&str, &[u8]); 4] = [
            ("mimetype", b"application/hwp+zip"),
            (
                "Contents/content.hpf",
                br#"<package><manifest><item id="sec" href="Contents/section0.xml"/></manifest><spine><itemref idref="sec"/></spine></package>"#,
            ),
            (
                "Contents/header.xml",
                br#"<head><charPr id="1" height="1200"/></head>"#,
            ),
            (
                "Contents/section0.xml",
                r##"<sec xmlns="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph">
                <p:p><p:run charPrIDRef="1">
                  <p:container textWrap="SQUARE">
                    <p:sz width="1500" height="1500"/>
                    <p:pos treatAsChar="1" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>
                    <p:rect><p:orgSz width="1200" height="1200"/><p:offset x="150" y="150"/><p:lineShape color="#000000" width="75" style="SOLID"/><p:fillBrush><winBrush faceColor="#282828"/></p:fillBrush></p:rect>
                    <p:rect><p:orgSz width="1200" height="1200"/><p:offset x="0" y="0"/><p:lineShape color="#000000" width="75" style="SOLID"/><p:fillBrush><winBrush faceColor="#ffffff"/></p:fillBrush></p:rect>
                  </p:container>
                  <p:t>체크항목</p:t>
                  <p:rect textWrap="SQUARE">
                    <p:lineShape style="NONE" width="0"/>
                    <p:drawText><p:subList><p:p><p:run charPrIDRef="1"><p:t>상자내본문</p:t></p:run></p:p><p:p><p:run charPrIDRef="1"><p:tbl colCnt="1" rowCnt="1"><p:tr><p:tc><p:cellAddr colAddr="0" rowAddr="0"/><p:cellSpan colSpan="1" rowSpan="1"/><p:subList><p:p><p:run charPrIDRef="1"><p:t>상자내표</p:t></p:run></p:p></p:subList></p:tc></p:tr></p:tbl></p:run></p:p></p:subList></p:drawText>
                    <p:sz width="30000" height="12000"/>
                    <p:pos treatAsChar="0" vertRelTo="PAPER" horzRelTo="PAPER" vertAlign="TOP" horzAlign="LEFT" vertOffset="26250" horzOffset="4500"/>
                  </p:rect>
                </p:run></p:p></sec>"##.as_bytes(),
            ),
        ];
        for (name, bytes) in entries {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(bytes)?;
        }
        let (svg, _) = preview(zip.finish()?, &json!({"output_svg_path":"fb.svg"}))?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert!(svg_str.contains(r##"fill="#282828""##));
        assert_eq!(svg_str.matches(">체크항목</text>").count(), 1);
        assert_eq!(svg_str.matches(">상자내본문</text>").count(), 1);
        assert_eq!(svg_str.matches(">상자내표</text>").count(), 1);
        // FlowBox anchored at vertOffset 26250 HU = 350px pushes inner text down to y >= 350.
        let fb_y: usize = doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("상자내본문"))
            .unwrap()
            .attribute("y")
            .unwrap()
            .parse()?;
        assert!(fb_y >= 350, "FlowBox did not anchor y: {fb_y}");
        Ok(())
    }

    #[test]
    fn m2_4_right_tab_dash_leader_and_left_tab_stop() -> Result<()> {
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let entries: [(&str, &[u8]); 4] = [
            ("mimetype", b"application/hwp+zip"),
            (
                "Contents/content.hpf",
                br#"<package><manifest><item id="sec" href="Contents/section0.xml"/></manifest><spine><itemref idref="sec"/></spine></package>"#,
            ),
            (
                "Contents/header.xml",
                br#"<head>
                  <tabPr id="2" autoTabLeft="0" autoTabRight="0">
                    <switch>
                      <case required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar">
                        <tabItem pos="45000" type="RIGHT" leader="DASH" unit="HWPUNIT"/>
                      </case>
                      <default>
                        <tabItem pos="90000" type="RIGHT" leader="DASH"/>
                      </default>
                    </switch>
                  </tabPr>
                  <tabPr id="3" autoTabLeft="0" autoTabRight="0">
                    <tabItem pos="30000" type="LEFT" leader="NONE"/>
                  </tabPr>
                  <paraPr id="10" tabPrIDRef="2"><align horizontal="LEFT"/></paraPr>
                  <paraPr id="11" tabPrIDRef="3"><align horizontal="LEFT"/></paraPr>
                  <charPr id="1" height="1200"/>
                </head>"#,
            ),
            (
                "Contents/section0.xml",
                r#"<sec xmlns="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph">
                  <p:p paraPrIDRef="10"><p:run charPrIDRef="1"><p:t>1. 개요<p:tab width="30000" leader="3" type="2"/>12</p:t></p:run></p:p>
                  <p:p paraPrIDRef="10"><p:run charPrIDRef="1"><p:t>2. 세부 추진계획<p:tab width="25000" leader="3" type="2"/>345</p:t></p:run></p:p>
                  <p:p paraPrIDRef="11"><p:run charPrIDRef="1"><p:t>항목<p:tab width="10000" leader="0" type="0"/>값</p:t></p:run></p:p>
                </sec>"#.as_bytes(),
            ),
        ];
        for (name, bytes) in entries {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(bytes)?;
        }
        let (svg, meta) = preview(zip.finish()?, &json!({"output_svg_path":"tabs.svg"}))?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert_eq!(meta["page_count"].as_u64(), Some(1));
        let leaders = doc
            .descendants()
            .filter(|n| n.has_tag_name("line") && n.attribute("stroke-dasharray") == Some("4 3"))
            .count();
        assert_eq!(leaders, 2);
        let right_edge = |txt: &str| -> usize {
            let n = doc
                .descendants()
                .find(|n| n.has_tag_name("text") && n.text() == Some(txt))
                .unwrap();
            n.attribute("x").unwrap().parse::<usize>().unwrap()
                + n.attribute("textLength").unwrap().parse::<usize>().unwrap()
        };
        let r1 = right_edge("12");
        let r2 = right_edge("345");
        assert!(
            r1.abs_diff(r2) <= 2,
            "RIGHT tab page numbers misaligned: r1={r1}, r2={r2}"
        );
        let lx: usize = doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("값"))
            .unwrap()
            .attribute("x")
            .unwrap()
            .parse()?;
        assert!((260..=270).contains(&lx), "LEFT tab x mismatch: {lx}");
        Ok(())
    }

    #[test]
    fn m2_4_tab_free_document_emits_no_leaders() -> Result<()> {
        let (svg, meta) = render(
            "일반 문단 하나\n일반 문단 둘\n",
            empty(),
            &json!({}),
            &[],
            true,
            Layout::default(),
        )?;
        let svg_str = String::from_utf8(svg)?;
        assert_eq!(meta["page_count"].as_u64(), Some(1));
        assert!(!svg_str.contains("stroke-dasharray"));
        Ok(())
    }

    #[test]
    fn m2_4_post_table_whitespace_respects_same_line_room() -> Result<()> {
        // Case A (G09 pattern): narrow LEFT-aligned inline table has ample right room -> trailing space skipped.
        let txt = "표\n \n다음\n";
        let mut info = empty();
        info.tables.push(Table {
            offset: 0,
            end: 2,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: 2,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let mut narrow = Layout::default();
        narrow.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![15_000],
            table_width_hu: 15_000,
            treat_as_char: true,
            para_align: Align::Left,
            cells: vec![visual_layout::CellMeta {
                height_hu: 2_400,
                ..Default::default()
            }],
            ..Default::default()
        });
        let (svg_a, _) = render(txt, info, &json!({}), &[], true, narrow)?;
        let doc_a = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg_a)?)?;
        let y_a: usize = doc_a
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("다음"))
            .unwrap()
            .attribute("y")
            .unwrap()
            .parse()?;

        // Case B (G02 pattern): RIGHT-aligned inline table leaves 0 right room -> trailing space wraps to its own line.
        let mut info_b = empty();
        info_b.tables.push(Table {
            offset: 0,
            end: 2,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: 2,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let mut right_aligned = Layout::default();
        right_aligned.table_meta.push(visual_layout::TableMeta {
            col_widths_hu: vec![15_000],
            table_width_hu: 15_000,
            treat_as_char: true,
            para_align: Align::Right,
            cells: vec![visual_layout::CellMeta {
                height_hu: 2_400,
                ..Default::default()
            }],
            ..Default::default()
        });
        let (svg_b, _) = render(txt, info_b, &json!({}), &[], true, right_aligned)?;
        let doc_b = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg_b)?)?;
        let y_b: usize = doc_b
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("다음"))
            .unwrap()
            .attribute("y")
            .unwrap()
            .parse()?;
        assert!(
            y_b > y_a + 10,
            "RIGHT-aligned table should keep wrapped trailing space line: y_a={y_a}, y_b={y_b}"
        );
        Ok(())
    }

    #[test]
    fn m2_audit_nested_and_grandchild_cell_page_breaks_force_new_page() -> Result<()> {
        // Parent (depth 0) -> Child (depth 1) -> Grandchild (depth 2) with explicit pageBreaks
        // inside both depth-1 and depth-2 cells must split onto distinct pages without dropping text.
        let text = "자식전\n자식후\n손자전\n손자후\n";
        let off = |needle: &str| text[..text.find(needle).unwrap()].encode_utf16().count();
        let end_u16 = text.encode_utf16().count();
        let mut info = empty();
        // T0 (depth 0): 1x1
        info.tables.push(Table {
            offset: 0,
            end: end_u16,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: end_u16,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        // T1 (depth 1): 2x1 -> row 0 has "자식전\n[PB]자식후\n", row 1 holds T2
        let r1_off = off("손자전");
        info.tables.push(Table {
            offset: 0,
            end: end_u16,
            rows: Some(2),
            cols: Some(1),
            cells: vec![
                Cell {
                    offset: 0,
                    end: r1_off,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: r1_off,
                    end: end_u16,
                    row: Some(1),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        // T2 (depth 2): 1x1 -> "손자전\n[PB]손자후\n"
        info.tables.push(Table {
            offset: r1_off,
            end: end_u16,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: r1_off,
                end: end_u16,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let mut layout = Layout::default();
        layout.cell_page_breaks.push(off("자식후"));
        layout.cell_page_breaks.push(off("손자후"));
        let (svg, meta) = render(text, info, &json!({}), &[], true, layout)?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert!(
            meta["page_count"].as_u64().unwrap() >= 3,
            "nested child + grandchild page breaks must produce >=3 pages, got {}",
            meta["page_count"]
        );
        let page_of = |tok: &str| -> usize {
            let y: usize = doc
                .descendants()
                .find(|n| n.has_tag_name("text") && n.text() == Some(tok))
                .unwrap_or_else(|| panic!("missing {tok}"))
                .attribute("y")
                .unwrap()
                .parse()
                .unwrap();
            y / (HEIGHT + GAP)
        };
        assert!(page_of("자식후") > page_of("자식전"));
        assert!(page_of("손자후") > page_of("손자전"));
        for tok in ["자식전", "자식후", "손자전", "손자후"] {
            assert_eq!(svg_str.matches(&format!(">{tok}</text>")).count(), 1);
        }
        Ok(())
    }

    #[test]
    fn m2_audit_nested_vertical_merge_long_text_splits_within_page_bounds() -> Result<()> {
        // Vertically merged col 0 in a child table has 12 lines of text spanning 6 rows;
        // every line must stay strictly inside its page's bottom margin without leaking off-page.
        let mut text = String::new();
        let m_off = text.encode_utf16().count();
        for l in 0..12 {
            writeln!(text, "병합줄{l}")?;
        }
        let m_end = text.encode_utf16().count();
        let mut c_cells = vec![Cell {
            offset: m_off,
            end: m_end,
            row: Some(0),
            col: Some(0),
            row_span: Some(6),
            col_span: Some(1),
        }];
        for r in 0..6 {
            let co = text.encode_utf16().count();
            writeln!(text, "우측{r}")?;
            c_cells.push(Cell {
                offset: co,
                end: text.encode_utf16().count(),
                row: Some(r),
                col: Some(1),
                row_span: Some(1),
                col_span: Some(1),
            });
        }
        let end_u16 = text.encode_utf16().count();
        let mut info = empty();
        info.tables.push(Table {
            offset: 0,
            end: end_u16,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: end_u16,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        info.tables.push(Table {
            offset: 0,
            end: end_u16,
            rows: Some(6),
            cols: Some(2),
            cells: c_cells,
        });
        let mut layout = Layout::default();
        let page_h = 2 * MARGIN + 160;
        layout.sheet.height = page_h;
        let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert!(meta["page_count"].as_u64().unwrap() >= 2);
        let max_allowed_y = page_h - MARGIN;
        for l in 0..12 {
            let tok = format!("병합줄{l}");
            assert_eq!(svg_str.matches(&format!(">{tok}</text>")).count(), 1);
            let y: usize = doc
                .descendants()
                .find(|n| n.has_tag_name("text") && n.text() == Some(tok.as_str()))
                .unwrap()
                .attribute("y")
                .unwrap()
                .parse()?;
            let local_y = y % (page_h + GAP);
            assert!(
                local_y <= max_allowed_y,
                "{tok} leaked past page bottom: local_y={local_y} > {max_allowed_y}"
            );
        }
        Ok(())
    }

    #[test]
    fn m2_audit_plan_budget_prechecks_incrementally_and_tab_inherits_tabpr_kind() -> Result<()> {
        // Major 3: incremental PlanBudget rejects before crossing MAX_PLAN_BYTES or MAX_PLAN_BLOCKS.
        let mut b = PlanBudget::new();
        b.charge(MAX_PLAN_BLOCKS, 0)?;
        assert!(b.charge(1, 0).is_err());
        let mut b2 = PlanBudget::new();
        b2.charge(0, MAX_PLAN_BYTES)?;
        assert!(b2.charge(0, 1).is_err());

        // Minor 1: <hp:tab> omitting `type` inherits RIGHT alignment from paragraph's tabPr.
        use std::io::Write;
        use zip::{write::SimpleFileOptions, ZipWriter};
        let mut zip = ZipWriter::new(tempfile::tempfile()?);
        let entries: [(&str, &[u8]); 4] = [
            ("mimetype", b"application/hwp+zip"),
            (
                "Contents/content.hpf",
                br#"<package><manifest><item id="sec" href="Contents/section0.xml"/></manifest><spine><itemref idref="sec"/></spine></package>"#,
            ),
            (
                "Contents/header.xml",
                br#"<head>
                  <tabPr id="2"><tabItem pos="90000" type="RIGHT" leader="DASH"/></tabPr>
                  <paraPr id="10" tabPrIDRef="2"><align horizontal="LEFT"/></paraPr>
                  <charPr id="1" height="1200"/>
                </head>"#,
            ),
            (
                "Contents/section0.xml",
                r#"<sec xmlns="http://www.hancom.co.kr/hwpml/2011/section" xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph">
                  <p:p paraPrIDRef="10"><p:run charPrIDRef="1"><p:t>제목<p:tab width="20000" leader="3"/>99</p:t></p:run></p:p>
                </sec>"#
                    .as_bytes(),
            ),
        ];
        for (name, bytes) in entries {
            zip.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
            )?;
            zip.write_all(bytes)?;
        }
        let (svg, _) = preview(zip.finish()?, &json!({"output_svg_path":"tab_inherit.svg"}))?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        let n99 = doc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("99"))
            .unwrap();
        let right_edge: usize = n99.attribute("x").unwrap().parse::<usize>()?
            + n99.attribute("textLength").unwrap().parse::<usize>()?;
        // Stop is 90000/2 = 45000 HU (600px) from left margin (65px) => right edge ~665px.
        assert!(
            (660..=668).contains(&right_edge),
            "omitted tab type failed to inherit RIGHT tabPr stop: right_edge={right_edge}"
        );
        Ok(())
    }

    #[test]
    fn m2_audit_header_row_with_nested_page_break_and_real_plan_budget() -> Result<()> {
        // Major 1 residual: repeating header row 0 containing a child table with a forced PageBreak
        // must NOT bypass the split loop via draw_table_rows.
        let text = "머리전\n머리후\n본문행\n";
        let off = |needle: &str| text[..text.find(needle).unwrap()].encode_utf16().count();
        let end_u16 = text.encode_utf16().count();
        let r1_off = off("본문행");
        let mut info = empty();
        // T0 (depth 0): 2x1 table with header_rows = 1; row 0 holds child table T1.
        info.tables.push(Table {
            offset: 0,
            end: end_u16,
            rows: Some(2),
            cols: Some(1),
            cells: vec![
                Cell {
                    offset: 0,
                    end: r1_off,
                    row: Some(0),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
                Cell {
                    offset: r1_off,
                    end: end_u16,
                    row: Some(1),
                    col: Some(0),
                    row_span: Some(1),
                    col_span: Some(1),
                },
            ],
        });
        // T1 (depth 1 inside header row 0): 1x1 cell with "머리전\n[PB]머리후\n".
        info.tables.push(Table {
            offset: 0,
            end: r1_off,
            rows: Some(1),
            cols: Some(1),
            cells: vec![Cell {
                offset: 0,
                end: r1_off,
                row: Some(0),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            }],
        });
        let mut layout = Layout::default();
        layout.header_rows.push(1);
        layout.cell_page_breaks.push(off("머리후"));
        let (svg, meta) = render(text, info, &json!({}), &[], true, layout)?;
        let svg_str = String::from_utf8(svg)?;
        let doc = resvg::usvg::roxmltree::Document::parse(&svg_str)?;
        assert!(
            meta["page_count"].as_u64().unwrap() >= 2,
            "header row containing nested pageBreak must split onto >=2 pages"
        );
        let page_of = |tok: &str| -> usize {
            let y: usize = doc
                .descendants()
                .find(|n| n.has_tag_name("text") && n.text() == Some(tok))
                .unwrap_or_else(|| panic!("missing {tok}"))
                .attribute("y")
                .unwrap()
                .parse()
                .unwrap();
            y / (HEIGHT + GAP)
        };
        assert!(page_of("머리후") > page_of("머리전"));
        for tok in ["머리전", "머리후", "본문행"] {
            assert_eq!(svg_str.matches(&format!(">{tok}</text>")).count(), 1);
        }

        // Major 3 residual: plan_table enforces actual Vec-capacity byte budget before allocating.
        let mut p_text = String::new();
        let mut p_cells = Vec::new();
        for r in 0..8usize {
            let co = p_text.encode_utf16().count();
            for l in 0..5 {
                writeln!(p_text, "행{r}줄{l}")?;
            }
            p_cells.push(Cell {
                offset: co,
                end: p_text.encode_utf16().count(),
                row: Some(r),
                col: Some(0),
                row_span: Some(1),
                col_span: Some(1),
            });
        }
        let p_end = p_text.encode_utf16().count();
        let mut p_info = empty();
        p_info.tables.push(Table {
            offset: 0,
            end: p_end,
            rows: Some(8),
            cols: Some(1),
            cells: p_cells,
        });
        let p_layout = Layout::default();
        let (glyphs, offsets) = project(&p_text, &p_info, &[], &p_layout, &[])?;
        let hierarchy = build_table_hierarchy(&p_info.tables, &offsets);
        let ctx = TableCtx {
            info: &p_info,
            glyphs: &glyphs,
            offsets: &offsets,
            hierarchy: &hierarchy,
            pb_glyphs: &[],
        };
        let pages = Pages {
            layout: p_layout,
            reflow: true,
            ..Default::default()
        };
        // Tight budget rejects before edges_hu or full line Vec allocation can succeed.
        let mut tiny = PlanBudget::with_limits(MAX_PLAN_BLOCKS, 512);
        assert!(pages
            .plan_table(0, BODY * HU_PER_PX, &ctx, &mut tiny)
            .is_err());
        assert!(tiny.bytes <= 512);
        // Generous budget succeeds and accounts for actual allocated Vec capacities (including ys_hu).
        let mut ok_budget = PlanBudget::new();
        let plan = pages
            .plan_table(0, BODY * HU_PER_PX, &ctx, &mut ok_budget)?
            .expect("table should plan within default budget");
        assert_eq!(plan.rows, 8);
        assert_eq!(plan.ys_hu.capacity(), 9);
        let actual_cap_bytes = std::mem::size_of::<TablePlan>()
            + (2 + 8 + plan.ys_hu.capacity()) * std::mem::size_of::<usize>()
            + plan.cut.capacity() * std::mem::size_of::<bool>()
            + plan.cells.capacity() * std::mem::size_of::<CellPlan>()
            + plan
                .cells
                .iter()
                .map(|cp| {
                    cp.blocks.capacity() * std::mem::size_of::<CellBlock>()
                        + cp.blocks
                            .iter()
                            .map(|b| match b {
                                CellBlock::Text(lines) => {
                                    lines.capacity() * std::mem::size_of::<CellLine>()
                                }
                                _ => 0,
                            })
                            .sum::<usize>()
                })
                .sum::<usize>();
        assert!(
            ok_budget.bytes >= actual_cap_bytes,
            "charged budget {} < actual Vec capacity bytes {}",
            ok_budget.bytes,
            actual_cap_bytes
        );
        Ok(())
    }

    #[test]
    fn p4_glyph_paths_mode_emits_rustybuzz_paths_and_default_keeps_text() -> Result<()> {
        let db = super::super::system_fonts();
        let mut fc = FontCache::new();
        let has_latin = fc
            .resolve(&db, &[], 0, false, false)
            .is_some_and(|id| super::super::visual_font::font_covers_char(&db, id, 'A'));
        let has_hangul = fc
            .fallback_ids(&db, false, false)
            .into_iter()
            .any(|(_, id)| super::super::visual_font::font_covers_char(&db, id, '가'));

        let text = "AV To 가나다 123\n";
        let (svg_text, _) = render(text, empty(), &json!({}), &[], true, Layout::default())?;
        let s_text = String::from_utf8(svg_text)?;
        assert!(s_text.contains("<text "));
        assert!(!s_text.contains("<path "));

        // ASCII glyphs outline cleanly whenever any system sans font is present.
        if has_latin {
            let (ascii_path, _) = render(
                "AV To 123\n",
                empty(),
                &json!({"glyph_paths": true}),
                &[],
                true,
                Layout::default(),
            )?;
            let s_ascii = String::from_utf8(ascii_path)?;
            assert!(
                s_ascii.contains("<path d=\"M"),
                "glyph_paths=true should emit rustybuzz-shaped SVG paths for ASCII"
            );
            assert!(
                !s_ascii.contains("<text "),
                "glyph_paths=true should outline ASCII runs when system sans font is present"
            );
        }

        let (svg_path, _) = render(
            text,
            empty(),
            &json!({"glyph_paths": true}),
            &[],
            true,
            Layout::default(),
        )?;
        let s_path = String::from_utf8(svg_path)?;
        if has_hangul {
            assert!(
                s_path.contains("<path d=\"M"),
                "glyph_paths=true should emit rustybuzz-shaped SVG paths"
            );
            assert!(
                !s_path.contains("<text "),
                "glyph_paths=true should outline text runs when Hangul font is present"
            );
        } else {
            // Headless Linux without Korean fonts: never emit `.notdef` tofu boxes for Hangul;
            // fall back cleanly to searchable `<text>` preserving the Korean characters.
            assert!(
                s_path.contains("가나다"),
                "without Hangul fonts, glyph_paths=true must fall back to <text> preserving Hangul"
            );
        }
        Ok(())
    }

    #[test]
    fn p4_condense_compresses_spaces_only_and_zero_condense_unchanged() -> Result<()> {
        // Construct a single-line paragraph that narrowly overflows without condense
        // (by ~10% of its total space width), so condense=25 fits on 1 line with 0 overflow
        // while condense=0 wraps onto 2 lines.
        let text = "가 나 다 라 마 바 사 아 자 차 카 타\n";
        let style = Style {
            units: 1500,
            line: 150,
            ..Default::default()
        };

        let make_layout = |condense: u8, body_hu: usize| {
            let mut l = Layout::default();
            l.sheet.width_hu = body_hu + 2 * 5000;
            l.sheet.left_hu = 5000;
            l.sheet.right_hu = 5000;
            l.sheet.width = hu_to_px(l.sheet.width_hu);
            l.sheet.left = hu_to_px(l.sheet.left_hu);
            l.sheet.right = hu_to_px(l.sheet.right_hu);
            l.fonts.push((0, style));
            l.paras.push((
                0,
                ParaStyle {
                    condense,
                    word_break_non_latin: true,
                    ..Default::default()
                },
            ));
            l
        };

        let (_, meta0) = render(text, empty(), &json!({}), &[], true, make_layout(0, 25000))?;
        let (svg25, meta25) = render(text, empty(), &json!({}), &[], true, make_layout(25, 25000))?;
        assert_eq!(meta0["stats"]["lines"], 2);
        assert_eq!(meta25["stats"]["lines"], 1);
        assert_eq!(meta25["stats"]["overflow"], 0);

        // M2: verify actual SVG output keeps every word glyph at its un-compressed width (20px)
        // and shrinks ONLY inter-word gaps (< natural 10px space).
        let doc25 = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg25)?)?;
        let word_nodes: Vec<(usize, usize)> = doc25
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .map(|n| {
                (
                    n.attribute("x").unwrap().parse::<usize>().unwrap(),
                    n.attribute("textLength").unwrap().parse::<usize>().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            word_nodes.len(),
            12,
            "condensed line must split runs at spaces so glyphs are never squashed"
        );
        for &(_, w) in &word_nodes {
            assert_eq!(
                w, 20,
                "word glyph width must remain un-compressed (1500 HU = 20px)"
            );
        }
        let gaps: Vec<usize> = word_nodes
            .windows(2)
            .map(|w| w[1].0.saturating_sub(w[0].0 + w[0].1))
            .collect();
        assert!(
            gaps.iter().all(|&gap| (7..10).contains(&gap)),
            "inter-word gaps must shrink below 10px natural space: {gaps:?}"
        );
        // Same check in glyph_paths mode: emits 12 individual word paths when a Hangul font is
        // installed, or gracefully falls back to 12 `<text>` runs on headless Linux without Hangul fonts.
        let (svg_paths, _) = render(
            text,
            empty(),
            &json!({"glyph_paths": true}),
            &[],
            true,
            make_layout(25, 25000),
        )?;
        let pdoc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg_paths)?)?;
        let db = super::super::system_fonts();
        let mut fc = FontCache::new();
        let has_hangul = fc
            .fallback_ids(&db, false, false)
            .into_iter()
            .any(|(_, id)| super::super::visual_font::font_covers_char(&db, id, '가'));
        if has_hangul {
            assert_eq!(
                pdoc.descendants()
                    .filter(|n| n.has_tag_name("path"))
                    .count(),
                12
            );
        } else {
            assert_eq!(
                pdoc.descendants()
                    .filter(|n| n.has_tag_name("text"))
                    .count(),
                12
            );
        }

        // R3: tiny font where spaces are already at the 1px (75 HU) floor — take_line() must
        // respect the same 1px floor as draw() and wrap instead of squashing word glyphs via fit().
        let tiny_style = Style {
            units: 150, // 2px glyph, default half-em space = 75 HU = 1px (0 shrinkable capacity)
            line: 150,
            ..Default::default()
        };
        let mut tiny_layout = make_layout(25, 2300); // 12 words * 150 + 11 spaces * 75 = 2625 > 2300
        tiny_layout.fonts = vec![(0, tiny_style)];
        // With 10 words + 9 spaces = 2175 <= 2300; adding word 11 (2400) exceeds 2300 by 100
        // (< 25% of 9*75 = 168), which naive shrink would falsely admit and squash via fit().
        let (tiny_svg, tiny_meta) = render(text, empty(), &json!({}), &[], true, tiny_layout)?;
        assert_eq!(
            tiny_meta["stats"]["overflow"], 0,
            "1px-floor spaces must trigger wrap instead of horizontal overflow"
        );
        assert!(
            tiny_meta["stats"]["lines"].as_u64().unwrap() >= 2,
            "tiny font at 1px space floor must wrap rather than compress glyphs"
        );
        let tdoc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&tiny_svg)?)?;
        for n in tdoc.descendants().filter(|n| n.has_tag_name("text")) {
            let txt = n.text().unwrap_or("");
            let chars = txt.chars().count();
            let tl: usize = n.attribute("textLength").unwrap().parse()?;
            assert!(
                tl >= chars,
                "words on wrapped tiny line must not be compressed below natural width"
            );
        }
        Ok(())
    }

    #[test]
    fn p4_combining_marks_stay_clustered_through_measure_and_wrap() -> Result<()> {
        // M1 / R1:
        // 1. Long combining chain (12 marks after 256th base char) with forced fallback font
        //    (different script slots for Latin base vs Hangul-default combining mark) must stay
        //    in a single shaped <text> run with base-only cluster advance.
        let mut text = "a".repeat(255);
        let marks = "\u{0301}".repeat(12);
        let cluster = format!("e{marks}");
        text.push_str(&cluster);
        text.push_str("z\n");
        let style = Style {
            units: 1200,
            line: 150,
            faces: [1; SCRIPT_COUNT],
            ..Default::default()
        };
        let mut layout = Layout::default();
        layout.faces.push("DefinitelyMissingFallbackFontXYZ".into());
        layout.fonts.push((0, style));
        let (svg, _) = render(&text, empty(), &json!({}), &[], true, layout)?;
        let doc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg)?)?;
        let has_long_cluster = doc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .any(|n| n.text().is_some_and(|t| t.contains(&cluster)));
        assert!(
            has_long_cluster,
            "12 combining marks after char 256 under fallback must stay in one <text> run"
        );

        // Verify cluster width matches plain single base glyph width (combining marks add 0 width).
        let mut l_plain = Layout::default();
        l_plain
            .faces
            .push("DefinitelyMissingFallbackFontXYZ".into());
        l_plain.fonts.push((0, style));
        let mut l_marked = Layout::default();
        l_marked
            .faces
            .push("DefinitelyMissingFallbackFontXYZ".into());
        l_marked.fonts.push((0, style));
        let (s_plain, _) = render("e\n", empty(), &json!({}), &[], true, l_plain)?;
        let (s_marked, _) = render(
            &format!("{cluster}\n"),
            empty(),
            &json!({}),
            &[],
            true,
            l_marked,
        )?;
        let w_of = |raw: &[u8]| -> usize {
            let d =
                resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(raw).unwrap()).unwrap();
            d.descendants()
                .find(|n| n.has_tag_name("text"))
                .unwrap()
                .attribute("textLength")
                .unwrap()
                .parse()
                .unwrap()
        };
        assert_eq!(
            w_of(&s_marked),
            w_of(&s_plain),
            "combining cluster width must equal single base glyph width"
        );

        // 2. ZWJ sequence (👩 + U+200D + 💻) positioned at tight wrap boundary must never split.
        let zwj = "👩\u{200D}💻";
        let ztext = format!("가나다라{zwj}마\n");
        let mut zlayout = Layout::default();
        zlayout.faces.push("Malgun Gothic".into());
        zlayout.fonts.push((0, style));
        zlayout.sheet.width_hu = 4 * 1200 + 1200 + 2 * 5000; // tight right at 👩
        zlayout.sheet.left_hu = 5000;
        zlayout.sheet.right_hu = 5000;
        zlayout.sheet.width = hu_to_px(zlayout.sheet.width_hu);
        zlayout.sheet.left = hu_to_px(zlayout.sheet.left_hu);
        zlayout.sheet.right = hu_to_px(zlayout.sheet.right_hu);
        let (zsvg, _) = render(&ztext, empty(), &json!({}), &[], true, zlayout)?;
        let zdoc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&zsvg)?)?;
        let zruns: Vec<&str> = zdoc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .filter_map(|n| n.text())
            .collect();
        let has_zwj = zruns.iter().any(|t| t.contains(zwj));
        assert!(
            has_zwj,
            "ZWJ cluster must remain intact inside a single <text> run across wrap boundary: {zruns:?}"
        );
        Ok(())
    }

    #[test]
    fn p4_supscript_rel_sz_and_soft_page_break_prev_hu() -> Result<()> {
        // 1. Superscript & subscript shrink font size (~58%) and shift baseline up/down.
        let text = "본문*_\n";
        let base = Style {
            units: 1500,
            line: 150,
            ..Default::default()
        };
        let mut sup = base;
        sup.supscript = true;
        let mut sub = base;
        sub.subscript = true;
        let mut layout = Layout::default();
        layout.fonts.push((0, base));
        layout.fonts.push((2, sup));
        layout.fonts.push((3, sub));
        let (svg, _) = render(text, empty(), &json!({}), &[], true, layout)?;
        let doc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg)?)?;
        let find_t = |tok: &str| {
            doc.descendants()
                .find(|n| n.has_tag_name("text") && n.text() == Some(tok))
                .unwrap()
        };
        let base_t = find_t("본문");
        let sup_t = find_t("*");
        let sub_t = find_t("_");
        let base_fs: f64 = base_t.attribute("font-size").unwrap().parse()?;
        let sup_fs: f64 = sup_t.attribute("font-size").unwrap().parse()?;
        let sub_fs: f64 = sub_t.attribute("font-size").unwrap().parse()?;
        let base_y: f64 = base_t.attribute("y").unwrap().parse()?;
        let sup_y: f64 = sup_t.attribute("y").unwrap().parse()?;
        let sub_y: f64 = sub_t.attribute("y").unwrap().parse()?;
        assert!(sup_fs < base_fs * 0.7, "supscript font-size must shrink");
        assert!(sub_fs < base_fs * 0.7, "subscript font-size must shrink");
        assert!(sup_y < base_y, "supscript baseline must shift upward");
        assert!(sub_y > base_y, "subscript baseline must shift downward");

        // 2. M4: per-language relSz (Hangul 100% vs Latin 220% in the SAME Style & face)
        // must split into separate runs with distinct font-size and expand line height.
        let mut rel_style = base;
        rel_style.faces = [1; SCRIPT_COUNT];
        rel_style.rel_sz = [100, 220, 100, 100, 100, 100, 100];
        let mut rel_layout = Layout::default();
        rel_layout.faces.push("Malgun Gothic".into());
        rel_layout.fonts.push((0, rel_style));
        let (rsvg, _) = render("한A\n다음줄\n", empty(), &json!({}), &[], true, rel_layout)?;
        let rdoc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&rsvg)?)?;
        let han_t = rdoc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("한"))
            .expect("Hangul and enlarged Latin must emit separate runs");
        let lat_t = rdoc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("A"))
            .expect("Latin run with relSz=220 must be separated");
        let next_t = rdoc
            .descendants()
            .find(|n| n.has_tag_name("text") && n.text() == Some("다음줄"))
            .unwrap();
        let han_fs: f64 = han_t.attribute("font-size").unwrap().parse()?;
        let lat_fs: f64 = lat_t.attribute("font-size").unwrap().parse()?;
        let lat_y: f64 = lat_t.attribute("y").unwrap().parse()?;
        let next_y: f64 = next_t.attribute("y").unwrap().parse()?;
        assert!(
            lat_fs > han_fs * 2.0,
            "Latin relSz=220 must exceed 2x Hangul font-size ({lat_fs} vs {han_fs})"
        );
        assert!(
            next_y - lat_y >= 20.0,
            "expanded line height must prevent overlap with next line (dy={})",
            next_y - lat_y
        );

        // 3. Soft page break preserves paragraph prev_hu at top of the new page.
        let mut ptext = String::new();
        let mut playout = Layout::default();
        let mut off = 0usize;
        for i in 0..45 {
            let line = format!("문단{i}\n");
            let len = line.encode_utf16().count();
            ptext.push_str(&line);
            playout.fonts.push((off, base));
            playout.paras.push((
                off,
                ParaStyle {
                    prev_hu: 1200, // 16 px
                    ..Default::default()
                },
            ));
            off += len;
        }
        let (psvg, pmeta) = render(&ptext, empty(), &json!({}), &[], true, playout)?;
        assert!(pmeta["page_count"].as_u64().unwrap() >= 2);
        let pdoc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&psvg)?)?;
        let p2_top = (HEIGHT + GAP) as f64;
        let first_p2_y = pdoc
            .descendants()
            .filter(|n| n.has_tag_name("text"))
            .map(|n| n.attribute("y").unwrap().parse::<f64>().unwrap())
            .filter(|&y| y > p2_top)
            .fold(f64::INFINITY, f64::min);
        let min_without_prev = p2_top + MARGIN as f64 + 16.0;
        assert!(
            first_p2_y >= min_without_prev + 12.0,
            "first paragraph after soft page break must retain prev_hu (got y={first_p2_y}, min={min_without_prev})"
        );

        // 4. R2: relSz=50% combined with supscript must shift baseline using layout_units_hu()
        //    (750 * 33% = 248 HU = 3px), NOT raw style.units (1500 * 33% = 495 HU = 7px),
        //    preventing intrusion into the line above.
        let mut half_sup = base;
        half_sup.rel_sz = [50; SCRIPT_COUNT];
        half_sup.supscript = true;
        let mut half_plain = base;
        half_plain.rel_sz = [50; SCRIPT_COUNT];
        let mut hlayout = Layout::default();
        hlayout.fonts.push((0, base));
        hlayout.fonts.push((3, half_plain));
        hlayout.fonts.push((5, half_sup));
        let (hsvg, _) = render("윗줄\n작은위\n", empty(), &json!({}), &[], true, hlayout)?;
        let hdoc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&hsvg)?)?;
        let get_y = |tok: &str| -> usize {
            hdoc.descendants()
                .find(|n| n.has_tag_name("text") && n.text() == Some(tok))
                .unwrap()
                .attribute("y")
                .unwrap()
                .parse()
                .unwrap()
        };
        let top_y = get_y("윗줄");
        let small_y = get_y("작은");
        let hsup_y = get_y("위");
        let shift_px = small_y.saturating_sub(hsup_y);
        assert!(
            (2..=4).contains(&shift_px),
            "relSz=50% supscript shift must be ~3px (layout_units_hu*33%), got {shift_px}px"
        );
        assert!(
            hsup_y > top_y + 10,
            "relSz=50% supscript must not intrude into previous line (top={top_y}, sup={hsup_y})"
        );

        // 5. R2: subscript-only line at page bottom must use visual_line_height_hu() including
        //    subscript descent so it wraps to page 2 instead of clipping past the bottom margin.
        let mut sbl = Layout::default();
        sbl.sheet.height_hu = 5000 + 5000 + 3600; // body = 3600 HU (48px)
        sbl.sheet.top_hu = 5000;
        sbl.sheet.bottom_hu = 5000;
        sbl.sheet.height = hu_to_px(sbl.sheet.height_hu);
        sbl.sheet.top = hu_to_px(sbl.sheet.top_hu);
        sbl.sheet.bottom = hu_to_px(sbl.sheet.bottom_hu);
        sbl.fonts.push((0, base));
        sbl.fonts.push((2, sub));
        // Line 1 takes 1500*150% = 2250 HU; remaining room = 1350 HU.
        // Subscript-only line 2 has up=1275 + sub_bot=(225+174)=399 => visual height 1674 > 1350
        // (whereas raw units_hu=870 would wrongly stay on page 1 and overflow bottom!).
        let (_, sb_meta) = render("가\n나\n", empty(), &json!({}), &[], true, sbl)?;
        assert_eq!(
            sb_meta["page_count"], 2,
            "subscript-only line exceeding bottom margin must break to page 2"
        );
        Ok(())
    }

    #[test]
    fn p4_square_wrap_vertical_offset_keeps_upper_lines_full_width_without_double_count(
    ) -> Result<()> {
        // M3: verify shared picture_rect_hu matches <image> top/bottom even with para.next_hu > 0.
        let mut info = empty();
        info.pictures = vec![0];
        let mut layout = Layout::default();
        layout.paras.push((
            0,
            ParaStyle {
                next_hu: 900, // 12px paragraph spacing must not shift exclusion vs rendered image
                ..Default::default()
            },
        ));
        layout.images.push(visual_layout::Picture {
            square: true,
            align: Some(Align::Right),
            width: 200,
            height: 100,
            dy: 60,
            dy_hu: 60 * HU_PER_PX as i32,
            data: "image".into(),
            ..Default::default()
        });
        let text = "가나다라마바사아자차카타파하 ".repeat(24);
        let (svg, meta) = render(&text, info, &json!({}), &[], true, layout)?;
        assert_eq!(meta["stats"]["square_wraps"], 1);
        let doc = resvg::usvg::roxmltree::Document::parse(std::str::from_utf8(&svg)?)?;
        let pic = doc.descendants().find(|n| n.has_tag_name("image")).unwrap();
        let px: usize = pic.attribute("x").unwrap().parse()?;
        let py: usize = pic.attribute("y").unwrap().parse()?;
        let ph: usize = pic.attribute("height").unwrap().parse()?;
        let mut above_wide = false;
        let mut beside_narrow = false;
        for n in doc.descendants().filter(|n| n.has_tag_name("text")) {
            let y: usize = n.attribute("y").unwrap().parse()?;
            let x: usize = n.attribute("x").unwrap().parse()?;
            let tl: usize = n.attribute("textLength").unwrap().parse()?;
            if y + 10 < py {
                if x + tl > px {
                    above_wide = true;
                }
            } else if y > py && y < py + ph {
                assert!(
                    x + tl + 8 <= px,
                    "text beside square image must not overlap it (y={y}, pic=[{py}..{}])",
                    py + ph
                );
                beside_narrow = true;
            }
        }
        assert!(
            above_wide && beside_narrow,
            "lines above vertOffset must use full width and lines beside image must narrow"
        );
        Ok(())
    }
}
