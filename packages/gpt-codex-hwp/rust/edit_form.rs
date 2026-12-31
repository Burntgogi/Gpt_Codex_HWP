use super::*;

fn date(value: &str, style: &str, digits: &str) -> Option<String> {
    let parts: Vec<_> = value
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .take(4)
        .collect();
    let (y, m, d) = if parts.len() == 3 {
        (parts[0], parts[1], parts[2])
    } else if digits.len() >= 8 {
        (&digits[..4], &digits[4..6], &digits[6..8])
    } else if digits.len() == 6 {
        (&digits[..2], &digits[2..4], &digits[4..])
    } else {
        return None;
    };
    let mut year = y.parse::<u32>().ok()?;
    if y.len() <= 2 {
        year += if year <= 29 { 2000 } else { 1900 }
    }
    let month = m.parse::<u32>().ok()?;
    let day = d.parse::<u32>().ok()?;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let last = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    if year == 0 || !(1..=last).contains(&day) {
        return None;
    }
    let fmt = if style.is_empty() {
        "yyyy-mm-dd"
    } else {
        style
    };
    let tokens = [
        ("yyyy", year.to_string()),
        ("yy", format!("{:02}", year % 100)),
        ("mm", format!("{month:02}")),
        ("dd", format!("{day:02}")),
        ("m", month.to_string()),
        ("d", day.to_string()),
    ];
    let mut out = String::new();
    let mut at = 0;
    while at < fmt.len() {
        let rest = &fmt[at..];
        if let Some((k, v)) = tokens.iter().find(|(k, _)| {
            rest.get(..k.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(k))
                && (k.len() > 1
                    || (!fmt[..at].ends_with(|c: char| c.is_ascii_alphabetic())
                        && !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic())))
        }) {
            out.push_str(v);
            at += k.len();
        } else {
            let c = rest.chars().next()?;
            out.push(c);
            at += c.len_utf8()
        }
    }
    Some(out)
}
fn format_value(v: &str, fmt: &str) -> String {
    if fmt.is_empty() {
        return v.into();
    }
    let (kind, style) = fmt.split_once(':').unwrap_or((fmt, ""));
    let ds: String = v.chars().filter(char::is_ascii_digit).collect();
    match kind {
        "upper" => v.to_uppercase(),
        "lower" => v.to_lowercase(),
        "nospace" => v.split_whitespace().collect(),
        "digits" if !ds.is_empty() => ds,
        "phone" if ds.len() >= 9 => {
            let n = if ds.starts_with("02") { 2 } else { 3 };
            let (a, b, c) = (&ds[..n], &ds[n..ds.len() - 4], &ds[ds.len() - 4..]);
            match style {
                "digits" => ds,
                "intl" => format!("+82-{}-{b}-{c}", &a[1..]),
                "intl-paren" => format!("82){}-{b}-{c}", &a[1..]),
                _ => [a, b, c].join(match style {
                    "dot" => ".",
                    "space" => " ",
                    _ => "-",
                }),
            }
        }
        "rrn" if ds.len() == 13 => match style {
            "digits" => ds,
            "front" => ds[..6].into(),
            "masked" => format!("{}-{}******", &ds[..6], &ds[6..7]),
            _ => format!("{}-{}", &ds[..6], &ds[6..]),
        },
        "date" => date(v, style, &ds).unwrap_or_else(|| v.into()),
        _ if fmt.contains('#') => {
            let pattern = if kind == "mask" { style } else { fmt };
            if ds.is_empty() || pattern.matches('#').count() != ds.len() {
                return v.into();
            }
            let mut it = ds.chars();
            pattern
                .chars()
                .map(|c| if c == '#' { it.next().unwrap_or(c) } else { c })
                .collect()
        }
        _ if ["yy", "mm", "dd"].iter().any(|k| fmt.contains(k)) => {
            date(v, fmt, &ds).unwrap_or_else(|| v.into())
        }
        _ => v.into(),
    }
}
fn label(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !":：()（）·".contains(*c))
        .collect()
}
struct Field {
    values: Vec<String>,
    array: bool,
    used: usize,
    count: usize,
}
struct Slot {
    key: String,
    display: String,
    section: usize,
    paragraph: usize,
    span: Range<usize>,
    row: i32,
    col: i32,
    clear: Vec<usize>,
    check: bool,
}
fn slots(
    s: &Section,
    si: usize,
    fields: &HashMap<String, Field>,
    out: &mut Vec<Slot>,
) -> Result<()> {
    let mut occupied = HashSet::new();
    for (pi, p) in s.paragraphs.iter().enumerate() {
        if p.complex {
            continue;
        }
        let text = p.text.as_str();
        if out.len() > 100_000
            || text
                .matches([':', '：', '□', '(', '{'])
                .take(100_001)
                .count()
                > 100_000
        {
            return Err("INPUT_TOO_LARGE".into());
        }
        let mut hits = vec![];
        for (at, mark) in text.match_indices([':', '：']) {
            let left = text[..at].trim_end();
            let key = left
                .rsplit(|c: char| !c.is_alphabetic())
                .next()
                .unwrap_or("");
            if !key.is_empty() && !text[at + mark.len()..].starts_with('/') {
                hits.push((left.len() - key.len(), key, at + mark.len()))
            }
        }
        for (i, &(_, key, start)) in hits.iter().enumerate() {
            if !fields.contains_key(key) {
                continue;
            }
            let end = hits.get(i + 1).map_or(text.len(), |next| next.0);
            let piece = text[start..end]
                .split(['\n', ',', ';', ')'])
                .next()
                .unwrap_or("");
            let a = start + piece.len() - piece.trim_start().len();
            let b = a + piece.trim().len();
            out.push(Slot {
                key: key.into(),
                display: key.into(),
                section: si,
                paragraph: pi,
                span: a..b,
                row: -1,
                col: -1,
                clear: vec![],
                check: false,
            });
            occupied.insert(pi);
        }
        if occupied.contains(&pi) {
            continue;
        }
        for (at, mark) in text.match_indices("{{") {
            let from = at + mark.len();
            let rest = &text[from..];
            let end = rest.find(['{', '}']).unwrap_or(rest.len());
            if rest[end..].starts_with("}}") {
                let key = &rest[..end];
                let k = label(key);
                if fields.contains_key(&k) {
                    out.push(Slot {
                        key: k,
                        display: key.into(),
                        section: si,
                        paragraph: pi,
                        span: at..from + key.len() + 2,
                        row: -1,
                        col: -1,
                        clear: vec![],
                        check: false,
                    });
                    occupied.insert(pi);
                }
            }
        }
        if occupied.contains(&pi) {
            continue;
        }
        for (at, c) in text.match_indices(['□', '(']) {
            let (key, span, check) = if c == "□" {
                let key = text[at + c.len()..]
                    .split(|ch: char| !ch.is_alphabetic())
                    .next()
                    .unwrap_or("");
                (key, at..at + c.len(), true)
            } else {
                let key = text[..at]
                    .rsplit(|ch: char| !ch.is_alphabetic())
                    .next()
                    .unwrap_or("");
                let rest = &text[at + 1..];
                let end = rest.trim_start();
                if !end.starts_with(')') {
                    continue;
                }
                (key, at + 1..text.len() - end.len(), false)
            };
            if fields.contains_key(key) {
                out.push(Slot {
                    key: key.into(),
                    display: key.into(),
                    section: si,
                    paragraph: pi,
                    span,
                    row: -1,
                    col: -1,
                    clear: vec![],
                    check,
                });
                occupied.insert(pi);
            }
        }
    }
    let labels: Vec<_> = s
        .cells
        .iter()
        .map(|c| {
            c.paragraphs
                .iter()
                .map(|&i| s.paragraphs[i].text.as_str())
                .collect::<String>()
        })
        .collect();
    let keys: Vec<_> = labels.iter().map(|x| label(x)).collect();
    for table in &s.tables {
        let Some(header) = table.first() else {
            continue;
        };
        let columns = table.len() > 1
            && !header.is_empty()
            && header.iter().all(|&i| {
                !keys[i].is_empty()
                    && keys[i].chars().count() <= 20
                    && keys[i].chars().any(char::is_alphabetic)
            })
            && header.iter().any(|&i| fields.contains_key(&keys[i]))
            && (header.iter().all(|&i| fields.contains_key(&keys[i]))
                || table[1].iter().all(|&i| !fields.contains_key(&keys[i])));
        for (row_index, row) in table.iter().enumerate() {
            if columns && row_index == 0 {
                continue;
            }
            for (col, &cell) in row.iter().enumerate() {
                if out.len() > 100_000 {
                    return Err("INPUT_TOO_LARGE".into());
                }
                let (source, target) = if columns {
                    let Some(&src) = header.get(col) else {
                        continue;
                    };
                    (src, cell)
                } else {
                    let Some(&dst) = row.get(col + 1) else {
                        continue;
                    };
                    (cell, dst)
                };
                let key = &keys[source];
                if !fields.contains_key(key) || fields.contains_key(&keys[target]) {
                    continue;
                }
                let paras = &s.cells[target].paragraphs;
                let Some(&pi) = paras.first() else { continue };
                if paras
                    .iter()
                    .any(|i| occupied.contains(i) || s.paragraphs[*i].complex)
                {
                    continue;
                }
                occupied.extend(paras.iter().copied());
                out.push(Slot {
                    key: key.clone(),
                    display: labels[source]
                        .trim()
                        .trim_end_matches([':', '：'])
                        .to_string(),
                    section: si,
                    paragraph: pi,
                    span: 0..s.paragraphs[pi].text.len(),
                    row: row_index as i32,
                    col: col as i32,
                    clear: paras[1..].to_vec(),
                    check: false,
                });
            }
        }
    }
    Ok(())
}

