// SPDX-License-Identifier: AGPL-3.0-or-later
//! Values by path: `some>path>0>value`. A segment is an object key, an
//! array index (negative counts from the end) or `*` for every child;
//! `\>` and `\*` stand for the characters themselves in a key.

use crate::Value;

#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Key(String),
    Any,
}

fn segments(path: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut literal = false;
    let mut chars = path.chars().peekable();
    let flush = |cur: &mut String, literal: &mut bool, out: &mut Vec<Seg>| {
        let t = cur.trim();
        if t == "*" && !*literal {
            out.push(Seg::Any);
        } else if !t.is_empty() || *literal {
            out.push(Seg::Key(t.to_string()));
        }
        cur.clear();
        *literal = false;
    };
    while let Some(c) = chars.next() {
        match c {
            '\\' if matches!(chars.peek(), Some('>' | '*' | '\\')) => {
                cur.push(chars.next().unwrap());
                literal = true;
            }
            '>' => flush(&mut cur, &mut literal, &mut out),
            c => cur.push(c),
        }
    }
    flush(&mut cur, &mut literal, &mut out);
    out
}

/// Every value at `path` (more than one with `*`). An empty path is the
/// whole document.
pub fn query<'a>(root: &'a Value, path: &str) -> Vec<&'a Value> {
    let mut cur = vec![root];
    for seg in segments(path) {
        let mut next = Vec::new();
        for v in cur {
            match (&seg, v) {
                (Seg::Any, Value::Array(a)) => next.extend(a.iter()),
                (Seg::Any, Value::Object(o)) => next.extend(o.iter().map(|(_, x)| x)),
                (Seg::Key(k), Value::Object(o)) => {
                    if let Some((_, x)) = o.iter().find(|(n, _)| n == k) {
                        next.push(x);
                    }
                }
                (Seg::Key(k), Value::Array(a)) => {
                    if let Ok(i) = k.parse::<i64>() {
                        let i = if i < 0 { a.len() as i64 + i } else { i };
                        if let Some(x) = usize::try_from(i).ok().and_then(|i| a.get(i)) {
                            next.push(x);
                        }
                    }
                }
                _ => {}
            }
        }
        cur = next;
    }
    cur
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn paths() {
        let v = json::parse(
            r#"{"some": {"path": [{"to": {"value": 42}}, {"to": {"value": 7}}]}, "a>b": "k"}"#,
        )
        .unwrap();
        assert_eq!(query(&v, "some>path>0>to>value"), [&Value::Int(42)]);
        assert_eq!(
            query(&v, " some > path > -1 > to > value "),
            [&Value::Int(7)]
        );
        assert_eq!(
            query(&v, "some>path>*>to>value"),
            [&Value::Int(42), &Value::Int(7)]
        );
        assert_eq!(query(&v, "a\\>b"), [&Value::Str("k".into())]);
        assert!(query(&v, "some>nope").is_empty());
        assert_eq!(query(&v, "").len(), 1);
    }
}
