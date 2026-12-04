//! Comment- and format-preserving edits to authored board YAML.
//!
//! Round-tripping a board through a YAML dump destroys its comments and layout.
//! This module edits lines instead: it finds (or creates) the line holding a
//! path's leaf and replaces or inserts only that line, leaving every other line
//! byte-identical. Scalar leaves in block-style mappings are the whole contract.
//! A flow-style parent, an anchor or alias, a duplicate key along the path and a
//! non-mapping value in the middle of it are refused ([`Refused`]), never
//! guessed at and never answered with a whole-document dump.
//!
//! Only the leading top-level mapping region of the text is edited: the first
//! line that is no key, blank, comment or `---` ends it, and everything after
//! (a Cloud markdown board's prose body) passes through untouched.

use std::sync::OnceLock;

use fancy_regex::{Captures, Regex};
use serde_json::Value as Json;

use crate::emit;

const DOC_MARKER: &str = "---";
/// The language server honors a `$schema` modeline only before the first key.
const MODELINE_PREFIX: &str = "# yaml-language-server:";
const NEW_BLOCK_INDENT: usize = 2;
/// Columns a `- ` prefix occupies; an item's keys sit exactly this far past its dash.
const ITEM_KEY_OFFSET: usize = 2;

const KEY: &str = r##"("(?:[^"\\]|\\.)*"|'(?:[^']|'')*'|(?!-\s)[^\s"'#\[\]{}&*!|>%@`,?][^\n]*?)"##;

/// A write the patcher will not make, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

type R<T> = Result<T, Refused>;

fn refuse<T>(message: String) -> R<T> {
    Err(Refused(message))
}

/// One edit: set `path` to a leaf (a string, a number, a bool or a list of
/// strings or numbers), or delete it with `Json::Null`.
pub struct Update {
    pub path: Vec<String>,
    pub value: Json,
}

fn regexes() -> &'static Regexes {
    static RES: OnceLock<Regexes> = OnceLock::new();
    RES.get_or_init(|| {
        let build = |p: &str| Regex::new(p).ok();
        Regexes {
            key: build(&format!(r"^( *){KEY}:(?:[ \t]+(\S.*?))?[ \t]*$")),
            item: build(r"^( *)- (.*)$"),
            item_key: build(&format!(r"^( *)- {KEY}:(?:[ \t]+(\S.*?))?[ \t]*$")),
            block_scalar: build(r"^[|>][0-9+-]{0,2}(?:[ \t]+#.*)?$"),
            sequence_scalar: build(
                r#"^( *)- (?:"(?P<dq>[^"]*)"|'(?P<sq>[^']*)'|(?P<bare>[^\s#{\[](?:(?!\s+#).)*?))(?P<trail>(?:[ \t]+(?:#.*)?)?)$"#,
            ),
        }
    })
}

struct Regexes {
    key: Option<Regex>,
    item: Option<Regex>,
    item_key: Option<Regex>,
    block_scalar: Option<Regex>,
    sequence_scalar: Option<Regex>,
}

fn matched<'a>(re: &Option<Regex>, line: &'a str) -> Option<Captures<'a, str>> {
    re.as_ref()?.captures(line).ok().flatten()
}

fn at(lines: &[String], i: usize) -> &str {
    lines.get(i).map_or("", String::as_str)
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn skippable(line: &str) -> bool {
    is_blank(line) || is_comment(line)
}

fn is_digits(segment: &str) -> bool {
    !segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit())
}

/// A dotted path as the engine writes it: a segment is bare unless it is empty
/// or holds `.`, `[`, `]`, `"`, `\`, a space or a control character, and then
/// it is a JSON string in brackets.
pub fn join_path(segments: &[String]) -> String {
    let mut out = String::new();
    for segment in segments {
        let bare = !segment.is_empty()
            && !segment
                .chars()
                .any(|c| matches!(c, '.' | '[' | ']' | '"' | '\\') || c <= ' ');
        if bare {
            if !out.is_empty() {
                out.push('.');
            }
            out.push_str(segment);
        } else {
            out.push('[');
            out.push_str(&serde_json::to_string(segment).unwrap_or_default());
            out.push(']');
        }
    }
    out
}

