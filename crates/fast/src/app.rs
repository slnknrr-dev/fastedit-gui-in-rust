// SPDX-License-Identifier: AGPL-3.0-or-later
//! Main window: Win32 frame, native menu, accelerators, status bar, editor.
//!
//! The editor is a standard EDIT control for now; it will be replaced by a
//! Direct2D/DirectWrite view (highlighting, split, previews).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use fast_core::{Mode, Settings, Theme};
use fast_hex::Kind;
use fast_text::{Encoding, Language, LineEnding};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::ext::{self, Feature, Opened, Request};
use crate::{dialogs, editor, hexview, preview, theme, tree};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, HDC, InvalidateRect,
};

const TIMER_STATUS: usize = 1;

mod id {
    pub const NEW: u16 = 101;
    pub const NEW_WINDOW: u16 = 102;
    pub const CLOSE_TAB: u16 = 112;
    pub const NEXT_TAB: u16 = 113;
    pub const PREV_TAB: u16 = 114;
    pub const RESTART_ADMIN: u16 = 115;
    pub const OPEN: u16 = 103;
    pub const OPEN_FOLDER: u16 = 104;
    pub const SAVE: u16 = 105;
    pub const SAVE_AS: u16 = 106;
    pub const EXPORT_MD: u16 = 107;
    pub const EXPORT_HTML: u16 = 108;
    pub const PRINT: u16 = 109;
    pub const PAGE_SETUP: u16 = 111;
    pub const EXIT: u16 = 110;
    pub const UNDO: u16 = 201;
    pub const CUT: u16 = 202;
    pub const COPY: u16 = 203;
    pub const PASTE: u16 = 204;
    pub const DELETE: u16 = 205;
    pub const FIND: u16 = 206;
    pub const FIND_NEXT: u16 = 207;
    pub const REPLACE: u16 = 208;
    pub const GOTO: u16 = 209;
    pub const SELECT_ALL: u16 = 210;
    pub const TIME_DATE: u16 = 211;
    pub const FIND_PREV: u16 = 212;
    pub const REDO: u16 = 213;
    pub const LINE_NUMBERS: u16 = 407;
    pub const WRAP: u16 = 301;
    pub const FONT: u16 = 302;
    pub const COLORS: u16 = 303;
    pub const HIGHLIGHT: u16 = 304;
    pub const ZOOM_IN: u16 = 401;
    pub const ZOOM_OUT: u16 = 402;
    pub const ZOOM_RESET: u16 = 403;
    pub const STATUS_BAR: u16 = 404;
    pub const TREE: u16 = 405;
    pub const SPLIT: u16 = 406;
    pub const TABS: u16 = 408;
    pub const MODE_TEXT: u16 = 410;
    pub const MODE_HEX: u16 = 411;
    pub const MODE_MD: u16 = 412;
    pub const MODE_CALC: u16 = 413;
    pub const MODE_NOTES: u16 = 414;
    pub const MODE_PAINT: u16 = 415;
    pub const MODE_TIME: u16 = 416;
    pub const THEME_SYSTEM: u16 = 420;
    pub const THEME_LIGHT: u16 = 421;
    pub const THEME_DARK: u16 = 422;
    pub const COMMAND_LINE: u16 = 501;
    pub const LICENSE: u16 = 502;
    pub const ABOUT: u16 = 503;
}

/// One document: a tab.
struct Doc {
    /// Its editor; hidden while another tab is active.
    edit: HWND,
    path: Option<PathBuf>,
    encoding: Encoding,
    line_ending: LineEnding,
    language: Language,
    /// Set when the file is binary; `bytes` then holds its content.
    binary: Option<Kind>,
    bytes: Vec<u8>,
    hex: bool,
    /// The hex editor (created on first use) and unsaved changes of a binary file.
    hexview: HWND,
    /// A feature's window over the editor (image editor, notes, …).
    view: Option<(Mode, Box<dyn ext::View>)>,
    /// The feature the offer bar suggests for this document, and its text.
    offer: Option<Mode>,
    offer_text: String,
    bin_dirty: bool,
    dirty_before_hex: bool,
    note: String,
    md_preview: bool,
    /// A feature's pane next to the editor (calc preview).
    pane: Option<(Mode, Box<dyn ext::Pane>)>,
    /// The editor version the pane last saw.
    pane_version: isize,
}

impl Doc {
    fn new(edit: HWND) -> Doc {
        Doc {
            edit,
            path: None,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::CrLf,
            language: Language::Plain,
            binary: None,
            bytes: Vec::new(),
            hex: false,
            hexview: HWND::default(),
            view: None,
            offer: None,
            offer_text: String::new(),
            bin_dirty: false,
            dirty_before_hex: false,
            note: String::new(),
            md_preview: false,
            pane: None,
            pane_version: -1,
        }
    }

    fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    fn is_dirty(&self) -> bool {
        if self.view.as_ref().is_some_and(|(_, v)| v.modified()) {
            return true;
        }
        if self.hex {
            hexview::modified(self.hexview) || self.dirty_before_hex || self.bin_dirty
        } else if self.binary.is_some() {
            self.bin_dirty
        } else {
            modified(self.edit)
        }
    }

    /// Nothing in it yet: a new tab reuses it for the next file opened.
    fn is_pristine(&self) -> bool {
        self.path.is_none()
            && self.binary.is_none()
            && self.view.is_none()
            && !self.is_dirty()
            && unsafe { GetWindowTextLengthW(self.edit) } <= 0
    }

    /// Its windows, for hiding and destroying.
    fn windows(&self) -> Vec<HWND> {
        [
            Some(self.edit),
            Some(self.hexview),
            self.view.as_ref().map(|(_, v)| v.hwnd()),
            self.pane.as_ref().map(|(_, p)| p.hwnd()),
        ]
        .into_iter()
        .flatten()
        .filter(|h| !h.is_invalid())
        .collect()
    }
}

struct App {
    hwnd: HWND,
    /// The active tab.
    d: Doc,
    /// All tabs in order; the active one's slot is empty (it lives in `d`).
    docs: Vec<Option<Doc>>,
    active: usize,
    status: HWND,
    view_menu: HMENU,
    theme_menu: HMENU,
    menu: HMENU,
    s: Settings,
    config_note: String,
    dark: bool,
    /// A short message in the status bar, shown until `flash_until`.
    flash: String,
    flash_until: Option<std::time::Instant>,
    default_config: Option<PathBuf>,
    shown_status: [String; 5],
    shown_title: String,
    /// Second view of the document (split view without preview).
    edit2: HWND,
    preview: HWND,
    tree: HWND,
    last_version: isize,
    last_line: isize,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    // Copies of handles and colors that window messages need while `APP`
    // may be borrowed (Win32 calls send messages back synchronously).
    static EDIT: Cell<usize> = const { Cell::new(0) };
    static STATUS: Cell<usize> = const { Cell::new(0) };
    static MENU_ON_ALT: Cell<bool> = const { Cell::new(true) };
    // Panes for layout(): the main editor, the second pane, whether the main editor shows.
    static MAIN_EDIT: Cell<usize> = const { Cell::new(0) };
    static SECOND: Cell<usize> = const { Cell::new(0) };
    static TREE: Cell<usize> = const { Cell::new(0) };
    static HEX_WIN: Cell<usize> = const { Cell::new(0) };
    static HEX_ON: Cell<bool> = const { Cell::new(false) };
    // The feature window over the editor, and whether Tab moves between its controls.
    static VIEW_WIN: Cell<usize> = const { Cell::new(0) };
    static VIEW_DIALOG: Cell<bool> = const { Cell::new(false) };
    // The offer bar above the document.
    static INFO: Cell<usize> = const { Cell::new(0) };
    static INFO_ON: Cell<bool> = const { Cell::new(false) };
    // The tab strip.
    static TABS: Cell<usize> = const { Cell::new(0) };
    static TABS_ON: Cell<bool> = const { Cell::new(true) };
    static TREE_W: Cell<f32> = const { Cell::new(240.0) };
    static TREE_SPLIT_X: Cell<i32> = const { Cell::new(-1) };
    static DRAG_TREE: Cell<bool> = const { Cell::new(false) };
    static X0: Cell<i32> = const { Cell::new(0) };
    static SHOW_MAIN: Cell<bool> = const { Cell::new(true) };
    static RATIO: Cell<f32> = const { Cell::new(0.5) };
    static SPLIT_X: Cell<i32> = const { Cell::new(-1) };
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static GAP_COLOR: Cell<u32> = const { Cell::new(0xd0d0d0) };
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn h(v: usize) -> HWND {
    HWND(v as _)
}

// ---------- what dialogs may use ----------

pub fn settings() -> Option<Settings> {
    with(|a| a.s.clone())
}

/// Apply theme and frame colors of `look` to the window (Colors dialog).
pub fn preview_look(look: &Settings) {
    with(|a| {
        a.s.theme = look.theme;
        a.s.fg = look.fg;
        a.s.bg = look.bg;
        a.s.selection = look.selection;
        a.s.caption = look.caption;
        a.s.caption_text = look.caption_text;
        a.s.border = look.border;
        a.s.corners = look.corners;
        a.apply_theme();
        a.shown_title.clear();
    });
}

/// The config file of the slow profile.
pub fn config_path() -> Option<PathBuf> {
    with(|a| a.s.config.clone().or_else(|| a.default_config.clone())).flatten()
}

/// slow: write the look (theme, font, colors) into the config file.
pub fn save_config(owner: HWND) {
    let Some((pairs, path)) = with(|a| {
        (
            fast_core::look_pairs(&a.s),
            a.s.config.clone().or(a.default_config.clone()),
        )
    }) else {
        return;
    };
    let Some(path) = path else { return };
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let new = fast_core::update_config(&old, &pairs);
    let r = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&path, new));
    match r {
        Ok(()) => {
            with(|a| {
                a.s.config = Some(path.clone());
                a.config_note = format!("{} (written)", path.display());
            });
            flash(&format!("Saved to {}", path.display()));
        }
        Err(e) => dialogs::error(
            Some(owner),
            &format!("Cannot write {}:\n{e}", path.display()),
        ),
    }
}

pub fn text() -> Option<String> {
    let e = EDIT.get();
    (e != 0).then(|| get_text(h(e)))
}

/// Selection as UTF-16 offsets.
pub fn selection() -> (usize, usize) {
    let (mut a, mut b) = (0u32, 0u32);
    unsafe {
        send(
            h(EDIT.get()),
            EM_GETSEL,
            &mut a as *mut u32 as usize,
            &mut b as *mut u32 as isize,
        )
    };
    (a as usize, b as usize)
}

pub fn selected_text() -> Option<String> {
    let (a, b) = selection();
    let t = text()?;
    let units: Vec<u16> = t.encode_utf16().collect();
    units.get(a..b).map(String::from_utf16_lossy)
}

/// Select `[a, b)`; `b == usize::MAX` selects to the end.
pub fn select(a: usize, b: usize) {
    let e = h(EDIT.get());
    let b = if b == usize::MAX { -1 } else { b as isize };
    unsafe {
        send(e, EM_SETSEL, a, b);
        send(e, EM_SCROLLCARET, 0, 0);
    }
}

pub fn replace_selection(with: &str) {
    let w = crate::wide(with);
    unsafe { send(h(EDIT.get()), EM_REPLACESEL, 1, w.as_ptr() as isize) };
}

pub fn readonly() -> bool {
    let style = unsafe { GetWindowLongPtrW(h(EDIT.get()), GWL_STYLE) } as u32;
    style & ES_READONLY as u32 != 0
}

/// Show a short message in the status bar.
pub fn flash(msg: &str) {
    with(|a| {
        a.flash = msg.to_string();
        a.flash_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(4));
        a.update_status();
    });
}

// ---------- small Win32 helpers ----------

unsafe fn send(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))).0 }
}

