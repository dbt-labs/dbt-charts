//! Where a finding sits in the board file. Emit sites name a model path; one pass resolves each
//! to a byte range against the parsed root document, and the wire form turns the ranges into the
//! lines and columns Python's `Diagnostic` carries.
//!
//! Resolution follows `core/parse/source_map.py`: a `key: value` entry spans the key to
//! the end of its value, a sequence item its own node; a path that does not resolve drops its last
//! segment until one does; a container collapses to its key line; a `source_needle` narrows a
//! literal block scalar to the line equal to it.

use diagnostic::{Diagnostic, ModelPath, Related, SourceRange};
use project::ProjectPath;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use yaml::{Kind, Node};

/// The root board file a compile read, and its node as migration left it.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    /// `None` for a board with no project location, whose findings then carry no range.
    pub file: Option<ProjectPath>,
    pub text: String,
    pub node: Node,
}

/// The node at `path` and where its entry starts.
fn find<'a>(root: &'a Node, path: &ModelPath) -> Option<(usize, &'a Node)> {
    let mut node = root;
    let mut start = root.span.start;
    let mut parent = "";
    for seg in &path.0 {
        match &node.kind {
            Kind::Map(map) => {
                // A tab is placed by its index, but `tabs:` is keyed by name.
                let by_index = || match parent {
                    "tabs" => map.get_index(seg.parse::<usize>().ok()?).map(|(_, e)| e),
                    _ => None,
                };
                let entry = map.get(seg).or_else(by_index)?;
                if entry.key_span == migrate::SYNTHETIC {
                    return None;
                }
                start = entry.key_span.start;
                node = &entry.value;
            }
            Kind::Seq(items) => {
                node = items.get(seg.parse::<usize>().ok()?)?;
                start = node.span.start;
            }
            Kind::Scalar(_) => return None,
        }
        parent = seg;
    }
    // A node migration made is not in the authored text.
    (node.span != migrate::SYNTHETIC || path.0.is_empty()).then_some((start, node))
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The block scalar's content line equal to `needle`, as the range of that line's text.
fn needle_line(text: &str, value: &Node, needle: &str) -> Option<SourceRange> {
    if !text[value.span.start..].starts_with('|') {
        return None;
    }
    let first = line_end(text, value.span.start) + 1;
    let first_line = text.get(first..)?.lines().next()?;
    let indent = first_line.len() - first_line.trim_start().len();
    let mut at = first;
    for line in text.get(first..)?.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        if !body.trim().is_empty() && body.len() - body.trim_start().len() < indent {
            break;
        }
        if body.get(indent..) == Some(needle) {
            return Some(SourceRange::new(at + indent, at + body.len()));
        }
        at += line.len();
    }
    None
}

/// Where the SQL parser stopped: its line and columns within the SQL text, and that line's text.
pub struct SqlPosition<'a> {
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub line_text: &'a str,
}

impl<'a> SqlPosition<'a> {
    fn of(d: &'a Diagnostic) -> Option<Self> {
        let number = |name: &str| d.params.get(name)?.as_u64().map(|n| n as usize);
        Some(Self {
            line: number("sql_line")?,
            start_col: number("sql_start_col")?,
            end_col: number("sql_end_col")?,
            line_text: d.params.get("sql_line_text")?.as_str()?,
        })
    }
}

/// The token the parser stopped at, in a literal block scalar:
/// only when the block's own line is the line the parser measured, so a rewrite of the SQL on its
/// way to the parser never lands the mark on the wrong token.
fn sql_token(text: &str, value: &Node, at: &SqlPosition) -> Option<SourceRange> {
    if !text[value.span.start..].starts_with('|') {
        return None;
    }
    let first = line_end(text, value.span.start) + 1;
    let first_line = text.get(first..)?.lines().next()?;
    let indent = first_line.len() - first_line.trim_start().len();
    let mut start = first;
    let line = text
        .get(first..)?
        .split_inclusive('\n')
        .nth(at.line.checked_sub(1)?)?;
    for earlier in text.get(first..)?.split_inclusive('\n').take(at.line - 1) {
        start += earlier.len();
    }
    let body = line.trim_end_matches(['\n', '\r']);
    let content = body.get(indent..).filter(|c| *c == at.line_text)?;
    // Columns are 1-based, the end one past the token (sqlglot's, as Python adds them to its own).
    let byte = |col: usize| {
        let index = col.checked_sub(1)?;
        match index == content.chars().count() {
            true => Some(content.len()),
            false => content.char_indices().nth(index).map(|(i, _)| i),
        }
    };
    Some(SourceRange::new(
        start + indent + byte(at.start_col)?,
        start + indent + byte(at.end_col)?,
    ))
}