fn repr(path: &[String]) -> String {
    diagnostic::py_str_repr(&join_path(path))
}

struct KeyMatch {
    line_index: usize,
    indent: usize,
    inline_value: Option<String>,
    /// The key sits on its sequence item's `- ` line; the dash must survive a rewrite.
    is_item_head: bool,
    /// Byte range of the key token in its line.
    token: (usize, usize),
}

fn key_text(token: &str) -> R<String> {
    if token.starts_with(['"', '\'']) {
        return match crate::parse_any(token).map(|n| n.kind) {
            Ok(crate::Kind::Scalar(crate::Value::Str(s))) => Ok(s),
            _ => refuse(format!("Cannot read the key {}.", diagnostic::py_str_repr(token))),
        };
    }
    Ok(token.to_string())
}

fn block_extent(lines: &[String], start: usize, end: usize, indent: usize) -> usize {
    for i in start..end {
        let line = at(lines, i);
        if skippable(line) {
            continue;
        }
        if indent_of(line) <= indent {
            return i;
        }
    }
    end
}

fn child_indent(lines: &[String], start: usize, end: usize, parent_indent: usize) -> usize {
    (start..end)
        .map(|i| at(lines, i))
        .find(|line| !skippable(line))
        .map_or(parent_indent + NEW_BLOCK_INDENT, indent_of)
}

fn has_content(lines: &[String], start: usize, end: usize) -> bool {
    (start..end).any(|i| !skippable(at(lines, i)))
}

/// Right after the last real line in `[start, boundary)`: trailing blank and
/// comment lines (the empty string a final newline leaves included) are not
/// block content, or a new sibling would open a stray blank line.
fn insertion_tail(lines: &[String], start: usize, boundary: usize) -> usize {
    (start..boundary)
        .rev()
        .find(|&j| !skippable(at(lines, j)))
        .map_or(start, |j| j + 1)
}

fn item_indent_of(line: &str) -> Option<usize> {
    matched(&regexes().item, line).and_then(|m| m.get(1)).map(|g| g.as_str().len())
}

fn is_sequence_block(lines: &[String], start: usize, end: usize, indent: usize) -> bool {
    (start..end)
        .map(|i| at(lines, i))
        .find(|line| !skippable(line))
        .is_some_and(|line| item_indent_of(line) == Some(indent))
}

/// The line span of the `index`-th `- ` item of the sequence at `indent`;
/// an index past the end is refused rather than clamped to a neighbor.
fn sequence_item_span(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    index: usize,
    path: &[String],
) -> R<(usize, usize)> {
    let starts: Vec<usize> = (start..end)
        .filter(|&i| !skippable(at(lines, i)) && item_indent_of(at(lines, i)) == Some(indent))
        .collect();
    let Some(&item_start) = starts.get(index) else {
        return refuse(format!(
            "Cannot set {}: index {index} is out of range — the sequence has {} item{}.",
            repr(path),
            starts.len(),
            if starts.len() == 1 { "" } else { "s" }
        ));
    };
    match starts.get(index + 1) {
        Some(&next) => Ok((item_start, next)),
        None => Ok((item_start, block_extent(lines, item_start + 1, end, indent))),
    }
}

