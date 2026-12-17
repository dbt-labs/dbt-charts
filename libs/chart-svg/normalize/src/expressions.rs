//! Expressions on presentation leaves: a scalar under any `style:` mapping, or the board's `theme:`,
//! that is exactly one `{{ … }}`. They evaluate after parse and before the model reads the board,
//! over the run's variable values and single-row query results; the value then reads as if authored,
//! so the leaf's own type check and error apply. A leaf whose type is text keeps its braces: its own
//! reader renders it later.
//!
//! Without values (a run's first compile, which plans the queries the expressions read) each
//! expression's nearest mapping entry is dropped, so the board compiles on what it inherits.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use board_model::board::Board;
use diagnostic::{diag, Diagnostic, ModelPath};
use indexmap::IndexMap;
use model_core::schema::{Schema, Ty};
use model_core::Scalar;
use serde_json::{Map, Value as Json};
use yaml::{Kind, Node, Value};

/// What a run's expressions read: each variable's resolved value and each query's rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExpressionValues {
    pub variables: Map<String, Json>,
    pub queries: IndexMap<String, Vec<Map<String, Json>>>,
}

/// The variables and queries a board's expressions read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExpressionDeps {
    pub variables: BTreeSet<String>,
    pub queries: BTreeSet<String>,
}

impl ExpressionDeps {
    /// The board holds no expression.
    pub fn is_empty(&self) -> bool {
        self.variables.is_empty() && self.queries.is_empty()
    }

    pub fn extend(&mut self, other: Self) {
        self.variables.extend(other.variables);
        self.queries.extend(other.queries);
    }
}

/// Evaluates (with `values`) or drops (without) every expression of `board`, returning what they read.
pub fn apply(board: &mut Node, values: Option<&ExpressionValues>) -> Result<ExpressionDeps, Vec<Diagnostic>> {
    let schema = schema().map_err(|d| vec![d])?;
    let document = board.clone();
    let mut cx = Cx { schema, document: &document, values, deps: ExpressionDeps::default(), errors: Vec::new() };
    walk(board, &mut Vec::new(), false, &mut cx);
    match cx.errors.is_empty() {
        true => Ok(cx.deps),
        false => Err(cx.errors),
    }
}

fn schema() -> Result<&'static Schema, Diagnostic> {
    static SCHEMA: OnceLock<Result<Schema, String>> = OnceLock::new();
    SCHEMA
        .get_or_init(|| Schema::of::<Board>().map_err(|e| format!("{e:?}")))
        .as_ref()
        .map_err(|e| diag::err_internal(format!("the board schema does not build: {e}")))
}

struct Cx<'a> {
    schema: &'a Schema,
    /// The board as authored, which picks each chart's model by its `type:`.
    document: &'a Node,
    values: Option<&'a ExpressionValues>,
    deps: ExpressionDeps,
    errors: Vec<Diagnostic>,
}

/// Walks `node`; `true` when it holds an expression that was dropped, so its entry goes too.
fn walk(node: &mut Node, path: &mut Vec<String>, dynamic: bool, cx: &mut Cx) -> bool {
    match &mut node.kind {
        Kind::Map(map) => {
            let root = path.is_empty();
            let mut dropped = Vec::new();
            for (key, entry) in map.iter_mut() {
                // A query's rows are data, whatever their column names.
                if !dynamic && (key == "queries" || key == "query") {
                    continue;
                }
                let inner = dynamic || key == "style" || (root && key == "theme");
                path.push(key.clone());
                if walk(&mut entry.value, path, inner, cx) {
                    dropped.push(key.clone());
                }
                path.pop();
            }
            for key in dropped {
                map.shift_remove(&key);
            }
            false
        }
        Kind::Seq(items) => {
            let mut dropped = false;
            for (i, item) in items.iter_mut().enumerate() {
                path.push(i.to_string());
                dropped |= walk(item, path, dynamic, cx);
                path.pop();
            }
            dropped
        }
        Kind::Scalar(Value::Str(text)) if dynamic => {
            let Some(expression) = template::expression::whole(text).map(str::to_string) else {
                return false;
            };
            if is_text(cx.schema, cx.document, path) {
                return false;
            }
            expression_leaf(node, &expression, path, cx)
        }
        Kind::Scalar(_) => false,
    }
}

/// A leaf whose type is text (plain or a display facet): Jinja there is its reader's to render. A path
/// no model reaches keeps its braces too, and the parse rejects the key.
fn is_text(schema: &Schema, document: &Node, path: &[String]) -> bool {
    let segments: Vec<&str> = path.iter().map(String::as_str).collect();
    let at = match inline_chart(document, &segments) {
        Some((chart, rest)) => schema.at_node_from(&["charts", "_"], chart, rest),
        None => schema.at_node(document, &segments),
    };
    at.map_or(true, |at| text_ty(at.ty))
}

