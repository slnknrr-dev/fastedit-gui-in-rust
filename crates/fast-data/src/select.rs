// SPDX-License-Identifier: AGPL-3.0-or-later
//! CSS-like selectors over XML and HTML.
//!
//! - `tag`, `*`, `#id`, `.class`, `[attr]`, `[attr=v]` (and `~=` `|=` `^=`
//!   `$=` `*=`), `:first-child`, `:last-child`, `:nth-child(2|odd|even|2n+1)`;
//! - combinators: space (descendant), `>` (child), `+` (next sibling), `~`
//!   (later sibling); `,` between alternatives;
//! - a namespaced XML name as `ns|tag`;
//! - at the end, what to print: `@attr` or `::attr(name)` an attribute,
//!   `::text` the text (the default), `::html` the element's markup.

use crate::markup::{Elem, outer};

/// What to take from a matched element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    Text,
    Html,
    Attr(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Has,
    Eq,
    Word,
    Dash,
    Prefix,
    Suffix,
    Contains,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, Op, String)>,
    /// (a, b) of an+b; first-child is (0, 1); last-child is flagged.
    nth: Option<(i64, i64)>,
    last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Comb {
    Descendant,
    Child,
    Next,
    Later,
}

#[derive(Clone, Debug, PartialEq)]
struct Complex {
    /// The first compound, then (combinator, compound) pairs.
    first: Compound,
    rest: Vec<(Comb, Compound)>,
}

/// A parsed selector list and its output.
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    alts: Vec<Complex>,
    pub output: Output,
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '\\')
}

struct P<'a> {
    s: &'a [char],
    i: usize,
}

impl P<'_> {
    fn at(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn ws(&mut self) -> bool {
        let s = self.i;
        while self.at().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
        self.i > s
    }
    fn ident(&mut self) -> String {
        let mut o = String::new();
        while let Some(c) = self.at() {
            if c == '\\' {
                self.i += 1;
                if let Some(n) = self.at() {
                    o.push(n);
                    self.i += 1;
                }
            } else if ident_char(c) {
                o.push(c);
                self.i += 1;
            } else {
                break;
            }
        }
        o
    }
    fn err<T>(&self, m: &str) -> Result<T, String> {
        Err(format!("selector, at {}: {m}", self.i + 1))
    }
}

fn nth(arg: &str) -> Option<(i64, i64)> {
    let a = arg.replace(' ', "").to_ascii_lowercase();
    match a.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    if let Ok(b) = a.parse() {
        return Some((0, b));
    }
    let (an, b) = a.split_once('n')?;
    let an = match an {
        "" | "+" => 1,
        "-" => -1,
        x => x.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.parse().ok()? };
    Some((an, b))
}

fn compound(p: &mut P) -> Result<Option<Compound>, String> {
    let mut c = Compound::default();
    let start = p.i;
    if p.at() == Some('*') {
        p.i += 1;
    } else if p.at().is_some_and(ident_char) {
        let mut t = p.ident();
        if p.at() == Some('|') && p.s.get(p.i + 1) != Some(&'=') {
            p.i += 1;
            t = format!("{t}:{}", p.ident());
        }
        c.tag = Some(t);
    }
    loop {
        match p.at() {
            Some('#') => {
                p.i += 1;
                c.id = Some(p.ident());
            }
            Some('.') => {
                p.i += 1;
                c.classes.push(p.ident());
            }
            Some('[') => {
                p.i += 1;
                p.ws();
                let mut name = p.ident();
                if p.at() == Some('|') && p.s.get(p.i + 1) != Some(&'=') {
                    p.i += 1;
                    name = format!("{name}:{}", p.ident());
                }
                p.ws();
                let op = match (p.at(), p.s.get(p.i + 1)) {
                    (Some(']'), _) => Op::Has,
                    (Some('='), _) => Op::Eq,
                    (Some('~'), Some('=')) => Op::Word,
                    (Some('|'), Some('=')) => Op::Dash,
                    (Some('^'), Some('=')) => Op::Prefix,
                    (Some('$'), Some('=')) => Op::Suffix,
                    (Some('*'), Some('=')) => Op::Contains,
                    _ => return p.err("an attribute operator or ] is expected"),
                };
                p.i += match op {
                    Op::Has => 0,
                    Op::Eq => 1,
                    _ => 2,
                };
                p.ws();
                let value = match p.at() {
                    Some(']') => String::new(),
                    Some(q @ ('"' | '\'')) => {
                        p.i += 1;
                        let mut v = String::new();
                        while let Some(ch) = p.at() {
                            p.i += 1;
                            if ch == q {
                                break;
                            }
                            v.push(ch);
                        }
                        v
                    }
                    _ => p.ident(),
                };
                p.ws();
                if p.at() != Some(']') {
                    return p.err("] is expected");
                }
                p.i += 1;
                c.attrs.push((name, op, value));
            }
            Some(':') if p.s.get(p.i + 1) != Some(&':') => {
                p.i += 1;
                let name = p.ident().to_ascii_lowercase();
                match name.as_str() {
                    "first-child" => c.nth = Some((0, 1)),
                    "last-child" => c.last = true,
                    "nth-child" => {
                        if p.at() != Some('(') {
                            return p.err("( is expected");
                        }
                        p.i += 1;
                        let mut arg = String::new();
                        while let Some(ch) = p.at() {
                            p.i += 1;
                            if ch == ')' {
                                break;
                            }
                            arg.push(ch);
                        }
                        c.nth = Some(nth(&arg).ok_or(format!("selector: bad :nth-child({arg})"))?);
                    }
                    _ => return p.err(&format!("unknown :{name}")),
                }
            }
            _ => break,
        }
    }
    Ok((p.i > start).then_some(c))
}

