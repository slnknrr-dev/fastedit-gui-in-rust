// SPDX-License-Identifier: AGPL-3.0-or-later
//! Highlighters for programming languages and shell scripts: the C family
//! (C and C++ of every standard, with the preprocessor), Rust, Go, Zig,
//! Makefiles, sh, PowerShell, batch files and ignore files.

use crate::highlight::{Lexer, Span, State, Tok, ch, ident_part, ident_start};

pub(crate) const BLOCK_COMMENT: State = 1;
const RAW_BACKTICK: State = 6;
const DQ_STRING: State = 8;
const SQ_STRING: State = 9;
const PS_COMMENT: State = 10;
const PS_HERE_DQ: State = 11;
const PS_HERE_SQ: State = 12;
const CPP_RAW: State = 15;
/// Rust: nested block comments, depth 1..=31.
const RUST_COMMENT: State = 32;
/// Rust: raw string with 0..=63 `#`.
const RUST_RAW: State = 64;

// ---------- keyword lists ----------

/// C89 to C23, with the underscore spellings and their C23 aliases.
const C_KEYWORDS: &[&str] = &[
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_BitInt",
    "_Bool",
    "_Complex",
    "_Decimal128",
    "_Decimal32",
    "_Decimal64",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Pragma",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "asm",
    "auto",
    "break",
    "case",
    "const",
    "constexpr",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extern",
    "false",
    "for",
    "goto",
    "if",
    "inline",
    "nullptr",
    "register",
    "restrict",
    "return",
    "sizeof",
    "static",
    "static_assert",
    "struct",
    "switch",
    "thread_local",
    "true",
    "typedef",
    "typeof",
    "typeof_unqual",
    "union",
    "volatile",
    "while",
];

/// C++98 to C++26, with the alternative operator spellings.
const CPP_KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "auto",
    "bitand",
    "bitor",
    "break",
    "case",
    "catch",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "contract_assert",
    "decltype",
    "default",
    "delete",
    "do",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "final",
    "for",
    "friend",
    "goto",
    "if",
    "import",
    "inline",
    "module",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "override",
    "post",
    "pre",
    "private",
    "protected",
    "public",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "sizeof",
    "static",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "template",
    "this",
    "thread_local",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "using",
    "virtual",
    "volatile",
    "while",
    "xor",
    "xor_eq",
];

const C_TYPES: &[&str] = &[
    "bool",
    "char",
    "char16_t",
    "char32_t",
    "char8_t",
    "double",
    "float",
    "int",
    "int16_t",
    "int32_t",
    "int64_t",
    "int8_t",
    "intptr_t",
    "long",
    "ptrdiff_t",
    "short",
    "signed",
    "size_t",
    "ssize_t",
    "uint16_t",
    "uint32_t",
    "uint64_t",
    "uint8_t",
    "uintptr_t",
    "unsigned",
    "void",
    "wchar_t",
];

const RUST_KEYWORDS: &[&str] = &[
    "Self",
    "abstract",
    "as",
    "async",
    "await",
    "become",
    "box",
    "break",
    "const",
    "continue",
    "crate",
    "do",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "final",
    "fn",
    "for",
    "gen",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "macro",
    "macro_rules",
    "match",
    "mod",
    "move",
    "mut",
    "override",
    "priv",
    "pub",
    "ref",
    "return",
    "self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "try",
    "type",
    "typeof",
    "union",
    "unsafe",
    "unsized",
    "use",
    "virtual",
    "where",
    "while",
    "yield",
];

const RUST_TYPES: &[&str] = &[
    "Box", "Option", "Result", "String", "Vec", "bool", "char", "f32", "f64", "i128", "i16", "i32",
    "i64", "i8", "isize", "str", "u128", "u16", "u32", "u64", "u8", "usize",
];

const GO_KEYWORDS: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "false",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "iota",
    "map",
    "nil",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "true",
    "type",
    "var",
];

const GO_TYPES: &[&str] = &[
    "any",
    "bool",
    "byte",
    "comparable",
    "complex128",
    "complex64",
    "error",
    "float32",
    "float64",
    "int",
    "int16",
    "int32",
    "int64",
    "int8",
    "rune",
    "string",
    "uint",
    "uint16",
    "uint32",
    "uint64",
    "uint8",
    "uintptr",
];

const ZIG_KEYWORDS: &[&str] = &[
    "addrspace",
    "align",
    "allowzero",
    "and",
    "anyframe",
    "anytype",
    "asm",
    "async",
    "await",
    "break",
    "callconv",
    "catch",
    "comptime",
    "const",
    "continue",
    "defer",
    "else",
    "enum",
    "errdefer",
    "error",
    "export",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "inline",
    "linksection",
    "noalias",
    "noinline",
    "nosuspend",
    "null",
    "opaque",
    "or",
    "orelse",
    "packed",
    "pub",
    "resume",
    "return",
    "struct",
    "suspend",
    "switch",
    "test",
    "threadlocal",
    "true",
    "try",
    "undefined",
    "union",
    "unreachable",
    "usingnamespace",
    "var",
    "volatile",
    "while",
];

