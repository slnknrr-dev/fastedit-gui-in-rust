// SPDX-License-Identifier: AGPL-3.0-or-later
//! Markdown as a flat list of blocks, ready to lay out in a preview.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// A piece of inline text with one style.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading(u8),
    Text,
    /// A fenced or indented code block; `runs` holds one run with the raw text.
    Code,
    Rule,
    /// A table row; each cell is a list of runs.
    Row {
        header: bool,
        cells: Vec<Vec<Run>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub runs: Vec<Run>,
    /// List nesting.
    pub depth: u8,
    /// Block quote nesting.
    pub quote: u8,
    /// "•", "3.", "☐", "☑" for list items.
    pub marker: Option<String>,
    /// 0-based source line where the block starts.
    pub line: usize,
}

impl Block {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Default)]
struct Style {
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<String>,
}

pub fn parse(src: &str) -> Vec<Block> {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(src.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let line_of = |off: usize| match starts.binary_search(&off) {
        Ok(l) => l,
        Err(l) => l - 1,
    };
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;

    let mut out: Vec<Block> = Vec::new();
    let mut cur: Option<Block> = None;
    let mut style = Style::default();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut quote = 0u8;
    let mut marker: Option<String> = None;
    let mut in_code = false;
    let mut row: Option<(bool, Vec<Vec<Run>>)> = None;
    let mut in_head = false;

    fn flush(out: &mut Vec<Block>, cur: &mut Option<Block>) {
        if let Some(b) = cur.take() {
            if !b.runs.is_empty() || b.kind == Kind::Rule || b.kind == Kind::Code {
                out.push(b);
            }
        }
    }

    for (ev, range) in Parser::new_ext(src, opts).into_offset_iter() {
        let line = line_of(range.start);
        let depth = lists.len() as u8;
        let begin = |kind: Kind,
                     cur: &mut Option<Block>,
                     out: &mut Vec<Block>,
                     marker: &mut Option<String>| {
            flush(out, cur);
            *cur = Some(Block {
                kind,
                runs: Vec::new(),
                depth,
                quote,
                marker: marker.take(),
                line,
            });
        };
        match ev {
            Event::Start(Tag::Paragraph) => begin(Kind::Text, &mut cur, &mut out, &mut marker),
            Event::Start(Tag::Heading { level, .. }) => {
                let n = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                begin(Kind::Heading(n), &mut cur, &mut out, &mut marker);
            }
            Event::Start(Tag::CodeBlock(_)) => {
                begin(Kind::Code, &mut cur, &mut out, &mut marker);
                in_code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code = false;
                if let Some(b) = cur.as_mut() {
                    if let Some(r) = b.runs.first_mut() {
                        while r.text.ends_with('\n') {
                            r.text.pop();
                        }
                    }
                }
                flush(&mut out, &mut cur);
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                flush(&mut out, &mut cur)
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut out, &mut cur);
                quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut out, &mut cur);
                quote = quote.saturating_sub(1);
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut out, &mut cur);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut out, &mut cur);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut out, &mut cur);
                marker = Some(match lists.last_mut() {
                    Some(Some(n)) => {
                        let m = format!("{n}.");
                        *n += 1;
                        m
                    }
                    _ => "•".into(),
                });
            }
            Event::TaskListMarker(done) => {
                let m = if done { "☑" } else { "☐" }.to_string();
                match cur.as_mut() {
                    Some(b) => b.marker = Some(m),
                    None => marker = Some(m),
                }
            }
            Event::Rule => {
                begin(Kind::Rule, &mut cur, &mut out, &mut marker);
                flush(&mut out, &mut cur);
            }
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Strong) => style.bold += 1,
            Event::End(TagEnd::Strong) => style.bold = style.bold.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike = style.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => style.links.push(dest_url.to_string()),
            Event::End(TagEnd::Link) => {
                style.links.pop();
            }
            Event::Start(Tag::Image { .. }) => style.italic += 1,
            Event::End(TagEnd::Image) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Table(_)) => flush(&mut out, &mut cur),
            Event::Start(Tag::TableHead) => {
                in_head = true;
                row = Some((true, Vec::new()));
            }
            Event::Start(Tag::TableRow) => row = Some((in_head, Vec::new())),
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                if let Some((header, cells)) = row.take() {
                    out.push(Block {
                        kind: Kind::Row { header, cells },
                        runs: Vec::new(),
                        depth,
                        quote,
                        marker: None,
                        line,
                    });
                }
                in_head = false;
            }
            Event::Start(Tag::TableCell) => {
                if let Some((_, cells)) = row.as_mut() {
                    cells.push(Vec::new());
                }
            }
            Event::Text(t)
            | Event::Code(t)
            | Event::Html(t)
            | Event::InlineHtml(t)
            | Event::InlineMath(t)
            | Event::DisplayMath(t) => {
                let is_code = src.get(range.clone()).is_some_and(|s| s.starts_with('`'));
                let html = src
                    .get(range.clone())
                    .is_some_and(|s| s.trim_start().starts_with('<'));
                let run = Run {
                    text: t.to_string(),
                    bold: style.bold > 0,
                    italic: style.italic > 0,
                    code: in_code || is_code || html,
                    strike: style.strike > 0,
                    link: style.links.last().cloned(),
                };
                push_run(
                    run,
                    &mut row,
                    &mut cur,
                    depth,
                    quote,
                    &mut marker,
                    line,
                    in_code,
                );
            }
            Event::SoftBreak => {
                let run = Run {
                    text: " ".into(),
                    ..Default::default()
                };
                push_run(
                    run,
                    &mut row,
                    &mut cur,
                    depth,
                    quote,
                    &mut marker,
                    line,
                    in_code,
                );
            }
            Event::HardBreak => {
                let run = Run {
                    text: "\n".into(),
                    ..Default::default()
                };
                push_run(
                    run,
                    &mut row,
                    &mut cur,
                    depth,
                    quote,
                    &mut marker,
                    line,
                    in_code,
                );
            }
            _ => {}
        }
    }
    flush(&mut out, &mut cur);
    out
}

