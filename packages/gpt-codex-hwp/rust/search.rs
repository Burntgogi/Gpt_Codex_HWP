//! The native and Wasm adapters use the same UTF-16 automaton.
//! Keep at most one input block plus enough context for a pending first hit.
use super::Result;
use std::io::{self, Write};
include!("matcher.rs");

const SIDE: usize = 96;
const HISTORY: usize = LENGTH + 2 * SIDE + 2;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
struct Answer {
    query: String,
    match_count: u32,
    excerpt: String,
}

pub struct Search {
    core: Box<Matcher>,
    ids: Vec<usize>,
    answers: Vec<Answer>,
    pending: Vec<usize>,
    used: usize,
    window: Vec<u16>,
}

pub(crate) fn boundary(s: &[u16], at: usize) -> usize {
    if at > 0 && at < s.len() && (0xdc00..0xe000).contains(&s[at]) {
        at - 1
    } else {
        at
    }
}

impl Search {
    pub fn new(queries: Vec<String>) -> Result<Self> {
        if !(1..=TERMS).contains(&queries.len()) {
            return Err("query count".into());
        }
        let mut core = Box::new(INITIAL);
        let mut ids = Vec::new();
        let mut answers = Vec::new();
        for query in queries {
            let n = query.encode_utf16().count();
            if query.trim().is_empty() || n > LENGTH {
                return Err("query".into());
            }
            for (slot, c) in core.block.iter_mut().zip(query.encode_utf16()) {
                *slot = c
            }
            let id = core.add(n) as usize;
            if id == 0 {
                return Err("matcher".into());
            }
            ids.push(id);
            answers.push(Answer {
                query,
                match_count: 0,
                excerpt: String::new(),
            });
        }
        core.build();
        Ok(Self {
            core,
            ids,
            pending: (0..answers.len()).collect(),
            answers,
            used: 0,
            window: Vec::with_capacity(BLOCK + HISTORY),
        })
    }
    fn commit(&mut self, last: bool) {
        let base = self.core.position as usize - self.window.len();
        self.core.scan(self.used);
        if !self.pending.is_empty() {
            self.window.extend_from_slice(&self.core.block[..self.used]);
            let data = &self.window;
            self.pending.retain(|&i| {
                let hit = self.core.hits[self.ids[i]];
                if hit.count == 0 {
                    return true;
                }
                let pos = hit.first as usize - base;
                let end = pos + hit.width as usize + SIDE;
                if !last && end >= data.len() {
                    return true;
                }
                let from = boundary(data, pos.saturating_sub(SIDE));
                let to = boundary(data, end.min(data.len()));
                let context =
                    String::from_utf16(&data[from..to]).expect("UTF-16 scalar boundaries");
                self.answers[i].excerpt = format!("[{}] {context}", hit.first);
                false
            });
            let remove = self.window.len().saturating_sub(HISTORY);
            self.window.drain(..remove);
        }
        self.used = 0;
    }
    fn finish(mut self) -> Response {
        self.commit(true);
        for (a, id) in self.answers.iter_mut().zip(self.ids) {
            a.match_count = self.core.hits[id].count;
        }
        Response {
            units: self.core.position,
            results: self.answers,
        }
    }
    fn push(&mut self, text: &str) {
        for unit in text.encode_utf16() {
            if self.used == BLOCK {
                self.commit(false)
            }
            self.core.block[self.used] = unit;
            self.used += 1;
        }
    }
}

#[path = "short.rs"]
mod short;
use super::ranges::{Range, Windows};
pub(crate) use short::units;

#[derive(Debug, PartialEq, serde::Serialize)]
struct Response {
    units: u32,
    results: Vec<Answer>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default)]
    search_from: usize,
    queries: Option<Vec<String>>,
    ranges: Option<Vec<Range>>,
    #[serde(default)]
    structure: bool,
}

impl Request {
    pub(super) fn with_default_range(mut self) -> Self {
        if self.ranges.is_none() && self.queries.is_none() {
            self.ranges = Some(vec![Range {
                offset: 0,
                limit: 64000,
            }]);
        }
        self
    }
}

