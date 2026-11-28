// SPDX-License-Identifier: AGPL-3.0-or-later
//! Binary detection and the hex view.

pub mod doc;
pub mod info;
pub use doc::{HexDoc, parse_hex, to_hex};
pub mod zones;
pub use zones::{Zone, ZoneKind, zone_at, zones};

/// How much of a file the detector reads.
pub const SNIFF_LEN: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Ico,
    Bmp,
    Webp,
    Pdf,
    Zip,
    Gzip,
    SevenZip,
    Exe,
    Elf,
    Sqlite,
    Kdbx,
    /// Binary data without a known signature.
    Unknown,
}

impl Kind {
    pub fn is_image(self) -> bool {
        matches!(
            self,
            Kind::Png | Kind::Jpeg | Kind::Gif | Kind::Ico | Kind::Bmp | Kind::Webp
        )
    }

    pub fn describe(self) -> &'static str {
        match self {
            Kind::Png => "PNG image",
            Kind::Jpeg => "JPEG image",
            Kind::Gif => "GIF image",
            Kind::Ico => "ICO icon",
            Kind::Bmp => "BMP image",
            Kind::Webp => "WebP image",
            Kind::Pdf => "PDF document",
            Kind::Zip => "ZIP archive",
            Kind::Gzip => "gzip archive",
            Kind::SevenZip => "7z archive",
            Kind::Exe => "Windows executable",
            Kind::Elf => "ELF executable",
            Kind::Sqlite => "SQLite database",
            Kind::Kdbx => "KeePass database",
            Kind::Unknown => "binary data",
        }
    }
}

/// `None` if the data looks like text, otherwise what kind of binary it is.
pub fn detect(data: &[u8]) -> Option<Kind> {
    let head = &data[..data.len().min(SNIFF_LEN)];
    let starts = |sig: &[u8]| head.starts_with(sig);

    // Signatures that never start a text file.
    if starts(b"\x89PNG\r\n\x1a\n") {
        return Some(Kind::Png);
    }
    if starts(&[0xff, 0xd8, 0xff]) {
        return Some(Kind::Jpeg);
    }
    if starts(b"GIF87a") || starts(b"GIF89a") {
        return Some(Kind::Gif);
    }
    if head.len() >= 6 && starts(&[0, 0, 1, 0]) && (head[4] != 0 || head[5] != 0) {
        return Some(Kind::Ico);
    }
    if head.len() >= 12 && starts(b"RIFF") && &head[8..12] == b"WEBP" {
        return Some(Kind::Webp);
    }
    if starts(b"%PDF-") {
        return Some(Kind::Pdf);
    }
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") {
        return Some(Kind::Zip);
    }
    if starts(&[0x1f, 0x8b]) {
        return Some(Kind::Gzip);
    }
    if starts(b"7z\xbc\xaf\x27\x1c") {
        return Some(Kind::SevenZip);
    }
    if starts(b"\x7fELF") {
        return Some(Kind::Elf);
    }
    if starts(b"SQLite format 3\0") {
        return Some(Kind::Sqlite);
    }
    if starts(&[0x03, 0xd9, 0xa2, 0x9a]) {
        return Some(Kind::Kdbx);
    }

    // Text encodings with a byte order mark.
    if starts(&[0xff, 0xfe]) || starts(&[0xfe, 0xff]) || starts(&[0xef, 0xbb, 0xbf]) {
        return None;
    }
    if !looks_binary(head) {
        return None;
    }
    // Weak signatures: only trusted when the content is binary anyway.
    if starts(b"MZ") {
        return Some(Kind::Exe);
    }
    if starts(b"BM") {
        return Some(Kind::Bmp);
    }
    Some(Kind::Unknown)
}

fn looks_binary(head: &[u8]) -> bool {
    if head.is_empty() {
        return false;
    }
    if head.contains(&0) {
        return true;
    }
    let control = head
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b))
        .count();
    if control * 100 / head.len() > 10 {
        return true;
    }
    // Invalid UTF-8 alone is not binary: it may be a legacy code page.
    false
}

/// Classic hex view: offset, 16 bytes, decoded text. Lines end with `\n`.
/// At most `limit` bytes are shown; a last line says how many were left out.
pub fn dump(data: &[u8], limit: usize) -> String {
    let shown = &data[..data.len().min(limit)];
    let mut out = String::with_capacity(shown.len() * 4 + 128);
    out.push_str("Offset(h) ");
    for i in 0..16 {
        out.push_str(&format!("{i:02X} "));
    }
    out.push_str(" Decoded text\n");
    for (row, chunk) in shown.chunks(16).enumerate() {
        out.push_str(&format!("{:08X}  ", row * 16));
        for i in 0..16 {
            match chunk.get(i) {
                Some(b) => out.push_str(&format!("{b:02X} ")),
                None => out.push_str("   "),
            }
        }
        out.push(' ');
        for &b in chunk {
            out.push(if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                '.'
            });
        }
        out.push('\n');
    }
    if data.len() > shown.len() {
        out.push_str(&format!(
            "… {} more bytes not shown\n",
            data.len() - shown.len()
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures() {
        assert_eq!(detect(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), Some(Kind::Png));
        assert_eq!(detect(&[0, 0, 1, 0, 1, 0, 16, 16]), Some(Kind::Ico));
        assert_eq!(detect(b"PK\x03\x04rest"), Some(Kind::Zip));
        assert!(detect(b"\x89PNG\r\n\x1a\n").unwrap().is_image());
    }

    #[test]
    fn text_is_text() {
        assert_eq!(detect(b"const x = 1;\r\n"), None);
        assert_eq!(detect("привет, мир\n".as_bytes()), None);
        assert_eq!(detect(b"MZ is a nice name for a text file\n"), None);
        assert_eq!(detect(b"BMW\n"), None);
        assert_eq!(detect(&[0xff, 0xfe, b'a', 0]), None);
        assert_eq!(detect(b""), None);
    }

    #[test]
    fn binary_without_signature() {
        assert_eq!(detect(&[1, 2, 3, 0, 5]), Some(Kind::Unknown));
        assert_eq!(detect(b"MZ\x90\x00\x03\x00"), Some(Kind::Exe));
    }

    #[test]
    fn dump_layout() {
        let d = dump(b"ABC", 1024);
        let line = d.lines().nth(1).unwrap();
        assert!(line.starts_with("00000000  41 42 43 "));
        assert!(line.ends_with(" ABC"));
        assert!(dump(&[0; 40], 16).contains("24 more bytes"));
    }
}
