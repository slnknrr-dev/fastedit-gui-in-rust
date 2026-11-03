// SPDX-License-Identifier: AGPL-3.0-or-later
//! Line-by-line syntax highlighting. A small state carries block comments and
//! similar constructs from one line to the next.

use crate::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Tag,
    Attr,
    Key,
    Heading,
    Code,
    Punct,
}

/// `[start, end)` in UTF-16 units of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub tok: Tok,
}

/// State at the start of a line. 0 is "nothing open".
pub type State = u8;
const BLOCK_COMMENT: State = 1;
const HTML_COMMENT: State = 2;
const TEMPLATE: State = 3;
const IN_TAG: State = 4;
const FENCE: State = 5;

const JS_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "declare",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "keyof",
    "let",
    "module",
    "namespace",
    "new",
    "null",
    "of",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "set",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

fn ch(u: u16) -> char {
    char::from_u32(u as u32).unwrap_or('\u{fffd}')
}

fn ident_start(u: u16) -> bool {
    let c = ch(u);
    c.is_alphabetic() || c == '_' || c == '$'
}

fn ident_part(u: u16) -> bool {
    let c = ch(u);
    c.is_alphanumeric() || c == '_' || c == '$'
}

struct Lexer<'a> {
    t: &'a [u16],
    i: usize,
    out: Vec<Span>,
}

impl<'a> Lexer<'a> {
    fn new(t: &'a [u16]) -> Self {
        Lexer {
            t,
            i: 0,
            out: Vec::new(),
        }
    }
    fn at(&self, k: usize) -> Option<char> {
        self.t.get(self.i + k).map(|&u| ch(u))
    }
    fn starts(&self, s: &str) -> bool {
        s.encode_utf16()
            .enumerate()
            .all(|(k, u)| self.t.get(self.i + k) == Some(&u))
    }
    fn push(&mut self, start: usize, tok: Tok) {
        if self.i > start {
            self.out.push(Span {
                start,
                end: self.i,
                tok,
            });
        }
    }
    fn rest(&mut self, tok: Tok) {
        let s = self.i;
        self.i = self.t.len();
        self.push(s, tok);
    }
    /// Until `end` (consumed); returns whether it was found.
    fn until(&mut self, end: &str) -> bool {
        while self.i < self.t.len() {
            if self.starts(end) {
                self.i += end.encode_utf16().count();
                return true;
            }
            self.i += 1;
        }
        false
    }
    /// A quoted string starting at the quote; handles backslash escapes.
    fn string(&mut self, q: char) -> bool {
        let s = self.i;
        self.i += 1;
        let mut closed = false;
        while let Some(c) = self.at(0) {
            self.i += 1;
            if c == '\\' {
                self.i += 1;
            } else if c == q {
                closed = true;
                break;
            }
        }
        self.i = self.i.min(self.t.len());
        self.push(s, Tok::String);
        closed
    }
    fn number(&mut self) {
        let s = self.i;
        while self
            .at(0)
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        {
            self.i += 1;
        }
        self.push(s, Tok::Number);
    }
    fn word(&self) -> String {
        let mut k = self.i;
        while k < self.t.len() && ident_part(self.t[k]) {
            k += 1;
        }
        String::from_utf16_lossy(&self.t[self.i..k])
    }
    fn next_non_space(&self, from: usize) -> Option<char> {
        self.t[from.min(self.t.len())..]
            .iter()
            .map(|&u| ch(u))
            .find(|c| !c.is_whitespace())
    }
}

fn js(t: &[u16], mut state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    if state == BLOCK_COMMENT {
        let found = l.until("*/");
        l.push(0, Tok::Comment);
        if !found {
            return (l.out, BLOCK_COMMENT);
        }
        state = 0;
    } else if state == TEMPLATE {
        let found = l.until("`");
        l.push(0, Tok::String);
        if !found {
            return (l.out, TEMPLATE);
        }
        state = 0;
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        if l.starts("//") {
            l.rest(Tok::Comment);
        } else if l.starts("/*") {
            l.i += 2;
            let found = l.until("*/");
            l.push(s, Tok::Comment);
            if !found {
                return (l.out, BLOCK_COMMENT);
            }
        } else if c == '`' {
            l.i += 1;
            let found = l.until("`");
            l.push(s, Tok::String);
            if !found {
                return (l.out, TEMPLATE);
            }
        } else if c == '"' || c == '\'' {
            l.string(c);
        } else if c.is_ascii_digit() {
            l.number();
        } else if ident_start(t[l.i]) {
            let w = l.word();
            l.i += w.encode_utf16().count();
            if JS_KEYWORDS.contains(&w.as_str()) {
                l.push(s, Tok::Keyword);
            } else if l.next_non_space(l.i) == Some('(') {
                l.push(s, Tok::Function);
            }
        } else {
            l.i += 1;
        }
    }
    (l.out, state)
}

