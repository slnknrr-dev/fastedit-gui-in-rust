// SPDX-License-Identifier: AGPL-3.0-or-later
//! Small modal dialogs built from plain Win32 controls: Colors and Go To.

use std::cell::{Cell, RefCell};

use fast_core::{Corners, FrameColor, Rgb, Settings, Theme};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetActiveWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::{app, theme, wide};

// ---------- form runtime ----------

trait Form {
    fn build(&mut self, b: &Builder);
    /// `Some(true)`: close with OK, `Some(false)`: close with Cancel.
    fn command(&mut self, hwnd: HWND, id: i32, code: u32) -> Option<bool>;
}

thread_local! {
    static FORM: RefCell<Option<Box<dyn Form>>> = RefCell::new(None);
    static RESULT: Cell<Option<bool>> = const { Cell::new(None) };
    /// Colors of owner-drawn swatch buttons, by control id (COLORREF, or u32::MAX: disabled).
    static SWATCH: RefCell<Vec<(i32, u32)>> = const { RefCell::new(Vec::new()) };
    /// Dark theme for the open form: (dark, background brush, edit brush).
    static DARK: Cell<(bool, usize, usize)> = const { Cell::new((false, 0, 0)) };
}

struct Builder {
    hwnd: HWND,
    dpi: i32,
    font: HFONT,
    hinst: HINSTANCE,
}

impl Builder {
    fn sc(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    fn ctl(
        &self,
        class: PCWSTR,
        text: &str,
        style: WINDOW_STYLE,
        r: (i32, i32, i32, i32),
        id: i32,
    ) -> HWND {
        unsafe {
            let h = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | style,
                self.sc(r.0),
                self.sc(r.1),
                self.sc(r.2),
                self.sc(r.3),
                Some(self.hwnd),
                Some(HMENU(id as isize as _)),
                Some(self.hinst),
                None,
            )
            .unwrap_or_default();
            SendMessageW(
                h,
                WM_SETFONT,
                Some(WPARAM(self.font.0 as usize)),
                Some(LPARAM(1)),
            );
            h
        }
    }

    fn label(&self, text: &str, r: (i32, i32, i32, i32), id: i32) -> HWND {
        self.ctl(w!("STATIC"), text, WINDOW_STYLE::default(), r, id)
    }

    fn group(&self, text: &str, r: (i32, i32, i32, i32)) {
        let h = self.ctl(w!("BUTTON"), text, WINDOW_STYLE(BS_GROUPBOX as u32), r, -1);
        classic_if_dark(h);
    }

    fn button(&self, text: &str, r: (i32, i32, i32, i32), id: i32, default: bool) -> HWND {
        let kind = if default {
            BS_DEFPUSHBUTTON
        } else {
            BS_PUSHBUTTON
        };
        let h = self.ctl(
            w!("BUTTON"),
            text,
            WS_TABSTOP | WINDOW_STYLE(kind as u32),
            r,
            id,
        );
        let (dark, _, _) = DARK.get();
        if dark {
            theme::allow_dark_control(h, true);
            theme::apply_control(h, true);
        }
        h
    }

    fn radio(&self, text: &str, r: (i32, i32, i32, i32), id: i32, first: bool) -> HWND {
        let mut st = WINDOW_STYLE(BS_RADIOBUTTON as u32);
        if first {
            st |= WS_GROUP | WS_TABSTOP;
        }
        let h = self.ctl(w!("BUTTON"), text, st, r, id);
        classic_if_dark(h);
        h
    }

    fn swatch(&self, r: (i32, i32, i32, i32), id: i32) -> HWND {
        self.ctl(
            w!("BUTTON"),
            "",
            WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            r,
            id,
        )
    }

    fn edit(&self, text: &str, r: (i32, i32, i32, i32), id: i32, extra: u32) -> HWND {
        unsafe {
            let h = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32 | extra),
                self.sc(r.0),
                self.sc(r.1),
                self.sc(r.2),
                self.sc(r.3),
                Some(self.hwnd),
                Some(HMENU(id as isize as _)),
                Some(self.hinst),
                None,
            )
            .unwrap_or_default();
            SendMessageW(
                h,
                WM_SETFONT,
                Some(WPARAM(self.font.0 as usize)),
                Some(LPARAM(1)),
            );
            if DARK.get().0 {
                let _ = SetWindowTheme(h, w!("DarkMode_CFD"), None);
            }
            h
        }
    }

    fn combo(&self, items: &[&str], r: (i32, i32, i32, i32), id: i32) -> HWND {
        let h = self.ctl(
            w!("COMBOBOX"),
            "",
            WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            r,
            id,
        );
        for it in items {
            let w = wide(it);
            unsafe { SendMessageW(h, CB_ADDSTRING, None, Some(LPARAM(w.as_ptr() as isize))) };
        }
        if DARK.get().0 {
            theme::allow_dark_control(h, true);
            let _ = unsafe { SetWindowTheme(h, w!("DarkMode_CFD"), None) };
        }
        h
    }
}

