//! A custom chart's template render: the minijinja environment, the `format` filter, the helpers a
//! template's context names (`text_width`, `color_for`, `pattern_for`, `label_ink`, `variant`, `href`,
//! `raise_error`, `math`, `d3`), the instruction fuel and the output budget. The caller checks the
//! output against the allowlist and draws the frame around it.
//!
//! minijinja has no attribute reflection to escape from (see `template/src/environment.rs`), so a
//! template reaches exactly the names this module puts in its context: `rows`, `columns`,
//! `channels`, `options`, `width`, `height`, `uid`, `style`, `variables`, `math`, `d3`, the
//! helpers and the `format` filter. Every name is a reviewed decision; the `custom-chart` product
//! skill and `apps/docs/docs/charts/custom.md` document the contract.

use bind::context::Context;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use bind::formats::locale::NumberLocale;
use bind::formats::{format_kpi_parts, PartsOptions, ResolvedFormat};
use bind::links::LinkContext;
use minijinja::value::{Kwargs, Rest, Value, ValueKind};
use minijinja::{context, AutoEscape, Environment, Error, ErrorKind, UndefinedBehavior};
use regex::Regex;
use serde_json::{Map, Value as Json};

use crate::allowlist::NULL_MARK;
use crate::helper::{invalid, number};
use layout::pattern::PatternPlan;

/// The resolved chart a template renders from.
pub struct Chart<'a> {
    pub id: &'a str,
    pub link: Option<&'a str>,
    pub template_name: &'a str,
    pub template_source: &'a str,
    pub channels: &'a Map<String, Json>,
    pub options: &'a Map<String, Json>,
    pub column_options: &'a [String],
    /// Every returned column's resolved format, for `format(column=...)`.
    pub column_formats: &'a BTreeMap<String, ResolvedFormat>,
    pub category_pins: &'a BTreeMap<String, BTreeMap<String, String>>,
    /// The color the board's shared category scale paints each value of each column it colors by.
    pub board_colors: &'a BTreeMap<String, BTreeMap<String, String>>,
    pub palette: &'a [String],
    /// The pattern the theme tells series apart by; none where hue does.
    pub pattern: Option<&'a bind::pattern::ResolvedPattern>,
    /// The chart's opaque composited canvas, which `label_ink` reads against.
    pub canvas: &'a str,
    /// The board's merged style tree as plain data — the template's `style`.
    pub style: &'a Json,
}

/// Everything one template render reads beyond the resolved chart.
pub struct Job<'a> {
    /// The board's zone, locales and week start, which `format` and the `d3` namespace print in.
    pub context: &'a Context,
    pub rows: &'a [Map<String, Json>],
    pub variables: &'a Map<String, Json>,
    pub link_context: Option<&'a LinkContext>,
    /// The board's font family list, which `text_width()` measures with.
    pub family: &'a str,
    /// The numeral slot's features, which a digit measures with: axis numerals are drawn in it.
    pub numeral_features: &'a [String],
    pub width: f64,
    pub height: f64,
    /// What the board's output budget has left for this chart.
    pub budget: u64,
    /// The board's plain-digit siblings of its adaptive money and number formats.
    pub sub_unit_specs: &'a BTreeMap<String, String>,
    /// The board's hex `style.roles.ink`, which `label_ink()` returns as set.
    pub board_ink: Option<&'a str>,
    /// This placement's scope, which the ids of the patterns `pattern_for` hands out are unique in.
    pub scope: &'a str,
}


/// The channels a custom chart's `link:` may name as `{{ channel }}`.
pub const LINK_CHANNELS: &[&str] = &["x", "y", "color", "size", "shape", "theta", "value"];

/// Instruction budget for one template render: a runaway loop fails the
/// chart instead of holding a render worker.
const FUEL: u64 = 20_000_000;


/// A helper's optional `column` argument: a string, or none.
fn column_arg(helper: &str, column: Option<&Value>) -> Result<Option<String>, Error> {
    match column {
        None => Ok(None),
        Some(c) if c.is_none() => Ok(None),
        Some(c) => c.as_str().map(|c| Some(c.to_string())).ok_or_else(|| invalid(format!("{helper}(): column must be a string or none, got {c:?}"))),
    }
}

