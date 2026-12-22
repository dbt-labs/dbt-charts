//! Pie/donut slice-label templates, evaluated per visible slice the way
//! the engine's label Jinja environment evaluates them.
//!
//! The engine renders `labels.template` at resolve time and again from
//! the same rows at render; the resolved payload carries only the template
//! string and which slices survived the `where`/min-share gate
//! (`slice_label_indices`), so the engine evaluates the text itself.
//!
//! This is not a Jinja engine. It evaluates exactly the expression shapes the
//! example corpus authors and refuses every other with
//! `pie: slice-label template shape not supported: ...`:
//!
//! - `{{ name }}`
//! - `{{ '<lit>{:<spec>}<lit>'.format(name) }}` (Python `str.format`)
//! - `{{ name | format('<d3 spec>') }}` and
//!   `{{ (name / <number>) | format('<d3 spec>') }}`
//!
//! A `labels.where` is the exception: [`Where`] evaluates it in the shared minijinja
//! environment.
//!
//! Scope (`prepare_pie_label_data`): the row's columns, then
//! `percent` (share of the total), `value` (the theta cell), `total` and
//! `color` (the identity cell) overriding any same-named column.
//! `label_jinja_env` is `StrictUndefined`, so an unknown name errs, and its
//! `finalize` prints a NULL as empty text. A template's rendered text splits
//! on `\n` into lines.

use crate::context::Context;
use crate::formats::{Notation, column_format, paint_parts, AuthoredFormat, Formats, Kind as FormatKind, Tiers};
use diagnostic::Diagnostic;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use column_types::{CellRow, ColumnTypes, Dataset};
use pyrepr::float_repr;
use indexmap::IndexMap;
use minijinja::value::{Value as JinjaValue, ValueKind};
use minijinja::{Environment, ErrorKind};
use serde_json::{Map, Value};
use template::environment::{environment, Kind};

use crate::parity::py_cell::{self, Failure, Unreadable};
use crate::parity::py_order::{self, Unrewritable};

use d3rs::native::NULL_DISPLAY;

/// The value a template name resolves to.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
}

impl Val {
    fn from_json(name: &str, v: &Value) -> Result<Val, TemplateError> {
        Ok(match v {
            Value::Null => Val::Null,
            Value::Bool(b) => Val::Bool(*b),
            Value::Number(n) if n.is_u64() && n.as_i64().is_none() => {
                return Err(TemplateError::Unmodeled(format!("value '{name}' exceeds the integer range")))
            }
            Value::Number(n) => match n.as_i64() {
                Some(i) => Val::Int(i),
                None => Val::Float(n.as_f64().expect("a JSON number is an f64")),
            },
            Value::String(s) => Val::Str(s.clone()),
            Value::Array(_) | Value::Object(_) => {
                return Err(TemplateError::Unmodeled(format!("value '{name}' is not a scalar")))
            }
        })
    }

    fn as_f64(&self, name: &str) -> Result<f64, TemplateError> {
        match self {
            Val::Int(i) => Ok(*i as f64),
            Val::Float(f) if f.is_finite() => Ok(*f),
            other => Err(other.not_a_number(name)),
        }
    }

    /// Why `float()` (or a numeric format spec) fails on this value: Python raises on a NULL and on a string `float`
    /// cannot read; any other is a value this evaluator does not model.
    fn not_a_number(&self, name: &str) -> TemplateError {
        match self {
            Val::Null => TemplateError::Raised(format!("'{name}' is null, not a number")),
            Val::Str(s) if crate::display_text::python_float(s).is_none() => TemplateError::Raised(format!("'{name}' is the string {s:?}, not a number")),
            other => TemplateError::Unmodeled(format!("'{name}' is not a finite number: {other:?}")),
        }
    }

    /// Jinja's `str(value)` after `finalize` (`None` prints as empty text).
    fn py_str(&self) -> String {
        let scalar = match self {
            Val::Null => return String::new(),
            Val::Bool(b) => JinjaValue::from(*b),
            Val::Int(i) => JinjaValue::from(*i),
            Val::Float(f) => JinjaValue::from(*f),
            Val::Str(s) => JinjaValue::from(s.as_str()),
        };
        py_order::py_str(&scalar).expect("a scalar has Python's `str`")
    }
}