/// Radio buttons and group boxes ignore text colors while themed; in the dark
/// theme they are drawn classic, which follows WM_CTLCOLORSTATIC.
fn classic_if_dark(h: HWND) {
    if DARK.get().0 {
        let _ = unsafe { SetWindowTheme(h, w!(""), w!("")) };
    }
}

fn item(hwnd: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(hwnd), id).unwrap_or_default() }
}

fn set_check(hwnd: HWND, id: i32, on: bool) {
    let v = if on { BST_CHECKED.0 } else { BST_UNCHECKED.0 };
    unsafe { SendMessageW(item(hwnd, id), BM_SETCHECK, Some(WPARAM(v as usize)), None) };
}

fn enable(hwnd: HWND, id: i32, on: bool) {
    let _ = unsafe { EnableWindow(item(hwnd, id), on) };
}

fn text_of(h: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(h, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

fn set_swatches(list: Vec<(i32, u32)>, hwnd: HWND) {
    SWATCH.with(|s| *s.borrow_mut() = list.clone());
    for (id, _) in list {
        let _ = unsafe { InvalidateRect(Some(item(hwnd, id)), None, true) };
    }
}

fn draw_swatch(d: &DRAWITEMSTRUCT) {
    let color = SWATCH.with(|s| {
        s.borrow()
            .iter()
            .find(|x| x.0 == d.CtlID as i32)
            .map(|x| x.1)
    });
    let Some(color) = color else { return };
    unsafe {
        let mut r = d.rcItem;
        let (dark, dark_bg, _) = DARK.get();
        let face = if dark {
            HBRUSH(dark_bg as _)
        } else {
            GetSysColorBrush(COLOR_BTNFACE)
        };
        FillRect(d.hDC, &r, face);
        let _ = InflateRect(&mut r, -3, -3);
        if color == u32::MAX || (d.itemState.0 & ODS_DISABLED.0) != 0 {
            let _ = FrameRect(d.hDC, &r, GetSysColorBrush(COLOR_GRAYTEXT));
        } else {
            let b = CreateSolidBrush(COLORREF(color));
            FillRect(d.hDC, &r, b);
            let _ = DeleteObject(b.into());
            let _ = FrameRect(d.hDC, &r, GetSysColorBrush(COLOR_WINDOWTEXT));
        }
        if (d.itemState.0 & ODS_FOCUS.0) != 0 {
            let mut f = d.rcItem;
            let _ = InflateRect(&mut f, -1, -1);
            let _ = DrawFocusRect(d.hDC, &f);
        }
    }
}

extern "system" fn form_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => {
                let id = (wp.0 & 0xffff) as i32;
                let code = ((wp.0 >> 16) & 0xffff) as u32;
                let r = FORM.with(|f| {
                    f.try_borrow_mut()
                        .ok()
                        .and_then(|mut g| g.as_mut().and_then(|f| f.command(hwnd, id, code)))
                });
                if let Some(ok) = r {
                    RESULT.set(Some(ok));
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
            | WM_CTLCOLORDLG
                if DARK.get().0 =>
            {
                let (_, bg, edit) = DARK.get();
                let hdc = HDC(wp.0 as _);
                SetTextColor(hdc, COLORREF(0x00e0e0e0));
                let is_edit = msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORLISTBOX;
                SetBkColor(hdc, COLORREF(if is_edit { 0x002b2b2b } else { 0x00202020 }));
                LRESULT(if is_edit { edit } else { bg } as isize)
            }
            WM_ERASEBKGND if DARK.get().0 => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(HDC(wp.0 as _), &rc, HBRUSH(DARK.get().1 as _));
                LRESULT(1)
            }
            WM_DRAWITEM => {
                draw_swatch(&*(lp.0 as *const DRAWITEMSTRUCT));
                LRESULT(1)
            }
            WM_CLOSE => {
                RESULT.set(Some(false));
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Run a form modally over `owner`. Returns the form and whether OK was pressed.
fn run(owner: HWND, title: &str, size: (i32, i32), form: Box<dyn Form>) -> bool {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.form");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(form_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let dpi = GetDpiForWindow(owner).max(96) as i32;
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT;
        let mut r = RECT {
            left: 0,
            top: 0,
            right: size.0 * dpi / 96,
            bottom: size.1 * dpi / 96,
        };
        let _ = AdjustWindowRectEx(&mut r, style, false, ex);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut o = RECT::default();
        let _ = GetWindowRect(owner, &mut o);
        let x = o.left + ((o.right - o.left) - w) / 2;
        let y = o.top + ((o.bottom - o.top) - h) / 3;
        let Ok(hwnd) = CreateWindowExW(
            ex,
            class,
            &HSTRING::from(title),
            style,
            x,
            y,
            w,
            h,
            Some(owner),
            None,
            Some(hinst),
            None,
        ) else {
            return false;
        };
        theme::apply_remembered(hwnd);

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
        let dark = theme::remembered_dark();
        DARK.set((
            dark,
            CreateSolidBrush(COLORREF(0x00202020)).0 as usize,
            CreateSolidBrush(COLORREF(0x002b2b2b)).0 as usize,
        ));
        if dark {
            theme::allow_dark_control(hwnd, true);
        }
        let b = Builder {
            hwnd,
            dpi,
            font,
            hinst,
        };
        let mut form = form;
        form.build(&b);
        FORM.with(|f| *f.borrow_mut() = Some(form));
        RESULT.set(None);

        let _ = EnableWindow(owner, false);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let mut msg = MSG::default();
        while RESULT.get().is_none() {
            if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                RESULT.set(Some(false));
                break;
            }
            if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = EnableWindow(owner, true);
        let _ = SetActiveWindow(owner);
        let _ = DestroyWindow(hwnd);
        let _ = DeleteObject(font.into());
        let (_, b1, b2) = DARK.replace((false, 0, 0));
        let _ = DeleteObject(HGDIOBJ(b1 as _));
        let _ = DeleteObject(HGDIOBJ(b2 as _));
        SWATCH.with(|s| s.borrow_mut().clear());
        FORM.with(|f| f.borrow_mut().take());
        RESULT.get().unwrap_or(false)
    }
}

// ---------- Colors ----------

mod cid {
    pub const PRESET: i32 = 10;
    pub const THEME_SYSTEM: i32 = 20;
    pub const THEME_LIGHT: i32 = 21;
    pub const THEME_DARK: i32 = 22;
    pub const FG: i32 = 30;
    pub const FG_DEFAULT: i32 = 31;
    pub const BG: i32 = 32;
    pub const BG_DEFAULT: i32 = 33;
    pub const SEL: i32 = 34;
    pub const SEL_DEFAULT: i32 = 35;
    pub const CAP_SYSTEM: i32 = 40;
    pub const CAP_ACCENT: i32 = 41;
    pub const CAP_CUSTOM: i32 = 42;
    pub const CAP_COLOR: i32 = 43;
    pub const CAP_TEXT: i32 = 44;
    pub const CAP_TEXT_DEFAULT: i32 = 45;
    pub const BOR_SYSTEM: i32 = 50;
    pub const BOR_ACCENT: i32 = 51;
    pub const BOR_CUSTOM: i32 = 52;
    pub const BOR_NONE: i32 = 53;
    pub const BOR_COLOR: i32 = 54;
    pub const CORNERS_SQUARE: i32 = 60;
    pub const CORNERS_ROUND: i32 = 61;
    pub const CMD: i32 = 70;
    pub const COPY: i32 = 71;
    pub const NOTE: i32 = 72;
}

const PRESETS: [&str; 4] = ["Windows", "Sea wave", "Night", "High contrast"];

fn preset(s: &mut Settings, i: usize) {
    let c = |v: u32| Some(Rgb(v));
    let f = |v: u32| FrameColor::Rgb(Rgb(v));
    s.corners = Corners::Square;
    let (th, fg, bg, cap, text, bor) = match i {
        1 => (
            Theme::Light,
            c(0x0b3b3b),
            c(0xf4fbfa),
            f(0x008b8b),
            c(0xffffff),
            f(0x008b8b),
        ),
        2 => (
            Theme::Dark,
            c(0xd4d4d4),
            c(0x1e1e1e),
            f(0x1f1f1f),
            c(0xcccccc),
            f(0x3c3c3c),
        ),
        3 => (
            Theme::Dark,
            c(0xffffff),
            c(0x000000),
            f(0x000000),
            c(0xffff00),
            f(0xffffff),
        ),
        _ => (
            Theme::System,
            None,
            None,
            FrameColor::System,
            None,
            FrameColor::System,
        ),
    };
    (s.theme, s.fg, s.bg, s.caption, s.caption_text, s.border) = (th, fg, bg, cap, text, bor);
}

pub fn windows_11() -> bool {
    let mut v = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    unsafe { GetVersionExW(&mut v) }.is_ok() && v.dwMajorVersion >= 10 && v.dwBuildNumber >= 22000
}

struct Colors {
    s: Settings,
    win11: bool,
    cap_custom: Rgb,
    bor_custom: Rgb,
    custom: [COLORREF; 16],
    saves_config: bool,
}

impl Colors {
    fn pick(&mut self, hwnd: HWND, initial: Rgb) -> Option<Rgb> {
        let mut cc = CHOOSECOLORW {
            lStructSize: size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: hwnd,
            rgbResult: COLORREF(initial.colorref()),
            lpCustColors: self.custom.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN | CC_ENABLEHOOK,
            lpfnHook: Some(color_hook),
            ..Default::default()
        };
        if !unsafe { ChooseColorW(&mut cc) }.as_bool() {
            return None;
        }
        let c = cc.rgbResult.0;
        Some(Rgb(((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)))
    }

    fn sync(&self, hwnd: HWND) {
        let s = &self.s;
        set_check(hwnd, cid::THEME_SYSTEM, s.theme == Theme::System);
        set_check(hwnd, cid::THEME_LIGHT, s.theme == Theme::Light);
        set_check(hwnd, cid::THEME_DARK, s.theme == Theme::Dark);
        set_check(
            hwnd,
            cid::CAP_SYSTEM,
            matches!(s.caption, FrameColor::System | FrameColor::None),
        );
        set_check(hwnd, cid::CAP_ACCENT, s.caption == FrameColor::Accent);
        set_check(
            hwnd,
            cid::CAP_CUSTOM,
            matches!(s.caption, FrameColor::Rgb(_)),
        );
        set_check(hwnd, cid::BOR_SYSTEM, s.border == FrameColor::System);
        set_check(hwnd, cid::BOR_ACCENT, s.border == FrameColor::Accent);
        set_check(
            hwnd,
            cid::BOR_CUSTOM,
            matches!(s.border, FrameColor::Rgb(_)),
        );
        set_check(hwnd, cid::BOR_NONE, s.border == FrameColor::None);
        set_check(hwnd, cid::CORNERS_SQUARE, s.corners == Corners::Square);
        set_check(hwnd, cid::CORNERS_ROUND, s.corners == Corners::Round);
        for id in [
            cid::CAP_SYSTEM,
            cid::CAP_ACCENT,
            cid::CAP_CUSTOM,
            cid::CAP_TEXT,
            cid::CAP_TEXT_DEFAULT,
            cid::BOR_SYSTEM,
            cid::BOR_ACCENT,
            cid::BOR_CUSTOM,
            cid::BOR_NONE,
            cid::CORNERS_SQUARE,
            cid::CORNERS_ROUND,
        ] {
            enable(hwnd, id, self.win11);
        }
        enable(
            hwnd,
            cid::CAP_COLOR,
            self.win11 && matches!(s.caption, FrameColor::Rgb(_)),
        );
        enable(
            hwnd,
            cid::BOR_COLOR,
            self.win11 && matches!(s.border, FrameColor::Rgb(_)),
        );
        enable(hwnd, cid::FG_DEFAULT, s.fg.is_some());
        enable(hwnd, cid::BG_DEFAULT, s.bg.is_some());
        enable(hwnd, cid::SEL_DEFAULT, s.selection.is_some());

        let dark = theme::is_dark(s.theme);
        let (fg, bg) = theme::editor_colors(s, dark);
        let cap = match s.caption {
            FrameColor::Rgb(c) => c,
            _ => self.cap_custom,
        };
        let bor = match s.border {
            FrameColor::Rgb(c) => c,
            _ => self.bor_custom,
        };
        let text = s
            .caption_text
            .map_or(if dark { 0xffffff } else { 0x000000 }, |c| c.0);
        set_swatches(
            vec![
                (cid::FG, fg.0),
                (cid::BG, bg.0),
                (
                    cid::SEL,
                    s.selection
                        .map_or(if dark { 0x784f26 } else { 0xffd6ad }, |c| c.colorref()),
                ),
                (cid::CAP_COLOR, cap.colorref()),
                (cid::CAP_TEXT, Rgb(text).colorref()),
                (cid::BOR_COLOR, bor.colorref()),
            ],
            hwnd,
        );
        if !self.saves_config {
            let _ = unsafe {
                SetWindowTextW(
                    item(hwnd, cid::CMD),
                    &HSTRING::from(fast_core::command_line(s)),
                )
            };
        }
    }
}

impl Form for Colors {
    fn build(&mut self, b: &Builder) {
        b.label("&Preset:", (12, 15, 80, 20), -1);
        let combo = b.combo(&PRESETS, (100, 12, 200, 200), cid::PRESET);
        unsafe { SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(usize::MAX)), None) };

        b.group("Theme", (12, 44, 446, 52));
        b.radio(
            "Follow &Windows",
            (24, 66, 140, 20),
            cid::THEME_SYSTEM,
            true,
        );
        b.radio("&Light", (170, 66, 90, 20), cid::THEME_LIGHT, false);
        b.radio("&Dark", (270, 66, 90, 20), cid::THEME_DARK, false);

        b.group("Editor", (12, 104, 446, 114));
        b.label("&Text", (24, 129, 90, 20), -1);
        b.swatch((120, 124, 60, 24), cid::FG);
        b.button("Default", (190, 124, 75, 24), cid::FG_DEFAULT, false);
        b.label("&Background", (24, 159, 90, 20), -1);
        b.swatch((120, 154, 60, 24), cid::BG);
        b.button("Default", (190, 154, 75, 24), cid::BG_DEFAULT, false);
        b.label("&Selection", (24, 189, 90, 20), -1);
        b.swatch((120, 184, 60, 24), cid::SEL);
        b.button("Default", (190, 184, 75, 24), cid::SEL_DEFAULT, false);

        b.group("Window frame", (12, 226, 446, 166));
        b.label("Title &bar", (24, 251, 90, 20), -1);
        b.radio("Windows", (120, 248, 75, 22), cid::CAP_SYSTEM, true);
        b.radio("Accent", (198, 248, 65, 22), cid::CAP_ACCENT, false);
        b.radio("Custom", (266, 248, 70, 22), cid::CAP_CUSTOM, false);
        b.swatch((400, 246, 48, 24), cid::CAP_COLOR);
        b.label("Title te&xt", (24, 281, 90, 20), -1);
        b.swatch((120, 276, 60, 24), cid::CAP_TEXT);
        b.button("Default", (190, 276, 75, 24), cid::CAP_TEXT_DEFAULT, false);
        b.label("B&order", (24, 311, 90, 20), -1);
        b.radio("Windows", (120, 308, 75, 22), cid::BOR_SYSTEM, true);
        b.radio("Accent", (198, 308, 65, 22), cid::BOR_ACCENT, false);
        b.radio("Custom", (266, 308, 70, 22), cid::BOR_CUSTOM, false);
        b.radio("None", (338, 308, 55, 22), cid::BOR_NONE, false);
        b.swatch((400, 306, 48, 24), cid::BOR_COLOR);
        b.label("&Corners", (24, 341, 90, 20), -1);
        b.radio("Square", (120, 338, 75, 22), cid::CORNERS_SQUARE, true);
        b.radio("Round", (198, 338, 75, 22), cid::CORNERS_ROUND, false);
        let note = if self.win11 {
            "Set through the Windows 11 window manager (DWM)."
        } else {
            "Windows 10 allows only a light or dark title bar. Title bar, text and border colors need Windows 11."
        };
        b.label(note, (24, 364, 424, 26), cid::NOTE);

        if self.saves_config {
            let path = app::config_path()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            b.label(
                &format!("OK saves these colors to {path}."),
                (12, 404, 446, 40),
                -1,
            );
        } else {
            b.label(
                "Not saved: this profile keeps nothing between runs. The same window next time:",
                (12, 404, 446, 20),
                -1,
            );
            b.edit("", (12, 426, 360, 24), cid::CMD, ES_READONLY as u32);
            b.button("Co&py", (380, 426, 78, 24), cid::COPY, false);
        }
        b.button("OK", (290, 470, 80, 26), IDOK.0, true);
        b.button("Cancel", (378, 470, 80, 26), IDCANCEL.0, false);
        self.sync(b.hwnd);
    }

    fn command(&mut self, hwnd: HWND, id: i32, code: u32) -> Option<bool> {
        let s = &mut self.s;
        let clicked = code == BN_CLICKED;
        match id {
            x if x == IDOK.0 => return Some(true),
            x if x == IDCANCEL.0 => return Some(false),
            cid::PRESET if code == CBN_SELCHANGE => {
                let i =
                    unsafe { SendMessageW(item(hwnd, cid::PRESET), CB_GETCURSEL, None, None).0 };
                if i >= 0 {
                    preset(s, i as usize);
                }
            }
            cid::THEME_SYSTEM if clicked => s.theme = Theme::System,
            cid::THEME_LIGHT if clicked => s.theme = Theme::Light,
            cid::THEME_DARK if clicked => s.theme = Theme::Dark,
            cid::FG_DEFAULT if clicked => s.fg = None,
            cid::BG_DEFAULT if clicked => s.bg = None,
            cid::SEL_DEFAULT if clicked => s.selection = None,
            cid::CAP_SYSTEM if clicked => s.caption = FrameColor::System,
            cid::CAP_ACCENT if clicked => s.caption = FrameColor::Accent,
            cid::CAP_CUSTOM if clicked => s.caption = FrameColor::Rgb(self.cap_custom),
            cid::CAP_TEXT_DEFAULT if clicked => s.caption_text = None,
            cid::BOR_SYSTEM if clicked => s.border = FrameColor::System,
            cid::BOR_ACCENT if clicked => s.border = FrameColor::Accent,
            cid::BOR_CUSTOM if clicked => s.border = FrameColor::Rgb(self.bor_custom),
            cid::BOR_NONE if clicked => s.border = FrameColor::None,
            cid::CORNERS_SQUARE if clicked => s.corners = Corners::Square,
            cid::CORNERS_ROUND if clicked => s.corners = Corners::Round,
            cid::FG | cid::BG | cid::SEL | cid::CAP_COLOR | cid::CAP_TEXT | cid::BOR_COLOR
                if clicked =>
            {
                let dark = theme::is_dark(self.s.theme);
                let (fg, bg) = theme::editor_colors(&self.s, dark);
                let from_ref =
                    |c: COLORREF| Rgb(((c.0 & 0xff) << 16) | (c.0 & 0xff00) | ((c.0 >> 16) & 0xff));
                let initial = match id {
                    cid::FG => from_ref(fg),
                    cid::BG => from_ref(bg),
                    cid::SEL => self
                        .s
                        .selection
                        .unwrap_or(Rgb(if theme::is_dark(self.s.theme) {
                            0x264f78
                        } else {
                            0xadd6ff
                        })),
                    cid::CAP_COLOR => self.cap_custom,
                    cid::BOR_COLOR => self.bor_custom,
                    _ => self.s.caption_text.unwrap_or(Rgb(0xffffff)),
                };
                if let Some(c) = self.pick(hwnd, initial) {
                    let s = &mut self.s;
                    match id {
                        cid::FG => s.fg = Some(c),
                        cid::BG => s.bg = Some(c),
                        cid::SEL => s.selection = Some(c),
                        cid::CAP_COLOR => {
                            self.cap_custom = c;
                            s.caption = FrameColor::Rgb(c);
                        }
                        cid::BOR_COLOR => {
                            self.bor_custom = c;
                            s.border = FrameColor::Rgb(c);
                        }
                        _ => s.caption_text = Some(c),
                    }
                }
            }
            cid::COPY if clicked => unsafe {
                let e = item(hwnd, cid::CMD);
                SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                SendMessageW(e, WM_COPY, None, None);
                return None;
            },
            _ => return None,
        }
        app::preview_look(&self.s);
        self.sync(hwnd);
        None
    }
}

unsafe extern "system" fn color_hook(hwnd: HWND, msg: u32, _: WPARAM, _: LPARAM) -> usize {
    if msg == WM_INITDIALOG {
        theme::apply_remembered(hwnd);
    }
    0
}

/// Format → Colors. Changes show at once; Cancel restores the old look.
pub fn colors(owner: HWND) {
    let Some(orig) = app::settings() else { return };
    let cap_custom = match orig.caption {
        FrameColor::Rgb(c) => c,
        _ => Rgb(0x008b8b),
    };
    let bor_custom = match orig.border {
        FrameColor::Rgb(c) => c,
        _ => Rgb(0x008b8b),
    };
    let form = Colors {
        s: orig.clone(),
        win11: windows_11(),
        cap_custom,
        bor_custom,
        custom: [COLORREF(0xffffff); 16],
        saves_config: orig.profile.reads_config(),
    };
    if !run(owner, "Colors", (470, 510), Box::new(form)) {
        app::preview_look(&orig);
        return;
    }
    if orig.profile.reads_config() {
        app::save_config(owner);
    }
}

// ---------- Go To ----------

struct GoTo {
    current: usize,
    max: usize,
}

thread_local! {
    static GOTO_RESULT: Cell<usize> = const { Cell::new(0) };
}

const GOTO_EDIT: i32 = 100;

impl Form for GoTo {
    fn build(&mut self, b: &Builder) {
        b.label("&Line number:", (12, 14, 236, 20), -1);
        let e = b.edit(
            &self.current.to_string(),
            (12, 36, 236, 24),
            GOTO_EDIT,
            ES_NUMBER as u32,
        );
        unsafe {
            SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            let _ = SetFocus(Some(e));
        }
        b.button("Go To", (90, 72, 75, 26), IDOK.0, true);
        b.button("Cancel", (173, 72, 75, 26), IDCANCEL.0, false);
    }

    fn command(&mut self, hwnd: HWND, id: i32, _: u32) -> Option<bool> {
        if id == IDCANCEL.0 {
            return Some(false);
        }
        if id != IDOK.0 {
            return None;
        }
        match text_of(item(hwnd, GOTO_EDIT)).trim().parse::<usize>() {
            Ok(n) if n >= 1 && n <= self.max => {
                GOTO_RESULT.set(n);
                Some(true)
            }
            _ => {
                unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        &HSTRING::from(format!(
                            "The line number is beyond the total number of lines ({}).",
                            self.max
                        )),
                        w!("fast - Go To Line"),
                        MB_OK | MB_ICONWARNING,
                    )
                };
                None
            }
        }
    }
}