const ZIG_TYPES: &[&str] = &[
    "anyerror",
    "anyopaque",
    "bool",
    "c_char",
    "c_int",
    "c_long",
    "c_longdouble",
    "c_longlong",
    "c_short",
    "c_uint",
    "c_ulong",
    "c_ulonglong",
    "c_ushort",
    "comptime_float",
    "comptime_int",
    "f128",
    "f16",
    "f32",
    "f64",
    "f80",
    "i128",
    "i16",
    "i32",
    "i64",
    "i8",
    "isize",
    "noreturn",
    "type",
    "u128",
    "u16",
    "u32",
    "u64",
    "u8",
    "usize",
    "void",
];

const PREPROCESSOR: &[&str] = &[
    "define",
    "elif",
    "elifdef",
    "elifndef",
    "else",
    "embed",
    "endif",
    "error",
    "if",
    "ifdef",
    "ifndef",
    "import",
    "include",
    "include_next",
    "line",
    "pragma",
    "undef",
    "warning",
];

const SH_KEYWORDS: &[&str] = &[
    "case", "declare", "do", "done", "elif", "else", "esac", "eval", "exec", "exit", "export",
    "fi", "for", "function", "if", "in", "local", "readonly", "return", "select", "set", "shift",
    "source", "then", "time", "trap", "typeset", "unset", "until", "while",
];

const PS_KEYWORDS: &[&str] = &[
    "begin",
    "break",
    "catch",
    "class",
    "clean",
    "continue",
    "data",
    "do",
    "dynamicparam",
    "else",
    "elseif",
    "end",
    "enum",
    "exit",
    "filter",
    "finally",
    "for",
    "foreach",
    "function",
    "hidden",
    "if",
    "in",
    "param",
    "process",
    "return",
    "static",
    "switch",
    "throw",
    "trap",
    "try",
    "until",
    "using",
    "while",
];

const BAT_KEYWORDS: &[&str] = &[
    "call",
    "cd",
    "chdir",
    "cls",
    "copy",
    "defined",
    "del",
    "do",
    "echo",
    "else",
    "endlocal",
    "equ",
    "errorlevel",
    "exist",
    "exit",
    "for",
    "geq",
    "goto",
    "gtr",
    "if",
    "in",
    "leq",
    "lss",
    "md",
    "mkdir",
    "move",
    "neq",
    "not",
    "off",
    "on",
    "pause",
    "popd",
    "pushd",
    "rd",
    "ren",
    "rmdir",
    "set",
    "setlocal",
    "shift",
    "start",
    "title",
    "type",
];

const MAKE_KEYWORDS: &[&str] = &[
    "define", "else", "endef", "endif", "export", "ifdef", "ifeq", "ifndef", "ifneq", "include",
    "override", "private", "sinclude", "undefine", "unexport", "vpath",
];

// ---------- the C family ----------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Family {
    C,
    Cpp,
    Rust,
    Go,
    Zig,
}

impl Family {
    fn keywords(self) -> &'static [&'static str] {
        match self {
            Family::C => C_KEYWORDS,
            Family::Cpp => CPP_KEYWORDS,
            Family::Rust => RUST_KEYWORDS,
            Family::Go => GO_KEYWORDS,
            Family::Zig => ZIG_KEYWORDS,
        }
    }
    fn types(self) -> &'static [&'static str] {
        match self {
            Family::C | Family::Cpp => C_TYPES,
            Family::Rust => RUST_TYPES,
            Family::Go => GO_TYPES,
            Family::Zig => ZIG_TYPES,
        }
    }
}

/// Close a Rust raw string with `hashes` `#`; true when found.
fn rust_raw_end(l: &mut Lexer, hashes: usize) -> bool {
    while let Some(c) = l.at(0) {
        l.i += 1;
        if c == '"' && (0..hashes).all(|k| l.at(k) == Some('#')) {
            l.i += hashes;
            return true;
        }
    }
    false
}

/// Close a C++ raw string `R"delim( … )delim"` with any delimiter.
fn cpp_raw_end(l: &mut Lexer) -> bool {
    while let Some(c) = l.at(0) {
        l.i += 1;
        if c == ')' {
            let mut k = 0;
            while k < 16
                && l.at(k)
                    .is_some_and(|d| d != '"' && d != '(' && d != ')' && !d.is_whitespace())
            {
                k += 1;
            }
            if l.at(k) == Some('"') {
                l.i += k + 1;
                return true;
            }
        }
    }
    false
}

