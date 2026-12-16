//! The one law that decides a cartesian x axis's scale type, pinned by
//! `tests/it/x_type_recording.json`.

use crate::context::Context;
use std::collections::{BTreeSet, HashSet};

use column_types::ColumnTypes;
use diagnostic::Diagnostic;
use pyrepr::py_str_repr;
use serde_json::{Map, Value};

use crate::rows::{py_scalar_key, PyKey};
use crate::temporal::{
    complete_buckets, detect_time_unit, floor_to_bucket_start, infer_vega_type, parse_authored_time_unit,
    parse_bucket_string, TimePart, TimeUnit, VegaType,
};
use crate::time_axis::{clock_fields, date_text_day, Dates};
use d3rs::calendar::{civil_from_days, days_from_civil, days_in_month};

type Row = Map<String, Value>;

/// What the law reads off the resolved x axis.
pub struct XAxis<'a> {
    /// Authored `axis_x.time_unit`: a calendar grain, `none`, or a time part.
    pub time_unit: Option<&'a str>,
    /// `resolve_authored_x_type`: `axis_x.type`, or `temporal` from `scale.type`.
    pub authored_type: Option<&'a str>,
    /// Authored `axis_x.type`, unresolved (`gap_fill_ordinal_time` reads it raw).
    pub raw_type: Option<&'a str>,
    /// `axis_x.fill`: how missing buckets are filled.
    pub fill: Option<&'a str>,
    pub fiscal_year_start_month: u8,
    /// The most empty buckets the ordinal scaffold may synthesize beyond the occupied ones
    /// (`core/constants/axis.py::MAX_ORDINAL_BUCKETS`).
    pub max_ordinal_buckets: usize,
}

impl XAxis<'_> {
    /// The rows the law reads: verbatim on a nominal axis, which never reads
    /// its values as dates, else with a labeled or year-shaped x rewritten to
    /// ISO dates (`normalize_labeled_temporal`).
    pub fn law_rows<'r>(
        &self,
        types: &ColumnTypes,
        rows: &'r [Row],
        x_field: &str,
    ) -> Result<std::borrow::Cow<'r, [Row]>, String> {
        if self.is_nominal() {
            return Ok(std::borrow::Cow::Borrowed(rows));
        }
        crate::temporal::normalize_labeled_temporal(types, rows, x_field)
    }

    /// `axis_x.type: nominal`: the values are plain categories, never dates.
    pub fn is_nominal(&self) -> bool {
        self.authored_type == Some("nominal")
    }

    /// `gap_fill_ordinal_time` returns rows (so the chart's base spec carries its own data)
    /// when it fires, whether it builds the scaffold or only sorts and canonicalizes.
    pub fn rewrites_rows(&self, resolution: &XResolution) -> bool {
        if self.authored_type == Some("temporal") || self.time_unit == Some("none") {
            return false;
        }
        if !matches!(self.raw_type, None | Some("auto") | Some("ordinal")) {
            return false;
        }
        matches!(resolution.fill_grain, Grain::Calendar(_))
    }

    /// `gap_fill_ordinal_time`: whether the ordinal scaffold is built (bucket
    /// placement and missing-bucket synthesis) for this resolution.
    pub fn fills_gaps(&self, resolution: &XResolution) -> bool {
        // A continuous temporal scale under `fill: null` synthesizes no buckets.
        let continuous = self.fill == Some("null")
            && matches!(self.raw_type, None | Some("auto"))
            && self.time_unit.is_none()
            && resolution.vl_type == VegaType::Temporal;
        self.rewrites_rows(resolution) && !continuous
    }
}

/// The grain the axis ends up with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grain {
    None,
    Calendar(TimeUnit),
    /// A cyclic time part (`monthofyear`, ...): always temporal.
    Part(TimePart),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XResolution {
    pub vl_type: VegaType,
    pub from_data: VegaType,
    pub grain: Grain,
    /// The grain the gap-fill scaffold buckets by: authored, else detected
    /// from a temporal column, and kept even where the axis then drops it for
    /// being over the scaffold budget.
    pub fill_grain: Grain,
}

