// SPDX-License-Identifier: AGPL-3.0-or-later
//! The window face of the commands: `fastw convert FILE`, `fastw check
//! FILE`, `fastw --help`.
//!
//! A command runs on a worker thread and sends its events here; this
//! window shows them like Explorer's copy dialog: the title, a progress
//! bar, then the messages and the result, with Copy, Save as and Show in
//! folder. Questions open as forms over this window; the worker waits for
//! the answer. fastw.exe never writes to a console.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};

use fast_core::FontSpec;
use fast_ui_model::{Event, FAIL, NO, OK, Reply, Ui, Unit};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::{commands, dialogs, theme};

/// What the window runs.
pub enum Job {
    Command(String, Vec<String>),
    /// A page of text: help, version.
    Page {
        title: String,
        text: String,
    },
}

const WM_TASK: u32 = WM_APP + 0x51;
const ID_FOLDER: i32 = 101;
const ID_COPY: i32 = 102;
const ID_SAVE: i32 = 103;
/// The most text the window shows; Save as keeps all of it.
const SHOW_MAX: usize = 4 << 20;

type Queue = Mutex<VecDeque<(Event, Option<SyncSender<Reply>>)>>;

struct Shared {
    queue: Queue,
    hwnd: AtomicIsize,
}

impl Shared {
    fn push(&self, e: Event, reply: Option<SyncSender<Reply>>) {
        self.queue.lock().unwrap().push_back((e, reply));
        let h = HWND(self.hwnd.load(Ordering::Acquire) as _);
        let _ = unsafe { PostMessageW(Some(h), WM_TASK, WPARAM(0), LPARAM(0)) };
    }
}

/// The worker's side: events go to the window thread.
struct WindowUi(Arc<Shared>);

impl Ui for WindowUi {
    fn send(&mut self, e: Event) -> Reply {
        if !e.wants_reply() {
            self.0.push(e, None);
            return Reply::Ack;
        }
        let (tx, rx) = sync_channel(1);
        self.0.push(e, Some(tx));
        rx.recv().unwrap_or(Reply::Cancel)
    }
}

struct State {
    hwnd: HWND,
    head: HWND,
    bar: HWND,
    edit: HWND,
    buttons: [HWND; 4],
    font: HFONT,
    mono: HFONT,
    brush: HBRUSH,
    panel: HBRUSH,
    dark: bool,
    title: String,
    log: String,
    data: Vec<u8>,
    wrote: Option<String>,
    code: Option<i32>,
}

thread_local! {
    static ST: RefCell<Option<State>> = const { RefCell::new(None) };
    static DRAINING: Cell<bool> = const { Cell::new(false) };
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ST.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Run a job in its window; returns the exit code.
pub fn run(job: Job) -> i32 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_PROGRESS_CLASS | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
    }
    let Some(hwnd) = create() else {
        return FAIL;
    };
    let shared = Arc::new(Shared {
        queue: Mutex::new(VecDeque::new()),
        hwnd: AtomicIsize::new(hwnd.0 as isize),
    });
    SHARED.with(|s| *s.borrow_mut() = Some(shared.clone()));
    match job {
        Job::Page { title, text } => {
            shared.push(Event::Title(title), None);
            shared.push(Event::Data(text.into_bytes()), None);
            shared.push(Event::Exit(OK), None);
        }
        Job::Command(cmd, args) => {
            let s = shared.clone();
            std::thread::spawn(move || {
                let mut ui = WindowUi(s.clone());
                let code = commands::run(&cmd, &args, &mut ui);
                s.push(Event::Exit(code), None);
            });
        }
    }
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    let code = with(|s| s.code).flatten().unwrap_or(FAIL);
    ST.with(|s| s.borrow_mut().take());
    code
}

