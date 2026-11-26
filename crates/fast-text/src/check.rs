// SPDX-License-Identifier: AGPL-3.0-or-later
//! Lexical checks with the highlighters: unterminated strings and comments,
//! unbalanced brackets, unclosed XML elements. And guessing a text's
//! language by running every highlighter over it.

use crate::Language;
use crate::highlight::{self, Tok};

/// A problem at a 1-based line and column (in characters).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

/// Bracket pairs are checked in these languages; in the others brackets
/// appear unpaired in normal text (`case x)` in sh, `echo (` in batch).
fn checks_brackets(lang: Language) -> bool {
    matches!(
        lang,
        Language::JavaScript
            | Language::TypeScript
            | Language::Css
            | Language::Json
            | Language::C
            | Language::Cpp
            | Language::Rust
            | Language::Go
            | Language::Zig
            | Language::PowerShell
    )
}

/// What a state left open at the end of the file is.
fn open_state(lang: Language, state: highlight::State) -> &'static str {
    match (lang, state) {
        (Language::Markdown, _) => "code fence (```) is not closed",
        (Language::Html | Language::Xml, 2) => "comment (<!--) is not closed",
        (Language::Html | Language::Xml, 4) => "tag is not closed with >",
        (Language::Html | Language::Xml, 13) => "CDATA section is not closed",
        (_, 1) | (_, 10) | (_, 33..=63) => "block comment is not closed",
        (_, 3) | (_, 6) | (_, 15) | (_, 64..) => "multi-line string is not closed",
        (_, 8) | (_, 9) => "string is not closed",
        (_, 11) | (_, 12) => "here-string is not closed",
        _ => "something is not closed",
    }
}

const VOID_XML: &[&str] = &[];

/// Lexical problems of `text` in `lang`, at most `limit`.
pub fn lexical(lang: Language, text: &str, limit: usize) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut state = 0;
    let mut stack: Vec<(char, usize, usize)> = Vec::new();
    let mut tags: Vec<(String, usize, usize)> = Vec::new();
    let mut open_at = (0, 0);
    let brackets = checks_brackets(lang);
    for (n, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let w: Vec<u16> = line.encode_utf16().collect();
        let before = state;
        let (spans, next) = highlight::line(lang, &w, state);
        if before == 0 && next != 0 {
            open_at = (n + 1, 1 + col_of(&w, spans.last().map_or(0, |s| s.start)));
        }
        // Positions inside strings and comments do not count.
        let mut skip = vec![false; w.len()];
        for s in &spans {
            if matches!(s.tok, Tok::String | Tok::Comment | Tok::Code) {
                skip[s.start..s.end].iter_mut().for_each(|b| *b = true);
            }
            // A one-line string that runs to the end of the line unclosed.
            if s.tok == Tok::String && next == 0 && s.end == w.len() && lang != Language::Markdown {
                let q = w[s.start];
                let closed =
                    s.end - s.start >= 2 && w[s.end - 1] == q && !escaped(&w, s.end - 1, s.start);
                if (q == b'"' as u16 || q == b'\'' as u16) && !closed {
                    issues.push(Issue {
                        line: n + 1,
                        col: 1 + col_of(&w, s.start),
                        message: "string is not closed on this line".into(),
                    });
                }
            }
        }
        if brackets {
            for (i, &u) in w.iter().enumerate() {
                if skip[i] {
                    continue;
                }
                let c = char::from_u32(u as u32).unwrap_or(' ');
                match c {
                    '(' | '[' | '{' => stack.push((c, n + 1, 1 + col_of(&w, i))),
                    ')' | ']' | '}' => {
                        let want = match c {
                            ')' => '(',
                            ']' => '[',
                            _ => '{',
                        };
                        match stack.last().copied() {
                            Some((o, _, _)) if o == want => {
                                stack.pop();
                            }
                            // The opener is further down: what is above it
                            // was left open.
                            Some(_) if stack.iter().any(|x| x.0 == want) => {
                                while let Some((o, l, col)) = stack.pop() {
                                    if o == want {
                                        break;
                                    }
                                    issues.push(Issue {
                                        line: l,
                                        col,
                                        message: format!(
                                            "'{o}' is not closed before '{c}' at {}:{}",
                                            n + 1,
                                            1 + col_of(&w, i)
                                        ),
                                    });
                                }
                            }
                            Some((o, l, col)) => issues.push(Issue {
                                line: n + 1,
                                col: 1 + col_of(&w, i),
                                message: format!("'{c}' does not match '{o}' opened at {l}:{col}"),
                            }),
                            None => issues.push(Issue {
                                line: n + 1,
                                col: 1 + col_of(&w, i),
                                message: format!("'{c}' has no opening bracket"),
                            }),
                        }
                    }
                    _ => {}
                }
            }
        }
        if lang == Language::Xml {
            xml_tags(&w, &spans, n + 1, &mut tags, &mut issues);
        }
        state = next;
        if issues.len() >= limit {
            issues.truncate(limit);
            return issues;
        }
    }
    if state != 0 {
        issues.push(Issue {
            line: open_at.0.max(1),
            col: open_at.1.max(1),
            message: open_state(lang, state).into(),
        });
    }
    for (o, l, col) in stack.into_iter().rev() {
        issues.push(Issue {
            line: l,
            col,
            message: format!("'{o}' is not closed"),
        });
    }
    for (name, l, col) in tags.into_iter().rev() {
        issues.push(Issue {
            line: l,
            col,
            message: format!("<{name}> is not closed"),
        });
    }
    issues.truncate(limit);
    issues
}

