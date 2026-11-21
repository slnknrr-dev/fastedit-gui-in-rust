// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast: a text and hex editor for Windows that starts like Notepad.
//!
//! The library is the whole editor; a binary calls [`main`] with the
//! extensions of its edition ([`ext::COMMUNITY`] for fast Community).

// A Win32 constant missing from scope turns a match arm into a catch-all binding.
#![deny(unreachable_patterns)]

mod app;
mod dialogs;
mod editor;
pub mod ext;
mod find;
mod forms;
mod hexview;
mod infobar;
mod preview;
mod print;
mod status;
mod tabbar;
mod theme;
mod tree;

use std::io::Write;
use std::path::PathBuf;

use fast_core::{Action, Profile, VERSION, help_text, resolve};

pub(crate) fn edition() -> &'static str {
    ext::get().edition
}

/// Null-terminated UTF-16.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Run fast with the extensions of an edition: the command line decides
/// between help, version and the editor window.
pub fn main(extensions: &'static ext::Extensions) {
    ext::install(extensions);
    let mut argv = std::env::args();
    // The profile comes from argv[0], so a renamed copy or a link works.
    let argv0 = argv.next().unwrap_or_else(|| "fast".into());
    let args: Vec<String> = argv.collect();
    let profile = Profile::from_exe(&argv0);
    let default_config =
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("fast").join("config.toml"));

    let action = resolve(
        &argv0,
        &args,
        &|k| std::env::var(k).ok(),
        &|p| std::fs::read_to_string(p).ok(),
        default_config.clone(),
    );
    let name = profile.name();
    match action {
        Ok(Action::Help) => {
            let text = help_text(name);
            if !print_to_console(&text) {
                dialogs::command_line(None, &text, theme::remembered_dark(), true);
            }
        }
        Ok(Action::Version) => {
            let text = format!("fast {VERSION} {}\n", edition());
            if !print_to_console(&text) {
                dialogs::message(None, "fast", &text);
            }
        }
        Ok(Action::Run(settings)) => std::process::exit(app::run(*settings, default_config)),
        Err(e) => {
            let text = format!("{e}\n\nRun {name} --help to see the options.");
            if !print_to_console(&format!("{name}: {text}\n")) {
                dialogs::error(None, &text);
            }
            std::process::exit(2);
        }
    }
}

/// A GUI program has no console of its own: borrow the parent's, if any.
fn print_to_console(text: &str) -> bool {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let mut out = std::io::stdout();
    out.write_all(text.as_bytes())
        .and_then(|_| out.flush())
        .is_ok()
}
