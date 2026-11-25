// SPDX-License-Identifier: AGPL-3.0-or-later
//! Text documents: encodings, line endings, languages.

use std::path::Path;

use buffer::{Buffer, Piece};

pub mod buffer;
pub mod codepage;
pub mod highlight;
pub mod markdown;
pub mod search;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Windows1251,
    Windows1252,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 with BOM",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Windows1251 => "Windows-1251",
            Encoding::Windows1252 => "Windows-1252",
        }
    }

    /// Every encoding fast can save, in menu order.
    pub const ALL: [Encoding; 5] = [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Windows1251,
        Encoding::Windows1252,
    ];

    fn code_page(self) -> Option<codepage::CodePage> {
        match self {
            Encoding::Windows1251 => Some(codepage::CodePage::Cp1251),
            Encoding::Windows1252 => Some(codepage::CodePage::Cp1252),
            _ => None,
        }
    }

    /// The legacy encoding for a Windows ANSI code page number, if fast knows it.
    pub fn from_code_page(cp: u32) -> Option<Encoding> {
        match cp {
            1251 => Some(Encoding::Windows1251),
            1252 => Some(Encoding::Windows1252),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    CrLf,
    Lf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            LineEnding::CrLf => "Windows (CRLF)",
            LineEnding::Lf => "Unix (LF)",
        }
    }
}

/// A decoded document. `text` always uses CRLF, as Win32 edit controls expect.
#[derive(Debug, PartialEq)]
pub struct Decoded {
    pub text: String,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
}

pub fn decode(bytes: &[u8]) -> Decoded {
    decode_with(bytes, None)
}

/// Like `decode`, but text that is not valid UTF-8 is read in `legacy`
/// (the system code page, as Notepad does).
pub fn decode_with(bytes: &[u8], legacy: Option<Encoding>) -> Decoded {
    let (raw, encoding) = if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        (
            String::from_utf8_lossy(rest).into_owned(),
            Encoding::Utf8Bom,
        )
    } else if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        (String::from_utf16_lossy(&units), Encoding::Utf16Le)
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        (s.to_string(), Encoding::Utf8)
    } else if let Some((enc, cp)) = legacy.and_then(|e| e.code_page().map(|cp| (e, cp))) {
        (codepage::decode(cp, bytes), enc)
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), Encoding::Utf8)
    };
    let crlf = raw.matches("\r\n").count();
    let lf = raw.matches('\n').count() - crlf;
    let line_ending = if lf > crlf {
        LineEnding::Lf
    } else {
        LineEnding::CrLf
    };
    Decoded {
        text: to_crlf(&raw),
        encoding,
        line_ending,
    }
}

pub fn encode(text_crlf: &str, encoding: Encoding, line_ending: LineEnding) -> Vec<u8> {
    let text = match line_ending {
        LineEnding::CrLf => text_crlf.to_string(),
        LineEnding::Lf => text_crlf.replace("\r\n", "\n"),
    };
    match encoding {
        Encoding::Utf8 => text.into_bytes(),
        Encoding::Utf8Bom => [&[0xef, 0xbb, 0xbf][..], text.as_bytes()].concat(),
        Encoding::Utf16Le => {
            let mut out = vec![0xff, 0xfe];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
        Encoding::Windows1251 | Encoding::Windows1252 => {
            codepage::encode(encoding.code_page().unwrap(), &text).0
        }
    }
}

/// How many characters of `text` the encoding cannot store (saved as '?').
pub fn unencodable(text: &str, encoding: Encoding) -> usize {
    encoding
        .code_page()
        .map_or(0, |cp| codepage::encode(cp, text).1)
}

/// [`decode_with`] straight into the editor's buffer: UTF-16 with CRLF line
/// breaks. A UTF-8 file is cut into pieces after line breaks (a UTF-8
/// sequence never holds the byte `\n`), and each piece is checked and
/// decoded on its own, on several threads for a large file, into its own
/// block: no `String` and no whole-file UTF-16 copy on the way.
pub fn decode_buffer(bytes: &[u8], legacy: Option<Encoding>) -> (Buffer, Encoding, LineEnding) {
    let utf8 = match bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        Some(rest) => Some((rest, Encoding::Utf8Bom)),
        None if !bytes.starts_with(&[0xff, 0xfe]) => Some((bytes, Encoding::Utf8)),
        None => None,
    };
    if let Some((b, encoding)) = utf8
        && let Some((pieces, crlf, lf)) = utf8_pieces(b)
    {
        let line_ending = if lf > crlf {
            LineEnding::Lf
        } else {
            LineEnding::CrLf
        };
        return (Buffer::from_pieces(pieces), encoding, line_ending);
    }
    let d = decode_with(bytes, legacy);
    let mut buf = Buffer::new();
    buf.set_text(&d.text.encode_utf16().collect::<Vec<_>>());
    (buf, d.encoding, d.line_ending)
}

