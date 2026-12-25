//! A support table's data law: which rows it prints, each row's per-x values, the bare numerals
//! it spells them in, and the guards its data must pass. Layout measures and draws what this
//! resolves (`layout::plot::support_table`); no pixel is decided here.

use crate::context::Context;
use crate::constants::SUPPORT_TABLE_MAX_X_TICKS;
use crate::formats::{authored_over, column_format, inferred_number_format, resolve_format_parts, sub_unit_spec_for_value, AuthoredFormat, Formats, Kind, ResolvedFormat, Tiers};
use board_model::chart::support_table::{SupportTableEntry as Authored, SupportTableSpec};
use model_core::Tri;
use crate::style::set;
use indexmap::IndexMap;
use crate::rows::{last_y_ascending_order, row_str, x_ranked_rows};
use diagnostic::{codes, diag, Diagnostic};
use pyrepr::py_str_repr;
use board_model::primitives::LinkOpen;
use board_model::style::table::SupportTablePosition;
use board_model::rule::Auto;
use model_core::Engine;
use crate::bound::{Key, Scale, ScaleKind, Series, SeriesKey};
use crate::families::cartesian::Prelude;
use crate::kpi::declared_column_format;
use crate::style::axis::{AxisLadder, AxisName};
use board_model::board::Board;
use board_model::facet::Color;
use board_model::style::font::NamedFont;
use board_model::style::table::SupportTableStyle;
use board_model::ids::QueryId;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// One `support_table` entry as the payload spells it. A `by_measure: true`
/// `per_series` entry is one row reading that column directly, headed by its
/// `label` or the raw column name: exactly a `source` entry, so it
/// deserializes into one (`SupportTableEntry::from`).
#[derive(Deserialize)]
struct RawSupportTableEntry {
    source: Option<String>,
    aggregate: Option<String>,
    #[serde(default)]
    format: Option<ResolvedFormat>,
    label: Option<String>,
    per_series: Option<String>,
    #[serde(default)]
    by_measure: bool,
    /// The column a `percent:` entry reads: a `source` entry whose values
    /// print as a share of the first stage's.
    percent: Option<String>,
    /// The column a `change_of_previous:` entry reads: blank on stage rows, the step rate on ribbon rows.
    change_of_previous: Option<String>,
    #[serde(default)]
    ink: Option<String>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(from = "RawSupportTableEntry")]
pub struct SupportTableEntry {
    pub source: Option<String>,
    pub aggregate: Option<String>,
    /// `None` when the engine's resolve-time bake left the format unset (it
    /// bakes one only when `entry.source == y_field`) — render unformatted in
    /// that case.
    pub format: Option<ResolvedFormat>,
    pub label: Option<String>,
    /// Presence signals a `per_series:` entry — the source column each
    /// expanded series row sums (`build_rows_composed`'s per_series branch).
    pub per_series: Option<String>,
    /// A `per_series` entry that reads one column per row: it names no series
    /// yet still retires the series legend.
    pub by_measure: bool,
    /// A funnel's `percent:` entry: `source` names the column, and each stage
    /// prints as a share of the first stage's value.
    pub percent: bool,
    /// A funnel's `change_of_previous:` entry: `source` names the column, its stage rows stay
    /// blank and each ribbon row prints the change over the stage above.
    pub change_of_previous: bool,
    /// The header's ink when it names the layered series its column reads
    /// (resolve bakes it with the legend hidden); `None` keeps the style's label ink.
    pub ink: Option<String>,
}

impl SupportTableEntry {
    /// Whether the entry's rows or column headers name the chart's series.
    fn names_series(&self) -> bool {
        self.per_series.is_some() || self.by_measure
    }
}

