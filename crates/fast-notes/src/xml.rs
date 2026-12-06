// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small XML tree that keeps everything it does not understand, so files
//! written back lose nothing (KeePass and CherryTree documents).

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Elem(Elem),
    Text(String),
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

    pub fn set_attr(&mut self, k: &str, v: &str) {
        match self.attrs.iter_mut().find(|(a, _)| a == k) {
            Some(p) => p.1 = v.into(),
            None => self.attrs.push((k.into(), v.into())),
        }
    }

    pub fn remove_attr(&mut self, k: &str) {
        self.attrs.retain(|(a, _)| a != k);
    }

    pub fn elems(&self) -> impl Iterator<Item = &Elem> {
        self.children.iter().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            _ => None,
        })
    }

    pub fn elems_mut(&mut self) -> impl Iterator<Item = &mut Elem> {
        self.children.iter_mut().filter_map(|n| match n {
            Node::Elem(e) => Some(e),
            _ => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Elem> {
        self.elems().find(|e| e.name == name)
    }

    pub fn child_mut(&mut self, name: &str) -> Option<&mut Elem> {
        self.elems_mut().find(|e| e.name == name)
    }

    /// The child, created at the end when missing.
    pub fn child_or_add(&mut self, name: &str) -> &mut Elem {
        if self.child(name).is_none() {
            self.children.push(Node::Elem(Elem::new(name)));
        }
        self.child_mut(name).unwrap()
    }

    pub fn text(&self) -> String {
        let mut s = String::new();
        for n in &self.children {
            if let Node::Text(t) = n {
                s.push_str(t);
            }
        }
        s
    }

    pub fn set_text(&mut self, t: &str) {
        self.children.retain(|n| matches!(n, Node::Elem(_)));
        if !t.is_empty() {
            self.children.insert(0, Node::Text(t.into()));
        }
    }

    pub fn child_text(&self, name: &str) -> String {
        self.child(name).map(Elem::text).unwrap_or_default()
    }

    /// Overwrite every text and attribute value with zeros (a decrypted
    /// database before it is freed).
    pub fn wipe(&mut self) {
        use zeroize::Zeroize;
        for (_, v) in &mut self.attrs {
            v.zeroize();
        }
        for n in &mut self.children {
            match n {
                Node::Text(t) => t.zeroize(),
                Node::Elem(e) => e.wipe(),
            }
        }
    }
}

// ---------- parsing ----------

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|&e| e <= 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn escape(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' if attr => out.push_str("&quot;"),
            '\n' if attr => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

/// The root element; the prolog, comments and processing instructions are dropped.
pub fn parse(src: &str) -> Result<Elem, String> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let b = src.as_bytes();
    let mut i = 0;
    let mut stack: Vec<Elem> = vec![Elem::new("#document")];
    while i < b.len() {
        if b[i] != b'<' {
            let end = src[i..].find('<').map_or(b.len(), |e| i + e);
            let text = unescape(&src[i..end]);
            if stack.len() > 1 {
                stack.last_mut().unwrap().children.push(Node::Text(text));
            }
            i = end;
            continue;
        }
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").ok_or("unclosed comment")? + 3;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").ok_or("unclosed CDATA")?;
            let text = rest[9..end].to_string();
            stack.last_mut().unwrap().children.push(Node::Text(text));
            i += end + 3;
        } else if rest.starts_with("<?") {
            i += rest.find("?>").ok_or("unclosed declaration")? + 2;
        } else if rest.starts_with("<!") {
            i += rest.find('>').ok_or("unclosed declaration")? + 1;
        } else if rest.starts_with("</") {
            let end = rest.find('>').ok_or("unclosed tag")?;
            let name = rest[2..end].trim();
            let e = stack.pop().ok_or("unbalanced")?;
            if e.name != name || stack.is_empty() {
                return Err(format!("</{name}> does not close <{}>", e.name));
            }
            stack.last_mut().unwrap().children.push(Node::Elem(e));
            i += end + 1;
        } else {
            // Start tag; quotes may contain '>'.
            let mut j = 1;
            let mut quote = None;
            while j < rest.len() {
                let c = rest.as_bytes()[j];
                match quote {
                    Some(q) if c == q => quote = None,
                    Some(_) => {}
                    None if c == b'"' || c == b'\'' => quote = Some(c),
                    None if c == b'>' => break,
                    None => {}
                }
                j += 1;
            }
            if j >= rest.len() {
                return Err("unclosed tag".into());
            }
            let inner = &rest[1..j];
            let self_closing = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let name_end = inner
                .find(|c: char| c.is_whitespace())
                .unwrap_or(inner.len());
            let mut e = Elem::new(&inner[..name_end]);
            let mut a = inner[name_end..].trim_start();
            while !a.is_empty() {
                let eq = a.find('=').ok_or("bad attribute")?;
                let key = a[..eq].trim().to_string();
                let v = a[eq + 1..].trim_start();
                let q = v.chars().next().ok_or("bad attribute")?;
                if q != '"' && q != '\'' {
                    return Err("bad attribute".into());
                }
                let close = v[1..].find(q).ok_or("bad attribute")? + 1;
                e.attrs.push((key, unescape(&v[1..close])));
                a = v[close + 1..].trim_start();
            }
            if self_closing {
                stack.last_mut().unwrap().children.push(Node::Elem(e));
            } else {
                stack.push(e);
            }
            i += j + 1;
        }
    }
    if stack.len() != 1 {
        return Err("unclosed elements".into());
    }
    let doc = stack.pop().unwrap();
    doc.children
        .into_iter()
        .find_map(|n| match n {
            Node::Elem(e) => Some(e),
            _ => None,
        })
        .ok_or_else(|| "no root element".into())
}

