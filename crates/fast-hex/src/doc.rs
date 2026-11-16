// SPDX-License-Identifier: AGPL-3.0-or-later
//! Bytes being edited in the hex editor, with undo and redo.

#[derive(Clone, Debug, PartialEq, Eq)]
struct Op {
    at: usize,
    removed: Vec<u8>,
    inserted: Vec<u8>,
    /// Consecutive overwrites of single nibbles merge into one undo step.
    typing: bool,
}

#[derive(Clone, Debug, Default)]
pub struct HexDoc {
    bytes: Vec<u8>,
    undo: Vec<Op>,
    redo: Vec<Op>,
    pub modified: bool,
    /// Counts changes, so views know when to look again.
    revision: u64,
}

impl HexDoc {
    pub fn new(bytes: Vec<u8>) -> HexDoc {
        HexDoc {
            bytes,
            ..Default::default()
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Replace `[a, b)` with `ins`.
    pub fn replace(&mut self, a: usize, b: usize, ins: &[u8], typing: bool) {
        let (a, b) = (a.min(self.len()), b.min(self.len()).max(a.min(self.len())));
        if a == b && ins.is_empty() {
            return;
        }
        let removed: Vec<u8> = self.bytes.splice(a..b, ins.iter().copied()).collect();
        self.revision += 1;
        self.redo.clear();
        self.modified = true;
        if typing {
            if let Some(last) = self.undo.last_mut() {
                // Typing over the next byte continues the same step.
                if last.typing && last.at + last.inserted.len() == a && removed.len() == ins.len() {
                    last.removed.extend_from_slice(&removed);
                    last.inserted.extend_from_slice(ins);
                    return;
                }
                // Changing the low nibble of the byte just typed.
                if last.typing
                    && last.at + last.inserted.len() == a + 1
                    && removed.len() == 1
                    && ins.len() == 1
                {
                    *last.inserted.last_mut().unwrap() = ins[0];
                    return;
                }
            }
        }
        self.undo.push(Op {
            at: a,
            removed,
            inserted: ins.to_vec(),
            typing,
        });
    }

    /// Set one nibble of a byte (`high`: the left digit).
    pub fn set_nibble(&mut self, at: usize, high: bool, v: u8) {
        let old = self.bytes[at];
        let new = if high {
            (old & 0x0f) | (v << 4)
        } else {
            (old & 0xf0) | (v & 0x0f)
        };
        self.replace(at, at + 1, &[new], true);
    }

    /// Returns the byte range to select after the step.
    pub fn undo(&mut self) -> Option<(usize, usize)> {
        let op = self.undo.pop()?;
        self.revision += 1;
        self.bytes
            .splice(op.at..op.at + op.inserted.len(), op.removed.iter().copied());
        self.modified = true;
        let r = (op.at, op.at + op.removed.len());
        self.redo.push(op);
        Some(r)
    }

    pub fn redo(&mut self) -> Option<(usize, usize)> {
        let op = self.redo.pop()?;
        self.revision += 1;
        self.bytes
            .splice(op.at..op.at + op.removed.len(), op.inserted.iter().copied());
        self.modified = true;
        let r = (op.at, op.at + op.inserted.len());
        self.undo.push(op);
        Some(r)
    }
}

/// "4D 5A 90" → bytes. Spaces, commas, "0x" and line breaks are ignored.
pub fn parse_hex(s: &str) -> Option<Vec<u8>> {
    let clean: String = s
        .replace("0x", "")
        .replace("0X", "")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',' && *c != '-')
        .collect();
    if clean.is_empty() || clean.len() % 2 != 0 {
        return None;
    }
    (0..clean.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&clean[i..i + 2], 16).ok())
        .collect()
}

pub fn to_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_nibbles_undoes_as_one_step() {
        let mut d = HexDoc::new(vec![0x00, 0x00, 0x00]);
        d.set_nibble(0, true, 0x4);
        d.set_nibble(0, false, 0xd);
        d.set_nibble(1, true, 0x5);
        d.set_nibble(1, false, 0xa);
        assert_eq!(d.bytes(), &[0x4d, 0x5a, 0x00]);
        assert_eq!(d.undo(), Some((0, 2)));
        assert_eq!(d.bytes(), &[0, 0, 0]);
        assert_eq!(d.redo(), Some((0, 2)));
        assert_eq!(d.bytes(), &[0x4d, 0x5a, 0x00]);
    }

    #[test]
    fn insert_and_delete() {
        let mut d = HexDoc::new(vec![1, 2, 3]);
        d.replace(1, 1, &[9, 9], false);
        assert_eq!(d.bytes(), &[1, 9, 9, 2, 3]);
        d.replace(0, 2, &[], false);
        assert_eq!(d.bytes(), &[9, 2, 3]);
        d.undo();
        d.undo();
        assert_eq!(d.bytes(), &[1, 2, 3]);
        assert!(d.modified);
    }

    #[test]
    fn hex_text() {
        assert_eq!(parse_hex("4D 5a, 0x90"), Some(vec![0x4d, 0x5a, 0x90]));
        assert_eq!(parse_hex("4D5"), None);
        assert_eq!(parse_hex("zz"), None);
        assert_eq!(to_hex(&[0, 255]), "00 FF");
    }
}
