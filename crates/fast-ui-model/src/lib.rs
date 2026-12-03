// SPDX-License-Identifier: AGPL-3.0-or-later
//! What fast's commands show, said once for every way of showing it.
//!
//! A command (`convert`, `check`, `parse`) does its work and tells a [`Ui`]
//! what happens: a title, progress, the questions it needs answered, the
//! data it made, messages. It never draws anything itself. fastw.exe draws
//! these events as windows; fast.exe, the console program, draws the same
//! events in the console: progress and questions on stderr, data on stdout.
//!
//! fast.exe has no commands of its own. It starts `fastw.exe --embed`,
//! sends a [`Start`] and draws the [`Event`]s that come back, answering
//! the ones that ask (see [`Event::wants_reply`]). The wire format is a
//! frame per message: a little-endian `u32` length and the body.
//!
//! fast.exe learns what a fastw.exe is without running it: from the
//! [`Manifest`] in the `.fastapi` section of the executable.

use std::collections::VecDeque;
use std::io::{self, Read, Write};

/// The protocol version. A fast.exe speaks to a fastw.exe with the same one.
pub const API: u32 = 1;

/// Exit codes of every command.
pub const OK: i32 = 0;
/// A negative answer: problems found, nothing matched.
pub const NO: i32 = 1;
/// An error: bad arguments, a file that cannot be read, cancelled.
pub const FAIL: i32 = 2;

/// The section of fastw.exe that holds its [`Manifest`].
pub const SECTION: &str = ".fastapi";
/// The first bytes of the manifest text.
pub const MANIFEST_MAGIC: &str = "FASTAPI;";

/// The hidden first argument that makes fastw.exe serve fast.exe.
pub const EMBED: &str = "--embed";
/// fast.exe waits until the window closes (`git config core.editor "fast --wait"`).
pub const WAIT: &str = "--wait";
pub const HELP_FLAGS: [&str; 3] = ["-h", "--help", "/?"];
pub const VERSION_FLAGS: [&str; 2] = ["-V", "--version"];

/// Put the manifest of a fastw.exe into its `.fastapi` section. Use once,
/// in the binary crate: `fast_ui_model::manifest_section!("community", "check,parse,convert");`,
/// and touch `FAST_API` from `main` (`std::hint::black_box(&FAST_API);`):
/// the GNU linker drops a section nothing refers to, `#[used]` or not.
#[macro_export]
macro_rules! manifest_section {
    ($edition:literal, $commands:literal) => {
        const __FAST_API_TEXT: &str = concat!(
            "FASTAPI;api=1;edition=",
            $edition,
            ";version=",
            env!("CARGO_PKG_VERSION"),
            ";commands=",
            $commands,
            ";\n"
        );
        #[used]
        #[unsafe(link_section = ".fastapi")]
        pub static FAST_API: [u8; __FAST_API_TEXT.len()] = {
            let b = __FAST_API_TEXT.as_bytes();
            let mut a = [0u8; __FAST_API_TEXT.len()];
            let mut i = 0;
            while i < b.len() {
                a[i] = b[i];
                i += 1;
            }
            a
        };
    };
}

/// What a fastw.exe says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub api: u32,
    pub edition: String,
    pub version: String,
    pub commands: Vec<String>,
}

impl Manifest {
    /// Parse the manifest text (`FASTAPI;api=1;edition=…;version=…;commands=a,b;`).
    pub fn parse(text: &str) -> Option<Manifest> {
        let rest = text.strip_prefix(MANIFEST_MAGIC)?;
        let mut m = Manifest {
            api: 0,
            edition: String::new(),
            version: String::new(),
            commands: Vec::new(),
        };
        for part in rest.trim_end_matches(['\n', '\0']).split(';') {
            let Some((k, v)) = part.split_once('=') else {
                continue;
            };
            match k {
                "api" => m.api = v.parse().ok()?,
                "edition" => m.edition = v.to_string(),
                "version" => m.version = v.to_string(),
                "commands" => {
                    m.commands = v
                        .split(',')
                        .filter(|c| !c.is_empty())
                        .map(String::from)
                        .collect()
                }
                _ => {}
            }
        }
        (m.api > 0).then_some(m)
    }

