// SPDX-License-Identifier: AGPL-3.0-or-later
//! The editor: a Win32 control drawn with Direct2D and DirectWrite.
//!
//! It answers the EDIT messages the rest of fast uses (WM_SETTEXT,
//! EM_GETSEL, EM_REPLACESEL, EM_LINEINDEX, WM_UNDO, ...), so it can stand in
//! for a standard edit control. Look and options are set through the
//! functions at the bottom.

use std::cell::{OnceCell, Ref, RefCell, RefMut};
use std::rc::Rc;

use fast_core::FontSpec;
use fast_text::Language;
use fast_text::buffer::Buffer;
use fast_text::highlight::{self, Tok};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::UI::Controls::{
    EM_CANUNDO, EM_GETLINECOUNT, EM_GETMODIFY, EM_GETSEL, EM_LINEFROMCHAR, EM_LINEINDEX,
    EM_REPLACESEL, EM_SCROLLCARET, EM_SETLIMITTEXT, EM_SETMODIFY, EM_SETREADONLY, EM_SETSEL,
    EM_UNDO, SetScrollInfo, ShowScrollBar,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};
use windows_numerics::Vector2;

/// Redo (EDIT has no such message).
pub const EM_REDO: u32 = WM_USER + 0x200;
/// Returns a counter that changes with every edit of the document.
pub const EM_GETVERSION: u32 = WM_USER + 0x201;

/// The text shared by all views of one document (split view).
struct Doc {
    buf: Buffer,
    views: Vec<HWND>,
    version: u64,
}

/// Colors as 0xRRGGBB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub fg: u32,
    pub bg: u32,
    pub selection: u32,
    pub current_line: u32,
    pub gutter_fg: u32,
    pub gutter_bg: u32,
    pub dark: bool,
}

const TOKS: [Tok; 11] = [
    Tok::Keyword,
    Tok::String,
    Tok::Number,
    Tok::Comment,
    Tok::Function,
    Tok::Tag,
    Tok::Attr,
    Tok::Key,
    Tok::Heading,
    Tok::Code,
    Tok::Punct,
];

fn tok_color(t: Tok, dark: bool) -> u32 {
    let (light, night) = match t {
        Tok::Keyword => (0x0000ff, 0x569cd6),
        Tok::String => (0xa31515, 0xce9178),
        Tok::Number => (0x098658, 0xb5cea8),
        Tok::Comment => (0x008000, 0x6a9955),
        Tok::Function => (0x795e26, 0xdcdcaa),
        Tok::Tag => (0x800000, 0x569cd6),
        Tok::Attr => (0xe50000, 0x9cdcfe),
        Tok::Key => (0x0451a5, 0x9cdcfe),
        Tok::Heading => (0x008b8b, 0x30d5c8),
        Tok::Code => (0xa31515, 0xce9178),
        Tok::Punct => (0x808080, 0x808080),
    };
    if dark { night } else { light }
}

pub(crate) fn color(rgb: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xff) as f32 / 255.0,
        g: ((rgb >> 8) & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

pub(crate) fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}

thread_local! {
    static D2D: OnceCell<ID2D1Factory> = const { OnceCell::new() };
    static DW: OnceCell<IDWriteFactory> = const { OnceCell::new() };
}

pub(crate) fn d2d() -> ID2D1Factory {
    D2D.with(|f| {
        f.get_or_init(|| unsafe {
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("Direct2D")
        })
        .clone()
    })
}

pub(crate) fn dwrite() -> IDWriteFactory {
    DW.with(|f| {
        f.get_or_init(|| unsafe {
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).expect("DirectWrite")
        })
        .clone()
    })
}

/// A line as painted lately: its layout and the colors put on it.
struct Cached {
    lay: IDWriteTextLayout,
    /// 0: plain; otherwise the highlighter's state at the line start + 1.
    /// Painting colors the line again only when this changes.
    colors: u16,
}

struct Res {
    rt: crate::gpu::Target,
    fg: ID2D1SolidColorBrush,
    selection: ID2D1SolidColorBrush,
    line: ID2D1SolidColorBrush,
    gutter_fg: ID2D1SolidColorBrush,
    gutter_bg: ID2D1SolidColorBrush,
    toks: Vec<ID2D1SolidColorBrush>,
}

struct Ed {
    hwnd: HWND,
    doc: Rc<RefCell<Doc>>,
    caret: usize,
    anchor: usize,
    /// Remembered x for Up/Down, in document coordinates.
    goal_x: Option<f32>,
    scroll_x: f32,
    scroll_y: f32,
    dpi: f32,
    /// Client size in DIPs.
    view_w: f32,
    view_h: f32,
    res: Option<Res>,
    format: Option<IDWriteTextFormat>,
    font: FontSpec,
    zoom: u16,
    line_h: f32,
    char_w: f32,
    look: Look,
    wrap: bool,
    line_numbers: bool,
    highlight: bool,
    lang: Language,
    readonly: bool,
    /// Wrap mode: height of each line (NaN: not measured yet).
    heights: Vec<f32>,
    tops: Vec<f32>,
    /// Wrap mode: tops are stale from this line on (usize::MAX: none).
    tops_from: usize,
    /// Layouts of lines painted lately (see `line_layout`).
    layouts: RefCell<std::collections::HashMap<usize, Cached>>,
    /// Highlighter state at the start of each line, valid for this prefix.
    states: Vec<u8>,
    max_w: f32,
    caret_on: bool,
    focused: bool,
    dragging: bool,
}

const PAD: f32 = 4.0;
const TIMER_CARET: usize = 1;

