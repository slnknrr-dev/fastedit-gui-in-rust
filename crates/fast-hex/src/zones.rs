// SPDX-License-Identifier: AGPL-3.0-or-later
//! Zones of structured binary files, for coloring the hex editor: headers,
//! tables, code, data and resources of PE (exe, dll) and ELF files, PNG
//! chunks, ZIP entries. Parsing is defensive: a broken file gives fewer
//! zones, never a panic.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneKind {
    Header,
    Table,
    Code,
    Data,
    Strings,
    Resource,
    Meta,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub start: usize,
    pub end: usize,
    pub kind: ZoneKind,
    pub label: String,
}

struct R<'a>(&'a [u8]);

impl R<'_> {
    fn u16le(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.0.get(at..at + 2)?.try_into().ok()?))
    }
    fn u32le(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.0.get(at..at + 4)?.try_into().ok()?))
    }
    fn u16(&self, at: usize, le: bool) -> Option<u16> {
        let b: [u8; 2] = self.0.get(at..at + 2)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }
    fn u32(&self, at: usize, le: bool) -> Option<u32> {
        let b: [u8; 4] = self.0.get(at..at + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }
    fn u64(&self, at: usize, le: bool) -> Option<u64> {
        let b: [u8; 8] = self.0.get(at..at + 8)?.try_into().ok()?;
        Some(if le {
            u64::from_le_bytes(b)
        } else {
            u64::from_be_bytes(b)
        })
    }
    fn u32be(&self, at: usize) -> Option<u32> {
        self.u32(at, false)
    }
    fn cstr(&self, at: usize, max: usize) -> String {
        let s = self.0.get(at..(at + max).min(self.0.len())).unwrap_or(&[]);
        let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
        String::from_utf8_lossy(&s[..end]).into_owned()
    }
}

struct Out {
    len: usize,
    zones: Vec<Zone>,
}

impl Out {
    fn add(&mut self, start: usize, len: usize, kind: ZoneKind, label: impl Into<String>) {
        let end = start.saturating_add(len).min(self.len);
        if start < end {
            self.zones.push(Zone {
                start,
                end,
                kind,
                label: label.into(),
            });
        }
    }
}

/// The zones of a file, sorted by start. Where zones overlap, the later and
/// smaller one is the more specific (see [`zone_at`]).
pub fn zones(data: &[u8]) -> Vec<Zone> {
    let mut out = Out {
        len: data.len(),
        zones: Vec::new(),
    };
    if data.starts_with(b"MZ") {
        pe(data, &mut out);
    } else if data.starts_with(b"\x7fELF") {
        elf(data, &mut out);
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(data, &mut out);
    } else if data.starts_with(b"PK\x03\x04") {
        zip(data, &mut out);
    }
    out.zones
        .sort_by_key(|z| (z.start, std::cmp::Reverse(z.end)));
    out.zones
}

/// The most specific zone at an offset.
pub fn zone_at(zones: &[Zone], off: usize) -> Option<&Zone> {
    // Zones are few and short-lived lookups happen per visible byte: the
    // binary search finds the candidates that start before `off`.
    let i = zones.partition_point(|z| z.start <= off);
    zones[..i]
        .iter()
        .rev()
        .take(64)
        .filter(|z| off < z.end)
        .min_by_key(|z| z.end - z.start)
}