impl From<RawSupportTableEntry> for SupportTableEntry {
    fn from(raw: RawSupportTableEntry) -> Self {
        if let Some(column) = raw.percent.as_ref().or(raw.change_of_previous.as_ref()) {
            return SupportTableEntry {
                source: Some(column.clone()),
                aggregate: None,
                format: raw.format,
                label: raw.label,
                per_series: None,
                by_measure: false,
                percent: raw.percent.is_some(),
                change_of_previous: raw.change_of_previous.is_some(),
                ink: raw.ink,
            };
        }
        match raw.per_series {
            Some(column) if raw.by_measure => SupportTableEntry {
                label: Some(raw.label.unwrap_or_else(|| column.clone())),
                source: Some(column),
                aggregate: raw.aggregate,
                format: raw.format,
                per_series: None,
                by_measure: true,
                percent: false,
                change_of_previous: false,
                ink: raw.ink,
            },
            per_series => SupportTableEntry {
                source: raw.source,
                aggregate: raw.aggregate,
                format: raw.format,
                label: raw.label,
                per_series,
                by_measure: false,
                percent: false,
                change_of_previous: false,
                ink: raw.ink,
            },
        }
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
pub struct SupportTableConfig {
    pub entries: Vec<SupportTableEntry>,
    #[serde(skip)]
    fold: Option<StripFold>,
}

/// A wide chart's strip reads the rows as queried, one per x, and paints each
/// cell once per measure: the fold hands the strip's text layer one datum per
/// measure per row, each carrying the same cell value.
#[derive(Debug, Clone, PartialEq)]
struct StripFold {
    rows: Vec<serde_json::Map<String, Value>>,
    measures: usize,
}

impl SupportTableConfig {
    /// A config of `entries` over the rows as queried.
    pub fn new(entries: Vec<SupportTableEntry>) -> Self {
        SupportTableConfig { entries, fold: None }
    }

    /// Whether a `per_series` entry of either kind is present: the engine
    /// retires the series legend then, as the strip's rows or column headers
    /// stand for it.
    pub fn retires_series_legend(&self) -> bool {
        self.entries.iter().any(SupportTableEntry::names_series)
    }

    /// The rows the strip reads: as queried on a wide chart, else `rows`.
    pub fn source_rows<'a>(&'a self, rows: &'a [serde_json::Map<String, Value>]) -> &'a [serde_json::Map<String, Value>] {
        self.fold.as_ref().map_or(rows, |fold| fold.rows.as_slice())
    }

    /// How many times a cell paints: once per measure on a wide chart.
    pub fn cell_copies(&self) -> usize {
        self.fold.as_ref().map_or(1, |fold| fold.measures)
    }

    pub fn folded_from(mut self, rows: &[serde_json::Map<String, Value>], measures: usize) -> Self {
        if measures > 0 {
            self.fold = Some(StripFold { rows: rows.to_vec(), measures });
        }
        self
    }
}


/// Parse `resolved.support_table` (already `Option<Value>` on the family
/// payload) into a `SupportTableConfig`.
pub fn parse_config(value: &Value, family: &str) -> Result<SupportTableConfig, String> {
    let config: SupportTableConfig = Deserialize::deserialize(value)
        .map_err(|e| format!("{family}: support_table payload: {e}"))?;
    if config.entries.iter().any(|e| e.aggregate.is_none() && e.source.is_none() && e.per_series.is_none())
    {
        return Err(format!(
            "{family}: support_table entry with neither source, aggregate, nor per_series"
        ));
    }
    Ok(config)
}


/// Total visual rows a config expands to (the row-accounting loop of
/// `support_table_strip_height`): a
/// `per_series:` entry expands to `series_count` rows (one per series);
/// every other entry (a `by_measure` one included) is one row.
/// `series_count` is the parent chart's color-domain size, required (>0) whenever a per_series entry is present; defaulting it to 1 would
/// silently under-size the strip.
pub fn visual_row_count(config: &SupportTableConfig, series_count: usize) -> Result<usize, String> {
    let mut n = 0usize;
    for e in &config.entries {
        if e.per_series.is_some() {
            if series_count == 0 {
                return Err(
                    "support_table: a `per_series:` entry needs the parent chart's \
                     color-domain size (series_count) > 0 — defaulting to 1 would \
                     silently under-size the strip and the expanded rows would render \
                     below the reserved padding"
                        .to_string(),
                );
            }
            n += series_count;
        } else {
            n += 1;
        }
    }
    Ok(n)
}


/// A resolved cell value before formatting — a bare source column can hold
/// text (the engine paints it verbatim: Vega renders
/// them as labels), while an aggregate always reduces to a number.
#[derive(Clone, Debug, PartialEq)]
pub enum CellValue {
    Num(f64),
    Text(String),
}

/// A JSON number as-is, a bool as 0 or 1. A string is text whatever it reads
/// like, so `None`: the caller can tell "no value" (skip) from "value that
/// failed to coerce" (error).
fn coerce_numeric(v: &Value) -> Option<f64> {
    match v {
        Value::Number(_) => v.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// Resolve one entry's per-x-domain values from the query rows.
///
/// `source` entries read the field directly (one row per x — `build_rows`
/// checks the ambiguous-aggregation guard once for the whole config before
/// calling this). A JSON number renders numeric; anything else (a string,
/// bool, etc.) paints verbatim via `row_str` — with `format_spec is None`
/// (`isValid(v) && (!isNumber(v) || isFinite(v)) ? datum.<col> : '-'` —
/// Vega-Lite's `isNumber` is a `typeof` test, so a numeric-looking *string*
/// like `"007"` or `"1e3"` is never parsed, only a real JSON number is).
///
/// `aggregate` entries group by `x_field` and reduce with the named op.
/// `count`/`count_distinct` count matching rows/distinct raw values directly
/// (any type, including non-numeric and null) — mirroring Vega-Lite's
/// `count`/`distinct` aggregate ops, which never filter on value type. Every
/// other op requires every matching non-null value to coerce to a number —
/// the engine deliberately lets `float()` raise for a
/// non-numeric source under a numeric aggregate ("a query authoring error…
/// should surface as ValueError, not silently produce wrong dx"); this
/// mirrors that with a named `Err` rather than silently reducing over the
/// numeric subset.
fn entry_values(
    entry: &SupportTableEntry,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
) -> Result<Vec<Option<CellValue>>, Diagnostic> {
    let field = entry
        .source
        .as_deref()
        .ok_or_else(|| "support_table: aggregate entry missing source".to_string())?;
    if let Some(op) = &entry.aggregate {
        let mut out = Vec::with_capacity(domain.len());
        for x in domain {
            let matching: Vec<&serde_json::Map<String, Value>> = rows
                .iter()
                .filter(|row| row.get(x_field).map(value_to_key) == Some(x.clone()))
                .collect();
            let value = match op.as_str() {
                "count" => matching.len() as f64,
                "count_distinct" => {
                    let mut seen: HashSet<String> = HashSet::new();
                    for row in &matching {
                        if let Some(v) = row.get(field) {
                            if !v.is_null() {
                                seen.insert(value_to_key(v));
                            }
                        }
                    }
                    seen.len() as f64
                }
                _ => {
                    let mut vals = Vec::with_capacity(matching.len());
                    for row in &matching {
                        let Some(raw) = row.get(field) else { continue };
                        if raw.is_null() {
                            continue;
                        }
                        vals.push(coerce_numeric(raw).ok_or_else(|| {
                            format!(
                                "support_table: aggregate={op:?} on source {field:?}: \
                                 non-numeric value {raw:?} at x={x:?} — a numeric \
                                 aggregate over a non-numeric column is a query \
                                 authoring error"
                            )
                        })?);
                    }
                    match reduce(op, &vals)? {
                        Some(v) => v,
                        None => {
                            out.push(None);
                            continue;
                        }
                    }
                }
            };
            out.push(Some(CellValue::Num(value)));
        }
        Ok(out)
    } else {
        // source entry: exactly one row per x (cardinality checked once by
        // `build_rows` before any entry is resolved).
        let mut by_x: std::collections::HashMap<String, CellValue> = std::collections::HashMap::new();
        // A baked number format over a source holding
        // anything but a number (a boolean included) paints `NaN`, so the engine raises.
        if let Some(format) = &entry.format {
            let non_numeric = rows.iter().filter_map(|row| row.get(field)).find(|raw| !raw.is_null() && !raw.is_number());
            if let Some(value) = non_numeric {
                return Err(Diagnostic::new(
                    &codes::ERR_SUPPORT_TABLE_FORMAT_NOT_NUMERIC,
                    [("format_spec", Value::from(format.spec.as_str())), ("source", Value::from(field)), ("value", value.clone())],
                ));
            }
        }
        for row in rows {
            let Some(x) = row.get(x_field) else { continue };
            let Some(raw) = row.get(field) else { continue };
            if raw.is_null() {
                continue;
            }
            let cell = match raw {
                // A real JSON number renders numeric — never a numeric-looking
                // *string* (`"007"`, `"1e3"`): Vega-Lite's `isNumber` is a
                // `typeof` test, so the engine never parses one either.
                // `as_f64` is total here (`arbitrary_precision` is off, so
                // every `Value::Number` converts); a non-finite value is
                // already handled at `format_cell`.
                Value::Number(n) => CellValue::Num(
                    n.as_f64().expect("Value::Number::as_f64 is total without arbitrary_precision"),
                ),
                // No baked format: paint verbatim (`format_spec is None`) — a string is
                // *valid* and painted as-is, never coerced or dashed. A baked
                // format over a non-number raised above.
                _ => CellValue::Text(row_str(row, field)),
            };
            by_x.insert(value_to_key(x), cell);
        }
        let values: Vec<Option<CellValue>> = domain.iter().map(|x| by_x.get(x).cloned()).collect();
        if entry.percent {
            return share_of_first(values, field);
        }
        Ok(values)
    }
}

/// A `percent:` column: each stage's value over the first stage's.
fn share_of_first(values: Vec<Option<CellValue>>, field: &str) -> Result<Vec<Option<CellValue>>, Diagnostic> {
    let first = match values.first() {
        Some(Some(CellValue::Num(n))) if n.is_finite() && *n != 0.0 => *n,
        _ => {
            return Err(format!("support_table: percent: {field:?} needs a nonzero number in the first stage").into());
        }
    };
    Ok(values
        .into_iter()
        .map(|v| match v {
            Some(CellValue::Num(n)) => Some(CellValue::Num(n / first)),
            other => other,
        })
        .collect())
}

/// The change from each stage to the next, one value per pair, for the ribbon rows of
/// a funnel's table: in the column's own units, over the stage it leaves on a
/// `change_of_previous:` column, and on a `percent:` column (whose stages are already shares
/// of the first) the difference of the two shares, which adds up down the column.
/// A pair with a missing or non-numeric stage has none.
fn ribbon_changes(entry: &SupportTableEntry, stages: &[Option<CellValue>]) -> Result<Vec<Option<CellValue>>, Diagnostic> {
    stages
        .windows(2)
        .map(|pair| match (&pair[0], &pair[1]) {
            (Some(CellValue::Num(from)), Some(CellValue::Num(to))) if from.is_finite() && to.is_finite() => {
                if !entry.change_of_previous {
                    return Ok(Some(CellValue::Num(to - from)));
                }
                if *from == 0.0 {
                    return Err(format!(
                        "support_table: change_of_previous: a stage of {:?} follows a stage of 0, so its change has no rate",
                        entry.source.as_deref().unwrap_or_default()
                    )
                    .into());
                }
                Ok(Some(CellValue::Num((to - from) / from)))
            }
            _ => Ok(None),
        })
        .collect()
}

/// Display key for a domain-grouping value — mirrors `row_str`
/// (`common.rs`) exactly, so a `NULL` bucket in the query rows lands on the
/// same domain entry the caller built its `domain` from (both render a
/// `Value::Null` as `""`, never `"null"`).
fn value_to_key(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// One series' per-x SUM of a `per_series:` entry's source column — mirrors
/// the VL transform emitted for a normal-mode entry
/// (`aggregate: [{op: sum, field, as}], groupby: [x_field, color_field]`
/// plus a per-series filter) and the
/// width-measurement pool drawn from:
/// skips a row whose x, color, or raw value is null, and
/// requires every remaining matching value to coerce numeric (a
/// `per_series:` column is expected to always be numeric — mirrors
/// `entry_values`'s aggregate-path refusal on a non-numeric source).
fn per_series_values(
    per_series_field: &str,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
    color_field: &str,
    series_value: &str,
) -> Result<Vec<Option<CellValue>>, String> {
    let mut out = Vec::with_capacity(domain.len());
    for x in domain {
        let mut sum = 0.0_f64;
        let mut any = false;
        for row in rows {
            let Some(rx) = row.get(x_field) else { continue };
            if value_to_key(rx) != *x {
                continue;
            }
            let Some(rc) = row.get(color_field) else { continue };
            if rc.is_null() || value_to_key(rc) != series_value {
                continue;
            }
            let Some(raw) = row.get(per_series_field) else { continue };
            if raw.is_null() {
                continue;
            }
            let v = coerce_numeric(raw).ok_or_else(|| {
                format!(
                    "support_table: per_series={per_series_field:?}: non-numeric value \
                     {raw:?} at x={x:?}, series={series_value:?} — a per_series column is \
                     expected to always be numeric"
                )
            })?;
            sum += v;
            any = true;
        }
        out.push(if any { Some(CellValue::Num(sum)) } else { None });
    }
    Ok(out)
}

fn reduce(op: &str, vals: &[f64]) -> Result<Option<f64>, String> {
    if vals.is_empty() {
        return Ok(None);
    }
    Ok(Some(match op {
        "sum" => vals.iter().sum(),
        "avg" => vals.iter().sum::<f64>() / vals.len() as f64,
        "min" => vals.iter().cloned().fold(f64::INFINITY, f64::min),
        "max" => vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        "median" => {
            let mut sorted = vals.to_vec();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mid = sorted.len() / 2;
            if sorted.len().is_multiple_of(2) {
                (sorted[mid - 1] + sorted[mid]) / 2.0
            } else {
                sorted[mid]
            }
        }
        other => return Err(format!("support_table: unsupported aggregate op {other:?}")),
    }))
}

// ── Bare numerals (unit notation rule 3) ─────────────────────────────────

/// How one strip row spells its numbers: digits alone, whatever the format, with the unit its
/// cells leave out kept in `unit` for the row label to name (`Pipeline, $K`). An `s`-type (SI)
/// format is COMPOSED: the row divides by one shared magnitude and formats through a rebuilt
/// fixed-point spec, its decimals and unit shared by every cell as in a table column. A row with
/// no tier at all prints every integer digit of its values and names no tier, so no cell ever
/// carries a magnitude letter the label does not name.
#[derive(Debug, Clone, PartialEq)]
pub struct StripNumerals {
    pub digit_spec: String,
    /// The locale's percent sign, which a `%`-type spec's cells drop.
    percent: String,
    /// What a non-negative composed cell leads with when the spec asks for a sign
    /// (`+` or a space); a negative one leads with the locale's minus instead.
    plus: String,
    /// A composed row's shared tier and places (`set_value_places`): each cell prints them where they are digits of
    /// its raw value (`real_places`: `9.51 10.19`, `9.0` for 9,000); `None` for any other row.
    grid: Option<(i32, u32)>,
    /// A shared percent row's format, each cell at [`ResolvedFormat::at_value`]'s places.
    shared: Option<ResolvedFormat>,
    /// A row that names no tier: each cell keeps every integer digit (a rounded `951,000` would
    /// read as exact) and prints the row's places (`set_value_places`) where its raw value carries them (`real_places`).
    exact: Option<u32>,
    /// The decimal places the column records, which `grid` and `exact` cells keep their zeros to.
    written: u32,
    /// The figures `grid` and `exact` places are decided at, so [`Self::for_row`] can decide them again.
    figures: usize,
    /// The pieces of the unit, in reading order (`$`, `K`), so a label that names some of them is
    /// given only the rest.
    unit: Vec<String>,
    /// The row holds more than one value: a lone value is its whole set and prints as its format does.
    set: bool,
}

impl StripNumerals {
    /// The numerals of a row of `values` formatted by `resolved`.
    pub fn for_values(context: &Context, values: &[f64], format: &ResolvedFormat) -> Result<StripNumerals, String> {
        let resolved = format.spec.as_str();
        let parts = d3rs::format::parse_parts(resolved).map_err(|e| format!("support_table: format {resolved:?}: {e}"))?;
        let currency = if parts.symbol { vec![currency_lead(context)] } else { Vec::new() };
        if parts.type_ != 's' {
            let shared = format.shared_percent(values).map_err(|e| e.to_string())?;
            let spec = if parts.symbol { d3rs::format::without_symbol(&shared.spec)? } else { shared.spec.clone() };
            let percent = if parts.type_ == '%' { context.number_locale.locale.percent.clone() } else { String::new() };
            let unit = currency.into_iter().chain((!percent.is_empty()).then(|| percent.clone())).collect();
            let shared = shared.places_shared.is_some().then_some(shared);
            return Ok(StripNumerals { digit_spec: spec, percent, plus: String::new(), grid: None, shared, exact: None, written: format.written, figures: 0, unit, set: values.len() > 1 });
        }
        let sign = if parts.sign == '-' { String::new() } else { parts.sign.to_string() };
        let significant = parts.precision.unwrap_or(6).max(1);
        let voters: Vec<f64> = values.iter().copied().filter(|v| *v != 0.0 && v.is_finite()).collect();
        let full_digits = || StripNumerals {
            digit_spec: format!("{sign},~f"),
            percent: String::new(),
            plus: String::new(),
            grid: None,
            shared: None,
            exact: Some(row_places(values, 1.0, significant)),
            written: format.written,
            figures: significant,
            unit: currency.clone(),
            set: values.len() > 1,
        };
        // The letter most of the row's values fall in: none keeps its digits.
        let Some(majority) = d3rs::numeral_scale::majority_letter(&voters) else {
            return Ok(full_digits());
        };
        let plus = if matches!(parts.sign, '+' | ' ') { parts.sign.to_string() } else { String::new() };
        let unit = currency.into_iter().chain([crate::formats::suffix_at_register(&context.number_locale, majority, crate::formats::Notation::Analytic)?]).collect();
        Ok(StripNumerals { digit_spec: ",f".to_string(), percent: String::new(), plus, grid: Some((majority, row_places(&voters, 10f64.powi(majority), significant))), shared: None, exact: None, written: format.written, figures: significant, unit, set: values.len() > 1 })
    }

    /// These numerals for one row of the entry's `values`: the entry keeps one tier and unit, and each row is its own
    /// set, sharing its own deepest value's places (a `per_series` row is not lent another series' places).
    pub fn for_row(&self, values: &[f64]) -> StripNumerals {
        StripNumerals { grid: self.grid.map(|(tier, _)| (tier, row_places(values, 10f64.powi(tier), self.figures))), exact: self.exact.map(|_| row_places(values, 1.0, self.figures)), set: values.len() > 1, ..self.clone() }
    }

    /// The step a stray of a composed or exact row prints as the bound of ([`d3rs::numeral_scale::stray_step`]).
    fn stray_step(&self, v: f64) -> Result<Option<f64>, String> {
        Ok(match (self.grid, self.exact, &self.shared) {
            (Some((tier, places)), _, _) => d3rs::numeral_scale::stray_step(v, tier, places),
            (None, Some(places), _) => d3rs::numeral_scale::stray_step(v, 0, places),
            (None, None, Some(shared)) => return shared.stray_step(v),
            _ => None,
        })
    }

    /// The unit around `self`'s own: an authored `prefix` leads it and a `suffix` trails it.
    pub fn wrap_unit(&mut self, prefix: &str, suffix: &str) {
        self.unit.insert(0, prefix.trim().to_string());
        self.unit.push(suffix.trim().to_string());
    }

    /// What `label` is missing of this row's unit, as the `, K` its row label is given
    /// (`Total $` is given `, K`): empty when the label names the whole unit.
    pub fn unit_suffix(&self, label: &str) -> String {
        let words: Vec<&str> = label.split(|c: char| !c.is_alphanumeric()).collect();
        let names = |piece: &str| {
            let piece = piece.trim();
            if piece.chars().all(char::is_alphanumeric) {
                words.contains(&piece)
            } else {
                label.contains(piece)
            }
        };
        // A code and a tier read apart (`EUR K`); a symbol hugs what follows (`$K`).
        let missing = self.unit.iter().filter(|piece| !piece.is_empty() && !names(piece)).fold(String::new(), |mut joined, piece| {
            if joined.ends_with(char::is_alphabetic) && piece.starts_with(char::is_alphabetic) {
                joined.push(' ');
            }
            joined.push_str(piece);
            joined
        });
        if missing.is_empty() {
            missing
        } else {
            format!(", {missing}")
        }
    }

    /// `label` with its [`Self::unit_suffix`].
    pub fn labeled(&self, label: &str) -> String {
        format!("{label}{}", self.unit_suffix(label))
    }

    /// The text one cell paints: digits alone, a stray as the bound of the row's smallest step (`stray_step`), its sign
    /// kept (`<+1`, `>−1`), and never a bare zero for a nonzero value of a set (`bounded`).
    pub fn cell_text(&self, context: &Context, v: f64) -> Result<String, String> {
        match self.stray_step(v)? {
            Some(step) => Ok(d3rs::numeral_scale::bound(v, &self.digits(context, step)?)),
            None if self.set => d3rs::numeral_scale::bounded(v, |v| self.digits(context, v)),
            None => self.digits(context, v),
        }
    }

    fn digits(&self, context: &Context, v: f64) -> Result<String, String> {
        let wrong = |e: String| format!("support_table: format {:?}: {e}", self.digit_spec);
        let text = if let Some(places) = self.exact {
            let spec = self.digit_spec.replacen("~f", &format!(".{}f", if v == 0.0 { 0 } else { d3rs::numeral_scale::real_places(v, 0, places, self.written) }), 1);
            crate::formats::locale::d3_format(&context.number_locale, &spec, v).map_err(wrong)?
        } else if let Some((tier, places)) = self.grid {
            let scaled = v.abs() / 10f64.powi(tier);
            // A zero has no digits to be real: it prints bare.
            let spec = format!(",.{}f", if v == 0.0 { 0 } else { d3rs::numeral_scale::real_places(v, tier, places, self.written) });
            let digits = crate::formats::locale::d3_format(&context.number_locale, &spec, scaled).map_err(wrong)?;
            format!("{}{digits}", if v < 0.0 { context.number_locale.locale.minus.as_str() } else { self.plus.as_str() })
        } else if let Some(shared) = &self.shared {
            let own = shared.at_value(v).map_err(|e| e.to_string())?.spec;
            let own = if d3rs::format::parse_parts(&own)?.symbol { d3rs::format::without_symbol(&own)? } else { own };
            crate::formats::locale::d3_format(&context.number_locale, &own, v).map_err(wrong)?
        } else {
            crate::formats::locale::d3_format(&context.number_locale, &self.digit_spec, v).map_err(wrong)?
        };
        Ok(if self.percent.is_empty() { text } else { text.replacen(self.percent.as_str(), "", 1) })
    }
}

/// The places a row of `values` in `unit`s shares (`set_value_places`).
fn row_places(values: &[f64], unit: f64, figures: usize) -> u32 {
    let scaled: Vec<f64> = values.iter().filter(|v| v.is_finite()).map(|v| v.abs() / unit).collect();
    d3rs::numeral_scale::set_value_places(&scaled, figures)
}

/// The currency symbol a row's unit names: the board's own.
fn currency_lead(context: &Context) -> String {
    let locale = &context.number_locale;
    let (lead, trail) = locale.composed_currency("$", false);
    if lead.is_empty() && trail.is_empty() {
        locale.locale.currency[0].clone()
    } else {
        lead
    }
}

pub fn format_cell(context: &Context, v: Option<&CellValue>, spec: Option<&str>) -> Result<String, String> {
    match (v, spec) {
        (None, _) => Ok("-".to_string()),
        (Some(CellValue::Num(v)), _) if !v.is_finite() => Ok("-".to_string()),
        // No baked format (the engine only bakes one when entry.source ==
        // y_field) — render the plain number.
        (Some(CellValue::Num(v)), None) => Ok(d3rs::js_math::js_number_string(*v)),
        (Some(CellValue::Num(v)), Some(spec)) => {
            crate::formats::locale::d3_format(&context.number_locale, spec, *v).map_err(|e| format!("support_table: format {spec:?}: {e}"))
        }
        // Bare source column holding a string: painted verbatim
        // (`format_spec is None`).
        (Some(CellValue::Text(s)), _) => Ok(s.clone()),
    }
}


/// One entry's cells per visual line — a strip row or a column block column —
/// and the bare numerals its whole block shares. `lines` holds one
/// value list per series for a normal `per_series:` entry and exactly one
/// otherwise; `nums` pools every line's numbers, the input the
/// per-ENTRY `entry_values` and the entry numerals see, never one decision per line.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryLines {
    pub spec: Option<String>,
    pub lines: Vec<Vec<Option<CellValue>>>,
    pub numerals: Option<StripNumerals>,
    pub nums: Vec<f64>,
    /// The change between consecutive stages of a funnel's table, empty unless
    /// the caller asked for ribbon rows and the entry reads a plain column.
    pub ribbons: Vec<Option<CellValue>>,
}

/// Resolve one entry against the query rows. A `per_series:` entry needs the
/// chart's color field and series list, refused by name otherwise (the engine's
/// own guard, `attach_support_table`, :1910-1921).
#[allow(clippy::too_many_arguments)]
pub fn entry_lines(context: &Context,
    entry: &SupportTableEntry,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
    color_field: Option<&str>,
    series_order: &[String],
    ribbon_rows: bool,
) -> Result<EntryLines, Diagnostic> {
    let spec = entry.format.as_ref().map(|f| f.spec.as_str());
    let lines: Vec<Vec<Option<CellValue>>> = if let Some(per_series_field) = &entry.per_series {
        let Some(cfield) = color_field else {
            return Err(
                "support_table: a `per_series:` entry requires the chart to carry a \
                 color encoding"
                    .to_string().into(),
            );
        };
        if series_order.is_empty() {
            return Err(
                "support_table: a `per_series:` entry requires series_order — the \
                 parent chart's color-domain series list"
                    .to_string().into(),
            );
        }
        // One SUM(per_series) grouped by (x, color) per series, filtered
        // to that series.
        series_order
            .iter()
            .map(|s| per_series_values(per_series_field, rows, x_field, domain, cfield, s))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![entry_values(entry, rows, x_field, domain)?]
    };
    if entry.change_of_previous && !ribbon_rows {
        return Err(format!("support_table: change_of_previous: {:?} prints on the ribbon rows, and this chart draws no ribbons", entry.source.as_deref().unwrap_or_default()).into());
    }
    let ribbons = if ribbon_rows && entry.aggregate.is_none() && entry.per_series.is_none() {
        ribbon_changes(entry, &lines[0])?
    } else {
        Vec::new()
    };
    let lines = if entry.change_of_previous { vec![vec![None; lines[0].len()]] } else { lines };
    let nums: Vec<f64> = lines
        .iter()
        .flatten()
        .chain(ribbons.iter())
        .filter_map(|v| match v {
            Some(CellValue::Num(n)) => Some(*n),
            Some(CellValue::Text(text)) => coerce_numeric(&Value::String(text.clone())),
            None => None,
        })
        .collect();
    // A percent spec is fed ratios: a value of 10 or more is a forgotten division by 100.
    if let Some(spec) = spec {
        for n in &nums {
            crate::formats::check_percent_range(*n, None, spec)?;
        }
    }
    let numerals = entry
        .format
        .as_ref()
        .map(|slot| {
            let mut numerals = StripNumerals::for_values(context, &nums, slot)?;
            numerals.wrap_unit(&slot.prefix, &slot.suffix);
            Ok::<_, String>(numerals)
        })
        .transpose()?;
    Ok(EntryLines { spec: spec.map(str::to_string), lines, numerals, nums, ribbons })
}


/// Data-aware guards this config must pass before any entry is resolved —
/// the checks `validate_support_table_against_data` runs at render
/// time. Past the tick cap an
/// unordered x fails closed; an ordered (temporal or quantitative) x paints
/// every cell and leaves density to `skip_strip`.
pub fn validate_against_data(
    config: &SupportTableConfig,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
    ordered_x: bool,
) -> Result<(), String> {
    if domain.len() > SUPPORT_TABLE_MAX_X_TICKS && !ordered_x {
        return Err(format!(
            "support_table: supports at most {SUPPORT_TABLE_MAX_X_TICKS} x-axis ticks; got {}. \
             Aggregate or filter in the query before attaching a support_table.",
            domain.len()
        ));
    }
    if let Some(first) = rows.first() {
        let available = first;
        for entry in &config.entries {
            // Column presence covers whichever field this entry reads —
            // `source` (aggregate/source entries) or `per_series`
            // (validate_support_table_against_data:296-322 checks
            // `entry.per_series` there the same way).
            let Some(field) = entry.source.as_deref().or(entry.per_series.as_deref()) else {
                continue;
            };
            if !available.contains_key(field) {
                let cols: Vec<&str> = available.keys().map(String::as_str).collect();
                return Err(format!(
                    "support_table: entry references source column {field:?} which is \
                     not in the query output. Available columns: {}.",
                    cols.join(", ")
                ));
            }
        }
    }
    let mut x_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for row in rows {
        if let Some(x) = row.get(x_field) {
            *x_counts.entry(value_to_key(x)).or_insert(0) += 1;
        }
    }
    let multi_row = x_counts.values().any(|&c| c > 1);
    if multi_row {
        for entry in &config.entries {
            // Aggregate entries collapse multiple rows themselves; a normal
            // per_series entry is exempt too — its own VL transform groups by
            // [x, color] and expects multiple rows per x (the ambiguity
            // guard's per_series carve-out, `is_normal_per_series`).
            if entry.aggregate.is_some() || entry.per_series.is_some() || entry.by_measure {
                continue;
            }
            // `parse_config` rejects any entry with neither `source`,
            // `aggregate`, nor `per_series`, so a bare entry always has a source.
            let field = entry
                .source
                .as_deref()
                .expect("parse_config guarantees source when aggregate is absent");
            return Err(format!(
                "support_table: entry references column {field:?} which is ambiguous \
                 on this chart — {x_field:?} returns multiple rows per x. Add \
                 'aggregate: <op>' (e.g. 'aggregate: sum, source: {field}') to resolve."
            ));
        }
    }
    Ok(())
}


/// The query's declared format for a column (`declared_column_format`), looked up by the caller
/// that owns the board and query.
pub type Declared<'a> = dyn Fn(&str) -> Result<Option<AuthoredFormat>, Diagnostic> + 'a;

/// A support table's authored entries baked against the chart's rows: each entry's format and
/// `source:` header ink (`resolve_support_table`). A support table reads like a legend, so its
/// numbers are compact: a numeric entry with no format takes its column's declared one, the format
/// its type infers, or `number`; a grouped whole or fixed-point format prints its three-digit SI
/// name; a row with a value below 1 takes the shared sub-unit law's spec for its smallest value.
/// `y` is the chart's y column(s). An entry reading the single `y` column with no format of its own
/// inherits `measure_format`, the chart's own `style.axis_y.labels.format`
/// (`apply_measure_format_to_support_table`).
pub fn bake(
    table: &SupportTableSpec,
    rows: &[serde_json::Map<String, Value>],
    y: &[&str],
    measure_format: Option<&AuthoredFormat>,
    declared: &Declared<'_>,
    header_inks: &IndexMap<String, String>,
    formats: Formats<'_>,
) -> Result<SupportTableConfig, Diagnostic> {
    let mut entries = Vec::new();
    for (index, authored) in table.entries().iter().enumerate() {
        let field_path = format!("support_table[{index}].format");
        let inherited = |column: &str| measure_format.filter(|_| y == [column]);
        let entry = match authored {
            Authored::Percent(e) => {
                let column = e.percent.clone().ok_or_else(|| diag::err_internal("a percent entry has its column"))?;
                let spec = set(&e.format).map_or_else(|| Ok(AuthoredFormat { spec: Some(".0%".into()), ..AuthoredFormat::default() }), authored_format)?;
                let share = reject_native(resolve_format_parts(&spec, formats)?, &field_path)?;
                SupportTableEntry { source: Some(column), aggregate: None, format: Some(share), label: label_text(set(&e.label))?, per_series: None, by_measure: false, percent: true, change_of_previous: false, ink: None }
            }
            Authored::ChangeOfPrevious(e) => {
                let column = e.change_of_previous.clone().ok_or_else(|| diag::err_internal("a change_of_previous entry has its column"))?;
                let spec = set(&e.format).map_or_else(|| Ok(AuthoredFormat { spec: Some(".0%".into()), ..AuthoredFormat::default() }), authored_format)?;
                let rate = reject_native(resolve_format_parts(&spec, formats)?, &field_path)?;
                SupportTableEntry { source: Some(column), aggregate: None, format: Some(rate), label: label_text(set(&e.label))?, per_series: None, by_measure: false, percent: false, change_of_previous: true, ink: None }
            }
            Authored::Source(e) => {
                let column = e.source.clone().ok_or_else(|| diag::err_internal("a source entry has its column"))?;
                let own = set(&e.format).map(authored_format).transpose()?.or_else(|| inherited(&column).cloned());
                let column_values = column_numbers(rows, &column);
                let format = entry_format(&column, true, set(&e.format).is_some(), own, &column_values, rows, declared, formats, &field_path)?;
                SupportTableEntry { ink: header_inks.get(&column).cloned(), source: Some(column), aggregate: None, format, label: label_text(set(&e.label))?, per_series: None, by_measure: false, percent: false, change_of_previous: false }
            }
            Authored::Aggregate(e) => {
                let column = e.source.clone().ok_or_else(|| diag::err_internal("an aggregate entry has its column"))?;
                let op = e.aggregate.ok_or_else(|| diag::err_internal("an aggregate entry has its operation"))?.as_str();
                // A count reads rows, never its column's values.
                let keeps_unit = !matches!(op, "count" | "count_distinct");
                let own = set(&e.format).map(authored_format).transpose()?.or_else(|| inherited(&column).cloned());
                let values = if keeps_unit { column_numbers(rows, &column) } else { Vec::new() };
                let format = entry_format(&column, keeps_unit, set(&e.format).is_some(), own, &values, rows, declared, formats, &field_path)?;
                SupportTableEntry { source: Some(column), aggregate: Some(op.to_string()), format, label: label_text(set(&e.label))?, per_series: None, by_measure: false, percent: false, change_of_previous: false, ink: None }
            }
            Authored::PerSeries(e) => {
                let column = e.per_series.clone().ok_or_else(|| diag::err_internal("a per_series entry has its column"))?;
                let own = set(&e.format).map(authored_format).transpose()?.or_else(|| inherited(&column).cloned());
                // A per_series entry votes over the chart's y column(s), not its own.
                let values: Vec<f64> = y.iter().flat_map(|field| column_numbers(rows, field)).collect();
                let format = entry_format(&column, true, set(&e.format).is_some(), own, &values, rows, declared, formats, &field_path)?;
                let label = label_text(set(&e.label))?;
                if e.by_measure == Some(true) {
                    SupportTableEntry { label: Some(label.unwrap_or_else(|| column.clone())), source: Some(column), aggregate: None, format, per_series: None, by_measure: true, percent: false, change_of_previous: false, ink: None }
                } else {
                    SupportTableEntry { source: None, aggregate: None, format, label, per_series: Some(column), by_measure: false, percent: false, change_of_previous: false, ink: None }
                }
            }
        };
        entries.push(entry);
    }
    Ok(SupportTableConfig::new(entries))
}

fn authored_format(spec: &board_model::primitives::NumberTimeFormatSpec) -> Result<AuthoredFormat, Diagnostic> {
    authored_over(&[Tri::Value(spec)]).ok_or_else(|| diag::err_internal("a set `format:` reads as a format"))
}

/// An entry's label as plain text; a template needs `queries.<name>` by query id, which no chart text reads yet.
fn label_text(label: Option<&board_model::facet::DisplayText>) -> Result<Option<String>, Diagnostic> {
    let Some(text) = label.map(|t| t.as_str()) else { return Ok(None) };
    Ok(Some(text.to_string()))
}

/// Every number `column` holds, for a format vote.
fn column_numbers(rows: &[serde_json::Map<String, Value>], column: &str) -> Vec<f64> {
    rows.iter().filter_map(|row| row.get(column)).filter_map(Value::as_f64).collect()
}

/// `reject_native`: a native formatter has no d3 spec a strip cell could print with.
pub(crate) fn reject_native(
    format: ResolvedFormat,
    field_path: &str,
) -> Result<ResolvedFormat, Diagnostic> {
    if d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&format.spec.as_str()) {
        return Err(diag::err_format_native_in_chart_slot(format.spec, field_path, crate::formats::non_native_names()));
    }
    Ok(format)
}

/// One non-percent entry's format: the strip paints one spec per row, compact (`resolve_support_table`).
/// `own` is the entry's format after measure inheritance and `written` whether the entry spelled it, which then wins over
/// the compact default; `values` is what its row votes over.
#[allow(clippy::too_many_arguments)]
fn entry_format(
    column: &str,
    keeps_unit: bool,
    written: bool,
    mut authored: Option<AuthoredFormat>,
    values: &[f64],
    rows: &[serde_json::Map<String, Value>],
    declared: &Declared<'_>,
    formats: Formats<'_>,
    field_path: &str,
) -> Result<Option<ResolvedFormat>, Diagnostic> {
    let declared = if authored.is_none() && keeps_unit { declared(column)? } else { None };
    let mut format = None;
    if let Some(column_tier) = &declared {
        format = Some(column_format(Kind::Number, Tiers { column: Some(column_tier), ..Tiers::default() }, formats, None, None, &[])?);
    } else if authored.is_none() && !keeps_unit {
        authored = Some(AuthoredFormat::named("number"));
    } else if authored.is_none() && column_is_numeric(rows, column) {
        let cells: Vec<Option<serde_json::Number>> = rows.iter().map(|row| row.get(column).and_then(whole)).collect();
        let cells: Vec<Option<&serde_json::Number>> = cells.iter().map(Option::as_ref).collect();
        authored = Some(AuthoredFormat::named(inferred_number_format(column, &cells).unwrap_or("number")));
    }
    if let Some(chosen) = &authored {
        format = Some(resolve_format_parts(chosen, formats)?);
    }
    let Some(mut format) = format else { return Ok(None) };
    // A name the board defined prints exactly its own spec, never a compact one.
    let board_defined = authored.as_ref().or(declared.as_ref()).and_then(|chosen| chosen.spec.as_deref()).is_some_and(|spelled| formats.defines(spelled));
    if let Some(compact) = compact_counterpart(&format).filter(|_| !written && !board_defined) {
        format = resolve_format_parts(&compact, formats)?;
        authored = Some(compact);
    }
    let sub_unit = |format: &ResolvedFormat| format.raw.as_deref().is_some_and(|raw| d3rs::predefined_formats::PREDEFINED_SUB_UNIT_FALLBACK.iter().any(|(name, _)| *name == raw));
    let spec_less_affix = format.spec.is_empty() && (!format.prefix.is_empty() || !format.suffix.is_empty() || format.notation.is_some());
    if let (Some(chosen), true) = (&authored, spec_less_affix || sub_unit(&format)) {
        let voted = column_format(Kind::Number, Tiers { own: Some(chosen), ..Tiers::default() }, formats, None, None, values)?;
        if voted.spec != format.spec {
            format = ResolvedFormat { raw: None, ..voted };
        }
    }
    let smallest = values.iter().map(|v| v.abs()).filter(|v| *v > 0.0 && *v < 1.0).fold(None, |least: Option<f64>, v| Some(least.map_or(v, |l| l.min(v))));
    if let (true, Some(smallest)) = (sub_unit(&format), smallest) {
        // The strip paints one spec per row: the one the shared sub-unit law picks for its smallest
        // value prints every value of the row legibly.
        let spec = sub_unit_spec_for_value(format.raw.as_deref(), &format.spec, smallest, formats)?;
        format = resolve_format_parts(&AuthoredFormat { spec: Some(spec), repeat: format.repeat, ..AuthoredFormat::default() }, formats)?;
    }
    reject_native(format, field_path).map(Some)
}

/// A whole finite number read as the integer it is (`EXTRACT(YEAR ...)` arrives as `2024.0` on some
/// warehouses), so type inference reads it as one.
fn whole(value: &Value) -> Option<serde_json::Number> {
    let number = value.as_number()?;
    match number.as_f64() {
        Some(f) if number.is_f64() && f.is_finite() && f == f.trunc() && f.abs() < 9e15 => Some(serde_json::Number::from(f as i64)),
        _ => Some(number.clone()),
    }
}

/// Whether the column has values and every non-null one is a number (a boolean is a label).
fn column_is_numeric(rows: &[serde_json::Map<String, Value>], column: &str) -> bool {
    let mut seen = false;
    for cell in rows.iter().filter_map(|row| row.get(column)).filter(|cell| !cell.is_null()) {
        if !cell.is_number() {
            return false;
        }
        seen = true;
    }
    seen
}

/// The engine's three-digit SI name a grouped whole or fixed-point format compacts to (`$,.0f` prints
/// `currency`, `,d` prints `number`), its `repeat` carried over; `None` for any other format. A format
/// with an authored affix, notation, sign placement, sign or pad width is kept: its author decided how
/// the value reads.
fn compact_counterpart(format: &ResolvedFormat) -> Option<AuthoredFormat> {
    if !format.prefix.is_empty() || !format.suffix.is_empty() || format.notation.is_some() || format.sign_placement.is_some() {
        return None;
    }
    let parts = d3rs::format::parse_parts(&format.spec).ok()?;
    if !parts.comma || !matches!(parts.type_, 'd' | 'f') || parts.sign != '-' || parts.width.is_some() {
        return None;
    }
    let name = if parts.symbol { "currency" } else { "number" };
    Some(AuthoredFormat { spec: Some(name.into()), repeat: format.repeat, ..AuthoredFormat::default() })
}

/// How a key reads in the rows, the string a strip groups a row's x or color by ([`value_to_key`]).
pub fn key_text(key: &Key) -> String {
    match key {
        Key::Null => String::new(),
        Key::Bool(value) => value.to_string(),
        Key::Int(value) => value.to_string(),
        Key::Num { text, .. } | Key::Date { text, .. } | Key::Text(text) => text.clone(),
    }
}

/// The x domain and the series list a strip is indexed by: the texts the rows group by, and a
/// `color:` field's series values (a measure or layer series names no row). A category axis has one
/// column per category and a time axis one per distinct date the rows name, in date order; a numeric x one per distinct value, in numeric order.
pub fn axis_keys(x: &Scale, series: &[Series], rows: &[serde_json::Map<String, Value>], x_field: &str) -> Result<(Vec<String>, Vec<String>), Diagnostic> {
    let domain = match &x.kind {
        ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } => {
            let keys: Vec<String> = domain.keys().iter().map(key_text).collect();
            keys
        }
        ScaleKind::Time(domain) => {
            let mut texts: Vec<String> = Vec::new();
            for text in rows.iter().filter_map(|row| row.get(x_field)).filter(|cell| !cell.is_null()).map(value_to_key) {
                if domain.axis.get(&text).is_none() {
                    return Err(diag::err_internal(format!("the time axis read every x, but not {text:?}")));
                }
                if !texts.contains(&text) {
                    texts.push(text);
                }
            }
            domain.axis.sort_by_instant(&mut texts);
            texts
        }
        // A histogram carries no `support_table:`, so its empty x axis never reaches a strip.
        ScaleKind::NoNumbers => unreachable!("a histogram's x axis over no numbers carries no support table"),
        // A numeric x has one column per distinct value, in numeric order.
        ScaleKind::Linear(_) | ScaleKind::Padded(_) => {
            let mut values: Vec<(f64, String)> = Vec::new();
            for row in rows {
                let (Some(cell), Some(value)) = (row.get(x_field).filter(|cell| !cell.is_null()), crate::rows::row_num(row, x_field)) else { continue };
                let text = value_to_key(cell);
                if !values.iter().any(|(_, seen)| *seen == text) {
                    values.push((value, text));
                }
            }
            values.sort_by(|a, b| a.0.total_cmp(&b.0));
            values.into_iter().map(|(_, text)| text).collect()
        }
    };
    let series_order = series
        .iter()
        .filter_map(|series| match &series.key {
            SeriesKey::Value(key) => Some(key_text(key)),
            SeriesKey::Measure(_) | SeriesKey::Layer(_) => None,
        })
        .collect();
    Ok((domain, series_order))
}

/// Whether the x axis is ordered by date, which lifts the tick cap and leaves a strip's density to `skip_strip`.
pub fn is_ordered(x: &Scale) -> bool {
    match &x.kind {
        ScaleKind::Time(_) => true,
        ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } => domain.grain().is_some(),
        ScaleKind::Plateau { .. } | ScaleKind::Linear(_) | ScaleKind::Padded(_) | ScaleKind::NoNumbers => false,
    }
}

/// `bake_neutral_ink`: a table's `auto` cell ink is its `neutral`, and its label's `auto`
/// ink the cells'. The one law of the style tree's dump and of the strip's bound style.
pub(crate) fn bake_neutral_ink<'a>(font: &'a str, label: &'a str, neutral: &'a str) -> (&'a str, &'a str) {
    let cells = if font == "auto" { neutral } else { font };
    (cells, if label == "auto" { cells } else { label })
}