/// The model paths a finding may sit at, best first. A path walks up to its nearest authored
/// ancestor, never to the bare top-level section. A query failure that names only its chart tries
/// the query's SQL first: the SQL is what is wrong, though the chart's own `path` still names it.
fn candidates(path: &ModelPath, query: Option<&str>) -> Vec<ModelPath> {
    let named = |segments: &[&str]| ModelPath(segments.iter().map(ToString::to_string).collect());
    if let (Some(query), [charts, id]) = (query, path.0.as_slice()) {
        if charts == "charts" {
            return vec![
                named(&["queries", query, "sql"]),
                named(&["queries", query]),
                named(&["charts", id, "query", "sql"]),
                named(&["charts", id, "query"]),
                path.clone(),
            ];
        }
    }
    let len = path.0.len();
    (len.min(2)..=len)
        .rev()
        .filter_map(|n| path.0.get(..n))
        .map(|prefix| ModelPath(prefix.to_vec()))
        .collect()
}

fn resolve(
    root: &Node,
    text: &str,
    path: &ModelPath,
    query: Option<&str>,
    needle: Option<&str>,
    sql: Option<&SqlPosition>,
) -> Option<SourceRange> {
    let (start, node) = candidates(path, query)
        .iter()
        .find_map(|candidate| find(root, candidate))?;
    let range = SourceRange::new(start, node.span.end);
    if matches!(node.kind, Kind::Map(_) | Kind::Seq(_)) {
        let end = line_end(text, start);
        return Some(match range.end > end {
            true => SourceRange {
                end,
                lines_only: true,
                ..range
            },
            false => range,
        });
    }
    let narrowed = sql
        .and_then(|at| sql_token(text, node, at))
        .or_else(|| needle.and_then(|n| needle_line(text, node, n)));
    Some(narrowed.unwrap_or(range))
}

/// Where a finding a host raised after compile sits in the board file, `path` in Python's grammar:
/// a chart's `type:` tag at index 2 of `charts.<id>.<type>.…` is not a YAML key and is dropped
/// (only there, so a chart named `line` is never mistaken for it). The range is resolved as a
/// compile finding's is, then in the wire shape. `None` when nothing resolves, or the board has no
/// project location.
pub fn locate_external(
    source: &Source,
    path: &ModelPath,
    query: Option<&str>,
    needle: Option<&str>,
    sql: Option<&SqlPosition>,
) -> Option<WireRange> {
    let mut path = path.clone();
    if let [charts, _, family, ..] = path.0.as_slice() {
        if charts == "charts" && crate::extra_field::families().contains_key(family) {
            path.0.remove(2);
        }
    }
    let range = resolve(&source.node, &source.text, &path, query, needle, sql)?;
    wire_range(source, &range)
}

/// Fills `range` from `path` on every diagnostic and related place that names a path and has no
/// range yet. A path that resolves nowhere leaves the range absent.
pub fn stamp(diagnostics: &mut [Diagnostic], root: &Node, text: &str) {
    for d in diagnostics {
        let needle = d
            .params
            .get("source_needle")
            .and_then(Value::as_str)
            .map(str::to_string);
        if d.range.is_none() {
            // Python ranges a finding that sets no path from its `field_path` param.
            let named = d
                .params
                .get("field_path")
                .and_then(Value::as_str)
                .map(|p| ModelPath(p.split('.').map(str::to_string).collect()));
            if let Some(path) = d.path.as_ref().or(named.as_ref()) {
                d.range = resolve(
                    root,
                    text,
                    path,
                    None,
                    needle.as_deref(),
                    SqlPosition::of(d).as_ref(),
                );
            }
        }
        for r in &mut d.related {
            if r.range.is_none() {
                if let Some(path) = &r.path {
                    r.range = resolve(root, text, path, None, None, None);
                }
            }
        }
    }
}

