//! A map key as the text JSON gives it, and as Python's dict compares it.

use crate::node::{KeyKind, Value};

/// The key's kind and JSON text (`json.dumps` on a non-string key), or `None`
/// for a timestamp, which JSON cannot key.
pub fn json_key(value: &Value) -> Option<(KeyKind, String)> {
    Some(match value {
        Value::Str(s) => (KeyKind::Str, s.clone()),
        Value::Null => (KeyKind::Null, "null".into()),
        Value::Bool(b) => (KeyKind::Bool, b.to_string()),
        Value::Number(n) => match n.as_f64().filter(|_| n.is_f64()) {
            Some(f) => (KeyKind::Float, pyrepr::float_repr(f)),
            None => (KeyKind::Int, n.to_string()),
        },
        Value::Timestamp(_) => return None,
    })
}

/// Python's `repr(key)`, as a duplicate-key message prints it.
pub fn py_repr(kind: KeyKind, text: &str) -> String {
    match kind {
        KeyKind::Str => pyrepr::py_str_repr(text),
        KeyKind::Null => "None".into(),
        KeyKind::Bool if text == "true" => "True".into(),
        KeyKind::Bool => "False".into(),
        KeyKind::Int | KeyKind::Float => text.into(),
    }
}

/// Keys that are equal as Python dict keys share an identity: `1`, `1.0` and
/// `True` are one key.
pub fn identity(kind: KeyKind, text: &str) -> String {
    match kind {
        KeyKind::Str => format!("s{text}"),
        KeyKind::Null => "n".into(),
        KeyKind::Bool => format!("#{}", u8::from(text == "true")),
        KeyKind::Int => format!("#{text}"),
        KeyKind::Float => match text.parse::<f64>() {
            Ok(f) if f.fract() == 0.0 && f.abs() < 2f64.powi(64) => format!("#{}", f as i128),
            _ => format!("#{text}"),
        },
    }
}
