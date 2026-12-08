// SPDX-License-Identifier: AGPL-3.0-or-later
//! Markdown preview: a read-only pane drawn with Direct2D and DirectWrite.

use fast_core::FontSpec;
use fast_text::markdown::{self, Block, Kind, Run};
use windows::Win32::Foundation::*;

use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::SetScrollInfo;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};
use windows_numerics::Vector2;

use crate::editor::{color, dwrite, rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub fg: u32,
    pub bg: u32,
    pub dark: bool,
}

const PAD: f32 = 16.0;
const LIST_STEP: f32 = 22.0;
const QUOTE_STEP: f32 = 16.0;
const CELL_PAD: f32 = 6.0;
const CODE_PAD: f32 = 10.0;

struct Res {
    rt: crate::gpu::Target,
    fg: ID2D1SolidColorBrush,
    muted: ID2D1SolidColorBrush,
    link: ID2D1SolidColorBrush,
    code_bg: ID2D1SolidColorBrush,
    rule: ID2D1SolidColorBrush,
    bg: ID2D1SolidColorBrush,
}

#[derive(Default)]
struct Laid {
    layout: Option<IDWriteTextLayout>,
    marker: Option<IDWriteTextLayout>,
    /// The box of a task list item: `Some(true)` when checked.
    task: Option<bool>,
    /// Baseline of the first line, from the top of the block.
    baseline: f32,
    cells: Vec<IDWriteTextLayout>,
    /// Height of the block itself and the space below it.
    height: f32,
    gap: f32,
    x: f32,
    links: Vec<(u32, u32, String)>,
    codes: Vec<(u32, u32)>,
}

