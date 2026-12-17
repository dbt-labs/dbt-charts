//! `WARN-LINE-JOINS-MISSING-PERIODS`: a line or area over a time scale
//! whose neighbors sit more than one calendar period apart joins straight across the periods between them.
//! `WARN-LINE-SPARSE-DAILY`: a line over daily dates that keep no regular step and hold rows for under half the days.

use crate::context::Context;
use std::collections::BTreeMap;

use d3rs::calendar::days_from_civil;
use diagnostic::{diag, Diagnostic, ModelPath};
use serde_json::{Map, Value};

use super::line_gaps::split_runs;
use crate::temporal::{detect_time_unit, floor_to_bucket_start, TimeUnit};
use crate::time_axis::TimeAxis;
use crate::x_type::parse_date;

/// Series printed in the warning's detail before the rest are counted.
const MAX_LISTED: usize = 3;

/// The shortest stretch of days a daily series is called sparse over: two weeks.
const SPARSE_MIN_DAYS: i64 = 14;

/// Position of the bucket holding `date` on its grain's ladder (`bucket_position`): consecutive buckets differ by
/// exactly 1. A week's ladder is a fixed 7-day step from the epoch's own Thursday, as the engine's is.
pub fn bucket_position(date: (i32, u8, u8), unit: TimeUnit) -> i64 {
    let start = floor_to_bucket_start(date, unit, 1);
    match unit {
        TimeUnit::Year => i64::from(start.0),
        TimeUnit::YearQuarter => (i64::from(start.0) * 12 + i64::from(start.1) - 1) / 3,
        TimeUnit::YearMonth => i64::from(start.0) * 12 + i64::from(start.1) - 1,
        TimeUnit::YearWeek => ordinal(start) / 7,
        TimeUnit::YearMonthDate => ordinal(start),
    }
}

/// Python's `date.toordinal()`: day 1 is 0001-01-01.
fn ordinal((y, m, d): (i32, u8, u8)) -> i64 {
    days_from_civil(y, m, d) + 719_163
}

/// A weekday as Python numbers it, Monday 0.
fn weekday(ordinal: i64) -> i64 {
    (ordinal - 1).rem_euclid(7)
}

const SATURDAY: i64 = 5;

/// A time unit's grain noun and adjective.
fn grain(unit: TimeUnit) -> (&'static str, &'static str) {
    match unit {
        TimeUnit::Year => ("year", "yearly"),
        TimeUnit::YearQuarter => ("quarter", "quarterly"),
        TimeUnit::YearMonth => ("month", "monthly"),
        TimeUnit::YearWeek => ("week", "weekly"),
        TimeUnit::YearMonthDate => ("day", "daily"),
    }
}

struct Skips {
    label: Option<String>,
    y_field: String,
    missing: usize,
    grain: String,
    adjective: String,
    first: String,
    last: String,
}

