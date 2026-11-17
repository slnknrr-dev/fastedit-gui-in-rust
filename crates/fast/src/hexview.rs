// SPDX-License-Identifier: AGPL-3.0-or-later
//! Hex editor: offset, 16 bytes in hex and as text per row. Drawn with
//! Direct2D; only the visible rows are drawn, so file size does not matter.
//! Answers the edit commands the app sends to views (WM_UNDO, WM_COPY, ...).

use fast_hex::{HexDoc, Zone, ZoneKind, zone_at, zones};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Controls::{EM_SETSEL, EM_UNDO, SetScrollInfo};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::editor::{EM_REDO, Look, color, d2d, dwrite, rect};

const PER_ROW: usize = 16;
const PAD: f32 = 6.0;

struct Res {
    rt: ID2D1HwndRenderTarget,
    fg: ID2D1SolidColorBrush,
    dim: ID2D1SolidColorBrush,
    sel: ID2D1SolidColorBrush,
    line: ID2D1SolidColorBrush,
    caret: ID2D1SolidColorBrush,
    /// Background tints of the zones, by [`zone_tint`] index.
    zones: Vec<ID2D1SolidColorBrush>,
}

const ZONE_KINDS: [ZoneKind; 8] = [
    ZoneKind::Header,
    ZoneKind::Table,
    ZoneKind::Code,
    ZoneKind::Data,
    ZoneKind::Strings,
    ZoneKind::Resource,
    ZoneKind::Meta,
    ZoneKind::Other,
];

fn zone_tint(k: ZoneKind) -> (usize, u32) {
    let c = match k {
        ZoneKind::Header => 0x3b82f6,
        ZoneKind::Table => 0xa855f7,
        ZoneKind::Code => 0xef4444,
        ZoneKind::Data => 0x22c55e,
        ZoneKind::Strings => 0xeab308,
        ZoneKind::Resource => 0x14b8a6,
        ZoneKind::Meta => 0x9ca3af,
        ZoneKind::Other => 0xf97316,
    };
    (ZONE_KINDS.iter().position(|x| *x == k).unwrap_or(0), c)
}

struct Hx {
    hwnd: HWND,
    doc: HexDoc,
    caret: usize,
    anchor: usize,
    /// In the hex column: editing the low nibble of the caret byte.
    low: bool,
    ascii: bool,
    insert: bool,
    readonly: bool,
    top_row: usize,
    dpi: f32,
    view_w: f32,
    view_h: f32,
    cw: f32,
    lh: f32,
    size_pt: f32,
    zoom: u16,
    format: Option<IDWriteTextFormat>,
    res: Option<Res>,
    look: Look,
    focused: bool,
    dragging: bool,
    /// Zones of the file (exe, dll, ELF, PNG, ZIP) and the document
    /// revision they were computed for.
    zones: Vec<Zone>,
    zones_rev: Option<u64>,
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

impl Hx {
    fn rows(&self) -> usize {
        self.doc.len() / PER_ROW + 1
    }

    fn visible_rows(&self) -> usize {
        (((self.view_h - self.lh - PAD) / self.lh).floor() as usize).max(1)
    }

    fn x_hex(&self) -> f32 {
        PAD + 10.0 * self.cw
    }

    fn x_byte(&self, i: usize) -> f32 {
        self.x_hex() + (i * 3 + (i >= 8) as usize) as f32 * self.cw
    }

    fn x_ascii(&self) -> f32 {
        self.x_hex() + (PER_ROW * 3 + 2) as f32 * self.cw
    }

    fn y_row(&self, row: usize) -> f32 {
        PAD + self.lh + (row as f32 - self.top_row as f32) * self.lh
    }

    fn sel(&self) -> (usize, usize) {
        let (a, b) = (self.anchor.min(self.caret), self.anchor.max(self.caret));
        if a == b { (a, a) } else { (a, b + 1) }
    }

    fn has_sel(&self) -> bool {
        self.anchor != self.caret
    }

