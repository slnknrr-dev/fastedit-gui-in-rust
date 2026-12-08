// SPDX-License-Identifier: AGPL-3.0-or-later
//! Repeating a window's settings: as a command line (fast, fcode, fnote save
//! nothing) or in the config file (slow).

use crate::{Corners, FrameColor, Rgb, Settings, Theme};

fn rgb(c: Rgb) -> String {
    format!("#{:06x}", c.0)
}

fn frame(c: FrameColor) -> String {
    match c {
        FrameColor::System => "system".into(),
        FrameColor::Accent => "accent".into(),
        FrameColor::None => "none".into(),
        FrameColor::Rgb(c) => rgb(c),
    }
}

fn theme(t: Theme) -> &'static str {
    match t {
        Theme::System => "system",
        Theme::Light => "light",
        Theme::Dark => "dark",
    }
}

fn corners(c: Corners) -> &'static str {
    match c {
        Corners::Square => "square",
        Corners::Round => "round",
    }
}

fn quote(v: &str) -> String {
    if v.contains([' ', '"', '\t']) {
        format!("\"{}\"", v.replace('"', "\\\""))
    } else {
        v.to_string()
    }
}

/// Settings that differ from the profile defaults, as `(key, value)`.
/// `value` is `None` when the setting has no value (back to the default).
pub fn look_pairs(s: &Settings) -> Vec<(&'static str, Option<String>)> {
    vec![
        ("theme", Some(theme(s.theme).to_string())),
        ("font", Some(s.font.to_arg())),
        ("fg", s.fg.map(rgb)),
        ("bg", s.bg.map(rgb)),
        ("selection", s.selection.map(rgb)),
        ("caption", Some(frame(s.caption))),
        ("caption-text", s.caption_text.map(rgb)),
        ("border", Some(frame(s.border))),
        ("corners", Some(corners(s.corners).to_string())),
    ]
}

/// The command line that opens a window like this one.
pub fn command_line(s: &Settings) -> String {
    let mut out = format!("{}.exe", s.profile.name());
    for x in options(s) {
        out.push(' ');
        out.push_str(&quote(&x));
    }
    out
}

/// The options of [`command_line`], one argument each, unquoted.
pub(crate) fn options(s: &Settings) -> Vec<String> {
    let d = Settings::for_profile(s.profile);
    let mut a: Vec<String> = Vec::new();
    let mut opt = |name: &str, value: String| {
        a.push(format!("--{name}"));
        a.push(value);
    };
    if s.theme != d.theme {
        opt("theme", theme(s.theme).into());
    }
    if s.font != d.font {
        opt("font", s.font.to_arg());
    }
    if s.zoom != d.zoom {
        opt("zoom", s.zoom.to_string());
    }
    for (name, v, dv) in [
        ("fg", s.fg, d.fg),
        ("bg", s.bg, d.bg),
        ("selection", s.selection, d.selection),
    ] {
        if let (Some(c), true) = (v, v != dv) {
            opt(name, rgb(c));
        }
    }
    if s.caption != d.caption {
        opt("caption", frame(s.caption));
    }
    if let (Some(c), true) = (s.caption_text, s.caption_text != d.caption_text) {
        opt("caption-text", rgb(c));
    }
    if s.border != d.border {
        opt("border", frame(s.border));
    }
    if s.corners != d.corners {
        opt("corners", corners(s.corners).into());
    }
    let mut flag = |on: bool, def: bool, yes: &str, no: &str| {
        if on != def {
            a.push(if on { yes } else { no }.to_string());
        }
    };
    flag(
        s.highlight,
        d.highlight,
        "--enable-highlight",
        "--disable-highlight",
    );
    flag(
        s.line_numbers,
        d.line_numbers,
        "--line-numbers",
        "--no-line-numbers",
    );
    flag(s.wrap, d.wrap, "--wrap", "--no-wrap");
    flag(s.tree, d.tree, "--tree", "--no-tree");
    flag(s.tabs, d.tabs, "--enable-tabs", "--disable-tabs");
    flag(s.split, d.split, "--split", "--no-split");
    for f in s.disabled.iter().filter(|f| !d.disabled.contains(f)) {
        a.push(format!("--disable-{f}"));
    }
    if !s.status_bar && d.status_bar {
        a.push("--no-status-bar".into());
    }
    if s.readonly {
        a.push("--readonly".into());
    }
    a
}

/// Rewrite `key = value` lines of a config file: replace existing keys,
/// remove keys whose value is `None`, append new keys. Comments, sections and
/// other keys stay as they are.
pub fn update_config(text: &str, pairs: &[(&str, Option<String>)]) -> String {
    let mut done = vec![false; pairs.len()];
    let mut out = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let key = trimmed
            .split_once('=')
            .filter(|_| !trimmed.starts_with('#') && !trimmed.starts_with('['))
            .map(|(k, _)| k.trim().replace('_', "-"));
        match key.and_then(|k| pairs.iter().position(|(p, _)| *p == k)) {
            Some(i) => {
                if !done[i] {
                    if let Some(v) = &pairs[i].1 {
                        out.push_str(&format!("{} = \"{}\"\n", pairs[i].0, v));
                    }
                    done[i] = true;
                }
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    for (i, (k, v)) in pairs.iter().enumerate() {
        if let (false, Some(v)) = (done[i], v) {
            out.push_str(&format!("{k} = \"{v}\"\n"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Profile, parse_config};

    #[test]
    fn command_line_lists_only_changes() {
        let mut s = Settings::for_profile(Profile::Code);
        assert_eq!(command_line(&s), "fcode.exe");
        s.caption = FrameColor::Rgb(Rgb(0x008b8b));
        s.font = crate::FontSpec::parse("Cascadia Mono:12").unwrap();
        s.highlight = false;
        assert_eq!(
            command_line(&s),
            "fcode.exe --font \"Cascadia Mono:12\" --caption #008b8b --disable-highlight"
        );
        let mut s = Settings::for_profile(Profile::Fast);
        assert_eq!(command_line(&s), "fast.exe");
        s.tabs = true;
        assert_eq!(command_line(&s), "fast.exe --enable-tabs");
    }

    #[test]
    fn config_round_trip() {
        let old = "# my settings\ntheme = dark\nwrap = true\nfg = \"#ffffff\"\n";
        let mut s = Settings::for_profile(Profile::Slow);
        s.theme = Theme::Light;
        s.border = FrameColor::None;
        let new = update_config(old, &look_pairs(&s));
        assert!(new.starts_with("# my settings\ntheme = \"light\"\nwrap = true\n"));
        assert!(!new.contains("fg ="));
        assert!(new.contains("border = \"none\""));
        let keys: Vec<String> = parse_config(&new).into_iter().map(|(_, k, _)| k).collect();
        assert_eq!(keys.iter().filter(|k| *k == "theme").count(), 1);
        let mut back = Settings::for_profile(Profile::Slow);
        for (_, k, v) in parse_config(&new) {
            back.set(&k, &v).unwrap();
        }
        assert_eq!((back.theme, back.border), (Theme::Light, FrameColor::None));
    }
}
