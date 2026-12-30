//! Document-wide, bounded annotations. Coordinates always refer to the original
//! plain text, including paragraph separators. No placeholders are injected.
use super::search::units;
use quick_xml::events::BytesStart;
use serde::Serialize;

#[derive(Default, Serialize)]
pub struct Counts {
    tables: usize,
    cells: usize,
    pictures: usize,
    equations: usize,
}
#[derive(Default, Serialize)]
struct Table {
    offset: usize,
    end: usize,
    rows: Option<u32>,
    cols: Option<u32>,
    cells: Vec<Cell>,
}
#[derive(Default, Serialize)]
struct Cell {
    offset: usize,
    end: usize,
    row: Option<u32>,
    col: Option<u32>,
    row_span: Option<u32>,
    col_span: Option<u32>,
}
#[derive(Default, Serialize)]
struct Equation {
    offset: usize,
    script: String,
    truncated: bool,
}
#[derive(Default, Serialize)]
pub struct Outline {
    #[serde(skip)]
    pub render: Option<crate::projection::Render>,
    #[serde(skip)]
    pub styles: Option<Box<crate::typography::Scan>>,
    pub available: bool,
    pub counts: Counts,
    tables: Vec<Table>,
    pictures: Vec<usize>,
    equations: Vec<Equation>,
    truncated: bool,
    #[serde(skip)]
    pub collect: bool,
    #[serde(skip)]
    stack: Vec<Option<usize>>,
    #[serde(skip)]
    equation: Option<usize>,
    #[serde(skip)]
    pub script: bool,
    #[serde(skip)]
    script_bytes: usize,
    #[serde(skip)]
    base: usize,
    #[serde(skip)]
    counted: usize,
}

fn number(e: &BytesStart<'_>, name: &[u8]) -> Option<u32> {
    let a = e.try_get_attribute(name).ok()??;
    std::str::from_utf8(&a.value).ok()?.parse().ok()
}
impl Outline {
    pub fn annotate(&self, page: &mut serde_json::Value, requested: bool) {
        if requested {
            page["structure"] = serde_json::to_value(self).expect("serializable structure");
        }
        if self.counts.tables + self.counts.equations + self.counts.pictures != 0 {
            page["omitted"] = serde_json::to_value(&self.counts).expect("serializable counts");
        }
    }
    // Count only bytes added since the previous anchor, including across flushes.
    fn position(&mut self, s: &str) -> usize {
        self.base += units(&s[self.counted..]);
        self.counted = s.len();
        self.base
    }
    pub fn flush(&mut self, s: &str, cut: usize) {
        if self.collect {
            self.position(s);
            self.counted -= cut;
        }
    }
    pub fn incomplete(&mut self) {
        self.truncated = true
    }
    pub fn table(&mut self, offset: usize, rows: Option<u32>, cols: Option<u32>) {
        self.counts.tables += 1;
        if !self.collect {
            return;
        }
        let slot = if self.tables.len() < 1024 {
            self.tables.push(Table {
                offset,
                rows,
                cols,
                ..Default::default()
            });
            Some(self.tables.len() - 1)
        } else {
            self.truncated = true;
            None
        };
        self.stack.push(slot);
    }
    pub fn cell(&mut self, offset: usize, coords: Option<[u32; 4]>) {
        self.counts.cells += 1;
        if !self.collect {
            return;
        }
        if self.counts.cells > 16_384 {
            self.truncated = true;
            return;
        }
        if let Some(&Some(i)) = self.stack.last() {
            let [col, row, col_span, row_span] = coords.map(|v| v.map(Some)).unwrap_or([None; 4]);
            self.tables[i].cells.push(Cell {
                offset,
                row,
                col,
                row_span,
                col_span,
                ..Default::default()
            });
        }
    }
    pub fn finish_table(&mut self, end: usize) {
        if let Some(Some(i)) = self.stack.pop() {
            self.tables[i].end = end
        }
    }
    pub fn finish_cell(&mut self, end: usize) {
        if let Some(&Some(i)) = self.stack.last() {
            if let Some(cell) = self.tables[i].cells.last_mut() {
                if cell.end == 0 {
                    cell.end = end
                }
            }
        }
    }
    pub fn picture(&mut self, offset: usize) {
        self.counts.pictures += 1;
        if self.collect && self.pictures.len() < 512 {
            self.pictures.push(offset)
        } else {
            self.truncated = true
        }
    }
    pub fn equation(&mut self, offset: usize) {
        self.counts.equations += 1;
        if self.collect && self.equations.len() < 256 {
            self.equation = Some(self.equations.len());
            self.equations.push(Equation {
                offset,
                ..Default::default()
            });
        } else {
            self.truncated = true;
            self.equation = None
        }
    }
    pub fn start(&mut self, e: &BytesStart<'_>, s: &str) {
        match e.local_name().as_ref() {
            b"tbl" => {
                let offset = if self.collect { self.position(s) } else { 0 };
                self.table(offset, number(e, b"rowCnt"), number(e, b"colCnt"));
            }
            b"tc" => {
                let offset = if self.collect { self.position(s) } else { 0 };
                self.cell(offset, None);
            }
            b"cellAddr" | b"cellSpan" if self.collect && self.counts.cells <= 16_384 => {
                if let Some(c) = self
                    .stack
                    .last()
                    .copied()
                    .flatten()
                    .and_then(|i| self.tables[i].cells.last_mut())
                {
                    if e.local_name().as_ref() == b"cellAddr" {
                        c.row = number(e, b"rowAddr");
                        c.col = number(e, b"colAddr");
                    } else {
                        c.row_span = number(e, b"rowSpan");
                        c.col_span = number(e, b"colSpan");
                    }
                }
            }
            b"pic" | b"equation" => {
                let offset = if self.collect { self.position(s) } else { 0 };
                if e.local_name().as_ref() == b"pic" {
                    self.picture(offset)
                } else {
                    self.equation(offset)
                }
            }
            b"script" if self.equation.is_some() => self.script = true,
            _ => {}
        }
    }
    pub fn end(&mut self, name: &[u8], s: &str) {
        if !self.collect {
            return;
        }
        match name {
            b"tbl" => {
                let end = self.position(s);
                self.finish_table(end)
            }
            b"tc" => {
                let end = self.position(s);
                self.finish_cell(end)
            }
            b"script" => self.script = false,
            b"equation" => {
                self.equation = None;
                self.script = false
            }
            _ => {}
        }
    }
    pub fn append(&mut self, text: &str) {
        if let Some(i) = self.equation {
            let eq = &mut self.equations[i];
            if eq.truncated {
                return;
            }
            let n = text.floor_char_boundary(
                text.len()
                    .min(2048 - eq.script.len())
                    .min(16384 - self.script_bytes),
            );
            eq.script.push_str(&text[..n]);
            self.script_bytes += n;
            if n < text.len() {
                eq.truncated = true;
                self.truncated = true
            }
        }
    }
}
