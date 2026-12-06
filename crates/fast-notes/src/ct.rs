// SPDX-License-Identifier: AGPL-3.0-or-later
//! CherryTree's other formats, seen as the XML tree of a .ctd document:
//! SQLite (.ctb) and password-protected 7-Zip archives (.ctz holds a .ctd,
//! .ctx a .ctb).
//!
//! Written from the formats as CherryTree 1.x stores them; the code of
//! CherryTree (GPL) is not used.

use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use rusqlite::{Connection, params};
use zeroize::Zeroizing;

use crate::xml::{self, Elem, Node};

/// `prog_lang` of a rich text node.
pub const RICH_TEXT: &str = "custom-colors";

#[derive(Debug, PartialEq)]
pub enum Error {
    WrongPassword,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::WrongPassword => write!(f, "Wrong password."),
            Error::Other(s) => write!(f, "{s}"),
        }
    }
}

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

fn sql(e: rusqlite::Error) -> Error {
    Error::Other(format!(
        "The CherryTree database is damaged or not supported: {e}"
    ))
}

// ---------- SQLite (.ctb) ----------

const SCHEMA: &str = "\
CREATE TABLE node (node_id INTEGER UNIQUE, name TEXT, txt TEXT, syntax TEXT, tags TEXT, \
is_ro INTEGER, is_richtxt INTEGER, has_codebox INTEGER, has_table INTEGER, has_image INTEGER, \
level INTEGER, ts_creation INTEGER, ts_lastsave INTEGER);
CREATE TABLE codebox (node_id INTEGER, offset INTEGER, justification TEXT, txt TEXT, syntax TEXT, \
width INTEGER, height INTEGER, is_width_pix INTEGER, do_highl_bra INTEGER, do_show_linenum INTEGER);
CREATE TABLE grid (node_id INTEGER, offset INTEGER, justification TEXT, txt TEXT, col_min INTEGER, \
col_max INTEGER);
CREATE TABLE image (node_id INTEGER, offset INTEGER, justification TEXT, anchor TEXT, png BLOB, \
filename TEXT, link TEXT, time INTEGER);
CREATE TABLE children (node_id INTEGER UNIQUE, father_id INTEGER, sequence INTEGER, master_id INTEGER);
CREATE TABLE bookmark (node_id INTEGER UNIQUE, sequence INTEGER);";

fn flag(v: Option<&str>) -> i64 {
    matches!(v, Some("1") | Some("True") | Some("true")) as i64
}

fn int(v: Option<&str>) -> i64 {
    v.and_then(|s| s.trim().parse::<f64>().ok())
        .map(|f| f as i64)
        .unwrap_or(0)
}

/// Read a .ctb database into the tree of a .ctd document.
pub fn read_ctb(bytes: &[u8]) -> Result<Elem, Error> {
    let mut db = Connection::open_in_memory().map_err(sql)?;
    db.deserialize_read_exact("main", bytes, bytes.len(), true)
        .map_err(sql)?;
    let mut root = Elem::new("cherrytree");
    let bookmarks: Vec<String> = {
        let mut q = db
            .prepare("SELECT node_id FROM bookmark ORDER BY sequence ASC")
            .map_err(sql)?;
        q.query_map([], |r| r.get::<_, i64>(0))
            .map_err(sql)?
            .filter_map(Result::ok)
            .map(|id| id.to_string())
            .collect()
    };
    let mut b = Elem::new("bookmarks");
    b.set_attr("list", &bookmarks.join(","));
    root.children.push(Node::Elem(b));
    let master_column = db.prepare("SELECT master_id FROM children LIMIT 0").is_ok();
    let mut seen = std::collections::HashSet::new();
    read_children(&db, 0, &mut root, master_column, &mut seen)?;
    Ok(root)
}

