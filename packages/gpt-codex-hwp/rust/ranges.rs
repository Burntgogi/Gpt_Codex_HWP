//! Extract many independent UTF-16 windows in a single decode, preserving
//! caller order. UTF-8 chunks never split a scalar, even at the block edge.
use super::{search, Result};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub offset: usize,
    pub limit: usize,
}
pub(super) struct Windows {
    spans: Vec<Range>,
    collected: Vec<Vec<u16>>,
    buf: Vec<u16>,
    units: usize,
    next: usize,
}

impl Windows {
    pub(super) fn new(spans: Vec<Range>) -> Result<Self> {
        if !(1..=256).contains(&spans.len())
            || spans
                .iter()
                .any(|s| s.offset > i32::MAX as usize || !(2..=64000).contains(&s.limit))
            || spans.iter().map(|s| s.limit).sum::<usize>() > 64000
        {
            return Err("range".into());
        }
        let next = spans.iter().map(|s| s.offset).min().ok_or("offset")?;
        Ok(Self {
            collected: vec![Vec::new(); spans.len()],
            spans,
            units: 0,
            next,
            buf: Vec::new(),
        })
    }
    pub(super) fn next(&self) -> usize {
        self.next
    }
    pub(super) fn skip_to(&mut self, end: usize) {
        debug_assert!(self.units <= end && end <= self.next);
        self.units = end;
    }
    pub(super) fn push_block(&mut self, s: &str, width: Option<usize>) {
        if self.units + width.unwrap_or(s.len()) <= self.next {
            self.units += width.unwrap_or_else(|| search::units(s));
            return;
        }
        self.buf.clear();
        self.buf.extend(s.encode_utf16());
        let end = self.units + self.buf.len();
        self.next = usize::MAX;
        for (span, out) in self.spans.iter_mut().zip(&mut self.collected) {
            if span.offset >= end {
                self.next = self.next.min(span.offset);
                continue;
            }
            if span.offset + span.limit <= self.units {
                continue;
            }
            let start = search::boundary(&self.buf, span.offset.saturating_sub(self.units));
            span.offset = span.offset.min(self.units + start);
            let stop =
                search::boundary(&self.buf, (span.offset + span.limit).min(end) - self.units);
            out.extend_from_slice(&self.buf[start..stop]);
            if span.offset + span.limit > end {
                self.next = self.next.min(end)
            }
        }
        self.units = end;
    }
    pub(super) fn finish(self) -> Result<serde_json::Value> {
        let mut values = Vec::new();
        for (span, out) in self.spans.iter().zip(self.collected) {
            let mut v = serde_json::json!({"offset":span.offset,"text":String::from_utf16(&out)?});
            let next = span.offset + out.len();
            if next < self.units {
                v["next_offset"] = next.into()
            }
            values.push(v);
        }
        Ok(serde_json::json!({"units":self.units,"ranges":values}))
    }
}

#[test]
fn all_splits_and_offsets() {
    let data = "가😀a🧭한글🦊나";
    let text = data.encode_utf16().collect::<Vec<_>>();
    for (cut, _) in data.char_indices() {
        for limit in 2..=text.len() + 2 {
            let spans = (0..=text.len() + 2)
                .rev()
                .map(|offset| Range { offset, limit })
                .collect();
            let mut w = Windows::new(spans).unwrap();
            w.push_block(&data[..cut], None);
            w.push_block(&data[cut..], None);
            let result = w.finish().unwrap();
            for (i, r) in result["ranges"].as_array().unwrap().iter().enumerate() {
                let mut start = text.len() + 2 - i;
                if start < text.len() && (0xdc00..0xe000).contains(&text[start]) {
                    start -= 1
                }
                assert_eq!(r["offset"], start);
                let mut expected = String::new();
                for c in data.chars().skip_while({
                    let mut pos = 0;
                    move |c| {
                        pos += c.len_utf16();
                        pos <= start
                    }
                }) {
                    if expected.encode_utf16().count() + c.len_utf16() > limit {
                        break;
                    }
                    expected.push(c);
                }
                assert_eq!(r["text"], expected);
            }
        }
    }
}