fn text_ty(ty: &Ty) -> bool {
    match ty {
        Ty::Option(inner, _) | Ty::Keyed(_, inner) | Ty::Patch(inner) => text_ty(inner),
        Ty::Accept(a, b) => text_ty(a) || text_facet(b),
        Ty::Scalar(Scalar::Str) => true,
        _ => text_facet(ty),
    }
}

/// A plain string is text only as the main type: an accepted string arm is a spelling (a date in a domain).
fn text_facet(ty: &Ty) -> bool {
    match ty {
        Ty::Keyed(_, inner) => text_facet(inner),
        Ty::Facet(facet, _) => matches!(*facet, "display_text" | "markdown" | "url"),
        _ => false,
    }
}

/// The chart written in place in the layout that holds `path`, and the rest of the path inside it: a
/// `rows:`/`cols:` entry or a grid `item:` that is a mapping with a `type`, or `{name: {type: ..}}` (the
/// shapes `LayoutItemPatch` reads as a chart).
fn inline_chart<'n, 'p>(document: &'n Node, path: &'p [&'p str]) -> Option<(&'n Node, &'p [&'p str])> {
    let typed = |n: &Node| matches!(&n.kind, Kind::Map(m) if matches!(m.get("type").map(|t| &t.value.kind), Some(Kind::Scalar(Value::Str(_)))));
    let mut found = None;
    let mut node = document;
    let mut parent = "";
    let mut rest = path;
    while let Some((seg, after)) = rest.split_first() {
        if *seg == "style" {
            break;
        }
        let next = match &node.kind {
            Kind::Map(map) => map.get(*seg).map(|e| &e.value),
            Kind::Seq(items) => seg.parse::<usize>().ok().and_then(|n| items.get(n)),
            Kind::Scalar(_) => None,
        };
        let Some(next) = next else { break };
        let item = *seg == "item" || (matches!(parent, "rows" | "cols") && matches!(node.kind, Kind::Seq(_)));
        if item && typed(next) {
            found = Some((next, after));
        } else if let (true, Kind::Map(m), Some((name, inside))) = (item, &next.kind, after.split_first()) {
            if let Some(entry) = m.get(*name).filter(|e| m.len() == 1 && typed(&e.value)) {
                found = Some((&entry.value, inside));
            }
        }
        parent = seg;
        node = next;
        rest = after;
    }
    found
}

fn expression_leaf(node: &mut Node, expression: &str, path: &[String], cx: &mut Cx) -> bool {
    let info = match template::parse(&format!("{{{{ {expression} }}}}"), template::Kind::Text) {
        Ok(info) => info,
        Err(errors) => {
            let message = errors.first().map_or_else(String::new, |e| e.message.clone());
            cx.errors.push(located(diag::err_jinja_error(format!("Template syntax error: {message}")), path));
            return false;
        }
    };
    cx.deps.variables.extend(info.variables.iter().cloned());
    cx.deps.queries.extend(info.queries.iter().cloned());
    let Some(values) = cx.values else {
        return true;
    };
    let mut context = values.variables.clone();
    if let Some(name) = info.variables.iter().find(|name| !context.contains_key(*name)) {
        cx.errors.push(located(diag::err_unknown_variable("style expression", expression, name.as_str()), path));
        return false;
    }
    let mut queries = Map::new();
    for name in &info.queries {
        let row = match values.queries.get(name).map(Vec::as_slice) {
            Some([row]) => row.clone(),
            Some(rows) => {
                let message = format!("query '{name}' returned {} rows; a style expression reads exactly 1", rows.len());
                cx.errors.push(located(diag::err_jinja_error(message), path));
                return false;
            }
            None => {
                cx.errors.push(located(diag::err_jinja_error(format!("query '{name}' has no result to read")), path));
                return false;
            }
        };
        queries.insert(name.clone(), Json::Object(row));
    }
    context.insert("queries".to_string(), Json::Object(queries));
    match template::expression::eval(expression, &Json::Object(context)) {
        Ok(value) => *node = node_of(&value, node.span),
        Err(message) => cx.errors.push(located(diag::err_jinja_error(message), path)),
    }
    false
}

fn located(mut found: Diagnostic, path: &[String]) -> Diagnostic {
    found.path = Some(ModelPath(path.to_vec()));
    found
}

/// `value` as the node an author would have written in its place.
fn node_of(value: &Json, span: yaml::Span) -> Node {
    let kind = match value {
        Json::Null => Kind::Scalar(Value::Null),
        Json::Bool(b) => Kind::Scalar(Value::Bool(*b)),
        Json::Number(n) => Kind::Scalar(Value::Number(n.clone())),
        Json::String(s) => Kind::Scalar(Value::Str(s.clone())),
        Json::Array(items) => Kind::Seq(items.iter().map(|v| node_of(v, span)).collect()),
        Json::Object(map) => Kind::Map(
            map.iter()
                .map(|(k, v)| {
                    let entry = yaml::Entry { key_span: span, key_kind: yaml::KeyKind::Str, key_text: k.clone(), value: node_of(v, span) };
                    (k.clone(), entry)
                })
                .collect(),
        ),
    };
    Node { span, kind }
}
