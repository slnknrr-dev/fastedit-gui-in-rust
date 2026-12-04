// SPDX-License-Identifier: AGPL-3.0-or-later
//! Just enough of the PE format to judge an executable without running it:
//! its subsystem, its sections, where an Authenticode signature starts.

pub const SUBSYSTEM_GUI: u16 = 2;
#[cfg(test)]
pub const SUBSYSTEM_CONSOLE: u16 = 3;

pub struct Section<'a> {
    pub name: String,
    pub data: &'a [u8],
}

pub struct Image<'a> {
    pub subsystem: u16,
    pub sections: Vec<Section<'a>>,
    /// Where the Authenticode certificate table starts in the file, if any.
    #[allow(dead_code)] // for the release signature, next
    pub certificates: Option<usize>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

pub fn parse(b: &[u8]) -> Option<Image<'_>> {
    if b.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(b, 0x3c)? as usize;
    if b.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let count = u16_at(b, coff + 2)? as usize;
    let opt_size = u16_at(b, coff + 16)? as usize;
    let opt = coff + 20;
    let magic = u16_at(b, opt)?;
    let subsystem = u16_at(b, opt + 68)?;
    // Data directory 4: the certificate table (a file offset, not an RVA).
    let dirs = match magic {
        0x10b => opt + 96,
        0x20b => opt + 112,
        _ => return None,
    };
    let cert_at = u32_at(b, dirs + 4 * 8)? as usize;
    let cert_size = u32_at(b, dirs + 4 * 8 + 4)? as usize;
    let certificates = (cert_at > 0 && cert_size > 0 && cert_at <= b.len()).then_some(cert_at);
    let table = opt + opt_size;
    let mut sections = Vec::with_capacity(count.min(96));
    for i in 0..count.min(96) {
        let s = table + i * 40;
        let raw_name = b.get(s..s + 8)?;
        let n = raw_name.iter().position(|&c| c == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&raw_name[..n]).into_owned();
        let virtual_size = u32_at(b, s + 8)? as usize;
        let raw_size = u32_at(b, s + 16)? as usize;
        let raw_at = u32_at(b, s + 20)? as usize;
        let len = if virtual_size > 0 {
            virtual_size.min(raw_size)
        } else {
            raw_size
        };
        let data = b.get(raw_at..raw_at.saturating_add(len)).unwrap_or(&[]);
        sections.push(Section { name, data });
    }
    Some(Image {
        subsystem,
        sections,
        certificates,
    })
}

impl Image<'_> {
    pub fn section(&self, name: &str) -> Option<&[u8]> {
        self.sections
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_this_test_binary() {
        let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let img = parse(&me).unwrap();
        assert_eq!(img.subsystem, SUBSYSTEM_CONSOLE);
        assert!(img.section(".text").is_some_and(|d| !d.is_empty()));
    }

    #[test]
    fn rejects_what_is_not_an_executable() {
        assert!(parse(b"").is_none());
        assert!(parse(b"MZ").is_none());
        let mut fake = vec![0u8; 0x100];
        fake[..2].copy_from_slice(b"MZ");
        fake[0x3c] = 0x80;
        assert!(parse(&fake).is_none(), "no PE signature");
        fake[0x80..0x84].copy_from_slice(b"PE\0\0");
        assert!(parse(&fake).is_none(), "no optional header magic");
    }
}
