// SPDX-License-Identifier: AGPL-3.0-or-later
//! The notes window: the tree of notes, the fields of a KeePass entry and
//! the note's text. Plus the forms of CherryTree passwords and new
//! documents; KeePass's own dialogs are fast Pro's (crate::vault).

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};
use zeroize::Zeroizing;

use crate::doc::{Format, Item, Kind, Notes};
use crate::vault;

const ID_TREE: u16 = 100;
const ID_TITLE: u16 = 101;
const ID_BODY: u16 = 102;
const ID_INFO: u16 = 103;
const ID_ADD: u16 = 110;
const ID_GROUP: u16 = 111;
const ID_DELETE: u16 = 112;
const ID_SECURITY: u16 = 113;
const ID_FIELD: u16 = 200;
const ID_SHOW: u16 = 300;
const ID_COPY: u16 = 400;
const TIMER_CLIPBOARD: usize = 1;
const EM_REDO: u32 = WM_USER + 0x200;

struct FieldRow {
    key: String,
    label: HWND,
    edit: HWND,
    show: Option<HWND>,
    copy: Option<HWND>,
    shown: bool,
}

struct Ui {
    hwnd: HWND,
    tree: HWND,
    title_label: HWND,
    title: HWND,
    body: HWND,
    info: HWND,
    buttons: Vec<HWND>,
    rows: Vec<FieldRow>,
    notes: Option<Notes>,
    items: Vec<Item>,
    sel: Option<Vec<usize>>,
    /// While controls are filled, their change notifications are ignored.
    loading: bool,
    ui_font: HFONT,
    body_font: HFONT,
    family: String,
    size_px: i32,
    fg: u32,
    bg: u32,
    dark: bool,
    brush: HBRUSH,
    /// Clipboard sequence number after copying a password.
    copied: Option<u32>,
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        // Fields may hold passwords: the UTF-16 copy is wiped.
        let mut buf = Zeroizing::new(vec![0u16; n as usize + 1]);
        let got = GetWindowTextW(h, &mut buf);
        String::from_utf16_lossy(&buf[..got as usize])
    }
}

fn set_text(h: HWND, s: &str) {
    let _ = unsafe { SetWindowTextW(h, &HSTRING::from(s)) };
}

fn hinst() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).unwrap_or_default().into() }
}

fn child(parent: HWND, class: PCWSTR, text: &str, style: u32, id: u16) -> HWND {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            &HSTRING::from(text),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as usize as *mut _)),
            Some(hinst()),
            None,
        )
        .unwrap_or_default()
    }
}

fn use_font(h: HWND, f: HFONT) {
    unsafe { SendMessageW(h, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1))) };
}

fn dark_theme(h: HWND, dark: bool) {
    let _ = unsafe {
        SetWindowTheme(
            h,
            if dark {
                w!("DarkMode_Explorer")
            } else {
                w!("Explorer")
            },
            PCWSTR::null(),
        )
    };
}

/// Edit boxes: a dark border in dark mode.
fn edit_theme(h: HWND, dark: bool) {
    let _ = unsafe {
        SetWindowTheme(
            h,
            if dark {
                w!("DarkMode_CFD")
            } else {
                w!("Explorer")
            },
            PCWSTR::null(),
        )
    };
}

/// WS_VISIBLE of the control itself (the window may still be hidden).
fn shown(h: HWND) -> bool {
    unsafe { GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 }
}

fn dark_frame(h: HWND, dark: bool) {
    let v: i32 = dark as i32;
    // DWMWA_USE_IMMERSIVE_DARK_MODE
    let _ = unsafe {
        DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &v as *const i32 as *const _, 4)
    };
}

fn ui_font(dpi: u32) -> HFONT {
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            0,
            dpi,
        );
        CreateFontIndirectW(&ncm.lfMessageFont)
    }
}

