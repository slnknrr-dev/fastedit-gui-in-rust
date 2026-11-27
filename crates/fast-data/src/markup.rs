// SPDX-License-Identifier: AGPL-3.0-or-later
//! XML and HTML as a tree of elements. XML is parsed strictly (well-formed
//! or an error with its position); HTML the way browsers forgive it: void
//! elements, raw text in script and style, end tags implied.
//!
//! As values: an element is an object of its attributes (`@name`), its
//! child elements by name (an array when repeated) and its text (`#text`);
//! an element with only text is that text.

use crate::{Error, Value, line_col};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Elem(Elem),
    Text(String),
    Comment(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Elem {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Elem {
    pub fn new(name: &str) -> Elem {
        Elem {
            name: name.into(),
            ..Default::default()
        }
    }

    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
    }

    pub fn elems(&self) -> impl Iterator<Item = &Elem> {
        self.children.iter().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            _ => None,
        })
    }

    /// All text inside, as a browser's textContent.
    pub fn text(&self) -> String {
        let mut s = String::new();
        fn walk(e: &Elem, s: &mut String) {
            for n in &e.children {
                match n {
                    Node::Text(t) => s.push_str(t),
                    Node::Elem(c) => walk(c, s),
                    Node::Comment(_) => {}
                }
            }
        }
        walk(self, &mut s);
        s
    }
}

/// A parsed document: an element without a name holding the top nodes.
pub type Document = Elem;

/// The document's root element (the first element at the top).
pub fn root(d: &Document) -> Option<&Elem> {
    d.elems().next()
}

// ---------- entities ----------

const NAMED: &[(&str, &str)] = &[
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{a0}"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("hellip", "…"),
    ("mdash", "—"),
    ("ndash", "–"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("bull", "•"),
    ("middot", "·"),
    ("euro", "€"),
    ("pound", "£"),
    ("yen", "¥"),
    ("cent", "¢"),
    ("sect", "§"),
    ("para", "¶"),
    ("deg", "°"),
    ("plusmn", "±"),
    ("times", "×"),
    ("divide", "÷"),
    ("larr", "←"),
    ("rarr", "→"),
    ("uarr", "↑"),
    ("darr", "↓"),
    ("shy", "\u{ad}"),
    ("zwj", "\u{200d}"),
    ("zwnj", "\u{200c}"),
    ("ensp", "\u{2002}"),
    ("emsp", "\u{2003}"),
    ("thinsp", "\u{2009}"),
];

/// Decode `&…;`. `strict`: only XML's five and numeric references.
fn decode(s: &str, strict: bool) -> Result<String, String> {
    if !s.contains('&') {
        return Ok(s.to_string());
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest[1..].find(';').map(|k| k + 1).filter(|&k| k <= 32);
        let Some(end) = end else {
            if strict {
                return Err("'&' must be written as &amp;".into());
            }
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = if let Some(n) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            u32::from_str_radix(n, 16)
                .ok()
                .and_then(char::from_u32)
                .map(String::from)
        } else if let Some(n) = name.strip_prefix('#') {
            n.parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(String::from)
        } else {
            NAMED
                .iter()
                .take(if strict { 5 } else { NAMED.len() })
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        };
        match ch {
            Some(c) => {
                out.push_str(&c);
                rest = &rest[end + 1..];
            }
            None if strict => return Err(format!("unknown entity &{name};")),
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn escape(s: &str, attr: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' if attr => o.push_str("&quot;"),
            '\n' if attr => o.push_str("&#10;"),
            c => o.push(c),
        }
    }
    o
}

// ---------- the tokenizer both parsers share ----------

struct Cur<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Cur<'a> {
    fn err<T>(&self, at: usize, msg: impl Into<String>) -> Result<T, Error> {
        let (line, col) = line_col(self.s, at);
        Err(Error {
            line,
            col,
            message: msg.into(),
        })
    }
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }
    fn starts(&self, p: &str) -> bool {
        self.rest().starts_with(p)
    }
    fn starts_ci(&self, p: &str) -> bool {
        self.rest()
            .get(..p.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(p))
    }
    fn ws(&mut self) {
        let n = self.rest().len() - self.rest().trim_start().len();
        self.i += n;
    }
    fn name(&mut self) -> &'a str {
        let r = self.rest();
        let n = r
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '>' | '=' | '<' | '"' | '\''))
            .unwrap_or(r.len());
        self.i += n;
        &r[..n]
    }
    /// Until `end` (consumed), or `None` at the end of the text.
    fn until(&mut self, end: &str) -> Option<&'a str> {
        let r = self.rest();
        let k = r.find(end)?;
        self.i += k + end.len();
        Some(&r[..k])
    }
}

