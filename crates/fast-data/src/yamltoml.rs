// SPDX-License-Identifier: AGPL-3.0-or-later
//! TOML (the `toml` crate) and YAML (`yaml-rust2`) to and from the value
//! model.

use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

use crate::{Error, Value, line_col};

// ---------- TOML ----------

fn from_toml(v: toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::Str(s),
        toml::Value::Integer(n) => Value::Int(n),
        toml::Value::Float(f) => Value::Float(f),
        toml::Value::Boolean(b) => Value::Bool(b),
        // Dates and times have no type of their own in the model.
        toml::Value::Datetime(d) => Value::Str(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.into_iter().map(from_toml).collect()),
        toml::Value::Table(t) => {
            Value::Object(t.into_iter().map(|(k, v)| (k, from_toml(v))).collect())
        }
    }
}

pub fn parse_toml(text: &str) -> Result<Value, Error> {
    match toml::from_str::<toml::Table>(text) {
        Ok(t) => Ok(from_toml(toml::Value::Table(t))),
        Err(e) => {
            let (line, col) = e.span().map_or((0, 0), |s| line_col(text, s.start));
            Err(Error {
                line,
                col,
                message: e.message().trim().to_string(),
            })
        }
    }
}

fn to_toml(v: &Value, at: &str) -> Result<toml::Value, String> {
    Ok(match v {
        Value::Null => return Err(format!("TOML has no null ({at})")),
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Int(n) => toml::Value::Integer(*n),
        Value::Float(f) => toml::Value::Float(*f),
        Value::Str(s) => toml::Value::String(s.clone()),
        Value::Array(a) => toml::Value::Array(
            a.iter()
                .enumerate()
                .map(|(i, x)| to_toml(x, &format!("{at}>{i}")))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => {
            let mut t = toml::Table::new();
            for (k, x) in o {
                // Null members are left out, as TOML cannot hold them.
                if *x == Value::Null {
                    continue;
                }
                t.insert(k.clone(), to_toml(x, &format!("{at}>{k}"))?);
            }
            toml::Value::Table(t)
        }
    })
}

pub fn write_toml(v: &Value) -> Result<String, String> {
    match to_toml(v, "")? {
        toml::Value::Table(t) => toml::to_string_pretty(&t).map_err(|e| e.to_string()),
        _ => Err("TOML needs a table (an object) at the top.".into()),
    }
}

// ---------- YAML ----------

fn from_yaml(y: Yaml) -> Value {
    match y {
        Yaml::Real(s) => s
            .parse::<f64>()
            .map(Value::Float)
            .unwrap_or(match s.as_str() {
                ".inf" | ".Inf" | ".INF" | "+.inf" => Value::Float(f64::INFINITY),
                "-.inf" | "-.Inf" | "-.INF" => Value::Float(f64::NEG_INFINITY),
                _ => Value::Float(f64::NAN),
            }),
        Yaml::Integer(n) => Value::Int(n),
        Yaml::String(s) => Value::Str(s),
        Yaml::Boolean(b) => Value::Bool(b),
        Yaml::Array(a) => Value::Array(a.into_iter().map(from_yaml).collect()),
        Yaml::Hash(h) => Value::Object(
            h.into_iter()
                .map(|(k, v)| {
                    let key = match k {
                        Yaml::String(s) | Yaml::Real(s) => s,
                        Yaml::Integer(n) => n.to_string(),
                        Yaml::Boolean(b) => b.to_string(),
                        Yaml::Null => "null".into(),
                        other => format!("{other:?}"),
                    };
                    (key, from_yaml(v))
                })
                .collect(),
        ),
        Yaml::Null | Yaml::BadValue | Yaml::Alias(_) => Value::Null,
    }
}

/// The first document; several documents become an array.
pub fn parse_yaml(text: &str) -> Result<Value, Error> {
    match YamlLoader::load_from_str(text) {
        Ok(mut docs) => Ok(match docs.len() {
            0 => Value::Null,
            1 => from_yaml(docs.remove(0)),
            _ => Value::Array(docs.into_iter().map(from_yaml).collect()),
        }),
        Err(e) => Err(Error {
            line: e.marker().line(),
            col: e.marker().col() + 1,
            message: e.info().to_string(),
        }),
    }
}

fn to_yaml(v: &Value) -> Yaml {
    match v {
        Value::Null => Yaml::Null,
        Value::Bool(b) => Yaml::Boolean(*b),
        Value::Int(n) => Yaml::Integer(*n),
        Value::Float(f) => Yaml::Real(if f.is_finite() {
            let s = format!("{f}");
            if s.contains(['.', 'e']) {
                s
            } else {
                format!("{s}.0")
            }
        } else if f.is_nan() {
            ".nan".into()
        } else if *f > 0.0 {
            ".inf".into()
        } else {
            "-.inf".into()
        }),
        Value::Str(s) => Yaml::String(s.clone()),
        Value::Array(a) => Yaml::Array(a.iter().map(to_yaml).collect()),
        Value::Object(o) => Yaml::Hash(
            o.iter()
                .map(|(k, x)| (Yaml::String(k.clone()), to_yaml(x)))
                .collect(),
        ),
    }
}

pub fn write_yaml(v: &Value) -> Result<String, String> {
    let mut out = String::new();
    let mut e = YamlEmitter::new(&mut out);
    e.multiline_strings(true);
    e.dump(&to_yaml(v)).map_err(|e| format!("{e:?}"))?;
    let out = out.strip_prefix("---\n").unwrap_or(&out).to_string();
    Ok(out + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_round_trip_and_errors() {
        let v = parse_toml(
            "name = \"fast\"\n[deps]\nx = { version = \"1\", n = 2 }\nwhen = 2026-09-14\n",
        )
        .unwrap();
        assert_eq!(v.get("name").unwrap().as_str(), Some("fast"));
        let text = write_toml(&v).unwrap();
        let back = parse_toml(&text).unwrap();
        assert_eq!(
            back.get("deps").unwrap().get("x"),
            v.get("deps").unwrap().get("x")
        );
        assert_eq!(
            back.get("deps").unwrap().get("when"),
            v.get("deps").unwrap().get("when")
        );
        let e = parse_toml("a = 1\nb = = 2\n").unwrap_err();
        assert_eq!(e.line, 2, "{e}");
        assert!(write_toml(&Value::Array(vec![])).is_err());
    }

    #[test]
    fn yaml_round_trip_and_errors() {
        let v = parse_yaml("a: 1\nb:\n  - x\n  - 2.5\nc: Тбилиси\nd: null\n").unwrap();
        assert_eq!(v.get("c").unwrap().as_str(), Some("Тбилиси"));
        assert_eq!(v.get("d"), Some(&Value::Null));
        assert_eq!(parse_yaml(&write_yaml(&v).unwrap()).unwrap(), v);
        let e = parse_yaml("a: [1, 2\nb: 3\n").unwrap_err();
        assert!(e.line >= 1, "{e}");
    }
}