/// `(end, item_indent)` of a block sequence that is a key's value. A sequence
/// may sit at its parent key's own column, past the ordinary block extent.
/// `immediate` is what a leaf write needs: only a sequence whose first item is
/// on the very next line, so an unfenced markdown body's bullet list is never
/// read as the value of the empty key above it. A descent skips blanks and
/// comments to reach the first item.
fn sequence_span(
    lines: &[String],
    start: usize,
    limit: usize,
    parent_indent: usize,
    immediate: bool,
) -> Option<(usize, usize)> {
    let mut start = start;
    for i in start..limit {
        if !immediate && skippable(at(lines, i)) {
            continue;
        }
        start = i;
        break;
    }
    if start >= limit {
        return None;
    }
    let item_indent = item_indent_of(at(lines, start)).filter(|&n| n >= parent_indent)?;
    for j in start..limit {
        let line = at(lines, j);
        if skippable(line) {
            continue;
        }
        let is_item = matched(&regexes().item, line).is_some();
        let line_indent = indent_of(line);
        if line_indent > item_indent || (line_indent == item_indent && is_item) {
            continue;
        }
        return Some((j, item_indent));
    }
    Some((limit, item_indent))
}

/// Whether `[start, end)` is an unbroken run of plain scalar items: the one
/// shape the single flow line a leaf write renders can stand in for. An item
/// that is a mapping or a list, or an interleaved comment, is not.
fn is_scalar_sequence(lines: &[String], start: usize, end: usize, item_indent: usize) -> bool {
    (start..end).all(|i| {
        let Some(item) = matched(&regexes().item, at(lines, i)) else {
            return false;
        };
        if item.get(1).map(|g| g.as_str().len()) != Some(item_indent) {
            return false;
        }
        let text = item.get(2).map_or("", |g| g.as_str());
        !matches!(
            crate::parse_any(text).map(|n| n.kind),
            Err(_) | Ok(crate::Kind::Map(_) | crate::Kind::Seq(_))
        )
    })
}

fn rewrite_item_head(indent: usize, text: &str) -> String {
    format!("{}- {text}", " ".repeat(indent.saturating_sub(ITEM_KEY_OFFSET)))
}

/// Moves the `- ` onto the next key after an item's head was deleted, or the
/// remaining keys would be orphaned with no dash to open the item.
fn promote_next_line_to_item_head(
    lines: &mut [String],
    removed_at: usize,
    item_end: usize,
    indent: usize,
) {
    for i in removed_at..item_end.saturating_sub(1) {
        let line = at(lines, i);
        if skippable(line) {
            continue;
        }
        let promoted = rewrite_item_head(indent, line.trim_start_matches(' '));
        if let Some(slot) = lines.get_mut(i) {
            *slot = promoted;
        }
        return;
    }
}

fn check_for_anchor_or_alias(value: &str, path: &[String]) -> R<()> {
    for (marker, what) in [('&', "anchor"), ('*', "alias")] {
        if value.starts_with(marker) {
            return refuse(format!(
                "Cannot set {}: an existing YAML {what} is in the way ({}) -- \
                 anchors/aliases aren't supported by this setter.",
                repr(path),
                diagnostic::py_str_repr(value)
            ));
        }
    }
    Ok(())
}