/// One slice's template scope.
pub struct Scope<'a> {
    pub row: &'a Map<String, Value>,
    pub theta_field: &'a str,
    pub color_field: Option<&'a str>,
    pub percent: f64,
    pub total: f64,
}

impl Scope<'_> {
    /// The scope `prepare_pie_label_data` gives a `where`: the row's cells ([`typed_scope`]), then
    /// `percent`, `value`, `total`, `color`, `index`, `is_first` and `is_last` over same-named cells.
    pub fn where_scope(&self, dataset: &Dataset, index: usize, count: usize) -> IndexMap<String, JinjaValue> {
        let mut scope = typed_scope(self.row, &dataset.schema, dataset.cell_text.get(index));
        let cell = |field: &str| scope.get(field).cloned().unwrap_or_else(|| JinjaValue::from(()));
        let (value, color) = (cell(self.theta_field), self.color_field.map_or(JinjaValue::from(()), cell));
        scope.insert("percent".into(), self.percent.into());
        scope.insert("value".into(), value);
        scope.insert("total".into(), self.total.into());
        scope.insert("color".into(), color);
        scope.insert("index".into(), index.into());
        scope.insert("is_first".into(), (index == 0).into());
        scope.insert("is_last".into(), (index + 1 == count).into());
        scope
    }
}

/// A row's cells as the engine's `where` context holds them: the values `result_codec` restores by
/// declared type ([`py_cell::cell_value`], from the wire and its `tags`). A cell the wire cannot
/// carry faithfully is an [`Unreadable`] that [`Where::holds`] refuses when the expression reads it.
pub fn typed_scope(row: &Map<String, Value>, schema: &ColumnTypes, tags: Option<&CellRow>) -> IndexMap<String, JinjaValue> {
    let cell = |column: &str, cell: &Value| match schema.get(column) {
        Ok(declared) => py_cell::cell_value(cell, declared, tags.and_then(|t| t.get(column))),
        Err(why) => JinjaValue::from_object(Unreadable(why)),
    };
    row.iter().map(|(column, value)| (column.clone(), cell(column, value))).collect()
}

/// What a template name resolves to.
pub trait Lookup {
    fn get(&self, name: &str) -> Result<Val, TemplateError>;
}

/// Why a template does not fill for a row: what the label environment raises, or a shape this evaluator does not
/// model. Its text is the reason alone.
#[derive(Debug, PartialEq)]
pub enum TemplateError {
    Raised(String),
    Unmodeled(String),
}

impl From<TemplateError> for String {
    fn from(error: TemplateError) -> String {
        match error {
            TemplateError::Raised(why) | TemplateError::Unmodeled(why) => format!("pie: slice-label template {why}"),
        }
    }
}

/// A bar's or ribbon's template scope: the row's columns, with the engine's
/// `names` (`value`, and `percent` where the chart has one) over any same-named
/// column. A name in neither is undefined, as `label_jinja_env`'s
/// `StrictUndefined` makes it.
pub struct RowScope<'a> {
    pub row: &'a Map<String, Value>,
    pub names: &'a [(&'a str, f64)],
    /// Names the scope refuses, each with the one that replaces it, even beside a same-named column.
    pub retired: &'a [(&'a str, &'a str)],
}

impl Lookup for RowScope<'_> {
    fn get(&self, name: &str) -> Result<Val, TemplateError> {
        if let Some((_, new)) = self.retired.iter().find(|(old, _)| *old == name) {
            return Err(TemplateError::Raised(format!("`{name}` no longer names a value here; use `{new}`")));
        }
        if let Some((_, x)) = self.names.iter().find(|(n, _)| *n == name) {
            return Ok(Val::Float(*x));
        }
        match self.row.get(name) {
            Some(v) => Val::from_json(name, v),
            None => Err(TemplateError::Raised(format!("variable '{name}' is undefined"))),
        }
    }
}

/// Rewrites a template error's owner, which the evaluator words for the pie it
/// was written for.
pub fn owned_by(owner: &str, error: impl Into<String>) -> String {
    error.into().replacen("pie: slice-label template", &format!("{owner}: label template"), 1)
}

