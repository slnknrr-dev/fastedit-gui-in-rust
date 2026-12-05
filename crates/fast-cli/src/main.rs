// SPDX-License-Identifier: AGPL-3.0-or-later
//! fast.exe: fast in the console.
//!
//! It has no commands of its own. It finds fastw.exe (its own folder, then
//! PATH), checks it without running it, and then:
//!
//! - from a terminal or a script, `check`, `parse`, `convert`, `--help`,
//!   `--version` run in fastw.exe and show here: data on stdout, the rest
//!   on stderr, fastw's exit code as its own;
//! - files, or nothing: fastw.exe opens the window and this returns at once
//!   (`--wait`: when the window closes);
//! - started from Explorer (no terminal): everything goes to fastw.exe,
//!   which shows it in a window. With `consoleAllocationPolicy = detached`
//!   no console flashes on Windows 11 24H2 and later.
//!
//! Its name picks the profile it hands over: fast, slow, fnote, fcode,
//! fcalc; `fastc` is fast.

mod console;
mod embed;
mod find;
mod pe;

use std::process::{Command, Stdio};

use fast_ui_model::{FAIL, HELP_FLAGS, OK, VERSION_FLAGS, WAIT};

/// The profile of this program's name.
fn profile_of(argv0: &str) -> String {
    let file = argv0
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(argv0)
        .to_ascii_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    match stem {
        "fastc" | "fastw" | "" => "fast".into(),
        s => s.into(),
    }
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let start = console::start();
    let mut argv = std::env::args();
    let argv0 = argv.next().unwrap_or_else(|| "fast".into());
    let args: Vec<String> = argv.collect();
    let profile = profile_of(&argv0);
    let me = std::env::current_exe().ok();
    let own_dir = me.as_deref().and_then(|p| p.parent());
    let (found, why) = find::find(own_dir, std::env::var_os("PATH"));
    let Some(gui) = found else {
        return missing(&start, &profile, &why);
    };
    let first = args.first().map(String::as_str).unwrap_or("");
    let command = gui.manifest.commands.iter().any(|c| c == first)
        || HELP_FLAGS.contains(&first)
        || VERSION_FLAGS.contains(&first);
    if start.console() && command {
        let path = gui.path.clone();
        let edition = gui.manifest.edition.clone();
        let signature = gui.signature.describe();
        let secure = if cfg!(feature = "secure") {
            ", secure"
        } else {
            ""
        };
        let code = embed::run(gui, &profile, &args);
        if VERSION_FLAGS.contains(&first) && code == OK {
            println!(
                "console: {} {}{secure}\nwindow:  {} ({edition}, {signature})",
                me.as_deref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                env!("CARGO_PKG_VERSION"),
                path.display()
            );
        }
        return code;
    }
    let wait = start.console() && args.iter().any(|a| a == WAIT);
    window(gui, &profile, &args, wait)
}

/// Hand the command line to fastw.exe, which shows it in a window.
fn window(gui: find::Found, profile: &str, args: &[String], wait: bool) -> i32 {
    let spawned = Command::new(&gui.path)
        .arg("--profile")
        .arg(profile)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    drop(gui.file);
    match spawned {
        Ok(mut c) if wait => c.wait().ok().and_then(|s| s.code()).unwrap_or(FAIL),
        Ok(_) => OK,
        Err(e) => {
            eprintln!("{profile}: cannot start {}: {e}", gui.path.display());
            FAIL
        }
    }
}

fn missing(start: &console::Start, profile: &str, why: &[String]) -> i32 {
    let mut text = format!(
        "{profile}: fast's window build is missing. Put fastw.exe next to this program \
         (it looked in its own folder and in PATH)."
    );
    if !why.is_empty() {
        text.push_str("\nNot used:");
        for w in why {
            text.push_str("\n  ");
            text.push_str(w);
        }
    }
    if start.console() {
        eprintln!("{text}");
    } else {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows::core::{HSTRING, w};
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("fast"), MB_OK | MB_ICONERROR) };
    }
    FAIL
}

#[cfg(test)]
mod tests {
    use super::profile_of;

    #[test]
    fn profiles_by_name() {
        assert_eq!(profile_of(r"C:\Tools\fast.exe"), "fast");
        assert_eq!(profile_of("FASTC.EXE"), "fast");
        assert_eq!(profile_of("fcode"), "fcode");
        assert_eq!(profile_of("fcalc.exe"), "fcalc");
        assert_eq!(profile_of("slow.exe"), "slow");
    }
}
