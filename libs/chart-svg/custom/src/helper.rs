//! The two helpers every custom template helper builds its errors and numbers from.

use minijinja::value::{Value, ValueKind};
use minijinja::{Error, ErrorKind};

pub fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidOperation, message.into())
}

/// A finite or infinite number, never a bool (Python's `_is_number`).
pub fn number(value: &Value) -> Option<f64> {
    if value.kind() != ValueKind::Number {
        return None;
    }
    f64::try_from(value.clone()).ok()
}
