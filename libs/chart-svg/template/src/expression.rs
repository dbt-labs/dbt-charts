//! One `{{ expr }}` evaluated to a typed value: what a style leaf or `theme:` holds when it is an
//! expression. The value keeps its JSON type (a number stays a number); only the reader of the leaf
//! decides whether it fits.

use crate::environment::{environment, Kind};

/// [`whole`] as a JSON Schema `pattern`: what the board grammar accepts where an expression may stand.
pub const PATTERN: &str = r"^\s*\{\{(?:(?!\{\{|\}\})[\s\S])*\}\}\s*$";

/// The bare expression of `source` when the whole scalar is one `{{ … }}`, else `None`.
pub fn whole(source: &str) -> Option<&str> {
    let inner = source.trim().strip_prefix("{{")?.strip_suffix("}}")?;
    (!inner.contains("{{") && !inner.contains("}}")).then_some(inner.trim())
}

/// `expression` evaluated over `context` (a JSON object), strict on undefined names.
pub fn eval(expression: &str, context: &serde_json::Value) -> Result<serde_json::Value, String> {
    let env = environment(Kind::Text).map_err(|e| e.to_string())?;
    let compiled = env.compile_expression(expression).map_err(|e| e.to_string())?;
    let value = compiled
        .eval(minijinja::Value::from_serialize(context))
        .map_err(|e| e.to_string())?;
    if value.is_undefined() {
        return Err(format!("'{expression}' is undefined"));
    }
    serde_json::to_value(&value).map_err(|e| e.to_string())
}
