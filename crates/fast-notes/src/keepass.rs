// SPDX-License-Identifier: AGPL-3.0-or-later
//! The KeePass tree as XML: groups, entries, fields, times. Reading and
//! writing the encrypted file (KDBX) is fast Pro's (see [`crate::vault`]);
//! the tree it opens is edited here, like a CherryTree document.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;

use crate::xml::{Elem, Node};

const SIG1: u32 = 0x9AA2_D903;
const SIG2: u32 = 0xB54B_FB67;

/// Does this look like a KeePass database (KDBX 3 or 4)?
pub fn is_kdbx(bytes: &[u8]) -> bool {
    bytes.len() >= 12
        && u32::from_le_bytes(bytes[0..4].try_into().unwrap()) == SIG1
        && u32::from_le_bytes(bytes[4..8].try_into().unwrap()) == SIG2
}

/// The database name (Meta/DatabaseName).
pub fn name(doc: &Elem) -> String {
    doc.child("Meta")
        .map(|m| m.child_text("DatabaseName"))
        .unwrap_or_default()
}

/// The top group.
pub fn root_group(doc: &Elem) -> Option<&Elem> {
    doc.child("Root")?.child("Group")
}

pub fn root_group_mut(doc: &mut Elem) -> Option<&mut Elem> {
    doc.child_mut("Root")?.child_mut("Group")
}

/// Seconds since 0001-01-01 as KDBX 4 writes times: base64 of an i64.
pub fn time_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + 62_135_596_800;
    B64.encode(secs.to_le_bytes())
}

/// "2026-12-04 21:40" (UTC) from a KDBX time (base64 or ISO text).
pub fn time_text(t: &str) -> String {
    let secs = match B64.decode(t.trim()) {
        Ok(b) if b.len() == 8 => i64::from_le_bytes(b.try_into().unwrap()) - 62_135_596_800,
        _ => return t.replace('T', " ").trim_end_matches('Z').to_string(),
    };
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

pub fn new_uuid() -> String {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).expect("system random numbers");
    B64.encode(b)
}

/// A `Times` element, everything now.
pub fn times() -> Elem {
    let now = time_now();
    let mut t = Elem::new("Times");
    for k in [
        "CreationTime",
        "LastModificationTime",
        "LastAccessTime",
        "ExpiryTime",
        "LocationChanged",
    ] {
        t.child_or_add(k).set_text(&now);
    }
    t.child_or_add("Expires").set_text("False");
    t.child_or_add("UsageCount").set_text("0");
    t
}

/// A `String` value of an entry (Title, UserName, Password, URL, Notes, …).
pub fn field(entry: &Elem, key: &str) -> String {
    entry
        .elems()
        .filter(|e| e.name == "String")
        .find(|s| s.child_text("Key") == key)
        .map(|s| s.child_text("Value"))
        .unwrap_or_default()
}

pub fn set_field(entry: &mut Elem, key: &str, value: &str, protect: bool) {
    let pos = entry
        .elems()
        .position(|s| s.name == "String" && s.child_text("Key") == key);
    let s = match pos {
        Some(i) => entry.elems_mut().nth(i).unwrap(),
        None => {
            let mut s = Elem::new("String");
            s.child_or_add("Key").set_text(key);
            s.child_or_add("Value");
            // Before History, which KeePass keeps last.
            let at = entry
                .children
                .iter()
                .position(|n| matches!(n, Node::Elem(e) if e.name == "History"))
                .unwrap_or(entry.children.len());
            entry.children.insert(at, Node::Elem(s));
            entry
                .elems_mut()
                .filter(|e| e.name == "String")
                .find(|s| s.child_text("Key") == key)
                .unwrap()
        }
    };
    let v = s.child_or_add("Value");
    v.set_text(value);
    if protect {
        v.set_attr("Protected", "True");
    }
}

/// Keep the entry as it was in its History, then mark it modified.
pub fn touch_entry(entry: &mut Elem) {
    let mut old = entry.clone();
    old.children
        .retain(|n| !matches!(n, Node::Elem(e) if e.name == "History"));
    entry.child_or_add("History").children.push(Node::Elem(old));
    touch(entry);
}

pub fn touch(e: &mut Elem) {
    let now = time_now();
    let t = e.child_or_add("Times");
    t.child_or_add("LastModificationTime").set_text(&now);
}

pub fn new_entry(title: &str) -> Elem {
    let mut e = Elem::new("Entry");
    e.child_or_add("UUID").set_text(&new_uuid());
    e.children.push(Node::Elem(times()));
    for (k, v, p) in [
        ("Title", title, false),
        ("UserName", "", false),
        ("Password", "", true),
        ("URL", "", false),
        ("Notes", "", false),
    ] {
        set_field(&mut e, k, v, p);
    }
    e
}

pub fn new_group(name: &str) -> Elem {
    let mut g = Elem::new("Group");
    g.child_or_add("UUID").set_text(&new_uuid());
    g.child_or_add("Name").set_text(name);
    g.children.push(Node::Elem(times()));
    g.child_or_add("IsExpanded").set_text("True");
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_and_times() {
        let mut e = new_entry("mail");
        assert_eq!(field(&e, "Title"), "mail");
        set_field(&mut e, "Password", "x", true);
        set_field(&mut e, "Custom", "y", false);
        assert_eq!(field(&e, "Custom"), "y");
        touch_entry(&mut e);
        assert!(e.child("History").is_some());
        assert_eq!(time_text(&time_now()).len(), 16);
        assert_eq!(time_text("2026-01-02T03:04:05Z"), "2026-01-02 03:04:05");
        assert!(!is_kdbx(b"not a database"));
        assert_eq!(new_uuid().len(), 24);
    }
}