/// Scans `[start, end)` at `indent` for `key`; returns the match and where a
/// new sibling would go if there is none: the block's dedent boundary, or at
/// the top level the first unrecognized line (a markdown board's prose).
/// A duplicate key, or an unrecognized line inside a nested block, is refused.
fn find_key(
    lines: &[String],
    start: usize,
    end: usize,
    indent: usize,
    key: &str,
    path: &[String],
) -> R<(Option<KeyMatch>, usize)> {
    let mut found: Option<KeyMatch> = None;
    let mut i = start;
    while i < end {
        let line = at(lines, i);
        if skippable(line) {
            i += 1;
            continue;
        }
        if indent == 0 && line.trim() == DOC_MARKER {
            if i == 0 {
                i += 1;
                continue;
            }
            return Ok((found, insertion_tail(lines, start, i)));
        }
        let line_indent = indent_of(line);
        let head = (indent >= ITEM_KEY_OFFSET && line_indent == indent - ITEM_KEY_OFFSET)
            .then(|| matched(&regexes().item_key, line))
            .flatten();
        if head.is_none() && line_indent < indent {
            return Ok((found, insertion_tail(lines, start, i)));
        }
        let is_head = head.is_some();
        let caps = head.or_else(|| {
            (line_indent == indent)
                .then(|| matched(&regexes().key, line))
                .flatten()
        });
        let Some(caps) = caps else {
            if indent == 0 {
                return Ok((found, insertion_tail(lines, start, i)));
            }
            return refuse(format!(
                "Cannot set {}: unrecognized YAML at line {} ({}) -- only block-style \
                 mappings are supported.",
                repr(path),
                i + 1,
                diagnostic::py_str_repr(line)
            ));
        };
        let Some(token) = caps.get(2) else {
            return refuse("a key line with no key".to_string());
        };
        let inline_value = caps.get(3).map(|g| g.as_str().to_string());
        if key_text(token.as_str())? == key {
            if let Some(v) = &inline_value {
                check_for_anchor_or_alias(v, path)?;
            }
            if let Some(first) = &found {
                return refuse(format!(
                    "Cannot set {}: duplicate key {} at line {} (first seen at line {}).",
                    repr(path),
                    diagnostic::py_str_repr(key),
                    i + 1,
                    first.line_index + 1
                ));
            }
            found = Some(KeyMatch {
                line_index: i,
                indent,
                inline_value,
                is_item_head: is_head,
                token: (token.start(), token.end()),
            });
        }
        // A sequence value may sit at the key's own column, where the ordinary
        // block extent stops at once and would leave the scan on a `- ` line.
        i = match sequence_span(lines, i + 1, end, indent, false) {
            Some((span_end, _)) => span_end,
            None => block_extent(lines, i + 1, end, indent),
        };
    }
    Ok((found, insertion_tail(lines, start, end)))
}

/// Rewrites a block-sequence item's plain scalar in place, keeping its indent,
/// quote style and trailing comment; `None` when the line is no such item.
fn rewrite_scalar_sequence_item(line: &str, value: &str) -> Option<String> {
    if matched(&regexes().item_key, line).is_some() {
        return None;
    }
    let m = matched(&regexes().sequence_scalar, line)?;
    let indent = m.get(1)?.as_str();
    let trail = m.name("trail").map_or("", |g| g.as_str());
    let new_value = if m.name("dq").is_some() {
        format!("\"{value}\"")
    } else if m.name("sq").is_some() {
        format!("'{value}'")
    } else {
        value.to_string()
    };
    Some(format!("{indent}- {new_value}{trail}"))
}

/// Drops each ancestor mapping a delete just left holding no keys: a key with
/// nothing under it loads back as null, which a field typed as a required
/// sub-model rejects.
fn prune_emptied_parents(
    lines: &mut Vec<String>,
    parents: &[(String, KeyMatch)],
    path: &[String],
) -> R<()> {
    for (key, parent) in parents.iter().rev() {
        let body = parent.line_index + 1;
        let extent = match sequence_span(lines, body, lines.len(), parent.indent, false) {
            Some((span_end, _)) => span_end,
            None => block_extent(lines, body, lines.len(), parent.indent),
        };
        if has_content(lines, body, extent) {
            return Ok(());
        }
        if parent.is_item_head {
            let item_end = block_extent(
                lines,
                body,
                lines.len(),
                parent.indent.saturating_sub(ITEM_KEY_OFFSET),
            );
            if !has_content(lines, body, item_end) {
                return refuse(format!(
                    "Cannot delete {}: it empties {}, the only key of its sequence item, and \
                     removing the item would renumber every item after it.",
                    repr(path),
                    diagnostic::py_str_repr(key)
                ));
            }
            lines.remove(parent.line_index);
            promote_next_line_to_item_head(lines, parent.line_index, item_end, parent.indent);
            continue;
        }
        // Comments left in the struck body now stand at the key's own level.
        let remains: Vec<String> = (body..extent)
            .map(|i| {
                let line = at(lines, i);
                if is_comment(line) {
                    format!("{}{}", " ".repeat(parent.indent), line.trim_start_matches(' '))
                } else {
                    line.to_string()
                }
            })
            .collect();
        lines.splice(parent.line_index..extent, remains);
    }
    Ok(())
}