fn create() -> Option<HWND> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let dark = theme::remembered_dark();
        let class = w!("fast.task");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc_),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            w!("fast"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        )
        .ok()?;
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let sc = |v: i32| v * dpi / 96;
        // Centred on the screen of the cursor, like a system dialog.
        let (w, h) = (sc(640), sc(440));
        let mut pt = POINT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wa = mi.rcWork;
        let _ = SetWindowPos(
            hwnd,
            None,
            wa.left + ((wa.right - wa.left) - w) / 2,
            wa.top + ((wa.bottom - wa.top) - h) / 3,
            w,
            h,
            SWP_NOZORDER,
        );
        theme::apply_remembered(hwnd);
        theme::set_window_icon(hwnd);

        let mut ncm = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            0,
            dpi as u32,
        );
        let font = CreateFontIndirectW(&ncm.lfMessageFont);
        let mono = dialogs::create_font(
            &FontSpec {
                family: "Consolas".into(),
                size_pt: 10.0,
                bold: false,
                italic: false,
            },
            100,
            dpi as u32,
        );
        let child = |class: PCWSTR, text: &str, style: u32, id: i32, ex: WINDOW_EX_STYLE| {
            let h = CreateWindowExW(
                ex,
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(id as isize as _)),
                Some(hinst),
                None,
            )
            .unwrap_or_default();
            SendMessageW(
                h,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            h
        };
        let head = child(
            w!("STATIC"),
            "Starting…",
            0x0080 | 0x4000, /* SS_NOPREFIX | SS_ENDELLIPSIS */
            -1,
            Default::default(),
        );
        let bar = child(PROGRESS_CLASSW, "", 0, -1, Default::default());
        let edit = child(
            w!("EDIT"),
            "",
            WS_TABSTOP.0
                | WS_VSCROLL.0
                | WS_HSCROLL.0
                | (ES_MULTILINE | ES_READONLY | ES_AUTOHSCROLL | ES_AUTOVSCROLL) as u32,
            -1,
            WS_EX_CLIENTEDGE,
        );
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(mono.0 as usize)),
            Some(LPARAM(1)),
        );
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(0x7fff_fffe)), None);
        let button = |text: &str, id: i32, default: bool| {
            let kind = if default {
                BS_DEFPUSHBUTTON
            } else {
                BS_PUSHBUTTON
            };
            let b = child(
                w!("BUTTON"),
                text,
                WS_TABSTOP.0 | kind as u32,
                id,
                Default::default(),
            );
            if dark {
                theme::allow_dark_control(b, true);
                theme::apply_control(b, true);
            }
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(b, id == IDCANCEL.0);
            b
        };
        let buttons = [
            button("Show in &folder", ID_FOLDER, false),
            button("&Copy", ID_COPY, false),
            button("&Save as…", ID_SAVE, false),
            button("Close", IDCANCEL.0, true),
        ];
        if dark {
            theme::apply_control(edit, true);
        }
        let bg = if dark { 0x1e1e1e } else { 0xffffff };
        ST.with(|s| {
            *s.borrow_mut() = Some(State {
                hwnd,
                head,
                bar,
                edit,
                buttons,
                font,
                mono,
                brush: CreateSolidBrush(COLORREF(bg)),
                panel: CreateSolidBrush(COLORREF(0x202020)),
                dark,
                title: "fast".into(),
                log: String::new(),
                data: Vec::new(),
                wrote: None,
                code: None,
            })
        });
        layout(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(buttons[3]));
        Some(hwnd)
    }
}

fn layout(hwnd: HWND) {
    unsafe {
        let Some((head, bar, edit, buttons)) = with(|s| (s.head, s.bar, s.edit, s.buttons)) else {
            return;
        };
        let dpi = GetDpiForWindow(hwnd).max(96) as i32;
        let sc = |v: i32| v * dpi / 96;
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let (m, w, h) = (sc(12), rc.right, rc.bottom);
        let _ = MoveWindow(head, m, m, w - 2 * m, sc(22), true);
        let _ = MoveWindow(bar, m, m + sc(26), w - 2 * m, sc(14), true);
        let top = m + sc(48);
        let bh = sc(28);
        let _ = MoveWindow(edit, m, top, w - 2 * m, h - top - bh - 2 * m, true);
        let y = h - m - bh;
        let widths = [sc(130), sc(80), sc(90), sc(80)];
        let mut x = m;
        for (i, b) in buttons.iter().enumerate().take(3) {
            let _ = MoveWindow(*b, x, y, widths[i], bh, true);
            x += widths[i] + sc(8);
        }
        let _ = MoveWindow(buttons[3], w - m - widths[3], y, widths[3], bh, true);
    }
}

fn set_text(h: HWND, t: &str) {
    let _ = unsafe { SetWindowTextW(h, &HSTRING::from(t)) };
}

