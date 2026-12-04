//! The SQL guard of the query pass: each SQL query goes to the injected
//! [`SqlAnalysis`] once, and what comes back is applied as Python applies it. An authoring lint or
//! a mutating statement refuses the board; an unparseable body the host could place stays a
//! warning on the query and compile goes on. Variable dependencies are read here from the Jinja
//! parse, not from the host.

use crate::compile::CompileError;
use crate::hoist::HoistError;
use board_model::ids::QueryId;
use board_model::query::QueryAuthored;
use board_model::sql_analysis::{
    Analysis, Guard, Lint, ParseError, SqlAnalysis, SqlOutcome, SqlRequest,
};
use diagnostic::{diag, Diagnostic, ModelPath};
use model_core::Tri;
use project::ProjectPath;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use template::{IdentifierArg, Kind};

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

/// What the host said about a query it did not refuse.
#[derive(Debug, Clone, PartialEq)]
pub enum SqlFacts {
    Analyzed(Analysis),
    /// Python's `query.parse_error`.
    ParseError(ParseError),
}

/// The facts of one SQL query. Values and schema queries have none.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryFacts {
    pub sql: SqlFacts,
    /// The variables its `sql` and `setup_sql` read (`query.variable_dependencies`).
    pub variable_deps: BTreeSet<String>,
    /// The queries its `sql` and `setup_sql` embed as `queries.<name>`, by the name written.
    pub embeds: BTreeSet<String>,
    /// What each `identifier(...)` call in its `sql` was given. `setup_sql` has no such helper.
    pub identifier_calls: Vec<IdentifierArg>,
}

/// What `variable_deps` reads of a query's two SQL texts.
struct Reads {
    variables: BTreeSet<String>,
    embeds: BTreeSet<String>,
    identifier_calls: Vec<IdentifierArg>,
}

/// Python's `extract_sql_variable_dependencies`. A template the parser rejects, or one it cannot
/// read the dependencies of, is refused by name: an empty set would be a wrong fact that looks
/// right.
fn variable_deps(
    query: &str,
    sql: &str,
    setup_sql: Option<&str>,
) -> Result<Reads, CompileError> {
    let mut reads = Reads { variables: BTreeSet::new(), embeds: BTreeSet::new(), identifier_calls: Vec::new() };
    let texts = std::iter::once((sql, true)).chain(setup_sql.filter(|s| !s.is_empty()).map(|s| (s, false)));
    for (text, is_sql) in texts {
        if !text.contains("{{") && !text.contains("{%") {
            continue;
        }
        let info = template::parse(text, Kind::Sql).map_err(|errors| {
            let found: Vec<&str> = errors.iter().map(|e| e.message.as_str()).collect();
            CompileError::Invalid(vec![diag::err_jinja_error(format!(
                "query '{query}': {}",
                found.join("; ")
            ))])
        })?;
        // `filter`'s `unset` is keyword-only: the helpers take three arguments by position.
        if let Some(call) = info.filter_calls.iter().find(|c| c.positional > 3) {
            let hint = match call.function.as_str() {
                "filter" => "; pass `unset` as a keyword, e.g. filter('status', status, '=', unset='deny')",
                _ => "",
            };
            return Err(CompileError::Invalid(vec![diag::err_jinja_error(format!(
                "query '{query}': {}() takes at most 3 positional arguments, got {}{hint}",
                call.function, call.positional
            ))]));
        }
        if let Some(why) = info.unanalyzed {
            return Err(CompileError::internal(format!(
                "query '{query}': variable dependencies not read: {why}"
            )));
        }
        let mut variables = info.variables;
        if is_sql && info.identifier_helper {
            variables.remove("identifier");
            reads.identifier_calls = info.identifier_calls;
        }
        reads.variables.extend(variables);
        reads.embeds.extend(info.queries);
    }
    Ok(reads)
}

fn lint_error(name: &str, field: &str, lint: &Lint) -> Diagnostic {
    match lint {
        Lint::LiteralNewlines => diag::err_sql_literal_newlines(name, field),
        Lint::DateLiteralVariable { keyword, variable } => {
            diag::err_sql_date_literal_variable(name, field, keyword.as_str(), variable.as_str())
        }
    }
}

fn mutating(name: &str, setup: bool, guard: &Guard) -> Option<CompileError> {
    let Guard::Mutating {
        node_kind,
        fragment_preview,
    } = guard
    else {
        return None;
    };
    Some(CompileError::MutatingSql {
        query: name.to_string(),
        setup,
        node_kind: node_kind.clone(),
        fragment_preview: fragment_preview.clone(),
    })
}