/// The order a strip's `per_series` rows read in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SeriesOrder<'a> {
    /// The plot's own series order.
    AsPlotted,
    /// A pile's: baseline first (`sorted_by_series_order`), the order its segments stack in.
    Baseline(&'a [String]),
    /// A line's: ascending by each series' value at the last x, so the strip reads top to bottom as the lines do.
    LastYAscending,
}

/// Which way a chart's category axis runs: a horizontal bar's is vertical, standing on the `Left` or `Right` its value axis
/// (`axis_y.position`) is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CategoryAxis {
    Horizontal,
    Vertical(SupportTablePosition),
}

/// What a strip's compile-time checks read of its chart.
#[derive(Clone, Copy, Debug)]
pub struct Site<'a> {
    pub chart_id: &'a str,
    pub category_axis: CategoryAxis,
    /// Whether the bars pile up, which names a strip's columns by series.
    pub stacked: bool,
    /// How a linked chart's `<a>` opens, which the strip's cells and rules share.
    pub link_open: LinkOpen,
    /// The theme's named fonts, whose `numeral` face a column block's cells paint in.
    pub fonts: &'a IndexMap<String, NamedFont>,
    /// A funnel's table adds a row between each pair of stages: the change from the one above (`ribbon_rows`).
    pub ribbon_rows: bool,
    /// A funnel's measure-axis label ink (`axis_y.labels.font.color`): an `auto` cell ink takes it
    /// over the table's `neutral_color` (`bake_neutral_ink`'s `stage_ink`). `None` on any other chart.
    pub stage_ink: Option<&'a str>,
    /// A list `y:`'s rows as queried, before they fold a row per measure: the strip reads them and paints each cell once per measure.
    pub prefold: Option<(&'a [serde_json::Map<String, Value>], usize)>,
    /// The decimal text of the rows the strip reads, whose recorded places its cells keep.
    pub cell_text: &'a [column_types::CellRow],
}

