// SPDX-License-Identifier: AGPL-3.0-or-later
//! The commands: `check`, `parse`, `convert`.
//!
//! A command does the work and tells a [`Ui`] what happens; it never draws.
//! fastw.exe shows the events as windows, fast.exe in the console (see
//! fast-ui-model). What a command still needs (the target format, a file)
//! it asks with a form: a window shows every question, a console only the
//! required ones and only to a person.
//!
//! Exit codes: 0 done, 1 a negative answer (problems found, nothing
//! matched), 2 an error (bad arguments, a file that cannot be read,
//! cancelled).

use std::path::Path;

use fast_data::{Format, Value, json, markup, path, select};
use fast_text::{Encoding, Language, LineEnding};
use fast_ui_model::{Ask, FAIL, Kind, NO, OK, Ui, UiExt, Unit};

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

/// Why a command stopped early.
enum Stop {
    Error(String),
    Cancelled,
}

impl From<String> for Stop {
    fn from(s: String) -> Stop {
        Stop::Error(s)
    }
}

impl From<&str> for Stop {
    fn from(s: &str) -> Stop {
        Stop::Error(s.into())
    }
}

type Res<T> = Result<T, Stop>;

fn read(ui: &mut dyn Ui, file: &str) -> Res<Vec<u8>> {
    if file == "-" {
        return Ok(ui.read_input());
    }
    let p = fast_core::path::verbatim(&fast_core::path::absolute(Path::new(file)));
    let total = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    ui.progress(0, total, Unit::Bytes);
    let b = std::fs::read(&p).map_err(|e| format!("{file}: {e}"))?;
    ui.progress(b.len() as u64, total.max(b.len() as u64), Unit::Bytes);
    Ok(b)
}

fn write(ui: &mut dyn Ui, file: &str, data: &[u8]) -> Res<()> {
    let p = fast_core::path::absolute(Path::new(file));
    std::fs::write(fast_core::path::verbatim(&p), data).map_err(|e| format!("{file}: {e}"))?;
    ui.wrote(&p.display().to_string());
    Ok(())
}

fn ext_of(file: &str) -> String {
    Path::new(file)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn name_of(file: &str) -> String {
    if file == "-" {
        return "standard input".into();
    }
    Path::new(file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.to_string())
}

fn ask(
    id: &str,
    label: &str,
    flag: &str,
    kind: Kind,
    default: Option<String>,
    required: bool,
) -> Ask {
    Ask {
        id: id.into(),
        label: label.into(),
        flag: flag.into(),
        kind,
        default,
        required,
    }
}

/// One question; `Ok(None)`: not answered.
fn ask_one(ui: &mut dyn Ui, a: Ask) -> Res<Option<String>> {
    let answers = ui.form(vec![a]).ok_or(Stop::Cancelled)?;
    Ok(answers
        .into_iter()
        .next()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()))
}

/// The files of a command, asked for when none are named.
fn files_or_ask(ui: &mut dyn Ui, pos: &[String], usage: &str) -> Res<Vec<String>> {
    if !pos.is_empty() {
        return Ok(pos.to_vec());
    }
    let a = ask(
        "file",
        "File",
        "FILE",
        Kind::Path { save: false },
        None,
        true,
    );
    match ask_one(ui, a)? {
        Some(f) => Ok(vec![f]),
        None => Err(Stop::Error(usage.into())),
    }
}

/// Run a command; returns the exit code.
pub fn run(cmd: &str, args: &[String], ui: &mut dyn Ui) -> i32 {
    let r = match cmd {
        "check" => check(args, ui),
        "parse" => parse(args, ui),
        "convert" => convert(args, ui),
        _ => Err(Stop::Error(format!("unknown command {cmd}"))),
    };
    match r {
        Ok(code) => code,
        Err(Stop::Error(e)) => {
            ui.error(&format!("fast {cmd}: {e}"));
            FAIL
        }
        Err(Stop::Cancelled) => FAIL,
    }
}

