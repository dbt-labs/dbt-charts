//! The board grammar as a Markdown reference: one section per authored model, its fields in a
//! table of type and description, and one per tagged union, the tag spellings and the model each
//! selects. It walks the same model the JSON Schema is emitted from, so the two agree on what a
//! field takes and which fields a document must say.

use crate::grammar::{GrammarError, REFERENCES};
use board_model::board::Board;
use board_model::ids::{ChartRef, VariableRef};
use model_core::schema::{Body, Schema, SchemaModel, Ty};
use model_core::{Model, Scalar, Value};
use std::collections::{BTreeSet, VecDeque};

/// A closed set longer than this folds into a `<details>` list instead of widening its row.
const COLLAPSE_AT: usize = 20;

/// The reference of every model a board reaches, top-down from the board.
pub fn board_reference() -> Result<String, GrammarError> {
    let schema = Schema::of::<Board>()?;
    let document = schema.json_schema_document();
    let mut parts = vec!["# dbt Charts YAML Schema Reference\n\n\
         Fields are optional unless they appear under a **Required** label."
        .to_string()];
    for model in sections(&schema)? {
        let def = if model.name == schema.root {
            Some(&document)
        } else {
            document.get("$defs").and_then(|defs| defs.get(model.name))
        }
        .ok_or(GrammarError::Missing(
            "schema definition of a section's model",
        ))?;
        if let Body::Tagged { tag, variants, .. } = &model.body {
            parts.push(union_section(model, tag, variants));
            continue;
        }
        let required: BTreeSet<&str> = def
            .get("required")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str())
            .collect();
        parts.push(section(&schema, model, &required));
    }
    parts.push(model_section::<ChartRef>()?);
    parts.push(model_section::<VariableRef>()?);
    Ok(parts.join("\n\n"))
}

/// The section of a model the board's own schema does not reach: a cross-file reference the refs
/// pass resolves before the board is read, which [`crate::grammar::board_json_schema`] adds to the
/// maps that take one.
fn model_section<T: Model>() -> Result<String, GrammarError> {
    let schema = Schema::of::<T>()?;
    let root = schema
        .model(&schema.root)
        .ok_or(GrammarError::Missing("model of a reference section"))?;
    let document = schema.json_schema_document();
    let required = document
        .get("required")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|k| k.as_str())
        .collect();
    Ok(section(&schema, root, &required))
}

/// The cross-file reference model each map of definitions also takes, beside a bare string.
fn reference_model(key: &str) -> Option<&'static str> {
    REFERENCES.iter().find(|(k, _)| *k == key).map(|(_, model)| *model)
}

/// The structs and tagged unions a board reaches, breadth-first from the root.
fn sections(schema: &Schema) -> Result<Vec<&SchemaModel>, GrammarError> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([schema.root.as_str()]);
    let mut out = Vec::new();
    while let Some(name) = queue.pop_front() {
        let model = schema
            .model(name)
            .ok_or(GrammarError::Missing("model a field names"))?;
        if !seen.insert(name) {
            continue;
        }
        let mut refs = Vec::new();
        out.push(model);
        match &model.body {
            Body::Struct { .. } => schema
                .flat(model)
                .props
                .iter()
                .for_each(|p| p.ty.refs(&mut refs)),
            Body::Tagged { variants, .. } => variants.iter().for_each(|(_, t)| t.refs(&mut refs)),
        }
        queue.extend(refs);
    }
    Ok(out)
}

struct Row {
    key: &'static str,
    ty: String,
    doc: String,
    required: bool,
}

fn union_section(model: &SchemaModel, tag: &str, variants: &[(&str, Ty)]) -> String {
    let mut out = format!("<a id=\"{}\"></a>\n## {}\n", anchor(model.name), model.name);
    if !model.doc.is_empty() {
        out.push_str(model.doc);
        out.push('\n');
    }
    out.push_str(&format!(
        "\nThe `{tag}` field selects the model.\n\n| `{tag}` | Model |\n|------|-------|"
    ));
    for (spelling, ty) in variants {
        let model = match ty {
            Ty::Ref(name) => format!("[{name}](#{})", anchor(name)),
            other => format!("{other:?}"),
        };
        out.push_str(&format!("\n| {} | {model} |", member(spelling)));
    }
    out
}