impl Ed {
    fn b(&self) -> Ref<'_, Buffer> {
        Ref::map(self.doc.borrow(), |d| &d.buf)
    }

    fn bm(&self) -> RefMut<'_, Buffer> {
        RefMut::map(self.doc.borrow_mut(), |d| &mut d.buf)
    }

    fn len(&self) -> usize {
        self.b().len()
    }

    fn lines(&self) -> usize {
        self.b().line_count()
    }

    /// After an edit here: tell the other views of the document.
    fn changed(&self, line: usize, old_lines: usize, new_lines: usize, all: bool) {
        let views = {
            let mut d = self.doc.borrow_mut();
            d.version += 1;
            d.views.clone()
        };
        for v in views.into_iter().filter(|&v| v != self.hwnd) {
            if let Some(o) = state(v) {
                if all {
                    o.states.clear();
                    o.relayout();
                } else {
                    o.touched(line, old_lines, new_lines);
                }
                let len = o.len();
                o.caret = o.clamp(o.caret.min(len));
                o.anchor = o.clamp(o.anchor.min(len));
                o.update_scrollbars();
                o.invalidate();
            }
        }
    }

    fn sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn px_to_dip(&self, v: i32) -> f32 {
        v as f32 * 96.0 / self.dpi
    }

    fn gutter_w(&self) -> f32 {
        if !self.line_numbers {
            return 0.0;
        }
        let digits = self.lines().to_string().len().max(3) as f32;
        digits * self.char_w + 3.0 * PAD
    }

    fn text_x(&self) -> f32 {
        self.gutter_w() + PAD
    }

    fn wrap_width(&self) -> f32 {
        (self.view_w - self.text_x() - PAD).max(self.char_w * 8.0)
    }

    /// Text format and the font metrics derived from it.
    fn make_format(&mut self) {
        let size = self.font.size_pt * 96.0 / 72.0 * self.zoom as f32 / 100.0;
        let weight = if self.font.bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        let style = if self.font.italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        let fmt = unsafe {
            dwrite().CreateTextFormat(
                &HSTRING::from(&self.font.family),
                None,
                weight,
                style,
                DWRITE_FONT_STRETCH_NORMAL,
                size.max(1.0),
                w!(""),
            )
        };
        let Ok(fmt) = fmt else { return };
        self.format = Some(fmt.clone());
        if let Some(l) = self.layout_of(&[b'0' as u16], f32::MAX) {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = unsafe { l.GetMetrics(&mut m) };
            self.char_w = m.widthIncludingTrailingWhitespace.max(1.0);
            self.line_h = m.height.max(1.0);
        }
        let _ = unsafe { fmt.SetIncrementalTabStop(self.char_w * 4.0) };
        self.relayout();
    }

    fn layout_of(&self, text: &[u16], max_w: f32) -> Option<IDWriteTextLayout> {
        let fmt = self.format.as_ref()?;
        // DirectWrite breaks lines at VT, FF, NEL and U+2028/2029 too; one
        // buffer line must stay one layout line, so these draw as a dot (the
        // same length, offsets do not move).
        let breaks = |c: u16| matches!(c, 0x0b | 0x0c | 0x1c..=0x1e | 0x85 | 0x2028 | 0x2029);
        let shown: std::borrow::Cow<[u16]> = if text.iter().any(|&c| breaks(c)) {
            text.iter()
                .map(|&c| if breaks(c) { 0x00b7 } else { c })
                .collect::<Vec<u16>>()
                .into()
        } else {
            text.into()
        };
        let l = unsafe { dwrite().CreateTextLayout(&shown, fmt, max_w, f32::MAX) }.ok()?;
        let wrapping = if self.wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        };
        let _ = unsafe { l.SetWordWrapping(wrapping) };
        Some(l)
    }

    /// The layout of a line, kept until the text, font or width changes:
    /// repaints for the caret, selection or scrolling reuse it.
    fn line_layout(&self, line: usize) -> Option<IDWriteTextLayout> {
        if let Some(c) = self.layouts.borrow().get(&line) {
            return Some(c.lay.clone());
        }
        let w = if self.wrap {
            self.wrap_width()
        } else {
            f32::MAX
        };
        let l = self.layout_of(self.b().line(line), w)?;
        let mut cache = self.layouts.borrow_mut();
        if cache.len() >= 1024 {
            cache.clear();
        }
        cache.insert(
            line,
            Cached {
                lay: l.clone(),
                colors: 0,
            },
        );
        Some(l)
    }

    /// Everything that depends on sizes: wrapped heights, longest line.
    fn relayout(&mut self) {
        self.layouts.get_mut().clear();
        // ensure_tops sizes it again, only when wrapping.
        self.heights.clear();
        self.tops.clear();
        self.max_w = 0.0;
    }

    /// Wrapped height of a line from its length alone: no layout. Lines on
    /// screen get measured (`measure_visible`); the rest keep the estimate.
    fn estimate(&self, len: usize) -> f32 {
        let rows = (len as f32 * self.char_w / self.wrap_width())
            .ceil()
            .max(1.0);
        rows * self.line_h
    }

    /// Wrap mode: heights of all lines and their tops. A height is either
    /// measured or an estimate, stored negative. Tops are rebuilt from the
    /// first line whose height changed (`tops_from`).
    fn ensure_tops(&mut self) {
        if !self.wrap {
            return;
        }
        let n = self.lines();
        if self.heights.len() != n {
            // Everything new (relayout, new text): estimates from lengths.
            let lens: Vec<usize> = self.b().line_lens().collect();
            self.heights = lens.into_iter().map(|len| -self.estimate(len)).collect();
            self.tops.clear();
        }
        let mut from = self.tops_from;
        if self.tops.len() != n + 1 {
            self.tops = vec![0.0; n + 1];
            from = 0;
        }
        if from <= n {
            // From the line before, not from tops[from]: that one may be stale.
            let mut y = match from {
                0 => 0.0,
                f => self.tops[f - 1] + self.heights[f - 1].abs(),
            };
            for l in from..n {
                self.tops[l] = y;
                y += self.heights[l].abs();
            }
            self.tops[n] = y;
        }
        self.tops_from = usize::MAX;
    }

    /// Wrap mode: the real height of line `l` in place of its estimate.
    /// Marks the tops below as stale; `ensure_tops` brings them up to date.
    fn measure(&mut self, l: usize) {
        if self.heights.get(l).is_none_or(|&h| h >= 0.0) {
            return;
        }
        let h = self
            .line_layout(l)
            .map(|lay| {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = unsafe { lay.GetMetrics(&mut m) };
                m.height
            })
            .unwrap_or(self.line_h)
            .max(self.line_h);
        if h != -self.heights[l] {
            self.tops_from = self.tops_from.min(l);
        }
        self.heights[l] = h;
    }

    /// Wrap mode, before painting: the lines on screen get their real
    /// heights instead of estimates. Lines above keep theirs, so the first
    /// line on screen stays where it is.
    fn measure_visible(&mut self) {
        if !self.wrap {
            return;
        }
        let first = self.line_at_y(self.scroll_y);
        let n = self.lines();
        let bottom = self.scroll_y + self.view_h;
        let mut y = self.tops[first];
        let mut l = first;
        while l < n && y < bottom {
            self.measure(l);
            y += self.heights[l];
            l += 1;
        }
        self.ensure_tops();
    }

    /// Wrap mode, before scrolling to the caret: its line and a screen of
    /// lines above it get real heights, so it lands where it is aimed.
    fn measure_around_caret(&mut self) {
        if !self.wrap {
            return;
        }
        self.ensure_tops();
        let mut l = self.b().line_of(self.caret);
        let mut acc = 0.0;
        loop {
            self.measure(l);
            acc += self.heights[l];
            if acc >= self.view_h || l == 0 {
                break;
            }
            l -= 1;
        }
        self.ensure_tops();
    }

    fn top(&mut self, line: usize) -> f32 {
        if self.wrap {
            self.ensure_tops();
            self.tops[line.min(self.tops.len() - 1)]
        } else {
            line as f32 * self.line_h
        }
    }

    fn height_of(&mut self, line: usize) -> f32 {
        self.top(line + 1) - self.top(line)
    }

    fn doc_h(&mut self) -> f32 {
        let n = self.lines();
        self.top(n)
    }

    fn line_at_y(&mut self, y: f32) -> usize {
        let n = self.lines();
        if y <= 0.0 {
            return 0;
        }
        if !self.wrap {
            return ((y / self.line_h) as usize).min(n - 1);
        }
        self.ensure_tops();
        match self.tops[..n]
            .binary_search_by(|t| t.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Less))
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
        .min(n - 1)
    }

    /// The edited lines changed: forget what was measured from `line` on.
    fn touched(&mut self, line: usize, old_lines: usize, new_lines: usize) {
        // Cached layouts: drop the edited lines, move the ones below.
        let cache = std::mem::take(self.layouts.get_mut());
        *self.layouts.get_mut() = cache
            .into_iter()
            .filter_map(|(l, lay)| {
                if l < line {
                    Some((l, lay))
                } else if l >= line + old_lines {
                    Some((l + new_lines - old_lines, lay))
                } else {
                    None
                }
            })
            .collect();
        self.states.truncate(line + 1);
        if self.wrap && self.heights.len() >= line + old_lines {
            // Estimates for the new lines; paint measures them if visible.
            let est: Vec<f32> = (line..line + new_lines)
                .map(|l| {
                    let b = self.b();
                    -self.estimate(b.line_end(l) - b.line_start(l))
                })
                .collect();
            self.heights.splice(line..line + old_lines, est);
            if self.tops.len() >= line + old_lines {
                self.tops
                    .splice(line..line + old_lines, std::iter::repeat_n(0.0, new_lines));
            }
            self.tops_from = self.tops_from.min(line);
        } else if !self.wrap {
            // Nothing measured per line: only the longest line may change.
            self.max_w = 0.0;
        } else {
            self.relayout();
        }
    }

    fn state_at(&mut self, line: usize) -> u8 {
        if self.states.is_empty() {
            self.states.push(0);
        }
        while self.states.len() <= line {
            let l = self.states.len() - 1;
            let (_, next) = highlight::line(self.lang, self.b().line(l), self.states[l]);
            self.states.push(next);
        }
        self.states[line]
    }

    // ---------- geometry of the caret and hit testing ----------

    /// Caret position in document coordinates: (x, y, height).
    fn pos_of(&mut self, off: usize) -> (f32, f32, f32) {
        let l = self.b().line_of(off);
        let top = self.top(l);
        let x0 = self.text_x();
        let Some(lay) = self.line_layout(l) else {
            return (x0, top, self.line_h);
        };
        let (mut x, mut y) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let col = (off - self.b().line_start(l)) as u32;
        let _ = unsafe { lay.HitTestTextPosition(col, false, &mut x, &mut y, &mut m) };
        (x0 + x, top + y, m.height.max(self.line_h))
    }

    /// Offset at a point in document coordinates.
    fn hit(&mut self, x: f32, y: f32) -> usize {
        if y >= self.doc_h() {
            return self.len();
        }
        let l = self.line_at_y(y);
        let top = self.top(l);
        let start = self.b().line_start(l);
        let len = self.b().line(l).len();
        let Some(lay) = self.line_layout(l) else {
            return start;
        };
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let _ = unsafe {
            lay.HitTestPoint(
                x - self.text_x(),
                y - top,
                &mut trailing,
                &mut inside,
                &mut m,
            )
        };
        let mut col = m.textPosition as usize;
        if trailing.as_bool() {
            col += m.length as usize;
        }
        start + col.min(len)
    }

    /// Clamp an offset out of a CRLF pair or a surrogate pair.
    fn clamp(&self, off: usize) -> usize {
        let off = off.min(self.len());
        let l = self.b().line_of(off);
        let end = self.b().line_end(l);
        if off > end { end } else { off }
    }

    // ---------- scrolling ----------

    fn scroll_to(&mut self, x: f32, y: f32) {
        let max_y = (self.doc_h() - self.view_h + self.line_h).max(0.0);
        let max_x = if self.wrap {
            0.0
        } else {
            (self.max_w + self.text_x() + 2.0 * self.char_w - self.view_w).max(0.0)
        };
        let old_y = self.scroll_y;
        self.scroll_y = y.clamp(0.0, max_y);
        self.scroll_x = x.clamp(0.0, max_x);
        if self.scroll_y != old_y {
            // EN_VSCROLL, posted: the parent may ask this view for its lines.
            if let Ok(parent) = unsafe { GetParent(self.hwnd) } {
                let _ = unsafe {
                    PostMessageW(
                        Some(parent),
                        WM_COMMAND,
                        WPARAM(0x602 << 16),
                        LPARAM(self.hwnd.0 as isize),
                    )
                };
            }
        }
        self.update_scrollbars();
        self.invalidate();
    }

    fn ensure_visible(&mut self) {
        self.measure_around_caret();
        let (x, y, h) = self.pos_of(self.caret);
        let mut sy = self.scroll_y;
        if y < sy {
            sy = y;
        } else if y + h > sy + self.view_h {
            sy = y + h - self.view_h;
        }
        let mut sx = self.scroll_x;
        if !self.wrap {
            let left = self.text_x();
            let margin = self.char_w * 4.0;
            if x - sx < left {
                sx = (x - left - margin).max(0.0);
            } else if x - sx > self.view_w - self.char_w * 2.0 {
                sx = x - self.view_w + margin;
            }
            self.max_w = self.max_w.max(x - self.text_x());
        }
        self.scroll_to(sx, sy);
    }

    fn update_scrollbars(&mut self) {
        let doc_h = self.doc_h() + self.line_h;
        let v = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: doc_h as i32,
            nPage: self.view_h.max(1.0) as u32,
            nPos: self.scroll_y as i32,
            nTrackPos: 0,
        };
        unsafe { SetScrollInfo(self.hwnd, SB_VERT, &v, true) };
        if !self.wrap {
            let hmax = self.max_w + self.text_x() + 2.0 * self.char_w;
            let hs = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
                nMin: 0,
                nMax: hmax as i32,
                nPage: self.view_w.max(1.0) as u32,
                nPos: self.scroll_x as i32,
                nTrackPos: 0,
            };
            unsafe { SetScrollInfo(self.hwnd, SB_HORZ, &hs, true) };
        }
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    // ---------- editing ----------

    fn set_text(&mut self, text: &[u16]) {
        self.bm().set_text(text);
        self.after_set();
    }

    /// A whole new text is in the buffer: caret, scroll and layout from the top.
    fn after_set(&mut self) {
        self.changed(0, 0, 0, true);
        self.caret = 0;
        self.anchor = 0;
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
        self.states.clear();
        self.relayout();
        self.update_scrollbars();
        self.invalidate();
    }

    /// Replace the selection. `typing` merges single characters for undo.
    fn insert(&mut self, text: &[u16], typing: bool) {
        if self.readonly {
            return;
        }
        let (a, b) = self.sel();
        let line = self.b().line_of(a);
        let old_lines = self.b().line_of(b) - line + 1;
        let caret = self
            .bm()
            .replace(a, b, text, (self.anchor, self.caret), typing);
        let new_lines = self.b().line_of(caret) - line + 1;
        self.touched(line, old_lines, new_lines);
        self.changed(line, old_lines, new_lines, false);
        self.caret = caret;
        self.anchor = caret;
        self.goal_x = None;
        self.ensure_visible();
    }

    fn delete_range(&mut self, a: usize, b: usize) {
        if a == b {
            return;
        }
        self.anchor = a;
        self.caret = b;
        self.insert(&[], false);
    }

    fn undo(&mut self, redo: bool) {
        if self.readonly {
            return;
        }
        let r = if redo {
            self.bm().redo()
        } else {
            self.bm().undo()
        };
        if let Some((a, c)) = r {
            self.states.clear();
            self.changed(0, 0, 0, true);
            self.relayout();
            self.anchor = a.min(self.len());
            self.caret = c.min(self.len());
            self.ensure_visible();
        }
    }

    fn selected(&self) -> Vec<u16> {
        let (a, b) = self.sel();
        self.b().range(a, b)
    }

    fn copy(&self) {
        let (a, b) = self.sel();
        if a == b {
            return;
        }
        let mut data = self.selected();
        data.push(0);
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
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

    fn paste(&mut self) {
        let mut text = Vec::new();
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return;
            }
            if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
                let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if !p.is_null() {
                    let mut n = 0;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    text = std::slice::from_raw_parts(p, n).to_vec();
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
            let _ = CloseClipboard();
        }
        let s = fast_text::to_crlf(&String::from_utf16_lossy(&text));
        self.insert(&s.encode_utf16().collect::<Vec<_>>(), false);
    }

    // ---------- moving ----------

    fn move_to(&mut self, off: usize, extend: bool, keep_goal: bool) {
        self.caret = self.clamp(off);
        if !extend {
            self.anchor = self.caret;
        }
        if !keep_goal {
            self.goal_x = None;
        }
        self.caret_on = true;
        self.ensure_visible();
    }

    fn vertical(&mut self, dy: f32, extend: bool) {
        let (x, y, h) = self.pos_of(self.caret);
        let gx = *self.goal_x.get_or_insert(x);
        let target = y + h / 2.0 + dy;
        let off = if target < 0.0 {
            0
        } else {
            self.hit(gx, target)
        };
        self.move_to(off, extend, true);
    }

    fn key(&mut self, vk: VIRTUAL_KEY) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let (a, b) = self.sel();
        let line = self.b().line_of(self.caret);
        match vk {
            VK_LEFT => {
                let to = if !shift && a != b {
                    a
                } else if ctrl {
                    self.b().word_left(self.caret)
                } else {
                    self.b().prev(self.caret)
                };
                self.move_to(to, shift, false);
            }
            VK_RIGHT => {
                let to = if !shift && a != b {
                    b
                } else if ctrl {
                    self.b().word_right(self.caret)
                } else {
                    self.b().next(self.caret)
                };
                self.move_to(to, shift, false);
            }
            VK_UP if ctrl => self.scroll_to(self.scroll_x, self.scroll_y - self.line_h),
            VK_DOWN if ctrl => self.scroll_to(self.scroll_x, self.scroll_y + self.line_h),
            VK_UP => self.vertical(-self.line_h, shift),
            VK_DOWN => self.vertical(self.line_h, shift),
            VK_PRIOR => {
                let dy = self.view_h - self.line_h;
                self.scroll_to(self.scroll_x, self.scroll_y - dy);
                self.vertical(-dy, shift);
            }
            VK_NEXT => {
                let dy = self.view_h - self.line_h;
                self.scroll_to(self.scroll_x, self.scroll_y + dy);
                self.vertical(dy, shift);
            }
            VK_HOME => {
                let to = if ctrl {
                    0
                } else {
                    // First press: after the indent; second press: column 0.
                    let start = self.b().line_start(line);
                    let indented = start + self.b().indent(line).len();
                    if self.caret == indented {
                        start
                    } else {
                        indented
                    }
                };
                self.move_to(to, shift, false);
            }
            VK_END => {
                let to = if ctrl {
                    self.len()
                } else {
                    self.b().line_end(line)
                };
                self.move_to(to, shift, false);
            }
            VK_DELETE => {
                if shift {
                    self.copy();
                    self.delete_range(a, b);
                } else if a != b {
                    self.delete_range(a, b);
                } else {
                    let to = if ctrl {
                        self.b().word_right(self.caret)
                    } else {
                        self.b().next(self.caret)
                    };
                    self.delete_range(self.caret, to);
                }
            }
            VK_BACK if ctrl => {
                if a != b {
                    self.delete_range(a, b);
                } else {
                    let from = self.b().word_left(self.caret);
                    self.delete_range(from, self.caret);
                }
            }
            VK_INSERT if ctrl => self.copy(),
            VK_INSERT if shift => self.paste(),
            _ if ctrl => match vk.0 as u8 {
                b'Z' if shift => self.undo(true),
                b'Z' => self.undo(false),
                b'Y' => self.undo(true),
                b'X' => {
                    self.copy();
                    self.delete_range(a, b);
                }
                b'C' => self.copy(),
                b'V' => self.paste(),
                b'A' => {
                    self.anchor = 0;
                    self.caret = self.len();
                    self.invalidate();
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn char(&mut self, c: u16) {
        let (a, b) = self.sel();
        match c {
            0x08 => {
                if a != b {
                    self.delete_range(a, b);
                } else {
                    let from = self.b().prev(self.caret);
                    self.delete_range(from, self.caret);
                }
            }
            0x0d => {
                let mut s: Vec<u16> = vec![b'\r' as u16, b'\n' as u16];
                s.extend(self.b().indent(self.b().line_of(a)));
                self.insert(&s, false);
            }
            0x09 => self.insert(&[c], true),
            c if c >= 0x20 && c != 0x7f => self.insert(&[c], true),
            _ => {}
        }
    }

    // ---------- painting ----------

    fn make_res(&mut self) -> Option<()> {
        if self.res.is_some() {
            return Some(());
        }
        // Colored layouts point at the old brushes.
        self.layouts.get_mut().clear();
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) }.ok()?;
        let rt = crate::gpu::Target::new(
            self.hwnd,
            rc.right.max(1) as u32,
            rc.bottom.max(1) as u32,
            self.dpi,
        )?;
        let brush = |c: u32| unsafe { rt.CreateSolidColorBrush(&color(c), None) }.ok();
        let l = self.look;
        let toks = TOKS
            .iter()
            .map(|&t| brush(tok_color(t, l.dark)))
            .collect::<Option<Vec<_>>>()?;
        self.res = Some(Res {
            fg: brush(l.fg)?,
            selection: brush(l.selection)?,
            line: brush(l.current_line)?,
            gutter_fg: brush(l.gutter_fg)?,
            gutter_bg: brush(l.gutter_bg)?,
            toks,
            rt,
        });
        Some(())
    }

    fn paint(&mut self) {
        if self.format.is_none() || self.make_res().is_none() {
            return;
        }
        self.measure_visible();
        let res = self.res.take().unwrap();
        let rt = &res.rt;
        let (sa, sb) = self.sel();
        let caret_line = self.b().line_of(self.caret);
        let gutter = self.gutter_w();
        let x0 = self.text_x() - self.scroll_x;
        let first = self.line_at_y(self.scroll_y);
        let n = self.lines();
        let mut numbers: Vec<(usize, f32)> = Vec::new();
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color(self.look.bg)));
            rt.PushAxisAlignedClip(
                &rect(gutter, 0.0, self.view_w, self.view_h),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            let mut l = first;
            let mut y = self.top(first) - self.scroll_y;
            while l < n && y < self.view_h {
                let h = self.height_of(l);
                let start = self.b().line_start(l);
                let end = self.b().line_end(l);
                let next = if l + 1 < n {
                    self.b().line_start(l + 1)
                } else {
                    self.len() + 1
                };
                if sa == sb && l == caret_line {
                    rt.FillRectangle(&rect(gutter, y, self.view_w, y + h), &res.line);
                }
                if let Some(lay) = self.line_layout(l) {
                    // selection
                    if sa < next && sb > start {
                        let a = sa.max(start) - start;
                        let b = sb.min(end).max(sa.max(start)) - start;
                        if b > a {
                            let mut buf = [DWRITE_HIT_TEST_METRICS::default(); 32];
                            let mut count = 0;
                            if lay
                                .HitTestTextRange(
                                    a as u32,
                                    (b - a) as u32,
                                    x0,
                                    y,
                                    Some(&mut buf),
                                    &mut count,
                                )
                                .is_ok()
                            {
                                for m in &buf[..(count as usize).min(32)] {
                                    rt.FillRectangle(
                                        &rect(m.left, m.top, m.left + m.width, m.top + m.height),
                                        &res.selection,
                                    );
                                }
                            }
                        }
                        if sb > end && sa <= end {
                            // the line break is selected too
                            let mut ex = 0.0;
                            let mut ey = 0.0;
                            let mut m = DWRITE_HIT_TEST_METRICS::default();
                            let _ = lay.HitTestTextPosition(
                                (end - start) as u32,
                                false,
                                &mut ex,
                                &mut ey,
                                &mut m,
                            );
                            let top = y + ey;
                            rt.FillRectangle(
                                &rect(x0 + ex, top, x0 + ex + self.char_w * 0.6, top + self.line_h),
                                &res.selection,
                            );
                        }
                    }
                    // highlighting, only when the line's colors changed: a
                    // repaint for the caret or scrolling reuses them.
                    let want: u16 = if self.highlight && self.lang != Language::Plain {
                        self.state_at(l) as u16 + 1
                    } else {
                        0
                    };
                    let had = self.layouts.borrow().get(&l).map_or(u16::MAX, |c| c.colors);
                    if want != had {
                        if let Some(c) = self.layouts.borrow_mut().get_mut(&l) {
                            c.colors = want;
                        }
                    }
                    if want != had && (want != 0 || had != 0) {
                        let st = want.saturating_sub(1) as highlight::State;
                        let spans = if want == 0 {
                            Vec::new()
                        } else {
                            highlight::line(self.lang, self.b().line(l), st).0
                        };
                        // Start from plain text: the old colors may be wrong.
                        let all = DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: u32::MAX,
                        };
                        let _ = lay.SetDrawingEffect(None::<&windows::core::IUnknown>, all);
                        let _ = lay.SetFontWeight(
                            if self.font.bold {
                                DWRITE_FONT_WEIGHT_BOLD
                            } else {
                                DWRITE_FONT_WEIGHT_NORMAL
                            },
                            all,
                        );
                        for sp in spans {
                            let range = DWRITE_TEXT_RANGE {
                                startPosition: sp.start as u32,
                                length: (sp.end - sp.start) as u32,
                            };
                            if let Some(i) = TOKS.iter().position(|&t| t == sp.tok) {
                                let _ = lay.SetDrawingEffect(&res.toks[i], range);
                            }
                            if sp.tok == Tok::Heading {
                                let _ = lay.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                            }
                        }
                    }
                    // Each line stays in its own band: stacked combining marks
                    // or tall fallback glyphs must not spill onto neighbours.
                    rt.PushAxisAlignedClip(
                        &rect(gutter, y, self.view_w, y + h),
                        D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                    rt.DrawTextLayout(
                        Vector2 { x: x0, y },
                        &lay,
                        &res.fg,
                        D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    );
                    rt.PopAxisAlignedClip();
                    if !self.wrap {
                        let mut m = DWRITE_TEXT_METRICS::default();
                        if lay.GetMetrics(&mut m).is_ok()
                            && m.widthIncludingTrailingWhitespace > self.max_w
                        {
                            self.max_w = m.widthIncludingTrailingWhitespace;
                        }
                    }
                }
                numbers.push((l, y));
                y += h;
                l += 1;
            }
            // caret
            if self.focused && self.caret_on {
                let (cx, cy, ch) = self.pos_of(self.caret);
                let x = cx - self.scroll_x;
                let y = cy - self.scroll_y;
                let w = (96.0 / self.dpi).max(1.0) * 2.0;
                rt.FillRectangle(&rect(x, y, x + w, y + ch), &res.fg);
            }
            rt.PopAxisAlignedClip();
            // gutter
            if self.line_numbers {
                rt.FillRectangle(&rect(0.0, 0.0, gutter, self.view_h), &res.gutter_bg);
                for (l, y) in numbers {
                    let s: Vec<u16> = (l + 1).to_string().encode_utf16().collect();
                    if let Some(lay) = self.layout_of(&s, f32::MAX) {
                        let mut m = DWRITE_TEXT_METRICS::default();
                        let _ = lay.GetMetrics(&mut m);
                        let brush = if l == caret_line {
                            &res.fg
                        } else {
                            &res.gutter_fg
                        };
                        rt.DrawTextLayout(
                            Vector2 {
                                x: gutter - 2.0 * PAD - m.width,
                                y,
                            },
                            &lay,
                            brush,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
            }
            let r = rt.end();
            if r.as_ref()
                .is_err_and(|e| e.code() == D2DERR_RECREATE_TARGET)
            {
                return; // res dropped: rebuilt on the next paint
            }
        }
        self.res = Some(res);
        self.update_scrollbars();
    }

    fn resize(&mut self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        self.view_w = self.px_to_dip(rc.right);
        self.view_h = self.px_to_dip(rc.bottom);
        if let Some(r) = &self.res {
            r.rt.resize(rc.right.max(1) as u32, rc.bottom.max(1) as u32);
        }
        if self.wrap {
            self.relayout();
        }
        self.update_scrollbars();
        self.invalidate();
    }

    fn context_menu(&mut self, x: i32, y: i32) {
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let (a, b) = self.sel();
            let has_sel = a != b;
            let add = |id: usize, text: PCWSTR, on: bool| {
                let _ = AppendMenuW(
                    m,
                    if on { MF_STRING } else { MF_STRING | MF_GRAYED },
                    id,
                    text,
                );
            };
            add(1, w!("&Undo"), !self.readonly && self.b().can_undo());
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            add(2, w!("Cu&t"), !self.readonly && has_sel);
            add(3, w!("&Copy"), has_sel);
            add(4, w!("&Paste"), !self.readonly);
            add(5, w!("&Delete"), !self.readonly && has_sel);
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
            add(6, w!("Select &All"), true);
            let cmd = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                x,
                y,
                None,
                self.hwnd,
                None,
            )
            .0;
            let _ = DestroyMenu(m);
            match cmd {
                1 => self.undo(false),
                2 => {
                    self.copy();
                    self.delete_range(a, b);
                }
                3 => self.copy(),
                4 => self.paste(),
                5 => self.delete_range(a, b),
                6 => {
                    self.anchor = 0;
                    self.caret = self.len();
                    self.invalidate();
                }
                _ => {}
            }
        }
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Ed> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Ed;
    unsafe { p.as_mut() }
}

