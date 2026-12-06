// SPDX-License-Identifier: AGPL-3.0-or-later
//! Extension points: features another crate adds to fast.
//!
//! An edition is a binary that calls [`crate::main`] with its
//! [`Extensions`]. A feature is one of the [`Mode`]s on the View menu and
//! opens either a window over the editor ([`View`]) or a pane next to it
//! ([`Pane`]). Everything here is called on user actions (menu commands,
//! opening and saving files), never while typing or drawing.
//!
//! Windows of a view talk back to the main window with WM_COMMAND whose
//! lParam is the view's window: [`EN_CHANGE`] (something changed: update
//! the title and status bar) and [`REQUEST`] (call [`View::take_request`]).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub use fast_core::{Mode, Profile};
pub use fast_hex::Kind;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW};

/// Notification code: the view changed something.
pub const EN_CHANGE: u16 = 0x0300;
/// Notification code: the view has a [`Request`].
pub const REQUEST: u16 = 0x7F00;

/// Colors (0xRRGGBB) and the editor's font, for a feature's windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub fg: u32,
    pub bg: u32,
    pub dark: bool,
    pub font_family: String,
    /// Font size in pixels at 96 DPI, zoom included.
    pub font_px: f32,
}

/// The document as the app holds it when a feature opens.
#[derive(Clone, Debug)]
pub struct Doc {
    /// The main window: parent for the feature's windows and dialogs.
    pub owner: HWND,
    pub path: Option<PathBuf>,
    /// The detected format of a binary file.
    pub binary: Option<Kind>,
    /// A binary file's bytes, with unsaved hex edits.
    pub bytes: Vec<u8>,
    /// The editor that holds a text document; read it with [`Doc::text`].
    pub edit: HWND,
    pub profile: Profile,
    pub look: Look,
    /// Chosen by the user (menu, option), not opened along with a file.
    pub explicit: bool,
}

impl Doc {
    /// A text document's text (CRLF line breaks), empty for a binary file.
    /// It copies the whole text: call it only when the feature needs it.
    pub fn text(&self) -> String {
        if self.binary.is_some() {
            return String::new();
        }
        unsafe {
            let len = GetWindowTextLengthW(self.edit).max(0) as usize;
            let mut buf = vec![0u16; len + 1];
            let n = GetWindowTextW(self.edit, &mut buf).max(0) as usize;
            String::from_utf16_lossy(&buf[..n])
        }
    }

    pub fn is_empty(&self) -> bool {
        self.path.is_none()
            && self.binary.is_none()
            && unsafe { GetWindowTextLengthW(self.edit) } <= 0
    }
}

/// What a view changes in the document when it opens, for example an
/// image converted to PNG.
#[derive(Clone, Debug)]
pub struct DocUpdate {
    /// A new file name, or keep the current one.
    pub path: Option<PathBuf>,
    pub binary: Kind,
    pub bytes: Vec<u8>,
    /// The document now differs from the file.
    pub modified: bool,
}

pub enum Opened {
    View(Box<dyn View>, Option<DocUpdate>),
    Pane(Box<dyn Pane>),
}

/// What a view asks of the app.
pub enum Request {
    /// Leave the view and put this text into the editor as one undoable,
    /// unsaved change; show the message in the status bar.
    ReplaceText { text: String, message: String },
}

/// A window over the editor. The app destroys it when the view closes.
pub trait View {
    fn hwnd(&self) -> HWND;
    fn set_look(&mut self, look: &Look);
    /// Status bar text: the first part and the second.
    fn status(&self) -> Option<(String, String)> {
        None
    }
    fn modified(&self) -> bool {
        false
    }
    /// File → Save: the bytes to write to `path`. `None`: the view saves
    /// nothing, the document is saved as usual.
    fn save(&mut self, _path: &Path) -> Option<Result<Vec<u8>, String>> {
        None
    }
    /// Formats for Save As: (name, extension), the current one first.
    /// Empty: the usual text Save As.
    fn file_types(&self) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }
    /// The bytes from [`View::save`] are on disk.
    fn saved(&mut self) {}
    /// The view is leaving. `Err`: it stays, the text says why.
    /// `Ok(Some(bytes))`: the document's new bytes.
    fn close(&mut self) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
    fn take_request(&mut self) -> Option<Request> {
        None
    }
    /// File → Export: the view's content as Markdown.
    fn markdown(&self, _title: &str) -> Option<String> {
        None
    }
    /// Tab and Shift+Tab move between the view's controls.
    fn dialog_keys(&self) -> bool {
        false
    }
}

/// A pane next to the editor, following its text and scrolling.
pub trait Pane {
    fn hwnd(&self) -> HWND;
    fn set_look(&mut self, look: &Look);
    /// The editor changed (`text`: the new text, `None` if only scrolled)
    /// and its visible lines: (line, top in DIPs).
    fn sync(&mut self, text: Option<&str>, rows: Vec<(usize, f32)>);
}

pub struct Feature {
    pub mode: Mode,
    /// Open for this document. `Ok(None)`: nothing to do (the feature
    /// told the user why, or the user cancelled).
    pub open: fn(&Doc) -> Result<Option<Opened>, String>,
    /// Open by itself after this file is opened (KeePass in notes).
    pub auto: fn(&Doc) -> bool,
    /// Can open this document: the view stays when the next file opened
    /// suits it (one image after another).
    pub accepts: fn(&Doc) -> bool,
    /// The offer bar's text for a file the feature could open.
    pub hint: fn(&Doc) -> Option<String>,
}

