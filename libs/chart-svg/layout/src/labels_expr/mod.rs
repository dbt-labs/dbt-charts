//! Vega expressions of an authored `axis.labels.expr`, evaluated the way Vega's generated JavaScript runs them.
//!
//! The grammar is vega-expression's (ECMAScript literals, member access, calls into Vega's function table,
//! every operator but assignment); the values are JavaScript's (`undefined`, arrays, objects, `Date`, `RegExp`),
//! with their coercions; the function table is vega-expression's and vega-functions'. A tick evaluates with
//! `datum.value`, `datum.label` and `datum.index` (`i / (n - 1 || 1)`), and paints `(line + '').trim()` for each
//! line of the result: `null` and `undefined` paint nothing, an array paints one line per element.
//!
//! Four failures exist. [`EvalError::Unknown`]: Vega's compiler rejects the expression (production reports
//! `ERR-INTERNAL`). [`EvalError::Throws`]: the generated code throws while painting (a bar paints no marks,
//! `ERR-CHART-PAINTED-NO-MARKS`; a line, area or scatter is `ERR-LABELS-EXPR-LIMIT`). [`EvalError::Limit`]: a cap of this
//! evaluator, or view state it does not carry (`item.bounds`, `item.mark.items`, an axis no family laid out), which production's
//! own evaluator reaches the same way: `ERR-LABELS-EXPR-LIMIT`; the view it does carry is [`view`]. [`EvalError::Unmodeled`]: a
//! failure of the board zone's clock, refused by name.
//!
//! `d3rs::js_date` is the interpreter's JavaScript `Date`. chart-renderer's `labels_expr.rs` keeps only the
//! payload glue and the autosize-fit passes.

#[cfg(test)]
mod corpus_tests;
#[cfg(test)]
mod tests;
mod bound;
pub mod colors;
mod date;
mod funcs;
mod geo;
mod jsre;
mod parse;
mod scales;
mod val;
pub mod view;

use diagnostic::{diag, Diagnostic};
use parse::{Node, Parser};
pub use val::{EvalEnv, EvalError, Text, Val};
use val::{js_rem, throws, to_int32, Res};

/// One axis tick as Vega's `AxisTicks` builds it.
#[derive(Debug, Clone)]
pub struct Tick<'a> {
    /// `datum.value`.
    pub value: Val,
    /// `datum.label`: the axis's own text for the value.
    pub label: &'a str,
    /// `datum.index`: the tick's position in the tick list, `i / (n - 1 || 1)`.
    pub index: f64,
}

impl<'a> Tick<'a> {
    /// The `i`th of `n` ticks.
    pub fn at(i: usize, n: usize, value: Val, label: &'a str) -> Self {
        Tick { value, label, index: i as f64 / (n.saturating_sub(1).max(1)) as f64 }
    }
}

/// A parsed label expression; [`EvalEnv`] is what evaluating it reads of the host.
#[derive(Debug, Clone)]
pub struct Expr {
    node: Node,
    /// The axis (the scale's name) whose labels it labels, for the `item` props that axis's layout sets.
    axis: &'static str,
    /// The authored text, which a failure at evaluation names.
    src: String,
}

impl Expr {
    /// Parses `src` as Vega's compiler does.
    pub fn parse(src: &str) -> Res<Self> {
        Parser::parse(src).map(|node| Expr { node, axis: "", src: src.to_string() })
    }

    /// The expression of the axis `axis` (`"x"` or `"y"`).
    pub fn on(self, axis: &'static str) -> Self {
        Expr { axis, ..self }
    }

    /// The authored text.
    pub fn src(&self) -> &str {
        &self.src
    }

    /// Whether the expression reads the plot's scales or the label geometry (`item`), which only the final layout knows.
    pub fn reads_view(&self) -> bool {
        self.node.reads_view()
    }

    /// Whether the expression reads the chart's datasets.
    pub fn reads_data(&self) -> bool {
        self.node.reads_data()
    }

