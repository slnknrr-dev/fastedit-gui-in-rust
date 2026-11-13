// SPDX-License-Identifier: AGPL-3.0-or-later
//! A bar above the document with a message and a button, for offers such
//! as "Open it in the image editor". Clicks reach the main window as
//! WM_COMMAND with [`CMD_ACCEPT`] or [`CMD_DISMISS`].

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

pub const CMD_ACCEPT: u16 = 0x7E01;
pub const CMD_DISMISS: u16 = 0x7E02;

const ID_TEXT: u16 = 1;
const ID_ACCEPT: u16 = 2;
const ID_DISMISS: u16 = 3;

struct Bar {
    hwnd: HWND,
    text: HWND,
    accept: HWND,
    dismiss: HWND,
    font: HFONT,
    brush: HBRUSH,
    fg: u32,
}

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

fn s(hwnd: HWND, v: i32) -> i32 {
    v * unsafe { GetDpiForWindow(hwnd) }.max(96) as i32 / 96
}

/// The bar's height when shown.
pub fn height(hwnd: HWND) -> i32 {
    s(hwnd, 34)
}

fn layout(b: &Bar) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(b.hwnd, &mut rc);
        let (pad, bh) = (s(b.hwnd, 8), s(b.hwnd, 24));
        let y = (rc.bottom - bh) / 2;
        let xw = s(b.hwnd, 28);
        let mut aw = s(b.hwnd, 90);
        // Fit the button to its label.
        let hdc = GetDC(Some(b.accept));
        let old = SelectObject(hdc, b.font.into());
        let mut label = vec![0u16; 64];
        let n = GetWindowTextW(b.accept, &mut label) as usize;
        let mut size = SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &label[..n], &mut size);
        SelectObject(hdc, old);
        ReleaseDC(Some(b.accept), hdc);
        aw = aw.max(size.cx + s(b.hwnd, 24));
        let _ = MoveWindow(b.dismiss, rc.right - pad - xw, y, xw, bh, true);
        let ax = rc.right - pad - xw - s(b.hwnd, 6) - aw;
        let _ = MoveWindow(b.accept, ax, y, aw, bh, true);
        let _ = MoveWindow(
            b.text,
            pad,
            y + s(b.hwnd, 4),
            (ax - 2 * pad).max(0),
            bh,
            true,
        );
    }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => {
                BAR.with(|b| {
                    if let Some(b) = b.borrow().as_ref() {
                        layout(b);
                    }
                });
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let brush = BAR.with(|b| b.borrow().as_ref().map(|b| b.brush));
                if let Some(br) = brush {
                    FillRect(HDC(wp.0 as *mut _), &rc, br);
                }
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let r = BAR.with(|b| b.borrow().as_ref().map(|b| (b.brush, b.fg)));
                let Some((brush, fg)) = r else {
                    return DefWindowProcW(hwnd, msg, wp, lp);
                };
                let hdc = HDC(wp.0 as *mut _);
                SetTextColor(hdc, colorref(fg));
                SetBkMode(hdc, TRANSPARENT);
                LRESULT(brush.0 as isize)
            }
            WM_COMMAND => {
                let cmd = match (wp.0 & 0xffff) as u16 {
                    ID_ACCEPT => Some(CMD_ACCEPT),
                    ID_DISMISS => Some(CMD_DISMISS),
                    _ => None,
                };
                if let (Some(c), Ok(p)) = (cmd, GetParent(hwnd)) {
                    let _ = PostMessageW(Some(p), WM_COMMAND, WPARAM(c as usize), LPARAM(0));
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub fn create(parent: HWND) -> HWND {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.infobar");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinst,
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
            Some(hinst),
            None,
        ) else {
            return HWND::default();
        };
        let child = |class: PCWSTR, text: &str, style: u32, id: u16| {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                &HSTRING::from(text),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(id as usize as *mut _)),
                Some(hinst),
                None,
            )
            .unwrap_or_default()
        };
        // SS_NOPREFIX | SS_ENDELLIPSIS
        let text = child(w!("STATIC"), "", 0x80 | 0x4000, ID_TEXT);
        let accept = child(w!("BUTTON"), "Open", WS_TABSTOP.0, ID_ACCEPT);
        let dismiss = child(w!("BUTTON"), "×", WS_TABSTOP.0, ID_DISMISS);
        let mut ncm = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            0,
            GetDpiForWindow(hwnd).max(96),
        );
        let font = CreateFontIndirectW(&ncm.lfMessageFont);
        for c in [text, accept, dismiss] {
            SendMessageW(
                c,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        BAR.with(|b| {
            *b.borrow_mut() = Some(Bar {
                hwnd,
                text,
                accept,
                dismiss,
                font,
                brush: CreateSolidBrush(colorref(0xfff4ce)),
                fg: 0,
            })
        });
        hwnd
    }
}

/// Message and button label.
pub fn set(text: &str, button: &str) {
    BAR.with(|b| {
        if let Some(b) = b.borrow().as_ref() {
            unsafe {
                let _ = SetWindowTextW(b.text, &HSTRING::from(text));
                let _ = SetWindowTextW(b.accept, &HSTRING::from(button));
            }
            layout(b);
        }
    });
}

/// Colors that follow the theme: a light accent over the editor colors.
pub fn set_colors(dark: bool) {
    BAR.with(|b| {
        if let Some(b) = b.borrow_mut().as_mut() {
            let (bg, fg) = if dark {
                (0x3b3420, 0xf0e6c8)
            } else {
                (0xfff4ce, 0x1f1f1f)
            };
            unsafe {
                let _ = DeleteObject(b.brush.into());
                b.brush = CreateSolidBrush(colorref(bg));
                for c in [b.accept, b.dismiss] {
                    let _ = SetWindowTheme(
                        c,
                        if dark {
                            w!("DarkMode_Explorer")
                        } else {
                            w!("Explorer")
                        },
                        PCWSTR::null(),
                    );
                }
                let _ = InvalidateRect(Some(b.hwnd), None, true);
            }
            b.fg = fg;
        }
    });
}
