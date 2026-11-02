// SPDX-License-Identifier: AGPL-3.0-or-later
//! Find and replace. Positions are UTF-16 offsets, as Win32 edit controls use.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub needle: String,
    pub match_case: bool,
    pub whole_word: bool,
}

/// A match: `[start, end)` in UTF-16 units, and whether the search wrapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub wrapped: bool,
}

struct Chars {
    /// (UTF-16 offset, char), plus a final entry with the total length.
    pos: Vec<usize>,
    ch: Vec<char>,
}

fn chars(text: &str) -> Chars {
    let mut pos = Vec::with_capacity(text.len() + 1);
    let mut ch = Vec::with_capacity(text.len());
    let mut u = 0;
    for c in text.chars() {
        pos.push(u);
        ch.push(c);
        u += c.len_utf16();
    }
    pos.push(u);
    Chars { pos, ch }
}

fn same(a: char, b: char, match_case: bool) -> bool {
    a == b || (!match_case && a.to_lowercase().eq(b.to_lowercase()))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// All matches, in order, as char indexes.
fn matches(t: &Chars, q: &Query) -> Vec<(usize, usize)> {
    let n: Vec<char> = q.needle.chars().collect();
    let mut out = Vec::new();
    if n.is_empty() || n.len() > t.ch.len() {
        return out;
    }
    let mut i = 0;
    while i + n.len() <= t.ch.len() {
        let hit = n
            .iter()
            .enumerate()
            .all(|(k, &c)| same(t.ch[i + k], c, q.match_case));
        let word_ok = !q.whole_word
            || ((i == 0 || !is_word(t.ch[i - 1]))
                && (i + n.len() == t.ch.len() || !is_word(t.ch[i + n.len()])));
        if hit && word_ok {
            out.push((i, i + n.len()));
            i += n.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Next match after `from` (down) or before `from` (up), wrapping around.
pub fn find(text: &str, q: &Query, from: usize, down: bool) -> Option<Found> {
    let t = chars(text);
    let all = matches(&t, q);
    let to_utf16 = |(a, b): (usize, usize)| (t.pos[a], t.pos[b]);
    let all: Vec<(usize, usize)> = all.into_iter().map(to_utf16).collect();
    let hit = if down {
        all.iter()
            .find(|m| m.0 >= from)
            .map(|m| (*m, false))
            .or_else(|| all.first().map(|m| (*m, true)))
    } else {
        all.iter()
            .rev()
            .find(|m| m.1 <= from)
            .map(|m| (*m, false))
            .or_else(|| all.last().map(|m| (*m, true)))
    };
    hit.map(|((start, end), wrapped)| Found {
        start,
        end,
        wrapped,
    })
}

/// Whether `text[start..end]` (UTF-16) is a match of the query.
pub fn is_match(text: &str, q: &Query, start: usize, end: usize) -> bool {
    let t = chars(text);
    matches(&t, q)
        .iter()
        .any(|&(a, b)| t.pos[a] == start && t.pos[b] == end)
}

/// Replace every match. Returns the new text and the number of replacements.
pub fn replace_all(text: &str, q: &Query, with: &str) -> (String, usize) {
    let t = chars(text);
    let all = matches(&t, q);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for &(a, b) in &all {
        out.extend(&t.ch[last..a]);
        out.push_str(with);
        last = b;
    }
    out.extend(&t.ch[last..]);
    (out, all.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: &str, case: bool, word: bool) -> Query {
        Query {
            needle: n.into(),
            match_case: case,
            whole_word: word,
        }
    }

    #[test]
    fn finds_down_and_up_with_wrap() {
        let t = "cat dog Cat";
        assert_eq!(
            find(t, &q("cat", false, false), 1, true),
            Some(Found {
                start: 8,
                end: 11,
                wrapped: false
            })
        );
        assert_eq!(
            find(t, &q("cat", true, false), 1, true),
            Some(Found {
                start: 0,
                end: 3,
                wrapped: true
            })
        );
        assert_eq!(
            find(t, &q("cat", false, false), 8, false),
            Some(Found {
                start: 0,
                end: 3,
                wrapped: false
            })
        );
        assert_eq!(find(t, &q("cow", false, false), 0, true), None);
    }

    #[test]
    fn whole_word_and_utf16_offsets() {
        let t = "𝄞 cats cat";
        let f = find(t, &q("cat", false, true), 0, true).unwrap();
        assert_eq!((f.start, f.end), (8, 11)); // 𝄞 is two UTF-16 units
        assert!(is_match(t, &q("CAT", false, true), 8, 11));
        assert!(!is_match(t, &q("cat", false, true), 3, 6));
    }

    #[test]
    fn replaces_all() {
        assert_eq!(
            replace_all("Привет привет", &q("привет", false, false), "hi"),
            ("hi hi".into(), 2)
        );
        assert_eq!(
            replace_all("aaa", &q("aa", true, false), "b"),
            ("ba".into(), 1)
        );
    }
}