    /// Whether the expression reads `datum.label`, which costs the caller a format to compute.
    pub fn uses_label(&self) -> bool {
        self.node.reads_label()
    }

    /// The lines of text one tick paints.
    pub fn eval_lines(&self, tick: &Tick, env: &EvalEnv) -> Res<Vec<String>> {
        let _evaluation = val::Evaluation::begin(env);
        let datum = Val::tuple(vec![
            ("index".into(), Val::Num(tick.index)),
            ("value".into(), tick.value.clone()),
            ("label".into(), Val::string(tick.label.to_string())?),
        ]);
        let reads_item = self.node.reads_item();
        if reads_item {
            match view::item_begin(self.axis, &tick.value) {
                Err(EvalError::Unmodeled(_) | EvalError::Limit(_)) if view::discovering() => return Ok(vec![String::new()]),
                other => other?,
            }
        }
        let evaluated = self.node.eval(&datum);
        if reads_item {
            view::item_end(self.axis, &tick.value, evaluated.as_ref().ok());
        }
        let out = match evaluated {
            // The view is still being collected: what a read of it throws is not yet what Vega's would.
            Err(EvalError::Throws(_) | EvalError::Unmodeled(_) | EvalError::Limit(_)) if view::discovering() => return Ok(vec![String::new()]),
            other => other?,
        };
        let line = |v: &Val| -> Res<String> {
            Ok(match v {
                Val::Undefined | Val::Null => String::new(),
                other => val::trim_js(&other.to_text()?).to_string(),
            })
        };
        match out {
            Val::Array(items) if items.len() > 1 => items.iter().map(line).collect(),
            Val::Array(items) => Ok(vec![items.first().map_or_else(|| Ok(String::new()), line)?]),
            other => Ok(vec![line(&other)?]),
        }
    }

    /// The text one tick paints: its lines joined by [`measure::LINE_SEP`], which a painter measures by the
    /// widest line and layout paints as a `tspan` each.
    pub fn eval(&self, tick: &Tick, env: &EvalEnv) -> Res<String> {
        let sep = measure::LINE_SEP.to_string();
        // A line holding the separator itself paints the noncharacter beside it, which looks the same.
        Ok(self.eval_lines(tick, env)?.iter().map(|l| l.replace(measure::LINE_SEP, "\u{FDD1}")).collect::<Vec<_>>().join(&sep))
    }

    /// The text a band axis paints for its band `raw`, which is both `datum.value` and the default `datum.label`.
    pub fn rewrite_band(&self, raw: &str, index: usize, count: usize, env: &EvalEnv) -> Result<String, String> {
        let value = Val::string(raw.to_string()).map_err(|e| describe(&e, &format!("the band {raw:?}"), &self.src))?;
        self.eval(&Tick::at(index, count, value, raw), env).map_err(|e| describe(&e, &format!("the band {raw:?}"), &self.src))
    }
}

/// The prefix of a [`describe`]d throw, which a caller maps back to the chart's own diagnostic.
pub const THROWS_MARK: &str = "labels.expr throws on ";
/// The prefix of a [`describe`]d compile failure, which carries the expression and the compiler's reason between [`EXPR_SEP`].
pub const COMPILER_MARK: &str = "labels.expr fails Vega's compiler: ";
/// The prefix of a [`describe`]d limit of this evaluator, which [`recode`] raises as `ERR-LABELS-EXPR-LIMIT`.
pub const LIMIT_MARK: &str = "labels.expr limit: ";
const EXPR_SEP: char = '\u{1f}';

/// A human reading of a failure of the expression `src`, naming where it happened. [`recode`] turns a throw, a rejection and a limit back into the
/// diagnostics production raises for them.
pub fn describe(e: &EvalError, at: &str, src: &str) -> String {
    match e {
        EvalError::Throws(what) => format!("{THROWS_MARK}{at}: {what}"),
        EvalError::Unknown(what) => format!("{COMPILER_MARK}{src}{EXPR_SEP}{what}"),
        EvalError::Limit(what) => format!("{LIMIT_MARK}{what}"),
        EvalError::Unmodeled(refusal) => refusal.clone(),
    }
}