    fn make_format(&mut self) {
        let size = self.size_pt * 96.0 / 72.0 * self.zoom as f32 / 100.0;
        let f = unsafe {
            dwrite().CreateTextFormat(
                w!("Consolas"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size.max(4.0),
                w!(""),
            )
        };
        let Ok(f) = f else { return };
        let probe: Vec<u16> = "0000000000".encode_utf16().collect();
        if let Ok(l) = unsafe { dwrite().CreateTextLayout(&probe, &f, f32::MAX, f32::MAX) } {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = unsafe { l.GetMetrics(&mut m) };
            self.cw = m.widthIncludingTrailingWhitespace / 10.0;
            self.lh = m.height;
        }
        let _ = unsafe { f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP) };
        self.format = Some(f);
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn update_scrollbar(&self) {
        let si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: (self.rows() as i64).min(i32::MAX as i64) as i32,
            nPage: self.visible_rows() as u32,
            nPos: self.top_row as i32,
            nTrackPos: 0,
        };
        unsafe { SetScrollInfo(self.hwnd, SB_VERT, &si, true) };
    }

    fn scroll_to_row(&mut self, row: usize) {
        let max = self.rows().saturating_sub(self.visible_rows());
        self.top_row = row.min(max);
        self.update_scrollbar();
        self.invalidate();
    }

    fn ensure_visible(&mut self) {
        let row = self.caret / PER_ROW;
        let vis = self.visible_rows();
        if row < self.top_row {
            self.scroll_to_row(row);
        } else if row >= self.top_row + vis {
            self.scroll_to_row(row + 1 - vis);
        } else {
            self.invalidate();
        }
    }

    fn move_to(&mut self, off: usize, extend: bool) {
        // The caret may sit after the last byte, to append.
        self.caret = off.min(self.doc.len());
        if !extend {
            self.anchor = self.caret;
        }
        self.low = false;
        self.ensure_visible();
    }

    fn edit(&mut self, a: usize, b: usize, ins: &[u8]) {
        if self.readonly {
            return;
        }
        self.doc.replace(a, b, ins, false);
        self.caret = (a + ins.len()).min(self.doc.len());
        self.anchor = self.caret;
        self.low = false;
        self.update_scrollbar();
        self.ensure_visible();
    }

    fn delete_sel_or(&mut self, back: bool) {
        let (a, b) = self.sel();
        if self.has_sel() {
            self.edit(a, b, &[]);
        } else if back && self.caret > 0 {
            self.edit(self.caret - 1, self.caret, &[]);
        } else if !back && self.caret < self.doc.len() {
            self.edit(self.caret, self.caret + 1, &[]);
        }
    }

    fn type_char(&mut self, c: char) {
        if self.readonly {
            return;
        }
        if self.ascii {
            if !(c as u32 >= 0x20 && (c as u32) < 0x7f) {
                return;
            }
            let at = self.caret;
            if self.insert || at >= self.doc.len() {
                self.doc.replace(at, at, &[c as u8], true);
            } else {
                self.doc.replace(at, at + 1, &[c as u8], true);
            }
            self.caret = (at + 1).min(self.doc.len());
            self.anchor = self.caret;
        } else {
            let Some(v) = c.to_digit(16) else { return };
            let at = self.caret;
            if !self.low {
                if self.insert || at >= self.doc.len() {
                    self.doc.replace(at, at, &[(v as u8) << 4], true);
                } else {
                    self.doc.set_nibble(at, true, v as u8);
                }
                self.low = true;
            } else {
                self.doc.set_nibble(at, false, v as u8);
                self.low = false;
                self.caret = (at + 1).min(self.doc.len());
                self.anchor = self.caret;
            }
        }
        self.update_scrollbar();
        self.ensure_visible();
    }

    fn copy(&self) {
        let (a, b) = self.sel();
        let b = if a == b {
            (a + 1).min(self.doc.len())
        } else {
            b
        };
        if a >= b {
            return;
        }
        let bytes = &self.doc.bytes()[a..b];
        let text = if self.ascii {
            bytes
                .iter()
                .map(|&c| {
                    if (0x20..0x7f).contains(&c) {
                        c as char
                    } else {
                        '.'
                    }
                })
                .collect()
        } else {
            fast_hex::to_hex(bytes)
        };
        set_clipboard(self.hwnd, &text);
    }

    fn paste(&mut self) {
        let Some(text) = get_clipboard(self.hwnd) else {
            return;
        };
        let bytes = if self.ascii {
            Some(text.into_bytes())
        } else {
            fast_hex::parse_hex(&text)
        };
        // Text that is not hex is ignored in the hex column.
        let Some(bytes) = bytes else { return };
        let (a, b) = self.sel();
        if self.insert || self.has_sel() {
            self.edit(a, b, &bytes);
        } else {
            // Overwrite mode: paste over the following bytes.
            let end = (a + bytes.len()).min(self.doc.len());
            self.edit(a, end, &bytes);
        }
    }

