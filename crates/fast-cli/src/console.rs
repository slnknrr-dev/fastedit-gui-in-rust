// SPDX-License-Identifier: AGPL-3.0-or-later
//! The console: is there one, and how fast's events look in it.
//!
//! Data goes to stdout exactly as made, so `fast convert a.json --to yaml >
//! a.yaml` gives a clean file. Everything for a person goes to stderr:
//! progress (only to a terminal, and only for work that takes a moment),
//! messages, questions. A question is asked only when it is required and
//! a person is there (stdin and stderr are both a terminal); a script is
//! never asked anything.

use std::io::{BufRead, Read, Write};
use std::time::{Duration, Instant};

use fast_ui_model::{Ask, Event, Kind, Reply, Ui, Unit, as_text};
use windows::Win32::Storage::FileSystem::{
    FILE_TYPE_CHAR, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType,
};
use windows::Win32::System::Console::{
    CONSOLE_MODE, FreeConsole, GetConsoleMode, GetConsoleProcessList, GetConsoleWindow,
    GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
};

/// How fast.exe was started.
pub struct Start {
    /// From a terminal: cmd, PowerShell, Windows Terminal.
    pub terminal: bool,
    /// Standard input or output is a file or a pipe: a script, another program.
    pub redirected: bool,
}

impl Start {
    /// Is a console program expected here (and not a window)?
    pub fn console(&self) -> bool {
        self.terminal || self.redirected
    }
}

fn file_type(h: STD_HANDLE) -> Option<u32> {
    let h = unsafe { GetStdHandle(h) }
        .ok()
        .filter(|h| !h.is_invalid())?;
    Some(unsafe { GetFileType(h) }.0)
}

fn is_tty(h: STD_HANDLE) -> bool {
    let Some(handle) = unsafe { GetStdHandle(h) }.ok().filter(|h| !h.is_invalid()) else {
        return false;
    };
    let mut mode = CONSOLE_MODE::default();
    unsafe { GetFileType(handle) == FILE_TYPE_CHAR && GetConsoleMode(handle, &mut mode).is_ok() }
}

/// `AllocConsoleWithOptions` (Windows 11 24H2 and later), looked up at run
/// time so fast.exe still starts on older Windows.
fn alloc_console_default() -> Option<u32> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{s, w};
    #[repr(C)]
    struct Options {
        mode: i32,
        use_show_window: i32,
        show_window: u16,
    }
    type Alloc = unsafe extern "system" fn(*const Options, *mut u32) -> i32;
    unsafe {
        let k = GetModuleHandleW(w!("kernel32.dll")).ok()?;
        let f: Alloc = std::mem::transmute(GetProcAddress(k, s!("AllocConsoleWithOptions"))?);
        // ALLOC_CONSOLE_MODE_DEFAULT: what the parent asked for, nothing more.
        let opts = Options {
            mode: 0,
            use_show_window: 0,
            show_window: 0,
        };
        let mut result = 0u32;
        (f(&opts, &mut result) >= 0).then_some(result)
    }
}

/// Find out how this program was started. With `consoleAllocationPolicy =
/// detached` Windows starts fast.exe without a console and leaves it to
/// the program: it takes what its parent meant for it (the terminal's
/// console from cmd or PowerShell; none from Explorer). Older Windows has
/// already given it one; a console that only this process uses was made
/// for it (Explorer, `start`) and is let go at once.
pub fn start() -> Start {
    unsafe {
        let mut attached = !GetConsoleWindow().0.is_null();
        if !attached {
            // 0: no console (Explorer); 1: a new one (`start`, Start-Process);
            // 2: the parent's (a terminal). Detached does not inherit by itself.
            attached = matches!(alloc_console_default(), Some(1 | 2));
        }
        if attached {
            let mut ids = [0u32; 4];
            // Only this process on the console: it was made for us, not a terminal's.
            if GetConsoleProcessList(&mut ids) <= 1 {
                let _ = FreeConsole();
                attached = false;
            }
        }
        let redirected = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE]
            .iter()
            .any(|&h| file_type(h).is_some_and(|t| t == FILE_TYPE_DISK.0 || t == FILE_TYPE_PIPE.0));
        Start {
            terminal: attached,
            redirected,
        }
    }
}

/// fast's events in the console.
pub struct ConsoleUi {
    title: String,
    out_tty: bool,
    err_tty: bool,
    in_tty: bool,
    began: Instant,
    last: Option<Instant>,
    shown: bool,
}

impl Default for ConsoleUi {
    fn default() -> Self {
        Self::new()
    }
}

impl ConsoleUi {
    pub fn new() -> ConsoleUi {
        ConsoleUi {
            title: String::new(),
            out_tty: is_tty(STD_OUTPUT_HANDLE),
            err_tty: is_tty(STD_ERROR_HANDLE),
            in_tty: is_tty(STD_INPUT_HANDLE),
            began: Instant::now(),
            last: None,
            shown: false,
        }
    }