use std::collections::BTreeMap;
type NamedSlots = BTreeMap<String, Vec<(usize, Vec<Range<usize>>)>>;
fn named(
    xml: &str,
    si: usize,
    fields: &HashMap<String, Field>,
    out: &mut NamedSlots,
) -> Result<()> {
    if !xml.contains("fieldBegin") && !xml.contains("name=") {
        return Ok(());
    }
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: 1_000_000,
            ..Default::default()
        },
    )?;
    let mut active = None::<(String, String, Vec<Range<usize>>)>;
    let mut cell = None::<(usize, String, Vec<Range<usize>>)>;
    let mut add = |k: String, v: Vec<Range<usize>>| {
        out.entry(k).or_default().push((si, v));
    };
    for n in doc.descendants().filter(|n| {
        n.is_element()
            && n.tag_name().namespace() == Some("http://www.hancom.co.kr/hwpml/2011/paragraph")
    }) {
        if cell
            .as_ref()
            .is_some_and(|(end, _, _)| *end <= n.range().start)
        {
            let (_, k, v) = cell.take().unwrap();
            add(k, v);
        }
        let key = || label(n.attribute("name").unwrap_or(""));
        match n.tag_name().name() {
            "tc" if fields.contains_key(&key()) => {
                if cell.is_some() {
                    return Err("NESTED_NAMED_CELL".into());
                }
                cell = Some((n.range().end, key(), Vec::new()));
            }
            "fieldBegin" if active.is_some() => return Err("NESTED_FIELD".into()),
            "fieldBegin"
                if n.attribute("type") == Some("CLICK_HERE") && fields.contains_key(&key()) =>
            {
                if cell.is_some() {
                    return Err("NESTED_NAMED_CELL".into());
                }
                active = Some((n.attribute("id").unwrap_or("").into(), key(), Vec::new()));
            }
            "fieldEnd" if active.is_some() => {
                let (id, k, v) = active.take().unwrap();
                if n.attribute("beginIDRef").is_some_and(|a| a != id) {
                    return Err("UNPAIRED_FIELD".into());
                }
                add(k, v);
            }
            "t" if active.is_some() || cell.is_some() => {
                if n.children().any(|c| !c.is_text()) {
                    return Err("UNSUPPORTED_FIELD".into());
                }
                let r = n.range();
                let raw = &xml[r.clone()];
                let span = if raw.ends_with("/>") {
                    r.end - 2..r.end - 2
                } else {
                    r.start + raw.find('>').ok_or("text")? + 1
                        ..r.start + raw.rfind('<').ok_or("text")?
                };
                let dest = if let Some((_, _, v)) = &mut active {
                    v
                } else {
                    &mut cell.as_mut().unwrap().2
                };
                if !raw.ends_with("/>") {
                    dest.push(span);
                } else if dest.is_empty() {
                    dest.push(r);
                }
            }
            _ => {}
        }
    }
    if active.is_some() {
        return Err("UNPAIRED_FIELD".into());
    }
    if let Some((_, k, v)) = cell {
        add(k, v)
    }
    Ok(())
}