fn get_text(edit: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(edit).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(edit, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

fn set_text(edit: HWND, text: &str) {
    let _ = unsafe { SetWindowTextW(edit, &HSTRING::from(text)) };
}

fn modified(edit: HWND) -> bool {
    unsafe { send(edit, EM_GETMODIFY, 0, 0) != 0 }
}

fn set_modified(edit: HWND, on: bool) {
    unsafe { send(edit, EM_SETMODIFY, on as usize, 0) };
}

fn set_readonly(edit: HWND, on: bool) {
    unsafe { send(edit, EM_SETREADONLY, on as usize, 0) };
}

fn dpi(hwnd: HWND) -> u32 {
    unsafe { GetDpiForWindow(hwnd) }.max(96)
}

/// Editor colors for these settings. Token colors follow the background.
fn look_of(s: &Settings, dark: bool) -> editor::Look {
    let (fg, bg) = theme::editor_colors(s, dark);
    let rgb = |c: COLORREF| ((c.0 & 0xff) << 16) | (c.0 & 0xff00) | ((c.0 >> 16) & 0xff);
    let (fg, bg) = (rgb(fg), rgb(bg));
    let mix = |a: u32, b: u32, t: f32| {
        let ch = |s: u32| {
            let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
            ((x + (y - x) * t).round() as u32) << s
        };
        ch(16) | ch(8) | ch(0)
    };
    let luma = |c: u32| {
        0.299 * ((c >> 16) & 0xff) as f32
            + 0.587 * ((c >> 8) & 0xff) as f32
            + 0.114 * (c & 0xff) as f32
    };
    let dark_bg = luma(bg) < 128.0;
    editor::Look {
        fg,
        bg,
        selection: s
            .selection
            .map_or(if dark_bg { 0x264f78 } else { 0xadd6ff }, |c| c.0),
        current_line: mix(bg, fg, 0.06),
        gutter_fg: mix(bg, fg, 0.45),
        gutter_bg: mix(bg, fg, 0.03),
        dark: dark_bg,
    }
}

fn create_edit(parent: HWND) -> HWND {
    let s = Settings::for_profile(fast_core::Profile::Fast);
    editor::create(parent, look_of(&s, false))
}

// ---------- menus ----------

fn item(menu: HMENU, id: u16, text: &str, enabled: bool) {
    let flags = if enabled {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED
    };
    let _ = unsafe { AppendMenuW(menu, flags, id as usize, &HSTRING::from(text)) };
}

fn sep(menu: HMENU) {
    let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
}

fn popup(parent: HMENU, text: &str) -> HMENU {
    unsafe {
        let m = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(parent, MF_POPUP, m.0 as usize, &HSTRING::from(text));
        m
    }
}

/// An item of an extension: without it, "(Pro)" and the Pro dialog;
/// switched off (--disable-NAME): grayed.
fn pro_item(menu: HMENU, id: u16, text: &str, key: &str, available: bool, on: bool) {
    let label = if available || !on {
        format!("{text}\t{key}")
    } else {
        format!("{text} (Pro)\t{key}")
    };
    item(menu, id, &label, on);
}

fn mode_cmd(m: Mode) -> u16 {
    match m {
        Mode::Calc => id::MODE_CALC,
        Mode::Notes => id::MODE_NOTES,
        Mode::Paint => id::MODE_PAINT,
        Mode::TimeTravel => id::MODE_TIME,
        Mode::Hex => id::MODE_HEX,
        Mode::Markdown => id::MODE_MD,
        Mode::Text => id::MODE_TEXT,
    }
}

fn cmd_mode(cmd: u16) -> Option<Mode> {
    Some(match cmd {
        id::MODE_CALC => Mode::Calc,
        id::MODE_NOTES => Mode::Notes,
        id::MODE_PAINT => Mode::Paint,
        id::MODE_TIME => Mode::TimeTravel,
        _ => return None,
    })
}

fn build_menu() -> (HMENU, HMENU, HMENU) {
    let bar = unsafe { CreateMenu() }.unwrap_or_default();

    let f = popup(bar, "&File");
    item(f, id::NEW, "&New\tCtrl+N", true);
    item(f, id::NEW_WINDOW, "New &Window\tCtrl+Shift+N", true);
    item(f, id::CLOSE_TAB, "&Close Tab\tCtrl+W", true);
    item(f, id::OPEN, "&Open...\tCtrl+O", true);
    item(f, id::OPEN_FOLDER, "Open &Folder...\tCtrl+Shift+O", true);
    item(f, id::SAVE, "&Save\tCtrl+S", true);
    item(f, id::SAVE_AS, "Save &As...\tCtrl+Shift+S", true);
    sep(f);
    item(
        f,
        id::RESTART_ADMIN,
        "&Restart as Administrator",
        !elevated(),
    );
    sep(f);
    let ex = popup(f, "&Export");
    let export = ext::get().export.is_some();
    let export_on = ext::enabled("export");
    pro_item(
        ex,
        id::EXPORT_MD,
        "Single-file &Markdown...",
        "",
        export,
        export_on,
    );
    pro_item(
        ex,
        id::EXPORT_HTML,
        "Single-file &HTML...",
        "",
        export,
        export_on,
    );
    sep(f);
    item(f, id::PAGE_SETUP, "Page Set&up...", true);
    item(f, id::PRINT, "&Print...\tCtrl+P", true);
    sep(f);
    item(f, id::EXIT, "E&xit", true);

    let e = popup(bar, "&Edit");
    item(e, id::UNDO, "&Undo\tCtrl+Z", true);
    item(e, id::REDO, "&Redo\tCtrl+Y", true);
    sep(e);
    item(e, id::CUT, "Cu&t\tCtrl+X", true);
    item(e, id::COPY, "&Copy\tCtrl+C", true);
    item(e, id::PASTE, "&Paste\tCtrl+V", true);
    item(e, id::DELETE, "De&lete\tDel", true);
    sep(e);
    item(e, id::FIND, "&Find...\tCtrl+F", true);
    item(e, id::FIND_NEXT, "Find &Next\tF3", true);
    item(e, id::FIND_PREV, "Find Pre&vious\tShift+F3", true);
    item(e, id::REPLACE, "&Replace...\tCtrl+H", true);
    item(e, id::GOTO, "&Go To...\tCtrl+G", true);
    sep(e);
    item(e, id::SELECT_ALL, "Select &All\tCtrl+A", true);
    item(e, id::TIME_DATE, "Time/&Date\tF5", true);

    let o = popup(bar, "F&ormat");
    item(o, id::WRAP, "&Word Wrap", true);
    item(o, id::FONT, "&Font...", true);
    item(o, id::COLORS, "&Colors...", true);
    sep(o);
    item(o, id::HIGHLIGHT, "Syntax &Highlighting\tCtrl+Shift+L", true);

    let v = popup(bar, "&View");
    let z = popup(v, "&Zoom");
    item(z, id::ZOOM_IN, "Zoom &In\tCtrl+Plus", true);
    item(z, id::ZOOM_OUT, "Zoom &Out\tCtrl+Minus", true);
    item(z, id::ZOOM_RESET, "&Restore Default Zoom\tCtrl+0", true);
    item(v, id::STATUS_BAR, "&Status Bar", true);
    item(v, id::TABS, "T&abs", true);
    item(v, id::TREE, "File &Tree\tCtrl+B", true);
    item(v, id::LINE_NUMBERS, "&Line Numbers", true);
    item(v, id::SPLIT, "S&plit View\tCtrl+\\", true);
    sep(v);
    item(v, id::MODE_TEXT, "Te&xt", true);
    item(
        v,
        id::MODE_HEX,
        "&Hex Editor\tCtrl+Shift+H",
        ext::enabled("hex"),
    );
    item(
        v,
        id::MODE_MD,
        "&Markdown Preview\tCtrl+Shift+M",
        ext::enabled("markdown"),
    );
    let has = |m: Mode| ext::feature(m).is_some();
    let on = |m: Mode| ext::enabled(ext::mode_name(m));
    for (cmd, text, key, m) in [
        (id::MODE_CALC, "&Calc Preview", "Ctrl+Shift+K", Mode::Calc),
        (id::MODE_NOTES, "&Notes", "Ctrl+Shift+J", Mode::Notes),
        (id::MODE_PAINT, "&Image Editor", "Ctrl+Shift+I", Mode::Paint),
        (
            id::MODE_TIME,
            "&Git Time Travel",
            "Ctrl+Shift+G",
            Mode::TimeTravel,
        ),
    ] {
        pro_item(v, cmd, text, key, has(m), on(m));
    }
    sep(v);
    let t = popup(v, "T&heme");
    item(t, id::THEME_SYSTEM, "&System", true);
    item(t, id::THEME_LIGHT, "&Light", true);
    item(t, id::THEME_DARK, "&Dark", true);

    let hm = popup(bar, "&Help");
    item(hm, id::COMMAND_LINE, "&Command Line...\tF1", true);
    sep(hm);
    item(
        hm,
        id::LICENSE,
        if ext::get().features.is_empty() {
            "Enter &License Key..."
        } else {
            "&License..."
        },
        ext::get().license.is_some(),
    );
    sep(hm);
    item(hm, id::ABOUT, "&About fast", true);

    (bar, v, t)
}

fn accelerators() -> HACCEL {
    let c = FVIRTKEY | FCONTROL;
    let cs = FVIRTKEY | FCONTROL | FSHIFT;
    let k = |ch: char| ch as u16;
    let table = [
        (c, k('N'), id::NEW),
        (cs, k('N'), id::NEW_WINDOW),
        (c, k('T'), id::NEW),
        (c, k('W'), id::CLOSE_TAB),
        (c, VK_TAB.0, id::NEXT_TAB),
        (cs, VK_TAB.0, id::PREV_TAB),
        (c, VK_NEXT.0, id::NEXT_TAB),
        (c, VK_PRIOR.0, id::PREV_TAB),
        (c, k('O'), id::OPEN),
        (c, k('S'), id::SAVE),
        (cs, k('S'), id::SAVE_AS),
        (c, k('A'), id::SELECT_ALL),
        (c, k('P'), id::PRINT),
        (c, k('F'), id::FIND),
        (FVIRTKEY, VK_F3.0, id::FIND_NEXT),
        (FVIRTKEY | FSHIFT, VK_F3.0, id::FIND_PREV),
        (c, k('H'), id::REPLACE),
        (c, k('G'), id::GOTO),
        (FVIRTKEY, VK_F5.0, id::TIME_DATE),
        (FVIRTKEY, VK_F1.0, id::COMMAND_LINE),
        (cs, k('L'), id::HIGHLIGHT),
        (cs, k('H'), id::MODE_HEX),
        (cs, k('M'), id::MODE_MD),
        (c, VK_OEM_5.0, id::SPLIT),
        (c, k('B'), id::TREE),
        (cs, k('O'), id::OPEN_FOLDER),
        (cs, k('K'), id::MODE_CALC),
        (cs, k('J'), id::MODE_NOTES),
        (cs, k('I'), id::MODE_PAINT),
        (cs, k('G'), id::MODE_TIME),
        (c, VK_OEM_PLUS.0, id::ZOOM_IN),
        (c, VK_ADD.0, id::ZOOM_IN),
        (c, VK_OEM_MINUS.0, id::ZOOM_OUT),
        (c, VK_SUBTRACT.0, id::ZOOM_OUT),
        (c, k('0'), id::ZOOM_RESET),
    ];
    let accel: Vec<ACCEL> = table
        .iter()
        .map(|&(f, key, cmd)| ACCEL { fVirt: f, key, cmd })
        .collect();
    unsafe { CreateAcceleratorTableW(&accel) }.unwrap_or_default()
}

// ---------- the application ----------

impl App {
    fn name(&self) -> String {
        self.d.name()
    }

    fn is_dirty(&self) -> bool {
        self.d.is_dirty()
    }

    fn sync_menus(&mut self) {
        let check = |id: u16, on: bool| unsafe {
            CheckMenuItem(
                self.menu,
                id as u32,
                (MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED }).0,
            );
        };
        check(id::WRAP, self.s.wrap);
        check(id::HIGHLIGHT, self.s.highlight);
        check(id::STATUS_BAR, self.s.status_bar);
        check(id::LINE_NUMBERS, self.s.line_numbers);
        check(id::SPLIT, self.s.split);
        check(id::TREE, self.s.tree);
        check(id::TABS, self.s.tabs);
        let mode = if let Some((m, _)) = &self.d.view {
            mode_cmd(*m)
        } else if self.d.hex {
            id::MODE_HEX
        } else if let Some((m, _)) = &self.d.pane {
            mode_cmd(*m)
        } else if self.d.md_preview {
            id::MODE_MD
        } else {
            id::MODE_TEXT
        };
        let _ = unsafe {
            CheckMenuRadioItem(
                self.view_menu,
                id::MODE_TEXT as u32,
                id::MODE_TIME as u32,
                mode as u32,
                MF_BYCOMMAND.0,
            )
        };
        let th = match self.s.theme {
            Theme::System => id::THEME_SYSTEM,
            Theme::Light => id::THEME_LIGHT,
            Theme::Dark => id::THEME_DARK,
        };
        let _ = unsafe {
            CheckMenuRadioItem(
                self.theme_menu,
                id::THEME_SYSTEM as u32,
                id::THEME_DARK as u32,
                th as u32,
                MF_BYCOMMAND.0,
            )
        };
        let readonly_binary = self.d.binary.is_some();
        unsafe {
            let en = |id: u16, on: bool| {
                let _ = EnableMenuItem(
                    self.menu,
                    id as u32,
                    MF_BYCOMMAND | if on { MF_ENABLED } else { MF_GRAYED },
                );
            };
            en(id::WRAP, !self.d.hex);
            en(id::MODE_TEXT, true);
            en(id::SAVE, !readonly_binary || self.d.path.is_none());
            en(
                id::REPLACE,
                !self.d.hex && !readonly_binary && !self.s.readonly,
            );
            en(id::GOTO, !self.s.wrap || self.d.hex);
            for id in [id::FIND, id::FIND_NEXT, id::FIND_PREV, id::HIGHLIGHT] {
                en(id, !self.d.hex);
            }
            en(id::LINE_NUMBERS, !self.d.hex);
        }
        self.sync_panes();
        let plain = self.d.hex;
        for v in self.views() {
            editor::set_options(
                v,
                self.s.wrap && !plain,
                self.s.line_numbers && !plain,
                self.s.highlight && !plain,
                self.d.language,
            );
        }
    }

    fn views(&self) -> Vec<HWND> {
        std::iter::once(self.d.edit)
            .chain((!self.edit2.is_invalid()).then_some(self.edit2))
            .collect()
    }

    fn set_ro(&self, on: bool) {
        for v in self.views() {
            set_readonly(v, on);
        }
    }

    fn preview_look(&self) -> preview::Look {
        let l = look_of(&self.s, self.dark);
        preview::Look {
            fg: l.fg,
            bg: l.bg,
            dark: l.dark,
        }
    }

    fn apply_font(&mut self) {
        for v in self.views() {
            editor::set_font(v, &self.s.font, self.s.zoom);
        }
        if !self.preview.is_invalid() {
            preview::set_font(self.preview, &self.s.font, self.s.zoom);
        }
        self.apply_ext_look();
        if !self.d.hexview.is_invalid() {
            hexview::set_font(self.d.hexview, self.s.font.size_pt, self.s.zoom);
        }
    }

    fn apply_theme(&mut self) {
        self.dark = theme::is_dark(self.s.theme);
        theme::apply_frame(self.hwnd, &self.s, self.dark);
        theme::remember(&self.s, self.dark);
        theme::set_app_dark(self.hwnd, self.dark);
        crate::status::set_colors(self.status, self.dark);
        crate::infobar::set_colors(self.dark);
        let tl = look_of(&self.s, self.dark);
        crate::tabbar::set_colors(tl.fg, tl.bg, tl.dark);
        let look = look_of(&self.s, self.dark);
        for v in self
            .views()
            .into_iter()
            .chain((!self.preview.is_invalid()).then_some(self.preview))
        {
            theme::apply_control(v, self.dark);
        }
        for v in self.views() {
            editor::set_look(v, look);
        }
        if !self.preview.is_invalid() {
            preview::set_look(self.preview, self.preview_look());
        }
        if !self.tree.is_invalid() {
            tree::set_look(look.fg, look.bg, look.dark);
        }
        if !self.d.hexview.is_invalid() {
            hexview::set_look(self.d.hexview, look);
            theme::apply_control(self.d.hexview, self.dark);
        }
        self.apply_ext_look();
        let gap = look.gutter_bg;
        GAP_COLOR.set(((gap & 0xff) << 16) | (gap & 0xff00) | ((gap >> 16) & 0xff));
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, true) };
        self.sync_menus();
    }

    fn update_title(&mut self) {
        let title = format!(
            "{}{} - {}{}{}",
            if self.is_dirty() { "*" } else { "" },
            self.name(),
            self.s.profile.name(),
            match crate::edition() {
                "Community" => String::new(),
                e => format!(" {e}"),
            },
            if elevated() { " (Administrator)" } else { "" }
        );
        if title != self.shown_title {
            let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(&title)) };
            self.shown_title = title;
        }
    }

    fn sync_preview(&mut self) {
        self.sync_pane(false);
        if self.preview.is_invalid() {
            return;
        }
        let v = unsafe { send(self.d.edit, editor::EM_GETVERSION, 0, 0) };
        if v != self.last_version {
            self.last_version = v;
            preview::set_markdown(self.preview, &get_text(self.d.edit));
        }
        let active = h(EDIT.get());
        let line = unsafe { send(active, EM_LINEFROMCHAR, usize::MAX, 0) };
        if line != self.last_line && SHOW_MAIN.get() {
            self.last_line = line;
            preview::scroll_to_line(self.preview, line as usize);
        }
    }

    /// Create or remove the second pane to match split and preview.
    fn tree_root(&self) -> Option<PathBuf> {
        if let Some(p) = &self.s.pin {
            return Some(fast_core::path::absolute(p));
        }
        let base = self
            .d
            .path
            .as_ref()
            // A file inside an archive: the folder that holds the archive.
            .map(|p| fast_archive::split(p).map_or(p.clone(), |(a, _)| a))
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| std::env::current_dir().ok())?;
        Some(fast_tree::find_root(&base).unwrap_or(base))
    }

    fn sync_panes(&mut self) {
        if self.s.tree && self.tree.is_invalid() {
            self.tree = tree::create(self.hwnd);
            let l = look_of(&self.s, self.dark);
            tree::set_look(l.fg, l.bg, l.dark);
            tree::set_root(self.tree_root());
            if let Some(p) = &self.d.path {
                tree::reveal(p);
            }
        } else if !self.s.tree && !self.tree.is_invalid() {
            let _ = unsafe { DestroyWindow(self.tree) };
            self.tree = HWND::default();
        }
        TREE.set(self.tree.0 as usize);
        let covered = self.d.view.is_some();
        let want_preview = self.d.md_preview && !self.d.hex && !covered;
        // The pane stays while hex or a view covers it, hidden.
        let pane_shown = self.d.pane.is_some() && !self.d.hex && !covered;
        if let Some((_, p)) = &self.d.pane {
            let _ = unsafe { ShowWindow(p.hwnd(), if pane_shown { SW_SHOW } else { SW_HIDE }) };
        }
        let want_edit2 = self.s.split && !want_preview && !pane_shown && !self.d.hex && !covered;
        let look = look_of(&self.s, self.dark);
        if want_preview && self.preview.is_invalid() {
            self.preview = preview::create(self.hwnd, self.preview_look());
            preview::set_font(self.preview, &self.s.font, self.s.zoom);
            theme::apply_control(self.preview, self.dark);
            self.last_version = -1;
            self.last_line = -1;
        } else if !want_preview && !self.preview.is_invalid() {
            let _ = unsafe { DestroyWindow(self.preview) };
            self.preview = HWND::default();
        }
        if want_edit2 && self.edit2.is_invalid() {
            self.edit2 = editor::create_view(self.hwnd, look, Some(self.d.edit));
            editor::set_font(self.edit2, &self.s.font, self.s.zoom);
            theme::apply_control(self.edit2, self.dark);
            set_readonly(self.edit2, readonly());
        } else if !want_edit2 && !self.edit2.is_invalid() {
            if EDIT.get() == self.edit2.0 as usize {
                EDIT.set(self.d.edit.0 as usize);
            }
            let _ = unsafe { DestroyWindow(self.edit2) };
            self.edit2 = HWND::default();
        }
        let second = if !self.preview.is_invalid() {
            self.preview
        } else if let Some((_, p)) = self.d.pane.as_ref().filter(|_| pane_shown) {
            p.hwnd()
        } else {
            self.edit2
        };
        SECOND.set(second.0 as usize);
        SHOW_MAIN.set(!(want_preview && !self.s.split));
        layout(self.hwnd);
        self.sync_preview();
    }

    fn update_status(&mut self) {
        self.refresh_tabs();
        self.update_title();
        self.sync_preview();
        if !self.s.status_bar {
            return;
        }
        let hexinfo = if self.d.hex {
            hexview::info(self.d.hexview)
        } else {
            None
        };
        let flashing = self
            .flash_until
            .is_some_and(|t| std::time::Instant::now() < t);
        let view_info = match &self.d.view {
            Some(_) if flashing => Some((self.flash.clone(), String::new())),
            Some((_, v)) => v.status(),
            None => None,
        };
        if self.d.view.is_some() {
            if let Some((info, pos)) = view_info {
                let parts = [info, pos, String::new(), String::new(), String::new()];
                for (i, text) in parts.iter().enumerate() {
                    if *text != self.shown_status[i] {
                        let w = crate::wide(text);
                        unsafe { send(self.status, SB_SETTEXTW, i, w.as_ptr() as isize) };
                        self.shown_status[i] = text.clone();
                    }
                }
                return;
            }
        }
        let pos = if let Some(i) = &hexinfo {
            let mut p = format!("Offset 0x{:X} ({})", i.caret, i.caret);
            if i.selected > 1 {
                p.push_str(&format!(" · {} bytes", i.selected));
            }
            p
        } else {
            let (mut start, mut end) = (0u32, 0u32);
            unsafe {
                let active = h(EDIT.get());
                send(
                    active,
                    EM_GETSEL,
                    &mut start as *mut u32 as usize,
                    &mut end as *mut u32 as isize,
                );
                let line = send(active, EM_LINEFROMCHAR, end as usize, 0);
                let first = send(active, EM_LINEINDEX, line as usize, 0);
                format!("Ln {}, Col {}", line + 1, end as isize - first + 1)
            }
        };
        if self
            .flash_until
            .is_some_and(|t| std::time::Instant::now() > t)
        {
            self.flash.clear();
            self.flash_until = None;
        }
        let mut info = if self.flash.is_empty() {
            self.d.note.clone()
        } else {
            self.flash.clone()
        };
        if self.d.hex {
            let mode = match &hexinfo {
                Some(i) if i.insert => "INS",
                _ => "OVR",
            };
            let len = hexinfo.as_ref().map_or(0, |i| i.len);
            info = match self.d.binary {
                Some(_) if !self.d.note.is_empty() => format!("{} · {mode}", self.d.note),
                Some(k) => match hexinfo.as_ref().and_then(|i| i.zone.as_deref()) {
                    Some(z) => format!("{} · {z} · {mode}", k.describe()),
                    None => format!("{} · {len} bytes · {mode}", k.describe()),
                },
                None => format!("Hex · {len} bytes · {mode}"),
            };
        } else if self.s.highlight && self.d.language != Language::Plain && info.is_empty() {
            info = self.d.language.label().into();
        }
        let parts = [
            info,
            pos,
            format!("{}%", self.s.zoom),
            if self.d.binary.is_some() {
                String::new()
            } else {
                self.d.line_ending.label().into()
            },
            if self.d.binary.is_some() {
                "Binary".into()
            } else {
                self.d.encoding.label().into()
            },
        ];
        for (i, text) in parts.iter().enumerate() {
            if *text != self.shown_status[i] {
                let w = crate::wide(text);
                unsafe { send(self.status, SB_SETTEXTW, i, w.as_ptr() as isize) };
                self.shown_status[i] = text.clone();
            }
        }
    }

    fn set_status_visible(&mut self, on: bool) {
        self.s.status_bar = on;
        unsafe {
            let _ = ShowWindow(self.status, if on { SW_SHOW } else { SW_HIDE });
        }
        self.shown_status = Default::default();
        layout(self.hwnd);
        self.update_status();
        self.sync_menus();
    }

    fn set_wrap(&mut self, on: bool) {
        if self.d.hex {
            return;
        }
        self.s.wrap = on;
        self.sync_menus();
    }

    fn set_hex(&mut self, on: bool) {
        if on == self.d.hex || (on && !ext::enabled("hex")) {
            return;
        }
        if on {
            let bytes = if self.d.binary.is_some() {
                self.d.bytes.clone()
            } else {
                self.d.dirty_before_hex = modified(self.d.edit);
                fast_text::encode(&get_text(self.d.edit), self.d.encoding, self.d.line_ending)
            };
            if self.d.hexview.is_invalid() {
                self.d.hexview = hexview::create(self.hwnd, look_of(&self.s, self.dark));
                hexview::set_font(self.d.hexview, self.s.font.size_pt, self.s.zoom);
                theme::apply_control(self.d.hexview, self.dark);
                HEX_WIN.set(self.d.hexview.0 as usize);
            }
            hexview::set_bytes(self.d.hexview, bytes, self.s.readonly);
            self.d.hex = true;
            HEX_ON.set(true);
            EDIT.set(self.d.hexview.0 as usize);
        } else {
            if hexview::modified(self.d.hexview) {
                let bytes = hexview::bytes(self.d.hexview);
                if self.d.binary.is_some() {
                    self.d.bytes = bytes;
                    self.d.bin_dirty = true;
                } else {
                    let d = fast_text::decode_with(&bytes, dialogs::legacy_encoding());
                    self.d.encoding = d.encoding;
                    self.d.line_ending = d.line_ending;
                    set_text(self.d.edit, &d.text);
                    set_modified(self.d.edit, true);
                }
            }
            if self.d.binary.is_some() {
                set_text(self.d.edit, &fast_text::decode(&self.d.bytes).text);
                self.set_ro(true);
            }
            self.d.hex = false;
            HEX_ON.set(false);
            EDIT.set(self.d.edit.0 as usize);
        }
        self.sync_menus();
        layout(self.hwnd);
        unsafe {
            let _ = SetFocus(Some(h(EDIT.get())));
        }
        self.update_status();
    }

    fn new_doc(&mut self) {
        self.drop_view();
        self.set_offer(None, "");
        self.d.hex = false;
        HEX_ON.set(false);
        EDIT.set(self.d.edit.0 as usize);
        self.d.bin_dirty = false;
        self.d.binary = None;
        self.d.bytes.clear();
        self.d.path = None;
        self.d.encoding = Encoding::Utf8;
        self.d.line_ending = LineEnding::CrLf;
        self.d.language = Language::Plain;
        set_text(self.d.edit, "");
        set_modified(self.d.edit, false);
        self.set_ro(self.s.readonly);
        self.sync_menus();
        self.update_status();
    }

    fn open(&mut self, path: &Path) -> Result<(), String> {
        // Reserved names (nul, con) and long paths work through \\?\ paths.
        let abs = fast_core::path::display(&fast_core::path::absolute(path));
        let path = abs.as_path();
        // An ordinary file, or one inside an archive.
        let bytes = fast_archive::read_file(path)
            .map_err(|e| format!("Cannot open {}:\n{e}", path.display()))?;
        self.new_doc();
        self.d.path = Some(path.to_path_buf());
        self.d.language = Language::detect(path, &bytes[..bytes.len().min(256)]);
        if let Some(kind) = fast_hex::detect(&bytes) {
            self.d.binary = Some(kind);
            self.d.bytes = bytes;
            if ext::enabled("hex") {
                self.set_hex(true);
            } else {
                // Without the hex editor: the bytes as text, read-only. NUL would
                // end a Win32 string, so it shows as a dot.
                let text = fast_text::decode(&self.d.bytes).text.replace('\0', "·");
                set_text(self.d.edit, &text);
                self.set_ro(true);
            }
            let doc = self.doc(false);
            let hint = ext::features().find_map(|f| (f.hint)(&doc).map(|t| (f.mode, t)));
            match hint {
                Some((m, text)) => self.set_offer(Some(m), &text),
                None if kind.is_image()
                    && ext::feature(Mode::Paint).is_none()
                    && ext::enabled("paint") =>
                {
                    self.set_offer(
                        Some(Mode::Paint),
                        &format!(
                            "{}. fast Pro opens it in the image editor.",
                            kind.describe()
                        ),
                    )
                }
                None => {}
            }
        } else {
            // Decoded straight into the editor's blocks: no whole-text copy.
            let (buf, encoding, line_ending) =
                fast_text::decode_buffer(&bytes, dialogs::legacy_encoding());
            drop(bytes);
            self.d.encoding = encoding;
            self.d.line_ending = line_ending;
            editor::set_buffer(self.d.edit, buf);
            set_modified(self.d.edit, false);
            self.set_ro(self.s.readonly);
        }
        self.sync_menus();
        self.update_status();
        if !self.tree.is_invalid() {
            // Follow the file to its folder unless the root is pinned.
            let inside = tree::root().is_some_and(|r| path.starts_with(r));
            if self.s.pin.is_none() && !inside {
                tree::set_root(self.tree_root());
            }
            tree::reveal(path);
        }
        Ok(())
    }

    fn write(&mut self, path: &Path) -> Result<(), String> {
        let from_view = match &mut self.d.view {
            Some((_, v)) => v.save(path).transpose()?,
            None => None,
        };
        let bytes = if let Some(b) = &from_view {
            b.clone()
        } else if self.d.hex {
            hexview::bytes(self.d.hexview)
        } else if self.d.binary.is_some() {
            self.d.bytes.clone()
        } else {
            fast_text::encode(&get_text(self.d.edit), self.d.encoding, self.d.line_ending)
        };
        // An ordinary file, or one inside an archive (rewritten).
        fast_archive::write_file(path, &bytes)
            .map_err(|e| format!("Cannot save {}:\n{e}", path.display()))?;
        if let Some(written) = from_view {
            if let Some((_, v)) = &mut self.d.view {
                v.saved();
            }
            // What is under the view matches the file again.
            if self.d.binary.is_some() {
                if self.d.hex {
                    hexview::set_bytes(self.d.hexview, written.clone(), self.s.readonly);
                }
                self.d.bytes = written;
            } else {
                set_text(self.d.edit, &String::from_utf8_lossy(&written));
            }
        }
        self.d.path = Some(path.to_path_buf());
        self.d.language = Language::from_path(path);
        if self.d.hex {
            let saved = hexview::bytes(self.d.hexview);
            hexview::set_modified(self.d.hexview, false);
            self.d.dirty_before_hex = false;
            if self.d.binary.is_some() {
                self.d.bytes = saved;
            } else {
                // The text view shows what was saved.
                let d = fast_text::decode(&saved);
                set_text(self.d.edit, &d.text);
            }
        }
        self.d.bin_dirty = false;
        set_modified(self.d.edit, false);
        self.sync_menus();
        self.update_status();
        if !self.tree.is_invalid() {
            tree::refresh(self.d.path.as_deref());
        }
        Ok(())
    }

    fn insert_time_date(&self) {
        if self.d.hex || self.s.readonly {
            return;
        }
        let t = unsafe { GetLocalTime() };
        let s = format!(
            "{:02}:{:02} {:04}-{:02}-{:02}",
            t.wHour, t.wMinute, t.wYear, t.wMonth, t.wDay
        );
        let w = crate::wide(&s);
        unsafe { send(self.d.edit, EM_REPLACESEL, 1, w.as_ptr() as isize) };
    }

    fn about_info(&self) -> dialogs::AboutInfo {
        let env = fast_core::ENV_KEYS
            .iter()
            .map(|(k, _)| *k)
            .chain(["FAST_DISABLE_MENUBAR_ON_ALT"])
            .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}")))
            .collect();
        dialogs::AboutInfo {
            exe: std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            profile: self.s.profile.name(),
            config: self.config_note.clone(),
            env,
            warnings: self.s.warnings.clone(),
            gpu: crate::gpu::describe(),
        }
    }
}