struct Pv {
    hwnd: HWND,
    blocks: Vec<Block>,
    laid: Vec<Laid>,
    tops: Vec<f32>,
    laid_w: f32,
    scroll_y: f32,
    dpi: f32,
    view_w: f32,
    view_h: f32,
    base: f32,
    mono: String,
    look: Look,
    res: Option<Res>,
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn format(family: &str, size: f32, bold: bool) -> Option<IDWriteTextFormat> {
    let weight = if bold {
        DWRITE_FONT_WEIGHT_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    unsafe {
        dwrite()
            .CreateTextFormat(
                &HSTRING::from(family),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size.max(1.0),
                w!(""),
            )
            .ok()
    }
}

fn layout(text: &str, fmt: &IDWriteTextFormat, width: f32) -> Option<IDWriteTextLayout> {
    let w: Vec<u16> = text.encode_utf16().collect();
    unsafe { dwrite().CreateTextLayout(&w, fmt, width.max(10.0), f32::MAX) }.ok()
}

fn height(l: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    let _ = unsafe { l.GetMetrics(&mut m) };
    m.height
}

/// Baseline of the first line.
fn baseline(l: &IDWriteTextLayout) -> Option<f32> {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { l.GetMetrics(&mut m) }.ok()?;
    let mut lines = vec![DWRITE_LINE_METRICS::default(); m.lineCount.max(1) as usize];
    let mut n = 0;
    unsafe { l.GetLineMetrics(Some(&mut lines), &mut n) }.ok()?;
    lines.first().map(|f| f.baseline)
}

const BODY: &str = "Segoe UI";

impl Pv {
    fn styled(
        &self,
        runs: &[Run],
        fmt: &IDWriteTextFormat,
        width: f32,
        laid: &mut Laid,
    ) -> Option<IDWriteTextLayout> {
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let l = layout(&text, fmt, width)?;
        let mono = HSTRING::from(&self.mono);
        let mut pos = 0u32;
        for r in runs {
            let len = r.text.encode_utf16().count() as u32;
            let range = DWRITE_TEXT_RANGE {
                startPosition: pos,
                length: len,
            };
            unsafe {
                if r.bold {
                    let _ = l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                }
                if r.italic {
                    let _ = l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                }
                if r.strike {
                    let _ = l.SetStrikethrough(true, range);
                }
                if r.code {
                    let _ = l.SetFontFamilyName(&mono, range);
                    laid.codes.push((pos, len));
                }
                if let Some(url) = &r.link {
                    let _ = l.SetUnderline(true, range);
                    laid.links.push((pos, len, url.clone()));
                }
            }
            pos += len;
        }
        Some(l)
    }

    fn ensure_laid(&mut self) {
        let w = self.view_w;
        if self.laid.len() == self.blocks.len() && self.laid_w == w {
            return;
        }
        let base = self.base;
        let body = format(BODY, base, false);
        let bold = format(BODY, base, true);
        let code = format(&self.mono, base * 0.92, false);
        let (Some(body), Some(bold), Some(code)) = (body, bold, code) else {
            return;
        };
        let mut laid = Vec::with_capacity(self.blocks.len());
        let blocks = std::mem::take(&mut self.blocks);
        for (i, b) in blocks.iter().enumerate() {
            let mut l = Laid::default();
            let list = b.depth as f32 * LIST_STEP;
            // A numbered task keeps its number, then the box: one more step.
            let numbered_task = b.task.is_some() && b.marker.as_deref().is_some_and(|m| m != "•");
            let extra = if numbered_task { LIST_STEP } else { 0.0 };
            l.x = PAD + list + extra + b.quote as f32 * QUOTE_STEP;
            let avail = (w - l.x - PAD).max(60.0);
            let next_is_row = matches!(blocks.get(i + 1).map(|n| &n.kind), Some(Kind::Row { .. }));
            match &b.kind {
                Kind::Heading(n) => {
                    let scale = [2.0, 1.6, 1.3, 1.15, 1.0, 0.9][(*n as usize).clamp(1, 6) - 1];
                    if let Some(f) = format(BODY, base * scale, true) {
                        l.layout = self.styled(&b.runs, &f, avail, &mut l);
                    }
                    l.height =
                        l.layout.as_ref().map_or(base, height) + if *n <= 2 { 8.0 } else { 0.0 };
                    l.gap = base * 0.6;
                }
                Kind::Text => {
                    // A bullet gives way to the box; a number stays.
                    if let Some(m) = b
                        .marker
                        .as_ref()
                        .filter(|_| b.task.is_none() || numbered_task)
                    {
                        l.marker = layout(m, &body, LIST_STEP);
                    }
                    l.task = b.task;
                    // An empty item (`- [ ]`) is one empty line.
                    l.layout = if b.runs.is_empty() {
                        layout(" ", &body, avail)
                    } else {
                        self.styled(&b.runs, &body, avail, &mut l)
                    };
                    l.height = l.layout.as_ref().map_or(base, height);
                    l.baseline = l.layout.as_ref().and_then(baseline).unwrap_or(base);
                    l.gap = if b.marker.is_some() {
                        base * 0.3
                    } else {
                        base * 0.8
                    };
                }
                Kind::Code => {
                    l.layout = layout(&b.text(), &code, avail - 2.0 * CODE_PAD);
                    l.height = l.layout.as_ref().map_or(base, height) + 2.0 * CODE_PAD;
                    l.gap = base * 0.8;
                }
                Kind::Rule => {
                    l.height = base * 0.6;
                    l.gap = base * 0.6;
                }
                Kind::Row { header, cells } => {
                    let n = cells.len().max(1) as f32;
                    let col = avail / n;
                    let f = if *header { &bold } else { &body };
                    let mut h: f32 = base;
                    for c in cells {
                        let mut dummy = Laid::default();
                        if let Some(cl) = self.styled(c, f, col - 2.0 * CELL_PAD, &mut dummy) {
                            h = h.max(height(&cl));
                            l.cells.push(cl);
                        }
                    }
                    l.height = h + 2.0 * CELL_PAD;
                    l.gap = if next_is_row { 0.0 } else { base * 0.8 };
                }
            }
            laid.push(l);
        }
        self.blocks = blocks;
        self.laid = laid;
        self.laid_w = w;
        self.tops.clear();
        let mut y = PAD;
        for l in &self.laid {
            self.tops.push(y);
            y += l.height + l.gap;
        }
        self.tops.push(y + PAD);
    }

    fn doc_h(&mut self) -> f32 {
        self.ensure_laid();
        self.tops.last().copied().unwrap_or(0.0)
    }

    fn scroll_to(&mut self, y: f32) {
        let max = (self.doc_h() - self.view_h).max(0.0);
        self.scroll_y = y.clamp(0.0, max);
        self.update_scrollbar();
        self.invalidate();
    }

    fn update_scrollbar(&mut self) {
        let si = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
            nMin: 0,
            nMax: self.doc_h() as i32,
            nPage: self.view_h.max(1.0) as u32,
            nPos: self.scroll_y as i32,
            nTrackPos: 0,
        };
        unsafe { SetScrollInfo(self.hwnd, SB_VERT, &si, true) };
    }

    fn invalidate(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn resize(&mut self) {
        let mut rc = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut rc) };
        self.view_w = rc.right as f32 * 96.0 / self.dpi;
        self.view_h = rc.bottom as f32 * 96.0 / self.dpi;
        if let Some(r) = &self.res {
            r.rt.resize(rc.right.max(1) as u32, rc.bottom.max(1) as u32);
        }
        self.scroll_to(self.scroll_y);
    }