/// The authored expression `src` of the axis whose scale is `scale`, compiled.
pub fn parse_on(src: &str, scale: &'static str) -> Result<Expr, String> {
    Expr::parse(src).map(|e| e.on(scale)).map_err(|e| describe(&e, "the axis", src))
}

/// What each band of a discrete axis paints under `expr`: it rewrites the raw band (`labelExpr` runs on `datum.value`),
/// at the band's index among all of `domain`'s (`labels_expr.rs::band_texts`).
pub fn band_texts(expr: &Expr, domain: &[String]) -> Result<Vec<String>, String> {
    domain.iter().enumerate().map(|(i, band)| expr.rewrite_band(band, i, domain.len(), &env())).collect()
}

/// A value tick's text under the authored expression `src`: `datum.value` the number, `datum.label` its own text.
pub fn speak_value(scale: &'static str, src: &str, value: f64, label: &str, index: usize, count: usize, env: &EvalEnv) -> Result<String, String> {
    let expr = parse_on(src, scale)?;
    expr.eval(&Tick::at(index, count, Val::Num(value), label), env).map_err(|e| describe(&e, &format!("the tick {value}"), src))
}

/// A value tick's text under the authored expression `src`, as production's `AxisLabels::apply_expr_uncased` speaks
/// it: the expression wins over the composed label, so an authored format (`spec`) keeps only its d3 digits as
/// `datum.label` (`compose_axis_format`) and its affix is dropped.
pub fn speak_tick(scale: &'static str, src: &str, spec: Option<&str>, value: f64, label: String, index: usize, count: usize) -> Result<String, String> {
    let label = match spec {
        Some(spec) => ::bind::formats::locale::d3_format(spec, value).map_err(|e| format!("labels.format {spec:?}: {e}"))?,
        None => label,
    };
    speak_value(scale, src, value, &label, index, count, &env())
}

/// A time tick's text under `expr`: `datum.value` the instant (milliseconds), `datum.label` its own text.
pub fn speak_instant(expr: &Expr, ms: f64, label: &str, index: usize, count: usize) -> Result<String, Diagnostic> {
    expr.eval(&Tick::at(index, count, Val::Date(ms), label), &env()).map_err(|e| raised(describe(&e, &format!("the tick {ms}"), expr.src())))
}

/// An expression the compiler rejects: `reason` is the message of a plain `Error`, or of the named class (`RangeError: ...`).
pub fn rejected(expr: &str, reason: &str) -> Diagnostic {
    diag::err_axis_labels_expr_rejected(expr, reason)
}

/// `ERR-CHART-PAINTED-NO-MARKS`: production's guard for a chart whose every mark drew with zero width or height
/// (`rendering.py`).
pub fn painted_no_marks(card_width: f64, chart_id: serde_json::Value, row_count: usize) -> Diagnostic {
    diag::err_chart_painted_no_marks(chart_id, row_count, d3rs::py_float::format_g(card_width))
}

/// What a chart becomes when its label expression throws on an axis label (`labels_expr.rs::throw_diagnostic`): a bar
/// (or a histogram or heatmap) paints no marks, `no_marks`; Vega draws a line, area or scatter chart half-built (or fails
/// inside its scenegraph), which is not drawn here.
pub fn throw_diagnostic(family: &str, no_marks: impl FnOnce() -> Diagnostic) -> Diagnostic {
    match family {
        "line" | "area" | "scatter" => diag::err_labels_expr_limit(format!("{family}: a labels.expr that throws on an axis label")),
        _ => no_marks(),
    }
}

/// Compiles an authored axis `labels.expr` the way Vega's compiler does before it draws anything: an expression it
/// rejects fails the render whether or not the chart would have evaluated it.
pub fn compile(src: &str) -> Result<(), Diagnostic> {
    match Expr::parse(src) {
        Err(EvalError::Unknown(what)) => Err(rejected(src, &what)),
        _ => Ok(()),
    }
}

