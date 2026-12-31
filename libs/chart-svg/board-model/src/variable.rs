//! Variable declarations.
//!
//! A variable is declared once, board-wide, and read by queries and charts. The spine
//! holds the declaration only: types, defaults, presets, `visible`. Resolved values
//! (daterange presets turned into dates, defaults, input refinement) are not here; they
//! come from `plan` (spec § 14).
//!
//! - `input: auto` is [`Engine`]'s `Auto` rule over the concrete [`InputType`]; the board's
//!   data and `options` decide which control `auto` is.
//! - `query` and `options.query` name a query (`options.query` may instead hold SQL text:
//!   [`OptionsQuery`]); `query` may instead hold an inline query definition: [`VariableQuery`].
//!   Normalize hoists either into the board's `queries` and the variable keeps the name.
//! - `presets` holds daterange preset names, each checked against the preset grammar
//!   (`parse_daterange_preset`) as it is read, as for `style::variables`.
//! - `min`, `max` and `step` are `int | float` (`unit::Number`): YAML `.inf` and `.nan` are
//!   refused when the `Node` is built.
//!
//! Left off the spine: `input_auto_detected`, `authored_fields`, `defined_in_other_file`,
//! `variable_dependencies` (derived: `BoardIndex`) and `INTERNAL_VARIABLE_FIELDS`
//! (`reject_internal_variable_keys` dissolves: an authored internal key is an unknown key).
//!
//! The field table is checked against `tests/fixtures/variable.json`, a
//! frozen recording of the Python model's answers.

use crate::board::value::SingleRowBoolProbe;
use crate::facet::DisplayText;
use crate::ids::QueryName;
use crate::query::Query;
use crate::rule::Auto;
use crate::string_enum;
use d3rs::py_str::py_float;
use indexmap::IndexMap;
use regex::Regex;
use std::sync::OnceLock;
use model_core::{
    Build, Cx, Engine, FromNode, Leaf, Merge, Model, Node, ReadScalar, Scalar, Spell, TypeExpr,
};
use model_derive::Model;
use serde_json::{Number, Value};
use yaml::Kind;

string_enum!(
    /// A concrete control; `auto` is the [`Auto`] rule.
    InputType {
        Select = "select", Multiselect = "multiselect", Input = "input", Text = "text",
        Number = "number", Textarea = "textarea", Slider = "slider",
        Date = "date", Datepicker = "datepicker", Daterange = "daterange",
        Checkbox = "checkbox", Radio = "radio",
    }
);

string_enum!(
    /// The type a select, radio or multiselect sends back.
    VariableDataType {
        String = "string", Number = "number", Date = "date", Boolean = "boolean", Array = "array",
    }
);

/// The values of a written-out option list: all strings or all numbers (one type).
#[derive(Debug, Clone, PartialEq)]
pub enum OptionValues {
    Strings(Vec<String>),
    Numbers(Vec<Number>),
}

/// Options written out: their values, and the text of each one the author labeled.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticOptions {
    values: OptionValues,
    /// Aligned with `values`; `None` draws the value itself.
    labels: Vec<Option<String>>,
}

impl StaticOptions {
    pub fn values(&self) -> &OptionValues {
        &self.values
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }

    /// The options when they are text, `None` for numbers.
    pub fn strings(&self) -> Option<&[String]> {
        match &self.values {
            OptionValues::Strings(s) => Some(s),
            OptionValues::Numbers(_) => None,
        }
    }

    /// The option values as Python's `str(value)` spells them.
    pub fn spelled(&self) -> Vec<String> {
        match &self.values {
            OptionValues::Strings(s) => s.clone(),
            OptionValues::Numbers(n) => n
                .iter()
                .map(|n| match n.as_f64().filter(|_| n.is_f64()) {
                    Some(float) => pyrepr::float_repr(float),
                    None => n.to_string(),
                })
                .collect(),
        }
    }

    /// The label of each labeled option, by its value as [`Self::spelled`] spells it.
    pub fn labels(&self) -> IndexMap<String, String> {
        self.spelled()
            .into_iter()
            .zip(&self.labels)
            .filter_map(|(value, label)| Some((value, label.clone()?)))
            .collect()
    }