    /// Remove the progress line before anything else is written.
    pub fn clear(&mut self) {
        if self.shown {
            eprint!("\r{:79}\r", "");
            self.shown = false;
        }
    }

    fn progress(&mut self, done: u64, total: u64, unit: Unit) {
        if !self.err_tty || self.began.elapsed() < Duration::from_millis(300) {
            return;
        }
        let now = Instant::now();
        if self
            .last
            .is_some_and(|l| now - l < Duration::from_millis(100))
            && done < total
        {
            return;
        }
        self.last = Some(now);
        let amount = |v: u64| match unit {
            Unit::Bytes => format!("{:.1} MB", v as f64 / 1_048_576.0),
            Unit::Items => v.to_string(),
        };
        let line = if let Some(pct) = (done.min(total) * 100).checked_div(total) {
            let filled = (pct / 5) as usize;
            format!(
                "{} [{}{}] {pct:>3}%  {} / {}",
                self.title,
                "#".repeat(filled),
                "-".repeat(20 - filled),
                amount(done),
                amount(total)
            )
        } else {
            format!("{}  {}", self.title, amount(done))
        };
        let line: String = line.chars().take(79).collect();
        eprint!("\r{line:79}");
        let _ = std::io::stderr().flush();
        self.shown = true;
    }

    /// Ask a person one question; `Err`: input ended (cancelled).
    fn prompt(&mut self, a: &Ask) -> Result<Option<String>, ()> {
        let choices = match &a.kind {
            Kind::Choice(v) => Some(v.clone()),
            _ => None,
        };
        let mut q = a.label.clone();
        if let Some(c) = &choices {
            q.push_str(&format!(" ({})", c.join(", ")));
        }
        if let Some(d) = &a.default {
            q.push_str(&format!(" [{d}]"));
        }
        q.push_str(": ");
        let stdin = std::io::stdin();
        for _ in 0..3 {
            eprint!("{q}");
            let _ = std::io::stderr().flush();
            let mut line = String::new();
            match stdin.lock().read_line(&mut line) {
                Ok(0) | Err(_) => {
                    eprintln!();
                    return Err(());
                }
                Ok(_) => {}
            }
            let v = line.trim();
            let v = if v.is_empty() {
                match &a.default {
                    Some(d) => d.clone(),
                    None => continue,
                }
            } else {
                v.to_string()
            };
            match &choices {
                Some(c) if !c.iter().any(|x| x.eq_ignore_ascii_case(&v)) => {
                    eprintln!("  one of: {}", c.join(", "));
                }
                _ => return Ok(Some(v)),
            }
        }
        Ok(None)
    }

    fn form(&mut self, asks: &[Ask]) -> Reply {
        let person = self.in_tty && self.err_tty;
        let mut out = Vec::with_capacity(asks.len());
        for a in asks {
            if !a.required || !person {
                out.push(None);
                continue;
            }
            match self.prompt(a) {
                Ok(v) => out.push(v),
                Err(()) => return Reply::Cancel,
            }
        }
        Reply::Answers(out)
    }
}

impl Ui for ConsoleUi {
    fn send(&mut self, e: Event) -> Reply {
        match e {
            Event::Title(t) => {
                self.title = t;
                Reply::Ack
            }
            Event::Progress { done, total, unit } => {
                self.progress(done, total, unit);
                Reply::Ack
            }
            Event::Form(asks) => {
                self.clear();
                self.form(&asks)
            }
            Event::Confirm { text, default } => {
                self.clear();
                if !(self.in_tty && self.err_tty) {
                    return Reply::Yes(default);
                }
                eprint!("{text} [{}]: ", if default { "Y/n" } else { "y/N" });
                let _ = std::io::stderr().flush();
                let mut line = String::new();
                match std::io::stdin().lock().read_line(&mut line) {
                    Ok(0) | Err(_) => Reply::Cancel,
                    Ok(_) => match line.trim().to_ascii_lowercase().as_str() {
                        "" => Reply::Yes(default),
                        "y" | "yes" => Reply::Yes(true),
                        _ => Reply::Yes(false),
                    },
                }
            }
            Event::ReadInput => {
                let mut b = Vec::new();
                let _ = std::io::stdin().lock().read_to_end(&mut b);
                Reply::Input(b)
            }
            Event::Data(d) => {
                self.clear();
                let mut o = std::io::stdout().lock();
                // The console takes text only; a file or a pipe gets the bytes.
                let _ = if self.out_tty {
                    o.write_all(String::from_utf8_lossy(&d).as_bytes())
                } else {
                    o.write_all(&d)
                };
                let _ = o.flush();
                Reply::Ack
            }
            Event::Wrote(_) | Event::Exit(_) => Reply::Ack,
            other => {
                if let Some(t) = as_text(&other) {
                    self.clear();
                    match other {
                        // Commands say who they are in their messages already.
                        Event::Line(_, t) => eprintln!("{t}"),
                        _ => eprintln!("{t}"),
                    }
                }
                Reply::Ack
            }
        }
    }
}