pub(super) fn fill(sections: &mut [Section], args: &Value) -> Result<Value> {
    let inputs = args["fields"].as_object().ok_or("fields")?;
    let formats = args
        .get("formats")
        .map(|x| x.as_object().ok_or("formats"))
        .transpose()?;
    if formats.is_some_and(|m| m.values().any(|x| !x.is_string())) {
        return Err("formats".into());
    }
    let flag = |k: &str, default| {
        args.get(k)
            .map_or(Ok(default), |x| x.as_bool().ok_or("boolean"))
    };
    let unique = flag("require_unique", false)?;
    let mask = flag("mask_values", true)?;
    let mut fields = HashMap::new();
    let mut total = 0;
    let mut chars = 0;
    let mut budget = 32 * MIB;
    for (k, raw) in inputs {
        let fmt = formats
            .and_then(|f| f.get(k))
            .and_then(Value::as_str)
            .unwrap_or("");
        let vals = raw
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(raw));
        total += vals.len();
        if vals.is_empty() || total > 10000 || fmt.len() > 8192 {
            return Err("INPUT_TOO_LARGE".into());
        }
        let mut values = vec![];
        for item in vals {
            let text = item.as_str().ok_or("field value")?;
            chars += text.encode_utf16().count();
            if chars > 5_000_000 {
                return Err("INPUT_TOO_LARGE".into());
            }
            let value = format_value(text, fmt);
            budget = budget.checked_sub(value.len()).ok_or("INPUT_TOO_LARGE")?;
            values.push(value)
        }
        let key = label(k);
        if key.is_empty()
            || fields
                .insert(
                    key,
                    Field {
                        values,
                        array: raw.is_array(),
                        used: 0,
                        count: 0,
                    },
                )
                .is_some()
        {
            return Err("field label".into());
        }
    }
    // A named control is authoritative. Never update a similarly labelled cell
    // elsewhere when an explicit field exists, even if it is ambiguous.
    let mut targets = BTreeMap::<String, Vec<(usize, Vec<Range<usize>>)>>::new();
    for (si, section) in sections.iter().enumerate() {
        named(&section.xml, si, &fields, &mut targets)?;
    }
    let mut filled = vec![];
    for (key, entries) in &targets {
        let f = fields.get_mut(key).ok_or("field")?;
        f.count = entries.len();
        if unique && !f.array && f.count > 1 {
            continue;
        }
        for (si, ranges) in entries {
            let Some(value) = f.values.get(if f.array { f.used } else { 0 }) else {
                continue;
            };
            if ranges.is_empty() {
                return Err("UNSUPPORTED_FIELD".into());
            }
            budget = budget
                .checked_sub(value.len() + key.len() * 3 + 128)
                .ok_or("INPUT_TOO_LARGE")?;
            for (j, r) in ranges.iter().enumerate() {
                let text = if j == 0 {
                    escaped(value)?
                } else {
                    String::new()
                };
                let raw = &sections[*si].xml[r.clone()];
                let text = if raw.starts_with('<') && raw.ends_with("/>") {
                    format!(
                        r#"<hp:t xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph">{text}</hp:t>"#
                    )
                } else {
                    text
                };
                sections[*si].edits.push((r.clone(), text));
            }
            let mut info = json!({"key":key,"label":key,"named":true});
            if mask {
                info["value_length"] = json!(value.chars().count())
            } else {
                info["value"] = json!(value)
            }
            filled.push(info);
            f.used += 1;
        }
    }
    let mut slots_all = vec![];
    for (i, s) in sections.iter().enumerate() {
        slots(s, i, &fields, &mut slots_all)?
    }
    slots_all.retain(|slot| !targets.contains_key(&slot.key));
    slots_all.sort_by_key(|v| (v.section, v.paragraph, v.span.start));
    for v in &slots_all {
        fields.get_mut(&v.key).ok_or("field")?.count += 1
    }
    let mut edits =
        std::collections::BTreeMap::<(usize, usize), Vec<(Range<usize>, String)>>::new();
    for v in slots_all {
        let f = fields.get_mut(&v.key).ok_or("field")?;
        if unique && !f.array && f.count > 1 {
            continue;
        }
        let Some(value) = f.values.get(if f.array { f.used } else { 0 }) else {
            continue;
        };
        if v.check
            && !matches!(
                value.trim(),
                "☑" | "✓" | "✔" | "v" | "V" | "true" | "1" | "yes" | "o" | "O" | ""
            )
        {
            continue;
        }
        let value = if v.check { "☑" } else { value.as_str() };
        budget = budget
            .checked_sub(value.len() + v.key.len() + v.display.len() + 64)
            .ok_or("INPUT_TOO_LARGE")?;
        f.used += 1;
        let mut info = json!({"label":v.display,"row":v.row,"col":v.col,"key":v.key});
        if mask {
            info["value_length"] = json!(value.chars().count())
        } else {
            info["value"] = json!(value)
        }
        filled.push(info);
        let p = &sections[v.section].paragraphs[v.paragraph];
        let mut replacement = value.to_string();
        if v.span.is_empty() && p.text[..v.span.start].ends_with([':', '：']) {
            replacement.insert(0, ' ')
        }
        edits
            .entry((v.section, v.paragraph))
            .or_default()
            .push((v.span, replacement));
        for pi in v.clear {
            sections[v.section].replace(pi, "")?
        }
    }
    for ((si, pi), changes) in edits {
        let src = &sections[si].paragraphs[pi].text;
        let mut from = 0;
        let mut value = String::new();
        for (span, new) in changes {
            value.push_str(src.get(from..span.start).ok_or("overlap")?);
            value.push_str(&new);
            from = span.end
        }
        value.push_str(&src[from..]);
        sections[si].replace(pi, &value)?;
    }
    let mut unmatched = vec![];
    let mut rejected = vec![];
    for k in inputs.keys() {
        let f = &fields[&label(k)];
        if unique && !f.array && f.count > 1 {
            rejected.push(k)
        } else if f.used == 0 {
            unmatched.push(k)
        }
    }
    Ok(
        json!({"filled_count":filled.len(),"filled":filled,"unmatched":unmatched,"rejected":rejected}),
    )
}

#[cfg(test)]
mod tests {
    use super::format_value;
    #[test]
    fn supported_formats_and_invalid_input_fallback() {
        for (value, fmt, want) in [
            ("19900315", "date:yy.mm.dd", "90.03.15"),
            ("29/2/1", "yyyy년 m월 d일", "2029년 2월 1일"),
            ("01012345678", "phone:intl", "+82-10-1234-5678"),
            ("1234567890123", "rrn:masked", "123456-7******"),
            ("12345", "##-###", "12-345"),
            ("abc", "digits", "abc"),
            ("ab c", "nospace", "abc"),
            ("abc", "upper", "ABC"),
            ("20262430", "date:yyyy-mm-dd", "20262430"),
        ] {
            assert_eq!(format_value(value, fmt), want)
        }
    }
}
