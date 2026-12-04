//! The authored board grammar as the host reads it: the JSON Schema of a board and the facts the
//! editors, docs and gates derive from it (top-level keys, chart types, variable input types, the
//! keys each facet or role marks). One walk of the model, so no host spells a list the model
//! already knows.

use board_model::board::Board;
use model_core::only_one_of;
use model_core::schema::{Body, Schema, SchemaError, Ty};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A constraint message with each `{name}` or `{name!r}` placeholder written `<name>`; any other
/// brace is the message's own text.
fn placeholders_as_names(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message;
    while let Some((before, after)) = rest.split_once('{') {
        let name = after.split_once('}').map(|(inner, _)| inner.trim_end_matches("!r"));
        match name {
            Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                out.push_str(before);
                out.push_str(&format!("<{n}>"));
                rest = after.split_once('}').map_or("", |(_, tail)| tail);
            }
            _ => {
                out.push_str(before);
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The facets whose fields a host looks up by name.
const FACETS: [&str; 4] = ["channel", "display_text", "markdown", "url"];

/// The `role` values the board's own top-level fields carry.
const ROLES: [&str; 2] = ["content", "extends"];

#[derive(Debug, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Grammar {
    /// Every key a board file may carry at its top level.
    pub top_level_keys: Vec<&'static str>,
    /// The `type:` tags of a chart.
    pub chart_types: Vec<&'static str>,
    /// The model each `type:` tag selects (`histogram` and `funnel` read as `BarChart`).
    pub chart_models: BTreeMap<&'static str, String>,
    /// The values of a variable's `input:`.
    pub variable_input_types: Vec<&'static str>,
    /// Field names carrying each facet, anywhere in the grammar.
    pub facet_keys: BTreeMap<&'static str, Vec<&'static str>>,
    /// A board's own top-level keys by role.
    pub board_keys_by_role: BTreeMap<&'static str, Vec<&'static str>>,
    /// The cross-field rules each model declares, as its validator states them: a group of keys of
    /// which one may be set, and each constraint's message, its `{type!r}` placeholders as `<type>`.
    pub rules: BTreeMap<String, Vec<String>>,
}

#[derive(Debug)]
pub enum GrammarError {
    Schema(SchemaError),
    /// A model or field the grammar facts read is gone.
    Missing(&'static str),
}

impl From<SchemaError> for GrammarError {
    fn from(e: SchemaError) -> Self {
        Self::Schema(e)
    }
}

impl std::fmt::Display for GrammarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Schema(e) => write!(f, "the board schema does not build: {e:?}"),
            Self::Missing(what) => write!(f, "the board grammar has no {what}"),
        }
    }
}

impl std::error::Error for GrammarError {}

/// The JSON Schema 2020-12 of a board file, the model's own descriptions included.
pub fn board_json_schema() -> Result<Value, GrammarError> {
    let mut schema = Schema::of::<Board>()?.json_schema_document();
    with_authored_sugar(&mut schema);
    Ok(schema)
}

/// The arms of the sugar the refs pass resolves before the model is built, which the model's
/// types do not carry yet: a query is also a bare SQL string, and a bare string or `{ref: ..}`
/// names a definition in another file. Applied to every board's `queries`, `charts` and
/// `variables`.
fn with_authored_sugar(schema: &mut Value) {
    sugar(schema);
    if let Some(Value::Object(defs)) = schema.get_mut("$defs") {
        defs.values_mut().for_each(sugar);
    }
}

/// The maps of definitions that also take a bare string or `{ref: ..}`, with the model of that
/// reference.
pub(crate) const REFERENCES: [(&str, &str); 3] = [
    ("queries", "QueryRef"),
    ("charts", "ChartRef"),
    ("variables", "VariableRef"),
];

/// One board model's `queries`, `charts` and `variables` maps. A ref names its definition as
/// `<file>.<section>.<name>`, and a bare chart or variable string is one; a bare query string is SQL.
fn sugar(board: &mut Value) {
    use board_model::ids::{ChartRefPath, QueryRefPath, VariableRefPath};
    for (key, _) in REFERENCES {
        let pattern = match key {
            "queries" => QueryRefPath::PATTERN,
            "charts" => ChartRefPath::PATTERN,
            _ => VariableRefPath::PATTERN,
        };
        let Some(values) = board
            .get_mut("properties")
            .and_then(|p| p.get_mut(key))
            .and_then(|p| p.get_mut("additionalProperties"))
        else {
            continue;
        };
        let bare = match key {
            "queries" => json!({"type": "string"}),
            _ => json!({"type": "string", "pattern": pattern}),
        };
        let reference = json!({
            "type": "object",
            "properties": {"ref": {"type": "string", "pattern": pattern}},
            "required": ["ref"],
            "additionalProperties": false,
        });
        let arms = [values.take(), bare, reference];
        *values = json!({"anyOf": arms});
    }
}

