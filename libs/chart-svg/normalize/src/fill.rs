//! The fill pass for what a `filled` field computes from its neighbors (the constant fills
//! run in the build): a values query's rows from its `columns` and `values`, an `auto` variable
//! input as the control it detects.

use crate::files::ProjectFiles;
use crate::stage::{Filled, Hoisted, Queried, Stage};
use board_model::board::layout::{LayoutPatch, LayoutItemPatch};
use board_model::board::BoardBodyPatch;
use board_model::board::HtmlPolicy;
use board_model::query::{QueryPatch, Row};
use board_model::rule::Auto;
use board_model::variable::{DefaultValue, OptionsQuery, StaticOptions};
use diagnostic::{diag, Diagnostic};
use model_core::{Engine, Tri};
use project::ProjectPath;
use std::collections::BTreeSet;
use std::fmt;

/// A fill the model cannot compute.
#[derive(Debug, Clone, PartialEq)]
pub enum FillError {
    /// `dbt_charts.yml` does not give a usable `html_policy_ceiling`.
    BadCeiling(String),
    /// `card_gap: true` on a nested board (Python: only the root sets it).
    NestedCardGap,
    /// A positional row whose length is not the column count.
    RowShape { query: String, row: usize },
    /// The host could not read `dbt_charts.yml`.
    Unreadable(crate::files::ReadError),
}

impl From<crate::files::ReadError> for FillError {
    fn from(e: crate::files::ReadError) -> Self {
        Self::Unreadable(e)
    }
}

impl FillError {
    pub(crate) fn diagnostics(&self) -> Vec<Diagnostic> {
        vec![match self {
            Self::BadCeiling(why) => diag::err_html_policy_ceiling_invalid(why.as_str()),
            Self::NestedCardGap => diag::err_card_gap_nested(),
            Self::RowShape { query, row } => diag::err_values_row_shape(query.as_str(), *row),
            Self::Unreadable(e) => e.diagnostic(),
        }]
    }
}

impl fmt::Display for FillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.diagnostics()
            .iter()
            .try_for_each(|d| match d.message() {
                Ok(text) => f.write_str(&text),
                Err(_) => f.write_str(d.code),
            })
    }
}

impl std::error::Error for FillError {}

/// `rows` of every values query that writes `columns` and `values` instead.
pub(crate) fn fill_queries(patch: Stage<Hoisted>) -> Result<Stage<Queried>, FillError> {
    let mut patch = patch.into_patch();
    for (name, query) in patch.body.queries.iter_mut() {
        let Some(QueryPatch::Values(v)) = query.as_mut() else {
            continue;
        };
        if v.rows.is_some() {
            continue;
        }
        let (Tri::Value(columns), Tri::Value(values)) = (&v.columns, &v.values) else {
            continue;
        };
        // Python builds no rows from an empty column list: they stay empty.
        if columns.is_empty() {
            v.rows = Some(Vec::new());
            continue;
        }
        let mut rows = Vec::new();
        for (i, cells) in values.iter().enumerate() {
            if cells.len() != columns.len() {
                return Err(FillError::RowShape {
                    query: name.clone(),
                    row: i,
                });
            }
            rows.push(Row(columns
                .iter()
                .cloned()
                .zip(cells.iter().cloned())
                .collect()));
        }
        v.rows = Some(rows);
    }
    Ok(Stage::new(patch))
}

/// Python's `detect_variable_input_type` for an `auto` input, from the variable's own fields
/// in its order of signals: a list default, then a slider field, a bool default, options or a
/// column binding, else text. A variable is a patch in the root body and authored in a nested
/// one, with the same fields. The name of each one settled as a select lands in `$auto` (`input_auto_detected`):
/// only those are refined, never a multiselect.
macro_rules! settle_input {
    ($auto:expr, $name:expr, $var:expr) => {{
        let (auto, name, var) = ($auto, $name, $var);
        if matches!(var.input, None | Some(Engine::Rule(Auto::Auto))) {
            let has_options = match &var.options {
                Tri::Value(o) => match (&o.r#static, &o.query) {
                    (Tri::Value(StaticOptions::Strings(s)), _) if !s.is_empty() => true,
                    (Tri::Value(StaticOptions::Numbers(n)), _) if !n.is_empty() => true,
                    (_, Tri::Value(OptionsQuery::Sql(sql))) => !sql.is_empty(),
                    (_, Tri::Value(OptionsQuery::Name(_))) => true,
                    _ => false,
                },
                _ => false,
            };
            let slider = [&var.min, &var.max, &var.step]
                .iter()
                .any(|t| matches!(t, Tri::Value(_)));
            let detected = board_model::variable::InputSignals {
                    list_default: matches!(var.default, Tri::Value(DefaultValue::List(_))),
                    slider_field: slider,
                    bool_default: matches!(var.default, Tri::Value(DefaultValue::Bool(_))),
                    has_options,
                    has_column: matches!(&var.column, Tri::Value(c) if !c.is_empty()),
                }
                .detect();
            if detected == board_model::variable::InputType::Select {
                auto.insert(name.clone());
            }
            var.input = Some(Engine::Value(detected));
        }
    }};
}

fn rank(p: HtmlPolicy) -> u8 {
    match p {
        HtmlPolicy::Escaped => 0,
        HtmlPolicy::SafeSubset => 1,
        HtmlPolicy::TrustedRaw => 2,
    }
}