/// `name="v"` pairs up to `>` or `/>`; returns them and whether the tag
/// closes itself.
fn attributes(c: &mut Cur, strict: bool) -> Result<(Vec<(String, String)>, bool), Error> {
    let mut attrs: Vec<(String, String)> = Vec::new();
    loop {
        c.ws();
        if c.starts("/>") {
            c.i += 2;
            return Ok((attrs, true));
        }
        if c.starts(">") {
            c.i += 1;
            return Ok((attrs, false));
        }
        if c.i >= c.s.len() {
            return c.err(c.i, "the tag is not closed with >");
        }
        let at = c.i;
        let mut name = c.name().to_string();
        if name.is_empty() {
            if strict {
                let ch = c.rest().chars().next().unwrap_or(' ');
                return c.err(at, format!("unexpected '{ch}' in a tag"));
            }
            c.i += c.rest().chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if !strict {
            name = name.to_ascii_lowercase();
        }
        c.ws();
        let value = if c.starts("=") {
            c.i += 1;
            c.ws();
            match c.rest().chars().next() {
                Some(q @ ('"' | '\'')) => {
                    c.i += 1;
                    let vat = c.i;
                    let Some(v) = c.until(&q.to_string()) else {
                        return c.err(vat - 1, "the attribute value is not closed");
                    };
                    if strict && v.contains('<') {
                        return c.err(vat, "'<' in an attribute value must be &lt;");
                    }
                    decode(v, strict).or_else(|m| c.err(vat, m))?
                }
                _ if strict => return c.err(c.i, "attribute values need quotes in XML"),
                _ => {
                    let r = c.rest();
                    let n = r
                        .find(|ch: char| ch.is_whitespace() || ch == '>')
                        .unwrap_or(r.len());
                    let n = if r[..n].ends_with('/') && r[n..].starts_with('>') {
                        n - 1
                    } else {
                        n
                    };
                    c.i += n;
                    decode(&r[..n], false).unwrap_or_default()
                }
            }
        } else if strict {
            return c.err(c.i, format!("attribute {name} has no value"));
        } else {
            String::new()
        };
        if attrs.iter().any(|(k, _)| *k == name) {
            if strict {
                return c.err(at, format!("duplicate attribute {name}"));
            }
            continue;
        }
        attrs.push((name, value));
    }
}

// ---------- XML ----------

fn valid_name(n: &str) -> bool {
    let mut cs = n.chars();
    cs.next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == ':')
        && cs.all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.'))
}

