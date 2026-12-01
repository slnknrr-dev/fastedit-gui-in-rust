// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast: a text and hex editor for Windows that starts like Notepad.
//!
//! The library is the whole editor; a binary calls [`main`] with the
//! extensions of its edition ([`ext::COMMUNITY`] for fast Community).

// A Win32 constant missing from scope turns a match arm into a catch-all binding.
#![deny(unreachable_patterns)]

mod app;
mod cli;
mod dialogs;
mod editor;
pub mod ext;
mod find;
mod forms;
mod gpu;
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
    if let Some(p) = extensions.archives {
        fast_archive::register(p);
    }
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
        &rc_files(),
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
        Ok(Action::Cli(cmd, rest)) => {
            use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
            let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
            std::process::exit(cli::run(&cmd, &rest));
        }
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

/// The console companion (`fastc.exe`, installed as `fast.com` next to
/// `fast.exe`): commands run here and the console waits for them; anything
/// else starts the editor window and returns at once.
pub fn console_main(extensions: &'static ext::Extensions) -> i32 {
    ext::install(extensions);
    let mut argv = std::env::args();
    let argv0 = argv.next().unwrap_or_else(|| "fast".into());
    let args: Vec<String> = argv.collect();
    let name = Profile::from_exe(&argv0).name();
    match args.first().map(String::as_str) {
        Some(c) if fast_core::COMMANDS.contains(&c) => return cli::run(c, &args[1..]),
        Some("-h" | "--help" | "/?") => {
            print!("{}", help_text(name));
            return 0;
        }
        Some("-V" | "--version") => {
            println!("fast {VERSION} {}", edition());
            return 0;
        }
        _ => {}
    }
    // The window: fast.exe beside fast.com (or fastc.exe).
    let me = std::env::current_exe().unwrap_or_default();
    let dir = me.parent().map(PathBuf::from).unwrap_or_default();
    let stem = me
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fast".into());
    let gui = [
        format!("{stem}.exe"),
        format!("{}.exe", stem.trim_end_matches('c')),
    ]
    .into_iter()
    .map(|n| dir.join(n))
    .find(|p| p.exists() && *p != me);
    match gui {
        Some(g) => match std::process::Command::new(&g).args(&args).spawn() {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("{name}: cannot start {}: {e}", g.display());
                2
            }
        },
        None => {
            eprintln!(
                "{name}: {stem}.exe is not next to this program; commands: check, parse, convert (--help)"
            );
            2
        }
    }
}

/// The .fastrc files that exist, least important first: beside the
/// executable, in %UserProfile%, in the current folder.
fn rc_files() -> Vec<(PathBuf, String)> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let cwd = std::env::current_dir().ok();
    fast_core::rc_paths(exe_dir, home, cwd)
        .into_iter()
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, t)))
        .collect()
}