fn section(schema: &Schema, model: &SchemaModel, required: &BTreeSet<&str>) -> String {
    let mut rows = Vec::new();
    // A variant model's tag is not always a field of its own: the tagged enum selects it.
    if let Some((tag, tags)) = tag_selecting(schema, model.name) {
        if !schema.flat(model).props.iter().any(|p| p.key == tag) {
            rows.push(Row {
                key: tag,
                ty: enum_cell(tags.iter().map(|t| member(t)).collect()),
                doc: String::new(),
                required: required.contains(tag),
            });
        }
    }
    for p in &schema.flat(model).props {
        let a = p.field.attrs;
        let note = match (a.inherit_slot, a.inherit) {
            (Some(path), _) => fallback(schema, model.name, path, true)
                .map(|link| format!(" Unset fields fall back to {link}."))
                .unwrap_or_default(),
            (None, Some(path)) => fallback(schema, model.name, path, false)
                .map(|link| format!(" Falls back to {link}."))
                .unwrap_or_default(),
            _ => String::new(),
        };
        let sugared = |values: &Ty, reference: &str| {
            format!(
                "dict[str, {} \\| str \\| [{reference}](#{})]",
                cell(schema, values),
                anchor(reference)
            )
        };
        let ty = match (p.ty, reference_model(p.key)) {
            (Ty::Map(values), Some(reference)) => sugared(values, reference),
            // `variables` is also a list of names.
            (Ty::Accept(map, other), Some(reference)) => match &**map {
                Ty::Map(values) => format!("{} \\| {}", sugared(values, reference), cell(schema, other)),
                _ => cell(schema, p.ty),
            },
            _ => cell(schema, p.ty),
        };
        rows.push(Row {
            key: p.key,
            ty,
            doc: format!("{}{note}", escape(p.doc)),
            required: required.contains(p.key),
        });
    }
    let mut out = format!("<a id=\"{}\"></a>\n## {}\n", anchor(model.name), model.name);
    if !model.doc.is_empty() {
        out.push_str(model.doc);
        out.push('\n');
    }
    out.push('\n');
    let (needed, optional): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|r| r.required);
    if needed.is_empty() {
        out.push_str(&table(&optional));
    } else if optional.is_empty() {
        out.push_str(&format!("**Required**\n\n{}", table(&needed)));
    } else {
        out.push_str(&format!(
            "**Required**\n\n{}\n\n**Optional**\n\n{}",
            table(&needed),
            table(&optional)
        ));
    }
    out
}

/// The tag a tagged enum selects model `name` by, and the spellings that select it.
fn tag_selecting(schema: &Schema, name: &str) -> Option<(&'static str, Vec<&'static str>)> {
    schema.models.values().find_map(|m| match &m.body {
        Body::Tagged { tag, variants, .. } => {
            let mut tags: Vec<&'static str> = variants
                .iter()
                .filter(|(_, ty)| matches!(ty, Ty::Ref(n) if n == name))
                .map(|(t, _)| *t)
                .collect();
            tags.sort_unstable();
            (!tags.is_empty()).then_some((*tag, tags))
        }
        Body::Struct { .. } => None,
    })
}

fn table(rows: &[&Row]) -> String {
    let mut out = String::from("| Field | Type | Description |\n|-------|------|-------------|");
    for r in rows {
        out.push_str(&format!("\n| `{}` | {} | {} |", r.key, r.ty, r.doc));
    }
    out
}

/// A type as the arms a document may write, linked to their sections and deduplicated.
fn cell(schema: &Schema, ty: &Ty) -> String {
    let mut arms = Vec::new();
    collect(schema, ty, &mut arms);
    let mut seen = BTreeSet::new();
    arms.retain(|a| seen.insert(a.clone()));
    arms.join(" \\| ")
}