impl Lookup for Scope<'_> {
    fn get(&self, name: &str) -> Result<Val, TemplateError> {
        let cell = |field: &str| self.row.get(field).map_or(Ok(Val::Null), |v| Val::from_json(field, v));
        match name {
            "percent" => Ok(Val::Float(self.percent)),
            "total" => Ok(Val::Float(self.total)),
            // Coercing would turn a numeric string into its number, but
            // the wheel itself reads only JSON numbers as slice sizes.
            "value" => match cell(self.theta_field)? {
                Val::Str(s) => Err(TemplateError::Raised(format!("value is the string {s:?}, not a number"))),
                v => Ok(v),
            },
            "color" => self.color_field.map_or(Ok(Val::Null), cell),
            "index" | "is_first" | "is_last" => {
                Err(TemplateError::Unmodeled(format!("variable not modeled: {name}")))
            }
            column => match self.row.get(column) {
                Some(v) => Val::from_json(column, v),
                None => Err(TemplateError::Raised(format!("variable '{name}' is undefined"))),
            },
        }
    }
}

/// A Python format spec `[,][.N](f|%)`, or `,` alone.
#[derive(Debug, PartialEq)]
struct PySpec {
    comma: bool,
    precision: Option<usize>,
    kind: Option<char>,
}

#[derive(Debug, PartialEq)]
enum Operand {
    Var(String),
    Div(String, f64),
}

#[derive(Debug, PartialEq)]
enum Expr {
    Var(String),
    /// `'<prefix>{:<spec>}<suffix>'.format(arg)`
    PyFormat { prefix: String, spec: PySpec, suffix: String, arg: String },
    /// `<operand> | format('<d3 spec>')`
    D3Filter { operand: Operand, spec: String },
}

#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Expr(Expr),
}

/// A parsed label template.
#[derive(Debug)]
pub struct Template(Vec<Part>);

fn unsupported(what: &str) -> String {
    format!("shape not supported: {what}")
}

#[derive(Debug, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    Punct(char),
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            toks.push(Tok::Ident(chars[start..i].iter().collect()));
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            toks.push(Tok::Num(text.parse().map_err(|_| unsupported(src))?));
        } else if c == '\'' || c == '"' {
            let close = chars[i + 1..].iter().position(|&q| q == c).ok_or_else(|| unsupported(src))?;
            let body: String = chars[i + 1..i + 1 + close].iter().collect();
            if body.contains('\\') {
                return Err(unsupported(src));
            }
            toks.push(Tok::Str(body));
            i += close + 2;
        } else if "()|./".contains(c) {
            toks.push(Tok::Punct(c));
            i += 1;
        } else {
            return Err(unsupported(src));
        }
    }
    Ok(toks)
}

fn parse_py_spec(spec: &str, src: &str) -> Result<PySpec, String> {
    let mut rest = spec;
    let comma = rest.starts_with(',');
    if comma {
        rest = &rest[1..];
    }
    let mut precision = None;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits = after_dot.chars().take_while(char::is_ascii_digit).count();
        precision = Some(after_dot[..digits].parse().map_err(|_| unsupported(src))?);
        rest = &after_dot[digits..];
    }
    let kind = match rest {
        "" => None,
        "f" => Some('f'),
        "%" => Some('%'),
        _ => return Err(unsupported(src)),
    };
    // Without a type Python's `.N` means general format, and an empty spec is
    // `str()`: neither is a corpus shape.
    if kind.is_none() && (precision.is_some() || !comma) {
        return Err(unsupported(src));
    }
    Ok(PySpec { comma, precision, kind })
}

/// Split `'<prefix>{:<spec>}<suffix>'` around its one replacement field.
fn parse_py_format(literal: &str, src: &str) -> Result<(String, PySpec, String), String> {
    let (open, close) = literal.find("{:").zip(literal.find('}')).ok_or_else(|| unsupported(src))?;
    let (prefix, suffix) = (&literal[..open], &literal[close + 1..]);
    if open > close || [prefix, suffix, &literal[open + 2..close]].iter().any(|s| s.contains(['{', '}'])) {
        return Err(unsupported(src));
    }
    Ok((prefix.to_string(), parse_py_spec(&literal[open + 2..close], src)?, suffix.to_string()))
}

