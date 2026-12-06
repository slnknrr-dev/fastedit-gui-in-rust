// SPDX-License-Identifier: AGPL-3.0-or-later
//! Notes (fnote, Ctrl+Shift+J): CherryTree documents, and KeePass databases
//! in fast Pro (crate fast-notes, its vault provider).

use std::path::Path;

use fast_notes::{Kind, Notes, OpenError, vault};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetParent;

use crate::ext::{Doc, Feature, Look, Mode, Opened, View};

pub const FEATURE: Feature = Feature {
    mode: Mode::Notes,
    open,
    // KeePass files open by themselves only where fast Pro can open them.
    auto: |d| {
        kind_of(d).is_some_and(|(k, _)| {
            k != Kind::Kdbx || vault::provider().is_some_and(|p| (p.available)())
        })
    },
    accepts: |d| kind_of(d).is_some(),
    hint,
};

/// The file's notes format and bytes. A text document can only be a
/// CherryTree XML file (.ctd): only then is it read again from disk.
fn kind_of(d: &Doc) -> Option<(Kind, Vec<u8>)> {
    let path = d.path.as_ref()?;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let bytes = if d.binary.is_some() {
        d.bytes.clone()
    } else if ext.eq_ignore_ascii_case("ctd") {
        std::fs::read(fast_core::path::verbatim(path)).ok()?
    } else {
        return None;
    };
    fast_notes::doc::detect(&bytes, &ext).map(|k| (k, bytes))
}

fn hint(d: &Doc) -> Option<String> {
    let ext = d
        .path
        .as_deref()
        .and_then(Path::extension)
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    match fast_notes::doc::detect(&d.bytes, &ext)? {
        Kind::Kdbx if vault::provider().is_some() => {
            Some("KeePass database. Unlock it to see the notes (Ctrl+Shift+J)?".into())
        }
        Kind::Kdbx => Some("KeePass database: fast Pro opens it as notes.".into()),
        Kind::Ctd => None,
        k => Some(format!("{}. Open it as notes (Ctrl+Shift+J)?", k.name())),
    }
}

struct NotesView {
    hwnd: HWND,
    dark: bool,
}

fn file_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn open(d: &Doc) -> Result<Option<Opened>, String> {
    let notes = match kind_of(d) {
        Some((Kind::Kdbx, bytes)) => {
            let Some(p) = vault::provider() else {
                crate::dialogs::pro_gate(d.owner, "Opening KeePass databases");
                return Ok(None);
            };
            match (p.unlock)(d.owner, &file_name(d.path.as_deref()), &bytes, d.look.dark)? {
                Some(v) => Notes::from_vault(v, false),
                None => return Ok(None),
            }
        }
        Some((kind, bytes)) => {
            let name = file_name(d.path.as_deref());
            let mut retry = false;
            loop {
                let r = if kind.protected() {
                    let Some(pw) =
                        fast_notes::ui::ask_ct_password(d.owner, &name, retry, d.look.dark)
                    else {
                        return Ok(None);
                    };
                    Notes::open(&bytes, kind, Some(&pw))
                } else {
                    Notes::open(&bytes, kind, None)
                };
                match r {
                    Ok(n) => break n,
                    Err(OpenError::WrongPassword) => retry = true,
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
        None if d.is_empty() => match fast_notes::ui::new_document(d.owner, d.look.dark) {
            Some(n) => n,
            None => return Ok(None),
        },
        None if d.explicit => {
            crate::ext::message(
                d.owner,
                "Notes",
                "Notes open CherryTree documents (.ctd, .ctb, .ctz, .ctx) and, in fast Pro, \
                 KeePass databases (.kdbx).\n\n\
                 Open one, or start from a new empty document (Ctrl+N) to create one.",
            );
            return Ok(None);
        }
        None => return Ok(None),
    };
    let hwnd = fast_notes::ui::create(d.owner);
    let mut v = NotesView {
        hwnd,
        dark: d.look.dark,
    };
    v.set_look(&d.look);
    fast_notes::ui::load(hwnd, notes);
    Ok(Some(Opened::View(Box::new(v), None)))
}

impl NotesView {
    /// Before saving to `path`: a CherryTree document takes the format of
    /// the file name's extension, asking for a password when it needs one.
    fn prepare(&mut self, path: &Path) -> Result<(), String> {
        let Some(n) = fast_notes::ui::notes_mut(self.hwnd) else {
            return Ok(());
        };
        let want = path
            .extension()
            .and_then(|e| Kind::from_ext(&e.to_string_lossy()))
            .filter(|k| k.format() == n.format())
            .unwrap_or(n.kind());
        if want != n.kind() && !n.set_kind(want, None) {
            let owner = unsafe { GetParent(self.hwnd) }.unwrap_or(self.hwnd);
            let Some(pw) = fast_notes::ui::new_ct_password(owner, self.dark) else {
                return Err("Not saved: the format needs a password.".into());
            };
            n.set_kind(want, Some(&pw));
        }
        if let Some(stem) = path.file_stem() {
            n.set_inner_name(&stem.to_string_lossy());
        }
        Ok(())
    }
}

impl View for NotesView {
    fn hwnd(&self) -> HWND {
        self.hwnd
    }

    fn set_look(&mut self, l: &Look) {
        self.dark = l.dark;
        fast_notes::ui::set_font(self.hwnd, &l.font_family, l.font_px.round() as i32);
        fast_notes::ui::set_colors(self.hwnd, l.fg, l.bg, l.dark);
    }

    fn status(&self) -> Option<(String, String)> {
        fast_notes::ui::status(self.hwnd).map(|s| (s, String::new()))
    }

    fn modified(&self) -> bool {
        fast_notes::ui::modified(self.hwnd)
    }

    fn save(&mut self, path: &Path) -> Option<Result<Vec<u8>, String>> {
        if let Err(e) = self.prepare(path) {
            return Some(Err(e));
        }
        Some(fast_notes::ui::save(self.hwnd))
    }

    fn file_types(&self) -> Vec<(&'static str, &'static str)> {
        match fast_notes::ui::notes(self.hwnd).map(Notes::kind) {
            Some(Kind::Kdbx) => vec![("KeePass database", "kdbx")],
            // The current format first; another one converts the document.
            Some(k) => std::iter::once(k)
                .chain(Kind::CHERRYTREE.into_iter().filter(|c| *c != k))
                .map(|c| (c.name(), c.ext()))
                .collect(),
            None => Vec::new(),
        }
    }

    fn saved(&mut self) {
        fast_notes::ui::set_modified(self.hwnd, false);
    }

    fn close(&mut self) -> Result<Option<Vec<u8>>, String> {
        if fast_notes::ui::modified(self.hwnd) {
            return Err("Save the notes first (Ctrl+S), or start a new document (Ctrl+N).".into());
        }
        Ok(None)
    }

    fn markdown(&self, title: &str) -> Option<String> {
        fast_notes::ui::notes(self.hwnd).map(|n| n.to_markdown(title))
    }

    fn dialog_keys(&self) -> bool {
        true
    }
}