    /// What the values say a detected select should draw as ([`refine_options`]). A label asks to be
    /// read, and a slider or a checkbox has nowhere to draw one.
    pub fn refined(&self) -> Option<Refinement> {
        if self.labels.iter().any(Option::is_some) {
            return None;
        }
        refine_options(&self.spelled())
    }
}

/// One written-out text option whose control shows `label` where the query reads `value`.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LabeledText {
    /// What the control sends to queries and page links.
    pub value: String,
    /// What the control shows for it.
    pub label: String,
}

/// One written-out numeric option whose control shows `label` where the query reads `value`.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct LabeledNumber {
    /// What the control sends to queries and page links.
    pub value: f64,
    /// What the control shows for it.
    pub label: String,
}

const NUMBER: TypeExpr = TypeExpr::Either(
    &TypeExpr::Scalar(Scalar::Int),
    &TypeExpr::Scalar(Scalar::Float),
);
const LABELED_TEXT: TypeExpr = TypeExpr::Ref("LabeledText", <LabeledText as Model>::info);
const LABELED_NUMBER: TypeExpr = TypeExpr::Ref("LabeledNumber", <LabeledNumber as Model>::info);

/// One entry of `options.static` as its value and label. The value is the one written: a number
/// keeps its int or float spelling.
fn read_option(node: &Node, cx: &mut Cx) -> Option<(Value, Option<String>)> {
    if !matches!(node.kind, Kind::Map(_)) {
        return Some((node.to_json(), None));
    }
    let written = node.to_json();
    let given = |key: &str| written.get(key).filter(|v| !v.is_null()).cloned();
    if let Some(key) = ["value", "label"].into_iter().find(|key| given(key).is_none()) {
        cx.invalid(node.span, format!("an option written as a mapping needs `{key}`: write {{value, label}}, or the bare value to show the value itself"));
        return None;
    }
    // Both keys are written, so one left unset was refused, and reported, as it was read.
    let root = &model_core::At::ROOT;
    let value = given("value")?;
    let label = match &value {
        Value::String(_) => LabeledText::build(<LabeledText as FromNode>::whole(node, cx)?, root).ok()?.label,
        Value::Number(_) => LabeledNumber::build(<LabeledNumber as FromNode>::whole(node, cx)?, root).ok()?.label,
        other => {
            cx.invalid(node.span, format!("an option's value must be text or a number, got {}", pyrepr::py_repr(other)));
            return None;
        }
    };
    if label.trim().is_empty() {
        cx.invalid(node.span, "an option's label must not be blank; write the bare value to show the value itself");
        return None;
    }
    Some((value, Some(label)))
}

impl ReadScalar for StaticOptions {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        let Kind::Seq(entries) = &node.kind else {
            cx.invalid(
                node.span,
                "options.static must be a list of strings or of numbers",
            );
            return None;
        };
        let read: Vec<_> = entries.iter().map(|entry| read_option(entry, cx)).collect();
        let (items, labels): (Vec<Value>, Vec<_>) = read.into_iter().collect::<Option<Vec<_>>>()?.into_iter().unzip();
        let values = if items.iter().all(Value::is_string) {
            OptionValues::Strings(items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        } else if items.iter().all(Value::is_number) {
            OptionValues::Numbers(items.iter().filter_map(|v| v.as_number().cloned()).collect())
        } else {
            cx.invalid(
                node.span,
                format!(
                    "options.static must be all strings or all numbers (one type), got {}",
                    pyrepr::py_repr(&Value::Array(items))
                ),
            );
            return None;
        };
        for ((item, label), entry) in items.iter().zip(&labels).zip(entries) {
            if items.iter().zip(&labels).any(|(other, other_label)| other == item && other_label != label) {
                cx.invalid(entry.span, format!("options.static lists {} twice with different labels", pyrepr::py_repr(item)));
                return None;
            }
        }
        Some(Self { values, labels })
    }
}

impl Spell for StaticOptions {
    fn spell(&self) -> Value {
        let values = match &self.values {
            OptionValues::Strings(s) => s.iter().map(Spell::spell).collect::<Vec<_>>(),
            OptionValues::Numbers(n) => n.iter().cloned().map(Value::Number).collect(),
        };
        let entry = |(value, label): (Value, &Option<String>)| match label {
            Some(label) => serde_json::json!({"value": value, "label": label}),
            None => value,
        };
        Value::Array(values.into_iter().zip(&self.labels).map(entry).collect())
    }
}