/// `resolve_support_table_position`: an unset `position:` is `top` over a horizontal category axis and the side the
/// category labels are on beside a vertical one; an authored one that does not fit the axis is the engine's error.
fn resolve_position(position: &Engine<SupportTablePosition, Auto>, site: Site<'_>) -> Result<SupportTablePosition, Diagnostic> {
    let invalid = |message: String| Err(diag::err_support_table_position_invalid(message));
    let authored = match position {
        Engine::Rule(_) => None,
        Engine::Value(position) => Some(*position),
    };
    match (site.category_axis, authored) {
        (CategoryAxis::Vertical(side), None) => Ok(side),
        (CategoryAxis::Vertical(_), Some(position @ (SupportTablePosition::Left | SupportTablePosition::Right))) => Ok(position),
        (CategoryAxis::Vertical(_), Some(position)) => invalid(format!(
            "style.support_table.position: {} is invalid on chart {} \u{2014} the category axis is vertical (orientation: horizontal). Use 'left' or 'right', or drop orientation: horizontal to use 'top'/'bottom' on a vertical category axis.",
            py_str_repr(position.as_str()), py_str_repr(site.chart_id)
        )),
        (CategoryAxis::Horizontal, None) => Ok(SupportTablePosition::Top),
        (CategoryAxis::Horizontal, Some(position @ (SupportTablePosition::Top | SupportTablePosition::Bottom))) => Ok(position),
        (CategoryAxis::Horizontal, Some(position)) => invalid(format!(
            "style.support_table.position: {} is invalid on chart {} \u{2014} the category axis is horizontal. Use 'top' or 'bottom', or set orientation: horizontal on a bar chart to use 'left'/'right' on a vertical category axis.",
            py_str_repr(position.as_str()), py_str_repr(site.chart_id)
        )),
    }
}