/// The log and the result, as the edit shows them.
fn refresh(s: &State) {
    let mut t = s.log.clone();
    if !s.data.is_empty() {
        if !t.is_empty() {
            t.push('\n');
        }
        let shown = &s.data[..s.data.len().min(SHOW_MAX)];
        let text = fast_text::decode(shown).text;
        t.push_str(&text);
        if s.data.len() > SHOW_MAX {
            t.push_str("\n… the first 4 MB are shown; Save as keeps all of it.");
        }
    }
    set_text(s.edit, &fast_text::to_crlf(&t));
}

fn enable(h: HWND, on: bool) {
    let _ = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(h, on) };
}

/// Handle the queued events, one at a time: a question opens a form, and
/// the form's own message loop must not start on the next event.
fn drain() {
    if DRAINING.replace(true) {
        return;
    }
    let shared = SHARED.with(|s| s.borrow().clone());
    while let Some((e, reply)) = shared
        .as_ref()
        .and_then(|s| s.queue.lock().unwrap().pop_front())
    {
        let r = handle(e);
        if let Some(tx) = reply {
            let _ = tx.send(r);
        }
    }
    DRAINING.set(false);
}

fn handle(e: Event) -> Reply {
    let Some(hwnd) = with(|s| s.hwnd) else {
        return Reply::Cancel;
    };
    match e {
        Event::Title(t) => {
            with(|s| {
                set_text(s.head, &format!("{t}…"));
                set_text(s.hwnd, &format!("{t} — fast"));
                s.title = t;
            });
            Reply::Ack
        }
        Event::Progress { done, total, unit } => {
            with(|s| unsafe {
                let (d, t) = scale(done, total);
                SendMessageW(
                    s.bar,
                    PBM_SETRANGE32,
                    Some(WPARAM(0)),
                    Some(LPARAM(t as isize)),
                );
                SendMessageW(s.bar, PBM_SETPOS, Some(WPARAM(d as usize)), None);
                if total > 0 && unit == Unit::Bytes && total > 1 << 20 {
                    set_text(
                        s.head,
                        &format!("{}… {} of {} MB", s.title, done >> 20, total >> 20),
                    );
                }
            });
            Reply::Ack
        }
        Event::Form(asks) => {
            let title = with(|s| s.title.clone()).unwrap_or_default();
            match crate::forms::ask(hwnd, &title, &asks) {
                Some(a) => Reply::Answers(a),
                None => Reply::Cancel,
            }
        }
        Event::Confirm { text, default } => {
            let style = MB_YESNOCANCEL
                | MB_ICONQUESTION
                | if default {
                    MB_DEFBUTTON1
                } else {
                    MB_DEFBUTTON2
                };
            match unsafe { MessageBoxW(Some(hwnd), &HSTRING::from(text), w!("fast"), style) } {
                IDYES => Reply::Yes(true),
                IDNO => Reply::Yes(false),
                _ => Reply::Cancel,
            }
        }
        // A window has no standard input.
        Event::ReadInput => Reply::Input(Vec::new()),
        Event::Data(d) => {
            with(|s| {
                s.data.extend_from_slice(&d);
                refresh(s);
            });
            Reply::Ack
        }
        Event::Exit(code) => {
            finish(code);
            Reply::Ack
        }
        Event::Wrote(p) => {
            with(|s| {
                s.log.push_str(&format!("Saved to {p}\n"));
                s.wrote = Some(p);
                enable(s.buttons[0], true);
                refresh(s);
            });
            Reply::Ack
        }
        other => {
            if let Some(t) = fast_ui_model::as_text(&other) {
                with(|s| {
                    s.log.push_str(&t);
                    s.log.push('\n');
                    refresh(s);
                });
            }
            Reply::Ack
        }
    }
}

/// Progress in the bar's i32 range.
fn scale(done: u64, total: u64) -> (u32, u32) {
    if total == 0 {
        return (0, 100);
    }
    let k = total.div_ceil(i32::MAX as u64).max(1);
    ((done.min(total) / k) as u32, (total / k) as u32)
}