fn layout(hwnd: HWND) {
    let edit = MAIN_EDIT.get();
    if edit == 0 {
        return;
    }
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let status = h(STATUS.get());
        let mut sh = 0;
        // The window's own style, not IsWindowVisible: the frame may still be hidden.
        let shown =
            STATUS.get() != 0 && (GetWindowLongPtrW(status, GWL_STYLE) as u32 & WS_VISIBLE.0) != 0;
        if shown {
            send(status, WM_SIZE, 0, 0);
            let mut r = RECT::default();
            let _ = GetWindowRect(status, &mut r);
            sh = r.bottom - r.top;
            let d = dpi(hwnd) as i32;
            let s = |v: i32| v * d / 96;
            let w = rc.right;
            let edges = [
                (w - s(470)).max(0),
                (w - s(330)).max(0),
                (w - s(270)).max(0),
                (w - s(150)).max(0),
                -1,
            ];
            send(status, SB_SETPARTS, edges.len(), edges.as_ptr() as isize);
        }
        let ht = (rc.bottom - sh).max(0);
        let gap = (5 * dpi(hwnd) as i32 / 96).max(4);
        // File tree on the left.
        let mut x0 = 0;
        TREE_SPLIT_X.set(-1);
        if TREE.get() != 0 {
            let tw = ((TREE_W.get() * dpi(hwnd) as f32 / 96.0) as i32)
                .min(rc.right - gap * 4)
                .max(0);
            let _ = MoveWindow(h(TREE.get()), 0, 0, tw, ht, true);
            TREE_SPLIT_X.set(tw);
            x0 = tw + gap;
        }
        X0.set(x0);
        let w = (rc.right - x0).max(0);
        // The tab strip, then the offer bar, then the document.
        let tabs = TABS.get();
        let ty = if tabs != 0 {
            let th = crate::tabbar::height(hwnd).min(ht);
            let _ = MoveWindow(h(tabs), x0, 0, w, th, true);
            let _ = ShowWindow(h(tabs), SW_SHOW);
            th
        } else {
            0
        };
        let info = INFO.get();
        let y0 = if INFO_ON.get() && info != 0 {
            let bh = crate::infobar::height(hwnd).min(ht - ty);
            let _ = MoveWindow(h(info), x0, ty, w, bh, true);
            let _ = ShowWindow(h(info), SW_SHOW);
            ty + bh
        } else {
            if info != 0 {
                let _ = ShowWindow(h(info), SW_HIDE);
            }
            ty
        };
        let ht = ht - y0;
        let second = SECOND.get();
        SPLIT_X.set(-1);
        let hexw = HEX_WIN.get();
        if hexw != 0 {
            let _ = ShowWindow(h(hexw), if HEX_ON.get() { SW_SHOW } else { SW_HIDE });
        }
        let vieww = VIEW_WIN.get();
        if vieww != 0 {
            for other in [edit, hexw] {
                if other != 0 {
                    let _ = ShowWindow(h(other), SW_HIDE);
                }
            }
            let _ = ShowWindow(h(vieww), SW_SHOW);
            let _ = MoveWindow(h(vieww), x0, y0, w, ht, true);
        } else if HEX_ON.get() && hexw != 0 {
            let _ = ShowWindow(h(edit), SW_HIDE);
            let _ = MoveWindow(h(hexw), x0, y0, w, ht, true);
        } else if second == 0 {
            let _ = ShowWindow(h(edit), SW_SHOW);
            let _ = MoveWindow(h(edit), x0, y0, w, ht, true);
        } else if !SHOW_MAIN.get() {
            let _ = ShowWindow(h(edit), SW_HIDE);
            let _ = MoveWindow(h(second), x0, y0, w, ht, true);
        } else {
            let _ = ShowWindow(h(edit), SW_SHOW);
            let left = (((w - gap) as f32) * RATIO.get()) as i32;
            SPLIT_X.set(x0 + left);
            let _ = MoveWindow(h(edit), x0, y0, left, ht, true);
            let _ = MoveWindow(
                h(second),
                x0 + left + gap,
                y0,
                (w - left - gap).max(0),
                ht,
                true,
            );
        }
    }
}

