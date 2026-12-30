//! A single immutable text projection, owned by one short-lived worker.
//! The standalone server can spill overflow to an anonymous temporary file.
use super::{read_document, search, Result, MIB};
use flate2::{write::DeflateEncoder, Compression, Decompress, FlushDecompress, Status};
use std::{
    fs::File,
    io::{self, BufRead, Read, Seek, SeekFrom, Write},
};

const BLOCK: usize = 64 * 1024;
const BUDGET: usize = 64 * MIB;

// A sample can select a representation but must never determine its contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Codec {
    Raw,
    Period,
    Deflate,
}

fn period(data: &[u8]) -> Option<usize> {
    if data.len() < 256 {
        return None;
    }
    let prefix = &data[..data.len().min(8192)];
    let mut lines = memchr::memchr_iter(b'\n', prefix);
    let line = lines.next().and_then(|i| lines.next().map(|j| j - i));
    let valid = |candidate: usize| {
        candidate <= data.len() / 2 && data[candidate..] == data[..data.len() - candidate]
    };
    if let Some(n) = line.filter(|&n| valid(n)) {
        return Some(n);
    }
    // A repeated record can span several lines, or begin mid-line.
    let n = memchr::memmem::find(&prefix[1..], &prefix[..64])? + 1;
    (Some(n) != line && valid(n)).then_some(n)
}

#[derive(Clone, Copy)]
struct Layout {
    period: Option<usize>,
    width: usize,
}

impl Layout {
    fn new(s: &str) -> Self {
        let period = period(s.as_bytes());
        // The verified prefix repeats from a UTF-8 lead byte. Both the
        // complete period and the final partial prefix end on scalar edges.
        let width = match period {
            Some(n) => search::units(&s[..n]) * (s.len() / n) + search::units(&s[..s.len() % n]),
            None => search::units(s),
        };
        Self { period, width }
    }
}

// Few repeated words in disjoint windows predict poor LZ matching. Only
// standalone sessions can store raw blocks on disk. In-memory sessions
// always get a chance to fit their compressed quota.
fn sparse(data: &[u8]) -> bool {
    if data.len() < 8192 {
        return false;
    }
    let mut table = [0_u32; 512];
    let mut hits = 0;
    for start in [0, data.len() / 2, data.len() - 512] {
        for word in data[start..start + 512].chunks_exact(4) {
            let v = u32::from_le_bytes(word.try_into().unwrap());
            let slot = &mut table[(v.wrapping_mul(2654435761) >> 23) as usize];
            if *slot == v {
                hits += 1;
                if hits >= 8 {
                    return false;
                }
            }
            *slot = v;
        }
    }
    true
}

struct Block {
    codec: Codec,
    end: usize,
    raw_len: usize,
    data: Storage,
}

enum Storage {
    Memory(Box<[u8]>),
    Spill { offset: u64, len: usize },
}

#[derive(Default)]
struct Index {
    blocks: Vec<Block>,
    stored: usize,
    spill_allowed: bool,
    spill: Option<File>,
    spill_bytes: u64,
    // Equal shares bound the total index payload across all live workers.
    slots: usize,
    encoder: Option<DeflateEncoder<Vec<u8>>>,
}

impl Index {
    #[cfg(test)]
    fn push(&mut self, s: &str) -> io::Result<()> {
        self.store(s, Layout::new(s))
    }