    /// Find the manifest in the bytes of a section (padded with zeros).
    pub fn find(section: &[u8]) -> Option<Manifest> {
        let at = section
            .windows(MANIFEST_MAGIC.len())
            .position(|w| w == MANIFEST_MAGIC.as_bytes())?;
        let tail = &section[at..];
        let end = tail
            .iter()
            .position(|&b| b == b'\n' || b == 0)
            .unwrap_or(tail.len());
        Manifest::parse(std::str::from_utf8(&tail[..end]).ok()?)
    }
}

// ---------- vocabulary ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Bytes,
    Items,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// A file: one to read, or (`save`) one to write.
    Path {
        save: bool,
    },
    /// One of these values.
    Choice(Vec<String>),
}

/// One question of a [`Event::Form`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The answer's key for the command.
    pub id: String,
    /// What a person reads: "Convert to".
    pub label: String,
    /// The option that answers it on the command line: "--to".
    pub flag: String,
    pub kind: Kind,
    pub default: Option<String>,
    /// A console asks only required questions, and only a person (a
    /// terminal on both ends); a window shows every question.
    pub required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// What the command does: "Convert notes.json".
    Title(String),
    /// `total` 0: unknown.
    Progress { done: u64, total: u64, unit: Unit },
    /// Questions; the reply is [`Reply::Answers`] in the same order, `None`
    /// for "not answered" (the command decides), or [`Reply::Cancel`].
    Form(Vec<Ask>),
    /// A yes/no question; the reply is [`Reply::Yes`] or [`Reply::Cancel`].
    Confirm { text: String, default: bool },
    /// The command reads its input from the caller (`-` for a file); the
    /// reply is [`Reply::Input`].
    ReadInput,
    /// What the command made: the console writes it to stdout as it is.
    Data(Vec<u8>),
    /// A message for a person: stderr in the console.
    Line(Level, String),
    /// A file was written.
    Wrote(String),
    /// The command finished with this exit code (sent by the channel).
    Exit(i32),
    /// An event this side does not know; `fallback` is how to show it as text.
    Unknown { tag: u8, fallback: Option<String> },
}

