// SPDX-License-Identifier: AGPL-3.0-or-later
//! One notes document, CherryTree or KeePass, seen as a tree of notes.
//! CherryTree files are read and written here; a KeePass database comes
//! open from fast Pro (a [`Vault`]) and its tree is edited here.
//!
//! A note is addressed by its path: indices among the note children of
//! each level (groups and entries in KeePass, nodes in CherryTree).

use std::collections::HashSet;

use zeroize::Zeroizing;

use crate::ct;
use crate::keepass;
use crate::vault::Vault;
use crate::xml::{self, Elem, Node};

/// What the notes are: KeePass groups and entries, or CherryTree nodes
/// (in any of its file formats).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Kdbx,
    /// CherryTree.
    Ctd,
}

/// A notes file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Kdbx,
    /// CherryTree XML.
    Ctd,
    /// CherryTree SQLite.
    Ctb,
    /// CherryTree XML in a 7-Zip archive with a password.
    Ctz,
    /// CherryTree SQLite in a 7-Zip archive with a password.
    Ctx,
}

impl Kind {
    pub const CHERRYTREE: [Kind; 4] = [Kind::Ctd, Kind::Ctb, Kind::Ctz, Kind::Ctx];

    pub fn format(self) -> Format {
        match self {
            Kind::Kdbx => Format::Kdbx,
            _ => Format::Ctd,
        }
    }

    /// A CherryTree archive with a password.
    pub fn protected(self) -> bool {
        matches!(self, Kind::Ctz | Kind::Ctx)
    }

    pub fn ext(self) -> &'static str {
        match self {
            Kind::Kdbx => "kdbx",
            Kind::Ctd => "ctd",
            Kind::Ctb => "ctb",
            Kind::Ctz => "ctz",
            Kind::Ctx => "ctx",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Kdbx => "KeePass database",
            Kind::Ctd => "CherryTree document",
            Kind::Ctb => "CherryTree SQLite document",
            Kind::Ctz => "CherryTree document with a password",
            Kind::Ctx => "CherryTree SQLite document with a password",
        }
    }

    pub fn from_ext(ext: &str) -> Option<Kind> {
        let ext = ext.to_ascii_lowercase();
        [Kind::Kdbx, Kind::Ctd, Kind::Ctb, Kind::Ctz, Kind::Ctx]
            .into_iter()
            .find(|k| k.ext() == ext)
    }

    /// The document inside a protected archive.
    fn inner(self) -> Kind {
        match self {
            Kind::Ctz => Kind::Ctd,
            Kind::Ctx => Kind::Ctb,
            k => k,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: Vec<usize>,
    pub depth: usize,
    pub title: String,
    /// A KeePass group (CherryTree nodes are all notes).
    pub group: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub key: String,
    pub value: String,
    pub protected: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub title: String,
    /// KeePass entry fields other than Title and Notes.
    pub fields: Vec<Field>,
    pub body: String,
    /// "modified 2026-12-04 21:40"
    pub info: String,
    /// The body has formatting, images or tables that plain text editing
    /// replaces (CherryTree).
    pub rich: bool,
    pub group: bool,
}

#[derive(Clone, Debug)]
enum Data {
    Kdbx(Box<dyn Vault>),
    Ct(Box<Ct>),
}

#[derive(Clone)]
struct Ct {
    root: Elem,
    kind: Kind,
    /// The password of a protected archive.
    password: Option<Zeroizing<String>>,
    /// The document's name inside a protected archive.
    inner: String,
}

impl std::fmt::Debug for Ct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ct {{ {:?}, {} }}", self.kind, self.inner)
    }
}

impl Drop for Ct {
    fn drop(&mut self) {
        if self.kind.protected() {
            self.root.wipe();
        }
    }
}

fn parse_ctd(bytes: &[u8]) -> Result<Elem, OpenError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| OpenError::Other("The file is not UTF-8.".into()))?;
    let root = xml::parse(text).map_err(OpenError::Other)?;
    if root.name != "cherrytree" {
        return Err(OpenError::Other(
            "This is not a CherryTree document.".into(),
        ));
    }
    Ok(root)
}

fn ct_error(e: ct::Error) -> OpenError {
    match e {
        ct::Error::WrongPassword => OpenError::WrongPassword,
        ct::Error::Other(s) => OpenError::Other(s),
    }
}