/// A well-formed XML document, or the first error.
pub fn parse_xml(text: &str) -> Result<Document, Error> {
    let mut c = Cur {
        s: text.strip_prefix('\u{feff}').unwrap_or(text),
        i: 0,
    };
    let mut doc = Elem::new("");
    // (element, where it started)
    let mut stack: Vec<(Elem, usize)> = Vec::new();
    let mut seen_root = false;
    while c.i < c.s.len() {
        let at = c.i;
        if c.starts("<?") {
            if c.until("?>").is_none() {
                return c.err(at, "processing instruction is not closed with ?>");
            }
        } else if c.starts("<!--") {
            c.i += 4;
            match c.until("-->") {
                Some(t) => {
                    let node = Node::Comment(t.to_string());
                    match stack.last_mut() {
                        Some((e, _)) => e.children.push(node),
                        None => doc.children.push(node),
                    }
                }
                None => return c.err(at, "comment is not closed with -->"),
            }
        } else if c.starts("<![CDATA[") {
            c.i += 9;
            let Some(t) = c.until("]]>") else {
                return c.err(at, "CDATA section is not closed with ]]>");
            };
            match stack.last_mut() {
                Some((e, _)) => e.children.push(Node::Text(t.to_string())),
                None => return c.err(at, "CDATA outside the root element"),
            }
        } else if c.starts_ci("<!DOCTYPE") {
            // Skip it, with an internal subset in [ ].
            let mut depth = 0;
            loop {
                match c.rest().chars().next() {
                    None => return c.err(at, "DOCTYPE is not closed"),
                    Some('[') => depth += 1,
                    Some(']') => depth -= 1,
                    Some('>') if depth == 0 => {
                        c.i += 1;
                        break;
                    }
                    _ => {}
                }
                c.i += c.rest().chars().next().unwrap().len_utf8();
            }
        } else if c.starts("</") {
            c.i += 2;
            let name = c.name().to_string();
            c.ws();
            if !c.starts(">") {
                return c.err(c.i, format!("</{name} is not closed with >"));
            }
            c.i += 1;
            match stack.pop() {
                Some((e, _)) if e.name == name => match stack.last_mut() {
                    Some((p, _)) => p.children.push(Node::Elem(e)),
                    None => doc.children.push(Node::Elem(e)),
                },
                Some((e, start)) => {
                    let (l, col) = line_col(c.s, start);
                    return c.err(
                        at,
                        format!("</{name}> does not close <{}> from {l}:{col}", e.name),
                    );
                }
                None => return c.err(at, format!("</{name}> has no opening tag")),
            }
        } else if c.starts("<") {
            c.i += 1;
            let name = c.name().to_string();
            if !valid_name(&name) {
                return c.err(at + 1, format!("bad element name '{name}'"));
            }
            if stack.is_empty() && seen_root {
                return c.err(at, "a second root element: XML has one");
            }
            let (attrs, closed) = attributes(&mut c, true)?;
            let e = Elem {
                name,
                attrs,
                children: Vec::new(),
            };
            if stack.is_empty() {
                seen_root = true;
            }
            if closed {
                match stack.last_mut() {
                    Some((p, _)) => p.children.push(Node::Elem(e)),
                    None => doc.children.push(Node::Elem(e)),
                }
            } else {
                stack.push((e, at));
            }
        } else {
            let end = c.rest().find('<').unwrap_or(c.rest().len());
            let raw = &c.rest()[..end];
            c.i += end;
            match stack.last_mut() {
                Some((e, _)) => {
                    if let Some(k) = raw.find("]]>") {
                        return c.err(at + k, "']]>' in text");
                    }
                    let t =
                        decode(raw, true).or_else(|m| c.err(at + raw.find('&').unwrap_or(0), m))?;
                    e.children.push(Node::Text(t));
                }
                None if raw.trim().is_empty() => {}
                None => {
                    let k = raw.len() - raw.trim_start().len();
                    return c.err(at + k, "text outside the root element");
                }
            }
        }
    }
    if let Some((e, start)) = stack.pop() {
        return c.err(start, format!("<{}> is not closed", e.name));
    }
    if !seen_root {
        return c.err(0, "no root element");
    }
    Ok(doc)
}

// ---------- HTML ----------

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];
const RAW: &[&str] = &["script", "style", "textarea", "title", "xmp", "noscript"];
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
];