impl Event {
    pub fn wants_reply(&self) -> bool {
        matches!(
            self,
            Event::Form(_) | Event::Confirm { .. } | Event::ReadInput
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// For events that ask nothing.
    Ack,
    Answers(Vec<Option<String>>),
    Yes(bool),
    Input(Vec<u8>),
    Cancel,
}

/// What fast.exe asks fastw.exe to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub api: u32,
    /// The profile from fast.exe's own name: fast, slow, fnote, fcode, fcalc.
    pub profile: String,
    /// The command line after the program name.
    pub args: Vec<String>,
}

/// Something that shows events: a window, the console, a channel, a test.
pub trait Ui {
    fn send(&mut self, e: Event) -> Reply;
}

/// The calls a command makes.
pub trait UiExt: Ui {
    fn title(&mut self, t: &str) {
        self.send(Event::Title(t.into()));
    }
    fn progress(&mut self, done: u64, total: u64, unit: Unit) {
        self.send(Event::Progress { done, total, unit });
    }
    /// `None`: cancelled.
    fn form(&mut self, asks: Vec<Ask>) -> Option<Vec<Option<String>>> {
        let n = asks.len();
        match self.send(Event::Form(asks)) {
            Reply::Answers(mut a) => {
                a.resize(n, None);
                Some(a)
            }
            Reply::Cancel => None,
            _ => Some(vec![None; n]),
        }
    }
    /// `None`: cancelled.
    fn confirm(&mut self, text: &str, default: bool) -> Option<bool> {
        match self.send(Event::Confirm {
            text: text.into(),
            default,
        }) {
            Reply::Yes(y) => Some(y),
            Reply::Cancel => None,
            _ => Some(default),
        }
    }
    fn read_input(&mut self) -> Vec<u8> {
        match self.send(Event::ReadInput) {
            Reply::Input(b) => b,
            _ => Vec::new(),
        }
    }
    fn data(&mut self, bytes: &[u8]) {
        self.send(Event::Data(bytes.to_vec()));
    }
    fn info(&mut self, t: &str) {
        self.send(Event::Line(Level::Info, t.into()));
    }
    fn warn(&mut self, t: &str) {
        self.send(Event::Line(Level::Warn, t.into()));
    }
    fn error(&mut self, t: &str) {
        self.send(Event::Line(Level::Error, t.into()));
    }
    fn wrote(&mut self, path: &str) {
        self.send(Event::Wrote(path.into()));
    }
}

impl<T: Ui + ?Sized> UiExt for T {}

/// A [`Ui`] for tests: records events and answers from a script.
#[derive(Default)]
pub struct Script {
    pub events: Vec<Event>,
    pub replies: VecDeque<Reply>,
}

impl Script {
    pub fn answering(replies: impl IntoIterator<Item = Reply>) -> Script {
        Script {
            events: Vec::new(),
            replies: replies.into_iter().collect(),
        }
    }
    /// All data events, joined.
    pub fn output(&self) -> Vec<u8> {
        self.events
            .iter()
            .filter_map(|e| match e {
                Event::Data(d) => Some(d.as_slice()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .concat()
    }
    pub fn lines(&self) -> Vec<(Level, String)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                Event::Line(l, t) => Some((*l, t.clone())),
                _ => None,
            })
            .collect()
    }
}

impl Ui for Script {
    fn send(&mut self, e: Event) -> Reply {
        let asks = e.wants_reply();
        self.events.push(e);
        if asks {
            self.replies.pop_front().unwrap_or(Reply::Ack)
        } else {
            Reply::Ack
        }
    }
}

// ---------- wire ----------

const T_START: u8 = 0x01;
const T_TITLE: u8 = 0x10;
const T_PROGRESS: u8 = 0x11;
const T_FORM: u8 = 0x12;
const T_CONFIRM: u8 = 0x13;
const T_READ_INPUT: u8 = 0x14;
const T_DATA: u8 = 0x15;
const T_LINE: u8 = 0x16;
const T_WROTE: u8 = 0x17;
const T_EXIT: u8 = 0x1f;
/// Event tags from here up start with a text fallback, so an older
/// fast.exe can still show them.
pub const T_OPTIONAL: u8 = 0x80;
const R_ACK: u8 = 0x40;
const R_ANSWERS: u8 = 0x41;
const R_YES: u8 = 0x42;
const R_INPUT: u8 = 0x43;
const R_CANCEL: u8 = 0x44;
const START_MAGIC: &[u8] = b"FASTUI";
/// The largest frame either side accepts.
pub const MAX_FRAME: usize = 1 << 30;

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
        self
    }
    fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }
    fn opt(&mut self, s: Option<&str>) -> &mut Self {
        match s {
            Some(s) => self.u8(1).str(s),
            None => self.u8(0),
        }
    }
}

struct R<'a> {
    b: &'a [u8],
    at: usize,
}

type Res<T> = Result<T, String>;

impl R<'_> {
    fn take(&mut self, n: usize) -> Res<&[u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len());
        let end = end.ok_or("message is cut short")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Res<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> Res<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn str(&mut self) -> Res<String> {
        String::from_utf8(self.bytes()?).map_err(|_| "text is not UTF-8".into())
    }
    fn opt(&mut self) -> Res<Option<String>> {
        Ok(match self.u8()? {
            0 => None,
            _ => Some(self.str()?),
        })
    }
}

