//! `dct migrate`'s text writer: the planned edits replayed on the file's text.
//!
//! [`rewrite`] parses the text, has [`plan_text`] plan the migration, replays
//! each applied [`Edit`] through `yaml::patch`'s line edits (comments and layout
//! survive), stamps `_schema_version` when asked, and requires the result to
//! parse to the document the plan staged. A rewrite the line writer cannot make
//! is refused rather than approximated: flow-style mappings, block scalars,
//! anchors and quoted keys the text editor cannot address surface as the
//! equality check failing, and an edit touching an anchor or alias is named by
//! file and line for a manual edit. The writer replays; it has no schema of
//! its own and re-derives nothing from key names.

use std::collections::HashMap;

use diagnostic::Diagnostic;
use serde_json::Value as Json;
use yaml::patch::{self, Refused, Update};

use crate::doc::{Edit, Seg};
use crate::engine::{plan_text, TextError, TextPlan};

const STAMP_LINE_COMMENT: &str = "  # written automatically by dct migrate";

/// What `dct migrate` writes to one file.
pub enum TextRewrite {
    /// The text is already at the target grammar.
    Current,
    Written {
        text: String,
        /// Each change as an author reads it, in applied order.
        changes: Vec<String>,
        /// One reason per removed field whose declaration owes one.
        notices: Vec<String>,
    },
}

pub enum RewriteError {
    /// The text is not a YAML board mapping, or the result is not.
    Parse(Vec<Diagnostic>),
    Plan(TextError),
    /// The rewrite cannot be made safely: the author migrates by hand.
    Migration(String),
    /// The line writer refused an edit.
    Refused(String),
}

impl From<Refused> for RewriteError {
    fn from(r: Refused) -> Self {
        RewriteError::Refused(r.0)
    }
}

type R<T> = Result<T, RewriteError>;

fn migration<T>(message: String) -> R<T> {
    Err(RewriteError::Migration(message))
}

fn message(error: &RewriteError) -> String {
    match error {
        RewriteError::Migration(m) | RewriteError::Refused(m) => m.clone(),
        RewriteError::Plan(_) | RewriteError::Parse(_) => String::new(),
    }
}

/// Rewrites `text` to the grammar `stop_target` names (the current one when
/// `None`). `file` names the document in a refusal about an anchor. A `meta`
/// file's `lint:` is no part of the board grammar: it is planned without, and
/// stays as written.
pub fn rewrite(text: &str, stop_target: Option<&str>, file: Option<&str>, meta: bool) -> R<TextRewrite> {
    let root = yaml::parse_node(text).map_err(RewriteError::Parse)?;
    let mut board = root.clone();
    if let (true, yaml::Kind::Map(map)) = (meta, &mut board.kind) {
        map.shift_remove("lint");
    }
    let (staged, edits, notices) = match plan_text(&board, stop_target).map_err(RewriteError::Plan)? {
        TextPlan::Current => return Ok(TextRewrite::Current),
        TextPlan::Planned {
            node,
            edits,
            notices,
        } => (node, edits, notices),
    };
    let mut staged = staged.to_json();
    // Only stamp a file this call changed something in: a structurally current
    // file is never rewritten for the stamp alone, and never to add a key the
    // frozen grammar it names does not declare.
    let stamp = stop_target.filter(|target| {
        !json_eq(&staged, &board.to_json())
            && should_stamp(staged.get("_schema_version"), target)
    });
    if let (Some(stamp), Some(map)) = (stamp, staged.as_object_mut()) {
        map.insert("_schema_version".into(), Json::String(stamp.into()));
    }
    if let (true, Some(lint), Some(map)) = (meta, root.to_json().get("lint"), staged.as_object_mut()) {
        map.insert("lint".into(), lint.clone());
    }
    let outcome = replay(text, &edits, stamp).and_then(|written| {
        let reread = yaml::parse_node(&written)
            .map_err(RewriteError::Parse)?
            .to_json();
        if json_eq(&reread, &staged) {
            return Ok(written);
        }
        migration(
            "YAML text rewrite diverged from in-memory migration; the file may use YAML \
             constructs the text editor cannot handle (flow-style mappings, block scalars, \
             YAML anchors, quoted keys), or a deleted key may sit where the text editor \
             matches its name but the schema does not declare it — migrate this file manually."
                .into(),
        )
    });
    let written = match outcome {
        Ok(written) => written,
        Err(e @ (RewriteError::Migration(_) | RewriteError::Refused(_))) => {
            return Err(refuse_anchored(text, &edits, file, e));
        }
        Err(e) => return Err(e),
    };
    let mut changes: Vec<String> = Vec::new();
    for change in edits.iter().map(Edit::change) {
        if !changes.contains(&change) {
            changes.push(change);
        }
    }
    if let Some(stamp) = stamp {
        changes.push(format!("_schema_version set to {stamp}"));
    }
    Ok(TextRewrite::Written {
        text: written,
        changes,
        notices,
    })
}

