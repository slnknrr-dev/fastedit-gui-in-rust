// SPDX-License-Identifier: AGPL-3.0-or-later
//! Run a command in fastw.exe and show it here: `fastw --embed` with two
//! pipes, a [`Start`] down, events up, answers down.
//!
//! fastw.exe runs in a job that ends with this process: Ctrl+C here, or a
//! closed console, ends it too.

use std::os::windows::io::AsRawHandle;
use std::process::{Command, Stdio};

use fast_ui_model::{API, EMBED, Event, FAIL, Start, Ui, read_frame, write_frame};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

use crate::console::ConsoleUi;
use crate::find::Found;

/// A job whose processes end when its last handle closes: when this
/// process ends, however it ends.
fn kill_with_me(child: &std::process::Child) {
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else {
            return;
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        let _ = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()));
        // The handle stays open for the life of this process on purpose.
    }
}

pub fn run(gui: Found, profile: &str, args: &[String]) -> i32 {
    let spawned = Command::new(&gui.path)
        .arg(EMBED)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    // Started: the file no longer needs holding.
    drop(gui.file);
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{profile}: cannot start {}: {e}", gui.path.display());
            return FAIL;
        }
    };
    kill_with_me(&child);
    let (Some(mut down), Some(mut up)) = (child.stdin.take(), child.stdout.take()) else {
        return FAIL;
    };
    let start = Start {
        api: API,
        profile: profile.to_string(),
        args: args.to_vec(),
    };
    let mut ui = ConsoleUi::new();
    let mut code = FAIL;
    if write_frame(&mut down, &start.encode()).is_ok() {
        loop {
            let frame = match read_frame(&mut up) {
                Ok(Some(f)) => f,
                _ => {
                    ui.clear();
                    eprintln!("{profile}: {} stopped unexpectedly", gui.path.display());
                    break;
                }
            };
            let e = match Event::decode(&frame) {
                Ok(e) => e,
                Err(e) => {
                    ui.clear();
                    eprintln!(
                        "{profile}: {e}: this fast.exe and fastw.exe are from different releases"
                    );
                    break;
                }
            };
            if let Event::Exit(c) = e {
                code = c;
                break;
            }
            let asks = e.wants_reply();
            let reply = ui.send(e);
            if asks && write_frame(&mut down, &reply.encode()).is_err() {
                break;
            }
        }
    }
    ui.clear();
    drop(down);
    let _ = child.wait();
    code
}