/// Start tag `tag` closes these open elements first (implied end tags).
fn implied(tag: &str, open: &str) -> bool {
    match open {
        "p" => CLOSES_P.contains(&tag),
        "li" => tag == "li",
        "dt" | "dd" => matches!(tag, "dt" | "dd"),
        "tr" => tag == "tr",
        "td" | "th" => matches!(tag, "td" | "th" | "tr"),
        "option" => matches!(tag, "option" | "optgroup"),
        "thead" | "tbody" | "tfoot" => matches!(tag, "thead" | "tbody" | "tfoot"),
        _ => false,
    }
}

/// HTML as a browser reads it; never fails.
pub fn parse_html(text: &str) -> Document {
    let mut c = Cur {
        s: text.strip_prefix('\u{feff}').unwrap_or(text),
        i: 0,
    };
    let mut stack: Vec<Elem> = vec![Elem::new("")];
    fn close_top(stack: &mut Vec<Elem>) {
        if stack.len() > 1 {
            let e = stack.pop().unwrap();
            stack.last_mut().unwrap().children.push(Node::Elem(e));
        }
    }
    while c.i < c.s.len() {
        if c.starts("<!--") {
            c.i += 4;
            let t = c.until("-->").unwrap_or_else(|| {
                let r = c.rest();
                c.i = c.s.len();
                r
            });
            stack
                .last_mut()
                .unwrap()
                .children
                .push(Node::Comment(t.to_string()));
        } else if c.starts("<!") || c.starts("<?") {
            if c.until(">").is_none() {
                c.i = c.s.len();
            }
        } else if c.starts("</") && c.rest()[2..].starts_with(|ch: char| ch.is_ascii_alphabetic()) {
            c.i += 2;
            let name = c.name().to_ascii_lowercase();
            if c.until(">").is_none() {
                c.i = c.s.len();
            }
            if let Some(k) = stack.iter().rposition(|e| e.name == name) {
                if k > 0 {
                    while stack.len() > k {
                        close_top(&mut stack);
                    }
                }
            }
        } else if c.starts("<") && c.rest()[1..].starts_with(|ch: char| ch.is_ascii_alphabetic()) {
            c.i += 1;
            let name = c.name().to_ascii_lowercase();
            let (attrs, self_closed) = match attributes(&mut c, false) {
                Ok(x) => x,
                Err(_) => (Vec::new(), false),
            };
            while stack.len() > 1 && implied(&name, &stack.last().unwrap().name) {
                close_top(&mut stack);
            }
            let mut e = Elem {
                name: name.clone(),
                attrs,
                children: Vec::new(),
            };
            if VOID.contains(&name.as_str()) || self_closed {
                stack.last_mut().unwrap().children.push(Node::Elem(e));
            } else if RAW.contains(&name.as_str()) {
                let end = format!("</{name}");
                let r = c.rest();
                let k = r.to_ascii_lowercase().find(&end).unwrap_or(r.len());
                let body = &r[..k];
                let body = if matches!(name.as_str(), "textarea" | "title") {
                    decode(body, false).unwrap_or_default()
                } else {
                    body.to_string()
                };
                if !body.is_empty() {
                    e.children.push(Node::Text(body));
                }
                c.i += k;
                if c.i < c.s.len() && c.until(">").is_none() {
                    c.i = c.s.len();
                }
                stack.last_mut().unwrap().children.push(Node::Elem(e));
            } else {
                stack.push(e);
            }
        } else {
            let r = c.rest();
            // A '<' that starts no tag is text too.
            let end = if r.starts_with('<') {
                r[1..].find('<').map_or(r.len(), |k| k + 1)
            } else {
                r.find('<').unwrap_or(r.len())
            };
            let t = decode(&r[..end], false).unwrap_or_default();
            c.i += end;
            stack.last_mut().unwrap().children.push(Node::Text(t));
        }
    }
    while stack.len() > 1 {
        close_top(&mut stack);
    }
    stack.pop().unwrap()
}

// ---------- writing ----------

/// One element as markup, on one line.
pub fn outer(e: &Elem) -> String {
    let mut o = String::new();
    write_elem(e, &mut o, None);
    o
}