    fn undo(&mut self, redo: bool) {
        if self.readonly {
            return;
        }
        let r = if redo {
            self.doc.redo()
        } else {
            self.doc.undo()
        };
        if let Some((a, _)) = r {
            self.anchor = a.min(self.doc.len());
            self.caret = self.anchor;
            self.update_scrollbar();
            self.ensure_visible();
        }
    }

    fn key(&mut self, vk: VIRTUAL_KEY) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let vis = self.visible_rows() * PER_ROW;
        let c = self.caret;
        match vk {
            VK_LEFT => self.move_to(c.saturating_sub(1), shift),
            VK_RIGHT => self.move_to(c + 1, shift),
            VK_UP => self.move_to(c.saturating_sub(PER_ROW), shift),
            VK_DOWN => self.move_to(c + PER_ROW, shift),
            VK_PRIOR => {
                self.top_row = self.top_row.saturating_sub(self.visible_rows());
                self.move_to(c.saturating_sub(vis), shift)
            }
            VK_NEXT => {
                self.top_row += self.visible_rows();
                self.move_to(c + vis, shift)
            }
            VK_HOME if ctrl => self.move_to(0, shift),
            VK_END if ctrl => self.move_to(self.doc.len(), shift),
            VK_HOME => self.move_to(c - c % PER_ROW, shift),
            VK_END => self.move_to(c - c % PER_ROW + PER_ROW - 1, shift),
            VK_TAB => {
                self.ascii = !self.ascii;
                self.low = false;
                self.invalidate();
            }
            VK_INSERT if !ctrl && !shift => {
                self.insert = !self.insert;
                self.invalidate();
            }
            VK_INSERT if ctrl => self.copy(),
            VK_INSERT if shift => self.paste(),
            VK_DELETE => self.delete_sel_or(false),
            VK_BACK => self.delete_sel_or(true),
            _ if ctrl => match vk.0 as u8 {
                b'Z' if shift => self.undo(true),
                b'Z' => self.undo(false),
                b'Y' => self.undo(true),
                b'C' => self.copy(),
                b'X' => {
                    self.copy();
                    self.delete_sel_or(false);
                }
                b'V' => self.paste(),
                b'A' => {
                    self.anchor = 0;
                    self.caret = self.doc.len().saturating_sub(1);
                    self.invalidate();
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// (offset, in the ascii column, low nibble) for a client point.
    fn hit(&self, x: f32, y: f32) -> usize {
        let row = ((y - PAD - self.lh) / self.lh).floor().max(0.0) as usize + self.top_row;
        let col = if x >= self.x_ascii() - self.cw {
            (((x - self.x_ascii()) / self.cw).floor().max(0.0) as usize).min(PER_ROW - 1)
        } else {
            let units = ((x - self.x_hex()) / self.cw).max(0.0);
            let i = (units / 3.0) as usize;
            let i = if units >= 8.0 * 3.0 + 1.0 {
                ((units - 1.0) / 3.0) as usize
            } else {
                i
            };
            i.min(PER_ROW - 1)
        };
        (row * PER_ROW + col).min(self.doc.len())
    }

    fn make_res(&mut self) -> Option<()> {
        if self.res.is_some() {
            return Some(());
        }
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) }.ok()?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            dpiX: self.dpi,
            dpiY: self.dpi,
            ..Default::default()
        };
        let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: self.hwnd,
            pixelSize: D2D_SIZE_U {
                width: rc.right.max(1) as u32,
                height: rc.bottom.max(1) as u32,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        let rt = unsafe { d2d().CreateHwndRenderTarget(&props, &hp) }.ok()?;
        let brush = |c: u32| unsafe { rt.CreateSolidColorBrush(&color(c), None) }.ok();
        let l = self.look;
        self.res = Some(Res {
            fg: brush(l.fg)?,
            dim: brush(l.gutter_fg)?,
            sel: brush(l.selection)?,
            line: brush(l.current_line)?,
            caret: brush(mix(l.bg, l.fg, 0.85))?,
            zones: ZONE_KINDS
                .iter()
                .map(|k| brush(mix(l.bg, zone_tint(*k).1, if l.dark { 0.24 } else { 0.16 })))
                .collect::<Option<Vec<_>>>()?,
            rt,
        });
        Some(())
    }

    fn text(
        &self,
        rt: &ID2D1HwndRenderTarget,
        s: &str,
        x: f32,
        y: f32,
        brush: &ID2D1SolidColorBrush,
    ) {
        if s.is_empty() {
            return;
        }
        let w: Vec<u16> = s.encode_utf16().collect();
        if let Some(f) = &self.format {
            unsafe {
                rt.DrawText(
                    &w,
                    f,
                    &rect(x, y, self.view_w + 1000.0, y + self.lh),
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                )
            };
        }
    }

    fn paint(&mut self) {
        if self.format.is_none() || self.make_res().is_none() {
            return;
        }
        if self.zones_rev != Some(self.doc.revision()) {
            self.zones = zones(self.doc.bytes());
            self.zones_rev = Some(self.doc.revision());
        }
        let res = self.res.take().unwrap();
        let rt = &res.rt;
        let bytes = self.doc.bytes();
        let (sa, sb) = self.sel();
        let caret_row = self.caret / PER_ROW;
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color(self.look.bg)));
            // header
            let mut head = String::from("Offset(h)");
            let hx = self.x_hex();
            self.text(rt, &head, PAD, PAD, &res.dim);
            head.clear();
            for i in 0..PER_ROW {
                self.text(rt, &format!("{i:02X}"), self.x_byte(i), PAD, &res.dim);
            }
            self.text(rt, "Decoded text", self.x_ascii(), PAD, &res.dim);
            rt.FillRectangle(
                &rect(0.0, PAD + self.lh - 1.0, self.view_w, PAD + self.lh),
                &res.line,
            );
            let _ = hx;
            let rows = self.visible_rows() + 1;
            for r in self.top_row..(self.top_row + rows).min(self.rows()) {
                let y = self.y_row(r);
                let start = r * PER_ROW;
                if r == caret_row && sa == sb {
                    rt.FillRectangle(&rect(0.0, y, self.view_w, y + self.lh), &res.line);
                }
                self.text(rt, &format!("{start:08X}"), PAD, y, &res.dim);
                let end = (start + PER_ROW).min(bytes.len());
                for (i, &b) in bytes[start.min(bytes.len())..end].iter().enumerate() {
                    let off = start + i;
                    let selected = off >= sa && off < sb;
                    let x = self.x_byte(i);
                    let xa = self.x_ascii() + i as f32 * self.cw;
                    if let Some(z) = zone_at(&self.zones, off) {
                        let b = &res.zones[zone_tint(z.kind).0];
                        // Contiguous across the gaps between bytes.
                        let gap = if i == 7 { 2.0 } else { 1.0 } * self.cw;
                        rt.FillRectangle(
                            &rect(
                                x - 0.5 * self.cw,
                                y,
                                x + 2.0 * self.cw + gap - 0.5 * self.cw,
                                y + self.lh,
                            ),
                            b,
                        );
                        rt.FillRectangle(&rect(xa, y, xa + self.cw, y + self.lh), b);
                    }
                    if selected {
                        rt.FillRectangle(
                            &rect(x - 1.0, y, x + 2.0 * self.cw + 1.0, y + self.lh),
                            &res.sel,
                        );
                        rt.FillRectangle(&rect(xa, y, xa + self.cw, y + self.lh), &res.sel);
                    }
                    let brush = if b == 0 { &res.dim } else { &res.fg };
                    self.text(rt, &format!("{b:02X}"), x, y, brush);
                    let ch = if (0x20..0x7f).contains(&b) {
                        b as char
                    } else {
                        '·'
                    };
                    self.text(
                        rt,
                        &ch.to_string(),
                        xa,
                        y,
                        if ch == '·' { &res.dim } else { &res.fg },
                    );
                }
            }
            // caret: a bar in the active column, a box in the other one
            let r = self.caret / PER_ROW;
            if r >= self.top_row && r < self.top_row + rows {
                let i = self.caret % PER_ROW;
                let y = self.y_row(r);
                let xh = self.x_byte(i) + if self.low { self.cw } else { 0.0 };
                let xa = self.x_ascii() + i as f32 * self.cw;
                let (active, other, other_w) = if self.ascii {
                    (xa, self.x_byte(i), 2.0 * self.cw)
                } else {
                    (xh, xa, self.cw)
                };
                let t = (96.0 / self.dpi).max(1.0);
                if self.focused {
                    if self.insert {
                        rt.FillRectangle(
                            &rect(active, y, active + 2.0 * t, y + self.lh),
                            &res.caret,
                        );
                    } else {
                        rt.FillRectangle(
                            &rect(active, y + self.lh - 2.0 * t, active + self.cw, y + self.lh),
                            &res.caret,
                        );
                    }
                }
                for (a, b, c, d) in [
                    (other, y, other + other_w, y + t),
                    (other, y + self.lh - t, other + other_w, y + self.lh),
                    (other, y, other + t, y + self.lh),
                    (other + other_w - t, y, other + other_w, y + self.lh),
                ] {
                    rt.FillRectangle(&rect(a, b, c, d), &res.dim);
                }
            }
            if rt
                .EndDraw(None, None)
                .is_err_and(|e| e.code() == D2DERR_RECREATE_TARGET)
            {
                return;
            }
        }
        self.res = Some(res);
    }

    fn resize(&mut self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        self.view_w = rc.right as f32 * 96.0 / self.dpi;
        self.view_h = rc.bottom as f32 * 96.0 / self.dpi;
        if let Some(r) = &self.res {
            let _ = unsafe {
                r.rt.Resize(&D2D_SIZE_U {
                    width: rc.right.max(1) as u32,
                    height: rc.bottom.max(1) as u32,
                })
            };
        }
        self.scroll_to_row(self.top_row);
    }
}