fn read_children(
    db: &Connection,
    father: i64,
    parent: &mut Elem,
    master_column: bool,
    seen: &mut std::collections::HashSet<i64>,
) -> Result<(), Error> {
    let q = if master_column {
        "SELECT node_id, master_id FROM children WHERE father_id=? ORDER BY sequence ASC"
    } else {
        "SELECT node_id, 0 FROM children WHERE father_id=? ORDER BY sequence ASC"
    };
    let kids: Vec<(i64, i64)> = db
        .prepare(q)
        .map_err(sql)?
        .query_map([father], |r| {
            Ok((r.get(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0)))
        })
        .map_err(sql)?
        .collect::<Result<_, _>>()
        .map_err(sql)?;
    for (id, master) in kids {
        // A loop in a damaged file would never end.
        if !seen.insert(id) {
            continue;
        }
        let mut n = Elem::new("node");
        if master > 0 {
            // A shared node: only its place in the tree.
            n.set_attr("unique_id", &id.to_string());
            n.set_attr("master_id", &master.to_string());
            parent.children.push(Node::Elem(n));
            continue;
        }
        read_node(db, id, &mut n)?;
        read_children(db, id, &mut n, master_column, seen)?;
        parent.children.push(Node::Elem(n));
    }
    Ok(())
}

fn read_node(db: &Connection, id: i64, n: &mut Elem) -> Result<(), Error> {
    let row = db
        .query_row(
            "SELECT name, txt, syntax, tags, is_ro, is_richtxt, level, ts_creation, ts_lastsave \
             FROM node WHERE node_id=?",
            [id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(7)?.unwrap_or(0),
                    r.get::<_, Option<i64>>(8)?.unwrap_or(0),
                ))
            },
        )
        .map_err(sql)?;
    let (name, txt, syntax, tags, ro, rt, level, created, saved) = row;
    let b = |v: i64| (v & 1).to_string();
    let foreground = if (rt >> 2) & 1 == 1 {
        format!("#{:06x}", (rt >> 3) & 0xff_ffff)
    } else {
        String::new()
    };
    for (k, v) in [
        ("name", name.as_str()),
        ("unique_id", &id.to_string()),
        ("prog_lang", &syntax),
        ("tags", &tags),
        ("readonly", &b(ro)),
        ("nosearch_me", &b(level)),
        ("nosearch_ch", &b(level >> 1)),
        ("custom_icon_id", &(ro >> 1).to_string()),
        ("is_bold", &b(rt >> 1)),
        ("is_italic", &b(rt >> 27)),
        ("is_underline", &b(rt >> 28)),
        ("is_strikethrough", &b(rt >> 29)),
        ("foreground", &foreground),
        ("ts_creation", &created.to_string()),
        ("ts_lastsave", &saved.to_string()),
    ] {
        n.set_attr(k, v);
    }
    if syntax == RICH_TEXT {
        let doc = xml::parse(&txt).map_err(|e| other(format!("Node {id}: {e}")))?;
        n.children.extend(
            doc.children
                .into_iter()
                .filter(|c| matches!(c, Node::Elem(_))),
        );
    } else {
        let mut r = Elem::new("rich_text");
        r.set_text(&txt);
        n.children.push(Node::Elem(r));
    }
    read_widgets(db, id, n)
}