/// `reject_ignored_per_series_label`: a `per_series` `label:` names nothing unless it heads a
/// horizontal grouped bar's single column.
fn check_site(table: &SupportTableSpec, site: Site<'_>) -> Result<(), Diagnostic> {
    if matches!(site.category_axis, CategoryAxis::Vertical(_)) && !site.stacked {
        return Ok(());
    }
    for authored in table.entries() {
        let Authored::PerSeries(entry) = authored else { continue };
        let (Some(column), Some(label)) = (&entry.per_series, set(&entry.label)) else { continue };
        if entry.by_measure != Some(true) {
            return Err(diag::err_support_table_label_ignored(format!(
                "Chart {}: support_table per_series: {} sets label: {}, but this layout names its rows or columns by the color field's series values. Remove label (series names come from the color field and legend).",
                py_str_repr(site.chart_id), py_str_repr(column), py_str_repr(label.as_str())
            )));
        }
    }
    Ok(())
}

/// A cartesian chart's support table bound: its `table` baked against `rows` and resolved over the
/// category axis `x` and the `series` of `color_field`. `y` is the chart's y column(s), `board` and
/// `query` the declared formats' home. `header_inks` is the ink each `source:` header takes from the layer mark that reads its
/// column (`layers::series_header_inks`).
#[allow(clippy::too_many_arguments)]
pub fn bind(context: &Context,
    table: &SupportTableSpec,
    style: &SupportTableStyle,
    site: Site<'_>,
    rows: &[serde_json::Map<String, Value>],
    p: &Prelude<'_>,
    y: &[&str],
    header_inks: &IndexMap<String, String>,
    board: &Board,
    query: &QueryId,
    color_field: Option<&str>,
    x: &Scale,
    series: &[Series],
    order: SeriesOrder<'_>,
    color_title: Option<String>,
    row_keys: Option<&[Key]>,
) -> Result<SupportStrip, Diagnostic> {
    check_site(table, site)?;
    let position = resolve_position(&style.position, site)?;
    // A dated band's key is its bucket's ISO start, which a row's own date may not be: its cells are read at the bucket.
    let bucketed: Vec<serde_json::Map<String, Value>>;
    let rows = match row_keys {
        Some(keys) => {
            bucketed = rows.iter().zip(keys).map(|(row, key)| {
                let mut row = row.clone();
                if row.get(p.x_field).is_some_and(|cell| !cell.is_null()) {
                    row.insert(p.x_field.to_string(), Value::String(key_text(key)));
                }
                row
            }).collect();
            &bucketed[..]
        }
        None => rows,
    };
    let (domain, plotted) = axis_keys(x, series, rows, p.x_field)?;
    // The engine inherits the chart's own `axis_y` format alone, and only for a single y column.
    let measure_format = AxisLadder::own_axis_format(AxisName::Y, &p.tiers);
    let declared = |column: &str| declared_column_format(board, Some(query), &[column], p.formats(context), false);
    let mut config = bake(table, rows, y, measure_format.as_ref(), &declared, header_inks, p.formats(context))?;
    // A count is of rows, so it takes none of its column's places.
    for entry in config.entries.iter_mut().filter(|entry| !entry.aggregate.as_deref().is_some_and(|op| op.starts_with("count"))) {
        let Some(source) = &entry.source else { continue };
        let written = crate::rows::recorded_places(site.cell_text, &[source]);
        entry.format = entry.format.as_ref().map(|format| format.recorded(written));
    }
    let config = match site.prefold {
        Some((queried, measures)) => config.folded_from(queried, measures),
        None => config,
    };
    // The engine reads the order only for a `per_series:` entry, which names its chart's one `y` column.
    let series_order = match (order, color_field, y) {
        (SeriesOrder::LastYAscending, Some(color_field), [y]) if config.entries.iter().any(|entry| entry.per_series.is_some()) => last_y_ascending_order(&x_ranked_rows(rows, p.x_field, &domain)?, p.x_field, y, color_field, &plotted)?,
        (SeriesOrder::Baseline(order), ..) => order.to_vec(),
        _ => plotted,
    };
    let body = strip(context, &config, rows, p.x_field, &domain, color_field, &series_order, (is_ordered(x), site.ribbon_rows))?;
    let (cells, label) = bake_neutral_ink(style.font.color.as_ref(), style.label.font.color.as_ref(), site.stage_ink.unwrap_or(style.neutral_color.as_ref()));
    let ink = |ink: &str| Color::try_from(ink.to_string()).map_err(diag::err_internal);
    let mut style = style.clone();
    style.position = Engine::Value(position);
    (style.font.color, style.label.font.color) = (ink(cells)?, ink(label)?);
    // `body.series` reorders the plot's own series, so each name is one of theirs.
    let ink_of: HashMap<String, String> = series.iter().filter_map(|series| match &series.key {
        SeriesKey::Value(key) => Some((key_text(key), crate::families::cartesian::hex(series.ink))),
        SeriesKey::Measure(_) | SeriesKey::Layer(_) => None,
    }).collect();
    let series_ink = body.series.iter().map(|name| ink_of[name].clone()).collect();
    let numeral_family = site.fonts.get("numeral").and_then(|font| font.family.as_ref()).ok_or_else(|| diag::err_internal("style.fonts.numeral.family is unset after the theme cascade"))?.as_ref().to_string();
    let numeral_features = site.fonts.get("numeral").and_then(|font| font.features.as_ref()).ok_or_else(|| diag::err_internal("style.fonts.numeral.features is unset after the theme cascade"))?.iter().map(|tag| tag.as_ref().to_string()).collect();
    Ok(SupportStrip { body, style, numeral_family, numeral_features, x_title: p.x_title.clone(), color_title, series_ink, link_open: site.link_open })
}