fn position(text: &str, at: usize) -> (usize, usize) {
    let start = line_start(text, at);
    (
        text[..start].matches('\n').count() + 1,
        text[start..at].chars().count() + 1,
    )
}

/// The diagnostic wire; `dbt_charts.core.diagnostics.diagnostic.Diagnostic` reads it.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WireDiagnostic<'a> {
    pub code: &'static str,
    pub params: &'a BTreeMap<&'static str, Value>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<WireRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<&'a str>,
    pub related: Vec<WireRelated>,
}

/// `SourceRange`: a resolved position in a project file.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WireRange {
    pub file: String,
    pub start_line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<WireColumns>,
}

/// `ColumnSpan`: 1-based columns within a one-line range.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WireColumns {
    pub start_col: usize,
    pub end_col: usize,
}

/// `RelatedLocation`.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WireRelated {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<WireRange>,
    pub message: String,
}

/// `None` for a range outside the root text: a span a parse error took from another file the
/// board imports names no place here.
fn wire_range(source: &Source, r: &SourceRange) -> Option<WireRange> {
    let text = &source.text;
    let fits = r.start <= r.end && text.is_char_boundary(r.start) && text.is_char_boundary(r.end);
    if !fits {
        return None;
    }
    let (start_line, start_col) = position(text, r.start);
    let (end_line, end_col) = position(text, r.end);
    // The line of the last character the range covers; `end` itself is exclusive.
    let last_char = text[..r.end].chars().next_back().map_or(0, char::len_utf8);
    let last = position(text, r.end.saturating_sub(last_char).max(r.start)).0;
    Some(WireRange {
        file: source.file.as_ref()?.as_str().into(),
        start_line,
        end_line: last,
        columns: (!r.lines_only && start_line == end_line)
            .then_some(WireColumns { start_col, end_col }),
    })
}

fn wire_related(source: &Source, r: &Related) -> WireRelated {
    WireRelated {
        path: r.path.as_ref().map(ToString::to_string),
        range: r.range.as_ref().and_then(|r| wire_range(source, r)),
        message: r.message.clone(),
    }
}

/// A syntax error in `file` (the board, or the fragment a refusal is located in), ranged as Python
/// does: at its own `line` and `column` (the column twice). libyaml's position can lie past the
/// file's last character, so no byte range holds it. The error names its file as `source`, an
/// `extends:` entry as `extends: <file>`; an error in any other file has no range here.
fn syntax_range(d: &Diagnostic, file: &ProjectPath) -> Option<WireRange> {
    let source = d.params.get("source")?.as_str()?;
    let named = source.strip_prefix("extends: ").unwrap_or(source);
    if d.code != "ERR-YAML-SYNTAX" || named != file.as_str() {
        return None;
    }
    let at = |name: &str| {
        d.params
            .get(name)
            .and_then(Value::as_u64)
            .map(|n| n as usize)
    };
    let (line, column) = (at("line")?, at("column")?);
    Some(WireRange {
        file: file.as_str().into(),
        start_line: line,
        end_line: line,
        columns: Some(WireColumns {
            start_col: column,
            end_col: column,
        }),
    })
}

/// The one order a compile reports its findings in: by where they sit in the board file (a finding
/// with no range first), then path, then code, then params. Every range indexes the board file, so no file
/// term is needed. Producers append in any order.
pub fn canonical_order(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by(|a, b| {
        let key = |d: &Diagnostic| {
            (
                d.code != "ERR-YAML-SYNTAX",
                d.params
                    .get("line")
                    .and_then(Value::as_u64)
                    .filter(|_| d.code == "ERR-YAML-SYNTAX"),
                d.range.map(|r| r.start),
                d.path.as_ref().map(|p| p.0.clone()),
            )
        };
        key(a).cmp(&key(b)).then(a.code.cmp(b.code)).then_with(|| {
            serde_json::json!(a.params)
                .to_string()
                .cmp(&serde_json::json!(b.params).to_string())
        })
    });
}