fn parse_expr(src: &str) -> Result<Expr, String> {
    let toks = tokenize(src)?;
    let filter_spec = |tail: &[Tok]| -> Result<String, String> {
        match tail {
            [Tok::Punct('|'), Tok::Ident(f), Tok::Punct('('), Tok::Str(spec), Tok::Punct(')')]
                if f == "format" && !spec.is_empty() =>
            {
                Ok(spec.clone())
            }
            _ => Err(unsupported(src)),
        }
    };
    match toks.as_slice() {
        [Tok::Ident(name)] => Ok(Expr::Var(name.clone())),
        [Tok::Str(lit), Tok::Punct('.'), Tok::Ident(f), Tok::Punct('('), Tok::Ident(arg), Tok::Punct(')')]
            if f == "format" =>
        {
            let (prefix, spec, suffix) = parse_py_format(lit, src)?;
            Ok(Expr::PyFormat { prefix, spec, suffix, arg: arg.clone() })
        }
        [Tok::Ident(name), tail @ ..] => {
            Ok(Expr::D3Filter { operand: Operand::Var(name.clone()), spec: filter_spec(tail)? })
        }
        [Tok::Punct('('), Tok::Ident(name), Tok::Punct('/'), Tok::Num(divisor), Tok::Punct(')'), tail @ ..]
            if *divisor != 0.0 =>
        {
            Ok(Expr::D3Filter { operand: Operand::Div(name.clone(), *divisor), spec: filter_spec(tail)? })
        }
        _ => Err(unsupported(src)),
    }
}

/// A `labels.where` expression (`prepare_label_data`): a Jinja expression over
/// the slice's scope ([`Scope::where_scope`]), in one outer `{{ }}` pair or bare, evaluated in
/// the shared environment with Python's ordering ([`py_order`]). What the engine raises is
/// [`WhereError::Raised`], worded as its `ERR-INTERNAL` words it.
#[derive(Debug)]
pub struct Where {
    source: String,
    reads: BTreeSet<String>,
    /// The tests and filters applied that Python answers differently on a typed cell than minijinja.
    applied: BTreeSet<String>,
    env: Environment<'static>,
    /// The first `TypeError` an ordering raised, in Python's words.
    raised: Arc<Mutex<Option<String>>>,
}

#[derive(Debug, PartialEq)]
pub enum WhereError {
    /// The engine's exception, as `<type>: <message>`.
    Raised(String),
    /// A shape this engine does not evaluate, named.
    Unmodeled(String),
}

impl Where {
    pub fn parse(context: &Context, source: &str) -> Result<Where, String> {
        let first = |errors: Vec<template::Diagnostic>| errors.into_iter().next().map_or_else(String::new, |e| e.message);
        let (clause, _) = template::where_clause(source).map_err(first)?;
        let info = template::parse(source, Kind::Where).map_err(first)?;
        if let Some(construct) = info.unanalyzed {
            return Err(construct.to_string());
        }
        let source = py_order::with_python_operators(clause, &py_order::widened(clause, &[info.orderings.as_slice(), info.equalities.as_slice()].concat()), &py_order::widened(clause, &info.concats), &[], &[]).map_err(|why| match why {
            Unrewritable::Span => format!("an operator's span lies outside its text: {clause}"),
            Unrewritable::Parenthesized => format!("a parenthesized operand of a comparison or `~`: {clause}"),
        })?;
        let raised = Arc::new(Mutex::new(None::<String>));
        let mut env = environment(Kind::Where).map_err(|e| e.to_string())?;
        // The engine's exception, as `<type>: <message>`; the first one stops the evaluation.
        let raise = {
            let sink = raised.clone();
            move |message: String| {
                if let Ok(mut first) = sink.lock() {
                    first.get_or_insert(message.clone());
                }
                minijinja::Error::new(ErrorKind::InvalidOperation, message)
            }
        };
        let undefined = || minijinja::Error::from(ErrorKind::UndefinedError);
        let raise_order = raise.clone();
        env.add_function(py_order::ORDER, move |left: JinjaValue, op: String, right: JinjaValue| {
            if left.is_undefined() || right.is_undefined() {
                return Err(undefined());
            }
            py_cell::compare(&left, &op, &right).map_err(|failure| match failure {
                Failure::Raised(message) => raise_order(message),
                Failure::Unmodeled(what) => minijinja::Error::new(ErrorKind::InvalidOperation, what),
            })
        });
        env.add_function(py_order::STR, move |value: JinjaValue| {
            if value.is_undefined() {
                return Err(undefined());
            }
            py_order::py_str(&value).ok_or_else(|| minijinja::Error::new(ErrorKind::InvalidOperation, "`~` of a value that is no scalar"))
        });
        let context = context.clone();
        env.add_filter("format", move |value: JinjaValue, spec: JinjaValue| -> Result<String, minijinja::Error> {
            let Some(spec) = spec.as_str() else {
                return Err(minijinja::Error::new(ErrorKind::InvalidOperation, "`format` with a spec that is no string"));
            };
            where_format(&context, &value, spec).map_err(|failure| match failure {
                WhereFormat::Raised(message) => raise(message),
                WhereFormat::Undefined => undefined(),
                WhereFormat::Unmodeled(what) => minijinja::Error::new(ErrorKind::InvalidOperation, what),
            })
        });
        // minijinja's builtin tests and filters answer by its own kinds and `==`, not Python's: they are
        // refused beside a typed cell rather than answered wrong. `none`, `defined` and `undefined` ask
        // only what the cell is not, and `format` is the one filter this engine ports.
        let applied = info.tests.iter().filter(|name| !["none", "defined", "undefined"].contains(&name.as_str())).map(|name| format!("`is {name}`")).chain(info.filters.iter().filter(|name| *name != "format").map(|name| format!("`| {name}`"))).collect();
        Ok(Where { source, reads: info.variables, applied, env, raised })
    }