/// A helper's color argument: a string, which the color math then parses.
fn color_arg<'a>(helper: &str, color: &'a Value) -> Result<&'a str, Error> {
    color
        .as_str()
        .ok_or_else(|| invalid(format!("{helper}(): color must be a string, got {color:?}")))
}

/// Python's `str(value)` for the values a template passes a helper.
fn py_str(value: &Value) -> String {
    match value.kind() {
        ValueKind::None | ValueKind::Undefined => "None".to_string(),
        ValueKind::Bool => {
            if value.is_true() {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        _ => value.to_string(),
    }
}

/// A whole font weight from any value the style tree carries: 400, "600", "bold".
fn font_weight(weight: Option<&Value>) -> Result<f32, Error> {
    let Some(weight) = weight else {
        return Ok(400.0);
    };
    let axis = match weight.kind() {
        ValueKind::String => {
            let text = weight.as_str().expect("string kind");
            // A numeric string is read exactly: "600.5" is no whole weight.
            text.trim().parse::<f64>().ok().or_else(|| {
                measure::fonts::css_weight_axis(text)
                    .ok()
                    .flatten()
                    .map(f64::from)
            })
        }
        ValueKind::Number => number(weight),
        _ => None,
    };
    match axis {
        Some(axis) if axis.fract() == 0.0 && (1.0..=1000.0).contains(&axis) => Ok(axis as f32),
        _ => Err(invalid(format!(
            "text_width(): weight must be a whole number from 1 to 1000 like 400, or a CSS \
             keyword like bold, got {weight:?}"
        ))),
    }
}

/// Python's `math`, radians, as a plain namespace: functions and floats only,
/// so a template cannot traverse anything from them.
fn math_namespace() -> Value {
    fn float(name: &'static str, f: fn(f64) -> f64) -> Value {
        Value::from_function(move |x: f64| -> Result<Value, Error> {
            let y = f(x);
            if y.is_nan() && !x.is_nan() {
                return Err(invalid(format!("math.{name}(): math domain error")));
            }
            Ok(Value::from(y))
        })
    }
    fn integer(name: &'static str, f: fn(f64) -> f64) -> Value {
        Value::from_function(move |x: f64| -> Result<Value, Error> {
            if !x.is_finite() {
                return Err(invalid(format!(
                    "math.{name}(): cannot convert {x} to an integer"
                )));
            }
            Ok(Value::from(f(x) as i64))
        })
    }
    let mut m: BTreeMap<&str, Value> = BTreeMap::new();
    m.insert("sin", float("sin", f64::sin));
    m.insert("cos", float("cos", f64::cos));
    m.insert("tan", float("tan", f64::tan));
    m.insert("asin", float("asin", f64::asin));
    m.insert("acos", float("acos", f64::acos));
    m.insert("sqrt", float("sqrt", f64::sqrt));
    m.insert("exp", float("exp", f64::exp));
    m.insert("floor", integer("floor", f64::floor));
    m.insert("ceil", integer("ceil", f64::ceil));
    m.insert(
        "atan2",
        Value::from_function(|y: f64, x: f64| -> Result<Value, Error> {
            Ok(Value::from(y.atan2(x)))
        }),
    );
    m.insert(
        "log",
        Value::from_function(|x: f64, base: Option<f64>| -> Result<Value, Error> {
            if x <= 0.0 {
                return Err(invalid("math.log(): math domain error"));
            }
            Ok(Value::from(match base {
                None => x.ln(),
                Some(b) => x.ln() / b.ln(),
            }))
        }),
    );
    m.insert("pi", Value::from(std::f64::consts::PI));
    m.insert("tau", Value::from(std::f64::consts::TAU));
    Value::from(m)
}

/// The template `format` filter: `{{ value | format('$,.0f') }}` through
/// d3-format, or `{{ value | format(column='revenue') }}` through the format
/// the board resolved for that column (`Resolved::column_formats`), natives
/// and affixes included. `None` prints the null marker; a string passes
/// through.
fn format_filter(
    locale: &NumberLocale,
    column_formats: &BTreeMap<String, ResolvedFormat>,
    sub_unit_specs: &BTreeMap<String, String>,
    value: Value,
    spec: Option<String>,
    kwargs: Kwargs,
) -> Result<String, Error> {
    let column: Option<String> = kwargs.get("column")?;
    kwargs.assert_all_used()?;
    let slot = match (&spec, &column) {
        (Some(_), Some(_)) => {
            return Err(invalid(
                "format: takes a d3 spec or column=, not both",
            ))
        }
        (None, None) => return Err(invalid("format: needs a d3 spec or column=")),
        (_, Some(column)) if column_formats.is_empty() => {
            return Err(invalid(format!(
                "format: column '{column}' has no format: the query returned no rows"
            )))
        }
        (_, Some(column)) => Some(column_formats.get(column).ok_or_else(|| {
            let returned = column_formats
                .keys()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            invalid(format!(
                "format: column '{column}' is not in the query's columns [{returned}]"
            ))
        })?),
        _ => None,
    };
    match value.kind() {
        ValueKind::None | ValueKind::Undefined => Ok(d3rs::native::NULL_DISPLAY.to_string()),
        ValueKind::String if column.is_none() => {
            Ok(value.as_str().expect("string kind").to_string())
        }
        ValueKind::Number => {
            let n = number(&value).expect("number kind");
            if let Some(slot) = slot {
                return paint_column(locale, slot, sub_unit_specs, n);
            }
            let spec = spec.expect("a spec or a column was checked above");
            if spec.is_empty() {
                return Ok(value.to_string());
            }
            bind::formats::locale::d3_format(locale, &spec, n)
                .map_err(invalid)
        }
        kind => Err(invalid(format!(
            "format: cannot format a {kind} with {}",
            column.map_or_else(
                || format!("{spec:?}"),
                |c| format!("column '{c}'; column= formats numbers only")
            )
        ))),
    }
}

/// `n` printed the way a KPI prints it through `slot`: the sign leads the
/// affixes, and the magnitude word keeps its gap.
fn paint_column(
    locale: &NumberLocale,
    slot: &ResolvedFormat,
    sub_unit_specs: &BTreeMap<String, String>,
    n: f64,
) -> Result<String, Error> {
    let options = PartsOptions {
        sign_in_prefix: true,
        keep_affix_gaps: true,
        sub_unit_specs: Some(sub_unit_specs),
        ..PartsOptions::default()
    };
    let lanes = format_kpi_parts(locale, n, &slot.parts(), &options)
        .map_err(|e| invalid(format!("format: {e}")))?;
    Ok(format!("{}{}{}", lanes.prefix, lanes.number, lanes.measured_suffix))
}

fn environment(
    number_locale: Arc<NumberLocale>,
    column_formats: Arc<BTreeMap<String, ResolvedFormat>>,
    sub_unit_specs: Arc<BTreeMap<String, String>>,
) -> Environment<'static> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Strict);
    env.set_auto_escape_callback(|_| AutoEscape::Html);
    env.set_formatter(|out, state, value| {
        if value.is_none() {
            write!(out, "{NULL_MARK}None")?;
            Ok(())
        } else {
            minijinja::escape_formatter(out, state, value)
        }
    });
    env.set_fuel(Some(FUEL));
    env.add_filter(
        "format",
        move |value: Value, spec: Option<String>, kwargs: Kwargs| {
            format_filter(&number_locale, &column_formats, &sub_unit_specs, value, spec, kwargs)
        },
    );
    env
}

/// One distinct `color_for(value, column)` call a template made, and the color it returned.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorFor {
    pub column: Option<String>,
    pub value: String,
    pub color: String,
}