/// The failure of an expression, [`describe`]d, as the diagnostic it is: a limit of the evaluator is raised as its code here (as [`recode`] does), the rest stays the refusal
/// the family's own boundary recodes.
pub fn raised(described: String) -> Diagnostic {
    match described.find(LIMIT_MARK) {
        Some(at) => diag::err_labels_expr_limit(described[at + LIMIT_MARK.len()..].trim_end()),
        None => Diagnostic::refused(described),
    }
}

/// The diagnostic production raises for a refusal that carries a [`describe`]d failure: a throw while painting is
/// whatever the chart's family makes of it (`throws`), a rejected expression is [`rejected`].
pub fn recode(d: Diagnostic, throws: impl FnOnce() -> Diagnostic) -> Diagnostic {
    let text = d.to_string();
    if text.contains(THROWS_MARK) {
        throws()
    } else if let Some(at) = text.find(LIMIT_MARK) {
        diag::err_labels_expr_limit(text[at + LIMIT_MARK.len()..].trim_end())
    } else if let Some(at) = text.find(COMPILER_MARK) {
        let (expr, reason) = text[at + COMPILER_MARK.len()..].split_once(EXPR_SEP).expect("a compile failure names its expression");
        rejected(expr, reason)
    } else {
        d
    }
}

impl Val {
    /// A `datum` tuple: an object Vega's dataflow minted.
    pub fn tuple(fields: Vec<(String, Val)>) -> Val {
        let mut fields = fields;
        fields.push((TUPLE_ID.to_string(), Val::Bool(true)));
        Val::Object(fields)
    }

    fn property(&self, key: &Val) -> Res<Val> {
        let key = match key.to_primitive(val::Hint::String) {
            Val::Num(n) => val::num_to_str(n),
            other => other.to_js_string(),
        };
        let own = match self {
            Val::Undefined | Val::Null => return throws(format!("Cannot read properties of {} (reading '{key}')", self.to_js_string())),
            Val::Str(s) => {
                let units: Vec<u16> = s.encode_utf16().collect();
                if key == "length" {
                    return Ok(Val::Num(units.len() as f64));
                }
                index_of(&key, units.len()).map(|i| Val::string(String::from_utf16_lossy(&units[i..=i]))).transpose()?
            }
            Val::Array(items) => {
                if key == "length" {
                    return Ok(Val::Num(items.len() as f64));
                }
                index_of(&key, items.len()).map(|i| items[i].clone())
            }
            Val::Object(fields) => {
                if key == TUPLE_ID {
                    return Ok(Val::Undefined);
                }
                fields.iter().rev().find(|(k, _)| *k == key).map(|(_, v)| v.clone())
            }
            Val::Regex(source, flags) => match key.as_str() {
                "source" => Some(Val::string(val::regex_source(source))?),
                "flags" => Some(Val::string(val::sorted_flags(flags))?),
                "global" => Some(Val::Bool(flags.contains('g'))),
                "ignoreCase" => Some(Val::Bool(flags.contains('i'))),
                "multiline" => Some(Val::Bool(flags.contains('m'))),
                "dotAll" => Some(Val::Bool(flags.contains('s'))),
                "sticky" => Some(Val::Bool(flags.contains('y'))),
                "unicode" => Some(Val::Bool(flags.contains('u'))),
                "hasIndices" => Some(Val::Bool(flags.contains('d'))),
                "lastIndex" => Some(Val::Num(0.0)),
                _ => None,
            },
            Val::Color(c) => c.channel(&key).map(Val::Num),
            Val::Bool(_) | Val::Num(_) | Val::Date(_) | Val::Func(_) => None,
        };
        Ok(own.or_else(|| native_method(self, &key)).unwrap_or(Val::Undefined))
    }
}

