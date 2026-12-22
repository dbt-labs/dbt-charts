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
    with_expressions(&mut schema);
    Ok(schema)
}

/// The `$defs` entry of a whole `{{ … }}` expression.
const EXPRESSION: &str = "Expression";

/// The suffix of a definition's copy under `style:`, for one the board also reaches outside it.
const IN_STYLE: &str = "InStyle";

/// Every value under a `style:` key, and the board's own `theme:`, also takes an expression
/// (`crate::expressions`). A definition reached both under `style:` and outside it gets a copy
/// for the style side, so the rest of the grammar stays as strict as the model.
fn with_expressions(schema: &mut Value) {
    let Some(Value::Object(mut defs)) = schema.as_object_mut().and_then(|s| s.remove("$defs"))
    else {
        return;
    };
    let mut outside = BTreeSet::new();
    let mut pending: Vec<String> = Vec::new();
    refs_outside_style(schema, &mut pending);
    while let Some(name) = pending.pop() {
        if outside.insert(name.clone()) {
            if let Some(def) = defs.get(&name) {
                refs_outside_style(def, &mut pending);
            }
        }
    }
    let mut cx = InStyle { outside, reached: BTreeSet::new(), pending: Vec::new() };
    if let Some(theme) = schema.pointer_mut("/properties/theme") {
        expressive(theme, &mut cx);
    }
    style_slots(schema, &mut cx);
    for name in cx.outside.clone() {
        if let Some(def) = defs.get_mut(&name) {
            style_slots(def, &mut cx);
        }
    }
    while let Some(name) = cx.pending.pop() {
        let (source, target) = match name.strip_suffix(IN_STYLE) {
            Some(base) => (base.to_string(), name.clone()),
            None => (name.clone(), name.clone()),
        };
        let Some(mut def) = defs.get(&source).cloned() else {
            continue;
        };
        body(&mut def, &mut cx);
        defs.insert(target, def);
    }
    defs.insert(
        EXPRESSION.to_string(),
        json!({
            "type": "string",
            "pattern": template::expression::PATTERN,
            "description": "A Jinja expression over the board's variables and single-row query results, evaluated before the board compiles.",
        }),
    );
    if let Some(s) = schema.as_object_mut() {
        s.insert("$defs".to_string(), Value::Object(defs));
    }
}

struct InStyle {
    /// Definitions the board reaches outside any `style:`.
    outside: BTreeSet<String>,
    /// Definitions (or their style copies) already queued.
    reached: BTreeSet<String>,
    pending: Vec<String>,
}

fn def_name(reference: &str) -> Option<&str> {
    reference.strip_prefix("#/$defs/")
}

/// Each `$ref` of `node` outside the `style:` properties it holds.
fn refs_outside_style(node: &Value, out: &mut Vec<String>) {
    match node {
        Value::Object(map) => {
            for (key, value) in map {
                match (key.as_str(), value) {
                    ("$ref", Value::String(r)) => out.extend(def_name(r).map(str::to_string)),
                    ("properties", Value::Object(props)) => props
                        .iter()
                        .filter(|(k, _)| *k != "style")
                        .for_each(|(_, v)| refs_outside_style(v, out)),
                    _ => refs_outside_style(value, out),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| refs_outside_style(v, out)),
        _ => {}
    }
}

/// Makes each `style:` property of `node` (outside any style subtree) expressive.
fn style_slots(node: &mut Value, cx: &mut InStyle) {
    match node {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                match (key.as_str(), value) {
                    ("properties", Value::Object(props)) => {
                        for (k, v) in props.iter_mut() {
                            match k.as_str() {
                                "style" => expressive(v, cx),
                                _ => style_slots(v, cx),
                            }
                        }
                    }
                    (_, value) => style_slots(value, cx),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| style_slots(v, cx)),
        _ => {}
    }
}

/// `slot` and every value inside it also take an expression.
fn expressive(slot: &mut Value, cx: &mut InStyle) {
    body(slot, cx);
    let Value::Object(mut map) = std::mem::take(slot) else {
        return;
    };
    let plain_string = map.get("type").and_then(Value::as_str) == Some("string")
        && ["enum", "const", "pattern", "format"].iter().all(|k| !map.contains_key(*k));
    if plain_string {
        *slot = Value::Object(map);
        return;
    }
    let mut outer = serde_json::Map::new();
    for key in ["title", "description", "default", "examples", "deprecated"] {
        if let Some(v) = map.remove(key) {
            outer.insert(key.to_string(), v);
        }
    }
    let expression = json!({"$ref": format!("#/$defs/{EXPRESSION}")});
    let arms = match (map.len(), map.remove("anyOf")) {
        (1, Some(Value::Array(mut arms))) => {
            arms.push(expression);
            arms
        }
        (_, any_of) => {
            if let Some(any_of) = any_of {
                map.insert("anyOf".to_string(), any_of);
            }
            vec![Value::Object(map), expression]
        }
    };
    outer.insert("anyOf".to_string(), Value::Array(arms));
    *slot = Value::Object(outer);
}

/// The values inside `node` take expressions; each definition it names is queued for its style form.
fn body(node: &mut Value, cx: &mut InStyle) {
    let Value::Object(map) = node else {
        return;
    };
    if let Some(Value::String(reference)) = map.get_mut("$ref") {
        if let Some(name) = def_name(reference).map(str::to_string) {
            let target = match cx.outside.contains(&name) {
                true => format!("{name}{IN_STYLE}"),
                false => name,
            };
            *reference = format!("#/$defs/{target}");
            if cx.reached.insert(target.clone()) {
                cx.pending.push(target);
            }
        }
    }
    for (key, value) in map.iter_mut() {
        match (key.as_str(), value) {
            ("properties" | "patternProperties", Value::Object(props)) => {
                props.values_mut().for_each(|v| expressive(v, cx))
            }
            ("additionalProperties" | "items", v @ Value::Object(_)) => expressive(v, cx),
            ("prefixItems", Value::Array(items)) => items.iter_mut().for_each(|v| expressive(v, cx)),
            ("anyOf" | "oneOf" | "allOf", Value::Array(arms)) => {
                arms.iter_mut().for_each(|v| body(v, cx))
            }
            ("then" | "else", v) => body(v, cx),
            _ => {}
        }
    }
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
        let Some(field) = board.get_mut("properties").and_then(|p| p.get_mut(key)) else {
            continue;
        };
        // `variables` is also a list of names: its mapping is one arm of an `anyOf`.
        let map = match field.get("anyOf").is_some() {
            true => field["anyOf"]
                .as_array_mut()
                .and_then(|arms| arms.iter_mut().find(|arm| arm.get("additionalProperties").is_some())),
            false => Some(field),
        };
        let Some(values) = map.and_then(|m| m.get_mut("additionalProperties")) else {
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