impl FromNode for StaticOptions {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for StaticOptions {
    type Whole = StaticOptions;
    type Patch = Option<StaticOptions>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Either(
        &TypeExpr::List(&TypeExpr::Either(&TypeExpr::Scalar(Scalar::Str), &LABELED_TEXT)),
        &TypeExpr::List(&TypeExpr::Either(&NUMBER, &LABELED_NUMBER)),
    );
}
model_core::build_leaf!(StaticOptions);

/// A select's `options.query`: a query name, or SQL text the author wrote in its place (Python's
/// `promote_inline_option_queries` tells them apart by a pattern, with no registry). Normalize
/// moves SQL text into `queries` and the variable keeps the name, so a variable that has been
/// through normalize holds only names. `Sql` holds the text stripped, as Python builds its query.
#[derive(Debug, Clone, PartialEq)]
pub enum OptionsQuery {
    /// A query name, as written (`queries.` prefix included).
    Name(QueryName),
    /// SQL text.
    Sql(String),
}

/// Python's `_QUERY_NAME_RE`: `^(?:queries\.)?[a-zA-Z_][a-zA-Z0-9_]*$`.
fn is_query_name(text: &str) -> bool {
    let name = text.strip_prefix("queries.").unwrap_or(text);
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl ReadScalar for OptionsQuery {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        let text = String::read(node, cx)?;
        let trimmed = text.trim();
        if trimmed.is_empty() || is_query_name(trimmed) {
            return QueryName::read(node, cx).map(Self::Name);
        }
        Some(Self::Sql(trimmed.to_string()))
    }
}

impl Spell for OptionsQuery {
    fn spell(&self) -> Value {
        match self {
            Self::Name(n) => n.spell(),
            Self::Sql(s) => s.spell(),
        }
    }
}

impl FromNode for OptionsQuery {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for OptionsQuery {
    type Whole = OptionsQuery;
    type Patch = Option<OptionsQuery>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Scalar(Scalar::Str);
}
model_core::build_leaf!(OptionsQuery);

/// A variable's `query`: a query name, or a query defined in place (a mapping typed by its keys).
/// Normalize moves an inline query into `queries` and the variable keeps the name.
#[derive(Debug, Clone, PartialEq)]
pub enum VariableQuery {
    /// A query name, as written.
    Name(QueryName),
    /// A query defined in place.
    Inline(Box<<Query as Leaf>::Whole>),
}

impl ReadScalar for VariableQuery {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        match &node.kind {
            Kind::Map(_) => <Query as FromNode>::whole(node, cx).map(|q| Self::Inline(Box::new(q))),
            _ => QueryName::read(node, cx).map(Self::Name),
        }
    }
}

impl Spell for VariableQuery {
    fn spell(&self) -> Value {
        match self {
            Self::Name(n) => n.spell(),
            Self::Inline(q) => q.spell(),
        }
    }
}

impl FromNode for VariableQuery {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for VariableQuery {
    type Whole = VariableQuery;
    type Patch = Option<VariableQuery>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Either(
        &TypeExpr::Ref("Query", <Query as Model>::info),
        &<QueryName as Leaf>::EXPR,
    );
}
model_core::build_leaf!(VariableQuery);

/// Where a select's options come from.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct VariableOptions {
    /// Option values that are not in the data, written out: all strings or all numbers. Write an entry as {value, label} to show other text than the value the query reads. Numeric options type the value the control sends back as a number unless data_type says otherwise.
    #[model(absent = "options come from the query")]
    pub r#static: Option<StaticOptions>,
    /// Query name or SQL text whose result rows provide option values.
    #[model(absent = "no option query")]
    pub query: Option<OptionsQuery>,
    /// Column in the query result to use as option values.
    #[model(absent = "no option column")]
    pub column: Option<String>,
    /// Query column holding each option's count, shown beside the option and used to sort the menu by count. Write the count you mean in the query, such as COUNT(DISTINCT id) over a recent window.
    #[model(absent = "no option counts")]
    pub count_column: Option<String>,
}

/// Whether a control is enabled.
#[derive(Debug, Clone, PartialEq)]
pub enum Enabled {
    /// A static `true` or `false`.
    Static(bool),
    /// A variable name or Jinja boolean expression (no `{{ }}` required; bare names auto-wrap).
    Expression(String),
    /// A boolean cell read from a named query.
    Probe(SingleRowBoolProbe),
}

impl ReadScalar for Enabled {
    fn read(node: &Node, cx: &mut Cx) -> Option<Self> {
        match node.to_json() {
            Value::Bool(b) => Some(Self::Static(b)),
            Value::String(s) => Some(Self::Expression(s)),
            _ => {
                let probe = <SingleRowBoolProbe as FromNode>::whole(node, cx)?;
                match SingleRowBoolProbe::build(probe, &model_core::At::ROOT) {
                    Ok(p) => Some(Self::Probe(p)),
                    Err(unset) => {
                        cx.invalid(node.span, unset.to_string());
                        None
                    }
                }
            }
        }
    }
}

impl Spell for Enabled {
    fn spell(&self) -> Value {
        match self {
            Self::Static(b) => b.spell(),
            Self::Expression(e) => e.spell(),
            Self::Probe(p) => serde_json::json!({ "query": p.query, "column": p.column }),
        }
    }
}

impl FromNode for Enabled {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for Enabled {
    type Whole = Enabled;
    type Patch = Option<Enabled>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Either(
        &TypeExpr::Ref("SingleRowBoolProbe", SingleRowBoolProbe::info),
        &TypeExpr::Either(
            &TypeExpr::Scalar(Scalar::Bool),
            &TypeExpr::Scalar(Scalar::Str),
        ),
    );
}
model_core::build_leaf!(Enabled);

crate::style::axis::non_empty_list!(
    /// The picker's preset menu: at least one name.
    Presets,
    String;
    crate::preset::refusal
);

/// A variable's `default:` as written: JSON, except that an unquoted YAML date stays a
/// [`DefaultValue::Date`] and does not become text, since Python holds it as a `date`.
#[derive(Debug, Clone, PartialEq)]
pub enum DefaultValue {
    Null,
    Bool(bool),
    Number(Number),
    Text(String),
    /// An unquoted `YYYY-MM-DD`.
    Date(String),
    /// A timestamp with a time of day, which no variable input takes.
    DateTime(String),
    List(Vec<DefaultValue>),
    /// A mapping, kept as JSON; no input takes one either.
    Map(Value),
}

impl DefaultValue {
    fn of(node: &Node) -> Self {
        use yaml::{Kind, Value as Y};
        match &node.kind {
            Kind::Scalar(Y::Null) => Self::Null,
            Kind::Scalar(Y::Bool(b)) => Self::Bool(*b),
            Kind::Scalar(Y::Number(n)) => Self::Number(n.clone()),
            Kind::Scalar(Y::Str(s)) => Self::Text(s.clone()),
            Kind::Scalar(Y::Timestamp(s)) if s.len() == 10 => Self::Date(s.clone()),
            Kind::Scalar(Y::Timestamp(s)) => Self::DateTime(s.clone()),
            Kind::Seq(items) => Self::List(items.iter().map(Self::of).collect()),
            Kind::Map(_) => Self::Map(node.to_json()),
        }
    }
}

impl ReadScalar for DefaultValue {
    fn read(node: &Node, _: &mut Cx) -> Option<Self> {
        Some(Self::of(node))
    }
}

impl Spell for DefaultValue {
    fn spell(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => b.spell(),
            Self::Number(n) => Value::Number(n.clone()),
            Self::Text(s) | Self::Date(s) | Self::DateTime(s) => s.spell(),
            Self::List(items) => items.spell(),
            Self::Map(m) => m.clone(),
        }
    }
}

impl FromNode for DefaultValue {
    fn patch(node: &Node, cx: &mut Cx) -> Self::Patch {
        Self::read(node, cx)
    }
    fn whole(node: &Node, cx: &mut Cx) -> Option<Self::Whole> {
        Self::read(node, cx)
    }
}

impl Leaf for DefaultValue {
    type Whole = DefaultValue;
    type Patch = Option<DefaultValue>;
    const MERGE: Merge = Merge::Override;
    const EXPR: TypeExpr = TypeExpr::Scalar(Scalar::Json);
}
model_core::build_leaf!(DefaultValue);

/// Variable definition: a dynamic value for queries and charts, bound to a user input or fixed.
#[derive(Debug, Clone, PartialEq, Model)]
pub struct Variable {
    /// Control type. `auto` (the default) picks one from `options` and `data_type`: omit it except for `daterange`.
    #[model(fill = "auto")]
    pub input: Engine<InputType, Auto>,
    /// Caption naming what this input sets.
    #[model(absent = "no caption")]
    pub label: Option<DisplayText>,
    /// Help text for this input, carried to the host rather than drawn on the board.
    #[model(absent = "no help text")]
    pub notes: Option<DisplayText>,
    /// Value used when no URL param or --var sets one; a dropdown starts at "All", so omit it there. Quote one containing `: `. A daterange takes `[start, end]` or a rolling preset such as `last_90_days`.
    #[model(absent = "no default")]
    pub default: Option<DefaultValue>,
    /// daterange only: the picker's preset menu, in order, replacing `style.variables.presets`. Each is a preset name (`last_30_days`, `previous_3_quarters`, `this_fiscal_quarter`); `default` need not be one.
    #[model(absent = "the menu in style.variables.presets")]
    pub presets: Option<Presets>,
    /// Hint text shown inside the input while it is empty.
    #[model(absent = "no hint text")]
    pub placeholder: Option<String>,
    /// When True, a value must be provided before queries execute.
    #[model(fill = false)]
    pub required: bool,
    /// When False, the variable is not rendered in the UI but can still be set via URL params.
    #[model(fill = true)]
    pub visible: bool,
    /// Enable this control. Accepts: static bool; a variable name or Jinja boolean expression string (no {{ }} required, bare names auto-wrap); or a {query, column} form that reads a single boolean cell from a named query. Absent variable in a string expression raises (use a default).
    #[model(absent = "enabled")]
    pub enabled: Option<Enabled>,
    /// A dropdown of this column's values, as 'table.column'. Use 'schema.table.column' outside the default schema. It starts at "All"; filter() turns "All" into no constraint.
    #[model(absent = "no column binding", exclusive = "options_source")]
    pub column: Option<String>,
    /// Query name for populating options.
    #[model(absent = "no option query", exclusive = "options_source")]
    #[model(arm_pattern)]
    pub query: Option<VariableQuery>,
    /// Dropdown values come from a query column, or (rarely) a written-out list.
    /// Options keep the query's row order (use ORDER BY) or the written order; a
    /// `column` binding sorts them ascending.
    #[model(absent = "no options", exclusive = "options_source")]
    pub options: Option<VariableOptions>,
    /// The type of the values a select, radio or multiselect sends back. 'number', 'date' and 'boolean' convert the value before it reaches SQL. Without it, a static numeric list implies 'number' and query options their column's declared type. 'string' and 'array' leave the value as sent.
    #[model(absent = "inferred from the options")]
    pub data_type: Option<VariableDataType>,
    /// Minimum value for number and slider inputs.
    #[model(absent = "no minimum")]
    pub min: Option<crate::unit::Number>,
    /// Maximum value for number and slider inputs.
    #[model(absent = "no maximum")]
    pub max: Option<crate::unit::Number>,
    /// Step size for number and slider inputs.
    #[model(absent = "the input's own step")]
    pub step: Option<crate::unit::Number>,
    /// SQL operator used when generating filter expressions (e.g., '=', 'IN', 'LIKE').
    #[model(absent = "chosen from the input type")]
    pub operator: Option<String>,
}

/// What `detect_variable_input_type` reads of a declaration, whichever shape holds it (a patch, an
/// authored board, the built variable).
#[derive(Debug, Clone, Copy, Default)]
pub struct InputSignals {
    pub list_default: bool,
    pub slider_field: bool,
    pub bool_default: bool,
    pub has_options: bool,
    pub has_column: bool,
}

impl InputSignals {
    /// The control `input: auto` settles on: a list default, then a slider field, a bool default,
    /// options or a column binding, else text.
    pub fn detect(self) -> InputType {
        if self.list_default {
            InputType::Multiselect
        } else if self.slider_field {
            InputType::Slider
        } else if self.bool_default {
            InputType::Checkbox
        } else if self.has_options || self.has_column {
            InputType::Select
        } else {
            InputType::Text
        }
    }
}

/// What a choice input's values are (`choice_member_type`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Member {
    Text,
    Number,
    Date,
    Boolean,
}