/// An error's fix as its code authored it, braces and all; a warning's with its params filled in.
fn fix(d: &Diagnostic) -> Option<String> {
    let code = d.registered();
    if code.is_some_and(|code| matches!(code.level, diagnostic::Level::Error)) {
        return code.and_then(|code| code.fix).map(str::to_string);
    }
    d.fix_text()
        .unwrap_or_else(|e| unreachable!("a compile warning words its own fix: {e}"))
}

/// The diagnostic in Python's wire shape: `code`, `params`, the finished `message` and `fix`,
/// `level`, and when known `path`, `range`, `hint` and `related`.
pub fn wire(d: &Diagnostic, source: &Source) -> Value {
    let wire = WireDiagnostic {
        code: d.code,
        params: &d.params,
        message: d
            .message()
            .unwrap_or_else(|e| unreachable!("a compile diagnostic words its own message: {e}")),
        fix: fix(d),
        level: d.registered().map(|code| code.level.as_str()),
        path: d.path.as_ref().map(ToString::to_string),
        range: source
            .file
            .as_ref()
            .and_then(|file| syntax_range(d, file))
            .or_else(|| d.range.as_ref().and_then(|r| wire_range(source, r))),
        hint: d.hint(),
        field: d.field(),
        related: d.related.iter().map(|r| wire_related(source, r)).collect(),
    };
    serde_json::to_value(wire).unwrap_or_else(|e| unreachable!("a diagnostic is plain data: {e}"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn at(text: &str, path: &str) -> Option<SourceRange> {
        let node = yaml::parse_node(text).unwrap();
        resolve(
            &node,
            text,
            &ModelPath(path.split('.').map(str::to_string).collect()),
            None,
            None,
            None,
        )
    }

    #[test]
    fn a_path_walks_up_to_its_nearest_authored_ancestor_but_never_to_the_bare_section() {
        let text = "charts:\n  a:\n    type: bar\n    x: n\ntitle: t\n";
        assert!(at(text, "charts.a.style.axis_x").is_some());
        // `charts:` spans every chart, so a finding about a missing one is located nowhere.
        assert_eq!(at(text, "charts.gone.x"), None);
        assert_eq!(at(text, "charts.gone"), None);
        assert!(at(text, "title").is_some());
    }

    #[test]
    fn a_node_migration_made_is_not_in_the_text_and_resolves_to_its_authored_ancestor() {
        let text = "rows:\n  - text: hi\n    title: t\n";
        let mut node = yaml::parse_node(text).unwrap();
        let path = |p: &str| ModelPath(p.split('.').map(str::to_string).collect());
        let Kind::Map(root) = &mut node.kind else {
            panic!("map")
        };
        let Kind::Seq(rows) = &mut root.get_mut("rows").unwrap().value.kind else {
            panic!("seq")
        };
        let Kind::Map(row) = &mut rows[0].kind else {
            panic!("map")
        };
        row.get_mut("text").unwrap().value.span = migrate::SYNTHETIC;
        row.get_mut("title").unwrap().key_span = migrate::SYNTHETIC;
        // the row itself is authored, so a made value or key lands on it, never on line 1
        let row_range = resolve(&node, text, &path("rows.0"), None, None, None).unwrap();
        assert!(row_range.start > 0);
        for made in ["rows.0.text", "rows.0.title"] {
            assert_eq!(
                resolve(&node, text, &path(made), None, None, None),
                Some(row_range),
                "{made}"
            );
        }
    }

    #[test]
    fn a_range_outside_the_text_or_inside_a_character_is_dropped() {
        let source = Source {
            file: Some(ProjectPath::try_from("b.yaml").unwrap()),
            text: "a: \u{e9}\n".to_string(),
            node: yaml::parse_node("a: 1\n").unwrap(),
        };
        assert!(wire_range(&source, &SourceRange::new(0, 5)).is_some());
        assert!(wire_range(&source, &SourceRange::new(0, 99)).is_none());
        // byte 4 is the middle of the two-byte character
        assert!(wire_range(&source, &SourceRange::new(0, 4)).is_none());
    }

    /// A located range's start line, end line and columns.
    type Located = (usize, usize, Option<(usize, usize)>);

    /// Where a host finding at `path` is located in `text`.
    fn located(
        text: &str,
        path: &str,
        query: Option<&str>,
        sql: Option<&SqlPosition>,
    ) -> Option<Located> {
        let source = Source {
            file: Some(ProjectPath::try_from("b.yaml").unwrap()),
            text: text.to_string(),
            node: yaml::parse_node(text).unwrap(),
        };
        let range = locate_external(&source, &ModelPath::parse(path).unwrap(), query, None, sql)?;
        Some((
            range.start_line,
            range.end_line,
            range.columns.map(|c| (c.start_col, c.end_col)),
        ))
    }

    const CHARTS: &str = "queries:\n  q:\n    sql: |\n      SELECT a\n      FROM t WHERE ((\ncharts:\n  c1:\n    type: bar\n    query: q\n    x: a\n  line:\n    type: line\n    x: a\n";

    #[test]
    fn a_chart_type_tag_is_dropped_only_at_its_place_in_the_path() {
        // `charts.c1.bar.x` is a model path: the tag is no YAML key
        assert_eq!(located(CHARTS, "charts.c1.bar.x", None, None), located(CHARTS, "charts.c1.x", None, None));
        assert_eq!(located(CHARTS, "charts.c1.x", None, None).unwrap().0, 10);
        // a chart named `line` keeps its name; `type` is a real key there
        assert_eq!(located(CHARTS, "charts.line.type", None, None).unwrap().0, 12);
        assert_eq!(located(CHARTS, "charts.line", None, None).unwrap().0, 11);
    }

    #[test]
    fn a_query_failure_naming_only_its_chart_lands_on_the_query_sql() {
        // the whole `sql:` block scalar, not the chart
        assert_eq!(located(CHARTS, "charts.c1", Some("q"), None).unwrap().0, 3);
        // a path inside the chart knows a line the query does not
        assert_eq!(located(CHARTS, "charts.c1.x", Some("q"), None).unwrap().0, 10);
    }

    #[test]
    fn a_sql_position_narrows_to_its_token_in_the_board_file() {
        let at = SqlPosition { line: 2, start_col: 15, end_col: 16, line_text: "FROM t WHERE ((" };
        assert_eq!(located(CHARTS, "charts.c1", Some("q"), Some(&at)), Some((5, 5, Some((21, 22)))));
    }

    #[test]
    fn a_container_collapses_to_its_key_line_and_an_unresolvable_path_has_no_range() {
        assert_eq!(located(CHARTS, "charts.c1", None, None), Some((7, 7, None)));
        assert_eq!(located(CHARTS, "charts.gone.x", None, None), None);
        assert_eq!(located(CHARTS, "charts.gone", Some("gone"), None), None);
    }

    fn token(text: &str, at: &SqlPosition) -> Option<(usize, usize)> {
        let root = yaml::parse_node(text).ok()?;
        let Kind::Map(top) = &root.kind else {
            return None;
        };
        let value = &top.get("sql")?.value;
        sql_token(text, value, at).map(|r| (r.start, r.end))
    }

    #[test]
    fn a_literal_block_is_narrowed_to_the_token_the_parser_stopped_at() {
        let text = "sql: |\n  SELECT a\n  FROM t WHERE ((\n";
        let at = SqlPosition {
            line: 2,
            start_col: 15,
            end_col: 16,
            line_text: "FROM t WHERE ((",
        };
        let (start, end) = token(text, &at).unwrap();
        assert_eq!(&text[start..end], "(");
    }

    #[test]
    fn a_line_the_parser_did_not_measure_keeps_the_whole_block() {
        let text = "sql: |\n  SELECT a\n";
        let at = SqlPosition {
            line: 1,
            start_col: 1,
            end_col: 7,
            line_text: "SELECT {{ x }}",
        };
        assert_eq!(token(text, &at), None);
    }

    #[test]
    fn a_column_past_the_line_keeps_the_whole_block() {
        let text = "sql: |\n  SELECT a\n";
        let at = SqlPosition {
            line: 1,
            start_col: 20,
            end_col: 21,
            line_text: "SELECT a",
        };
        assert_eq!(token(text, &at), None);
    }
}