impl Start {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        w.u8(T_START);
        w.0.extend_from_slice(START_MAGIC);
        w.u32(self.api)
            .str(&self.profile)
            .u32(self.args.len() as u32);
        for a in &self.args {
            w.str(a);
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> Res<Start> {
        let mut r = R { b, at: 0 };
        if r.u8()? != T_START || r.take(START_MAGIC.len())? != START_MAGIC {
            return Err("not a start message".into());
        }
        let api = r.u32()?;
        let profile = r.str()?;
        let n = r.u32()? as usize;
        let mut args = Vec::with_capacity(n.min(4096));
        for _ in 0..n {
            args.push(r.str()?);
        }
        Ok(Start { api, profile, args })
    }
}

impl Event {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Event::Title(t) => {
                w.u8(T_TITLE).str(t);
            }
            Event::Progress { done, total, unit } => {
                w.u8(T_PROGRESS).u64(*done).u64(*total).u8(match unit {
                    Unit::Bytes => 0,
                    Unit::Items => 1,
                });
            }
            Event::Form(asks) => {
                w.u8(T_FORM).u32(asks.len() as u32);
                for a in asks {
                    w.str(&a.id).str(&a.label).str(&a.flag);
                    match &a.kind {
                        Kind::Text => {
                            w.u8(0);
                        }
                        Kind::Path { save } => {
                            w.u8(1).u8(*save as u8);
                        }
                        Kind::Choice(v) => {
                            w.u8(2).u32(v.len() as u32);
                            for c in v {
                                w.str(c);
                            }
                        }
                    }
                    w.opt(a.default.as_deref()).u8(a.required as u8);
                }
            }
            Event::Confirm { text, default } => {
                w.u8(T_CONFIRM).str(text).u8(*default as u8);
            }
            Event::ReadInput => {
                w.u8(T_READ_INPUT);
            }
            Event::Data(d) => {
                w.u8(T_DATA).bytes(d);
            }
            Event::Line(l, t) => {
                w.u8(T_LINE)
                    .u8(match l {
                        Level::Info => 0,
                        Level::Warn => 1,
                        Level::Error => 2,
                    })
                    .str(t);
            }
            Event::Wrote(p) => {
                w.u8(T_WROTE).str(p);
            }
            Event::Exit(c) => {
                w.u8(T_EXIT).u32(*c as u32);
            }
            Event::Unknown { tag, fallback } => {
                w.u8(*tag);
                if *tag >= T_OPTIONAL {
                    w.opt(fallback.as_deref());
                }
            }
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> Res<Event> {
        let mut r = R { b, at: 0 };
        let tag = r.u8()?;
        Ok(match tag {
            T_TITLE => Event::Title(r.str()?),
            T_PROGRESS => Event::Progress {
                done: r.u64()?,
                total: r.u64()?,
                unit: if r.u8()? == 1 {
                    Unit::Items
                } else {
                    Unit::Bytes
                },
            },
            T_FORM => {
                let n = r.u32()? as usize;
                let mut asks = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    let id = r.str()?;
                    let label = r.str()?;
                    let flag = r.str()?;
                    let kind = match r.u8()? {
                        1 => Kind::Path { save: r.u8()? != 0 },
                        2 => {
                            let k = r.u32()? as usize;
                            let mut v = Vec::with_capacity(k.min(256));
                            for _ in 0..k {
                                v.push(r.str()?);
                            }
                            Kind::Choice(v)
                        }
                        _ => Kind::Text,
                    };
                    let default = r.opt()?;
                    let required = r.u8()? != 0;
                    asks.push(Ask {
                        id,
                        label,
                        flag,
                        kind,
                        default,
                        required,
                    });
                }
                Event::Form(asks)
            }
            T_CONFIRM => Event::Confirm {
                text: r.str()?,
                default: r.u8()? != 0,
            },
            T_READ_INPUT => Event::ReadInput,
            T_DATA => Event::Data(r.bytes()?),
            T_LINE => {
                let l = match r.u8()? {
                    1 => Level::Warn,
                    2 => Level::Error,
                    _ => Level::Info,
                };
                Event::Line(l, r.str()?)
            }
            T_WROTE => Event::Wrote(r.str()?),
            T_EXIT => Event::Exit(r.u32()? as i32),
            t if t >= T_OPTIONAL => Event::Unknown {
                tag: t,
                fallback: r.opt()?,
            },
            t => return Err(format!("unknown message {t:#04x}")),
        })
    }
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Reply::Ack => {
                w.u8(R_ACK);
            }
            Reply::Answers(a) => {
                w.u8(R_ANSWERS).u32(a.len() as u32);
                for x in a {
                    w.opt(x.as_deref());
                }
            }
            Reply::Yes(y) => {
                w.u8(R_YES).u8(*y as u8);
            }
            Reply::Input(b) => {
                w.u8(R_INPUT).bytes(b);
            }
            Reply::Cancel => {
                w.u8(R_CANCEL);
            }
        }
        w.0
    }

    pub fn decode(b: &[u8]) -> Res<Reply> {
        let mut r = R { b, at: 0 };
        Ok(match r.u8()? {
            R_ACK => Reply::Ack,
            R_ANSWERS => {
                let n = r.u32()? as usize;
                let mut a = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    a.push(r.opt()?);
                }
                Reply::Answers(a)
            }
            R_YES => Reply::Yes(r.u8()? != 0),
            R_INPUT => Reply::Input(r.bytes()?),
            R_CANCEL => Reply::Cancel,
            t => return Err(format!("unknown reply {t:#04x}")),
        })
    }
}