/// A template's output and its `color_for` calls, in the order it first made each.
pub struct Rendered {
    pub svg: String,
    pub color_for: Vec<ColorFor>,
    /// The `<defs>` of every pattern `pattern_for` handed out.
    pub defs: Option<scene::Node>,
}

/// Why a template render failed: its output outgrew the budget left to it (whose accounting belongs to the
/// host: the Python host's is per pass), or anything else, as the reason the chart's error states.
#[derive(Debug)]
pub enum RenderError {
    Budget(String),
    Failed(String),
}

impl From<String> for RenderError {
    fn from(reason: String) -> Self {
        RenderError::Failed(reason)
    }
}

/// Compile-time syntax gate, in the engine that renders the template.
pub fn check_template(source: &str) -> Result<(), String> {
    // Only the syntax is read: no number is printed, so the locale is no one's.
    environment(Arc::new(NumberLocale::en_us()), Arc::default(), Arc::default())
        .template_from_str(source)
        .map(drop)
        .map_err(|e| {
            let line = e
                .line()
                .map(|l| format!(" on line {l}"))
                .unwrap_or_default();
            format!(
                "template syntax error{line}: {}",
                e.detail().unwrap_or("invalid syntax")
            )
        })
}

/// Channel and column-option values must name returned columns. No rows
/// means no columns to check against, and nothing to draw.
fn check_columns(r: &Chart, columns: &[String]) -> Result<(), String> {
    if columns.is_empty() {
        return Ok(());
    }
    let named = r
        .channels
        .iter()
        .map(|(name, value)| (format!("channel '{name}'"), value))
        .chain(
            r.column_options
                .iter()
                .map(|name| (format!("option '{name}'"), &r.options[name])),
        );
    for (label, value) in named {
        let wanted: Vec<&str> = match value {
            Json::Null => continue,
            Json::String(s) => vec![s.as_str()],
            Json::Array(items) => items.iter().filter_map(Json::as_str).collect(),
            other => return Err(format!("{label} must name column(s); {other} is not")),
        };
        if let Some(missing) = wanted
            .iter()
            .find(|column| !columns.iter().any(|c| c == *column))
        {
            let available = columns
                .iter()
                .map(|c| format!("'{c}'"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "{label} names column '{missing}', but the query returned [{available}]"
            ));
        }
    }
    Ok(())
}

