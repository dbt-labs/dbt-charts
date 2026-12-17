//! The time domain: the calendar grain of a time x axis, its values keyed by the bucket that
//! holds them, and the buckets after the optional calendar gap fill. Label cadence is layout's.

use crate::context::Context;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use column_types::Dataset;
use serde_json::{Map, Value};
use board_model::chart::CartesianChartFields;
use diagnostic::{diag, Diagnostic, ModelPath};

use crate::bound::{BandDomain, GrainDrop, Key, Month, TimeDomain};
use crate::style::axis::AxisLadder;
use crate::time_format::AuthoredTimeFormat;
use crate::rows::row_str;
use crate::temporal::{detect_time_unit, tooltip_header_date, complete_buckets, normalize_labeled_temporal, floor_to_bucket_start, TimePart, TimeUnit, VegaType};
use crate::time_axis::{Grain, TimeAxis, Unreadable};
use d3rs::calendar::MS_PER_DAY;
use crate::x_type::{resolve_cartesian_x_type, resolve_filled_x, FilledX, Grain as XGrain, XAxis, XResolution};

/// `core/constants/axis.py::MAX_ORDINAL_BUCKETS`: the most empty buckets a calendar grain may
/// span before the x-type law drops it.
pub const MAX_ORDINAL_BUCKETS: usize = 60;

/// `axis_x.time_unit` as authored. Absent and `auto` differ for the bar orientation law (a set
/// unit, `auto` included, draws vertical bars) and agree for the domain: resolve collapses
/// `auto` to absent once orientation is decided, and both detect the grain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeUnitSetting {
    Absent,
    Auto,
    Unit(TimeUnit),
    /// The axis's own cyclic time part (`axis_x.time_unit: monthofyear`): no calendar grain, no detection.
    Part(TimePart),
}

impl TimeUnitSetting {
    /// Whether the author set a unit at all, which is what the bar orientation law asks.
    pub fn is_set(self) -> bool {
        self != Self::Absent
    }

    fn authored(self) -> Option<TimeUnit> {
        match self {
            Self::Unit(unit) => Some(unit),
            Self::Absent | Self::Auto | Self::Part(_) => None,
        }
    }
}

/// What the law reads off the chart.
pub struct TimeInput<'a> {
    pub chart_id: &'a str,
    pub family: &'a str,
    pub x_field: &'a str,
    pub time_unit: TimeUnitSetting,
    /// Why the engine labels the axis without its grain, when it does: the grain is still read
    /// into `TimeDomain.unit`, and the reason lands in `TimeDomain.grain_drop`. An axis with no
    /// grain to read has none to drop, so it carries no reason.
    pub grain_drop: Option<GrainDrop>,
    /// Whether the axis synthesizes the buckets no row falls in (`axis_x.fill`).
    pub fill_gaps: bool,
    /// `axis_x.fiscal_year_start_month`; `None` is a calendar year.
    pub fiscal_start: Option<Month>,
    /// Each year or labeled bucket of `x` the x-type law reads as its ISO start
    /// (`normalize_labeled_temporal`); the raw text stays the value's key.
    pub rewritten: HashMap<String, String>,
}

/// The domain of the distinct x values `x` (first seen), or `None` for no values at all.
///
/// A detected grain keys each value by the start of the bucket enclosing it (a month-end belongs
/// to its month, a date a fiscal start places in another quarter to that quarter), and
/// `fill_gaps` adds every empty bucket between the first and the last. With no grain (fewer than
/// two distinct dates, a sub-daily value, no calendar cadence) the axis is continuous: the
/// buckets are the values themselves, by instant.
///
/// Detection refuses at 10% or more unparseable values; a value that names no date refuses
/// with `ERR-X-VALUE-NOT-A-DATE` when the axis reads it.
pub fn time_domain(context: &Context, x: &[String], input: &TimeInput) -> Result<Option<TimeDomain>, Diagnostic> {
    if x.is_empty() {
        return Ok(None);
    }
    let part = match input.time_unit {
        TimeUnitSetting::Part(part) => Some(part),
        _ => None,
    };
    let unit = match (input.time_unit.authored(), part) {
        (Some(unit), _) => Some(unit),
        (None, Some(_)) => None,
        // A year or labeled bucket is read as its ISO start (`normalize_labeled_temporal`), which the detection sees, not the raw text.
        (None, None) => detect(context, &x.iter().map(|text| input.rewritten.get(text).unwrap_or(text).clone()).collect::<Vec<_>>())?,
    };
    let fiscal = input.fiscal_start.map_or(1, Month::get);
    // The axis floors an instant to a calendar bucket; a fiscal start moves year and quarter
    // boundaries off the calendar, so those buckets are read as the instants they start at.
    let moved = fiscal != 1 && unit.is_some_and(TimeUnit::is_fiscal_sensitive);
    // A dropped grain still names the labels' ladder (`unit`), but the scale is continuous: no bucket to key by.
    let bucketed = unit.filter(|_| input.grain_drop.is_none());
    let mut axis = TimeAxis::new(context.clone(), Grain { unit: bucketed.filter(|_| !moved), part, band: false }, input.rewritten.clone());
    let unreadable = |e: Unreadable| e.diagnostic(input.chart_id, input.x_field, input.family);
    x.iter().try_for_each(|text| axis.add(text)).map_err(unreadable)?;
    let keys = match bucketed {
        Some(unit) => {
            let mut starts: Vec<(i32, u8, u8)> =
                x.iter().map(|text| floor_to_bucket_start(axis.date(text).expect("read"), unit, fiscal)).collect();
            starts.sort_unstable();
            starts.dedup();
            let keys: Vec<String> = starts.iter().map(|&(y, m, d)| format!("{y:04}-{m:02}-{d:02}")).collect();
            if !input.fill_gaps {
                keys
            } else {
                keys.iter().try_for_each(|key| axis.add(key)).map_err(unreadable)?;
                complete_buckets(&axis.dates(&keys), unit, fiscal).text
            }
        }
        None => {
            let mut keys = x.to_vec();
            axis.sort_by_instant(&mut keys);
            keys
        }
    };
    let buckets = keys.iter().map(|key| axis.read(key).cloned().map_err(unreadable)).collect::<Result<_, _>>()?;
    Ok(Some(TimeDomain { field: input.x_field.to_string(), axis, unit, grain_drop: input.grain_drop.filter(|_| unit.is_some()), buckets, fiscal_start: input.fiscal_start, label_format: None, header_format: None, label_rules: None, anchored: Vec::new(), reach: Vec::new(), header_unit: None, pinned: None, ends: Default::default(), pad: None }))
}

/// The x-type law's verdict and the year or labeled-bucket rewrite it was read with (raw text to ISO start).
pub type XLaw = (XResolution, HashMap<String, String>);

/// The x-type law's verdict on the x `x_field` of a `family` chart, read with each year or labeled bucket
/// at its ISO start as the engine's emitters rewrite it, and that rewrite by raw text. `band_step` is a literal
/// `curve: step` over a chart with one measure, which flips a calendar-bucketed date to an ordinal band
/// (`step_band.is_band_step`).
pub fn x_law(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, band_step: bool) -> Result<XLaw, Diagnostic> {
    let (law_rows, rewritten) = rewritten_rows(dataset, x_field, x_ladder)?;
    let law = resolve_cartesian_x_type(context, &dataset.schema, &law_rows, x_field, &law_axis(context, x_ladder), family, band_step, &[]).map_err(crate::x_type::x_law_error)?;
    Ok((law, rewritten))
}

