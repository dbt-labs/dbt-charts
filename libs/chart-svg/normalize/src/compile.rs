//! `compile`: a board file to a [`Structure`] (the passes before style) and, once the style seam
//! exists, a [`CompiledBoard`] (spec § 11, phase 5, slice 5A).
//!
//! The passes: read, migrate, `shape::refuse` (each file's own `grid:` as authored,
//! before the fold), parse (`FromNode`), the meta and `extends:` fold, and the `LayoutFacts` over
//! the merged root. `Structure` is the model-derive `Patch<Board>` (ids filled by `fill_ids` from
//! `LayoutFacts::board_ids`, which Python's `board.id` checks) plus the themes, notices, facts
//! and the files read, not a second board type; `hoist_charts` then moves what is inline into its
//! maps.
//!
//! [`compile`] finishes with the root style: the effective theme's (the host's `default_theme`
//! when none is named) under the board's own, which `family_reaches_recipe` first lays its pie over
//! its donut and its bar over its funnel, with its color tokens bound to the theme under the board's `palettes:` and
//! `roles:` (`Resolved::base_in`; `CompiledBoard.style`).

use crate::cache::QueryPolicy;
use crate::chart_checks::chart_checks;
use crate::deps::dependencies;
use crate::dialect_layer_checks::{dialect_mixed, layer_color_tokens};
use crate::extends::{FoldError, MetaLint, Notice};
use crate::external::{External, Imports};
use crate::files::{ProjectFiles, ReadError};
use crate::fill::{self, fill_nested, fill_queries, FillError};
use crate::focus::focus_item;
use crate::format_checks::format_checks;
use crate::hoist::{check_layers, hoist_charts, HoistError};
use crate::ids::fill_ids;
use crate::stage::{Hoisted, Stage};
use crate::index::{BoardIndex, FactsError, LayoutFacts};
use crate::lint::lint;
use crate::meta::merged_patch;
use crate::query_lints::{query_lints, QueryLints};
use crate::scope::{cascade_diagnostics, install, nested_styles, ScopeError, StyleAt};
use crate::sources::{SourceRegistry, SourceUse};
use crate::sql::{analyze_queries, QueryFacts};
use board_model::board::theme::{built_in_theme, is_built_in, resolve_over_theme, BASE_THEME};
use board_model::board::{Board, HtmlPolicy};
use board_model::cache::CacheLayer;
use board_model::chart::ChartPatch;
use board_model::ids::{ChartId, ItemId, QueryId};
use board_model::names::ThemeName;
use board_model::nested::family_reaches_recipe;
use board_model::sql_analysis::SqlAnalysis;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use migrate::{read_board, Date};
use model_core::{parse, CascadeError, Leaf, Resolved, Tri};
use project::ProjectPath;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub(crate) type Patch = <Board as Leaf>::Patch;

/// A project that remembers which files were asked for: the closure a host caches by and an async
/// host prefetches.
struct Recording<'a> {
    inner: &'a dyn ProjectFiles,
    read: RefCell<BTreeSet<ProjectPath>>,
}

impl ProjectFiles for Recording<'_> {
    fn read(&self, path: &ProjectPath) -> Result<Option<String>, ReadError> {
        self.read.borrow_mut().insert(path.clone());
        self.inner.read(path)
    }
    fn list(&self, dir: &str) -> Result<Vec<ProjectPath>, ReadError> {
        self.inner.list(dir)
    }
    fn exists(&self, path: &ProjectPath) -> Result<bool, ReadError> {
        self.read.borrow_mut().insert(path.clone());
        self.inner.exists(path)
    }
    fn located(&self) -> bool {
        self.inner.located()
    }
    fn anchor(&self) -> Option<&str> {
        self.inner.anchor()
    }
}

/// The board after the passes that need no style.
#[derive(Debug, Clone, PartialEq)]
pub struct Structure {
    /// What the board's style expressions read: a host with values for them compiles again.
    pub expressions: crate::expressions::ExpressionDeps,
    /// The board folded over its `meta.yml` chain and `extends:`, with every pass run; read it
    /// through [`Structure::patch`].
    pub(crate) patch: Patch,
    /// The built-in themes met, in order; the last is the effective theme.
    pub themes: Vec<String>,
    pub layout: LayoutFacts,
    /// What the SQL seam said about each SQL query (values and schema queries have none).
    pub queries: BTreeMap<QueryId, QueryFacts>,
    /// What each query of the root's map resolves to, by key.
    pub policies: BTreeMap<String, QueryPolicy>,
    /// Every non-fatal finding, in [`crate::locate::canonical_order`]. An error never lands here:
    /// it refuses the board.
    pub diagnostics: Vec<Diagnostic>,
    /// The query lints a query's `ignore:`, a `-- dct:ignore` comment or the `meta.yml` chain held
    /// back, which a host reports as suppressed.
    pub suppressed: Vec<Diagnostic>,
    pub index: BoardIndex,
    /// Each custom chart's template, with its channels and options checked against its header.
    pub templates: BTreeMap<ChartId, board_model::chart::custom_template::CustomTemplate>,
    /// Where migration wrote into the board file (key paths).
    pub(crate) migrated: Vec<Vec<String>>,
    /// The variables each chart and declared variable depends on, before any `chart_focus`.
    pub deps: crate::deps::Dependencies,
    /// The board's layout before a `chart_focus` narrowed it to one chart, and that chart's key: what the text document reads
    /// for the cell the chart held. `None` on a board drawn whole.
    pub focused_from: Option<(board_model::board::layout::LayoutPatch, String)>,
    /// The board's own file: the one whose queries a finding names bare (a board with no project
    /// location holds its virtual one).
    pub file: ProjectPath,
    /// The board file the diagnostics' ranges index into.
    pub source: crate::locate::Source,
    /// The host's project source declarations, as passed to compile.
    pub project_sources: BTreeMap<String, serde_json::Value>,
    /// The file sources the queries name inline (`source: data/x.csv`), by the ref as authored.
    pub inline_sources: BTreeMap<String, serde_json::Value>,

    /// Findings only `dct validate` reports; compile accepts the board ([`chart_checks`]).
    pub validate_only: Vec<Diagnostic>,
    /// The variables a `variables:` ref brought in from another file.
    pub imported_variables: BTreeSet<String>,
    /// The charts a `charts:` ref brought in from another file, by their name in this board.
    pub imported_charts: BTreeSet<String>,
    /// Every file read to get here.
    pub files: BTreeSet<ProjectPath>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CompileError {
    /// The board file is not in the project.
    Missing(ProjectPath),
    /// The text is not YAML the engine reads.
    Syntax(Vec<Diagnostic>),
    /// The YAML is not a board.
    Invalid(Vec<Diagnostic>),
    Fold(FoldError),
    Facts(FactsError),
    Hoist(HoistError),
    Fill(FillError),
    /// An authoring lint, which Python refuses the board for. `context` leads the message when
    /// the code's own template does not name the query.
    Sql {
        context: String,
        diagnostic: Box<Diagnostic>,
    },
    /// A statement outside the read-only (`sql`) or setup (`setup_sql`) allowlist, worded as
    /// Python's `MutatingSqlError` words it.
    MutatingSql {
        query: String,
        setup: bool,
        node_kind: String,
        fragment_preview: String,
    },
}

/// The project with one file's text swapped for another.
struct Overlay<'a> {
    inner: &'a dyn ProjectFiles,
    path: &'a ProjectPath,
    text: &'a str,
}