/// The hyphenated tier spellings a deployed `dbt_charts.yml` may still carry: a ceiling is a wire
/// value no board migration reaches. Removed once Cloud's pin and the shipped configs use the
/// snake_case ones.
const LEGACY_TRUSTED_RAW: &str = "trusted-raw";
const LEGACY_SAFE_SUBSET: &str = "safe-subset";

/// The project's `html_policy_ceiling` (`dbt_charts.yml` at the project root), the most permissive
/// tier any board may use; `trusted_raw` (no ceiling) when there is no such file or key. A file that
/// does not read, or a ceiling that is no tier, is an error: a ceiling is never quietly dropped.
/// A deployment may pin one in its environment (Cloud's `DCT_HTML_POLICY_CEILING`); the engine reads
/// no environment, so the host passes it to `compile`, where it replaces this.
pub fn html_policy_ceiling(files: &dyn ProjectFiles) -> Result<HtmlPolicy, FillError> {
    let Some(text) = ProjectPath::try_from("dbt_charts.yml")
        .ok()
        .map(|p| files.read(&p))
        .transpose()?
        .flatten()
    else {
        return Ok(HtmlPolicy::TrustedRaw);
    };
    let bad = |why: String| FillError::BadCeiling(why);
    let node = yaml::parse_any(&text).map_err(|d| {
        let first = d.first();
        let why = first
            .and_then(|d| d.message().ok())
            .or_else(|| first.map(|d| d.code.to_string()))
            .unwrap_or_default();
        bad(format!("dbt_charts.yml does not read: {why}"))
    })?;
    let ceiling = match &node.kind {
        yaml::Kind::Scalar(yaml::Value::Null) => return Ok(HtmlPolicy::TrustedRaw),
        yaml::Kind::Map(m) => match m.get("html_policy_ceiling") {
            None => return Ok(HtmlPolicy::TrustedRaw),
            Some(e) => &e.value.kind,
        },
        _ => return Err(bad("dbt_charts.yml is not a mapping".to_string())),
    };
    match ceiling {
        yaml::Kind::Scalar(yaml::Value::Str(s)) => match s.as_str() {
            "trusted_raw" | LEGACY_TRUSTED_RAW => Ok(HtmlPolicy::TrustedRaw),
            "safe_subset" | LEGACY_SAFE_SUBSET => Ok(HtmlPolicy::SafeSubset),
            "none" => Ok(HtmlPolicy::Escaped),
            other => Err(bad(format!("html_policy_ceiling {other:?} is not a valid tier; expected one of none, safe_subset, trusted_raw"))),
        },
        _ => Err(bad("html_policy_ceiling must be one of none, safe_subset, trusted_raw".to_string())),
    }
}

/// What a nested board takes from its parent or refuses: a board that leaves `html_policy` unset
/// takes the parent's (Python's `parent_context`: the root's own, else the default every body
/// builds to; a tab's boards take the tabs' parent's), every policy is held to `ceiling` (Python's
/// `cap_html_policy`), and `card_gap: true` is Python's error. Returns the names of the variables
/// whose `input` was left to detection, in the whole tree.
pub(crate) fn fill_nested(patch: Stage<Queried>, ceiling: HtmlPolicy) -> Result<(Stage<Filled>, BTreeSet<String>), FillError> {
    let mut patch = patch.into_patch();
    let root = patch.body.html_policy.map(|p| cap(p, ceiling));
    patch.body.html_policy = root;
    let mut auto = BTreeSet::new();
    for (name, var) in patch.body.variables.declared.iter_mut() {
        settle_input!(&mut auto, name, var);
    }
    if let Some(layout) = patch.body.layout.as_mut() {
        inherit(layout, root, ceiling, &mut auto)?;
    }
    Ok((Stage::new(patch), auto))
}

fn cap(p: HtmlPolicy, ceiling: HtmlPolicy) -> HtmlPolicy {
    if rank(p) <= rank(ceiling) {
        p
    } else {
        ceiling
    }
}

fn inherit(
    layout: &mut LayoutPatch,
    parent: Option<HtmlPolicy>,
    ceiling: HtmlPolicy,
    auto: &mut BTreeSet<String>,
) -> Result<(), FillError> {
    let mut item = |item: &mut LayoutItemPatch| match item {
        LayoutItemPatch::Board(nested) => {
            inherit_board(&mut nested.body, parent, ceiling, &mut *auto)
        }
        _ => Ok(()),
    };
    match layout {
        LayoutPatch::Rows(items) | LayoutPatch::Cols(items) => {
            items.iter_mut().try_for_each(&mut item)
        }
        LayoutPatch::Grid(grid) => grid
            .items
            .iter_mut()
            .flatten()
            .filter_map(|cell| cell.item.as_mut())
            .try_for_each(&mut item),
        LayoutPatch::Tabs(tabs) => tabs
            .values_mut()
            .try_for_each(|tab| inherit_board(&mut tab.body, parent, ceiling, &mut *auto)),
    }
}

fn inherit_board(
    body: &mut BoardBodyPatch,
    parent: Option<HtmlPolicy>,
    ceiling: HtmlPolicy,
    auto: &mut BTreeSet<String>,
) -> Result<(), FillError> {
    if body.card_gap == Some(true) {
        return Err(FillError::NestedCardGap);
    }
    let own = body.html_policy.or(parent);
    body.html_policy = own.map(|p| cap(p, ceiling));
    for (name, var) in body.variables.declared.iter_mut() {
        settle_input!(&mut *auto, name, var);
    }
    match body.layout.as_mut() {
        Some(inner) => inherit(inner, body.html_policy, ceiling, auto),
        None => Ok(()),
    }
}
