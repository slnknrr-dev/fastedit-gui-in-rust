// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a binary file holds, from its headers: image sizes, executable
//! machine and subsystem; and structural problems (a PNG chunk with a
//! wrong checksum, a ZIP without its directory, a cut-off file).

use crate::Kind;

fn u16le(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
}
fn u32le(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}
fn u32be(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?))
}
fn u16be(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_be_bytes(d.get(i..i + 2)?.try_into().ok()?))
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// Width and height of an image, or every size in an icon.
pub fn image_sizes(kind: Kind, d: &[u8]) -> Vec<(u32, u32)> {
    let one = |w: Option<u32>, h: Option<u32>| match (w, h) {
        (Some(w), Some(h)) => vec![(w, h)],
        _ => Vec::new(),
    };
    match kind {
        Kind::Png => one(u32be(d, 16), u32be(d, 20)),
        Kind::Gif => one(u16le(d, 6).map(u32::from), u16le(d, 8).map(u32::from)),
        Kind::Bmp => one(
            u32le(d, 18),
            u32le(d, 22).map(|h| (h as i32).unsigned_abs()),
        ),
        Kind::Ico => {
            let n = u16le(d, 4).unwrap_or(0) as usize;
            (0..n.min(256))
                .filter_map(|i| {
                    let e = d.get(6 + i * 16..6 + i * 16 + 2)?;
                    let side = |b: u8| if b == 0 { 256 } else { b as u32 };
                    Some((side(e[0]), side(e[1])))
                })
                .collect()
        }
        Kind::Jpeg => {
            let mut i = 2;
            while i + 9 < d.len() {
                if d[i] != 0xff {
                    i += 1;
                    continue;
                }
                let m = d[i + 1];
                let len = u16be(d, i + 2).unwrap_or(0) as usize;
                if (0xc0..=0xcf).contains(&m) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                    return one(
                        u16be(d, i + 7).map(u32::from),
                        u16be(d, i + 5).map(u32::from),
                    );
                }
                if m == 0xd8 || (0xd0..=0xd7).contains(&m) || m == 0x01 {
                    i += 2;
                } else {
                    i += 2 + len;
                }
            }
            Vec::new()
        }
        Kind::Webp => match d.get(12..16) {
            Some(b"VP8X") => one(
                d.get(24..27)
                    .map(|b| 1 + (b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16)),
                d.get(27..30)
                    .map(|b| 1 + (b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16)),
            ),
            Some(b"VP8L") => match u32le(d, 21) {
                Some(b) => vec![(1 + (b & 0x3fff), 1 + ((b >> 14) & 0x3fff))],
                None => Vec::new(),
            },
            Some(b"VP8 ") => one(
                u16le(d, 26).map(|w| (w & 0x3fff) as u32),
                u16le(d, 28).map(|h| (h & 0x3fff) as u32),
            ),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// A short description of the contents ("32×32, 16×16") and problems.
pub fn inspect(kind: Kind, d: &[u8]) -> (String, Vec<String>) {
    let mut problems = Vec::new();
    let mut details = Vec::new();
    if kind.is_image() {
        let sizes = image_sizes(kind, d);
        if sizes.is_empty() {
            problems.push("the image header cannot be read".to_string());
        }
        details.extend(sizes.iter().map(|(w, h)| format!("{w}×{h}")));
    }
    match kind {
        Kind::Png => {
            // Every chunk: length, type, data, CRC of type and data.
            let mut i = 8;
            let mut ended = false;
            while i + 12 <= d.len() {
                let len = u32be(d, i).unwrap() as usize;
                let Some(chunk) = d.get(i + 4..i + 8 + len) else {
                    problems.push(format!("chunk at byte {i} runs past the end of the file"));
                    break;
                };
                let name = String::from_utf8_lossy(&chunk[..4]).into_owned();
                if u32be(d, i + 8 + len) != Some(crc32(chunk)) {
                    problems.push(format!("chunk {name} at byte {i} has a wrong checksum"));
                }
                i += 12 + len;
                if name == "IEND" {
                    ended = true;
                    break;
                }
            }
            if !ended {
                problems.push("the image is cut off (no IEND chunk)".into());
            } else if i < d.len() {
                details.push(format!("{} bytes after the end", d.len() - i));
            }
        }
        Kind::Jpeg if !d.ends_with(&[0xff, 0xd9]) => {
            problems.push("the image is cut off (no end marker)".into());
        }
        Kind::Zip => {
            let tail = &d[d.len().saturating_sub(65_557)..];
            match tail.windows(4).rposition(|w| w == b"PK\x05\x06") {
                Some(k) => {
                    let n = u16le(tail, k + 10).unwrap_or(0);
                    details.push(format!("{n} entr{}", if n == 1 { "y" } else { "ies" }));
                }
                None => problems.push("no central directory: the archive is cut off".into()),
            }
        }
        Kind::Exe => {
            let pe = u32le(d, 0x3c).map(|o| o as usize);
            match pe.filter(|&o| d.get(o..o + 4) == Some(b"PE\0\0")) {
                Some(o) => {
                    let machine = match u16le(d, o + 4) {
                        Some(0x14c) => "x86",
                        Some(0x8664) => "x64",
                        Some(0xaa64) => "ARM64",
                        Some(0x1c4) => "ARM",
                        _ => "unknown machine",
                    };
                    details.push(machine.into());
                    let chars = u16le(d, o + 22).unwrap_or(0);
                    if chars & 0x2000 != 0 {
                        details.push("DLL".into());
                    }
                    // The optional header: subsystem at 68 for PE32 and PE32+.
                    let sub = u16le(d, o + 24 + 68);
                    details.push(
                        match sub {
                            Some(2) => "GUI",
                            Some(3) => "console",
                            Some(1) => "native",
                            Some(10..=13) => "EFI",
                            _ => "",
                        }
                        .into(),
                    );
                }
                None => details.push("DOS program (no PE header)".into()),
            }
        }
        Kind::Elf => {
            details.push(
                match d.get(4) {
                    Some(1) => "32-bit",
                    Some(2) => "64-bit",
                    _ => "",
                }
                .into(),
            );
            details.push(
                match u16le(d, 18) {
                    Some(0x3e) => "x86-64",
                    Some(0x03) => "x86",
                    Some(0xb7) => "AArch64",
                    Some(0x28) => "ARM",
                    Some(0xf3) => "RISC-V",
                    _ => "",
                }
                .into(),
            );
        }
        Kind::Pdf => {
            let tail = String::from_utf8_lossy(&d[d.len().saturating_sub(1024)..]).into_owned();
            if !tail.contains("%%EOF") {
                problems.push("no %%EOF: the document may be cut off".into());
            }
            if let Some(v) = d.get(5..8) {
                details.push(format!("version {}", String::from_utf8_lossy(v)));
            }
        }
        _ => {}
    }
    details.retain(|s| !s.is_empty());
    (details.join(", "), problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
        let chunk = |d: &mut Vec<u8>, name: &[u8], data: &[u8]| {
            d.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let mut c = name.to_vec();
            c.extend_from_slice(data);
            d.extend_from_slice(&c);
            d.extend_from_slice(&crc32(&c).to_be_bytes());
        };
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(&mut d, b"IHDR", &ihdr);
        chunk(&mut d, b"IEND", &[]);
        d
    }

    #[test]
    fn png_size_and_damage() {
        let d = png(32, 16);
        assert_eq!(inspect(Kind::Png, &d), ("32×16".to_string(), vec![]));
        let mut bad = d.clone();
        bad[20] ^= 1;
        let (_, p) = inspect(Kind::Png, &bad);
        assert!(p[0].contains("IHDR"), "{p:?}");
        let (_, p) = inspect(Kind::Png, &d[..d.len() - 12]);
        assert!(p[0].contains("cut off"), "{p:?}");
    }

    #[test]
    fn this_test_binary() {
        let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let (details, problems) = inspect(Kind::Exe, &me);
        assert!(
            details.contains("x64") || details.contains("ARM64"),
            "{details}"
        );
        assert!(details.contains("console"), "{details}");
        assert!(problems.is_empty());
    }
}
