// SPDX-License-Identifier: AGPL-3.0-or-later
//! Profiles, settings and the command line of fast.
//!
//! Settings are resolved in this order, later wins:
//! defaults < profile < config file (slow only) < environment < options.

use std::path::PathBuf;

pub mod icon;
pub mod path;
mod persist;
mod programs;
pub mod session;

pub use persist::{command_line, look_pairs, update_config};
pub use programs::{program, secure, set_secure};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Behaviour chosen by the executable name: copy or rename the binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// Plain editor, one document per window. Reads no config, saves nothing.
    Fast,
    /// fast + file tree + highlighting.
    Code,
    /// Notes mode.
    Note,
    /// The calc preview (fast Pro).
    Calc,
    /// Reads `%APPDATA%\fast\config.toml`.
    Slow,
}

impl Profile {
    pub fn from_exe(path: &str) -> Profile {
        let file = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(path)
            .to_ascii_lowercase();
        let stem = file
            .strip_suffix(".exe")
            .or_else(|| file.strip_suffix(".com"))
            .unwrap_or(&file);
        match stem {
            "fcode" => Profile::Code,
            "fnote" => Profile::Note,
            "fcalc" => Profile::Calc,
            "slow" => Profile::Slow,
            _ => Profile::Fast,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Profile::Fast => "fast",
            Profile::Code => "fcode",
            Profile::Note => "fnote",
            Profile::Calc => "fcalc",
            Profile::Slow => "slow",
        }
    }

    pub fn reads_config(self) -> bool {
        self == Profile::Slow
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Text,
    Hex,
    Markdown,
    Calc,
    Notes,
    Paint,
    TimeTravel,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        Some(match s {
            "text" => Mode::Text,
            "hex" => Mode::Hex,
            "md" | "markdown" => Mode::Markdown,
            "calc" => Mode::Calc,
            "notes" => Mode::Notes,
            "paint" | "image" => Mode::Paint,
            "time-travel" | "time" => Mode::TimeTravel,
            _ => return None,
        })
    }

    /// Modes that fast Pro adds.
    pub fn is_pro(self) -> bool {
        matches!(
            self,
            Mode::Calc | Mode::Notes | Mode::Paint | Mode::TimeTravel
        )
    }

    pub fn title(self) -> &'static str {
        match self {
            Mode::Text => "Text",
            Mode::Hex => "Hex editor",
            Mode::Markdown => "Markdown preview",
            Mode::Calc => "Calc preview",
            Mode::Notes => "Notes",
            Mode::Paint => "Image editor",
            Mode::TimeTravel => "Git time travel",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corners {
    Square,
    Round,
}

/// 0xRRGGBB
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u32);

impl Rgb {
    pub fn parse(s: &str) -> Option<Rgb> {
        let h = s.trim().trim_start_matches('#');
        if h.len() != 6 {
            return None;
        }
        u32::from_str_radix(h, 16).ok().map(Rgb)
    }

    /// Win32 COLORREF: 0x00BBGGRR.
    pub fn colorref(self) -> u32 {
        let r = (self.0 >> 16) & 0xff;
        let g = (self.0 >> 8) & 0xff;
        let b = self.0 & 0xff;
        r | (g << 8) | (b << 16)
    }
}

/// Title bar or border color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameColor {
    System,
    Accent,
    None,
    Rgb(Rgb),
}