impl ProjectFiles for Overlay<'_> {
    fn read(&self, path: &ProjectPath) -> Result<Option<String>, ReadError> {
        match path == self.path {
            true => Ok(Some(self.text.to_string())),
            false => self.inner.read(path),
        }
    }
    fn list(&self, dir: &str) -> Result<Vec<ProjectPath>, ReadError> {
        self.inner.list(dir)
    }
    fn exists(&self, path: &ProjectPath) -> Result<bool, ReadError> {
        self.inner.exists(path)
    }
    fn located(&self) -> bool {
        self.inner.located()
    }
    fn anchor(&self) -> Option<&str> {
        self.inner.anchor()
    }
}

/// The byte offset of each line's start, a break being `\n`, `\r`, `\r\n` or a Unicode line break.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = match c {
            '\r' if chars.peek().is_some_and(|(_, n)| *n == '\n') => {
                chars.next();
                at + 2
            }
            '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => at + c.len_utf8(),
            _ => continue,
        };
        starts.push(next);
    }
    starts
}

/// `offset` of the repaired copy as the offset in `original` at the same line and column: the
/// copy differs from the original only by the quotes it adds to a colon value.
fn in_original(offset: usize, repaired: &str, original: &str) -> usize {
    let (copy, own) = (line_starts(repaired), line_starts(original));
    let line = copy.partition_point(|start| *start <= offset).saturating_sub(1);
    let column = offset - copy.get(line).copied().unwrap_or(0);
    let end = own.get(line + 1).copied().unwrap_or(original.len());
    let mut at = (own.get(line).copied().unwrap_or(0) + column).min(end);
    while !original.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The syntax errors of a text with colon typos, each telling where the rest of the report comes
/// from, and then the board's other findings, read from the text with each typo quoted.
fn typos_and_the_rest(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
    text: &str,
    typos: yaml::ColonTypos,
) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = typos
        .errors
        .into_iter()
        .map(|mut d| {
            let line = d.params.get("line").and_then(serde_json::Value::as_u64);
            let quoted = d.params.get("quoted_line").and_then(serde_json::Value::as_str);
            if let (Some(line), Some(quoted)) = (line, quoted) {
                let note = format!(
                    "{quoted}\nThe rest of this report comes from the file with line {line} quoted."
                );
                d.params.insert("quoted_line", note.into());
            }
            d
        })
        .collect();
    let overlay = Overlay {
        inner: files,
        path,
        text: &typos.repaired,
    };
    if let Err(rest) = compile(&overlay, path, host) {
        let mut rest = rest.diagnostics();
        if let Ok(node) = yaml::parse_node(&typos.repaired) {
            let node = read_board(node, host.today).node;
            crate::locate::stamp(&mut rest, &node, &typos.repaired);
        }
        let place = |range: &mut Option<diagnostic::SourceRange>| {
            *range = range.map(|r| diagnostic::SourceRange {
                start: in_original(r.start, &typos.repaired, text),
                end: in_original(r.end, &typos.repaired, text),
                ..r
            });
        };
        for d in &mut rest {
            place(&mut d.range);
            d.related.iter_mut().for_each(|r| place(&mut r.range));
        }
        found.extend(rest);
    }
    found
}

/// A syntax error names the file it is in as `source`, as Python's compile does for the text it
/// was given.
pub(crate) fn named_source(mut found: Vec<Diagnostic>, name: &str) -> Vec<Diagnostic> {
    for d in &mut found {
        if d.params.get("source").and_then(serde_json::Value::as_str) == Some(yaml::UNNAMED_SOURCE)
        {
            d.params.insert("source", name.into());
        }
    }
    found
}

impl Structure {
    /// The folded board, as the passes left it.
    pub fn patch(&self) -> &Patch {
        &self.patch
    }

    /// The non-fatal findings in Python's wire shape, ranges resolved against the board file.
    pub fn wire_diagnostics(&self) -> Vec<serde_json::Value> {
        let source = &self.source;
        self.diagnostics
            .iter()
            .map(|d| crate::locate::wire(d, source))
            .collect()
    }
}

/// `diagnostics` in the wire shape a warning has: a `path` resolved to a line/column `range` in
/// the board file at `path`, read from its own text. With no board text to read, no range.
pub fn wire_located(
    mut diagnostics: Vec<Diagnostic>,
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    today: Date,
) -> Vec<serde_json::Value> {
    // A read failure leaves the finding without a range.
    let text = files.read(path).ok().flatten().unwrap_or_default();
    let node = match yaml::parse_node(&text) {
        Ok(node) => {
            let node = read_board(node, today).node;
            crate::locate::stamp(&mut diagnostics, &node, &text);
            node
        }
        Err(_) => yaml::Node {
            span: migrate::SYNTHETIC,
            kind: yaml::Kind::Map(Default::default()),
        },
    };
    let source = crate::locate::Source {
        file: files.located().then(|| path.clone()),
        text,
        node,
    };
    crate::locate::canonical_order(&mut diagnostics);
    diagnostics
        .iter()
        .map(|d| crate::locate::wire(d, &source))
        .collect()
}

impl Structure {
    /// [`Self::suppressed`] in the wire shape [`Self::wire_diagnostics`] has.
    pub fn wire_suppressed(&self) -> Vec<serde_json::Value> {
        self.suppressed
            .iter()
            .map(|d| crate::locate::wire(d, &self.source))
            .collect()
    }

    /// [`Self::validate_only`] in Python's wire shape, as [`Self::wire_diagnostics`] does.
    pub fn wire_validate_only(&self) -> Vec<serde_json::Value> {
        self.validate_only
            .iter()
            .map(|d| crate::locate::wire(d, &self.source))
            .collect()
    }
}

impl CompileError {
    /// A refusal no registered code classifies, as Python reports one it raises without a code:
    /// `ERR-INTERNAL` carrying the text.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::Invalid(vec![diag::err_internal(message.into())])
    }

    /// The refusal's diagnostics in the wire shape a warning has: a `path` resolved to a
    /// line/column `range` in the board file, from the file's own text. A refusal with no board
    /// text to read carries no range. A span a parse took from a file the board imports indexes
    /// that file, so only a syntax error in the board itself keeps its own range; every other
    /// range is dropped and located again by its path, against the board.
    pub fn wire_diagnostics(
        &self,
        files: &dyn ProjectFiles,
        path: &ProjectPath,
        today: Date,
    ) -> Vec<serde_json::Value> {
        let mut diagnostics = self.diagnostics();
        if !matches!(self, Self::Syntax(_)) {
            for d in &mut diagnostics {
                d.range = None;
                d.related.iter_mut().for_each(|r| r.range = None);
            }
        }
        // A fragment's finding sits in the fragment's own file.
        let path = match self {
            Self::Fold(FoldError::Invalid { fragment, .. }) => fragment,
            _ => path,
        };
        wire_located(diagnostics, files, path, today)
    }

    /// The registered diagnostics of the refusal; never empty (a refusal with no code of its own
    /// is `ERR-INTERNAL`), so a host never receives a refusal it cannot report.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        match self {
            Self::Missing(p) => vec![diag::err_file_not_found(p.to_string())],
            Self::Syntax(d) | Self::Invalid(d) => d.clone(),
            Self::Sql { diagnostic, .. } => vec![(**diagnostic).clone()],
            Self::Fold(e) => e.diagnostics(),
            Self::Facts(e) => e.diagnostics(),
            Self::Hoist(e) => e.diagnostics(),
            Self::Fill(e) => e.diagnostics(),
            Self::MutatingSql {
                node_kind,
                fragment_preview,
                ..
            } => vec![diag::err_mutating_sql(
                node_kind.as_str(),
                fragment_preview.as_str(),
            )],
        }
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(p) => write!(f, "{p} does not exist"),
            Self::Syntax(d) | Self::Invalid(d) => {
                let each: Vec<String> = d
                    .iter()
                    .map(|d| d.message().unwrap_or_else(|_| d.code.to_string()))
                    .collect();
                write!(f, "{}", each.join("; "))
            }
            Self::Fold(e) => e.fmt(f),
            Self::Facts(e) => e.fmt(f),
            Self::Hoist(e) => e.fmt(f),
            Self::Fill(e) => e.fmt(f),
            Self::Sql {
                context,
                diagnostic,
            } => match diagnostic.message() {
                Ok(m) => write!(f, "{context}{m}"),
                Err(_) => write!(f, "{context}{}", diagnostic.code),
            },
            Self::MutatingSql {
                query,
                setup,
                node_kind,
                fragment_preview,
            } => {
                let (label, policy, body) = match setup {
                    true => (
                        " setup_sql",
                        "setup_sql",
                        "  Allowed: CREATE TEMP FUNCTION / TEMP TABLE / TEMP VIEW (any dialect) and CREATE [OR REPLACE] MACRO (DuckDB).",
                    ),
                    false => (
                        "",
                        "read-only SQL",
                        "  Allowed: SELECT, WITH, UNION, INTERSECT, EXCEPT, DESCRIBE, SHOW, EXPLAIN of an allowed inner statement.",
                    ),
                };
                write!(
                    f,
                    "Query '{query}'{label}: dct refuses to execute SQL outside the {policy} allowlist.\n\n  Statement: {node_kind}\n  Preview:   {fragment_preview}\n\n{body}\n  See dbt_charts/core/query/sql_guard.py for the full allowlist."
                )
            }
        }
    }
}