// ---------- commands ----------

/// Ask to save a changed document. `false` means: stop, the user cancelled.
fn confirm_discard(hwnd: HWND) -> bool {
    let Some((dirty, name)) = with(|a| (a.is_dirty(), a.name())) else {
        return false;
    };
    if !dirty {
        return true;
    }
    let r = dialogs::confirm_save(hwnd, &name);
    if r == IDYES {
        save(hwnd, false)
    } else {
        r == IDNO
    }
}

fn save(hwnd: HWND, ask: bool) -> bool {
    let Some((current, enc, eol, binary, hex)) = with(|a| {
        (
            a.d.path.clone(),
            a.d.encoding,
            a.d.line_ending,
            a.d.binary.is_some(),
            a.d.hex,
        )
    }) else {
        return false;
    };
    // A view that saves its own formats (notes, images) names them.
    let types = with(|a| a.d.view.as_ref().map(|(_, v)| v.file_types())).flatten();
    if let Some(types) = types.filter(|t| !t.is_empty()) {
        let path = match (&current, ask) {
            (Some(p), false) => p.clone(),
            _ => {
                let dir = current
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_default();
                let stem = current
                    .as_deref()
                    .and_then(Path::file_stem)
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Untitled".into());
                let filter: String = types
                    .iter()
                    .map(|(name, ext)| format!("{name} (*.{ext})\0*.{ext}\0"))
                    .collect();
                let suggested = dir.join(format!("{stem}.{}", types[0].1));
                match dialogs::save_file(hwnd, &suggested, &filter, types[0].1) {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        return match with(|a| a.write(&path)) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                dialogs::error(Some(hwnd), &e);
                false
            }
            None => false,
        };
    }
    let (mut path, enc, eol, archive) = match (&current, ask) {
        (Some(p), false) => (p.clone(), enc, eol, None),
        _ => match dialogs::save_as(hwnd, current.as_deref(), enc, eol) {
            Some(x) => x,
            None => return false,
        },
    };
    // Into an archive: notes.txt with ZIP is notes.zip holding notes.txt
    // (notes.zip typed: the archive itself, holding the document's name).
    if let Some(ext) = archive {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (archive_path, entry) = if name.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
            let entry = current
                .as_deref()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled.txt".into());
            (path.clone(), entry)
        } else {
            let stem = name
                .rsplit_once('.')
                .map_or(name.as_str(), |(s, _)| s)
                .to_string();
            (path.with_file_name(format!("{stem}.{ext}")), name)
        };
        if let Err(e) = fast_archive::save_into(&archive_path, ext, &entry, b"") {
            dialogs::error(
                Some(hwnd),
                &format!("Cannot save {}:\n{e}", archive_path.display()),
            );
            return false;
        }
        path = archive_path.join(entry.replace('/', "\\"));
    }
    if !binary && !hex {
        let lost = with(|a| fast_text::unencodable(&get_text(a.d.edit), enc)).unwrap_or(0);
        if lost > 0 {
            let msg = format!(
                "{lost} character(s) cannot be stored in {} and will be saved as \"?\".

Save anyway?",
                enc.label()
            );
            let r = unsafe {
                MessageBoxW(
                    Some(hwnd),
                    &HSTRING::from(msg),
                    w!("fast"),
                    MB_YESNO | MB_ICONWARNING,
                )
            };
            if r != IDYES {
                return false;
            }
        }
        with(|a| {
            a.d.encoding = enc;
            a.d.line_ending = eol;
        });
    }
    match with(|a| a.write(&path)) {
        Some(Ok(())) => true,
        Some(Err(e)) => {
            dialogs::error(Some(hwnd), &e);
            false
        }
        None => false,
    }
}