fn col_of(w: &[u16], unit: usize) -> usize {
    char::decode_utf16(w[..unit.min(w.len())].iter().copied()).count()
}

fn escaped(w: &[u16], at: usize, from: usize) -> bool {
    let mut k = at;
    let mut n = 0;
    while k > from + 1 && w[k - 1] == b'\\' as u16 {
        n += 1;
        k -= 1;
    }
    n % 2 == 1
}

/// Element nesting in XML, from the tag spans of one line.
fn xml_tags(
    w: &[u16],
    spans: &[highlight::Span],
    line: usize,
    tags: &mut Vec<(String, usize, usize)>,
    issues: &mut Vec<Issue>,
) {
    let mut open: Option<(String, usize)> = None;
    for s in spans.iter().filter(|s| s.tok == Tok::Tag) {
        let t = String::from_utf16_lossy(&w[s.start..s.end]);
        if let Some(name) = t.strip_prefix("</") {
            let name = name.trim_end_matches('>').trim().to_string();
            match tags.iter().rposition(|(n, _, _)| *n == name) {
                Some(i) if i == tags.len() - 1 => {
                    tags.pop();
                }
                Some(i) => {
                    let (inner, l, c) = tags[tags.len() - 1].clone();
                    issues.push(Issue {
                        line,
                        col: 1 + col_of(w, s.start),
                        message: format!(
                            "</{name}> closes <{name}> while <{inner}> from {l}:{c} is open"
                        ),
                    });
                    tags.truncate(i);
                }
                None => issues.push(Issue {
                    line,
                    col: 1 + col_of(w, s.start),
                    message: format!("</{name}> has no opening tag"),
                }),
            }
        } else if let Some(name) = t.strip_prefix('<') {
            if name.starts_with('?') || name.starts_with('!') {
                continue;
            }
            if let Some((n, c)) = open.take() {
                tags.push((n, line, c));
            }
            // `<b/>` comes as `<b/` and `>`.
            if !name.ends_with('/') {
                open = Some((name.to_string(), 1 + col_of(w, s.start)));
            }
        } else if t == "/>" {
            open = None;
        } else if t == ">" {
            if let Some((n, c)) = open.take() {
                if !VOID_XML.contains(&n.as_str()) {
                    tags.push((n, line, c));
                }
            }
        }
    }
    // A start tag continued on the next line.
    if let Some((n, c)) = open {
        tags.push((n, line, c));
    }
}

// ---------- guessing ----------