fn cell_text(cell: Option<&Value>) -> String {
    match cell {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// The positions where the engine starts a new line after a gap it breaks.
fn engine_breaks(context: &Context, positions: &[i64], by_position: &BTreeMap<i64, (String, bool)>, extent: f64) -> Vec<i64> {
    let day = |text: &str| parse_date(context, text).map(|(date, _)| days_from_civil(date.0, date.1, date.2) as f64);
    let mut runs: Vec<Vec<f64>> = vec![Vec::new()];
    for p in positions {
        let (text, defined) = &by_position[p];
        if *defined {
            runs.last_mut().expect("a run").push(day(text).expect("a bucketed x cell is a date"));
        } else if runs.last().is_some_and(|run| !run.is_empty()) {
            runs.push(Vec::new());
        }
    }
    let runs: Vec<Vec<f64>> = runs.into_iter().filter(|run| !run.is_empty()).collect();
    let starts: Vec<f64> = split_runs(runs.clone(), true, extent).iter().map(|run| run[0]).filter(|start| !runs.iter().any(|run| run[0] == *start)).collect();
    positions
        .iter()
        .copied()
        .filter(|p| {
            let (text, defined) = &by_position[p];
            *defined && starts.contains(&day(text).expect("a bucketed x cell is a date"))
        })
        .collect()
}

/// The grain's step the positions keep: the smallest step, when it is also most of the steps and divides them all.
fn regular_step(steps: &[i64]) -> Option<i64> {
    let step = *steps.iter().min()?;
    (steps.iter().filter(|s| **s == step).count() * 2 > steps.len() && steps.iter().all(|s| s % step == 0)).then_some(step)
}

/// The periods a series' line joins across, or `None` when it joins none or its x values keep no regular grain.
fn series_skips(context: &Context, label: Option<String>, y_field: &str, points: &[(Option<&Value>, Option<&Value>)], extent: Option<f64>) -> Option<Skips> {
    let texts: Vec<String> = points.iter().map(|(x, _)| cell_text(*x)).collect();
    let axis = TimeAxis::over(context.clone(), texts.iter());
    let unit = detect_time_unit(&axis.dates(&texts))?;
    // position -> (an x cell there, whether any row there has a y)
    let mut by_position: BTreeMap<i64, (String, bool)> = BTreeMap::new();
    for ((_, y), text) in points.iter().zip(&texts) {
        if let Some((date, _)) = parse_date(context, text) {
            let position = bucket_position(date, unit);
            let seen = by_position.get(&position).is_some_and(|(_, defined)| *defined);
            by_position.insert(position, (text.clone(), y.is_some_and(|y| !y.is_null()) || seen));
        }
    }
    let positions: Vec<i64> = by_position.keys().copied().collect();
    let steps: Vec<i64> = positions.windows(2).map(|w| w[1] - w[0]).collect();
    let step = regular_step(&steps)?;
    // A business-day series skips weekends by nature; they are not missing.
    let skip_weekends = unit == TimeUnit::YearMonthDate && positions.iter().all(|p| weekday(*p) < SATURDAY);
    let broken = extent.map_or_else(Vec::new, |extent| engine_breaks(context, &positions, &by_position, extent));
    let missing = positions
        .windows(2)
        .filter(|w| by_position[&w[0]].1 && by_position[&w[1]].1 && !broken.contains(&w[1]))
        .map(|w| (w[0] + step..w[1]).step_by(usize::try_from(step).expect("a positive step")).filter(|gap| !(skip_weekends && weekday(*gap) >= SATURDAY)).count())
        .sum::<usize>();
    if missing == 0 {
        return None;
    }
    let (noun, adjective) = grain(unit);
    Some(Skips {
        label,
        y_field: y_field.to_string(),
        missing,
        grain: if step == 1 { noun.to_string() } else { format!("{step}-{noun}") },
        adjective: if step == 1 { adjective.to_string() } else { format!("{step}-{noun}") },
        first: by_position[&positions[0]].0.chars().take(10).collect(),
        last: by_position[positions.last()?].0.chars().take(10).collect(),
    })
}

/// What a chart's series are: the fields that group rows and the measures each group holds.
pub struct Series<'a> {
    pub x: &'a str,
    /// Panel fields, then the color field.
    pub groups: &'a [&'a str],
    pub y_fields: &'a [&'a str],
    /// A list `y:`: each measure is a series, named in the label.
    pub wide: bool,
}

/// A series' grouping key and its rows.
type Group<'a> = (Vec<Option<&'a Value>>, Vec<&'a Map<String, Value>>);

/// The rows of each series, in the order the data first shows them.
fn grouped<'a>(rows: &'a [Map<String, Value>], series: &Series<'_>) -> Vec<Group<'a>> {
    let mut groups: Vec<Group<'a>> = Vec::new();
    for row in rows {
        let key: Vec<Option<&Value>> = series.groups.iter().map(|field| row.get(*field)).collect();
        match groups.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, group)) => group.push(row),
            None => groups.push((key, vec![row])),
        }
    }
    groups
}