fn open_path(hwnd: HWND, path: &Path) {
    // An archive opens in the file tree, as a folder.
    let abs = fast_core::path::display(&fast_core::path::absolute(path));
    if ext::enabled("tree") && fast_archive::is_archive(&abs) {
        with(|a| {
            a.s.pin = Some(abs.clone());
            a.s.tree = true;
            a.sync_menus();
        });
        tree::set_root(Some(abs));
        return;
    }
    // With tabs: the tab that has the file, or a new one unless this one
    // is empty.
    if tabs_on() {
        let target = fast_core::path::display(&fast_core::path::absolute(path));
        if with(|a| a.select_path(&target)) == Some(true) {
            return;
        }
        with(|a| {
            if !a.d.is_pristine() {
                a.new_tab();
            }
        });
    }
    // A view stays when the next file suits it (one image after another).
    let previous = with(|a| a.d.view.as_ref().map(|v| v.0)).flatten();
    match with(|a| a.open(path)) {
        Some(Err(e)) => dialogs::error(Some(hwnd), &e),
        Some(Ok(())) => {
            let keep = previous
                .and_then(ext::feature)
                .filter(|f| with(|a| a.doc(false)).is_some_and(|d| (f.accepts)(&d)));
            match keep {
                Some(f) => {
                    feature_open(hwnd, f, false);
                }
                // Some files open in a feature by themselves (KeePass in notes).
                None => auto_open(hwnd),
            }
        }
        None => {}
    }
}

fn spawn(path: Option<&Path>) {
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        if let Some(p) = path {
            cmd.arg("--").arg(p);
        }
        let _ = cmd.spawn();
    }
}

fn command_line(hwnd: HWND) {
    let (name, dark) = with(|a| (a.s.profile.name(), a.dark)).unwrap_or(("fast", false));
    dialogs::command_line(Some(hwnd), &fast_core::help_text(name), dark, false);
}

fn on_command(hwnd: HWND, cmd: u16) {
    let edit = h(EDIT.get());
    let zoom = |delta: i32| {
        with(|a| {
            a.s.zoom = if delta == 0 {
                100
            } else {
                (a.s.zoom as i32 + delta).clamp(10, 500) as u16
            };
            a.apply_font();
            a.update_status();
        });
    };
    unsafe {
        match cmd {
            id::NEW => {
                if tabs_on() {
                    with(|a| a.new_tab());
                } else if confirm_discard(hwnd) {
                    with(|a| a.new_doc());
                }
            }
            id::CLOSE_TAB => close_tab(hwnd),
            id::NEXT_TAB | id::PREV_TAB => {
                with(|a| {
                    let n = a.docs.len();
                    let i = if cmd == id::NEXT_TAB {
                        (a.active + 1) % n
                    } else {
                        (a.active + n - 1) % n
                    };
                    a.switch_to(i);
                });
            }
            id::NEW_WINDOW => spawn(None),
            id::RESTART_ADMIN => restart_as_admin(hwnd),
            id::OPEN => {
                if tabs_on() || confirm_discard(hwnd) {
                    if let Some(p) = dialogs::open_file(hwnd) {
                        open_path(hwnd, &p);
                    }
                }
            }
            id::SAVE => {
                save(hwnd, false);
            }
            id::SAVE_AS => {
                save(hwnd, true);
            }
            id::EXPORT_MD | id::EXPORT_HTML if !ext::enabled("export") => {}
            id::MODE_MD if !ext::enabled("markdown") => {}
            id::EXPORT_MD | id::EXPORT_HTML => match ext::get().export {
                Some(f) => export(hwnd, f, cmd == id::EXPORT_HTML),
                None => dialogs::pro_gate(hwnd, "Single-file export"),
            },
            crate::infobar::CMD_ACCEPT => {
                if let Some(m) = with(|a| a.d.offer).flatten() {
                    feature_toggle(hwnd, m);
                }
            }
            crate::infobar::CMD_DISMISS => {
                with(|a| a.set_offer(None, ""));
            }
            id::PAGE_SETUP => crate::print::page_setup(hwnd),
            id::PRINT => {
                let job = with(|a| {
                    let text = if a.d.hex {
                        fast_hex::dump(&hexview::bytes(a.d.hexview), usize::MAX)
                    } else {
                        get_text(a.d.edit)
                    };
                    (a.name(), text, a.s.font.clone())
                });
                if let Some((name, text, font)) = job {
                    // Debug builds: FAST_TEST_PRINT_PDF=<file> prints without the dialog.
                    #[cfg(debug_assertions)]
                    if let Ok(pdf) = std::env::var("FAST_TEST_PRINT_PDF") {
                        if let Err(e) = crate::print::print_to_pdf(&pdf, &name, &text, &font) {
                            dialogs::error(Some(hwnd), &e);
                        }
                        return;
                    }
                    if let Err(e) = crate::print::print(hwnd, &name, &text, &font) {
                        dialogs::error(Some(hwnd), &e);
                    }
                }
            }
            id::EXIT => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            id::UNDO => {
                send(edit, WM_UNDO, 0, 0);
            }
            id::REDO => {
                send(edit, editor::EM_REDO, 0, 0);
            }
            id::LINE_NUMBERS => {
                with(|a| {
                    a.s.line_numbers = !a.s.line_numbers;
                    a.sync_menus();
                });
            }
            id::CUT => {
                send(edit, WM_CUT, 0, 0);
            }
            id::COPY => {
                send(edit, WM_COPY, 0, 0);
            }
            id::PASTE => {
                send(edit, WM_PASTE, 0, 0);
            }
            id::DELETE => {
                send(edit, WM_CLEAR, 0, 0);
            }
            id::SELECT_ALL => {
                send(edit, EM_SETSEL, 0, -1);
            }
            id::TIME_DATE => {
                with(|a| a.insert_time_date());
            }
            id::WRAP => {
                with(|a| a.set_wrap(!a.s.wrap));
            }
            id::FONT => {
                if let Some(spec) = with(|a| a.s.font.clone()) {
                    if let Some(f) = dialogs::choose_font(hwnd, &spec) {
                        let slow = with(|a| {
                            a.s.font = f;
                            a.apply_font();
                            a.s.profile.reads_config()
                        });
                        if slow == Some(true) {
                            save_config(hwnd);
                        }
                    }
                }
            }
            id::COLORS => crate::forms::colors(hwnd),
            id::FIND => crate::find::open(hwnd, false),
            id::REPLACE => {
                if !readonly() {
                    crate::find::open(hwnd, true);
                }
            }
            id::FIND_NEXT => crate::find::again(hwnd, true),
            id::FIND_PREV => crate::find::again(hwnd, false),
            id::GOTO if HEX_ON.get() => {
                let hx = h(HEX_WIN.get());
                let len = hexview::info(hx).map_or(0, |i| i.len);
                if let Some(off) = crate::forms::goto_offset(hwnd, len) {
                    hexview::goto(hx, off);
                }
                let _ = SetFocus(Some(hx));
            }
            id::GOTO => {
                let lines = send(edit, EM_GETLINECOUNT, 0, 0).max(1) as usize;
                let (_, end) = selection();
                let current = send(edit, EM_LINEFROMCHAR, end, 0) as usize + 1;
                if let Some(line) = crate::forms::goto(hwnd, current, lines) {
                    let at = send(edit, EM_LINEINDEX, line - 1, 0).max(0) as usize;
                    select(at, at);
                }
                let _ = SetFocus(Some(h(EDIT.get())));
            }
            id::HIGHLIGHT => {
                with(|a| {
                    a.s.highlight = !a.s.highlight;
                    a.sync_menus();
                    a.update_status();
                });
            }
            id::ZOOM_IN => zoom(10),
            id::ZOOM_OUT => zoom(-10),
            id::ZOOM_RESET => zoom(0),
            id::STATUS_BAR => {
                with(|a| a.set_status_visible(!a.s.status_bar));
            }
            id::TABS => {
                with(|a| a.set_tabs(!a.s.tabs));
            }
            id::MODE_TEXT => {
                if close_view(hwnd) {
                    with(|a| {
                        a.set_hex(false);
                        a.d.md_preview = false;
                        a.drop_pane();
                        a.sync_menus();
                    });
                }
            }
            id::MODE_MD => {
                if close_view(hwnd) {
                    with(|a| {
                        a.set_hex(false);
                        a.d.md_preview = !a.d.md_preview;
                        a.drop_pane();
                        a.sync_menus();
                    });
                }
            }
            id::TREE => {
                with(|a| {
                    a.s.tree = !a.s.tree;
                    a.sync_menus();
                });
            }
            id::OPEN_FOLDER => {
                if let Some(dir) = dialogs::pick_folder(hwnd) {
                    with(|a| {
                        a.s.pin = Some(dir.clone());
                        a.s.tree = true;
                        a.sync_menus();
                    });
                    tree::set_root(Some(dir));
                }
            }
            tree::CMD_OPEN => {
                if let Some(p) = tree::take_request() {
                    let same = with(|a| a.d.path.as_deref() == Some(p.as_path())) == Some(true);
                    if !same && (tabs_on() || confirm_discard(hwnd)) {
                        open_path(hwnd, &p);
                    }
                    let _ = SetFocus(Some(h(EDIT.get())));
                }
            }
            tree::CMD_NEW_WINDOW => {
                if let Some(p) = tree::take_request() {
                    spawn(Some(&p));
                }
            }
            tree::CMD_HISTORY => match ext::feature(Mode::TimeTravel) {
                Some(f) => {
                    if let Some(p) = tree::take_request() {
                        let same = with(|a| a.d.path.as_deref() == Some(p.as_path())) == Some(true);
                        if !same && confirm_discard(hwnd) {
                            open_path(hwnd, &p);
                        }
                    }
                    if with(|a| a.d.view.as_ref().map(|v| v.0)) != Some(Some(Mode::TimeTravel)) {
                        feature_open(hwnd, f, true);
                    }
                }
                None => dialogs::pro_gate(hwnd, Mode::TimeTravel.title()),
            },
            id::SPLIT => {
                with(|a| {
                    if !a.d.hex {
                        a.s.split = !a.s.split;
                        a.sync_menus();
                    }
                });
            }
            id::MODE_HEX => {
                if close_view(hwnd) {
                    with(|a| a.set_hex(!a.d.hex));
                }
            }
            c if cmd_mode(c).is_some() => {
                if let Some(m) = cmd_mode(c) {
                    feature_toggle(hwnd, m);
                }
            }
            id::THEME_SYSTEM | id::THEME_LIGHT | id::THEME_DARK => {
                with(|a| {
                    a.s.theme = match cmd {
                        id::THEME_LIGHT => Theme::Light,
                        id::THEME_DARK => Theme::Dark,
                        _ => Theme::System,
                    };
                    a.apply_theme();
                });
            }
            id::COMMAND_LINE => command_line(hwnd),
            id::LICENSE => {
                if let Some(l) = &ext::get().license {
                    (l.dialog)(hwnd);
                }
            }
            id::ABOUT => {
                if let Some(info) = with(|a| a.about_info()) {
                    if dialogs::about(hwnd, &info) {
                        command_line(hwnd);
                    }
                }
            }
            _ => {}
        }
    }
}