fn read_widgets(db: &Connection, id: i64, n: &mut Elem) -> Result<(), Error> {
    let mut widgets: Vec<(i64, Elem)> = Vec::new();
    let mut q = db
        .prepare(
            "SELECT offset, justification, txt, syntax, width, height, is_width_pix, \
             do_highl_bra, do_show_linenum FROM codebox WHERE node_id=?",
        )
        .map_err(sql)?;
    let rows = q
        .query_map([id], |r| {
            let mut e = Elem::new("codebox");
            let off: i64 = r.get::<_, Option<i64>>(0)?.unwrap_or(0);
            e.set_attr("char_offset", &off.to_string());
            e.set_attr(
                "justification",
                &r.get::<_, Option<String>>(1)?.unwrap_or("left".into()),
            );
            e.set_attr(
                "frame_width",
                &r.get::<_, Option<i64>>(4)?.unwrap_or(500).to_string(),
            );
            e.set_attr(
                "frame_height",
                &r.get::<_, Option<i64>>(5)?.unwrap_or(100).to_string(),
            );
            e.set_attr(
                "width_in_pixels",
                &r.get::<_, Option<i64>>(6)?.unwrap_or(1).to_string(),
            );
            e.set_attr(
                "syntax_highlighting",
                &r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            );
            e.set_attr(
                "highlight_brackets",
                &r.get::<_, Option<i64>>(7)?.unwrap_or(1).to_string(),
            );
            e.set_attr(
                "show_line_numbers",
                &r.get::<_, Option<i64>>(8)?.unwrap_or(0).to_string(),
            );
            e.set_text(&r.get::<_, Option<String>>(2)?.unwrap_or_default());
            Ok((off, e))
        })
        .map_err(sql)?;
    for w in rows {
        widgets.push(w.map_err(sql)?);
    }
    let mut q = db
        .prepare("SELECT offset, justification, txt, col_min, col_max FROM grid WHERE node_id=?")
        .map_err(sql)?;
    let rows = q
        .query_map([id], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                r.get::<_, Option<String>>(1)?.unwrap_or("left".into()),
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(3)?.unwrap_or(40),
                r.get::<_, Option<i64>>(4)?.unwrap_or(400),
            ))
        })
        .map_err(sql)?;
    for row in rows {
        let (off, just, txt, min, max) = row.map_err(sql)?;
        let doc = xml::parse(&txt).map_err(|e| other(format!("Table in node {id}: {e}")))?;
        let mut e = Elem::new("table");
        e.set_attr("char_offset", &off.to_string());
        e.set_attr("justification", &just);
        e.set_attr("col_min", &min.to_string());
        e.set_attr("col_max", &max.to_string());
        for (k, v) in &doc.attrs {
            e.set_attr(k, v);
        }
        e.children = doc.children;
        widgets.push((off, e));
    }
    let mut q = db
        .prepare(
            "SELECT offset, justification, anchor, png, filename, link, time FROM image \
             WHERE node_id=?",
        )
        .map_err(sql)?;
    let rows = q
        .query_map([id], |r| {
            Ok((
                r.get::<_, Option<i64>>(0)?.unwrap_or(0),
                r.get::<_, Option<String>>(1)?.unwrap_or("left".into()),
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<Vec<u8>>>(3)?.unwrap_or_default(),
                r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                // INTEGER when created, TEXT when added by an upgrade.
                r.get::<_, rusqlite::types::Value>(6)?,
            ))
        })
        .map_err(sql)?;
    for row in rows {
        let (off, just, anchor, png, filename, link, time) = row.map_err(sql)?;
        let mut e = Elem::new("encoded_png");
        e.set_attr("char_offset", &off.to_string());
        e.set_attr("justification", &just);
        if !anchor.is_empty() {
            e.set_attr("anchor", &anchor);
            if link.contains("state:coll") {
                e.set_attr("state", "coll");
            }
        } else {
            if !filename.is_empty() {
                e.set_attr("filename", &filename);
                let t = match time {
                    rusqlite::types::Value::Integer(i) => i.to_string(),
                    rusqlite::types::Value::Real(f) => (f as i64).to_string(),
                    rusqlite::types::Value::Text(s) => s,
                    _ => "0".into(),
                };
                e.set_attr("time", &t);
            }
            if !link.is_empty() {
                e.set_attr("link", &link);
            }
            e.set_text(&B64.encode(&png));
        }
        widgets.push((off, e));
    }
    widgets.sort_by_key(|(o, _)| *o);
    n.children
        .extend(widgets.into_iter().map(|(_, e)| Node::Elem(e)));
    Ok(())
}

/// Write the tree of a .ctd document as a .ctb database.
pub fn write_ctb(root: &Elem) -> Result<Vec<u8>, Error> {
    let db = Connection::open_in_memory().map_err(sql)?;
    db.execute_batch(SCHEMA).map_err(sql)?;
    db.execute_batch("BEGIN").map_err(sql)?;
    let mut seq = 0;
    for n in root.elems().filter(|e| e.name == "node") {
        seq += 1;
        write_node(&db, n, 0, seq)?;
    }
    if let Some(list) = root.child("bookmarks").and_then(|b| b.attr("list")) {
        for (i, id) in list
            .split(',')
            .filter_map(|s| s.trim().parse::<i64>().ok())
            .enumerate()
        {
            db.execute(
                "INSERT INTO bookmark VALUES(?,?)",
                params![id, i as i64 + 1],
            )
            .map_err(sql)?;
        }
    }
    db.execute_batch("COMMIT").map_err(sql)?;
    let data = db.serialize("main").map_err(sql)?;
    Ok(data.to_vec())
}