impl std::error::Error for CompileError {}

impl From<FoldError> for CompileError {
    fn from(e: FoldError) -> Self {
        Self::Fold(e)
    }
}

impl From<FillError> for CompileError {
    fn from(e: FillError) -> Self {
        Self::Fill(e)
    }
}

impl From<HoistError> for CompileError {
    fn from(e: HoistError) -> Self {
        Self::Hoist(e)
    }
}

impl From<crate::files::ReadError> for CompileError {
    fn from(e: crate::files::ReadError) -> Self {
        Self::Invalid(vec![e.diagnostic()])
    }
}

impl From<FactsError> for CompileError {
    fn from(e: FactsError) -> Self {
        Self::Facts(e)
    }
}

/// What the host supplies to a compile, beside the board's files and path.
#[derive(Clone, Copy)]
pub struct HostInputs<'a> {
    /// Where a plain board name in `extends:` is looked up (`"."` is the project root).
    pub boards_root: &'a str,
    pub today: Date,
    /// The built-in theme a board uses when neither it nor a `meta.yml` names one; the host reads
    /// it from its configuration. Only [`compile`] reads it.
    pub default_theme: &'a str,
    /// The tier the host pins in its environment (Cloud's `DCT_HTML_POLICY_CEILING`); it wins
    /// outright, and only without it does the project's `dbt_charts.yml` set the ceiling.
    pub html_policy_ceiling: Option<HtmlPolicy>,
    pub sql: &'a dyn SqlAnalysis,
    /// The host's project source registry, the dbt profile's implicit entry included
    /// ([`SourceRegistry::empty`] for a project with neither). A SQL query naming no source takes
    /// the board's own default, else the registry's implicit one.
    pub sources: &'a SourceRegistry,
    /// The project's `cache:` block, the root of every query's cache cascade; the host reads it
    /// from `dbt_charts.yml` (over its shipped default) and has no silent default to supply.
    pub cache_root: &'a CacheLayer,
    /// The `cache:` layer each declared source authors, by source name.
    pub source_caches: &'a BTreeMap<String, CacheLayer>,
    /// The user named the board file directly, not by walking a directory. Only a markdown board
    /// reads it: a named file with a chart fence is a board without a `board:` key.
    pub named: bool,
    /// The project's `markdown_metadata_table` setting: a markdown board's front matter, less
    /// the `board:` key, is the first `text:` row of its layout.
    pub markdown_metadata_table: bool,
    /// What the host renders alone, if not the whole board.
    pub focus: Option<Focus<'a>>,
    /// The run's values the board's style expressions read; `None` drops each expression.
    pub expression_values: Option<&'a crate::expressions::ExpressionValues>,
}

/// The part of a board a host renders alone: the compile narrows to it, as the board's layout facts and
/// styles are keyed by tree position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus<'a> {
    /// One chart (Python's `focus_on_chart`), as if the board authored `chart_focus:`; it replaces a
    /// focus the board authors, as Python's focus after the compile does.
    Chart(&'a str),
    /// One top-level layout item (Python's `focus_on_item`): a markdown fence.
    Item(usize),
}

/// A board folded over its `meta.yml` chain and `extends:` and hoisted: what every later pass starts from.
struct Folded<'a> {
    files: Recording<'a>,
    patch: Stage<Hoisted>,
    /// The board file's own `id:`, which the fold drops.
    own_id: Option<board_model::ids::BoardId>,
    notices: Vec<String>,
    merge_notices: Vec<Notice>,
    /// WARN-RESTATED-STYLE of the board's own file (Python's merge-time restated findings).
    restated: Vec<Diagnostic>,
    themes: Vec<String>,
    lint: MetaLint,
    /// The effective theme: the last one the fold met, else the host's default.
    theme: String,
    own_format_names: BTreeSet<String>,
    /// The restated `input` and `data_type` of the board file's own variables: a variable a
    /// `meta.yml` or extends layer brings is not one this file can edit.
    own_variables: Vec<Diagnostic>,
    /// Variables a `variables:` ref brought in: another file's to judge, not this one's.
    imported_variables: BTreeSet<String>,
    imported_charts: BTreeSet<String>,
    index: BoardIndex,
    /// Where migration wrote into the document: restated checks judge only what the user wrote.
    migrated: Vec<Vec<String>>,
    /// The board file's text and its node as migration left it, which findings' ranges index into.
    text: String,
    as_written: yaml::Node,
    /// The placed boards that are long prose, by position.
    prose_imports: BTreeSet<ItemId>,
    imported_boards: BTreeSet<ItemId>,
    inline_sources: BTreeMap<String, serde_json::Value>,
    expressions: crate::expressions::ExpressionDeps,
}

/// What search and listings read of a board: its index and the files read to get it. It stops
/// before the SQL seam, the lints and the style, none of which the index depends on, so a board
/// whose SQL does not parse or is not a select is still indexed.
pub fn compile_index(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
) -> Result<(BoardIndex, BTreeSet<ProjectPath>), CompileError> {
    let folded = fold(files, path, host, false, &mut Vec::new())?;
    Ok((folded.index, folded.files.read.into_inner()))
}