/// Rust nested block comment from depth `depth`; returns the depth left.
fn rust_comment(l: &mut Lexer, mut depth: u8) -> u8 {
    while l.i < l.t.len() && depth > 0 {
        if l.starts("/*") {
            depth = depth.saturating_add(1).min(31);
            l.i += 2;
        } else if l.starts("*/") {
            depth -= 1;
            l.i += 2;
        } else {
            l.i += 1;
        }
    }
    depth
}

pub(crate) fn clike(f: Family, t: &[u16], state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    // The word before: the name after `fn` is a function even before `<`.
    let mut last_kw: Option<String> = None;
    // Carried over from the previous line.
    match state {
        BLOCK_COMMENT => {
            let found = l.until("*/");
            l.push(0, Tok::Comment);
            if !found {
                return (l.out, BLOCK_COMMENT);
            }
        }
        RAW_BACKTICK => {
            let found = l.until("`");
            l.push(0, Tok::String);
            if !found {
                return (l.out, RAW_BACKTICK);
            }
        }
        CPP_RAW => {
            let found = cpp_raw_end(&mut l);
            l.push(0, Tok::String);
            if !found {
                return (l.out, CPP_RAW);
            }
        }
        s if (RUST_COMMENT + 1..RUST_COMMENT + 32).contains(&s) => {
            let depth = rust_comment(&mut l, s - RUST_COMMENT);
            l.push(0, Tok::Comment);
            if depth > 0 {
                return (l.out, RUST_COMMENT + depth);
            }
        }
        s if s >= RUST_RAW => {
            let found = rust_raw_end(&mut l, (s - RUST_RAW) as usize);
            l.push(0, Tok::String);
            if !found {
                return (l.out, s);
            }
        }
        _ => {}
    }
    // The preprocessor: `#include <x>`, `# define X`.
    if matches!(f, Family::C | Family::Cpp) && l.i == 0 {
        let lead = t
            .iter()
            .take_while(|&&u| ch(u) == ' ' || ch(u) == '\t')
            .count();
        if t.get(lead).is_some_and(|&u| ch(u) == '#') {
            let s = lead;
            l.i = lead + 1;
            while l.at(0).is_some_and(|c| c == ' ' || c == '\t') {
                l.i += 1;
            }
            let w = l.word();
            if PREPROCESSOR.contains(&w.as_str()) {
                l.i += w.encode_utf16().count();
                l.push(s, Tok::Tag);
                if matches!(w.as_str(), "include" | "include_next" | "import" | "embed") {
                    while l.at(0).is_some_and(|c| c == ' ' || c == '\t') {
                        l.i += 1;
                    }
                    if l.at(0) == Some('<') {
                        let s = l.i;
                        l.until(">");
                        l.push(s, Tok::String);
                    }
                }
            } else {
                l.i = lead;
            }
        }
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        let prev_ident = s > 0 && ident_part(t[s - 1]);
        if l.starts("//") {
            l.rest(Tok::Comment);
        } else if f == Family::Zig && l.starts("\\\\") {
            // A multiline string line.
            l.rest(Tok::String);
        } else if l.starts("/*") && f != Family::Zig {
            l.i += 2;
            if f == Family::Rust {
                let depth = rust_comment(&mut l, 1);
                l.push(s, Tok::Comment);
                if depth > 0 {
                    return (l.out, RUST_COMMENT + depth);
                }
            } else {
                let found = l.until("*/");
                l.push(s, Tok::Comment);
                if !found {
                    return (l.out, BLOCK_COMMENT);
                }
            }
        } else if f == Family::Go && c == '`' {
            l.i += 1;
            let found = l.until("`");
            l.push(s, Tok::String);
            if !found {
                return (l.out, RAW_BACKTICK);
            }
        } else if f == Family::Rust
            && !prev_ident
            && (l.starts("r\"") || l.starts("r#") || l.starts("br\"") || l.starts("br#"))
        {
            l.i += if c == 'b' { 2 } else { 1 };
            let mut hashes = 0;
            while l.at(0) == Some('#') {
                hashes += 1;
                l.i += 1;
            }
            if l.at(0) == Some('"') && hashes < 64 {
                l.i += 1;
                let found = rust_raw_end(&mut l, hashes);
                l.push(s, Tok::String);
                if !found {
                    return (l.out, RUST_RAW + hashes as u8);
                }
            } else {
                // `r#ident`: a raw identifier.
                l.i = s + 2;
            }
        } else if f == Family::Cpp
            && !prev_ident
            && ["R\"", "LR\"", "uR\"", "UR\"", "u8R\""]
                .iter()
                .any(|p| l.starts(p))
        {
            while l.at(0) != Some('"') {
                l.i += 1;
            }
            l.i += 1;
            while l.at(0).is_some_and(|c| c != '(') {
                l.i += 1;
            }
            let found = cpp_raw_end(&mut l);
            l.push(s, Tok::String);
            if !found {
                return (l.out, CPP_RAW);
            }
        } else if c == '"' {
            l.string('"');
        } else if c == '\'' {
            // Rust lifetimes and labels: 'a without a closing quote.
            let lifetime = f == Family::Rust
                && l.at(1).is_some_and(|d| d.is_alphabetic() || d == '_')
                && l.at(2) != Some('\'');
            if lifetime {
                l.i += 1;
                while l.at(0).is_some_and(|d| d.is_alphanumeric() || d == '_') {
                    l.i += 1;
                }
                l.push(s, Tok::Attr);
            } else {
                l.string('\'');
            }
        } else if c.is_ascii_digit() {
            l.number();
            // C++14 digit separators: 1'000'000.
            while f == Family::Cpp
                && l.at(0) == Some('\'')
                && l.at(1).is_some_and(|d| d.is_ascii_alphanumeric())
            {
                l.i += 1;
                let n = l.i;
                l.number();
                l.out.pop();
                l.i = l.i.max(n);
            }
            if let Some(last) = l.out.last_mut() {
                last.start = s;
                last.end = l.i;
            }
        } else if f == Family::Rust && (l.starts("#[") || l.starts("#![")) {
            l.until("]");
            l.push(s, Tok::Tag);
        } else if f == Family::Zig && c == '@' && l.at(1).is_some_and(|d| d.is_alphabetic()) {
            l.i += 1;
            let w = l.word();
            l.i += w.encode_utf16().count();
            l.push(s, Tok::Function);
        } else if ident_start(t[l.i]) {
            let w = l.word();
            l.i += w.encode_utf16().count();
            let after_fn = matches!(last_kw.as_deref(), Some("fn" | "func"));
            last_kw = Some(w.clone());
            if f.keywords().contains(&w.as_str()) {
                l.push(s, Tok::Keyword);
            } else if f.types().contains(&w.as_str()) {
                l.push(s, Tok::Tag);
            } else if f == Family::Rust && l.at(0) == Some('!') && l.at(1) != Some('=') {
                l.i += 1;
                l.push(s, Tok::Function);
            } else if l.next_non_space(l.i) == Some('(') || after_fn {
                l.push(s, Tok::Function);
            }
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

// ---------- Makefile ----------

pub(crate) fn makefile(t: &[u16], _state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    let recipe = t.first().is_some_and(|&u| ch(u) == '\t');
    if !recipe {
        while l.at(0).is_some_and(|c| c == ' ') {
            l.i += 1;
        }
        let s = l.i;
        let w = l.word();
        if MAKE_KEYWORDS.contains(&w.as_str()) || w == "-include" {
            l.i += w.encode_utf16().count();
            l.push(s, Tok::Keyword);
        } else if l.at(0) == Some('#') {
            l.rest(Tok::Comment);
            return (l.out, 0);
        } else {
            // `NAME = value`, `NAME := value`, `target: deps`.
            let mut k = s;
            while k < t.len() && !matches!(ch(t[k]), '=' | ':' | '#' | '$') {
                k += 1;
            }
            let at = |k: usize| t.get(k).map(|&u| ch(u));
            if k > s {
                let assign = at(k) == Some('=')
                    || (at(k) == Some(':') && matches!(at(k + 1), Some('=') | Some(':')))
                    || (k > s
                        && matches!(at(k - 1), Some('?') | Some('+') | Some('!'))
                        && at(k) == Some('='));
                if assign {
                    let mut e = k;
                    while e > s
                        && matches!(at(e - 1), Some('?') | Some('+') | Some('!') | Some(' '))
                    {
                        e -= 1;
                    }
                    l.i = e;
                    l.push(s, Tok::Key);
                    l.i = k;
                } else if at(k) == Some(':') {
                    l.i = k;
                    let target = String::from_utf16_lossy(&t[s..k]);
                    l.push(
                        s,
                        if target.trim_start().starts_with('.') {
                            Tok::Keyword
                        } else {
                            Tok::Function
                        },
                    );
                    l.i = k + 1;
                }
            }
        }
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        if c == '#' && !recipe {
            l.rest(Tok::Comment);
        } else if c == '$' && matches!(l.at(1), Some('(') | Some('{')) {
            let close = if l.at(1) == Some('(') { ")" } else { "}" };
            l.i += 2;
            l.until(close);
            l.push(s, Tok::Attr);
        } else if c == '$' && l.at(1).is_some_and(|d| !d.is_whitespace()) {
            l.i += 2;
            l.push(s, Tok::Attr);
        } else if (c == '"' || c == '\'') && recipe {
            l.string(c);
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

// ---------- shells ----------

/// `$name`, `${…}`, `$(…)` in sh; `$name`, `${…}`, `$env:X` in PowerShell.
fn variable(l: &mut Lexer, ps: bool) -> bool {
    let s = l.i;
    match l.at(1) {
        Some('{') => {
            l.i += 2;
            l.until("}");
        }
        Some('(') if !ps => {
            l.i += 2;
            l.until(")");
        }
        Some(d) if d.is_alphanumeric() || d == '_' || (!ps && "?#@*!$-".contains(d)) => {
            l.i += 2;
            while l
                .at(0)
                .is_some_and(|c| c.is_alphanumeric() || c == '_' || (ps && c == ':'))
            {
                l.i += 1;
            }
        }
        _ => return false,
    }
    l.push(s, Tok::Attr);
    true
}

/// A double-quoted shell string with variables inside; true when closed.
fn dq_string(l: &mut Lexer, s: usize, ps: bool, end: &str) -> bool {
    let mut from = s;
    while l.i < l.t.len() {
        if l.starts(end) {
            l.i += end.encode_utf16().count();
            l.push(from, Tok::String);
            return true;
        }
        let c = l.at(0).unwrap();
        if (c == '\\' && !ps) || (c == '`' && ps) {
            l.i += 2;
        } else if c == '$' {
            let v = l.i;
            l.i = v;
            l.push(from, Tok::String);
            if !variable(l, ps) {
                l.i = v + 1;
            }
            from = l.i;
        } else {
            l.i += 1;
        }
    }
    l.i = l.i.min(l.t.len());
    l.push(from, Tok::String);
    false
}

pub(crate) fn shell(t: &[u16], state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    if state == DQ_STRING && !dq_string(&mut l, 0, false, "\"") {
        return (l.out, DQ_STRING);
    }
    if state == SQ_STRING {
        let found = l.until("'");
        l.push(0, Tok::String);
        if !found {
            return (l.out, SQ_STRING);
        }
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        let word_start = s == 0 || t[s - 1] == b' ' as u16 || t[s - 1] == b'\t' as u16;
        if c == '#' && word_start {
            l.rest(Tok::Comment);
        } else if c == '\\' {
            l.i += 2;
        } else if c == '\'' {
            l.i += 1;
            let found = l.until("'");
            l.push(s, Tok::String);
            if !found {
                return (l.out, SQ_STRING);
            }
        } else if c == '"' {
            l.i += 1;
            if !dq_string(&mut l, s, false, "\"") {
                return (l.out, DQ_STRING);
            }
        } else if c == '$' {
            if !variable(&mut l, false) {
                l.i += 1;
            }
        } else if c.is_ascii_digit() && !(s > 0 && ident_part(t[s - 1])) {
            l.number();
        } else if ident_start(t[l.i]) {
            let w = l.word();
            l.i += w.encode_utf16().count();
            if SH_KEYWORDS.contains(&w.as_str()) {
                l.push(s, Tok::Keyword);
            } else if l.starts("()") {
                l.push(s, Tok::Function);
            }
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

pub(crate) fn powershell(t: &[u16], state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    match state {
        PS_COMMENT => {
            let found = l.until("#>");
            l.push(0, Tok::Comment);
            if !found {
                return (l.out, PS_COMMENT);
            }
        }
        PS_HERE_DQ | PS_HERE_SQ => {
            let end = if state == PS_HERE_DQ { "\"@" } else { "'@" };
            // The here-string ends at a line starting with "@ or '@.
            if l.starts(end) {
                l.i += 2;
                l.push(0, Tok::String);
            } else {
                l.rest(Tok::String);
                return (l.out, state);
            }
        }
        DQ_STRING => {
            if !dq_string(&mut l, 0, true, "\"") {
                return (l.out, DQ_STRING);
            }
        }
        SQ_STRING => {
            let found = l.until("'");
            l.push(0, Tok::String);
            if !found {
                return (l.out, SQ_STRING);
            }
        }
        _ => {}
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        if l.starts("<#") {
            l.i += 2;
            let found = l.until("#>");
            l.push(s, Tok::Comment);
            if !found {
                return (l.out, PS_COMMENT);
            }
        } else if c == '#' {
            l.rest(Tok::Comment);
        } else if l.starts("@\"") || l.starts("@'") {
            l.rest(Tok::String);
            return (
                l.out,
                if c == '@' && l.t[s + 1] == b'"' as u16 {
                    PS_HERE_DQ
                } else {
                    PS_HERE_SQ
                },
            );
        } else if c == '\'' {
            l.i += 1;
            let found = l.until("'");
            l.push(s, Tok::String);
            if !found {
                return (l.out, SQ_STRING);
            }
        } else if c == '"' {
            l.i += 1;
            if !dq_string(&mut l, s, true, "\"") {
                return (l.out, DQ_STRING);
            }
        } else if c == '$' {
            if !variable(&mut l, true) {
                l.i += 1;
            }
        } else if c == '[' && l.at(1).is_some_and(|d| d.is_alphabetic()) {
            // A type: [string], [System.IO.File].
            let mut k = 1;
            while l
                .at(k)
                .is_some_and(|d| d.is_alphanumeric() || ".[]_,".contains(d) && d != ']')
            {
                k += 1;
            }
            if l.at(k) == Some(']') {
                l.i += k + 1;
                l.push(s, Tok::Tag);
            } else {
                l.i += 1;
            }
        } else if c == '-'
            && l.at(1).is_some_and(|d| d.is_alphabetic())
            && !(s > 0 && ident_part(t[s - 1]))
        {
            // Operators (-eq, -like) and parameters (-Path).
            l.i += 1;
            while l.at(0).is_some_and(|d| d.is_alphanumeric()) {
                l.i += 1;
            }
            l.push(s, Tok::Keyword);
        } else if c.is_ascii_digit() && !(s > 0 && ident_part(t[s - 1])) {
            l.number();
        } else if ident_start(t[l.i]) {
            let mut k = 0;
            while l
                .at(k)
                .is_some_and(|d| d.is_alphanumeric() || d == '_' || d == '-')
            {
                k += 1;
            }
            let w = String::from_utf16_lossy(&t[s..s + k]);
            l.i += k;
            if PS_KEYWORDS.iter().any(|kw| kw.eq_ignore_ascii_case(&w)) {
                l.push(s, Tok::Keyword);
            } else if w.contains('-') && !w.ends_with('-') {
                // Verb-Noun: a cmdlet.
                l.push(s, Tok::Function);
            }
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

pub(crate) fn batch(t: &[u16], _state: State) -> (Vec<Span>, State) {
    let mut l = Lexer::new(t);
    while l.at(0).is_some_and(|c| c == ' ' || c == '\t' || c == '@') {
        l.i += 1;
    }
    let s = l.i;
    if l.starts("::") {
        l.rest(Tok::Comment);
        return (l.out, 0);
    }
    if l.at(0) == Some(':') {
        l.rest(Tok::Function);
        return (l.out, 0);
    }
    let first = l.word().to_ascii_lowercase();
    if first == "rem" && l.at(3).is_none_or(|c| c.is_whitespace()) {
        l.rest(Tok::Comment);
        return (l.out, 0);
    }
    let _ = s;
    while let Some(c) = l.at(0) {
        let s = l.i;
        if c == '"' {
            l.string('"');
        } else if c == '%' {
            // %VAR%, %~dp0, %%i, %1.
            l.i += 1;
            if l.at(0) == Some('%') {
                l.i += 1;
                if l.at(0).is_some_and(|d| d.is_alphabetic()) {
                    l.i += 1;
                }
            } else if l.at(0) == Some('~') || l.at(0).is_some_and(|d| d.is_ascii_digit()) {
                while l
                    .at(0)
                    .is_some_and(|d| d.is_alphanumeric() || d == '~' || d == '$' || d == ':')
                {
                    l.i += 1;
                }
            } else {
                let save = l.i;
                if !l.until("%") {
                    l.i = save;
                }
            }
            l.push(s, Tok::Attr);
        } else if c == '!' && l.at(1).is_some_and(|d| d.is_alphabetic()) {
            let save = l.i;
            l.i += 1;
            if l.until("!") {
                l.push(s, Tok::Attr);
            } else {
                l.i = save + 1;
            }
        } else if ident_start(t[l.i]) {
            let w = l.word();
            l.i += w.encode_utf16().count();
            if BAT_KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(&w)) {
                l.push(s, Tok::Keyword);
            }
        } else if c.is_ascii_digit() && !(s > 0 && ident_part(t[s - 1])) {
            l.number();
        } else {
            l.i += 1;
        }
    }
    (l.out, 0)
}

/// .gitignore, .npmignore and the like.
pub(crate) fn ignore(t: &[u16]) -> Vec<Span> {
    let mut l = Lexer::new(t);
    if l.at(0) == Some('#') {
        l.rest(Tok::Comment);
        return l.out;
    }
    if l.at(0) == Some('!') {
        l.i += 1;
        l.push(0, Tok::Keyword);
    }
    while let Some(c) = l.at(0) {
        let s = l.i;
        l.i += 1;
        match c {
            '*' | '?' => {
                while l.at(0) == Some('*') {
                    l.i += 1;
                }
                l.push(s, Tok::Punct);
            }
            '[' => {
                l.until("]");
                l.push(s, Tok::Punct);
            }
            '/' if l.at(0).is_none() => l.push(s, Tok::Tag),
            '\\' => l.i += 1,
            _ => {}
        }
    }
    l.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(
        f: impl Fn(&[u16], State) -> (Vec<Span>, State),
        s: &str,
        state: State,
    ) -> (Vec<(String, Tok)>, State) {
        let w: Vec<u16> = s.encode_utf16().collect();
        let (spans, st) = f(&w, state);
        (
            spans
                .iter()
                .map(|p| (String::from_utf16_lossy(&w[p.start..p.end]), p.tok))
                .collect(),
            st,
        )
    }

    fn fam(f: Family) -> impl Fn(&[u16], State) -> (Vec<Span>, State) {
        move |t, s| clike(f, t, s)
    }

    #[test]
    fn c_and_preprocessor() {
        let (t, _) = toks(fam(Family::C), "#include <stdio.h>", 0);
        assert_eq!(
            t,
            vec![
                ("#include".into(), Tok::Tag),
                ("<stdio.h>".into(), Tok::String)
            ]
        );
        let (t, _) = toks(fam(Family::C), "  #  define MAX(a) ((a) > 0) // m", 0);
        assert_eq!(t[0], ("#  define".into(), Tok::Tag));
        assert_eq!(t.last().unwrap().1, Tok::Comment);
        let (t, st) = toks(fam(Family::C), "static int x = 0x1F; /* a", 0);
        assert_eq!(t[0], ("static".into(), Tok::Keyword));
        assert_eq!(t[1], ("int".into(), Tok::Tag));
        assert_eq!(t[2], ("0x1F".into(), Tok::Number));
        assert_eq!(st, BLOCK_COMMENT);
        let (t, _) = toks(
            fam(Family::C),
            "_Static_assert(sizeof(char) == 1, \"x\");",
            0,
        );
        assert_eq!(t[0].1, Tok::Keyword);
    }

    #[test]
    fn cpp() {
        let (t, _) = toks(
            fam(Family::Cpp),
            "template <typename T> concept C = requires { 1'000'000; };",
            0,
        );
        let kw: Vec<&str> = t
            .iter()
            .filter(|x| x.1 == Tok::Keyword)
            .map(|x| x.0.as_str())
            .collect();
        assert_eq!(kw, ["template", "typename", "concept", "requires"]);
        assert!(t.contains(&("1'000'000".into(), Tok::Number)));
        let (t, st) = toks(fam(Family::Cpp), "auto s = R\"x(raw ) \" text", 0);
        assert_eq!(st, CPP_RAW);
        assert_eq!(t.last().unwrap().1, Tok::String);
        let (t, st) = toks(fam(Family::Cpp), "end)x\"; co_await f();", st);
        assert_eq!(t[0], ("end)x\"".into(), Tok::String));
        assert_eq!(t[1], ("co_await".into(), Tok::Keyword));
        assert_eq!(st, 0);
    }

    #[test]
    fn rust() {
        let (t, _) = toks(
            fam(Family::Rust),
            "fn f<'a>(x: &'a str) -> Vec<u8> { println!(\"{x}\"); }",
            0,
        );
        assert_eq!(t[0], ("fn".into(), Tok::Keyword));
        assert_eq!(t[1], ("f".into(), Tok::Function));
        assert!(t.contains(&("'a".into(), Tok::Attr)));
        assert!(t.contains(&("println!".into(), Tok::Function)));
        assert!(t.contains(&("u8".into(), Tok::Tag)));
        let (t, _) = toks(fam(Family::Rust), "let c = 'x'; #[derive(Debug)]", 0);
        assert!(t.contains(&("'x'".into(), Tok::String)));
        assert!(t.contains(&("#[derive(Debug)]".into(), Tok::Tag)));
        let (_, st) = toks(fam(Family::Rust), "let s = r#\"open", 0);
        assert_eq!(st, RUST_RAW + 1);
        let (t, st) = toks(fam(Family::Rust), "still\"# ; let", st);
        assert_eq!(t[0], ("still\"#".into(), Tok::String));
        assert_eq!(st, 0);
        let (_, st) = toks(fam(Family::Rust), "/* a /* b */", 0);
        assert_eq!(st, RUST_COMMENT + 1);
        let (_, st) = toks(fam(Family::Rust), "c */ x", st);
        assert_eq!(st, 0);
    }

    #[test]
    fn go_and_zig() {
        let (t, st) = toks(fam(Family::Go), "func main() { s := `raw", 0);
        assert_eq!(t[0], ("func".into(), Tok::Keyword));
        assert_eq!(st, RAW_BACKTICK);
        let (_, st) = toks(fam(Family::Go), "end` ", st);
        assert_eq!(st, 0);
        let (t, _) = toks(fam(Family::Zig), "const std = @import(\"std\"); // c", 0);
        assert_eq!(t[0], ("const".into(), Tok::Keyword));
        assert_eq!(t[1], ("@import".into(), Tok::Function));
        let (t, _) = toks(fam(Family::Zig), "    \\\\ multiline /* not a comment", 0);
        assert_eq!(t[0].1, Tok::String);
    }

    #[test]
    fn makefiles() {
        let (t, _) = toks(makefile, "CFLAGS ?= -O2 $(EXTRA) # opt", 0);
        assert_eq!(t[0], ("CFLAGS".into(), Tok::Key));
        assert_eq!(t[1], ("$(EXTRA)".into(), Tok::Attr));
        assert_eq!(t[2].1, Tok::Comment);
        let (t, _) = toks(makefile, "all: main.o", 0);
        assert_eq!(t[0], ("all".into(), Tok::Function));
        let (t, _) = toks(makefile, ".PHONY: all", 0);
        assert_eq!(t[0].1, Tok::Keyword);
        let (t, _) = toks(makefile, "\t$(CC) -o $@ \"x\"", 0);
        assert_eq!(t[0], ("$(CC)".into(), Tok::Attr));
        assert_eq!(t[1], ("$@".into(), Tok::Attr));
        let (t, _) = toks(makefile, "ifeq ($(OS),Windows_NT)", 0);
        assert_eq!(t[0], ("ifeq".into(), Tok::Keyword));
    }

    #[test]
    fn shells() {
        let (t, _) = toks(shell, "if [ -n \"$HOME/x\" ]; then echo 'hi' # c", 0);
        assert_eq!(t[0], ("if".into(), Tok::Keyword));
        assert!(t.contains(&("$HOME".into(), Tok::Attr)));
        assert!(t.contains(&("'hi'".into(), Tok::String)));
        assert_eq!(t.last().unwrap().1, Tok::Comment);
        let (_, st) = toks(shell, "echo \"multi", 0);
        assert_eq!(st, DQ_STRING);
        let (t, _) = toks(
            powershell,
            "Get-ChildItem -Path $env:TEMP | Where-Object { $_.Length -gt 10 } # c",
            0,
        );
        assert_eq!(t[0], ("Get-ChildItem".into(), Tok::Function));
        assert_eq!(t[1], ("-Path".into(), Tok::Keyword));
        assert_eq!(t[2], ("$env:TEMP".into(), Tok::Attr));
        assert!(t.contains(&("-gt".into(), Tok::Keyword)));
        let (_, st) = toks(powershell, "$s = @\"", 0);
        assert_eq!(st, PS_HERE_DQ);
        let (_, st) = toks(powershell, "\"@", st);
        assert_eq!(st, 0);
        let (_, st) = toks(powershell, "<# help", 0);
        assert_eq!(st, PS_COMMENT);
        let (t, _) = toks(powershell, "[string]$x = 'a'", 0);
        assert_eq!(t[0], ("[string]".into(), Tok::Tag));
        let (t, _) = toks(batch, "@echo off", 0);
        assert_eq!(t[0], ("echo".into(), Tok::Keyword));
        let (t, _) = toks(batch, "REM note", 0);
        assert_eq!(t[0].1, Tok::Comment);
        let (t, _) = toks(batch, "set X=%~dp0bin & if exist \"%X%\" goto :end", 0);
        assert!(t.contains(&("%~dp0bin".into(), Tok::Attr)));
        assert!(t.contains(&("\"%X%\"".into(), Tok::String)));
        let (t, _) = toks(batch, ":end", 0);
        assert_eq!(t[0].1, Tok::Function);
    }

    #[test]
    fn ignore_files() {
        let w = |s: &str| -> Vec<(String, Tok)> {
            let u: Vec<u16> = s.encode_utf16().collect();
            ignore(&u)
                .iter()
                .map(|p| (String::from_utf16_lossy(&u[p.start..p.end]), p.tok))
                .collect()
        };
        assert_eq!(w("# c")[0].1, Tok::Comment);
        assert_eq!(
            w("!keep/**/*.rs"),
            vec![
                ("!".into(), Tok::Keyword),
                ("**".into(), Tok::Punct),
                ("*".into(), Tok::Punct)
            ]
        );
        assert_eq!(w("target/").last().unwrap(), &("/".into(), Tok::Tag));
    }
}