/// Piece size in bytes, about one block of the buffer.
const PIECE: usize = 32 * 1024;

/// Valid UTF-8 as pieces of UTF-16 with CRLF, and the CRLF and lone LF
/// counts; None if any piece is not valid UTF-8.
fn utf8_pieces(b: &[u8]) -> Option<(Vec<Piece>, usize, usize)> {
    // Cut after the first LF at or past every PIECE bytes.
    let mut cuts = vec![0];
    let mut from = 0;
    while from + PIECE < b.len() {
        match b[from + PIECE..].iter().position(|&c| c == b'\n') {
            Some(i) => {
                from += PIECE + i + 1;
                cuts.push(from);
            }
            None => break,
        }
    }
    if *cuts.last().unwrap_or(&0) < b.len() {
        cuts.push(b.len());
    }
    let spans: Vec<(usize, usize)> = cuts.windows(2).map(|w| (w[0], w[1])).collect();
    let decode_all = |spans: &[(usize, usize)]| -> Option<(Vec<Piece>, usize, usize)> {
        let (mut crlf, mut lf) = (0, 0);
        let mut out = Vec::with_capacity(spans.len());
        for &(a, z) in spans {
            let (text, c, l) = utf8_piece(&b[a..z])?;
            crlf += c;
            lf += l;
            out.push(Piece::new(text));
        }
        Some((out, crlf, lf))
    };
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8);
    if threads < 2 || b.len() < 4 * 1024 * 1024 {
        return decode_all(&spans);
    }
    let per = spans.len().div_ceil(threads).max(1);
    let parts: Vec<Option<(Vec<Piece>, usize, usize)>> = std::thread::scope(|s| {
        let handles: Vec<_> = spans
            .chunks(per)
            .map(|group| s.spawn(move || decode_all(group)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().ok().flatten())
            .collect()
    });
    let (mut pieces, mut crlf, mut lf) = (Vec::with_capacity(spans.len()), 0, 0);
    for part in parts {
        let (p, c, l) = part?;
        pieces.extend(p);
        crlf += c;
        lf += l;
    }
    Some((pieces, crlf, lf))
}

/// One piece of UTF-8 to UTF-16 with CRLF; the CRLF and lone LF counts.
fn utf8_piece(b: &[u8]) -> Option<(Vec<u16>, usize, usize)> {
    std::str::from_utf8(b).ok()?;
    // The exact size, at most a CR too many: a unit per character (lead
    // byte), two for a 4-byte sequence, one more per LF.
    let units: usize = b
        .iter()
        .map(|&c| usize::from(c & 0xc0 != 0x80) + usize::from(c >= 0xf0) + usize::from(c == b'\n'))
        .sum();
    let mut out = Vec::with_capacity(units);
    let (mut crlf, mut lf, mut prev) = (0usize, 0usize, 0u8);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c < 0x80 {
            // ASCII, most of a text file: one unit, nothing to decode.
            if c == b'\n' {
                if prev == b'\r' {
                    crlf += 1;
                } else {
                    lf += 1;
                    out.push(u16::from(b'\r'));
                }
            }
            out.push(u16::from(c));
            prev = c;
            i += 1;
        } else {
            // from_utf8 has checked the sequence: decode it by hand.
            let tail = |k: usize| u32::from(b[i + k] & 0x3f);
            let (cp, n) = if c < 0xe0 {
                ((u32::from(c & 0x1f) << 6) | tail(1), 2)
            } else if c < 0xf0 {
                ((u32::from(c & 0x0f) << 12) | (tail(1) << 6) | tail(2), 3)
            } else {
                let v = (u32::from(c & 0x07) << 18) | (tail(1) << 12) | (tail(2) << 6) | tail(3);
                (v, 4)
            };
            if cp < 0x1_0000 {
                out.push(cp as u16);
            } else {
                let v = cp - 0x1_0000;
                out.push(0xd800 | (v >> 10) as u16);
                out.push(0xdc00 | (v & 0x3ff) as u16);
            }
            prev = 0;
            i += n;
        }
    }
    Some((out, crlf, lf))
}