    /// Whether the slice keeps its label: the expression's truth, as Python's `not` reads it.
    pub fn holds(&self, scope: &IndexMap<String, JinjaValue>) -> Result<bool, WhereError> {
        for name in &self.reads {
            let Some(cell) = scope.get(name) else { continue };
            if let Some(unreadable) = cell.downcast_object_ref::<Unreadable>() {
                return Err(WhereError::Unmodeled(format!("`where` reading '{name}', {}", unreadable.0)));
            }
            if let (Some(typed), Some(applied)) = (py_cell::cell(cell), self.applied.first()) {
                return Err(WhereError::Unmodeled(format!("`where` applying {applied} beside the {} cell '{name}'", typed.py_type())));
            }
        }
        let unmodeled = |e: minijinja::Error| WhereError::Unmodeled(e.to_string());
        py_cell::unanswered_read();
        let evaluated = self.env.compile_expression(&self.source).map_err(unmodeled)?.eval(JinjaValue::from_iter(scope.clone()));
        if let Some(typed) = py_cell::unanswered_read() {
            return Err(WhereError::Unmodeled(format!("`where` reading an attribute or item of a {typed} cell")));
        }
        if let Some(message) = self.raised.lock().ok().and_then(|mut first| first.take()) {
            return Err(WhereError::Raised(message));
        }
        match evaluated {
            // `compile_expression`'s `undefined_to_none`: an undefined result reads as `None`.
            Ok(value) => Ok(!value.is_undefined() && value.is_true()),
            Err(e) if e.kind() == ErrorKind::UndefinedError => Err(self.undefined(scope)),
            Err(e) => Err(unmodeled(e)),
        }
    }

    /// `StrictUndefined`'s error, naming the one name the scope lacks.
    fn undefined(&self, scope: &IndexMap<String, JinjaValue>) -> WhereError {
        match self.reads.iter().filter(|name| !scope.contains_key(*name)).collect::<Vec<_>>()[..] {
            [name] => WhereError::Raised(format!("UndefinedError: '{name}' is undefined")),
            [] => WhereError::Unmodeled("an attribute or item of a cell".to_string()),
            _ => WhereError::Unmodeled("more than one undefined name".to_string()),
        }
    }
}

/// `x` as a value label of format `name` prints it.
fn format_named(formats: Formats<'_>, name: &str, x: f64) -> Result<String, Diagnostic> {
    let format = column_format(FormatKind::Number, Tiers { own: Some(&AuthoredFormat::named(name)), ..Tiers::default() }, formats, None, Some(Notation::Narrative), &[])?;
    if format.is_house_si() {
        return format.paint_house(formats.locale, x);
    }
    paint_parts(x, &format, formats, formats.locale)
}