/// `WARN-LINE-SPARSE-DAILY` for the first series of a line chart whose daily dates are mostly missing and keep no
/// regular step (a regular one is a cadence, which [`detect`] reads).
pub fn detect_sparse(context: &Context, chart_id: &str, rows: &[Map<String, Value>], series: &Series<'_>) -> Option<Diagnostic> {
    grouped(rows, series).iter().find_map(|(_, group)| {
        let texts: Vec<String> = group.iter().map(|row| cell_text(row.get(series.x))).collect();
        let axis = TimeAxis::over(context.clone(), texts.iter());
        if detect_time_unit(&axis.dates(&texts))? != TimeUnit::YearMonthDate {
            return None;
        }
        let days: BTreeMap<i64, &str> = texts.iter().filter_map(|text| parse_date(context, text).map(|(date, _)| (ordinal(date), text.as_str()))).collect();
        let positions: Vec<i64> = days.keys().copied().collect();
        let (first, last) = (days.first_key_value()?, days.last_key_value()?);
        let span = last.0 - first.0 + 1;
        let present = i64::try_from(positions.len()).expect("a row count");
        let steps: Vec<i64> = positions.windows(2).map(|w| w[1] - w[0]).collect();
        if span < SPARSE_MIN_DAYS || present * 2 >= span || regular_step(&steps).is_some() {
            return None;
        }
        let day = |text: &str| text.chars().take(10).collect::<String>();
        Some(
            diag::warn_line_sparse_daily(chart_id, present, span, day(first.1), day(last.1))
                .at_path(ModelPath(vec!["charts".into(), chart_id.into(), "query".into()]))
                .with_field(series.x)
                .with_sink_param("path", format!("charts.{chart_id}.query").into())
                .with_sink_param("field", series.x.into()),
        )
    })
}

/// The warning for a line or area chart `chart_id` of `chart_type` over `rows` on a time scale, or `None` where no series
/// joins a missing period. `joins_all`: the chart sets `connect: true`, so the engine breaks no gap.
pub fn detect(context: &Context, chart_id: &str, chart_type: &str, rows: &[Map<String, Value>], series: &Series<'_>, joins_all: bool) -> Option<Diagnostic> {
    let days: Vec<f64> = rows.iter().filter_map(|row| parse_date(context, &cell_text(row.get(series.x))).map(|(d, _)| days_from_civil(d.0, d.1, d.2) as f64)).collect();
    let extent = if joins_all || days.is_empty() { None } else { Some(days.iter().copied().fold(f64::NEG_INFINITY, f64::max) - days.iter().copied().fold(f64::INFINITY, f64::min)) };
    let groups = grouped(rows, series);
    let mut skips = Vec::new();
    for (key, group) in &groups {
        for y_field in series.y_fields {
            let mut parts: Vec<String> = key.iter().flatten().filter(|v| !v.is_null()).map(|v| cell_text(Some(v))).collect();
            if series.wide {
                parts.push((*y_field).to_string());
            }
            let label = (!parts.is_empty()).then(|| parts.join(" / "));
            let points: Vec<_> = group.iter().map(|row| (row.get(series.x), row.get(*y_field))).collect();
            skips.extend(series_skips(context, label, y_field, &points, extent));
        }
    }
    let first = skips.first()?;
    let describe = |skip: &Skips| {
        let text = format!("{} missing {} period{}", skip.missing, skip.adjective, if skip.missing == 1 { "" } else { "s" });
        match &skip.label {
            None => text,
            Some(label) => format!("{}: {text}", pyrepr::py_str_repr(label)),
        }
    };
    let mut detail = skips.iter().take(MAX_LISTED).map(describe).collect::<Vec<_>>().join("; ");
    if skips.len() > MAX_LISTED {
        detail.push_str(&format!("; {} more series", skips.len() - MAX_LISTED));
    }
    let by_series = if first.label.is_some() { ", crossed with the distinct series values" } else { "" };
    // The code's fix template, filled as Python's `str.format` fills it (`!r` is a repr).
    let fix = diagnostic::codes::WARN_LINE_JOINS_MISSING_PERIODS
        .fix
        .expect("the code carries a fix template")
        .replace("{y_field}", &first.y_field)
        .replace("{grain}", &first.grain)
        .replace("{first}", &first.first)
        .replace("{last}", &first.last)
        .replace("{by_series}", by_series)
        .replace("{chart_id!r}", &pyrepr::py_str_repr(chart_id));
    Some(
        diag::warn_line_joins_missing_periods(chart_id, chart_type, detail, first.y_field.as_str(), first.grain.as_str(), first.first.as_str(), first.last.as_str(), by_series)
            .at_path(ModelPath(vec!["charts".into(), chart_id.into(), "query".into()]))
            .with_field(series.x)
            // The host's geometry sinks keep a warning's params alone, so the anchor rides in them too.
            .with_sink_param("path", format!("charts.{chart_id}.query").into())
            .with_sink_param("field", series.x.into())
            .with_fix(fix),
    )
}
