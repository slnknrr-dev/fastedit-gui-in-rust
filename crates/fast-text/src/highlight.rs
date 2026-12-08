// SPDX-License-Identifier: AGPL-3.0-or-later
//! Line-by-line syntax highlighting. A small state carries block comments and
//! similar constructs from one line to the next.

use crate::{Language, code};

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
const CDATA: State = 13;

/// TypeScript on top of the JavaScript keywords.
const TS_KEYWORDS: &[&str] = &[
    "accessor",
    "any",
    "asserts",
    "bigint",
    "boolean",
    "infer",
    "is",
    "never",
    "number",
    "object",
    "out",
    "override",
    "satisfies",
    "string",
    "symbol",
    "unique",
    "unknown",
];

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

pub(crate) fn ch(u: u16) -> char {
    char::from_u32(u as u32).unwrap_or('\u{fffd}')
}

pub(crate) fn ident_start(u: u16) -> bool {
    let c = ch(u);
    c.is_alphabetic() || c == '_' || c == '$'
}

pub(crate) fn ident_part(u: u16) -> bool {
    let c = ch(u);
    c.is_alphanumeric() || c == '_' || c == '$'
}

pub(crate) struct Lexer<'a> {
    pub(crate) t: &'a [u16],
    pub(crate) i: usize,
    pub(crate) out: Vec<Span>,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new(t: &'a [u16]) -> Self {
        Lexer {
            t,
            i: 0,
            out: Vec::new(),
        }
    }
    pub(crate) fn at(&self, k: usize) -> Option<char> {
        self.t.get(self.i + k).map(|&u| ch(u))
    }
    pub(crate) fn starts(&self, s: &str) -> bool {
        s.encode_utf16()
            .enumerate()
            .all(|(k, u)| self.t.get(self.i + k) == Some(&u))
    }
    pub(crate) fn push(&mut self, start: usize, tok: Tok) {
        if self.i > start {
            self.out.push(Span {
                start,
                end: self.i,
                tok,
            });
        }
    }
    pub(crate) fn rest(&mut self, tok: Tok) {
        let s = self.i;
        self.i = self.t.len();
        self.push(s, tok);
    }
    /// Until `end` (consumed); returns whether it was found.
    pub(crate) fn until(&mut self, end: &str) -> bool {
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
    pub(crate) fn string(&mut self, q: char) -> bool {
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
    pub(crate) fn number(&mut self) {
        let s = self.i;
        while self
            .at(0)
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        {
            self.i += 1;
        }
        self.push(s, Tok::Number);
    }
    /// A number whose sign or prefix starts at `s`.
    pub(crate) fn number_from(&mut self, s: usize) {
        let n = self.out.len();
        self.number();
        if self.out.len() > n {
            self.out.last_mut().unwrap().start = s;
        } else if self.t[s..self.i].iter().any(|&u| ch(u).is_ascii_digit()) {
            self.push(s, Tok::Number);
        }
    }
    pub(crate) fn word(&self) -> String {
        let mut k = self.i;
        while k < self.t.len() && ident_part(self.t[k]) {
            k += 1;
        }
        String::from_utf16_lossy(&self.t[self.i..k])
    }
    pub(crate) fn next_non_space(&self, from: usize) -> Option<char> {
        self.t[from.min(self.t.len())..]
            .iter()
            .map(|&u| ch(u))
            .find(|c| !c.is_whitespace())
    }
}

fn js(t: &[u16], mut state: State, ts: bool) -> (Vec<Span>, State) {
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
            if JS_KEYWORDS.contains(&w.as_str()) || (ts && TS_KEYWORDS.contains(&w.as_str())) {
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
            l.number_from(s);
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
            l.i = l.i.max(s + 1);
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
            CDATA => {
                let s = l.i;
                let found = l.until("]]>");
                l.push(s, Tok::String);
                if !found {
                    return (l.out, CDATA);
                }
                state = 0;
            }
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
                        // `$` starts an identifier but is not part of a name here.
                        l.i = l.i.max(s + 1);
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
                if l.starts("<![CDATA[") {
                    l.i += 9;
                    let found = l.until("]]>");
                    l.push(s, Tok::String);
                    if !found {
                        return (l.out, CDATA);
                    }
                } else if l.starts("<!--") {
                    l.i += 4;
                    let found = l.until("-->");
                    l.push(s, Tok::Comment);
                    if !found {
                        return (l.out, HTML_COMMENT);
                    }
                } else if c == '<'
                    && l.at(1)
                        .is_some_and(|d| d.is_alphabetic() || d == '/' || d == '!' || d == '?')
                {
                    l.i += 1;
                    while l.at(0).is_some_and(|c| {
                        c.is_alphanumeric() || c == '/' || c == '!' || c == '-' || c == '?'
                    }) {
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
            l.number_from(s);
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
            l.number_from(s);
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

/// The marker of a list item (`-`, `*`, `+`, `1.`, `1)`) and its task box
/// (`[ ]`, `[x]`), at the start of the line.
fn list_item(l: &mut Lexer) {
    while l.at(0) == Some(' ') || l.at(0) == Some('\t') {
        l.i += 1;
    }
    let s = l.i;
    match l.at(0) {
        Some('-' | '*' | '+') => l.i += 1,
        Some(c) if c.is_ascii_digit() => {
            while l.at(0).is_some_and(|c| c.is_ascii_digit()) && l.i - s < 9 {
                l.i += 1;
            }
            if !matches!(l.at(0), Some('.' | ')')) {
                l.i = s;
                return;
            }
            l.i += 1;
        }
        _ => return,
    }
    if !matches!(l.at(0), Some(' ' | '\t') | None) {
        // `-x`, `**bold**`, `3.14`: not a list.
        l.i = s;
        return;
    }
    l.push(s, Tok::Punct);
    while l.at(0) == Some(' ') || l.at(0) == Some('\t') {
        l.i += 1;
    }
    let b = l.i;
    if l.at(0) == Some('[')
        && matches!(l.at(1), Some(' ' | 'x' | 'X'))
        && l.at(2) == Some(']')
        && matches!(l.at(3), Some(' ' | '\t') | None)
    {
        l.i += 3;
        l.push(b, Tok::Keyword);
    }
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
    list_item(&mut l);
    while let Some(c) = l.at(0) {
        let s = l.i;
        if c == '`' {
            l.i += 1;
            l.until("`");
            l.push(s, Tok::Code);
        } else if c == '[' {
            // A link is `[text](target)`; any other bracket is text.
            l.i += 1;
            let mut depth = 1;
            while let Some(c) = l.at(0) {
                match c {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    _ => {}
                }
                l.i += 1;
                if depth == 0 {
                    break;
                }
            }
            if depth == 0 && l.at(0) == Some('(') && l.until(")") {
                l.push(s, Tok::Function);
            } else {
                l.i = s + 1;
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
        Language::JavaScript => js(text, state, false),
        Language::TypeScript => js(text, state, true),
        Language::Css => css(text, state),
        Language::Html | Language::Xml => html(text, state),
        Language::Json => (json(text), 0),
        Language::Yaml | Language::Toml | Language::Ini => (keyed(text, lang), 0),
        Language::MimeTypes => (mime_types(text), 0),
        Language::Markdown => markdown(text, state),
        Language::C => code::clike(code::Family::C, text, state),
        Language::Cpp => code::clike(code::Family::Cpp, text, state),
        Language::Rust => code::clike(code::Family::Rust, text, state),
        Language::Go => code::clike(code::Family::Go, text, state),
        Language::Zig => code::clike(code::Family::Zig, text, state),
        Language::Makefile => code::makefile(text, state),
        Language::Shell => code::shell(text, state),
        Language::PowerShell => code::powershell(text, state),
        Language::Batch => code::batch(text, state),
        Language::Ignore => (code::ignore(text), 0),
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
    fn markdown_task_lists() {
        let (t, _) = toks(Language::Markdown, "- [ ] see `x` and **b**", 0);
        assert_eq!(
            t,
            vec![
                ("-".into(), Tok::Punct),
                ("[ ]".into(), Tok::Keyword),
                ("`x`".into(), Tok::Code),
                ("**b**".into(), Tok::Keyword),
            ]
        );
        let (t, _) = toks(Language::Markdown, "  12. [x] read [docs](https://d)", 0);
        assert_eq!(
            t,
            vec![
                ("12.".into(), Tok::Punct),
                ("[x]".into(), Tok::Keyword),
                ("[docs](https://d)".into(), Tok::Function),
            ]
        );
        // Brackets that are not links leave the rest of the line alone.
        let (t, _) = toks(Language::Markdown, "a [b] `c`", 0);
        assert_eq!(t, vec![("`c`".into(), Tok::Code)]);
        let (t, _) = toks(Language::Markdown, "**bold** -x 3.14", 0);
        assert_eq!(t, vec![("**bold**".into(), Tok::Keyword)]);
        let (t, _) = toks(Language::Markdown, "[a [b] c](u)", 0);
        assert_eq!(t, vec![("[a [b] c](u)".into(), Tok::Function)]);
    }

    #[test]
    fn css_declarations() {
        let (t, st) = toks(Language::Css, "  color: #fff; /* x", 0);
        assert_eq!(t[0], ("color".into(), Tok::Key));
        assert_eq!(t[1], ("#fff".into(), Tok::Number));
        assert_eq!(st, BLOCK_COMMENT);
    }
}

#[cfg(test)]
mod more_tests {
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
    fn typescript_and_xml() {
        let (t, _) = toks(Language::TypeScript, "let x: unknown = y satisfies T;", 0);
        assert!(t.contains(&("unknown".into(), Tok::Keyword)));
        assert!(t.contains(&("satisfies".into(), Tok::Keyword)));
        let (t, _) = toks(Language::JavaScript, "let unknown = 1", 0);
        assert!(!t.contains(&("unknown".into(), Tok::Keyword)));
        let (t, _) = toks(Language::Xml, "<?xml version=\"1.0\"?>", 0);
        assert_eq!(t[0], ("<?xml".into(), Tok::Tag));
        let (_, st) = toks(Language::Xml, "<a><![CDATA[ x < y", 0);
        assert_eq!(st, CDATA);
        let (t, st) = toks(Language::Xml, "]]></a>", st);
        assert_eq!(t[0], ("]]>".into(), Tok::String));
        assert_eq!(st, 0);
    }
}