impl Selector {
    pub fn parse(src: &str) -> Result<Selector, String> {
        let chars: Vec<char> = src.trim().chars().collect();
        let mut p = P { s: &chars, i: 0 };
        let mut alts = Vec::new();
        let mut output = Output::Text;
        loop {
            p.ws();
            let Some(first) = compound(&mut p)? else {
                return p.err("an element is expected");
            };
            let mut cx = Complex {
                first,
                rest: Vec::new(),
            };
            loop {
                let spaced = p.ws();
                let comb = match p.at() {
                    Some('>') => Comb::Child,
                    Some('+') => Comb::Next,
                    Some('~') => Comb::Later,
                    _ if spaced && p.at().is_some_and(|c| c != ',' && c != '@' && c != ':') => {
                        Comb::Descendant
                    }
                    _ => break,
                };
                if comb != Comb::Descendant {
                    p.i += 1;
                    p.ws();
                }
                match compound(&mut p)? {
                    Some(c) => cx.rest.push((comb, c)),
                    None => return p.err("an element is expected after the combinator"),
                }
            }
            alts.push(cx);
            p.ws();
            match p.at() {
                Some(',') => {
                    p.i += 1;
                    continue;
                }
                Some('@') => {
                    // The rest is the attribute name, `xmlns:x` included.
                    output = Output::Attr(
                        chars[p.i + 1..]
                            .iter()
                            .collect::<String>()
                            .trim()
                            .to_string(),
                    );
                    p.i = chars.len();
                }
                Some(':') => {
                    let rest: String = chars[p.i..].iter().collect();
                    output = if rest == "::text" {
                        Output::Text
                    } else if rest == "::html" {
                        Output::Html
                    } else if let Some(a) = rest
                        .strip_prefix("::attr(")
                        .and_then(|r| r.strip_suffix(')'))
                    {
                        Output::Attr(a.trim().to_string())
                    } else {
                        return p.err("::text, ::html or ::attr(name) is expected");
                    };
                    p.i = chars.len();
                }
                _ => {}
            }
            p.ws();
            if p.i < chars.len() {
                return p.err("unexpected character");
            }
            break;
        }
        Ok(Selector { alts, output })
    }
}

/// The elements of a document in order, with their parents and places.
struct Flat<'a> {
    e: Vec<&'a Elem>,
    parent: Vec<Option<usize>>,
    /// Index among the parent's element children, and their count.
    pos: Vec<(usize, usize)>,
    /// Element siblings before this one, nearest first... as indices.
    prev: Vec<Option<usize>>,
}

fn flatten(root: &Elem) -> Flat<'_> {
    let mut f = Flat {
        e: Vec::new(),
        parent: Vec::new(),
        pos: Vec::new(),
        prev: Vec::new(),
    };
    fn walk<'a>(e: &'a Elem, parent: Option<usize>, f: &mut Flat<'a>) {
        let kids: Vec<&Elem> = e.elems().collect();
        let n = kids.len();
        let mut prev = None;
        for (i, k) in kids.into_iter().enumerate() {
            let me = f.e.len();
            f.e.push(k);
            f.parent.push(parent);
            f.pos.push((i, n));
            f.prev.push(prev);
            prev = Some(me);
            walk(k, Some(me), f);
        }
    }
    walk(root, None, &mut f);
    f
}