/// `x` through a non-empty spec: a predefined native member, else d3-format.
fn format_number(context: &Context, spec: &str, x: f64) -> Result<String, String> {
    if let Some((number, unit)) = d3rs::native::predefined_native(spec, x)? {
        return Ok(format!("{number}{unit}"));
    }
    crate::formats::locale::d3_format(&context.number_locale, spec, x)
}

enum WhereFormat {
    Raised(String),
    Undefined,
    Unmodeled(String),
}

/// The `format` filter of the label environment, in its order: `None` prints the house dash; an empty spec is
/// `str(value)`; a predefined member formats `float(value)`; any other spec is parsed by d3-format
/// (`D3FormatError` if it rejects it) before `float(value)` reads the value, which is where an
/// undefined name raises. A string `float` cannot read raises `ValueError`; one it reads, or any
/// string under a predefined member (`f"{value:.1f}"`), is not modeled.
fn where_format(context: &Context, value: &JinjaValue, spec: &str) -> Result<String, WhereFormat> {
    let unmodeled = |what: &str| WhereFormat::Unmodeled(format!("`format` of {what}"));
    if value.is_none() {
        return Ok(NULL_DISPLAY.to_string());
    }
    let predefined = d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&spec);
    if let Some(error) = spec_error(spec).filter(|_| !spec.is_empty()) {
        return Err(WhereFormat::Raised(format!("D3FormatError: {error}")));
    }
    if value.is_undefined() {
        return Err(WhereFormat::Undefined);
    }
    if spec.is_empty() {
        return py_order::py_str(value).ok_or_else(|| unmodeled("a value that is no scalar"));
    }
    if let Some(cell) = py_cell::cell(value) {
        if predefined {
            return Err(unmodeled(&format!("a {} under a predefined member", cell.py_type())));
        }
        return match cell.py_float() {
            Ok(x) => format_number(context, spec, x).map_err(WhereFormat::Unmodeled),
            Err(Failure::Raised(message)) => Err(WhereFormat::Raised(message)),
            Err(Failure::Unmodeled(what)) => Err(WhereFormat::Unmodeled(what)),
        };
    }
    let x = match value.kind() {
        ValueKind::Bool => f64::from(u8::from(value.is_true())),
        ValueKind::Number => f64::try_from(value.clone()).map_err(|_| unmodeled("a number out of range"))?,
        ValueKind::String => {
            let text = value.as_str().unwrap_or_default();
            if predefined || crate::display_text::python_float(text).is_some() {
                return Err(unmodeled("a string"));
            }
            return Err(WhereFormat::Raised(format!("ValueError: could not convert string to float: {}", pyrepr::py_str_repr(text))));
        }
        _ => return Err(unmodeled("a value that is no scalar")),
    };
    format_number(context, spec, x).map_err(WhereFormat::Unmodeled)
}

impl Template {
    /// Parse `source`, dropping the one trailing newline Jinja's default
    /// `keep_trailing_newline=False` drops (a YAML `|` block scalar ends in
    /// one).
    pub fn parse(source: &str) -> Result<Template, TemplateError> {
        Self::parse_parts(source).map_err(TemplateError::Unmodeled)
    }

    fn parse_parts(source: &str) -> Result<Template, String> {
        let source = source.strip_suffix('\n').unwrap_or(source);
        let mut parts = Vec::new();
        let mut rest = source;
        while let Some(at) = rest
            .match_indices('{')
            .map(|(i, _)| i)
            .find(|&i| matches!(rest.as_bytes().get(i + 1), Some(b'{' | b'%' | b'#')))
        {
            if at > 0 {
                parts.push(Part::Text(rest[..at].to_string()));
            }
            let after = &rest[at + 2..];
            if !rest[at..].starts_with("{{") {
                return Err(unsupported(&format!("{} ... tag in {source:?}", &rest[at..at + 2])));
            }
            let end = after.find("}}").ok_or_else(|| unsupported(&format!("unterminated '{{{{' in {source:?}")))?;
            let inner = &after[..end];
            parts.push(Part::Expr(parse_expr(inner)?));
            rest = &after[end + 2..];
        }
        if !rest.is_empty() {
            parts.push(Part::Text(rest.to_string()));
        }
        Ok(Template(parts))
    }