impl EntryLines {
    /// `label` with the unit its cells leave out appended: see [`StripNumerals::labeled`].
    pub fn labeled(&self, label: &str) -> String {
        self.numerals.as_ref().map_or_else(|| label.to_string(), |n| n.labeled(label))
    }
}

/// One entry of a strip as resolved against the query rows.
#[derive(Debug, Clone, PartialEq)]
pub struct StripEntry {
    pub entry: SupportTableEntry,
    pub lines: EntryLines,
}

/// A chart's support table resolved against its rows: one [`StripEntry`] per authored entry, over
/// the x domain and series list its lines are indexed by.
#[derive(Debug, Clone, PartialEq)]
pub struct StripBody {
    pub entries: Vec<StripEntry>,
    pub domain: Vec<String>,
    /// Whether each bucket of `domain` has a row: a gap-filled bucket has none, and opens no column.
    pub carries: Vec<bool>,
    pub series: Vec<String>,
    /// How many times a cell paints: once per measure on a wide chart ([`SupportTableConfig::cell_copies`]).
    pub cell_copies: usize,
    /// Whether the strip's rows name the series, so the engine draws no series legend ([`SupportTableConfig::retires_series_legend`]).
    pub retires_series_legend: bool,
}

impl StripBody {
    /// How many rows the strip draws: a `per_series:` entry is one row per series, every other entry one.
    pub fn row_count(&self) -> usize {
        self.entries.iter().map(|entry| if entry.entry.per_series.is_some() { self.series.len() } else { 1 }).sum()
    }
}