/// The chart's `link` for one row: every `{{ channel }}` placeholder replaced
/// by the row's value in the column that channel binds, any other `{{ name }}`
/// by the row's column of that name, then resolved against the host like every
/// other chart link.
fn row_href(
    template: &str,
    channels: &Map<String, Json>,
    row: &Json,
    link_context: Option<&LinkContext>,
) -> Result<String, String> {
    let resolved = bind::links::expand_channels(template, |channel| {
        if !LINK_CHANNELS.contains(&channel) {
            return match row.get(channel) {
                Some(value) => bind::links::js_string(Some(value)).map_err(String::from),
                None => Err(format!("href(): {}", bind::links::unknown_placeholder(channel))),
            };
        }
        let column = match channels.get(channel) {
            Some(Json::String(column)) => column.as_str(),
            Some(Json::Array(_)) => {
                return Err(format!(
                    "href(): link placeholder {{{{ {channel} }}}} names a channel bound to several columns"
                ))
            }
            _ => {
                return Err(format!(
                    "href(): link placeholder {{{{ {channel} }}}} names a channel the chart does not set"
                ))
            }
        };
        bind::links::js_string(row.get(column)).map_err(String::from)
    })?;
    if resolved.contains("{{") {
        return Err(unknown_placeholder("href()", template));
    }
    let resolved = match link_context {
        Some(ctx) => ctx.resolve(&resolved),
        None => resolved,
    };
    bind::links::checked_href(&resolved).map(str::to_string).map_err(|refusal| refusal.to_string())
}

pub fn unknown_placeholder(site: &str, template: &str) -> String {
    format!(
        "{site}: link {template:?} keeps a {{{{ ... }}}} that names no channel or column; a \
         placeholder names a column or one of {}",
        LINK_CHANNELS.join(", ")
    )
}