fn fold<'a>(
    files: &'a dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
    restated: bool,
    gathered: &mut Vec<Diagnostic>,
) -> Result<Folded<'a>, CompileError> {
    let HostInputs {
        boards_root,
        today,
        sources,
        named,
        markdown_metadata_table,
        ..
    } = *host;
    let project = files;
    let files = Recording {
        inner: files,
        read: RefCell::default(),
    };
    let text = files
        .read(path)?
        .ok_or_else(|| CompileError::Missing(path.clone()))?;
    let markdown = crate::markdown::is_markdown(path);
    let node = if markdown {
        crate::markdown::read(&text, path, named, markdown_metadata_table)
    } else {
        yaml::parse_node(&text)
    }
    .map_err(|found| {
        let found = match yaml::colon_typos(&text).filter(|_| !markdown) {
            Some(typos) => typos_and_the_rest(project, path, host, &text, typos),
            None => found,
        };
        match files.located() {
            true => CompileError::Syntax(named_source(found, path.as_str())),
            false => CompileError::Syntax(found),
        }
    })?;
    let migrated = read_board(node, today);
    gathered.extend(migrated.notices.iter().map(|message| {
        schema_migrated(
            &Notice {
                file: path.clone(),
                message: message.clone(),
            },
            files.located(),
        )
    }));
    let migrated_paths = migrated_paths(&migrated.edits);
    let mut node = migrated.node;
    let as_written = node.clone();
    let mut imports = Imports::default();
    External {
        files: &files,
        today,
        values: host.expression_values,
    }
    .resolve_refs(&mut node, path, &mut imports, "")?;
    let mut expressions = crate::expressions::apply(&mut node, host.expression_values)
        .map_err(CompileError::Invalid)?;
    crate::shape::refuse(&node).map_err(|d| CompileError::Invalid(vec![d]))?;
    crate::names::refuse(&node, true).map_err(|d| CompileError::Invalid(vec![d]))?;
    let broken = crate::constraints::refuse(&node);
    let retired = crate::retired::RetiredKeys::of(&node);
    let parsed = parse::<Board>(&node, Some(&retired));
    // A model's own rules wait for its fields to parse: Python asks them after validation.
    let parse_paths: Vec<String> = parsed.errors.iter().map(|e| e.path()).collect();
    let templates = match parsed.errors.is_empty() {
        true => Vec::new(),
        false => crate::custom::available(&files)?,
    };
    let invalid: Vec<Diagnostic> = parsed
        .errors
        .into_iter()
        .map(|e| crate::extra_field::special(e.into_diagnostic(), &as_written, &text, &templates))
        .collect();
    let mut invalid = crate::extra_field::untyped_items(invalid, &as_written);
    invalid.extend(broken.into_iter().filter(|d| {
        let at = d.path.as_ref().map(ToString::to_string).unwrap_or_default();
        // Python rewrites `theme:` before it validates a field, so that refusal always stands.
        d.code == "ERR-THEME-AND-EXTENDS"
            || !parse_paths
                .iter()
                .any(|q| q == &at || at.is_empty() || q.starts_with(&format!("{at}.")))
    }));
    if !invalid.is_empty() {
        return Err(CompileError::Invalid(invalid));
    }
    // The fold drops a board's `id:` (a template's is not inherited), but the board file's own
    // names the root, and the hidden variables built on it.
    let own_id = parsed.twin.body.id.clone();
    let own_variables = crate::restated_variables::variables(&parsed.twin, &imports.variables);
    let own_format_names = crate::board_warnings::own_format_names(&parsed.twin);
    let merged = merged_patch(parsed.twin, path, boards_root, &files, today, host.expression_values)?;
    expressions.extend(merged.expressions.clone());
    gathered.extend(
        merged
            .notices
            .iter()
            .map(|n| schema_migrated(n, files.located())),
    );
    check_layers(&merged.layers)?;
    let theme = merged
        .themes
        .last()
        .map_or(host.default_theme, String::as_str)
        .to_string();
    // The compile report carries the board's own file's restatements; an index has no use for them.
    let restated = if restated {
        let defaults = crate::restated_defaults::defaults(&as_written, &merged.layers)
            .map_err(|e| CompileError::Invalid(vec![diag::err_internal(e)]))?;
        merged
            .restated(host.default_theme)
            .map_err(|e| CompileError::Invalid(vec![diag::err_internal(e.to_string())]))?
            .into_iter()
            .chain(merged.warnings.iter().cloned())
            .map(|w| w.diagnostic)
            .chain(defaults)
            .filter(|d| !written_by_migration(d, &migrated_paths))
            .collect()
    } else {
        Vec::new()
    };
    let mut patch = merged.patch;
    if markdown {
        crate::markdown::with_document_style(&mut patch.body.style);
    }
    if !crate::hoist::has_content!(patch.body) {
        return Err(CompileError::Invalid(vec![diag::err_validation_field(
            "",
            crate::hoist::NO_CONTENT,
        )]));
    }
    let scope = crate::board_files::declare(
        &Default::default(),
        patch.body.variables.declared.iter().map(|(n, v)| (n, v.into())),
    );
    if let Some(layout) = &mut patch.body.layout {
        let external = External {
            files: &files,
            today,
            values: host.expression_values,
        };
        crate::board_files::inline(
            layout,
            &ItemId::root(),
            "",
            &scope,
            &mut vec![path.clone()],
            &external,
            &mut imports,
        )?;
    }
    expressions.extend(std::mem::take(&mut imports.expressions));
    let own_queries: BTreeSet<String> = patch.body.queries.keys().cloned().collect();
    let own_charts: BTreeSet<String> = patch.body.charts.keys().cloned().collect();
    let (mut index, inline_sources) =
        hoist_charts(&mut patch, path, &files, today, &imports, sources)
            .map_err(|e| e.hinted(&as_written, &text, &files))?;
    index.facts = crate::search::board_facts(&patch, path, &own_queries, &own_charts);
    Ok(Folded {
        files,
        patch: Stage::new(patch),
        own_id,
        notices: migrated.notices,
        merge_notices: merged.notices,
        restated,
        themes: merged.themes,
        lint: merged.lint,
        theme,
        own_format_names,
        own_variables,
        imported_variables: imports.variables,
        imported_charts: imports.charts.keys().cloned().collect(),
        index,
        migrated: migrated_paths,
        text,
        as_written,
        prose_imports: imports.prose,
        imported_boards: imports.boards,
        inline_sources,
        expressions,
    })
}

/// The board at `path`, through the passes that need no style.
pub fn compile_structure(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
) -> Result<Structure, CompileError> {
    let mut structure = structure_found(files, path, host, &mut Vec::new())?;
    crate::locate::canonical_order(&mut structure.diagnostics);
    Ok(structure)
}

