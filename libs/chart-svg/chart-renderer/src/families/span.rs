//! Ranged bars (`y_start`, #9323/#9347): the start values and tooltip law
//! both of `bar.rs`'s arms share, and the date measure a bar between two date
//! columns puts on its value axis (`measure_type: temporal`, a gantt).
//! `docs/laws-bar.md#ranged-bars-y_start` carries the evidence.

use ::bind::formats::locale::active_number_locale;
use std::collections::HashMap;

use serde_json::Value;

use crate::common::ResolvedFormat;
use crate::contract::{self, SpanRow};
use ::bind::time_format::AuthoredTimeFormat;
use ::layout::time_ladder::zone_instants;
use ::bind::temporal::{TimeUnit};
use d3rs::calendar::civil_from_days;
use ::bind::time_axis::TimeAxis;
use crate::Payload;

type Row = serde_json::Map<String, Value>;

/// A ranged bar's start values and the tooltip law that reads them
/// (single-series, or a vertical color split 1:1 with the category).
pub(crate) struct RangedBars {
    /// The start column's row-title (`field_title`; never the chart's
    /// `y_label`, which titles the end column).
    pub(crate) start_title: String,
    pub(crate) starts: HashMap<(String, String), f64>,
    /// No bar in the chart runs backwards, so its difference reads as an
    /// unsigned `Δ` (`span_rises_only`).
    rises_only: bool,
    /// Set for a date measure: bars carry day numbers (`with_day_numbers`)
    /// and read as durations in this unit.
    duration: Option<::bind::duration::DurationUnit>,
}

impl RangedBars {
    pub(crate) fn new(
        start_field: &str,
        field_labels: &crate::common::FieldLabels,
        starts: HashMap<(String, String), f64>,
        ends: &HashMap<(String, String), f64>,
        temporal: bool,
    ) -> Result<Self, String> {
        let rises_only = ::bind::value_labels::span_rises_only(ends.iter().map(|(key, end)| (Some(*end), starts.get(key).copied())));
        let duration = temporal.then(|| {
            ::bind::duration::DurationUnit::of_median(ends.iter().filter_map(|(key, end)| starts.get(key).map(|s| end - s)).collect())
        });
        Ok(Self {
            start_title: display_text::field_title(start_field, field_labels)?,
            starts,
            rises_only,
            duration,
        })
    }

    /// The datum's tooltip label: its start, end and difference rows, or the
    /// plain bar's when a numeric bar starts at zero
    /// (`structured_tooltip.py:754-763`: `datum[y_start] == 0 ? plain : span`;
    /// a date measure has no such wrapper). `plain` builds that label.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn aria(
        &self,
        tooltip_labels: bool,
        cat: &str,
        time: &::bind::time_axis::TimeAxis,
        detected_tu: Option<TimeUnit>,
        is_standard_date: bool,
        grain_format: Option<AuthoredTimeFormat>,
        series: Option<&str>,
        order: Option<i64>,
        (value_title, value_format): (&str, &ResolvedFormat),
        (start, end): (f64, f64),
        plain: impl FnOnce() -> Result<Option<String>, String>,
    ) -> Result<Option<String>, String> {
        if !tooltip_labels || (self.duration.is_none() && start == 0.0) {
            return plain();
        }
        let header = contract::tooltip_header_text(cat, time.date(cat), detected_tu, is_standard_date, grain_format)?;
        let row = |title: &str, value: String, muted: bool| SpanRow { title: title.to_string(), value, muted, swatch: None };
        let rows = match self.duration {
            Some(unit) => {
                let days = end - start;
                vec![
                    row(&self.start_title, ::bind::duration::tooltip_date(start)?, false),
                    row(value_title, ::bind::duration::tooltip_date(end)?, false),
                    row(&display_text::language::tr("tooltip.duration", None, &[])?, unit.text(days)?, false),
                    row("", unit.native_text(days)?, true),
                ]
            }
            None => {
                let fmt = |v: f64| value_format.paint_hover(&active_number_locale(), v).map_err(|e| format!("bar: tooltip value {e}"));
                vec![
                    row(&self.start_title, fmt(start)?, false),
                    row(value_title, fmt(end)?, false),
                    row("Δ", value_format.span_difference(&active_number_locale(), self.rises_only, start, end).map_err(|e| format!("bar: tooltip value {e}"))?, false),
                ]
            }
        };
        Ok(Some(contract::span_aria_label(&header, series, order, &rows)))
    }

    pub(crate) fn is_date(&self) -> bool {
        self.duration.is_some()
    }

    /// A date bar's value label: its length in the chart's one unit
    /// (`span_duration_expr`). Only a date measure prints one; a numeric
    /// span prints its signed change instead.
    pub(crate) fn duration_text(&self, start: f64, end: f64) -> Result<String, String> {
        self.duration
            .expect("only a date measure prints a duration label")
            .text(end - start)
    }
}

