//! Bounded display math subset. Only fixed operators and typed atoms produce
//! script tokens. Layout estimates use the writer's 12 pt reference.
use super::{Block, Result};

struct Parser<'a> {
    rest: &'a str,
    script: String,
}
impl Parser<'_> {
    fn group(&mut self, depth: u8) -> Result<(u32, u32)> {
        if depth >= 12 {
            return Err("depth".into());
        }
        self.rest = self.rest.trim_start().strip_prefix('{').ok_or("group")?;
        self.script.push('{');
        let size = self.expression(depth + 1)?;
        self.rest = self.rest.trim_start().strip_prefix('}').ok_or("brace")?;
        self.script.push('}');
        Ok(size)
    }

    fn expression(&mut self, depth: u8) -> Result<(u32, u32)> {
        let (mut width, mut height) = (0, 1550);
        let mut operand = false;
        let mut parens = 0;
        let mut scripts = 0;
        while let Some(c) = self.rest.trim_start().chars().next() {
            if c == '}' {
                break;
            }
            self.rest = &self.rest.trim_start()[c.len_utf8()..];
            if c == '\\' {
                let end = self
                    .rest
                    .bytes()
                    .take_while(u8::is_ascii_alphabetic)
                    .count();
                let (cmd, rest) = self.rest.split_at(end);
                self.rest = rest;
                match cmd {
                    "frac" => {
                        self.script.push('{');
                        let (w, h) = self.group(depth)?;
                        self.script.push_str(" over ");
                        let (w2, h2) = self.group(depth)?;
                        self.script.push('}');
                        width += w.max(w2) + 600;
                        height = height.max(h + h2 + 240);
                        operand = true;
                    }
                    "sqrt" => {
                        self.script.push_str("{sqrt ");
                        let (w, h) = self.group(depth)?;
                        self.script.push('}');
                        width += w + 1200;
                        height = height.max(h + 400);
                        operand = true;
                    }
                    "times" if operand => {
                        self.script.push_str(" TIMES ");
                        width += 1500;
                        operand = false;
                    }
                    _ => return Err("unsupported command".into()),
                }
                scripts = 0;
                continue;
            }
            match c {
                '^' | '_' if operand => {
                    let bit = if c == '^' { 1 } else { 2 };
                    if scripts & bit != 0 {
                        return Err("duplicate script".into());
                    }
                    scripts |= bit;
                    self.script.push(c);
                    self.rest = self.rest.trim_start();
                    let (w, h) = if self.rest.starts_with('{') {
                        self.group(depth)?
                    } else {
                        let atom = self
                            .rest
                            .chars()
                            .next()
                            .filter(char::is_ascii_alphanumeric)
                            .ok_or("script")?;
                        self.rest = &self.rest[1..];
                        self.script.push_str(&format!("{{{atom}}}"));
                        (800, 1550)
                    };
                    width += w * 3 / 4;
                    height = height.max(1550 + h * 2 / 3);
                    continue;
                }
                '(' => {
                    parens += 1;
                    operand = false;
                }
                ')' if parens > 0 && operand => {
                    parens -= 1;
                }
                '+' | '-' if !operand && self.script.ends_with(['+', '-', '<', '>', '=', '/']) => {
                    // HWP treats adjacent signs and arrows as compound operators.
                    self.script.extend(['{', c, '}']);
                    width += 1050;
                    continue;
                }
                '+' | '-' => {
                    operand = false;
                }
                '=' | '<' | '>' | '/' if operand => {
                    operand = false;
                }
                '0'..='9' | 'a'..='z' | 'A'..='Z' => {
                    // Adjacent variable names must not merge into HWP keywords.
                    if c.is_ascii_alphabetic()
                        && self.script.ends_with(|a: char| a.is_ascii_alphabetic())
                    {
                        self.script.push(' ');
                    }
                    operand = true;
                }
                '.' if self.script.ends_with(|a: char| a.is_ascii_digit())
                    && self.rest.as_bytes().first().is_some_and(u8::is_ascii_digit) =>
                {
                    operand = false;
                }
                _ => return Err("unsupported equation".into()),
            }
            scripts = 0;
            self.script.push(c);
            width += if c.is_ascii_alphanumeric() { 810 } else { 1050 };
        }
        if !operand || parens != 0 {
            return Err("incomplete equation".into());
        }
        Ok((width, height))
    }
}

pub(super) fn equation(line: &str) -> Result<Block> {
    let rest = line
        .strip_prefix("$$")
        .and_then(|r| r.strip_suffix("$$"))
        .filter(|s| s.len() <= 2048)
        .ok_or("display math")?;
    let mut parser = Parser {
        rest,
        script: String::new(),
    };
    let (w, h) = parser.expression(0)?;
    if !parser.rest.trim().is_empty() || parser.script.len() > 2048 {
        return Err("invalid equation".into());
    }
    Ok(Block::Equation {
        script: parser.script,
        width: w + 600,
        height: h,
        baseline: if h > 2500 { 69 } else { 80 },
    })
}

#[test]
fn group_boundaries_and_unsupported_commands() {
    for depth in 1..=16 {
        let line = format!("$$ {}x{} $$", r"\sqrt{".repeat(depth), "}".repeat(depth));
        assert_eq!(equation(&line).is_ok(), depth <= 12);
        for bad in [
            line.replacen('}', "", 1),
            line.replacen('{', "", 1),
            line.replace('x', ""),
        ] {
            assert!(equation(&bad).is_err());
        }
    }
    for bad in [
        r"\frac{a}",
        r"\frac{}{}",
        r"\include{a}",
        r"x^2^2",
        "x+",
        "(x",
        "x)",
        "1$2",
        "<hp:script>",
        "💥",
        "x^^",
    ] {
        assert!(equation(&format!("$$ {bad} $$")).is_err());
    }
}

#[test]
fn operators_remain_separate_atoms_at_every_join() {
    let atoms = [
        ("x", "x"),
        ("2", "2"),
        (r"\sqrt{2}", "{sqrt {2}}"),
        (r"\frac{a}{b}", "{{a} over {b}}"),
    ];
    for (l, a) in atoms {
        for (r, b) in &atoms[2..] {
            for (suffix, out) in [
                ("", ""),
                ("^2", "^{2}"),
                ("_{n}", "_{n}"),
                ("^2_i", "^{2}_{i}"),
            ] {
                let line = format!("$$ {l}{r}{suffix} $$");
                let Block::Equation { script, .. } = equation(&line).unwrap() else {
                    panic!()
                };
                assert_eq!(script, format!("{a}{b}{out}"));
            }
        }
    }
}

#[test]
fn unary_signs_cannot_merge_with_binary_operators() {
    for binary in ['+', '-', '<', '>', '=', '/'] {
        for unary in ['+', '-'] {
            for space in ["", " ", "\t"] {
                let line = format!("$$ a{binary}{space}{unary}b $$");
                let Block::Equation { script, .. } = equation(&line).unwrap() else {
                    panic!()
                };
                assert_eq!(script, format!("a{binary}{{{unary}}}b"));
            }
        }
    }
}
