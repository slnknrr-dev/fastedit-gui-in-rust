// SPDX-License-Identifier: AGPL-3.0-or-later
//! KeePass databases, which fast Pro opens.
//!
//! fast Community edits CherryTree documents by itself and the KeePass tree
//! once it is open ([`crate::keepass`]); reading and writing the encrypted
//! KDBX file, its keys and its security settings are fast Pro's. Pro
//! registers a [`Provider`]; without one, a KeePass file says that fast Pro
//! opens it.

use std::any::Any;
#[cfg(windows)]
use std::sync::OnceLock;

use crate::xml::Elem;

/// An open KeePass database: its whole XML document, and how to save it.
pub trait Vault: std::fmt::Debug + Send {
    /// The whole document (`KeePassFile`).
    fn xml(&self) -> &Elem;
    fn xml_mut(&mut self) -> &mut Elem;
    /// "KDBX 4.0 · ChaCha20 · Argon2id 64 MiB × 10 × 2".
    fn describe(&self) -> String;
    fn save(&self) -> Result<Vec<u8>, String>;
    fn clone_box(&self) -> Box<dyn Vault>;
    /// For the provider's own dialogs.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl Clone for Box<dyn Vault> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

#[cfg(windows)]
pub type Owner = windows::Win32::Foundation::HWND;

/// An open database, nothing (cancelled), or why not.
pub type Unlocked = Result<Option<Box<dyn Vault>>, String>;

/// What fast Pro gives for KeePass files.
#[cfg(windows)]
pub struct Provider {
    /// May KeePass files open by themselves (a licensed fast Pro)?
    pub available: fn() -> bool,
    /// Ask for the password and key file and open; `Ok(None)`: cancelled.
    pub unlock: fn(Owner, &str, &[u8], bool) -> Unlocked,
    /// A new database: name and key from a dialog; `None`: cancelled.
    pub create: fn(Owner, bool) -> Option<Box<dyn Vault>>,
    /// Cipher, key derivation and key; true when something changed.
    pub security: fn(Owner, &mut dyn Vault, bool) -> bool,
}

#[cfg(windows)]
static PROVIDER: OnceLock<&'static Provider> = OnceLock::new();

#[cfg(windows)]
pub fn register(p: &'static Provider) {
    let _ = PROVIDER.set(p);
}

#[cfg(windows)]
pub fn provider() -> Option<&'static Provider> {
    PROVIDER.get().copied()
}