/// Where a bar's two ends live and what the tooltip calls them.
pub(crate) struct Ends {
    pub end: String,
    pub end_title: String,
    pub start: String,
    pub start_title: String,
}

/// One value row of a combined block: a column of the shared datum row.
pub(crate) struct BlockRow {
    pub title: String,
    pub field: String,
    pub swatch: Option<String>,
}

/// The one tooltip a ranged bar and the layers that share its rows all carry
/// (`structured_tooltip.py::_span_values`): each layer's value under its own
/// name, then the bar's ends and their difference; a nested ranged bar reads
/// open, high, low, close and its own change instead. An end a layer already
/// names is not repeated.
pub(crate) struct SpanBlock {
    rows: Vec<BlockRow>,
    change: BlockRow,
    change_ends: (String, String),
    rises_only: bool,
    /// Set for a date measure: values print as dates and the change as a
    /// duration in the unit of the change ends' median length.
    duration: Option<::bind::duration::DurationUnit>,
}

impl SpanBlock {
    /// `named` are the layers' rows, `inner` a nested ranged bar's ends.
    /// `bar_swatch` keys the bar's own rows to its paint when layers are named.
    pub(crate) fn new(
        data: &[Row],
        base: &Ends,
        named: Vec<BlockRow>,
        inner: Option<&Ends>,
        bar_swatch: Option<&str>,
        date: bool,
    ) -> Self {
        let own = |title: &str, field: &str| BlockRow {
            title: title.to_string(),
            field: field.to_string(),
            swatch: bar_swatch.map(str::to_string),
        };
        let (tail, change): (Vec<BlockRow>, &Ends) = match inner {
            Some(inner) => (
                vec![
                    own(&inner.start_title, &inner.start),
                    own(&base.end_title, &base.end),
                    own(&base.start_title, &base.start),
                    own(&inner.end_title, &inner.end),
                ],
                inner,
            ),
            None => (
                [(&base.start_title, &base.start), (&base.end_title, &base.end)]
                    .into_iter()
                    .filter(|(_, field)| named.iter().all(|n| n.field != **field))
                    .map(|(title, field)| own(title, field))
                    .collect(),
                base,
            ),
        };
        let numeric = |row: &Row, field: &str| row.get(field).and_then(Value::as_f64);
        let rises_only =
            ::bind::value_labels::span_rises_only(data.iter().map(|row| (numeric(row, &change.end), numeric(row, &change.start))));
        let duration = date.then(|| {
            ::bind::duration::DurationUnit::of_median(
                data.iter()
                    .filter_map(|row| Some(numeric(row, &change.end)? - numeric(row, &change.start)?))
                    .collect(),
            )
        });
        Self {
            rows: named.into_iter().chain(tail).collect(),
            change: own("Δ", ""),
            change_ends: (change.end.clone(), change.start.clone()),
            rises_only,
            duration,
        }
    }

    /// One datum's label. `series` is the series row's text, swatch included
    /// when it carries one.
    pub(crate) fn label(
        &self,
        header: &str,
        series: Option<&str>,
        datum: &Row,
        format: &ResolvedFormat,
    ) -> Result<String, String> {
        self.label_of(header, series, datum, format, false)
    }

    /// The label a ranged bar LAYER's mark carries: on a date measure its duration
    /// row reads in milliseconds, as production's layer mark does.
    pub(crate) fn layer_bar_label(
        &self,
        header: &str,
        series: Option<&str>,
        datum: &Row,
        format: &ResolvedFormat,
    ) -> Result<String, String> {
        self.label_of(header, series, datum, format, true)
    }