/// A [`StripBody`] with the style it paints in.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportStrip {
    pub body: StripBody,
    /// The chart family's `support_table` style, as cascaded, its `auto` inks baked (`bake_neutral_ink`); layout resolves its position.
    pub style: SupportTableStyle,
    /// `style.fonts.numeral`'s family: what a column block's cells measure and paint in.
    pub numeral_family: String,
    /// `style.fonts.numeral`'s features: what its cells paint and measure with.
    pub numeral_features: Vec<String>,
    /// The category axis's title text, which each cell's description leads with (shown or not).
    pub x_title: String,
    /// The color channel's title, which a `per_series` cell's description names its series under.
    pub color_title: Option<String>,
    /// The label ink of each of `body.series`, in the same order.
    pub series_ink: Vec<String>,
    /// How the chart's links open; read only where a datum carries an `href`.
    pub link_open: LinkOpen,
}

/// `config` resolved against `rows`, the chart's x column `x_field` and its `domain` of x values
/// in axis order; a `per_series:` entry reads `color_field` over `series_order`.
/// `ordered_x` is whether the x axis is ordered (temporal or quantitative), which lifts the
/// tick cap ([`validate_against_data`]).
#[allow(clippy::too_many_arguments)]
pub fn strip(context: &Context,
    config: &SupportTableConfig,
    rows: &[serde_json::Map<String, Value>],
    x_field: &str,
    domain: &[String],
    color_field: Option<&str>,
    series_order: &[String],
    (ordered_x, ribbon_rows): (bool, bool),
) -> Result<StripBody, Diagnostic> {
    let rows = config.source_rows(rows);
    validate_against_data(config, rows, x_field, domain, ordered_x)?;
    let entries = config
        .entries
        .iter()
        .map(|entry| Ok(StripEntry { entry: entry.clone(), lines: entry_lines(context, entry, rows, x_field, domain, color_field, series_order, ribbon_rows)? }))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let carries = domain.iter().map(|x| rows.iter().any(|row| row.get(x_field).map(value_to_key).as_ref() == Some(x))).collect();
    Ok(StripBody { entries, domain: domain.to_vec(), carries, series: series_order.to_vec(), cell_copies: config.cell_copies(), retires_series_legend: config.retires_series_legend() })
}

#[cfg(test)]
mod numerals_tests {
    use super::*;

    fn plain(spec: &str) -> ResolvedFormat {
        ResolvedFormat { spec: spec.into(), ..ResolvedFormat::default() }
    }

    /// Rule 3: a row's cells print digits alone and the row label carries the unit, in
    /// the analytic register (`$K`), whichever way the format would have declared it.
    #[test]
    fn a_bare_row_prints_digits_and_names_its_unit() {
    let context = &Context::default();
        let row = |vals: &[f64], spec: &str| StripNumerals::for_values(context, vals, &plain(spec)).unwrap();
        let money = row(&[412_000.0, 388_000.0, 406_000.0], "$.3~s");
        assert_eq!(money.labeled("Pipeline"), "Pipeline, $K");
        assert_eq!(money.cell_text(context, 412_000.0).unwrap(), "412");
        assert_eq!(money.cell_text(context, 388_000.0).unwrap(), "388");
        assert_eq!(money.cell_text(context, 0.0).unwrap(), "0");
        assert_eq!(row(&[1_200_000.0, 3_400_000.0], ".3~s").labeled("Units"), "Units, M");
        let percent = row(&[0.232, 0.22], ".1%");
        assert_eq!(percent.labeled("Share"), "Share, %");
        assert_eq!(percent.cell_text(context, 0.232).unwrap(), "23.2");
        let whole = row(&[75404.0, 68400.0], "$,.0f");
        assert_eq!(whole.labeled("Revenue"), "Revenue, $");
        assert_eq!(whole.cell_text(context, 75404.0).unwrap(), "75,404");
        let count = row(&[12.0, 9.0], ",d");
        assert_eq!(count.labeled("Deals"), "Deals");
        assert_eq!(count.cell_text(context, 12.0).unwrap(), "12");
    }

    /// A label that already names part of the unit gets only the rest; one that names it all stays.
    #[test]
    fn a_row_label_is_given_only_the_unit_it_is_missing() {
    let context = &Context::default();
        let money = StripNumerals::for_values(context, &[412_000.0, 388_000.0], &plain("$.3~s")).unwrap();
        assert_eq!(money.labeled("Total $"), "Total $, K");
        assert_eq!(money.labeled("Pipeline, $K"), "Pipeline, $K");
        assert_eq!(money.labeled("Kids"), "Kids, $K", "a word that merely contains the letter names nothing");
        let mut euros = StripNumerals::for_values(context, &[412_000.0, 388_000.0], &plain(".3~s")).unwrap();
        euros.wrap_unit("EUR ", "");
        assert_eq!(euros.labeled("Net"), "Net, EUR K");
    }

    /// One row keeps one unit, as a table column does, and shares its deepest voter's places: a stray below the unit
    /// that would read as zero there prints as the bound of the row's step and never deepens the row (RJ 2026-12-20 S1).
    #[test]
    fn a_stray_below_its_unit_prints_as_the_bound_of_the_rows_step() {
    let context = &Context::default();
        let row = StripNumerals::for_values(context, &[950_000.0, 812_000.0, 120.0], &plain("$.3~s")).unwrap();
        assert_eq!(row.cell_text(context, 950_000.0).unwrap(), "950");
        assert_eq!(row.cell_text(context, 120.0).unwrap(), "<1");
        assert_eq!(row.labeled("Revenue"), "Revenue, $K");
        let spread = StripNumerals::for_values(context, &[1_234_567.0, 2_000_000.0, 4_500_000.0, 3.0, 15_670.0, 0.0, -3.0], &plain("$.3~s")).unwrap();
        assert_eq!(spread.cell_text(context, 1_234_567.0).unwrap(), "1.234567");
        assert_eq!(spread.cell_text(context, 2_000_000.0).unwrap(), "2.000000", "integer digits below the tier are real");
        assert_eq!(spread.cell_text(context, 15_670.0).unwrap(), "0.015670");
        assert_eq!(spread.cell_text(context, 3.0).unwrap(), "0.000003");
        assert_eq!(spread.cell_text(context, 0.0).unwrap(), "0");
        assert_eq!(spread.cell_text(context, -3.0).unwrap(), "\u{2212}0.000003");
        assert_eq!(spread.labeled("Units"), "Units, $M");
        let sliver = StripNumerals::for_values(context, &[4e-7, 2e-7], &plain(".3~s")).unwrap();
        assert_eq!(sliver.cell_text(context, 4e-7).unwrap(), "0.0000004", "a row with no tier keeps its digits");
    }