fn finish(code: i32) {
    let close = with(|s| {
        s.code = Some(code);
        let quiet = s.log.is_empty() && s.data.is_empty() && s.wrote.is_none();
        if code == FAIL && quiet {
            // Cancelled: nothing to show.
            return true;
        }
        unsafe {
            SendMessageW(s.bar, PBM_SETRANGE32, Some(WPARAM(0)), Some(LPARAM(1)));
            SendMessageW(s.bar, PBM_SETPOS, Some(WPARAM(1)), None);
        }
        let verdict = match code {
            OK => "done",
            NO => "done, see the messages",
            _ => "failed",
        };
        set_text(s.head, &format!("{}: {verdict}", s.title));
        enable(s.buttons[1], !s.data.is_empty() || !s.log.is_empty());
        enable(s.buttons[2], !s.data.is_empty());
        false
    });
    if close == Some(true) {
        let _ = with(|s| unsafe { DestroyWindow(s.hwnd) });
    }
}

fn running() -> bool {
    with(|s| s.code.is_none()).unwrap_or(false)
}

fn copy() {
    let Some((hwnd, text)) = with(|s| {
        let t = if s.data.is_empty() {
            s.log.clone()
        } else {
            fast_text::decode(&s.data).text
        };
        (s.hwnd, t)
    }) else {
        return;
    };
    crate::set_clipboard_text(hwnd, &fast_text::to_crlf(&text));
}

fn save() {
    let Some((hwnd, data, title)) = with(|s| (s.hwnd, s.data.clone(), s.title.clone())) else {
        return;
    };
    let name = title.rsplit(' ').next().unwrap_or("result").to_string();
    let suggested = PathBuf::from(format!("{name}.txt"));
    if let Some(p) = dialogs::save_file(hwnd, &suggested, "All files (*.*)\0*.*\0", "txt") {
        match std::fs::write(fast_core::path::verbatim(&p), &data) {
            Ok(()) => {
                with(|s| {
                    s.log.push_str(&format!("Saved to {}\n", p.display()));
                    s.wrote = Some(p.display().to_string());
                    enable(s.buttons[0], true);
                    refresh(s);
                });
            }
            Err(e) => dialogs::error(Some(hwnd), &format!("{}: {e}", p.display())),
        }
    }
}

/// Explorer, with the file selected.
fn show_in_folder() {
    let Some(Some(p)) = with(|s| s.wrote.clone()) else {
        return;
    };
    crate::show_in_folder(Path::new(&p));
}

extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TASK => {
                drain();
                LRESULT(0)
            }
            WM_SIZE => {
                layout(hwnd);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(lp.0 as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                mm.ptMinTrackSize = POINT {
                    x: 480 * dpi / 96,
                    y: 260 * dpi / 96,
                };
                LRESULT(0)
            }
            WM_COMMAND => {
                match (wp.0 & 0xffff) as i32 {
                    ID_FOLDER => show_in_folder(),
                    ID_COPY => copy(),
                    ID_SAVE => save(),
                    id if id == IDCANCEL.0 => {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let dark = with(|s| (s.dark, s.brush, s.edit, s.panel)).filter(|d| d.0);
                match dark {
                    Some((_, brush, edit, panel)) => {
                        let hdc = HDC(wp.0 as _);
                        SetTextColor(hdc, COLORREF(0xd4d4d4));
                        if HWND(lp.0 as _) == edit {
                            SetBkColor(hdc, COLORREF(0x1e1e1e));
                            LRESULT(brush.0 as isize)
                        } else {
                            SetBkColor(hdc, COLORREF(0x202020));
                            LRESULT(panel.0 as isize)
                        }
                    }
                    None => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_ERASEBKGND if with(|s| s.dark) == Some(true) => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if let Some(b) = with(|s| s.panel) {
                    FillRect(HDC(wp.0 as _), &rc, b);
                }
                LRESULT(1)
            }
            WM_CLOSE => {
                if running() {
                    // The worker cannot be stopped halfway; leave with it.
                    std::process::exit(FAIL);
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                with(|s| {
                    let _ = DeleteObject(s.font.into());
                    let _ = DeleteObject(s.mono.into());
                    let _ = DeleteObject(s.brush.into());
                    let _ = DeleteObject(s.panel.into());
                });
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::scale;

    #[test]
    fn progress_fits_the_bar() {
        assert_eq!(scale(5, 0), (0, 100));
        assert_eq!(scale(5, 10), (5, 10));
        let (d, t) = scale(u64::MAX / 2, u64::MAX);
        assert!(t <= i32::MAX as u32 && d <= t && d > 0);
    }
}
