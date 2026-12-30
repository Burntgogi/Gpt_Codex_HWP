//! Place cells in the first free column. Covered positions are omitted.
use crate::{Result, MIB};
use quick_xml::escape::escape;
use serde_json::Value;
use std::fmt::Write;

struct Cell<'a> {
    text: &'a str,
    col: usize,
    end: usize,
    bottom: usize,
}
fn number(v: Option<&Value>, default: usize) -> Result<usize> {
    match v {
        None => Ok(default),
        Some(value) => Ok(value.as_u64().ok_or("table integer")?.try_into()?),
    }
}

pub(crate) fn merged_table(spec: &Value, width: u32, id: u32) -> Result<(String, u32)> {
    let rows = spec["rows"].as_array().ok_or("table rows")?;
    let count = rows.len();
    if !(1..=65535).contains(&count) {
        return Err("table row count".into());
    }
    let mut grid = Vec::new();
    let mut occupied = [0usize; 64];
    let mut cols = 0;
    let mut headers = number(spec.get("header_rows"), 1)?;
    if headers > count {
        return Err("header rows".into());
    }
    let mut text_bytes = 0;
    for (r, row) in rows.iter().enumerate() {
        let mut cells = Vec::new();
        let mut col = 0;
        for value in row.as_array().ok_or("table row")? {
            while col < 64 && occupied[col] > r {
                col += 1
            }
            let text = value
                .as_str()
                .or_else(|| value["text"].as_str())
                .ok_or("cell text")?;
            text_bytes += text.len();
            if text.len()>16384 || text_bytes>8*MIB || text.chars().any(|c|matches!(c,'\u{0}'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{fffe}'|'\u{ffff}')){
                return Err("invalid cell text".into())
            }
            let w = number(value.get("col_span"), 1)?;
            let h = number(value.get("row_span"), 1)?;
            if w == 0
                || h == 0
                || w > 64 - col
                || h > count - r
                || occupied[col..col + w].iter().any(|&end| end > r)
            {
                return Err("table span".into());
            }
            let bottom = r + h;
            if r < headers && bottom > headers {
                if spec.get("header_rows").is_some() {
                    return Err("span across header boundary".into());
                }
                headers = bottom;
            }
            occupied[col..col + w].fill(bottom);
            cells.push(Cell {
                text,
                col,
                end: col + w,
                bottom,
            });
            col += w;
        }
        if r == 0 {
            cols = col
        }
        if cols == 0
            || count * cols > 100000
            || col > cols
            || occupied[..cols].iter().any(|&end| end <= r)
        {
            return Err("incomplete table grid".into());
        }
        grid.push(cells);
    }
    let weights = match spec.get("widths") {
        Some(v) => v
            .as_array()
            .ok_or("column widths")?
            .iter()
            .map(|v| v.as_f64().filter(|&w| w > 0.0).ok_or("column width"))
            .collect::<std::result::Result<Vec<_>, _>>()?,
        None => vec![1.; cols],
    };
    let sum = weights.iter().sum::<f64>();
    if weights.len() != cols || !sum.is_finite() {
        return Err("column widths".into());
    }
    let mut edges = vec![0];
    let mut accumulated = 0.;
    for weight in weights {
        accumulated += weight;
        let edge = (accumulated / sum * f64::from(width)).round() as u32;
        if edge.saturating_sub(*edges.last().unwrap()) < 1400 {
            return Err("narrow column".into());
        }
        edges.push(edge);
    }

    // Prefix heights guarantee that even a span crossing multiple rows
    // gets its full text height without expanding every row in the span.
    let mut y = vec![0u32; count + 1];
    for (r, row) in grid.iter().enumerate() {
        y[r + 1] = y[r + 1].max(y[r].checked_add(2160).ok_or("table height")?);
        for cell in row {
            let capacity = (edges[cell.end] - edges[cell.col] - 400) / 1000;
            let lines = cell
                .text
                .split('\n')
                .map(|line| (line.chars().count() as u32).max(1).div_ceil(capacity))
                .sum::<u32>();
            let height = lines * 1600 + 560;
            y[cell.bottom] = y[cell.bottom].max(y[r].checked_add(height).ok_or("cell height")?);
        }
    }
    let total = y[count];
    let repeat = u8::from(
        headers > 0
            && spec
                .get("repeat_header")
                .map(|v| v.as_bool().ok_or("repeat_header"))
                .transpose()?
                .unwrap_or(true),
    );
    let mut xml = format!(
        r#"<hp:tbl id="{id}" zOrder="0" numberingType="TABLE" pageBreak="CELL" repeatHeader="{repeat}" rowCnt="{count}" colCnt="{cols}" cellSpacing="0" borderFillIDRef="2" noShading="0"><hp:sz width="{width}" widthRelTo="ABSOLUTE" height="{total}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="0" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="200" right="200" top="200" bottom="200"/>"#
    );
    for (r, row) in grid.iter().enumerate() {
        xml.push_str("<hp:tr>");
        let header = u8::from(r < headers);
        for cell in row {
            let c = cell.col;
            let w = edges[cell.end] - edges[c];
            let h = y[cell.bottom] - y[r];
            let cs = cell.end - c;
            let rs = cell.bottom - r;
            write!(
                xml,
                r#"<hp:tc name="" header="{header}" hasMargin="0" protect="0" editable="1" dirty="0" borderFillIDRef="2"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"#
            )?;
            for line in cell.text.split('\n') {
                if xml.len() > 64 * MIB {
                    return Err("table XML limit".into());
                }
                write!(
                    xml,
                    r#"<hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="{header}"><hp:t>{}</hp:t></hp:run></hp:p>"#,
                    escape(line.trim_end_matches('\r'))
                )?;
            }
            write!(
                xml,
                r#"</hp:subList><hp:cellAddr colAddr="{c}" rowAddr="{r}"/><hp:cellSpan colSpan="{cs}" rowSpan="{rs}"/><hp:cellSz width="{w}" height="{h}"/><hp:cellMargin left="200" right="200" top="200" bottom="200"/></hp:tc>"#
            )?;
        }
        xml.push_str("</hp:tr>");
    }
    xml.push_str("</hp:tbl>");
    Ok((xml, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn grouped_headers_and_weighted_widths() -> Result<()> {
        let (xml, height) = merged_table(
            &json!({"rows":[[{"text":"A&B","row_span":2},{"text":"기간","col_span":2}],["전","후"],["가","나","다"]],"widths":[1,2,2]}),
            20001,
            7,
        )?;
        assert_eq!(height, 6480);
        assert!(xml.contains("A&amp;B"));
        assert!(xml.contains(r#"width="16001" height="2160""#));
        assert!(xml.contains(r#"width="4000" height="4320""#));
        assert_eq!(xml.matches(r#"header="1""#).count(), 4);
        assert_eq!(xml.matches("<hp:tc ").count(), 7);
        assert!(!xml.contains(r#"colAddr="0" rowAddr="1""#));
        Ok(())
    }
    #[test]
    fn invalid_grids() {
        for rows in [
            json!([["a"], []]),
            json!([[{"text":"a","row_span":2}]]),
            json!([["a",{"text":"b","row_span":2}],[{"text":"c","col_span":2}]]),
            json!([[{"text":"a","row_span":0}]]),
        ] {
            assert!(merged_table(&json!({"rows":rows}), 20000, 1).is_err());
        }
    }
}