/// An authored `type: temporal` reads every x as a date, and raises `ERR-X-VALUE-NOT-A-DATE` on the first that is none, ahead of the law's own detection.
pub fn require_dates(context: &Context, chart_id: &str, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>) -> Result<(), Diagnostic> {
    let (_, rewritten) = rewritten_rows(dataset, x_field, x_ladder)?;
    let mut axis = TimeAxis::new(context.clone(), Grain { unit: None, part: None, band: false }, rewritten);
    dataset.rows.iter().filter_map(|row| row.get(x_field).and_then(serde_json::Value::as_str)).try_for_each(|text| axis.add(text)).map_err(|e| e.diagnostic(chart_id, x_field, family))
}

/// [`x_law`] as a bar resolves it (`bar.rs::x_resolution`, `resolve_filled_x`): the ordinal calendar gap fill runs
/// before the verdict is read again, so the verdict is the one over the filled rows.
pub fn x_filled(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, band_step: bool) -> Result<(FilledX, HashMap<String, String>), Diagnostic> {
    x_filled_by_panel(context, dataset, x_field, family, x_ladder, band_step, &[])
}

/// [`x_filled`] over a chart under `multiples:`: the fill runs per panel, and the law reads the panels' own rows (`panel_fields`).
pub fn x_filled_by_panel(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, band_step: bool, panel_fields: &[&str]) -> Result<(FilledX, HashMap<String, String>), Diagnostic> {
    let (law_rows, rewritten) = rewritten_rows(dataset, x_field, x_ladder)?;
    let filled = resolve_filled_x(context, &dataset.schema, &law_rows, x_field, &law_axis(context, x_ladder), family, band_step, panel_fields).map_err(crate::x_type::x_law_error)?;
    Ok((filled, rewritten))
}

/// The x axis `filled` resolves to, as a host reads it ([`bound::XVerdict`]): the type and the grain after the gap fill,
/// and whether the fill ran.
pub fn x_verdict(context: &Context, filled: &FilledX, axis: &AxisLadder<'_>) -> crate::bound::XVerdict {
    crate::bound::XVerdict {
        gap_filled: filled.filled.is_some(),
        rows_rewritten: law_axis(context, axis).rewrites_rows(&filled.resolution),
        ..resolution_verdict(&filled.resolution, axis)
    }
}

/// The x axis `resolution` names, for a family whose rows no gap fill touches (a scatter's): the type and the grain.
pub fn resolution_verdict(
    resolution: &XResolution,
    axis: &AxisLadder<'_>,
) -> crate::bound::XVerdict {
    let time_unit = match resolution.grain {
        // An authored `time_unit: none` is the grain the verdict names, as the engine's law returns it.
        XGrain::None if axis.time_unit_none() => Some("none"),
        XGrain::None => None,
        XGrain::Calendar(unit) => Some(crate::x_errors::tu_name(unit)),
        XGrain::Part(part) => Some(part.name()),
    };
    crate::bound::XVerdict {
        vl_type: resolution.vl_type.name(),
        time_unit,
        gap_filled: false,
        rows_rewritten: false,
    }
}