fn set_clipboard(owner: HWND, s: &str) {
    let data: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) {
            let p = GlobalLock(mem) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(mem.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn get_clipboard(owner: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if !p.is_null() {
                out = Some(PCWSTR(p).to_string().unwrap_or_default());
                let _ = GlobalUnlock(HGLOBAL(h.0));
            }
        }
        let _ = CloseClipboard();
        out
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Hx> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Hx;
    unsafe { p.as_mut() }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(h) = state(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    let r = LRESULT;
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                h.paint();
                let _ = EndPaint(hwnd, &ps);
                r(0)
            }
            WM_ERASEBKGND => r(1),
            WM_SIZE => {
                h.resize();
                r(0)
            }
            WM_GETDLGCODE => {
                r((DLGC_WANTALLKEYS | DLGC_WANTARROWS | DLGC_WANTCHARS | DLGC_WANTTAB) as isize)
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                h.focused = msg == WM_SETFOCUS;
                h.invalidate();
                r(0)
            }
            WM_KEYDOWN => {
                if h.key(VIRTUAL_KEY(wp.0 as u16)) {
                    r(0)
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                }
            }
            WM_CHAR => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                if !ctrl {
                    if let Some(c) = char::from_u32(wp.0 as u32) {
                        h.type_char(c);
                    }
                }
                r(0)
            }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(hwnd));
                SetCapture(hwnd);
                let s = 96.0 / h.dpi;
                let (x, y) = (
                    (lp.0 & 0xffff) as i16 as f32 * s,
                    ((lp.0 >> 16) & 0xffff) as i16 as f32 * s,
                );
                h.ascii = x >= h.x_ascii() - h.cw;
                let off = h.hit(x, y);
                h.move_to(off, (wp.0 & 0x4) != 0);
                h.dragging = true;
                r(0)
            }
            WM_MOUSEMOVE if h.dragging => {
                let s = 96.0 / h.dpi;
                let (x, y) = (
                    (lp.0 & 0xffff) as i16 as f32 * s,
                    ((lp.0 >> 16) & 0xffff) as i16 as f32 * s,
                );
                if y < h.lh {
                    h.scroll_to_row(h.top_row.saturating_sub(1));
                } else if y > h.view_h {
                    h.scroll_to_row(h.top_row + 1);
                }
                let off = h.hit(x, y.clamp(h.lh + PAD, h.view_h));
                h.move_to(off, true);
                r(0)
            }
            WM_LBUTTONUP => {
                h.dragging = false;
                let _ = ReleaseCapture();
                r(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32 / 120;
                if (wp.0 & 0x8) != 0 {
                    if let Ok(parent) = GetParent(hwnd) {
                        let id = if delta > 0 { 401 } else { 402 };
                        let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(id), LPARAM(0));
                    }
                } else {
                    let row = (h.top_row as i64 - delta as i64 * 3).max(0) as usize;
                    h.scroll_to_row(row);
                }
                r(0)
            }
            WM_VSCROLL => {
                let mut si = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_ALL,
                    ..Default::default()
                };
                let _ = GetScrollInfo(hwnd, SB_VERT, &mut si);
                let vis = h.visible_rows();
                let t = h.top_row;
                let to = match SCROLLBAR_COMMAND((wp.0 & 0xffff) as i32) {
                    SB_LINEUP => t.saturating_sub(1),
                    SB_LINEDOWN => t + 1,
                    SB_PAGEUP => t.saturating_sub(vis),
                    SB_PAGEDOWN => t + vis,
                    SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos.max(0) as usize,
                    SB_TOP => 0,
                    SB_BOTTOM => usize::MAX / 2,
                    _ => t,
                };
                h.scroll_to_row(to);
                r(0)
            }
            WM_UNDO | EM_UNDO => {
                h.undo(false);
                r(1)
            }
            EM_REDO => {
                h.undo(true);
                r(1)
            }
            WM_COPY => {
                h.copy();
                r(0)
            }
            WM_CUT => {
                h.copy();
                h.delete_sel_or(false);
                r(0)
            }
            WM_PASTE => {
                h.paste();
                r(0)
            }
            WM_CLEAR => {
                h.delete_sel_or(false);
                r(0)
            }
            EM_SETSEL => {
                h.anchor = 0;
                h.caret = h.doc.len().saturating_sub(1);
                h.invalidate();
                r(0)
            }
            WM_NCDESTROY => {
                let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Hx;
                if !raw.is_null() {
                    drop(Box::from_raw(raw));
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ---------- public API ----------

pub fn create(parent: HWND, look: Look) -> HWND {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.hex");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            &HSTRING::new(),
            WS_CHILD | WS_VSCROLL | WS_TABSTOP,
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
        let hx = Box::new(Hx {
            hwnd,
            doc: HexDoc::default(),
            caret: 0,
            anchor: 0,
            low: false,
            ascii: false,
            insert: false,
            readonly: false,
            top_row: 0,
            dpi: GetDpiForWindow(hwnd).max(96) as f32,
            view_w: 1.0,
            view_h: 1.0,
            cw: 8.0,
            lh: 16.0,
            size_pt: 11.0,
            zoom: 100,
            format: None,
            res: None,
            look,
            focused: false,
            zones: Vec::new(),
            zones_rev: None,
            dragging: false,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(hx) as isize);
        if let Some(h) = state(hwnd) {
            h.make_format();
            h.resize();
        }
        hwnd
    }
}

pub fn set_bytes(hwnd: HWND, bytes: Vec<u8>, readonly: bool) {
    if let Some(h) = state(hwnd) {
        h.doc = HexDoc::new(bytes);
        h.caret = 0;
        h.anchor = 0;
        h.low = false;
        h.top_row = 0;
        h.readonly = readonly;
        h.update_scrollbar();
        h.invalidate();
    }
}

pub fn bytes(hwnd: HWND) -> Vec<u8> {
    state(hwnd)
        .map(|h| h.doc.bytes().to_vec())
        .unwrap_or_default()
}

pub fn modified(hwnd: HWND) -> bool {
    state(hwnd).is_some_and(|h| h.doc.modified)
}

pub fn set_modified(hwnd: HWND, on: bool) {
    if let Some(h) = state(hwnd) {
        h.doc.modified = on;
    }
}

pub fn set_look(hwnd: HWND, look: Look) {
    if let Some(h) = state(hwnd) {
        h.look = look;
        h.res = None;
        h.invalidate();
    }
}

pub fn set_font(hwnd: HWND, size_pt: f32, zoom: u16) {
    if let Some(h) = state(hwnd) {
        h.size_pt = size_pt;
        h.zoom = zoom;
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
        if dpi != h.dpi {
            h.dpi = dpi;
            h.res = None;
        }
        h.make_format();
        h.resize();
    }
}

pub struct Info {
    pub caret: usize,
    /// The file zone at the caret ("Section .text").
    pub zone: Option<String>,
    pub selected: usize,
    pub len: usize,
    pub insert: bool,
}

pub fn info(hwnd: HWND) -> Option<Info> {
    state(hwnd).map(|h| {
        let (a, b) = h.sel();
        Info {
            caret: h.caret,
            zone: zone_at(&h.zones, h.caret).map(|z| z.label.clone()),
            selected: b - a,
            len: h.doc.len(),
            insert: h.insert,
        }
    })
}

pub fn goto(hwnd: HWND, offset: usize) {
    if let Some(h) = state(hwnd) {
        h.move_to(offset, false);
    }
}