/// The first fatal finding, in the order Python raises: the newline lints (`sql`, then
/// `setup_sql`), the date-literal lints, the `sql` guard, the `setup_sql` guard.
fn fatal(name: &str, a: &Analysis) -> Option<CompileError> {
    let setup = a.setup.as_ref();
    let is_newlines = |l: &&Lint| matches!(l, Lint::LiteralNewlines);
    let is_date = |l: &&Lint| matches!(l, Lint::DateLiteralVariable { .. });
    for keep in [is_newlines, is_date] {
        let found = a
            .lints
            .iter()
            .filter(keep)
            .map(|l| ("sql", l))
            .chain(setup.into_iter().flat_map(|s| {
                s.lints
                    .iter()
                    .filter(keep)
                    .map(|l| ("setup_sql", l))
                    .collect::<Vec<_>>()
            }))
            .next();
        if let Some((field, lint)) = found {
            return Some(CompileError::Sql {
                context: String::new(),
                diagnostic: Box::new(lint_error(name, field, lint)),
            });
        }
    }
    mutating(name, false, &a.select_only)
        .or_else(|| setup.and_then(|s| mutating(name, true, &s.guard)))
}

fn parse_warning(name: &str, e: &ParseError) -> Diagnostic {
    diag::warn_parse_error(name, e.message.as_str())
        .at_path(ModelPath(vec![
            "queries".to_string(),
            name.to_string(),
            "sql".to_string(),
        ]))
        .with_sink_param("sql_line", Value::from(e.position.line))
        .with_sink_param("sql_start_col", Value::from(e.position.start_col))
        .with_sink_param("sql_end_col", Value::from(e.position.end_col))
        .with_sink_param("sql_line_text", Value::from(e.position.line_text.as_str()))
}

/// The query id a map key names: `<file>#<name>` for another file's query, else a query of `file`.
pub fn query_id(key: &str, file: &ProjectPath) -> Result<QueryId, HoistError> {
    let text = match key.contains('#') {
        true => key.to_string(),
        false => format!("{file}#{key}"),
    };
    QueryId::try_from(text).map_err(HoistError::QueryId)
}

/// Every SQL query of the merged root through `analysis`: their facts by id, and the warnings.
/// Only a query the author named under `queries:` earns a parse warning; one hoisted out of a
/// chart or a variable has no `queries.<name>` node to point at.
pub fn analyze_queries(
    patch: &Patch,
    file: &ProjectPath,
    analysis: &dyn SqlAnalysis,
) -> Result<(BTreeMap<QueryId, QueryFacts>, Vec<Diagnostic>), CompileError> {
    let mut asked = Vec::new();
    for (key, query) in &patch.body.queries {
        let Some(QueryAuthored::Sql(q)) = query else {
            continue;
        };
        let Some(sql) = q.sql.as_deref() else {
            continue;
        };
        asked.push((
            key.as_str(),
            SqlRequest {
                sql,
                setup_sql: match &q.setup_sql {
                    Tri::Value(s) if !s.is_empty() => Some(s.as_str()),
                    _ => None,
                },
                source: match &q.base.source {
                    Tri::Value(s) => Some(s),
                    Tri::Unset | Tri::Null => None,
                },
                dialect: match &q.dialect {
                    Tri::Value(d) => Some(*d),
                    Tri::Unset | Tri::Null => None,
                },
            },
        ));
    }
    let requests: Vec<SqlRequest> = asked.iter().map(|(_, r)| *r).collect();
    let outcomes = analysis.analyze_all(&requests);
    if outcomes.len() != asked.len() {
        return Err(CompileError::internal(format!(
            "the SQL analyzer answered {} of {} requests",
            outcomes.len(),
            asked.len()
        )));
    }
    let mut facts = BTreeMap::new();
    let mut warnings = Vec::new();
    for ((key, request), outcome) in asked.into_iter().zip(outcomes) {
        let sql = match outcome {
            SqlOutcome::Refused(why) => {
                return Err(CompileError::internal(format!("query '{key}': {why}")))
            }
            SqlOutcome::NotRecorded => {
                return Err(CompileError::Invalid(vec![diag::err_sql_not_recorded(request.sql)]))
            }
            SqlOutcome::Analyzed(a) => {
                if let Some(e) = fatal(key, &a) {
                    return Err(e);
                }
                SqlFacts::Analyzed(a)
            }
            SqlOutcome::ParseError(e) => {
                if !key.starts_with('@') && !key.contains('#') {
                    warnings.push(parse_warning(key, &e));
                }
                SqlFacts::ParseError(e)
            }
        };
        let Reads { variables: variable_deps, embeds, identifier_calls } =
            variable_deps(key, request.sql, request.setup_sql)?;
        facts.insert(
            query_id(key, file).map_err(CompileError::Hoist)?,
            QueryFacts {
                sql,
                variable_deps,
                embeds,
                identifier_calls,
            },
        );
    }
    Ok((facts, warnings))
}