/// The bare local-time accessors a label expression reads `datum.value` through; their `utc` siblings share no word boundary
/// with these.
static LOCAL_TIME_ACCESSOR: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\b(?P<accessor>timeFormat|year|quarter|month|date|day|hours|week|dayofyear)\s*\(").expect("a valid pattern"));
static QUOTED_STRING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"'[^']*'|"[^"]*""#).expect("a valid pattern"));

/// `WARN-LOCAL-TIME-LABEL-EXPR-ON-BUCKETED-AXIS`: a label
/// expression on a calendar-bucketed x that reads `datum.value` in local time, where that value is a UTC-midnight date (a
/// time scale) or a date-only ISO string (a band: `timeFormat` also needs a `toDate(`, else it renders `0NaN` in every
/// zone). A horizontal bar never draws a time scale; a step line or area over a calendar grain reads as a band (`band_step`). The grain is the axis's, else the scaffold's where the budget dropped it.
#[allow(clippy::too_many_arguments)]
pub fn local_time_label_expr(context: &Context, chart_id: &str, fields: &CartesianChartFields, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, dataset: &Dataset, (horizontal, band_step): (bool, bool)) -> Result<Option<Diagnostic>, Diagnostic> {
    let Some(expr) = x_ladder.labels_expr() else { return Ok(None) };
    let stripped = QUOTED_STRING.replace_all(expr, "");
    let Some(accessor) = LOCAL_TIME_ACCESSOR.captures(&stripped).map(|c| c["accessor"].to_string()) else { return Ok(None) };
    let panels: Vec<&str> = fields.multiples.iter().flat_map(|multiples| [multiples.rows.as_deref(), multiples.columns.as_deref()]).flatten().collect();
    let resolution = x_filled_by_panel(context, dataset, x_field, family, x_ladder, band_step, &panels)?.0.resolution;
    let time_scale = resolution.vl_type == VegaType::Temporal && !horizontal;
    let unit = match resolution.grain {
        XGrain::Calendar(unit) => unit,
        XGrain::None if resolution.vl_type == VegaType::Temporal && !x_ladder.time_unit_set() => match resolution.fill_grain {
            XGrain::Calendar(unit) => unit,
            XGrain::None | XGrain::Part(_) => return Ok(None),
        },
        XGrain::None | XGrain::Part(_) => return Ok(None),
    };
    if !time_scale {
        let bare_time_format = accessor == "timeFormat" && !stripped.contains("toDate(");
        if bare_time_format || !dataset.rows.iter().any(|row| row.get(x_field).is_some_and(|v| !v.is_null())) {
            return Ok(None);
        }
    }
    let path = ["charts", chart_id, "style", "axis_x", "labels", "expr"].map(String::from).to_vec();
    Ok(Some(diag::warn_local_time_label_expr_on_bucketed_axis(chart_id, accessor, crate::x_errors::tu_name(unit)).at_path(ModelPath(path)).with_field(x_field)))
}

/// The calendar bucketing of a date x the x-type law reads as an ordinal axis (an authored `type: ordinal`): its
/// grain, whether the empty buckets between the first and the last are filled, and the rewrite of labeled buckets and
/// years to their ISO start. `None` over a time scale, and over an ordinal date no calendar grain explains: the engine draws that on
/// the time scale too (see `line::raw_date_x`; a scatter's panics, `scatter::time_x`).
pub struct Bucketing {
    pub unit: TimeUnit,
    pub fiscal_start: Option<Month>,
    pub fill_gaps: bool,
    pub rewritten: HashMap<String, String>,
}

/// Whether the axis is a band is the unfiltered law's verdict; whether its empty buckets are filled is the verdict over
/// the rows the fill would scaffold (`gap_fill_ordinal_time_per_panel` fills only where that still reads ordinal).
pub fn ordinal_bucketing(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>) -> Result<Option<Bucketing>, Diagnostic> {
    let (law, rewritten) = x_law(context, dataset, x_field, family, x_ladder, false)?;
    match (law.vl_type, law.grain) {
        (VegaType::Ordinal | VegaType::Nominal, XGrain::Calendar(unit)) => {
            let (filled, _) = x_filled(context, dataset, x_field, family, x_ladder, false)?;
            let fill = filled.filled.filter(|_| matches!(filled.resolution.vl_type, VegaType::Ordinal | VegaType::Nominal));
            Ok(Some(Bucketing { unit: fill.unwrap_or(unit), fiscal_start: x_ladder.fiscal_start(context), fill_gaps: fill.is_some(), rewritten }))
        }
        _ => Ok(None),
    }
}

/// The engine's gap fill of an ordinal date x (`gap_fill_ordinal_time`): one row per calendar bucket and series from the first
/// to the last, the missing ones written by the axis's `fill` (`null` included), each row keyed by the bucket holding it,
/// in chronological order. `None` where the axis fills no gap. `band_step` is the chart's literal `curve: step`. Under `multiples:`
/// each panel (`panels`, the partition fields) is filled on its own (`gap_fill_ordinal_time_per_panel`).
pub fn fill_calendar_buckets(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, (dims, panels): (&[&str], &[&str]), band_step: bool) -> Result<Option<Dataset>, Diagnostic> {
    let (filled, _) = x_filled_by_panel(context, dataset, x_field, family, x_ladder, band_step, panels)?;
    if !matches!(filled.resolution.vl_type, VegaType::Ordinal | VegaType::Nominal) {
        return Ok(None);
    }
    scaffold_rows(context, dataset, x_field, x_ladder, (dims, panels), filled.filled)
}

/// The partition fields of a chart's `multiples:`.
pub fn panel_fields(multiples: Option<&board_model::chart::MultiplesConfig>) -> Vec<&str> {
    multiples.into_iter().flat_map(|multiples| [multiples.rows.as_deref(), multiples.columns.as_deref()]).flatten().collect()
}

/// [`fill_calendar_buckets`] over a time scale: a bar's gap fill runs whatever scale the filled rows then resolve to
/// (`bar/time_x.rs::plot_rows`), so a continuous time scale plots the scaffold's rows too.
pub fn fill_time_buckets(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, (dims, panels): (&[&str], &[&str])) -> Result<Option<Dataset>, Diagnostic> {
    let (filled, _) = x_filled_by_panel(context, dataset, x_field, family, x_ladder, false, panels)?;
    scaffold_rows(context, dataset, x_field, x_ladder, (dims, panels), filled.filled)
}

/// A panel's key and its rows.
type Panel = (Vec<Value>, Vec<Map<String, Value>>);

/// One row per bucket and series for each panel's rows alone, the panels' rows pooled in chronological order. A series field that is
/// itself a partition field is constant within a panel, so nothing is left to cross-join over.
fn scaffold_rows(context: &Context, dataset: &Dataset, x_field: &str, x_ladder: &AxisLadder<'_>, (dims, panels): (&[&str], &[&str]), unit: Option<TimeUnit>) -> Result<Option<Dataset>, Diagnostic> {
    let fill = x_ladder.fill_mode();
    let Some(unit) = unit else { return Ok(None) };
    let fiscal = x_ladder.fiscal_start(context).map_or(1, Month::get);
    let dims: Vec<&str> = dims.iter().copied().filter(|dim| !panels.contains(dim)).collect();
    let mut groups: Vec<Panel> = Vec::new();
    for row in dataset.rows.iter() {
        let key: Vec<Value> = panels.iter().map(|field| row.get(*field).cloned().unwrap_or(Value::Null)).collect();
        match groups.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, held)) => held.push(row.clone()),
            None => groups.push((key, vec![row.clone()])),
        }
    }
    let mut rows = Vec::with_capacity(dataset.rows.len());
    for (key, held) in groups {
        let mut completed = crate::temporal::complete_ordinal_rows(context, &held, x_field, &dims, unit, fill.as_str(), fiscal)?;
        for row in &mut completed {
            for (field, value) in panels.iter().zip(&key) {
                row.insert((*field).to_string(), value.clone());
            }
        }
        rows.extend(completed);
    }
    // Disjoint panel ranges concatenate out of order; the buckets are date-only ISO strings, which sort as the dates do.
    if !panels.is_empty() {
        rows.sort_by_cached_key(|row| row_str(row, x_field));
    }
    empty_non_numeric_columns(dataset, &mut rows);
    // An interpolated cell is no integer: the column it fills is declared a float.
    let mut schema = dataset.schema.clone();
    for (column, declared) in &dataset.schema.0 {
        if *declared == column_types::ColumnType::Integer && rows.iter().any(|row| row.get(column).is_some_and(|cell| cell.as_f64().is_some() && !(cell.is_i64() || cell.is_u64()))) {
            schema = schema.with(column.clone(), column_types::ColumnType::Float);
        }
    }
    Ok(Some(Dataset { truncation: None, rows: rows.into(), schema, cell_text: Vec::new() }))
}


/// A synthesized row writes its fill in every column, a text, date or boolean column included: such a column no real row holds a
/// number in is left empty instead. A column declared numeric keeps the fill, all-null or not.
fn empty_non_numeric_columns(dataset: &Dataset, rows: &mut [Map<String, Value>]) {
    for (column, declared) in &dataset.schema.0 {
        if !declared.is_number() && !dataset.rows.iter().any(|row| row.get(column).is_some_and(Value::is_number)) {
            for row in rows.iter_mut().filter(|row| row.get(column).is_some_and(Value::is_number)) {
                row.insert(column.clone(), Value::Null);
            }
        }
    }
}

/// A quarterly date a fiscal start places inside another quarter's bucket is keyed by the bucket that encloses it,
/// ahead of every other law. `None` when no row moves. A line keys quarters alone; a bar keys
/// every grain.
pub fn rekey_to_enclosing_buckets(context: &Context, dataset: &Dataset, x_field: &str, family: &str, x_ladder: &AxisLadder<'_>, band_step: bool) -> Result<Option<Dataset>, Diagnostic> {
    let (filled, _) = x_filled(context, dataset, x_field, family, x_ladder, band_step)?;
    let (Some(unit), XGrain::Calendar(_)) = (filled.filled, filled.resolution.grain) else { return Ok(None) };
    if family != "bar" && unit != TimeUnit::YearQuarter {
        return Ok(None);
    }
    let fiscal = x_ladder.fiscal_start(context).map_or(1, Month::get);
    let rows = crate::temporal::rekey_rows(context, &dataset.rows, x_field, unit, fiscal, Some(crate::wide::RAW_X));
    Ok(rows.map(|rows| Dataset { truncation: dataset.truncation, rows: rows.into(), schema: dataset.schema.clone(), cell_text: dataset.cell_text.clone() }))
}

/// A dated band x: each row's bucket (its band's key) and hover header, and the domain of every calendar bucket
/// between the first and the last.
pub struct DateBands {
    pub keys: Vec<Key>,
    pub headers: Vec<String>,
    /// What each row's value label opens its hover with, where it is not the bar's own date: a time part's folded date. Empty: `headers`.
    pub label_headers: Vec<String>,
    /// The hover header of each band of the domain, by the date its bucket starts at: the head of a bucket no row falls in.
    pub bucket_headers: Vec<String>,
    pub domain: BandDomain,
    /// The bucket each layer x text falls in, and the date its hover opens with, by text.
    pub layer_buckets: HashMap<String, String>,
    pub layer_headers: HashMap<String, String>,
    /// The layer x texts that are no bucket's start: the engine places a point by its raw date, so these draw nothing.
    pub layer_off_start: HashSet<String>,
}