/// [`board_json_schema`] with the `x-dbt-*` annotations (a field's facet, a model's shorthand
/// arm), which the Design panel reads off each field beside its type.
pub fn board_design_schema() -> Result<Value, GrammarError> {
    let mut schema = Schema::of::<Board>()?.json_schema_document_annotated();
    with_authored_sugar(&mut schema);
    Ok(schema)
}

pub fn grammar() -> Result<Grammar, GrammarError> {
    let schema = Schema::of::<Board>()?;
    let root = schema
        .model(&schema.root)
        .ok_or(GrammarError::Missing("root model"))?;
    let flat = schema.flat(root);

    let mut top_level_keys: Vec<&'static str> = flat.props.iter().map(|p| p.key).collect();
    top_level_keys.sort_unstable();

    let mut board_keys_by_role: BTreeMap<&'static str, Vec<&'static str>> =
        ROLES.iter().map(|r| (*r, Vec::new())).collect();
    for p in &flat.props {
        if let Some(keys) = p.field.attrs.role.and_then(|r| board_keys_by_role.get_mut(r)) {
            keys.push(p.key);
        }
    }

    let chart = schema
        .model("Chart")
        .ok_or(GrammarError::Missing("Chart model"))?;
    let Body::Tagged { variants, .. } = &chart.body else {
        return Err(GrammarError::Missing("tagged Chart model"));
    };
    let mut chart_types: Vec<&'static str> = variants.iter().map(|(tag, _)| *tag).collect();
    chart_types.sort_unstable();
    let chart_models = variants
        .iter()
        .map(|(tag, ty)| match ty {
            Ty::Ref(model) => Ok((*tag, model.clone())),
            _ => Err(GrammarError::Missing("Chart variant model")),
        })
        .collect::<Result<_, _>>()?;

    let variable = schema
        .model("Variable")
        .ok_or(GrammarError::Missing("Variable model"))?;
    let Body::Struct { fields, .. } = &variable.body else {
        return Err(GrammarError::Missing("struct Variable model"));
    };
    let input = fields
        .iter()
        .find(|f| f.key == "input")
        .ok_or(GrammarError::Missing("Variable.input"))?;
    let mut variable_input_types = enum_values(&input.ty);
    variable_input_types.sort_unstable();

    let mut facet_keys: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    for model in schema.models.values() {
        for p in &schema.flat(model).props {
            for facet in facets_of(p.ty) {
                facet_keys.entry(facet).or_default().insert(p.key);
            }
        }
    }
    let facet_keys = FACETS
        .iter()
        .map(|f| {
            let keys = facet_keys.remove(f).unwrap_or_default();
            (*f, keys.into_iter().collect())
        })
        .collect();

    let rules = schema
        .models
        .values()
        .filter(|m| matches!(m.body, Body::Struct { .. }))
        .filter_map(|m| {
            let flat = schema.flat(m);
            let groups = flat
                .groups
                .iter()
                .map(|g| only_one_of(g.keys.iter().copied()));
            let messages = flat
                .constraints
                .iter()
                .filter_map(|c| c.message)
                .map(placeholders_as_names);
            let rules: Vec<String> = groups.chain(messages).collect();
            (!rules.is_empty()).then(|| (m.name.to_string(), rules))
        })
        .collect();

    Ok(Grammar {
        top_level_keys,
        chart_types,
        chart_models,
        variable_input_types,
        facet_keys,
        board_keys_by_role,
        rules,
    })
}

/// The spellings of an enum field, an `Engine` rule such as `auto` included.
fn enum_values(ty: &Ty) -> Vec<&'static str> {
    match ty {
        Ty::Option(t, _) | Ty::Patch(t) | Ty::Keyed(_, t) => enum_values(t),
        Ty::Enum(values) => values.clone(),
        Ty::Engine(inner, rules) => {
            let mut out = enum_values(inner);
            out.extend(rules.iter().copied());
            out
        }
        _ => Vec::new(),
    }
}

/// The facets a field's type names, at any depth of list, map or option.
fn facets_of(ty: &Ty) -> Vec<&'static str> {
    match ty {
        Ty::Facet(name, _) => vec![*name],
        Ty::List(t)
        | Ty::Map(t)
        | Ty::Option(t, _)
        | Ty::Patch(t)
        | Ty::Keyed(_, t)
        | Ty::Engine(t, _) => facets_of(t),
        Ty::Accept(a, b) => {
            let mut out = facets_of(a);
            out.extend(facets_of(b));
            out
        }
        _ => Vec::new(),
    }
}