    fn make_res(&mut self) -> Option<()> {
        if self.res.is_some() {
            return Some(());
        }
        let mut rc = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rc) }.ok()?;
        let rt = crate::gpu::Target::new(
            self.hwnd,
            rc.right.max(1) as u32,
            rc.bottom.max(1) as u32,
            self.dpi,
        )?;
        let brush = |c: u32| unsafe { rt.CreateSolidColorBrush(&color(c), None) }.ok();
        let lk = self.look;
        self.res = Some(Res {
            fg: brush(lk.fg)?,
            muted: brush(mix(lk.bg, lk.fg, 0.6))?,
            link: brush(if lk.dark { 0x4493f8 } else { 0x0969da })?,
            code_bg: brush(mix(lk.bg, lk.fg, 0.07))?,
            rule: brush(mix(lk.bg, lk.fg, 0.2))?,
            bg: brush(lk.bg)?,
            rt,
        });
        Some(())
    }

    /// The box of a task list item in the marker column starting at `x`,
    /// sitting on the baseline `base_y` like a capital letter.
    fn draw_box(&self, res: &Res, x: f32, base_y: f32, done: bool) {
        let s = (self.base * 0.8).round();
        let left = (x + (LIST_STEP - s) / 2.0 - 2.0).round();
        let top = (base_y - s + 1.0).round();
        let r = D2D1_ROUNDED_RECT {
            rect: rect(left + 0.5, top + 0.5, left + s - 0.5, top + s - 0.5),
            radiusX: 2.5,
            radiusY: 2.5,
        };
        let rt = &res.rt;
        unsafe {
            if done {
                rt.FillRoundedRectangle(&r, &res.link);
                let p = |fx: f32, fy: f32| Vector2 {
                    x: left + s * fx,
                    y: top + s * fy,
                };
                let w = (s * 0.13).max(1.5);
                rt.DrawLine(p(0.24, 0.52), p(0.43, 0.70), &res.bg, w, None);
                rt.DrawLine(p(0.41, 0.71), p(0.77, 0.31), &res.bg, w, None);
            } else {
                rt.DrawRoundedRectangle(&r, &res.muted, 1.0, None);
            }
        }
    }

    fn paint(&mut self) {
        self.ensure_laid();
        if self.make_res().is_none() {
            return;
        }
        let res = self.res.take().unwrap();
        let rt = &res.rt;
        let (vw, vh) = (self.view_w, self.view_h);
        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&color(self.look.bg)));
            for (i, l) in self.laid.iter().enumerate() {
                let y = self.tops[i] - self.scroll_y;
                if y > vh {
                    break;
                }
                if y + l.height + l.gap < 0.0 {
                    continue;
                }
                let b = &self.blocks[i];
                for q in 0..b.quote {
                    let x = PAD + q as f32 * QUOTE_STEP;
                    rt.FillRectangle(
                        &rect(x, y - l.gap * 0.5, x + 3.0, y + l.height + l.gap * 0.5),
                        &res.rule,
                    );
                }
                let text_brush = if b.quote > 0 { &res.muted } else { &res.fg };
                match &b.kind {
                    Kind::Code => {
                        rt.FillRectangle(&rect(l.x, y, vw - PAD, y + l.height), &res.code_bg);
                        if let Some(lay) = &l.layout {
                            rt.DrawTextLayout(
                                Vector2 {
                                    x: l.x + CODE_PAD,
                                    y: y + CODE_PAD,
                                },
                                lay,
                                &res.fg,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                    Kind::Rule => {
                        let my = y + l.height / 2.0;
                        rt.FillRectangle(&rect(l.x, my, vw - PAD, my + 1.0), &res.rule);
                    }
                    Kind::Row { header, .. } => {
                        let n = l.cells.len().max(1) as f32;
                        let col = (vw - l.x - PAD).max(60.0) / n;
                        if *header {
                            rt.FillRectangle(
                                &rect(l.x, y, l.x + col * n, y + l.height),
                                &res.code_bg,
                            );
                        }
                        for (c, cl) in l.cells.iter().enumerate() {
                            let cx = l.x + col * c as f32;
                            rt.DrawTextLayout(
                                Vector2 {
                                    x: cx + CELL_PAD,
                                    y: y + CELL_PAD,
                                },
                                cl,
                                &res.fg,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                            rt.FillRectangle(&rect(cx, y, cx + 1.0, y + l.height), &res.rule);
                        }
                        let right = l.x + col * n;
                        rt.FillRectangle(&rect(right, y, right + 1.0, y + l.height), &res.rule);
                        rt.FillRectangle(&rect(l.x, y, right, y + 1.0), &res.rule);
                        rt.FillRectangle(
                            &rect(l.x, y + l.height, right + 1.0, y + l.height + 1.0),
                            &res.rule,
                        );
                    }
                    Kind::Heading(_) | Kind::Text => {
                        if let Some(lay) = &l.layout {
                            for &(p, n) in &l.codes {
                                let mut m = [DWRITE_HIT_TEST_METRICS::default(); 16];
                                let mut count = 0;
                                if lay
                                    .HitTestTextRange(p, n, l.x, y, Some(&mut m), &mut count)
                                    .is_ok()
                                {
                                    for h in &m[..(count as usize).min(16)] {
                                        rt.FillRectangle(
                                            &rect(
                                                h.left - 2.0,
                                                h.top,
                                                h.left + h.width + 2.0,
                                                h.top + h.height,
                                            ),
                                            &res.code_bg,
                                        );
                                    }
                                }
                            }
                            for (p, n, _) in &l.links {
                                let _ = lay.SetDrawingEffect(
                                    &res.link,
                                    DWRITE_TEXT_RANGE {
                                        startPosition: *p,
                                        length: *n,
                                    },
                                );
                            }
                            rt.DrawTextLayout(
                                Vector2 { x: l.x, y },
                                lay,
                                text_brush,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                            if let Kind::Heading(n) = b.kind {
                                if n <= 2 {
                                    let ly = y + l.height - 3.0;
                                    rt.FillRectangle(&rect(l.x, ly, vw - PAD, ly + 1.0), &res.rule);
                                }
                            }
                        }
                        if let Some(done) = l.task {
                            self.draw_box(&res, l.x - LIST_STEP, y + l.baseline, done);
                        }
                        if let Some(m) = &l.marker {
                            let back = if l.task.is_some() { 2.0 } else { 1.0 };
                            rt.DrawTextLayout(
                                Vector2 {
                                    x: l.x - back * LIST_STEP,
                                    y,
                                },
                                m,
                                &res.muted,
                                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                }
            }
            if rt.end().is_err_and(|e| e.code() == D2DERR_RECREATE_TARGET) {
                return;
            }
        }
        self.res = Some(res);
    }

    /// The link under a point of the client area, in DIPs.
    fn link_at(&mut self, x: f32, y: f32) -> Option<String> {
        self.ensure_laid();
        let doc_y = y + self.scroll_y;
        let i = self.tops.iter().rposition(|&t| t <= doc_y)?;
        let l = self.laid.get(i)?;
        let lay = l.layout.as_ref()?;
        if l.links.is_empty() {
            return None;
        }
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            lay.HitTestPoint(
                x - l.x,
                doc_y - self.tops[i],
                &mut trailing,
                &mut inside,
                &mut m,
            )
        }
        .ok()?;
        if !inside.as_bool() {
            return None;
        }
        let p = m.textPosition;
        l.links
            .iter()
            .find(|(s, n, _)| p >= *s && p < s + n)
            .map(|x| x.2.clone())
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Pv> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Pv;
    unsafe { p.as_mut() }
}

fn xy(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xffff) as i16 as i32,
        ((lp.0 >> 16) & 0xffff) as i16 as i32,
    )
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(p) = state(hwnd) else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                p.paint();
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                p.resize();
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(hwnd));
                let (x, y) = xy(lp);
                let s = 96.0 / p.dpi;
                if let Some(url) = p.link_at(x as f32 * s, y as f32 * s) {
                    // In-document links: footnotes.
                    if let Some(anchor) = url.strip_prefix('#') {
                        p.ensure_laid();
                        if let Some(i) = p
                            .blocks
                            .iter()
                            .position(|b| b.anchor.as_deref() == Some(anchor))
                        {
                            let top = p.tops.get(i).copied().unwrap_or(0.0) - PAD;
                            p.scroll_to(top);
                        }
                        return LRESULT(0);
                    }
                    let safe = ["http://", "https://", "mailto:"]
                        .iter()
                        .any(|pre| url.starts_with(pre));
                    if safe {
                        ShellExecuteW(
                            None,
                            w!("open"),
                            &HSTRING::from(url),
                            PCWSTR::null(),
                            PCWSTR::null(),
                            SW_SHOWNORMAL,
                        );
                    }
                }
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let s = 96.0 / p.dpi;
                let cur = if p.link_at(pt.x as f32 * s, pt.y as f32 * s).is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(None, cur).ok());
                LRESULT(1)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wp.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
                if (wp.0 & 0x8) != 0 {
                    let id = if delta > 0.0 { 401 } else { 402 };
                    if let Ok(parent) = GetParent(hwnd) {
                        let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(id), LPARAM(0));
                    }
                } else {
                    p.scroll_to(p.scroll_y - delta * 3.0 * p.base * 1.4);
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let line = p.base * 1.4;
                let to = match VIRTUAL_KEY(wp.0 as u16) {
                    VK_UP => p.scroll_y - line,
                    VK_DOWN => p.scroll_y + line,
                    VK_PRIOR => p.scroll_y - p.view_h * 0.9,
                    VK_NEXT | VK_SPACE => p.scroll_y + p.view_h * 0.9,
                    VK_HOME => 0.0,
                    VK_END => f32::MAX,
                    _ => return DefWindowProcW(hwnd, msg, wp, lp),
                };
                p.scroll_to(to);
                LRESULT(0)
            }
            WM_VSCROLL => {
                let mut si = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_ALL,
                    ..Default::default()
                };
                let _ = GetScrollInfo(hwnd, SB_VERT, &mut si);
                let line = p.base * 1.4;
                let to = match SCROLLBAR_COMMAND((wp.0 & 0xffff) as i32) {
                    SB_LINEUP => p.scroll_y - line,
                    SB_LINEDOWN => p.scroll_y + line,
                    SB_PAGEUP => p.scroll_y - p.view_h * 0.9,
                    SB_PAGEDOWN => p.scroll_y + p.view_h * 0.9,
                    SB_THUMBTRACK | SB_THUMBPOSITION => si.nTrackPos as f32,
                    SB_TOP => 0.0,
                    SB_BOTTOM => f32::MAX,
                    _ => p.scroll_y,
                };
                p.scroll_to(to);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Pv;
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
        let class = w!("fast.preview");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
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
            WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_TABSTOP,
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
        let pv = Box::new(Pv {
            hwnd,
            blocks: Vec::new(),
            laid: Vec::new(),
            tops: Vec::new(),
            laid_w: 0.0,
            scroll_y: 0.0,
            dpi: GetDpiForWindow(hwnd).max(96) as f32,
            view_w: 1.0,
            view_h: 1.0,
            base: 14.0,
            mono: "Consolas".into(),
            look,
            res: None,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(pv) as isize);
        if let Some(p) = state(hwnd) {
            p.resize();
        }
        hwnd
    }
}

