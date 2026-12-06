// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast: a text and hex editor for Windows that starts like Notepad.
//!
//! The library is the whole editor; a binary calls [`main`] with the
//! extensions of its edition ([`ext::COMMUNITY`] for fast Community).

// A Win32 constant missing from scope turns a match arm into a catch-all binding.
#![deny(unreachable_patterns)]

mod app;
mod commands;
mod dialogs;
mod editor;
pub mod ext;
mod find;
mod forms;
mod gpu;
mod hexview;
mod infobar;
mod notes;
mod preview;
mod print;
mod status;
mod tabbar;
mod task;
mod theme;
mod tree;
#[cfg_attr(not(feature = "secure"), allow(dead_code))]
mod trust;

use std::path::PathBuf;

use fast_core::{Action, Profile, VERSION, help_text, resolve};

pub(crate) fn edition() -> &'static str {
    ext::get().edition
}

/// Null-terminated UTF-16.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Run fast with the extensions of an edition. This is fastw.exe: always
/// a window. The command line decides which: the editor, a command's
/// window (`convert`, `check`, `parse`), help or version. Started by
/// fast.exe as `fastw --embed`, it serves the console instead.
pub fn main(extensions: &'static ext::Extensions) {
    #[cfg(feature = "secure")]
    fast_core::set_secure(trust::trusted_program);
    ext::install(extensions);
    if let Some(p) = extensions.archives {
        fast_archive::register(p);
    }
    if let Some(v) = extensions.vault {
        fast_notes::vault::register(v);
    }
    let mut argv = std::env::args();
    // The profile comes from argv[0], so a renamed copy or a link works.
    let argv0 = argv.next().unwrap_or_else(|| "fast".into());
    let args: Vec<String> = argv.collect();
    if args.first().map(String::as_str) == Some(fast_ui_model::EMBED) {
        std::process::exit(serve());
    }
    // fast.exe hands over the profile of its own name: `fastw --profile fcode FILE`.
    let (argv0, args) = match args.as_slice() {
        [p, name, rest @ ..] if p == "--profile" => (name.clone(), rest.to_vec()),
        _ => (argv0, args),
    };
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
    let code = match action {
        Ok(Action::Help) => task::run(task::Job::Page {
            title: format!("{name} --help"),
            text: help_text(name),
        }),
        Ok(Action::Version) => task::run(task::Job::Page {
            title: format!("{name} --version"),
            text: version_text(),
        }),
        Ok(Action::Run(settings)) => app::run(*settings, default_config),
        Ok(Action::Cli(cmd, rest)) => task::run(task::Job::Command(cmd, rest)),
        Err(e) => {
            dialogs::error(
                None,
                &format!("{e}\n\nRun {name} --help to see the options."),
            );
            fast_ui_model::FAIL
        }
    };
    std::process::exit(code);
}

fn version_text() -> String {
    let secure = if fast_core::secure() {
        ", secure build"
    } else {
        ""
    };
    format!("fast {VERSION} {}{secure}\n", edition())
}

/// `fastw --embed`: run what fast.exe asks and send the events back down
/// the pipes fast.exe gave as standard input and output. Without them
/// (someone typed it), explain and stop.
fn serve() -> i32 {
    use fast_ui_model::{API, Channel, Event, FAIL, HELP_FLAGS, Start, UiExt, VERSION_FLAGS};
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    let piped = |h| unsafe {
        GetStdHandle(h).is_ok_and(|h| !h.is_invalid() && GetFileType(h) == FILE_TYPE_PIPE)
    };
    let mut input = std::io::stdin().lock();
    let start = if piped(STD_INPUT_HANDLE) && piped(STD_OUTPUT_HANDLE) {
        fast_ui_model::read_frame(&mut input)
            .ok()
            .flatten()
            .and_then(|b| Start::decode(&b).ok())
    } else {
        None
    };
    let Some(start) = start else {
        dialogs::message(
            None,
            "fast",
            "This is how fast.exe, the console program, runs fast's commands.\n\n\
             To open files or run a command in a window, start fastw.exe without --embed.",
        );
        return FAIL;
    };
    let mut ch = Channel {
        input,
        output: std::io::stdout().lock(),
        broken: false,
    };
    let name = Profile::from_exe(&start.profile).name();
    let first = start.args.first().map(String::as_str).unwrap_or("");
    let code = if start.api != API {
        ch.error(&format!(
            "{name}: this fastw.exe speaks api {API}, fast.exe speaks {}",
            start.api
        ));
        FAIL
    } else if fast_core::COMMANDS.contains(&first) {
        commands::run(first, &start.args[1..], &mut ch)
    } else if HELP_FLAGS.contains(&first) {
        commands::page(&mut ch, "help", &help_text(name))
    } else if VERSION_FLAGS.contains(&first) {
        commands::page(&mut ch, "version", &version_text())
    } else {
        ch.error(&format!("{name}: nothing to run without a window: {first}"));
        FAIL
    };
    let _ = fast_ui_model::write_frame(&mut ch.output, &Event::Exit(code).encode());
    code
}

/// Put text on the clipboard.
pub(crate) fn set_clipboard_text(owner: windows::Win32::Foundation::HWND, s: &str) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let data: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Open the file's folder in Explorer with the file selected.
pub(crate) fn show_in_folder(path: &std::path::Path) {
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let p = windows::core::HSTRING::from(path.as_os_str());
    unsafe {
        let pidl = ILCreateFromPathW(&p);
        if !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            ILFree(Some(pidl));
        }
    }
}

/// The .fastrc files that exist, least important first: beside the
/// executable, in %UserProfile%, in the current folder. The secure build
/// skips the current folder: opening someone's repository must not apply
/// their settings.
fn rc_files() -> Vec<(PathBuf, String)> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let cwd = if fast_core::secure() {
        None
    } else {
        std::env::current_dir().ok()
    };
    fast_core::rc_paths(exe_dir, home, cwd)
        .into_iter()
        .filter_map(|p| std::fs::read_to_string(&p).ok().map(|t| (p, t)))
        .collect()
}