/// Edit → Go To. Returns a 1-based line.
pub fn goto(owner: HWND, current: usize, max: usize) -> Option<usize> {
    let ok = run(
        owner,
        "Go To Line",
        (260, 110),
        Box::new(GoTo { current, max }),
    );
    ok.then(|| GOTO_RESULT.get())
}

// ---------- Go To offset (hex editor) ----------

struct GoToOffset {
    max: usize,
}

impl Form for GoToOffset {
    fn build(&mut self, b: &Builder) {
        b.label("&Offset (0x1F or 31):", (12, 14, 236, 20), -1);
        let e = b.edit("0x", (12, 36, 236, 24), GOTO_EDIT, 0);
        unsafe {
            SendMessageW(e, EM_SETSEL, Some(WPARAM(2)), Some(LPARAM(2)));
            let _ = SetFocus(Some(e));
        }
        b.button("Go To", (90, 72, 75, 26), IDOK.0, true);
        b.button("Cancel", (173, 72, 75, 26), IDCANCEL.0, false);
    }

    fn command(&mut self, hwnd: HWND, id: i32, _: u32) -> Option<bool> {
        if id == IDCANCEL.0 {
            return Some(false);
        }
        if id != IDOK.0 {
            return None;
        }
        let t = text_of(item(hwnd, GOTO_EDIT));
        let t = t.trim();
        let v = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            Some(h) => usize::from_str_radix(h, 16).ok(),
            None => t.parse::<usize>().ok(),
        };
        match v {
            Some(n) if n <= self.max => {
                GOTO_RESULT.set(n);
                Some(true)
            }
            _ => {
                unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        &HSTRING::from(format!(
                            "Enter an offset from 0 to {} (0x{:X}).",
                            self.max, self.max
                        )),
                        w!("fast - Go To Offset"),
                        MB_OK | MB_ICONWARNING,
                    )
                };
                None
            }
        }
    }
}

