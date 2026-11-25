// SPDX-License-Identifier: AGPL-3.0-or-later
//! The editor's text: UTF-16 with CRLF line breaks, line index, undo and redo.
//! Offsets are UTF-16 units, as in Win32 edit controls.
//!
//! The text lives in blocks of about [`TARGET`] units that end after a line
//! break, so every line is one contiguous slice and an edit touches only
//! its blocks: typing at the start of a 300 MB file copies a few kilobytes,
//! not the whole text. Prefix sums over the blocks map offsets and lines.

const CR: u16 = b'\r' as u16;
const LF: u16 = b'\n' as u16;

/// Preferred block size in UTF-16 units (64 KB). A block is split once it
/// grows past twice this; a single longer line stays in one block.
pub(crate) const TARGET: usize = 32 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Edit {
    at: usize,
    removed: Vec<u16>,
    inserted: Vec<u16>,
    sel_before: (usize, usize),
    typing: bool,
}

#[derive(Clone, Debug, Default)]
struct Block {
    text: Vec<u16>,
    /// Local offsets where lines start. Always has 0; every other entry is
    /// the position after an LF. The last block of the buffer also lists
    /// its end when the text ends with LF (the empty last line).
    starts: Vec<u32>,
}

impl Block {
    fn new(text: Vec<u16>, last: bool) -> Block {
        let mut starts = vec![0u32];
        for (i, &u) in text.iter().enumerate() {
            if u == LF && (i + 1 < text.len() || last) {
                starts.push((i + 1) as u32);
            }
        }
        Block { text, starts }
    }
}

#[derive(Clone, Debug)]
pub struct Buffer {
    blocks: Vec<Block>,
    /// `len_before[k]`: units before block k; one more entry for the total.
    len_before: Vec<usize>,
    /// `lines_before[k]`: lines that start before block k; plus the total.
    lines_before: Vec<usize>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    pub modified: bool,
}

impl Default for Buffer {
    fn default() -> Buffer {
        Buffer::new()
    }
}

fn is_word(u: u16) -> bool {
    char::from_u32(u as u32).is_some_and(|c| c.is_alphanumeric() || c == '_')
        || (0xd800..0xe000).contains(&u)
}

fn is_space(u: u16) -> bool {
    u == b' ' as u16 || u == b'\t' as u16
}

/// Cut text into blocks at line breaks near TARGET units each.
fn split(text: &[u16], last: bool) -> Vec<Block> {
    let mut out = Vec::with_capacity(text.len() / TARGET + 1);
    let mut from = 0;
    while text.len() - from > 2 * TARGET {
        // The first LF at or after TARGET units; none: the rest is one line.
        let Some(lf) = text[from + TARGET..].iter().position(|&u| u == LF) else {
            break;
        };
        let end = from + TARGET + lf + 1;
        if end >= text.len() {
            break;
        }
        out.push(Block::new(text[from..end].to_vec(), false));
        from = end;
    }
    out.push(Block::new(text[from..].to_vec(), last));
    out
}

/// A run of text that ends after a line break (or is the end of the text),
/// ready to be a block. Decoders make them, on several threads if they
/// like, and [`Buffer::from_pieces`] puts them together without copying.
pub struct Piece(Block);

impl Piece {
    pub fn new(text: Vec<u16>) -> Piece {
        Piece(Block::new(text, false))
    }
}

impl Buffer {
    pub fn new() -> Buffer {
        let mut b = Buffer {
            blocks: vec![Block::new(Vec::new(), true)],
            len_before: Vec::new(),
            lines_before: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            modified: false,
        };
        b.sums();
        b
    }

    pub fn from_text(s: &str) -> Buffer {
        let mut b = Buffer::new();
        b.set_text(&s.encode_utf16().collect::<Vec<_>>());
        b
    }

    /// The text of `pieces` in order; each but the last ends after an LF.
    pub fn from_pieces(pieces: Vec<Piece>) -> Buffer {
        let mut blocks: Vec<Block> = pieces
            .into_iter()
            .map(|p| p.0)
            .filter(|b| !b.text.is_empty())
            .collect();
        match blocks.last_mut() {
            Some(last) => {
                // The last block lists its end when the text ends with LF.
                if last.text.last() == Some(&LF) {
                    last.starts.push(last.text.len() as u32);
                }
            }
            None => blocks.push(Block::new(Vec::new(), true)),
        }
        let mut b = Buffer {
            blocks,
            len_before: Vec::new(),
            lines_before: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            modified: false,
        };
        b.sums();
        b
    }