impl DateBands {
    /// The band each row stands in, an index into the domain.
    pub fn slots(&self) -> Result<Vec<usize>, Diagnostic> {
        self.keys
            .iter()
            .map(|key| self.domain.keys().iter().position(|seen| seen == key).ok_or_else(|| diag::err_internal("a dated row's bucket is in its band domain")))
            .collect()
    }
}

/// The bands of an x the one x-type law resolves to an ordinal calendar `unit`: every row keyed by the bucket
/// holding it, the buckets in date order with the empty ones between them when `fill_gaps`
/// (`complete_ordinal_time_series`), and each row's hover headed by the date it carried (`tooltip_header_date`
/// at the grain, or `header_spec` when the caller passes the board's redefinition). `texts` are the rows' x cells.
#[allow(clippy::too_many_arguments)]
pub fn date_bands(context: &Context, chart_id: &str, family: &str, x_field: &str, texts: &[String], layer_texts: &[String], (unit, fiscal_start): (TimeUnit, Option<Month>), fill_gaps: bool, header_spec: Option<&str>, rewritten: HashMap<String, String>) -> Result<DateBands, Diagnostic> {
    // `header_spec`, the board's redefined `date_<grain>` when the caller passes one (a bar's hover), names a date; else the grain's own header.
    let head = |(y, m, d): (i32, u8, u8), unit: TimeUnit| -> Result<String, Diagnostic> {
        match header_spec {
            Some(spec) => Ok(AuthoredTimeFormat::parse(context, family, Some(spec)).map_err(diag::err_internal)?.expect("bind validated the header format").text(context, y, m, d)),
            None => tooltip_header_date(context, (y, m, d), Some(unit)).map_err(diag::err_internal),
        }
    };
    let mut seen = HashSet::new();
    let distinct: Vec<String> = texts.iter().chain(layer_texts).filter(|text| seen.insert(text.as_str())).cloned().collect();
    // A fiscal start moves the buckets off the axis's own calendar flooring, so the rows stand at the dates they carry (a bar's
    // and a line's were keyed by their enclosing bucket before, `rekey_to_enclosing_buckets`), and the engine fills between
    // them, when it fills at all, at the grain they detect (a fiscal quarter's start is no calendar quarter's).
    if fiscal_start.is_some_and(|month| month.get() != 1) && unit.is_fiscal_sensitive() {
        let mut axis = TimeAxis::new(context.clone(), Grain::default(), rewritten.clone());
        let unreadable = |e: Unreadable| e.diagnostic(chart_id, x_field, family);
        distinct.iter().try_for_each(|text| axis.add(text)).map_err(unreadable)?;
        let at = |text: &String| axis.get(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")));
        let starts = texts.iter().map(|text| Ok(at(text)?.key.clone())).collect::<Result<Vec<_>, Diagnostic>>()?;
        let mut keys: Vec<String> = starts.clone();
        keys.extend(layer_texts.iter().map(|text| Ok(at(text)?.key.clone())).collect::<Result<Vec<_>, Diagnostic>>()?);
        keys.sort_unstable();
        keys.dedup();
        let grain = if fill_gaps { detect_time_unit(&axis.dates(&keys)).unwrap_or(unit) } else { unit };
        // The date each bucket starts at: the span's own instants where it fills; else the date of the first x text that fell in it, the buckets being those texts' own.
        let spanned: Vec<(String, (i32, u8, u8))> = if fill_gaps {
            let input = TimeInput { chart_id, family, x_field, time_unit: TimeUnitSetting::Unit(grain), grain_drop: None, fill_gaps, fiscal_start: fiscal_start.filter(|_| grain.is_fiscal_sensitive()), rewritten: HashMap::new() };
            time_domain(context, &keys, &input)?.ok_or_else(|| diag::err_internal(format!("a {family} with rows has an x to span")))?.buckets.iter().map(|bucket| (bucket.key.clone(), bucket.date)).collect()
        } else {
            let mut pairs = texts.iter().chain(layer_texts).map(|text| at(text).map(|instant| (instant.key.clone(), instant.date))).collect::<Result<Vec<_>, Diagnostic>>()?;
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            pairs.dedup_by(|a, b| a.0 == b.0);
            pairs
        };
        let buckets = spanned.iter().map(|(key, _)| key.clone()).collect();
        let bucket_headers = spanned.iter().map(|(_, date)| head(*date, grain)).collect::<Result<Vec<_>, Diagnostic>>()?;
        let headers = texts.iter().map(|text| head(at(text)?.date, grain)).collect::<Result<Vec<_>, Diagnostic>>()?;
        let domain = BandDomain::dated(buckets, grain, fiscal_start).map_err(|invalid| diag::err_internal(format!("a dated band domain is invalid: {invalid:?}")))?;
        let layer_buckets = layer_texts.iter().map(|text| Ok((text.clone(), at(text)?.key.clone()))).collect::<Result<HashMap<String, String>, Diagnostic>>()?;
        let layer_headers = layer_texts.iter().map(|text| Ok((text.clone(), head(at(text)?.date, grain)?))).collect::<Result<_, Diagnostic>>()?;
        // The rows stand at the dates they carry, so a layer date that falls in no bucket start has no place.
        let layer_off_start = layer_buckets.iter().filter(|(_, bucket)| !domain.text().contains(bucket)).map(|(text, _)| text.clone()).collect();
        return Ok(DateBands { keys: starts.into_iter().map(Key::Text).collect(), headers, label_headers: Vec::new(), bucket_headers, domain, layer_buckets, layer_headers, layer_off_start });
    }
    let input = TimeInput { chart_id, family, x_field, time_unit: TimeUnitSetting::Unit(unit), grain_drop: None, fill_gaps, fiscal_start, rewritten };
    // No x at all stands on no band, as a bar over no dates draws no mark.
    let Some(domain) = time_domain(context, &distinct, &input)? else {
        let domain = BandDomain::dated(Vec::new(), unit, fiscal_start).map_err(|invalid| diag::err_internal(format!("a dated band domain is invalid: {invalid:?}")))?;
        return Ok(DateBands { keys: Vec::new(), headers: Vec::new(), label_headers: Vec::new(), bucket_headers: Vec::new(), domain, layer_buckets: HashMap::new(), layer_headers: HashMap::new(), layer_off_start: HashSet::new() });
    };
    let at = |text: &String| domain.axis.get(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")));
    let keys = texts.iter().map(|text| Ok(Key::Text(at(text)?.key.clone()))).collect::<Result<Vec<_>, Diagnostic>>()?;
    let headers = texts.iter().map(|text| head(at(text)?.date, unit)).collect::<Result<Vec<_>, Diagnostic>>()?;
    let bucket_headers = domain.buckets.iter().map(|bucket| head(bucket.date, unit)).collect::<Result<Vec<_>, Diagnostic>>()?;
    let domain = BandDomain::dated(domain.buckets.iter().map(|bucket| bucket.key.clone()).collect(), unit, fiscal_start).map_err(|invalid| diag::err_internal(format!("a dated band domain is invalid: {invalid:?}")))?;
    let layer_buckets = layer_texts.iter().map(|text| Ok((text.clone(), at(text)?.key.clone()))).collect::<Result<_, Diagnostic>>()?;
    let layer_off_start = layer_texts.iter().map(|text| Ok((text, at(text)?))).collect::<Result<Vec<_>, Diagnostic>>()?.into_iter().filter(|(_, instant)| !instant.starts_its_bucket()).map(|(text, _)| text.clone()).collect();
    let layer_headers = layer_texts.iter().map(|text| Ok((text.clone(), head(at(text)?.date, unit)?))).collect::<Result<_, Diagnostic>>()?;
    Ok(DateBands { keys, headers, label_headers: Vec::new(), bucket_headers, domain, layer_buckets, layer_headers, layer_off_start })
}

/// The rows with each year or labeled bucket of `x_field` at its ISO start, and that rewrite by raw text.
type Rewritten<'a> = (Cow<'a, [Map<String, Value>]>, HashMap<String, String>);

/// A forced `nominal` x keeps its rows as written: the engine normalizes labeled buckets only otherwise.
pub(crate) fn rewritten_rows<'a>(dataset: &'a Dataset, x_field: &str, x_ladder: &AxisLadder<'_>) -> Result<Rewritten<'a>, Diagnostic> {
    if x_ladder.x_type() == Some("nominal") {
        return Ok((Cow::Borrowed(&dataset.rows[..]), HashMap::new()));
    }
    let law_rows = normalize_labeled_temporal(&dataset.schema, &dataset.rows, x_field).map_err(Diagnostic::refused)?;
    let rewritten = dataset
        .rows
        .iter()
        .zip(law_rows.iter())
        .map(|(raw, law)| (row_str(raw, x_field), row_str(law, x_field)))
        .filter(|(raw, law)| raw != law)
        .collect();
    Ok((law_rows, rewritten))
}

/// The x axis as the x-type law reads it on a chart the bind draws: the authored `type`, `time_unit: none`, `fill` and
/// fiscal start, no authored grain.
/// `authored_type` is `resolve_authored_x_type`: the `type` unless it is `auto`.
pub fn law_axis(context: &Context, x_ladder: &AxisLadder<'_>) -> XAxis<'static> {
    let raw_type = x_ladder.x_type();
    XAxis {
        time_unit: x_ladder.time_unit(),
        authored_type: raw_type.filter(|&authored| authored != "auto"),
        raw_type,
        fill: Some(x_ladder.fill_mode().as_str()),
        fiscal_year_start_month: x_ladder.fiscal_start(context).map_or(1, Month::get),
        max_ordinal_buckets: MAX_ORDINAL_BUCKETS,
    }
}

/// The time domain of the x `x_field` of a `family` chart over its `texts` (the x cells of the rows that
/// have one): the x-type law's verdict on the whole column, which must read as a time scale, then the
/// grain it settles on, dropped for the scaffold budget or authored `time_unit: none`.
#[allow(clippy::too_many_arguments)]
pub fn x_domain(context: &Context, chart_id: &str, family: &str, (law, rewritten): &XLaw, x_field: &str, x_ladder: &AxisLadder<'_>, (label_format, formats): (Option<&str>, crate::formats::Formats<'_>), texts: &[&str]) -> Result<TimeDomain, Diagnostic> {
    // An ordinal date no calendar grain explains draws on the time scale as a bare temporal one (`ordinal_bucketing`).
    if !matches!((law.vl_type, law.grain), (VegaType::Temporal, _) | (VegaType::Ordinal | VegaType::Nominal, XGrain::None)) {
        return Err(diag::err_internal(format!("a {family} time x reads a law that is not temporal")));
    }
    let time_unit = match law.grain {
        XGrain::Calendar(unit) => TimeUnitSetting::Unit(unit),
        XGrain::None => TimeUnitSetting::Absent,
        XGrain::Part(part) => TimeUnitSetting::Part(part),
    };
    let mut seen = HashSet::new();
    let distinct: Vec<String> = texts.iter().filter(|text| seen.insert(**text)).map(|text| text.to_string()).collect();
    // The grain is still read into the domain (`unit`); the reason says why the engine labels the
    // axis without it.
    let grain_drop = (law.grain == XGrain::None).then_some(match () {
        _ if law.vl_type == VegaType::Nominal => GrainDrop::AuthoredNominal,
        _ if x_ladder.time_unit_none() => GrainDrop::AuthoredNone,
        _ => GrainDrop::ScaffoldBudget,
    });
    let input = TimeInput { chart_id, family, x_field, time_unit, grain_drop, fill_gaps: false, fiscal_start: x_ladder.fiscal_start(context), rewritten: rewritten.clone() };
    let mut domain = time_domain(context, &distinct, &input)?.ok_or_else(|| diag::err_internal(format!("a {family} with rows has an x to span")))?;
    // An authored `scale.continuous.domain` pins the extent the scale spans (`authored_day_domain`).
    domain.pin(x_ladder.day_domain(family)?);
    // A bar's tooltip detects its own grain over the rows' dates, which an authored `time_unit` does not change.
    // A time part's tooltip names the grain it detects over the rows' dates (`header_tu`, `line/layout.rs`).
    if matches!(law.grain, XGrain::Part(_)) || family == "bar" && x_ladder.time_unit().is_some_and(|unit| unit != "none") {
        domain.header_unit = Some(detect(context, &distinct)?);
    }
    // Without a `labels.format`, the board's redefinition of the grain's `date_<grain>` name labels the axis
    // (`axis_time_format`); a line's datum date header takes it alone (`grain_format`); a scatter's keeps the grain's own text.
    let redefined = |unit: Option<TimeUnit>| redefined_grain_format(unit, formats);
    let labeling = match label_format {
        Some(spec) => Some(spec.to_string()),
        None => redefined(domain.unit)?,
    };
    domain.label_format = labeling.map(|spec| authored_time_format(context, family, &spec)).transpose()?;
    domain.header_format = redefined(domain.header_grain())?.map(|spec| authored_time_format(context, family, &spec)).transpose()?;
    Ok(domain)
}

/// The board's redefinition of the `date_<grain>` name of `unit`, as the spec its labels print through: `None` for a
/// grain the board leaves as the engine names it, and for a day.
pub fn redefined_grain_format(unit: Option<TimeUnit>, formats: crate::formats::Formats<'_>) -> Result<Option<String>, Diagnostic> {
    let name = match unit {
        Some(TimeUnit::Year) => "date_year",
        Some(TimeUnit::YearQuarter) => "date_quarter",
        Some(TimeUnit::YearMonth) => "date_month",
        Some(TimeUnit::YearWeek) => "date_week",
        Some(TimeUnit::YearMonthDate) | None => return Ok(None),
    };
    formats.defines(name).then(|| crate::formats::resolve_format(&crate::formats::AuthoredFormat::named(name), formats)).transpose()
}

/// The spec of an authored `labels.format` on a time axis, validated once (`AuthoredTimeFormat::parse`)
/// so the layout reads it without a second check. A number format on a time axis is the engine's
/// `ERR-LABEL-FORMAT-AXIS-MISMATCH`, which the x gates raise first (`x_errors::check`).
pub fn authored_time_format(context: &Context, family: &str, spec: &str) -> Result<String, Diagnostic> {
    // The directives the engine's gate rejects never leave normalize (`format_checks`).
    AuthoredTimeFormat::parse(context, family, Some(spec))
        .map_err(diag::err_internal)?
        .ok_or_else(|| diag::err_internal(format!("the x gates pass a {family} time axis no number format")))?;
    Ok(spec.to_string())
}

const DAY_MS: i64 = 86_400_000;
/// A header drops the time of day past two days of rows, unless the date alone would head two of them alike.
const HEADER_SPAN_MS: i64 = 2 * DAY_MS;

/// The first and last instant of a domain with a time of day, in whole milliseconds.
pub struct ClockExtent {
    pub first: i64,
    pub last: i64,
    /// Every value names an absolute instant (an offset or `Z`); none is a naive clock reading.
    pub absolute: bool,
}

impl TimeDomain {
    /// Pins the axis to an authored `domain` (`day_domain`), an unset end following the data's own.
    pub fn pin(&mut self, authored: Option<crate::style::axis::DayEnds>) {
        let days = || self.buckets.iter().filter(|b| !b.nan).map(|b| b.pos);
        let (first, last) = (days().fold(f64::INFINITY, f64::min), days().fold(f64::NEG_INFINITY, f64::max));
        self.pinned = authored.map(|(low, high)| (low.unwrap_or(first), high.unwrap_or(last)));
        self.ends = match authored {
            Some((low, high)) => crate::bound::PinEnds { open: [low.is_none(), high.is_none()] },
            None => crate::bound::PinEnds::default(),
        };
    }

    /// Whether the engine's axis has no extent to span: no grain detected over fewer than two distinct instants. Its scale is
    /// d3's degenerate one, which centers the datum, and the line family insets no edge pad over it (`bare_temporal` needs an extent).
    pub fn is_lone(&self) -> bool {
        let mut days = self.buckets.iter().filter(|bucket| !bucket.nan).map(|bucket| bucket.pos);
        self.unit.is_none() && days.next().is_none_or(|first| days.all(|day| day == first))
    }

    /// Joins the days annotations place at a point on x (`days`) to the axis as data: it spans them, and a grained
    /// axis gains the bucket of each past its data's first and last (`dates_outside`).
    pub fn widen(&mut self, days: &[f64]) -> Result<(), Diagnostic> {
        if let Some(unit) = self.grain() {
            let held: Vec<f64> = self.buckets.iter().map(|bucket| bucket.at).collect();
            let unread = |e: Unreadable| diag::err_internal(format!("an annotation date past the rows has no bucket: {e:?}"));
            for text in crate::time_axis::dates_outside(&held, days.iter().copied()).text {
                let key = self.axis.floor(&text, unit).map_err(unread)?;
                let instant = self.axis.read(&key).map_err(unread)?.clone();
                if self.buckets.iter().all(|bucket| bucket.key != key) {
                    self.buckets.push(instant);
                }
            }
            self.buckets.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        }
        self.anchored.extend(days);
        Ok(())
    }

    /// The grain the scale buckets its values by: `unit` unless the engine dropped it from the axis, which then
    /// draws every value at its instant.
    pub fn grain(&self) -> Option<TimeUnit> {
        self.unit.filter(|_| self.grain_drop.is_none())
    }

    /// The grain a tooltip header names: the scaffold budget's drop leaves it to the header's own detection, an
    /// authored `time_unit: none` takes it away.
    pub fn header_grain(&self) -> Option<TimeUnit> {
        if let Some(detected) = self.header_unit {
            return detected;
        }
        self.unit.filter(|_| !matches!(self.grain_drop, Some(GrainDrop::AuthoredNone | GrainDrop::AuthoredNominal)))
    }

    /// The text a datum's hover names for `date`: the board's redefined `date_<grain>` format, else the grain's own header.
    pub fn header_text(&self, context: &Context, (y, m, d): (i32, u8, u8)) -> Result<String, String> {
        match &self.header_format {
            Some(spec) => Ok(AuthoredTimeFormat::parse(context, "time axis", Some(spec)).map_err(|e| e.to_string())?.expect("bind validated the header format").text(context, y, m, d)),
            None => tooltip_header_date(context, (y, m, d), self.header_grain()),
        }
    }

    /// Whether every x is a timestamp that names an absolute instant, so its clock prints in the board zone.
    pub fn aware(&self) -> bool {
        self.buckets.iter().all(|b| b.absolute && b.iso.len() > 10)
    }

    /// `SubdaySource::extent`: the span of the values the engine reads a time of day off (a short date form is
    /// none), `None` without a time of day among them, with a mix of absolute and naive clocks, or with fewer
    /// than two instants.
    pub fn clock_extent(&self) -> Option<ClockExtent> {
        let instants = self.clock_instants()?;
        Some(ClockExtent { first: instants[0], last: instants[instants.len() - 1], absolute: self.buckets.iter().any(|b| b.iso.len() >= 10 && b.absolute) })
    }

    /// The distinct instants (ms since the epoch, ascending) [`Self::clock_extent`] spans.
    fn clock_instants(&self) -> Option<Vec<i64>> {
        let read: Vec<_> = self.buckets.iter().filter(|b| b.iso.len() >= 10).collect();
        if !read.iter().any(|b| b.timed) {
            return None;
        }
        let mut instants: Vec<i64> = read.iter().map(|b| (b.at * MS_PER_DAY).round() as i64).collect();
        instants.sort_unstable();
        instants.dedup();
        let absolute = read.iter().any(|b| b.absolute);
        if (absolute && read.iter().any(|b| !b.absolute)) || instants.len() < 2 {
            return None;
        }
        Some(instants)
    }

    /// [`Self::clock_extent`] as the axis ladders it: an authored domain's span stands for the data's (`SubdaySource::extent` reads
    /// the scale's own domain), where the tooltip header still reads the rows.
    pub fn axis_clock_extent(&self) -> Option<ClockExtent> {
        let extent = self.clock_extent()?;
        Some(match self.pinned {
            Some((lo, hi)) => ClockExtent { first: (lo * MS_PER_DAY).round() as i64, last: (hi * MS_PER_DAY).round() as i64, ..extent },
            None => extent,
        })
    }

    /// The tooltip header of a grainless axis over timed rows (`ClockHeader::of`): `None` for a grained axis, rows
    /// with no time of day and rows past two days that the date alone names apart, which read the date alone.
    pub fn clock_header(&self, context: &Context, hours24: bool) -> Result<Option<ClockHeader>, Diagnostic> {
        let Some(instants) = self.clock_instants().filter(|_| self.header_grain().is_none()) else {
            return Ok(None);
        };
        let seconds = instants.iter().any(|ms| ms.rem_euclid(60_000) / 1000 != 0);
        ClockHeader::of(context, &instants, seconds, self.aware(), hours24).map_err(diag::err_internal)
    }
}

/// How a tooltip names the time of timed rows lying within two days (`subday_header_for`), or of any span where a day
/// holds two of them: the time of day, with the date where the rows cross a midnight of the clock they print on.
#[derive(Clone, Copy, Debug)]
pub struct ClockHeader {
    hours24: bool,
    seconds: bool,
    aware: bool,
    dated: bool,
}

impl ClockHeader {
    /// The header over the distinct `instants` (ms since the epoch, ascending, at least one); `None` past two days
    /// when no day holds two of them, which then read the date alone. `seconds`: some row has a second; `aware`: the
    /// clock prints in the board zone.
    pub fn of(context: &Context, instants: &[i64], seconds: bool, aware: bool, hours24: bool) -> Result<Option<Self>, String> {
        let days = instants
            .iter()
            .map(|&ms| Ok(if aware { crate::time_zone::wall_ms(&context.zone, ms)? } else { ms }.div_euclid(DAY_MS)))
            .collect::<Result<Vec<i64>, String>>()?;
        let (first, last) = (instants[0], instants[instants.len() - 1]);
        let mut distinct = days.clone();
        distinct.sort_unstable();
        distinct.dedup();
        if last - first > HEADER_SPAN_MS && distinct.len() == days.len() {
            return Ok(None);
        }
        Ok(Some(Self { hours24, seconds, aware, dated: days[0] != days[days.len() - 1] }))
    }

    /// The header of the row at the instant `at` (days): its wall clock, in the board zone when the column is aware.
    pub fn text(self, context: &Context, at: f64) -> Result<String, String> {
        let at = if self.aware { crate::time_zone::wall_day(&context.zone, at)? } else { at };
        let moment = crate::table_dates::clock_moment(at)?;
        let seconds = if self.seconds { ":%S" } else { "" };
        let time = if self.hours24 {
            crate::table_dates::strftime(context, moment, &format!("%H:%M{seconds}"))?
        } else {
            let meridiem = crate::table_dates::strftime(context, moment, "%p")?.to_lowercase();
            format!("{}{meridiem}", crate::table_dates::strftime(context, moment, &format!("%-I:%M{seconds}"))?)
        };
        if !self.dated {
            return Ok(time);
        }
        Ok(format!("{}, {time}", crate::table_dates::strftime(context, moment, "%-d %b %Y")?))
    }
}

/// `detect_time_unit` over the distinct x texts.
pub fn detect(context: &Context, x: &[String]) -> Result<Option<TimeUnit>, Diagnostic> {
    let cells: Vec<Value> = x.iter().map(|text| Value::String(text.clone())).collect();
    crate::x_type::detect(context, &cells.iter().collect::<Vec<_>>()).map_err(Diagnostic::refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(fill_gaps: bool) -> TimeInput<'static> {
        TimeInput { chart_id: "c", family: "line", x_field: "d", time_unit: TimeUnitSetting::Absent, grain_drop: None, fill_gaps, fiscal_start: None, rewritten: Default::default() }
    }

    fn domain(context: &Context, dates: &[&str], input: &TimeInput) -> Option<TimeDomain> {
        let x: Vec<String> = dates.iter().map(|d| d.to_string()).collect();
        time_domain(context, &x, input).unwrap()
    }

    fn keys(d: &TimeDomain) -> Vec<&str> {
        d.buckets.iter().map(|b| b.key.as_str()).collect()
    }

    fn ms(iso: &str) -> i64 {
        (crate::time_axis::testing::day(iso) * MS_PER_DAY).round() as i64
    }

    #[test]
    fn a_synthesized_row_keeps_its_fill_in_a_numeric_column_and_empties_the_others() {
        let schema = column_types::ColumnTypes::default().with("n", column_types::ColumnType::Integer).with("s", column_types::ColumnType::String);
        let real = |s: &str| serde_json::from_str::<Map<String, Value>>(s).unwrap();
        let dataset = Dataset { rows: vec![real(r#"{"n": null, "s": "a"}"#)].into(), schema, ..Dataset::default() };
        let mut rows = vec![real(r#"{"n": 0, "s": 0}"#)];
        empty_non_numeric_columns(&dataset, &mut rows);
        assert_eq!(Value::Object(rows.remove(0)), serde_json::json!({"n": 0, "s": null}));
    }

    #[test]
    fn the_tooltip_header_names_the_time_within_two_days_and_the_date_across_midnight() {
        let context = &Context::default();
        let header = |first: &str, last: &str, hours24| ClockHeader::of(context, &[ms(first), ms(last)], false, false, hours24).unwrap();
        let within = header("2024-03-05T09:00:00", "2024-03-05T17:30:00", false).unwrap();
        assert_eq!(within.text(context, ms("2024-03-05T17:30:00") as f64 / MS_PER_DAY).unwrap(), "5:30pm");
        let across = ClockHeader::of(context, &[ms("2024-03-05T23:00:00"), ms("2024-03-06T01:15:30")], true, false, true).unwrap().unwrap();
        assert_eq!(across.text(context, ms("2024-03-06T01:15:30") as f64 / MS_PER_DAY).unwrap(), "6 Mar 2024, 01:15:30");
        assert!(header("2024-03-05T09:00:00", "2024-03-09T09:00:00", false).is_none(), "more than 48 hours reads the date alone");
    }

    #[test]
    fn past_two_days_the_header_keeps_the_time_while_a_day_holds_two_rows() {
        let context = &Context::default();
        let header = |rows: &[String]| {
            let dates: Vec<&str> = rows.iter().map(String::as_str).collect();
            let domain = domain(context, &dates, &input(false)).unwrap();
            domain.clock_header(context, false).unwrap().map(|clock| clock.text(context, ms(dates[1]) as f64 / MS_PER_DAY).unwrap())
        };
        let half_hourly: Vec<String> = (0..336).map(|i| format!("2026-12-{:02}T{:02}:{:02}:00", 1 + (i + 1) / 48, (i + 1) % 48 / 2, (i + 1) % 2 * 30)).collect();
        assert_eq!(header(&half_hourly).as_deref(), Some("1 Dec 2026, 1:00am"));
        let daily: Vec<String> = (1..=7).map(|d| format!("2026-12-{d:02}T09:00:00")).collect();
        assert_eq!(header(&daily), None, "one row a day over a week reads the date alone");
    }

    #[test]
    fn an_aware_header_reads_the_board_zone_across_a_dst_change() {
        let context = &Context::in_zone("America/New_York");
        let at = |iso: &str| ms(iso) as f64 / MS_PER_DAY;
        let header = ClockHeader::of(context, &[ms("2024-03-10T05:00:00Z"), ms("2024-03-10T09:00:00Z")], false, true, true).unwrap().unwrap();
        let texts: Vec<String> = (5..10).map(|h| header.text(context, at(&format!("2024-03-10T{h:02}:00:00Z"))).unwrap()).collect();
        assert_eq!(texts, ["00:00", "01:00", "03:00", "04:00", "05:00"]);
        // 03:00Z to 05:00Z crosses New York's midnight: the header names the date.
        let crossing = ClockHeader::of(context, &[ms("2024-03-10T03:00:00Z"), ms("2024-03-10T05:00:00Z")], false, true, true).unwrap().unwrap();
        assert_eq!(crossing.text(context, at("2024-03-10T03:00:00Z")).unwrap(), "9 Mar 2024, 22:00");
    }

    #[test]
    fn the_grain_is_detected_from_every_distinct_date() {
    let context = &Context::default();
        let unit = |dates: &[&str]| domain(context, dates, &input(false)).map(|d| d.unit);
        assert_eq!(unit(&["2024-01-01", "2025-01-01"]), Some(Some(TimeUnit::Year)));
        assert_eq!(unit(&["2024-01-01", "2024-04-01", "2024-05-01"]), Some(Some(TimeUnit::YearMonth)));
        assert_eq!(unit(&["2024-01-03", "2024-01-04"]), Some(Some(TimeUnit::YearMonthDate)));
        assert_eq!(unit(&["2024-01-03"]), Some(None));
    }

    #[test]
    fn fill_adds_every_empty_bucket_and_no_fill_keeps_the_present_ones() {
    let context = &Context::default();
        let dates = ["2024-01-01", "2024-04-01", "2024-02-01"];
        assert_eq!(keys(&domain(context, &dates, &input(true)).unwrap()), ["2024-01-01", "2024-02-01", "2024-03-01", "2024-04-01"]);
        assert_eq!(keys(&domain(context, &dates, &input(false)).unwrap()), ["2024-01-01", "2024-02-01", "2024-04-01"]);
    }

    #[test]
    fn a_value_is_keyed_by_the_bucket_holding_it_and_a_fiscal_start_moves_the_quarters() {
    let context = &Context::default();
        let authored = TimeInput { time_unit: TimeUnitSetting::Unit(TimeUnit::YearMonth), ..input(false) };
        assert_eq!(keys(&domain(context, &["2024-01-31", "2024-02-29"], &authored).unwrap()), ["2024-01-01", "2024-02-01"]);
        let fiscal = TimeInput {
            time_unit: TimeUnitSetting::Unit(TimeUnit::YearQuarter),
            fiscal_start: Some(Month::new(2).unwrap()),
            ..input(true)
        };
        // A February start puts January in the quarter that began the previous November.
        assert_eq!(keys(&domain(context, &["2024-01-15", "2024-05-20"], &fiscal).unwrap()), ["2023-11-01", "2024-02-01", "2024-05-01"]);
    }

    #[test]
    fn a_continuous_axis_keeps_its_values_by_instant() {
    let context = &Context::default();
        let d = domain(context, &["2024-03-05", "2024-01-02T10:30:00"], &input(true)).unwrap();
        assert_eq!(d.unit, None);
        assert_eq!(keys(&d), ["2024-01-02T10:30:00", "2024-03-05"]);
    }

    #[test]
    fn ten_percent_unparseable_refuses_in_detections_words_fewer_name_no_date() {
    let context = &Context::default();
        let ten: Vec<String> = ["2024-01-01", "2024-02-01", "2024-03-01", "2024-04-01", "2024-05-01", "2024-06-01", "2024-07-01", "2024-08-01", "2024-09-01", "soon"]
            .iter().map(|d| d.to_string()).collect();
        let err = time_domain(context, &ten, &input(false)).unwrap_err();
        assert!(err.contains("Couldn't auto-detect timeUnit: \u{2265}10% unparseable date values: ['soon']. Set style.axis_x.time_unit"));
        let eleven: Vec<String> = ten.iter().cloned().chain(["2024-10-01".to_string()]).collect();
        let err = time_domain(context, &eleven, &input(false)).unwrap_err();
        assert_eq!(err.registered().unwrap().id, "ERR-X-VALUE-NOT-A-DATE");
        let authored = TimeInput { time_unit: TimeUnitSetting::Unit(TimeUnit::YearMonth), ..input(false) };
        let err = time_domain(context, &ten, &authored).unwrap_err();
        assert_eq!(err.registered().unwrap().id, "ERR-X-VALUE-NOT-A-DATE");
    }

    #[test]
    fn auto_and_absent_bind_one_domain_but_only_auto_counts_as_set() {
    let context = &Context::default();
        let dates = ["2024-01-01", "2024-02-01", "2024-04-01"];
        let auto = TimeInput { time_unit: TimeUnitSetting::Auto, ..input(true) };
        let (a, b) = (domain(context, &dates, &input(true)).unwrap(), domain(context, &dates, &auto).unwrap());
        assert_eq!((a.unit, keys(&a)), (b.unit, keys(&b)));
        assert!(!TimeUnitSetting::Absent.is_set());
        assert!(TimeUnitSetting::Auto.is_set() && TimeUnitSetting::Unit(TimeUnit::Year).is_set());
    }

    #[test]
    fn a_dropped_grain_is_flagged_with_its_reason_and_keeps_the_grain_it_dropped() {
    let context = &Context::default();
        let dates = ["2024-01-01", "2024-02-01", "2024-04-01"];
        let kept = |drop| {
            let d = domain(context, &dates, &TimeInput { grain_drop: drop, ..input(false) }).unwrap();
            (d.unit, d.grain_drop)
        };
        let month = Some(TimeUnit::YearMonth);
        assert_eq!(kept(None), (month, None));
        assert_eq!(kept(Some(GrainDrop::ScaffoldBudget)), (month, Some(GrainDrop::ScaffoldBudget)));
        assert_eq!(kept(Some(GrainDrop::AuthoredNone)), (month, Some(GrainDrop::AuthoredNone)));
    }

    /// The engine's dropped-grain axis is a continuous time scale: a row stands at its instant, not at the start of
    /// the bucket whose grain the axis still reads its labels by.
    #[test]
    fn a_dropped_grain_axis_places_each_value_at_its_instant() {
    let context = &Context::default();
        let dates = ["2024-01-03", "2024-01-10", "2024-01-17"];
        let bucketed = domain(context, &dates, &input(false)).unwrap();
        assert_eq!(keys(&bucketed), ["2023-12-31", "2024-01-07", "2024-01-14"]);
        for drop in [GrainDrop::ScaffoldBudget, GrainDrop::AuthoredNone] {
            let dropped = domain(context, &dates, &TimeInput { grain_drop: Some(drop), ..input(false) }).unwrap();
            assert_eq!((dropped.unit, keys(&dropped)), (Some(TimeUnit::YearWeek), dates.to_vec()), "{drop:?}");
            assert!(dropped.buckets.iter().all(|b| b.pos == b.at), "{drop:?}");
            assert_eq!(dropped.grain(), None);
        }
        assert_eq!(bucketed.grain(), Some(TimeUnit::YearWeek));
    }

    /// The tooltip header detects its own grain (`header_tooltip_field`): the scaffold budget leaves it, an authored
    /// `none` takes it away.
    #[test]
    fn the_header_keeps_the_grain_the_scaffold_budget_dropped_and_not_an_authored_none() {
    let context = &Context::default();
        let dates = ["2024-01-01", "2024-02-01", "2024-04-01"];
        let header = |drop| domain(context, &dates, &TimeInput { grain_drop: drop, ..input(false) }).unwrap().header_grain();
        assert_eq!(header(None), Some(TimeUnit::YearMonth));
        assert_eq!(header(Some(GrainDrop::ScaffoldBudget)), Some(TimeUnit::YearMonth));
        assert_eq!(header(Some(GrainDrop::AuthoredNone)), None);
    }

    #[test]
    fn an_axis_with_no_grain_has_none_to_drop() {
    let context = &Context::default();
        let x = vec!["2024-01-03".to_string()];
        let input = TimeInput { grain_drop: Some(GrainDrop::AuthoredNone), ..input(false) };
        let domain = time_domain(context, &x, &input).unwrap().unwrap();
        assert_eq!((domain.unit, domain.grain_drop), (None, None));
    }
}
