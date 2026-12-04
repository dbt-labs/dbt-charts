//! A plain scalar that holds `: ` (`title: Largest in 1950: rank`) reads as a nested mapping.
//! The author gets one `ERR-YAML-SYNTAX` per such line, each with the quoted line to write,
//! found by quoting a copy of the text until it parses. The authored text is never rewritten.

use dbt_yaml::StringNode;
use diagnostic::Diagnostic;
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

const MAPPING_VALUES: &str = "mapping values are not allowed in this context";
const MAX_QUOTED_LINES: usize = 4;

/// `<indent>[- ]<key>: <value>`, the one line shape a quoted copy can repair.
fn key_value_line() -> &'static Regex {
    static LINE: OnceLock<Regex> = OnceLock::new();
    #[allow(clippy::expect_used)]
    LINE.get_or_init(|| {
        Regex::new(r"^(\s*(?:-\s+)*[A-Za-z_][\w-]*:[ \t]+)(\S.*)$").expect("a fixed pattern")
    })
}

fn colon_space() -> &'static Regex {
    static COLON: OnceLock<Regex> = OnceLock::new();
    #[allow(clippy::expect_used)]
    COLON.get_or_init(|| Regex::new(r":(?:\s|$)").expect("a fixed pattern"))
}

/// What quoting every colon value of a text found.
pub struct ColonTypos {
    /// One `ERR-YAML-SYNTAX` per such line, each with the line to write.
    pub errors: Vec<Diagnostic>,
    /// The text with each such line quoted, every break a `\n`: its lines are the text's lines.
    pub repaired: String,
}

/// The syntax errors of `text` when every one is such a line (at most four) and quoting them
/// makes the copy parse; `None` otherwise, and the caller reports its plain syntax error.
pub fn find(text: &str) -> Option<ColonTypos> {
    let unified = text.replace("\r\n", "\n");
    let mut lines: Vec<String> = unified
        .split(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'])
        .map(String::from)
        .collect();
    let mut errors: Vec<Diagnostic> = Vec::new();
    loop {
        let copy = lines.join("\n");
        let Err(e) = StringNode::from_str(&copy) else {
            return (!errors.is_empty()).then_some(ColonTypos {
                errors,
                repaired: copy,
            });
        };
        let mut d = crate::load_error(&copy, &e);
        let line = d.params.get("line").and_then(Value::as_u64)? as usize;
        let at_typo = d.params.get("problem").and_then(Value::as_str) == Some(MAPPING_VALUES);
        if !at_typo || errors.len() == MAX_QUOTED_LINES {
            return None;
        }
        let index = line.checked_sub(1)?;
        let current = lines.get(index)?;
        let found = key_value_line().captures(current)?;
        let value = found.get(2)?.as_str();
        if !colon_space().is_match(value) {
            return None;
        }
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
        let repaired = format!("{}\"{escaped}\"", found.get(1)?.as_str());
        let note = format!("Write: {}", repaired.trim());
        let quoted = d.params.get("quoted_line").and_then(Value::as_str)?;
        d.params
            .insert("quoted_line", Value::from(format!("{quoted}\n{note}")));
        errors.push(d);
        *lines.get_mut(index)? = repaired;
    }
}