// ---------- window procedure ----------

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(r) = theme::menu_bar_message(hwnd, msg, wp, lp) {
        return r;
    }
    unsafe {
        match msg {
            WM_SIZE => {
                layout(hwnd);
                LRESULT(0)
            }
            WM_SETFOCUS => {
                let target = if SHOW_MAIN.get() {
                    EDIT.get()
                } else {
                    SECOND.get()
                };
                if target != 0 {
                    let _ = SetFocus(Some(h(target)));
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                // Only the splitter gap shows through.
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let b = CreateSolidBrush(COLORREF(GAP_COLOR.get()));
                FillRect(HDC(wp.0 as _), &rc, b);
                let _ = DeleteObject(b.into());
                LRESULT(1)
            }
            WM_LBUTTONDOWN if SPLIT_X.get() >= 0 || TREE_SPLIT_X.get() >= 0 => {
                // Only the gaps between panes belong to the main window.
                let x = (lp.0 & 0xffff) as i16 as i32;
                let ts = TREE_SPLIT_X.get();
                DRAG_TREE.set(ts >= 0 && x >= ts && x <= ts + (8 * dpi(hwnd) as i32 / 96));
                SetCapture(hwnd);
                DRAGGING.set(true);
                LRESULT(0)
            }
            WM_MOUSEMOVE if DRAGGING.get() => {
                let x = (lp.0 & 0xffff) as i16 as f32;
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if DRAG_TREE.get() {
                    TREE_W.set((x * 96.0 / dpi(hwnd) as f32).clamp(120.0, 700.0));
                } else {
                    let x0 = X0.get() as f32;
                    RATIO.set(((x - x0) / (rc.right as f32 - x0).max(1.0)).clamp(0.15, 0.85));
                }
                layout(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP if DRAGGING.get() => {
                DRAGGING.set(false);
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            WM_SETCURSOR
                if wp.0 == hwnd.0 as usize
                    && (SPLIT_X.get() >= 0 || TREE_SPLIT_X.get() >= 0)
                    && (lp.0 & 0xffff) as u32 == HTCLIENT =>
            {
                SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                LRESULT(1)
            }
            WM_COMMAND => {
                // A view got the focus (EN_SETFOCUS): it is the active one now.
                if lp.0 != 0 {
                    match (wp.0 >> 16) & 0xffff {
                        // EN_CHANGE from a feature's view: the title shows it.
                        c if c == ext::EN_CHANGE as usize => {
                            with(|a| a.update_status());
                        }
                        c if c == ext::REQUEST as usize => view_request(hwnd, h(lp.0 as usize)),
                        // EN_SETFOCUS
                        0x100 => EDIT.set(lp.0 as usize),
                        // EN_VSCROLL: a pane follows the editor's lines.
                        0x602 => {
                            with(|a| a.sync_pane(true));
                        }
                        _ => {}
                    }
                    return LRESULT(0);
                }
                on_command(hwnd, (wp.0 & 0xffff) as u16);
                LRESULT(0)
            }
            m if m != 0 && m == crate::find::message_id() => {
                crate::find::on_message(hwnd, lp);
                LRESULT(0)
            }
            WM_TIMER if wp.0 == TIMER_STATUS => {
                with(|a| a.update_status());
                LRESULT(0)
            }
            WM_SYSCOMMAND => {
                // Alt alone sends SC_KEYMENU with lParam 0.
                if (wp.0 & 0xfff0) as u32 == SC_KEYMENU && lp.0 == 0 && !MENU_ON_ALT.get() {
                    return LRESULT(0);
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_SETTINGCHANGE => {
                if lp.0 != 0
                    && PCWSTR(lp.0 as *const u16)
                        .to_string()
                        .is_ok_and(|s| s == "ImmersiveColorSet")
                {
                    with(|a| {
                        if a.s.theme == Theme::System {
                            a.apply_theme();
                        }
                    });
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                with(|a| a.apply_font());
                LRESULT(0)
            }
            WM_DROPFILES => {
                use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
                let drop = HDROP(wp.0 as _);
                // Every file, each in its tab (one file without tabs).
                let count = DragQueryFileW(drop, u32::MAX, None) as usize;
                let mut paths = Vec::new();
                for i in 0..count {
                    let mut buf = vec![0u16; 32768];
                    let n = DragQueryFileW(drop, i as u32, Some(&mut buf)) as usize;
                    if n > 0 {
                        paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
                    }
                }
                DragFinish(drop);
                if tabs_on() {
                    for p in paths {
                        open_path(hwnd, &p);
                    }
                } else if let Some(p) = paths.first() {
                    if confirm_discard(hwnd) {
                        open_path(hwnd, p);
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                if confirm_all(hwnd) {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            crate::tabbar::MSG => {
                let i = lp.0 as usize;
                match wp.0 {
                    crate::tabbar::SELECT => {
                        with(|a| a.switch_to(i));
                    }
                    crate::tabbar::CLOSE => {
                        with(|a| a.switch_to(i));
                        close_tab(hwnd);
                    }
                    _ => {
                        with(|a| a.new_tab());
                    }
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ---------- start ----------

pub fn run(mut s: Settings, default_config: Option<PathBuf>) -> i32 {
    crate::gpu::set(s.gpu);
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // COM for the folder picker and shell icons.
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
        );
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_TREEVIEW_CLASSES | ICC_DATE_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = w!("fast.main");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            dialogs::error(None, "Cannot register the window class.");
            return 1;
        }

        // Modes that are not built yet fall back to text. An explicit request
        // for a Pro mode in fast Community shows why.
        let explicit = s.mode != Settings::for_profile(s.profile).mode;
        let mut gate = None;
        let mut note = String::new();
        ext::set_disabled(s.disabled.clone());
        let start_hex = s.mode == Mode::Hex && s.enabled("hex");
        // fnote without the notes formats (Community, or not built yet): Markdown with preview.
        // fnote: Markdown notes with preview; KeePass and CherryTree files open
        // in the notes feature by themselves where there is one.
        let notes_as_md = s.mode == Mode::Notes && !explicit && s.enabled("markdown");
        if notes_as_md {
            s.split = true;
        }
        let start_md = (s.mode == Mode::Markdown && s.enabled("markdown")) || notes_as_md;
        // A feature opens at start when asked for, or always for a pane.
        let start_feature = ext::feature(s.mode).filter(|f| explicit || f.mode == Mode::Calc);
        match s.mode {
            Mode::Text | Mode::Hex => {}
            Mode::Markdown => {}
            Mode::Notes if notes_as_md => {}
            m if ext::feature(m).is_some() => {}
            // fcalc in fast Community says why, like an explicit --calc.
            m if m.is_pro() && (explicit || s.profile == fast_core::Profile::Calc) => {
                gate = Some(m)
            }
            m => note = format!("{} is not built yet", m.title()),
        }
        s.mode = Mode::Text;
        MENU_ON_ALT.set(s.menubar_on_alt);
        crate::find::register();

        let (menu, view_menu, theme_menu) = build_menu();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_ACCEPTFILES,
            class,
            w!("fast"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            Some(menu),
            Some(hinst),
            None,
        ) else {
            dialogs::error(None, "Cannot create the window.");
            return 1;
        };

        let edit = create_edit(hwnd);
        let status = crate::status::create(hwnd);
        INFO.set(crate::infobar::create(hwnd).0 as usize);
        if s.tabs {
            TABS.set(crate::tabbar::create(hwnd).0 as usize);
        }
        TABS_ON.set(s.tabs);
        if s.status_bar {
            let _ = ShowWindow(status, SW_SHOW);
        }
        EDIT.set(edit.0 as usize);
        MAIN_EDIT.set(edit.0 as usize);
        STATUS.set(status.0 as usize);

        let config_note = match (&s.config, s.profile.reads_config()) {
            (Some(p), _) => format!("{} (read)", p.display()),
            (None, true) => match &default_config {
                Some(p) => format!("{} (not found)", p.display()),
                None => "none".into(),
            },
            (None, false) => format!("none: the {} profile reads no config", s.profile.name()),
        };
        if note.is_empty() && !s.warnings.is_empty() {
            note = format!("{} settings ignored: see Help → About", s.warnings.len());
        }
        let files = std::mem::take(&mut s.files);
        let restore = s.restore.take();
        let readonly = s.readonly;

        APP.with(|a| {
            let mut d = Doc::new(edit);
            d.note = note;
            *a.borrow_mut() = Some(App {
                hwnd,
                d,
                docs: vec![None],
                active: 0,
                status,
                view_menu,
                theme_menu,
                menu,
                s,
                config_note,
                dark: false,
                flash: String::new(),
                flash_until: None,
                default_config,
                shown_status: Default::default(),
                shown_title: String::new(),
                edit2: HWND::default(),
                preview: HWND::default(),
                tree: HWND::default(),
                last_version: -1,
                last_line: -1,
            })
        });
        with(|a| {
            a.apply_font();
            a.apply_theme();
            a.set_ro(readonly);
        });
        layout(hwnd);

        if let Some(first) = files.first() {
            if fast_archive::exists(first) {
                open_path(hwnd, first);
            } else {
                // A new file, as Notepad does: it is created on the first save.
                with(|a| {
                    a.d.path = Some(first.clone());
                    a.d.language = Language::from_path(first);
                    a.sync_menus();
                });
            }
        }
        for more in files.iter().skip(1) {
            if tabs_on() {
                open_path(hwnd, more);
            } else {
                spawn(Some(more));
            }
        }
        if let Some(file) = restore {
            restore_session(hwnd, &file);
        }
        if start_hex {
            with(|a| a.set_hex(true));
        } else if start_md {
            with(|a| a.d.md_preview = true);
        }
        if let Some(f) = start_feature {
            if with(|a| a.d.view.is_none()) == Some(true) {
                feature_open(hwnd, f, true);
            }
        }
        with(|a| {
            a.sync_menus();
            a.update_status();
        });

        theme::set_window_icon(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
        let _ = SetFocus(Some(edit));
        SetTimer(Some(hwnd), TIMER_STATUS, 150, None);
        if let Some(m) = gate {
            dialogs::pro_gate(hwnd, m.title());
        }

        let accel = accelerators();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let fd = crate::find::dialog();
            if !fd.is_invalid() && IsDialogMessageW(fd, &msg).as_bool() {
                continue;
            }
            let ours = GetAncestor(msg.hwnd, GA_ROOT) == hwnd;
            if ours && TranslateAcceleratorW(hwnd, accel, &msg) != 0 {
                continue;
            }
            // Tab between the controls of a feature's view.
            let nw = h(VIEW_WIN.get());
            if VIEW_DIALOG.get()
                && !nw.is_invalid()
                && IsChild(nw, msg.hwnd).as_bool()
                && IsDialogMessageW(nw, &msg).as_bool()
            {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        msg.wParam.0 as i32
    }
}

// ---------- features of extensions (ext) ----------

impl App {
    fn look(&self) -> ext::Look {
        let l = look_of(&self.s, self.dark);
        ext::Look {
            fg: l.fg,
            bg: l.bg,
            dark: l.dark,
            font_family: self.s.font.family.clone(),
            font_px: self.s.font.size_pt * 96.0 / 72.0 * self.s.zoom as f32 / 100.0,
        }
    }

    fn doc(&self, explicit: bool) -> ext::Doc {
        ext::Doc {
            owner: self.hwnd,
            path: self.d.path.clone(),
            binary: self.d.binary,
            bytes: if self.d.hex && self.d.binary.is_some() {
                hexview::bytes(self.d.hexview)
            } else {
                self.d.bytes.clone()
            },
            edit: self.d.edit,
            profile: self.s.profile,
            look: self.look(),
            explicit,
        }
    }

    fn apply_ext_look(&mut self) {
        let look = self.look();
        if let Some((_, v)) = &mut self.d.view {
            v.set_look(&look);
        }
        if let Some((_, p)) = &mut self.d.pane {
            p.set_look(&look);
        }
    }

    fn show_view(&mut self, mode: Mode, mut v: Box<dyn ext::View>, update: Option<ext::DocUpdate>) {
        if let Some(u) = update {
            if u.path.is_some() {
                self.d.path = u.path;
            }
            self.d.binary = Some(u.binary);
            self.d.bytes = u.bytes;
            self.d.bin_dirty |= u.modified;
            if self.d.hex {
                hexview::set_bytes(self.d.hexview, self.d.bytes.clone(), self.s.readonly);
            }
        }
        v.set_look(&self.look());
        let hw = v.hwnd();
        VIEW_WIN.set(hw.0 as usize);
        VIEW_DIALOG.set(v.dialog_keys());
        self.d.view = Some((mode, v));
        EDIT.set(hw.0 as usize);
        self.d.note.clear();
        self.set_offer(None, "");
        self.sync_menus();
        layout(self.hwnd);
        self.update_status();
        unsafe {
            let _ = SetFocus(Some(hw));
        }
    }

    /// Leave the view, if it agrees. A binary document goes back to hex.
    fn close_view(&mut self) -> Result<(), String> {
        let Some((mode, mut v)) = self.d.view.take() else {
            return Ok(());
        };
        match v.close() {
            Err(e) => {
                self.d.view = Some((mode, v));
                return Err(e);
            }
            Ok(Some(bytes)) => {
                self.d.bytes = bytes;
                self.d.bin_dirty = true;
                if self.d.hex {
                    hexview::set_bytes(self.d.hexview, self.d.bytes.clone(), self.s.readonly);
                }
            }
            Ok(None) => {}
        }
        let _ = unsafe { DestroyWindow(v.hwnd()) };
        VIEW_WIN.set(0);
        VIEW_DIALOG.set(false);
        EDIT.set(if self.d.hex {
            self.d.hexview.0
        } else {
            self.d.edit.0
        } as usize);
        if self.d.binary.is_some() && !self.d.hex {
            self.set_hex(true);
        } else {
            self.sync_menus();
            layout(self.hwnd);
            self.update_status();
            unsafe {
                let _ = SetFocus(Some(h(EDIT.get())));
            }
        }
        Ok(())
    }

    /// New document: the view goes without asking (the document was
    /// saved or discarded already).
    fn drop_view(&mut self) {
        if let Some((_, v)) = self.d.view.take() {
            let _ = unsafe { DestroyWindow(v.hwnd()) };
        }
        VIEW_WIN.set(0);
        VIEW_DIALOG.set(false);
    }

    fn set_pane(&mut self, mode: Mode, mut p: Box<dyn ext::Pane>) {
        self.drop_pane();
        if self.d.hex {
            self.set_hex(false);
        }
        self.d.md_preview = false;
        p.set_look(&self.look());
        self.d.pane = Some((mode, p));
        self.d.pane_version = -1;
        self.sync_menus();
    }

    fn drop_pane(&mut self) {
        if let Some((_, p)) = self.d.pane.take() {
            let _ = unsafe { DestroyWindow(p.hwnd()) };
        }
    }

    /// The pane follows the editor: new text, or `scrolled`.
    fn sync_pane(&mut self, scrolled: bool) {
        if self.d.pane.is_none() || self.d.hex || self.d.view.is_some() {
            return;
        }
        let v = unsafe { send(self.d.edit, editor::EM_GETVERSION, 0, 0) };
        let changed = v != self.d.pane_version;
        if !changed && !scrolled {
            return;
        }
        self.d.pane_version = v;
        let text = changed.then(|| get_text(self.d.edit));
        let rows = editor::visible_lines(self.d.edit);
        if let Some((_, p)) = &mut self.d.pane {
            p.sync(text.as_deref(), rows);
        }
    }

    /// Markdown for File → Export, its title and the folder for images.
    fn export_source(&self) -> (String, String, PathBuf) {
        let title = self
            .d
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        let dir = self
            .d
            .path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let md = self
            .d
            .view
            .as_ref()
            .and_then(|(_, v)| v.markdown(&title))
            .unwrap_or_else(|| get_text(self.d.edit));
        (md, title, dir)
    }
}

/// Leave the current view. `false`: it stays (the user was told why).
fn close_view(hwnd: HWND) -> bool {
    match with(|a| a.close_view()) {
        Some(Ok(())) => true,
        Some(Err(e)) => {
            dialogs::message(Some(hwnd), "fast", &e);
            false
        }
        None => false,
    }
}

/// Open a feature for the current document. The feature may show dialogs
/// (a password), so the app is not borrowed while it runs.
fn feature_open(hwnd: HWND, f: &Feature, explicit: bool) -> bool {
    if with(|a| a.d.view.is_some()) == Some(true) && !close_view(hwnd) {
        return false;
    }
    let Some(doc) = with(|a| a.doc(explicit)) else {
        return false;
    };
    match (f.open)(&doc) {
        Ok(Some(Opened::View(v, update))) => {
            with(|a| a.show_view(f.mode, v, update));
            true
        }
        Ok(Some(Opened::Pane(p))) => {
            with(|a| a.set_pane(f.mode, p));
            true
        }
        Ok(None) => false,
        Err(e) => {
            dialogs::error(Some(hwnd), &e);
            false
        }
    }
}

/// View menu: a feature's mode on or off; the Pro dialog without it.
fn feature_toggle(hwnd: HWND, mode: Mode) {
    if !ext::enabled(ext::mode_name(mode)) {
        return;
    }
    let Some(f) = ext::feature(mode) else {
        dialogs::pro_gate(hwnd, mode.title());
        return;
    };
    let Some((view, pane)) = with(|a| {
        (
            a.d.view.as_ref().map(|v| v.0),
            a.d.pane.as_ref().map(|p| p.0),
        )
    }) else {
        return;
    };
    if view == Some(mode) {
        close_view(hwnd);
    } else if pane == Some(mode) {
        with(|a| {
            a.drop_pane();
            a.sync_menus();
        });
    } else {
        feature_open(hwnd, f, true);
    }
}

/// After opening a file: the first feature that wants it opens it.
fn auto_open(hwnd: HWND) {
    let Some(doc) = with(|a| a.doc(false)) else {
        return;
    };
    if let Some(f) = ext::features().find(|f| (f.auto)(&doc)) {
        feature_open(hwnd, f, false);
    }
}

/// A view asked for something (ext::REQUEST).
fn view_request(_hwnd: HWND, view: HWND) {
    let req = with(|a| match &mut a.d.view {
        Some((_, v)) if v.hwnd() == view => v.take_request(),
        _ => None,
    })
    .flatten();
    match req {
        Some(Request::ReplaceText { text, message }) => {
            with(|a| {
                let _ = a.close_view();
                // As one undoable edit: select all, replace.
                let w = crate::wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
                unsafe {
                    send(a.d.edit, EM_SETSEL, 0, -1);
                    send(a.d.edit, EM_REPLACESEL, 1, w.as_ptr() as isize);
                    send(a.d.edit, EM_SETSEL, 0, 0);
                    send(a.d.edit, EM_SCROLLCARET, 0, 0);
                }
                a.update_status();
            });
            flash(&message);
        }
        None => {}
    }
}

/// File → Export with the edition's exporter.
fn export(hwnd: HWND, f: ext::Export, html: bool) {
    let Some((md, title, dir)) = with(|a| a.export_source()) else {
        return;
    };
    match f(hwnd, &md, &title, &dir, html) {
        Ok(Some(m)) => flash(&m),
        Ok(None) => {}
        Err(e) => dialogs::error(Some(hwnd), &e),
    }
}

impl App {
    /// Show or hide the offer bar.
    fn set_offer(&mut self, mode: Option<Mode>, text: &str) {
        self.d.offer = mode;
        self.d.offer_text = text.to_string();
        let on = mode.is_some();
        if on {
            let button = match mode.and_then(ext::feature) {
                Some(_) => "Open",
                None => "About fast Pro",
            };
            crate::infobar::set(text, button);
        }
        if INFO_ON.get() != on {
            INFO_ON.set(on);
            layout(self.hwnd);
        }
    }
}

// ---------- tabs ----------

fn tabs_on() -> bool {
    TABS_ON.get()
}

/// Close the active tab, asking to save it first. The last tab closes
/// the window, as in Notepad.
fn close_tab(hwnd: HWND) {
    if !tabs_on() {
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        return;
    }
    if confirm_discard(hwnd) && with(|a| a.close_active()) == Some(true) {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

/// Before the window closes: every unsaved tab, one by one.
fn confirm_all(hwnd: HWND) -> bool {
    if !tabs_on() {
        return confirm_discard(hwnd);
    }
    let n = with(|a| a.docs.len()).unwrap_or(0);
    for i in 0..n {
        if with(|a| a.tab_dirty(i)) == Some(true) {
            with(|a| a.switch_to(i));
            if !confirm_discard(hwnd) {
                return false;
            }
        }
    }
    true
}

impl App {
    /// An editor for a new tab, looking like the others.
    fn new_editor(&self) -> HWND {
        let e = create_edit(self.hwnd);
        editor::set_font(e, &self.s.font, self.s.zoom);
        editor::set_look(e, look_of(&self.s, self.dark));
        theme::apply_control(e, self.dark);
        set_readonly(e, self.s.readonly);
        e
    }

    fn tab_dirty(&self, i: usize) -> bool {
        match self.docs.get(i) {
            Some(Some(d)) => d.is_dirty(),
            Some(None) => self.d.is_dirty(),
            None => false,
        }
    }

    fn refresh_tabs(&self) {
        if TABS.get() == 0 {
            return;
        }
        let items = self
            .docs
            .iter()
            .map(|slot| {
                let d = slot.as_ref().unwrap_or(&self.d);
                (d.name(), d.is_dirty())
            })
            .collect();
        crate::tabbar::set(items, self.active);
    }

    /// Windows derived from the active document (split view, preview):
    /// they are made again for the next one.
    fn drop_derived(&mut self) {
        if !self.edit2.is_invalid() {
            let _ = unsafe { DestroyWindow(self.edit2) };
            self.edit2 = HWND::default();
        }
        if !self.preview.is_invalid() {
            let _ = unsafe { DestroyWindow(self.preview) };
            self.preview = HWND::default();
        }
        SECOND.set(0);
        self.last_version = -1;
        self.last_line = -1;
    }

    /// After the active document changed: the cells layout() reads, the
    /// offer bar, menus, panes and the title follow it.
    fn after_switch(&mut self) {
        let d = &self.d;
        MAIN_EDIT.set(d.edit.0 as usize);
        HEX_WIN.set(d.hexview.0 as usize);
        HEX_ON.set(d.hex);
        let view = d.view.as_ref().map(|(_, v)| (v.hwnd(), v.dialog_keys()));
        VIEW_WIN.set(view.map_or(0, |(h, _)| h.0 as usize));
        VIEW_DIALOG.set(view.is_some_and(|(_, k)| k));
        EDIT.set(match view {
            Some((h, _)) => h.0 as usize,
            None if d.hex => d.hexview.0 as usize,
            None => d.edit.0 as usize,
        });
        let (offer, text) = (d.offer, d.offer_text.clone());
        self.set_offer(offer, &text);
        self.sync_menus();
        layout(self.hwnd);
        if !self.tree.is_invalid() {
            if let Some(p) = &self.d.path {
                tree::reveal(p);
            }
        }
        self.shown_title.clear();
        self.update_status();
        unsafe {
            let _ = SetFocus(Some(h(EDIT.get())));
        }
    }

    fn switch_to(&mut self, i: usize) {
        if i == self.active || i >= self.docs.len() {
            return;
        }
        for w in self.d.windows() {
            let _ = unsafe { ShowWindow(w, SW_HIDE) };
        }
        self.drop_derived();
        let Some(next) = self.docs[i].take() else {
            return;
        };
        let cur = std::mem::replace(&mut self.d, next);
        self.docs[self.active] = Some(cur);
        self.active = i;
        self.after_switch();
    }

    /// View → Tabs. Off only with one document open: the others have no
    /// window to go to.
    fn set_tabs(&mut self, on: bool) {
        if on == self.s.tabs {
            return;
        }
        if !on && self.docs.len() > 1 {
            self.flash = "Close the other tabs to turn tabs off".into();
            self.flash_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(4));
            self.update_status();
            return;
        }
        self.s.tabs = on;
        TABS_ON.set(on);
        if on {
            TABS.set(crate::tabbar::create(self.hwnd).0 as usize);
            let tl = look_of(&self.s, self.dark);
            crate::tabbar::set_colors(tl.fg, tl.bg, tl.dark);
            self.refresh_tabs();
        } else {
            let strip = h(TABS.replace(0));
            if !strip.is_invalid() {
                let _ = unsafe { DestroyWindow(strip) };
            }
        }
        self.sync_menus();
        layout(self.hwnd);
    }

    /// A new empty tab after the active one.
    fn new_tab(&mut self) {
        let e = self.new_editor();
        let _ = unsafe { ShowWindow(e, SW_HIDE) };
        self.docs.insert(self.active + 1, Some(Doc::new(e)));
        self.switch_to(self.active + 1);
    }

    /// Close the active tab (already saved or discarded). `true`: it was
    /// the last one.
    fn close_active(&mut self) -> bool {
        self.drop_derived();
        self.drop_view();
        for w in self.d.windows() {
            let _ = unsafe { DestroyWindow(w) };
        }
        self.d.pane = None;
        self.docs.remove(self.active);
        if self.docs.is_empty() {
            return true;
        }
        let i = self.active.min(self.docs.len() - 1);
        self.active = i;
        if let Some(next) = self.docs[i].take() {
            self.d = next;
        }
        self.after_switch();
        false
    }

    /// Bring the tab with this file to the front.
    fn select_path(&mut self, path: &Path) -> bool {
        let same = |d: &Doc| d.path.as_deref() == Some(path);
        if same(&self.d) {
            return true;
        }
        let found = self
            .docs
            .iter()
            .position(|slot| slot.as_ref().is_some_and(same));
        match found {
            Some(i) => {
                self.switch_to(i);
                true
            }
            None => false,
        }
    }
}

// ---------- restart as administrator ----------

/// The process runs elevated (UAC "Run as administrator").
fn elevated() -> bool {
    static ADMIN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ADMIN.get_or_init(|| unsafe { windows::Win32::UI::Shell::IsUserAnAdmin() }.as_bool())
}

fn encoding_name(e: Encoding) -> &'static str {
    match e {
        Encoding::Utf8 => "utf-8",
        Encoding::Utf8Bom => "utf-8-bom",
        Encoding::Utf16Le => "utf-16le",
        Encoding::Windows1251 => "cp1251",
        Encoding::Windows1252 => "cp1252",
    }
}

fn encoding_of(n: &str) -> Encoding {
    [
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Windows1251,
        Encoding::Windows1252,
    ]
    .into_iter()
    .find(|e| encoding_name(*e) == n)
    .unwrap_or(Encoding::Utf8)
}

impl App {
    /// Every tab, unsaved text included. `Err`: tabs whose changes cannot
    /// move to another process (hex edits, a feature's own document).
    fn session(&self) -> Result<fast_core::session::Session, Vec<String>> {
        use fast_core::session::{Doc as SDoc, Session};
        let mut out = Session::default();
        let mut stuck = Vec::new();
        for (i, slot) in self.docs.iter().enumerate() {
            let d = slot.as_ref().unwrap_or(&self.d);
            if i == self.active {
                out.active = out.docs.len();
            }
            if d.is_pristine() {
                continue;
            }
            let view_dirty = d.view.as_ref().is_some_and(|(_, v)| v.modified());
            let bytes_dirty = if d.hex {
                hexview::modified(d.hexview) || d.dirty_before_hex || d.bin_dirty
            } else {
                d.binary.is_some() && d.bin_dirty
            };
            if view_dirty || bytes_dirty {
                stuck.push(d.name());
                continue;
            }
            let plain = d.binary.is_none() && d.view.is_none() && !d.hex;
            let dirty = plain && modified(d.edit);
            let missing = d.path.as_ref().is_none_or(|p| !fast_archive::exists(p));
            out.docs.push(SDoc {
                path: d.path.clone(),
                text: (plain && (dirty || missing)).then(|| get_text(d.edit)),
                dirty,
                encoding: encoding_name(d.encoding).into(),
                eol: match d.line_ending {
                    LineEnding::CrLf => "crlf",
                    LineEnding::Lf => "lf",
                }
                .into(),
                hex: d.hex,
                md: d.md_preview,
            });
        }
        out.active = out.active.min(out.docs.len().saturating_sub(1));
        if stuck.is_empty() {
            Ok(out)
        } else {
            Err(stuck)
        }
    }

    /// A document of a session, in the active tab.
    fn restore_doc(&mut self, doc: &fast_core::session::Doc) {
        self.new_doc();
        self.d.path = doc.path.clone();
        self.d.language = doc
            .path
            .as_deref()
            .map_or(Language::Plain, Language::from_path);
        self.d.encoding = encoding_of(&doc.encoding);
        self.d.line_ending = if doc.eol == "lf" {
            LineEnding::Lf
        } else {
            LineEnding::CrLf
        };
        set_text(self.d.edit, doc.text.as_deref().unwrap_or(""));
        set_modified(self.d.edit, doc.dirty);
        self.sync_menus();
        self.update_status();
    }
}

/// File → Restart as Administrator: the same window, elevated, with every
/// tab and its unsaved text. This one closes once the new one is started.
fn restart_as_admin(hwnd: HWND) {
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    let session = match with(|a| a.session()) {
        Some(Ok(s)) => s,
        Some(Err(names)) => {
            dialogs::error(
                Some(hwnd),
                &format!(
                    "Save or undo the changes in these first; they cannot move to a new window:\n\n{}",
                    names.join("\n")
                ),
            );
            return;
        }
        None => return,
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file =
        std::env::temp_dir().join(format!("fast-session-{}-{stamp}.txt", std::process::id()));
    if let Err(e) = std::fs::write(&file, session.encode()) {
        dialogs::error(
            Some(hwnd),
            &format!("Cannot write {}:\n{e}", file.display()),
        );
        return;
    }
    let Some(params) = with(|a| fast_core::session::restart_parameters(&a.s, &file)) else {
        return;
    };
    let exe = match std::env::current_exe() {
        Ok(p) => HSTRING::from(p.as_os_str()),
        Err(_) => return,
    };
    let params = HSTRING::from(params);
    let dir = std::env::current_dir()
        .map(|d| HSTRING::from(d.as_os_str()))
        .unwrap_or_default();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        // Everything went with the session: close without asking.
        Ok(()) => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        Err(e) => {
            let _ = std::fs::remove_file(&file);
            // "No" in the UAC prompt: stay as we are.
            if e.code() != ERROR_CANCELLED.to_hresult() {
                dialogs::error(
                    Some(hwnd),
                    &format!("Cannot restart as administrator:\n{}", e.message()),
                );
            }
        }
    }
}

/// `--restore-session FILE`: the tabs a restarting window left. The file
/// is deleted once read.
fn restore_session(hwnd: HWND, file: &Path) {
    let bytes = std::fs::read(file);
    let _ = std::fs::remove_file(file);
    let session = match bytes
        .map_err(|e| e.to_string())
        .and_then(|b| fast_core::session::Session::decode(&b))
    {
        Ok(s) => s,
        Err(e) => {
            dialogs::error(
                Some(hwnd),
                &format!("Cannot open the documents of {}:\n{e}", file.display()),
            );
            return;
        }
    };
    // Several documents need tabs, whatever the profile says.
    if session.docs.len() > 1 && !tabs_on() {
        with(|a| a.set_tabs(true));
    }
    let mut first = true;
    for doc in &session.docs {
        let on_disk =
            doc.text.is_none() && doc.path.as_ref().is_some_and(|p| fast_archive::exists(p));
        if on_disk {
            if let Some(p) = &doc.path {
                open_path(hwnd, p);
            }
        } else {
            with(|a| {
                if !first && !a.d.is_pristine() {
                    a.new_tab();
                }
                a.restore_doc(doc);
            });
        }
        first = false;
        with(|a| {
            if doc.hex && !a.d.hex {
                a.set_hex(true);
            }
            a.d.md_preview = doc.md;
        });
    }
    with(|a| {
        a.switch_to(session.active);
        a.refresh_tabs();
    });
}