pub fn to_crlf(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 32);
    let mut prev = '\0';
    for c in s.chars() {
        if c == '\n' && prev != '\r' {
            out.push('\r');
        }
        out.push(c);
        prev = c;
    }
    out
}

/// Languages the highlighter knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Plain,
    JavaScript,
    Css,
    Html,
    Json,
    Yaml,
    Toml,
    Ini,
    MimeTypes,
    Markdown,
}

impl Language {
    pub fn from_path(path: &Path) -> Language {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name == "mime.types" {
            return Language::MimeTypes;
        }
        match path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "jsx" | "tsx") => {
                Language::JavaScript
            }
            Some("css") => Language::Css,
            Some("html" | "htm") => Language::Html,
            Some("json") => Language::Json,
            Some("yaml" | "yml") => Language::Yaml,
            Some("toml") => Language::Toml,
            Some("ini" | "cfg" | "conf") => Language::Ini,
            Some("md" | "markdown") => Language::Markdown,
            _ => Language::Plain,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Language::Plain => "Plain text",
            Language::JavaScript => "JavaScript",
            Language::Css => "CSS",
            Language::Html => "HTML",
            Language::Json => "JSON",
            Language::Yaml => "YAML",
            Language::Toml => "TOML",
            Language::Ini => "INI",
            Language::MimeTypes => "mime.types",
            Language::Markdown => "Markdown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_buffer_matches_decode_with() {
        // Long enough to be cut into many blocks, some cuts right at the end.
        let mut big = Vec::new();
        for i in 0..40_000 {
            big.extend_from_slice(format!("line {i} строка\n").as_bytes());
        }
        let mut exact = vec![b'x'; buffer::TARGET - 2];
        exact.extend_from_slice(b"\r\n");
        // Over 4 MB: decoded on several threads.
        let huge = big.repeat(6);
        let samples: [&[u8]; 10] = [
            b"",
            b"a\nb\r\nc\n",
            b"a\r\nb\r\n",
            b"\xef\xbb\xbfhi\n\xd0\xbf\xd1\x80\xd0\xb8",
            b"\xff\xfeh\x00\n\x00",
            b"caf\xe9\n",
            b"\xf0\x9f\x98\x80\n\r\r\n",
            &big,
            &exact,
            &huge,
        ];
        for bytes in samples {
            let d = decode_with(bytes, Some(Encoding::Windows1252));
            let want = Buffer::from_text(&d.text);
            let (got, enc, le) = decode_buffer(bytes, Some(Encoding::Windows1252));
            assert_eq!((enc, le), (d.encoding, d.line_ending));
            assert_eq!(got.range(0, got.len()), want.range(0, want.len()));
            assert_eq!(got.line_count(), want.line_count());
            for l in 0..want.line_count() {
                assert_eq!(got.line_start(l), want.line_start(l));
                assert_eq!(got.line(l), want.line(l));
            }
        }
    }

    #[test]
    fn round_trip_keeps_encoding_and_line_endings() {
        for (bytes, enc, le) in [
            (b"a\nb\n".to_vec(), Encoding::Utf8, LineEnding::Lf),
            (b"a\r\nb".to_vec(), Encoding::Utf8, LineEnding::CrLf),
            (
                b"\xef\xbb\xbfx\r\n".to_vec(),
                Encoding::Utf8Bom,
                LineEnding::CrLf,
            ),
            (
                vec![0xff, 0xfe, b'h', 0, b'\n', 0],
                Encoding::Utf16Le,
                LineEnding::Lf,
            ),
        ] {
            let d = decode(&bytes);
            assert_eq!((d.encoding, d.line_ending), (enc, le));
            assert!(!d.text.replace("\r\n", "").contains('\n'));
            assert_eq!(encode(&d.text, d.encoding, d.line_ending), bytes);
        }
    }

    #[test]
    fn languages() {
        assert_eq!(
            Language::from_path(Path::new("src/a.cjs")),
            Language::JavaScript
        );
        assert_eq!(
            Language::from_path(Path::new("/etc/nginx/mime.types")),
            Language::MimeTypes
        );
        assert_eq!(Language::from_path(Path::new("x.YML")), Language::Yaml);
        assert_eq!(Language::from_path(Path::new("notes.txt")), Language::Plain);
    }
}