    fn store(&mut self, s: &str, layout: Layout) -> io::Result<()> {
        let raw = s.as_bytes();
        let mut compressed = Vec::new();
        let (codec, bytes) = if let Some(n) = layout.period {
            (Codec::Period, &raw[..n])
        } else if self.spill_allowed && sparse(raw) {
            (Codec::Raw, raw)
        } else {
            let encoder = self
                .encoder
                .get_or_insert_with(|| DeflateEncoder::new(Vec::new(), Compression::fast()));
            encoder.write_all(raw)?;
            compressed = encoder.reset(Vec::new())?;
            if compressed.len() < raw.len() {
                (Codec::Deflate, compressed.as_slice())
            } else {
                (Codec::Raw, raw)
            }
        };
        if self.blocks.len() >= 32768 {
            return Err(io::Error::other("session limit"));
        }
        let fits = bytes.len() <= BUDGET / self.slots.max(1) - self.stored;
        // Keep headroom for dense blocks. A missing temp directory must
        // not prevent an otherwise memory-resident document from opening.
        let prefer_disk = self.spill_allowed
            && codec == Codec::Raw
            && self.stored >= 8 * MIB
            && self.spill_bytes + bytes.len() as u64 <= (512 * MIB) as u64;
        if prefer_disk && self.spill.is_none() && fits {
            self.spill = tempfile::tempfile().ok();
        }
        let data = if fits && (!prefer_disk || self.spill.is_none()) {
            self.stored += bytes.len();
            if codec == Codec::Deflate {
                Storage::Memory(compressed.into_boxed_slice())
            } else {
                Storage::Memory(bytes.into())
            }
        } else {
            if !self.spill_allowed || self.spill_bytes + bytes.len() as u64 > (512 * MIB) as u64 {
                return Err(io::Error::other("session limit"));
            }
            if self.spill.is_none() {
                self.spill = Some(tempfile::tempfile()?);
            }
            let offset = self.spill_bytes;
            self.spill.as_mut().unwrap().write_all(bytes)?;
            self.spill_bytes += bytes.len() as u64;
            Storage::Spill {
                offset,
                len: bytes.len(),
            }
        };
        let end = self.blocks.last().map_or(0, |b| b.end) + layout.width;
        self.blocks.push(Block {
            codec,
            end,
            raw_len: s.len(),
            data,
        });
        Ok(())
    }
    fn project(&self, target: &mut search::Projection) -> Result<()> {
        let mut rest = self.blocks.as_slice();
        let mut start = 0;
        let mut buf = Vec::new();
        let mut decoder = None;
        let mut scratch = Vec::new();
        while !rest.is_empty() {
            let next = target.next();
            let skip = if rest[0].end <= next {
                rest.partition_point(|b| b.end <= next)
            } else {
                0
            };
            if skip > 0 {
                start = rest[skip - 1].end;
                target.skip_to(start);
                rest = &rest[skip..];
            }
            let Some((block, tail)) = rest.split_first() else {
                break;
            };
            let data = match &block.data {
                Storage::Memory(bytes) => bytes.as_ref(),
                Storage::Spill { offset, len } => {
                    let mut file = self.spill.as_ref().ok_or("session data")?;
                    file.seek(SeekFrom::Start(*offset))?;
                    scratch.resize(*len, 0);
                    file.read_exact(&mut scratch)?;
                    scratch.as_slice()
                }
            };
            let raw = if block.codec == Codec::Period {
                buf.clear();
                buf.extend_from_slice(data);
                while buf.len() < block.raw_len {
                    let copy = buf.len().min(block.raw_len - buf.len());
                    buf.extend_from_within(..copy);
                }
                &buf[..]
            } else if block.codec == Codec::Raw {
                data
            } else {
                let reader = decoder.get_or_insert_with(|| Decompress::new(false));
                reader.reset(false);
                buf.resize(block.raw_len + 1, 0);
                if reader.decompress(data, &mut buf, FlushDecompress::Finish)? != Status::StreamEnd
                    || reader.total_in() != data.len() as u64
                    || reader.total_out() != block.raw_len as u64
                {
                    return Err("session data".into());
                }
                &buf[..block.raw_len]
            };
            let text = simdutf8::basic::from_utf8(raw).map_err(io::Error::other)?;
            target.push_block(text, Some(block.end - start));
            start = block.end;
            rest = tail;
        }
        Ok(())
    }
}

// Keep the parser on the caller thread. A large file can overlap decoding
// with compression. Only one consumer writes the index, in document order.
struct Capture<'a> {
    pending: String,
    emit: &'a mut dyn FnMut(&mut String, Layout) -> io::Result<()>,
    search: Option<&'a mut search::Projection>,
}