// ---------- writing ----------

fn write_elem(e: &Elem, out: &mut String, depth: usize, indent: bool) {
    let pad = |out: &mut String, d: usize| {
        if indent {
            out.push('\n');
            for _ in 0..d {
                out.push('\t');
            }
        }
    };
    out.push('<');
    out.push_str(&e.name);
    for (k, v) in &e.attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&escape(v, true));
        out.push('"');
    }
    if e.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    // Elements with text keep their whitespace exactly.
    let mixed = e.children.iter().any(|n| match n {
        Node::Text(t) => !t.trim().is_empty(),
        _ => false,
    });
    let indent_children = indent && !mixed;
    for n in &e.children {
        match n {
            Node::Elem(c) => {
                pad_if(out, indent_children, depth + 1);
                write_elem(c, out, depth + 1, indent_children);
            }
            Node::Text(t) => {
                if !indent_children {
                    out.push_str(&escape(t, false));
                }
            }
        }
    }
    if indent_children {
        pad(out, depth);
    }
    out.push_str("</");
    out.push_str(&e.name);
    out.push('>');
}

fn pad_if(out: &mut String, on: bool, d: usize) {
    if on {
        out.push('\n');
        for _ in 0..d {
            out.push('\t');
        }
    }
}

/// With an XML declaration; tab-indented where elements hold only elements.
pub fn write(root: &Elem) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    write_elem(root, &mut out, 0, true);
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let src = "<?xml version=\"1.0\"?>\n<!-- c --><a x=\"1 &amp; 2\" y='q\"'>\n\t<b>t &lt;x&gt; &#1046;</b>\n\t<c/>\n\t<d><![CDATA[<raw>]]></d>\n</a>";
        let root = parse(src).unwrap();
        assert_eq!(root.attr("x"), Some("1 & 2"));
        assert_eq!(root.attr("y"), Some("q\""));
        assert_eq!(root.child_text("b"), "t <x> Ж");
        assert_eq!(root.child_text("d"), "<raw>");
        let again = parse(&write(&root)).unwrap();
        assert_eq!(again.child_text("b"), "t <x> Ж");
        assert_eq!(again.child_text("d"), "<raw>");
        assert!(again.child("c").is_some());
        assert!(parse("<a><b></a>").is_err());
    }

    #[test]
    fn text_keeps_whitespace() {
        let mut e = Elem::new("v");
        e.set_text("  two\n lines ");
        let w = write(&e);
        assert_eq!(parse(&w).unwrap().text(), "  two\n lines ");
    }
}
