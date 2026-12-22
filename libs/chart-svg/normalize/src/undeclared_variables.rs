//! Python's `validate_variable_references` (normalize step 10): a variable no board declares,
//! named by a chart's `title`, `subtitle` or a KPI's `label`, an inline chart query's SQL, a
//! named query's SQL, or a variable's own inline options query. One `ERR-UNKNOWN-VARIABLE` per
//! undeclared name and owner, names sorted, charts first, then queries, then variables.
//!
//! What a template reads is [`crate::deps`]' (`jinja2.meta.find_undeclared_variables` less the
//! engine's helpers). A `text:` row, a callout's message, a KPI's support label and a layer's
//! label are not scanned, as in Python. The declared set is every variable of the root and of
//! each nested board, with the tab and details variables layout generates.

use crate::compile::CompileError;
use crate::deps::text_variables;
use crate::index::{BoardIndex, LayoutFacts};
use crate::sql::QueryFacts;
use board_model::chart::{ChartPatch, ChartQuery};
use board_model::ids::QueryId;
use board_model::variable::{InputType, OptionsQuery, StaticOptions};
use diagnostic::{diag, Diagnostic};
use pyrepr::py_str_repr;
use model_core::{first_set, Engine, Tri};
use template::IdentifierArg;
use std::collections::{BTreeMap, BTreeSet};
use template::Kind;

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

const REFERENCE_URL: &str = "https://docs.dbtcharts.com/reference/yaml-reference/";

/// The texts a chart reads directly: `title` and `subtitle`, a KPI's `label`.
fn direct_texts(chart: &ChartPatch) -> Vec<&str> {
    use board_model::facet::DisplayText;
    fn text(t: Tri<&DisplayText>) -> Option<&str> {
        first_set([t]).map(DisplayText::as_str)
    }
    match chart {
        ChartPatch::Kpi(c) => text(c.label.as_ref()).into_iter().collect(),
        ChartPatch::Callout(c) => text(c.title.as_ref()).into_iter().collect(),
        _ => chart.shared().map_or_else(Vec::new, |s| {
            [text(s.title.as_ref()), text(s.subtitle.as_ref())]
                .into_iter()
                .flatten()
                .collect()
        }),
    }
}

fn own_query(chart: &ChartPatch) -> Option<QueryId> {
    match chart.clone().query_mut() {
        Some(Tri::Value(ChartQuery::Hoisted(id))) => Some(id.clone()),
        _ => None,
    }
}

fn finding(
    surface: &str,
    owner: &str,
    var: &str,
    declared: &BTreeSet<String>,
    query_names: &[String],
) -> Diagnostic {
    let pool: Vec<String> = declared
        .iter()
        .cloned()
        .chain(query_names.iter().map(|n| format!("queries.{n}")))
        .collect();
    let hint = match model_core::nearest(var, &pool) {
        Some(s) => format!("Did you mean {}? See: {REFERENCE_URL}", py_str_repr(&s)),
        None => format!("See: {REFERENCE_URL}"),
    };
    diag::err_unknown_variable(surface, owner, var).with_hint(hint)
}

/// Where a hoisted variable query was written: the variable's name and the slot (`options` or
/// the variable's own `query`), and whether the root board declares it. `None` for any other
/// position (a chart's inline query).
fn variable_slot(name: &str) -> Option<(bool, &str, &'static str)> {
    let (root, rest) = match name.strip_prefix("@variables.") {
        Some(rest) => (true, rest),
        None => (false, name.split_once(".variables.")?.1),
    };
    let (var, slot) = rest.split_once('.')?;
    match slot {
        "options.query" => Some((root, var, "var_options")),
        "query" => Some((root, var, "var_query")),
        _ => None,
    }
}

/// Why a variable cannot vouch for the names `identifier()` writes, `None` when it can: a select or
/// radio over static text options, or over an `options.query` with no `data_type` (only that has
/// a type probe to check the value against). A patch variable and an authored one have the same
/// fields.
macro_rules! cannot_vouch {
    ($var:expr) => {{
        let var = $var;
        let input = match &var.input {
            Some(Engine::Value(input)) => *input,
            _ => InputType::Text,
        };
        let (statics, queried) = match &var.options {
            Tri::Value(o) => (
                match &o.r#static {
                    Tri::Value(options) => Some(options),
                    _ => None,
                },
                matches!(&o.query, Tri::Value(OptionsQuery::Name(_) | OptionsQuery::Sql(_))),
            ),
            _ => (None, false),
        };
        if !matches!(input, InputType::Select | InputType::Radio) {
            Some(format!("it is a {} input", input.as_str()))
        } else {
            match statics {
                Some(StaticOptions::Strings(s)) if !s.is_empty() => None,
                Some(StaticOptions::Numbers(n)) if !n.is_empty() => Some("its static options are numbers".to_string()),
                _ if queried && matches!(var.data_type, Tri::Value(_)) => {
                    Some("it sets data_type, so its options.query cannot vouch for a name".to_string())
                }
                _ if queried => None,
                _ => Some("it has no options".to_string()),
            }
        }
    }};
}

