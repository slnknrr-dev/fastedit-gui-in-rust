// SPDX-License-Identifier: AGPL-3.0-or-later
//! Commands without a window: `check`, `parse`, `convert`.
//!
//! Exit codes: 0 done, 1 a negative answer (problems found, nothing
//! matched), 2 an error (bad arguments, a file that cannot be read).

use std::io::{Read, Write};
use std::path::Path;

use fast_data::{Format, Value, json, markup, path, select};
use fast_text::{Encoding, Language, LineEnding};

const OK: i32 = 0;
const NO: i32 = 1;
const FAIL: i32 = 2;

/// Arguments: positionals and `--name value` / `--flag` options.
struct Args {
    pos: Vec<String>,
    opts: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(args: &[String], with_value: &[&str]) -> Result<Args, String> {
        let mut a = Args {
            pos: Vec::new(),
            opts: Vec::new(),
        };
        let mut it = args.iter();
        let mut only_pos = false;
        while let Some(x) = it.next() {
            if only_pos || x == "-" || !x.starts_with('-') {
                a.pos.push(x.clone());
            } else if x == "--" {
                only_pos = true;
            } else {
                let (name, inline) = match x.split_once('=') {
                    Some((n, v)) => (n.to_string(), Some(v.to_string())),
                    None => (x.clone(), None),
                };
                if with_value.contains(&name.as_str()) {
                    let v = match inline {
                        Some(v) => v,
                        None => it.next().cloned().ok_or(format!("{name} needs a value"))?,
                    };
                    a.opts.push((name, Some(v)));
                } else {
                    a.opts.push((name, inline));
                }
            }
        }
        Ok(a)
    }
    fn flag(&self, n: &str) -> bool {
        self.opts.iter().any(|(k, _)| k == n)
    }
    fn value(&self, n: &str) -> Option<&str> {
        self.opts
            .iter()
            .rev()
            .find(|(k, _)| k == n)
            .and_then(|(_, v)| v.as_deref())
    }
    fn unknown(&self, known: &[&str]) -> Option<&str> {
        self.opts
            .iter()
            .map(|(k, _)| k.as_str())
            .find(|k| !known.contains(k))
    }
}

fn read(file: &str) -> Result<Vec<u8>, String> {
    if file == "-" {
        let mut b = Vec::new();
        std::io::stdin()
            .read_to_end(&mut b)
            .map_err(|e| format!("standard input: {e}"))?;
        return Ok(b);
    }
    let p = fast_core::path::absolute(Path::new(file));
    std::fs::read(fast_core::path::verbatim(&p)).map_err(|e| format!("{file}: {e}"))
}