pub fn set_markdown(hwnd: HWND, text: &str) {
    if let Some(p) = state(hwnd) {
        p.blocks = markdown::parse(text);
        p.laid.clear();
        p.scroll_to(p.scroll_y);
    }
}

pub fn set_look(hwnd: HWND, look: Look) {
    if let Some(p) = state(hwnd) {
        p.look = look;
        p.res = None;
        p.invalidate();
    }
}

/// Body text in Segoe UI at the editor's size; code in the editor's font.
pub fn set_font(hwnd: HWND, font: &FontSpec, zoom: u16) {
    if let Some(p) = state(hwnd) {
        p.base = (font.size_pt * 96.0 / 72.0 * zoom as f32 / 100.0 * 1.15).max(6.0);
        p.mono = font.family.clone();
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as f32;
        if dpi != p.dpi {
            p.dpi = dpi;
            p.res = None;
        }
        p.laid.clear();
        p.resize();
    }
}

/// Scroll so that the block from this source line is at the top.
pub fn scroll_to_line(hwnd: HWND, line: usize) {
    if let Some(p) = state(hwnd) {
        p.ensure_laid();
        let i = p.blocks.iter().rposition(|b| b.line <= line).unwrap_or(0);
        let top = p.tops.get(i).copied().unwrap_or(0.0) - PAD;
        // Keep the block in the upper third rather than glued to the edge.
        p.scroll_to(top - p.view_h / 3.0);
    }
}