fn matches_compound(c: &Compound, e: &Elem, pos: (usize, usize), html: bool) -> bool {
    let eq = |a: &str, b: &str| {
        if html {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    if let Some(t) = &c.tag {
        if !eq(t, &e.name) {
            return false;
        }
    }
    if let Some(id) = &c.id {
        if e.attr("id") != Some(id.as_str()) {
            return false;
        }
    }
    if !c.classes.is_empty() {
        let cls: Vec<&str> = e.attr("class").unwrap_or("").split_whitespace().collect();
        if !c.classes.iter().all(|x| cls.contains(&x.as_str())) {
            return false;
        }
    }
    for (name, op, v) in &c.attrs {
        let Some(a) = e
            .attrs
            .iter()
            .find(|(k, _)| eq(k, name))
            .map(|(_, v)| v.as_str())
        else {
            return false;
        };
        let ok = match op {
            Op::Has => true,
            Op::Eq => a == v,
            Op::Word => a.split_whitespace().any(|w| w == v),
            Op::Dash => a == v || a.starts_with(&format!("{v}-")),
            Op::Prefix => !v.is_empty() && a.starts_with(v.as_str()),
            Op::Suffix => !v.is_empty() && a.ends_with(v.as_str()),
            Op::Contains => !v.is_empty() && a.contains(v.as_str()),
        };
        if !ok {
            return false;
        }
    }
    if let Some((a, b)) = c.nth {
        let n = pos.0 as i64 + 1;
        let ok = if a == 0 {
            n == b
        } else {
            (n - b) % a == 0 && (n - b) / a >= 0
        };
        if !ok {
            return false;
        }
    }
    if c.last && pos.0 + 1 != pos.1 {
        return false;
    }
    true
}

/// Does element `i` match `cx`, checked right to left.
fn matches_complex(cx: &Complex, f: &Flat, i: usize, html: bool) -> bool {
    let mut parts: Vec<(Option<Comb>, &Compound)> = vec![(None, &cx.first)];
    parts.extend(cx.rest.iter().map(|(c, x)| (Some(*c), x)));
    fn at(parts: &[(Option<Comb>, &Compound)], k: usize, f: &Flat, i: usize, html: bool) -> bool {
        let (comb, c) = parts[k];
        if !matches_compound(c, f.e[i], f.pos[i], html) {
            return false;
        }
        let Some(comb) = comb else { return true };
        match comb {
            Comb::Child => f.parent[i].is_some_and(|p| at(parts, k - 1, f, p, html)),
            Comb::Descendant => {
                let mut p = f.parent[i];
                while let Some(x) = p {
                    if at(parts, k - 1, f, x, html) {
                        return true;
                    }
                    p = f.parent[x];
                }
                false
            }
            Comb::Next => f.prev[i].is_some_and(|p| at(parts, k - 1, f, p, html)),
            Comb::Later => {
                let mut p = f.prev[i];
                while let Some(x) = p {
                    if at(parts, k - 1, f, x, html) {
                        return true;
                    }
                    p = f.prev[x];
                }
                false
            }
        }
    }
    at(&parts, parts.len() - 1, f, i, html)
}

/// Elements of `doc` that match, in document order.
pub fn select<'a>(doc: &'a Elem, sel: &Selector, html: bool) -> Vec<&'a Elem> {
    let f = flatten(doc);
    (0..f.e.len())
        .filter(|&i| sel.alts.iter().any(|cx| matches_complex(cx, &f, i, html)))
        .map(|i| f.e[i])
        .collect()
}

/// What the selector's output asks for from each element; elements without
/// the attribute give nothing.
pub fn extract(elems: &[&Elem], out: &Output) -> Vec<String> {
    elems
        .iter()
        .filter_map(|e| match out {
            Output::Text => Some(e.text()),
            Output::Html => Some(outer(e)),
            Output::Attr(a) => e.attr(a).map(str::to_string),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markup::{parse_html, parse_xml};

    fn run(doc: &Elem, s: &str, html: bool) -> Vec<String> {
        let sel = Selector::parse(s).unwrap();
        extract(&select(doc, &sel, html), &sel.output)
    }

    #[test]
    fn html_selectors() {
        let d = parse_html(
            "<div id=main class='a b'><ul><li><a href='/1'>One</a><li class=x><a href='/2'>Two</a>\
             <li><a href='https://e.com'>Three</a></ul><p>P1</p><p>P2</p></div><p>out</p>",
        );
        assert_eq!(run(&d, "#main li > a", true), ["One", "Two", "Three"]);
        assert_eq!(run(&d, "div.a.b li.x a@href", true), ["/2"]);
        assert_eq!(
            run(&d, "a[href^=https]::attr(href)", true),
            ["https://e.com"]
        );
        assert_eq!(run(&d, "li:nth-child(odd) a", true), ["One", "Three"]);
        assert_eq!(run(&d, "li:last-child a", true), ["Three"]);
        assert_eq!(run(&d, "ul + p", true), ["P1"]);
        assert_eq!(run(&d, "ul ~ p", true), ["P1", "P2"]);
        assert_eq!(
            run(&d, "div > p:first-child, body > p", true),
            Vec::<String>::new()
        );
        assert_eq!(run(&d, "LI.x A::html", true), ["<a href=\"/2\">Two</a>"]);
        assert!(Selector::parse("a[").is_err());
        assert!(Selector::parse("a:hover").is_err());
    }

    #[test]
    fn xml_selectors() {
        let d = parse_xml("<feed xmlns:x=\"u\"><entry><x:id>1</x:id><title>A</title></entry><entry><x:id>2</x:id></entry></feed>").unwrap();
        assert_eq!(run(&d, "entry > x|id", false), ["1", "2"]);
        assert_eq!(run(&d, "entry title", false), ["A"]);
        assert_eq!(run(&d, "Entry", false), Vec::<String>::new());
        assert_eq!(run(&d, "feed@xmlns:x", false), ["u"]);
    }
}