fn structure_found(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
    gathered: &mut Vec<Diagnostic>,
) -> Result<Structure, CompileError> {
    let HostInputs {
        html_policy_ceiling,
        sources,
        sql,
        today,
        cache_root,
        source_caches,
        focus,
        ..
    } = *host;
    let Folded {
        files,
        patch,
        own_id,
        notices,
        merge_notices,
        restated,
        themes,
        lint: meta_lint,
        theme,
        own_format_names,
        own_variables,
        imported_variables,
        imported_charts,
        mut index,
        migrated,
        text,
        as_written,
        prose_imports,
        imported_boards,
        inline_sources,
        expressions,
    } = fold(files, path, host, true, gathered)?;
    let patch = fill_queries(patch)?;
    let policies = crate::cache::policies(&patch, &index, cache_root, source_caches)?;
    let (queries, analysis) = analyze_queries(&patch, path, sql)?;
    dialect_mixed(&patch)?;
    let mut diagnostics = own_variables;
    diagnostics.extend(analysis);
    let ceiling = match html_policy_ceiling {
        Some(pinned) => pinned,
        None => fill::html_policy_ceiling(&files)?,
    };
    let requested = patch.body.html_policy;
    let (patch, auto_detected) = fill_nested(patch, ceiling)?;
    index.input_auto_detected = auto_detected;
    let patch = patch.with_id(own_id);
    diagnostics.extend(
        requested
            .zip(patch.body.html_policy)
            .and_then(|(req, eff)| {
                crate::board_warnings::html_policy_capped(req, eff, html_policy_ceiling.is_some())
            }),
    );
    let mut layout = LayoutFacts::of_patch(&patch, path, &files, today, 0)?;
    layout.prose_imports.extend(prose_imports);
    layout.imported_boards = imported_boards;
    let deps = dependencies(&patch, path, &queries, &index);
    let declared: BTreeSet<String> = deps.variables.keys().cloned().collect();
    let unknown = crate::undeclared_variables::check(&patch, &queries, &index, &declared, &layout)?;
    if !unknown.is_empty() {
        return Err(CompileError::Invalid(unknown));
    }
    crate::variable_checks::check(&patch)?;
    crate::regional_checks::check(&patch).map_err(|d| CompileError::Invalid(vec![d]))?;
    let text_errors = crate::text_checks::check(&patch, &index)?;
    if !text_errors.is_empty() {
        return Err(CompileError::Invalid(text_errors));
    }
    let undrawn = crate::authoring_warnings::undrawn_pattern_pins(&as_written, &patch);
    if !undrawn.is_empty() {
        return Err(CompileError::Invalid(undrawn));
    }
    // A board that authors `chart_focus:` is compiled narrowed, with no text of its own to read; a
    // host's focus narrows after the warnings, which judge the whole board.
    let authored_focus = matches!(patch.chart_focus, Tri::Value(_));
    let patch = match focus {
        Some(Focus::Chart(named)) => {
            let named = board_model::ids::ChartId::try_from(named).map_err(|e| CompileError::internal(&e))?;
            patch.with_chart_focus(named)
        }
        _ => patch,
    };
    let focused = matches!(patch.chart_focus, Tri::Value(_));
    let facts = crate::board_warnings::Facts {
        theme: &theme,
        public_ids: &index.public_ids,
        own_format_names,
        text_queries: &index.text_queries,
        expression_queries: &expressions.queries,
    };
    diagnostics.extend(lint(
        &patch,
        path,
        &layout.charts,
        &layout.prose_imports,
        focused,
        &queries,
        &facts,
    ));
    diagnostics.extend(source_zone_warnings(&patch, sources));
    diagnostics.extend(
        crate::authoring_warnings::of_file(&as_written).map_err(|e| CompileError::internal(&e))?,
    );
    diagnostics.extend(crate::authoring_warnings::orphan_pins(&as_written, &patch));
    let public = |key: &str| {
        let (_, public) = index.public_ids.iter().find(|(id, _)| id.as_str() == key)?;
        Some(public.clone())
    };
    diagnostics.extend(crate::authoring_warnings::self_filtering_links(&patch, &queries, &public));
    if !authored_focus {
        let queries_named: BTreeSet<&str> = queries
            .keys()
            .map(|id| id.name().as_str())
            .filter(|name| !name.starts_with('_') && !name.starts_with('@'))
            .collect();
        diagnostics.extend(
            crate::authoring_warnings::undeclared_text_names(&patch, &layout.imported_boards, &declared, &queries_named)
                .map_err(|d| CompileError::Invalid(vec![d]))?,
        );
    }
    let mut focused_from = None;
    let (mut patch, kept) = match focus {
        Some(Focus::Item(at)) => (focus_item(patch, at, &deps)?, Some(None)),
        Some(Focus::Chart(_)) | None => {
            let before = patch.body.layout.clone();
            let (patch, kept) = crate::focus::focus(patch, &index, &deps)?;
            focused_from = before.zip(kept.clone());
            (patch, kept.map(Some))
        }
    };
    if let Some(kept) = kept {
        // Python allocates the single-series rhythm before it narrows: a chart keeps the slot it held.
        let held: BTreeMap<String, Option<_>> = layout
            .charts
            .iter()
            .filter(|(_, name)| kept.as_ref().is_none_or(|kept| *name == kept))
            .map(|(at, name)| (name.clone(), layout.chart_facts.get(at).and_then(|facts| facts.rhythm_slot)))
            .collect();
        // The focused board is rows of one item, so its facts are read again; the root keeps the
        // id and heading level the board as written gave it, which Python stored before narrowing.
        let root = ItemId::root();
        let (id, level) = (
            layout.board_ids.remove(&root),
            layout.structural_title_level.remove(&root),
        );
        let first_row = if let Some(Focus::Item(at)) = focus { at } else { 0 };
        if matches!(focus, Some(Focus::Item(_))) {
            // The nested boards' ids are built on the root's, which the narrowing's lost title would change.
            let id = id.as_deref().and_then(|text| board_model::ids::BoardId::try_from(text).ok());
            patch = patch.with_id_if_unset(id);
        }
        layout = LayoutFacts::of_patch(&patch, path, &files, today, first_row)?;
        for (at, name) in &layout.charts {
            if let (Some(slot), Some(facts)) = (held.get(name), layout.chart_facts.get_mut(at)) {
                facts.rhythm_slot = *slot;
            }
        }
        layout.board_ids.extend(id.map(|id| (root.clone(), id)));
        layout
            .structural_title_level
            .extend(level.map(|level| (root, level)));
    }
    if let Some(found) = crate::palette_checks::palette_checks(&patch, &public) {
        return Err(CompileError::Invalid(vec![found]));
    }
    let found = chart_checks(&patch, &|key| public_id(&index, key))?;
    if !found.errors.is_empty() {
        return Err(CompileError::Invalid(found.errors));
    }
    diagnostics.extend(found.warnings);
    let patch = fill_ids(patch, &layout)?;
    let templates = crate::custom::check(&patch.body.charts, &index.public_ids, &files)?;
    let QueryLints {
        reported: query_findings,
        mut suppressed,
    } = query_lints(&patch, path, &layout.charts, &queries, &meta_lint);
    let mut diagnostics: Vec<Diagnostic> = notices
        .into_iter()
        .map(|message| Notice {
            file: path.clone(),
            message,
        })
        .chain(merge_notices)
        .map(|n| schema_migrated(&n, files.located()))
        .chain(restated)
        .chain(diagnostics)
        .chain(query_findings)
        .collect();
    if crate::markdown::is_markdown(path) {
        let untitled = !matches!(&patch.body.title, Tri::Value(t) if !t.as_str().is_empty());
        crate::markdown::without_section_heading_warnings(&mut diagnostics, untitled);
    }
    crate::locate::stamp(&mut diagnostics, &as_written, &text);
    crate::locate::stamp(&mut suppressed, &as_written, &text);
    let located = files.located();
    let read = files.read.into_inner();
    Ok(Structure {
        patch: patch.into_patch(),
        themes,
        layout,
        queries,
        policies,
        diagnostics,
        suppressed,
        index,
        templates,
        deps,
        focused_from,
        file: path.clone(),
        source: crate::locate::Source {
            file: located.then(|| path.clone()),
            text,
            node: as_written,
        },
        project_sources: sources.declarations().clone(),
        inline_sources,
        validate_only: found.validate_only,
        migrated,
        imported_variables,
        imported_charts,
        files: read,
        expressions,
    })
}

/// The paths whose value migration produced: a written value, or a moved one that landed
/// different from what the author typed. A rename or identity respelling keeps the author's value.
fn migrated_paths(edits: &[migrate::Edit]) -> Vec<Vec<String>> {
    use migrate::{Edit, Seg};
    let segs = |path: &[Seg]| -> Vec<String> {
        path.iter()
            .map(|s| match s {
                Seg::Key(k) => k.clone(),
                Seg::Index(i) => i.to_string(),
            })
            .collect()
    };
    let mut out: Vec<Vec<String>> = edits
        .iter()
        .filter_map(|e| match e {
            Edit::Move {
                to, before, after, ..
            } if after.as_ref() != Some(before) => Some(segs(to)),
            Edit::Write { path, .. } => Some(segs(path)),
            _ => None,
        })
        .collect();
    // The `theme:` key is the board's `extends:` entry as the fold reads it.
    if out.iter().any(|p| p.as_slice() == ["theme"]) {
        out.push(vec!["extends".to_string()]);
    }
    out
}

/// A restated finding at or under a value migration produced: the author never typed it, so it
/// is not theirs to delete.
pub(crate) fn written_by_migration(d: &Diagnostic, migrated: &[Vec<String>]) -> bool {
    d.path
        .as_ref()
        .is_some_and(|p| migrated.iter().any(|m| p.0.starts_with(m)))
}