/// Edit → Go To in the hex editor.
pub fn goto_offset(owner: HWND, max: usize) -> Option<usize> {
    let ok = run(
        owner,
        "Go To Offset",
        (260, 110),
        Box::new(GoToOffset { max }),
    );
    ok.then(|| GOTO_RESULT.get())
}

// ---------- questions of a command ----------

struct AskForm {
    asks: Vec<fast_ui_model::Ask>,
}

thread_local! {
    static ASK_RESULT: RefCell<Vec<Option<String>>> = const { RefCell::new(Vec::new()) };
}

/// Control ids: the field of question `i` is `ASK_BASE + 2 * i`, its
/// Browse button the next one.
const ASK_BASE: i32 = 200;
const ASK_ROW: i32 = 58;

fn ask_dialog(owner: HWND, a: &fast_ui_model::Ask, current: &str) -> Option<String> {
    let save = matches!(a.kind, fast_ui_model::Kind::Path { save: true });
    let p = if save {
        let suggested = std::path::PathBuf::from(if current.is_empty() {
            a.default.clone().unwrap_or_default()
        } else {
            current.to_string()
        });
        let ext = suggested
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        crate::dialogs::save_file(owner, &suggested, "All files (*.*)\0*.*\0", &ext)
    } else {
        crate::dialogs::open_file(owner)
    };
    p.map(|p| p.display().to_string())
}