impl FrameColor {
    fn parse(s: &str) -> Option<FrameColor> {
        Some(match s {
            "system" | "default" => FrameColor::System,
            "accent" => FrameColor::Accent,
            "none" => FrameColor::None,
            _ => FrameColor::Rgb(Rgb::parse(s)?),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FontSpec {
    pub family: String,
    pub size_pt: f32,
    pub bold: bool,
    pub italic: bool,
}

impl FontSpec {
    /// "FAMILY[:SIZE[:STYLE]]", for example "Cascadia Mono:11:Bold Italic".
    pub fn parse(s: &str) -> Option<FontSpec> {
        let mut it = s.split(':');
        let family = it.next()?.trim().to_string();
        if family.is_empty() {
            return None;
        }
        let size_pt = match it.next() {
            Some(x) => x
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| *v >= 4.0 && *v <= 200.0)?,
            None => 11.0,
        };
        let style = it.next().unwrap_or("").to_ascii_lowercase();
        Some(FontSpec {
            family,
            size_pt,
            bold: style.contains("bold"),
            italic: style.contains("italic"),
        })
    }

    pub fn to_arg(&self) -> String {
        let style = match (self.bold, self.italic) {
            (false, false) => "",
            (true, false) => ":Bold",
            (false, true) => ":Italic",
            (true, true) => ":Bold Italic",
        };
        format!("{}:{}{}", self.family, self.size_pt, style)
    }
}

impl Default for FontSpec {
    fn default() -> Self {
        FontSpec {
            family: "Consolas".into(),
            size_pt: 11.0,
            bold: false,
            italic: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub profile: Profile,
    pub mode: Mode,
    pub highlight: bool,
    pub line_numbers: bool,
    pub tree: bool,
    pub split: bool,
    pub wrap: bool,
    pub status_bar: bool,
    /// Documents in tabs (false: one document per window, as Notepad was).
    pub tabs: bool,
    pub zoom: u16,
    pub font: FontSpec,
    pub theme: Theme,
    pub fg: Option<Rgb>,
    pub bg: Option<Rgb>,
    pub selection: Option<Rgb>,
    pub caption: FrameColor,
    pub caption_text: Option<Rgb>,
    pub border: FrameColor,
    pub corners: Corners,
    pub readonly: bool,
    pub menubar_on_alt: bool,
    pub pin: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    /// Config file that was read (slow only).
    pub config: Option<PathBuf>,
    /// Problems in the config file or environment; they never stop the start.
    pub warnings: Vec<String>,
    /// Features switched off with --disable-NAME (names from [`FEATURES`]).
    pub disabled: Vec<String>,
    pub gpu: Gpu,
    /// `--restore-session FILE`: documents a restarting window left.
    pub restore: Option<PathBuf>,
}

/// What the GPU does (--enable-gpu, --disable-gpu, --enable-gpu-igpu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gpu {
    /// Hardware drawing (Direct2D on the GPU); off: drawn by the CPU.
    pub images: bool,
    /// Direct3D 11 swap chains and a Direct2D device context (--enable-gpu)
    /// instead of Direct2D window targets.
    pub text: bool,
    /// `Some(true)`: the integrated GPU; `Some(false)`: the discrete one.
    pub igpu: Option<bool>,
}

impl Default for Gpu {
    fn default() -> Gpu {
        Gpu {
            images: true,
            text: false,
            igpu: None,
        }
    }
}

/// Settings that --enable-NAME and --disable-NAME turn on and off.
pub const VIEW_SWITCHES: &[&str] = &[
    "highlight",
    "line-numbers",
    "tree",
    "split",
    "wrap",
    "status-bar",
    "tabs",
    "readonly",
    "menubar-on-alt",
];

/// Features that --disable-NAME switches off entirely: no menu item, no
/// mode, nothing done at start.
pub const FEATURES: &[(&str, &str)] = &[
    ("markdown", "Markdown preview"),
    ("hex", "hex editor"),
    ("git", "git status in the file tree"),
    ("export", "single-file export [Pro]"),
    ("calc", "calc preview [Pro]"),
    ("notes", "notes [Pro]"),
    ("paint", "image editor [Pro]"),
    ("time-travel", "git time travel [Pro]"),
    ("rates", "exchange rate downloads of the calc preview [Pro]"),
];

impl Settings {
    pub fn for_profile(profile: Profile) -> Settings {
        let mut s = Settings {
            profile,
            mode: Mode::Text,
            highlight: false,
            line_numbers: false,
            tree: false,
            split: false,
            wrap: false,
            status_bar: true,
            tabs: true,
            zoom: 100,
            font: FontSpec::default(),
            theme: Theme::System,
            fg: None,
            bg: None,
            selection: None,
            caption: FrameColor::System,
            caption_text: None,
            border: FrameColor::System,
            corners: Corners::Square,
            readonly: false,
            menubar_on_alt: true,
            pin: None,
            files: Vec::new(),
            config: None,
            warnings: Vec::new(),
            disabled: Vec::new(),
            gpu: Gpu::default(),
            restore: None,
        };
        match profile {
            // One document per window, as Notepad was; --enable-tabs for tabs.
            Profile::Fast => s.tabs = false,
            Profile::Code => {
                s.highlight = true;
                s.line_numbers = true;
                s.tree = true;
            }
            Profile::Note => {
                s.mode = Mode::Notes;
                s.tree = true;
                s.wrap = true;
            }
            Profile::Calc => s.mode = Mode::Calc,
            Profile::Slow => {
                s.highlight = true;
                s.line_numbers = true;
                s.tree = true;
            }
        }
        s
    }

    /// --enable-NAME / --disable-NAME: a view setting or a feature.
    pub fn switch(&mut self, name: &str, on: bool) -> Result<(), String> {
        match name {
            "gpu" => return self.set("gpu", if on { "true" } else { "false" }),
            "gpu-igpu" => return self.set("gpu-igpu", if on { "true" } else { "false" }),
            _ => {}
        }
        if VIEW_SWITCHES.contains(&name) {
            return self.set(name, if on { "true" } else { "false" });
        }
        if FEATURES.iter().any(|(n, _)| *n == name) {
            self.disabled.retain(|d| d != name);
            if !on {
                self.disabled.push(name.to_string());
            }
            return Ok(());
        }
        let names: Vec<&str> = VIEW_SWITCHES
            .iter()
            .copied()
            .chain(FEATURES.iter().map(|(n, _)| *n))
            .collect();
        Err(format!(
            "unknown switch {name:?}; one of: {}",
            names.join(", ")
        ))
    }

    pub fn enabled(&self, feature: &str) -> bool {
        !self.disabled.iter().any(|d| d == feature)
    }

    /// Set one setting by its canonical key. Used by the config file,
    /// the environment and the options alike.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let v = value.trim();
        let bad = || format!("invalid value for {key}: {v:?}");
        match key {
            "mode" => self.mode = Mode::parse(v).ok_or_else(bad)?,
            // Comma-separated names, in order: the last one wins.
            "enable" | "disable" => {
                for n in v.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                    self.switch(n, key == "enable")?;
                }
            }
            "highlight" => self.highlight = parse_bool(v).ok_or_else(bad)?,
            "line-numbers" => self.line_numbers = parse_bool(v).ok_or_else(bad)?,
            "tree" => self.tree = parse_bool(v).ok_or_else(bad)?,
            "split" => self.split = parse_bool(v).ok_or_else(bad)?,
            "wrap" => self.wrap = parse_bool(v).ok_or_else(bad)?,
            "status-bar" => self.status_bar = parse_bool(v).ok_or_else(bad)?,
            "tabs" => self.tabs = parse_bool(v).ok_or_else(bad)?,
            "readonly" => self.readonly = parse_bool(v).ok_or_else(bad)?,
            "gpu" => match v.to_ascii_lowercase().as_str() {
                "default" => self.gpu = Gpu::default(),
                _ => {
                    let on = parse_bool(v).ok_or_else(bad)?;
                    self.gpu.images = on;
                    self.gpu.text = on;
                }
            },
            "gpu-igpu" => {
                self.gpu.igpu = match v.to_ascii_lowercase().as_str() {
                    "default" => None,
                    _ => Some(parse_bool(v).ok_or_else(bad)?),
                }
            }
            "menubar-on-alt" => self.menubar_on_alt = parse_bool(v).ok_or_else(bad)?,
            "zoom" => {
                self.zoom = v
                    .trim_end_matches('%')
                    .parse::<u16>()
                    .ok()
                    .filter(|z| (10..=500).contains(z))
                    .ok_or_else(bad)?
            }
            "font" => self.font = FontSpec::parse(v).ok_or_else(bad)?,
            "theme" => {
                self.theme = match v {
                    "system" => Theme::System,
                    "light" => Theme::Light,
                    "dark" => Theme::Dark,
                    _ => return Err(bad()),
                }
            }
            "fg" => self.fg = Some(Rgb::parse(v).ok_or_else(bad)?),
            "bg" => self.bg = Some(Rgb::parse(v).ok_or_else(bad)?),
            "selection" => self.selection = Some(Rgb::parse(v).ok_or_else(bad)?),
            "caption" => {
                self.caption = FrameColor::parse(v)
                    .filter(|c| *c != FrameColor::None)
                    .ok_or_else(bad)?
            }
            "caption-text" => self.caption_text = Some(Rgb::parse(v).ok_or_else(bad)?),
            "border" => self.border = FrameColor::parse(v).ok_or_else(bad)?,
            "corners" => {
                self.corners = match v {
                    "square" => Corners::Square,
                    "round" => Corners::Round,
                    _ => return Err(bad()),
                }
            }
            "pin" => self.pin = Some(PathBuf::from(v)),
            _ => return Err(format!("unknown setting: {key}")),
        }
        Ok(())
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Commands that run without a window (`fast check FILE`).
pub const COMMANDS: [&str; 4] = ["check", "parse", "convert", "verify"];

#[derive(Debug, PartialEq)]
pub enum Action {
    Run(Box<Settings>),
    Help,
    Version,
    /// A command without a window: its name and arguments.
    Cli(String, Vec<String>),
}

/// Environment variables and the settings they map to.
pub const ENV_KEYS: &[(&str, &str)] = &[
    ("FAST_MODE", "mode"),
    ("FAST_HIGHLIGHT", "highlight"),
    ("FAST_LINE_NUMBERS", "line-numbers"),
    ("FAST_TREE", "tree"),
    ("FAST_WRAP", "wrap"),
    ("FAST_ZOOM", "zoom"),
    ("FAST_FONT", "font"),
    ("FAST_THEME", "theme"),
    ("FAST_FG", "fg"),
    ("FAST_BG", "bg"),
    ("FAST_SELECTION", "selection"),
    ("FAST_CAPTION", "caption"),
    ("FAST_CAPTION_TEXT", "caption-text"),
    ("FAST_BORDER", "border"),
    ("FAST_CORNERS", "corners"),
    ("FAST_ENABLE", "enable"),
    ("FAST_DISABLE", "disable"),
    ("FAST_GPU", "gpu"),
    ("FAST_GPU_IGPU", "gpu-igpu"),
];

/// Resolve settings for one start.
///
/// - `exe`: path or name of the executable (argv\[0\]).
/// - `args`: options and files, without argv\[0\].
/// - `env`: reads an environment variable.
/// - `read_config`: reads the config file at a path; `None` if it is missing.
/// - `default_config`: the default config path for slow.
/// - `rc`: the .fastrc files that exist, as (path, text), least important
///   first (see [`rc_paths`]).
pub fn resolve(
    exe: &str,
    args: &[String],
    env: &dyn Fn(&str) -> Option<String>,
    read_config: &dyn Fn(&std::path::Path) -> Option<String>,
    default_config: Option<PathBuf>,
    rc: &[(PathBuf, String)],
) -> Result<Action, String> {
    let profile = Profile::from_exe(exe);
    let mut s = Settings::for_profile(profile);

    if let Some(cmd) = args.first().filter(|a| COMMANDS.contains(&a.as_str())) {
        return Ok(Action::Cli(cmd.clone(), args[1..].to_vec()));
    }

    // Pass 1: options that change how the rest is read.
    let mut config_path = default_config;
    let mut no_config = false;
    let mut i = 0;
    while i < args.len() {
        let (name, inline) = split_opt(&args[i]);
        match name {
            "-h" | "--help" | "/?" => return Ok(Action::Help),
            "-V" | "--version" => return Ok(Action::Version),
            "--no-config" => no_config = true,
            "--config" => {
                let v = match inline {
                    Some(v) => v.to_string(),
                    None => {
                        i += 1;
                        args.get(i).cloned().ok_or("--config needs a path")?
                    }
                };
                config_path = Some(PathBuf::from(v));
            }
            "--" => break,
            _ => {}
        }
        i += 1;
    }

    // Config file: only the slow profile reads one.
    if profile.reads_config() && !no_config {
        if let Some(path) = config_path {
            if let Some(text) = read_config(&path) {
                for (line_no, key, value) in parse_config(&text) {
                    if let Err(e) = s.set(&key, &value) {
                        s.warnings
                            .push(format!("{}:{line_no}: {e}", path.display()));
                    }
                }
                s.config = Some(path);
            }
        }
    }

    // .fastrc files: default options for every profile.
    if !no_config {
        for (path, text) in rc {
            if let Err(e) = apply_options(&mut s, &rc_tokens(text), false) {
                s.warnings.push(format!("{}: {e}", path.display()));
            }
        }
    }

    // Environment.
    for (var, key) in ENV_KEYS {
        if let Some(v) = env(var) {
            if let Err(e) = s.set(key, &v) {
                s.warnings.push(format!("{var}: {e}"));
            }
        }
    }
    if let Some(v) = env("FAST_DISABLE_MENUBAR_ON_ALT") {
        match parse_bool(&v) {
            Some(b) => s.menubar_on_alt = !b,
            None => s
                .warnings
                .push(format!("FAST_DISABLE_MENUBAR_ON_ALT: invalid value {v:?}")),
        }
    }

    // Options.
    apply_options(&mut s, args, true)?;
    Ok(Action::Run(Box::new(s)))
}

/// Options in the order given (the last one wins). `files`: positionals
/// are files to open; otherwise (.fastrc) they are an error.
fn apply_options(s: &mut Settings, args: &[String], files: bool) -> Result<(), String> {
    let mut i = 0;
    let mut only_files = false;
    while i < args.len() {
        let arg = &args[i];
        if only_files || !arg.starts_with('-') || arg == "-" {
            if !files {
                return Err(format!("{arg}: files cannot be named here, only options"));
            }
            s.files.push(PathBuf::from(arg));
            i += 1;
            continue;
        }
        let (name, inline) = split_opt(arg);
        let value = |i: &mut usize| -> Result<String, String> {
            if let Some(v) = inline {
                return Ok(v.to_string());
            }
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        let flag = |s: &mut Settings, k: &str, v: &str| s.set(k, v);
        // In the order given: the last one wins.
        if let Some(n) = name.strip_prefix("--enable-") {
            s.switch(n, true)?;
            i += 1;
            continue;
        }
        if let Some(n) = name.strip_prefix("--disable-") {
            s.switch(n, false)?;
            i += 1;
            continue;
        }
        match name {
            "--" => only_files = true,
            // fast.exe waits for the window; the window itself has nothing to do.
            "--no-config" | "--wait" => {}
            "--restore-session" if files => s.restore = Some(PathBuf::from(value(&mut i)?)),
            "--config" => {
                value(&mut i)?;
            }
            "--text" => flag(s, "mode", "text")?,
            "--hex" => flag(s, "mode", "hex")?,
            "--md" | "--markdown" => flag(s, "mode", "md")?,
            "--calc" => flag(s, "mode", "calc")?,
            "--notes" => flag(s, "mode", "notes")?,
            "--paint" => flag(s, "mode", "paint")?,
            "--time-travel" => flag(s, "mode", "time-travel")?,
            "--mode" => s.set("mode", &value(&mut i)?)?,
            "--line-numbers" => flag(s, "line-numbers", "true")?,
            "--no-line-numbers" => flag(s, "line-numbers", "false")?,
            "--tree" => flag(s, "tree", "true")?,
            "--no-tree" => flag(s, "tree", "false")?,
            "--split" => flag(s, "split", "true")?,
            "--no-split" => flag(s, "split", "false")?,
            "--wrap" => flag(s, "wrap", "true")?,
            "--no-wrap" => flag(s, "wrap", "false")?,
            "--no-status-bar" => flag(s, "status-bar", "false")?,
            "-r" | "--readonly" => flag(s, "readonly", "true")?,
            "--pin" => {
                let v = value(&mut i)?;
                s.set("pin", &v)?;
                s.tree = true;
            }
            "--zoom" | "--font" | "--theme" | "--fg" | "--bg" | "--selection" | "--caption"
            | "--caption-text" | "--border" | "--corners" => {
                let v = value(&mut i)?;
                s.set(&name[2..], &v)?;
            }
            _ => return Err(format!("unknown option: {arg}")),
        }
        i += 1;
    }
    Ok(())
}

fn split_opt(arg: &str) -> (&str, Option<&str>) {
    if arg.starts_with("--") {
        if let Some((n, v)) = arg.split_once('=') {
            return (n, Some(v));
        }
    }
    (arg, None)
}

/// Flat `key = value` lines. `#` starts a comment, `[sections]` are ignored,
/// values may be quoted.
pub fn parse_config(text: &str) -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .unwrap_or(v);
            out.push((n + 1, k.trim().replace('_', "-"), v.to_string()));
        }
    }
    out
}

/// Text of `--help` and of Help → Command Line.
pub fn help_text(exe: &str) -> String {
    format!(
        "fast {VERSION} — text, hex and image editor

Usage: {exe} [OPTIONS] [FILE]...
       {exe} check | parse | convert ...

Programs
  fastw.exe   The window: the editor, and every command in a window of its
              own (a form for what is missing, progress, the result). It
              works alone; renamed, it takes the name's profile.
  fast.exe    The console: commands run here and wait, data on standard
              output, messages on standard error, the exit code is the
              command's. Files open in fastw.exe and the console is free at
              once; --wait waits for the window (git config core.editor
              \"fast --wait\"). It has no commands of its own: it uses the
              fastw.exe next to it, or the first one in PATH.

Commands
  check [--as LANG] [--quiet] FILE...
        What each file is (binary kind, image size, executable, or text with
        its encoding, line endings and language: by name, by its first line
        or by trying every highlighter) and its problems: full parsing for
        JSON, TOML, YAML and XML, a lexical check for code (unclosed strings,
        comments and brackets). Exit code 0 clean, 1 problems, 2 unreadable.
  parse FILE [QUERY] [--as FORMAT] [--json] [--ascii-only] [--no-escape]
        JSON, YAML, TOML: QUERY is a path, some>path>0>value (* for every
        child, -1 for the last item). XML, HTML: QUERY is a CSS-like
        selector, div.item > a, ending in @attr, ::attr(name), ::text or
        ::html. Without QUERY: the whole document as JSON.
        Strings print as they are; --json prints JSON literals; --ascii-only
        escapes everything outside ASCII (as JSON escapes); --no-escape never escapes.
        Exit code 1 when nothing matches.
  convert FILE [--to FORMAT] [--from FORMAT] [-o OUT] [--encoding ENC] [--eol crlf|lf]
        Data: json yaml toml xml. Markdown to html. Images to png ico bmp
        [Pro]. Text: --encoding utf-8|utf-8-bom|utf-16le|cp1251|cp1252 and
        --eol re-encode it. Writes to OUT or to standard output.
  verify RELEASE.zip|FOLDER|PROGRAM.exe ...
        Is it an official fast release: SHA256SUMS signed by a release key,
        every file matching it, and the signature fastw.exe carries.
        Exit code 0 official, 1 not (an own build, or changed).
  FILE may be - for standard input. A missing FILE or format is asked for:
  in a window always, in a console only when a person is at the terminal.

Modes
  --text                      Plain text (default)
  --hex                       Hex editor
  --md, --markdown            Markdown preview
  --calc                      Calc preview in split view        [Pro]
  --notes                     Notes: CherryTree (.ctd .ctb .ctz .ctx);
                              KeePass (.kdbx)                   [Pro]
  --paint                     Image editor: .ico .png           [Pro]
  --time-travel               Git history in the file tree      [Pro]
  --mode MODE                 One of the above, without dashes

Switches (in order: the last one wins)
  --enable-NAME | --disable-NAME
    View:      highlight line-numbers tree split wrap status-bar tabs readonly
               menubar-on-alt
    Features:  markdown hex git export calc notes paint time-travel rates
    GPU:       gpu        on: everything drawn through Direct3D 11 on the GPU;
                          off: everything drawn by the CPU.
                          Default: Direct2D window targets, on the GPU.
               gpu-igpu   on: the integrated GPU; off: the discrete one.
                          Default: the system's choice.
               (a disabled feature has no menu item and does nothing at start)

View
  --line-numbers | --no-line-numbers
  --tree         | --no-tree
  --pin DIR                   Pin DIR as the tree root
  --split        | --no-split
  --wrap         | --no-wrap
  --no-status-bar
  --zoom PERCENT
  -r, --readonly

Look
  --font \"FAMILY[:SIZE[:STYLE]]\"   e.g. \"Cascadia Mono:11:Bold\"
  --theme system|light|dark
  --fg COLOR  --bg COLOR  --selection COLOR      COLOR is #RRGGBB
  --caption COLOR|accent|system      Windows 11
  --caption-text COLOR               Windows 11
  --border COLOR|accent|none         Windows 11
  --corners square|round             Windows 11

Config
  .fastrc                     Default options, read in every profile from the
                              folder of fast.exe, %UserProfile% and the current
                              folder (later ones win): options as on the command
                              line, # starts a comment
  --config PATH               Read settings from PATH (slow only)
  --no-config                 Ignore .fastrc and the config file

Other
  -V, --version
  -h, --help
  --wait                      fast.exe: return when the window closes
  --restore-session FILE      Open the documents of File → Restart as
                              Administrator and delete FILE

Profiles (by executable name: copy or rename either program)
  fast     Plain editor, one document per window (--enable-tabs for
           tabs). Reads no config, saves nothing.
  fcode    fast + tabs + file tree + highlighting
  fnote    Notes mode
  fcalc    Calc preview                                      [Pro]
  slow     Reads %APPDATA%\\fast\\config.toml

Environment
  FAST_DISABLE_MENUBAR_ON_ALT=true   Alt does not move focus to the menu bar
  FAST_MODE FAST_HIGHLIGHT FAST_LINE_NUMBERS FAST_TREE FAST_WRAP
  FAST_ZOOM FAST_FONT
  FAST_THEME FAST_FG FAST_BG FAST_SELECTION FAST_CAPTION FAST_CAPTION_TEXT
  FAST_BORDER FAST_CORNERS           Same values as the options above
  FAST_ENABLE=NAME,…  FAST_DISABLE=NAME,…

Precedence: options > environment > .fastrc > config (slow) > profile > defaults
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        exe: &str,
        args: &[&str],
        env: &[(&str, &str)],
        config: Option<&str>,
    ) -> Result<Action, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let config = config.map(|s| s.to_string());
        resolve(
            exe,
            &args,
            &|k| env.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone()),
            &|_| config.clone(),
            Some(PathBuf::from("config.toml")),
            &[],
        )
    }

    fn settings(a: Result<Action, String>) -> Settings {
        match a.unwrap() {
            Action::Run(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn switches_last_one_wins() {
        let s = settings(run(
            "fast",
            &[
                "--disable-tree",
                "--enable-tree",
                "--disable-git",
                "--enable-git",
                "--disable-git",
                "--disable-highlight",
            ],
            &[("FAST_DISABLE", "hex,markdown")],
            None,
        ));
        assert!(s.tree);
        assert!(!s.highlight);
        assert!(!s.enabled("git"));
        assert!(!s.enabled("hex") && !s.enabled("markdown"));
        assert!(s.enabled("calc"));
        let s = settings(run(
            "fast",
            &["--enable-hex"],
            &[("FAST_DISABLE", "hex")],
            None,
        ));
        assert!(s.enabled("hex"));
        assert!(run("fast", &["--disable-nothing"], &[], None).is_err());
    }

    #[test]
    fn profile_by_exe_name() {
        assert_eq!(Profile::from_exe(r"C:\Tools\FCODE.EXE"), Profile::Code);
        assert_eq!(Profile::from_exe("fnote"), Profile::Note);
        assert_eq!(Profile::from_exe("slow.exe"), Profile::Slow);
        assert_eq!(Profile::from_exe("FCALC.exe"), Profile::Calc);
        assert_eq!(Profile::from_exe("fastw.exe"), Profile::Fast);
        assert_eq!(Profile::from_exe("notepad.exe"), Profile::Fast);
    }

    #[test]
    fn fcode_defaults() {
        let s = settings(run("fcode.exe", &["a.js"], &[], None));
        assert!(s.highlight && s.tree);
        assert_eq!(s.files, vec![PathBuf::from("a.js")]);
    }

    #[test]
    fn tabs_off_in_fast_only() {
        assert!(!settings(run("fast.exe", &[], &[], None)).tabs);
        assert!(settings(run("fast.exe", &["--enable-tabs"], &[], None)).tabs);
        assert!(settings(run("fast.exe", &[], &[("FAST_ENABLE", "tabs")], None)).tabs);
        assert!(settings(run("fcode.exe", &[], &[], None)).tabs);
        assert!(settings(run("slow.exe", &[], &[], None)).tabs);
    }

    #[test]
    fn options_beat_environment() {
        let s = settings(run(
            "fast",
            &["--theme", "light"],
            &[("FAST_THEME", "dark")],
            None,
        ));
        assert_eq!(s.theme, Theme::Light);
        let s = settings(run("fast", &[], &[("FAST_THEME", "dark")], None));
        assert_eq!(s.theme, Theme::Dark);
    }

    #[test]
    fn only_slow_reads_config() {
        let cfg = "# look\nfont = \"Cascadia Mono:12\"\ntheme = dark\n";
        let s = settings(run("slow.exe", &[], &[], Some(cfg)));
        assert_eq!(s.font.family, "Cascadia Mono");
        assert_eq!(s.theme, Theme::Dark);
        let s = settings(run("fast.exe", &[], &[], Some(cfg)));
        assert_eq!(s.theme, Theme::System);
        let s = settings(run("slow.exe", &["--no-config"], &[], Some(cfg)));
        assert_eq!(s.theme, Theme::System);
    }

    #[test]
    fn environment_beats_config() {
        let s = settings(run(
            "slow",
            &[],
            &[("FAST_THEME", "light")],
            Some("theme = dark"),
        ));
        assert_eq!(s.theme, Theme::Light);
    }

    #[test]
    fn disable_menubar_on_alt() {
        let s = settings(run(
            "fast",
            &[],
            &[("FAST_DISABLE_MENUBAR_ON_ALT", "true")],
            None,
        ));
        assert!(!s.menubar_on_alt);
    }

    #[test]
    fn colors_and_fonts() {
        let s = settings(run(
            "fast",
            &[
                "--caption=#008B8B",
                "--border",
                "none",
                "--font",
                "Consolas:12:Bold Italic",
            ],
            &[],
            None,
        ));
        assert_eq!(s.caption, FrameColor::Rgb(Rgb(0x008b8b)));
        assert_eq!(s.border, FrameColor::None);
        assert!(s.font.bold && s.font.italic && s.font.size_pt == 12.0);
        assert_eq!(Rgb(0x112233).colorref(), 0x332211);
        assert!(run("fast", &["--caption", "none"], &[], None).is_err());
    }

    #[test]
    fn help_and_errors() {
        assert_eq!(
            run("fast", &["x", "--help"], &[], None).unwrap(),
            Action::Help
        );
        assert!(run("fast", &["--bogus"], &[], None).is_err());
        let s = settings(run("fast", &["--", "--weird-name.txt"], &[], None));
        assert_eq!(s.files, vec![PathBuf::from("--weird-name.txt")]);
    }

    #[test]
    fn bad_environment_is_a_warning() {
        let s = settings(run("fast", &[], &[("FAST_ZOOM", "huge")], None));
        assert_eq!(s.zoom, 100);
        assert_eq!(s.warnings.len(), 1);
    }
}

/// Where .fastrc files are read, least important first: the folder of the
/// executable, the user's profile folder, the current folder. A folder
/// that appears twice is read once, at its last place.
pub fn rc_paths(
    exe_dir: Option<PathBuf>,
    home: Option<PathBuf>,
    cwd: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in [exe_dir, home, cwd].into_iter().flatten() {
        let p = dir.join(".fastrc");
        let key = p.to_string_lossy().to_lowercase();
        out.retain(|q| q.to_string_lossy().to_lowercase() != key);
        out.push(p);
    }
    out
}

/// The options in a .fastrc: words separated by spaces and line breaks,
/// "double quotes" around a word with spaces, `#` to the end of the line.
pub fn rc_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut cur = String::new();
        let mut quoted = false;
        let mut has = false;
        let chars: Vec<char> = line.chars().collect();
        for (k, &c) in chars.iter().enumerate() {
            match c {
                '"' => {
                    quoted = !quoted;
                    has = true;
                }
                // `# note` is a comment; `#112233` is a color.
                '#' if !quoted && !has && chars.get(k + 1).is_none_or(|n| n.is_whitespace()) => {
                    break;
                }
                c if c.is_whitespace() && !quoted => {
                    if has {
                        out.push(std::mem::take(&mut cur));
                        has = false;
                    }
                }
                c => {
                    cur.push(c);
                    has = true;
                }
            }
        }
        if has {
            out.push(cur);
        }
    }
    out
}

#[cfg(test)]
mod fastrc_tests {
    use super::*;

    fn go(rcs: &[(PathBuf, String)], args: &[&str]) -> Settings {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        match resolve("fast", &args, &|_| None, &|_| None, None, rcs).unwrap() {
            Action::Run(s) => *s,
            other => panic!("{other:?}"),
        }
    }

    fn rc(t: &str) -> (PathBuf, String) {
        (PathBuf::from(".fastrc"), t.to_string())
    }

    #[test]
    fn tokens() {
        assert_eq!(
            rc_tokens(
                "# defaults\n--enable-gpu --theme dark # dark\n--fg #112233\n--font \"Cascadia Mono:11\"\n"
            ),
            [
                "--enable-gpu",
                "--theme",
                "dark",
                "--fg",
                "#112233",
                "--font",
                "Cascadia Mono:11"
            ]
        );
    }

    #[test]
    fn files_and_order() {
        let s = go(&[rc("--enable-gpu --theme dark")], &[]);
        assert!(s.gpu.text && s.gpu.images);
        assert_eq!(s.theme, Theme::Dark);
        // Later files and the command line win.
        let s = go(
            &[rc("--enable-gpu"), rc("--disable-gpu")],
            &["--enable-gpu-igpu"],
        );
        assert!(!s.gpu.images && !s.gpu.text);
        assert_eq!(s.gpu.igpu, Some(true));
        assert_eq!(
            go(&[rc("--enable-gpu")], &["--no-config"]).gpu,
            Gpu::default()
        );
        // Mistakes are warnings, not a failed start; files are not opened.
        let s = go(&[rc("--bogus"), rc("notes.txt")], &[]);
        assert_eq!(s.warnings.len(), 2, "{:?}", s.warnings);
        assert!(s.files.is_empty());
    }

    #[test]
    fn paths() {
        let p = rc_paths(
            Some(r"C:\t".into()),
            Some(r"C:\u".into()),
            Some(r"c:\T".into()),
        );
        assert_eq!(
            p,
            [
                PathBuf::from(r"C:\u\.fastrc"),
                PathBuf::from(r"c:\T\.fastrc")
            ]
        );
    }
}