enum Terms {
    Few(short::Short),
    Many(Search),
}
pub(super) struct Projection {
    search_from: usize,
    skipped: usize,
    terms: Option<Terms>,
    windows: Option<Windows>,
}

impl Projection {
    // A suffix search needs only blocks at or after the requested offset.
    pub(super) fn next(&self) -> usize {
        if self.terms.is_some() {
            self.windows
                .as_ref()
                .map_or(self.search_from, |w| w.next().min(self.search_from))
        } else {
            self.windows.as_ref().map_or(0, Windows::next)
        }
    }
    fn advance_search(&mut self, end: usize) {
        self.skipped = end;
        match &mut self.terms {
            Some(Terms::Few(s)) => s.units = end,
            Some(Terms::Many(s)) => s.core.position = end as u32,
            None => {}
        }
    }
    pub(super) fn skip_to(&mut self, end: usize) {
        if self.terms.is_some() {
            self.advance_search(end)
        }
        if let Some(w) = &mut self.windows {
            w.skip_to(end)
        }
    }
    pub(super) fn push_block(&mut self, mut block: &str, mut width: Option<usize>) {
        if let Some(w) = &mut self.windows {
            w.push_block(block, width)
        }
        if self.skipped < self.search_from {
            let end = self.skipped + width.unwrap_or_else(|| units(block));
            if end <= self.search_from {
                self.advance_search(end);
                return;
            }
            let mut start = self.skipped;
            // A cursor inside an astral scalar resumes after the scalar.
            while start < self.search_from {
                let ch = block.chars().next().unwrap();
                start += ch.len_utf16();
                block = &block[ch.len_utf8()..];
            }
            self.advance_search(start);
            width = Some(end - start);
        }
        match &mut self.terms {
            Some(Terms::Few(s)) => s.push_block(block, width),
            Some(Terms::Many(s)) => s.push(block),
            None => {}
        }
    }
}

