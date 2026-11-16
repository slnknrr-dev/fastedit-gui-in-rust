// SPDX-License-Identifier: AGPL-3.0-or-later
//! Windows paths without the Win32 name rules.
//!
//! A verbatim path (`\\?\C:\dir\file`, `\\?\UNC\server\share\file`) goes to
//! the file system as it is: files named like devices (`nul`, `con`,
//! `com1`), names that end in a dot or a space, and paths longer than
//! MAX_PATH all work, without the LongPathsEnabled registry switch.
//! fast opens and saves files through [`verbatim`] and shows paths through
//! [`display`].

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

const VERBATIM: &str = r"\\?\";
const VERBATIM_UNC: &str = r"\\?\UNC\";
const DEVICE: &str = r"\\.\";

fn text(p: &Path) -> String {
    p.as_os_str().to_string_lossy().into_owned()
}

/// Already verbatim or a device path: left alone.
pub fn is_verbatim(p: &Path) -> bool {
    let s = text(p);
    s.starts_with(VERBATIM) || s.starts_with(DEVICE)
}

/// Absolute, with `.` and `..` resolved by the text alone. Unlike
/// `GetFullPathName` (and `std::path::absolute`), `C:\dir\nul` stays a file
/// in `C:\dir`, not the device `\\.\nul`.
pub fn absolute(p: &Path) -> PathBuf {
    if is_verbatim(p) {
        return p.to_path_buf();
    }
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                // Never above the root.
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The path to hand to the file system.
pub fn verbatim(p: &Path) -> PathBuf {
    if !cfg!(windows) || is_verbatim(p) {
        return p.to_path_buf();
    }
    let abs = text(&absolute(p)).replace('/', "\\");
    if let Some(unc) = abs.strip_prefix(r"\\") {
        PathBuf::from(format!("{VERBATIM_UNC}{unc}"))
    } else {
        PathBuf::from(format!("{VERBATIM}{abs}"))
    }
}

/// The path as people write it: without `\\?\`.
pub fn display(p: &Path) -> PathBuf {
    let s = text(p);
    if let Some(rest) = s.strip_prefix(VERBATIM_UNC) {
        return PathBuf::from(OsString::from(format!(r"\\{rest}")));
    }
    if let Some(rest) = s.strip_prefix(VERBATIM) {
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn verbatim_forms() {
        assert_eq!(
            verbatim(Path::new(r"C:\data\nul\file.txt")),
            Path::new(r"\\?\C:\data\nul\file.txt")
        );
        assert_eq!(
            verbatim(Path::new(r"\\server\share\con")),
            Path::new(r"\\?\UNC\server\share\con")
        );
        assert_eq!(
            verbatim(Path::new(r"C:\a\.\b\..\c")),
            Path::new(r"\\?\C:\a\c")
        );
        assert_eq!(verbatim(Path::new(r"C:/a/b")), Path::new(r"\\?\C:\a\b"));
        assert_eq!(verbatim(Path::new(r"\\?\C:\x")), Path::new(r"\\?\C:\x"));
        assert_eq!(absolute(Path::new(r"C:\..\x")), Path::new(r"C:\x"));
        assert_eq!(
            display(Path::new(r"\\?\UNC\server\share\a")),
            Path::new(r"\\server\share\a")
        );
        assert_eq!(display(Path::new(r"\\?\C:\nul")), Path::new(r"C:\nul"));
    }

    #[test]
    fn reserved_names_and_long_paths() {
        let base = std::env::temp_dir().join(format!("fast-path-{}", std::process::id()));
        let dir = base
            .join("nul")
            .join("con.")
            .join("a".repeat(120))
            .join("b".repeat(120));
        std::fs::create_dir_all(verbatim(&dir)).unwrap();
        let file = dir.join("aux.txt");
        assert!(text(&file).len() > 260);
        std::fs::write(verbatim(&file), b"ok").unwrap();
        assert_eq!(std::fs::read(verbatim(&file)).unwrap(), b"ok");
        std::fs::remove_dir_all(verbatim(&base)).unwrap();
    }
}