fn pe(d: &[u8], o: &mut Out) {
    let r = R(d);
    o.add(0, 64, ZoneKind::Header, "DOS header");
    let Some(pe) = r.u32le(0x3c).map(|v| v as usize) else {
        return;
    };
    if d.get(pe..pe + 4) != Some(b"PE\0\0") {
        return;
    }
    o.add(64, pe.saturating_sub(64), ZoneKind::Other, "DOS stub");
    o.add(pe, 24, ZoneKind::Header, "PE header");
    let (Some(sections), Some(opt_size)) = (r.u16le(pe + 6), r.u16le(pe + 20)) else {
        return;
    };
    let opt = pe + 24;
    let kind = match r.u16le(opt) {
        Some(0x20b) => "Optional header (PE32+)",
        _ => "Optional header (PE32)",
    };
    o.add(opt, opt_size as usize, ZoneKind::Header, kind);
    let table = opt + opt_size as usize;
    o.add(
        table,
        sections as usize * 40,
        ZoneKind::Table,
        "Section table",
    );
    let mut end_of_data = 0usize;
    for i in 0..sections.min(96) as usize {
        let s = table + i * 40;
        let name = r.cstr(s, 8);
        let (Some(size), Some(ptr), Some(ch)) = (r.u32le(s + 16), r.u32le(s + 20), r.u32le(s + 36))
        else {
            break;
        };
        let (size, ptr) = (size as usize, ptr as usize);
        let kind = if ch & 0x20 != 0 || ch & 0x2000_0000 != 0 {
            ZoneKind::Code
        } else if name == ".rsrc" {
            ZoneKind::Resource
        } else if name == ".rdata" {
            ZoneKind::Strings
        } else {
            ZoneKind::Data
        };
        if ptr > 0 {
            o.add(ptr, size, kind, format!("Section {name}"));
            end_of_data = end_of_data.max(ptr + size);
        }
    }
    if end_of_data > 0 && end_of_data < d.len() {
        o.add(
            end_of_data,
            d.len() - end_of_data,
            ZoneKind::Other,
            "Overlay",
        );
    }
}

fn elf(d: &[u8], o: &mut Out) {
    let r = R(d);
    let wide = d.get(4) == Some(&2);
    let le = d.get(5) != Some(&2);
    let get = |at32: usize, at64: usize| -> Option<usize> {
        if wide {
            r.u64(at64, le).map(|v| v as usize)
        } else {
            r.u32(at32, le).map(|v| v as usize)
        }
    };
    let half =
        |at32: usize, at64: usize| r.u16(if wide { at64 } else { at32 }, le).map(usize::from);
    let eh = half(40, 52).unwrap_or(if wide { 64 } else { 52 });
    o.add(0, eh, ZoneKind::Header, "ELF header");
    if let (Some(off), Some(sz), Some(n)) = (get(28, 32), half(42, 54), half(44, 56)) {
        o.add(off, sz * n, ZoneKind::Table, "Program headers");
    }
    let (Some(shoff), Some(shsz), Some(shnum), Some(shstr)) =
        (get(32, 40), half(46, 58), half(48, 60), half(50, 62))
    else {
        return;
    };
    o.add(shoff, shsz * shnum, ZoneKind::Table, "Section headers");
    let sh = |i: usize| shoff + i * shsz;
    let field = |base: usize, at32: usize, at64: usize| get(base + at32, base + at64);
    // The section name table.
    let names = field(sh(shstr), 16, 24).unwrap_or(0);
    for i in 1..shnum.min(4096) {
        let b = sh(i);
        let (Some(name), Some(ty)) = (r.u32(b, le), r.u32(b + 4, le)) else {
            break;
        };
        let flags = if wide {
            r.u64(b + 8, le).unwrap_or(0)
        } else {
            r.u32(b + 8, le).unwrap_or(0) as u64
        };
        let (Some(off), Some(size)) = (field(b, 16, 24), field(b, 20, 32)) else {
            break;
        };
        if ty == 8 {
            continue; // NOBITS (.bss): nothing in the file
        }
        let name = r.cstr(names + name as usize, 64);
        let kind = if flags & 4 != 0 {
            ZoneKind::Code
        } else if ty == 3 || name.starts_with(".rodata") {
            ZoneKind::Strings
        } else if matches!(ty, 2 | 11 | 4 | 9) {
            ZoneKind::Table
        } else if name.starts_with(".debug") || name.starts_with(".note") || name == ".comment" {
            ZoneKind::Meta
        } else {
            ZoneKind::Data
        };
        o.add(off, size, kind, format!("Section {name}"));
    }
}

