// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tab strip: one tab per document, a dot for unsaved changes, a close
//! button, a "+" for a new tab. Clicks reach the main window as
//! [`MSG`] with the action in wParam and the tab in lParam.

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// Posted to the parent: wParam is one of the actions below, lParam the tab.
pub const MSG: u32 = WM_APP + 20;
pub const SELECT: usize = 1;
pub const CLOSE: usize = 2;
pub const NEW: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Tab(usize),
    Close(usize),
    New,
}

struct Strip {
    hwnd: HWND,
    items: Vec<(String, bool)>,
    active: usize,
    hover: Option<Hit>,
    tracking: bool,
    /// Tab rectangles from the last layout, then the "+" button.
    rects: Vec<RECT>,
    plus: RECT,
    font: HFONT,
    fg: u32,
    bg: u32,
    dark: bool,
}

thread_local! {
    static STRIP: RefCell<Option<Strip>> = const { RefCell::new(None) };
}

fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        ((((a >> s) & 0xff) as f32 * (1.0 - t) + ((b >> s) & 0xff) as f32 * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn s(hwnd: HWND, v: i32) -> i32 {
    v * unsafe { GetDpiForWindow(hwnd) }.max(96) as i32 / 96
}

pub fn height(hwnd: HWND) -> i32 {
    s(hwnd, 32)
}

fn wide(t: &str) -> Vec<u16> {
    t.encode_utf16().collect()
}

impl Strip {
    fn close_w(&self) -> i32 {
        s(self.hwnd, 22)
    }

    fn layout(&mut self, hdc: HDC) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        let pad = s(self.hwnd, 12);
        let plus_w = s(self.hwnd, 32);
        let (min_w, max_w) = (s(self.hwnd, 64), s(self.hwnd, 220));
        let old = unsafe { SelectObject(hdc, self.font.into()) };
        let mut widths: Vec<i32> = self
            .items
            .iter()
            .map(|(t, _)| {
                let mut size = SIZE::default();
                let w = wide(t);
                let _ = unsafe { GetTextExtentPoint32W(hdc, &w, &mut size) };
                (size.cx + 2 * pad + self.close_w()).clamp(min_w, max_w)
            })
            .collect();
        unsafe { SelectObject(hdc, old) };
        // Too many: every tab gets the same share, down to the minimum.
        let room = rc.right - plus_w - s(self.hwnd, 8);
        let total: i32 = widths.iter().sum();
        if total > room && !widths.is_empty() {
            let each = (room / widths.len() as i32).max(min_w);
            widths.iter_mut().for_each(|w| *w = each.min(*w));
        }
        let mut x = s(self.hwnd, 4);
        self.rects = widths
            .iter()
            .map(|&w| {
                let r = RECT {
                    left: x,
                    top: s(self.hwnd, 4),
                    right: x + w,
                    bottom: rc.bottom,
                };
                x += w + s(self.hwnd, 2);
                r
            })
            .collect();
        self.plus = RECT {
            left: x,
            top: s(self.hwnd, 4),
            right: x + plus_w,
            bottom: rc.bottom,
        };
    }

    fn close_rect(&self, r: &RECT) -> RECT {
        let cw = self.close_w();
        let m = s(self.hwnd, 6);
        RECT {
            left: r.right - cw - m,
            top: r.top + (r.bottom - r.top - cw) / 2,
            right: r.right - m,
            bottom: r.top + (r.bottom - r.top + cw) / 2,
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        for (i, r) in self.rects.iter().enumerate() {
            if inside(r) {
                return Some(if inside(&self.close_rect(r)) {
                    Hit::Close(i)
                } else {
                    Hit::Tab(i)
                });
            }
        }
        inside(&self.plus).then_some(Hit::New)
    }

    fn paint(&mut self, hdc: HDC) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        unsafe {
            let mem = CreateCompatibleDC(Some(hdc));
            let bmp = CreateCompatibleBitmap(hdc, rc.right.max(1), rc.bottom.max(1));
            let old_bmp = SelectObject(mem, bmp.into());
            self.layout(mem);
            let fill = |r: &RECT, c: u32| {
                let b = CreateSolidBrush(colorref(c));
                FillRect(mem, r, b);
                let _ = DeleteObject(b.into());
            };
            let strip_bg = mix(self.bg, self.fg, if self.dark { 0.10 } else { 0.07 });
            fill(&rc, strip_bg);
            let old_font = SelectObject(mem, self.font.into());
            SetBkMode(mem, TRANSPARENT);
            let accent = if self.dark { 0x4cc2ff } else { 0x0067c0 };
            let pad = s(self.hwnd, 12);
            for (i, ((title, dirty), r)) in self.items.iter().zip(&self.rects).enumerate() {
                let active = i == self.active;
                let hovered = matches!(self.hover, Some(Hit::Tab(j) | Hit::Close(j)) if j == i);
                if active {
                    fill(r, self.bg);
                    fill(
                        &RECT {
                            bottom: r.top + s(self.hwnd, 2),
                            ..*r
                        },
                        accent,
                    );
                } else if hovered {
                    fill(r, mix(strip_bg, self.fg, 0.06));
                }
                SetTextColor(
                    mem,
                    colorref(if active {
                        self.fg
                    } else {
                        mix(strip_bg, self.fg, 0.7)
                    }),
                );
                let cr = self.close_rect(r);
                let mut tr = RECT {
                    left: r.left + pad,
                    right: cr.left - s(self.hwnd, 4),
                    ..*r
                };
                let mut t = wide(title);
                if !t.is_empty() {
                    DrawTextW(
                        mem,
                        &mut t,
                        &mut tr,
                        DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                    );
                }
                // Unsaved: a dot, which becomes × under the mouse.
                let over_close = self.hover == Some(Hit::Close(i));
                if over_close {
                    fill(&cr, mix(strip_bg, self.fg, 0.15));
                }
                let glyph = if over_close {
                    "×"
                } else if *dirty {
                    "●"
                } else if active || hovered {
                    "×"
                } else {
                    ""
                };
                if !glyph.is_empty() {
                    let mut g = wide(glyph);
                    let mut gr = cr;
                    DrawTextW(
                        mem,
                        &mut g,
                        &mut gr,
                        DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
                    );
                }
            }
            // "+"
            if self.hover == Some(Hit::New) {
                fill(&self.plus, mix(strip_bg, self.fg, 0.08));
            }
            SetTextColor(mem, colorref(mix(strip_bg, self.fg, 0.75)));
            let mut p = wide("+");
            let mut pr = self.plus;
            DrawTextW(
                mem,
                &mut p,
                &mut pr,
                DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
            );
            let _ = BitBlt(hdc, 0, 0, rc.right, rc.bottom, Some(mem), 0, 0, SRCCOPY);
            SelectObject(mem, old_font);
            SelectObject(mem, old_bmp);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
        }
    }
}

fn with<R>(f: impl FnOnce(&mut Strip) -> R) -> Option<R> {
    STRIP.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn post(hwnd: HWND, action: usize, tab: usize) {
    unsafe {
        if let Ok(p) = GetParent(hwnd) {
            let _ = PostMessageW(Some(p), MSG, WPARAM(action), LPARAM(tab as isize));
        }
    }
}

fn xy(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xffff) as i16 as i32,
        ((lp.0 >> 16) & 0xffff) as i16 as i32,
    )
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                with(|s| s.paint(hdc));
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = xy(lp);
                let changed = with(|s| {
                    if !s.tracking {
                        let mut t = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut t);
                        s.tracking = true;
                    }
                    let h = s.hit(x, y);
                    let changed = h != s.hover;
                    s.hover = h;
                    changed
                });
                if changed == Some(true) {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with(|s| {
                    s.hover = None;
                    s.tracking = false;
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_MBUTTONUP => {
                let (x, y) = xy(lp);
                match (with(|s| s.hit(x, y)).flatten(), msg) {
                    (Some(Hit::Tab(i)), WM_LBUTTONDOWN) => post(hwnd, SELECT, i),
                    (Some(Hit::Close(i)), WM_LBUTTONDOWN)
                    | (Some(Hit::Tab(i) | Hit::Close(i)), _) => post(hwnd, CLOSE, i),
                    (Some(Hit::New), WM_LBUTTONDOWN) => post(hwnd, NEW, 0),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                // A double click on the empty strip: a new tab.
                let (x, y) = xy(lp);
                if with(|s| s.hit(x, y)).flatten().is_none() {
                    post(hwnd, NEW, 0);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                STRIP.with(|s| {
                    if let Some(st) = s.borrow_mut().take() {
                        let _ = DeleteObject(st.font.into());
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
        let class = w!("fast.tabs");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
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
        STRIP.with(|s| {
            *s.borrow_mut() = Some(Strip {
                hwnd,
                items: Vec::new(),
                active: 0,
                hover: None,
                tracking: false,
                rects: Vec::new(),
                plus: RECT::default(),
                font,
                fg: 0,
                bg: 0xffffff,
                dark: false,
            })
        });
        hwnd
    }
}

/// Titles with their unsaved flag, and the active tab. Repaints only on change.
pub fn set(items: Vec<(String, bool)>, active: usize) {
    let hwnd = with(|s| {
        if s.items == items && s.active == active {
            return None;
        }
        s.items = items;
        s.active = active;
        Some(s.hwnd)
    })
    .flatten();
    if let Some(h) = hwnd {
        let _ = unsafe { InvalidateRect(Some(h), None, false) };
    }
}

pub fn set_colors(fg: u32, bg: u32, dark: bool) {
    let hwnd = with(|s| {
        (s.fg, s.bg, s.dark) = (fg, bg, dark);
        s.hwnd
    });
    if let Some(h) = hwnd {
        let _ = unsafe { InvalidateRect(Some(h), None, false) };
    }
}
