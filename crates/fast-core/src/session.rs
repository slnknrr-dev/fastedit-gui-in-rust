// SPDX-License-Identifier: AGPL-3.0-or-later
//! The documents of a window, handed to a new process of fast: File →
//! Restart as Administrator writes them to a file, the new window opens them
//! (`--restore-session FILE`) and deletes the file.

use std::path::{Path, PathBuf};

use crate::Settings;

const MAGIC: &str = "fast-session 1";

/// One document (a tab).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doc {
    pub path: Option<PathBuf>,
    /// The text to show instead of the file: unsaved changes, or a new
    /// document. `None`: open the file as it is on disk.
    pub text: Option<String>,
    /// The text differs from the file.
    pub dirty: bool,
    /// "utf-8", "utf-8-bom", "utf-16le", "cp1251", "cp1252".
    pub encoding: String,
    /// "crlf" or "lf".
    pub eol: String,
    pub hex: bool,
    pub md: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// Index of the active document in `docs`.
    pub active: usize,
    pub docs: Vec<Doc>,
}

impl Session {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = format!("{MAGIC}\nactive {}\n", self.active);
        for d in &self.docs {
            out.push_str("doc\n");
            if let Some(p) = &d.path {
                out.push_str(&format!("path {}\n", p.display()));
            }
            out.push_str(&format!("encoding {}\neol {}\n", d.encoding, d.eol));
            let flags: Vec<&str> = [(d.dirty, "dirty"), (d.hex, "hex"), (d.md, "md")]
                .into_iter()
                .filter_map(|(on, n)| on.then_some(n))
                .collect();
            if !flags.is_empty() {
                out.push_str(&format!("flags {}\n", flags.join(" ")));
            }
            if let Some(t) = &d.text {
                out.push_str(&format!("text {}\n{t}\n", t.len()));
            }
            out.push_str("end\n");
        }
        out.into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Session, String> {
        let bad = |what: &str| format!("not a fast session: {what}");
        let s = std::str::from_utf8(bytes).map_err(|_| bad("not UTF-8"))?;
        let mut rest = s.strip_prefix(MAGIC).ok_or_else(|| bad("no header"))?;
        let mut session = Session::default();
        let mut doc: Option<Doc> = None;
        loop {
            rest = rest.strip_prefix('\n').unwrap_or(rest);
            if rest.is_empty() {
                break;
            }
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            rest = after;
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match (key, doc.as_mut()) {
                ("active", None) => {
                    session.active = value.parse().map_err(|_| bad("active"))?;
                }
                ("doc", None) => doc = Some(Doc::default()),
                ("end", Some(_)) => session.docs.extend(doc.take()),
                ("path", Some(d)) => d.path = Some(PathBuf::from(value)),
                ("encoding", Some(d)) => d.encoding = value.to_string(),
                ("eol", Some(d)) => d.eol = value.to_string(),
                ("flags", Some(d)) => {
                    for f in value.split(' ') {
                        match f {
                            "dirty" => d.dirty = true,
                            "hex" => d.hex = true,
                            "md" => d.md = true,
                            _ => {}
                        }
                    }
                }
                ("text", Some(d)) => {
                    let n: usize = value.parse().map_err(|_| bad("text length"))?;
                    let t = rest.get(..n).ok_or_else(|| bad("text cut short"))?;
                    d.text = Some(t.to_string());
                    rest = &rest[n..];
                }
                _ => return Err(bad(line)),
            }
        }
        if doc.is_some() {
            return Err(bad("cut short"));
        }
        Ok(session)
    }
}

/// One argument as `CommandLineToArgvW` and Rust read it back.
pub fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
                out.push(c);
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

/// The parameters of the program that takes over: the same profile and
/// settings, and the session file.
pub fn restart_parameters(s: &Settings, session: &Path) -> String {
    let mut args = vec!["--profile".to_string(), s.profile.name().to_string()];
    args.extend(crate::persist::options(s));
    args.push("--restore-session".into());
    args.push(session.display().to_string());
    args.iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Profile;

    #[test]
    fn round_trip() {
        let s = Session {
            active: 1,
            docs: vec![
                Doc {
                    path: Some(PathBuf::from(r"C:\Windows\System32\drivers\etc\hosts")),
                    text: Some("127.0.0.1 a\r\nend\ntext 3\n\n".into()),
                    dirty: true,
                    encoding: "utf-8".into(),
                    eol: "crlf".into(),
                    ..Doc::default()
                },
                Doc {
                    path: Some(PathBuf::from(r"D:\x\y.md")),
                    encoding: "utf-8".into(),
                    eol: "lf".into(),
                    md: true,
                    ..Doc::default()
                },
                Doc {
                    text: Some("новый ✓".into()),
                    dirty: true,
                    encoding: "cp1251".into(),
                    eol: "crlf".into(),
                    hex: true,
                    ..Doc::default()
                },
            ],
        };
        assert_eq!(Session::decode(&s.encode()), Ok(s));
    }

    #[test]
    fn rejects_other_files() {
        assert!(Session::decode(b"hello").is_err());
        assert!(Session::decode(b"fast-session 1\ndoc\ntext 99\nab\n").is_err());
        assert!(Session::decode(b"fast-session 1\ndoc\npath x\n").is_err());
        assert!(Session::decode(b"fast-session 1\nrm -rf\n").is_err());
        assert_eq!(Session::decode(b"fast-session 1\n"), Ok(Session::default()));
    }

    #[test]
    fn arguments_survive_the_command_line() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(r#"a\"b c"#), r#""a\\\"b c""#);
    }

    #[test]
    fn restart_keeps_profile_and_settings() {
        let mut s = Settings::for_profile(Profile::Fast);
        s.tabs = true;
        s.font = crate::FontSpec::parse("Cascadia Mono:12").unwrap();
        assert_eq!(
            restart_parameters(&s, Path::new(r"C:\Temp dir\s.txt")),
            r#"--profile fast --font "Cascadia Mono:12" --enable-tabs --restore-session "C:\Temp dir\s.txt""#
        );
    }
}
