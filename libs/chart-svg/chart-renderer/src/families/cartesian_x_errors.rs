//! The payload adapter of the x-axis ERR gates (`bind::x_errors`): the facts they read off a resolved
//! cartesian payload.

use column_types::ColumnTypes;
use serde::Deserialize;
use serde_json::{Map, Value};

use ::bind::temporal::VegaType;
use ::bind::x_errors::{AxisGates, XFacts, YField};
use crate::common::AxisStyle;
use diagnostic::Diagnostic;

type Row = Map<String, Value>;

#[derive(Deserialize, Default)]
struct Mark {
    curve: Option<String>,
}

#[derive(Deserialize)]
struct Style {
    axis_x: AxisStyle,
    axis_y: Option<AxisStyle>,
    line_mark: Option<Mark>,
    area_mark: Option<Mark>,
}

#[derive(Deserialize)]
struct Facts {
    id: String,
    chart_type: String,
    x: Option<String>,
    y: Option<Value>,
    color: Option<String>,
    orientation: Option<String>,
    style: Style,
    #[serde(default)]
    wide_measures: Vec<String>,
    #[serde(default)]
    panel_axes: Vec<::bind::multiples::PartitionAxis>,
}

fn gates(axis: &AxisStyle) -> AxisGates<'_> {
    AxisGates {
        format: axis.labels.format.as_ref().map(|f| f.spec.as_str()),
        values: axis.labels.values.as_deref(),
        step: axis.ticks.step.is_some(),
        time_unit: axis.ticks.time_unit.is_some(),
        domain: axis.scale.get("continuous").and_then(|c| c.get("domain")).is_some_and(|v| !v.is_null()),
    }
}

/// Runs `then` over the x gates' facts of the payload's resolved chart; `None` when it has no x.
fn with_facts<T>(resolved: &Value, then: impl FnOnce(&XFacts) -> Result<T, Diagnostic>) -> Result<Option<T>, Diagnostic> {
    let facts: Facts = Deserialize::deserialize(resolved).map_err(|e| format!("x axis facts: {e}"))?;
    let Some(x) = facts.x.as_deref() else { return Ok(None) };
    // A multi-measure chart's axis is built without the curve.
    let curve = match facts.chart_type.as_str() {
        "line" => facts.style.line_mark.as_ref(),
        "area" => facts.style.area_mark.as_ref(),
        _ => None,
    }
    .and_then(|m| m.curve.as_deref());
    let y = match &facts.y {
        Some(Value::String(y)) => Some(YField::One(y)),
        Some(Value::Array(ys)) => Some(YField::Many(ys.iter().filter_map(Value::as_str).collect())),
        _ => None,
    };
    let panel_fields: Vec<&str> = facts.panel_axes.iter().map(|a| a.field.as_str()).collect();
    then(&XFacts {
        id: &facts.id,
        chart_type: &facts.chart_type,
        x,
        y,
        color: facts.color.as_deref(),
        group: None,
        horizontal: facts.orientation.as_deref() == Some("horizontal"),
        axis_x: gates(&facts.style.axis_x),
        law: facts.style.axis_x.x_axis(),
        axis_y: facts.style.axis_y.as_ref().map(gates),
        band_step: facts.wide_measures.is_empty() && curve == Some("step"),
        wide_measures: &facts.wide_measures,
        panel_fields: &panel_fields,
    })
    .map(Some)
}

/// Whether the x axis resolves a band scale (`bind::x_errors::x_is_band`).
pub fn x_is_band(resolved: &Value, types: &ColumnTypes, rows: &[Row]) -> Result<bool, Diagnostic> {
    Ok(with_facts(resolved, |facts| ::bind::x_errors::x_is_band(facts, types, rows))?.unwrap_or(false))
}

/// The base's x encoding type, `None` when the chart has no x.
pub fn base_x_type(resolved: &Value, types: &ColumnTypes, rows: &[Row]) -> Result<Option<VegaType>, Diagnostic> {
    with_facts(resolved, |facts| ::bind::x_errors::base_x_type(facts, types, rows))
}

/// Raises the first x-axis ERR the engine raises for a bar, line, area, scatter or heatmap.
pub fn check(resolved: &Value, types: &ColumnTypes, rows: &[Row]) -> Result<(), Diagnostic> {
    with_facts(resolved, |facts| ::bind::x_errors::check(facts, types, rows)).map(|_| ())
}