/// Whether to (re)write `_schema_version` to `target`: not when it already
/// equals it, or is a well-formed version genuinely newer (overwriting it would
/// erase the signal that the board was written for a newer release). Absent,
/// older, malformed and non-string values are stamped.
fn should_stamp(current: Option<&Json>, target: &str) -> bool {
    let Some(Json::String(current)) = current else {
        return true;
    };
    if current == target {
        return false;
    }
    match (version(current), version(target)) {
        (Some(c), Some(t)) => c <= t,
        _ => true,
    }
}

fn version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('.').map(|p| {
        (!p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<u32>().ok())
            .flatten()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Python's `==` on loaded YAML: `1 == 1.0 == True`, a mapping unordered.
fn json_eq(a: &Json, b: &Json) -> bool {
    let number = |v: &Json| match v {
        Json::Number(n) => n.as_f64(),
        Json::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    match (a, b) {
        (Json::Array(x), Json::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Json::Object(x), Json::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => x == y,
            _ => a == b,
        },
    }
}

fn scalar(v: &Json) -> bool {
    matches!(v, Json::String(_) | Json::Number(_) | Json::Bool(_))
}

fn texts(path: &[Seg]) -> Vec<String> {
    path.iter()
        .map(|s| match s {
            Seg::Key(k) => k.clone(),
            Seg::Index(i) => i.to_string(),
        })
        .collect()
}

/// A path as key lines are addressed: a list position is an index.
fn document_path(parts: &[String]) -> Vec<Seg> {
    parts
        .iter()
        .map(|p| match p.parse::<usize>() {
            Ok(i) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => Seg::Index(i),
            _ => Seg::Key(p.clone()),
        })
        .collect()
}

fn with(path: &[String], tail: &[String]) -> Vec<String> {
    path.iter().chain(tail).cloned().collect()
}

fn set(text: &str, updates: Vec<(Vec<String>, Json)>) -> R<String> {
    let updates: Vec<Update> = updates
        .into_iter()
        .map(|(path, value)| Update { path, value })
        .collect();
    Ok(patch::set_values(text, &updates)?)
}

fn strike(text: &str, path: &[String]) -> R<String> {
    set(text, vec![(path.to_vec(), Json::Null)])
}

fn replay(text: &str, edits: &[Edit], stamp: Option<&str>) -> R<String> {
    // Every edit lands as it is replayed: a queued write would be flushed after
    // a later tab move rewrote the path it was addressed by.
    let mut text = text.to_string();
    for edit in edits {
        text = replay_edit(&text, edit)?;
    }
    let Some(stamp) = stamp else { return Ok(text) };
    let stamped = set(
        &text,
        vec![(vec!["_schema_version".into()], Json::String(stamp.into()))],
    )?;
    Ok(mark_stamp_line(&stamped))
}

/// Appends an explanatory comment to the freshly written `_schema_version:`
/// line; the parser never sees it.
fn mark_stamp_line(text: &str) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if let Some(line) = lines.iter_mut().find(|l| l.starts_with("_schema_version:")) {
        line.push_str(STAMP_LINE_COMMENT);
    }
    lines.join("\n")
}

fn replay_edit(text: &str, edit: &Edit) -> R<String> {
    match edit {
        Edit::Delete { path, .. } => delete_paths(text, std::slice::from_ref(path)),
        Edit::Write { path, value } => set(
            text,
            vec![(texts(path), value.clone().unwrap_or(Json::Null))],
        ),
        Edit::Move {
            from,
            to,
            before,
            after,
            rewrite,
            value_map,
            expansion,
            declared,
            merged_into,
            ..
        } => {
            let (source, destination) = (texts(from), texts(to));
            let item = matches!(from.last(), Some(Seg::Index(_)));
            let cx = Move {
                declared,
                merged_into: merged_into.as_deref(),
            };
            if *expansion {
                let text = strike(text, &source)?;
                let leaves = match after {
                    Some(Json::Object(map)) => map
                        .iter()
                        .filter(|(_, v)| scalar(v))
                        .map(|(k, v)| (with(&source, std::slice::from_ref(k)), v.clone()))
                        .collect(),
                    _ => Vec::new(),
                };
                return set(&text, leaves);
            }
            if item && source != destination {
                // A list-item destination only arises from an identity-path
                // Move's trailing wildcard; a relocation ending inside a list
                // has no representation the line writer can address.
                return migration(format!(
                    "Cannot rewrite {}: list-item paths require manual migration.",
                    diagnostic::py_str_repr(declared)
                ));
            }
            if *rewrite {
                return cx.rewrite(text, before, after.as_ref(), &source, &destination);
            }
            // A value map changes the value itself (html_policy's bool to string),
            // so it needs the scalar setter, not a rename.
            if parent(&source) == parent(&destination) && !*value_map {
                let renamed = patch::rename_key(
                    text,
                    &source,
                    destination.last().map_or("", String::as_str),
                )?;
                return Ok(renamed);
            }
            if matches!(before, Json::Object(_)) && !*value_map {
                let text = delete_paths(text, &[document_path(&source)])?;
                if holds_list(before) {
                    return cx.write_rewritten(&text, &destination, before);
                }
                return set(&text, cx.destination_leaves(&destination, before)?);
            }
            if !scalar(before) {
                return migration(format!(
                    "Cannot rewrite {}: only scalars, mappings of scalars, and same-position \
                     key renames can be written to the file; migrate this field manually.",
                    diagnostic::py_str_repr(declared)
                ));
            }
            let value = if *value_map {
                match after {
                    Some(v) => v.clone(),
                    None => {
                        return migration(format!(
                            "Cannot rewrite {}: a value map dropped the value.",
                            diagnostic::py_str_repr(declared)
                        ))
                    }
                }
            } else {
                before.clone()
            };
            // An identity-path Move rewrites the key's value in place and must
            // not also remove it.
            let mut updates = Vec::new();
            if source != destination {
                updates.push((source, Json::Null));
            }
            updates.push((destination, value));
            set(text, updates)
        }
    }
}

fn parent(path: &[String]) -> &[String] {
    path.split_last().map_or(path, |(_, rest)| rest)
}

fn holds_list(value: &Json) -> bool {
    match value {
        Json::Array(_) => true,
        Json::Object(map) => map.values().any(holds_list),
        _ => false,
    }
}

/// The scalar leaves of nested mappings, by path. Other values stay in the text
/// as they are; the caller's equality check against the plan catches a rewrite
/// that changed one.
fn scalar_leaves(value: &Json, prefix: &mut Vec<String>, out: &mut Vec<(Vec<String>, Json)>) {
    let Json::Object(map) = value else { return };
    for (key, leaf) in map {
        prefix.push(key.clone());
        match leaf {
            Json::Object(_) => scalar_leaves(leaf, prefix, out),
            v if scalar(v) => out.push((prefix.clone(), v.clone())),
            _ => {}
        }
        prefix.pop();
    }
}

fn leaf_paths(value: &Json, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    let Json::Object(map) = value else { return };
    for (key, leaf) in map {
        prefix.push(key.clone());
        match leaf {
            Json::Object(_) => leaf_paths(leaf, prefix, out),
            _ => out.push(prefix.clone()),
        }
        prefix.pop();
    }
}

fn null_at(document: &Json, path: &[String]) -> bool {
    let mut node = document;
    for part in path {
        node = match node {
            Json::Array(items) => match part.parse::<usize>().ok().and_then(|i| items.get(i)) {
                Some(n) => n,
                None => return false,
            },
            Json::Object(map) => match map.get(part) {
                Some(n) => n,
                None => return false,
            },
            _ => return false,
        };
    }
    node.is_null()
}

/// What sits at `path` in `document`; `None` for absent and for null alike.
fn present<'a>(document: &'a Json, path: &[Seg]) -> Option<&'a Json> {
    let mut node = document;
    for part in path {
        node = match (node, part) {
            (Json::Object(map), Seg::Key(k)) => map.get(k)?,
            (Json::Object(map), Seg::Index(i)) => map.get(&i.to_string())?,
            (Json::Array(items), Seg::Index(i)) => items.get(*i)?,
            _ => return None,
        };
    }
    (!node.is_null()).then_some(node)
}