    /// The byte length of each piece Jinja draws against the template output budget for one slice: a literal run, then each expression.
    pub fn chunks(&self, context: &Context, formats: Formats<'_>, scope: &impl Lookup) -> Result<Vec<usize>, TemplateError> {
        self.0
            .iter()
            .map(|part| match part {
                Part::Text(text) => Ok(text.len()),
                Part::Expr(expr) => expr.eval(context, formats, scope).map(|printed| printed.len()),
            })
            .collect()
    }

    /// The template's rendered lines for one slice.
    pub fn render(&self, context: &Context, formats: Formats<'_>, scope: &impl Lookup) -> Result<Vec<String>, TemplateError> {
        let mut text = String::new();
        for part in &self.0 {
            match part {
                Part::Text(t) => text.push_str(t),
                Part::Expr(e) => text.push_str(&e.eval(context, formats, scope)?),
            }
        }
        Ok(text.split('\n').map(str::to_string).collect())
    }
}

impl Expr {
    fn eval(&self, context: &Context, formats: Formats<'_>, scope: &impl Lookup) -> Result<String, TemplateError> {
        match self {
            Expr::Var(name) => Ok(scope.get(name)?.py_str()),
            Expr::PyFormat { prefix, spec, suffix, arg } => {
                Ok(format!("{prefix}{}{suffix}", py_format(spec, &scope.get(arg)?, arg)?))
            }
            Expr::D3Filter { operand, spec } => {
                let (name, divisor) = match operand {
                    Operand::Var(name) => (name, None),
                    Operand::Div(name, divisor) => (name, Some(*divisor)),
                };
                let val = scope.get(name)?;
                // A NULL prints the house dash; a divided NULL is
                // Python's TypeError. Jinja divides before the filter runs, and the filter parses the spec before
                // `float(value)` reads the value.
                if val == Val::Null && divisor.is_none() {
                    return Ok(NULL_DISPLAY.to_string());
                }
                let divided = divisor.map(|d| val.as_f64(name).map(|x| x / d)).transpose()?;
                // A format name, the engine's or the board's own, resolves as it does in any format slot.
                let named = formats.defines(spec) || (d3rs::format_spec::is_number_name(spec) && !d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&spec.as_str()));
                if let Some(error) = spec_error(spec).filter(|_| !named) {
                    return Err(TemplateError::Raised(format!("format '{spec}': {error}")));
                }
                let x = match divided {
                    Some(x) => x,
                    None => val.as_f64(name)?,
                };
                if named {
                    return format_named(formats, spec, x).map_err(|e| TemplateError::Raised(format!("format '{spec}': {e}")));
                }
                format_number(context, spec, x).map_err(|e| TemplateError::Unmodeled(format!("format '{spec}': {e}")))
            }
        }
    }
}

/// The `D3FormatError` message the `format` filter raises on a spec d3-format rejects; a predefined member is not
/// parsed.
fn spec_error(spec: &str) -> Option<String> {
    if d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&spec) {
        return None;
    }
    d3rs::format_spec::parse(spec).err().map(|error| error.message(spec, pyrepr::py_str_repr))
}

/// Python's `format(value, spec)` for the `PySpec` subset. Rust's `{:.N}` is
/// the same exact-value, ties-to-even rounding as Python's `f`; `%` scales by
/// 100 in floating point first, as CPython does.
fn py_format(spec: &PySpec, val: &Val, name: &str) -> Result<String, TemplateError> {
    let (negative, digits) = match (spec.kind, val) {
        (None, Val::Int(i)) => (*i < 0, i.unsigned_abs().to_string()),
        (None, Val::Float(f)) => (f.is_sign_negative(), float_repr(f.abs())),
        (None, other) => return Err(other.not_a_number(name)),
        (Some(kind), val) => {
            let x = val.as_f64(name)?;
            let scaled = if kind == '%' { x.abs() * 100.0 } else { x.abs() };
            let mut s = format!("{:.*}", spec.precision.unwrap_or(6), scaled);
            if kind == '%' {
                s.push('%');
            }
            (x.is_sign_negative(), s)
        }
    };
    let (int_part, tail) = match digits.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => digits.split_at(at),
        None => (digits.as_str(), ""),
    };
    let int_part = if spec.comma { d3rs::format::group_digits(int_part) } else { int_part.to_string() };
    Ok(format!("{}{int_part}{tail}", if negative { "-" } else { "" }))
}