fn ext_of(file: &str) -> String {
    Path::new(file)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn out(s: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

fn err(s: &str) {
    let mut e = std::io::stderr().lock();
    let _ = writeln!(e, "{s}");
}

pub fn run(cmd: &str, args: &[String]) -> i32 {
    let r = match cmd {
        "check" => check(args),
        "parse" => parse(args),
        "convert" => convert(args),
        _ => Err(format!("unknown command {cmd}")),
    };
    match r {
        Ok(code) => code,
        Err(e) => {
            err(&format!("fast {cmd}: {e}"));
            FAIL
        }
    }
}

// ---------- check ----------

/// Text decoded for checking: LF line breaks, no BOM.
struct Text {
    text: String,
    encoding: Encoding,
    eol: Option<LineEnding>,
    mixed: bool,
    invalid_utf8: Option<usize>,
}

fn text_of(bytes: &[u8]) -> Text {
    let d = fast_text::decode(bytes);
    let raw = match d.encoding {
        Encoding::Utf8 => std::str::from_utf8(bytes).err().map(|e| e.valid_up_to()),
        _ => None,
    };
    let crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
    let lf = bytes.iter().filter(|&&b| b == b'\n').count() - crlf;
    let (crlf, lf) = if d.encoding == Encoding::Utf16Le {
        let t = d.text.replace("\r\n", "\n");
        (0, t.matches('\n').count())
    } else {
        (crlf, lf)
    };
    Text {
        text: d.text.replace("\r\n", "\n"),
        encoding: d.encoding,
        eol: (crlf + lf > 0).then_some(d.line_ending),
        mixed: crlf > 0 && lf > 0,
        invalid_utf8: raw,
    }
}

/// The language and how it was found.
fn language_of(
    file: &str,
    bytes: &[u8],
    text: &str,
    forced: Option<Language>,
) -> (Language, &'static str) {
    if let Some(l) = forced {
        return (l, "as asked");
    }
    let by_name = Language::from_path(Path::new(file));
    if by_name != Language::Plain || ext_of(file) == "txt" {
        return (by_name, "by name");
    }
    let head = &bytes[..bytes.len().min(512)];
    if let Some(l) = std::str::from_utf8(head)
        .ok()
        .and_then(|h| h.lines().next())
        .and_then(Language::from_first_line)
    {
        return (l, "by first line");
    }
    let t = text.trim_start();
    if (t.starts_with('{') || t.starts_with('[')) && json::parse(text).is_ok() {
        return (Language::Json, "parsed");
    }
    match fast_text::check::guess(text) {
        Language::Plain => (Language::Plain, "no language found"),
        l => (l, "guessed"),
    }
}

/// Problems of `text` in `lang`: a full parse for data, lexical otherwise.
fn problems(lang: Language, text: &str, lenient_json: bool) -> Vec<(usize, usize, String)> {
    let one = |e: fast_data::Error| vec![(e.line, e.col, e.message)];
    match lang {
        Language::Json => json::parse_with(text, lenient_json)
            .err()
            .map_or(vec![], one),
        Language::Yaml => fast_data::yamltoml::parse_yaml(text)
            .err()
            .map_or(vec![], one),
        Language::Toml => fast_data::yamltoml::parse_toml(text)
            .err()
            .map_or(vec![], one),
        Language::Xml => markup::parse_xml(text).err().map_or(vec![], one),
        _ => fast_text::check::lexical(lang, text, 100)
            .into_iter()
            .map(|i| (i.line, i.col, i.message))
            .collect(),
    }
}

fn check(args: &[String]) -> Result<i32, String> {
    let a = Args::parse(args, &["--as"])?;
    if let Some(u) = a.unknown(&["--as", "--quiet", "-q"]) {
        return Err(format!("unknown option {u}"));
    }
    if a.pos.is_empty() {
        return Err("name the files to check: fast check FILE...".into());
    }
    let forced = match a.value("--as") {
        Some(n) => Some(Language::from_name(n).ok_or(format!("unknown language {n}"))?),
        None => None,
    };
    let quiet = a.flag("--quiet") || a.flag("-q");
    let mut code = OK;
    let mut report = String::new();
    for file in &a.pos {
        let label = if file == "-" {
            "<stdin>"
        } else {
            file.as_str()
        };
        let bytes = match read(file) {
            Ok(b) => b,
            Err(e) => {
                err(&e);
                code = FAIL;
                continue;
            }
        };
        let mut found: Vec<String> = Vec::new();
        let summary;
        if bytes.is_empty() {
            summary = "empty".to_string();
        } else if let Some(kind) = fast_hex::detect(&bytes) {
            let (details, p) = fast_hex::info::inspect(kind, &bytes);
            summary = if details.is_empty() {
                kind.describe().to_string()
            } else {
                format!("{}, {details}", kind.describe())
            };
            found.extend(p.into_iter().map(|m| format!("{label}: {m}")));
        } else {
            let t = text_of(&bytes);
            let (lang, how) = language_of(file, &bytes, &t.text, forced);
            let mut parts = vec!["text".to_string(), t.encoding.label().to_string()];
            parts.push(match (t.eol, t.mixed) {
                (_, true) => "mixed line endings".into(),
                (Some(LineEnding::CrLf), _) => "CRLF".into(),
                (Some(LineEnding::Lf), _) => "LF".into(),
                (None, _) => "one line".into(),
            });
            parts.push(if lang == Language::Plain {
                format!("plain text ({how})")
            } else {
                format!("{} ({how})", lang.label())
            });
            summary = parts.join(", ");
            if let Some(at) = t.invalid_utf8 {
                found.push(format!(
                    "{label}: not valid UTF-8 at byte {at} (shown with replacement characters)"
                ));
            }
            if t.mixed {
                found.push(format!("{label}: CRLF and LF line endings are mixed"));
            }
            let lenient = matches!(ext_of(file).as_str(), "jsonc" | "json5")
                || Path::new(file).file_name().is_some_and(|n| {
                    [
                        "tsconfig.json",
                        "jsconfig.json",
                        "settings.json",
                        "launch.json",
                        "tasks.json",
                        "devcontainer.json",
                    ]
                    .contains(&n.to_string_lossy().to_ascii_lowercase().as_str())
                });
            for (l, c, m) in problems(lang, &t.text, lenient) {
                found.push(format!("{label}:{l}:{c}: {m}"));
            }
        }
        if !quiet {
            let verdict = match found.len() {
                0 => "OK".to_string(),
                1 => "1 problem".to_string(),
                n => format!("{n} problems"),
            };
            report.push_str(&format!("{label}: {summary} — {verdict}\n"));
        }
        for f in &found {
            report.push_str(&format!("  {f}\n"));
        }
        if !found.is_empty() && code == OK {
            code = NO;
        }
    }
    out(&report);
    Ok(code)
}

// ---------- parse ----------

struct Show {
    json: bool,
    ascii: bool,
    raw: bool,
}

fn show_str(s: &str, o: &Show) -> String {
    if o.raw {
        s.to_string()
    } else if o.ascii {
        json::quote(s, true)
    } else if o.json {
        json::quote(s, false)
    } else {
        s.to_string()
    }
}

fn show(v: &Value, o: &Show) -> String {
    match v {
        Value::Str(s) => show_str(s, o),
        v => json::write(
            v,
            &json::Style {
                pretty: true,
                ascii: o.ascii && !o.raw,
            },
        ),
    }
}

/// The data format of a file: by option, by name, then by content.
fn format_of(file: &str, text: &str, forced: Option<&str>) -> Result<Format, String> {
    if let Some(f) = forced {
        return Format::from_name(f)
            .ok_or(format!("unknown format {f} (json, yaml, toml, xml, html)"));
    }
    if let Some(f) = Format::from_name(&ext_of(file)) {
        return Ok(f);
    }
    let t = text.trim_start();
    let lower: String = t.chars().take(64).collect::<String>().to_ascii_lowercase();
    if (t.starts_with('{') || t.starts_with('[')) && json::parse_with(text, true).is_ok() {
        Ok(Format::Json)
    } else if lower.starts_with("<!doctype html") || lower.starts_with("<html") {
        Ok(Format::Html)
    } else if t.starts_with('<') {
        Ok(Format::Xml)
    } else {
        match fast_text::check::guess(text) {
            Language::Toml => Ok(Format::Toml),
            Language::Yaml => Ok(Format::Yaml),
            _ => Err("cannot tell the format: name it with --as json|yaml|toml|xml|html".into()),
        }
    }
}

fn parse_value(file: &str, text: &str, format: Format) -> Result<Value, String> {
    let lenient = matches!(ext_of(file).as_str(), "jsonc" | "json5");
    let r = match format {
        Format::Json => json::parse_with(text, lenient),
        f => fast_data::parse(text, f),
    };
    r.map_err(|e| format!("{file}:{e}"))
}

fn parse(args: &[String]) -> Result<i32, String> {
    let a = Args::parse(args, &["--as"])?;
    if let Some(u) = a.unknown(&["--as", "--json", "--ascii-only", "--no-escape"]) {
        return Err(format!("unknown option {u}"));
    }
    let (file, query) = match a.pos.as_slice() {
        [f] => (f.as_str(), None),
        [f, q] => (f.as_str(), Some(q.as_str())),
        [] => return Err("usage: fast parse FILE [QUERY]".into()),
        _ => return Err("too many arguments: put a QUERY with spaces in quotes".into()),
    };
    let o = Show {
        json: a.flag("--json"),
        ascii: a.flag("--ascii-only"),
        raw: a.flag("--no-escape"),
    };
    let bytes = read(file)?;
    let text = text_of(&bytes).text;
    let format = format_of(file, &text, a.value("--as"))?;
    let mut lines: Vec<String> = Vec::new();
    match (format, query) {
        (Format::Xml | Format::Html, Some(q)) => {
            let doc = if format == Format::Xml {
                markup::parse_xml(&text).map_err(|e| format!("{file}:{e}"))?
            } else {
                markup::parse_html(&text)
            };
            let sel = select::Selector::parse(q)?;
            let found = select::select(&doc, &sel, format == Format::Html);
            lines.extend(
                select::extract(&found, &sel.output)
                    .iter()
                    .map(|s| show_str(s, &o)),
            );
        }
        (f, q) => {
            let v = parse_value(file, &text, f)?;
            lines.extend(
                path::query(&v, q.unwrap_or(""))
                    .into_iter()
                    .map(|x| show(x, &o)),
            );
        }
    }
    if lines.is_empty() {
        err(&format!(
            "fast parse: nothing matches {}",
            query.unwrap_or("")
        ));
        return Ok(NO);
    }
    let mut s = lines.join("\n");
    s.push('\n');
    out(&s);
    Ok(OK)
}

// ---------- convert ----------

fn encoding_named(n: &str) -> Option<Encoding> {
    match n.to_ascii_lowercase().replace('_', "-").as_str() {
        "utf-8" | "utf8" => Some(Encoding::Utf8),
        "utf-8-bom" | "utf8-bom" | "utf-8bom" => Some(Encoding::Utf8Bom),
        "utf-16le" | "utf-16" | "utf16" | "utf16le" | "unicode" => Some(Encoding::Utf16Le),
        "cp1251" | "windows-1251" | "1251" => Some(Encoding::Windows1251),
        "cp1252" | "windows-1252" | "1252" | "latin1" => Some(Encoding::Windows1252),
        _ => None,
    }
}

/// Markdown as an HTML page, as the preview shows it.
fn markdown_html(md: &str, title: &str) -> String {
    use pulldown_cmark::{Options, Parser, html};
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let mut body = String::new();
    html::push_html(&mut body, Parser::new_ext(md, opts));
    let title = md
        .lines()
        .find_map(|l| l.strip_prefix("# "))
        .unwrap_or(title)
        .replace('&', "&amp;")
        .replace('<', "&lt;");
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n</head>\n<body>\n{body}</body>\n</html>\n"
    )
}

const IMAGES: [&str; 3] = ["png", "ico", "bmp"];

fn convert(args: &[String]) -> Result<i32, String> {
    let a = Args::parse(
        args,
        &["--to", "--from", "-o", "--output", "--encoding", "--eol"],
    )?;
    if let Some(u) = a.unknown(&["--to", "--from", "-o", "--output", "--encoding", "--eol"]) {
        return Err(format!("unknown option {u}"));
    }
    let [file] = a.pos.as_slice() else {
        return Err("usage: fast convert FILE --to FORMAT [-o OUT]".into());
    };
    let output = a.value("-o").or(a.value("--output"));
    let to = a
        .value("--to")
        .map(|t| t.trim_start_matches('.').to_ascii_lowercase())
        // From the output's name only when it names a format (not out.txt).
        .or_else(|| {
            output.map(ext_of).filter(|e| {
                Format::from_name(e).is_some_and(|f| f != Format::Html)
                    || IMAGES.contains(&e.as_str())
                    || (matches!(e.as_str(), "html" | "htm")
                        && matches!(ext_of(file).as_str(), "md" | "markdown"))
            })
        });
    let enc = match a.value("--encoding") {
        Some(n) => Some(encoding_named(n).ok_or(format!(
            "unknown encoding {n} (utf-8, utf-8-bom, utf-16le, cp1251, cp1252)"
        ))?),
        None => None,
    };
    let eol = match a.value("--eol").map(str::to_ascii_lowercase).as_deref() {
        Some("crlf") | Some("windows") => Some(LineEnding::CrLf),
        Some("lf") | Some("unix") => Some(LineEnding::Lf),
        Some(x) => return Err(format!("--eol is crlf or lf, not {x}")),
        None => None,
    };
    let bytes = read(file)?;
    let binary = fast_hex::detect(&bytes);

    // Images: fast Pro's image editor does the work.
    if binary.is_some_and(|k| k.is_image()) || to.as_deref().is_some_and(|t| IMAGES.contains(&t)) {
        let Some(to) = to.filter(|t| IMAGES.contains(&t.as_str())) else {
            return Err("images convert to png, ico or bmp: --to png".into());
        };
        let Some(f) = crate::ext::get().convert_image else {
            return Err("converting images is part of fast Pro".into());
        };
        let Some(output) = output else {
            return Err("an image needs an output file: -o FILE".into());
        };
        let data = f(&bytes, &to)?;
        std::fs::write(
            fast_core::path::verbatim(&fast_core::path::absolute(Path::new(output))),
            data,
        )
        .map_err(|e| format!("{output}: {e}"))?;
        return Ok(OK);
    }
    if let Some(k) = binary {
        return Err(format!("{file} is a {}, not text", k.describe()));
    }
    let t = text_of(&bytes);
    let from_md = matches!(a.value("--from"), Some("md" | "markdown"))
        || matches!(ext_of(file).as_str(), "md" | "markdown");
    // The converted text, with LF line breaks.
    let text: String = match to.as_deref() {
        Some("html" | "htm") if from_md => {
            let stem = Path::new(file)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            markdown_html(&t.text, &stem)
        }
        Some(target) => {
            let to_format = Format::from_name(target).ok_or(format!(
                "cannot convert to {target}: json, yaml, toml, xml, or html from Markdown"
            ))?;
            let from = format_of(file, &t.text, a.value("--from"))?;
            let v = parse_value(file, &t.text, from)?;
            fast_data::write(&v, to_format).map_err(|e| e.to_string())?
        }
        None if enc.is_some() || eol.is_some() => t.text.clone(),
        None => {
            return Err("say what to make: --to FORMAT, --encoding ENC or --eol crlf|lf".into());
        }
    };
    let encoding = enc.unwrap_or(if to.is_some() {
        Encoding::Utf8
    } else {
        t.encoding
    });
    let line_ending = eol.unwrap_or(if to.is_some() {
        LineEnding::Lf
    } else {
        t.eol.unwrap_or(LineEnding::CrLf)
    });
    let lost = fast_text::unencodable(&text, encoding);
    if lost > 0 {
        err(&format!(
            "fast convert: {lost} character(s) cannot be stored in {} and are written as \"?\"",
            encoding.label()
        ));
    }
    let data = fast_text::encode(&text.replace('\n', "\r\n"), encoding, line_ending);
    match output {
        Some(o) => std::fs::write(
            fast_core::path::verbatim(&fast_core::path::absolute(Path::new(o))),
            data,
        )
        .map_err(|e| format!("{o}: {e}"))?,
        None => {
            let mut so = std::io::stdout().lock();
            let _ = so.write_all(&data);
            let _ = so.flush();
        }
    }
    Ok(if lost > 0 { NO } else { OK })
}
