// SPDX-License-Identifier: AGPL-3.0-or-later
//! Notes: CherryTree documents (.ctd, .ctb, .ctz, .ctx) as a tree of notes,
//! and the tree of a KeePass database that fast Pro opened ([`vault`]).

pub mod ct;
pub mod doc;
pub mod keepass;
#[cfg(windows)]
pub mod ui;
pub mod vault;
pub mod xml;

pub use doc::{Field, Format, Item, Kind, Note, Notes, OpenError};

/// Name of the feature in menus and dialogs.
pub const FEATURE: &str = "Notes";