#[derive(Clone, Debug)]
pub struct Notes {
    data: Data,
    pub modified: bool,
    /// Entries already copied to History in this session (by UUID).
    touched: HashSet<String>,
}

#[derive(Debug, PartialEq)]
pub enum OpenError {
    NeedPassword,
    /// The password of a protected CherryTree document.
    WrongPassword,
    Other(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::NeedPassword => write!(f, "A password is needed."),
            OpenError::WrongPassword => write!(f, "Wrong password."),
            OpenError::Other(s) => write!(f, "{s}"),
        }
    }
}

/// Is this a notes file fast opens: KeePass by content, CherryTree by
/// extension and content.
pub fn detect(bytes: &[u8], ext: &str) -> Option<Kind> {
    if keepass::is_kdbx(bytes) {
        return Some(Kind::Kdbx);
    }
    let kind = Kind::from_ext(ext)?;
    let fits = match kind {
        Kind::Kdbx => false,
        Kind::Ctd => {
            String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).contains("<cherrytree")
        }
        Kind::Ctb => bytes.starts_with(b"SQLite format 3\0"),
        Kind::Ctz | Kind::Ctx => bytes.starts_with(b"7z\xBC\xAF\x27\x1C"),
    };
    fits.then_some(kind)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn unix_text(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

const KDBX_STANDARD: [&str; 5] = ["Title", "UserName", "Password", "URL", "Notes"];

fn is_note(e: &Elem, format: Format) -> bool {
    match format {
        Format::Kdbx => e.name == "Group" || e.name == "Entry",
        Format::Ctd => e.name == "node",
    }
}

impl Notes {
    /// A CherryTree document; `password` of a protected one. KeePass
    /// databases come open from fast Pro ([`Notes::from_vault`]).
    pub fn open(bytes: &[u8], kind: Kind, password: Option<&str>) -> Result<Notes, OpenError> {
        let data = match kind {
            Kind::Kdbx => {
                return Err(OpenError::Other(
                    "KeePass databases open with fast Pro.".into(),
                ));
            }
            Kind::Ctd | Kind::Ctb => Data::Ct(Box::new(Ct {
                root: if kind == Kind::Ctd {
                    parse_ctd(bytes)?
                } else {
                    ct::read_ctb(bytes).map_err(ct_error)?
                },
                kind,
                password: None,
                inner: String::new(),
            })),
            Kind::Ctz | Kind::Ctx => {
                let pw = password.ok_or(OpenError::NeedPassword)?;
                let (inner, data) = ct::unpack(bytes, pw).map_err(ct_error)?;
                let root = if inner.to_ascii_lowercase().ends_with(".ctb") {
                    ct::read_ctb(&data).map_err(ct_error)?
                } else {
                    parse_ctd(&data)?
                };
                Data::Ct(Box::new(Ct {
                    root,
                    kind,
                    password: Some(Zeroizing::new(pw.to_string())),
                    inner,
                }))
            }
        };
        Ok(Notes {
            data,
            modified: false,
            touched: HashSet::new(),
        })
    }

    /// A KeePass database fast Pro opened (or made: `new`).
    pub fn from_vault(vault: Box<dyn Vault>, new: bool) -> Notes {
        Notes {
            data: Data::Kdbx(vault),
            modified: new,
            touched: HashSet::new(),
        }
    }

    /// A new CherryTree document; `password` for the protected kinds.
    pub fn new_ct(kind: Kind, password: Option<&str>) -> Notes {
        let mut root = Elem::new("cherrytree");
        root.children.push(Node::Elem(ctd_node("First note", 1)));
        let mut ct = Ct {
            root,
            kind: Kind::Ctd,
            password: None,
            inner: String::new(),
        };
        if kind != Kind::Kdbx {
            ct.kind = kind;
            ct.password = password.map(|p| Zeroizing::new(p.to_string()));
        }
        Notes {
            data: Data::Ct(Box::new(ct)),
            modified: true,
            touched: HashSet::new(),
        }
    }

    pub fn format(&self) -> Format {
        self.kind().format()
    }

    pub fn kind(&self) -> Kind {
        match &self.data {
            Data::Kdbx(_) => Kind::Kdbx,
            Data::Ct(c) => c.kind,
        }
    }

    /// Store a CherryTree document as another of its formats from the next
    /// save on; `password` for the protected ones (`None`: keep it). False
    /// when that is not possible.
    pub fn set_kind(&mut self, kind: Kind, password: Option<&str>) -> bool {
        let Data::Ct(c) = &mut self.data else {
            return kind == Kind::Kdbx;
        };
        if kind == Kind::Kdbx {
            return false;
        }
        if kind.protected() {
            if let Some(p) = password {
                c.password = Some(Zeroizing::new(p.to_string()));
            }
            if c.password.is_none() {
                return false;
            }
        } else {
            c.password = None;
        }
        if c.kind != kind {
            c.kind = kind;
            c.inner.clear();
            self.modified = true;
        }
        true
    }

    /// The document's name inside a protected archive, from the file name
    /// (`notes.ctz` holds `notes.ctd`), unless it came with the archive.
    pub fn set_inner_name(&mut self, stem: &str) {
        if let Data::Ct(c) = &mut self.data {
            if c.inner.is_empty() && c.kind.protected() {
                c.inner = format!("{stem}.{}", c.kind.inner().ext());
            }
        }
    }

    pub fn save(&self) -> Result<Vec<u8>, String> {
        match &self.data {
            Data::Kdbx(v) => v.save(),
            Data::Ct(c) => {
                let doc = Zeroizing::new(match c.kind.inner() {
                    Kind::Ctb => ct::write_ctb(&c.root).map_err(|e| e.to_string())?,
                    _ => xml::write(&c.root).into_bytes(),
                });
                if !c.kind.protected() {
                    return Ok(doc.to_vec());
                }
                let pw = c.password.as_ref().ok_or("A password is needed.")?;
                let inner = if c.inner.is_empty() {
                    format!("Notes.{}", c.kind.inner().ext())
                } else {
                    // The archive's document keeps its name, with the
                    // extension of the current kind.
                    let stem = c
                        .inner
                        .rsplit_once('.')
                        .map_or(c.inner.as_str(), |(s, _)| s);
                    format!("{stem}.{}", c.kind.inner().ext())
                };
                ct::pack(&inner, &doc, pw).map_err(|e| e.to_string())
            }
        }
    }

    /// "KDBX 4.0 · ChaCha20 · Argon2id 64 MiB × 10 × 2" or "CherryTree XML".
    pub fn describe(&self) -> String {
        match &self.data {
            Data::Kdbx(v) => v.describe(),
            Data::Ct(c) => match c.kind {
                Kind::Ctb => "CherryTree SQLite".into(),
                Kind::Ctz => "CherryTree XML · 7-Zip AES-256".into(),
                Kind::Ctx => "CherryTree SQLite · 7-Zip AES-256".into(),
                _ => "CherryTree XML".into(),
            },
        }
    }

    /// The open KeePass database, for fast Pro's dialogs.
    pub fn vault_mut(&mut self) -> Option<&mut dyn Vault> {
        match &mut self.data {
            Data::Kdbx(v) => Some(v.as_mut()),
            _ => None,
        }
    }

    fn top(&self) -> Option<&Elem> {
        match &self.data {
            Data::Kdbx(v) => keepass::root_group(v.xml()),
            Data::Ct(c) => Some(&c.root),
        }
    }

    fn top_mut(&mut self) -> Option<&mut Elem> {
        match &mut self.data {
            Data::Kdbx(v) => keepass::root_group_mut(v.xml_mut()),
            Data::Ct(c) => Some(&mut c.root),
        }
    }

    fn at(&self, path: &[usize]) -> Option<&Elem> {
        let f = self.format();
        let mut e = self.top()?;
        for &i in path {
            e = e.elems().filter(|c| is_note(c, f)).nth(i)?;
        }
        Some(e)
    }

    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Elem> {
        let f = self.format();
        let mut e = self.top_mut()?;
        for &i in path {
            e = e.elems_mut().filter(|c| is_note(c, f)).nth(i)?;
        }
        Some(e)
    }

    /// The whole tree, depth first. KeePass: the root group's contents
    /// (the root group itself is the database).
    pub fn items(&self) -> Vec<Item> {
        let f = self.format();
        let mut out = Vec::new();
        fn walk(e: &Elem, f: Format, path: &mut Vec<usize>, out: &mut Vec<Item>) {
            for (i, c) in e.elems().filter(|c| is_note(c, f)).enumerate() {
                path.push(i);
                out.push(Item {
                    path: path.clone(),
                    depth: path.len() - 1,
                    title: title_of(c, f),
                    group: c.name == "Group",
                });
                walk(c, f, path, out);
                path.pop();
            }
        }
        if let Some(t) = self.top() {
            walk(t, f, &mut Vec::new(), &mut out);
        }
        out
    }

    /// Database or document name.
    pub fn name(&self) -> String {
        match &self.data {
            Data::Kdbx(v) => keepass::name(v.xml()),
            Data::Ct(_) => String::new(),
        }
    }

    pub fn note(&self, path: &[usize]) -> Option<Note> {
        let f = self.format();
        let e = self.at(path)?;
        Some(match f {
            Format::Kdbx if e.name == "Group" => Note {
                title: e.child_text("Name"),
                body: e.child_text("Notes"),
                info: modified_info(e),
                group: true,
                ..Default::default()
            },
            Format::Kdbx => {
                let mut fields = Vec::new();
                for s in e.elems().filter(|s| s.name == "String") {
                    let key = s.child_text("Key");
                    if key == "Title" || key == "Notes" {
                        continue;
                    }
                    let v = s.child("Value");
                    fields.push(Field {
                        value: v.map(Elem::text).unwrap_or_default(),
                        protected: v
                            .and_then(|v| v.attr("Protected"))
                            .is_some_and(|p| p.eq_ignore_ascii_case("true")),
                        key,
                    });
                }
                // Standard fields first, in KeePass order.
                fields.sort_by_key(|f| {
                    KDBX_STANDARD
                        .iter()
                        .position(|k| *k == f.key)
                        .unwrap_or(KDBX_STANDARD.len())
                });
                Note {
                    title: keepass::field(e, "Title"),
                    fields,
                    body: keepass::field(e, "Notes"),
                    info: modified_info(e),
                    ..Default::default()
                }
            }
            Format::Ctd => {
                let ts = e
                    .attr("ts_lastsave")
                    .and_then(|t| t.split('.').next()?.parse::<i64>().ok())
                    .filter(|&t| t > 0);
                Note {
                    title: e.attr("name").unwrap_or("").to_string(),
                    body: ctd_body(e),
                    info: ts
                        .map(|t| format!("modified {} UTC", unix_text(t)))
                        .unwrap_or_default(),
                    rich: ctd_rich(e),
                    ..Default::default()
                }
            }
        })
    }

    /// Before the first change to an entry: keep its old version.
    fn before_change(&mut self, path: &[usize]) {
        let f = self.format();
        let Some(e) = self.at(path) else { return };
        let uuid = e.child_text("UUID");
        let entry = f == Format::Kdbx && e.name == "Entry";
        let first = self.touched.insert(uuid);
        if let Some(e) = self.at_mut(path) {
            if entry && first {
                keepass::touch_entry(e);
            } else if f == Format::Kdbx {
                keepass::touch(e);
            } else {
                e.set_attr("ts_lastsave", &unix_now().to_string());
            }
        }
        self.modified = true;
    }

    pub fn set_title(&mut self, path: &[usize], title: &str) {
        let f = self.format();
        if self.note(path).is_none_or(|n| n.title == title) {
            return;
        }
        self.before_change(path);
        let Some(e) = self.at_mut(path) else { return };
        match f {
            Format::Kdbx if e.name == "Group" => e.child_or_add("Name").set_text(title),
            Format::Kdbx => keepass::set_field(e, "Title", title, false),
            Format::Ctd => e.set_attr("name", title),
        }
    }

    pub fn set_field(&mut self, path: &[usize], key: &str, value: &str) {
        let Some(n) = self.note(path) else { return };
        let old = n.fields.iter().find(|f| f.key == key);
        if old.is_some_and(|f| f.value == value) {
            return;
        }
        let protect = old.map_or(key == "Password", |f| f.protected);
        self.before_change(path);
        if let Some(e) = self.at_mut(path) {
            keepass::set_field(e, key, value, protect);
        }
    }

    pub fn set_body(&mut self, path: &[usize], body: &str) {
        let f = self.format();
        if self.note(path).is_none_or(|n| n.body == body) {
            return;
        }
        self.before_change(path);
        let Some(e) = self.at_mut(path) else { return };
        match f {
            Format::Kdbx if e.name == "Group" => e.child_or_add("Notes").set_text(body),
            Format::Kdbx => keepass::set_field(e, "Notes", body, false),
            Format::Ctd => {
                // Plain text replaces the runs; images and tables stay, at
                // offsets clamped to the new text.
                let len = body.chars().count();
                let mut first = true;
                e.children.retain_mut(|n| match n {
                    Node::Elem(c) if c.name == "rich_text" => {
                        let keep = first;
                        first = false;
                        keep
                    }
                    _ => true,
                });
                for c in e.elems_mut() {
                    if let Some(off) = c.attr("char_offset").and_then(|o| o.parse::<usize>().ok())
                        && off > len
                    {
                        c.set_attr("char_offset", &len.to_string());
                    }
                }
                match e.child_mut("rich_text") {
                    Some(r) => {
                        r.attrs.clear();
                        r.set_text(body);
                    }
                    None => {
                        let mut r = Elem::new("rich_text");
                        r.set_text(body);
                        e.children.insert(0, Node::Elem(r));
                    }
                }
            }
        }
    }

    /// A new entry (or group) next to `path`'s contents: inside a group or
    /// CherryTree node, after an entry. Returns its path.
    pub fn add(&mut self, at: Option<&[usize]>, group: bool) -> Option<Vec<usize>> {
        let f = self.format();
        let parent = match at {
            Some(p) => {
                let e = self.at(p)?;
                if f == Format::Kdbx && e.name == "Entry" {
                    p[..p.len() - 1].to_vec()
                } else {
                    p.to_vec()
                }
            }
            None => Vec::new(),
        };
        let new = match f {
            Format::Kdbx if group => keepass::new_group("New group"),
            Format::Kdbx => keepass::new_entry("New entry"),
            Format::Ctd => {
                let id = self.max_ctd_id() + 1;
                ctd_node("New note", id)
            }
        };
        let p = self.at_mut(&parent)?;
        // KeePass keeps entries before subgroups.
        let at = if f == Format::Kdbx && !group {
            p.children
                .iter()
                .position(|n| matches!(n, Node::Elem(e) if e.name == "Group"))
                .unwrap_or(p.children.len())
        } else {
            p.children.len()
        };
        p.children.insert(at, Node::Elem(new));
        let index = p.elems().filter(|c| is_note(c, f)).count() - 1;
        let index = if f == Format::Kdbx && !group {
            p.elems().filter(|c| c.name == "Entry").count() - 1
        } else {
            index
        };
        if let Some(e) = self.at_mut(&parent) {
            if f == Format::Kdbx {
                keepass::touch(e);
            }
        }
        self.modified = true;
        let mut path = parent;
        path.push(index);
        Some(path)
    }

    fn max_ctd_id(&self) -> u64 {
        fn walk(e: &Elem, m: &mut u64) {
            if let Some(id) = e.attr("unique_id").and_then(|v| v.parse().ok()) {
                *m = (*m).max(id);
            }
            for c in e.elems() {
                walk(c, m);
            }
        }
        let mut m = 0;
        if let Some(t) = self.top() {
            walk(t, &mut m);
        }
        m
    }

    /// Remove a note with everything under it. KeePass records the
    /// deletion so synchronisation does not bring it back.
    pub fn delete(&mut self, path: &[usize]) -> bool {
        let f = self.format();
        let Some((&last, parent)) = path.split_last() else {
            return false;
        };
        let mut uuids = Vec::new();
        if let Some(e) = self.at(path) {
            fn collect(e: &Elem, out: &mut Vec<String>) {
                let u = e.child_text("UUID");
                if !u.is_empty() && (e.name == "Entry" || e.name == "Group") {
                    out.push(u);
                }
                for c in e.elems().filter(|c| c.name == "Entry" || c.name == "Group") {
                    collect(c, out);
                }
            }
            collect(e, &mut uuids);
        }
        let Some(p) = self.at_mut(parent) else {
            return false;
        };
        let mut n = 0;
        let mut removed = false;
        p.children.retain(|c| match c {
            Node::Elem(e) if is_note(e, f) => {
                let keep = n != last;
                n += 1;
                removed |= !keep;
                keep
            }
            _ => true,
        });
        if removed && let Data::Kdbx(v) = &mut self.data {
            let now = keepass::time_now();
            if let Some(r) = v.xml_mut().child_mut("Root") {
                let d = r.child_or_add("DeletedObjects");
                for u in uuids {
                    let mut o = Elem::new("DeletedObject");
                    o.child_or_add("UUID").set_text(&u);
                    o.child_or_add("DeletionTime").set_text(&now);
                    d.children.push(Node::Elem(o));
                }
            }
        }
        self.modified |= removed;
        removed
    }

    // ---------- export ----------

    /// The whole document as one Markdown file; images become data: URIs.
    /// KeePass passwords and protected fields are left out.
    pub fn to_markdown(&self, title: &str) -> String {
        let f = self.format();
        let mut out = format!("# {}\n\n", md_escape(title));
        fn walk(e: &Elem, f: Format, depth: usize, out: &mut String) {
            for c in e.elems().filter(|c| is_note(c, f)) {
                let h = "#".repeat((depth + 2).min(6));
                out.push_str(&format!("{h} {}\n\n", md_escape(&title_of(c, f))));
                match f {
                    Format::Kdbx if c.name == "Entry" => {
                        for s in c.elems().filter(|s| s.name == "String") {
                            let key = s.child_text("Key");
                            let v = s.child("Value");
                            let protected = v
                                .and_then(|v| v.attr("Protected"))
                                .is_some_and(|p| p.eq_ignore_ascii_case("true"));
                            let value = v.map(Elem::text).unwrap_or_default();
                            if key == "Title" || key == "Notes" || protected || value.is_empty() {
                                continue;
                            }
                            let label = match key.as_str() {
                                "UserName" => "User name",
                                k => k,
                            };
                            out.push_str(&format!("- **{label}:** {}\n", md_escape(&value)));
                        }
                        out.push('\n');
                        let notes = keepass::field(c, "Notes");
                        if !notes.trim().is_empty() {
                            out.push_str(notes.trim_end());
                            out.push_str("\n\n");
                        }
                    }
                    Format::Kdbx => {
                        let notes = c.child_text("Notes");
                        if !notes.trim().is_empty() {
                            out.push_str(notes.trim_end());
                            out.push_str("\n\n");
                        }
                    }
                    Format::Ctd => {
                        let body = ctd_markdown(c);
                        if !body.trim().is_empty() {
                            out.push_str(body.trim_end());
                            out.push_str("\n\n");
                        }
                    }
                }
                walk(c, f, depth + 1, out);
            }
        }
        if let Some(t) = self.top() {
            walk(t, f, 0, &mut out);
        }
        out
    }
}

fn md_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(
            c,
            '*' | '_' | '`' | '[' | ']' | '<' | '>' | '#' | '|' | '\\'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn title_of(e: &Elem, f: Format) -> String {
    match f {
        Format::Kdbx if e.name == "Group" => e.child_text("Name"),
        Format::Kdbx => keepass::field(e, "Title"),
        Format::Ctd => e.attr("name").unwrap_or("").to_string(),
    }
}

fn modified_info(e: &Elem) -> String {
    let t = e
        .child("Times")
        .map(|t| t.child_text("LastModificationTime"))
        .unwrap_or_default();
    if t.is_empty() {
        String::new()
    } else {
        format!("modified {} UTC", keepass::time_text(&t))
    }
}

fn ctd_node(name: &str, id: u64) -> Elem {
    let now = unix_now().to_string();
    let mut n = Elem::new("node");
    for (k, v) in [
        ("name", name),
        ("unique_id", &id.to_string()),
        ("prog_lang", "custom-colors"),
        ("tags", ""),
        ("readonly", "0"),
        ("nosearch_me", "0"),
        ("nosearch_ch", "0"),
        ("custom_icon_id", "0"),
        ("is_bold", "0"),
        ("foreground", ""),
        ("ts_creation", &now),
        ("ts_lastsave", &now),
    ] {
        n.set_attr(k, v);
    }
    n.children.push(Node::Elem(Elem::new("rich_text")));
    n
}

fn ctd_body(e: &Elem) -> String {
    e.elems()
        .filter(|c| c.name == "rich_text")
        .map(Elem::text)
        .collect()
}

fn ctd_rich(e: &Elem) -> bool {
    e.elems().any(|c| match c.name.as_str() {
        "rich_text" => !c.attrs.is_empty(),
        "node" => false,
        _ => true,
    })
}

/// A CherryTree node's text with its images, code boxes and tables put
/// back at their character offsets, as Markdown.
fn ctd_markdown(e: &Elem) -> String {
    let code = e.attr("prog_lang").filter(|l| *l != "custom-colors");
    let mut text = String::new();
    for r in e.elems().filter(|c| c.name == "rich_text") {
        let t = r.text();
        let t = if code.is_some() { t } else { md_escape(&t) };
        match (r.attr("weight"), r.attr("style"), r.attr("family")) {
            _ if t.trim().is_empty() => text.push_str(&t),
            (Some("heavy"), _, _) => text.push_str(&format!("**{t}**")),
            (_, Some("italic"), _) => text.push_str(&format!("*{t}*")),
            (_, _, Some("monospace")) => text.push_str(&format!("`{}`", r.text())),
            _ => match r.attr("link") {
                Some(l) if l.starts_with("webs ") => {
                    text.push_str(&format!("[{t}]({})", &l[5..]));
                }
                _ => text.push_str(&t),
            },
        }
    }
    if let Some(lang) = code {
        let lang = if lang == "plain-text" { "" } else { lang };
        return format!("```{lang}\n{}\n```", text.trim_end());
    }
    // Inserts by character offset, last first.
    let mut inserts: Vec<(usize, String)> = Vec::new();
    for c in e.elems() {
        let Some(off) = c.attr("char_offset").and_then(|o| o.parse::<usize>().ok()) else {
            continue;
        };
        let md = match c.name.as_str() {
            "encoded_png" => {
                let data: String = c.text().split_whitespace().collect();
                if c.attr("filename").is_some() && c.attr("link").is_none() {
                    // An embedded file other than an image.
                    format!("\n[{}]\n", c.attr("filename").unwrap_or("file"))
                } else {
                    format!("\n\n![](data:image/png;base64,{data})\n\n")
                }
            }
            "codebox" => {
                let lang = c.attr("syntax_highlighting").unwrap_or("");
                let lang = if lang == "plain-text" { "" } else { lang };
                format!("\n\n```{lang}\n{}\n```\n\n", c.text().trim_end())
            }
            "table" => {
                let rows: Vec<Vec<String>> = c
                    .elems()
                    .filter(|r| r.name == "row")
                    .map(|r| {
                        r.elems()
                            .filter(|x| x.name == "cell")
                            .map(|x| md_escape(&x.text()).replace('\n', " "))
                            .collect()
                    })
                    .collect();
                // CherryTree stores the header row last.
                let mut rows = rows;
                if let Some(h) = rows.pop() {
                    rows.insert(0, h);
                }
                let mut t = String::from("\n\n");
                for (i, r) in rows.iter().enumerate() {
                    t.push_str(&format!("| {} |\n", r.join(" | ")));
                    if i == 0 {
                        t.push_str(&format!("|{}\n", " --- |".repeat(r.len().max(1))));
                    }
                }
                t.push('\n');
                t
            }
            _ => continue,
        };
        inserts.push((off, md));
    }
    if inserts.is_empty() {
        return text;
    }
    // Offsets count characters of the plain text, not of the Markdown
    // (escapes and markers shift them a little); map through the plain text.
    let plain = ctd_body(e);
    let plain_chars: Vec<char> = plain.chars().collect();
    inserts.sort_by_key(|(o, _)| *o);
    let mut out = String::new();
    let mut last = 0;
    for (off, md) in inserts {
        let off = off.min(plain_chars.len());
        out.push_str(&md_escape(
            &plain_chars[last..off].iter().collect::<String>(),
        ));
        out.push_str(&md);
        last = off;
    }
    out.push_str(&md_escape(&plain_chars[last..].iter().collect::<String>()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<cherrytree>
	<bookmarks list=""/>
	<node name="Recipes" unique_id="1" prog_lang="custom-colors" ts_lastsave="1796420400.5">
		<rich_text>Soup is </rich_text><rich_text weight="heavy">hot</rich_text><rich_text>.
Second line</rich_text>
		<encoded_png char_offset="4" justification="left">iVBORw0KGgo=</encoded_png>
		<node name="Bread" unique_id="2" prog_lang="sh">
			<rich_text>make bread</rich_text>
		</node>
	</node>
</cherrytree>
"#;

    #[test]
    fn cherrytree_tree_and_edits() {
        let mut n = Notes::open(CTD.as_bytes(), Kind::Ctd, None).unwrap();
        let items = n.items();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].path, vec![0, 0]);
        assert_eq!(items[1].title, "Bread");
        let note = n.note(&[0]).unwrap();
        assert_eq!(note.body, "Soup is hot.\nSecond line");
        assert!(note.rich);
        assert_eq!(note.info, "modified 2026-12-04 21:40 UTC");
        let md = n.to_markdown("Book");
        assert!(md.contains("## Recipes"), "{md}");
        assert!(md.contains("data:image/png;base64,iVBORw0KGgo="), "{md}");
        assert!(md.contains("```sh\nmake bread\n```"), "{md}");

        n.set_body(&[0], "Soup");
        n.set_title(&[0, 0], "Rye bread");
        let p = n.add(Some(&[0]), false).unwrap();
        assert_eq!(p, vec![0, 1]);
        assert!(n.modified);
        let back = Notes::open(&n.save().unwrap(), Kind::Ctd, None).unwrap();
        assert_eq!(back.note(&[0]).unwrap().body, "Soup");
        assert_eq!(back.note(&[0, 0]).unwrap().title, "Rye bread");
        assert_eq!(back.note(&[0, 1]).unwrap().title, "New note");
        assert_eq!(back.items().len(), 3);
        // The image is still there, at the end of the shorter text.
        let saved = String::from_utf8(n.save().unwrap()).unwrap();
        assert!(saved.contains("char_offset=\"4\""));
        let mut d = back.clone();
        assert!(d.delete(&[0, 0]));
        assert_eq!(d.items().len(), 2);
    }

    /// A KeePass tree without the file format: what fast Pro's vault holds.
    #[derive(Clone, Debug)]
    struct Plain(Elem);

    impl Vault for Plain {
        fn xml(&self) -> &Elem {
            &self.0
        }
        fn xml_mut(&mut self) -> &mut Elem {
            &mut self.0
        }
        fn describe(&self) -> String {
            "plain".into()
        }
        fn save(&self) -> Result<Vec<u8>, String> {
            Ok(xml::write(&self.0).into_bytes())
        }
        fn clone_box(&self) -> Box<dyn Vault> {
            Box::new(self.clone())
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    fn plain_db() -> Plain {
        let mut doc = Elem::new("KeePassFile");
        doc.child_or_add("Meta")
            .child_or_add("DatabaseName")
            .set_text("Vault");
        let mut g = keepass::new_group("Vault");
        g.children
            .push(Node::Elem(keepass::new_entry("First entry")));
        doc.child_or_add("Root").children.push(Node::Elem(g));
        Plain(doc)
    }

    #[test]
    fn keepass_tree_and_edits() {
        let mut n = Notes::from_vault(Box::new(plain_db()), true);
        assert_eq!(n.name(), "Vault");
        let g = n.add(None, true).unwrap();
        let e = n.add(Some(&g), false).unwrap();
        n.set_title(&e, "mail");
        n.set_field(&e, "Password", "pw1");
        n.set_field(&e, "UserName", "me");
        n.set_body(&e, "notes");
        let items = n.items();
        assert_eq!(
            items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
            ["First entry", "New group", "mail"]
        );
        let note = n.note(&e).unwrap();
        assert_eq!(note.title, "mail");
        assert_eq!(note.body, "notes");
        assert_eq!(note.fields[0].key, "UserName");
        assert_eq!(note.fields[1].key, "Password");
        assert!(note.fields[1].protected);
        assert_eq!(note.fields[1].value, "pw1");
        let md = n.to_markdown("Vault");
        assert!(md.contains("- **User name:** me"));
        assert!(!md.contains("pw1"));
        assert!(matches!(
            Notes::open(b"x", Kind::Kdbx, Some("pw")),
            Err(OpenError::Other(_))
        ));
        let mut d = n.clone();
        assert!(d.delete(&g));
        assert_eq!(d.items().len(), 1);
        let saved = String::from_utf8(d.save().unwrap()).unwrap();
        assert!(saved.contains("DeletedObject"));
    }
}