fn load(text: &str) -> R<Json> {
    Ok(yaml::parse_node(text)
        .map_err(RewriteError::Parse)?
        .to_json())
}

struct Move<'a> {
    declared: &'a str,
    merged_into: Option<&'a Json>,
}

impl Move<'_> {
    /// The leaves a value is written as at `destination`: the value itself when a
    /// scalar, else the scalar leaves of a mapping.
    fn destination_leaves(
        &self,
        destination: &[String],
        value: &Json,
    ) -> R<Vec<(Vec<String>, Json)>> {
        if scalar(value) {
            return Ok(vec![(destination.to_vec(), value.clone())]);
        }
        if !matches!(value, Json::Object(_)) {
            return migration(format!(
                "Cannot rewrite {}: only scalars and mappings can be written to the file; \
                 migrate this field manually.",
                diagnostic::py_str_repr(self.declared)
            ));
        }
        let mut leaves = Vec::new();
        scalar_leaves(value, &mut Vec::new(), &mut leaves);
        Ok(leaves
            .into_iter()
            .map(|(leaf, v)| (with(destination, &leaf), v))
            .collect())
    }

    /// Writes a rewritten value at `destination`, merging into what a merging
    /// move found there. A value holding a list goes in as one block: leaf edits
    /// cannot lay out a list of mappings.
    fn write_rewritten(&self, text: &str, destination: &[String], rewritten: &Json) -> R<String> {
        if let (Some(held @ Json::Object(_)), Json::Object(_)) = (self.merged_into, rewritten) {
            return write_merged(text, destination, held, rewritten);
        }
        if matches!(rewritten, Json::Object(_) | Json::Array(_)) && holds_list(rewritten) {
            return Ok(patch::set_block(text, destination, rewritten)?);
        }
        set(text, self.destination_leaves(destination, rewritten)?)
    }

    /// Writes what the move's rewrite made of `value` into the text as leaf
    /// edits. A mapping kept under its parent is renamed in place and edited
    /// leaf by leaf, so comments beside untouched leaves survive; a scalar
    /// rewritten in place is set where it stands; a list rewritten as a mapping,
    /// and anything else, is struck and its successor written at the
    /// destination; a value the rewrite drops is only struck.
    fn rewrite(
        &self,
        text: &str,
        value: &Json,
        after: Option<&Json>,
        source: &[String],
        destination: &[String],
    ) -> R<String> {
        let name = destination.last().map_or("", String::as_str);
        if source == destination {
            if let Some(rewritten) = after.filter(|r| scalar(r)) {
                if json_eq(rewritten, value) {
                    return Ok(text.to_string());
                }
                return set(text, vec![(destination.to_vec(), rewritten.clone())]);
            }
        }
        if parent(source) == parent(destination) && scalar(value) {
            if let Some(rewritten) = after.filter(|r| scalar(r)) {
                // A scalar renamed beside itself keeps its line and takes its new
                // value; one an earlier edit queued and this rewrite took over is
                // not in the text yet.
                let found = present(&load(text)?, &document_path(source)).is_some();
                let text = if found {
                    patch::rename_key(text, source, name)?
                } else {
                    text.to_string()
                };
                if found && json_eq(rewritten, value) {
                    return Ok(text);
                }
                return set(&text, vec![(destination.to_vec(), rewritten.clone())]);
            }
        }
        if source.starts_with(destination) {
            if let Some(rewritten @ Json::Object(_)) = after {
                // Folded into its holder (`tabs.items` becoming `tabs`): the
                // holder is written whole.
                return replace_block(text, &document_path(destination), rewritten);
            }
        }
        if parent(source) != parent(destination) {
            let mut text = text.to_string();
            if let Some(rewritten) = after {
                // A `null` where the successor's mapping goes gives way to it.
                let written = load(&text)?;
                for depth in 1..destination.len() {
                    let ancestor = destination.get(..depth).unwrap_or(&[]);
                    if null_at(&written, ancestor) {
                        text = strike(&text, ancestor)?;
                        break;
                    }
                }
                text = self.write_rewritten(&text, destination, rewritten)?;
            }
            // A scalar leaves as a key removal, which strikes the mappings it
            // empties (the engine does the same after the successor lands); a
            // mapping is struck as it stands.
            if value.is_null() || scalar(value) {
                return strike(&text, source);
            }
            return delete_paths(&text, &[document_path(source)]);
        }
        if let (Json::Array(_), Some(rewritten @ Json::Object(_))) = (value, after) {
            // A list re-keyed as a mapping moves every item's path: it is written whole.
            return replace_block(text, &document_path(source), rewritten);
        }
        let mut text = text.to_string();
        let mut old_leaves = Vec::new();
        if matches!(value, Json::Object(_)) {
            if source != destination {
                text = patch::rename_key(&text, source, name)?;
            }
            scalar_leaves(value, &mut Vec::new(), &mut old_leaves);
        } else {
            text = strike(&text, source)?;
        }
        let Some(rewritten) = after else {
            return if matches!(value, Json::Object(_)) {
                delete_paths(&text, &[document_path(destination)])
            } else {
                Ok(text)
            };
        };
        if !matches!(rewritten, Json::Object(_)) {
            return migration(format!(
                "Cannot rewrite {}: only mappings can be written to the file; migrate this \
                 field manually.",
                diagnostic::py_str_repr(self.declared)
            ));
        }
        let mut new_leaves = Vec::new();
        scalar_leaves(rewritten, &mut Vec::new(), &mut new_leaves);
        let mut edits: Vec<(Vec<String>, Json)> = Vec::new();
        for (leaf, v) in &new_leaves {
            let old = old_leaves.iter().find(|(p, _)| p == leaf).map(|(_, o)| o);
            if old.is_none_or(|o| !json_eq(o, v)) {
                edits.push((with(destination, leaf), v.clone()));
            }
        }
        // A `null` leaf the rewrite struck goes too; `scalar_leaves` skips it.
        let (mut before_paths, mut after_paths) = (Vec::new(), Vec::new());
        leaf_paths(value, &mut Vec::new(), &mut before_paths);
        leaf_paths(rewritten, &mut Vec::new(), &mut after_paths);
        for leaf in before_paths.into_iter().filter(|p| !after_paths.contains(p)) {
            edits.push((with(destination, &leaf), Json::Null));
        }
        if edits.is_empty() {
            Ok(text)
        } else {
            set(&text, edits)
        }
    }
}

