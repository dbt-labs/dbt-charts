//! The `email` / `url` formats on a table column (`chart-renderer/src/families/table/text_format.rs`,
//! `compile/resolve/chart/_table.py:_text_link_field`): the column prints its cells as written, a blank cell is a
//! null (the null dash, never a link: a blank string would link a bare `mailto:`), and the link the name implies
//! is the column's `link`, below an authored one and the filter link.

use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value};

use crate::formats::{column_format, Formats, Kind, Tiers, TEXT_NAMES};

/// A cell that is a string of Python whitespace alone (`str.isspace`, so an empty one too).
pub fn is_blank(value: &Value) -> bool {
    value.as_str().is_some_and(|text| text.chars().all(d3rs::py_str::is_py_space))
}

/// The text name (`email` or `url`) a column's tiers resolve to, none when they resolve to any other format or to
/// none. The strongest tier that names a spec wins, and a tier of the other kind than the column's cells drops
/// out (`numeric`: some cell coerces to a number).
pub fn text_name(tiers: Tiers<'_>, numeric: bool, formats: Formats<'_>) -> Result<Option<&'static str>, Diagnostic> {
    if tiers.own.is_none() && tiers.column.is_none() && tiers.board.is_none() {
        return Ok(None);
    }
    let raw = column_format(if numeric { Kind::Number } else { Kind::Time }, tiers, formats, None, None, &[])?.raw;
    Ok(TEXT_NAMES.iter().copied().find(|name| raw.as_deref() == Some(name)))
}

/// `text_format::lower`: the rows with every blank cell of a text-named column null, so the cell prints the null
/// dash and nothing else (sort, paint, links) reads the blank string.
pub fn lowered_rows(rows: &[Map<String, Value>], columns: &[&str]) -> Vec<Map<String, Value>> {
    rows.iter()
        .map(|row| {
            let mut row = row.clone();
            for column in columns {
                if row.get(*column).is_some_and(is_blank) {
                    row.insert((*column).to_string(), Value::Null);
                }
            }
            row
        })
        .collect()
}

/// The error of a number under a text name, whichever link wins (`raise_if_format_cannot_print_number`).
pub fn numbers_under_text_name(name: &str) -> Diagnostic {
    diag::err_table_format_kind_mismatch(name, numbers_remedy(name))
}

fn numbers_remedy(name: &str) -> String {
    format!("`{name}` formats text, but this column holds numbers.")
}

/// Whether `error` is [`numbers_under_text_name`]'s, the one `ERR-TABLE-FORMAT-KIND-MISMATCH` production raises while it resolves the
/// table (`_text_link_field`); a date column's format of the wrong kind raises the same code at render.
pub fn is_numbers_under_text_name(error: &Diagnostic) -> bool {
    error.code == diagnostic::codes::ERR_TABLE_FORMAT_KIND_MISMATCH.id
        && error.params.get("fmt").and_then(|name| name.as_str()).is_some_and(|name| error.params.get("remedy").and_then(|remedy| remedy.as_str()) == Some(numbers_remedy(name).as_str()))
}

/// `_text_link_field`: the `link` an `email` column bakes (`{{ column | urlencode }}` is `quote_plus`) or a `url`
/// column's own name, which `resolve_cell_link` reads as that column's value.
pub fn link_template(format: &str, column: &str) -> String {
    if format == "email" {
        format!("mailto:{{{{ {column} | urlencode }}}}")
    } else {
        column.to_string()
    }
}

/// `text_format_link`: the href an `email` / `url` cell's text implies, `None` for a blank one.
pub fn text_format_link(format: &str, text: &str, place: &str) -> Result<Option<String>, Diagnostic> {
    let text = text.trim_matches(d3rs::py_str::is_py_space);
    if text.is_empty() {
        return Ok(None);
    }
    if format == "email" {
        let kept = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~' | b'@');
        let quoted: String = text.bytes().map(|byte| if kept(byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect();
        return Ok(Some(format!("mailto:{quoted}")));
    }
    let flat: String = text.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let scheme_end = flat.find(':').filter(|end| *end > 0 && flat[..*end].starts_with(|c: char| c.is_ascii_alphabetic()) && flat[..*end].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')));
    let absolute = scheme_end.is_some_and(|end| {
        let (scheme, rest) = (flat[..end].to_ascii_lowercase(), &flat[end + 1..]);
        let netloc = rest.strip_prefix("//").map(|after| &after[..after.find(['/', '?', '#']).unwrap_or(after.len())]);
        matches!(scheme.as_str(), "http" | "https") && netloc.is_some_and(|netloc| !netloc.is_empty())
    });
    if !absolute {
        return Err(diag::err_url_value_not_absolute(place, text));
    }
    Ok(Some(text.to_string()))
}