#[allow(clippy::too_many_arguments)]
fn push_run(
    run: Run,
    row: &mut Option<(bool, Vec<Vec<Run>>)>,
    cur: &mut Option<Block>,
    depth: u8,
    quote: u8,
    marker: &mut Option<String>,
    line: usize,
    in_code: bool,
) {
    if let Some((_, cells)) = row.as_mut() {
        if let Some(cell) = cells.last_mut() {
            cell.push(run);
        }
        return;
    }
    if cur.is_none() {
        // Text of a tight list item comes without a paragraph.
        *cur = Some(Block {
            kind: Kind::Text,
            runs: Vec::new(),
            depth,
            quote,
            marker: marker.take(),
            line,
        });
    }
    let b = cur.as_mut().unwrap();
    if in_code {
        match b.runs.first_mut() {
            Some(r) => r.text.push_str(&run.text),
            None => b.runs.push(Run { code: true, ..run }),
        }
        return;
    }
    // Join with the previous run when the style is the same.
    if let Some(last) = b.runs.last_mut() {
        let same = (last.bold, last.italic, last.code, last.strike, &last.link)
            == (run.bold, run.italic, run.code, run.strike, &run.link);
        if same {
            last.text.push_str(&run.text);
            return;
        }
    }
    b.runs.push(run);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_inline_styles() {
        let b = parse("# Title\n\nSome **bold**, *it*, `code` and [link](https://x.y).\n");
        assert_eq!(b[0].kind, Kind::Heading(1));
        assert_eq!(b[0].text(), "Title");
        let r = &b[1].runs;
        assert!(r.iter().any(|r| r.bold && r.text == "bold"));
        assert!(r.iter().any(|r| r.italic && r.text == "it"));
        assert!(r.iter().any(|r| r.code && r.text == "code"));
        assert!(
            r.iter()
                .any(|r| r.link.as_deref() == Some("https://x.y") && r.text == "link")
        );
        assert_eq!(b[1].line, 2);
    }

    #[test]
    fn lists_with_markers_and_nesting() {
        let b = parse("1. one\n2. two\n   - inner\n- [x] done\n- [ ] todo\n");
        let m: Vec<(Option<String>, u8, String)> = b
            .iter()
            .map(|b| (b.marker.clone(), b.depth, b.text()))
            .collect();
        assert_eq!(m[0], (Some("1.".into()), 1, "one".into()));
        assert_eq!(m[1], (Some("2.".into()), 1, "two".into()));
        assert_eq!(m[2], (Some("•".into()), 2, "inner".into()));
        assert_eq!(m[3].0.as_deref(), Some("☑"));
        assert_eq!(m[4].0.as_deref(), Some("☐"));
    }

    #[test]
    fn code_quote_rule_table() {
        let src = "```js\nlet a = 1;\n```\n\n> quoted\n\n---\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let b = parse(src);
        assert_eq!(b[0].kind, Kind::Code);
        assert_eq!(b[0].text(), "let a = 1;");
        assert_eq!((b[1].quote, b[1].text().as_str()), (1, "quoted"));
        assert_eq!(b[2].kind, Kind::Rule);
        match (&b[3].kind, &b[4].kind) {
            (
                Kind::Row {
                    header: true,
                    cells: h,
                },
                Kind::Row {
                    header: false,
                    cells: r,
                },
            ) => {
                assert_eq!(h.len(), 2);
                assert_eq!(r[1][0].text, "2");
            }
            other => panic!("{other:?}"),
        }
    }
}
