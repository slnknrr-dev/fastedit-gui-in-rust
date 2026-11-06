// SPDX-License-Identifier: AGPL-3.0-or-later
//! Light and dark theme, and the window frame colors set through DWM.

use fast_core::{Corners, FrameColor, Rgb, Settings, Theme};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMWINDOWATTRIBUTE, DwmGetColorizationColor, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::core::{BOOL, w};

const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_WINDOW_CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
const DWMWA_BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
const DWMWA_CAPTION_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);
const DWMWA_TEXT_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(36);
const DWMWA_COLOR_DEFAULT: u32 = 0xFFFF_FFFF;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMWCP_DONOTROUND: u32 = 1;
const DWMWCP_ROUND: u32 = 2;

/// "Choose your app mode" in Windows settings.
pub fn system_dark() -> bool {
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok() && value == 0
}

pub fn is_dark(theme: Theme) -> bool {
    match theme {
        Theme::System => system_dark(),
        Theme::Light => false,
        Theme::Dark => true,
    }
}

/// Accent color as COLORREF.
fn accent() -> u32 {
    let mut argb = 0u32;
    let mut opaque = BOOL(0);
    if unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) }.is_ok() {
        Rgb(argb & 0x00ff_ffff).colorref()
    } else {
        Rgb(0x0078d4).colorref()
    }
}

fn set_u32(hwnd: HWND, attr: DWMWINDOWATTRIBUTE, value: u32) {
    // Older Windows versions reject attributes they do not know: that is fine.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, attr, &value as *const u32 as *const _, 4) };
}

/// Dark title bar (Windows 10 1809+), caption, text and border colors,
/// corners (Windows 11).
pub fn apply_frame(hwnd: HWND, s: &Settings, dark: bool) {
    set_u32(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    let caption = match s.caption {
        FrameColor::System | FrameColor::None => DWMWA_COLOR_DEFAULT,
        FrameColor::Accent => accent(),
        FrameColor::Rgb(c) => c.colorref(),
    };
    set_u32(hwnd, DWMWA_CAPTION_COLOR, caption);
    let text = match (s.caption_text, s.caption) {
        (Some(c), _) => c.colorref(),
        (None, FrameColor::Accent) => 0x00ff_ffff,
        _ => DWMWA_COLOR_DEFAULT,
    };
    set_u32(hwnd, DWMWA_TEXT_COLOR, text);
    let border = match s.border {
        FrameColor::System => DWMWA_COLOR_DEFAULT,
        FrameColor::Accent => accent(),
        FrameColor::None => DWMWA_COLOR_NONE,
        FrameColor::Rgb(c) => c.colorref(),
    };
    set_u32(hwnd, DWMWA_BORDER_COLOR, border);
    set_u32(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        match s.corners {
            Corners::Square => DWMWCP_DONOTROUND,
            Corners::Round => DWMWCP_ROUND,
        },
    );
}

/// Dark or light scroll bars for a common control.
pub fn apply_control(hwnd: HWND, dark: bool) {
    let name = if dark {
        w!("DarkMode_Explorer")
    } else {
        w!("Explorer")
    };
    let _ = unsafe { SetWindowTheme(hwnd, name, None) };
}

/// Editor text and background as COLORREF.
pub fn editor_colors(s: &Settings, dark: bool) -> (COLORREF, COLORREF) {
    let (dfg, dbg) = if dark {
        (Rgb(0xd4d4d4).colorref(), Rgb(0x1e1e1e).colorref())
    } else {
        unsafe { (GetSysColor(COLOR_WINDOWTEXT), GetSysColor(COLOR_WINDOW)) }
    };
    (
        COLORREF(s.fg.map_or(dfg, |c| c.colorref())),
        COLORREF(s.bg.map_or(dbg, |c| c.colorref())),
    )
}

thread_local! {
    static FRAME: std::cell::RefCell<Option<(Settings, bool)>> = const { std::cell::RefCell::new(None) };
}

/// Remember the main window's frame look, so dialogs can use it too.
pub fn remember(s: &Settings, dark: bool) {
    FRAME.with(|f| *f.borrow_mut() = Some((s.clone(), dark)));
}

/// Give a dialog the same frame as the main window.
pub fn apply_remembered(hwnd: HWND) {
    FRAME.with(|f| {
        if let Ok(f) = f.try_borrow() {
            match &*f {
                Some((s, dark)) => apply_frame(hwnd, s, *dark),
                None => apply_frame(
                    hwnd,
                    &Settings::for_profile(fast_core::Profile::Fast),
                    system_dark(),
                ),
            }
        }
    });
}

/// Whether the main window uses the dark theme (system theme if none yet).
pub fn remembered_dark() -> bool {
    FRAME.with(|f| {
        f.try_borrow()
            .ok()
            .and_then(|f| f.as_ref().map(|x| x.1))
            .unwrap_or_else(system_dark)
    })
}

/// The application icon at a size, built from the same pixels as the exe icon.
pub fn app_icon(size: u32) -> windows::Win32::UI::WindowsAndMessaging::HICON {
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, LR_DEFAULTCOLOR};
    thread_local! {
        static CACHE: std::cell::RefCell<Vec<(u32, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if let Some(h) = CACHE.with(|c| c.borrow().iter().find(|x| x.0 == size).map(|x| x.1)) {
        return windows::Win32::UI::WindowsAndMessaging::HICON(h as _);
    }
    let file = fast_core::icon::ico_file(&[size]);
    let h = unsafe {
        CreateIconFromResourceEx(
            &file[22..],
            true,
            0x0003_0000,
            size as i32,
            size as i32,
            LR_DEFAULTCOLOR,
        )
    }
    .unwrap_or_default();
    CACHE.with(|c| c.borrow_mut().push((size, h.0 as usize)));
    h
}

/// Big and small window icons for this DPI.
pub fn set_window_icon(hwnd: HWND) {
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{ICON_BIG, ICON_SMALL, SendMessageW, WM_SETICON};
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let small = app_icon(16 * dpi / 96);
    let big = app_icon(32 * dpi / 96);
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(windows::Win32::Foundation::WPARAM(ICON_SMALL as usize)),
            Some(windows::Win32::Foundation::LPARAM(small.0 as isize)),
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(windows::Win32::Foundation::WPARAM(ICON_BIG as usize)),
            Some(windows::Win32::Foundation::LPARAM(big.0 as isize)),
        );
    }
}

