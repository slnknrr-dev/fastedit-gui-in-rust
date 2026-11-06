// SPDX-License-Identifier: AGPL-3.0-or-later
//! File → Page Setup and File → Print, as in Notepad: the editor font,
//! margins, word wrap, the file name on top and page numbers below.

use std::cell::Cell;

use fast_core::FontSpec;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::Win32::UI::Controls::Dialogs::*;
use windows::core::{HSTRING, PCWSTR};

thread_local! {
    /// Margins in thousandths of an inch, and the chosen printer (kept for the session only).
    static MARGINS: Cell<RECT> = const { Cell::new(RECT { left: 750, top: 1000, right: 750, bottom: 1000 }) };
    static DEVMODE: Cell<usize> = const { Cell::new(0) };
    static DEVNAMES: Cell<usize> = const { Cell::new(0) };
}

pub fn page_setup(owner: HWND) {
    let mut ps = PAGESETUPDLGW {
        lStructSize: size_of::<PAGESETUPDLGW>() as u32,
        hwndOwner: owner,
        hDevMode: HGLOBAL(DEVMODE.get() as _),
        hDevNames: HGLOBAL(DEVNAMES.get() as _),
        Flags: PSD_MARGINS | PSD_INTHOUSANDTHSOFINCHES,
        rtMargin: MARGINS.get(),
        ..Default::default()
    };
    if unsafe { PageSetupDlgW(&mut ps) }.as_bool() {
        MARGINS.set(ps.rtMargin);
        DEVMODE.set(ps.hDevMode.0 as usize);
        DEVNAMES.set(ps.hDevNames.0 as usize);
    }
}

/// Lines of `text` broken to fit `width` device units.
fn wrap(hdc: HDC, text: &str, width: i32) -> Vec<Vec<u16>> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r').replace('\t', "    ");
        let mut rest: Vec<u16> = line.encode_utf16().collect();
        if rest.is_empty() {
            out.push(Vec::new());
            continue;
        }
        while !rest.is_empty() {
            let mut fit = 0i32;
            let mut size = SIZE::default();
            unsafe {
                let p = PCWSTR(rest.as_ptr());
                let _ = GetTextExtentExPointW(
                    hdc,
                    p,
                    rest.len() as i32,
                    width,
                    Some(&mut fit),
                    None,
                    &mut size,
                );
            }
            let mut n = (fit.max(1) as usize).min(rest.len());
            if n < rest.len() {
                // break after the last space that fits, if any
                if let Some(sp) = rest[..n].iter().rposition(|&c| c == b' ' as u16) {
                    if sp > 0 {
                        n = sp + 1;
                    }
                }
            }
            out.push(rest[..n].to_vec());
            rest.drain(..n);
        }
    }
    out
}

pub fn print(owner: HWND, title: &str, text: &str, font: &FontSpec) -> Result<(), String> {
    // The modern print dialog (PrintDlgExW), as Notepad uses.
    let mut pd = PRINTDLGEXW {
        lStructSize: size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: owner,
        hDevMode: HGLOBAL(DEVMODE.get() as _),
        hDevNames: HGLOBAL(DEVNAMES.get() as _),
        Flags: PD_RETURNDC
            | PD_NOSELECTION
            | PD_NOPAGENUMS
            | PD_NOCURRENTPAGE
            | PD_USEDEVMODECOPIESANDCOLLATE,
        nCopies: 1,
        nStartPage: START_PAGE_GENERAL,
        ..Default::default()
    };
    if let Err(e) = unsafe { PrintDlgExW(&mut pd) } {
        return Err(format!("The print dialog failed: {e}"));
    }
    DEVMODE.set(pd.hDevMode.0 as usize);
    DEVNAMES.set(pd.hDevNames.0 as usize);
    if pd.dwResultAction != PD_RESULT_PRINT {
        if !pd.hDC.is_invalid() {
            let _ = unsafe { DeleteDC(pd.hDC) };
        }
        return Ok(()); // cancelled or "apply" only
    }
    let hdc = pd.hDC;
    if hdc.is_invalid() {
        return Err("The printer is not available.".into());
    }
    let result = unsafe { print_to(hdc, title, text, font, None) };
    let _ = unsafe { DeleteDC(hdc) };
    result
}