/// Strings that are typical of a language, with their weight.
fn markers(lang: Language) -> &'static [(&'static str, f64)] {
    match lang {
        Language::Rust => &[
            ("fn ", 2.0),
            ("let mut ", 3.0),
            ("impl ", 3.0),
            ("pub fn ", 3.0),
            ("use std::", 4.0),
            ("#[derive", 4.0),
            ("::<", 3.0),
            ("=> ", 0.5),
            ("&mut ", 3.0),
            ("-> ", 1.0),
            ("Option<", 2.0),
            ("Result<", 2.0),
            ("println!", 4.0),
            ("match ", 1.0),
        ],
        Language::Go => &[
            ("package ", 4.0),
            ("func ", 3.0),
            (":= ", 2.0),
            ("import (", 4.0),
            ("fmt.", 3.0),
            ("err != nil", 5.0),
            ("chan ", 2.0),
            ("defer ", 2.0),
            ("go func", 4.0),
        ],
        Language::Zig => &[
            ("@import(", 6.0),
            ("const std = ", 4.0),
            ("comptime", 3.0),
            ("try ", 1.0),
            ("pub fn ", 1.0),
            ("orelse", 4.0),
            ("errdefer", 5.0),
            ("[]const u8", 5.0),
        ],
        Language::C => &[
            ("#include", 3.0),
            ("int main(", 3.0),
            ("printf(", 3.0),
            ("malloc(", 3.0),
            ("typedef struct", 4.0),
            ("->", 1.0),
            ("NULL", 2.0),
            ("#define", 2.0),
            ("void ", 1.0),
            ("sizeof(", 1.0),
            ("free(", 2.0),
        ],
        Language::Cpp => &[
            ("#include", 2.0),
            ("std::", 4.0),
            ("template<", 4.0),
            ("template <", 4.0),
            ("namespace ", 3.0),
            ("public:", 4.0),
            ("private:", 4.0),
            ("cout", 3.0),
            ("nullptr", 3.0),
            ("::", 1.0),
            ("auto ", 1.0),
            ("constexpr", 2.0),
            ("virtual ", 2.0),
        ],
        Language::JavaScript => &[
            ("function ", 2.0),
            ("const ", 1.0),
            ("=> ", 1.0),
            ("require(", 3.0),
            ("console.", 3.0),
            ("export ", 1.0),
            ("document.", 3.0),
            ("let ", 1.0),
            ("===", 3.0),
            ("module.exports", 4.0),
            ("async ", 1.0),
            ("undefined", 2.0),
        ],
        Language::TypeScript => &[
            ("function ", 1.5),
            ("const ", 1.0),
            ("=> ", 1.0),
            ("console.", 2.0),
            (": string", 4.0),
            (": number", 4.0),
            (": boolean", 4.0),
            ("interface ", 3.0),
            ("export type ", 4.0),
            ("readonly ", 2.0),
            ("implements ", 2.0),
            ("===", 2.0),
            (" as const", 4.0),
            ("private ", 1.0),
            ("Promise<", 3.0),
        ],
        Language::Shell => &[
            ("#!/bin/", 6.0),
            ("#!/usr/bin/env bash", 6.0),
            ("\nfi", 4.0),
            ("then", 1.0),
            ("$1", 2.0),
            ("echo ", 1.0),
            ("esac", 5.0),
            ("\ndone", 4.0),
            ("${", 1.0),
            ("[ -", 3.0),
            ("[[ ", 3.0),
            ("export ", 1.0),
        ],
        Language::PowerShell => &[
            ("$_", 3.0),
            ("-eq ", 3.0),
            ("Get-", 3.0),
            ("Write-Host", 5.0),
            ("param(", 4.0),
            ("[string]", 4.0),
            ("foreach (", 2.0),
            ("-ErrorAction", 5.0),
            ("$env:", 4.0),
            ("Set-", 2.0),
            ("New-Object", 5.0),
            ("$true", 4.0),
            ("$false", 4.0),
        ],
        Language::Batch => &[
            ("@echo off", 8.0),
            ("%~dp0", 6.0),
            ("goto ", 3.0),
            ("setlocal", 5.0),
            ("REM ", 2.0),
            ("rem ", 2.0),
            ("%errorlevel%", 5.0),
            ("if exist", 3.0),
            (":: ", 2.0),
            ("%%", 2.0),
        ],
        Language::Makefile => &[
            (".PHONY", 8.0),
            ("$(CC)", 6.0),
            (":=", 2.0),
            ("\n\t", 2.0),
            ("$@", 4.0),
            ("$<", 4.0),
            ("ifeq (", 5.0),
            ("endif", 2.0),
            ("$(", 1.0),
        ],
        Language::Css => &[
            ("color:", 3.0),
            ("px;", 3.0),
            ("margin", 2.0),
            ("padding", 2.0),
            ("@media", 5.0),
            ("font-", 2.0),
            ("display:", 3.0),
            ("{\n", 0.5),
            ("!important", 4.0),
        ],
        Language::Markdown => &[
            ("\n# ", 3.0),
            ("\n## ", 3.0),
            ("```", 3.0),
            ("- [ ]", 4.0),
            ("](http", 4.0),
            ("**", 1.0),
            ("\n- ", 1.0),
            ("\n1. ", 1.0),
            ("\n> ", 1.0),
        ],
        Language::Html => &[
            ("<div", 4.0),
            ("</p>", 3.0),
            ("<a href", 4.0),
            ("<html", 6.0),
            ("<body", 5.0),
            ("<span", 3.0),
            ("<br>", 3.0),
            ("class=\"", 2.0),
        ],
        Language::Xml => &[("<?xml", 8.0), ("</", 1.0), ("xmlns", 5.0), ("/>", 1.0)],
        Language::Yaml => &[("---\n", 3.0), (":\n  ", 3.0), ("\n- ", 1.0), (": ", 0.5)],
        Language::Toml => &[
            ("[package]", 8.0),
            ("[dependencies]", 8.0),
            ("\n[", 1.0),
            (" = \"", 2.0),
        ],
        Language::Ini => &[("\n[", 1.0), ("=", 0.3)],
        Language::Json => &[("\": ", 3.0), ("{\"", 2.0), ("\":", 1.0)],
        Language::Ignore => &[
            ("node_modules/", 5.0),
            ("*.log", 4.0),
            ("\n!", 2.0),
            ("/target", 3.0),
            ("dist/", 3.0),
        ],
        Language::MimeTypes => &[("types {", 8.0), ("text/html", 3.0)],
        Language::Plain => &[],
    }
}