impl Write for Projection {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut text = simdutf8::basic::from_utf8(bytes).map_err(io::Error::other)?;
        while !text.is_empty() {
            let n = text.floor_char_boundary(text.len().min(65536));
            self.push_block(&text[..n], None);
            text = &text[n..];
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn run(file: std::fs::File, request: Request, out: impl Write) -> Result<()> {
    project(request, out, None, |p, o| super::read_document(file, p, o))
}

// One bounded set of literal answers per immutable index. A miss scans
// only new terms. Hits still participate in order and duplicate restoration.
#[derive(Default)]
pub(super) struct History {
    outline: super::structure::Outline,
    entries: std::collections::HashMap<String, Answer>,
    units: u32,
}

pub(super) fn project(
    mut request: Request,
    out: impl Write,
    mut history: Option<&mut History>,
    fill: impl FnOnce(&mut Projection, &mut super::structure::Outline) -> Result<()>,
) -> Result<()> {
    let mut requested = None;
    if request.search_from > i32::MAX as usize
        || (request.search_from != 0 && request.queries.is_none())
    {
        return Err("search cursor".into());
    }
    if let (Some(cache), Some(queries)) = (
        history.as_ref().filter(|_| request.search_from == 0),
        request.queries.as_mut(),
    ) {
        if !(1..=TERMS).contains(&queries.len()) {
            return Err("query count".into());
        }
        let mut seen = std::collections::HashSet::new();
        let missing = queries
            .iter()
            .filter(|q| !cache.entries.contains_key(*q) && seen.insert(*q))
            .cloned()
            .collect::<Vec<_>>();
        requested = request.queries.take();
        if !missing.is_empty() {
            request.queries = Some(missing)
        }
    }
    let windows = request.ranges.map(Windows::new).transpose()?;
    let terms = match request.queries {
        Some(q) if (1..=8).contains(&q.len()) => Some(Terms::Few(short::Short::new(q)?)),
        Some(q) => Some(Terms::Many(Search::new(q)?)),
        None if windows.is_some() || requested.is_some() => None,
        None => return Err("empty request".into()),
    };
    let mut projection = Projection {
        terms,
        windows,
        search_from: request.search_from,
        skipped: 0,
    };
    let mut local = super::structure::Outline::default();
    let persistent = history.is_some();
    let outline = history
        .as_deref_mut()
        .map(|h| &mut h.outline)
        .unwrap_or(&mut local);
    outline.collect = request.structure || persistent;
    if projection.terms.is_some() || projection.windows.is_some() {
        fill(&mut projection, outline)?;
    }
    let mut answers = projection.terms.map(|t| match t {
        Terms::Few(s) => s.finish(),
        Terms::Many(s) => s.finish(),
    });
    if let (Some(cache), Some(queries)) = (history.as_deref_mut(), requested) {
        if let Some(scanned) = answers.take() {
            cache.units = scanned.units;
            if cache.entries.len() + scanned.results.len() > TERMS {
                cache.entries.retain(|q, _| queries.contains(q));
            }
            for hit in scanned.results {
                cache.entries.insert(hit.query.clone(), hit);
            }
        }
        let results = queries
            .iter()
            .map(|q| cache.entries.get(q).cloned().ok_or("missing result"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        answers = Some(Response {
            units: cache.units,
            results,
        });
    }
    let mut page = if let Some(w) = projection.windows {
        let mut page = w.finish()?;
        if let Some(response) = answers {
            if page["units"] != response.units {
                return Err("projection length".into());
            }
            page["results"] = serde_json::to_value(response.results)?;
        }
        page
    } else {
        serde_json::to_value(answers.ok_or("empty result")?)?
    };
    history
        .map(|h| &h.outline)
        .unwrap_or(&local)
        .annotate(&mut page, request.structure);
    serde_json::to_writer(out, &page)?;
    Ok(())
}

#[test]
fn all_block_edges() {
    for delta in 0..=HISTORY {
        let prefix = "가".repeat(BLOCK - delta);
        let q = "😀".repeat(64);
        let text = format!("{prefix}{q}{}나", "🌙".repeat(60));
        let mut search = Search::new(vec![q.clone(), "나".into(), q.clone()]).unwrap();
        search.push(&text);
        let v = serde_json::to_value(search.finish()).unwrap();
        let answers = &v["results"];
        assert_eq!(answers[0], answers[2]);
        assert_eq!(answers[0]["match_count"], 1);
        assert_eq!(
            answers[0]["excerpt"],
            format!(
                "[{}] {}{q}{}",
                prefix.chars().count(),
                "가".repeat(96),
                "🌙".repeat(48)
            )
        );
    }
}

#[test]
fn cached_and_fresh_queries_agree_after_eviction() -> Result<()> {
    let text = "😀한글 가나다 12345 ".repeat(6000);
    let mut cache = History::default();
    for round in 0..12 {
        let mut terms = vec!["한글".to_string(), "😀한글".to_string(), "한글".to_string()];
        terms.extend((0..177).map(|i| format!("{} ", i + round * 91)));
        if round % 2 == 1 {
            terms.reverse()
        }
        let mut request = serde_json::json!({"queries":terms});
        let mut expected = Vec::new();
        project(
            serde_json::from_value(request.clone())?,
            &mut expected,
            None,
            |p, _| {
                p.write_all(text.as_bytes())?;
                Ok(())
            },
        )?;
        let mut actual = Vec::new();
        project(
            serde_json::from_value(request.clone())?,
            &mut actual,
            Some(&mut cache),
            |p, _| {
                p.write_all(text.as_bytes())?;
                Ok(())
            },
        )?;
        assert_eq!(actual, expected);
        assert!(cache.entries.len() <= TERMS);
        actual.clear();
        project(
            serde_json::from_value(request.clone())?,
            &mut actual,
            Some(&mut cache),
            |_, _| panic!("cache hit scanned text"),
        )?;
        assert_eq!(actual, expected);
        request["ranges"] = serde_json::json!([{"offset":4000,"limit":403}]);
        project(
            serde_json::from_value(request)?,
            std::io::sink(),
            Some(&mut cache),
            |p, _| {
                assert_eq!(p.next(), 4000);
                p.write_all(text.as_bytes())?;
                Ok(())
            },
        )?;
    }
    Ok(())
}