/// The built-in methods a value inherits: reading one (it cannot be called from an expression) gives the function,
/// which prints as `function name() { [native code] }`.
fn native_method(v: &Val, key: &str) -> Option<Val> {
    const OBJECT: &[&str] = &[
        "__defineGetter__", "__defineSetter__", "hasOwnProperty", "__lookupGetter__", "__lookupSetter__", "isPrototypeOf",
        "propertyIsEnumerable", "toString", "valueOf", "toLocaleString",
    ];
    const NUMBER: &[&str] = &["toExponential", "toFixed", "toPrecision", "toString", "valueOf", "toLocaleString"];
    const STRING: &[&str] = &[
        "at", "charAt", "charCodeAt", "codePointAt", "concat", "endsWith", "includes", "indexOf", "isWellFormed", "lastIndexOf",
        "localeCompare", "match", "matchAll", "normalize", "padEnd", "padStart", "repeat", "replace", "replaceAll", "search", "slice",
        "split", "startsWith", "substr", "substring", "toLocaleLowerCase", "toLocaleUpperCase", "toLowerCase", "toString", "toUpperCase",
        "toWellFormed", "trim", "trimEnd", "trimStart", "valueOf", "anchor", "big", "blink", "bold", "fixed", "fontcolor", "fontsize",
        "italics", "link", "small", "strike", "sub", "sup",
    ];
    const ARRAY: &[&str] = &[
        "at", "concat", "copyWithin", "entries", "every", "fill", "filter", "find", "findIndex", "findLast", "findLastIndex", "flat",
        "flatMap", "forEach", "includes", "indexOf", "join", "keys", "lastIndexOf", "map", "pop", "push", "reduce", "reduceRight",
        "reverse", "shift", "slice", "some", "sort", "splice", "toLocaleString", "toReversed", "toSorted", "toSpliced", "toString",
        "unshift", "values", "with",
    ];
    const DATE: &[&str] = &[
        "getDate", "getDay", "getFullYear", "getHours", "getMilliseconds", "getMinutes", "getMonth", "getSeconds", "getTime",
        "getTimezoneOffset", "getUTCDate", "getUTCDay", "getUTCFullYear", "getUTCHours", "getUTCMilliseconds", "getUTCMinutes",
        "getUTCMonth", "getUTCSeconds", "getYear", "setDate", "setFullYear", "setHours", "setMilliseconds", "setMinutes", "setMonth",
        "setSeconds", "setTime", "setUTCDate", "setUTCFullYear", "setUTCHours", "setUTCMilliseconds", "setUTCMinutes", "setUTCMonth",
        "setUTCSeconds", "setYear", "toDateString", "toISOString", "toJSON", "toLocaleDateString", "toLocaleString",
        "toLocaleTimeString", "toString", "toTimeString", "toUTCString", "valueOf", "toTemporalInstant",
    ];
    let (methods, constructor): (&[&str], &str) = match v {
        Val::Num(_) => (NUMBER, "Number"),
        Val::Bool(_) => (&["toString", "valueOf"], "Boolean"),
        Val::Str(_) => (STRING, "String"),
        Val::Array(_) => (ARRAY, "Array"),
        Val::Date(_) => (DATE, "Date"),
        Val::Regex(..) => (&["compile", "exec", "test", "toString"], "RegExp"),
        Val::Func(_) => (&["apply", "bind", "call", "toString"], "Function"),
        Val::Object(_) | Val::Color(_) => (&[], "Object"),
        Val::Undefined | Val::Null => return None,
    };
    fn alias(name: &str) -> &str {
        match name {
            "trimLeft" => "trimStart",
            "trimRight" => "trimEnd",
            "toGMTString" => "toUTCString",
            other => other,
        }
    }
    let key = if matches!(v, Val::Str(_) | Val::Date(_)) { alias(key) } else { key };
    let known = key == "constructor" || methods.contains(&key) || OBJECT.contains(&key);
    // `Date.prototype.toTemporalInstant` is not in every engine; the others are in every one this renders with.
    (known && key != "toTemporalInstant").then(|| {
        Val::Func(if key == "constructor" { format!("function {constructor}() {{ [native code] }}") } else { format!("function {key}() {{ [native code] }}") })
    })
}