impl Capture<'_> {
    fn seal(&mut self) -> io::Result<()> {
        if !self.pending.is_empty() {
            let layout = Layout::new(&self.pending);
            if let Some(p) = self.search.as_mut() {
                p.push_block(&self.pending, Some(layout.width));
            }
            (self.emit)(&mut self.pending, layout)?;
            self.pending.clear();
        }
        Ok(())
    }
}

impl Write for Capture<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut s = simdutf8::basic::from_utf8(bytes).map_err(io::Error::other)?;
        while !s.is_empty() {
            let n = s.floor_char_boundary(s.len().min(BLOCK - self.pending.len()));
            self.pending.push_str(&s[..n]);
            s = &s[n..];
            // A multibyte scalar may not fit even with room left.
            if !s.is_empty() || self.pending.len() == BLOCK {
                self.seal()?
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Index {
    fn build(
        &mut self,
        file: File,
        p: &mut search::Projection,
        outline: &mut super::structure::Outline,
    ) -> Result<()> {
        let parallel = file.metadata()?.len() >= MIB as u64
            && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
        let fill = |emit: &mut dyn FnMut(&mut String, Layout) -> io::Result<()>| -> Result<()> {
            let mut writer = Capture {
                pending: String::with_capacity(BLOCK),
                emit,
                search: Some(p),
            };
            read_document(file, &mut writer, outline)?;
            writer.seal()?;
            Ok(())
        };
        if !parallel {
            return fill(&mut |s, layout| self.store(s, layout));
        }
        std::thread::scope(|scope| {
            // Backpressure bounds queued plaintext to 4 x 64 KiB.
            let (tx, rx) = std::sync::mpsc::sync_channel::<(String, Layout)>(4);
            let (recycle, free) = std::sync::mpsc::sync_channel(4);
            let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
                rx.into_iter().try_for_each(|(mut s, layout)| {
                    self.store(&s, layout)?;
                    s.clear();
                    let _ = recycle.try_send(s);
                    Ok::<_, io::Error>(())
                })
            })?;
            let parsed = fill(&mut |s, layout| {
                tx.send((std::mem::take(s), layout))
                    .map_err(|_| io::Error::other("index stopped"))?;
                *s = free
                    .try_recv()
                    .unwrap_or_else(|_| String::with_capacity(BLOCK));
                Ok(())
            });
            drop(tx);
            // Recover the precise session limit error even when send failed.
            worker.join().map_err(|_| "index worker")??;
            parsed
        })
    }
}

// Shared by the inherited-handle worker and the standalone MCP server.
// A failed build poisons the reader. Never service a request from a partial index.
pub(super) struct Reader {
    source: Option<File>,
    index: Index,
    history: search::History,
    failed: Option<&'static str>,
}

impl Reader {
    pub fn new(file: File, slots: usize) -> Self {
        Self {
            source: Some(file),
            index: Index {
                slots,
                ..Index::default()
            },
            history: search::History::default(),
            failed: None,
        }
    }

    pub fn standalone(file: File) -> Self {
        let mut reader = Self::new(file, 1);
        reader.index.spill_allowed = true;
        reader
    }

    pub fn query(&mut self, request: search::Request, output: impl Write) -> Result<()> {
        if let Some(reason) = self.failed {
            return Err(reason.into());
        }
        search::project(request, output, Some(&mut self.history), |p, outline| {
            if let Some(file) = self.source.take() {
                self.failed = Some("snapshot unavailable");
                let before = file.metadata()?;
                let check = file.try_clone()?;
                if let Err(error) = self.index.build(file, p, outline) {
                    self.failed = Some(match error.to_string().as_str() {
                        "session limit" => "session limit",
                        "protected" | "signed" => "protected",
                        _ => "snapshot unavailable",
                    });
                    self.index = Index::default();
                    return Err(error);
                }
                self.index.encoder = None;
                let after = check.metadata()?;
                if before.len() != after.len() || before.modified()? != after.modified()? {
                    return Err("changed".into());
                }
                self.failed = None;
                return Ok(());
            }
            self.index.project(p)
        })
    }
}

