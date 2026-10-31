// SPDX-License-Identifier: AGPL-3.0-or-later
//! Legacy Windows code pages: 1251 (Cyrillic) and 1252 (Western).
//! Bytes without a character map to U+0080..U+009F, so files round-trip.

const CP1251_HIGH: [u16; 64] = [
    0x0402, 0x0403, 0x201A, 0x0453, 0x201E, 0x2026, 0x2020, 0x2021, 0x20AC, 0x2030, 0x0409, 0x2039,
    0x040A, 0x040C, 0x040B, 0x040F, 0x0452, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x0098, 0x2122, 0x0459, 0x203A, 0x045A, 0x045C, 0x045B, 0x045F, 0x00A0, 0x040E, 0x045E, 0x0408,
    0x00A4, 0x0490, 0x00A6, 0x00A7, 0x0401, 0x00A9, 0x0404, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x0407,
    0x00B0, 0x00B1, 0x0406, 0x0456, 0x0491, 0x00B5, 0x00B6, 0x00B7, 0x0451, 0x2116, 0x0454, 0x00BB,
    0x0458, 0x0405, 0x0455, 0x0457,
];

const CP1252_80: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodePage {
    Cp1251,
    Cp1252,
}

fn to_unicode(cp: CodePage, b: u8) -> u16 {
    if b < 0x80 {
        return b as u16;
    }
    match cp {
        CodePage::Cp1251 if b >= 0xC0 => 0x0410 + (b - 0xC0) as u16,
        CodePage::Cp1251 => CP1251_HIGH[(b - 0x80) as usize],
        CodePage::Cp1252 if b < 0xA0 => CP1252_80[(b - 0x80) as usize],
        CodePage::Cp1252 => b as u16,
    }
}

pub fn decode(cp: CodePage, bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.iter().map(|&b| to_unicode(cp, b)).collect();
    String::from_utf16_lossy(&units)
}

/// Encode; characters the code page lacks become '?'. Returns the bytes and
/// how many characters were replaced.
pub fn encode(cp: CodePage, text: &str) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(text.len());
    let mut lost = 0;
    for c in text.chars() {
        let u = c as u32;
        if u < 0x80 {
            out.push(u as u8);
            continue;
        }
        let found = (0x80u8..=0xFF).find(|&b| to_unicode(cp, b) as u32 == u);
        match found {
            Some(b) => out.push(b),
            None => {
                out.push(b'?');
                lost += 1;
            }
        }
    }
    (out, lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyrillic_round_trip() {
        let bytes = [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2, 0x20, 0xA8, 0xB8, 0xB9];
        let s = decode(CodePage::Cp1251, &bytes);
        assert_eq!(s, "Привет Ёё№");
        assert_eq!(encode(CodePage::Cp1251, &s), (bytes.to_vec(), 0));
    }

    #[test]
    fn western_and_unmappable() {
        assert_eq!(decode(CodePage::Cp1252, &[0x80, 0xE9]), "€é");
        assert_eq!(encode(CodePage::Cp1252, "€é"), (vec![0x80, 0xE9], 0));
        assert_eq!(encode(CodePage::Cp1252, "Жx"), (vec![b'?', b'x'], 1));
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(
            encode(CodePage::Cp1252, &decode(CodePage::Cp1252, &all)).0,
            all
        );
        assert_eq!(
            encode(CodePage::Cp1251, &decode(CodePage::Cp1251, &all)).0,
            all
        );
    }
}