    fn label_of(
        &self,
        header: &str,
        series: Option<&str>,
        datum: &Row,
        format: &ResolvedFormat,
        layer_bar: bool,
    ) -> Result<String, String> {
        let number = |field: &str| {
            datum
                .get(field)
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("bar: tooltip block: row has no numeric {field:?}"))
        };
        let row = |block: &BlockRow, value: String, muted: bool| SpanRow {
            title: block.title.clone(),
            value,
            muted,
            swatch: block.swatch.clone(),
        };
        let paint = |v: f64| format.paint_hover(&active_number_locale(), v).map_err(|e| format!("bar: tooltip value {e}"));
        let mut rows = Vec::with_capacity(self.rows.len() + 2);
        for block in &self.rows {
            let value = number(&block.field)?;
            rows.push(row(block, if self.duration.is_some() { ::bind::duration::tooltip_date(value)? } else { paint(value)? }, false));
        }
        let (end, start) = (number(&self.change_ends.0)?, number(&self.change_ends.1)?);
        match self.duration {
            Some(unit) => {
                let days = end - start;
                let length = if layer_bar { paint(days * 86_400_000.0)? } else { unit.text(days)? };
                let swatch = self.change.swatch.clone();
                let duration = |title: String, value: String, muted: bool| SpanRow { title, value, muted, swatch: swatch.clone() };
                rows.push(duration(display_text::language::tr("tooltip.duration", None, &[])?, length, false));
                rows.push(duration(String::new(), unit.native_text(days)?, true));
            }
            None => rows.push(row(&self.change, format.span_difference(&active_number_locale(), self.rises_only, start, end).map_err(|e| format!("bar: tooltip value {e}"))?, false)),
        }
        Ok(contract::span_aria_label(header, series, None, &rows))
    }
}


/// A date measure's scale and ticks, in day numbers.
pub(crate) struct DateAxis {
    pub(crate) domain: (f64, f64),
    pub(crate) ticks: Vec<f64>,
    pub(crate) labels: Vec<String>,
}

/// The time scale a bar between two date columns puts on its value axis:
/// the exact extent of both columns (Vega-Lite never nices a time scale,
/// `vega-lite/src/compile/scale/properties.ts:270-278`) and d3's calendar
/// ticks at the axis's authored `tickCount` (`_temporal_measure_encoding`
/// forwards it; Vega's `tickCount` passes a number through, `vega.js:14514`). The layers'
/// own dates (`extra`) share the scale, so they widen it.
///
/// `None` when the dates span no time: the scale has no extent and every bar draws
/// zero-sized, which production reports as `ERR-CHART-PAINTED-NO-MARKS`.
pub(crate) fn date_axis(rows: &[Row], fields: [&str; 2], extra: &[f64], tick_count: usize) -> Result<Option<DateAxis>, String> {
    let days = rows.iter().flat_map(|row| fields.iter().map(|f| row.get(*f).and_then(Value::as_f64)));
    let (lo, hi) = days.flatten().chain(extra.iter().copied()).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| (lo.min(d), hi.max(d)));
    if !(hi > lo) {
        return Ok(None);
    }
    let ticks = zone_instants(lo, hi, tick_count, None)?;
    let labels = ticks.iter().map(|&t| ::layout::time_labels::date_tick_label(t.floor() as i64)).collect::<Result<Vec<_>, _>>()?;
    Ok(Some(DateAxis { domain: (lo, hi), labels, ticks }))
}

/// `payload` with each row's date columns as day numbers (a time of day as the
/// fraction of its day), so the numeric arms draw a date measure unchanged.
pub(crate) fn with_day_numbers(payload: &Payload, fields: [&str; 2]) -> Result<Payload, String> {
    let mut converted = payload.clone();
    let mut axis = TimeAxis::new(::bind::time_axis::Grain::default(), std::collections::HashMap::new());
    for (i, row) in converted.rows.iter_mut().enumerate() {
        for field in fields {
            let text = match row.get(field) {
                Some(Value::String(text)) => text.clone(),
                other => return Err(format!("bar: row {i}: date column {field:?} holds {other:?}, not a date")),
            };
            let day = axis
                .read(&text)
                .map(|instant| instant.at)
                .map_err(|_| format!("bar: row {i}: date column {field:?} value {text:?} is not a date"))?;
            row.insert(field.to_string(), Value::from(day));
        }
    }
    Ok(converted)
}

