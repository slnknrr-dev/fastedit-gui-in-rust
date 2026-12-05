// SPDX-License-Identifier: AGPL-3.0-or-later
//! Other programs fast runs (git, archivers, ImageMagick) and the secure
//! build's rules for them.
//!
//! Every crate asks [`program`] for the path to run instead of naming the
//! program to the system. In the usual build that is the name itself, found
//! the usual way. The secure build installs a stricter lookup (only programs
//! with a valid Authenticode signature, or from the system folder) and
//! [`secure`] tells the crates to leave out what reaches the network.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static SECURE: AtomicBool = AtomicBool::new(false);
static LOOKUP: OnceLock<fn(&str) -> Option<PathBuf>> = OnceLock::new();

/// Is this the secure build?
pub fn secure() -> bool {
    SECURE.load(Ordering::Relaxed)
}

/// The secure build turns this on once, at start, with its lookup.
pub fn set_secure(lookup: fn(&str) -> Option<PathBuf>) {
    SECURE.store(true, Ordering::Relaxed);
    let _ = LOOKUP.set(lookup);
}

/// What to run for `name` (`git`, `7z`, `magick`); `None`: not allowed or
/// not found.
pub fn program(name: &str) -> Option<PathBuf> {
    match LOOKUP.get() {
        Some(f) => f(name),
        None => Some(PathBuf::from(name)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_usual_build_runs_programs_by_name() {
        assert_eq!(
            super::program("git").unwrap(),
            std::path::PathBuf::from("git")
        );
    }
}
