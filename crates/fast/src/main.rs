// SPDX-License-Identifier: AGPL-3.0-or-later
//! fastw.exe, fast Community: the editor and the windows of the commands.

#![windows_subsystem = "windows"]

// What fast.exe reads from this file before it runs it.
fast_ui_model::manifest_section!("community", "check,parse,convert,verify");

fn main() {
    std::hint::black_box(&FAST_API);
    fast::main(&fast::ext::COMMUNITY);
}