fn insert_at(lines: &mut Vec<String>, at: usize, new: Vec<String>) {
    let at = at.min(lines.len());
    lines.splice(at..at, new);
}

fn apply_update(lines: &mut Vec<String>, path: &[String], value: &Json) -> R<()> {
    if path.is_empty() {
        return refuse("Invalid dot-path: ''".to_string());
    }
    let delete = value.is_null();
    let mut parents: Vec<(String, KeyMatch)> = Vec::new();
    let (mut start, mut end, mut indent) = (0, lines.len(), 0);
    for (depth, segment) in path.iter().enumerate() {
        let is_leaf = depth + 1 == path.len();

        // A numeric segment indexes a sequence, but only where one sits: a
        // mapping whose key happens to be digits stays a mapping lookup.
        if is_digits(segment) && is_sequence_block(lines, start, end, indent) {
            let index = segment.parse::<usize>().unwrap_or(usize::MAX);
            let (item_start, item_end) =
                sequence_item_span(lines, start, end, indent, index, path)?;
            if is_leaf {
                let refusal = format!(
                    "Cannot set {}: {} addresses a whole sequence item, not a scalar leaf.",
                    repr(path),
                    diagnostic::py_str_repr(segment)
                );
                // A block-style scalar item's own value is the one shape a
                // numeric segment can end on and still rewrite in place.
                // Deleting an item would renumber every later index.
                let Json::String(text) = value else {
                    return refuse(refusal);
                };
                if has_content(lines, item_start + 1, item_end) {
                    return refuse(refusal);
                }
                let Some(rewritten) = rewrite_scalar_sequence_item(at(lines, item_start), text)
                else {
                    return refuse(refusal);
                };
                if let Some(slot) = lines.get_mut(item_start) {
                    *slot = rewritten;
                }
                return Ok(());
            }
            start = item_start;
            end = item_end;
            indent += ITEM_KEY_OFFSET;
            continue;
        }

        let (found, tail) = find_key(lines, start, end, indent, segment, path)?;
        let Some(matched_key) = found else {
            if delete {
                return Ok(());
            }
            if is_digits(segment) {
                return refuse(format!(
                    "Cannot set {}: {} addresses a sequence item, but no block sequence was \
                     found at that position.",
                    repr(path),
                    diagnostic::py_str_repr(segment)
                ));
            }
            let mut at_line = if indent == 0 { 0 } else { tail };
            if indent == 0 {
                while at_line < lines.len()
                    && ((at_line == 0 && at(lines, 0) == DOC_MARKER)
                        || at(lines, at_line).starts_with(MODELINE_PREFIX))
                {
                    at_line += 1;
                }
            }
            let prefix = " ".repeat(indent);
            if is_leaf {
                let line = format!("{prefix}{segment}: {}", leaf(value)?);
                insert_at(lines, at_line, vec![line]);
                return Ok(());
            }
            insert_at(lines, at_line, vec![format!("{prefix}{segment}:")]);
            start = at_line + 1;
            end = start;
            indent += NEW_BLOCK_INDENT;
            continue;
        };

        if is_leaf {
            return write_leaf(lines, path, segment, value, matched_key, parents, end, indent);
        }

        if let Some(inline) = matched_key.inline_value.as_deref().filter(|v| !v.is_empty()) {
            if inline.starts_with('{') {
                return refuse(format!(
                    "Cannot set {}: {} is a flow-style mapping ({}) -- only block-style \
                     mappings are supported.",
                    repr(path),
                    diagnostic::py_str_repr(segment),
                    diagnostic::py_str_repr(inline)
                ));
            }
            return refuse(format!(
                "Cannot set {}: {} is not a mapping (has scalar value {}).",
                repr(path),
                diagnostic::py_str_repr(segment),
                diagnostic::py_str_repr(inline)
            ));
        }
        start = matched_key.line_index + 1;
        match sequence_span(lines, start, lines.len(), matched_key.indent, false) {
            Some((span_end, span_indent)) => {
                end = span_end;
                indent = span_indent;
            }
            None => {
                end = block_extent(lines, start, lines.len(), matched_key.indent);
                indent = child_indent(lines, start, end, matched_key.indent);
            }
        }
        parents.push((segment.clone(), matched_key));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_leaf(
    lines: &mut Vec<String>,
    path: &[String],
    segment: &str,
    value: &Json,
    found: KeyMatch,
    parents: Vec<(String, KeyMatch)>,
    end: usize,
    indent: usize,
) -> R<()> {
    let delete = value.is_null();
    // A key that already carries an inline value owns nothing below it.
    let sequence = if found.inline_value.is_some() {
        None
    } else {
        sequence_span(lines, found.line_index + 1, end, indent, true)
    };
    let verb = if delete { "delete" } else { "set" };
    let refusal = format!(
        "Cannot {verb} {}: {} already holds a nested mapping, not a scalar.",
        repr(path),
        diagnostic::py_str_repr(segment)
    );
    let mut child_end = found.line_index + 1;
    let block_scalar = found
        .inline_value
        .as_deref()
        .is_some_and(|v| matched(&regexes().block_scalar, v).is_some());
    if block_scalar {
        // A block scalar's body is the value: the key owns it and the rewrite
        // replaces it, walked back past trailing blank lines (they separate
        // this key from the next) and past comments shallower than the body's
        // indent (the first body line fixes it; a `#` line at or past it is content).
        child_end = block_extent(lines, found.line_index + 1, end, indent);
        let body_indent = (found.line_index + 1..child_end)
            .map(|i| at(lines, i))
            .find(|line| !is_blank(line))
            .map_or(indent + 1, indent_of);
        while child_end > found.line_index + 1
            && (is_blank(at(lines, child_end - 1))
                || (is_comment(at(lines, child_end - 1))
                    && indent_of(at(lines, child_end - 1)) < body_indent))
        {
            child_end -= 1;
        }
    } else if let Some((span_end, item_indent)) = sequence {
        child_end = span_end;
        while child_end > found.line_index + 1 && skippable(at(lines, child_end - 1)) {
            child_end -= 1;
        }
        if !is_scalar_sequence(lines, found.line_index + 1, child_end, item_indent) {
            return refuse(refusal);
        }
    } else if has_content(
        lines,
        found.line_index + 1,
        block_extent(lines, found.line_index + 1, end, indent),
    ) {
        return refuse(refusal);
    }
    if delete {
        if found.is_item_head && !has_content(lines, child_end, end) {
            // Removing the last key would remove the item and shift every later
            // index, silently re-pointing each subsequent save.
            return refuse(format!(
                "Cannot delete {}: {} is the only key of its sequence item, and removing the \
                 item would renumber every item after it.",
                repr(path),
                diagnostic::py_str_repr(segment)
            ));
        }
        lines.drain(found.line_index..child_end.max(found.line_index));
        if found.is_item_head {
            promote_next_line_to_item_head(lines, found.line_index, end, indent);
        }
        return prune_emptied_parents(lines, &parents, path);
    }
    let body = format!("{segment}: {}", leaf(value)?);
    let head = if found.is_item_head {
        rewrite_item_head(indent, &body)
    } else {
        format!("{}{body}", " ".repeat(indent))
    };
    lines.splice(found.line_index..child_end, [head]);
    Ok(())
}

fn leaf(value: &Json) -> R<String> {
    emit::leaf(value).map_err(Refused)
}

fn check_crlf(text: &str) -> R<()> {
    if text.contains('\r') {
        return refuse(
            "CRLF line endings are not supported: edited lines are emitted LF-only, which \
             would silently mix line endings."
                .to_string(),
        );
    }
    Ok(())
}

/// Sets or deletes scalar leaves in board YAML, preserving everything else.
/// Every line outside the edited or inserted spans is byte-identical; replacing
/// a leaf rewrites its whole line, so an inline comment on that line is dropped.
/// A delete takes any ancestor it leaves holding no keys with it. The edit is
/// read back: front matter that no longer parses, or a write that did not land,
/// is refused.
pub fn set_values(text: &str, updates: &[Update]) -> Result<String, Refused> {
    check_crlf(text)?;
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    for update in updates {
        apply_update(&mut lines, &update.path, &update.value)?;
    }
    let result = lines.join("\n");
    verify_written_values(&result, updates)?;
    Ok(result)
}

fn py_equal(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Number(x), Json::Number(y)) => x.as_f64() == y.as_f64(),
        (Json::Array(x), Json::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_equal(p, q))
        }
        _ => a == b,
    }
}