/// Each variable of the root and of every nested board that cannot vouch, with why.
fn unvouched(patch: &Patch) -> BTreeMap<String, Option<String>> {
    let mut out: BTreeMap<String, Option<String>> = patch
        .body
        .variables.declared
        .iter()
        .map(|(name, var)| (name.clone(), cannot_vouch!(var)))
        .collect();
    let below = patch.body.layout.as_ref().map(crate::tree::nested).unwrap_or_default();
    for vars in below.iter().filter_map(|n| n.variables) {
        out.extend(vars.iter().map(|(name, var)| (name.clone(), cannot_vouch!(var))));
    }
    out
}

/// The refusals of `identifier(...)` calls made in the query `owner`'s SQL. A board that
/// declares `identifier` reads it as that variable, as a run does; an undeclared argument is
/// the unknown-variable check's.
fn identifier_findings(
    owner: &str,
    calls: &[IdentifierArg],
    vouching: &BTreeMap<String, Option<String>>,
    declared: &BTreeSet<String>,
) -> Vec<Diagnostic> {
    if declared.contains("identifier") {
        return Vec::new();
    }
    calls
        .iter()
        .filter_map(|call| match call {
            IdentifierArg::Refused(argument) => Some(diag::err_identifier_not_a_variable(
                format!("Query {}: ", py_str_repr(owner)),
                argument.as_str(),
            )),
            IdentifierArg::Variable(var) => {
                // A layout-generated variable (tabs, details) has no authored declaration here.
                let problem = vouching.get(var).and_then(Option::clone);
                problem.map(|problem| diag::err_identifier_no_options(owner, var.as_str(), problem))
            }
        })
        .collect()
}

/// The refusals of `patch`, none when every reference resolves. Python names a root variable's
/// own query under the variable; below a nested board it has no registry yet, so the query is
/// named as its synthetic `_var_options_<name>` / `_var_query_<name>` and reported as a query.
pub(crate) fn check(
    patch: &Patch,
    queries: &BTreeMap<QueryId, QueryFacts>,
    index: &BoardIndex,
    declared: &BTreeSet<String>,
    layout: &LayoutFacts,
) -> Result<Vec<Diagnostic>, CompileError> {
    let mut declared = declared.clone();
    declared.extend(layout.tabs.values().map(|t| t.variable.clone()));
    declared.extend(layout.details.values().map(|d| d.variable.clone()));
    let query_names: Vec<String> = queries
        .keys()
        .map(|id| id.name().as_str())
        .filter(|n| !n.starts_with('@'))
        .map(str::to_string)
        .collect();
    let unknown = |deps: &BTreeSet<String>| -> Vec<String> {
        deps.iter()
            .filter(|d| !declared.contains(*d))
            .cloned()
            .collect()
    };
    let vouching = unvouched(patch);
    let mut out = Vec::new();
    let mut inline_identifier = Vec::new();
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        let owner = crate::compile::public_id(index, key)?;
        let mut deps: BTreeSet<String> = direct_texts(chart)
            .into_iter()
            .flat_map(|t| text_variables(t, Kind::Label))
            .collect();
        if let Some(id) = own_query(chart).filter(|id| id.name().is_inline()) {
            // A values or schema query has no SQL facts: it reads no variable.
            if let Some(facts) = queries.get(&id) {
                deps.extend(facts.variable_deps.iter().cloned());
                inline_identifier.extend(identifier_findings(
                    &owner,
                    &facts.identifier_calls,
                    &vouching,
                    &declared,
                ));
            }
        }
        out.extend(
            unknown(&deps)
                .iter()
                .map(|v| finding("Chart", &owner, v, &declared, &query_names)),
        );
    }
    for (id, facts) in queries {
        let name = id.name().as_str();
        let (surface, owner) = match (name.starts_with('@'), variable_slot(name)) {
            (false, _) => ("Query", name.to_string()),
            (true, Some((true, var, _))) => ("Variable", var.to_string()),
            (true, Some((false, var, slot))) => ("Query", format!("_{slot}_{var}")),
            (true, None) => continue,
        };
        out.extend(
            unknown(&facts.variable_deps)
                .iter()
                .map(|v| finding(surface, &owner, v, &declared, &query_names)),
        );
        out.extend(identifier_findings(&owner, &facts.identifier_calls, &vouching, &declared));
    }
    out.extend(inline_identifier);
    Ok(out)
}