/// Write one frame.
pub fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    w.write_all(&(body.len() as u32).to_le_bytes())?;
    w.write_all(body)?;
    w.flush()
}

/// Read one frame; `None` at the end of the stream.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

/// The [`Ui`] fastw.exe uses when it serves fast.exe: every event goes down
/// the channel; the ones that ask wait for the reply.
pub struct Channel<R: Read, W: Write> {
    pub input: R,
    pub output: W,
    /// Set when the other side is gone; then every send is ignored.
    pub broken: bool,
}

impl<R: Read, W: Write> Ui for Channel<R, W> {
    fn send(&mut self, e: Event) -> Reply {
        if self.broken {
            return Reply::Cancel;
        }
        let asks = e.wants_reply();
        if write_frame(&mut self.output, &e.encode()).is_err() {
            self.broken = true;
            return Reply::Cancel;
        }
        if !asks {
            return Reply::Ack;
        }
        match read_frame(&mut self.input) {
            Ok(Some(b)) => Reply::decode(&b).unwrap_or(Reply::Cancel),
            _ => {
                self.broken = true;
                Reply::Cancel
            }
        }
    }
}

/// Show events as plain text, for a side that has nothing better: the
/// console's fallback and the window's log.
pub fn as_text(e: &Event) -> Option<String> {
    match e {
        Event::Title(t) => Some(t.clone()),
        Event::Line(Level::Info, t) => Some(t.clone()),
        Event::Line(Level::Warn, t) => Some(format!("warning: {t}")),
        Event::Line(Level::Error, t) => Some(format!("error: {t}")),
        Event::Wrote(p) => Some(format!("wrote {p}")),
        Event::Unknown { fallback, .. } => fallback.clone(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(e: Event) {
        assert_eq!(Event::decode(&e.encode()).unwrap(), e);
    }

    #[test]
    fn events_survive_the_wire() {
        round(Event::Title("Convert a.json".into()));
        round(Event::Progress {
            done: 5,
            total: 9,
            unit: Unit::Bytes,
        });
        round(Event::Form(vec![
            Ask {
                id: "to".into(),
                label: "Convert to".into(),
                flag: "--to".into(),
                kind: Kind::Choice(vec!["json".into(), "yaml".into()]),
                default: Some("yaml".into()),
                required: true,
            },
            Ask {
                id: "out".into(),
                label: "Save as".into(),
                flag: "-o".into(),
                kind: Kind::Path { save: true },
                default: None,
                required: false,
            },
        ]));
        round(Event::Confirm {
            text: "Replace?".into(),
            default: false,
        });
        round(Event::ReadInput);
        round(Event::Data(vec![0, 1, 2, 255]));
        round(Event::Line(Level::Warn, "ü".into()));
        round(Event::Wrote(r"C:\a b\c.yaml".into()));
        round(Event::Exit(2));
    }

    #[test]
    fn replies_and_start_survive_the_wire() {
        for r in [
            Reply::Ack,
            Reply::Answers(vec![Some("yaml".into()), None]),
            Reply::Yes(true),
            Reply::Input(b"{}".to_vec()),
            Reply::Cancel,
        ] {
            assert_eq!(Reply::decode(&r.encode()).unwrap(), r);
        }
        let s = Start {
            api: API,
            profile: "fcode".into(),
            args: vec!["convert".into(), "a b.json".into(), "--to".into()],
        };
        assert_eq!(Start::decode(&s.encode()).unwrap(), s);
        assert!(Start::decode(&Event::ReadInput.encode()).is_err());
    }

    #[test]
    fn a_newer_optional_event_keeps_its_text() {
        let mut b = vec![0x90, 1];
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(b"note");
        let e = Event::decode(&b).unwrap();
        assert_eq!(as_text(&e).as_deref(), Some("note"));
        assert!(Event::decode(&[0x30]).is_err());
        assert!(Event::decode(&[T_TITLE, 9, 0, 0, 0, b'a']).is_err());
    }

    #[test]
    fn frames_and_channel() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"abc").unwrap();
        write_frame(&mut buf, b"").unwrap();
        let mut r = buf.as_slice();
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"abc");
        assert_eq!(read_frame(&mut r).unwrap().unwrap(), b"");
        assert!(read_frame(&mut r).unwrap().is_none());

        let mut replies = Vec::new();
        write_frame(&mut replies, &Reply::Yes(true).encode()).unwrap();
        let mut ch = Channel {
            input: replies.as_slice(),
            output: Vec::new(),
            broken: false,
        };
        ch.info("hi");
        assert_eq!(ch.confirm("ok?", false), Some(true));
        assert_eq!(ch.confirm("again?", false), None, "no reply left");
        assert!(ch.broken);
        let mut out = ch.output.as_slice();
        let first = read_frame(&mut out).unwrap().unwrap();
        assert_eq!(
            Event::decode(&first).unwrap(),
            Event::Line(Level::Info, "hi".into())
        );
    }

    #[test]
    fn manifest() {
        let m = Manifest::parse("FASTAPI;api=1;edition=pro;version=0.2.0;commands=check,parse;\n")
            .unwrap();
        assert_eq!(m.api, 1);
        assert_eq!(m.edition, "pro");
        assert_eq!(m.commands, ["check", "parse"]);
        let mut section = vec![0u8; 16];
        section.extend_from_slice(b"FASTAPI;api=1;edition=community;version=1;commands=convert;\n");
        section.extend_from_slice(&[0; 20]);
        assert_eq!(Manifest::find(&section).unwrap().commands, ["convert"]);
        assert!(Manifest::parse("FASTAPI;edition=x;").is_none());
        assert!(Manifest::find(b"nothing here").is_none());
    }

    #[test]
    fn script_answers_in_order() {
        let mut s = Script::answering([Reply::Answers(vec![Some("x".into())])]);
        s.title("t");
        let a = s.form(vec![Ask {
            id: "a".into(),
            label: "A".into(),
            flag: "--a".into(),
            kind: Kind::Text,
            default: None,
            required: true,
        }]);
        assert_eq!(a, Some(vec![Some("x".into())]));
        s.data(b"1");
        s.data(b"2");
        assert_eq!(s.output(), b"12");
    }
}