    /// Values below every tier win any tie they are part of, as in a table column's vote: the
    /// row keeps its digits and names no tier.
    #[test]
    fn a_row_tied_with_tierless_values_keeps_its_digits() {
    let context = &Context::default();
        let row = StripNumerals::for_values(context, &[950_000.0, 120.0], &plain("$.3~s")).unwrap();
        assert_eq!(row.cell_text(context, 950_000.0).unwrap(), "950,000");
        assert_eq!(row.cell_text(context, 120.0).unwrap(), "120");
        assert_eq!(row.labeled("Revenue"), "Revenue, $");
        let fine = StripNumerals::for_values(context, &[1.23456789, 2_000_000.0], &plain(".3~s")).unwrap();
        assert_eq!(fine.cell_text(context, 1.23456789).unwrap(), "1.23", "the row shares its deepest cell's places");
        assert_eq!(fine.cell_text(context, 2_000_000.0).unwrap(), "2,000,000");
        assert_eq!(fine.labeled("Units"), "Units");
    }

    /// Full digits keep every integer digit but no more decimals than the spec's significant
    /// digits: a float's representation noise is not data.
    #[test]
    fn full_digits_stop_at_the_specs_significant_digits() {
    let context = &Context::default();
        let tierless = StripNumerals::for_values(context, &[448.1915451070001, 463.92677327099994, 252.223], &plain(".3~s")).unwrap();
        assert_eq!(tierless.cell_text(context, 448.1915451070001).unwrap(), "448");
        assert_eq!(tierless.cell_text(context, 463.92677327099994).unwrap(), "464");
        assert_eq!(tierless.cell_text(context, 252.223).unwrap(), "252");
        assert_eq!(tierless.labeled("Target"), "Target");
        let small = StripNumerals::for_values(context, &[0.5, 1.5, 12.25], &plain(".3~s")).unwrap();
        assert_eq!(small.cell_text(context, 0.5).unwrap(), "0.5");
        assert_eq!(small.cell_text(context, 12.25).unwrap(), "12.3");
        let sliver = StripNumerals::for_values(context, &[4.123456e-7, 2e-7], &plain(".3~s")).unwrap();
        assert_eq!(sliver.cell_text(context, 4.123456e-7).unwrap(), "0.000000412");
        let no_precision = StripNumerals::for_values(context, &[0.3, 0.25], &plain(".0~s")).unwrap();
        assert_eq!(no_precision.cell_text(context, 0.3).unwrap(), "0.3");
    }

    /// A signed row keeps one sign per cell, and a sliver prints as a signed bound, never a zero cell.
    #[test]
    fn a_signed_row_prints_one_sign_per_cell() {
    let context = &Context::default();
        let row = StripNumerals::for_values(context, &[14_000_000.0, -14_000_000.0, 2_500_000.0, 0.0], &plain("+.3~s")).unwrap();
        assert_eq!(row.cell_text(context, 14_000_000.0).unwrap(), "+14.0");
        assert_eq!(row.cell_text(context, -14_000_000.0).unwrap(), "\u{2212}14.0");
        assert_eq!(row.cell_text(context, 2_500_000.0).unwrap(), "+2.5");
        assert_eq!(row.cell_text(context, 0.0).unwrap(), "+0", "a zero prints bare");
        let sliver = StripNumerals::for_values(context, &[5_000_000.0, 3_000_000.0, 40.0], &plain("+.3~s")).unwrap();
        assert_eq!(sliver.cell_text(context, 40.0).unwrap(), "<+1", "a stray's bound keeps the sign");
    }

    /// The board's words and decimal are the locale's: the unit names the analytic word.
    #[test]
    fn a_row_speaks_the_boards_words_and_decimal() {
        let mut wire = crate::formats::locale::en_us_wire();
        wire["decimal"] = serde_json::json!(",");
        wire["thousands"] = serde_json::json!(".");
        wire["analytic"] = serde_json::json!(["\u{a0}k", "\u{a0}M", "\u{a0}Mrd", "\u{a0}Bio"]);
        let de: crate::formats::locale::NumberLocale = serde_json::from_value(wire).unwrap();
        let context = &Context::default().with_number_locale(de);
        let row = StripNumerals::for_values(context, &[1_200_000.0, 3_400_000.0], &plain("$.3~s")).unwrap();
        assert_eq!(row.cell_text(context, 1_200_000.0).unwrap(), "1,2");
        assert_eq!(row.labeled("Umsatz"), "Umsatz, $\u{a0}M");
    }

    /// A locale that prints its own digits keeps true values: places are decided on the number.
    #[test]
    fn a_row_in_a_locale_with_its_own_digits_decides_places_on_the_number() {
        let mut wire = crate::formats::locale::en_us_wire();
        wire["numerals"] = serde_json::json!(["\u{660}", "\u{661}", "\u{662}", "\u{663}", "\u{664}", "\u{665}", "\u{666}", "\u{667}", "\u{668}", "\u{669}"]);
        let arabic: crate::formats::locale::NumberLocale = serde_json::from_value(wire).unwrap();
        let context = &Context::default().with_number_locale(arabic);
        let row = StripNumerals::for_values(context, &[1_753_000.0, 2_000_000.0, 3.0], &plain(".3~s")).unwrap();
        assert_eq!(row.cell_text(context, 1_753_000.0).unwrap(), "\u{661}.\u{667}\u{665}");
        assert_eq!(row.cell_text(context, 3.0).unwrap(), "<\u{660}.\u{660}\u{661}");
    }

    /// A count compacted to a tier prints that tier's digits and names the tier in its label.
    #[test]
    fn a_compacted_count_row_names_its_tier_in_its_label() {
    let context = &Context::default();
        let units = StripNumerals::for_values(context, &[9511.0, 9691.0, 10924.0], &plain(".3~s")).unwrap();
        assert_eq!(units.labeled("Units"), "Units, K");
        assert_eq!(units.cell_text(context, 9511.0).unwrap(), "9.51");
        assert_eq!(units.cell_text(context, 9691.0).unwrap(), "9.69");
        assert_eq!(units.cell_text(context, 10924.0).unwrap(), "10.92", "the row shares 9.51's places");
    }

    /// An entry's rows share its tier and unit, but each row is its own set: a `per_series` row is never lent another
    /// series' places.
    #[test]
    fn each_row_of_an_entry_shares_only_its_own_places() {
        let context = &Context::default();
        let entry = StripNumerals::for_values(context, &[112_915.0, 119_309.0, 64_569.0, 53_410.0], &plain("$.3~s")).unwrap();
        let electronics = entry.for_row(&[112_915.0, 119_309.0]);
        assert_eq!(electronics.cell_text(context, 112_915.0).unwrap(), "113");
        let tools = entry.for_row(&[64_569.0, 53_410.0]);
        assert_eq!(tools.cell_text(context, 64_569.0).unwrap(), "64.6");
        assert_eq!(tools.labeled("Tools"), electronics.labeled("Tools"), "one unit for the entry");
    }
}


#[cfg(test)]
mod law_tests {
    use super::*;

    #[test]
    fn value_to_key_matches_row_str_for_null() {
        // A NULL x-bucket must key identically to `row_str`'s own `""` for
        // `Value::Null` — not `"null"` — or the strip's domain lookup misses
        // it entirely.
        assert_eq!(value_to_key(&Value::Null), "");
        assert_eq!(crate::rows::row_str(&serde_json::json!({"x": null}).as_object().unwrap().clone(), "x"), "");
    }

    #[test]
    fn reduce_covers_every_numeric_aggregate_op() {
        let vals = vec![10.0, 20.0, 30.0];
        assert_eq!(reduce("sum", &vals).unwrap(), Some(60.0));
        assert_eq!(reduce("avg", &vals).unwrap(), Some(20.0));
        assert_eq!(reduce("min", &vals).unwrap(), Some(10.0));
        assert_eq!(reduce("max", &vals).unwrap(), Some(30.0));
        assert_eq!(reduce("median", &vals).unwrap(), Some(20.0));
        assert_eq!(reduce("median", &[10.0, 20.0, 30.0, 40.0]).unwrap(), Some(25.0));
    }

    #[test]
    fn reduce_rejects_unsupported_op() {
        let err = reduce("stddev", &[1.0]).unwrap_err();
        assert!(err.contains("stddev"));
    }

    /// A bool is 0 or 1; a string is text whatever it reads like.
    #[test]
    fn coerce_numeric_reads_numbers_and_bools_never_text() {
        for raw in ["1e20", " 12 ", "1_0", "n/a", ""] {
            assert_eq!(coerce_numeric(&Value::String(raw.to_string())), None, "{raw:?}");
        }
        assert_eq!(coerce_numeric(&serde_json::json!(true)), Some(1.0));
        assert_eq!(coerce_numeric(&serde_json::json!(5)), Some(5.0));
    }
}