/// File → Export: (owner, Markdown, title, folder for relative images,
/// HTML instead of Markdown) → a status bar message, `Ok(None)` if cancelled.
pub type Export = fn(HWND, &str, &str, &Path, bool) -> Result<Option<String>, String>;

/// An image file's bytes and the target format (`png`, `ico`, `bmp`) → the
/// converted file. Runs without a window.
pub type ConvertImage = fn(&[u8], &str) -> Result<Vec<u8>, String>;

/// The edition's license: Help → License… and a line in Help → About.
pub struct License {
    /// Help → License…: show the license and let the user enter a key.
    pub dialog: fn(HWND),
    /// One line for Help → About, for example who the copy is licensed to.
    pub status: fn() -> String,
}

pub struct Extensions {
    /// "Community", "Pro".
    pub edition: &'static str,
    pub features: &'static [Feature],
    pub export: Option<Export>,
    /// `fast convert IMAGE --to png|ico|bmp`.
    pub convert_image: Option<ConvertImage>,
    /// More archive kinds in the file tree and Save As (7z, RAR).
    pub archives: Option<&'static dyn fast_archive::Provider>,
    pub license: Option<License>,
    /// KeePass databases in notes ([`NOTES`] opens CherryTree by itself).
    pub vault: Option<&'static fast_notes::vault::Provider>,
    /// Help → About: the license text and the components.
    pub about: &'static str,
    pub components: &'static str,
}

/// Notes: CherryTree documents, and KeePass databases with a [`Extensions::vault`].
pub const NOTES: Feature = crate::notes::FEATURE;

pub const COMMUNITY: Extensions = Extensions {
    edition: "Community",
    features: &[NOTES],
    export: None,
    convert_image: None,
    archives: None,
    license: None,
    vault: None,
    about: "Text and hex editor for Windows.\n© 2026 Yury Slinkin\n\n\
            This program is free software: you can redistribute it and modify it under the terms \
            of the GNU Affero General Public License, version 3 or any later version. \
            It comes with ABSOLUTELY NO WARRANTY.",
    components: "fast, fast-core, fast-data, fast-hex, fast-notes, fast-text, fast-tree: \
                 AGPL-3.0-or-later\n\
                 pulldown-cmark, toml, yaml-rust2, sevenz-rust2 and others: MIT OR Apache-2.0\n\
                 SQLite (rusqlite): public domain and MIT\n\
                 windows: MIT OR Apache-2.0",
};

static EXT: OnceLock<&'static Extensions> = OnceLock::new();

pub(crate) fn install(e: &'static Extensions) {
    let _ = EXT.set(e);
}

pub(crate) fn get() -> &'static Extensions {
    EXT.get().copied().unwrap_or(&COMMUNITY)
}

/// Installed features that are not switched off.
pub(crate) fn features() -> impl Iterator<Item = &'static Feature> {
    get().features.iter().filter(|f| enabled(mode_name(f.mode)))
}

/// An installed feature that is not switched off.
pub(crate) fn feature(mode: Mode) -> Option<&'static Feature> {
    if !enabled(mode_name(mode)) {
        return None;
    }
    get().features.iter().find(|f| f.mode == mode)
}

static DISABLED: OnceLock<Vec<String>> = OnceLock::new();

pub(crate) fn set_disabled(names: Vec<String>) {
    let _ = DISABLED.set(names);
}

/// Not switched off with --disable-NAME (names: `fast_core::FEATURES`).
pub fn enabled(name: &str) -> bool {
    DISABLED.get().is_none_or(|d| !d.iter().any(|x| x == name))
}

/// The switch name of a mode.
pub fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Text => "text",
        Mode::Hex => "hex",
        Mode::Markdown => "markdown",
        Mode::Calc => "calc",
        Mode::Notes => "notes",
        Mode::Paint => "paint",
        Mode::TimeTravel => "time-travel",
    }
}

// ---------- what extensions may use from fast ----------

/// A message box with an information icon.
pub fn message(owner: HWND, title: &str, text: &str) {
    crate::dialogs::message(Some(owner), title, text);
}

/// A plain Save dialog; `filter`: "Name (*.ext)\0*.ext\0".
pub fn save_file(owner: HWND, suggested: &Path, filter: &str, ext: &str) -> Option<PathBuf> {
    crate::dialogs::save_file(owner, suggested, filter, ext)
}

/// Tell the main window about a view's change or request.
pub fn notify(view: HWND, code: u16) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{GetParent, PostMessageW, WM_COMMAND};
    unsafe {
        if let Ok(p) = GetParent(view) {
            let _ = PostMessageW(
                Some(p),
                WM_COMMAND,
                WPARAM((code as usize) << 16),
                LPARAM(view.0 as isize),
            );
        }
    }
}

/// What the GPU does in this window (--enable-gpu, --disable-gpu): views
/// that draw by themselves follow it (`images: false`: draw with the CPU).
pub fn gpu() -> fast_core::Gpu {
    crate::gpu::get()
}