/// The scenegraph item of a tick's label.
fn item_object(datum: &Val) -> Val {
    let mut fields = vec![
        ("datum".into(), datum.clone()),
        (
            "mark".into(),
            Val::Object(vec![
                ("marktype".into(), Val::Str("text".into())),
                ("role".into(), Val::Str("axis-label".into())),
                ("interactive".into(), Val::Bool(false)),
                ("clip".into(), Val::Bool(false)),
                ("zindex".into(), Val::Num(0.0)),
            ]),
        ),
    ];
    fields.extend(view::item_props());
    Val::Object(fields)
}

const TUPLE_ID: &str = "\u{0}vega_id";

/// A canonical array index (`"0"`, `"12"`, not `"01"` or `"1.0"`) within `len`.
fn index_of(key: &str, len: usize) -> Option<usize> {
    let i: usize = key.parse().ok()?;
    (i.to_string() == key && i < len).then_some(i)
}

impl Node {
    fn reads_data(&self) -> bool {
        match self {
            Node::Lit(_) | Node::Num(..) | Node::Datum | Node::Event | Node::Ident(_) | Node::Item => false,
            Node::Array(items) => items.iter().any(Node::reads_data),
            Node::Object(props) => props.iter().any(|(_, v)| v.reads_data()),
            Node::Member(base, key) => base.reads_data() || key.reads_data(),
            Node::Binary(_, a, b) | Node::Logical(_, a, b) => a.reads_data() || b.reads_data(),
            Node::Call(name, args) => funcs::reads_data(name) || args.iter().any(Node::reads_data),
            Node::Unary(_, a) => a.reads_data(),
            Node::Cond(a, b, c) => a.reads_data() || b.reads_data() || c.reads_data(),
        }
    }

    fn reads_view(&self) -> bool {
        match self {
            Node::Item => true,
            Node::Lit(_) | Node::Num(..) | Node::Datum | Node::Event | Node::Ident(_) => false,
            Node::Array(items) => items.iter().any(Node::reads_view),
            Node::Object(props) => props.iter().any(|(_, v)| v.reads_view()),
            Node::Member(base, key) => base.reads_view() || key.reads_view(),
            Node::Binary(_, a, b) | Node::Logical(_, a, b) => a.reads_view() || b.reads_view(),
            Node::Call(name, args) => funcs::reads_scales(name) || args.iter().any(Node::reads_view),
            Node::Unary(_, a) => a.reads_view(),
            Node::Cond(a, b, c) => a.reads_view() || b.reads_view() || c.reads_view(),
        }
    }

    /// Whether it reads a prop of the label item beyond its `datum` and `mark`.
    fn reads_item(&self) -> bool {
        match self {
            Node::Lit(_) | Node::Num(..) | Node::Datum | Node::Event | Node::Ident(_) | Node::Item => false,
            Node::Array(items) => items.iter().any(Node::reads_item),
            Node::Object(props) => props.iter().any(|(_, v)| v.reads_item()),
            Node::Member(base, key) => match (&**base, &**key) {
                (Node::Item, Node::Lit(Val::Str(k))) => k != "datum" && k != "mark",
                (Node::Item, _) => true,
                _ => base.reads_item() || key.reads_item(),
            },
            Node::Binary(_, a, b) | Node::Logical(_, a, b) => a.reads_item() || b.reads_item(),
            Node::Call(_, args) => args.iter().any(Node::reads_item),
            Node::Unary(_, a) => a.reads_item(),
            Node::Cond(a, b, c) => a.reads_item() || b.reads_item() || c.reads_item(),
        }
    }

