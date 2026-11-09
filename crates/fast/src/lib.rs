// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast: a text and hex editor for Windows that starts like Notepad.
//!
//! The library is the whole editor; a binary calls [`main`] with the
//! extensions of its edition ([`ext::COMMUNITY`] for fast Community).

// A Win32 constant missing from scope turns a match arm into a catch-all binding.
#![deny(unreachable_patterns)]

mod editor;
mod hexview;
mod preview;
mod print;
mod status;
mod theme;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