#[cfg(test)]
mod where_tests {
    use super::*;
    use column_types::ColumnType;

    fn holds(context: &Context, source: &str, row: &str, index: usize) -> Result<bool, WhereError> {
        let row: Map<String, Value> = serde_json::from_str(row).unwrap();
        let schema = ColumnTypes::default().with("label", ColumnType::String).with("n", ColumnType::Integer).with("note", ColumnType::String);
        let scope = Scope { row: &row, theta_field: "n", color_field: Some("label"), percent: 0.4, total: 10.0 };
        Where::parse(context, source).unwrap().holds(&scope.where_scope(&Dataset { schema, ..Dataset::default() }, index, 3))
    }

    #[test]
    fn a_where_is_a_jinja_expression_over_the_slice_scope() {
    let context = &Context::default();
        let row = r#"{"label": "a", "n": 4, "note": null}"#;
        for (source, index, kept) in [
            ("{{ percent > 0.3 }}", 0, true),
            ("percent >= 0.5", 0, false),
            ("value == 4 and n < 5", 0, true),
            ("label != 'a' or is_last", 1, false),
            ("label != 'a' or is_last", 2, true),
            ("is_first or index == 2", 1, false),
            ("note is none", 0, true),
            ("note == 1", 0, false),
            ("label != 1", 0, true),
            ("(percent > 0.3) and not is_first", 1, true),
            ("0 < n in [1]", 0, false),
            ("0 < n not in [1]", 0, true),
        ] {
            assert_eq!(holds(context, source, row, index), Ok(kept), "{source} @ {index}");
        }
    }

    #[test]
    fn a_where_raises_what_python_raises() {
    let context = &Context::default();
        let row = r#"{"label": "a", "n": 4, "note": null}"#;
        let raised = |message: &str| Err(WhereError::Raised(message.to_string()));
        assert_eq!(holds(context, "label > 1", row, 0), raised("TypeError: '>' not supported between instances of 'str' and 'int'"));
        assert_eq!(holds(context, "note < 'm'", row, 0), raised("TypeError: '<' not supported between instances of 'NoneType' and 'str'"));
        assert_eq!(holds(context, "percent <= 'x'", row, 0), raised("TypeError: '<=' not supported between instances of 'float' and 'str'"));
        assert_eq!(holds(context, "share > 0.2", row, 0), raised("UndefinedError: 'share' is undefined"));
        // An undefined result is `None`, not an error.
        assert_eq!(holds(context, "share", row, 0), Ok(false));
        assert_eq!(holds(context, "is_first and share", row, 0), Ok(false));
        // Short-circuit: the undefined name is never read.
        assert_eq!(holds(context, "is_first or share > 1", row, 0), Ok(true));
    }

    #[test]
    fn a_where_this_engine_does_not_evaluate_is_named() {
    let context = &Context::default();
        for source in ["{{ a }} and {{ b }}", "value >"] {
            assert!(Where::parse(context, source).is_err(), "{source}");
        }
    }
}

#[cfg(test)]
mod template_tests {
    use super::*;

    fn render(context: &Context, source: &str, row: &str) -> Result<Vec<String>, TemplateError> {
        let row: Map<String, Value> = serde_json::from_str(row).unwrap();
        Template::parse(source).unwrap().render(context, Formats::new(&context.number_locale, None), &RowScope { row: &row, names: &[], retired: &[] })
    }

    #[test]
    fn a_template_raises_what_the_label_environment_raises_and_names_what_it_does_not_model() {
    let context = &Context::default();
        let raised = |why: &str| Err(TemplateError::Raised(why.to_string()));
        assert_eq!(render(context, "{{ (x / 100) | format(',.0f') }}", r#"{"x": null}"#), raised("'x' is null, not a number"));
        assert_eq!(render(context, "{{ '{:,}'.format(x) }}", r#"{"x": null}"#), raised("'x' is null, not a number"));
        assert!(matches!(render(context, "{{ x | format('nonsense') }}", r#"{"x": 1}"#), Err(TemplateError::Raised(why)) if why.starts_with("format 'nonsense': ")), "a spec d3-format rejects");
        assert!(matches!(render(context, "{{ x | format(',.0f') }}", r#"{"x": true}"#), Err(TemplateError::Unmodeled(_))), "a bool");
    }
}
