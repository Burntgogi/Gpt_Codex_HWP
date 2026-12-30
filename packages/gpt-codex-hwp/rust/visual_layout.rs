//! Optional HWPX metadata. Never resolve a document URI outside its validated archive.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use resvg::usvg::roxmltree::{Document, Node, ParsingOptions};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
};
use zip::ZipArchive;

pub(super) const HU_PER_PX: usize = 75;
pub(super) const SCRIPT_COUNT: usize = 7;

pub(super) fn hu_to_px(hu: usize) -> usize {
    hu.saturating_add(HU_PER_PX / 2) / HU_PER_PX
}

#[derive(Clone, Copy)]
pub(super) struct Sheet {
    pub width: usize,
    pub height: usize,
    pub left: usize,
    pub right: usize,
    pub top: usize,
    pub bottom: usize,
    pub columns: usize,
    pub gap: usize,
    pub hu_set: bool,
    pub width_hu: usize,
    pub height_hu: usize,
    pub left_hu: usize,
    pub right_hu: usize,
    pub top_hu: usize,
    pub margin_top_hu: usize,
    pub bottom_hu: usize,
    pub gap_hu: usize,
}
impl Default for Sheet {
    fn default() -> Self {
        Self {
            width: WIDTH,
            height: HEIGHT,
            left: MARGIN,
            right: MARGIN,
            top: MARGIN,
            bottom: MARGIN,
            columns: 1,
            gap: 0,
            hu_set: false,
            width_hu: WIDTH * HU_PER_PX,
            height_hu: HEIGHT * HU_PER_PX,
            left_hu: MARGIN * HU_PER_PX,
            right_hu: MARGIN * HU_PER_PX,
            top_hu: MARGIN * HU_PER_PX,
            margin_top_hu: MARGIN * HU_PER_PX,
            bottom_hu: MARGIN * HU_PER_PX,
            gap_hu: 0,
        }
    }
}
impl Sheet {
    pub fn body(self) -> usize {
        (self.width - self.left - self.right - self.gap * (self.columns - 1)) / self.columns
    }
    fn pick_hu(self, hu: usize, px_val: usize) -> usize {
        if self.hu_set && hu_to_px(hu) == px_val {
            hu
        } else {
            px_val * HU_PER_PX
        }
    }
    pub fn hu_width(self) -> usize {
        self.pick_hu(self.width_hu, self.width)
    }
    pub fn hu_height(self) -> usize {
        self.pick_hu(self.height_hu, self.height)
    }
    pub fn hu_left(self) -> usize {
        self.pick_hu(self.left_hu, self.left)
    }
    pub fn hu_right(self) -> usize {
        self.pick_hu(self.right_hu, self.right)
    }
    pub fn hu_top(self) -> usize {
        self.pick_hu(self.top_hu, self.top)
    }
    pub fn hu_margin_top(self) -> usize {
        if self.hu_set && hu_to_px(self.top_hu) == self.top {
            self.margin_top_hu
        } else {
            self.top * HU_PER_PX
        }
    }
    pub fn hu_bottom(self) -> usize {
        self.pick_hu(self.bottom_hu, self.bottom)
    }
    pub fn hu_gap(self) -> usize {
        self.pick_hu(self.gap_hu, self.gap)
    }
    pub fn body_hu(self) -> usize {
        (self
            .hu_width()
            .saturating_sub(self.hu_left() + self.hu_right() + self.hu_gap() * (self.columns - 1)))
            / self.columns.max(1)
    }
    pub fn room_hu(self) -> usize {
        self.hu_height()
            .saturating_sub(self.hu_top() + self.hu_bottom())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Align {
    #[default]
    Left,
    Center,
    Right,
}
impl Align {
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("CENTER") => Self::Center,
            Some("RIGHT" | "BOTTOM") => Self::Right,
            _ => Self::Left,
        }
    }
    pub fn shift(self, space: usize) -> usize {
        match self {
            Self::Left => 0,
            Self::Center => space / 2,
            Self::Right => space,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum HeadingKind {
    #[default]
    None,
    Outline,
    Number,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum TabKind {
    #[default]
    Left,
    Center,
    Right,
}
impl TabKind {
    fn parse(val: Option<&str>) -> Self {
        match val {
            Some("CENTER" | "1") => Self::Center,
            Some("RIGHT" | "2") => Self::Right,
            _ => Self::Left,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum TabLeader {
    #[default]
    None,
    Solid,
    Dot,
    Dash,
}
impl TabLeader {
    fn parse(val: Option<&str>) -> Self {
        match val {
            Some("SOLID" | "1") => Self::Solid,
            Some("DOT" | "2") => Self::Dot,
            Some("DASH" | "DASH_DOT" | "DASH_DOT_DOT" | "3" | "4" | "5") => Self::Dash,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct TabStop {
    pub pos_hu: usize,
    pub kind: TabKind,
    pub leader: TabLeader,
}

#[derive(Clone, Copy, Default)]
pub(super) struct TabEvent {
    pub offset: usize,
    pub width_hu: usize,
    pub kind: Option<TabKind>,
    pub leader: TabLeader,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ParaStyle {
    pub indent_hu: i32,
    pub left_hu: usize,
    pub right_hu: usize,
    pub prev_hu: usize,
    pub next_hu: usize,
    pub line_pct: u16,
    pub line_zero: bool,
    pub line_fixed_hu: u16,
    pub line_between_hu: u16,
    pub align: Align,
    pub keep_next: bool,
    pub word_break_latin: bool,
    pub word_break_non_latin: bool,
    pub heading_kind: HeadingKind,
    pub heading_id: usize,
    pub heading_level: u8,
    pub tab_pr_id: u16,
    pub condense: u8,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum NumFormat {
    #[default]
    Digit,
    RomanCapital,
    RomanSmall,
    HangulSyllable,
    LatinCapital,
    LatinSmall,
}
impl NumFormat {
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("ROMAN_CAPITAL") => Self::RomanCapital,
            Some("ROMAN_SMALL") => Self::RomanSmall,
            Some("HANGUL_SYLLABLE") => Self::HangulSyllable,
            Some("LATIN_CAPITAL") => Self::LatinCapital,
            Some("LATIN_SMALL") => Self::LatinSmall,
            _ => Self::Digit,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct ParaHead {
    pub start: usize,
    pub level: u8,
    pub text_offset: usize,
    pub offset_percent: bool,
    pub format: NumFormat,
    pub template: String,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Style {
    pub size: u8,
    pub units: u16,
    pub faces: [u16; SCRIPT_COUNT],
    pub ratio: [u8; SCRIPT_COUNT],
    pub spacing: [i8; SCRIPT_COUNT],
    pub rel_sz: [u8; SCRIPT_COUNT],
    pub line: u16,
    pub use_font_space: bool,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub supscript: bool,
    pub subscript: bool,
    pub color: Option<u32>,
}
const SCRIPTS: [&str; SCRIPT_COUNT] = [
    "hangul", "latin", "hanja", "japanese", "other", "symbol", "user",
];
impl Style {
    pub fn ratio_or_100(self, lang: usize) -> u8 {
        match self.ratio[lang] {
            0 => 100,
            v => v,
        }
    }
    pub fn rel_sz_or_100(self, lang: usize) -> u8 {
        match self.rel_sz[lang] {
            0 => 100,
            v => v,
        }
    }
    fn read(n: Node, size: u8) -> Self {
        let color = n
            .attribute("textColor")
            .and_then(|c| c.strip_prefix('#'))
            .filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|c| u32::from_str_radix(c, 16).ok());
        let values = |tag: &str| {
            let child = n.children().find(|c| c.has_tag_name(tag));
            SCRIPTS.map(|lang| child.and_then(|c| c.attribute(lang))?.parse::<i32>().ok())
        };
        Self {
            size,
            units: num(n, "height")
                .unwrap_or(size as usize * HU_PER_PX)
                .clamp(200, 6000) as u16,
            faces: [0; SCRIPT_COUNT],
            line: 0,
            use_font_space: flag(n, "useFontSpace"),
            ratio: values("ratio").map(|v| v.unwrap_or(100).clamp(50, 200) as u8),
            spacing: values("spacing").map(|v| v.unwrap_or(0).clamp(-50, 50) as i8),
            rel_sz: values("relSz").map(|v| v.unwrap_or(100).clamp(10, 250) as u8),
            color,
            bold: flag(n, "bold") || n.children().any(|c| c.has_tag_name("bold")),
            italic: flag(n, "italic") || n.children().any(|c| c.has_tag_name("italic")),
            underline: n
                .children()
                .any(|c| c.has_tag_name("underline") && c.attribute("type") == Some("BOTTOM")),
            supscript: n.children().any(|c| c.has_tag_name("supscript")),
            subscript: n.children().any(|c| c.has_tag_name("subscript")),
        }
    }
}

#[derive(Default)]
pub(super) struct Picture {
    pub id: String,
    pub inline: bool,
    pub align: Option<Align>,
    pub vertical: Align,
    pub paper_x: bool,
    pub page_x: bool,
    pub paper_y: bool,
    pub page_y: bool,
    pub dx: i32,
    pub dy: i32,
    pub dx_hu: i32,
    pub dy_hu: i32,
    pub overlay: bool,
    pub square: bool,
    pub behind: bool,
    pub affect_lspacing: bool,
    pub width: usize,
    pub height: usize,
    pub width_hu: usize,
    pub height_hu: usize,
    pub out_margin_hu: [usize; 4],
    pub in_group: bool,
    pub data: String,
}
impl Picture {
    pub fn hu_width(&self) -> usize {
        if self.width_hu > 0 && hu_to_px(self.width_hu) == self.width {
            self.width_hu
        } else {
            self.width * HU_PER_PX
        }
    }
    pub fn hu_height(&self) -> usize {
        if self.height_hu > 0 && hu_to_px(self.height_hu) == self.height {
            self.height_hu
        } else {
            self.height * HU_PER_PX
        }
    }
    pub fn hu_dx(&self) -> i32 {
        if self.dx_hu != 0 && self.dx_hu / HU_PER_PX as i32 == self.dx {
            self.dx_hu
        } else {
            self.dx * HU_PER_PX as i32
        }
    }
    pub fn hu_dy(&self) -> i32 {
        if self.dy_hu != 0 && self.dy_hu / HU_PER_PX as i32 == self.dy {
            self.dy_hu
        } else {
            self.dy * HU_PER_PX as i32
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct BorderSide {
    pub visible: bool,
    pub color: u32,
    pub width_tenth_px: u8,
}

#[derive(Clone, Copy, Default)]
pub(super) struct BorderFill {
    // [left, right, top, bottom]
    pub sides: [BorderSide; 4],
    pub fill: Option<u32>,
}

#[derive(Clone, Default)]
pub(super) struct CellMeta {
    pub height_hu: usize,
    pub margin_hu: [usize; 4],
    pub vert_align: Align,
    pub border_fill_id: u16,
}

#[derive(Clone, Default)]
pub(super) struct TableMeta {
    pub col_widths_hu: Vec<usize>,
    pub table_width_hu: usize,
    pub horz_align: Align,
    pub vert_rel_paper: bool,
    pub vert_rel_page: bool,
    pub vert_offset_hu: i32,
    pub horz_rel_paper: bool,
    pub horz_rel_page: bool,
    pub horz_offset_hu: i32,
    pub overlay: bool,
    pub para_left_hu: usize,
    pub para_align: Align,
    pub header_rows: usize,
    pub treat_as_char: bool,
    pub affect_lspacing: bool,
    pub page_break_none: bool,
    pub out_margin_hu: [usize; 4],
    pub cells: Vec<CellMeta>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct EquationMeta {
    pub width_hu: usize,
    pub height_hu: usize,
    pub base_line: u8,
    pub affect_lspacing: bool,
    pub out_margin_hu: [usize; 4],
}

#[derive(Clone, Default)]
pub(super) struct CaptionMeta {
    pub text: String,
    pub style: Style,
    pub align: Align,
    pub gap_hu: usize,
}

#[derive(Clone, Copy, Default)]
pub(super) struct FootNoteLine {
    pub enabled: bool,
    pub length_hu: usize,
    pub below_line_hu: usize,
    pub above_line_hu: usize,
    pub between_hu: usize,
}

#[derive(Clone, Default)]
pub(super) struct DecorItem {
    pub text: String,
    pub hide: bool,
    pub style: Style,
    pub para: ParaStyle,
}

#[derive(Default)]
pub(super) struct Decor {
    pub header: Option<DecorItem>,
    pub footer: Option<DecorItem>,
    pub numbering: Option<(usize, bool)>,
    pub outline_id: usize,
    pub footnote_line: FootNoteLine,
}

#[derive(Clone, Default)]
pub(super) struct NoteItem {
    pub offset: usize,
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ShapeStroke {
    pub visible: bool,
    pub color: u32,
    pub width_hu: usize,
}

#[derive(Clone)]
pub(super) enum GroupChildKind {
    Pic {
        image_idx: usize,
    },
    Rect {
        stroke: ShapeStroke,
        fill: Option<u32>,
    },
    Line {
        x1_hu: i64,
        y1_hu: i64,
        x2_hu: i64,
        y2_hu: i64,
        stroke: ShapeStroke,
    },
}

#[derive(Clone)]
pub(super) struct GroupChild {
    pub x_hu: i64,
    pub y_hu: i64,
    pub width_hu: usize,
    pub height_hu: usize,
    pub kind: GroupChildKind,
}

#[derive(Clone)]
pub(super) enum ShapeKind {
    Line {
        x1_hu: i64,
        y1_hu: i64,
        x2_hu: i64,
        y2_hu: i64,
        stroke: ShapeStroke,
    },
    Rect {
        stroke: ShapeStroke,
        fill: Option<u32>,
        text_range: Option<(usize, usize)>,
        text_margin_hu: [usize; 4],
        vert_align: Align,
    },
    FlowBox {
        stroke: ShapeStroke,
        fill: Option<u32>,
    },
    Group {
        children: Vec<GroupChild>,
    },
}

#[derive(Clone)]
pub(super) struct ShapeObj {
    pub offset: usize,
    pub inline: bool,
    pub align: Option<Align>,
    pub vertical: Align,
    pub paper_x: bool,
    pub page_x: bool,
    pub paper_y: bool,
    pub page_y: bool,
    pub dx_hu: i32,
    pub dy_hu: i32,
    pub overlay: bool,
    pub behind: bool,
    pub width_hu: usize,
    pub height_hu: usize,
    pub out_margin_hu: [usize; 4],
    pub kind: ShapeKind,
}

#[derive(Default)]
pub(super) struct Layout {
    pub hidden: Vec<(usize, usize)>,
    pub decor: Vec<Decor>,
    pub notes: Vec<NoteItem>,
    pub captions: HashMap<(bool, usize), CaptionMeta>,
    pub paras: Vec<(usize, ParaStyle)>,
    pub numberings: HashMap<usize, Vec<ParaHead>>,
    pub tab_defs: HashMap<u16, Vec<TabStop>>,
    pub tab_events: Vec<TabEvent>,
    pub sheet: Sheet,
    pub sections: Vec<(usize, Sheet)>,
    pub fonts: Vec<(usize, Style)>,
    pub faces: Vec<String>,
    pub leading: Vec<(usize, u16)>,
    pub aligns: Vec<(usize, Align)>,
    pub breaks: Vec<(usize, bool)>,
    pub cell_page_breaks: Vec<usize>,
    pub images: Vec<Picture>,
    pub shapes: Vec<ShapeObj>,
    pub equations: Vec<EquationMeta>,
    pub table_meta: Vec<TableMeta>,
    pub border_fills: HashMap<u16, BorderFill>,
    pub header_rows: Vec<usize>,
    pub keep_next: Vec<usize>,
    pub partial: bool,
}

fn entry(
    zip: &mut ZipArchive<File>,
    name: &str,
    budget: &mut usize,
    cap: usize,
) -> Result<Vec<u8>> {
    let f = zip.by_name(name)?;
    let n = usize::try_from(f.size())?;
    if n > cap || f.encrypted() {
        return Err(LIMIT.into());
    }
    *budget = budget.checked_sub(n).ok_or(LIMIT)?;
    let mut data = Vec::new();
    f.take(n as u64 + 1).read_to_end(&mut data)?;
    if data.len() != n {
        return Err("entry length".into());
    }
    Ok(data)
}
fn xml(bytes: &[u8]) -> Result<Document<'_>> {
    Ok(Document::parse_with_options(
        std::str::from_utf8(bytes)?,
        ParsingOptions {
            nodes_limit: 200_000,
            allow_dtd: false,
            ..Default::default()
        },
    )?)
}
fn num(n: Node, key: &str) -> Option<usize> {
    Some(n.attribute(key)?.parse::<u32>().ok()? as usize)
}
fn signed(n: Node, key: &str) -> Option<i32> {
    n.attribute(key)?.parse::<i32>().ok()
}
fn flag(n: Node, key: &str) -> bool {
    matches!(n.attribute(key), Some("1" | "true"))
}
fn margins4(n: Node) -> [usize; 4] {
    [
        num(n, "left").unwrap_or(0).min(20_000),
        num(n, "right").unwrap_or(0).min(20_000),
        num(n, "top").unwrap_or(0).min(20_000),
        num(n, "bottom").unwrap_or(0).min(20_000),
    ]
}
fn page(n: Node) -> Option<Sheet> {
    let (mut width_hu, mut height_hu) = (num(n, "width")?, num(n, "height")?);
    if n.attribute("landscape") == Some("NARROWLY") && width_hu < height_hu {
        std::mem::swap(&mut width_hu, &mut height_hu)
    }
    let m = n.children().find(|n| n.has_tag_name("margin"))?;
    let left_hu = num(m, "left").unwrap_or(0);
    let right_hu = num(m, "right").unwrap_or(0);
    let margin_top_hu = num(m, "top").unwrap_or(0);
    let header_hu = num(m, "header").unwrap_or(0);
    let top_hu = margin_top_hu.saturating_add(header_hu);
    let margin_bottom_hu = num(m, "bottom").unwrap_or(0);
    let footer_hu = num(m, "footer").unwrap_or(0);
    let bottom_hu = margin_bottom_hu.saturating_add(footer_hu);
    let (width, height, left, right, top, bottom) = (
        hu_to_px(width_hu),
        hu_to_px(height_hu),
        hu_to_px(left_hu),
        hu_to_px(right_hu),
        hu_to_px(margin_top_hu) + hu_to_px(header_hu),
        hu_to_px(margin_bottom_hu) + hu_to_px(footer_hu),
    );
    ((180..=4096).contains(&width)
        && (180..=4096).contains(&height)
        && left + right + 96 <= width
        && top + bottom + 144 <= height)
        .then_some(Sheet {
            width,
            height,
            left,
            right,
            top,
            bottom,
            columns: 1,
            gap: 0,
            hu_set: true,
            width_hu,
            height_hu,
            left_hu,
            right_hu,
            top_hu,
            margin_top_hu,
            bottom_hu,
            gap_hu: 0,
        })
}

#[derive(Default)]
struct Scan {
    layout: Layout,
    sizes: HashMap<usize, Style>,
    para_map: HashMap<usize, ParaStyle>,
    text: String,
    at: usize,
    page_seen: bool,
    columns: Option<(usize, usize)>,
    total_shapes: usize,
}
impl Scan {
    fn add(&mut self, s: &str) -> Result<()> {
        if self.text.len() + s.len() > 4 * MIB {
            return Err(LIMIT.into());
        }
        self.at += s.encode_utf16().count();
        self.text.push_str(s);
        Ok(())
    }
    fn first_style(&self, n: Node) -> Style {
        n.descendants()
            .find(|v| v.has_tag_name("run"))
            .and_then(|r| num(r, "charPrIDRef"))
            .and_then(|id| self.sizes.get(&id))
            .copied()
            .unwrap_or_default()
    }
    fn first_para(&self, n: Node) -> ParaStyle {
        n.descendants()
            .find(|v| v.has_tag_name("p"))
            .and_then(|p| num(p, "paraPrIDRef"))
            .and_then(|id| self.para_map.get(&id))
            .copied()
            .unwrap_or_default()
    }
    fn visit(
        &mut self,
        n: Node,
        depth: usize,
        in_text: bool,
        font: Style,
        section: usize,
    ) -> Result<()> {
        if depth > 128 {
            return Err(LIMIT.into());
        }
        if n.is_text() && in_text {
            return self.add(n.text().unwrap_or(""));
        }
        if !n.is_element() {
            return Ok(());
        }
        let name = if n
            .tag_name()
            .namespace()
            .is_some_and(|ns| ns.as_bytes() == crate::text::PARA)
        {
            n.tag_name().name()
        } else {
            ""
        };
        let begin = (self.at, self.text.len());
        let prior = (
            self.layout.leading.len(),
            self.layout.aligns.len(),
            self.layout.fonts.len(),
            self.layout.paras.len(),
        );
        let mut font = font;
        match name {
            "p" | "tbl" | "footNote" | "endNote" | "header" | "footer" | "subList" => {
                if name == "tbl" && self.layout.table_meta.len() < 1024 {
                    let enclosing_para = n
                        .ancestors()
                        .skip(1)
                        .find(|a| a.has_tag_name("p"))
                        .and_then(|p| num(p, "paraPrIDRef"))
                        .and_then(|id| self.para_map.get(&id))
                        .copied()
                        .unwrap_or_default();
                    let mut meta = parse_table(n);
                    meta.para_left_hu = enclosing_para.left_hu;
                    meta.para_align = enclosing_para.align;
                    self.layout.header_rows.push(meta.header_rows);
                    self.layout.table_meta.push(meta);
                }
                if self.text.len() > section && !self.text.ends_with('\n') {
                    self.add("\n")?
                }
                if name == "p" {
                    let pstyle = num(n, "paraPrIDRef")
                        .and_then(|id| self.para_map.get(&id))
                        .copied()
                        .unwrap_or_default();
                    if depth == 2 && pstyle.keep_next {
                        if self.layout.keep_next.len() >= 100_000 {
                            return Err(LIMIT.into());
                        }
                        self.layout.keep_next.push(self.at);
                    }
                    if self.layout.paras.last().map(|x| x.1) != Some(pstyle) {
                        if self.layout.paras.len() >= 100_000 {
                            return Err(LIMIT.into());
                        }
                        self.layout.paras.push((self.at, pstyle));
                    }
                    if self.layout.leading.last().map_or(0, |p| p.1) != pstyle.line_pct {
                        if self.layout.leading.len() >= 100_000 {
                            return Err(LIMIT.into());
                        }
                        self.layout.leading.push((self.at, pstyle.line_pct));
                    }
                    if self.layout.aligns.last().map_or(Align::Left, |a| a.1) != pstyle.align {
                        if self.layout.aligns.len() >= 100_000 {
                            return Err(LIMIT.into());
                        }
                        self.layout.aligns.push((self.at, pstyle.align));
                    }
                }
                if name == "p" && depth == 2 && (flag(n, "pageBreak") || flag(n, "columnBreak")) {
                    if self.layout.breaks.len() >= 6000 {
                        return Err(LIMIT.into());
                    }
                    self.layout.breaks.push((self.at, flag(n, "pageBreak")));
                } else if name == "p"
                    && depth > 2
                    && flag(n, "pageBreak")
                    && self.layout.cell_page_breaks.len() < 6000
                {
                    self.layout.cell_page_breaks.push(self.at);
                }
            }
            "run" => {
                font = num(n, "charPrIDRef")
                    .and_then(|id| self.sizes.get(&id))
                    .copied()
                    .unwrap_or_default();
                if self.layout.fonts.last().map_or(Style::default(), |p| p.1) != font {
                    if self.layout.fonts.len() >= 100_000 {
                        return Err(LIMIT.into());
                    }
                    self.layout.fonts.push((self.at, font))
                }
            }
            "t" | "equation" | "pic" => {
                if self.layout.fonts.last().map_or(Style::default(), |p| p.1) != font {
                    if self.layout.fonts.len() >= 100_000 {
                        return Err(LIMIT.into());
                    }
                    self.layout.fonts.push((self.at, font))
                }
            }
            "pagePr" if depth == 5 => {
                if !self.page_seen {
                    self.page_seen = true;
                    if let Some(p) = page(n) {
                        self.layout.sheet = p
                    } else {
                        self.layout.partial = true
                    }
                } else {
                    self.layout.partial = true
                }
            }
            "colPr" if depth == 5 => {
                if self.columns.is_none() && n.attribute("sameSz") != Some("0") {
                    self.columns = Some((
                        num(n, "colCount").unwrap_or(1),
                        num(n, "sameGap").unwrap_or(0),
                    ))
                } else {
                    self.layout.partial = true
                }
            }
            _ => {}
        }
        if name == "equation" && self.layout.equations.len() < 4096 {
            let mut eq = EquationMeta {
                base_line: num(n, "baseLine").unwrap_or(85).clamp(1, 100) as u8,
                ..Default::default()
            };
            for child in n.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "sz" => {
                        eq.width_hu = num(child, "width").unwrap_or(0).min(300_000);
                        eq.height_hu = num(child, "height").unwrap_or(0).min(300_000);
                    }
                    "pos" => eq.affect_lspacing = flag(child, "affectLSpacing"),
                    "outMargin" => eq.out_margin_hu = margins4(child),
                    _ => {}
                }
            }
            self.layout.equations.push(eq);
        }
        if name == "pic" && self.layout.images.len() < 512 {
            let mut pic = Picture::default();
            let mut org_sz = (0usize, 0usize);
            let mut sca = (1.0f64, 1.0f64);
            for child in n.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "pos" => {
                        pic.inline = flag(child, "treatAsChar");
                        pic.affect_lspacing = flag(child, "affectLSpacing");
                        if !pic.inline {
                            pic.align = child.attribute("horzAlign").map(|a| Align::parse(Some(a)));
                            pic.vertical = Align::parse(child.attribute("vertAlign"));
                            pic.paper_x = child.attribute("horzRelTo") == Some("PAPER");
                            pic.page_x = child.attribute("horzRelTo") == Some("PAGE");
                            pic.paper_y = child.attribute("vertRelTo") == Some("PAPER");
                            pic.page_y = child.attribute("vertRelTo") == Some("PAGE");
                            pic.dx_hu = signed(child, "horzOffset").unwrap_or(0);
                            pic.dy_hu = signed(child, "vertOffset").unwrap_or(0);
                            pic.dx = pic.dx_hu / HU_PER_PX as i32;
                            pic.dy = pic.dy_hu / HU_PER_PX as i32;
                            pic.square = n.attribute("textWrap") == Some("SQUARE");
                            pic.behind = n.attribute("textWrap") == Some("BEHIND_TEXT");
                            pic.overlay =
                                pic.behind || n.attribute("textWrap") == Some("IN_FRONT_OF_TEXT");
                        }
                    }
                    "outMargin" => pic.out_margin_hu = margins4(child),
                    "img" => pic.id = child.attribute("binaryItemIDRef").unwrap_or("").to_owned(),
                    "curSz" | "sz" => {
                        let w = num(child, "width").unwrap_or(0);
                        let h = num(child, "height").unwrap_or(0);
                        if w > 0 && h > 0 {
                            pic.width_hu = w;
                            pic.height_hu = h;
                            pic.width = hu_to_px(w);
                            pic.height = hu_to_px(h);
                        }
                    }
                    "orgSz" => {
                        org_sz = (
                            num(child, "width").unwrap_or(0),
                            num(child, "height").unwrap_or(0),
                        );
                    }
                    "renderingInfo" => {
                        if let Some(sm) = child.children().find(|c| c.has_tag_name("scaMatrix")) {
                            let sx = sm
                                .attribute("e1")
                                .and_then(|v| v.parse::<f64>().ok())
                                .filter(|v| v.is_finite() && *v > 0.01 && *v < 100.0)
                                .unwrap_or(1.0);
                            let sy = sm
                                .attribute("e5")
                                .and_then(|v| v.parse::<f64>().ok())
                                .filter(|v| v.is_finite() && *v > 0.01 && *v < 100.0)
                                .unwrap_or(1.0);
                            sca = (sx, sy);
                        }
                    }
                    _ => {}
                }
            }
            if (pic.width_hu == 0 || pic.height_hu == 0) && org_sz.0 > 0 && org_sz.1 > 0 {
                let mut w = (org_sz.0 as f64 * sca.0)
                    .round()
                    .clamp(0.0, u64::MAX as f64) as u128;
                let mut h = (org_sz.1 as f64 * sca.1)
                    .round()
                    .clamp(0.0, u64::MAX as f64) as u128;
                // If nested inside a <hp:container>, bound by container's sz/orgSz if smaller.
                if let Some(cont) = n.parent().filter(|p| p.has_tag_name("container")) {
                    for cc in cont.children().filter(Node::is_element) {
                        if matches!(cc.tag_name().name(), "sz" | "curSz" | "orgSz") {
                            let cw = num(cc, "width").unwrap_or(0) as u128;
                            let ch = num(cc, "height").unwrap_or(0) as u128;
                            if cw > 0 && ch > 0 {
                                if w > cw {
                                    h = h * cw / w.max(1);
                                    w = cw;
                                }
                                if h > ch {
                                    w = w * ch / h.max(1);
                                    h = ch;
                                }
                                break;
                            }
                        }
                    }
                }
                if w > 0 && h > 0 {
                    pic.width_hu = w.min(300_000) as usize;
                    pic.height_hu = h.min(300_000) as usize;
                    pic.width = hu_to_px(pic.width_hu);
                    pic.height = hu_to_px(pic.height_hu);
                }
            }
            self.layout.images.push(pic);
        }
        let in_container = n.ancestors().skip(1).any(|a| a.has_tag_name("container"));
        let img_start = self.layout.images.len();
        match name {
            "tab" => {
                if self.layout.tab_events.len() < 16_384 {
                    self.layout.tab_events.push(TabEvent {
                        offset: self.at,
                        width_hu: num(n, "width").unwrap_or(0).min(200_000),
                        kind: n.attribute("type").map(|v| TabKind::parse(Some(v))),
                        leader: TabLeader::parse(n.attribute("leader")),
                    });
                }
                self.add("\t")?
            }
            "lineBreak" => self.add("\n")?,
            "nbSpace" | "fwSpace" => self.add(" ")?,
            _ => {}
        }
        for child in n.children() {
            self.visit(child, depth + 1, in_text || name == "t", font, section)?
        }
        if !in_container && self.total_shapes < 2048 {
            match name {
                "container" => {
                    if let Some(shape) =
                        parse_container_shape(n, begin.0, img_start, self.layout.images.len())
                    {
                        let cost = match shape.kind {
                            ShapeKind::Group { ref children } => 1 + children.len(),
                            _ => 1,
                        };
                        if self.total_shapes + cost <= 2048 {
                            if let ShapeKind::Group { ref children } = shape.kind {
                                for ch in children {
                                    if let GroupChildKind::Pic { image_idx } = ch.kind {
                                        if let Some(p) = self.layout.images.get_mut(image_idx) {
                                            p.in_group = true;
                                        }
                                    }
                                }
                            }
                            self.total_shapes += cost;
                            self.layout.shapes.push(shape);
                        }
                    }
                }
                "line" => {
                    if let Some(shape) = parse_line_shape(n, begin.0) {
                        self.total_shapes += 1;
                        self.layout.shapes.push(shape);
                    }
                }
                "rect" => {
                    if let Some(shape) = parse_rect_shape(n, begin.0, self.at) {
                        self.total_shapes += 1;
                        self.layout.shapes.push(shape);
                    }
                }
                _ => {}
            }
        }
        // Hide internal subLists inside <hp:fieldBegin> (such as MEMO margin notes)
        // without suppressing sibling field body text that follows </hp:fieldBegin>.
        if name == "fieldBegin" && self.at > begin.0 {
            self.layout.hidden.push((begin.0, self.at));
            self.layout.leading.truncate(prior.0);
            self.layout.aligns.truncate(prior.1);
            self.layout.fonts.truncate(prior.2);
            self.layout.paras.truncate(prior.3);
        }
        // Retain raw UTF-16 positions for the outline, including suppressed controls.
        if matches!(name, "header" | "footer" | "caption" | "footNote")
            && !n.ancestors().skip(1).any(|a| {
                matches!(
                    a.tag_name().name(),
                    "header" | "footer" | "caption" | "footNote"
                )
            })
            && self.at > begin.0
            && self.at - begin.0 <= 256
            && n.descendants().filter(|v| v.has_tag_name("p")).count() == 1
            && !n.descendants().any(|v| {
                matches!(
                    v.tag_name().name(),
                    "tbl" | "pic" | "equation" | "lineBreak"
                )
            })
        {
            let raw = self.text[begin.1..].trim();
            let mut moved = false;
            if matches!(name, "header" | "footer")
                && n.attribute("applyPageType").unwrap_or("BOTH") == "BOTH"
            {
                let item_style = self.first_style(n);
                let item_para = self.first_para(n);
                if let Some(d) = self.layout.decor.last_mut() {
                    let slot = if name == "header" {
                        &mut d.header
                    } else {
                        &mut d.footer
                    };
                    if let Some(item) = slot {
                        if item.text.is_empty() {
                            item.text = raw.to_string();
                            item.style = item_style;
                            item.para = item_para;
                            moved = true;
                        }
                    }
                }
            } else if name == "caption" && n.attribute("side") == Some("BOTTOM") {
                let pic = n.parent().is_some_and(|p| p.has_tag_name("pic"));
                let count = if pic {
                    self.layout.images.len()
                } else {
                    self.layout.table_meta.len()
                };
                if count > 0 && (pic || n.parent().is_some_and(|p| p.has_tag_name("tbl"))) {
                    let mut caption = String::new();
                    for part in n.descendants() {
                        if part.has_tag_name("t") {
                            for text in part.descendants().filter(|t| t.is_text()) {
                                caption.push_str(text.text().unwrap_or_default());
                            }
                        }
                        if part.has_tag_name("autoNum") {
                            caption.push_str(&count.to_string())
                        }
                    }
                    if !caption.is_empty() {
                        let cap_style = self.first_style(n);
                        let cap_para = self.first_para(n);
                        let gap_hu = num(n, "gap").unwrap_or(300).min(4000);
                        self.layout.captions.insert(
                            (pic, count - 1),
                            CaptionMeta {
                                text: caption,
                                style: cap_style,
                                align: cap_para.align,
                                gap_hu,
                            },
                        );
                        moved = true;
                    }
                }
            } else if name == "footNote"
                && !self.text[..begin.1].ends_with('\n')
                && begin.1 > 0
                && !raw.is_empty()
                && n.ancestors().all(|a| !a.has_tag_name("tbl"))
                && raw.chars().count() <= 40
                && self.layout.notes.len() < 4096
            {
                let number = num(n, "number").unwrap_or(self.layout.notes.len() + 1);
                let note_style = self.first_style(n);
                self.layout.notes.push(NoteItem {
                    offset: begin.0,
                    text: format!("{number}) {raw}"),
                    style: note_style,
                });
                moved = true;
            }
            if moved {
                self.layout.hidden.push((begin.0, self.at));
                self.layout.leading.truncate(prior.0);
                self.layout.aligns.truncate(prior.1);
                self.layout.fonts.truncate(prior.2);
                self.layout.paras.truncate(prior.3);
            }
        }
        if name == "p" {
            self.add("\n")?
        }
        Ok(())
    }
}

fn parse_shape_stroke(n: Node) -> ShapeStroke {
    let Some(ls) = n.children().find(|c| c.has_tag_name("lineShape")) else {
        return ShapeStroke::default();
    };
    let visible = !matches!(ls.attribute("style"), None | Some("NONE"));
    let width_hu = num(ls, "width").unwrap_or(0).min(10_000);
    ShapeStroke {
        visible: visible && width_hu > 0,
        color: parse_color(ls.attribute("color")).unwrap_or(0),
        width_hu,
    }
}

fn parse_shape_fill(n: Node) -> Option<u32> {
    n.children()
        .find(|c| c.has_tag_name("fillBrush"))
        .and_then(|fb| fb.descendants().find(|c| c.has_tag_name("winBrush")))
        .and_then(|b| parse_color(b.attribute("faceColor")))
}

fn parse_axis_transform(n: Node) -> Option<(f64, f64, f64, f64)> {
    // Reject non-zero explicit rotation angles.
    if let Some(rot) = n.children().find(|c| c.has_tag_name("rotationInfo")) {
        if signed(rot, "angle").unwrap_or(0) != 0 {
            return None;
        }
    }
    if let Some(ri) = n.children().find(|c| c.has_tag_name("renderingInfo")) {
        let (mut a, mut d, mut tx, mut ty) = (1.0f64, 1.0f64, 0.0f64, 0.0f64);
        let mut saw_matrix = false;
        for m in ri.children().filter(Node::is_element) {
            let tag = m.tag_name().name();
            if !matches!(tag, "transMatrix" | "scaMatrix" | "rotMatrix") {
                continue;
            }
            let f = |k: &str, def: f64| -> Option<f64> {
                match m.attribute(k) {
                    None => Some(def),
                    Some(v) => v.parse::<f64>().ok().filter(|x| x.is_finite()),
                }
            };
            let (e1, e2, e3, e4, e5, e6) = (
                f("e1", 1.0)?,
                f("e2", 0.0)?,
                f("e3", 0.0)?,
                f("e4", 0.0)?,
                f("e5", 1.0)?,
                f("e6", 0.0)?,
            );
            if e2.abs() > 1e-4 || e4.abs() > 1e-4 {
                return None;
            }
            if tag == "rotMatrix" {
                if (e1 - 1.0).abs() > 1e-4 || (e5 - 1.0).abs() > 1e-4 {
                    return None;
                }
                continue;
            }
            if !(0.001..=100.0).contains(&e1) || !(0.001..=100.0).contains(&e5) {
                return None;
            }
            tx += a * e3;
            ty += d * e6;
            a *= e1;
            d *= e5;
            saw_matrix = true;
        }
        if saw_matrix {
            return Some((a, d, tx, ty));
        }
    }
    let off = n.children().find(|c| c.has_tag_name("offset"));
    let ox = off.and_then(|o| signed(o, "x")).unwrap_or(0) as f64;
    let oy = off.and_then(|o| signed(o, "y")).unwrap_or(0) as f64;
    Some((1.0, 1.0, ox, oy))
}

fn parse_shape_placement(n: Node, offset: usize, allow_zero_axis: bool) -> Option<ShapeObj> {
    let mut width_hu = 0usize;
    let mut height_hu = 0usize;
    let mut org_sz = (0usize, 0usize);
    let mut inline = false;
    let mut align = None;
    let mut vertical = Align::Left;
    let mut paper_x = false;
    let mut page_x = false;
    let mut paper_y = false;
    let mut page_y = false;
    let mut dx_hu = 0i32;
    let mut dy_hu = 0i32;
    let mut behind = false;
    let mut overlay = false;
    let mut out_margin_hu = [0usize; 4];
    for child in n.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "sz" | "curSz" => {
                let w = num(child, "width").unwrap_or(0).min(300_000);
                let h = num(child, "height").unwrap_or(0).min(300_000);
                if (w > 0 && h > 0) || (allow_zero_axis && (w > 0 || h > 0)) {
                    width_hu = w;
                    height_hu = h;
                }
            }
            "orgSz" => {
                org_sz = (
                    num(child, "width").unwrap_or(0).min(300_000),
                    num(child, "height").unwrap_or(0).min(300_000),
                );
            }
            "pos" => {
                inline = flag(child, "treatAsChar");
                if !inline {
                    align = child.attribute("horzAlign").map(|a| Align::parse(Some(a)));
                    vertical = Align::parse(child.attribute("vertAlign"));
                    paper_x = child.attribute("horzRelTo") == Some("PAPER");
                    page_x = child.attribute("horzRelTo") == Some("PAGE");
                    paper_y = child.attribute("vertRelTo") == Some("PAPER");
                    page_y = child.attribute("vertRelTo") == Some("PAGE");
                    dx_hu = signed(child, "horzOffset").unwrap_or(0);
                    dy_hu = signed(child, "vertOffset").unwrap_or(0);
                    behind = n.attribute("textWrap") == Some("BEHIND_TEXT");
                    overlay = behind
                        || n.attribute("textWrap") == Some("IN_FRONT_OF_TEXT")
                        || paper_y
                        || page_y;
                }
            }
            "outMargin" => out_margin_hu = margins4(child),
            _ => {}
        }
    }
    if width_hu == 0 && height_hu == 0 {
        width_hu = org_sz.0;
        height_hu = org_sz.1;
    }
    let valid_dim = if allow_zero_axis {
        width_hu > 0 || height_hu > 0
    } else {
        width_hu > 0 && height_hu > 0
    };
    if !valid_dim {
        return None;
    }
    Some(ShapeObj {
        offset,
        inline,
        align,
        vertical,
        paper_x,
        page_x,
        paper_y,
        page_y,
        dx_hu,
        dy_hu,
        overlay,
        behind,
        width_hu,
        height_hu,
        out_margin_hu,
        kind: ShapeKind::Group {
            children: Vec::new(),
        },
    })
}

fn parse_line_shape(n: Node, offset: usize) -> Option<ShapeObj> {
    parse_axis_transform(n)?;
    let mut obj = parse_shape_placement(n, offset, true)?;
    let stroke = parse_shape_stroke(n);
    if !stroke.visible {
        return None;
    }
    let sp = n.children().find(|c| c.has_tag_name("startPt"));
    let ep = n.children().find(|c| c.has_tag_name("endPt"));
    let x1_hu = sp.and_then(|p| signed(p, "x")).unwrap_or(0) as i64;
    let y1_hu = sp.and_then(|p| signed(p, "y")).unwrap_or(0) as i64;
    let x2_hu = ep
        .and_then(|p| signed(p, "x"))
        .map(|v| v as i64)
        .unwrap_or(obj.width_hu as i64);
    let y2_hu = ep
        .and_then(|p| signed(p, "y"))
        .map(|v| v as i64)
        .unwrap_or(obj.height_hu as i64);
    obj.kind = ShapeKind::Line {
        x1_hu: x1_hu.clamp(-300_000, 300_000),
        y1_hu: y1_hu.clamp(-300_000, 300_000),
        x2_hu: x2_hu.clamp(-300_000, 300_000),
        y2_hu: y2_hu.clamp(-300_000, 300_000),
        stroke,
    };
    Some(obj)
}

fn parse_rect_shape(n: Node, offset: usize, end_offset: usize) -> Option<ShapeObj> {
    parse_axis_transform(n)?;
    let has_tbl = n.descendants().any(|d| d.has_tag_name("tbl"));
    let mut obj = parse_shape_placement(n, offset, false)?;
    let stroke = parse_shape_stroke(n);
    let fill = parse_shape_fill(n);
    if has_tbl {
        // For absolute-positioned text boxes containing tables, preserve the inner table flow
        // while anchoring the vertical start position (and any visible box stroke/fill).
        if !obj.inline && (obj.paper_y || obj.page_y) {
            obj.kind = ShapeKind::FlowBox { stroke, fill };
            return Some(obj);
        }
        return None;
    }
    let dt = n.children().find(|c| c.has_tag_name("drawText"));
    let text_range = if dt.is_some() && end_offset > offset {
        Some((offset, end_offset))
    } else {
        None
    };
    if !stroke.visible && fill.is_none() && text_range.is_none() {
        return None;
    }
    let text_margin_hu = dt
        .and_then(|d| d.children().find(|c| c.has_tag_name("textMargin")))
        .map(margins4)
        .unwrap_or([0; 4]);
    let vert_align = dt
        .and_then(|d| d.children().find(|c| c.has_tag_name("subList")))
        .map_or(Align::Left, |s| Align::parse(s.attribute("vertAlign")));
    obj.kind = ShapeKind::Rect {
        stroke,
        fill,
        text_range,
        text_margin_hu,
        vert_align,
    };
    Some(obj)
}

fn collect_container_children(
    n: Node,
    depth: usize,
    parent_tf: (f64, f64, f64, f64),
    img_cursor: &mut usize,
    img_end: usize,
    out: &mut Vec<GroupChild>,
) -> Option<()> {
    if depth > 2 {
        return None;
    }
    let (pa, pd, ptx, pty) = parent_tf;
    for child in n.children().filter(Node::is_element) {
        let tag = child.tag_name().name();
        match tag {
            "offset" | "orgSz" | "curSz" | "flip" | "rotationInfo" | "renderingInfo" | "sz"
            | "pos" | "outMargin" | "shapeComment" | "caption" => continue,
            "container" => {
                let (ca, cd, ctx, cty) = parse_axis_transform(child)?;
                let sub_tf = (pa * ca, pd * cd, ptx + pa * ctx, pty + pd * cty);
                collect_container_children(child, depth + 1, sub_tf, img_cursor, img_end, out)?;
            }
            "pic" => {
                if out.len() >= 64 || *img_cursor >= img_end {
                    return None;
                }
                let image_idx = *img_cursor;
                *img_cursor += 1;
                let (ca, cd, ctx, cty) = parse_axis_transform(child)?;
                let org = child.children().find(|c| c.has_tag_name("orgSz"));
                let ow = org.and_then(|o| num(o, "width")).unwrap_or(0) as f64;
                let oh = org.and_then(|o| num(o, "height")).unwrap_or(0) as f64;
                let cur = child
                    .children()
                    .find(|c| matches!(c.tag_name().name(), "curSz" | "sz"));
                let cw = cur.and_then(|o| num(o, "width")).unwrap_or(0);
                let ch = cur.and_then(|o| num(o, "height")).unwrap_or(0);
                let w_f = if ow > 0.0 {
                    ow * pa * ca
                } else {
                    cw as f64 * pa
                };
                let h_f = if oh > 0.0 {
                    oh * pd * cd
                } else {
                    ch as f64 * pd
                };
                let x_i = (ptx + pa * ctx).round();
                let y_i = (pty + pd * cty).round();
                if !w_f.is_finite() || !h_f.is_finite() || !x_i.is_finite() || !y_i.is_finite() {
                    return None;
                }
                let width_hu = (w_f.round() as i128).clamp(0, 300_000) as usize;
                let height_hu = (h_f.round() as i128).clamp(0, 300_000) as usize;
                if width_hu == 0 || height_hu == 0 {
                    return None;
                }
                out.push(GroupChild {
                    x_hu: (x_i as i128).clamp(-300_000, 300_000) as i64,
                    y_hu: (y_i as i128).clamp(-300_000, 300_000) as i64,
                    width_hu,
                    height_hu,
                    kind: GroupChildKind::Pic { image_idx },
                });
            }
            "rect" => {
                if out.len() >= 64 || child.descendants().any(|d| d.has_tag_name("drawText")) {
                    return None;
                }
                let (ca, cd, ctx, cty) = parse_axis_transform(child)?;
                let org = child.children().find(|c| c.has_tag_name("orgSz"));
                let ow = org.and_then(|o| num(o, "width")).unwrap_or(0) as f64;
                let oh = org.and_then(|o| num(o, "height")).unwrap_or(0) as f64;
                let cur = child
                    .children()
                    .find(|c| matches!(c.tag_name().name(), "curSz" | "sz"));
                let cw = cur.and_then(|o| num(o, "width")).unwrap_or(0);
                let ch = cur.and_then(|o| num(o, "height")).unwrap_or(0);
                let w_f = if ow > 0.0 {
                    ow * pa * ca
                } else {
                    cw as f64 * pa
                };
                let h_f = if oh > 0.0 {
                    oh * pd * cd
                } else {
                    ch as f64 * pd
                };
                let x_i = (ptx + pa * ctx).round();
                let y_i = (pty + pd * cty).round();
                if !w_f.is_finite() || !h_f.is_finite() || !x_i.is_finite() || !y_i.is_finite() {
                    return None;
                }
                let width_hu = (w_f.round() as i128).clamp(0, 300_000) as usize;
                let height_hu = (h_f.round() as i128).clamp(0, 300_000) as usize;
                if width_hu == 0 || height_hu == 0 {
                    return None;
                }
                out.push(GroupChild {
                    x_hu: (x_i as i128).clamp(-300_000, 300_000) as i64,
                    y_hu: (y_i as i128).clamp(-300_000, 300_000) as i64,
                    width_hu,
                    height_hu,
                    kind: GroupChildKind::Rect {
                        stroke: parse_shape_stroke(child),
                        fill: parse_shape_fill(child),
                    },
                });
            }
            "line" => {
                if out.len() >= 64 {
                    return None;
                }
                let (ca, cd, ctx, cty) = parse_axis_transform(child)?;
                let stroke = parse_shape_stroke(child);
                if !stroke.visible {
                    continue;
                }
                let sp = child.children().find(|c| c.has_tag_name("startPt"));
                let ep = child.children().find(|c| c.has_tag_name("endPt"));
                let sx = sp.and_then(|p| signed(p, "x")).unwrap_or(0) as f64;
                let sy = sp.and_then(|p| signed(p, "y")).unwrap_or(0) as f64;
                let ex = ep.and_then(|p| signed(p, "x")).unwrap_or(0) as f64;
                let ey = ep.and_then(|p| signed(p, "y")).unwrap_or(0) as f64;
                let x1 = (ptx + pa * (ctx + ca * sx)).round();
                let y1 = (pty + pd * (cty + cd * sy)).round();
                let x2 = (ptx + pa * (ctx + ca * ex)).round();
                let y2 = (pty + pd * (cty + cd * ey)).round();
                if !x1.is_finite() || !y1.is_finite() || !x2.is_finite() || !y2.is_finite() {
                    return None;
                }
                out.push(GroupChild {
                    x_hu: 0,
                    y_hu: 0,
                    width_hu: 0,
                    height_hu: 0,
                    kind: GroupChildKind::Line {
                        x1_hu: (x1 as i128).clamp(-300_000, 300_000) as i64,
                        y1_hu: (y1 as i128).clamp(-300_000, 300_000) as i64,
                        x2_hu: (x2 as i128).clamp(-300_000, 300_000) as i64,
                        y2_hu: (y2 as i128).clamp(-300_000, 300_000) as i64,
                        stroke,
                    },
                });
            }
            // Unsupported vector children (polygon, curve, ellipse, etc.): bail cleanly to fallback.
            _ => return None,
        }
    }
    Some(())
}

fn parse_container_shape(
    n: Node,
    offset: usize,
    img_start: usize,
    img_end: usize,
) -> Option<ShapeObj> {
    let (ca, cd, _, _) = parse_axis_transform(n)?;
    let mut obj = parse_shape_placement(n, offset, false)?;
    let mut children = Vec::new();
    let mut img_cursor = img_start;
    collect_container_children(
        n,
        1,
        (ca, cd, 0.0, 0.0),
        &mut img_cursor,
        img_end,
        &mut children,
    )?;
    if children.is_empty() {
        return None;
    }
    // Normalize positive local origin shift when child bounding box exceeds container bounds.
    let mut min_x = i64::MAX;
    let mut min_y = i64::MAX;
    let mut max_x = i64::MIN;
    let mut max_y = i64::MIN;
    for ch in &children {
        match ch.kind {
            GroupChildKind::Line {
                x1_hu,
                y1_hu,
                x2_hu,
                y2_hu,
                ..
            } => {
                min_x = min_x.min(x1_hu).min(x2_hu);
                min_y = min_y.min(y1_hu).min(y2_hu);
                max_x = max_x.max(x1_hu).max(x2_hu);
                max_y = max_y.max(y1_hu).max(y2_hu);
            }
            _ => {
                min_x = min_x.min(ch.x_hu);
                min_y = min_y.min(ch.y_hu);
                max_x = max_x.max(ch.x_hu.saturating_add(ch.width_hu as i64));
                max_y = max_y.max(ch.y_hu.saturating_add(ch.height_hu as i64));
            }
        }
    }
    let shift_x = if min_x > 0 && max_x > obj.width_hu as i64 {
        min_x
    } else {
        0
    };
    let shift_y = if min_y > 0 && max_y > obj.height_hu as i64 {
        min_y
    } else {
        0
    };
    if shift_x != 0 || shift_y != 0 {
        for ch in &mut children {
            match &mut ch.kind {
                GroupChildKind::Line {
                    x1_hu,
                    y1_hu,
                    x2_hu,
                    y2_hu,
                    ..
                } => {
                    *x1_hu -= shift_x;
                    *x2_hu -= shift_x;
                    *y1_hu -= shift_y;
                    *y2_hu -= shift_y;
                }
                _ => {
                    ch.x_hu -= shift_x;
                    ch.y_hu -= shift_y;
                }
            }
        }
    }
    obj.kind = ShapeKind::Group { children };
    Some(obj)
}

// Only the contiguous prefix of rows with explicit header cells repeats.
// The renderer extends this prefix across any vertical merges.
fn header_rows(table: Node) -> usize {
    if !flag(table, "repeatHeader") {
        return 0;
    }
    table
        .children()
        .filter(|r| r.has_tag_name("tr"))
        .take(1024)
        .take_while(|r| {
            r.children()
                .any(|c| c.has_tag_name("tc") && flag(c, "header"))
        })
        .count()
}

fn parse_color(val: Option<&str>) -> Option<u32> {
    let hex = val?.strip_prefix('#')?;
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(hex, 16).ok()
    } else {
        None
    }
}

fn parse_border_width_tenth_px(val: Option<&str>) -> u8 {
    let s = val.unwrap_or("0.12 mm").trim();
    let mm = s
        .strip_suffix("mm")
        .map(str::trim)
        .unwrap_or(s)
        .parse::<f64>()
        .unwrap_or(0.12);
    // 1 mm = 96 / 25.4 px = 3.78 px; represent in tenths of a px, minimum 0.8px for hairline visibility.
    ((mm * 37.8).round() as i64).clamp(8, 40) as u8
}

fn parse_border_fill(n: Node) -> BorderFill {
    let side = |tag: &str| {
        let Some(node) = n.children().find(|c| c.has_tag_name(tag)) else {
            return BorderSide::default();
        };
        let visible = !matches!(node.attribute("type"), None | Some("NONE"));
        BorderSide {
            visible,
            color: parse_color(node.attribute("color")).unwrap_or(0),
            width_tenth_px: parse_border_width_tenth_px(node.attribute("width")),
        }
    };
    let fill = n
        .descendants()
        .find(|c| c.has_tag_name("winBrush"))
        .and_then(|b| parse_color(b.attribute("faceColor")));
    BorderFill {
        sides: [
            side("leftBorder"),
            side("rightBorder"),
            side("topBorder"),
            side("bottomBorder"),
        ],
        fill,
    }
}

fn solve_col_widths(col_cnt: usize, spans: &[(usize, usize, usize)], table_w: usize) -> Vec<usize> {
    let mut edges: Vec<Option<usize>> = vec![None; col_cnt + 1];
    edges[0] = Some(0);
    if table_w > 0 {
        edges[col_cnt] = Some(table_w);
    }
    for _ in 0..=col_cnt {
        let mut changed = false;
        for &(col, span, w) in spans {
            if w == 0 || col + span > col_cnt {
                continue;
            }
            match (edges[col], edges[col + span]) {
                (Some(x), None) => {
                    edges[col + span] = Some(x.saturating_add(w));
                    changed = true;
                }
                (None, Some(x2)) if x2 >= w => {
                    edges[col] = Some(x2 - w);
                    changed = true;
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    // Fill any unobserved interior column edges by linear interpolation between known anchors.
    let mut last_known = 0usize;
    for i in 1..=col_cnt {
        if let Some(x2) = edges[i] {
            if i > last_known + 1 {
                let x1 = edges[last_known].unwrap_or(0);
                let steps = i - last_known;
                for (k, slot) in edges.iter_mut().enumerate().take(i).skip(last_known + 1) {
                    let interp = x1 + (x2.saturating_sub(x1)) * (k - last_known) / steps;
                    *slot = Some(interp);
                }
            }
            last_known = i;
        }
    }
    if edges.iter().any(Option::is_none) {
        return Vec::new();
    }
    let widths: Vec<usize> = edges
        .windows(2)
        .map(|w| w[1].unwrap().saturating_sub(w[0].unwrap()))
        .collect();
    if widths.iter().all(|&w| w > 0) {
        widths
    } else {
        Vec::new()
    }
}

fn parse_table(table: Node) -> TableMeta {
    let mut meta = TableMeta {
        header_rows: header_rows(table),
        ..Default::default()
    };
    let table_bf = num(table, "borderFillIDRef")
        .unwrap_or(0)
        .min(u16::MAX as usize) as u16;
    let mut in_margin = [450usize; 4];
    let mut has_table_margin = false;
    meta.overlay = matches!(
        table.attribute("textWrap"),
        Some("IN_FRONT_OF_TEXT" | "BEHIND_TEXT")
    );
    meta.page_break_none = table.attribute("pageBreak") == Some("NONE");
    for child in table.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "sz" => meta.table_width_hu = num(child, "width").unwrap_or(0).min(300_000),
            "pos" => {
                meta.treat_as_char = flag(child, "treatAsChar");
                meta.affect_lspacing = flag(child, "affectLSpacing");
                meta.horz_align = Align::parse(child.attribute("horzAlign"));
                if !meta.treat_as_char {
                    meta.vert_rel_paper = child.attribute("vertRelTo") == Some("PAPER");
                    meta.vert_rel_page = child.attribute("vertRelTo") == Some("PAGE");
                    meta.vert_offset_hu = signed(child, "vertOffset").unwrap_or(0);
                    meta.horz_rel_paper = child.attribute("horzRelTo") == Some("PAPER");
                    meta.horz_rel_page = child.attribute("horzRelTo") == Some("PAGE");
                    meta.horz_offset_hu = signed(child, "horzOffset").unwrap_or(0);
                }
            }
            "inMargin" => {
                in_margin = margins4(child);
                has_table_margin = true;
            }
            "outMargin" => meta.out_margin_hu = margins4(child),
            _ => {}
        }
    }
    let count = num(table, "colCnt").filter(|&n| (1..=32).contains(&n));
    let mut spans = Vec::new();
    for cell in table
        .children()
        .filter(|r| r.has_tag_name("tr"))
        .flat_map(|r| r.children())
        .filter(|c| c.has_tag_name("tc"))
        .take(16_384)
    {
        let mut col = None;
        let mut col_span = 1usize;
        let mut width_hu = 0;
        let mut height_hu = 0;
        let mut margin_hu = in_margin;
        let cell_has_margin = flag(cell, "hasMargin");
        let cell_bf = num(cell, "borderFillIDRef")
            .unwrap_or(table_bf as usize)
            .min(u16::MAX as usize) as u16;
        let mut vert_align = Align::Left;
        for child in cell.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "cellAddr" => col = num(child, "colAddr"),
                "cellSpan" => col_span = num(child, "colSpan").unwrap_or(1).max(1),
                "cellSz" => {
                    width_hu = num(child, "width").unwrap_or(0);
                    height_hu = num(child, "height").unwrap_or(0).min(300_000);
                }
                "cellMargin" if cell_has_margin || !has_table_margin => {
                    margin_hu = margins4(child);
                }
                "subList" => vert_align = Align::parse(child.attribute("vertAlign")),
                _ => {}
            }
        }
        if let (Some(c), Some(cnt)) = (col, count) {
            if c + col_span <= cnt && width_hu > 0 {
                spans.push((c, col_span, width_hu));
            }
        }
        meta.cells.push(CellMeta {
            height_hu,
            margin_hu,
            vert_align,
            border_fill_id: cell_bf,
        });
    }
    if let Some(cnt) = count {
        meta.col_widths_hu = solve_col_widths(cnt, &spans, meta.table_width_hu);
    }
    meta
}

// Preserve a supplied HWPX dimension when only the other extent is absent.
fn picture_size(width: usize, height: usize, w: u32, h: u32) -> (usize, usize) {
    let scaled = |size: usize, num: u32, den: u32| {
        let den = u64::from(den.max(1));
        ((size as u64 * u64::from(num) + den / 2) / den).clamp(1, u32::MAX as u64) as usize
    };
    match (width, height) {
        (0, 0) => (w as usize, h as usize),
        (0, y) => (scaled(y, w, h), y),
        (x, 0) => (x, scaled(x, h, w)),
        pair => pair,
    }
}

fn embed(pic: &mut Picture, bytes: &[u8], pixels: &mut u64, output: &mut usize) -> Result<()> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * MIB as u64);
    limits.max_image_width = Some(10_000);
    limits.max_image_height = Some(10_000);
    reader.limits(limits);
    let (w, h) = reader.into_dimensions()?;
    *pixels = pixels
        .checked_sub(u64::from(w) * u64::from(h))
        .ok_or(LIMIT)?;
    let png = crate::compose::normalize_png(bytes)?;
    let size = png.len().div_ceil(3) * 4;
    *output = output.checked_sub(size).ok_or(LIMIT)?;
    pic.data = STANDARD.encode(png);
    (pic.width, pic.height) = picture_size(pic.width, pic.height, w, h);
    if pic.width_hu == 0 || pic.height_hu == 0 {
        let (wh, hh) = picture_size(
            pic.width_hu,
            pic.height_hu,
            w * HU_PER_PX as u32,
            h * HU_PER_PX as u32,
        );
        pic.width_hu = wh;
        pic.height_hu = hh;
    }
    Ok(())
}

pub(super) fn read(mut file: File, text: &str) -> Result<Layout> {
    if crate::projection::kind(&mut file)? != "zip" {
        return Ok(Layout::default());
    }
    crate::text::preflight(&mut file)?;
    let mut zip = ZipArchive::new(file)?;
    let mut budget = 32 * MIB;
    let package = entry(&mut zip, "Contents/content.hpf", &mut budget, 4 * MIB)?;
    let doc = xml(&package)?;
    let mut items = HashMap::new();
    let mut refs = Vec::new();
    for group in doc.root_element().children() {
        for item in group.children().filter(Node::is_element) {
            if group.has_tag_name("manifest") && item.has_tag_name("item") {
                items.insert(
                    item.attribute("id").ok_or("id")?,
                    item.attribute("href").ok_or("href")?,
                );
            } else if group.has_tag_name("spine") && item.has_tag_name("itemref") {
                refs.push(item.attribute("idref").ok_or("idref")?)
            }
        }
    }
    let mut scan = Scan::default();
    if let Ok(header) = entry(&mut zip, "Contents/header.xml", &mut budget, 8 * MIB) {
        if let Ok(doc) = xml(&header) {
            for n in doc
                .descendants()
                .filter(|n| n.has_tag_name("numbering"))
                .take(64)
            {
                if let Some(id) = num(n, "id") {
                    let mut heads = Vec::new();
                    for h in n.children().filter(|c| c.has_tag_name("paraHead")).take(10) {
                        let level = num(h, "level").unwrap_or(0).min(10) as u8;
                        let template: String = h
                            .descendants()
                            .filter(|t| t.is_text())
                            .filter_map(|t| t.text())
                            .collect();
                        heads.push(ParaHead {
                            start: num(h, "start").unwrap_or(1),
                            level,
                            text_offset: num(h, "textOffset").unwrap_or(0).min(10_000),
                            offset_percent: h.attribute("textOffsetType") == Some("PERCENT"),
                            format: NumFormat::parse(h.attribute("numFormat")),
                            template: template.chars().take(32).collect(),
                        });
                    }
                    scan.layout.numberings.insert(id, heads);
                }
            }
            for n in doc
                .descendants()
                .filter(|n| n.has_tag_name("borderFill"))
                .take(1024)
            {
                if let Some(id) = num(n, "id").filter(|&id| id <= u16::MAX as usize) {
                    scan.layout
                        .border_fills
                        .insert(id as u16, parse_border_fill(n));
                }
            }
            for n in doc
                .descendants()
                .filter(|n| n.has_tag_name("tabPr"))
                .take(1024)
            {
                if let Some(id) = num(n, "id").filter(|&id| id <= u16::MAX as usize) {
                    let (branch, div) = if n.children().any(|c| c.has_tag_name("tabItem")) {
                        (Some(n), 2usize)
                    } else if let Some(sw) = n.children().find(|c| c.has_tag_name("switch")) {
                        if let Some(c) = sw.children().find(|c| {
                            c.has_tag_name("case")
                                && c.attributes().any(|a| a.value().contains("HwpUnitChar"))
                        }) {
                            (Some(c), 1usize)
                        } else {
                            (sw.children().find(|c| c.has_tag_name("default")), 2usize)
                        }
                    } else {
                        (Some(n), 2usize)
                    };
                    let mut stops = Vec::new();
                    if let Some(b) = branch {
                        for item in b.children().filter(|c| c.has_tag_name("tabItem")).take(64) {
                            let raw_pos = num(item, "pos").unwrap_or(0);
                            let d = if item.attribute("unit") == Some("HWPUNIT") {
                                1
                            } else {
                                div
                            };
                            let pos_hu = (raw_pos / d).min(200_000);
                            if pos_hu > 0 {
                                stops.push(TabStop {
                                    pos_hu,
                                    kind: TabKind::parse(item.attribute("type")),
                                    leader: TabLeader::parse(item.attribute("leader")),
                                });
                            }
                        }
                    }
                    stops.sort_by_key(|s| s.pos_hu);
                    if !stops.is_empty() {
                        scan.layout.tab_defs.insert(id as u16, stops);
                    }
                }
            }
            for n in doc.descendants().filter(|n| n.has_tag_name("paraPr")) {
                if let Some(id) = num(n, "id") {
                    // Direct children or <hp:default> use half-HWPUNITs (1/14400 in);
                    // <hp:case required-namespace="...HwpUnitChar"> uses exact HWPUNITs (1/7200 in).
                    let (branch_node, div) = if n.children().any(|c| c.has_tag_name("margin")) {
                        (Some(n), 2i32)
                    } else if let Some(sw) = n.children().find(|c| c.has_tag_name("switch")) {
                        if let Some(c) = sw.children().find(|c| {
                            c.has_tag_name("case")
                                && c.attributes().any(|a| a.value().contains("HwpUnitChar"))
                        }) {
                            (Some(c), 1i32)
                        } else {
                            (sw.children().find(|c| c.has_tag_name("default")), 2i32)
                        }
                    } else {
                        (Some(n), 2i32)
                    };
                    let margin_node =
                        branch_node.and_then(|b| b.children().find(|c| c.has_tag_name("margin")));
                    let m_val = |key: &str| {
                        margin_node
                            .and_then(|m| m.descendants().find(|c| c.has_tag_name(key)))
                            .and_then(|c| signed(c, "value"))
                            .unwrap_or(0)
                    };
                    let indent_hu = (m_val("intent") / div).clamp(-30_000, 30_000);
                    let left_hu = (m_val("left").max(0) as usize / div as usize).min(30_000);
                    let right_hu = (m_val("right").max(0) as usize / div as usize).min(30_000);
                    let prev_hu = (m_val("prev").max(0) as usize / div as usize).min(30_000);
                    let next_hu = (m_val("next").max(0) as usize / div as usize).min(30_000);
                    let ls_node = branch_node
                        .and_then(|b| b.children().find(|c| c.has_tag_name("lineSpacing")))
                        .or_else(|| n.descendants().find(|c| c.has_tag_name("lineSpacing")));
                    let mut line_pct = 0u16;
                    let mut line_zero = false;
                    let mut line_fixed_hu = 0u16;
                    let mut line_between_hu = 0u16;
                    if let Some(ls) = ls_node {
                        let raw = num(ls, "value").unwrap_or(0);
                        match ls.attribute("type") {
                            Some("FIXED") if raw > 0 => {
                                line_fixed_hu = (raw / div as usize).clamp(200, 20_000) as u16;
                            }
                            Some("BETWEEN_LINES") => {
                                line_between_hu = (raw / div as usize).min(20_000) as u16;
                            }
                            _ if raw == 0 => {
                                line_zero = true;
                            }
                            _ => {
                                line_pct = raw.clamp(80, 500) as u16;
                            }
                        }
                    }
                    let brk = n.children().find(|c| c.has_tag_name("breakSetting"));
                    let heading = n.children().find(|c| c.has_tag_name("heading"));
                    let heading_kind = match heading.and_then(|h| h.attribute("type")) {
                        Some("OUTLINE") => HeadingKind::Outline,
                        Some("NUMBER") => HeadingKind::Number,
                        _ => HeadingKind::None,
                    };
                    let keep_next = brk.is_some_and(|c| flag(c, "keepWithNext"))
                        || heading_kind == HeadingKind::Outline;
                    let word_break_latin =
                        brk.is_some_and(|c| c.attribute("breakLatinWord") == Some("KEEP_WORD"));
                    let word_break_non_latin =
                        brk.is_some_and(|c| c.attribute("breakNonLatinWord") == Some("BREAK_WORD"));
                    let align = Align::parse(
                        n.children()
                            .find(|c| c.has_tag_name("align"))
                            .and_then(|c| c.attribute("horizontal")),
                    );
                    scan.para_map.insert(
                        id,
                        ParaStyle {
                            indent_hu,
                            left_hu,
                            right_hu,
                            prev_hu,
                            next_hu,
                            line_pct,
                            line_zero,
                            line_fixed_hu,
                            line_between_hu,
                            align,
                            keep_next,
                            word_break_latin,
                            word_break_non_latin,
                            heading_kind,
                            heading_id: heading.and_then(|h| num(h, "idRef")).unwrap_or(0),
                            heading_level: heading.and_then(|h| num(h, "level")).unwrap_or(0).min(9)
                                as u8,
                            tab_pr_id: num(n, "tabPrIDRef").unwrap_or(0).min(u16::MAX as usize)
                                as u16,
                            condense: num(n, "condense").unwrap_or(0).min(75) as u8,
                        },
                    );
                }
            }
            let mut faces = HashMap::new();
            let mut face_ids: HashMap<String, u16> = HashMap::new();
            for group in doc.descendants().filter(|n| n.has_tag_name("fontface")) {
                let lang = match group.attribute("lang") {
                    Some("HANGUL") => 0,
                    Some("LATIN") => 1,
                    Some("HANJA") => 2,
                    Some("JAPANESE") => 3,
                    Some("OTHER") => 4,
                    Some("SYMBOL") => 5,
                    Some("USER") => 6,
                    _ => continue,
                };
                for f in group.children().filter(|c| c.has_tag_name("font")) {
                    if let (Some(id), Some(name)) = (num(f, "id"), f.attribute("face")) {
                        if name.len() <= 96
                            && !name.is_empty()
                            && name
                                .chars()
                                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
                        {
                            let slot = if let Some(&existing) = face_ids.get(name) {
                                existing
                            } else if scan.layout.faces.len() < 256 {
                                scan.layout.faces.push(name.to_string());
                                let idx = scan.layout.faces.len() as u16;
                                face_ids.insert(name.to_string(), idx);
                                idx
                            } else {
                                continue;
                            };
                            faces.insert((lang, id), slot);
                        }
                    }
                }
            }
            for n in doc.descendants().filter(|n| n.has_tag_name("charPr")) {
                if let (Some(id), Some(height)) = (num(n, "id"), num(n, "height")) {
                    let size = hu_to_px(height);
                    scan.layout.partial |= !(6..=80).contains(&size);
                    let mut style = Style::read(n, size.clamp(6, 80) as u8);
                    if let Some(r) = n.children().find(|c| c.has_tag_name("fontRef")) {
                        for (lang, attr) in SCRIPTS.into_iter().enumerate() {
                            style.faces[lang] = num(r, attr)
                                .and_then(|id| faces.get(&(lang, id)))
                                .copied()
                                .unwrap_or(0);
                        }
                    }
                    scan.sizes.insert(id, style);
                }
            }
        } else {
            scan.layout.partial = true
        }
    } else {
        scan.layout.partial = true
    }
    let mut first = None;
    for id in refs {
        let path = *items.get(id).ok_or("item")?;
        let path = if path.contains('/') {
            path.to_owned()
        } else {
            format!("Contents/{path}")
        };
        if !crate::text::section_name(&path) {
            continue;
        }
        let bytes = entry(&mut zip, &path, &mut budget, 16 * MIB)?;
        let doc = xml(&bytes)?;
        let hidden = |key| {
            doc.descendants()
                .find(|v| v.has_tag_name("visibility"))
                .is_some_and(|n| flag(n, key))
        };
        let start_num = doc
            .descendants()
            .find(|v| v.has_tag_name("startNum"))
            .and_then(|n| num(n, "page"))
            .unwrap_or(0)
            .min(65535);
        let outline_id = doc
            .descendants()
            .find(|v| v.has_tag_name("secPr"))
            .and_then(|n| num(n, "outlineShapeIDRef"))
            .unwrap_or(0);
        let footnote_line = doc
            .descendants()
            .find(|v| v.has_tag_name("footNotePr"))
            .map(|fn_pr| {
                let line = fn_pr.children().find(|c| c.has_tag_name("noteLine"));
                let sp = fn_pr.children().find(|c| c.has_tag_name("noteSpacing"));
                let enabled = line.is_some_and(|l| l.attribute("type") != Some("NONE"));
                let raw_len = line.and_then(|l| signed(l, "length")).unwrap_or(-1);
                // In HWP, noteLine length="-1" means 5cm (14173 HWPUNIT).
                let length_hu = if raw_len < 0 {
                    14_173
                } else {
                    (raw_len as usize).min(200_000)
                };
                FootNoteLine {
                    enabled,
                    length_hu,
                    below_line_hu: sp
                        .and_then(|s| num(s, "belowLine"))
                        .unwrap_or(567)
                        .min(5000),
                    above_line_hu: sp
                        .and_then(|s| num(s, "aboveLine"))
                        .unwrap_or(850)
                        .min(5000),
                    between_hu: sp
                        .and_then(|s| num(s, "betweenNotes"))
                        .unwrap_or(283)
                        .min(5000),
                }
            })
            .unwrap_or_default();
        scan.layout.decor.push(Decor {
            header: Some(DecorItem {
                hide: hidden("hideFirstHeader"),
                ..Default::default()
            }),
            footer: Some(DecorItem {
                hide: hidden("hideFirstFooter"),
                ..Default::default()
            }),
            numbering: doc
                .descendants()
                .any(|v| {
                    v.has_tag_name("pageNum")
                        && v.attribute("pos") == Some("BOTTOM_CENTER")
                        && v.attribute("formatType") == Some("DIGIT")
                })
                .then(|| (start_num, hidden("hideFirstPageNum"))),
            outline_id,
            footnote_line,
        });
        let start = scan.at;
        if first.is_some() {
            scan.layout.breaks.push((start, true));
            scan.page_seen = false;
            scan.columns = None;
        }
        scan.visit(
            doc.root_element(),
            1,
            false,
            Style::default(),
            scan.text.len(),
        )?;
        if let Some((count, gap_hu)) = scan.columns {
            let gap = hu_to_px(gap_hu);
            if (1..=6).contains(&count)
                && (96 * count).saturating_add(gap.saturating_mul(count - 1))
                    < scan
                        .layout
                        .sheet
                        .width
                        .saturating_sub(scan.layout.sheet.left + scan.layout.sheet.right)
            {
                scan.layout.sheet.columns = count;
                scan.layout.sheet.gap = gap;
                scan.layout.sheet.gap_hu = gap_hu;
            } else {
                scan.layout.partial = true
            }
        }
        if first.is_some() {
            scan.layout.sections.push((start, scan.layout.sheet));
        } else {
            first = Some(scan.layout.sheet);
        }
    }
    if scan.text != text {
        return Err("layout text mismatch".into());
    }
    let mut layout = scan.layout;
    layout.sheet = first.unwrap_or_default();
    let (mut input, mut pixels, mut output) = (32 * MIB, 40_000_000, 32 * MIB);
    for pic in &mut layout.images {
        let Some(&path) = items.get(pic.id.as_str()) else {
            continue;
        };
        if !path.strip_prefix("BinData/").is_some_and(|p| {
            !p.is_empty() && !p.contains(['/', '\\', ':']) && p != "." && p != ".."
        }) {
            continue;
        }
        if let Ok(bytes) = entry(&mut zip, path, &mut input, 12 * MIB) {
            let _ = embed(pic, &bytes, &mut pixels, &mut output);
        }
    }
    Ok(layout)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picture_dimensions_preserve_explicit_extent() {
        for k in 1..=128 {
            assert_eq!(picture_size(3 * k, 0, 300, 200), (3 * k, 2 * k));
            assert_eq!(picture_size(0, 2 * k, 300, 200), (3 * k, 2 * k));
            assert_eq!(picture_size(k, k, 300, 200), (k, k));
        }
        assert_eq!(picture_size(0, 0, 300, 200), (300, 200));
    }
    #[test]
    fn repeat_requires_enabled_contiguous_header_cells() -> Result<()> {
        for (flag, rows) in [("1", 2), ("true", 2), ("0", 0), ("false", 0)] {
            let data = format!(
                r#"<tbl repeatHeader="{flag}"><tr><tc header="1"/></tr><tr><tc header="true"/></tr><tr><tc/></tr><tr><tc header="1"/></tr></tbl>"#
            );
            assert_eq!(header_rows(xml(data.as_bytes())?.root_element()), rows);
        }
        Ok(())
    }
    #[test]
    fn parse_picture_offsets_and_sanitize_style() -> Result<()> {
        let doc=xml(br##"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:pic textWrap="BEHIND_TEXT"><p:pos treatAsChar="0" vertRelTo="PAPER" vertAlign="BOTTOM" horzRelTo="PAGE" horzAlign="CENTER" horzOffset="-750" vertOffset="1500"/></p:pic></p:run></p:p></sec>"##)?;
        let mut scan = Scan::default();
        scan.visit(doc.root_element(), 1, false, Style::default(), 0)?;
        let p = &scan.layout.images[0];
        assert!(p.overlay && p.behind && p.paper_y && p.page_x);
        assert_eq!(p.align, Some(Align::Center));
        assert_eq!((p.dx, p.dy), (-10, 20));
        assert_eq!((p.dx_hu, p.dy_hu), (-750, 1500));
        let bad = xml(br#"<charPr textColor="url(https://example.invalid)"><bold/></charPr>"#)?;
        let style = Style::read(bad.root_element(), 16);
        assert!(style.bold && style.color.is_none());
        Ok(())
    }
    #[test]
    fn parse_table_cell_heights_margins_and_vert_align() -> Result<()> {
        let doc = xml(
            br#"<tbl colCnt="2" repeatHeader="1"><pos treatAsChar="0"/><inMargin left="200" right="250" top="150" bottom="175"/><tr><tc header="1" hasMargin="0"><subList vertAlign="CENTER"/><cellAddr colAddr="0" rowAddr="0"/><cellSpan colSpan="1" rowSpan="2"/><cellSz width="15166" height="4320"/><cellMargin left="900" right="900" top="900" bottom="900"/></tc><tc header="1" hasMargin="1"><subList vertAlign="BOTTOM"/><cellAddr colAddr="1" rowAddr="0"/><cellSpan colSpan="1" rowSpan="1"/><cellSz width="7582" height="2160"/><cellMargin left="400" right="420" top="300" bottom="320"/></tc></tr></tbl>"#,
        )?;
        let meta = parse_table(doc.root_element());
        assert_eq!(meta.col_widths_hu, vec![15166, 7582]);
        assert_eq!(meta.header_rows, 1);
        assert_eq!(meta.cells.len(), 2);
        assert_eq!(meta.cells[0].height_hu, 4320);
        assert_eq!(meta.cells[0].margin_hu, [200, 250, 150, 175]);
        assert_eq!(meta.cells[0].vert_align, Align::Center);
        assert_eq!(meta.cells[1].height_hu, 2160);
        assert_eq!(meta.cells[1].margin_hu, [400, 420, 300, 320]);
        assert_eq!(meta.cells[1].vert_align, Align::Right);
        Ok(())
    }
    #[test]
    fn solve_merged_col_widths_border_fill_memo_and_org_sz() -> Result<()> {
        // Multi-row merged table with zero 1-col cells in row 0..2 (mirrors G06 pattern).
        let widths = solve_col_widths(
            4,
            &[
                (0, 2, 10_000),
                (2, 2, 20_000),
                (0, 1, 4_000),
                (1, 2, 16_000),
            ],
            30_000,
        );
        assert_eq!(widths, vec![4_000, 6_000, 10_000, 10_000]);
        let bf_doc = xml(
            br##"<borderFill id="9"><leftBorder type="NONE" width="0.1 mm" color="#000000"/><rightBorder type="SOLID" width="0.4 mm" color="#0000FF"/><topBorder type="NONE"/><bottomBorder type="SOLID" width="0.12 mm" color="#112233"/><fillBrush><winBrush faceColor="#C00000"/></fillBrush></borderFill>"##,
        )?;
        let bf = parse_border_fill(bf_doc.root_element());
        assert!(
            !bf.sides[0].visible
                && bf.sides[1].visible
                && !bf.sides[2].visible
                && bf.sides[3].visible
        );
        assert_eq!(bf.sides[1].color, 0x0000FF);
        assert_eq!(bf.fill, Some(0xC00000));
        // fieldBegin MEMO subList is hidden while sibling text remains visible, and curSz=0 falls back to orgSz.
        let sec = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:ctrl><p:fieldBegin type="MEMO"><p:subList><p:p><p:run><p:t>HIDDEN</p:t></p:run></p:p></p:subList></p:fieldBegin></p:ctrl><p:t>VISIBLE</p:t><p:pic><p:orgSz width="15000" height="7500"/><p:curSz width="0" height="0"/></p:pic></p:run></p:p></sec>"#,
        )?;
        let mut scan = Scan::default();
        scan.visit(sec.root_element(), 1, false, Style::default(), 0)?;
        assert_eq!(scan.layout.hidden.len(), 1);
        assert_eq!(scan.layout.images[0].width_hu, 15_000);
        assert_eq!(scan.layout.images[0].height_hu, 7_500);
        // M1: u32::MAX orgSz * 99 * container width 2_000_000_000 exceeds u64::MAX (~1.84e19)
        // and genuinely exercises the u128 overflow-free scaling path.
        let huge = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:container><p:orgSz width="2000000000" height="20000"/><p:pic><p:orgSz width="4294967295" height="4294967295"/><p:curSz width="0" height="0"/><p:renderingInfo><scaMatrix e1="99" e5="99"/></p:renderingInfo></p:pic></p:container></p:run></p:p></sec>"#,
        )?;
        let mut hscan = Scan::default();
        hscan.visit(huge.root_element(), 1, false, Style::default(), 0)?;
        assert_eq!(hscan.layout.images[0].width_hu, 20_000);
        assert_eq!(hscan.layout.images[0].height_hu, 20_000);
        Ok(())
    }

    #[test]
    fn parse_table_page_break_policy_and_cell_page_breaks() -> Result<()> {
        let doc = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:tbl colCnt="1" pageBreak="NONE"><p:tr><p:tc><p:subList><p:p><p:run><p:t>A</p:t></p:run></p:p><p:p pageBreak="1"><p:run><p:t>B</p:t></p:run></p:p></p:subList></p:tc></p:tr></p:tbl></p:run></p:p></sec>"#,
        )?;
        let mut scan = Scan::default();
        scan.visit(doc.root_element(), 1, false, Style::default(), 0)?;
        assert!(scan.layout.table_meta[0].page_break_none);
        assert_eq!(scan.layout.cell_page_breaks.len(), 1);
        assert!(scan.layout.cell_page_breaks[0] > 0);
        Ok(())
    }

    #[test]
    fn parse_container_picture_group_transform_no_double_offset() -> Result<()> {
        let doc = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:container>
              <p:sz width="48190" height="23541"/>
              <p:pos treatAsChar="0" vertRelTo="PARA" horzRelTo="COLUMN" vertAlign="TOP" horzAlign="LEFT"/>
              <p:pic><p:offset x="0" y="0"/><p:orgSz width="31140" height="25980"/>
                <p:renderingInfo><transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><scaMatrix e1="0.799069" e2="0" e3="0" e4="0" e5="0.90612" e6="0"/></p:renderingInfo>
              </p:pic>
              <p:pic><p:offset x="23331" y="0"/><p:orgSz width="31980" height="37800"/>
                <p:renderingInfo><transMatrix e1="1" e2="0" e3="23331" e4="0" e5="1" e6="0"/><scaMatrix e1="0.728799" e2="0" e3="1552" e4="0" e5="0.622778" e6="0"/></p:renderingInfo>
              </p:pic>
            </p:container></p:run></p:p></sec>"#,
        )?;
        let mut scan = Scan::default();
        scan.visit(doc.root_element(), 1, false, Style::default(), 0)?;
        assert_eq!(scan.layout.shapes.len(), 1);
        assert!(scan.layout.images[0].in_group && scan.layout.images[1].in_group);
        if let ShapeKind::Group { ref children } = scan.layout.shapes[0].kind {
            assert_eq!(children.len(), 2);
            assert_eq!(children[0].x_hu, 0);
            assert_eq!(children[0].width_hu, 24_883);
            assert_eq!(children[1].x_hu, 24_883);
            assert_eq!(children[1].width_hu, 23_307);
            assert_eq!(children[0].width_hu + children[1].width_hu, 48_190);
        } else {
            panic!("expected Group shape");
        }
        Ok(())
    }

    #[test]
    fn parse_line_allows_zero_height_and_rect_flowbox_with_table() -> Result<()> {
        let doc = xml(
            br##"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run>
              <p:line><p:lineShape color="#000000" width="150" style="SOLID"/><p:startPt x="0" y="0"/><p:endPt x="50624" y="0"/><p:sz width="50624" height="0"/><p:pos treatAsChar="0" vertRelTo="PAPER" horzRelTo="PAPER" vertOffset="22815" horzOffset="4302"/></p:line>
              <p:rect><p:lineShape style="NONE" width="0"/><p:drawText><p:subList><p:p><p:run><p:tbl colCnt="1"><p:tr><p:tc><p:subList><p:p><p:run><p:t>T</p:t></p:run></p:p></p:subList></p:tc></p:tr></p:tbl></p:run></p:p></p:subList></p:drawText><p:sz width="50624" height="11798"/><p:pos treatAsChar="0" vertRelTo="PAPER" horzRelTo="PAPER" vertOffset="24971" horzOffset="4302"/></p:rect>
            </p:run></p:p></sec>"##,
        )?;
        let mut scan = Scan::default();
        scan.visit(doc.root_element(), 1, false, Style::default(), 0)?;
        assert_eq!(scan.layout.shapes.len(), 2);
        assert!(matches!(scan.layout.shapes[0].kind, ShapeKind::Line { .. }));
        assert_eq!(scan.layout.shapes[0].height_hu, 0);
        assert!(matches!(
            scan.layout.shapes[1].kind,
            ShapeKind::FlowBox { .. }
        ));
        Ok(())
    }

    #[test]
    fn parse_container_rejects_polygon_rotation_and_depth_over_two() -> Result<()> {
        let poly = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:container><p:sz width="5000" height="5000"/><p:polygon/></p:container></p:run></p:p></sec>"#,
        )?;
        let mut s1 = Scan::default();
        s1.visit(poly.root_element(), 1, false, Style::default(), 0)?;
        assert!(s1.layout.shapes.is_empty());

        let rot = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:container><p:rotationInfo angle="45"/><p:sz width="5000" height="5000"/><p:pic><p:orgSz width="2000" height="2000"/></p:pic></p:container></p:run></p:p></sec>"#,
        )?;
        let mut s2 = Scan::default();
        s2.visit(rot.root_element(), 1, false, Style::default(), 0)?;
        assert!(s2.layout.shapes.is_empty());
        assert!(!s2.layout.images[0].in_group);

        let deep = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:container><p:sz width="5000" height="5000"/><p:container><p:container><p:pic><p:orgSz width="1000" height="1000"/></p:pic></p:container></p:container></p:container></p:run></p:p></sec>"#,
        )?;
        let mut s3 = Scan::default();
        s3.visit(deep.root_element(), 1, false, Style::default(), 0)?;
        assert!(s3.layout.shapes.is_empty());
        assert!(!s3.layout.images[0].in_group);
        Ok(())
    }

    #[test]
    fn parse_tab_pr_switch_hwpunit_and_default_fallback() -> Result<()> {
        let hdr = xml(
            br#"<head>
              <tabPr id="2"><switch><case required-namespace="http://www.hancom.co.kr/hwpml/2016/HwpUnitChar"><tabItem pos="47984" type="RIGHT" leader="DASH" unit="HWPUNIT"/></case><default><tabItem pos="95968" type="RIGHT" leader="DASH"/></default></switch></tabPr>
              <tabPr id="3"><tabItem pos="20000" type="LEFT" leader="DOT"/></tabPr>
            </head>"#,
        )?;
        let mut defs: HashMap<u16, Vec<TabStop>> = HashMap::new();
        for n in hdr.descendants().filter(|n| n.has_tag_name("tabPr")) {
            let id = num(n, "id").unwrap() as u16;
            let (branch, div) = if n.children().any(|c| c.has_tag_name("tabItem")) {
                (Some(n), 2usize)
            } else if let Some(sw) = n.children().find(|c| c.has_tag_name("switch")) {
                if let Some(c) = sw.children().find(|c| {
                    c.has_tag_name("case")
                        && c.attributes().any(|a| a.value().contains("HwpUnitChar"))
                }) {
                    (Some(c), 1usize)
                } else {
                    (sw.children().find(|c| c.has_tag_name("default")), 2usize)
                }
            } else {
                (Some(n), 2usize)
            };
            let mut stops = Vec::new();
            for item in branch
                .unwrap()
                .children()
                .filter(|c| c.has_tag_name("tabItem"))
            {
                let d = if item.attribute("unit") == Some("HWPUNIT") {
                    1
                } else {
                    div
                };
                stops.push(TabStop {
                    pos_hu: num(item, "pos").unwrap() / d,
                    kind: TabKind::parse(item.attribute("type")),
                    leader: TabLeader::parse(item.attribute("leader")),
                });
            }
            defs.insert(id, stops);
        }
        assert_eq!(defs[&2].len(), 1);
        assert_eq!(defs[&2][0].pos_hu, 47_984);
        assert_eq!(defs[&2][0].kind, TabKind::Right);
        assert_eq!(defs[&2][0].leader, TabLeader::Dash);
        assert_eq!(defs[&3][0].pos_hu, 10_000);
        assert_eq!(defs[&3][0].leader, TabLeader::Dot);
        Ok(())
    }

    #[test]
    fn parse_tab_events_preserve_offset_width_type_and_leader() -> Result<()> {
        let doc = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:t>AB<p:tab width="23336" leader="3" type="2"/>1</p:t></p:run></p:p></sec>"#,
        )?;
        let mut scan = Scan::default();
        scan.visit(doc.root_element(), 1, false, Style::default(), 0)?;
        assert_eq!(scan.layout.tab_events.len(), 1);
        let ev = scan.layout.tab_events[0];
        assert_eq!(ev.offset, 2);
        assert_eq!(ev.width_hu, 23_336);
        assert_eq!(ev.kind, Some(TabKind::Right));
        assert_eq!(ev.leader, TabLeader::Dash);
        // Omitted `type` on <hp:tab> leaves `kind` as None so paragraph tabPr stop kind is inherited.
        let doc2 = xml(
            br#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run><p:t>A<p:tab width="5000" leader="3"/>1</p:t></p:run></p:p></sec>"#,
        )?;
        let mut scan2 = Scan::default();
        scan2.visit(doc2.root_element(), 1, false, Style::default(), 0)?;
        assert_eq!(scan2.layout.tab_events[0].kind, None);
        // Shape total cap (2048) counts group children, not just top-level containers.
        let mut many = String::from(
            r#"<sec xmlns:p="http://www.hancom.co.kr/hwpml/2011/paragraph"><p:p><p:run>"#,
        );
        for _ in 0..50 {
            many.push_str(r#"<p:container><p:sz width="1000" height="1000"/>"#);
            for _ in 0..50 {
                many.push_str(r##"<p:rect><p:orgSz width="100" height="100"/><p:lineShape style="SOLID" width="75" color="#000000"/></p:rect>"##);
            }
            many.push_str("</p:container>");
        }
        many.push_str("</p:run></p:p></sec>");
        let mdoc = xml(many.as_bytes())?;
        let mut mscan = Scan::default();
        mscan.visit(mdoc.root_element(), 1, false, Style::default(), 0)?;
        // Each container costs 1 + 50 = 51 -> at most 2048 / 51 = 40 containers admitted.
        assert_eq!(mscan.layout.shapes.len(), 40);
        assert!(mscan.total_shapes <= 2048);
        Ok(())
    }
}