fn collect(schema: &Schema, ty: &Ty, out: &mut Vec<String>) {
    match ty {
        Ty::Scalar(s) | Ty::Facet(_, s) => out.push(scalar(*s).to_string()),
        Ty::Ref(name) => match schema.model(name).map(|m| &m.body) {
            Some(Body::Tagged { variants, .. }) => {
                variants.iter().for_each(|(_, t)| collect(schema, t, out))
            }
            _ => out.push(format!("[{name}](#{})", anchor(name))),
        },
        Ty::List(t) => out.push(format!("list[{}]", cell(schema, t))),
        Ty::Map(t) => out.push(format!("dict[str, {}]", cell(schema, t))),
        Ty::Option(t, _) | Ty::Patch(t) | Ty::Keyed(_, t) => collect(schema, t, out),
        Ty::Enum(values) => out.push(enum_cell(values.iter().map(|v| member(v)).collect())),
        Ty::Engine(t, rules) => {
            collect(schema, t, out);
            out.push(enum_cell(rules.iter().map(|r| member(r)).collect()));
        }
        Ty::Accept(a, b) => {
            collect(schema, a, out);
            collect(schema, b, out);
        }
        Ty::Const(b) => out.push(format!("const: {b}")),
        Ty::Literals(values) => out.push(enum_cell(values.iter().map(literal).collect())),
        Ty::Tuple(items) => {
            let items: Vec<String> = items.iter().map(|t| cell(schema, t)).collect();
            out.push(format!("tuple[{}]", items.join(", ")));
        }
        Ty::Unit => out.push("null".to_string()),
        Ty::Keys(_) => unreachable!("flat() expands every keys field into its variants"),
    }
}

fn scalar(s: Scalar) -> &'static str {
    match s {
        Scalar::Bool => "bool",
        Scalar::Int => "int",
        Scalar::Float => "float",
        Scalar::Str => "str",
        Scalar::Date => "date",
        Scalar::DateTime => "datetime",
        Scalar::Json => "any",
        Scalar::Object => "dict[str, any]",
    }
}

/// A closed set of spellings, as `enum:` or folded when long; one spelling is a `const:`.
fn enum_cell(members: Vec<String>) -> String {
    match members.as_slice() {
        [one] => format!("const: {one}"),
        many if many.len() > COLLAPSE_AT => format!(
            "<details><summary>one of {} values</summary>{}</details>",
            many.len(),
            many.join(", ")
        ),
        many => format!("enum: {}", many.join(", ")),
    }
}

fn member(spelling: &str) -> String {
    format!("\"{}\"", spelling.replace('|', "\\|"))
}

/// A literal as YAML authors it: booleans and numbers bare, text quoted.
fn literal(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Str(s) => member(s),
    }
}

fn anchor(name: &str) -> String {
    name.to_lowercase()
}

/// A fallback path as a link to the section holding the field it falls back to, the place to set
/// the shared default. In the field's own section a slot's fallback is plain code (a different
/// field of the same table) and a leaf's is dropped: it names the field itself.
fn fallback(schema: &Schema, model: &str, path: &str, slot: bool) -> Option<String> {
    let code = format!("`{}`", yaml_path(path));
    let Some((parent, _)) = path.rsplit_once('.') else {
        return Some(code);
    };
    let Some(holder) = model_at(schema, parent) else {
        return Some(code);
    };
    match (holder == model, slot) {
        (true, true) => Some(code),
        (true, false) => None,
        (false, _) => Some(format!("[{code}](#{})", anchor(holder))),
    }
}

/// The model a dotted path from a model name reaches: each key's field, its first struct.
fn model_at<'a>(schema: &'a Schema, path: &str) -> Option<&'a str> {
    let mut keys = path.split('.');
    let mut model = schema.model(keys.next()?)?;
    for key in keys {
        let prop = schema.flat(model).props.into_iter().find(|p| p.key == key)?;
        let mut refs = Vec::new();
        prop.ty.refs(&mut refs);
        model = refs
            .into_iter()
            .filter_map(|name| schema.model(name))
            .find(|m| matches!(m.body, Body::Struct { .. }))?;
    }
    Some(model.name)
}

/// A fallback path as a document writes it: the model name `Style` is the key `style`.
fn yaml_path(path: &str) -> String {
    match path.split_once('.') {
        Some((root, rest)) => format!("{}.{rest}", root.to_lowercase()),
        None => path.to_lowercase(),
    }
}

/// A doc as one table cell: HTML and pipes escaped, line breaks folded.
fn escape(doc: &str) -> String {
    doc.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "\\|")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
