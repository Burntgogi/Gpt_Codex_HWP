//! Small HWP equation subset. Coordinates are relative to the math baseline.
use super::escape;
#[derive(Default)]
pub(super) struct Formula {
    pub width: usize,
    pub up: usize,
    pub down: usize,
    pub svg: String,
}
impl Formula {
    fn put(&mut self, child: Self, x: usize, y: i32) {
        self.up = self.up.max((child.up as i32 - y).max(0) as usize);
        self.down = self.down.max((child.down as i32 + y).max(0) as usize);
        self.width = self.width.max(x + child.width);
        self.svg.push_str(&format!(
            r#"<g transform="translate({x} {y})">{}</g>"#,
            child.svg
        ));
    }
    fn fraction(a: Self, b: Self) -> Self {
        let w = a.width.max(b.width) + 8;
        let mut f = Self::default();
        let (x, y) = ((w - a.width) / 2, -7 - a.down as i32);
        f.put(a, x, y);
        let (x, y) = ((w - b.width) / 2, b.up as i32 - 1);
        f.put(b, x, y);
        f.width = w;
        f.svg
            .push_str(&format!(r#"<path d="M0 -4H{w}" stroke="currentColor"/>"#));
        f
    }
    fn radical(a: Self) -> Self {
        let mut f = Self::default();
        f.put(a, 14, 0);
        f.up += 3;
        f.width += 2;
        f.svg.push_str(&format!(r#"<path d="M1 -5L4 -7L8 {}L13 -{}H{}" stroke="currentColor" fill="none" stroke-width="1.4"/>"#,f.down,f.up,f.width));
        f
    }
}
fn symbol(word: &str) -> Option<char> {
    Some(match word {
        "alpha" => 'α',
        "beta" => 'β',
        "gamma" => 'γ',
        "delta" => 'δ',
        "theta" => 'θ',
        "lambda" => 'λ',
        "mu" => 'μ',
        "pi" => 'π',
        "rho" => 'ρ',
        "sigma" => 'σ',
        "phi" => 'φ',
        "omega" => 'ω',
        "GAMMA" => 'Γ',
        "DELTA" => 'Δ',
        "THETA" => 'Θ',
        "LAMBDA" => 'Λ',
        "PI" => 'Π',
        "SIGMA" => 'Σ',
        "PHI" => 'Φ',
        "OMEGA" => 'Ω',
        _ => match word.to_ascii_lowercase().as_str() {
            "times" => '×',
            "div" => '÷',
            "pm" => '±',
            "inf" | "infty" => '∞',
            "sum" => '∑',
            "prod" => '∏',
            "int" => '∫',
            "neq" => '≠',
            "leq" => '≤',
            "geq" => '≥',
            "cdot" => '⋅',
            "approx" => '≈',
            _ => return None,
        },
    })
}
struct Parser<'a> {
    source: &'a str,
    rest: &'a str,
    budget: usize,
}
impl<'a> Parser<'a> {
    fn trim(&mut self) {
        self.rest = self.rest.trim_start()
    }
    fn at_word_start(&self) -> bool {
        !self.source.as_bytes()[..self.source.len() - self.rest.len()]
            .last()
            .is_some_and(u8::is_ascii_alphabetic)
    }
    fn keyword(&mut self, word: &str) -> bool {
        self.trim();
        if self.at_word_start()
            && self
                .rest
                .get(..word.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(word))
            && !self.rest[word.len()..].starts_with(|c: char| c.is_ascii_alphabetic())
        {
            self.rest = &self.rest[word.len()..];
            true
        } else {
            false
        }
    }
    fn atom(&mut self, depth: usize, size: usize) -> Option<Formula> {
        if depth >= 16 {
            return None;
        }
        self.budget = self.budget.checked_sub(1)?;
        self.trim();
        if let Some(s) = self.rest.strip_prefix('{') {
            self.rest = s;
            let f = self.expr(depth + 1, size)?;
            self.rest = self.rest.strip_prefix('}')?;
            return Some(f);
        }
        if self.keyword("sqrt") {
            return Some(Formula::radical(self.atom(depth + 1, size)?));
        }
        let token = self.rest.split(|c: char| !c.is_ascii_alphabetic()).next()?;
        let c = if let Some(c) = symbol(token).filter(|_| self.at_word_start()) {
            self.rest = &self.rest[token.len()..];
            c
        } else {
            let c = self.rest.chars().next()?;
            if matches!(c, '}' | '^' | '_' | '\\' | '#' | '&') || c.is_control() {
                return None;
            }
            self.rest = &self.rest[c.len_utf8()..];
            c
        };
        let width = if c.is_ascii_alphanumeric() {
            size * 5 / 8
        } else {
            size
        };
        let italic = if c.is_ascii_alphabetic() {
            r#" font-style="italic""#
        } else {
            ""
        };
        Some(Formula {
            width,
            up: size * 4 / 5,
            down: size / 4,
            svg: format!(
                r#"<text font-size="{size}"{italic}>{}</text>"#,
                escape(&c.to_string())
            ),
        })
    }
    fn operand(&mut self, depth: usize, size: usize) -> Option<Formula> {
        self.trim();
        let number = self.rest.starts_with(|c: char| c.is_ascii_digit());
        let mut value = self.atom(depth, size)?;
        if number {
            while self.rest.starts_with(|c: char| c.is_ascii_digit()) {
                let digit = self.atom(depth, size)?;
                value.put(digit, value.width, 0);
            }
        }
        Some(value)
    }
    fn scripted(&mut self, depth: usize, size: usize) -> Option<Formula> {
        self.trim();
        let token = self.rest.split(|c: char| !c.is_ascii_alphabetic()).next()?;
        let limits = self.at_word_start() && matches!(symbol(token), Some('∑' | '∏'));
        let mut base = self.operand(depth, size)?;
        let mut scripts = [None, None];
        loop {
            self.trim();
            let index = match self.rest.as_bytes().first() {
                Some(b'^') => 0,
                Some(b'_') => 1,
                _ => break,
            };
            if scripts[index].is_some() {
                return None;
            }
            self.rest = &self.rest[1..];
            self.trim();
            let small = (size * 7 / 10).max(7);
            scripts[index] = Some(self.operand(depth + 1, small)?);
        }
        let (x, up, down) = (base.width, base.up, base.down);
        let width = scripts.iter().flatten().fold(x, |w, s| w.max(s.width));
        if limits && width > x {
            let mut centered = Formula::default();
            centered.put(base, (width - x) / 2, 0);
            base = centered;
        }
        for (i, script) in scripts.into_iter().enumerate() {
            let Some(script) = script else { continue };
            let dx = if limits {
                (width - script.width) / 2
            } else {
                x
            };
            let y = if i == 0 {
                -((if limits { up + 2 } else { up * 2 / 3 } + script.down) as i32)
            } else if limits {
                (down + 2 + script.up) as i32
            } else {
                (down + script.up.saturating_sub(3) + 1) as i32
            };
            base.put(script, dx, y);
        }
        Some(base)
    }
    fn expr(&mut self, depth: usize, size: usize) -> Option<Formula> {
        let mut row = Formula::default();
        loop {
            self.trim();
            if self.rest.is_empty() || self.rest.starts_with('}') {
                break;
            }
            if self.keyword("over") {
                return None;
            }
            let mut term = self.scripted(depth, size)?;
            // Bind OVER to its two operands. Braces delimit compound
            // operands, leaving surrounding sums outside the fraction.
            if self.keyword("over") {
                if self.keyword("over") {
                    return None;
                }
                let denominator = self.scripted(depth, size)?;
                term = Formula::fraction(term, denominator);
            }
            row.put(term, row.width, 0);
        }
        (row.width != 0).then_some(row)
    }
}
pub(super) fn parse(script: &str) -> Option<Formula> {
    if script.len() > 2048
        || script.contains(['\u{fffe}', '\u{ffff}'])
        || !script.contains(['^', '_'])
            && !script.to_ascii_lowercase().contains("over")
            && !script.to_ascii_lowercase().contains("sqrt")
            && !script
                .split(|c: char| !c.is_ascii_alphabetic())
                .any(|word| symbol(word).is_some())
    {
        return None;
    }
    let mut p = Parser {
        source: script,
        rest: script,
        budget: 192,
    };
    let f = p.expr(0, 16)?;
    (p.rest.is_empty() && f.up + f.down <= 120 && f.svg.len() <= 65536).then_some(f)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_fraction_and_both_scripts() {
        let f = parse("{{sqrt {x_{i}^{2}}} over {y+1}}").unwrap();
        assert_eq!(f.svg.matches("<path").count(), 2);
        assert!(f.up > 20 && f.down > 10);
        assert_eq!(f.svg.matches("font-size=\"11\"").count(), 2);
        assert_eq!(parse("x_i^2").unwrap().width, parse("x_i").unwrap().width);
    }
    #[test]
    fn operator_and_greek_tokens_keep_script_extents_in_both_orders() {
        for (word, expected) in [("sum", '∑'), ("int", '∫'), ("alpha", 'α'), ("DELTA", 'Δ')] {
            let a = parse(&format!("{word}_{{1 over 2}}^{{sqrt n}}")).unwrap();
            let b = parse(&format!("{word}^{{sqrt n}}_{{1 over 2}}")).unwrap();
            assert_eq!((a.width, a.up, a.down), (b.width, b.up, b.down));
            assert!(a.svg.contains(expected));
        }
        assert!(parse("alphabet").is_none());
        assert!(!parse("print^2").unwrap().svg.contains('∫'));
        assert!(parse("pi times 2").unwrap().svg.contains('×'));
    }
    #[test]
    fn compound_operands_preserve_neighbors_and_script_order() {
        for n in [10, 123, 4567, 98765] {
            let fraction = parse(&format!("{n} over 23")).unwrap();
            let compound = parse(&format!("a+{{{n}}} over {{23}}+b")).unwrap();
            assert_eq!(compound.width, fraction.width + 2 * (10 + 16));
            assert_eq!((compound.up, compound.down), (fraction.up, fraction.down));
            for op in ["sum", "prod", "x", "sqrt {y}"] {
                let a = parse(&format!("{op}_{n}^{{1 over 2}}")).unwrap();
                let b = parse(&format!("{op}^{{1 over 2}}_{{{n}}}")).unwrap();
                assert_eq!((a.width, a.up, a.down), (b.width, b.up, b.down));
                assert_eq!(
                    a.svg.matches("font-size=\"11\"").count(),
                    n.to_string().len() + 2
                );
                assert_eq!(
                    a.svg.matches("<path").count(),
                    1 + usize::from(op.starts_with("sqrt"))
                );
            }
        }
    }
    #[test]
    fn malformed_and_excessive_input_falls_back() {
        for s in [
            "x^",
            "{a over }",
            "sqrt {x",
            "a over b over c",
            "x^2}",
            "x__y",
        ] {
            assert!(parse(s).is_none())
        }
        for n in 16..64 {
            assert!(parse(&format!("{}x^2{}", "{".repeat(n), "}".repeat(n))).is_none())
        }
        assert!(parse(&format!("{}^2", "x".repeat(200))).is_none());
    }
}