pub fn serve(file: File, mut input: impl BufRead, mut output: impl Write) -> Result<()> {
    let slots = std::env::args()
        .nth(2)
        .map(|s| s.parse::<usize>())
        .transpose()?
        .unwrap_or(1);
    if !(1..=4).contains(&slots) {
        return Err("session count".into());
    }
    let mut reader = Reader::new(file, slots);
    let mut line = Vec::new();
    loop {
        line.clear();
        if input
            .by_ref()
            .take(192 * 1024)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.last() != Some(&b'\n') {
            return Err("session frame".into());
        }
        reader.query(serde_json::from_slice(&line)?, &mut output)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sparse_reads_equal_full_projection_at_every_block_seam() -> Result<()> {
        let sample = format!(
            "{}{}{}{}",
            "a".repeat(BLOCK - 1),
            "😀한글".repeat(18000),
            "마지막 단락\n".repeat(25000),
            "🧭끝"
        );
        let mut index = Index::default();
        {
            let mut writer = Capture {
                pending: String::new(),
                emit: &mut |s, layout| index.store(s, layout),
                search: None,
            };
            for word in sample.split_inclusive('한') {
                writer.write_all(word.as_bytes())?
            }
            writer.seal()?;
        }
        assert!(index.blocks.len() > 8);
        let mut seen = 0;
        for b in &index.blocks {
            assert!(b.end > seen && b.raw_len <= BLOCK && b.raw_len >= 1);
            seen = b.end;
        }
        assert_eq!(seen, sample.encode_utf16().count());
        for (i, block) in index.blocks.iter().enumerate() {
            let mut ranges = vec![json!({"offset":seen+10,"limit":2})];
            for delta in 0..6 {
                for size in [2, 3, 35, 4096] {
                    ranges.push(json!({"offset":block.end+2-delta,"limit":size}));
                }
            }
            ranges.reverse();
            let mut req = json!({"ranges":ranges});
            for mode in 0..3 {
                if mode > 0 {
                    req["queries"] =
                        json!(["😀한글", "단락\n마", "끝"].repeat(if mode == 1 { 1 } else { 4 }))
                }
                let mut expected = Vec::new();
                let mut actual = Vec::new();
                search::project(
                    serde_json::from_value(req.clone())?,
                    &mut expected,
                    None,
                    |p, _| {
                        p.write_all(sample.as_bytes())?;
                        Ok(())
                    },
                )?;
                search::project(
                    serde_json::from_value(req.clone())?,
                    &mut actual,
                    None,
                    |p, _| index.project(p),
                )?;
                assert_eq!(actual, expected, "block {i} mode {mode}");
            }
        }
        Ok(())
    }
    #[test]
    fn spill_boundaries_preserve_offsets_and_reject_short_reads() -> Result<()> {
        for room in [0, 1, 4, 7, 32] {
            let mut index = Index {
                stored: BUDGET - room,
                spill_allowed: true,
                ..Index::default()
            };
            let repeated = "신문".repeat(10000);
            let values = ["앞😀", "x", repeated.as_str(), "끝"];
            for s in values {
                index.push(s)?;
            }
            assert!(index.stored <= BUDGET);
            assert!(index.spill_bytes > 0);
            let query = || -> Result<String> {
                let mut answer = Vec::new();
                search::project(
                    serde_json::from_value(json!({"ranges":[{"offset":0,"limit":64000}]}))?,
                    &mut answer,
                    None,
                    |p, _| index.project(p),
                )?;
                let page: serde_json::Value = serde_json::from_slice(&answer)?;
                Ok(page["ranges"][0]["text"].as_str().unwrap().to_owned())
            };
            assert_eq!(query()?, values.concat());
            index.spill.as_ref().unwrap().set_len(0)?;
            assert!(query().is_err());
        }
        Ok(())
    }

    #[test]
    fn adaptive_blocks_are_lossless_even_when_samples_mislead() -> Result<()> {
        let mut state = 928u32;
        let noise: String = (0..BLOCK)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                char::from(b' ' + ((state >> 24) % 94) as u8)
            })
            .collect();
        for len in [1, 2, 5, 7, 30, 113, 501] {
            let row = "한😀".repeat(len) + "\n";
            let mut repeated = row.repeat(BLOCK / row.len());
            repeated.push('한');
            let damaged = repeated.clone() + "끝";
            // Check rejection before a false period can split a UTF-8 scalar.
            assert_eq!(period(damaged.as_bytes()), None);
            let mut index = Index {
                spill_allowed: true,
                ..Index::default()
            };
            for part in [&repeated, &noise, &damaged] {
                assert_eq!(search::units(part), part.encode_utf16().count());
                index.push(part)?;
            }
            assert_eq!(
                index.blocks.iter().map(|b| b.codec).collect::<Vec<_>>(),
                [Codec::Period, Codec::Raw, Codec::Deflate]
            );
            let all = repeated + &noise + &damaged;
            let mut actual = Vec::new();
            let mut expected = Vec::new();
            let req = || serde_json::from_value(json!({"queries":["한😀","끝","한\n","😀\n한"]}));
            search::project(req()?, &mut actual, None, |p, _| index.project(p))?;
            search::project(req()?, &mut expected, None, |p, _| {
                p.write_all(all.as_bytes())?;
                Ok(())
            })?;
            assert_eq!(actual, expected);
        }
        Ok(())
    }

    #[test]
    fn repeated_layout_matches_scalar_counts_at_every_tail() {
        for record in ["가😀\n별\n", "𐐀abc🧭", "a\nbb\nccc\n", "한글"] {
            for (cut, _) in record.char_indices() {
                let mut text = record.repeat(256);
                text.push_str(&record[..cut]);
                let layout = Layout::new(&text);
                assert_eq!(layout.period, Some(record.len()));
                assert_eq!(layout.width, text.encode_utf16().count());
                text.push('!');
                let changed = Layout::new(&text);
                assert_eq!(changed.period, None);
                assert_eq!(changed.width, text.encode_utf16().count());
            }
        }
    }

    #[test]
    fn capture_and_replay_agree_with_fresh_suffix_and_range_reads() -> Result<()> {
        let text = "a".repeat(BLOCK - 1) + &"😀가\n별\n".repeat(13000) + "끝";
        let total = text.encode_utf16().count();
        for cursor in [0, BLOCK - 1, BLOCK, BLOCK + 1, total - 1, total + 1] {
            let mut req = json!({"ranges":[{"offset":BLOCK,"limit":33},{"offset":0,"limit":3},
                {"offset":total-3,"limit":9}]});
            if cursor != 0 {
                req["search_from"] = json!(cursor);
                req["queries"] = json!(["😀가", "별\n😀", "끝", "😀가", "없음"]);
            }
            let request = || serde_json::from_value(req.clone());
            let mut expected = Vec::new();
            search::project(request()?, &mut expected, None, |p, _| {
                p.write_all(text.as_bytes())?;
                Ok(())
            })?;
            let mut index = Index::default();
            let mut first = Vec::new();
            search::project(request()?, &mut first, None, |p, _| {
                let mut capture = Capture {
                    pending: String::new(),
                    emit: &mut |s, layout| index.store(s, layout),
                    search: Some(p),
                };
                for part in text.split_inclusive('별') {
                    capture.write_all(part.as_bytes())?;
                }
                capture.seal()?;
                Ok(())
            })?;
            let mut replay = Vec::new();
            search::project(request()?, &mut replay, None, |p, _| index.project(p))?;
            assert_eq!(first, expected, "first cursor {cursor}");
            assert_eq!(replay, expected, "replay cursor {cursor}");
        }
        Ok(())
    }

    #[test]
    fn budget_refuses_without_adding_a_partial_block() {
        for slots in 1..=4 {
            let budget = BUDGET / slots;
            let mut index = Index {
                slots,
                stored: budget - 1,
                ..Index::default()
            };
            assert!(index.push("가나다").is_err());
            assert!(index.blocks.is_empty());
            assert_eq!(index.stored, budget - 1);
        }
    }
}