/// The finished board.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledBoard {
    pub structure: Structure,
    /// The root board's style: the effective theme's under the board's own, with every color
    /// token and palette name resolved, the named fonts expanded and every inherited leaf filled.
    /// `style.total` is the value; the layers it came from stay for a nested scope to apply to.
    pub style: Resolved<Style>,
    /// Every nested board's and tab's style, by its position (`ItemId` printed form): the parent's
    /// authored style crossing in as `nested::in_force` lets it, over the same theme.
    pub nested: BTreeMap<String, Resolved<Style>>,
    /// The per-placement family style, keyed by position like `LayoutFacts.chart_facts` (Python
    /// compiles a copy of a chart per place): the chart's own `style:` folded, tokens resolved,
    /// over the scope the placement sits in. A chart that authored none holds its scope's style.
    pub placed: BTreeMap<String, Resolved<Style>>,
    /// The own tier of each placement, keyed like `placed`: the chart's own `style:` as a board-style
    /// layer with its color tokens resolved against the scope it sits in (empty for a chart that
    /// authored none). For render cascades that rank the chart's own above its family's and the
    /// board's, which the folded `placed` total cannot tell apart.
    pub placed_own: BTreeMap<String, <Style as Leaf>::Patch>,
    /// The scope each placement whose chart paints its own fill sits in, keyed like `placed`: its scope's
    /// style with its family's `charts.<slot>` tier on the chart's canvas, what a layer's own style lays
    /// over. Every other placement's scope is its board's (`style` or `nested`).
    pub placed_scope: BTreeMap<String, Resolved<Style>>,
    /// What each nested board's own `style:` authors, by its position: nothing for a board that writes
    /// none. The patch alone, never the style it inherits from the boards above, so a reader tells a
    /// leaf the board set from one it took from its parent through `IsAuthored`.
    pub authored: BTreeMap<String, <Style as Leaf>::Patch>,
    /// Each defined chart's style at the root scope, by the name it is defined under: what the
    /// built [`Board`] holds in the chart's `style`.
    pub charts: BTreeMap<String, Resolved<Style>>,
    /// The charts whose own `style:` the cascade refuses (an unknown font name or color token), each
    /// with its diagnostic: Python compiles such a board and the render fails only that chart. A
    /// failed chart holds its scope's style in `placed`, `placed_own` and `charts`, so every other
    /// reader sees a whole board; the host hands these to render as the chart's error.
    pub chart_failures: IndexMap<ChartId, Diagnostic>,
    /// The effective theme's own background: what the root board's background composites over.
    pub theme_background: String,
    /// The total [`Board`]: the folded patch with every constant fill run, the root's resolved
    /// style in place of its authored layers, each chart's `visible:` on its placements, and no
    /// authored empty title or text (`drop_empty_prose`). Compile accepts a board it cannot build
    /// (a chart missing a required leaf draws as that chart's error), so the `Err` names each leaf
    /// the passes before it left unset, by authored path.
    board: Result<Board, model_core::Unset>,
}

impl CompiledBoard {
    /// The host facts, with what the root's style resolves: the format names,
    /// the regional facts and each variable's display label. `format_locale` is the
    /// number locale as JSON text, which only the engine reads (`engine::host::Derived::host_facts`).
    pub fn host_facts(&self, format_locale: String) -> Result<crate::host_facts::HostFacts, Diagnostic> {
        let mut facts = self.structure.host_facts()?;
        let total = &*self.style.total;
        facts.format_names = crate::format_checks::known_names(&self.style);
        facts.regional = crate::host_facts::regional(&self.structure.patch, format_locale)?;
        let language = display_text::language::Language::new(&facts.regional.language).map_err(diag::err_internal)?;
        let case = total.variables.label.font.case.as_str();
        display_text::language::with_language(language, || {
            facts.variables.iter_mut().try_for_each(|variable| -> Result<(), Diagnostic> {
                variable.display_label = display_text::variable_label(&variable.name, variable.label.as_deref(), case).map_err(diag::err_internal)?;
                Ok(())
            })
        })?;
        Ok(facts)
    }

    /// The board document, with the root's resolved frame.
    pub fn document(&self) -> Result<crate::document::Document, Diagnostic> {
        let frame = &self.style.total.frame;
        self.structure.document(crate::document::DocumentFrame { margin: frame.margin, card_padding: frame.card_padding }, self.style.total.variables.presets.0.clone())
    }

    /// The total [`Board`], built once by compile. An `Err` names each leaf the passes before it
    /// left unset, by authored path.
    pub fn board(&self) -> Result<&Board, &model_core::Unset> {
        self.board.as_ref()
    }
}

/// The total [`Board`] of a compiled board: `patch` with the root's resolved style in place of its
/// authored layers, each nested board's and each chart's own, then every constant fill run.
fn total_board(
    patch: &Patch,
    root: &Resolved<Style>,
    nested: &BTreeMap<String, Resolved<Style>>,
    charts: &BTreeMap<String, Resolved<Style>>,
) -> Result<Board, model_core::Unset> {
    let mut patch = patch.clone();
    patch.body.style = Tri::Value(Box::new((*root.inherited).clone()));
    if let Some(layout) = &mut patch.body.layout {
        install(layout, nested);
    }
    for (name, chart) in &mut patch.body.charts {
        if let (Some(chart), Some(scope)) = (chart, charts.get(name)) {
            chart.adopt_style(&scope.inherited);
        }
    }
    let mut board = Board::try_from(patch)?;
    board_model::board::layout::place_visible(&mut board.body.layout, &board.body.charts);
    board_model::board::layout::drop_empty_prose(&mut board.body);
    Ok(board)
}

/// A migration notice, prefixed with its file unless the board has no project location.
fn schema_migrated(n: &Notice, located: bool) -> Diagnostic {
    match located {
        true => diag::warn_schema_migrated(format!("{}: {}", n.file, n.message)),
        false => diag::warn_schema_migrated(n.message.clone()),
    }
}

/// A refusal and the non-fatal findings gathered before it, in the order they were found.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub error: CompileError,
    pub warnings: Vec<Diagnostic>,
}

/// [`compile`], keeping the migration notices a refusal was preceded by.
pub fn compile_or_refuse(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
) -> Result<CompiledBoard, Box<Refusal>> {
    let mut warnings = Vec::new();
    compile_found(files, path, host, &mut warnings)
        .map_err(|error| Box::new(Refusal { error, warnings }))
}

/// A board file to a [`CompiledBoard`].
pub fn compile(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
) -> Result<CompiledBoard, CompileError> {
    compile_found(files, path, host, &mut Vec::new())
}