impl Form for AskForm {
    fn build(&mut self, b: &Builder) {
        let mut y = 12;
        let mut first = HWND::default();
        for (i, a) in self.asks.iter().enumerate() {
            let id = ASK_BASE + 2 * i as i32;
            let label = if a.required {
                a.label.clone()
            } else {
                format!("{} (optional)", a.label)
            };
            b.label(&label.replace('&', "&&"), (12, y, 376, 20), -1);
            let def = a.default.clone().unwrap_or_default();
            let h = match &a.kind {
                fast_ui_model::Kind::Choice(v) => {
                    let items: Vec<&str> = v.iter().map(String::as_str).collect();
                    let h = b.combo(&items, (12, y + 22, 376, 240), id);
                    let sel = v.iter().position(|c| *c == def).unwrap_or(0);
                    unsafe { SendMessageW(h, CB_SETCURSEL, Some(WPARAM(sel)), None) };
                    h
                }
                fast_ui_model::Kind::Text => b.edit(&def, (12, y + 22, 376, 24), id, 0),
                fast_ui_model::Kind::Path { .. } => {
                    let h = b.edit(&def, (12, y + 22, 290, 24), id, 0);
                    b.button("Browse…", (310, y + 21, 78, 26), id + 1, false);
                    h
                }
            };
            if i == 0 {
                first = h;
            }
            y += ASK_ROW;
        }
        b.button("OK", (232, y + 4, 75, 26), IDOK.0, true);
        b.button("Cancel", (313, y + 4, 75, 26), IDCANCEL.0, false);
        let _ = unsafe { SetFocus(Some(first)) };
    }

