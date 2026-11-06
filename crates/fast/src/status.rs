// SPDX-License-Identifier: AGPL-3.0-or-later
//! Status bar drawn by fast, so it follows the light and dark themes.
//! It answers SB_SETPARTS and SB_SETTEXTW like the common control.

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{SB_SETPARTS, SB_SETTEXTW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

struct Bar {
    hwnd: HWND,
    edges: Vec<i32>,
    texts: Vec<Vec<u16>>,
    bg: u32,
    fg: u32,
    sep: u32,
    font: HFONT,
}

thread_local! {
    static BARS: RefCell<Vec<Bar>> = const { RefCell::new(Vec::new()) };
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    BARS.with(|b| {
        b.try_borrow_mut()
            .ok()
            .and_then(|mut v| v.iter_mut().find(|x| x.hwnd == hwnd).map(f))
    })
}

fn font_for(hwnd: HWND) -> HFONT {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let mut ncm = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            ncm.cbSize,
            Some(&mut ncm as *mut _ as *mut _),
            0,
            dpi,
        );
        CreateFontIndirectW(&ncm.lfStatusFont)
    }
}

fn height(hwnd: HWND) -> i32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    23 * dpi / 96
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // The parent asks for a layout: take the bottom edge of its client area.
            WM_SIZE if wp.0 == 0 && lp.0 == 0 => {
                if let Ok(parent) = GetParent(hwnd) {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(parent, &mut rc);
                    let h = height(hwnd);
                    let _ = MoveWindow(hwnd, 0, rc.bottom - h, rc.right, h, true);
                }
                LRESULT(0)
            }
            SB_SETPARTS => {
                let n = wp.0;
                let edges = std::slice::from_raw_parts(lp.0 as *const i32, n).to_vec();
                with(hwnd, |b| {
                    b.edges = edges;
                    b.texts.resize(n, Vec::new());
                });
                let _ = InvalidateRect(Some(hwnd), None, true);
                LRESULT(1)
            }
            SB_SETTEXTW => {
                let i = wp.0 & 0xff;
                let text = PCWSTR(lp.0 as *const u16);
                let text = if text.is_null() {
                    Vec::new()
                } else {
                    text.as_wide().to_vec()
                };
                with(hwnd, |b| {
                    if b.texts.len() <= i {
                        b.texts.resize(i + 1, Vec::new());
                    }
                    b.texts[i] = text;
                });
                let _ = InvalidateRect(Some(hwnd), None, true);
                LRESULT(1)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                with(hwnd, |b| {
                    // Double buffer to avoid flicker while typing.
                    let mem = CreateCompatibleDC(Some(hdc));
                    let bmp = CreateCompatibleBitmap(hdc, rc.right.max(1), rc.bottom.max(1));
                    let old = SelectObject(mem, bmp.into());
                    let bg = CreateSolidBrush(colorref(b.bg));
                    FillRect(mem, &rc, bg);
                    let sep = CreateSolidBrush(colorref(b.sep));
                    FillRect(
                        mem,
                        &RECT {
                            left: 0,
                            top: 0,
                            right: rc.right,
                            bottom: 1,
                        },
                        sep,
                    );
                    let old_font = SelectObject(mem, b.font.into());
                    SetBkMode(mem, TRANSPARENT);
                    SetTextColor(mem, colorref(b.fg));
                    let pad = 8 * GetDpiForWindow(hwnd).max(96) as i32 / 96;
                    let mut left = 0;
                    for (i, &edge) in b.edges.iter().enumerate() {
                        let right = if edge < 0 { rc.right } else { edge };
                        if i > 0 {
                            FillRect(
                                mem,
                                &RECT {
                                    left,
                                    top: 4,
                                    right: left + 1,
                                    bottom: rc.bottom - 4,
                                },
                                sep,
                            );
                        }
                        // An empty Vec has a dangling pointer, which DT_END_ELLIPSIS
                        // still reads: draw only real text, in a NUL-terminated buffer.
                        if let Some(t) = b.texts.get(i).filter(|t| !t.is_empty()) {
                            let mut r = RECT {
                                left: left + pad,
                                top: 1,
                                right: right - pad,
                                bottom: rc.bottom,
                            };
                            let mut buf = t.clone();
                            buf.extend_from_slice(&[0; 4]);
                            let n = t.len();
                            DrawTextW(
                                mem,
                                &mut buf[..n],
                                &mut r,
                                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                            );
                        }
                        left = right;
                    }
                    let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
                    SelectObject(mem, old_font);
                    SelectObject(mem, old);
                    let _ = DeleteObject(bmp.into());
                    let _ = DeleteObject(bg.into());
                    let _ = DeleteObject(sep.into());
                    let _ = DeleteDC(mem);
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DPICHANGED_AFTERPARENT => {
                let f = font_for(hwnd);
                with(hwnd, |b| {
                    let _ = DeleteObject(b.font.into());
                    b.font = f;
                });
                LRESULT(0)
            }
            WM_DESTROY => {
                BARS.with(|v| {
                    let mut v = v.borrow_mut();
                    if let Some(i) = v.iter().position(|b| b.hwnd == hwnd) {
                        let b = v.remove(i);
                        let _ = DeleteObject(b.font.into());
                    }
                });
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub fn create(parent: HWND) -> HWND {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.status");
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
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR::null(),
            WS_CHILD,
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
        let font = font_for(hwnd);
        BARS.with(|b| {
            b.borrow_mut().push(Bar {
                hwnd,
                edges: vec![-1],
                texts: vec![Vec::new()],
                bg: 0xf0f0f0,
                fg: 0x000000,
                sep: 0xd7d7d7,
                font,
            })
        });
        hwnd
    }
}

pub fn set_colors(hwnd: HWND, dark: bool) {
    with(hwnd, |b| {
        (b.bg, b.fg, b.sep) = if dark {
            (0x202020, 0xd0d0d0, 0x3a3a3a)
        } else {
            (0xf0f0f0, 0x000000, 0xd7d7d7)
        };
    });
    let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
}
