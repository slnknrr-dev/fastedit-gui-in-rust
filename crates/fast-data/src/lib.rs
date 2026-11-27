// SPDX-License-Identifier: AGPL-3.0-or-later
//! Data files for fast's command line: JSON, TOML, YAML, XML and HTML as
//! one value model; values by path (`a>b>0>c`), elements by CSS-like
//! selectors; conversion between the formats.

pub mod json;
pub mod markup;
pub mod path;
pub mod select;
pub mod value;
pub mod yamltoml;

pub use value::Value;

/// A data format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Toml,
    Yaml,
    Xml,
    Html,
}

impl Format {
    pub fn from_name(s: &str) -> Option<Format> {
        match s
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "json" | "jsonc" | "json5" | "webmanifest" => Some(Format::Json),
            "toml" => Some(Format::Toml),
            "yaml" | "yml" => Some(Format::Yaml),
            "xml" | "svg" | "xsd" | "xsl" | "xslt" | "plist" | "csproj" | "vcxproj" | "props"
            | "targets" | "resx" | "manifest" | "nuspec" | "rss" | "atom" | "xaml" => {
                Some(Format::Xml)
            }
            "html" | "htm" | "xhtml" => Some(Format::Html),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Json => "JSON",
            Format::Toml => "TOML",
            Format::Yaml => "YAML",
            Format::Xml => "XML",
            Format::Html => "HTML",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Toml => "toml",
            Format::Yaml => "yaml",
            Format::Xml => "xml",
            Format::Html => "html",
        }
    }
}

/// A parse error at a 1-based line and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "{}:{}: {}", self.line, self.col, self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for Error {}

/// Line and column (1-based, in characters) of a byte offset.
pub fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let mut end = offset;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

/// Parse `text` as `format` into the value model. XML and HTML go
/// through [`markup::to_value`].
pub fn parse(text: &str, format: Format) -> Result<Value, Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match format {
        Format::Json => json::parse(text),
        Format::Toml => yamltoml::parse_toml(text),
        Format::Yaml => yamltoml::parse_yaml(text),
        Format::Xml => markup::parse_xml(text).map(|d| markup::to_value(&d)),
        Format::Html => Ok(markup::to_value(&markup::parse_html(text))),
    }
}

/// Write `v` as `format`.
pub fn write(v: &Value, format: Format) -> Result<String, Error> {
    let plain = |m: String| Error {
        line: 0,
        col: 0,
        message: m,
    };
    match format {
        Format::Json => Ok(json::write(v, &json::Style::pretty()) + "\n"),
        Format::Toml => yamltoml::write_toml(v).map_err(plain),
        Format::Yaml => yamltoml::write_yaml(v).map_err(plain),
        Format::Xml => Ok(markup::write_xml(&markup::from_value(v))),
        Format::Html => Err(plain(
            "Writing HTML is not supported: convert to XML.".into(),
        )),
    }
}