    fn reads_label(&self) -> bool {
        match self {
            Node::Datum | Node::Item => true,
            Node::Lit(_) | Node::Num(..) | Node::Event | Node::Ident(_) => false,
            Node::Array(items) => items.iter().any(Node::reads_label),
            Node::Object(props) => props.iter().any(|(_, v)| v.reads_label()),
            Node::Member(base, key) => match (&**base, &**key) {
                (Node::Datum, Node::Lit(Val::Str(k))) if k != "label" => false,
                _ => base.reads_label() || key.reads_label(),
            },
            Node::Binary(_, a, b) | Node::Logical(_, a, b) => a.reads_label() || b.reads_label(),
            Node::Call(_, args) => args.iter().any(Node::reads_label),
            Node::Unary(_, a) => a.reads_label(),
            Node::Cond(a, b, c) => a.reads_label() || b.reads_label() || c.reads_label(),
        }
    }

    /// The value of the node, charged to the evaluation's memory budget.
    fn eval(&self, datum: &Val) -> Res<Val> {
        let value = self.eval_node(datum)?;
        val::charge(value.weight())?;
        Ok(value)
    }

    fn eval_node(&self, datum: &Val) -> Res<Val> {
        Ok(match self {
            Node::Lit(v) => v.clone(),
            Node::Num(n, _) => Val::Num(*n),
            Node::Ident(name) => return Err(EvalError::Unknown(format!("Unrecognized signal name: \"{name}\""))),
            Node::Datum => datum.clone(),
            Node::Item => item_object(datum),
            Node::Event => return throws("event is not defined"),
            Node::Array(items) => Val::Array(items.iter().map(|n| n.eval(datum)).collect::<Res<_>>()?),
            Node::Object(props) => Val::Object(props.iter().map(|(k, n)| Ok((k.clone(), n.eval(datum)?))).collect::<Res<_>>()?),
            Node::Member(base, key) => {
                if let Some(path) = base.item_path() {
                    let name = key.eval(datum)?.to_js_string();
                    let ok = match path.as_str() {
                        "item" => name != "bounds",
                        "item.mark" => !matches!(name.as_str(), "items" | "bounds" | "group"),
                        _ => true,
                    };
                    if !ok {
                        return Err(EvalError::Limit(format!("labels.expr reading {path}.{name}")));
                    }
                }
                base.eval(datum)?.property(&key.eval(datum)?)?
            }
            Node::Call(name, args) => {
                let vals = args.iter().map(|a| a.eval(datum)).collect::<Res<Vec<_>>>()?;
                funcs::call(name, &vals, datum)?
            }
            Node::Unary(op, inner) => {
                let v = inner.eval(datum)?;
                match *op {
                    "!" => Val::Bool(!v.truthy()),
                    "-" => Val::Num(-v.to_number()),
                    "+" => Val::Num(v.to_number()),
                    _ => Val::Num(f64::from(!to_int32(v.to_number()))),
                }
            }
            Node::Logical(op, l, r) => {
                let left = l.eval(datum)?;
                if (*op == "&&") == left.truthy() { r.eval(datum)? } else { left }
            }
            Node::Cond(c, a, b) => {
                if c.eval(datum)?.truthy() { a.eval(datum)? } else { b.eval(datum)? }
            }
            Node::Binary(op, l, r) => {
                let (lv, rv) = (l.eval(datum)?, r.eval(datum)?);
                let same_object = lv.is_object() && rv.is_object() && l.ref_path().is_some() && l.ref_path() == r.ref_path();
                match (*op, same_object) {
                    ("==" | "===", true) => Val::Bool(true),
                    ("!=" | "!==", true) => Val::Bool(false),
                    _ => binary(op, lv, rv)?,
                }
            }
        })
    }

    /// The tick object this expression reads, if it reads one: two reads of it are one JavaScript object.
    fn ref_path(&self) -> Option<String> {
        match self {
            Node::Datum => Some("datum".into()),
            Node::Item => Some("item".into()),
            Node::Member(base, key) => match (base.ref_path()?.as_str(), &**key) {
                ("datum", Node::Lit(Val::Str(k))) if k == "value" => Some("datum.value".into()),
                ("item", Node::Lit(Val::Str(k))) if k == "datum" => Some("datum".into()),
                ("item", Node::Lit(Val::Str(k))) if k == "mark" => Some("item.mark".into()),
                _ => None,
            },
            _ => None,
        }
    }

