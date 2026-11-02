// SPDX-License-Identifier: AGPL-3.0-or-later
//! The editor's text: UTF-16 with CRLF line breaks, line index, undo and redo.
//! Offsets are UTF-16 units, as in Win32 edit controls.

const CR: u16 = b'\r' as u16;
const LF: u16 = b'\n' as u16;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Edit {
    at: usize,
    removed: Vec<u16>,
    inserted: Vec<u16>,
    sel_before: (usize, usize),
    typing: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Buffer {
    text: Vec<u16>,
    /// Offset where each line starts; always at least one entry.
    starts: Vec<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    pub modified: bool,
}

fn is_word(u: u16) -> bool {
    char::from_u32(u as u32).is_some_and(|c| c.is_alphanumeric() || c == '_')
        || (0xd800..0xe000).contains(&u)
}

fn is_space(u: u16) -> bool {
    u == b' ' as u16 || u == b'\t' as u16
}

impl Buffer {
    pub fn new() -> Buffer {
        Buffer {
            starts: vec![0],
            ..Default::default()
        }
    }

    pub fn from_text(s: &str) -> Buffer {
        let mut b = Buffer::new();
        b.set_text(&s.encode_utf16().collect::<Vec<_>>());
        b
    }

    /// Replace everything; clears undo and the modified flag.
    pub fn set_text(&mut self, text: &[u16]) {
        self.text = text.to_vec();
        self.undo.clear();
        self.redo.clear();
        self.modified = false;
        self.reindex(0);
    }

    pub fn text(&self) -> &[u16] {
        &self.text
    }

    pub fn string(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn reindex(&mut self, from_line: usize) {
        let from_line = from_line.min(self.starts.len().saturating_sub(1));
        self.starts.truncate(from_line + 1);
        if self.starts.is_empty() {
            self.starts.push(0);
        }
        let begin = self.starts[from_line];
        for (i, &u) in self.text[begin..].iter().enumerate() {
            if u == LF {
                self.starts.push(begin + i + 1);
            }
        }
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    pub fn line_of(&self, off: usize) -> usize {
        let off = off.min(self.text.len());
        match self.starts.binary_search(&off) {
            Ok(l) => l,
            Err(l) => l - 1,
        }
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(self.text.len())
    }

    /// End of the line's text, before CRLF or LF.
    pub fn line_end(&self, line: usize) -> usize {
        let next = self
            .starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.text.len() + 1);
        if next > self.text.len() {
            return self.text.len();
        }
        let mut e = next - 1; // the LF
        if e > self.line_start(line) && self.text[e - 1] == CR {
            e -= 1;
        }
        e
    }

    pub fn line(&self, line: usize) -> &[u16] {
        &self.text[self.line_start(line)..self.line_end(line)]
    }

    /// Leading spaces and tabs of a line.
    pub fn indent(&self, line: usize) -> Vec<u16> {
        self.line(line)
            .iter()
            .take_while(|&&u| is_space(u))
            .copied()
            .collect()
    }

    /// One step left: over CRLF and surrogate pairs as a whole.
    pub fn prev(&self, off: usize) -> usize {
        if off == 0 {
            return 0;
        }
        let t = &self.text;
        let mut p = off - 1;
        if p > 0 {
            let crlf = t[p] == LF && t[p - 1] == CR;
            let pair = (0xdc00..0xe000).contains(&t[p]) && (0xd800..0xdc00).contains(&t[p - 1]);
            if crlf || pair {
                p -= 1;
            }
        }
        p
    }

    pub fn next(&self, off: usize) -> usize {
        let t = &self.text;
        if off >= t.len() {
            return t.len();
        }
        let mut p = off + 1;
        if p < t.len()
            && ((t[off] == CR && t[p] == LF)
                || ((0xd800..0xdc00).contains(&t[off]) && (0xdc00..0xe000).contains(&t[p])))
        {
            p += 1;
        }
        p
    }

    pub fn word_left(&self, off: usize) -> usize {
        let mut p = self.prev(off);
        let t = &self.text;
        while p > 0 && p < t.len() && is_space(t[p]) {
            p = self.prev(p);
        }
        if p < t.len() && is_word(t[p]) {
            while p > 0 && is_word(t[p - 1]) {
                p -= 1;
            }
        }
        p
    }

    pub fn word_right(&self, off: usize) -> usize {
        let t = &self.text;
        let mut p = off;
        if p < t.len() && is_word(t[p]) {
            while p < t.len() && is_word(t[p]) {
                p += 1;
            }
        } else {
            p = self.next(p);
        }
        while p < t.len() && is_space(t[p]) {
            p += 1;
        }
        p
    }

    /// The word (or run of other characters) around `off`.
    pub fn word_at(&self, off: usize) -> (usize, usize) {
        let t = &self.text;
        let (ls, le) = {
            let l = self.line_of(off);
            (self.line_start(l), self.line_end(l))
        };
        if off >= le {
            return (off, off);
        }
        let kind = |u: u16| {
            if is_word(u) {
                0
            } else if is_space(u) {
                1
            } else {
                2
            }
        };
        let k = kind(t[off]);
        let mut a = off;
        while a > ls && kind(t[a - 1]) == k {
            a -= 1;
        }
        let mut b = off;
        while b < le && kind(t[b]) == k {
            b += 1;
        }
        (a, b)
    }

    /// Replace `[a, b)` with `ins`. `typing` merges with the previous typing
    /// step for undo. Returns the offset after the inserted text.
    pub fn replace(
        &mut self,
        a: usize,
        b: usize,
        ins: &[u16],
        sel_before: (usize, usize),
        typing: bool,
    ) -> usize {
        let (a, b) = (a.min(b).min(self.len()), a.max(b).min(self.len()));
        if a == b && ins.is_empty() {
            return a;
        }
        let removed: Vec<u16> = self.text.splice(a..b, ins.iter().copied()).collect();
        self.reindex(self.line_of(a));
        self.redo.clear();
        self.modified = true;
        let word_break = ins.iter().any(|&u| !is_word(u));
        let merge = typing
            && removed.is_empty()
            && !word_break
            && self
                .undo
                .last()
                .is_some_and(|e| e.typing && e.removed.is_empty() && e.at + e.inserted.len() == a);
        if merge {
            self.undo
                .last_mut()
                .unwrap()
                .inserted
                .extend_from_slice(ins);
        } else {
            self.undo.push(Edit {
                at: a,
                removed,
                inserted: ins.to_vec(),
                sel_before,
                typing,
            });
        }
        a + ins.len()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Returns the selection to restore.
    pub fn undo(&mut self) -> Option<(usize, usize)> {
        let e = self.undo.pop()?;
        let end = e.at + e.inserted.len();
        self.text.splice(e.at..end, e.removed.iter().copied());
        self.reindex(self.line_of(e.at));
        self.modified = true;
        let sel = e.sel_before;
        self.redo.push(e);
        Some(sel)
    }

    pub fn redo(&mut self) -> Option<(usize, usize)> {
        let e = self.redo.pop()?;
        let end = e.at + e.removed.len();
        self.text.splice(e.at..end, e.inserted.iter().copied());
        self.reindex(self.line_of(e.at));
        self.modified = true;
        let caret = e.at + e.inserted.len();
        self.undo.push(e);
        Some((caret, caret))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn lines() {
        let b = Buffer::from_text("ab\r\ncd\r\n");
        assert_eq!(b.line_count(), 3);
        assert_eq!((b.line_start(1), b.line_end(1)), (4, 6));
        assert_eq!(b.line(0), &w("ab")[..]);
        assert_eq!(b.line_of(5), 1);
        assert_eq!(b.line_of(8), 2);
        assert_eq!(b.line(2), &[] as &[u16]);
        assert_eq!(Buffer::new().line_count(), 1);
    }

    #[test]
    fn steps_over_crlf_and_surrogates() {
        let b = Buffer::from_text("a\r\n𝄞b");
        assert_eq!(b.next(1), 3);
        assert_eq!(b.prev(3), 1);
        assert_eq!(b.next(3), 5);
        assert_eq!(b.prev(5), 3);
    }

    #[test]
    fn words() {
        let b = Buffer::from_text("let foo_bar = 1;");
        assert_eq!(b.word_at(5), (4, 11));
        assert_eq!(b.word_right(0), 4);
        assert_eq!(b.word_left(11), 4);
    }

    #[test]
    fn edit_undo_redo_and_typing_merge() {
        let mut b = Buffer::from_text("x");
        let mut c = 1;
        for ch in ["a", "b", "c"] {
            c = b.replace(c, c, &w(ch), (c, c), true);
        }
        assert_eq!(b.string(), "xabc");
        assert!(b.modified);
        b.replace(c, c, &w(" "), (c, c), true);
        assert_eq!(b.undo(), Some((4, 4)));
        assert_eq!(b.string(), "xabc");
        assert_eq!(b.undo(), Some((1, 1)));
        assert_eq!(b.string(), "x");
        assert!(b.redo().is_some());
        assert_eq!(b.string(), "xabc");
        b.replace(0, 4, &w("1\r\n2"), (0, 4), false);
        assert_eq!(b.line_count(), 2);
        b.undo();
        assert_eq!((b.string().as_str(), b.line_count()), ("xabc", 1));
    }

    #[test]
    fn indent() {
        let b = Buffer::from_text("\t  x = 1");
        assert_eq!(b.indent(0), w("\t  "));
    }
}
