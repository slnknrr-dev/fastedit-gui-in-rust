// SPDX-License-Identifier: AGPL-3.0-or-later
//! Find and Replace through the system dialogs, as in Notepad.

use std::cell::{Cell, RefCell};

use fast_text::search::{self, Query};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, w};

use crate::{app, theme};

const BUF: usize = 256;

struct Boxed {
    fr: FINDREPLACEW,
    what: [u16; BUF],
    with: [u16; BUF],
}

thread_local! {
    /// The open Find or Replace dialog (0: none).
    pub static DIALOG: Cell<usize> = const { Cell::new(0) };
    static MSG: Cell<u32> = const { Cell::new(0) };
    /// Lives as long as the program: the system dialog keeps pointers into it.
    static STATE: Cell<*mut Boxed> = const { Cell::new(std::ptr::null_mut()) };
    static LAST: RefCell<Option<(Query, bool)>> = const { RefCell::new(None) };
}

pub fn register() {
    MSG.set(unsafe { RegisterWindowMessageW(FINDMSGSTRINGW) });
}

pub fn message_id() -> u32 {
    MSG.get()
}

pub fn dialog() -> HWND {
    HWND(DIALOG.get() as _)
}

unsafe extern "system" fn hook(hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> usize {
    if msg == WM_INITDIALOG {
        theme::apply_remembered(hwnd);
        // FindText shows its dialog only when the hook returns TRUE here.
        return 1;
    }
    0
}

fn copy_into(buf: &mut [u16; BUF], s: &str) {
    buf.fill(0);
    for (d, c) in buf.iter_mut().zip(s.encode_utf16().take(BUF - 1)) {
        *d = c;
    }
}

fn read(buf: *const u16) -> String {
    let mut n = 0;
    unsafe {
        while n < BUF && *buf.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(buf, n))
    }
}

/// Edit → Find (`replace: false`) or Edit → Replace.
pub fn open(owner: HWND, replace: bool) {
    unsafe {
        if DIALOG.get() != 0 {
            let _ = DestroyWindow(dialog());
            DIALOG.set(0);
        }
        if STATE.get().is_null() {
            STATE.set(Box::into_raw(Box::new(Boxed {
                fr: FINDREPLACEW::default(),
                what: [0; BUF],
                with: [0; BUF],
            })));
        }
        let st = &mut *STATE.get();
        // Start with the selected text when it is a single line, else the last search.
        let selected = app::selected_text().filter(|t| !t.is_empty() && !t.contains('\n'));
        let last = LAST.with(|l| l.borrow().clone());
        if let Some(t) = selected.or_else(|| last.as_ref().map(|l| l.0.needle.clone())) {
            copy_into(&mut st.what, &t);
        }
        let mut flags = FR_DOWN | FR_ENABLEHOOK;
        if let Some((q, down)) = &last {
            if !down {
                flags &= !FR_DOWN;
            }
            if q.match_case {
                flags |= FR_MATCHCASE;
            }
            if q.whole_word {
                flags |= FR_WHOLEWORD;
            }
        }
        st.fr = FINDREPLACEW {
            lStructSize: size_of::<FINDREPLACEW>() as u32,
            hwndOwner: owner,
            Flags: flags,
            lpstrFindWhat: PWSTR(st.what.as_mut_ptr()),
            lpstrReplaceWith: PWSTR(st.with.as_mut_ptr()),
            wFindWhatLen: BUF as u16,
            wReplaceWithLen: BUF as u16,
            lpfnHook: Some(hook),
            ..Default::default()
        };
        let h = if replace {
            ReplaceTextW(&mut st.fr)
        } else {
            FindTextW(&mut st.fr)
        };
        DIALOG.set(h.0 as usize);
    }
}

/// A message from the Find or Replace dialog.
pub fn on_message(owner: HWND, lp: LPARAM) {
    let fr = unsafe { &*(lp.0 as *const FINDREPLACEW) };
    let f = fr.Flags;
    if f.contains(FR_DIALOGTERM) {
        DIALOG.set(0);
        return;
    }
    let q = Query {
        needle: read(fr.lpstrFindWhat.0),
        match_case: f.contains(FR_MATCHCASE),
        whole_word: f.contains(FR_WHOLEWORD),
    };
    let down = f.contains(FR_DOWN) || f.contains(FR_REPLACE) || f.contains(FR_REPLACEALL);
    LAST.with(|l| *l.borrow_mut() = Some((q.clone(), down)));
    if f.contains(FR_FINDNEXT) {
        find(owner, &q, down);
    } else if f.contains(FR_REPLACE) {
        replace(owner, &q, &read(fr.lpstrReplaceWith.0));
    } else if f.contains(FR_REPLACEALL) {
        replace_all(owner, &q, &read(fr.lpstrReplaceWith.0));
    }
}

/// F3 / Shift+F3: repeat the last search, or open Find.
pub fn again(owner: HWND, down: bool) {
    match LAST.with(|l| l.borrow().clone()) {
        Some((q, _)) => {
            find(owner, &q, down);
        }
        None => open(owner, false),
    }
}

fn not_found(owner: HWND, q: &Query) {
    let parent = if DIALOG.get() != 0 { dialog() } else { owner };
    unsafe {
        MessageBoxW(
            Some(parent),
            &HSTRING::from(format!("Cannot find \"{}\"", q.needle)),
            w!("fast"),
            MB_OK | MB_ICONINFORMATION,
        )
    };
}

fn find(owner: HWND, q: &Query, down: bool) -> bool {
    let Some(text) = app::text() else {
        return false;
    };
    let (start, end) = app::selection();
    match search::find(&text, q, if down { end } else { start }, down) {
        Some(m) => {
            app::select(m.start, m.end);
            app::flash(if m.wrapped {
                "Search wrapped around"
            } else {
                ""
            });
            true
        }
        None => {
            not_found(owner, q);
            false
        }
    }
}

fn replace(owner: HWND, q: &Query, with: &str) {
    if app::readonly() {
        return;
    }
    let Some(text) = app::text() else { return };
    let (start, end) = app::selection();
    if start != end && search::is_match(&text, q, start, end) {
        app::replace_selection(with);
    }
    find(owner, q, true);
}

fn replace_all(owner: HWND, q: &Query, with: &str) {
    if app::readonly() {
        return;
    }
    let Some(text) = app::text() else { return };
    let (new, n) = search::replace_all(&text, q, with);
    if n == 0 {
        not_found(owner, q);
        return;
    }
    app::select(0, usize::MAX);
    app::replace_selection(&new);
    app::select(0, 0);
    app::flash(&format!(
        "Replaced {n} occurrence{}",
        if n == 1 { "" } else { "s" }
    ));
}