fn lookup<'a>(mut node: &'a Json, path: &[String]) -> Option<&'a Json> {
    for segment in path {
        node = match node {
            Json::Array(items) => {
                if !is_digits(segment) {
                    return None;
                }
                items.get(segment.parse::<usize>().ok()?)?
            }
            Json::Object(map) => map.get(segment)?,
            _ => return None,
        };
    }
    Some(node)
}

/// Reparses the edited front matter, the region the setter scanned, and
/// confirms each write.
fn verify_written_values(result: &str, updates: &[Update]) -> R<()> {
    let lines: Vec<String> = result.split('\n').map(str::to_string).collect();
    // No key can legally contain NUL, so this scans the whole top-level mapping
    // without matching: the tail lands where recognized content ends.
    let (_, boundary) = find_key(&lines, 0, lines.len(), 0, "\0", &["<self-check>".to_string()])?;
    let front = lines.get(..boundary).unwrap_or(&[]).join("\n");
    let front_matter = if lines
        .iter()
        .take(boundary)
        .all(|l| skippable(l) || l.trim() == DOC_MARKER)
    {
        Json::Object(serde_json::Map::new())
    } else {
        match crate::parse_any(&front) {
            Ok(node) => node.to_json(),
            Err(diagnostics) => {
                let paths: Vec<String> = updates.iter().map(|u| join_path(&u.path)).collect();
                let why = diagnostics
                    .first()
                    .and_then(|d| d.message().ok())
                    .unwrap_or_default();
                return refuse(format!(
                    "Front matter is not valid YAML after editing {}: {why}",
                    paths.join(", ")
                ));
            }
        }
    };
    for update in updates {
        let node = lookup(&front_matter, &update.path);
        let shown = repr(&update.path);
        if update.value.is_null() {
            // A write beneath a deleted path in the same batch replaces the
            // value (a scalar becoming a mapping), so presence is expected.
            let replaced = updates
                .iter()
                .any(|o| o.path.len() > update.path.len() && o.path.starts_with(&update.path));
            if node.is_some() && !replaced {
                return refuse(format!("Setter bug: {shown} was deleted but is still present."));
            }
        } else if let Some(found) = node {
            if !py_equal(found, &update.value) {
                return refuse(format!(
                    "Setter bug: {shown} should be {}, found {}.",
                    py_repr(&update.value),
                    py_repr(found)
                ));
            }
        } else {
            return refuse(format!(
                "Setter bug: {shown} = {} was requested but is missing after the edit.",
                py_repr(&update.value)
            ));
        }
    }
    Ok(())
}