// ---------- dark menus (undocumented uxtheme API, as used by Notepad++ and others) ----------

fn uxtheme(ordinal: u16) -> Option<unsafe extern "system" fn() -> isize> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let lib = LoadLibraryW(w!("uxtheme.dll")).ok()?;
        GetProcAddress(lib, windows::core::PCSTR(ordinal as usize as *const u8))
    }
}

thread_local! {
    static MENU_DARK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Popup menus and scroll bars follow the app theme, not the system one.
pub fn set_app_dark(hwnd: HWND, dark: bool) {
    MENU_DARK.set(dark);
    unsafe {
        if let Some(f) = uxtheme(135) {
            // SetPreferredAppMode: 2 = force dark, 3 = force light
            let f: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            f(if dark { 2 } else { 3 });
        }
        if let Some(f) = uxtheme(133) {
            // AllowDarkModeForWindow
            let f: unsafe extern "system" fn(HWND, BOOL) -> BOOL = std::mem::transmute(f);
            let _ = f(hwnd, BOOL(dark as i32));
        }
        if let Some(f) = uxtheme(136) {
            // FlushMenuThemes
            let f: unsafe extern "system" fn() = std::mem::transmute(f);
            f();
        }
        let _ = windows::Win32::UI::WindowsAndMessaging::DrawMenuBar(hwnd);
    }
}

/// Let a control use the dark variants of its theme.
pub fn allow_dark_control(hwnd: HWND, dark: bool) {
    unsafe {
        if let Some(f) = uxtheme(133) {
            let f: unsafe extern "system" fn(HWND, BOOL) -> BOOL = std::mem::transmute(f);
            let _ = f(hwnd, BOOL(dark as i32));
        }
    }
}

const WM_UAHDRAWMENU: u32 = 0x0091;
const WM_UAHDRAWMENUITEM: u32 = 0x0092;

#[repr(C)]
struct UahMenu {
    hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    hdc: windows::Win32::Graphics::Gdi::HDC,
    flags: u32,
}

#[repr(C)]
struct UahDrawMenuItem {
    dis: windows::Win32::UI::Controls::DRAWITEMSTRUCT,
    um: UahMenu,
    position: i32,
}

const BAR_BG: u32 = 0x202020;
const BAR_HOT: u32 = 0x3d3d3d;
const BAR_TEXT: u32 = 0xffffff;
const BAR_GRAY: u32 = 0x808080;

fn bgr(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}

/// Menu bar rectangle relative to the window.
fn bar_rect(hwnd: HWND) -> Option<windows::Win32::Foundation::RECT> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuBarInfo, GetWindowRect, MENUBARINFO, OBJID_MENU,
    };
    let mut mbi = MENUBARINFO {
        cbSize: size_of::<MENUBARINFO>() as u32,
        ..Default::default()
    };
    let mut wr = windows::Win32::Foundation::RECT::default();
    unsafe {
        GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut mbi).ok()?;
        GetWindowRect(hwnd, &mut wr).ok()?;
    }
    let mut r = mbi.rcBar;
    r.left -= wr.left;
    r.right -= wr.left;
    r.top -= wr.top;
    r.bottom -= wr.top;
    Some(r)
}