unsafe fn print_to(
    hdc: HDC,
    title: &str,
    text: &str,
    font: &FontSpec,
    output: Option<&str>,
) -> Result<(), String> {
    unsafe {
        let dpi_x = GetDeviceCaps(Some(hdc), LOGPIXELSX);
        let dpi_y = GetDeviceCaps(Some(hdc), LOGPIXELSY);
        let (page_w, page_h) = (
            GetDeviceCaps(Some(hdc), HORZRES),
            GetDeviceCaps(Some(hdc), VERTRES),
        );
        let (off_x, off_y) = (
            GetDeviceCaps(Some(hdc), PHYSICALOFFSETX),
            GetDeviceCaps(Some(hdc), PHYSICALOFFSETY),
        );
        let m = MARGINS.get();
        let left = (m.left * dpi_x / 1000 - off_x).max(0);
        let top = (m.top * dpi_y / 1000 - off_y).max(0);
        let right = (page_w - (m.right * dpi_x / 1000 - off_x)).min(page_w);
        let bottom = (page_h - (m.bottom * dpi_y / 1000 - off_y)).min(page_h);

        let mut lf = LOGFONTW {
            lfHeight: -((font.size_pt * dpi_y as f32 / 72.0).round() as i32),
            lfWeight: if font.bold { 700 } else { 400 },
            lfItalic: font.italic as u8,
            ..Default::default()
        };
        for (d, s) in lf
            .lfFaceName
            .iter_mut()
            .zip(font.family.encode_utf16().take(31))
        {
            *d = s;
        }
        let hfont = CreateFontIndirectW(&lf);
        let old = SelectObject(hdc, hfont.into());
        let mut tm = TEXTMETRICW::default();
        let _ = GetTextMetricsW(hdc, &mut tm);
        let line_h = tm.tmHeight + tm.tmExternalLeading;

        let lines = wrap(hdc, text, right - left);
        let header_h = line_h * 2;
        let per_page = (((bottom - top) - 2 * header_h) / line_h).max(1) as usize;
        let pages = lines.len().div_ceil(per_page).max(1);

        let name = HSTRING::from(title);
        let out = output.map(HSTRING::from);
        let doc = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(name.as_ptr()),
            lpszOutput: out.as_ref().map_or(PCWSTR::null(), |o| PCWSTR(o.as_ptr())),
            ..Default::default()
        };
        if StartDocW(hdc, &doc) <= 0 {
            SelectObject(hdc, old);
            let _ = DeleteObject(hfont.into());
            return Err("Printing could not start.".into());
        }
        let center = |s: &str, y: i32| {
            let w: Vec<u16> = s.encode_utf16().collect();
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(hdc, &w, &mut size);
            let _ = TextOutW(hdc, left + ((right - left) - size.cx) / 2, y, &w);
        };
        for p in 0..pages {
            StartPage(hdc);
            SelectObject(hdc, hfont.into());
            center(title, top);
            let mut y = top + header_h;
            for l in lines.iter().skip(p * per_page).take(per_page) {
                if !l.is_empty() {
                    let _ = TextOutW(hdc, left, y, l);
                }
                y += line_h;
            }
            center(&format!("Page {}", p + 1), bottom - line_h);
            EndPage(hdc);
        }
        EndDoc(hdc);
        SelectObject(hdc, old);
        let _ = DeleteObject(hfont.into());
        Ok(())
    }
}

/// Debug builds only: print straight to "Microsoft Print to PDF" into a file,
/// without the dialog, to check page layout in tests.
#[cfg(debug_assertions)]
pub fn print_to_pdf(path: &str, title: &str, text: &str, font: &FontSpec) -> Result<(), String> {
    let hdc = unsafe {
        CreateDCW(
            windows::core::w!("WINSPOOL"),
            windows::core::w!("Microsoft Print to PDF"),
            PCWSTR::null(),
            None,
        )
    };
    if hdc.is_invalid() {
        return Err("Microsoft Print to PDF is not available.".into());
    }
    let r = unsafe { print_to(hdc, title, text, font, Some(path)) };
    let _ = unsafe { DeleteDC(hdc) };
    r
}