    /// Replace everything; clears undo and the modified flag.
    pub fn set_text(&mut self, text: &[u16]) {
        self.blocks = split(text, true);
        self.undo.clear();
        self.redo.clear();
        self.modified = false;
        self.sums();
    }

    /// Prefix sums over the blocks: a few thousand additions.
    fn sums(&mut self) {
        self.len_before.clear();
        self.lines_before.clear();
        let (mut len, mut lines) = (0, 0);
        for b in &self.blocks {
            self.len_before.push(len);
            self.lines_before.push(lines);
            len += b.text.len();
            lines += b.starts.len();
        }
        self.len_before.push(len);
        self.lines_before.push(lines);
    }

    pub fn len(&self) -> usize {
        *self.len_before.last().unwrap_or(&0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The whole text in order, block by block.
    pub fn chunks(&self) -> impl Iterator<Item = &[u16]> {
        self.blocks.iter().map(|b| b.text.as_slice())
    }

    pub fn string(&self) -> String {
        String::from_utf16_lossy(&self.range(0, self.len()))
    }

    /// The block that holds offset `off` (an offset at a block boundary
    /// belongs to the block that starts there) and the local offset.
    fn block_of(&self, off: usize) -> (usize, usize) {
        let off = off.min(self.len());
        let n = self.blocks.len();
        // Last k with len_before[k] <= off.
        let k = self.len_before[..n].partition_point(|&s| s <= off) - 1;
        // An offset at the very end belongs to the last block.
        (k.min(n - 1), off - self.len_before[k.min(n - 1)])
    }

    fn block_of_line(&self, line: usize) -> (usize, usize) {
        let n = self.blocks.len();
        let line = line.min(self.line_count() - 1);
        let k = self.lines_before[..n].partition_point(|&s| s <= line) - 1;
        (k, line - self.lines_before[k])
    }

    /// The unit at an offset (0 past the end).
    pub fn at(&self, off: usize) -> u16 {
        if off >= self.len() {
            return 0;
        }
        let (k, i) = self.block_of(off);
        self.blocks[k].text.get(i).copied().unwrap_or(0)
    }

    /// A copy of `[a, b)`.
    pub fn range(&self, a: usize, b: usize) -> Vec<u16> {
        let (a, b) = (a.min(self.len()), b.min(self.len()));
        let mut out = Vec::with_capacity(b.saturating_sub(a));
        if a >= b {
            return out;
        }
        let (mut k, mut i) = self.block_of(a);
        let mut left = b - a;
        while left > 0 && k < self.blocks.len() {
            let t = &self.blocks[k].text[i..];
            let n = t.len().min(left);
            out.extend_from_slice(&t[..n]);
            left -= n;
            k += 1;
            i = 0;
        }
        out
    }

    pub fn line_count(&self) -> usize {
        *self.lines_before.last().unwrap_or(&1)
    }

    /// Length of every line in order, line break included: one pass over
    /// the blocks, no lookup per line.
    pub fn line_lens(&self) -> impl Iterator<Item = usize> + '_ {
        self.blocks.iter().flat_map(|b| {
            let end = b.text.len() as u32;
            b.starts
                .iter()
                .enumerate()
                .map(move |(i, &s)| (b.starts.get(i + 1).copied().unwrap_or(end) - s) as usize)
        })
    }

    pub fn line_of(&self, off: usize) -> usize {
        let (k, i) = self.block_of(off);
        let s = &self.blocks[k].starts;
        let local = s.partition_point(|&x| x as usize <= i) - 1;
        self.lines_before[k] + local
    }

    pub fn line_start(&self, line: usize) -> usize {
        if line >= self.line_count() {
            return self.len();
        }
        let (k, l) = self.block_of_line(line);
        self.len_before[k] + self.blocks[k].starts[l] as usize
    }

    /// Local range of a line's text in its block, before CRLF or LF.
    fn line_span(&self, line: usize) -> (usize, usize, usize) {
        let (k, l) = self.block_of_line(line);
        let b = &self.blocks[k];
        let start = b.starts[l] as usize;
        let next = b.starts.get(l + 1).map_or(b.text.len(), |&x| x as usize);
        let mut end = next;
        if end > start && b.text[end - 1] == LF {
            end -= 1;
            if end > start && b.text[end - 1] == CR {
                end -= 1;
            }
        }
        (k, start, end)
    }

    /// End of the line's text, before CRLF or LF.
    pub fn line_end(&self, line: usize) -> usize {
        if line >= self.line_count() {
            return self.len();
        }
        let (k, _, end) = self.line_span(line);
        self.len_before[k] + end
    }

    pub fn line(&self, line: usize) -> &[u16] {
        if line >= self.line_count() {
            return &[];
        }
        let (k, start, end) = self.line_span(line);
        &self.blocks[k].text[start..end]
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
        let mut p = off.min(self.len()) - 1;
        if p > 0 {
            let (u, before) = (self.at(p), self.at(p - 1));
            let crlf = u == LF && before == CR;
            let pair = (0xdc00..0xe000).contains(&u) && (0xd800..0xdc00).contains(&before);
            if crlf || pair {
                p -= 1;
            }
        }
        p
    }

    pub fn next(&self, off: usize) -> usize {
        let len = self.len();
        if off >= len {
            return len;
        }
        let mut p = off + 1;
        let (u, after) = (self.at(off), self.at(p));
        if p < len
            && ((u == CR && after == LF)
                || ((0xd800..0xdc00).contains(&u) && (0xdc00..0xe000).contains(&after)))
        {
            p += 1;
        }
        p
    }

    pub fn word_left(&self, off: usize) -> usize {
        let len = self.len();
        let mut p = self.prev(off);
        while p > 0 && p < len && is_space(self.at(p)) {
            p = self.prev(p);
        }
        if p < len && is_word(self.at(p)) {
            while p > 0 && is_word(self.at(p - 1)) {
                p -= 1;
            }
        }
        p
    }

    pub fn word_right(&self, off: usize) -> usize {
        let len = self.len();
        let mut p = off;
        if p < len && is_word(self.at(p)) {
            while p < len && is_word(self.at(p)) {
                p += 1;
            }
        } else {
            p = self.next(p);
        }
        while p < len && is_space(self.at(p)) {
            p += 1;
        }
        p
    }

    /// The word (or run of other characters) around `off`.
    pub fn word_at(&self, off: usize) -> (usize, usize) {
        let l = self.line_of(off);
        let ls = self.line_start(l);
        let le = self.line_end(l);
        if off >= le {
            return (off, off);
        }
        let t = self.line(l);
        let kind = |u: u16| {
            if is_word(u) {
                0
            } else if is_space(u) {
                1
            } else {
                2
            }
        };
        let i = off - ls;
        let k = kind(t[i]);
        let mut a = i;
        while a > 0 && kind(t[a - 1]) == k {
            a -= 1;
        }
        let mut b = i;
        while b < t.len() && kind(t[b]) == k {
            b += 1;
        }
        (ls + a, ls + b)
    }

    /// Replace `[a, b)` with `ins` in the blocks; returns what was there.
    fn splice(&mut self, a: usize, b: usize, ins: &[u16]) -> Vec<u16> {
        let removed = self.range(a, b);
        let (ka, la) = self.block_of(a);
        let (kb, lb) = self.block_of(b);
        let last = kb + 1 == self.blocks.len();
        if ka == kb && self.blocks[ka].text.len() - (lb - la) + ins.len() <= 2 * TARGET {
            // The common case: inside one block.
            let blk = &mut self.blocks[ka];
            blk.text.splice(la..lb, ins.iter().copied());
            let text = std::mem::take(&mut blk.text);
            *blk = Block::new(text, last);
        } else {
            let mut text = Vec::with_capacity(la + ins.len() + self.blocks[kb].text.len() - lb);
            text.extend_from_slice(&self.blocks[ka].text[..la]);
            text.extend_from_slice(ins);
            text.extend_from_slice(&self.blocks[kb].text[lb..]);
            let new = split(&text, last);
            self.blocks.splice(ka..=kb, new);
        }
        // Emptied blocks go; the last block lists the start of an empty last
        // line, which may have changed.
        if self.blocks.len() > 1 {
            self.blocks.retain(|blk| !blk.text.is_empty());
        }
        if self.blocks.is_empty() {
            self.blocks.push(Block::new(Vec::new(), true));
        }
        let lk = self.blocks.len() - 1;
        let text = std::mem::take(&mut self.blocks[lk].text);
        self.blocks[lk] = Block::new(text, true);
        self.sums();
        removed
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
        let removed = self.splice(a, b, ins);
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
        self.splice(e.at, e.at + e.inserted.len(), &e.removed);
        self.modified = true;
        let sel = e.sel_before;
        self.redo.push(e);
        Some(sel)
    }

    pub fn redo(&mut self) -> Option<(usize, usize)> {
        let e = self.redo.pop()?;
        self.splice(e.at, e.at + e.removed.len(), &e.inserted);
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

    /// Lines of a plain Vec model, as the buffer must see them.
    fn model_lines(t: &[u16]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut s = 0;
        for (i, &u) in t.iter().enumerate() {
            if u == LF {
                let mut e = i;
                if e > s && t[e - 1] == CR {
                    e -= 1;
                }
                out.push((s, e));
                s = i + 1;
            }
        }
        out.push((s, t.len()));
        out
    }

    fn check(b: &Buffer, t: &[u16]) {
        assert_eq!(b.len(), t.len());
        let lines = model_lines(t);
        assert_eq!(b.line_count(), lines.len());
        for (l, &(s, e)) in lines.iter().enumerate().step_by(97) {
            assert_eq!(b.line_start(l), s, "start of line {l}");
            assert_eq!(b.line_end(l), e, "end of line {l}");
            assert_eq!(b.line(l), &t[s..e]);
            assert_eq!(b.line_of(s), l);
            assert_eq!(b.line_of(e), l);
        }
        assert_eq!(b.range(0, t.len()), t);
        // Line lengths with the break: from one start to the next.
        let lens: Vec<usize> = b.line_lens().collect();
        assert_eq!(lens.len(), lines.len());
        for (l, &(s, _)) in lines.iter().enumerate() {
            let next = lines.get(l + 1).map_or(t.len(), |&(n, _)| n);
            assert_eq!(lens[l], next - s, "length of line {l}");
        }
    }

    #[test]
    fn random_edits_across_blocks() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        // About five blocks of lines of different lengths.
        let mut t: Vec<u16> = Vec::new();
        while t.len() < 5 * TARGET {
            let n = rnd(120);
            t.extend(std::iter::repeat_n(b'a' as u16 + (n % 26) as u16, n));
            t.extend_from_slice(if rnd(3) == 0 { &[LF] } else { &[CR, LF] });
        }
        let original = t.clone();
        let mut b = Buffer::new();
        b.set_text(&t);
        check(&b, &t);
        for step in 0..1500 {
            let a = rnd(t.len() + 1);
            let span = if rnd(10) == 0 {
                rnd(3 * TARGET)
            } else {
                rnd(4)
            };
            let e = (a + span).min(t.len());
            let ins: Vec<u16> = match rnd(5) {
                0 => vec![CR, LF],
                1 => vec![LF],
                2 => Vec::new(),
                3 => (0..rnd(2 * TARGET))
                    .map(|i| if i % 50 == 49 { LF } else { b'x' as u16 })
                    .collect(),
                _ => vec![b'z' as u16; rnd(5) + 1],
            };
            b.replace(a, e, &ins, (a, e), false);
            t.splice(a..e, ins.iter().copied());
            if step % 50 == 0 {
                check(&b, &t);
            }
        }
        check(&b, &t);
        while b.undo().is_some() {}
        check(&b, &original);
        while b.redo().is_some() {}
        check(&b, &t);
    }

    #[test]
    fn indent() {
        let b = Buffer::from_text("\t  x = 1");
        assert_eq!(b.indent(0), w("\t  "));
    }
}