/// Writes the keys of `value` that `existing` (the mapping at `at`) lacks. The
/// engine refused a key both hold unless both are mappings, so the rest is a
/// straight add.
fn write_merged(text: &str, at: &[String], existing: &Json, value: &Json) -> R<String> {
    let mut text = text.to_string();
    let Json::Object(children) = value else {
        return Ok(text);
    };
    for (key, child) in children {
        let here = with(at, std::slice::from_ref(key));
        let held = existing.get(key);
        text = match (held, child) {
            (Some(held @ Json::Object(_)), Json::Object(_)) => {
                write_merged(&text, &here, held, child)?
            }
            (_, Json::Object(_) | Json::Array(_)) => patch::set_block(&text, &here, child)?,
            _ => set(&text, vec![(here, child.clone())])?,
        };
    }
    Ok(text)
}

fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim_start();
    t.is_empty() || t.starts_with('#')
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// The last line of the nested block under the key at `index`: every line
/// indented past `column`, and the entries of a sequence written at the key's own
/// column (blank and comment lines inside that span included). A scalar leaf has
/// none, and it is `index` itself.
fn block_end(lines: &[String], index: usize, column: usize) -> usize {
    let mut end = index;
    for (cursor, line) in lines.iter().enumerate().skip(index + 1) {
        if is_blank_or_comment(line) {
            continue;
        }
        let indent = indent_of(line);
        if indent < column || (indent == column && !line.trim_start_matches(' ').starts_with("- "))
        {
            break;
        }
        end = cursor;
    }
    end
}

