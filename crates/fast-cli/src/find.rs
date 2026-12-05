// SPDX-License-Identifier: AGPL-3.0-or-later
//! Find the window build that does the work, and check it before use.
//!
//! The order: this program's folder, `fastw.exe` then `fast.exe`; then each
//! folder of `PATH`, the same two names. Never the current folder, never a
//! relative `PATH` entry. A candidate is read, not run: it must not be this
//! program (by file id, so a hard link counts), must be a window program
//! (PE subsystem), must carry a fast manifest (the `.fastapi` section) with
//! this protocol's version. The file stays open, writes and deletes denied,
//! until the process has started from it.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use fast_ui_model::{API, Manifest, SECTION};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle,
};

use crate::pe;

pub const NAMES: [&str; 2] = ["fastw.exe", "fast.exe"];
/// Larger files are not fast.
const MAX_SIZE: u64 = 512 << 20;

pub struct Found {
    pub path: PathBuf,
    pub manifest: Manifest,
    /// Held open (shared for reading only) until the process starts.
    pub file: File,
    pub signature: fast_sign::Status,
}

/// Where to look, in order, without duplicates.
pub fn candidates(own_dir: Option<&Path>, path_var: Option<OsString>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = own_dir.map(Path::to_path_buf).into_iter().collect();
    if let Some(v) = path_var {
        dirs.extend(
            std::env::split_paths(&v).filter(|d| d.is_absolute() && !d.as_os_str().is_empty()),
        );
    }
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for d in dirs {
        for n in NAMES {
            let p = d.join(n);
            let key = p.to_string_lossy().to_lowercase();
            if !seen.contains(&key) {
                seen.push(key);
                out.push(p);
            }
        }
    }
    out
}

fn file_id(f: &File) -> Option<(u32, u32, u32)> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut i) }.ok()?;
    Some((i.dwVolumeSerialNumber, i.nFileIndexHigh, i.nFileIndexLow))
}

/// The id of this program's file.
pub fn own_id() -> Option<(u32, u32, u32)> {
    let me = std::env::current_exe().ok()?;
    let f = std::fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(me)
        .ok()?;
    file_id(&f)
}

/// Check one candidate; the error says why it is not used.
pub fn check(p: &Path, me: Option<(u32, u32, u32)>) -> Result<Found, String> {
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        // Others may read and run it, not change or remove it.
        .share_mode(FILE_SHARE_READ.0)
        .open(p)
        .map_err(|e| format!("cannot be opened: {e}"))?;
    if me.is_some() && file_id(&file) == me {
        return Err("this program itself".into());
    }
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    if size > MAX_SIZE {
        return Err("too large for fast".into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.read_to_end(&mut bytes)
        .map_err(|e| format!("cannot be read: {e}"))?;
    let img = pe::parse(&bytes).ok_or("not a Windows program")?;
    if img.subsystem != pe::SUBSYSTEM_GUI {
        return Err("a console program, not fast's window build".into());
    }
    let manifest = img
        .section(SECTION)
        .and_then(Manifest::find)
        .ok_or("not fast's window build (no fast manifest)")?;
    if manifest.api != API {
        return Err(format!(
            "speaks api {}, this program speaks api {API}: use the two from one release",
            manifest.api
        ));
    }
    // A signature that does not match means changed or damaged: never run
    // it. The secure build runs only official builds.
    let signature = fast_sign::verify_exe(&bytes, &fast_sign::release_keys());
    if matches!(signature, fast_sign::Status::Broken(_)) {
        return Err(format!("{}: reinstall it", signature.describe()));
    }
    if cfg!(feature = "secure") && signature != fast_sign::Status::Signed {
        return Err(format!(
            "{}: this secure fast.exe runs only official builds",
            signature.describe()
        ));
    }
    Ok(Found {
        path: p.to_path_buf(),
        manifest,
        file,
        signature,
    })
}

/// The first good candidate, and what was wrong with the others.
pub fn find(own_dir: Option<&Path>, path_var: Option<OsString>) -> (Option<Found>, Vec<String>) {
    let me = own_id();
    let mut why = Vec::new();
    for p in candidates(own_dir, path_var) {
        if !p.is_file() {
            continue;
        }
        match check(&p, me) {
            Ok(f) => return (Some(f), why),
            Err(e) => why.push(format!("{}: {e}", p.display())),
        }
    }
    (None, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_folder_first_then_absolute_path_entries() {
        let own = PathBuf::from(r"C:\Tools\fast");
        let path = std::env::join_paths([
            r"C:\Bin",
            ".",
            "",
            r"relative\dir",
            r"C:\TOOLS\FAST",
            r"D:\x",
        ])
        .unwrap();
        let c = candidates(Some(&own), Some(path));
        let s: Vec<String> = c.iter().map(|p| p.display().to_string()).collect();
        assert_eq!(
            s,
            [
                r"C:\Tools\fast\fastw.exe",
                r"C:\Tools\fast\fast.exe",
                r"C:\Bin\fastw.exe",
                r"C:\Bin\fast.exe",
                r"D:\x\fastw.exe",
                r"D:\x\fast.exe",
            ]
        );
    }

    #[test]
    fn a_console_program_is_not_the_window_build() {
        let me = std::env::current_exe().unwrap();
        // This test binary: a console program without a fast manifest.
        let e = check(&me, None).err().unwrap();
        assert!(e.contains("console program"), "{e}");
        let e = check(&me, own_id()).err().unwrap();
        assert_eq!(e, "this program itself");
    }

    #[test]
    fn a_held_candidate_cannot_be_replaced() {
        let dir = std::env::temp_dir().join(format!("fast-cli-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("fastw.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &p).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&p)
            .unwrap();
        assert!(std::fs::OpenOptions::new().write(true).open(&p).is_err());
        assert!(std::fs::remove_file(&p).is_err());
        drop(held);
        std::fs::remove_file(&p).unwrap();
    }
}