fn copy_text(hwnd: HWND, s: &str) -> bool {
    let w: Vec<u16> = wide(s);
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = (|| {
            let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2).ok()?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            let _ = GlobalUnlock(mem);
            SetClipboardData(13, Some(HANDLE(mem.0))).ok()
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

impl Ui {
    fn dpi(&self) -> i32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32
    }

    fn s(&self, v: i32) -> i32 {
        v * self.dpi() / 96
    }

    fn make_body_font(&mut self) {
        unsafe {
            if !self.body_font.is_invalid() {
                let _ = DeleteObject(self.body_font.into());
            }
            self.body_font = CreateFontW(
                -self.size_px * self.dpi() / 96,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                &HSTRING::from(&self.family),
            );
        }
        use_font(self.body, self.body_font);
    }

    fn apply_colors(&mut self) {
        unsafe {
            if !self.brush.is_invalid() {
                let _ = DeleteObject(self.brush.into());
            }
            self.brush = CreateSolidBrush(colorref(self.bg));
            SendMessageW(
                self.tree,
                TVM_SETBKCOLOR,
                None,
                Some(LPARAM(colorref(self.bg).0 as isize)),
            );
            SendMessageW(
                self.tree,
                TVM_SETTEXTCOLOR,
                None,
                Some(LPARAM(colorref(self.fg).0 as isize)),
            );
        }
        for h in [self.title, self.body]
            .into_iter()
            .chain(self.rows.iter().map(|r| r.edit))
        {
            edit_theme(h, self.dark);
        }
        for h in [self.tree]
            .into_iter()
            .chain(self.buttons.iter().copied())
            .chain(self.rows.iter().flat_map(|r| [r.show, r.copy]).flatten())
        {
            dark_theme(h, self.dark);
        }
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, true) };
    }

    fn layout(&self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        let s = |v| self.s(v);
        let pad = s(8);
        let bh = s(26);
        let tree_w = s(260).min(rc.right / 2);
        let mv = |h: HWND, x: i32, y: i32, w: i32, hh: i32| {
            let _ = unsafe { MoveWindow(h, x, y, w.max(0), hh.max(0), true) };
        };
        // Buttons above the tree.
        let mut x = pad;
        for (i, &b) in self.buttons.iter().enumerate() {
            if !shown(b) && i != 3 {
                continue;
            }
            let w = if i == 3 { s(84) } else { s(70) };
            if i == 3 {
                // Security… sits at the right end of the info line.
                mv(b, rc.right - pad - w, pad, w, bh);
                continue;
            }
            mv(b, x, pad, w, bh);
            x += w + s(4);
        }
        let top = pad + bh + s(6);
        mv(self.tree, 0, top, tree_w, rc.bottom - top);
        let x0 = tree_w + pad;
        let w = rc.right - x0 - pad;
        let sec_w = if shown(self.buttons[3]) {
            s(84) + pad
        } else {
            0
        };
        mv(self.info, x0, pad + s(5), w - sec_w, bh - s(5));
        let label_w = s(84);
        let row_h = s(24);
        let mut y = top;
        mv(self.title_label, x0, y + s(4), label_w, row_h);
        mv(self.title, x0 + label_w, y, w - label_w, row_h);
        y += row_h + s(6);
        for r in &self.rows {
            let buttons = r.show.is_some() as i32 + r.copy.is_some() as i32;
            let bw = s(54);
            let ew = w - label_w - buttons * (bw + s(4));
            mv(r.label, x0, y + s(4), label_w, row_h);
            mv(r.edit, x0 + label_w, y, ew, row_h);
            let mut bx = x0 + label_w + ew + s(4);
            for b in [r.show, r.copy].into_iter().flatten() {
                mv(b, bx, y, bw, row_h);
                bx += bw + s(4);
            }
            y += row_h + s(6);
        }
        mv(self.body, x0, y, w, rc.bottom - y - pad);
    }

    fn clear_rows(&mut self) {
        for r in self.rows.drain(..) {
            unsafe {
                let _ = DestroyWindow(r.label);
                let _ = DestroyWindow(r.edit);
                for b in [r.show, r.copy].into_iter().flatten() {
                    let _ = DestroyWindow(b);
                }
            }
        }
    }

    fn fill_tree(&mut self, select: Option<&[usize]>) {
        let Some(n) = &self.notes else { return };
        self.items = n.items();
        unsafe {
            SendMessageW(self.tree, WM_SETREDRAW, Some(WPARAM(0)), None);
            SendMessageW(self.tree, TVM_DELETEITEM, None, Some(LPARAM(TVI_ROOT.0)));
        }
        let mut parents: Vec<HTREEITEM> = Vec::new();
        let mut to_select = None;
        for (i, it) in self.items.iter().enumerate() {
            parents.truncate(it.depth);
            let parent = parents.last().copied().unwrap_or(TVI_ROOT);
            let mut text = wide(if it.title.is_empty() {
                "(untitled)"
            } else {
                &it.title
            });
            let ins = TVINSERTSTRUCTW {
                hParent: parent,
                hInsertAfter: TVI_LAST,
                Anonymous: TVINSERTSTRUCTW_0 {
                    itemex: TVITEMEXW {
                        mask: TVIF_TEXT | TVIF_PARAM | TVIF_STATE,
                        pszText: windows::core::PWSTR(text.as_mut_ptr()),
                        lParam: LPARAM(i as isize),
                        state: TVIS_EXPANDED.0 | if it.group { TVIS_BOLD.0 } else { 0 },
                        stateMask: TVIS_EXPANDED.0 | TVIS_BOLD.0,
                        ..Default::default()
                    },
                },
            };
            let h = unsafe {
                SendMessageW(
                    self.tree,
                    TVM_INSERTITEMW,
                    None,
                    Some(LPARAM(&ins as *const _ as isize)),
                )
            };
            let h = HTREEITEM(h.0);
            parents.push(h);
            if select == Some(it.path.as_slice()) {
                to_select = Some(h);
            }
        }
        unsafe {
            SendMessageW(self.tree, WM_SETREDRAW, Some(WPARAM(1)), None);
            let _ = InvalidateRect(Some(self.tree), None, true);
        }
        let first = unsafe {
            SendMessageW(
                self.tree,
                TVM_GETNEXTITEM,
                Some(WPARAM(TVGN_ROOT as usize)),
                None,
            )
        };
        let target = to_select.unwrap_or(HTREEITEM(first.0));
        if target.0 != 0 {
            unsafe {
                SendMessageW(
                    self.tree,
                    TVM_SELECTITEM,
                    Some(WPARAM(TVGN_CARET as usize)),
                    Some(LPARAM(target.0)),
                )
            };
        } else {
            self.show(None);
        }
    }

    fn selected_item(&self) -> Option<(HTREEITEM, usize)> {
        let h = unsafe {
            SendMessageW(
                self.tree,
                TVM_GETNEXTITEM,
                Some(WPARAM(TVGN_CARET as usize)),
                None,
            )
        };
        if h.0 == 0 {
            return None;
        }
        let mut it = TVITEMEXW {
            mask: TVIF_PARAM,
            hItem: HTREEITEM(h.0),
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                self.tree,
                TVM_GETITEMW,
                None,
                Some(LPARAM(&mut it as *mut _ as isize)),
            )
        };
        Some((HTREEITEM(h.0), it.lParam.0 as usize))
    }

    /// Fill the right side with the note at `path`.
    fn show(&mut self, path: Option<Vec<usize>>) {
        self.loading = true;
        self.clear_rows();
        self.sel = path.clone();
        let note = path.as_ref().and_then(|p| self.notes.as_ref()?.note(p));
        let kdbx = self.notes.as_ref().map(Notes::format) == Some(Format::Kdbx);
        let mut info = String::new();
        match &note {
            Some(n) => {
                set_text(self.title, &n.title);
                set_text(self.body, &n.body.replace('\r', "").replace('\n', "\r\n"));
                for (i, f) in n.fields.iter().enumerate() {
                    let i = i as u16;
                    let label = match f.key.as_str() {
                        "UserName" => "User name",
                        k => k,
                    };
                    let mut style = WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
                    if f.protected {
                        style |= ES_PASSWORD as u32;
                    }
                    let edit = unsafe {
                        CreateWindowExW(
                            WS_EX_CLIENTEDGE,
                            w!("EDIT"),
                            &HSTRING::from(&f.value),
                            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
                            0,
                            0,
                            0,
                            0,
                            Some(self.hwnd),
                            Some(HMENU((ID_FIELD + i) as usize as *mut _)),
                            Some(hinst()),
                            None,
                        )
                        .unwrap_or_default()
                    };
                    let row = FieldRow {
                        key: f.key.clone(),
                        label: child(self.hwnd, w!("STATIC"), label, 0, 0),
                        edit,
                        show: f.protected.then(|| {
                            child(self.hwnd, w!("BUTTON"), "Show", WS_TABSTOP.0, ID_SHOW + i)
                        }),
                        copy: (f.protected || f.key == "UserName").then(|| {
                            child(self.hwnd, w!("BUTTON"), "Copy", WS_TABSTOP.0, ID_COPY + i)
                        }),
                        shown: false,
                    };
                    for h in [Some(row.label), Some(row.edit), row.show, row.copy]
                        .into_iter()
                        .flatten()
                    {
                        use_font(h, self.ui_font);
                    }
                    for b in [row.show, row.copy].into_iter().flatten() {
                        dark_theme(b, self.dark);
                    }
                    edit_theme(row.edit, self.dark);
                    self.rows.push(row);
                }
                info = n.info.clone();
                if n.rich {
                    info.push_str(" · formatting and pictures are replaced if you edit the text");
                }
            }
            None => {
                set_text(self.title, "");
                set_text(self.body, "");
            }
        }
        if let Some(n) = &self.notes {
            let d = n.describe();
            info = if info.is_empty() {
                d
            } else {
                format!("{info} · {d}")
            };
        }
        set_text(self.info, &info);
        unsafe {
            let _ = EnableWindow(self.title, note.is_some());
            let _ = EnableWindow(self.body, note.is_some());
            let _ = ShowWindow(self.buttons[3], if kdbx { SW_SHOW } else { SW_HIDE });
            let _ = ShowWindow(self.buttons[1], if kdbx { SW_SHOW } else { SW_HIDE });
            set_text(self.buttons[0], if kdbx { "+ Entry" } else { "+ Note" });
        }
        self.layout();
        self.loading = false;
    }

    fn on_edit(&mut self, id: u16, ctl: HWND) {
        if self.loading {
            return;
        }
        let (Some(path), Some(notes)) = (self.sel.clone(), self.notes.as_mut()) else {
            return;
        };
        let text = get_text(ctl);
        match id {
            ID_TITLE => {
                notes.set_title(&path, &text);
                if let Some((h, i)) = self.selected_item() {
                    if let Some(it) = self.items.get_mut(i) {
                        it.title = text.clone();
                    }
                    let mut t = wide(&text);
                    let it = TVITEMEXW {
                        mask: TVIF_TEXT,
                        hItem: h,
                        pszText: windows::core::PWSTR(t.as_mut_ptr()),
                        ..Default::default()
                    };
                    unsafe {
                        SendMessageW(
                            self.tree,
                            TVM_SETITEMW,
                            None,
                            Some(LPARAM(&it as *const _ as isize)),
                        )
                    };
                }
            }
            ID_BODY => notes.set_body(&path, &text.replace("\r\n", "\n")),
            _ => {
                if let Some(r) = self.rows.get((id - ID_FIELD) as usize) {
                    notes.set_field(&path, &r.key, &text);
                }
            }
        }
        self.notify_parent();
    }

    /// Tell the app something changed (title bar asterisk).
    fn notify_parent(&self) {
        if let Ok(p) = unsafe { GetParent(self.hwnd) } {
            // EN_CHANGE from the notes window.
            let _ = unsafe {
                PostMessageW(
                    Some(p),
                    WM_COMMAND,
                    WPARAM(0x300 << 16),
                    LPARAM(self.hwnd.0 as isize),
                )
            };
        }
    }

    fn add(&mut self, group: bool) {
        let at = self.sel.clone();
        let Some(n) = self.notes.as_mut() else { return };
        if let Some(p) = n.add(at.as_deref(), group) {
            self.fill_tree(Some(&p));
            unsafe {
                let _ = SetFocus(Some(self.title));
                SendMessageW(self.title, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
            self.notify_parent();
        }
    }

    fn delete(&mut self) {
        let Some(path) = self.sel.clone() else { return };
        let Some(note) = self.notes.as_ref().and_then(|n| n.note(&path)) else {
            return;
        };
        let msg = format!(
            "Delete \"{}\"{}?",
            note.title,
            if note.group
                || self
                    .items
                    .iter()
                    .any(|i| i.path.len() > path.len() && i.path.starts_with(&path))
            {
                " and everything in it"
            } else {
                ""
            }
        );
        let r = unsafe {
            MessageBoxW(
                Some(self.hwnd),
                &HSTRING::from(msg),
                w!("fast"),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if r != IDYES {
            return;
        }
        if let Some(n) = self.notes.as_mut()
            && n.delete(&path)
        {
            // Select the previous note at the same level, or the parent.
            let mut next = path.clone();
            match next.last_mut() {
                Some(l) if *l > 0 => *l -= 1,
                _ => {
                    next.pop();
                }
            }
            self.fill_tree((!next.is_empty()).then_some(next.as_slice()));
            self.notify_parent();
        }
    }

    fn security(&mut self) {
        let Some(n) = self.notes.as_mut() else { return };
        let (Some(p), Some(v)) = (vault::provider(), n.vault_mut()) else {
            return;
        };
        if (p.security)(self.hwnd, v, self.dark) {
            n.modified = true;
            let sel = self.sel.clone();
            self.show(sel);
            self.notify_parent();
        }
    }

    fn row_button(&mut self, id: u16) {
        if (ID_SHOW..ID_SHOW + 100).contains(&id) {
            let i = (id - ID_SHOW) as usize;
            if let Some(r) = self.rows.get_mut(i) {
                r.shown = !r.shown;
                let ch = if r.shown { 0 } else { '●' as usize };
                unsafe {
                    SendMessageW(r.edit, EM_SETPASSWORDCHAR, Some(WPARAM(ch)), None);
                    let _ = InvalidateRect(Some(r.edit), None, true);
                }
                if let Some(b) = r.show {
                    set_text(b, if r.shown { "Hide" } else { "Show" });
                }
            }
        } else if (ID_COPY..ID_COPY + 100).contains(&id) {
            let i = (id - ID_COPY) as usize;
            let Some(r) = self.rows.get(i) else { return };
            let text = get_text(r.edit);
            let protected = r.show.is_some();
            if copy_text(self.hwnd, &text) && protected {
                // Clear a copied password after 30 seconds unless replaced.
                self.copied = Some(unsafe { GetClipboardSequenceNumber() });
                unsafe { SetTimer(Some(self.hwnd), TIMER_CLIPBOARD, 30_000, None) };
                set_text(
                    self.info,
                    "Password copied · the clipboard is cleared in 30 seconds",
                );
            }
        }
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Ui> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Ui;
    unsafe { p.as_mut() }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(u) = state(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    unsafe {
        match msg {
            WM_SIZE => {
                u.layout();
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(HDC(wp.0 as *mut _), &rc, u.brush);
                LRESULT(1)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let hdc = HDC(wp.0 as *mut _);
                let ctl = HWND(lp.0 as *mut _);
                let dim =
                    ctl == u.info || u.rows.iter().any(|r| r.label == ctl) || ctl == u.title_label;
                let fg = if dim {
                    let ch =
                        |s: u32| ((((u.fg >> s) & 0xff) * 6 + ((u.bg >> s) & 0xff) * 4) / 10) << s;
                    ch(16) | ch(8) | ch(0)
                } else {
                    u.fg
                };
                SetTextColor(hdc, colorref(fg));
                SetBkColor(hdc, colorref(u.bg));
                LRESULT(u.brush.0 as isize)
            }
            WM_COMMAND => {
                let id = (wp.0 & 0xffff) as u16;
                let code = (wp.0 >> 16) as u32;
                let ctl = HWND(lp.0 as *mut _);
                if code == EN_CHANGE {
                    u.on_edit(id, ctl);
                } else if code == BN_CLICKED {
                    match id {
                        ID_ADD => u.add(false),
                        ID_GROUP => u.add(true),
                        ID_DELETE => u.delete(),
                        ID_SECURITY => u.security(),
                        _ => u.row_button(id),
                    }
                }
                LRESULT(0)
            }
            WM_NOTIFY => {
                let h = &*(lp.0 as *const NMHDR);
                if h.hwndFrom == u.tree && h.code == TVN_SELCHANGEDW {
                    let nm = &*(lp.0 as *const NMTREEVIEWW);
                    let i = nm.itemNew.lParam.0 as usize;
                    let path = u.items.get(i).map(|it| it.path.clone());
                    u.show(path);
                } else if h.hwndFrom == u.tree && h.code == NM_CUSTOMDRAW {
                    return LRESULT(CDRF_DODEFAULT as isize);
                }
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_CLIPBOARD => {
                let _ = KillTimer(Some(hwnd), TIMER_CLIPBOARD);
                if u.copied == Some(GetClipboardSequenceNumber())
                    && OpenClipboard(Some(hwnd)).is_ok()
                {
                    let _ = EmptyClipboard();
                    let _ = CloseClipboard();
                }
                u.copied = None;
                let sel = u.sel.clone();
                u.show(sel);
                LRESULT(0)
            }
            // Edit menu commands from the app go to the focused field.
            WM_UNDO | EM_REDO | WM_CUT | WM_COPY | WM_PASTE | WM_CLEAR | EM_SETSEL
            | EM_REPLACESEL | EM_GETSEL => {
                let f = GetFocus();
                let target = if f.is_invalid() || GetParent(f).ok() != Some(hwnd) {
                    u.body
                } else {
                    f
                };
                let msg = if msg == EM_REDO { WM_UNDO } else { msg };
                SendMessageW(target, msg, Some(wp), Some(lp))
            }
            WM_SETFOCUS => {
                let _ = SetFocus(Some(u.tree));
                LRESULT(0)
            }
            WM_NCDESTROY => {
                let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Ui;
                if !raw.is_null() {
                    let b = Box::from_raw(raw);
                    let _ = DeleteObject(b.ui_font.into());
                    let _ = DeleteObject(b.body_font.into());
                    let _ = DeleteObject(b.brush.into());
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ---------- public API ----------

pub fn create(parent: HWND) -> HWND {
    unsafe {
        let class = w!("fast.notes");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinst(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class,
            PCWSTR::null(),
            WS_CHILD | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(hinst()),
            None,
        ) else {
            return HWND::default();
        };
        let dpi = GetDpiForWindow(hwnd).max(96);
        let uf = ui_font(dpi);
        let tree = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            WC_TREEVIEWW,
            PCWSTR::null(),
            WINDOW_STYLE(
                WS_CHILD.0
                    | WS_VISIBLE.0
                    | WS_TABSTOP.0
                    | (TVS_HASBUTTONS | TVS_LINESATROOT | TVS_SHOWSELALWAYS | TVS_FULLROWSELECT),
            ),
            0,
            0,
            0,
            0,
            Some(hwnd),
            Some(HMENU(ID_TREE as usize as *mut _)),
            Some(hinst()),
            None,
        )
        .unwrap_or_default();
        SendMessageW(
            tree,
            TVM_SETEXTENDEDSTYLE,
            Some(WPARAM(TVS_EX_DOUBLEBUFFER as usize)),
            Some(LPARAM(TVS_EX_DOUBLEBUFFER as isize)),
        );
        let edit = |text: &str, style: u32, id: u16| {
            CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                &HSTRING::from(text),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | style),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(id as usize as *mut _)),
                Some(hinst()),
                None,
            )
            .unwrap_or_default()
        };
        let title = edit("", ES_AUTOHSCROLL as u32, ID_TITLE);
        let body = edit(
            "",
            (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0,
            ID_BODY,
        );
        SendMessageW(body, EM_SETLIMITTEXT, Some(WPARAM(0)), None);
        let info = child(hwnd, w!("STATIC"), "", 0x4000 | 0x80, ID_INFO);
        let title_label = child(hwnd, w!("STATIC"), "Title", 0, 0);
        let buttons = vec![
            child(hwnd, w!("BUTTON"), "+ Entry", WS_TABSTOP.0, ID_ADD),
            child(hwnd, w!("BUTTON"), "+ Group", WS_TABSTOP.0, ID_GROUP),
            child(hwnd, w!("BUTTON"), "Delete", WS_TABSTOP.0, ID_DELETE),
            child(hwnd, w!("BUTTON"), "Security…", WS_TABSTOP.0, ID_SECURITY),
        ];
        for h in [tree, title, info, title_label]
            .into_iter()
            .chain(buttons.iter().copied())
        {
            use_font(h, uf);
        }
        let mut u = Box::new(Ui {
            hwnd,
            tree,
            title_label,
            title,
            body,
            info,
            buttons,
            rows: Vec::new(),
            notes: None,
            items: Vec::new(),
            sel: None,
            loading: false,
            ui_font: uf,
            body_font: HFONT::default(),
            family: "Consolas".into(),
            size_px: 15,
            fg: 0,
            bg: 0xffffff,
            dark: false,
            brush: HBRUSH::default(),
            copied: None,
        });
        u.make_body_font();
        u.apply_colors();
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(u) as isize);
        hwnd
    }
}

pub fn load(hwnd: HWND, notes: Notes) {
    if let Some(u) = state(hwnd) {
        u.notes = Some(notes);
        u.sel = None;
        u.fill_tree(None);
    }
}

pub fn notes(hwnd: HWND) -> Option<&'static Notes> {
    state(hwnd)?.notes.as_ref()
}

pub fn notes_mut(hwnd: HWND) -> Option<&'static mut Notes> {
    state(hwnd)?.notes.as_mut()
}

pub fn save(hwnd: HWND) -> Result<Vec<u8>, String> {
    state(hwnd)
        .and_then(|u| u.notes.as_ref())
        .ok_or_else(|| "Nothing to save.".to_string())?
        .save()
}

pub fn modified(hwnd: HWND) -> bool {
    state(hwnd)
        .and_then(|u| u.notes.as_ref())
        .is_some_and(|n| n.modified)
}

pub fn set_modified(hwnd: HWND, on: bool) {
    if let Some(n) = state(hwnd).and_then(|u| u.notes.as_mut()) {
        n.modified = on;
    }
}

/// The editor's font for note text: family and size in pixels at 96 DPI.
pub fn set_font(hwnd: HWND, family: &str, size_px: i32) {
    if let Some(u) = state(hwnd) {
        u.family = family.into();
        u.size_px = size_px.max(6);
        u.make_body_font();
        u.layout();
    }
}

pub fn set_colors(hwnd: HWND, fg: u32, bg: u32, dark: bool) {
    if let Some(u) = state(hwnd) {
        (u.fg, u.bg, u.dark) = (fg, bg, dark);
        u.apply_colors();
    }
}

/// Status bar text: the selected note and the format.
pub fn status(hwnd: HWND) -> Option<String> {
    let u = state(hwnd)?;
    let n = u.notes.as_ref()?;
    Some(format!("{} notes · {}", u.items.len(), n.describe()))
}

// ---------- dialogs ----------

pub enum Row {
    Text(&'static str, String),
    Password(&'static str),
    Combo(&'static str, Vec<&'static str>, usize),
    Note(String),
    /// A file path with a "…" button; the file need not exist.
    File(&'static str, String),
}

/// Control id of the "…" button of row `i`: `BROWSE + i` (the field is
/// `100 + i`).
const BROWSE: i32 = 600;

/// The Open dialog for a file row; a name that does not exist is allowed.
fn browse(owner: HWND, current: &str) -> Option<String> {
    let mut buf = vec![0u16; 4096];
    for (d, s) in buf.iter_mut().zip(current.encode_utf16().take(4095)) {
        *d = s;
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: w!("Key files (*.keyx;*.key)\0*.keyx;*.key\0All files (*.*)\0*.*\0\0"),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        Flags: OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    unsafe { GetOpenFileNameW(&mut ofn) }.as_bool().then(|| {
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    })
}

struct Form {
    done: Option<bool>,
    controls: Vec<HWND>,
    brush: HBRUSH,
    fg: u32,
    bg: u32,
}

extern "system" fn form_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let f = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Form).as_mut() };
    let Some(f) = f else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    unsafe {
        match msg {
            WM_COMMAND => {
                match (wp.0 & 0xffff) as i32 {
                    1 => f.done = Some(true),
                    2 => f.done = Some(false),
                    // The "…" button of a file row: its field is 500 less.
                    id @ BROWSE..=0x7ff => {
                        let edit = GetDlgItem(Some(hwnd), id - (BROWSE - 100)).unwrap_or_default();
                        if let Some(p) = browse(hwnd, &get_text(edit)) {
                            set_text(edit, &p);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                f.done = Some(false);
                LRESULT(0)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wp.0 as *mut _);
                SetTextColor(hdc, colorref(f.fg));
                SetBkColor(hdc, colorref(f.bg));
                LRESULT(f.brush.0 as isize)
            }
            WM_ERASEBKGND => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(HDC(wp.0 as *mut _), &rc, f.brush);
                LRESULT(1)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// A small modal form; the values in row order (combos: the index).
pub fn form(owner: HWND, title: &str, rows: &[Row], dark: bool) -> Option<Zeroizing<Vec<String>>> {
    unsafe {
        let class = w!("fast.notes.form");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(form_proc),
            hInstance: hinst(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let s = |v: i32| v * dpi / 96;
        let (fg, bg) = if dark {
            (0xe0e0e0, 0x202020)
        } else {
            (0x000000, 0xf3f3f3)
        };
        let width = s(420);
        let row_h = s(26);
        let gap = s(8);
        let pad = s(14);
        let label_w = s(150);
        let note_h = |t: &str| s(18) * (t.len() as i32 / 58 + 1 + t.matches('\n').count() as i32);
        let body_h: i32 = rows
            .iter()
            .map(|r| match r {
                Row::Note(t) => note_h(t) + gap,
                _ => row_h + gap,
            })
            .sum();
        let client_h = pad + body_h + gap + row_h + pad;
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: client_h,
        };
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WS_EX_DLGMODALFRAME, dpi as u32);
        let mut orc = RECT::default();
        let _ = GetWindowRect(owner, &mut orc);
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let x = orc.left + ((orc.right - orc.left) - w) / 2;
        let y = orc.top + ((orc.bottom - orc.top) - h) / 3;
        let Ok(dlg) = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            class,
            &HSTRING::from(title),
            style,
            x,
            y,
            w,
            h,
            Some(owner),
            None,
            Some(hinst()),
            None,
        ) else {
            return None;
        };
        dark_frame(dlg, dark);
        let font = ui_font(dpi as u32);
        let mut f = Box::new(Form {
            done: None,
            controls: Vec::new(),
            brush: CreateSolidBrush(colorref(bg)),
            fg,
            bg,
        });
        let mk = |class: PCWSTR,
                  text: &str,
                  style: u32,
                  ex: WINDOW_EX_STYLE,
                  id: i32,
                  x: i32,
                  y: i32,
                  w: i32,
                  h: i32| {
            let c = CreateWindowExW(
                ex,
                class,
                &HSTRING::from(text),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
                x,
                y,
                w,
                h,
                Some(dlg),
                Some(HMENU(id as usize as *mut _)),
                Some(hinst()),
                None,
            )
            .unwrap_or_default();
            use_font(c, font);
            c
        };
        let mut y = pad;
        let field_x = pad + label_w;
        let field_w = width - field_x - pad;
        let mut first: Option<HWND> = None;
        for (i, r) in rows.iter().enumerate() {
            let id = 100 + i as i32;
            match r {
                Row::Note(t) => {
                    let hgt = note_h(t);
                    mk(
                        w!("STATIC"),
                        t,
                        0x80,
                        WINDOW_EX_STYLE::default(),
                        id,
                        pad,
                        y,
                        width - 2 * pad,
                        hgt,
                    );
                    f.controls.push(HWND::default());
                    y += hgt + gap;
                    continue;
                }
                Row::Text(l, _) | Row::Password(l) | Row::Combo(l, _, _) | Row::File(l, _) => {
                    mk(
                        w!("STATIC"),
                        l,
                        0,
                        WINDOW_EX_STYLE::default(),
                        0,
                        pad,
                        y + s(4),
                        label_w,
                        row_h,
                    );
                }
            }
            let c = match r {
                Row::Text(_, v) => mk(
                    w!("EDIT"),
                    v,
                    WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
                    WS_EX_CLIENTEDGE,
                    id,
                    field_x,
                    y,
                    field_w,
                    row_h,
                ),
                Row::File(_, v) => {
                    let bw = s(30);
                    let e = mk(
                        w!("EDIT"),
                        v,
                        WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
                        WS_EX_CLIENTEDGE,
                        id,
                        field_x,
                        y,
                        field_w - bw - s(4),
                        row_h,
                    );
                    let b = mk(
                        w!("BUTTON"),
                        "…",
                        WS_TABSTOP.0,
                        WINDOW_EX_STYLE::default(),
                        BROWSE + i as i32,
                        field_x + field_w - bw,
                        y,
                        bw,
                        row_h,
                    );
                    dark_theme(b, dark);
                    e
                }
                Row::Password(_) => mk(
                    w!("EDIT"),
                    "",
                    WS_TABSTOP.0 | (ES_AUTOHSCROLL | ES_PASSWORD) as u32,
                    WS_EX_CLIENTEDGE,
                    id,
                    field_x,
                    y,
                    field_w,
                    row_h,
                ),
                Row::Combo(_, opts, sel) => {
                    let c = mk(
                        WC_COMBOBOXW,
                        "",
                        WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32,
                        WINDOW_EX_STYLE::default(),
                        id,
                        field_x,
                        y,
                        field_w,
                        s(200),
                    );
                    for o in opts {
                        let t = wide(o);
                        SendMessageW(c, CB_ADDSTRING, None, Some(LPARAM(t.as_ptr() as isize)));
                    }
                    SendMessageW(c, CB_SETCURSEL, Some(WPARAM(*sel)), None);
                    dark_theme(c, dark);
                    if dark {
                        let _ = SetWindowTheme(c, w!("DarkMode_CFD"), PCWSTR::null());
                    }
                    c
                }
                Row::Note(_) => unreachable!(),
            };
            if first.is_none() {
                first = Some(c);
            }
            if !matches!(r, Row::Combo(..)) {
                edit_theme(c, dark);
            }
            f.controls.push(c);
            y += row_h + gap;
        }
        y += gap;
        let bw = s(88);
        let ok = mk(
            w!("BUTTON"),
            "OK",
            WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
            WINDOW_EX_STYLE::default(),
            1,
            width - pad - 2 * bw - s(8),
            y,
            bw,
            row_h,
        );
        let cancel = mk(
            w!("BUTTON"),
            "Cancel",
            WS_TABSTOP.0,
            WINDOW_EX_STYLE::default(),
            2,
            width - pad - bw,
            y,
            bw,
            row_h,
        );
        dark_theme(ok, dark);
        dark_theme(cancel, dark);
        let fp = Box::into_raw(f);
        SetWindowLongPtrW(dlg, GWLP_USERDATA, fp as isize);
        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(dlg, SW_SHOW);
        if let Some(c) = first {
            let _ = SetFocus(Some(c));
        }
        let mut msg = MSG::default();
        while (*fp).done.is_none() {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                (*fp).done = Some(false);
                break;
            }
            if !IsDialogMessageW(dlg, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let ok = (*fp).done == Some(true);
        let values: Zeroizing<Vec<String>> = Zeroizing::new(
            rows.iter()
                .zip((*fp).controls.iter())
                .map(|(r, &c)| match r {
                    Row::Combo(..) => SendMessageW(c, CB_GETCURSEL, None, None).0.to_string(),
                    Row::Note(_) => String::new(),
                    _ => get_text(c),
                })
                .collect(),
        );
        // Overwrite the password fields' own buffers in place before the
        // controls free them.
        for (r, &c) in rows.iter().zip((*fp).controls.iter()) {
            if matches!(r, Row::Password(_)) {
                let n = GetWindowTextLengthW(c).max(0) as usize;
                set_text(c, &" ".repeat(n));
                set_text(c, "");
            }
        }
        let _ = EnableWindow(owner, true);
        let _ = DestroyWindow(dlg);
        let f = Box::from_raw(fp);
        let _ = DeleteObject(f.brush.into());
        let _ = DeleteObject(font.into());
        let _ = SetForegroundWindow(owner);
        ok.then_some(values)
    }
}

/// The password of a protected CherryTree document.
pub fn ask_ct_password(
    owner: HWND,
    file: &str,
    retry: bool,
    dark: bool,
) -> Option<Zeroizing<String>> {
    let note = if retry {
        format!("Wrong password for {file}. Try again.")
    } else {
        format!("{file} is a CherryTree document with a password.")
    };
    form(
        owner,
        "Open document",
        &[Row::Note(note), Row::Password("Password")],
        dark,
    )
    .map(|v| Zeroizing::new(v[1].clone()))
}

/// A new password for a CherryTree document saved with one.
pub fn new_ct_password(owner: HWND, dark: bool) -> Option<Zeroizing<String>> {
    loop {
        let v = form(
            owner,
            "Document password",
            &[
                Row::Note(
                    "This format keeps the document in a 7-Zip archive with a password.".into(),
                ),
                Row::Password("Password"),
                Row::Password("Repeat password"),
            ],
            dark,
        )?;
        if v[1].is_empty() || v[1] != v[2] {
            message(owner, "The passwords are empty or do not match.");
            continue;
        }
        return Some(Zeroizing::new(v[1].clone()));
    }
}

/// File → New in notes mode: a CherryTree document, or (fast Pro) a
/// KeePass database.
pub fn new_document(owner: HWND, dark: bool) -> Option<Notes> {
    let keepass = vault::provider();
    let mut kinds = vec![
        "CherryTree document (.ctd)",
        "CherryTree SQLite document (.ctb)",
        "CherryTree document with a password (.ctz)",
        "CherryTree SQLite with a password (.ctx)",
    ];
    if keepass.is_some() {
        kinds.push("KeePass database (.kdbx)");
    }
    loop {
        let v = form(
            owner,
            "New notes",
            &[
                Row::Combo("Kind", kinds.clone(), 0),
                Row::Password("Password"),
                Row::Password("Repeat password"),
                Row::Note(
                    "A password only for .ctz and .ctx. A KeePass database asks for its \
                     name and key next."
                        .into(),
                ),
            ],
            dark,
        )?;
        let kind = match v[0].as_str() {
            "1" => Kind::Ctb,
            "2" => Kind::Ctz,
            "3" => Kind::Ctx,
            "4" => Kind::Kdbx,
            _ => Kind::Ctd,
        };
        if kind == Kind::Kdbx {
            let p = keepass?;
            return (p.create)(owner, dark).map(|db| Notes::from_vault(db, true));
        }
        if v[1] != v[2] {
            message(owner, "The passwords do not match.");
            continue;
        }
        if kind.protected() && v[1].is_empty() {
            message(owner, "This format needs a password.");
            continue;
        }
        let pw = kind.protected().then(|| v[1].as_str());
        return Some(Notes::new_ct(kind, pw));
    }
}

/// A warning over `owner`.
pub fn message(owner: HWND, text: &str) {
    unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            w!("fast"),
            MB_OK | MB_ICONWARNING,
        );
    }
}