/// The x axis as `bar.py` resolves it: the law routes the gap fill on the
/// rows as they are, the fill runs per panel over each panel's own range, and
/// the law resolves again on the filled rows.
pub struct FilledX {
    /// The verdict over the filled rows (the rows themselves when no fill ran).
    pub resolution: XResolution,
    /// The grain of the ordinal scaffold, when one was built.
    pub filled: Option<TimeUnit>,
    /// One row per bucket and panel carrying the x (and panel) cells the fill
    /// writes; empty when no fill ran.
    pub scaffold: Vec<Row>,
}

/// `complete_ordinal_time_series`'s buckets, one row per bucket and panel.
pub fn scaffold_rows(context: &Context, rows: &[Row], x_field: &str, panel_fields: &[&str], tu: TimeUnit, fiscal_start: u8) -> Vec<Row> {
    let mut panels: Vec<(Vec<PyKey>, Vec<Value>, Vec<String>)> = Vec::new();
    for row in rows {
        let Some(text) = row.get(x_field).and_then(Value::as_str) else { continue };
        let key: Vec<PyKey> = panel_fields.iter().map(|f| py_cell_key(row.get(*f))).collect();
        let at = match panels.iter().position(|(k, _, _)| *k == key) {
            Some(at) => at,
            None => {
                let cells = panel_fields.iter().map(|f| row.get(*f).cloned().unwrap_or(Value::Null)).collect();
                panels.push((key, cells, Vec::new()));
                panels.len() - 1
            }
        };
        if !panels[at].2.iter().any(|d| d == text) {
            panels[at].2.push(text.to_string());
        }
    }
    let mut scaffold: Vec<Row> = Vec::new();
    for (_, cells, domain) in &panels {
        for bucket in complete_buckets(&Dates::read(context, domain), tu, fiscal_start).text {
            let mut row = Row::from_iter([(x_field.to_string(), Value::String(bucket))]);
            for (f, cell) in panel_fields.iter().zip(cells) {
                row.insert((*f).to_string(), cell.clone());
            }
            scaffold.push(row);
        }
    }
    scaffold
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_filled_x(context: &Context, 
    types: &ColumnTypes,
    rows: &[Row],
    x_field: &str,
    axis: &XAxis,
    mark: &str,
    band_step: bool,
    panel_fields: &[&str],
) -> Result<FilledX, String> {
    let routed = resolve_cartesian_x_type(context, types, rows, x_field, axis, mark, band_step, panel_fields)?;
    let Grain::Calendar(tu) = routed.fill_grain else { return Ok(FilledX { resolution: routed, filled: None, scaffold: Vec::new() }) };
    if !axis.fills_gaps(&routed) {
        return Ok(FilledX { resolution: routed, filled: None, scaffold: Vec::new() });
    }
    let scaffold = scaffold_rows(context, rows, x_field, panel_fields, tu, axis.fiscal_year_start_month);
    let resolution = resolve_cartesian_x_type(context, types, &scaffold, x_field, axis, mark, band_step, panel_fields)?;
    Ok(FilledX { resolution, filled: Some(tu), scaffold })
}

/// A real ISO date or datetime (`fromisoformat` rejects an
/// impossible calendar day or clock), or a labeled bucket's first day. A bare
/// year is neither. A naive datetime keeps its wall clock; one carrying `Z` or an
/// offset is an instant, read on the board zone's wall clock. The flag says that
/// clock's hour, minute or second is nonzero.
pub fn parse_date(context: &Context, s: &str) -> Option<((i32, u8, u8), bool)> {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let iso = digits(0..4) && b.get(4) == Some(&b'-') && digits(5..7) && b.get(7) == Some(&b'-') && digits(8..10);
    if iso && (b.len() == 10 || matches!(b[10], b'T' | b' ')) {
        let (year, month, day): (i32, u8, u8) = (s[0..4].parse().ok()?, s[5..7].parse().ok()?, s[8..10].parse().ok()?);
        if year == 0 || !(1..=12).contains(&month) || day == 0 || u32::from(day) > days_in_month(year, u32::from(month)) {
            return None;
        }
        let sub_daily = if b.len() == 10 { false } else { iso_clock(&s[11..])? };
        if crate::time_zone::is_aware(s) {
            const DAY_MS: i64 = 86_400_000;
            let wall = crate::time_zone::wall_day(&context.zone, date_text_day(s)?).ok()?;
            let ms = (wall * DAY_MS as f64).round() as i64;
            return Some((civil_from_days(ms.div_euclid(DAY_MS)), ms.rem_euclid(DAY_MS) >= 1000));
        }
        return Some(((year, month, day), sub_daily));
    }
    parse_bucket_string(s).map(|(y, m, d)| ((y, m as u8, d as u8), false))
}

/// The time of day `datetime.fromisoformat` (Python 3.11+) accepts after the
/// date: `HH`, `HH:MM`, `HH:MM:SS[.f+]` or the basic form, then an optional
/// `Z` or `+HH[:MM[:SS[.f+]]]` offset. `Some(nonzero)` says whether the wall
/// clock's hour, minute or second is nonzero.
fn iso_clock(text: &str) -> Option<bool> {
    let end = text.find(['Z', '+', '-']).unwrap_or(text.len());
    let (clock, offset) = text.split_at(end);
    let [hour, minute, second] = clock_fields(clock, 23)?;
    match offset.as_bytes().first() {
        None => {}
        Some(b'Z') if offset.len() == 1 => {}
        Some(b'+' | b'-') => {
            clock_fields(&offset[1..], 23)?;
        }
        _ => return None,
    }
    Some(hour != 0 || minute != 0 || second != 0)
}

/// An x law's error as a diagnostic: the timeUnit detection raises a `ValueError` out of the engine's resolve, which is the
/// chart's own error card; any other text is a shape the engine does not model.
pub fn x_law_error(message: String) -> Diagnostic {
    if message.starts_with("Couldn't auto-detect timeUnit") {
        Diagnostic::raised_by_resolve(format!("ValueError: {message}"))
    } else {
        Diagnostic::refused(message)
    }
}

/// `detect_time_unit` over the distinct non-null cells: raises at 10% or more unparseable ones, naming up to five.
pub fn detect(context: &Context, cells: &[&Value]) -> Result<Option<TimeUnit>, String> {
    let mut seen = HashSet::new();
    let distinct: Vec<&str> = cells.iter().filter_map(|c| c.as_str()).filter(|cell| seen.insert(*cell)).collect();
    let mut seen_other = HashSet::new();
    let others: Vec<&Value> = cells.iter().copied().filter(|c| !c.is_null() && !c.is_string()).filter(|c| seen_other.insert(py_scalar_key(c))).collect();
    let total = distinct.len() + others.len();
    if total < 2 {
        return Ok(None);
    }
    let parsed: Vec<_> = distinct.iter().map(|s| parse_date(context, s)).collect();
    let bad: Vec<String> = distinct.iter().zip(&parsed).filter(|(_, p)| p.is_none()).map(|(s, _)| py_str_repr(s)).chain(others.iter().map(|c| c.to_string())).collect();
    if !bad.is_empty() && bad.len() * 10 >= total {
        let examples = bad.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        return Err(format!("Couldn't auto-detect timeUnit: \u{2265}10% unparseable date values: [{examples}]. Set style.axis_x.time_unit explicitly or fix the query."));
    }
    let parsed: Vec<((i32, u8, u8), bool)> = parsed.into_iter().flatten().collect();
    if parsed.len() < 2 || parsed.iter().any(|(_, sub_daily)| *sub_daily) {
        return Ok(None);
    }
    let dates = Dates {
        text: parsed.iter().map(|((y, m, d), _)| format!("{y:04}-{m:02}-{d:02}")).collect(),
        day: parsed.iter().map(|&((y, m, d), _)| Some(days_from_civil(y, m, d) as f64)).collect(),
        date: parsed.iter().map(|&(date, _)| Some(date)).collect(),
    };
    Ok(detect_time_unit(&dates))
}

/// A bucket start's position on its grain's ladder.
fn bucket_index(start: (i32, u8, u8), tu: TimeUnit) -> i64 {
    let (y, m, d) = start;
    let months = |step: i64| (i64::from(y) * 12 + i64::from(m) - 1).div_euclid(step);
    match tu {
        TimeUnit::Year => months(12),
        TimeUnit::YearQuarter => months(3),
        TimeUnit::YearMonth => months(1),
        // `date.toordinal()` is the proleptic day count from 0001-01-01 = 1.
        TimeUnit::YearWeek => (days_from_civil(y, m, d) + 719_163).div_euclid(7),
        TimeUnit::YearMonthDate => days_from_civil(y, m, d) + 719_163,
    }
}

/// `ordinal_scaffold_within_budget`: banding the panels at `tu` stays legible
/// while the synthesized empty buckets do not outnumber
/// `max(occupied, max_ordinal_buckets)`.
fn scaffold_within_budget(context: &Context, panels: &[Vec<&Value>], tu: TimeUnit, max_ordinal_buckets: usize) -> bool {
    let mut spans: Vec<(i64, i64)> = Vec::new();
    let mut occupied: BTreeSet<(i32, u8, u8)> = BTreeSet::new();
    for cells in panels {
        let distinct: BTreeSet<(i32, u8, u8)> = cells
            .iter()
            .filter_map(|c| c.as_str())
            .filter_map(|c| parse_date(context, c).map(|(date, _)| date))
            .map(|date| floor_to_bucket_start(date, tu, 1))
            .collect();
        let (Some(&first), Some(&last)) = (distinct.first(), distinct.last()) else { continue };
        spans.push((bucket_index(first, tu), bucket_index(last, tu)));
        occupied.extend(distinct);
    }
    // The band scale is shared: a bucket two panels cover is one band.
    spans.sort_unstable();
    let mut total_bands = 0;
    let mut merged_hi: Option<i64> = None;
    for (lo, hi) in spans {
        let start = merged_hi.map_or(lo, |m| if lo > m { lo } else { m + 1 });
        if hi >= start {
            total_bands += hi - start + 1;
        }
        merged_hi = Some(merged_hi.map_or(hi, |m| m.max(hi)));
    }
    let occupied = occupied.len() as i64;
    total_bands - occupied <= occupied.max(max_ordinal_buckets as i64)
}

pub fn py_cell_key(value: Option<&Value>) -> PyKey {
    value.map_or(PyKey::None, py_scalar_key)
}

/// `resolve_cartesian_x_type`: the emitted VL type, the type the data alone
/// implies, and the calendar grain. `rows` carry the x column as the emitter
/// sees it (labeled buckets already rewritten to ISO dates).
#[allow(clippy::too_many_arguments)]
pub fn resolve_cartesian_x_type(context: &Context, 
    types: &ColumnTypes,
    rows: &[Row],
    x_field: &str,
    axis: &XAxis,
    mark: &str,
    band_step: bool,
    panel_fields: &[&str],
) -> Result<XResolution, String> {
    let from_data = infer_vega_type(types, rows, x_field)?;
    if axis.is_nominal() {
        return Ok(XResolution { vl_type: VegaType::Nominal, from_data, grain: Grain::None, fill_grain: Grain::None });
    }
    let cells: Vec<&Value> = rows.iter().filter_map(|row| row.get(x_field)).collect();
    let grain = match axis.time_unit {
        None => match from_data {
            VegaType::Temporal => detect(context, &cells)?.map_or(Grain::None, Grain::Calendar),
            VegaType::Ordinal => detect(context, &cells).ok().flatten().map_or(Grain::None, Grain::Calendar),
            _ => Grain::None,
        },
        Some(name) => match parse_authored_time_unit(name) {
            Some(unit) => Grain::Calendar(unit),
            None => TimePart::parse(name).map_or(Grain::None, Grain::Part),
        },
    };
    if mark == "heatmap" {
        return Ok(XResolution { vl_type: VegaType::Nominal, from_data, grain, fill_grain: Grain::None });
    }
    let authored_none = axis.time_unit == Some("none");
    let scaffold_ok = match grain {
        Grain::Calendar(tu) if axis.time_unit.is_none() => {
            let mut groups: Vec<(Vec<PyKey>, Vec<&Value>)> = Vec::new();
            for row in rows.iter().filter(|row| row.contains_key(x_field)) {
                let key: Vec<PyKey> = panel_fields.iter().map(|f| py_cell_key(row.get(*f))).collect();
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, cells)) => cells.push(&row[x_field]),
                    None => groups.push((key, vec![&row[x_field]])),
                }
            }
            let panels: Vec<Vec<&Value>> = groups.into_iter().map(|(_, cells)| cells).collect();
            scaffold_within_budget(context, &panels, tu, axis.max_ordinal_buckets)
        }
        _ => true,
    };
    let mut vl_type = if axis.authored_type == Some("temporal") || authored_none || matches!(grain, Grain::Part(_)) {
        VegaType::Temporal
    } else if axis.authored_type == Some("ordinal") {
        VegaType::Ordinal
    } else if let Grain::Calendar(tu) = grain {
        if band_step {
            VegaType::Ordinal
        } else if matches!(mark, "line" | "area" | "scatter") {
            VegaType::Temporal
        } else if matches!(tu, TimeUnit::YearWeek | TimeUnit::YearMonthDate) {
            if scaffold_ok { VegaType::Ordinal } else { VegaType::Temporal }
        } else {
            let distinct: HashSet<PyKey> = rows
                .iter()
                .filter(|row| row.contains_key(x_field))
                .map(|row| py_cell_key(row.get(x_field)))
                .collect();
            if scaffold_ok && distinct.len() <= axis.max_ordinal_buckets { VegaType::Ordinal } else { VegaType::Temporal }
        }
    } else {
        from_data
    };
    let fill_grain = if axis.time_unit.is_none() && from_data != VegaType::Temporal { Grain::None } else { grain };
    // A continuous scale carrying an over-budget grain drops the grain.
    let grain = if vl_type == VegaType::Temporal && !scaffold_ok { Grain::None } else { grain };
    if vl_type == VegaType::Temporal
        && matches!(grain, Grain::Calendar(TimeUnit::Year | TimeUnit::YearQuarter))
        && axis.fiscal_year_start_month != 1
    {
        vl_type = VegaType::Ordinal;
    }
    Ok(XResolution { vl_type, from_data, grain, fill_grain })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaffold_budget_counts_synthesized_slots_against_the_larger_of_distinct_and_the_cap() {
    let context = &Context::default();
        let within = |dates: &[String], tu| {
            let cells: Vec<Value> = dates.iter().map(|d| Value::from(d.as_str())).collect();
            scaffold_within_budget(context, &[cells.iter().collect()], tu, 60)
        };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // Four weeks present over a 20-week span: 16 empty are within max(4, 60).
        assert!(within(&s(&["2025-01-06", "2025-02-03", "2025-04-07", "2025-05-19"]), TimeUnit::YearWeek));
        // Two dailies a year apart: 363 empty are over max(2, 60).
        assert!(!within(&s(&["2025-01-01", "2026-01-01"]), TimeUnit::YearMonthDate));
        // The boundary is inclusive: 61 days apart synthesize exactly 60.
        assert!(within(&s(&["2025-01-01", "2025-03-03"]), TimeUnit::YearMonthDate));
        assert!(!within(&s(&["2025-01-01", "2025-03-04"]), TimeUnit::YearMonthDate));
        // Past the cap the distinct count is the budget: 200 weekly points over
        // a 299-week span synthesize 99, within 200.
        let sparse: Vec<String> = (0..200)
            .map(|i| {
                let (y, m, d) = civil_from_days(days_from_civil(2020, 1, 6) + 7 * (i + i / 2));
                format!("{y:04}-{m:02}-{d:02}")
            })
            .collect();
        assert!(within(&sparse, TimeUnit::YearWeek));
    }

    #[test]
    fn irregular_iso_dates_are_continuous_time_with_no_bands() {
    let context = &Context::default();
        let rows: Vec<Row> = ["2024-01-03", "2024-03-19", "2024-07-30"]
            .iter()
            .map(|d| Row::from_iter([("x".to_string(), Value::from(*d))]))
            .collect();
        let axis = XAxis { time_unit: None, authored_type: None, raw_type: None, fill: Some("null"), fiscal_year_start_month: 1, max_ordinal_buckets: 60 };
        let bar = resolve_cartesian_x_type(context, &ColumnTypes::default().with("x", column_types::ColumnType::String), &rows, "x", &axis, "bar", false, &[]).unwrap();
        assert_eq!((bar.vl_type, bar.grain), (VegaType::Temporal, Grain::None));
    }

    #[test]
    fn a_nominal_axis_reads_month_names_verbatim_as_categories() {
    let context = &Context::default();
        let rows: Vec<Row> = ["Oct 2025", "Nov", "Dec", "Jan 2026"]
            .iter()
            .map(|d| Row::from_iter([("x".to_string(), Value::from(*d))]))
            .collect();
        let types = ColumnTypes::default().with("x", column_types::ColumnType::String);
        let auto = XAxis { time_unit: None, authored_type: None, raw_type: None, fill: Some("null"), fiscal_year_start_month: 1, max_ordinal_buckets: 60 };
        assert!(auto.law_rows(&types, &rows, "x").is_err(), "sniffed, the mixed labels refuse");
        let nominal = XAxis { authored_type: Some("nominal"), raw_type: Some("nominal"), ..auto };
        let law_rows = nominal.law_rows(&types, &rows, "x").unwrap();
        assert_eq!(&*law_rows, rows.as_slice());
        for mark in ["bar", "line", "area", "scatter"] {
            let law = resolve_cartesian_x_type(context, &types, &law_rows, "x", &nominal, mark, false, &[]).unwrap();
            assert_eq!((law.vl_type, law.grain, law.fill_grain), (VegaType::Nominal, Grain::None, Grain::None), "{mark}");
        }
    }

    /// Vega reads a year below 100 as NaN on a temporal scale; each family positions the NaN row
    /// itself, the law resolves the same type and grain as for any other year.
    #[test]
    fn a_year_below_100_resolves_like_any_other_year() {
    let context = &Context::default();
        let rows = |dates: &[&str]| -> Vec<Row> {
            dates.iter().map(|d| Row::from_iter([("x".to_string(), Value::from(*d))])).collect()
        };
        let axis = XAxis { time_unit: None, authored_type: Some("temporal"), raw_type: None, fill: Some("null"), fiscal_year_start_month: 1, max_ordinal_buckets: 60 };
        for mark in ["line", "area", "scatter", "bar"] {
            let low = resolve_cartesian_x_type(context, &ColumnTypes::default().with("x", column_types::ColumnType::String), &rows(&["0099-01-01", "0100-01-01"]), "x", &axis, mark, false, &[]).unwrap();
            let high = resolve_cartesian_x_type(context, &ColumnTypes::default().with("x", column_types::ColumnType::String), &rows(&["2099-01-01", "2100-01-01"]), "x", &axis, mark, false, &[]).unwrap();
            assert_eq!((low.vl_type, low.grain), (high.vl_type, high.grain), "{mark}");
        }
    }

    /// `tests/it/x_type_recording.json` holds each case's cells, mark and authored axis with the
    /// scale type, data type and grain the law gave (`null` where it refuses the column).
    #[test]
    fn the_battery_is_the_laws_answer() {
    let context = &Context::default();
        crate::recording::replay("tests/it/x_type_recording.json", "cases", |case| {
            let panels = case["panels"].as_array();
            let rows: Vec<Row> = case["cells"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    let mut row = Row::new();
                    row.insert("x".into(), cell.clone());
                    if let Some(panels) = panels {
                        row.insert("p".into(), panels[i].clone());
                    }
                    row
                })
                .collect();
            let axis = XAxis {
                time_unit: case["time_unit"].as_str(),
                authored_type: case["authored_type"].as_str(),
                raw_type: case["authored_type"].as_str(),
                fill: Some("null"),
                fiscal_year_start_month: case["fiscal"].as_u64().unwrap() as u8,
                max_ordinal_buckets: 60,
            };
            let panel_fields: &[&str] = if panels.is_some() { &["p"] } else { &[] };
            let kind = case["declared"].as_str().unwrap();
            let types: ColumnTypes = serde_json::from_value(serde_json::json!({
                "x": {"kind": kind, "element": null, "fields": null},
                "p": {"kind": "string", "element": null, "fields": null},
            }))
            .unwrap();
            let got = resolve_cartesian_x_type(context, 
                &types,
                &rows,
                "x",
                &axis,
                case["mark"].as_str().unwrap(),
                case["band_step"].as_bool().unwrap(),
                panel_fields,
            );
            let Ok(got) = got else {
                return serde_json::json!({ "expect": null });
            };
            let grain = match got.grain {
                Grain::None if axis.time_unit == Some("none") => Value::from("none"),
                Grain::None => Value::Null,
                Grain::Calendar(tu) => Value::from(format!("{tu:?}").to_lowercase()),
                Grain::Part(part) => Value::from(format!("{part:?}").to_lowercase()),
            };
            serde_json::json!({ "expect": {
                "vl_type": got.vl_type.name(),
                "from_data": got.from_data.name(),
                "time_unit": grain,
            } })
        });
    }
}
