// SPDX-License-Identifier: AGPL-3.0-or-later
//! JSON: a strict parser with positions in its errors (comments and
//! trailing commas are allowed, as in JSONC), and a writer.

use crate::{Error, Value, line_col};

struct P<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
    /// JSONC: comments and trailing commas.
    lenient: bool,
}

impl<'a> P<'a> {
    fn err<T>(&self, at: usize, msg: impl Into<String>) -> Result<T, Error> {
        let (line, col) = line_col(self.s, at);
        Err(Error {
            line,
            col,
            message: msg.into(),
        })
    }

    /// Whitespace and comments.
    fn ws(&mut self) -> Result<(), Error> {
        loop {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n') {
                self.i += 1;
            }
            let comment =
                self.b[self.i..].starts_with(b"//") || self.b[self.i..].starts_with(b"/*");
            if comment && !self.lenient {
                return self.err(
                    self.i,
                    "comments are not allowed in JSON (they are in .jsonc)",
                );
            }
            if self.b[self.i..].starts_with(b"//") {
                while self.i < self.b.len() && self.b[self.i] != b'\n' {
                    self.i += 1;
                }
            } else if self.b[self.i..].starts_with(b"/*") {
                let start = self.i;
                match self.s[self.i + 2..].find("*/") {
                    Some(k) => self.i += k + 4,
                    None => return self.err(start, "comment is not closed"),
                }
            } else {
                return Ok(());
            }
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > 512 {
            return self.err(self.i, "nested too deep");
        }
        self.ws()?;
        let start = self.i;
        match self.b.get(self.i) {
            None => self.err(start, "a value is expected, the file ends"),
            Some(b'{') => {
                self.i += 1;
                let mut o: Vec<(String, Value)> = Vec::new();
                loop {
                    self.ws()?;
                    match self.b.get(self.i) {
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Value::Object(o));
                        }
                        Some(b'"') => {}
                        None => return self.err(start, "object is not closed"),
                        _ => return self.err(self.i, "a key in double quotes or } is expected"),
                    }
                    let kat = self.i;
                    let k = self.string()?;
                    if o.iter().any(|(x, _)| *x == k) {
                        return self.err(kat, format!("duplicate key \"{k}\""));
                    }
                    self.ws()?;
                    if self.b.get(self.i) != Some(&b':') {
                        return self.err(self.i, "':' is expected after the key");
                    }
                    self.i += 1;
                    let v = self.value(depth + 1)?;
                    o.push((k, v));
                    self.ws()?;
                    match self.b.get(self.i) {
                        Some(b',') => {
                            self.i += 1;
                            self.trailing()?;
                        }
                        Some(b'}') => {}
                        None => return self.err(start, "object is not closed"),
                        _ => return self.err(self.i, "',' or '}' is expected"),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    self.ws()?;
                    match self.b.get(self.i) {
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Value::Array(a));
                        }
                        None => return self.err(start, "array is not closed"),
                        _ => {}
                    }
                    a.push(self.value(depth + 1)?);
                    self.ws()?;
                    match self.b.get(self.i) {
                        Some(b',') => {
                            self.i += 1;
                            self.trailing()?;
                        }
                        Some(b']') => {}
                        None => return self.err(start, "array is not closed"),
                        _ => return self.err(self.i, "',' or ']' is expected"),
                    }
                }
            }
            Some(b'"') => self.string().map(Value::Str),
            Some(b't') if self.b[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if self.b[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Value::Bool(false))
            }
            Some(b'n') if self.b[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Value::Null)
            }
            Some(c) if *c == b'-' || c.is_ascii_digit() => self.number(),
            Some(_) => {
                let c = self.s[self.i..].chars().next().unwrap_or(' ');
                self.err(start, format!("unexpected '{c}'"))
            }
        }
    }

    fn number(&mut self) -> Result<Value, Error> {
        let start = self.i;
        if self.b[self.i] == b'-' {
            self.i += 1;
        }
        let digits = |p: &mut P| {
            let s = p.i;
            while p.i < p.b.len() && p.b[p.i].is_ascii_digit() {
                p.i += 1;
            }
            p.i - s
        };
        let int_start = self.i;
        if digits(self) == 0 {
            return self.err(start, "a digit is expected");
        }
        if self.b[int_start] == b'0' && self.i - int_start > 1 {
            return self.err(int_start, "numbers do not start with 0");
        }
        let mut float = false;
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            float = true;
            if digits(self) == 0 {
                return self.err(self.i, "a digit is expected after '.'");
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            float = true;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                return self.err(self.i, "a digit is expected in the exponent");
            }
        }
        let t = &self.s[start..self.i];
        if !float {
            if let Ok(n) = t.parse::<i64>() {
                return Ok(Value::Int(n));
            }
        }
        t.parse::<f64>()
            .map(Value::Float)
            .or_else(|_| self.err(start, "bad number"))
    }

    fn string(&mut self) -> Result<String, Error> {
        let start = self.i;
        self.i += 1;
        let mut out = String::new();
        loop {
            let Some(&c) = self.b.get(self.i) else {
                return self.err(start, "string is not closed");
            };
            match c {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    let e = self.b.get(self.i + 1).copied();
                    self.i += 2;
                    match e {
                        Some(b'"') => out.push('"'),
                        Some(b'\\') => out.push('\\'),
                        Some(b'/') => out.push('/'),
                        Some(b'b') => out.push('\u{8}'),
                        Some(b'f') => out.push('\u{c}'),
                        Some(b'n') => out.push('\n'),
                        Some(b'r') => out.push('\r'),
                        Some(b't') => out.push('\t'),
                        Some(b'u') => {
                            let hi = self.hex4()?;
                            let c = if (0xd800..0xdc00).contains(&hi)
                                && self.b[self.i..].starts_with(b"\\u")
                            {
                                self.i += 2;
                                let lo = self.hex4()?;
                                char::from_u32(
                                    0x10000
                                        + ((hi - 0xd800) << 10)
                                        + (lo.wrapping_sub(0xdc00) & 0x3ff),
                                )
                            } else {
                                char::from_u32(hi)
                            };
                            out.push(c.unwrap_or('\u{fffd}'));
                        }
                        _ => return self.err(self.i - 2, "bad escape"),
                    }
                }
                c if c < 0x20 => {
                    return self.err(self.i, "control character in a string (use \\n, \\t)");
                }
                _ => {
                    let ch = self.s[self.i..].chars().next().unwrap();
                    out.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
    }

    /// After a comma: a closing bracket is a trailing comma.
    fn trailing(&mut self) -> Result<(), Error> {
        let at = self.i - 1;
        self.ws()?;
        if !self.lenient && matches!(self.b.get(self.i), Some(b']' | b'}')) {
            return self.err(at, "trailing comma (allowed in .jsonc)");
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        let h = self
            .s
            .get(self.i..self.i + 4)
            .and_then(|h| u32::from_str_radix(h, 16).ok());
        match h {
            Some(v) => {
                self.i += 4;
                Ok(v)
            }
            None => self.err(self.i, "four hex digits are expected after \\u"),
        }
    }
}

pub fn parse(text: &str) -> Result<Value, Error> {
    parse_with(text, false)
}

/// `lenient`: JSONC, with comments and trailing commas.
pub fn parse_with(text: &str, lenient: bool) -> Result<Value, Error> {
    let mut p = P {
        s: text,
        b: text.as_bytes(),
        i: 0,
        lenient,
    };
    let v = p.value(0)?;
    p.ws()?;
    if p.i < p.b.len() {
        return p.err(p.i, "text after the end of the value");
    }
    Ok(v)
}

/// How to write JSON.
#[derive(Clone, Debug)]
pub struct Style {
    /// Indent with two spaces; `false`: one line.
    pub pretty: bool,
    /// `\uXXXX` for every character outside ASCII.
    pub ascii: bool,
}

impl Style {
    pub fn pretty() -> Style {
        Style {
            pretty: true,
            ascii: false,
        }
    }
}

/// A JSON string literal.
pub fn quote(s: &str, ascii: bool) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c if ascii && !c.is_ascii() => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    o.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn number(f: f64) -> String {
    if f.is_finite() {
        let s = format!("{f}");
        if s.contains(['.', 'e', 'E']) {
            s
        } else {
            format!("{s}.0")
        }
    } else {
        "null".into()
    }
}

pub fn write(v: &Value, style: &Style) -> String {
    let mut o = String::new();
    write_into(v, style, 0, &mut o);
    o
}

fn write_into(v: &Value, st: &Style, depth: usize, o: &mut String) {
    let nl = |o: &mut String, d: usize| {
        if st.pretty {
            o.push('\n');
            o.push_str(&"  ".repeat(d));
        }
    };
    match v {
        Value::Null => o.push_str("null"),
        Value::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => o.push_str(&n.to_string()),
        Value::Float(f) => o.push_str(&number(*f)),
        Value::Str(s) => o.push_str(&quote(s, st.ascii)),
        Value::Array(a) if a.is_empty() => o.push_str("[]"),
        Value::Object(m) if m.is_empty() => o.push_str("{}"),
        Value::Array(a) => {
            o.push('[');
            for (k, x) in a.iter().enumerate() {
                if k > 0 {
                    o.push(',');
                }
                nl(o, depth + 1);
                write_into(x, st, depth + 1, o);
            }
            nl(o, depth);
            o.push(']');
        }
        Value::Object(m) => {
            o.push('{');
            for (k, (key, x)) in m.iter().enumerate() {
                if k > 0 {
                    o.push(',');
                }
                nl(o, depth + 1);
                o.push_str(&quote(key, st.ascii));
                o.push_str(if st.pretty { ": " } else { ":" });
                write_into(x, st, depth + 1, o);
            }
            nl(o, depth);
            o.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let src =
            r#"{"a": [1, -2.5e3, true, null], "s": "Тбилиси \"q\" \u00e9 \ud83d\ude00", "o": {}}"#;
        let v = parse(src).unwrap();
        assert_eq!(v.get("s").unwrap().as_str(), Some("Тбилиси \"q\" é 😀"));
        assert_eq!(parse(&write(&v, &Style::pretty())).unwrap(), v);
        let ascii = write(
            v.get("s").unwrap(),
            &Style {
                pretty: false,
                ascii: true,
            },
        );
        assert_eq!(
            ascii,
            r#""\u0422\u0431\u0438\u043b\u0438\u0441\u0438 \"q\" \u00e9 \ud83d\ude00""#
        );
    }

    #[test]
    fn errors_have_positions() {
        let e = parse("{\n  \"a\": 1,\n  \"b\" 2\n}").unwrap_err();
        assert_eq!((e.line, e.col), (3, 7), "{e}");
        let e = parse("[1, 2").unwrap_err();
        assert_eq!((e.line, e.col), (1, 1));
        assert!(e.message.contains("not closed"));
        assert!(
            parse("{\"a\": 1, \"a\": 2}")
                .unwrap_err()
                .message
                .contains("duplicate")
        );
        assert!(parse("01").is_err());
        assert!(parse("\"a\nb\"").is_err());
        // JSONC: comments and trailing commas.
        assert!(parse_with("// c\n{\"a\": [1, 2,], /* x */}", true).is_ok());
        assert!(
            parse("[1, 2,]")
                .unwrap_err()
                .message
                .contains("trailing comma")
        );
        assert!(parse("// c\n1").unwrap_err().message.contains("comments"));
    }
}