/// The template's output for one chart: the rows, the helpers and the body box in its context,
/// the output unchecked (the caller checks it against the allowlist).
pub fn render(r: &Chart, job: &Job, book: &measure::shaped::FontBook) -> Result<Rendered, RenderError> {
    let columns: Vec<String> = job
        .rows
        .first()
        .map(|row| row.keys().cloned().collect())
        .unwrap_or_default();
    check_columns(r, &columns)?;
    let budget = job.budget;
    let (width, height) = (job.width, job.height);
    // `text_width()` is a width the template bakes into its own output, so it sums raw advances
    // (the mdsvg measurer), never Vega's shaped ones. Axis numerals are drawn in the numeral
    // slot's face, so digits measure with its features.
    let font_file = book.stack_file(job.family).clone();
    let digit_features = job.numeral_features.to_vec();

    let text_width = Value::from_function(
        move |text: Value, size: Value, rest: Rest<Value>| -> Result<Value, Error> {
            let Some(text) = text.as_str() else {
                return Err(invalid(format!(
                    "text_width(): text must be a string, got {text:?}"
                )));
            };
            let px = number(&size)
                .filter(|s| s.is_finite() && *s > 0.0)
                .ok_or_else(|| {
                    invalid(format!(
                        "text_width(): size must be a positive number, got {size:?}"
                    ))
                })?;
            if rest.len() > 1 {
                return Err(invalid(
                    "text_width() takes text, size and an optional weight",
                ));
            }
            let axis = font_weight(rest.first())?;
            let measurer = font_file.measurer(0, Some(axis));
            let mut width = 0.0;
            let mut rest = text;
            while let Some(first) = rest.chars().next() {
                let is_digit = first.is_ascii_digit();
                let end = rest
                    .find(|c: char| c.is_ascii_digit() != is_digit)
                    .unwrap_or(rest.len());
                let features = if is_digit { &digit_features[..] } else { &[] };
                width += measurer.measure_featured(&rest[..end], px, features).map_err(invalid)?;
                rest = &rest[end..];
            }
            Ok(Value::from(width))
        },
    );

    let label_ink = {
        let canvas = r.canvas.to_string();
        let board_ink = job.board_ink.map(String::from);
        Value::from_function(move |color: Value| -> Result<Value, Error> {
            let color = color_arg("label_ink", &color)?;
            dbt_charts_color::label_ink(color, &canvas, board_ink.as_deref())
                .map(Value::from)
                .map_err(|e| invalid(format!("label_ink(): {e}")))
        })
    };
    let variant = Value::from_function(
        move |color: Value, kind: Option<Value>, rest: Rest<Value>| -> Result<Value, Error> {
            let (Some(kind), true) = (kind, rest.is_empty()) else {
                return Err(invalid("variant() takes a color and a kind"));
            };
            let kind = kind.as_str().ok_or_else(|| {
                invalid(format!("variant(): kind must be a string, got {kind:?}"))
            })?;
            dbt_charts_color::variant(color_arg("variant", &color)?, kind)
                .map(Value::from)
                .map_err(|e| invalid(format!("variant(): {e}")))
        },
    );

    let calls: Arc<Mutex<Vec<ColorFor>>> = Arc::default();
    // Each distinct `(column, value)` a helper colored, with its color, first call first.
    let note = {
        let calls = calls.clone();
        Arc::new(move |column: &Option<String>, value: &str, color: &str| {
            let mut calls = calls.lock().expect("color_for mutex poisoned");
            if !calls.iter().any(|c| c.column == *column && c.value == value) {
                calls.push(ColorFor { column: column.clone(), value: value.to_string(), color: color.to_string() });
            }
        })
    };
    // `color_for` and `pattern_for` share one slot assignment, so a value keeps its slot in both.
    let color_of = {
        let pins = r.category_pins.clone();
        let board = r.board_colors.clone();
        // An unseated value never takes a color a pinned or board-scaled value of a column the chart's rows hold owns,
        // whichever the template asks first; a column the chart does not return costs no palette color.
        let owned: Vec<String> = job.rows.first().into_iter().flat_map(|row| row.keys()).flat_map(|column| [&pins, &board].into_iter().filter_map(move |scale| scale.get(column))).flat_map(|colors| colors.values().map(|hex| hex.to_ascii_lowercase())).collect();
        let palette = r.palette.to_vec();
        let assigned: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        // `patterned`: the pattern tells the series apart, so a slot past the palette's free colors reuses its hues.
        let color_of = move |key: String, column: Option<&String>, patterned: bool| -> Result<(String, Option<usize>), Error> {
            for scale in [&pins, &board] {
                if let Some(hex) = column.and_then(|c| scale.get(c)).and_then(|s| s.get(&key)) {
                    return Ok((hex.clone(), None));
                }
            }
            let mut assigned = assigned.lock().expect("color_for mutex poisoned");
            if let Some(slot) = assigned.iter().position(|(k, _)| *k == key) {
                return Ok((assigned[slot].1.clone(), Some(slot)));
            }
            let slot = assigned.len();
            let taken = |hex: &String| owned.contains(&hex.to_ascii_lowercase()) || assigned.iter().any(|(_, a)| a == hex);
            let free = palette.iter().find(|hex| !taken(hex)).cloned();
            let Some(hex) = free.or_else(|| (patterned && !palette.is_empty()).then(|| palette[slot % palette.len()].clone())) else {
                return Err(invalid(format!(
                    "color_for ran out of palette colors ({}) at value {key:?}; pin the extra \
                 values under style.charts.category_colors",
                    palette.len()
                )));
            };
            assigned.push((key, hex.clone()));
            Ok((hex, Some(slot)))
        };
        Arc::new(color_of)
    };
    let color_for = {
        let color_of = color_of.clone();
        let note = note.clone();
        // A theme that tells series apart by pattern repeats its palette, so a value past its free colors reuses one.
        let patterned = r.pattern.is_some();
        Value::from_function(
            move |value: Value, rest: Rest<Value>| -> Result<Value, Error> {
                if rest.len() > 1 {
                    return Err(invalid("color_for() takes a value and an optional column"));
                }
                let column = column_arg("color_for", rest.first())?;
                let value = py_str(&value);
                let (color, _) = color_of(value.clone(), column.as_ref(), patterned)?;
                note(&column, &value, &color);
                Ok(Value::from(color))
            },
        )
    };

    // A plan is not `Send`, so each call paints with a plan of its own (a tile's id depends only on its inputs) and records
    // what it asked for; one plan replays the requests after the render to define every tile once.
    let plan_of = {
        let (id, pattern, canvas) = (job.scope.to_string(), r.pattern.cloned(), r.canvas.to_string());
        move || PatternPlan::new(&id, pattern.clone(), &canvas).map_err(|e| format!("pattern_for(): {e}"))
    };
    let requests: Arc<Mutex<Vec<(usize, usize, String)>>> = Arc::default();
    let pattern_for = {
        let (plan_of, requests, note) = (plan_of.clone(), requests.clone(), note.clone());
        let patterned = r.pattern.is_some();
        Value::from_function(
            move |value: Value, rest: Rest<Value>, kwargs: Kwargs| -> Result<Value, Error> {
                if rest.len() > 1 {
                    return Err(invalid("pattern_for() takes a value, an optional column and of="));
                }
                let column = column_arg("pattern_for", rest.first())?;
                let of: Option<usize> = kwargs.get("of")?;
                kwargs.assert_all_used()?;
                let value = py_str(&value);
                let (color, slot) = color_of(value.clone(), column.as_ref(), patterned)?;
                note(&column, &value, &color);
                // A pinned value keeps its pinned color, as `color_for` paints it.
                let (true, Some(slot)) = (patterned, slot) else { return Ok(Value::from(color)) };
                let of = of.ok_or_else(|| invalid("pattern_for(): this theme tells series apart by pattern; pass of=<the number of series>"))?;
                if slot >= of {
                    return Err(invalid(format!("pattern_for(): {value:?} is series {} of of={of}", slot + 1)));
                }
                let paint = plan_of().map_err(invalid)?.category(None, slot, slot, of, &color).map_err(invalid)?;
                requests.lock().expect("pattern_for mutex poisoned").push((slot, of, color));
                Ok(Value::from(paint.for_mark(f64::INFINITY, "none", 0.0).fill))
            },
        )
    };

    let href_fn = {
        let link = r.link.map(str::to_string);
        let channels = r.channels.clone();
        let link_context = job.link_context.cloned();
        Value::from_function(move |row: Value| -> Result<Value, Error> {
            let Some(template) = link.as_deref() else {
                return Err(invalid(
                    "href(): this chart has no link; set `link:` on the chart",
                ));
            };
            if row.kind() != ValueKind::Map {
                return Err(invalid(format!(
                    "href(): row must be a row mapping, got {row:?}"
                )));
            }
            let row: Json = serde_json::to_value(&row).map_err(|e| invalid(e.to_string()))?;
            row_href(template, &channels, &row, link_context.as_ref())
                .map(Value::from)
                .map_err(invalid)
        })
    };

    let abort: Arc<Mutex<Option<String>>> = Arc::default();
    let raise_error = {
        let abort = abort.clone();
        Value::from_function(move |message: Value| -> Result<Value, Error> {
            let message = py_str(&message);
            *abort.lock().expect("raise_error mutex poisoned") = Some(message.clone());
            Err(invalid(message))
        })
    };

    static UID: OnceLock<Regex> = OnceLock::new();
    let uid = UID
        .get_or_init(|| Regex::new(r"[^A-Za-z0-9_-]").expect("static regex"))
        .replace_all(r.id, "-");
    let ctx = context! {
        rows => Value::from_serialize(job.rows),
        columns => columns,
        channels => Value::from_serialize(r.channels),
        options => Value::from_serialize(r.options),
        width => width,
        height => height,
        uid => format!("custom-{uid}"),
        style => Value::from_serialize(r.style),
        variables => Value::from_serialize(job.variables),
        math => math_namespace(),
        d3 => crate::d3::d3_namespace(job.context),
        text_width => text_width,
        color_for => color_for,
        pattern_for => pattern_for,
        label_ink => label_ink,
        variant => variant,
        href => href_fn,
        raise_error => raise_error,
    };
    let env = environment(
        job.context.number_locale.clone(),
        Arc::new(r.column_formats.clone()),
        Arc::new(job.sub_unit_specs.clone()),
    );
    let mut out = CappedOutput {
        buf: Vec::new(),
        cap: usize::try_from(budget).unwrap_or(usize::MAX),
        exceeded: false,
    };
    let template = env
        .template_from_str(r.template_source)
        .map_err(|e| template_error(r, &abort, &e))?;
    // A per-row link is drawn only where the template calls `href`: a
    // template that never names it (a comment does not count) would drop
    // the link quietly. Read off the parsed template, so a spaced or
    // aliased call counts and a query with no rows still renders.
    if r.link.is_some_and(|l| l.contains("{{"))
        && !template.undeclared_variables(true).contains("href")
    {
        return Err("link names a channel, but the template never calls href(row)".to_string().into());
    }
    let result = template.render_captured_to(ctx, &mut out).map(drop);
    match result {
        Ok(_) => {
            let svg = String::from_utf8(out.buf).map_err(|e| format!("template output is not UTF-8: {e}"))?;
            let color_for = calls.lock().expect("color_for mutex poisoned").clone();
            let plan = plan_of()?;
            for (slot, of, color) in requests.lock().expect("pattern_for mutex poisoned").iter() {
                plan.category(None, *slot, *slot, *of, color)?;
            }
            let defs = plan.finish(true).map_err(|e| e.message().unwrap_or_else(|_| e.code.to_string()))?;
            Ok(Rendered { svg, color_for, defs })
        }
        Err(_) if out.exceeded => Err(RenderError::Budget(format!(
            "template output exceeded the {budget} bytes left of the board's \
             execution.max_template_output_bytes; draw less, or raise it in dbt_charts.yml"
        ))),
        Err(e) => Err(template_error(r, &abort, &e).into()),
    }
}

/// The template's output sink: refuses the write that would cross the
/// budget, so the render stops there instead of holding the whole string.
struct CappedOutput {
    buf: Vec<u8>,
    cap: usize,
    exceeded: bool,
}

impl std::io::Write for CappedOutput {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() + bytes.len() > self.cap {
            self.exceeded = true;
            return Err(std::io::Error::other("template output budget exceeded"));
        }
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The chart's reason for a failed render: `raise_error()`'s own message, the
/// instruction budget, or the engine's error with the template line.
fn template_error(r: &Chart, abort: &Mutex<Option<String>>, error: &Error) -> String {
    if let Some(message) = abort.lock().expect("raise_error mutex poisoned").take() {
        return message;
    }
    if error.kind() == ErrorKind::OutOfFuel {
        return format!("template exceeded the engine's instruction budget ({FUEL} operations)");
    }
    let line = error
        .line()
        .map(|l| format!(", line {l}"))
        .unwrap_or_default();
    format!(
        "{}: {} (template {}{line})",
        error.kind(),
        error.detail().unwrap_or(""),
        r.template_name
    )
}