/// Draw the menu bar dark. Returns `Some` when the message was handled.
pub fn menu_bar_message(
    hwnd: HWND,
    msg: u32,
    wp: windows::Win32::Foundation::WPARAM,
    lp: windows::Win32::Foundation::LPARAM,
) -> Option<windows::Win32::Foundation::LRESULT> {
    use windows::Win32::Foundation::{LRESULT, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Controls::{
        ODS_GRAYED, ODS_HOTLIGHT, ODS_INACTIVE, ODS_NOACCEL, ODS_SELECTED,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    if !MENU_DARK.get() {
        return None;
    }
    unsafe {
        match msg {
            WM_UAHDRAWMENU => {
                let um = &*(lp.0 as *const UahMenu);
                let r = bar_rect(hwnd)?;
                let b = CreateSolidBrush(bgr(BAR_BG));
                FillRect(um.hdc, &r, b);
                let _ = DeleteObject(b.into());
                Some(LRESULT(1))
            }
            WM_UAHDRAWMENUITEM => {
                let it = &*(lp.0 as *const UahDrawMenuItem);
                let mut buf = [0u16; 128];
                let mut mii = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_STRING,
                    dwTypeData: windows::core::PWSTR(buf.as_mut_ptr()),
                    cch: buf.len() as u32 - 1,
                    ..Default::default()
                };
                let _ = GetMenuItemInfoW(it.um.hmenu, it.position as u32, true, &mut mii);
                let st = it.dis.itemState.0;
                let hot = st & (ODS_HOTLIGHT.0 | ODS_SELECTED.0) != 0;
                let gray = st & (ODS_GRAYED.0 | ODS_INACTIVE.0) != 0;
                let b = CreateSolidBrush(bgr(if hot { BAR_HOT } else { BAR_BG }));
                FillRect(it.um.hdc, &it.dis.rcItem, b);
                let _ = DeleteObject(b.into());
                SetBkMode(it.um.hdc, TRANSPARENT);
                SetTextColor(it.um.hdc, bgr(if gray { BAR_GRAY } else { BAR_TEXT }));
                let mut flags = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
                if st & ODS_NOACCEL.0 != 0 {
                    flags |= DT_HIDEPREFIX;
                }
                let n = mii.cch as usize;
                let mut r: RECT = it.dis.rcItem;
                DrawTextW(it.um.hdc, &mut buf[..n], &mut r, flags);
                Some(LRESULT(1))
            }
            WM_NCPAINT | WM_NCACTIVATE => {
                // Default frame first, then cover the light line under the menu bar.
                let res = DefWindowProcW(hwnd, msg, wp, lp);
                if let Some(bar) = bar_rect(hwnd) {
                    let dc = GetWindowDC(Some(hwnd));
                    let line = RECT {
                        left: bar.left,
                        top: bar.bottom,
                        right: bar.right,
                        bottom: bar.bottom + 1,
                    };
                    let b = CreateSolidBrush(bgr(BAR_BG));
                    FillRect(dc, &line, b);
                    let _ = DeleteObject(b.into());
                    ReleaseDC(Some(hwnd), dc);
                }
                Some(res)
            }
            _ => None,
        }
    }
}