fn write_elem(e: &Elem, o: &mut String, indent: Option<usize>) {
    let pad = |o: &mut String, d: usize| {
        o.push('\n');
        o.push_str(&"  ".repeat(d));
    };
    o.push('<');
    o.push_str(&e.name);
    for (k, v) in &e.attrs {
        o.push_str(&format!(" {k}=\"{}\"", escape(v, true)));
    }
    if e.children.is_empty() {
        o.push_str("/>");
        return;
    }
    o.push('>');
    let only_text = e.children.iter().all(|n| matches!(n, Node::Text(_)));
    for n in &e.children {
        match n {
            Node::Text(t) if indent.is_some() && !only_text && t.trim().is_empty() => {}
            Node::Text(t) => {
                if let (Some(d), false) = (indent, only_text) {
                    pad(o, d + 1);
                    o.push_str(&escape(t.trim(), false));
                } else {
                    o.push_str(&escape(t, false));
                }
            }
            Node::Comment(t) => {
                if let (Some(d), false) = (indent, only_text) {
                    pad(o, d + 1);
                }
                o.push_str(&format!("<!--{t}-->"));
            }
            Node::Elem(c) => {
                if let Some(d) = indent {
                    pad(o, d + 1);
                    write_elem(c, o, Some(d + 1));
                } else {
                    write_elem(c, o, None);
                }
            }
        }
    }
    if let (Some(d), false) = (indent, only_text) {
        pad(o, d);
    }
    o.push_str(&format!("</{}>", e.name));
}

/// A document as indented XML with a declaration.
pub fn write_xml(d: &Document) -> String {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    for n in &d.children {
        match n {
            Node::Elem(e) => write_elem(e, &mut o, Some(0)),
            Node::Comment(t) => o.push_str(&format!("<!--{t}-->")),
            Node::Text(_) => continue,
        }
        o.push('\n');
    }
    o
}

// ---------- values ----------

fn elem_value(e: &Elem) -> Value {
    let mut o: Vec<(String, Value)> = e
        .attrs
        .iter()
        .map(|(k, v)| (format!("@{k}"), Value::Str(v.clone())))
        .collect();
    let mut text = String::new();
    for n in &e.children {
        match n {
            Node::Text(t) => text.push_str(t),
            Node::Elem(c) => {
                let v = elem_value(c);
                match o.iter_mut().find(|(k, _)| *k == c.name) {
                    Some((_, Value::Array(a)))
                        if e.elems().filter(|x| x.name == c.name).count() > 1 =>
                    {
                        a.push(v)
                    }
                    Some(_) => {}
                    None => {
                        if e.elems().filter(|x| x.name == c.name).count() > 1 {
                            o.push((c.name.clone(), Value::Array(vec![v])));
                        } else {
                            o.push((c.name.clone(), v));
                        }
                    }
                }
            }
            Node::Comment(_) => {}
        }
    }
    let text = text.trim();
    if o.is_empty() {
        return Value::Str(text.to_string());
    }
    if !text.is_empty() {
        o.push(("#text".into(), Value::Str(text.to_string())));
    }
    Value::Object(o)
}

/// A document as a value: `{ root: … }`.
pub fn to_value(d: &Document) -> Value {
    Value::Object(d.elems().map(|e| (e.name.clone(), elem_value(e))).collect())
}

fn xml_name(k: &str) -> String {
    let mut s: String = k
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !s.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        s.insert(0, '_');
    }
    s
}

fn scalar(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Str(s) => s.clone(),
        _ => String::new(),
    }
}