    /// `item` / `item.mark`, the scenegraph objects an expression can walk into.
    fn item_path(&self) -> Option<String> {
        match self {
            Node::Item => Some("item".into()),
            Node::Member(base, key) => match (base.item_path()?.as_str(), &**key) {
                ("item", Node::Lit(Val::Str(k))) if k == "mark" => Some("item.mark".into()),
                _ => None,
            },
            _ => None,
        }
    }
}

fn binary(op: &str, l: Val, r: Val) -> Res<Val> {
    let num = |f: fn(f64, f64) -> f64| Val::Num(f(l.to_number(), r.to_number()));
    Ok(match op {
        "+" => l.add(&r)?,
        "-" => num(|a, b| a - b),
        "*" => num(|a, b| a * b),
        "/" => num(|a, b| a / b),
        "%" => num(js_rem),
        "==" => Val::Bool(l.loose_eq(&r)),
        "!=" => Val::Bool(!l.loose_eq(&r)),
        "===" => Val::Bool(l.strict_eq(&r)),
        "!==" => Val::Bool(!l.strict_eq(&r)),
        "<" => Val::Bool(l.less_than(&r) == Some(true)),
        ">" => Val::Bool(r.less_than(&l) == Some(true)),
        "<=" => Val::Bool(r.less_than(&l) == Some(false)),
        ">=" => Val::Bool(l.less_than(&r) == Some(false)),
        "&" => Val::Num(f64::from(to_int32(l.to_number()) & to_int32(r.to_number()))),
        "|" => Val::Num(f64::from(to_int32(l.to_number()) | to_int32(r.to_number()))),
        "^" => Val::Num(f64::from(to_int32(l.to_number()) ^ to_int32(r.to_number()))),
        "<<" => Val::Num(f64::from(to_int32(l.to_number()).wrapping_shl(to_int32(r.to_number()) as u32 & 31))),
        ">>" => Val::Num(f64::from(to_int32(l.to_number()) >> (to_int32(r.to_number()) as u32 & 31))),
        ">>>" => Val::Num(f64::from((to_int32(l.to_number()) as u32) >> (to_int32(r.to_number()) as u32 & 31))),
        "in" => match &r {
            Val::Array(items) => {
                let key = l.to_js_string();
                Val::Bool(key == "length" || index_of(&key, items.len()).is_some())
            }
            Val::Object(fields) => {
                let key = l.to_js_string();
                Val::Bool(key != TUPLE_ID && fields.iter().any(|(k, _)| *k == key))
            }
            Val::Date(_) | Val::Regex(..) | Val::Func(_) => Val::Bool(false),
            Val::Color(c) => Val::Bool(c.channel(&l.to_js_string()).is_some()),
            other => return throws(format!("Cannot use 'in' operator to search for '{}' in {}", l.to_js_string(), other.to_js_string())),
        },
        _ => return throws("Right-hand side of 'instanceof' is not callable"),
    })
}

thread_local! {
    static ENV: std::cell::RefCell<std::rc::Rc<EvalEnv>> = std::cell::RefCell::new(std::rc::Rc::new(wall_clock_env()));
}

// legacy: production's payload carries no render instant for a chart (the board's `render_time_iso` is a
// string stamped by the Python reference render), so a render's `now()` and `random()` read the wall clock, as
// Vega's do. Deleted at cutover: the engine passes `rendered_at`.
fn wall_clock_env() -> EvalEnv {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64);
    EvalEnv::new(now_ms)
}

/// The env the render's label expressions evaluate in; [`fresh_env`] starts a fresh one for every render, as a new Vega view has its own clock and stream.
pub fn env() -> std::rc::Rc<EvalEnv> {
    ENV.with(|env| env.borrow().clone())
}

/// Starts the clock and random stream of the render about to run, whatever its expressions read.
pub fn fresh_env() {
    ENV.with(|env| *env.borrow_mut() = std::rc::Rc::new(wall_clock_env()));
}