fn write_node(db: &Connection, n: &Elem, father: i64, seq: i64) -> Result<(), Error> {
    let id = int(n.attr("unique_id"));
    let master = int(n.attr("master_id"));
    db.execute(
        "INSERT INTO children(node_id, father_id, sequence, master_id) VALUES(?,?,?,?)",
        params![id, father, seq, master],
    )
    .map_err(sql)?;
    if master > 0 {
        return Ok(());
    }
    let syntax = n.attr("prog_lang").unwrap_or(RICH_TEXT);
    let rich = syntax == RICH_TEXT;
    let txt = if rich {
        let mut doc = Elem::new("node");
        doc.children = n
            .elems()
            .filter(|c| c.name == "rich_text")
            .map(|c| Node::Elem(c.clone()))
            .collect();
        xml::write(&doc)
    } else {
        n.elems()
            .filter(|c| c.name == "rich_text")
            .map(Elem::text)
            .collect()
    };
    let foreground = n
        .attr("foreground")
        .map(|f| f.trim_start_matches('#'))
        .and_then(|f| i64::from_str_radix(f, 16).ok());
    let rt = rich as i64
        | flag(n.attr("is_bold")) << 1
        | foreground.map_or(0, |c| 1 << 2 | (c & 0xff_ffff) << 3)
        | flag(n.attr("is_italic")) << 27
        | flag(n.attr("is_underline")) << 28
        | flag(n.attr("is_strikethrough")) << 29;
    let ro = flag(n.attr("readonly")) | int(n.attr("custom_icon_id")) << 1;
    let level = flag(n.attr("nosearch_me")) | flag(n.attr("nosearch_ch")) << 1;
    let (mut has_code, mut has_table, mut has_image) = (0, 0, 0);
    for w in n.elems() {
        let off = int(w.attr("char_offset"));
        let just = w.attr("justification").unwrap_or("left");
        match w.name.as_str() {
            "codebox" => {
                has_code = 1;
                db.execute(
                    "INSERT INTO codebox VALUES(?,?,?,?,?,?,?,?,?,?)",
                    params![
                        id,
                        off,
                        just,
                        w.text(),
                        w.attr("syntax_highlighting").unwrap_or("plain-text"),
                        int(w.attr("frame_width")),
                        int(w.attr("frame_height")),
                        flag(w.attr("width_in_pixels")),
                        flag(w.attr("highlight_brackets")),
                        flag(w.attr("show_line_numbers")),
                    ],
                )
                .map_err(sql)?;
            }
            "table" => {
                has_table = 1;
                let mut t = Elem::new("table");
                for k in ["col_widths", "is_light"] {
                    if let Some(v) = w.attr(k) {
                        t.set_attr(k, v);
                    }
                }
                t.children = w
                    .children
                    .iter()
                    .filter(|c| matches!(c, Node::Elem(_)))
                    .cloned()
                    .collect();
                db.execute(
                    "INSERT INTO grid VALUES(?,?,?,?,?,?)",
                    params![
                        id,
                        off,
                        just,
                        xml::write(&t),
                        int(w.attr("col_min")),
                        int(w.attr("col_max")),
                    ],
                )
                .map_err(sql)?;
            }
            "encoded_png" => {
                has_image = 1;
                let anchor = w.attr("anchor").unwrap_or("");
                let mut link = w.attr("link").unwrap_or("").to_string();
                if !anchor.is_empty() && w.attr("state") == Some("coll") && link.is_empty() {
                    link = "state:coll".into();
                }
                let data: String = w.text().split_whitespace().collect();
                let png = if anchor.is_empty() {
                    B64.decode(data.as_bytes()).unwrap_or_default()
                } else {
                    Vec::new()
                };
                db.execute(
                    "INSERT INTO image VALUES(?,?,?,?,?,?,?,?)",
                    params![
                        id,
                        off,
                        just,
                        anchor,
                        png,
                        w.attr("filename").unwrap_or(""),
                        link,
                        int(w.attr("time")),
                    ],
                )
                .map_err(sql)?;
            }
            _ => {}
        }
    }
    if !rich {
        (has_code, has_table, has_image) = (0, 0, 0);
    }
    db.execute(
        "INSERT INTO node VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
        params![
            id,
            n.attr("name").unwrap_or(""),
            txt,
            syntax,
            n.attr("tags").unwrap_or(""),
            ro,
            rt,
            has_code,
            has_table,
            has_image,
            level,
            int(n.attr("ts_creation")),
            int(n.attr("ts_lastsave")),
        ],
    )
    .map_err(sql)?;
    let mut seq = 0;
    for c in n.elems().filter(|e| e.name == "node") {
        seq += 1;
        write_node(db, c, id, seq)?;
    }
    Ok(())
}