impl Member {
    /// An explicit `data_type` wins; otherwise static options that are all numbers.
    pub fn of(data_type: Option<VariableDataType>, statics: Option<&StaticOptions>) -> Self {
        match (data_type, statics) {
            (Some(VariableDataType::Number), _) => Self::Number,
            (Some(VariableDataType::Date), _) => Self::Date,
            (Some(VariableDataType::Boolean), _) => Self::Boolean,
            (Some(_), _) => Self::Text,
            (None, Some(options)) if !options.is_empty() && options.strings().is_none() => Self::Number,
            (None, _) => Self::Text,
        }
    }
}

const SLIDER_MAX_DISTINCT: usize = 200;
const SLIDER_MAX_RANGE_STEPS: f64 = 1000.0;

/// The boolean `text` spells.
pub fn bool_of(text: &str) -> Option<bool> {
    match text.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Whether `value` is one of `options`, each as Python's `str` spells it: by its text, or by its number when both read as one
/// (`1.0` is `1`).
pub fn is_option(options: &[String], value: &str) -> bool {
    options.iter().any(|option| option == value) || py_float(value).is_some_and(|n| options.iter().any(|option| py_float(option) == Some(n)))
}

/// What Python's `refine_input_type_from_data` settled an auto-detected select
/// to: its input and, for a slider, the `(min, max, step)` its option values give.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Refinement {
    pub input: InputType,
    pub slider: Option<(f64, f64, f64)>,
}