fn css(t: &[u16], state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    if state == BLOCK_COMMENT {
        let found = l.until("*/");
        l.push(0, Tok::Comment);
        if !found {
            return (l.out, BLOCK_COMMENT);
        }
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        if l.starts("/*") {
            l.i += 2;
            let found = l.until("*/");
            l.push(s, Tok::Comment);
            if !found {
                return (l.out, BLOCK_COMMENT);
            }
        } else if c == '"' || c == '\'' {
            l.string(c);
        } else if c == '@' {
            l.i += 1;
            let w = l.word();
            l.i += w.encode_utf16().count();
            l.push(s, Tok::Keyword);
        } else if c == '#' && l.at(1).is_some_and(|d| d.is_ascii_hexdigit()) {
            l.i += 1;
            l.number();
            l.out.last_mut().unwrap().start = s;
        } else if c.is_ascii_digit() || (c == '.' && l.at(1).is_some_and(|d| d.is_ascii_digit())) {
            l.number();
            while l.at(0) == Some('%') {
                l.i += 1;
            }
        } else if ident_start(t[l.i]) || c == '-' {
            while l
                .at(0)
                .is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_')
            {
                l.i += 1;
            }
            if l.next_non_space(l.i) == Some(':') {
                // "color:" is a property; "a:hover" in a selector looks the same,
                // so only lines with an indent or a brace count as declarations.
                let decl = t.iter().take_while(|&&u| ch(u).is_whitespace()).count() > 0
                    || t[..s].iter().any(|&u| ch(u) == '{' || ch(u) == ';');
                if decl {
                    l.push(s, Tok::Key);
                }
            }
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

fn html(t: &[u16], mut state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    loop {
        match state {
            HTML_COMMENT => {
                let s = l.i;
                let found = l.until("-->");
                l.push(s, Tok::Comment);
                if !found {
                    return (l.out, HTML_COMMENT);
                }
                state = 0;
            }
            IN_TAG => {
                while let Some(c) = l.at(0) {
                    let s = l.i;
                    if c == '>' || l.starts("/>") {
                        l.i += if c == '>' { 1 } else { 2 };
                        l.push(s, Tok::Tag);
                        state = 0;
                        break;
                    } else if c == '"' || c == '\'' {
                        l.string(c);
                    } else if ident_start(t[l.i]) {
                        while l.at(0).is_some_and(|c| {
                            c.is_alphanumeric() || c == '-' || c == ':' || c == '_'
                        }) {
                            l.i += 1;
                        }
                        l.push(s, Tok::Attr);
                    } else {
                        l.i += 1;
                    }
                }
                if state == IN_TAG {
                    return (l.out, IN_TAG);
                }
            }
            _ => {
                let Some(c) = l.at(0) else { return (l.out, 0) };
                let s = l.i;
                if l.starts("<!--") {
                    l.i += 4;
                    let found = l.until("-->");
                    l.push(s, Tok::Comment);
                    if !found {
                        return (l.out, HTML_COMMENT);
                    }
                } else if c == '<'
                    && l.at(1)
                        .is_some_and(|d| d.is_alphabetic() || d == '/' || d == '!')
                {
                    l.i += 1;
                    while l
                        .at(0)
                        .is_some_and(|c| c.is_alphanumeric() || c == '/' || c == '!' || c == '-')
                    {
                        l.i += 1;
                    }
                    l.push(s, Tok::Tag);
                    state = IN_TAG;
                } else if c == '&' {
                    while l.at(0).is_some_and(|c| c != ';' && !c.is_whitespace()) {
                        l.i += 1;
                    }
                    if l.at(0) == Some(';') {
                        l.i += 1;
                    }
                    l.push(s, Tok::Keyword);
                } else {
                    l.i += 1;
                }
            }
        }
    }
}

fn json(t: &[u16]) -> Vec<Span> {
    let mut l = Lexer::new(t);
    while let Some(c) = l.at(0) {
        let s = l.i;
        if c == '"' {
            l.string('"');
            if l.next_non_space(l.i) == Some(':') {
                l.out.last_mut().unwrap().tok = Tok::Key;
            }
        } else if c == '-' || c.is_ascii_digit() {
            l.i += 1;
            l.number();
            l.out.last_mut().unwrap().start = s;
        } else if ident_start(t[l.i]) {
            let w = l.word();
            l.i += w.encode_utf16().count();
            if matches!(w.as_str(), "true" | "false" | "null") {
                l.push(s, Tok::Keyword);
            }
        } else {
            l.i += 1;
        }
    }
    l.out
}

/// YAML, TOML, INI: `key: value` / `key = value`, `[section]`, comments.
fn keyed(t: &[u16], lang: Language) -> Vec<Span> {
    let mut l = Lexer::new(t);
    let sep = if lang == Language::Yaml { ':' } else { '=' };
    let comment = |c: char| c == '#' || (lang == Language::Ini && c == ';');
    while l.at(0).is_some_and(|c| c.is_whitespace()) {
        l.i += 1;
    }
    let first = l.i;
    if lang == Language::Yaml && (l.starts("---") || l.starts("...")) {
        l.rest(Tok::Punct);
        return l.out;
    }
    if lang == Language::Yaml && l.starts("- ") {
        l.i += 1;
        l.push(first, Tok::Punct);
        while l.at(0) == Some(' ') {
            l.i += 1;
        }
    }
    if l.at(0) == Some('[') && lang != Language::Yaml {
        l.until("]");
        l.push(first, Tok::Tag);
    } else if l.at(0).is_some_and(comment) {
        l.rest(Tok::Comment);
        return l.out;
    } else {
        // key
        let ks = l.i;
        let mut k = l.i;
        while k < t.len() && ch(t[k]) != sep && !comment(ch(t[k])) && ch(t[k]) != '"' {
            k += 1;
        }
        if k < t.len() && ch(t[k]) == sep && k > ks {
            l.i = k;
            l.push(ks, Tok::Key);
            l.i = k + 1;
        }
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        if comment(c) && (s == 0 || ch(t[s - 1]).is_whitespace()) {
            l.rest(Tok::Comment);
        } else if c == '"' || (c == '\'' && lang != Language::Ini) {
            l.string(c);
        } else if (c.is_ascii_digit() || c == '-')
            && (s == 0 || !ident_part(t[s - 1]))
            && lang != Language::Ini
        {
            l.i += 1;
            l.number();
            if let Some(last) = l.out.last_mut() {
                last.start = s;
            }
        } else if ident_start(t[l.i]) {
            let w = l.word();
            l.i += w.encode_utf16().count();
            if matches!(
                w.as_str(),
                "true" | "false" | "null" | "yes" | "no" | "on" | "off" | "inf" | "nan"
            ) {
                l.push(s, Tok::Keyword);
            }
        } else {
            l.i += 1;
        }
    }
    l.out
}

/// nginx mime.types: `type/subtype ext ext;`
fn mime_types(t: &[u16]) -> Vec<Span> {
    let mut l = Lexer::new(t);
    while l.at(0).is_some_and(|c| c.is_whitespace()) {
        l.i += 1;
    }
    if l.at(0) == Some('#') {
        l.rest(Tok::Comment);
        return l.out;
    }
    let s = l.i;
    while l
        .at(0)
        .is_some_and(|c| !c.is_whitespace() && c != ';' && c != '{')
    {
        l.i += 1;
    }
    let w = String::from_utf16_lossy(&t[s..l.i]);
    l.push(s, if w == "types" { Tok::Keyword } else { Tok::Key });
    while let Some(c) = l.at(0) {
        let s = l.i;
        l.i += 1;
        if matches!(c, ';' | '{' | '}') {
            l.push(s, Tok::Punct);
        }
    }
    l.out
}

fn markdown(t: &[u16], state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    let trimmed = t.iter().skip_while(|&&u| ch(u) == ' ').map(|&u| ch(u));
    let fence = trimmed.clone().take(3).collect::<String>() == "```";
    if state == FENCE {
        l.rest(Tok::Code);
        return (l.out, if fence { 0 } else { FENCE });
    }
    if fence {
        l.rest(Tok::Code);
        return (l.out, FENCE);
    }
    match trimmed.clone().next() {
        Some('#') => {
            l.rest(Tok::Heading);
            return (l.out, 0);
        }
        Some('>') => {
            l.rest(Tok::Comment);
            return (l.out, 0);
        }
        _ => {}
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        if c == '`' {
            l.i += 1;
            l.until("`");
            l.push(s, Tok::Code);
        } else if c == '[' {
            if l.until("](") && l.until(")") {
                l.push(s, Tok::Function);
            }
        } else if (c == '*' || c == '_') && l.at(1) == Some(c) {
            l.i += 2;
            let close: String = [c, c].iter().collect();
            l.until(&close);
            l.push(s, Tok::Keyword);
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

/// Highlight one line. `state` is the state at its start; returns the spans and
/// the state at the start of the next line.
pub fn line(lang: Language, text: &[u16], state: State) -> (Vec<Span>, State) {
    match lang {
        Language::Plain => (Vec::new(), 0),
        Language::JavaScript => js(text, state),
        Language::Css => css(text, state),
        Language::Html => html(text, state),
        Language::Json => (json(text), 0),
        Language::Yaml | Language::Toml | Language::Ini => (keyed(text, lang), 0),
        Language::MimeTypes => (mime_types(text), 0),
        Language::Markdown => markdown(text, state),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(lang: Language, s: &str, state: State) -> (Vec<(String, Tok)>, State) {
        let w: Vec<u16> = s.encode_utf16().collect();
        let (spans, st) = line(lang, &w, state);
        (
            spans
                .iter()
                .map(|p| (String::from_utf16_lossy(&w[p.start..p.end]), p.tok))
                .collect(),
            st,
        )
    }

    #[test]
    fn javascript() {
        let (t, st) = toks(
            Language::JavaScript,
            "const x = f(\"a\\\"b\", 42); // hi",
            0,
        );
        assert_eq!(
            t,
            vec![
                ("const".into(), Tok::Keyword),
                ("f".into(), Tok::Function),
                ("\"a\\\"b\"".into(), Tok::String),
                ("42".into(), Tok::Number),
                ("// hi".into(), Tok::Comment)
            ]
        );
        assert_eq!(st, 0);
        let (_, st) = toks(Language::JavaScript, "a /* open", 0);
        assert_eq!(st, BLOCK_COMMENT);
        let (t, st) = toks(Language::JavaScript, "still */ return", st);
        assert_eq!(
            t,
            vec![
                ("still */".into(), Tok::Comment),
                ("return".into(), Tok::Keyword)
            ]
        );
        assert_eq!(st, 0);
    }

    #[test]
    fn json_keys_and_values() {
        let (t, _) = toks(Language::Json, r#"{"a": "b", "n": -1.5, "t": true}"#, 0);
        let kinds: Vec<Tok> = t.iter().map(|x| x.1).collect();
        assert_eq!(
            kinds,
            vec![
                Tok::Key,
                Tok::String,
                Tok::Key,
                Tok::Number,
                Tok::Key,
                Tok::Keyword
            ]
        );
    }

    #[test]
    fn html_tags_across_lines() {
        let (t, st) = toks(Language::Html, "<a href=\"x\"", 0);
        assert_eq!(t[0], ("<a".into(), Tok::Tag));
        assert_eq!(t[1], ("href".into(), Tok::Attr));
        assert_eq!(st, IN_TAG);
        let (t, st) = toks(Language::Html, "class=y>text<!-- c -->", st);
        assert_eq!(t.last().unwrap().1, Tok::Comment);
        assert_eq!(st, 0);
    }

    #[test]
    fn config_files() {
        let (t, _) = toks(Language::Toml, "name = \"fast\" # c", 0);
        assert_eq!(
            t,
            vec![
                ("name ".into(), Tok::Key),
                ("\"fast\"".into(), Tok::String),
                ("# c".into(), Tok::Comment)
            ]
        );
        let (t, _) = toks(Language::Ini, "[core]", 0);
        assert_eq!(t[0].1, Tok::Tag);
        let (t, _) = toks(Language::Yaml, "  - port: 8080", 0);
        assert_eq!(
            t.iter().map(|x| x.1).collect::<Vec<_>>(),
            vec![Tok::Punct, Tok::Key, Tok::Number]
        );
        let (t, _) = toks(Language::MimeTypes, "    text/html  html htm;", 0);
        assert_eq!(t[0], ("text/html".into(), Tok::Key));
    }

    #[test]
    fn markdown_fences() {
        let (_, st) = toks(Language::Markdown, "  ```powershell", 0);
        assert_eq!(st, FENCE, "indented fence");
        let (t, _) = toks(Language::Markdown, "  cargo build", st);
        assert_eq!(t[0].1, Tok::Code);
        let (_, st) = toks(Language::Markdown, "```rust", 0);
        assert_eq!(st, FENCE);
        let (t, st) = toks(Language::Markdown, "let x = 1;", st);
        assert_eq!(t[0].1, Tok::Code);
        let (_, st) = toks(Language::Markdown, "```", st);
        assert_eq!(st, 0);
        let (t, _) = toks(Language::Markdown, "# Title", 0);
        assert_eq!(t[0].1, Tok::Heading);
    }

    #[test]
    fn css_declarations() {
        let (t, st) = toks(Language::Css, "  color: #fff; /* x", 0);
        assert_eq!(t[0], ("color".into(), Tok::Key));
        assert_eq!(t[1], ("#fff".into(), Tok::Number));
        assert_eq!(st, BLOCK_COMMENT);
    }
}
