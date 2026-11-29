//! SVG attribute-name safety, shared by the allowlist and the board's own markers.

/// Return `name` when it can follow `data-var-`/`data-dbt-` as an attribute
/// name, mirroring production's `svg_utils.attr_name`: a name with whitespace,
/// quotes, `=`, `<`, `>`, `/`, or a control character splits or closes the
/// tag, and no rewrite of it is safe. The checker's own attribute names go
/// through it, and the board's `data-var-*` markers with them.
pub fn attr_name(name: &str) -> Result<&str, String> {
    let unsafe_char = |c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '=' | '<' | '>' | '/' | '\x00'..='\x1f' | '\x7f')
    };
    if name.is_empty() || name.chars().any(unsafe_char) {
        return Err(format!(
            "ERR-INPUT-INVALID: not a valid SVG attribute name: {name:?}"
        ));
    }
    Ok(name)
}