fn compile_found(
    files: &dyn ProjectFiles,
    path: &ProjectPath,
    host: &HostInputs,
    gathered: &mut Vec<Diagnostic>,
) -> Result<CompiledBoard, CompileError> {
    let default_theme = host.default_theme;
    if default_theme == BASE_THEME || !is_built_in(default_theme) {
        return Err(CompileError::Fold(FoldError::Diagnostic(
            diag::err_invalid_default_theme(
                "the default theme",
                default_theme,
                ThemeName::VALUES.to_vec(),
            ),
        )));
    }
    let mut structure = structure_found(files, path, host, gathered)?;
    let style = root_style(&structure, default_theme)?;
    let zone = match &structure.patch.regional {
        Tri::Value(r) => r.time_zone.as_ref().map_or("UTC", |z| z.as_str()),
        _ => "UTC",
    };
    crate::timestamp_zone::check(&style.total, zone).map_err(|d| CompileError::Invalid(vec![d]))?;
    let theme_background = theme_background(&structure, default_theme, &style)?;
    let theme = structure
        .themes
        .last()
        .map_or(default_theme, String::as_str);
    let root_own = match &structure.patch.body.style {
        Tri::Value(own) => Some((**own).clone()),
        Tri::Unset | Tri::Null => None,
    };
    let scopes = nested_styles(
        structure.patch.body.layout.as_ref(),
        root_own.as_ref(),
        theme,
    )
    .map_err(|e| match e {
        ScopeError::Theme(d) => CompileError::Fold(FoldError::Diagnostic(*d)),
        ScopeError::Invalid(d) => CompileError::Invalid(d),
    })?;
    let nested = scopes.styles;
    if let Some(found) = crate::palette_checks::role_checks(&style, &nested) {
        return Err(CompileError::Invalid(vec![found]));
    }
    let inked = crate::palette_checks::inked_hues(&structure.source.node, &style.total);
    structure.diagnostics.extend(inked);
    let mut restated = crate::restated::tree(&structure, &style, &nested, &scopes.restated)?;
    restated.retain(|d| !written_by_migration(d, &structure.migrated));
    structure.diagnostics.extend(restated);
    crate::locate::stamp(
        &mut structure.diagnostics,
        &structure.source.node,
        &structure.source.text,
    );
    crate::locate::canonical_order(&mut structure.diagnostics);
    let mut chart_failures = IndexMap::new();
    let (placed, placed_own) = placed_styles(&structure, &style, &nested, &mut chart_failures)?;
    let merged = crate::constraints::refuse_merged(
        &structure,
        |pos| {
            innermost(nested.keys(), pos)
                .and_then(|key| nested.get(key))
                .unwrap_or(&style)
        },
        &placed_own,
    );
    if !merged.is_empty() {
        return Err(CompileError::Invalid(merged));
    }
    let owner = |name: &str| {
        let (pos, _) = structure
            .layout
            .charts
            .iter()
            .find(|(_, n)| n.as_str() == name)?;
        innermost(nested.keys(), pos.as_str()).cloned()
    };
    crate::style_leaf_checks::style_leaf_checks(&structure.patch, &scopes.authored, &|key| {
        public_id(&structure.index, key)
    })?;
    let mut imprecise = format_checks(
        &structure.patch,
        &style,
        &nested,
        &owner,
        &scopes.authored,
        &structure.index.query_boards,
        &|key| public_id(&structure.index, key),
    )?;
    crate::locate::stamp(
        &mut imprecise,
        &structure.source.node,
        &structure.source.text,
    );
    structure.diagnostics.extend(imprecise);
    let mut unshipped = crate::font_checks::unshipped_fonts(&structure.patch, &scopes.authored, &|key| {
        public_id(&structure.index, key)
    })?;
    crate::locate::stamp(&mut unshipped, &structure.source.node, &structure.source.text);
    structure.diagnostics.extend(unshipped);
    crate::locate::canonical_order(&mut structure.diagnostics);
    let charts = chart_styles(&structure, &style, &nested, &placed, &mut chart_failures)?;
    // A layer's color token no palette resolves fails the chart as its own style's does.
    for (name, token) in layer_color_tokens(&structure, &placed)? {
        fail_chart(&name, &structure.index, vec![token], &mut chart_failures)?;
    }
    for (name, chart) in &structure.patch.body.charts {
        let Some(chart) = chart else { continue };
        if let Some(d) = crate::chart_checks::gradient_needs_color(&public_id(&structure.index, name)?, chart) {
            fail_chart(name, &structure.index, vec![d], &mut chart_failures)?;
        }
    }
    // Validate reports the error as the cascade raised it, without the render's attribution param.
    structure
        .validate_only
        .extend(chart_failures.values().cloned().map(|mut d| {
            d.params.remove("chart_id");
            d
        }));
    let on_canvas = crate::canvas::resolve(
        &structure,
        |name| chart_failures.keys().any(|id| id.as_str() == name),
        &theme_background,
        crate::canvas::Styles { root: style, nested, placed, placed_own, charts, placed_scope: BTreeMap::new() },
    )?;
    let board = total_board(
        &structure.patch,
        &on_canvas.root,
        &on_canvas.nested,
        &on_canvas.charts,
    );
    Ok(CompiledBoard {
        structure,
        style: on_canvas.root,
        nested: on_canvas.nested,
        placed: on_canvas.placed,
        placed_own: on_canvas.placed_own,
        placed_scope: on_canvas.placed_scope,
        authored: scopes.authored,
        charts: on_canvas.charts,
        chart_failures,
        theme_background,
        board,
    })
}

/// The name a chart goes by wherever a user reads it (`BoardIndex::public_ids` holds every chart).
pub(crate) fn public_id(index: &BoardIndex, key: &str) -> Result<String, CompileError> {
    index
        .public_ids
        .iter()
        .find(|(id, _)| id.as_str() == key)
        .map(|(_, public)| public.clone())
        .ok_or_else(|| {
            CompileError::Invalid(vec![diag::err_internal(format!(
                "chart {key:?} has no public id"
            ))])
        })
}

/// The `charts.bar` layer a funnel's style folds into its scope as: the scope's funnel recipe, then
/// the support-table rule, then the chart's own `style:`. A funnel always has the recipe; any other chart is its own
/// `style:` alone ([`ChartPatch::style_overlay`]).
pub fn chart_layer(chart: &ChartPatch, scope: &Resolved<Style>) -> Option<<Style as Leaf>::Patch> {
    let ChartPatch::Funnel(funnel) = chart else {
        return chart.style_overlay();
    };
    let mut bar = scope.total.charts.funnel.clone().unwrap_or_default();
    if matches!(funnel.cartesian.support_table, Tri::Value(_)) {
        // The table prints the numbers, so the marks leave theirs off; the chart's own style can turn them back on.
        let mut table = <board_model::style::bar::BarChartStyle as Leaf>::Patch::default();
        table.marks.bar.labels.labels.base.visible = Some(model_core::Engine::Value(board_model::style::marks::LabelVisible::Off));
        table.marks.bar.ribbons.labels.visible = Some(false);
        bar.merge(table);
    }
    bar.merge(funnel.style.clone());
    type ChartsPatch = <board_model::style::charts::ChartsStyle as Leaf>::Patch;
    type StylePatch = <Style as Leaf>::Patch;
    let charts = ChartsPatch { bar, ..Default::default() };
    Some(StylePatch { charts: model_core::Shared::new(charts), ..Default::default() })
}

/// A chart's own `style:` folded over `scope`: the scope itself when the chart authored none. A
/// color token no palette resolves is `ERR-COLOR-TOKEN` (Python
/// reported it from `dct validate` only, the engine refuses it here, before render).
fn fold_chart(
    name: &str,
    index: &BoardIndex,
    chart: &ChartPatch,
    scope: &Resolved<Style>,
) -> Result<Resolved<Style>, CompileError> {
    let Some(layer) = chart_layer(chart, scope) else {
        return Ok(scope.clone());
    };
    let refuse = |e: CascadeError| match public_id(index, name) {
        Ok(id) => CompileError::Invalid(cascade_diagnostics(StyleAt::Chart(&format!("chart '{id}'")), &e)),
        Err(internal) => internal,
    };
    scope.resolved_layer(&layer).map_err(refuse)?;
    scope.apply(&layer).map_err(refuse)
}

