//! Literal search for a few terms directly on UTF-8. No document-wide
//! UTF-16 conversion. Only the first excerpt needs decoded boundaries.
use super::{Answer, Result, LENGTH, SIDE};
use memchr::memmem::Finder;

struct Term {
    finder: Finder<'static>,
    cursor: usize,
    answer: Answer,
}

pub(super) struct Short {
    terms: Vec<Term>,
    buffer: String,
    buffered_units: Option<usize>,
    pub(super) units: usize,
}

// Every non-continuation byte starts one code point. Four-byte scalars
// occupy a second UTF-16 unit. The input has already been UTF-8 validated.
pub(crate) fn units(s: &str) -> usize {
    if s.is_ascii() {
        return s.len();
    }
    s.as_bytes()
        .chunks(65536)
        .map(|part| {
            part.iter()
                .map(|&b| u32::from((b as i8) >= -64) + u32::from(b >= 240))
                .sum::<u32>() as usize
        })
        .sum()
}

fn excerpt(s: &str, at: usize, end: usize, base: usize) -> String {
    let mut from = at;
    let mut before = 0;
    for c in s[..at].chars().rev() {
        from -= c.len_utf8();
        before += c.len_utf16();
        if before >= SIDE {
            break;
        }
    }
    let mut to = end;
    let mut after = 0;
    for c in s[end..].chars() {
        after += c.len_utf16();
        if after > SIDE {
            break;
        }
        to += c.len_utf8();
    }
    format!("[{}] {}", base + units(&s[..at]), &s[from..to])
}
impl Short {
    pub(super) fn new(queries: Vec<String>) -> Result<Self> {
        let mut terms = Vec::new();
        for query in queries {
            if query.trim().is_empty() || units(&query) > LENGTH {
                return Err("query".into());
            }
            terms.push(Term {
                finder: Finder::new(query.as_bytes()).into_owned(),
                cursor: 0,
                answer: Answer {
                    query,
                    match_count: 0,
                    excerpt: String::new(),
                },
            });
        }
        Ok(Self {
            terms,
            buffer: String::with_capacity(132 * 1024),
            units: 0,
            buffered_units: Some(0),
        })
    }
    fn scan(&mut self, last: bool) {
        let text = &self.buffer;
        // A UTF-16 unit costs at most three UTF-8 bytes. Postpone starts
        // until even the longest term and its following context fit.
        let stop = if last {
            text.len()
        } else {
            text.len().saturating_sub(3 * (LENGTH + SIDE + 1))
        };
        let drop = if last {
            stop
        } else {
            text.floor_char_boundary(stop.saturating_sub(3 * (SIDE + 1)))
        };
        for term in &mut self.terms {
            let start = term.cursor;
            for pos in term.finder.find_iter(&text.as_bytes()[start..]) {
                let at = start + pos;
                if at >= stop {
                    break;
                }
                term.cursor = at + term.answer.query.len();
                if term.answer.match_count == 0 {
                    term.answer.excerpt = excerpt(text, at, term.cursor, self.units);
                }
                term.answer.match_count += 1;
            }
            term.cursor = term.cursor.max(stop) - drop;
        }
        // Indexed blocks already carry a verified UTF-16 width. Count just
        // the overlap retained for the next scan, including at scalar seams.
        if let Some(total) = self.buffered_units {
            let retained = units(&text[drop..]);
            self.units += total - retained;
            self.buffered_units = Some(retained);
        } else {
            self.units += units(&text[..drop]);
        }
        self.buffer.drain(..drop);
    }
    pub(super) fn push_block(&mut self, text: &str, width: Option<usize>) {
        self.buffered_units = self.buffered_units.zip(width).map(|(a, b)| a + b);
        self.buffer.push_str(text);
        if self.buffer.len() >= 65536 {
            self.scan(false)
        }
    }
    pub(super) fn finish(mut self) -> super::Response {
        self.scan(true);
        super::Response {
            units: self.units as u32,
            results: self.terms.into_iter().map(|t| t.answer).collect(),
        }
    }
}

#[test]
fn both_searchers_agree_on_arbitrary_splits() {
    for i in 0..128 {
        let text = format!(
            "{}{}{}{}{}",
            "x".repeat(64460 + 11 * i),
            "한😀".repeat(90),
            "가".repeat(900),
            "🧭".repeat(220),
            "끝"
        );
        let terms = [
            "한😀",
            "가가가",
            "🧭",
            "🧭끝",
            "가🧭",
            "끝",
            "없는 말",
            "한😀",
        ]
        .map(str::to_owned)
        .to_vec();
        let mut small = Short::new(terms.clone()).unwrap();
        let mut many = super::Search::new(terms).unwrap();
        for chunk in text.as_bytes().chunks(512).take(125) {
            let s = std::str::from_utf8(chunk).unwrap();
            small.push_block(s, None);
            many.push(s);
        }
        small.push_block(&text[64000..], None);
        many.push(&text[64000..]);
        assert_eq!(small.finish(), many.finish());
    }
}