/// How much `text` looks like `lang`: typical strings plus keywords found
/// by its highlighter, less its lexical problems.
pub fn score(lang: Language, text: &str) -> f64 {
    let sample: String = text.chars().take(64 * 1024).collect();
    let mut s = 0.0;
    for (m, w) in markers(lang) {
        let n = sample.matches(m).count().min(10) as f64;
        s += w * n.sqrt();
    }
    let mut keywords = 0usize;
    let mut words = 0usize;
    let mut state = 0;
    for line in sample.lines().take(400) {
        let u: Vec<u16> = line.encode_utf16().collect();
        let (spans, next) = highlight::line(lang, &u, state);
        state = next;
        keywords += spans
            .iter()
            .filter(|s| matches!(s.tok, Tok::Keyword | Tok::Function))
            .count();
        words += line.split_whitespace().count();
    }
    if words > 0 {
        s += 6.0 * (keywords as f64 / words as f64).min(1.0);
    }
    let issues = lexical(lang, &sample, 50).len() as f64;
    s - 1.5 * issues
}

/// The language `text` most looks like, from the first line and then by
/// trying every highlighter. Plain text when nothing stands out.
pub fn guess(text: &str) -> Language {
    if let Some(l) = text.lines().next().and_then(Language::from_first_line) {
        return l;
    }
    let mut best = (Language::Plain, 3.0);
    for lang in Language::ALL {
        if lang == Language::Plain {
            continue;
        }
        let s = score(lang, text);
        if s > best.1 {
            best = (lang, s);
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues() {
        let i = lexical(Language::Rust, "fn main() {\n    let s = \"open;\n}\n", 10);
        assert_eq!(i[0].line, 2, "{i:?}");
        assert!(i.iter().any(|x| x.message.contains("string")), "{i:?}");
        let i = lexical(Language::C, "int f(void) {\n  return (1;\n}\n", 10);
        assert_eq!(i.len(), 1, "{i:?}");
        assert_eq!((i[0].line, i[0].col), (2, 10));
        assert!(i[0].message.contains("'(' is not closed"));
        let i = lexical(Language::C, "/* open\nint x;\n", 10);
        assert_eq!(i[0].message, "block comment is not closed");
        assert_eq!(i[0].line, 1);
        assert!(lexical(Language::Cpp, "auto f = [](int x) { return x[0]; };\n", 10).is_empty());
        assert!(lexical(Language::Go, "s := `a\nb`\n", 10).is_empty());
        let i = lexical(Language::Xml, "<a>\n  <b x=\"1\">\n</a>\n", 10);
        assert!(i[0].message.contains("<b>"), "{i:?}");
        let i = lexical(
            Language::Xml,
            "<?xml version=\"1.0\"?>\n<a><b/><c\n x=\"1\">t</c></a>\n",
            10,
        );
        assert!(i.is_empty(), "{i:?}");
        assert!(
            lexical(
                Language::Shell,
                "case $x in\n  a) echo \"multi\nline\" ;;\nesac\n",
                10
            )
            .is_empty()
        );
    }

    #[test]
    fn guesses() {
        let cases = [
            (
                "use std::io;\nfn main() {\n    let mut s = String::new();\n    println!(\"{s}\");\n}\n",
                Language::Rust,
            ),
            (
                "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tx := 1\n\tfmt.Println(x)\n}\n",
                Language::Go,
            ),
            (
                "const std = @import(\"std\");\npub fn main() !void {\n    const x: []const u8 = \"a\";\n    _ = x;\n}\n",
                Language::Zig,
            ),
            (
                "#include <stdio.h>\n#include <stdlib.h>\nint main(void) {\n    char *p = malloc(4);\n    printf(\"%p\", p);\n    free(p);\n}\n",
                Language::C,
            ),
            (
                "#include <vector>\nnamespace app {\ntemplate <typename T> class Box {\npublic:\n    std::vector<T> v;\n};\n}\n",
                Language::Cpp,
            ),
            (
                "@echo off\nsetlocal\nset X=%~dp0\nif exist \"%X%a\" goto end\n:end\n",
                Language::Batch,
            ),
            (
                "param([string]$Path)\nGet-ChildItem $Path | ForEach-Object { Write-Host $_.Name }\n",
                Language::PowerShell,
            ),
            (
                "#!/bin/sh\nif [ -z \"$1\" ]; then\n  echo none\nfi\n",
                Language::Shell,
            ),
            (
                ".PHONY: all\nall: main.o\n\t$(CC) -o $@ $<\n",
                Language::Makefile,
            ),
            (
                "interface User {\n  name: string;\n  age: number;\n}\nexport type Id = string;\nconst u: User = { name: \"a\", age: 1 };\n",
                Language::TypeScript,
            ),
            (
                "const fs = require('fs');\nfunction read(p) {\n  return fs.readFileSync(p) === undefined;\n}\nconsole.log(read('x'));\n",
                Language::JavaScript,
            ),
            (
                "# Title\n\nSome text with a [link](https://x.y).\n\n## Next\n\n- [ ] task\n",
                Language::Markdown,
            ),
            ("node_modules/\ndist/\n*.log\n!keep.log\n", Language::Ignore),
            ("<?xml version=\"1.0\"?>\n<a/>\n", Language::Xml),
            ("just some words\nwithout code\n", Language::Plain),
        ];
        for (text, want) in cases {
            assert_eq!(guess(text), want, "{text}");
        }
    }
}