// ---------- protected (.ctz, .ctx) ----------

/// The document inside a protected archive: (file name, bytes).
pub fn unpack(bytes: &[u8], password: &str) -> Result<(String, Zeroizing<Vec<u8>>), Error> {
    let bad = |e: sevenz_rust2::Error| match e {
        sevenz_rust2::Error::PasswordRequired
        | sevenz_rust2::Error::MaybeBadPassword(_)
        | sevenz_rust2::Error::ChecksumVerificationFailed => Error::WrongPassword,
        e => other(format!("The archive cannot be read: {e}")),
    };
    let mut r =
        sevenz_rust2::ArchiveReader::new(Cursor::new(bytes), password.into()).map_err(bad)?;
    let mut found: Option<(String, Zeroizing<Vec<u8>>)> = None;
    r.for_each_entries(|entry, data| {
        if entry.is_directory() || found.is_some() {
            return Ok(true);
        }
        let mut out = Zeroizing::new(Vec::with_capacity(entry.size as usize));
        data.read_to_end(&mut out)?;
        found = Some((entry.name().to_string(), out));
        Ok(true)
    })
    .map_err(bad)?;
    let (name, data) = found.ok_or_else(|| other("The archive is empty."))?;
    // A wrong password can also decrypt to garbage that LZMA accepts.
    let lower = name.to_ascii_lowercase();
    let looks_right = if lower.ends_with(".ctb") {
        data.starts_with(b"SQLite format 3\0")
    } else {
        String::from_utf8_lossy(&data[..data.len().min(512)]).contains("<cherrytree")
    };
    if !looks_right {
        return Err(Error::WrongPassword);
    }
    Ok((name, data))
}