    fn command(&mut self, hwnd: HWND, id: i32, _: u32) -> Option<bool> {
        if id == IDCANCEL.0 {
            return Some(false);
        }
        if id > ASK_BASE && (id - ASK_BASE) % 2 == 1 {
            let i = ((id - ASK_BASE) / 2) as usize;
            let field = item(hwnd, id - 1);
            if let Some(p) = ask_dialog(hwnd, &self.asks[i], &text_of(field)) {
                let _ = unsafe { SetWindowTextW(field, &HSTRING::from(p)) };
            }
            return None;
        }
        if id != IDOK.0 {
            return None;
        }
        let mut out = Vec::with_capacity(self.asks.len());
        for (i, a) in self.asks.iter().enumerate() {
            let h = item(hwnd, ASK_BASE + 2 * i as i32);
            let v = match &a.kind {
                fast_ui_model::Kind::Choice(v) => {
                    let sel = unsafe { SendMessageW(h, CB_GETCURSEL, None, None) }.0;
                    usize::try_from(sel).ok().and_then(|s| v.get(s).cloned())
                }
                _ => Some(text_of(h).trim().to_string()).filter(|s| !s.is_empty()),
            };
            if a.required && v.is_none() {
                unsafe {
                    MessageBoxW(
                        Some(hwnd),
                        &HSTRING::from(format!("{} is needed.", a.label)),
                        w!("fast"),
                        MB_OK | MB_ICONWARNING,
                    )
                };
                let _ = unsafe { SetFocus(Some(h)) };
                return None;
            }
            out.push(v);
        }
        ASK_RESULT.with(|r| *r.borrow_mut() = out);
        Some(true)
    }
}

/// A command's questions over `owner`. A single file question is the
/// system Open or Save dialog; anything else, one form. `None`: cancelled.
/// Cancelling an optional Save dialog answers "not given" (the command
/// then shows its result in the window instead of saving it).
pub fn ask(owner: HWND, title: &str, asks: &[fast_ui_model::Ask]) -> Option<Vec<Option<String>>> {
    if let [a] = asks {
        if matches!(a.kind, fast_ui_model::Kind::Path { .. }) {
            return match ask_dialog(owner, a, "") {
                Some(p) => Some(vec![Some(p)]),
                None if !a.required => Some(vec![None]),
                None => None,
            };
        }
    }
    let height = 12 + ASK_ROW * asks.len() as i32 + 42;
    let ok = run(
        owner,
        title,
        (400, height),
        Box::new(AskForm {
            asks: asks.to_vec(),
        }),
    );
    ok.then(|| ASK_RESULT.with(|r| r.take()))
}
