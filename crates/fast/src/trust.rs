// SPDX-License-Identifier: AGPL-3.0-or-later
//! The secure build's lookup for other programs: by full path, from PATH
//! (absolute entries only) and the usual install folders, and only when
//! Windows trusts the file's Authenticode signature, or the file is in the
//! system folder, which only the system changes.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
    WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
    WinVerifyTrust,
};
use windows::core::{GUID, HSTRING, PCWSTR};

/// Install folders of the programs fast runs, below Program Files.
const INSTALL_DIRS: [&str; 4] = [r"Git\cmd", "7-Zip", "WinRAR", "ImageMagick"];

/// Does Windows trust the file's embedded signature?
pub fn signed(path: &Path) -> bool {
    let p = HSTRING::from(path.as_os_str());
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(p.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action: GUID = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let r = unsafe {
        WinVerifyTrust(
            HWND(-1isize as _), // INVALID_HANDLE_VALUE: no UI
            &mut action,
            &mut data as *mut _ as *mut _,
        )
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        WinVerifyTrust(
            HWND(-1isize as _),
            &mut action,
            &mut data as *mut _ as *mut _,
        )
    };
    r == 0
}

fn system_dir() -> Option<PathBuf> {
    std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32"))
}

fn in_system_dir(p: &Path) -> bool {
    let Some(sys) = system_dir() else {
        return false;
    };
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    lower(p).starts_with(&(lower(&sys) + "\\"))
}

/// Where to look for `file`, in order.
fn places(file: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        v.extend(
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join(file)),
        );
    }
    for root in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Some(r) = std::env::var_os(root) {
            v.extend(
                INSTALL_DIRS
                    .iter()
                    .map(|d| PathBuf::from(&r).join(d).join(file)),
            );
        }
    }
    v
}

/// The secure lookup for [`fast_core::program`].
pub fn trusted_program(name: &str) -> Option<PathBuf> {
    let file = if name.to_ascii_lowercase().ends_with(".exe") {
        name.to_string()
    } else {
        format!("{name}.exe")
    };
    let given = Path::new(&file);
    let candidates = if given.is_absolute() {
        vec![given.to_path_buf()]
    } else {
        places(&file)
    };
    candidates
        .into_iter()
        .filter(|p| p.is_file())
        .find(|p| in_system_dir(p) || signed(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_programs_pass_and_unsigned_ones_do_not() {
        let cmd = trusted_program("cmd").expect("cmd.exe in System32");
        assert!(in_system_dir(&cmd));
        // A test binary carries no signature.
        assert!(!signed(&std::env::current_exe().unwrap()));
        assert!(trusted_program(&std::env::current_exe().unwrap().display().to_string()).is_none());
        assert!(trusted_program("no-such-program-anywhere").is_none());
    }
}