fn value_elems(name: &str, v: &Value, out: &mut Vec<Node>) {
    match v {
        Value::Array(a) => {
            for x in a {
                value_elems(name, x, out);
            }
        }
        Value::Object(o) => {
            let mut e = Elem::new(&xml_name(name));
            for (k, x) in o {
                if let Some(a) = k.strip_prefix('@') {
                    e.attrs.push((xml_name(a), scalar(x)));
                } else if k == "#text" {
                    e.children.push(Node::Text(scalar(x)));
                } else {
                    value_elems(k, x, &mut e.children);
                }
            }
            out.push(Node::Elem(e));
        }
        _ => {
            let mut e = Elem::new(&xml_name(name));
            let t = scalar(v);
            if !t.is_empty() {
                e.children.push(Node::Text(t));
            }
            out.push(Node::Elem(e));
        }
    }
}

/// A value as a document: an object with one key is the root element;
/// anything else goes inside `<root>`.
pub fn from_value(v: &Value) -> Document {
    let mut d = Elem::new("");
    match v {
        Value::Object(o)
            if o.len() == 1
                && !o[0].0.starts_with(['@', '#'])
                && !matches!(o[0].1, Value::Array(_)) =>
        {
            value_elems(&o[0].0, &o[0].1, &mut d.children);
        }
        _ => value_elems("root", v, &mut d.children),
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_errors() {
        let e = parse_xml("<a>\n  <b>\n</a>").unwrap_err();
        assert_eq!((e.line, e.col), (3, 1), "{e}");
        assert!(e.message.contains("does not close <b>"));
        assert!(
            parse_xml("<a x=1/>")
                .unwrap_err()
                .message
                .contains("quotes")
        );
        assert!(
            parse_xml("<a>&nbsp;</a>")
                .unwrap_err()
                .message
                .contains("unknown entity")
        );
        assert!(
            parse_xml("<a/><b/>")
                .unwrap_err()
                .message
                .contains("second root")
        );
        assert!(parse_xml("<a>").unwrap_err().message.contains("not closed"));
        assert!(
            parse_xml("<a x='1' x='2'/>")
                .unwrap_err()
                .message
                .contains("duplicate")
        );
        assert!(parse_xml("<?xml version=\"1.0\"?>\n<!DOCTYPE a [<!ENTITY x \"y\">]>\n<a><![CDATA[<raw>]]><!-- c --></a>\n").is_ok());
    }

    #[test]
    fn xml_values_round_trip() {
        let d = parse_xml("<cfg v=\"2\"><item id=\"1\">a &amp; b</item><item id=\"2\">c</item><name>x</name></cfg>").unwrap();
        let v = to_value(&d);
        let cfg = v.get("cfg").unwrap();
        assert_eq!(cfg.get("@v").unwrap().as_str(), Some("2"));
        let Value::Array(items) = cfg.get("item").unwrap() else {
            panic!()
        };
        assert_eq!(items[0].get("#text").unwrap().as_str(), Some("a & b"));
        assert_eq!(cfg.get("name").unwrap().as_str(), Some("x"));
        let back = parse_xml(&write_xml(&from_value(&v))).unwrap();
        assert_eq!(to_value(&back), v);
    }

    #[test]
    fn html_is_forgiving() {
        let d = parse_html(
            "<!DOCTYPE html><HTML><body><p>One<p>Two<br>three<ul><li>a<li>b</ul><script>if (a < b) {}</script><img src=x.png alt=pic></body>",
        );
        let html = root(&d).unwrap();
        assert_eq!(html.name, "html");
        let body = html.elems().find(|e| e.name == "body").unwrap();
        let names: Vec<&str> = body.elems().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["p", "p", "ul", "script", "img"]);
        let ul = body.elems().find(|e| e.name == "ul").unwrap();
        assert_eq!(ul.elems().count(), 2);
        assert_eq!(body.elems().nth(3).unwrap().text(), "if (a < b) {}");
        assert_eq!(body.elems().nth(4).unwrap().attr("alt"), Some("pic"));
        assert_eq!(body.elems().nth(1).unwrap().text(), "Twothree");
        // Text that starts with a character of several bytes, and a stray <.
        let d = parse_html("<p>Два < три</p>");
        assert_eq!(root(&d).unwrap().text(), "Два < три");
    }
}