fn py_repr(value: &Json) -> String {
    match value {
        Json::Null => "None".into(),
        Json::Bool(true) => "True".into(),
        Json::Bool(false) => "False".into(),
        Json::String(s) => diagnostic::py_str_repr(s),
        Json::Array(items) => format!(
            "[{}]",
            items.iter().map(py_repr).collect::<Vec<_>>().join(", ")
        ),
        Json::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", diagnostic::py_str_repr(k), py_repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Json::Number(n) => n.to_string(),
    }
}

/// Writes a nested mapping or list at `path` as block YAML: the key is created
/// the way a scalar leaf is (parents included), then its line is replaced by
/// the rendered block. Comments inside a block this replaces are the caller's
/// to strike first.
pub fn set_block(text: &str, path: &[String], value: &Json) -> Result<String, Refused> {
    const SENTINEL: &str = "dct-block-placeholder";
    let placeholder = Update {
        path: path.to_vec(),
        value: Json::String(SENTINEL.to_string()),
    };
    let written = set_values(text, &[placeholder])?;
    let mut lines: Vec<String> = written.split('\n').map(str::to_string).collect();
    let Some(row) = lines.iter().position(|l| l.contains(SENTINEL)) else {
        return refuse("Setter bug: the block placeholder is missing after the edit.".into());
    };
    let line = at(&lines, row);
    let indent = line.len() - line.trim_start().len();
    let key = line.trim().split(':').next().unwrap_or("").to_string();
    let mut block = vec![format!("{}{key}:", " ".repeat(indent))];
    block.extend(emit::block_lines(value, indent).map_err(Refused)?);
    lines.splice(row..=row, block);
    Ok(lines.join("\n"))
}