/// The refinement the option values (as Python's `str` spells them) call for; `None` leaves the
/// input a select. Date over boolean over numeric slider, the one law of the data-aware tier.
pub fn refine_options(values: &[String]) -> Option<Refinement> {
    let plain = |input| {
        Some(Refinement {
            input,
            slider: None,
        })
    };
    if values.is_empty() {
        return None;
    }
    if looks_like_dates(values) {
        return plain(InputType::Datepicker);
    }
    if looks_like_booleans(values) {
        return plain(InputType::Checkbox);
    }
    if values.len() > SLIDER_MAX_DISTINCT {
        return None;
    }
    let parsed = try_parse_numbers(values)?;
    let min = parsed.iter().copied().fold(f64::INFINITY, f64::min);
    let max = parsed.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = max - min;
    if range <= 0.0 {
        return None;
    }
    let step = match parsed.iter().all(|v| v.fract() == 0.0) {
        true => 1.0,
        false => (range / 100.0 * 1e6).round() / 1e6,
    };
    (range / step <= SLIDER_MAX_RANGE_STEPS).then_some(Refinement {
        input: InputType::Slider,
        slider: Some((min, max, step)),
    })
}

/// Every value is wholly an ISO date or datetime: a calendar can only produce dates, so a label
/// that merely starts with one, or one non-date option, keeps the select.
fn looks_like_dates(values: &[String]) -> bool {
    values.len() >= 2 && values.iter().all(|v| is_iso_date_or_datetime(v))
}