fn xy(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xffff) as i16 as i32,
        ((lp.0 >> 16) & 0xffff) as i16 as i32,
    )
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(e) = state(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    let r = |v: isize| LRESULT(v);
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                e.paint();
                let _ = EndPaint(hwnd, &ps);
                r(0)
            }
            WM_ERASEBKGND => r(1),
            WM_SIZE => {
                e.resize();
                r(0)
            }
            WM_GETDLGCODE => {
                r((DLGC_WANTALLKEYS | DLGC_WANTARROWS | DLGC_WANTCHARS | DLGC_WANTTAB) as isize)
            }
            WM_SETFOCUS => {
                e.focused = true;
                // Tell the main window which view is active (EN_SETFOCUS).
                if let Ok(parent) = GetParent(hwnd) {
                    SendMessageW(
                        parent,
                        WM_COMMAND,
                        Some(WPARAM(0x100 << 16)),
                        Some(LPARAM(hwnd.0 as isize)),
                    );
                }
                e.caret_on = true;
                SetTimer(
                    Some(hwnd),
                    TIMER_CARET,
                    GetCaretBlinkTime().clamp(200, 2000),
                    None,
                );
                e.invalidate();
                r(0)
            }
            WM_KILLFOCUS => {
                e.focused = false;
                let _ = KillTimer(Some(hwnd), TIMER_CARET);
                e.invalidate();
                r(0)
            }
            WM_TIMER if wp.0 == TIMER_CARET => {
                e.caret_on = !e.caret_on;
                e.invalidate();
                r(0)
            }
            WM_KEYDOWN => {
                e.caret_on = true;
                if e.key(VIRTUAL_KEY(wp.0 as u16)) {
                    r(0)
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                }
            }
            WM_CHAR => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let c = wp.0 as u16;
                // Ctrl+letters arrive as control characters; keys handle them.
                if !(ctrl && c < 0x20 && c != 0x0d) && c != 0x7f {
                    e.char(c);
                }
                r(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let _ = SetFocus(Some(hwnd));
                SetCapture(hwnd);
                let (px, py) = xy(lp);
                let (x, y) = (e.px_to_dip(px), e.px_to_dip(py));
                let shift = (wp.0 & 0x4) != 0;
                let doc_y = y + e.scroll_y;
                if x < e.gutter_w() {
                    let l = e.line_at_y(doc_y);
                    let start = e.b().line_start(l);
                    let next = if l + 1 < e.lines() {
                        e.b().line_start(l + 1)
                    } else {
                        e.len()
                    };
                    e.anchor = if shift { e.anchor } else { start };
                    e.move_to(next, true, false);
                } else {
                    let off = e.hit(x + e.scroll_x, doc_y);
                    if msg == WM_LBUTTONDBLCLK {
                        let (a, b) = e.b().word_at(off);
                        e.anchor = a;
                        e.move_to(b, true, false);
                    } else {
                        e.move_to(off, shift, false);
                    }
                }
                e.dragging = true;
                r(0)
            }
            WM_MOUSEMOVE if e.dragging => {
                let (px, py) = xy(lp);
                let (x, y) = (e.px_to_dip(px), e.px_to_dip(py));
                if y < 0.0 {
                    e.scroll_to(e.scroll_x, e.scroll_y - e.line_h);
                } else if y > e.view_h {
                    e.scroll_to(e.scroll_x, e.scroll_y + e.line_h);
                }
                let off = e.hit(x + e.scroll_x, y.clamp(0.0, e.view_h) + e.scroll_y);
                e.move_to(off, true, false);
                r(0)
            }
            WM_LBUTTONUP => {
                e.dragging = false;
                let _ = ReleaseCapture();
                r(0)
            }
            WM_CONTEXTMENU => {
                let (mut x, mut y) = xy(lp);
                if x == -1 && y == -1 {
                    let (cx, cy, ch) = e.pos_of(e.caret);
                    let mut pt = POINT {
                        x: ((cx - e.scroll_x) * e.dpi / 96.0) as i32,
                        y: ((cy - e.scroll_y + ch) * e.dpi / 96.0) as i32,
                    };
                    let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut pt);
                    (x, y) = (pt.x, pt.y);
                }
                e.context_menu(x, y);
                r(0)
            }
            WM_SETCURSOR => {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let over_gutter = e.px_to_dip(pt.x) < e.gutter_w();
                let cur = if over_gutter { IDC_ARROW } else { IDC_IBEAM };
                if (lp.0 & 0xffff) as u32 == HTCLIENT {
                    SetCursor(LoadCursorW(None, cur).ok());
                    return r(1);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                let ctrl = (wp.0 & 0x8) != 0;
                if ctrl && msg == WM_MOUSEWHEEL {
                    // zoom: let the main window handle it as a menu command
                    let id = if delta > 0.0 { 401 } else { 402 };
                    if let Ok(parent) = GetParent(hwnd) {
                        let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(id), LPARAM(0));
                    }
                } else if msg == WM_MOUSEWHEEL {
                    e.scroll_to(e.scroll_x, e.scroll_y - delta * 3.0 * e.line_h);
                } else {
                    e.scroll_to(e.scroll_x + delta * 4.0 * e.char_w, e.scroll_y);
                }
                r(0)
            }
            WM_VSCROLL | WM_HSCROLL => {
                let vert = msg == WM_VSCROLL;
                let bar = if vert { SB_VERT } else { SB_HORZ };
                let mut si = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_ALL,
                    ..Default::default()
                };
                let _ = GetScrollInfo(hwnd, bar, &mut si);
                let (cur, step, page) = if vert {
                    (e.scroll_y, e.line_h, e.view_h - e.line_h)
                } else {
                    (e.scroll_x, e.char_w * 4.0, e.view_w * 0.8)
                };
                let to = match SCROLLBAR_COMMAND((wp.0 & 0xffff) as i32) {
                    SB_LINEUP => cur - step,
                    SB_LINEDOWN => cur + step,
                    SB_PAGEUP => cur - page,
                    SB_PAGEDOWN => cur + page,
                    SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos as f32,
                    SB_TOP => 0.0,
                    SB_BOTTOM => f32::MAX,
                    _ => cur,
                };
                if vert {
                    e.scroll_to(e.scroll_x, to);
                } else {
                    e.scroll_to(to, e.scroll_y);
                }
                r(0)
            }
            // ---- EDIT compatibility ----
            WM_SETTEXT => {
                let p = PCWSTR(lp.0 as *const u16);
                let text: &[u16] = if p.is_null() { &[] } else { p.as_wide() };
                e.set_text(text);
                r(1)
            }
            WM_GETTEXTLENGTH => r(e.len() as isize),
            WM_GETTEXT => {
                let max = wp.0;
                if max == 0 || lp.0 == 0 {
                    return r(0);
                }
                let n = e.len().min(max - 1);
                let dst = lp.0 as *mut u16;
                // Block by block into the caller's buffer.
                let mut done = 0;
                for chunk in e.b().chunks() {
                    let k = chunk.len().min(n - done);
                    std::ptr::copy_nonoverlapping(chunk.as_ptr(), dst.add(done), k);
                    done += k;
                    if done == n {
                        break;
                    }
                }
                *dst.add(n) = 0;
                r(n as isize)
            }
            EM_GETSEL => {
                let (a, b) = e.sel();
                if wp.0 != 0 {
                    *(wp.0 as *mut u32) = a as u32;
                }
                if lp.0 != 0 {
                    *(lp.0 as *mut u32) = b as u32;
                }
                r(((b.min(0xffff) << 16) | a.min(0xffff)) as isize)
            }
            EM_SETSEL => {
                let len = e.len();
                let a = wp.0 as isize;
                let b = lp.0;
                if a < 0 {
                    e.anchor = e.caret;
                } else {
                    let a = e.clamp(a as usize);
                    let b = if b < 0 { len } else { e.clamp(b as usize) };
                    e.anchor = a;
                    e.caret = b;
                }
                e.goal_x = None;
                e.invalidate();
                r(0)
            }
            EM_REPLACESEL => {
                let p = PCWSTR(lp.0 as *const u16);
                if !p.is_null() {
                    let was = e.readonly;
                    e.readonly = false;
                    e.insert(p.as_wide(), false);
                    e.readonly = was;
                }
                r(0)
            }
            EM_GETMODIFY => r(e.b().modified as isize),
            EM_SETMODIFY => {
                e.bm().modified = wp.0 != 0;
                r(0)
            }
            EM_SETREADONLY => {
                e.readonly = wp.0 != 0;
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let ro = ES_READONLY as isize;
                SetWindowLongPtrW(
                    hwnd,
                    GWL_STYLE,
                    if e.readonly { style | ro } else { style & !ro },
                );
                r(1)
            }
            EM_LINEFROMCHAR => {
                let off = if wp.0 as isize == -1 { e.caret } else { wp.0 };
                r(e.b().line_of(off) as isize)
            }
            EM_LINEINDEX => {
                let line = if wp.0 as isize == -1 {
                    e.b().line_of(e.caret)
                } else {
                    wp.0
                };
                if line >= e.lines() {
                    r(-1)
                } else {
                    r(e.b().line_start(line) as isize)
                }
            }
            EM_GETLINECOUNT => r(e.lines() as isize),
            EM_SCROLLCARET => {
                e.ensure_visible();
                r(1)
            }
            EM_CANUNDO => r(e.b().can_undo() as isize),
            EM_GETVERSION => r(e.doc.borrow().version as isize),
            EM_SETLIMITTEXT | WM_SETFONT => r(0),
            WM_UNDO | EM_UNDO => {
                e.undo(false);
                r(1)
            }
            EM_REDO => {
                e.undo(true);
                r(1)
            }
            WM_COPY => {
                e.copy();
                r(0)
            }
            WM_CUT => {
                let (a, b) = e.sel();
                e.copy();
                e.delete_range(a, b);
                r(0)
            }
            WM_PASTE => {
                e.paste();
                r(0)
            }
            WM_CLEAR => {
                let (a, b) = e.sel();
                e.delete_range(a, b);
                r(0)
            }
            WM_NCDESTROY => {
                e.doc.borrow_mut().views.retain(|&v| v != hwnd);
                let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Ed;
                if !p.is_null() {
                    drop(Box::from_raw(p));
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ---------- public API ----------

pub fn create(parent: HWND, look: Look) -> HWND {
    create_view(parent, look, None)
}

/// A view; with `share`, a second view of that editor's document (split view).
pub fn create_view(parent: HWND, look: Look, share: Option<HWND>) -> HWND {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.editor");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: hinst,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_HSCROLL | WS_TABSTOP,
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
        let ed = Box::new(Ed {
            hwnd,
            doc: match share.and_then(state) {
                Some(o) => {
                    o.doc.borrow_mut().views.push(hwnd);
                    o.doc.clone()
                }
                None => Rc::new(RefCell::new(Doc {
                    buf: Buffer::new(),
                    views: vec![hwnd],
                    version: 0,
                })),
            },
            caret: 0,
            anchor: 0,
            goal_x: None,
            scroll_x: 0.0,
            scroll_y: 0.0,
            dpi: GetDpiForWindow(hwnd).max(96) as f32,
            view_w: 1.0,
            view_h: 1.0,
            res: None,
            format: None,
            font: FontSpec::default(),
            zoom: 100,
            line_h: 16.0,
            char_w: 8.0,
            look,
            wrap: false,
            line_numbers: false,
            highlight: false,
            lang: Language::Plain,
            readonly: false,
            heights: Vec::new(),
            tops: Vec::new(),
            tops_from: usize::MAX,
            layouts: RefCell::default(),
            states: Vec::new(),
            max_w: 0.0,
            caret_on: true,
            focused: false,
            dragging: false,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(ed) as isize);
        if let Some(e) = state(hwnd) {
            e.make_format();
            e.resize();
        }
        hwnd
    }
}

pub fn set_font(hwnd: HWND, font: &FontSpec, zoom: u16) {
    if let Some(e) = state(hwnd) {
        e.font = font.clone();
        e.zoom = zoom;
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
        if dpi != e.dpi {
            e.dpi = dpi;
            e.res = None;
        }
        e.make_format();
        e.resize();
        e.ensure_visible();
    }
}

/// Visible lines and their tops in DIPs from the top of the view.
pub fn visible_lines(hwnd: HWND) -> Vec<(usize, f32)> {
    let Some(e) = state(hwnd) else {
        return Vec::new();
    };
    let n = e.lines();
    let mut l = e.line_at_y(e.scroll_y);
    let mut out = Vec::new();
    while l < n {
        let y = e.top(l) - e.scroll_y;
        if y >= e.view_h {
            break;
        }
        out.push((l, y));
        l += 1;
    }
    out
}

/// Like WM_SETTEXT, with a buffer built elsewhere (for example decoded
/// straight from a file): no copy of the text on the way.
pub fn set_buffer(hwnd: HWND, buf: Buffer) {
    if let Some(e) = state(hwnd) {
        *e.bm() = buf;
        e.after_set();
    }
}

pub fn set_look(hwnd: HWND, look: Look) {
    if let Some(e) = state(hwnd) {
        e.look = look;
        e.res = None;
        e.invalidate();
    }
}

pub fn set_options(hwnd: HWND, wrap: bool, line_numbers: bool, highlight: bool, lang: Language) {
    if let Some(e) = state(hwnd) {
        if (e.wrap, e.line_numbers, e.highlight, e.lang) == (wrap, line_numbers, highlight, lang) {
            return;
        }
        let wrap_changed = e.wrap != wrap;
        e.wrap = wrap;
        e.line_numbers = line_numbers;
        e.highlight = highlight;
        if e.lang != lang {
            e.lang = lang;
            e.states.clear();
        }
        if wrap_changed {
            e.scroll_x = 0.0;
            let _ = unsafe { ShowScrollBar(hwnd, SB_HORZ, !wrap) };
        }
        e.relayout();
        e.resize();
        e.ensure_visible();
    }
}