/// `value` as the block YAML lines under a key at `key_indent`.
pub fn block_lines(value: &Json, key_indent: usize) -> Result<Vec<String>, Refused> {
    emit::block_lines(value, key_indent).map_err(Refused)
}

/// Renames the final key at `path` to `new_key`, in place. Only the key token
/// on its own line changes, so a key that opens a nested block never needs its
/// content relocated and a trailing comment on the line survives. `new_key` is
/// written verbatim: it must already be a bare key token.
pub fn rename_key(text: &str, path: &[String], new_key: &str) -> Result<String, Refused> {
    check_crlf(text)?;
    if path.is_empty() {
        return refuse("Invalid dot-path: ''".to_string());
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let (mut start, mut end, mut indent) = (0, lines.len(), 0);
    for (depth, segment) in path.iter().enumerate() {
        let is_leaf = depth + 1 == path.len();
        if is_digits(segment) && is_sequence_block(&lines, start, end, indent) {
            if is_leaf {
                return refuse(format!(
                    "Cannot rename {}: {} addresses a whole sequence item, not a key.",
                    repr(path),
                    diagnostic::py_str_repr(segment)
                ));
            }
            let index = segment.parse::<usize>().unwrap_or(usize::MAX);
            (start, end) = sequence_item_span(&lines, start, end, indent, index, path)?;
            indent += ITEM_KEY_OFFSET;
            continue;
        }
        let (found, _) = find_key(&lines, start, end, indent, segment, path)?;
        let Some(found) = found else {
            return refuse(format!(
                "Cannot rename {}: {} not found.",
                repr(path),
                diagnostic::py_str_repr(segment)
            ));
        };
        if is_leaf {
            if let (Some(sibling), _) = find_key(&lines, start, end, indent, new_key, path)? {
                return refuse(format!(
                    "Cannot rename {} to {}: {} already exists at line {}.",
                    repr(path),
                    diagnostic::py_str_repr(new_key),
                    diagnostic::py_str_repr(new_key),
                    sibling.line_index + 1
                ));
            }
            let old = at(&lines, found.line_index);
            let renamed = format!(
                "{}{new_key}{}",
                old.get(..found.token.0).unwrap_or(""),
                old.get(found.token.1..).unwrap_or("")
            );
            if let Some(slot) = lines.get_mut(found.line_index) {
                *slot = renamed;
            }
            return Ok(lines.join("\n"));
        }
        start = found.line_index + 1;
        match sequence_span(&lines, start, lines.len(), found.indent, false) {
            Some((span_end, span_indent)) => {
                end = span_end;
                indent = span_indent;
            }
            None => {
                end = block_extent(&lines, start, lines.len(), found.indent);
                indent = child_indent(&lines, start, end, found.indent);
            }
        }
    }
    refuse(format!("Cannot rename {}: not found.", repr(path)))
}