fn is_iso_date_or_datetime(v: &str) -> bool {
    static TIME: OnceLock<Option<Regex>> = OnceLock::new();
    let time = TIME
        .get_or_init(|| {
            Regex::new(concat!(
                r"^[T ]([01][0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9](\.[0-9]{1,6})?)?",
                r"(Z|[+-][0-9]{2}:?[0-9]{2})?$"
            ))
            .ok()
        })
        .as_ref();
    let (Some(day), Some(rest)) = (v.get(..10), v.get(10..)) else {
        return false;
    };
    d3rs::calendar::parse_ymd(day).is_some()
        && (rest.is_empty() || time.is_some_and(|t| t.is_match(rest)))
}

fn looks_like_booleans(values: &[String]) -> bool {
    let [a, b] = values else {
        return false;
    };
    let (a, b) = (a.trim().to_lowercase(), b.trim().to_lowercase());
    let pair = |x: &str, y: &str| (a == x && b == y) || (a == y && b == x);
    pair("true", "false") || pair("yes", "no") || pair("0", "1")
}

fn try_parse_numbers(values: &[String]) -> Option<Vec<f64>> {
    values
        .iter()
        .map(|v| v.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect()
}

impl Variable {
    /// The non-empty static options.
    pub fn static_options(&self) -> Option<&StaticOptions> {
        self.options.as_ref().and_then(|o| o.r#static.as_ref()).filter(|options| !options.is_empty())
    }
}