/// A protected archive holding one document, LZMA2 and AES-256 with the
/// file names encrypted too.
pub fn pack(name: &str, data: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    let mut w = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).map_err(other)?;
    w.set_content_methods(vec![
        AesEncoderOptions::new(password.into()).into(),
        Lzma2Options::from_level(5).into(),
    ]);
    w.set_encrypt_header(true);
    let mut entry = sevenz_rust2::ArchiveEntry::new_file(name);
    entry.has_last_modified_date = false;
    w.push_archive_entry(entry, Some(data)).map_err(other)?;
    Ok(w.finish().map_err(other)?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTD: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<cherrytree>
	<bookmarks list="2"/>
	<node name="Recipes" unique_id="1" prog_lang="custom-colors" tags="food" readonly="0" nosearch_me="0" nosearch_ch="1" custom_icon_id="3" is_bold="1" foreground="#ff8000" ts_creation="1796420400" ts_lastsave="1796420401">
		<rich_text>Soup is </rich_text><rich_text weight="heavy">hot</rich_text><rich_text>.
Second line</rich_text>
		<encoded_png char_offset="4" justification="left" link="webs https://example.com">iVBORw0KGgo=</encoded_png>
		<codebox char_offset="8" justification="left" frame_width="300" frame_height="80" width_in_pixels="1" syntax_highlighting="python" highlight_brackets="1" show_line_numbers="0">print("hi")</codebox>
		<table char_offset="9" justification="center" col_min="40" col_max="250" col_widths="0,0"><row><cell>a</cell><cell>b</cell></row><row><cell>H1</cell><cell>H2</cell></row></table>
		<node name="Bread" unique_id="2" prog_lang="sh" readonly="1">
			<rich_text>make bread &amp; eat</rich_text>
		</node>
	</node>
	<node name="Second" unique_id="5" prog_lang="custom-colors">
		<rich_text>x</rich_text>
	</node>
</cherrytree>
"##;

    #[test]
    fn ctb_round_trip() {
        let root = xml::parse(CTD).unwrap();
        let bytes = write_ctb(&root).unwrap();
        assert!(bytes.starts_with(b"SQLite format 3\0"));
        let back = read_ctb(&bytes).unwrap();
        assert_eq!(back.child("bookmarks").unwrap().attr("list"), Some("2"));
        let nodes: Vec<&Elem> = back.elems().filter(|e| e.name == "node").collect();
        assert_eq!(nodes.len(), 2);
        let r = nodes[0];
        assert_eq!(r.attr("name"), Some("Recipes"));
        assert_eq!(r.attr("tags"), Some("food"));
        assert_eq!(r.attr("custom_icon_id"), Some("3"));
        assert_eq!(r.attr("is_bold"), Some("1"));
        assert_eq!(r.attr("foreground"), Some("#ff8000"));
        assert_eq!(r.attr("nosearch_ch"), Some("1"));
        assert_eq!(r.attr("ts_lastsave"), Some("1796420401"));
        let rich: Vec<&Elem> = r.elems().filter(|e| e.name == "rich_text").collect();
        assert_eq!(rich.len(), 3);
        assert_eq!(rich[1].attr("weight"), Some("heavy"));
        assert_eq!(rich[2].text(), ".\nSecond line");
        let png = r.child("encoded_png").unwrap();
        assert_eq!(png.text(), "iVBORw0KGgo=");
        assert_eq!(png.attr("link"), Some("webs https://example.com"));
        let code = r.child("codebox").unwrap();
        assert_eq!(code.text(), "print(\"hi\")");
        assert_eq!(code.attr("syntax_highlighting"), Some("python"));
        let t = r.child("table").unwrap();
        assert_eq!(t.attr("justification"), Some("center"));
        assert_eq!(t.attr("col_widths"), Some("0,0"));
        assert_eq!(t.elems().filter(|e| e.name == "row").count(), 2);
        let bread = r.child("node").unwrap();
        assert_eq!(bread.attr("prog_lang"), Some("sh"));
        assert_eq!(bread.attr("readonly"), Some("1"));
        assert_eq!(bread.child_text("rich_text"), "make bread & eat");
        // Widgets come in offset order, child nodes after them.
        let names: Vec<&str> = r.elems().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "rich_text",
                "rich_text",
                "rich_text",
                "encoded_png",
                "codebox",
                "table",
                "node"
            ]
        );
        // And again: nothing lost the second time.
        assert_eq!(read_ctb(&write_ctb(&back).unwrap()).unwrap(), back);
    }

    #[test]
    fn protected_round_trip() {
        let a = pack("notes.ctd", CTD.as_bytes(), "s3cret").unwrap();
        let (name, data) = unpack(&a, "s3cret").unwrap();
        assert_eq!(name, "notes.ctd");
        assert_eq!(data.as_slice(), CTD.as_bytes());
        assert_eq!(unpack(&a, "nope").unwrap_err(), Error::WrongPassword);
        // The document is not readable in the archive.
        assert!(!a.windows(9).any(|w| w == b"cherrytre"));
    }
}

/// Files for CherryTree to open: the test document in all four formats.
/// FAST_CT_OUT=dir cargo test -p fast-notes ct_files -- --ignored
/// FAST_CT_IN=file FAST_CT_PW=pw prints a CherryTree file's tree.
#[cfg(test)]
mod interop {
    use crate::doc::{Kind, Notes};

    #[test]
    #[ignore]
    fn ct_files() {
        let Ok(dir) = std::env::var("FAST_CT_OUT") else {
            return;
        };
        let dir = std::path::Path::new(&dir);
        let src = std::fs::read(dir.join("in.ctd")).unwrap();
        for kind in Kind::CHERRYTREE {
            let mut n = Notes::open(&src, Kind::Ctd, None).unwrap();
            assert!(n.set_kind(kind, Some("pw")));
            n.set_inner_name("fast");
            std::fs::write(dir.join(format!("fast.{}", kind.ext())), n.save().unwrap()).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn ct_read() {
        let Ok(path) = std::env::var("FAST_CT_IN") else {
            return;
        };
        let path = std::path::Path::new(&path);
        let bytes = std::fs::read(path).unwrap();
        let ext = path.extension().unwrap().to_string_lossy();
        let kind = crate::doc::detect(&bytes, &ext).expect("a CherryTree file");
        let pw = std::env::var("FAST_CT_PW").ok();
        let n = Notes::open(&bytes, kind, pw.as_deref()).unwrap();
        eprintln!("{}", n.to_markdown("read"));
    }
}