/// [`fold_chart`], where a refusal that lies in the chart's own style (an unknown font name or color
/// token, the two Python's render fails one chart for) is recorded in `failures` and the chart
/// takes its scope's style instead. Any other refusal still refuses the board.
fn fold_or_fail(
    name: &str,
    index: &BoardIndex,
    chart: &ChartPatch,
    scope: &Resolved<Style>,
    failures: &mut IndexMap<ChartId, Diagnostic>,
) -> Result<Resolved<Style>, CompileError> {
    match fold_chart(name, index, chart, scope) {
        Err(CompileError::Invalid(found)) if chart_scoped(&found) => {
            fail_chart(name, index, found, failures)?;
            Ok(scope.clone())
        }
        folded => folded,
    }
}

fn chart_scoped(found: &[Diagnostic]) -> bool {
    !found.is_empty()
        && found
            .iter()
            .all(|d| matches!(d.code, "ERR-FONT-UNKNOWN" | "ERR-COLOR-TOKEN"))
}

/// Records the chart's first failure; a chart placed twice fails with the first placement's.
fn fail_chart(
    name: &str,
    index: &BoardIndex,
    found: Vec<Diagnostic>,
    failures: &mut IndexMap<ChartId, Diagnostic>,
) -> Result<(), CompileError> {
    // The index's own id: an inline chart's is its position, which no authored name may spell.
    let (id, public) = index
        .public_ids
        .iter()
        .find(|(id, _)| id.as_str() == name)
        .ok_or_else(|| CompileError::internal(format!("chart {name:?} has no public id")))?;
    if let Some(first) = found.into_iter().next() {
        failures
            .entry(id.clone())
            .or_insert_with(|| first.with_sink_param("chart_id", serde_json::json!(public)));
    }
    Ok(())
}

/// The innermost nested scope holding the position `pos`, among the scopes' positions `keys`.
pub(crate) fn innermost<'a>(keys: impl Iterator<Item = &'a String>, pos: &str) -> Option<&'a String> {
    keys.filter(|key| {
        pos.strip_prefix(key.as_str())
            .is_some_and(|r| r.starts_with('.'))
    })
    .max_by_key(|key| key.len())
}

/// Each placed chart's style and its own tier: the chart's own `style:` over the scope it sits in,
/// the innermost nested board or tab that holds its position, else the root.
#[allow(clippy::type_complexity)]
fn placed_styles(
    structure: &Structure,
    root: &Resolved<Style>,
    nested: &BTreeMap<String, Resolved<Style>>,
    failures: &mut IndexMap<ChartId, Diagnostic>,
) -> Result<
    (
        BTreeMap<String, Resolved<Style>>,
        BTreeMap<String, <Style as Leaf>::Patch>,
    ),
    CompileError,
> {
    let (mut placed, mut own) = (BTreeMap::new(), BTreeMap::new());
    for (pos, name) in &structure.layout.charts {
        let Some(Some(chart)) = structure.patch.body.charts.get(name) else {
            continue;
        };
        let scope = innermost(nested.keys(), pos.as_str()).map_or(root, |key| &nested[key]);
        placed.insert(
            pos.as_str().to_string(),
            fold_or_fail(name, &structure.index, chart, scope, failures)?,
        );
        let failed = failures.keys().any(|id| id.as_str() == name);
        let layer = match chart_layer(chart, scope) {
            Some(_) if failed => Default::default(),
            Some(layer) => scope.resolved_layer(&layer).map_err(|e| {
                CompileError::Invalid(cascade_diagnostics(StyleAt::Chart(&format!("charts.{name}.style")), &e))
            })?,
            None => Default::default(),
        };
        own.insert(pos.as_str().to_string(), layer);
    }
    Ok((placed, own))
}

/// Each defined chart's style at the root scope. A chart placed in the root scope already has it
/// among `placed`: the same fold of the same inputs, so it is taken, not computed again.
fn chart_styles(
    structure: &Structure,
    root: &Resolved<Style>,
    nested: &BTreeMap<String, Resolved<Style>>,
    placed: &BTreeMap<String, Resolved<Style>>,
    failures: &mut IndexMap<ChartId, Diagnostic>,
) -> Result<BTreeMap<String, Resolved<Style>>, CompileError> {
    let mut at_root: BTreeMap<&str, &Resolved<Style>> = BTreeMap::new();
    // The scope of each chart's first placement, which its own tier folds over when no root cell holds it.
    let mut first_scope: BTreeMap<&str, &Resolved<Style>> = BTreeMap::new();
    for (pos, name) in &structure.layout.charts {
        let key = innermost(nested.keys(), pos.as_str());
        first_scope.entry(name.as_str()).or_insert_with(|| key.and_then(|key| nested.get(key)).unwrap_or(root));
        if key.is_none() {
            if let Some(style) = placed.get(pos.as_str()) {
                at_root.entry(name.as_str()).or_insert(style);
            }
        }
    }
    let mut out = BTreeMap::new();
    for (name, chart) in &structure.patch.body.charts {
        if let Some(chart) = chart {
            let style = match at_root.get(name.as_str()) {
                Some(style) => (*style).clone(),
                None => fold_or_fail(name, &structure.index, chart, first_scope.get(name.as_str()).copied().unwrap_or(root), failures)?,
            };
            out.insert(name.clone(), style);
        }
    }
    Ok(out)
}

/// The root's resolved style: the effective theme's style with the board's folded style over it,
/// through the generated cascade. Its color tokens bind to the theme under the board's own
/// `palettes:` and `roles:` (so `single_series[N]` indexes the theme's list, never the board's).
fn root_style(structure: &Structure, default_theme: &str) -> Result<Resolved<Style>, CompileError> {
    let own = match &structure.patch.body.style {
        Tri::Value(own) => Some(&**own),
        Tri::Unset | Tri::Null => None,
    };
    theme_style(effective_theme(structure, default_theme), own)
}

fn effective_theme<'a>(structure: &'a Structure, default_theme: &'a str) -> &'a str {
    structure.themes.last().map_or(default_theme, String::as_str)
}

/// The theme's style with `own` folded over it, resolved.
pub fn theme_style(theme: &str, own: Option<&<Style as Leaf>::Patch>) -> Result<Resolved<Style>, CompileError> {
    let built_in = built_in_theme(theme).map_err(|e| CompileError::internal(e.to_string()))?;
    let Tri::Value(base) = &built_in.style else {
        return Err(CompileError::internal(format!(
            "theme {theme} has no style"
        )));
    };
    let mut own = own.cloned().unwrap_or_default();
    if let Some(d) = crate::palette_checks::rebind_error(&own) {
        return Err(CompileError::Invalid(vec![d]));
    }
    family_reaches_recipe(&mut own);
    resolve_over_theme(theme, base, own)
        .map_err(|e| CompileError::Invalid(cascade_diagnostics(StyleAt::Board("style"), &e)))
}

/// The effective theme's own background, the bottom of every canvas: the root's total when the board
/// writes none, else the theme resolved alone (`base_background`, `resolve_style`).
fn theme_background(structure: &Structure, default_theme: &str, root: &Resolved<Style>) -> Result<String, CompileError> {
    let authors_background = matches!(&structure.patch.body.style, Tri::Value(own) if own.background.is_some());
    if !authors_background {
        return Ok(root.total.background.as_str().to_string());
    }
    Ok(theme_style(effective_theme(structure, default_theme), None)?.total.background.as_str().to_string())
}

/// The warnings for a source that cannot honor the board's `regional.time_zone`.
fn source_zone_warnings(patch: &Patch, sources: &SourceRegistry) -> Vec<Diagnostic> {
    let zone = match &patch.regional {
        Tri::Value(r) => match &r.time_zone {
            Some(z) => z.as_str(),
            None => "UTC",
        },
        _ => "UTC",
    };
    let uses: Vec<SourceUse> = patch
        .body
        .queries
        .iter()
        .filter_map(|(key, q)| SourceUse::of(key, q, None))
        .collect();
    crate::time_zone::check(zone, &uses, sources)
}