/// The columns a layer plots on the bar's date axis; a layer pinned to a side owns a numeric
/// scale and plots none.
fn layer_date_fields(layer: &Value) -> impl Iterator<Item = &str> {
    let pinned = layer.pointer("/axis_y/position").is_some_and(|p| !p.is_null());
    ["y", "y_start"].into_iter().filter(move |_| !pinned).filter_map(|key| layer.get(key).and_then(Value::as_str))
}

/// `payload` with the date columns the layers plot on a date measure as day numbers, in the
/// rows each layer reads (the chart's own, or its query's dataset). A base end a layer reuses
/// (`base_fields`) is already numeric; any other layer column must hold dates, as the bar's
/// own do.
pub(crate) fn with_layer_day_numbers(
    payload: &Payload,
    base_query: Option<&str>,
    base_fields: [&str; 2],
    layers: &[Value],
) -> Result<Payload, String> {
    let mut axis = TimeAxis::new(::bind::time_axis::Grain::default(), std::collections::HashMap::new());
    let mut converted = payload.clone();
    // Layers can read one column twice; the second finds day numbers the first wrote.
    let mut written: std::collections::HashSet<(Option<&str>, &str)> = std::collections::HashSet::new();
    for layer in layers {
        let query = layer.get("query_name").and_then(Value::as_str).filter(|q| Some(*q) != base_query);
        let rows: &mut Vec<Row> = match query {
            None => &mut converted.rows,
            Some(name) => converted
                .datasets
                .as_mut()
                .and_then(|datasets| datasets.get_mut(name))
                .map(|rows| &mut **rows)
                .ok_or_else(|| format!("bar: a layer reads query {name:?}, which has no dataset available"))?,
        };
        for field in layer_date_fields(layer) {
            let converted_already = !written.insert((query, field));
            for (i, row) in rows.iter_mut().enumerate() {
                match row.get(field) {
                    Some(Value::String(text)) => {
                        let day = axis
                            .read(text)
                            .map(|instant| instant.at)
                            .map_err(|_| format!("bar: layer row {i}: date column {field:?} value {text:?} is not a date"))?;
                        row.insert(field.to_string(), Value::from(day));
                    }
                    Some(Value::Number(n)) if !converted_already && !base_fields.contains(&field) => {
                        return Err(format!("bar: layer row {i}: column {field:?} holds {n}, not a date, beside a date measure"));
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(converted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use d3rs::calendar::days_from_civil;

    #[test]
    fn a_date_axis_spans_the_exact_extent_and_ticks_at_the_authored_count() {
        let rows: Vec<Row> = [("2026-01-05", "2026-01-23"), ("2026-04-20", "2026-05-01")]
            .iter()
            .map(|(s, e)| {
                let day = |t: &str| Value::from(::bind::time_axis::testing::day(t));
                serde_json::json!({"start": day(s), "end": day(e)}).as_object().unwrap().clone()
            })
            .collect();
        let _locale = ::bind::time_locale::en_us_scope();
        let axis = date_axis(&rows, ["end", "start"], &[], 6).unwrap().unwrap();
        assert_eq!(axis.labels, ["Feb", "Mar", "Apr", "May"]);
        let (y, m, d) = civil_from_days(axis.domain.0 as i64);
        assert_eq!((y, m, d), (2026, 1, 5), "no nice: the first bar starts at the plot's left edge");
    }

    #[test]
    fn a_layers_dates_widen_the_date_axis_past_the_bars() {
        let rows: Vec<Row> = vec![serde_json::json!({"start": 100.0, "end": 120.0}).as_object().unwrap().clone()];
        let _locale = ::bind::time_locale::en_us_scope();
        let axis = date_axis(&rows, ["end", "start"], &[90.0, 140.0], 6).unwrap().unwrap();
        assert_eq!(axis.domain, (90.0, 140.0));
    }

    #[test]
    fn a_span_of_no_time_has_no_scale() {
        let rows: Vec<Row> = vec![serde_json::json!({"start": 5.0, "end": 5.0}).as_object().unwrap().clone()];
        assert!(date_axis(&rows, ["end", "start"], &[], 6).unwrap().is_none());
    }

    fn bars(pairs: &[(f64, f64)], temporal: bool) -> RangedBars {
        let key = |i: usize| (format!("c{i}"), String::new());
        let ends = pairs.iter().enumerate().map(|(i, p)| (key(i), p.1)).collect();
        let starts = pairs.iter().enumerate().map(|(i, p)| (key(i), p.0)).collect();
        RangedBars::new("start", &crate::common::FieldLabels::new(), starts, &ends, temporal).unwrap()
    }

    fn label(rb: &RangedBars, start: f64, end: f64) -> String {
        let plain = || Ok(Some("plain".to_string()));
        rb.aria(true, "Region A", &::bind::time_axis::testing::axis(&["Region A"]), None, false, None, None, None, ("End", &ResolvedFormat::from(",.2~f")), (start, end), plain).unwrap().unwrap()
    }

    /// `floating_bar`'s reference tooltip: every bar rises, so an unsigned
    /// `Δ` (`_tooltip.py::span_tooltip_rows`).
    #[test]
    fn a_span_that_only_rises_reads_as_a_range() {
        let rb = bars(&[(71.6, 90.8), (28.1, 55.0)], false);
        assert_eq!(label(&rb, 71.6, 90.8), "\u{2061}Region A; Start: 71.6; End: 90.8; Δ: 19.2");
    }

    #[test]
    fn the_start_row_takes_the_start_columns_field_label() {
        let labels: crate::common::FieldLabels =
            [("start".to_string(), "Opened on".to_string())].into();
        let starts = [(("c0".to_string(), String::new()), 71.6)].into();
        let ends = [(("c0".to_string(), String::new()), 90.8)].into();
        let rb = RangedBars::new("start", &labels, starts, &ends, false).unwrap();
        assert!(label(&rb, 71.6, 90.8).contains("Opened on: 71.6"));
        assert!(label(&bars(&[(71.6, 90.8)], false), 71.6, 90.8).contains("Start: 71.6"));
    }

    /// Bars running both ways read as a signed `Δ` (`\u2212` for a fall,
    /// not a hyphen).
    #[test]
    fn a_span_that_runs_both_ways_reads_as_a_signed_change() {
        let rb = bars(&[(142.0, 120.0), (120.0, 142.0)], false);
        assert!(label(&rb, 142.0, 120.0).ends_with("Δ: \u{2212}22"));
        assert!(label(&rb, 120.0, 142.0).ends_with("Δ: +22"));
    }

    /// A numeric bar starting at zero is a plain bar; a date measure has no
    /// such wrapper (`structured_tooltip.py:754-763`).
    #[test]
    fn a_numeric_span_from_zero_keeps_the_plain_label() {
        let rb = bars(&[(0.0, 5.0)], false);
        assert_eq!(label(&rb, 0.0, 5.0), "plain");
    }

    /// Oracle: `sign_affixed(sign, format_d3(500, ",.0f", "US$", "", ...),
    /// "US$", placement)` is `'+US$500'` / `'US$−500'`: the signed `Δ` row
    /// places its sign against the prefix, and the unsigned `Δ` row wears the
    /// affix whole.
    #[test]
    fn the_difference_rows_wear_the_tooltip_affix() {
        let slot = |placement: Option<crate::common::SignPlacement>| ResolvedFormat {
            prefix: "US$".into(),
            sign_placement: placement,
            ..ResolvedFormat::from(",.0f")
        };
        let aria = |rb: &RangedBars, fmt: &ResolvedFormat, start, end| {
            let plain = || Ok(Some("plain".to_string()));
            rb.aria(true, "Region A", &::bind::time_axis::testing::axis(&["Region A"]), None, false, None, None, None, ("End", fmt), (start, end), plain).unwrap().unwrap()
        };
        let both_ways = bars(&[(100.0, 600.0), (700.0, 200.0)], false);
        assert!(aria(&both_ways, &slot(None), 100.0, 600.0).contains("Δ: +US$500"));
        let after = slot(Some(crate::common::SignPlacement::AfterPrefix));
        assert!(aria(&both_ways, &after, 700.0, 200.0).contains("Δ: US$\u{2212}500"));
        let rising = bars(&[(100.0, 600.0)], false);
        assert!(aria(&rising, &slot(None), 100.0, 600.0).contains("Δ: US$500"));
    }
}