fn png(d: &[u8], o: &mut Out) {
    let r = R(d);
    o.add(0, 8, ZoneKind::Header, "PNG signature");
    let mut at = 8;
    while at + 12 <= d.len() {
        let Some(len) = r.u32be(at).map(|v| v as usize) else {
            break;
        };
        let ty = String::from_utf8_lossy(&d[at + 4..at + 8]).into_owned();
        let kind = match ty.as_str() {
            "IHDR" | "PLTE" => ZoneKind::Header,
            "IDAT" => ZoneKind::Data,
            "IEND" => ZoneKind::Other,
            _ => ZoneKind::Meta,
        };
        o.add(at, len.saturating_add(12), kind, format!("Chunk {ty}"));
        if ty == "IEND" {
            break;
        }
        at = at.saturating_add(len).saturating_add(12);
    }
}

fn zip(d: &[u8], o: &mut Out) {
    let r = R(d);
    let mut at = 0;
    while d.get(at..at + 4) == Some(b"PK\x03\x04") {
        let (Some(flags), Some(csize), Some(nlen), Some(xlen)) = (
            r.u16le(at + 6),
            r.u32le(at + 18),
            r.u16le(at + 26),
            r.u16le(at + 28),
        ) else {
            break;
        };
        let name = r.cstr(at + 30, nlen as usize);
        let head = 30 + nlen as usize + xlen as usize;
        o.add(at, head, ZoneKind::Header, format!("Local header {name}"));
        if flags & 8 != 0 && csize == 0 {
            break; // sizes come after the data: stop rather than guess
        }
        o.add(at + head, csize as usize, ZoneKind::Data, name);
        at += head + csize as usize;
    }
    // End of central directory: the last "PK\5\6" within 64 KiB of the end.
    let tail = d.len().saturating_sub(65_557);
    if let Some(e) = (tail..d.len().saturating_sub(21))
        .rev()
        .find(|&i| d.get(i..i + 4) == Some(b"PK\x05\x06"))
    {
        if let (Some(size), Some(off)) = (r.u32le(e + 12), r.u32le(e + 16)) {
            o.add(
                off as usize,
                size as usize,
                ZoneKind::Table,
                "Central directory",
            );
        }
        o.add(e, d.len() - e, ZoneKind::Meta, "End of central directory");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(b: &mut [u8], at: usize, v: &[u8]) {
        b[at..at + v.len()].copy_from_slice(v);
    }

    #[test]
    fn pe_zones() {
        let mut b = vec![0u8; 0x600];
        put(&mut b, 0, b"MZ");
        put(&mut b, 0x3c, &0x80u32.to_le_bytes());
        put(&mut b, 0x80, b"PE\0\0");
        put(&mut b, 0x86, &2u16.to_le_bytes()); // sections
        put(&mut b, 0x94, &0xf0u16.to_le_bytes()); // optional header size
        put(&mut b, 0x98, &0x20bu16.to_le_bytes());
        let t = 0x98 + 0xf0;
        put(&mut b, t, b".text\0\0\0");
        put(&mut b, t + 16, &0x200u32.to_le_bytes());
        put(&mut b, t + 20, &0x200u32.to_le_bytes());
        put(&mut b, t + 36, &0x6000_0020u32.to_le_bytes());
        put(&mut b, t + 40, b".rsrc\0\0\0");
        put(&mut b, t + 56, &0x100u32.to_le_bytes());
        put(&mut b, t + 60, &0x400u32.to_le_bytes());
        let z = zones(&b);
        let at = |o| zone_at(&z, o).map(|z| (z.kind, z.label.clone()));
        assert_eq!(at(0x10), Some((ZoneKind::Header, "DOS header".into())));
        assert_eq!(at(0x50), Some((ZoneKind::Other, "DOS stub".into())));
        assert_eq!(at(0x99).unwrap().1, "Optional header (PE32+)");
        assert_eq!(at(t + 50).unwrap().0, ZoneKind::Table);
        assert_eq!(at(0x250), Some((ZoneKind::Code, "Section .text".into())));
        assert_eq!(
            at(0x450),
            Some((ZoneKind::Resource, "Section .rsrc".into()))
        );
        assert_eq!(at(0x550), Some((ZoneKind::Other, "Overlay".into())));
    }

    #[test]
    fn elf_zones() {
        // 64-bit little endian: header, 3 section headers (null, .text, .shstrtab).
        let mut b = vec![0u8; 0x300];
        put(&mut b, 0, b"\x7fELF\x02\x01");
        put(&mut b, 52, &64u16.to_le_bytes());
        put(&mut b, 40, &0x200u64.to_le_bytes()); // shoff
        put(&mut b, 58, &64u16.to_le_bytes());
        put(&mut b, 60, &3u16.to_le_bytes());
        put(&mut b, 62, &2u16.to_le_bytes());
        put(&mut b, 0x100, b"\0.text\0.shstrtab\0");
        let sh = |i: usize| 0x200 + i * 64;
        put(&mut b, sh(1), &1u32.to_le_bytes());
        put(&mut b, sh(1) + 4, &1u32.to_le_bytes());
        put(&mut b, sh(1) + 8, &6u64.to_le_bytes()); // ALLOC | EXECINSTR
        put(&mut b, sh(1) + 24, &0x40u64.to_le_bytes());
        put(&mut b, sh(1) + 32, &0x80u64.to_le_bytes());
        put(&mut b, sh(2), &7u32.to_le_bytes());
        put(&mut b, sh(2) + 4, &3u32.to_le_bytes());
        put(&mut b, sh(2) + 24, &0x100u64.to_le_bytes());
        put(&mut b, sh(2) + 32, &0x20u64.to_le_bytes());
        let z = zones(&b);
        let at = |o| zone_at(&z, o).map(|z| (z.kind, z.label.clone()));
        assert_eq!(at(0x10).unwrap().1, "ELF header");
        assert_eq!(at(0x50), Some((ZoneKind::Code, "Section .text".into())));
        assert_eq!(
            at(0x105),
            Some((ZoneKind::Strings, "Section .shstrtab".into()))
        );
        assert_eq!(at(0x210).unwrap().1, "Section headers");
    }

    #[test]
    fn png_and_zip_zones() {
        let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
        for (ty, len) in [(&b"IHDR"[..], 13usize), (b"IDAT", 5), (b"IEND", 0)] {
            p.extend_from_slice(&(len as u32).to_be_bytes());
            p.extend_from_slice(ty);
            p.extend(std::iter::repeat_n(0u8, len + 4));
        }
        let z = zones(&p);
        assert_eq!(zone_at(&z, 8 + 25 + 9).unwrap().label, "Chunk IDAT");

        let mut zbytes = b"PK\x03\x04".to_vec();
        zbytes.extend_from_slice(&[0u8; 14]);
        zbytes.extend_from_slice(&3u32.to_le_bytes()); // compressed size
        zbytes.extend_from_slice(&3u32.to_le_bytes());
        zbytes.extend_from_slice(&5u16.to_le_bytes()); // name length
        zbytes.extend_from_slice(&0u16.to_le_bytes());
        zbytes.extend_from_slice(b"a.txtabc");
        let cd = zbytes.len();
        zbytes.extend_from_slice(b"PK\x01\x02");
        zbytes.extend_from_slice(&[0u8; 42]);
        let e = zbytes.len();
        zbytes.extend_from_slice(b"PK\x05\x06");
        zbytes.extend_from_slice(&[0u8; 8]);
        zbytes.extend_from_slice(&46u32.to_le_bytes());
        zbytes.extend_from_slice(&(cd as u32).to_le_bytes());
        zbytes.extend_from_slice(&[0u8; 2]);
        let z = zones(&zbytes);
        assert_eq!(zone_at(&z, 2).unwrap().label, "Local header a.txt");
        assert_eq!(zone_at(&z, 36).unwrap().label, "a.txt");
        assert_eq!(zone_at(&z, cd + 1).unwrap().label, "Central directory");
        assert_eq!(zone_at(&z, e + 1).unwrap().kind, ZoneKind::Meta);
    }
}