/// Show a page of text (help, version) as data.
pub fn page(ui: &mut dyn Ui, title: &str, text: &str) -> i32 {
    ui.title(title);
    ui.data(text.as_bytes());
    OK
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

fn check(args: &[String], ui: &mut dyn Ui) -> Res<i32> {
    let a = Args::parse(args, &["--as"])?;
    if let Some(u) = a.unknown(&["--as", "--quiet", "-q"]) {
        return Err(format!("unknown option {u}").into());
    }
    let forced = match a.value("--as") {
        Some(n) => Some(Language::from_name(n).ok_or(format!("unknown language {n}"))?),
        None => None,
    };
    let files = files_or_ask(ui, &a.pos, "name the files to check: fast check FILE...")?;
    ui.title(&match files.as_slice() {
        [f] => format!("Check {}", name_of(f)),
        v => format!("Check {} files", v.len()),
    });
    let quiet = a.flag("--quiet") || a.flag("-q");
    let mut code = OK;
    let mut report = String::new();
    for file in &files {
        let label = if file == "-" {
            "<stdin>"
        } else {
            file.as_str()
        };
        let bytes = match read(ui, file) {
            Ok(b) => b,
            Err(Stop::Error(e)) => {
                ui.error(&e);
                code = FAIL;
                continue;
            }
            Err(s) => return Err(s),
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
    if !report.is_empty() {
        ui.data(report.as_bytes());
    }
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

fn parse(args: &[String], ui: &mut dyn Ui) -> Res<i32> {
    let a = Args::parse(args, &["--as"])?;
    if let Some(u) = a.unknown(&["--as", "--json", "--ascii-only", "--no-escape"]) {
        return Err(format!("unknown option {u}").into());
    }
    if a.pos.len() > 2 {
        return Err("too many arguments: put a QUERY with spaces in quotes".into());
    }
    let file = files_or_ask(
        ui,
        &a.pos[..a.pos.len().min(1)],
        "usage: fast parse FILE [QUERY]",
    )?
    .remove(0);
    let query = match a.pos.get(1) {
        Some(q) => Some(q.clone()),
        // Only a window asks: the console reads the whole document.
        None => ask_one(
            ui,
            ask(
                "query",
                "Path (a>b>0) or selector (div.item > a@href); empty: the whole document",
                "QUERY",
                Kind::Text,
                None,
                false,
            ),
        )?,
    };
    let query = query.as_deref();
    ui.title(&format!("Parse {}", name_of(&file)));
    let o = Show {
        json: a.flag("--json"),
        ascii: a.flag("--ascii-only"),
        raw: a.flag("--no-escape"),
    };
    let bytes = read(ui, &file)?;
    let text = text_of(&bytes).text;
    let format = format_of(&file, &text, a.value("--as"))?;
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
            let v = parse_value(&file, &text, f)?;
            lines.extend(
                path::query(&v, q.unwrap_or(""))
                    .into_iter()
                    .map(|x| show(x, &o)),
            );
        }
    }
    if lines.is_empty() {
        ui.error(&format!(
            "fast parse: nothing matches {}",
            query.unwrap_or("")
        ));
        return Ok(NO);
    }
    let mut s = lines.join("\n");
    s.push('\n');
    ui.data(s.as_bytes());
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

const ENCODINGS: [&str; 5] = ["utf-8", "utf-8-bom", "utf-16le", "cp1251", "cp1252"];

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
/// The answer that keeps the format and changes only encoding or line ends.
const SAME: &str = "same format";

/// What a file can become, best guess first.
fn targets(file: &str, bytes: &[u8]) -> Vec<String> {
    let ext = ext_of(file);
    if fast_hex::detect(bytes).is_some_and(|k| k.is_image()) {
        let mut v: Vec<String> = IMAGES.iter().map(|s| s.to_string()).collect();
        v.retain(|t| *t != ext);
        return v;
    }
    let mut v: Vec<String> = Vec::new();
    if matches!(ext.as_str(), "md" | "markdown") {
        v.push("html".into());
    }
    for f in ["yaml", "json", "toml", "xml"] {
        if f != ext && !(f == "yaml" && ext == "yml") {
            v.push(f.into());
        }
    }
    v.push(SAME.into());
    v
}

/// `name.json` → `name.yaml`, next to the file.
fn sibling(file: &str, to: &str) -> Option<String> {
    if file == "-" {
        return None;
    }
    let p = fast_core::path::absolute(Path::new(file));
    let ext = if to == SAME {
        ext_of(file)
    } else {
        to.to_string()
    };
    let mut out = p.with_extension(&ext);
    if out == p {
        let stem = p.file_stem()?.to_string_lossy().into_owned();
        out = p.with_file_name(format!("{stem}.converted.{ext}"));
    }
    Some(out.display().to_string())
}

fn convert(args: &[String], ui: &mut dyn Ui) -> Res<i32> {
    let a = Args::parse(
        args,
        &["--to", "--from", "-o", "--output", "--encoding", "--eol"],
    )?;
    if let Some(u) = a.unknown(&["--to", "--from", "-o", "--output", "--encoding", "--eol"]) {
        return Err(format!("unknown option {u}").into());
    }
    if a.pos.len() > 1 {
        return Err("usage: fast convert FILE --to FORMAT [-o OUT]".into());
    }
    let file = files_or_ask(ui, &a.pos, "usage: fast convert FILE --to FORMAT [-o OUT]")?.remove(0);
    let mut output = a.value("-o").or(a.value("--output")).map(String::from);
    let mut to = a
        .value("--to")
        .map(|t| t.trim_start_matches('.').to_ascii_lowercase())
        // From the output's name only when it names a format (not out.txt).
        .or_else(|| {
            output.as_deref().map(ext_of).filter(|e| {
                Format::from_name(e).is_some_and(|f| f != Format::Html)
                    || IMAGES.contains(&e.as_str())
                    || (matches!(e.as_str(), "html" | "htm")
                        && matches!(ext_of(&file).as_str(), "md" | "markdown"))
            })
        });
    let mut enc_name = a.value("--encoding").map(String::from);
    let mut eol_name = a.value("--eol").map(str::to_ascii_lowercase);
    ui.title(&format!("Convert {}", name_of(&file)));
    let bytes = read(ui, &file)?;
    let binary = fast_hex::detect(&bytes);

    // Nothing says what to make: ask. A window shows all of it; a console
    // asks a person only for the format.
    if to.is_none() && enc_name.is_none() && eol_name.is_none() {
        let choices = targets(&file, &bytes);
        let image = binary.is_some_and(|k| k.is_image());
        let mut asks = vec![ask(
            "to",
            "Convert to",
            "--to",
            Kind::Choice(choices.clone()),
            choices.first().cloned(),
            true,
        )];
        if !image {
            let mut enc = vec!["as is".to_string()];
            enc.extend(ENCODINGS.iter().map(|s| s.to_string()));
            asks.push(ask(
                "encoding",
                "Encoding",
                "--encoding",
                Kind::Choice(enc),
                None,
                false,
            ));
            asks.push(ask(
                "eol",
                "Line endings",
                "--eol",
                Kind::Choice(vec!["as is".into(), "crlf".into(), "lf".into()]),
                None,
                false,
            ));
        }
        let answers = ui.form(asks).ok_or(Stop::Cancelled)?;
        let given = |i: usize| {
            answers
                .get(i)
                .cloned()
                .flatten()
                .filter(|s| !s.is_empty() && s != "as is")
        };
        let Some(t) = given(0) else {
            return Err("say what to make: --to FORMAT, --encoding ENC or --eol crlf|lf".into());
        };
        to = (t != SAME).then_some(t);
        enc_name = given(1);
        eol_name = given(2);
    }
    let enc = match &enc_name {
        Some(n) => Some(encoding_named(n).ok_or(format!(
            "unknown encoding {n} (utf-8, utf-8-bom, utf-16le, cp1251, cp1252)"
        ))?),
        None => None,
    };
    let eol = match eol_name.as_deref() {
        Some("crlf") | Some("windows") => Some(LineEnding::CrLf),
        Some("lf") | Some("unix") => Some(LineEnding::Lf),
        Some(x) => return Err(format!("--eol is crlf or lf, not {x}").into()),
        None => None,
    };
    let is_image =
        binary.is_some_and(|k| k.is_image()) || to.as_deref().is_some_and(|t| IMAGES.contains(&t));

    // Where to put it: an image always needs a file; text goes to the
    // caller (stdout, the window) unless a file is named or chosen.
    if output.is_none() {
        let suggest = sibling(&file, to.as_deref().unwrap_or(SAME));
        let label = if is_image {
            "Save as"
        } else {
            "Save as (empty: show the result)"
        };
        let a = ask(
            "output",
            label,
            "-o",
            Kind::Path { save: true },
            suggest,
            is_image,
        );
        output = ask_one(ui, a)?;
    }

    // Images: fast Pro's image editor does the work.
    if is_image {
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
        write(ui, &output, &data)?;
        return Ok(OK);
    }
    if let Some(k) = binary {
        return Err(format!("{file} is a {}, not text", k.describe()).into());
    }
    let t = text_of(&bytes);
    let from_md = matches!(a.value("--from"), Some("md" | "markdown"))
        || matches!(ext_of(&file).as_str(), "md" | "markdown");
    // The converted text, with LF line breaks.
    let text: String = match to.as_deref() {
        Some("html" | "htm") if from_md => {
            let stem = Path::new(&file)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            markdown_html(&t.text, &stem)
        }
        Some(target) => {
            let to_format = Format::from_name(target).ok_or(format!(
                "cannot convert to {target}: json, yaml, toml, xml, or html from Markdown"
            ))?;
            let from = format_of(&file, &t.text, a.value("--from"))?;
            let v = parse_value(&file, &t.text, from)?;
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
        ui.warn(&format!(
            "fast convert: {lost} character(s) cannot be stored in {} and are written as \"?\"",
            encoding.label()
        ));
    }
    let data = fast_text::encode(&text.replace('\n', "\r\n"), encoding, line_ending);
    match output {
        Some(o) => write(ui, &o, &data)?,
        None => ui.data(&data),
    }
    Ok(if lost > 0 { NO } else { OK })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fast_ui_model::{Event, Level, Reply, Script};

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn temp(name: &str, body: &str) -> (std::path::PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("fast-commands-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        let s = p.display().to_string();
        (p, s)
    }

    #[test]
    fn convert_with_everything_named_asks_nothing() {
        let (_, f) = temp("a.json", r#"{"a": 1}"#);
        // A console answers an optional question with "not answered".
        let mut ui = Script::answering([Reply::Answers(vec![None])]);
        let code = run("convert", &args(&[&f, "--to", "yaml"]), &mut ui);
        assert_eq!(code, OK);
        assert_eq!(String::from_utf8(ui.output()).unwrap(), "a: 1\n");
        let forms: Vec<_> = ui
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Form(a) => Some(a.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(forms.len(), 1, "only where to save, optional");
        assert!(!forms[0][0].required);
        assert!(forms[0][0].default.as_deref().unwrap().ends_with("a.yaml"));
    }

    #[test]
    fn convert_asks_the_format_and_writes_the_chosen_file() {
        let (p, f) = temp("b.json", r#"{"b": [1, 2]}"#);
        let out = p.with_extension("toml");
        let mut ui = Script::answering([
            Reply::Answers(vec![Some("toml".into()), Some("as is".into()), None]),
            Reply::Answers(vec![Some(out.display().to_string())]),
        ]);
        assert_eq!(run("convert", &args(&[&f]), &mut ui), OK);
        assert!(std::fs::read_to_string(&out).unwrap().starts_with("b = ["));
        assert!(ui.events.iter().any(|e| matches!(e, Event::Wrote(_))));
        match &ui
            .events
            .iter()
            .find(|e| matches!(e, Event::Form(_)))
            .unwrap()
        {
            Event::Form(a) => {
                assert!(a[0].required);
                assert_eq!(a[0].flag, "--to");
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn convert_unanswered_format_is_an_error_and_cancel_stops() {
        let (_, f) = temp("c.json", "{}");
        let mut ui = Script::answering([Reply::Answers(vec![None, None, None])]);
        assert_eq!(run("convert", &args(&[&f]), &mut ui), FAIL);
        assert!(
            ui.lines()
                .iter()
                .any(|(l, t)| *l == Level::Error && t.contains("--to"))
        );
        let mut ui = Script::answering([Reply::Cancel]);
        assert_eq!(run("convert", &args(&[&f]), &mut ui), FAIL);
        assert!(ui.lines().is_empty(), "cancelling says nothing");
    }

    #[test]
    fn check_reports_as_data_and_reads_stdin_through_the_ui() {
        let mut ui = Script::answering([Reply::Input(br#"{"a": }"#.to_vec())]);
        assert_eq!(run("check", &args(&["-", "--as", "json"]), &mut ui), NO);
        let report = String::from_utf8(ui.output()).unwrap();
        assert!(report.starts_with("<stdin>: text"), "{report}");
        assert!(report.contains("1 problem"));
    }

    #[test]
    fn check_without_files_asks_for_one() {
        let mut ui = Script::answering([Reply::Answers(vec![None])]);
        assert_eq!(run("check", &[], &mut ui), FAIL);
        assert!(ui.lines()[0].1.contains("name the files"));
    }

    #[test]
    fn parse_takes_the_query_from_a_form_when_missing() {
        let (_, f) = temp("d.json", r#"{"x": {"y": "z"}}"#);
        let mut ui = Script::answering([Reply::Answers(vec![Some("x>y".into())])]);
        assert_eq!(run("parse", &args(&[&f]), &mut ui), OK);
        assert_eq!(ui.output(), b"z\n");
        let mut ui = Script::answering([Reply::Answers(vec![None])]);
        assert_eq!(run("parse", &args(&[&f, "x>q"]), &mut ui), NO);
    }
}