/// Whether the key opens a block mapping entry at `column` on `line`: only
/// indentation, optionally with sequence dashes, stands left of it.
fn is_block_key_line(line: &str, column: usize, key: &str) -> bool {
    let at = line.char_indices().nth(column).map_or(line.len(), |(i, _)| i);
    let (head, tail) = line.split_at(at);
    tail.strip_prefix(key).is_some_and(|r| r.starts_with(':'))
        && head.trim_matches(|c| c == ' ' || c == '-').is_empty()
}

/// Where each path's key sits, for the keys the writer can act on. A flow-style
/// key shares its parent's line and a key inside a block scalar is prose, so
/// neither is left in.
fn key_lines(text: &str) -> R<HashMap<Vec<Seg>, (usize, usize)>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let all = yaml::key_lines(text).map_err(RewriteError::Parse)?;
    Ok(all
        .into_iter()
        .filter(|(path, (line, column))| match path.last() {
            Some(Seg::Key(key)) => lines
                .get(*line)
                .is_some_and(|l| is_block_key_line(l, *column, key)),
            _ => false,
        })
        .collect())
}

/// Removes the block-mapping key at each of `paths` and its nested block.
/// The paths are the concrete ones the plan struck; replaying them is what makes
/// `dct migrate` and the in-memory migration one rule. A path whose key does not
/// resolve to a block-mapping line of its own is skipped, and the final equality
/// check refuses the divergence.
fn delete_paths(text: &str, paths: &[Vec<Seg>]) -> R<String> {
    if paths.is_empty() {
        return Ok(text.to_string());
    }
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let located = key_lines(text)?;
    let mut doomed: Vec<usize> = Vec::new();
    let mut promotions: Vec<(usize, usize)> = Vec::new();
    for path in paths {
        let Some(&(index, column)) = located.get(path) else {
            continue;
        };
        doomed.push(index);
        let end = block_end(&lines, index, column);
        doomed.extend(index + 1..=end);
        if lines
            .get(index)
            .is_some_and(|l| l.trim_start_matches(' ').starts_with("- "))
        {
            promotions.push((end, column));
        }
    }
    for (end, column) in promotions {
        promote_list_item_dash(&mut lines, end, column, &doomed);
    }
    Ok(lines
        .iter()
        .enumerate()
        .filter(|(i, _)| !doomed.contains(i))
        .map(|(_, l)| l.as_str())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Moves a deleted item-leading key's `-` onto the item's next key: striking
/// the key takes the marker with it and would orphan the rest of the item.
fn promote_list_item_dash(lines: &mut [String], end: usize, column: usize, doomed: &[usize]) {
    for index in end + 1..lines.len() {
        let line = lines.get(index).map_or("", String::as_str);
        if is_blank_or_comment(line) {
            continue;
        }
        let indent = indent_of(line);
        if indent < column {
            return;
        }
        if indent == column && !doomed.contains(&index) {
            let dash = column.saturating_sub(2);
            let promoted = format!(
                "{}-{}{}",
                " ".repeat(dash),
                " ".repeat(column.saturating_sub(dash + 1)),
                line.get(column..).unwrap_or("")
            );
            if let Some(slot) = lines.get_mut(index) {
                *slot = promoted;
            }
            return;
        }
    }
}

/// Replaces the nested block under the key at `path` with `value`, as block YAML.
/// The key's line keeps everything up to its colon; the old block goes whole,
/// comments included. A path that is no block-mapping key line of its own is left
/// as is, and the final check refuses the divergence.
fn replace_block(text: &str, path: &[Seg], value: &Json) -> R<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let Some(&(index, column)) = key_lines(text)?.get(path) else {
        return Ok(text.to_string());
    };
    let head = format!(
        "{}:",
        lines
            .get(index)
            .map_or("", String::as_str)
            .split(':')
            .next()
            .unwrap_or("")
    );
    let end = block_end(&lines, index, column);
    let mut block = vec![head];
    block.extend(patch::block_lines(value, column)?);
    lines.splice(index..=end, block);
    Ok(lines.join("\n"))
}

/// Re-raises `refused` naming each edit that touches an anchored value, by file
/// and line of the key holding the anchor or alias, for the author to expand.
/// A refusal no edit explains comes back as it was.
fn refuse_anchored(text: &str, edits: &[Edit], file: Option<&str>, refused: RewriteError) -> RewriteError {
    let Ok(anchored) = yaml::anchored_lines(text) else {
        return refused;
    };
    if anchored.is_empty() {
        return refused;
    }
    let mut blocked: Vec<String> = Vec::new();
    for edit in edits {
        let paths: Vec<Vec<String>> = match edit {
            Edit::Move { from, to, .. } => vec![texts(from), texts(to)],
            Edit::Write { path, .. } | Edit::Delete { path, .. } => vec![texts(path)],
        };
        for touched in paths {
            let line = anchored.iter().find_map(|(at, line)| {
                let n = touched.len().min(at.len());
                (touched.get(..n) == at.get(..n)).then_some(*line)
            });
            if let Some(line) = line {
                let place = match file {
                    None => format!("line {line}"),
                    Some(f) => format!("{f}:{line}"),
                };
                let entry = format!("{place}: {}", edit.change());
                if !blocked.contains(&entry) {
                    blocked.push(entry);
                }
                break;
            }
        }
    }
    if blocked.is_empty() {
        return refused;
    }
    RewriteError::Migration(format!(
        "dct migrate does not rewrite keys inside a YAML anchor or its aliases, so nothing in \
         this file was changed. Expand each anchor or alias below and make the change as a \
         manual edit:\n  {}\n(dct migrate stopped at: {})",
        blocked.join("\n  "),
        message(&refused)
    ))
}
