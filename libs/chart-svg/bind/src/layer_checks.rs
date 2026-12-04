//! The errors the engine raises about a chart's `layers:`, in order, ahead of every refusal a family holds
//! for them. Resolve raises first (a `ChartDataError` or `CompilationError`, the chart's
//! error card), then render (`cartesian_errors.rs::layers`, `multiples_conflicts`: the card in the plot's slot, see
//! [`is_render_error`]). Every check reads the authored chart and the rows a layer reads, never a family's bound plot.

use board_model::board::Board;
use std::borrow::Cow;

use board_model::chart::layer::AreaLayer;
use board_model::chart::{CartesianChartFields, Columns};
use board_model::ids::ChartId;
use board_model::primitives::Curve;
use board_model::rule::Auto;
use column_types::Dataset;
use diagnostic::{codes, diag, Diagnostic};
use model_core::Engine;
use serde_json::{json, Value};

use crate::column_kind::{field_channel, field_kind, ChannelType, ColumnKind, Role};
use crate::derived::Placed;
use crate::families::{cartesian, line};
use crate::layers::Layer;
use crate::run::RunResult;
use crate::temporal::{infer_vega_type, is_date_like_string, VegaType};
use crate::x_errors::{self, XFacts};

/// The family whose `layers:` are checked: the laws differ only in these.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Bar,
    Line,
    Area,
    Scatter,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Line => "line",
            Self::Area => "area",
            Self::Scatter => "scatter",
        }
    }
}

/// The base chart as the layer checks read it.
pub struct Host<'a> {
    pub family: Family,
    pub fields: &'a CartesianChartFields,
    /// A bar authored `orientation: horizontal`; every other chart is vertical.
    pub horizontal: bool,
    /// A bar's ranged-bar start column.
    pub y_start: Option<&'a str>,
}

/// The codes the engine raises while it resolves a chart: its error card at the chart's own place.
pub fn is_resolve_error(error: &Diagnostic) -> bool {
    [
        &codes::ERR_FIELD_LABELS_FIELD_NOT_FOUND,
        &codes::ERR_LAYER_Y_KIND_MISMATCH,
        &codes::ERR_LAYER_BASELINE_ON_DATE_MEASURE,
        &codes::ERR_LAYER_MIXED_AXES_ON_DATE_MEASURE,
        &codes::ERR_LAYER_AXIS_POSITION_ENDPOINT_LABELS,
        &codes::ERR_LAYER_AXIS_TITLE_WITHOUT_POSITION,
        &codes::ERR_LAYER_AXIS_STYLE_WITHOUT_POSITION,
        &codes::ERR_AXIS_COLOR_AUTO_NO_INK,
        &codes::ERR_LAYERS_AMBIGUOUS_Y_DOMAIN,
        &codes::ERR_FORMAT_SIGN_BEFORE_ANCHORED_PREFIX,
        &codes::ERR_AXIS_COLUMN_REQUIRES_TABULAR_FONT,
    ]
    .iter()
    .any(|code| error.code == code.id)
}

/// The codes the engine raises while it renders a plot: its error card takes the plot's slot (`checks::raised_at_render`).
pub fn is_render_error(error: &Diagnostic) -> bool {
    [
        &codes::ERR_LAYER_COLOR_ALL_NULL,
        &codes::ERR_LAYER_AXIS_POSITION_ORIENTATION,
        &codes::ERR_LAYER_STEP_ORIENTATION,
        &codes::ERR_MULTIPLES_ENDPOINT_LABELS,
        &codes::ERR_MULTIPLES_LAYER_PARTITION,
        &codes::ERR_LAYER_X_NOT_QUANTITATIVE,
        &codes::ERR_LAYER_X_DOMAIN_MISMATCH,
        &codes::ERR_STEP_BAND_MULTI_SERIES,
    ]
    .iter()
    .any(|code| error.code == code.id)
}

/// What a column's first samples say it is, and whether it is text that reads as numbers,
/// which the engine raises as no measure.
pub fn span_kind(types: &column_types::ColumnTypes, rows: &[serde_json::Map<String, Value>], field: &str) -> Result<(&'static str, bool), Diagnostic> {
    Ok(match field_kind(types, rows, field)? {
        ColumnKind::Number { .. } | ColumnKind::Empty => ("numeric", false),
        ColumnKind::Date | ColumnKind::Text { dated: true, .. } => ("temporal", false),
        ColumnKind::Boolean | ColumnKind::Other => ("categorical", false),
        ColumnKind::Text { year: false, numeric: false, .. } => ("categorical", false),
        ColumnKind::Text { .. } => ("numeric", true),
    })
}

fn pinned(layer: &Layer<'_>) -> bool {
    layer.base().axis_y.as_ref().is_some_and(|axis| axis.position.is_some())
}

/// Raises the first error the engine raises about `layers` of the chart `host` (and about its `field_labels`, which a layer
/// extends), in the engine's order. A bar's rail beside a layer on its own y axis raises its endpoint error only on a card wide
/// enough to fire it (`Plane::with_wide_error`), so the first error of the checks after it is returned beside it: the error a
/// tiny card, which has no rail, raises instead.
pub fn check_layers(id: &ChartId, board: &Board, host: &Host<'_>, layers: &[Layer<'_>], run: &RunResult, placed: &Placed<'_>) -> Result<Option<Diagnostic>, Diagnostic> {
    let Some(base) = base_dataset(id, host.fields, run)? else { return Ok(None) };
    field_labels(host, layers, base)?;
    if layers.is_empty() {
        return Ok(None);
    }
    if host.family == Family::Bar {
        axis_kinds(id, host, layers, base, run, placed.public_id)?;
    }
    // A bar's own bind raises the endpoint error where the card's width decides whether the rail fires
    // (`Plane::with_wide_error`). The engine raises it ahead of the checks below on a card that fires it.
    let deferred = host.family == Family::Bar && endpoint_axis_position(host, layers, placed).is_err();
    if host.family != Family::Bar {
        endpoint_axis_position(host, layers, placed)?;
    }
    let rest = || -> Result<(), Diagnostic> {
        axis_without_position(layers, placed.public_id)?;
        axis_color_auto(layers, placed.public_id)?;
        ambiguous_y_domain(layers, placed)?;
        color_all_null(id, layers, base, run, placed.public_id)?;
        if host.horizontal {
            horizontal(layers, placed)?;
        } else {
            step_band(host, board, layers, base, placed)?;
        }
        multiples(id, host, layers, base, run, placed)
    };
    match (deferred, rest()) {
        (true, Err(tiny)) => Ok(Some(tiny)),
        (_, Err(error)) => Err(error),
        (_, Ok(())) => untyped_y(host, layers).map(|()| None),
    }
}

/// A layer with no `y:` fails the engine's payload parse after every check above (chart-renderer reads a layer's `y` as a
/// string): that chart's own error card. An area is its line family there.
fn untyped_y(host: &Host<'_>, layers: &[Layer<'_>]) -> Result<(), Diagnostic> {
    if layers.iter().all(|layer| layer.base().y.is_some()) {
        return Ok(());
    }
    let family = if host.family == Family::Area { "line" } else { host.family.name() };
    let message = format!("{family}: layer payload: invalid type: null, expected a string");
    Err(Diagnostic::new(&diagnostic::codes::ERR_ENGINE_REFUSED, [("message", message.into())]).with_sink_param("raised", serde_json::json!(true)))
}

/// The rows of the chart's own query. A run without them is the family's own needs-data error, raised where it reads the rows.
fn base_dataset<'r>(id: &ChartId, fields: &CartesianChartFields, run: &'r RunResult) -> Result<Option<&'r Dataset>, Diagnostic> {
    match crate::hoisted(fields.shared.base.query.as_ref())? {
        Some(query) => Ok(run.datasets.get(query)),
        None => run.rows_of(None, id).map(Some),
    }
}

/// [`labels_field_error`] over the rows of a line, area or scatter's own query.
pub fn base_labels_field(id: &ChartId, host: &Host<'_>, base_fields: &[Option<&str>], layers: &[Layer<'_>], run: &RunResult, placed: &Placed<'_>) -> Result<(), Diagnostic> {
    let Some(base) = base_dataset(id, host.fields, run)? else { return Ok(()) };
    labels_field_error(id, placed, base_fields, host.fields.shared.base.query.as_ref(), layers, base, run)
}

/// `ValueLabelFeature.apply`: a `labels.field` must name a column of the rows it labels, on the chart's own label slots
/// (`base_fields`: a bar's bar mark, a line's or area's line and point marks, a scatter's point mark) and on each layer's. It reads
/// the first row, so a query that returned none raises nothing here. A layer is held to the rows it reads.
pub(crate) fn labels_field_error(id: &ChartId, placed: &Placed<'_>, base_fields: &[Option<&str>], query: Option<&board_model::chart::ChartQuery>, layers: &[Layer<'_>], dataset: &Dataset, run: &RunResult) -> Result<(), Diagnostic> {
    let named = |first: &serde_json::Map<String, Value>| {
        let mut available: Vec<&str> = first.keys().map(String::as_str).collect();
        available.sort_unstable();
        available.join(", ")
    };
    let source_path = || Value::from(format!("charts.{}", placed.public_id));
    for field in base_fields.iter().flatten() {
        if let Some(first) = dataset.rows.first().filter(|first| !first.contains_key(*field)) {
            return Err(diag::err_labels_field_not_found(placed.public_id, *field, "the chart", named(first)).with_sink_param("source_path", source_path()));
        }
    }
    let chart_query = crate::hoisted(query)?;
    for (index, layer) in layers.iter().enumerate() {
        // The check reads each kind's label slots, visible or not (`layer.label_slots()`): a line's line and point marks, an area's line
        // mark, a bar's bar mark, a scatter's point mark.
        let (kind, fields): (&str, Vec<Option<String>>) = match layer {
            Layer::Line(line) => {
                let marks = line::layer_line_marks(placed, line)?;
                ("line", vec![marks.line.labels.base.field.clone(), marks.point.labels.base.field.clone()])
            }
            Layer::Area(area) => ("area", vec![crate::families::bar::layer_area_marks(placed, area)?.line.labels.base.field.clone()]),
            Layer::Bar(bar) => ("bar", vec![crate::families::bar::layer_bar_marks(placed, bar)?.labels.labels.base.field.clone()]),
            Layer::Scatter(scatter) => {
                let marks = placed.layer_marks(scatter.style.as_ref(), |upper, own| { upper.charts.scatter.marks.point.point = own.marks.point.clone(); upper.charts.scatter.marks.text = own.marks.text.clone(); }, |style| &style.charts.scatter.marks)?;
                ("scatter", vec![marks.point.point.labels.base.field.clone()])
            }
        };
        let query = match &layer.base().query {
            Some(board_model::chart::LayerQuery::Hoisted(query)) => Some(query),
            _ => chart_query,
        };
        let source = format!("overlay layer {index} ({kind}, query={})", query.map_or_else(|| "None".to_string(), |query| diagnostic::py_str_repr(query.name().as_ref())));
        let rows = &crate::layers::layer_dataset(id, *layer, dataset, run)?.rows;
        for field in fields.iter().flatten().map(String::as_str) {
            if let Some(first) = rows.first().filter(|first| !first.contains_key(field)) {
                return Err(diag::err_labels_field_not_found(placed.public_id, field, source, named(first)).with_sink_param("source_path", source_path()));
            }
        }
    }
    Ok(())
}

/// `_validate_field_labels`: a `field_labels` key names a column of the chart's rows or one a layer names.
fn field_labels(host: &Host<'_>, layers: &[Layer<'_>], base: &Dataset) -> Result<(), Diagnostic> {
    let Some(first) = base.rows.first() else { return Ok(()) };
    let mut named: Vec<&str> = first.keys().map(String::as_str).collect();
    for layer in layers {
        let own = layer.base();
        named.extend([own.x.as_deref(), own.y.as_deref(), own.color.as_ref().map(|color| color.as_str())].into_iter().flatten());
        if let Layer::Bar(bar) = layer {
            named.extend(bar.y_start.as_ref().map(|start| start.as_str()));
        }
    }
    let mut unknown: Vec<&str> = host.fields.labels.field_labels.keys().map(String::as_str).filter(|key| !named.contains(key)).collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    named.sort_unstable();
    named.dedup();
    let quoted: Vec<String> = unknown.iter().map(|key| diagnostic::py_str_repr(key)).collect();
    Err(diag::err_field_labels_field_not_found(quoted.join(", "), named.join(", ")))
}

/// Each layer's `y` is held to the kind of axis it plots on (a bar's).
fn axis_kinds(id: &ChartId, host: &Host<'_>, layers: &[Layer<'_>], base: &Dataset, run: &RunResult, public_id: &str) -> Result<(), Diagnostic> {
    // The kind a ranged bar's span shares, whose own errors the bar raises as it reads its rows.
    let dates = match (host.y_start, &host.fields.y) {
        (Some(start), Some(Columns::One(y))) => {
            if base.rows.iter().any(|row| row.get(start).is_none_or(Value::is_null)) {
                return Ok(());
            }
            let ((y_kind, _), (start_kind, _)) = (span_kind(&base.schema, &base.rows, y.as_str())?, span_kind(&base.schema, &base.rows, start)?);
            if y_kind == "categorical" || y_kind != start_kind {
                return Ok(());
            }
            y_kind == "temporal"
        }
        _ => false,
    };
    // Pinned layers own numeric scales, which leaves no date scale to share.
    let shared_dates = !layers.iter().any(pinned);
    if dates && !shared_dates && layers.iter().any(|layer| !pinned(layer)) {
        return Err(diag::err_layer_mixed_axes_on_date_measure(format!("charts.{public_id}.layers")));
    }
    for (index, layer) in layers.iter().enumerate() {
        let field_path = format!("charts.{public_id}.layers[{index}]");
        let ranged = matches!(layer, Layer::Bar(bar) if bar.y_start.is_some());
        if dates && !pinned(layer) && (matches!(layer, Layer::Area(_)) || (matches!(layer, Layer::Bar(_)) && !ranged)) {
            let layer_type = match layer {
                Layer::Area(_) => "area",
                _ => "bar",
            };
            return Err(diag::err_layer_baseline_on_date_measure(field_path, layer_type));
        }
        let Some(y) = layer.base().y.as_deref().filter(|_| !ranged) else { continue };
        let own = crate::layers::layer_dataset(id, *layer, base, run)?;
        let (layer_kind, _) = span_kind(&own.schema, &own.rows, y)?;
        let on_dates = dates && !pinned(layer);
        let axis_where = if on_dates && layer_kind != "temporal" {
            "the bar's date axis"
        } else if !on_dates && layer_kind == "temporal" {
            if pinned(layer) { "the layer's own pinned numeric axis" } else { "the bar's numeric value axis" }
        } else {
            continue;
        };
        return Err(diag::err_layer_y_kind_mismatch(field_path, y, layer_kind, axis_where, if on_dates { "date" } else { "numeric" }));
    }
    Ok(())
}

/// Whether the legend asks for the endpoint rail (`key.type: direct`).
fn endpoints(placed: &Placed<'_>) -> Result<bool, Diagnostic> {
    placed.asks_endpoints()
}

/// `layered_endpoint_rail_fires`: plain `x` and `y` columns under layers that all draw one series each, on a vertical chart.
fn layered_rail_shape(host: &Host<'_>, layers: &[Layer<'_>]) -> bool {
    !host.horizontal && matches!(host.fields.y, Some(Columns::One(_))) && layers.iter().all(|layer| layer.base().color.is_none())
}

/// The layered rail anchors on one y scale, which a pinned layer leaves.
fn endpoint_axis_position(host: &Host<'_>, layers: &[Layer<'_>], placed: &Placed<'_>) -> Result<(), Diagnostic> {
    if host.family == Family::Scatter || !layered_rail_shape(host, layers) || !layers.iter().any(pinned) || !endpoints(placed)? {
        return Ok(());
    }
    Err(diag::err_layer_axis_position_endpoint_labels(placed.public_id))
}

/// A layer's own axis title and colors need an axis of its own, which only a pinned side gives.
fn axis_without_position(layers: &[Layer<'_>], public_id: &str) -> Result<(), Diagnostic> {
    if layers.iter().any(pinned) {
        return Ok(());
    }
    for (index, layer) in layers.iter().enumerate() {
        let Some(axis) = layer.base().axis_y.as_ref() else { continue };
        if axis.title.is_some() {
            return Err(diag::err_layer_axis_title_without_position(format!("charts.{public_id}.layers[{index}].axis_y.title")));
        }
        if axis.color.is_some() || axis.grid.as_ref().is_some_and(|grid| grid.color.is_some() || grid.width.is_some() || grid.dash.is_some() || grid.opacity.is_some()) {
            return Err(diag::err_layer_axis_style_without_position(format!("charts.{public_id}.layers[{index}].axis_y")));
        }
    }
    Ok(())
}

/// `layer_axis_color`: `auto` takes the layer's one ink, which a layer colored by a field does not have.
fn axis_color_auto(layers: &[Layer<'_>], public_id: &str) -> Result<(), Diagnostic> {
    for (index, layer) in layers.iter().enumerate() {
        let auto = layer.base().axis_y.as_ref().is_some_and(|axis| matches!(axis.color, Some(Engine::Rule(Auto::Auto))));
        if auto && layer.base().color.is_some() {
            return Err(diag::err_axis_color_auto_no_ink(format!("charts.{public_id}.layers[{index}].axis_y.color"), "the layer colors its marks by a field, so the axis holds several series"));
        }
    }
    Ok(())
}

/// A pinned layer splits the value scale in two, which one chart-level domain cannot pin.
fn ambiguous_y_domain(layers: &[Layer<'_>], placed: &Placed<'_>) -> Result<(), Diagnostic> {
    if !layers.iter().any(pinned) {
        return Ok(());
    }
    let tiers = crate::style::Tiers::of(placed.chart, placed.own, &cartesian::total_style(placed)?.charts)?;
    let ladder = crate::style::axis::AxisLadder::new(crate::style::axis::AxisName::Y, crate::column_kind::ChannelType::Quantitative, &tiers, None, false)?;
    match ladder.domain() {
        Some((lo, hi)) => Err(diag::err_layers_ambiguous_y_domain(placed.public_id, json!([crate::layers::number(lo), crate::layers::number(hi)]))),
        None => Ok(()),
    }
}

/// `cartesian_errors.rs::layers`: a layer colored by a column that holds no value splits into no series. A layer with no rows
/// draws nothing and is no error.
fn color_all_null(id: &ChartId, layers: &[Layer<'_>], base: &Dataset, run: &RunResult, public_id: &str) -> Result<(), Diagnostic> {
    for (index, layer) in layers.iter().enumerate() {
        let Some(color) = layer.base().color.as_ref().map(|color| color.as_str()) else { continue };
        let own = crate::layers::layer_dataset(id, *layer, base, run)?;
        if !own.rows.is_empty() && own.rows.iter().all(|row| row.get(color).is_none_or(Value::is_null)) {
            return Err(diag::err_layer_color_all_null(public_id, index, color));
        }
    }
    Ok(())
}

/// Whether a layer draws a band-aware step curve (`step_curve`).
fn steps(layer: &Layer<'_>, placed: &Placed<'_>) -> Result<bool, Diagnostic> {
    if layer.base().y.is_none() {
        return Ok(false);
    }
    Ok(match layer {
        Layer::Line(line) => line::layer_line_marks(placed, line)?.line.curve == Curve::Step,
        Layer::Area(area) => area_marks_step(placed, area)?,
        Layer::Bar(_) | Layer::Scatter(_) => false,
    })
}

fn area_marks_step(placed: &Placed<'_>, layer: &AreaLayer) -> Result<bool, Diagnostic> {
    let marks = placed.layer_marks(layer.style.as_ref(), |upper, own| upper.charts.area.marks.merge(own.marks.clone()), |style| &style.charts.area.marks)?;
    Ok(marks.area.curve == Engine::Value(Curve::Step))
}

/// A horizontal bar's layers (`cartesian_errors.rs::layers`): a side names an edge its measure, along the bottom, does not
/// have; then a step curve has no horizontal drawing.
fn horizontal(layers: &[Layer<'_>], placed: &Placed<'_>) -> Result<(), Diagnostic> {
    if layers.iter().any(pinned) {
        return Err(diag::err_layer_axis_position_orientation(placed.public_id));
    }
    for layer in layers {
        if steps(layer, placed)? {
            return Err(diag::err_layer_step_orientation(placed.public_id));
        }
    }
    Ok(())
}

/// `cartesian_errors.rs::multiples_conflicts`: a layer's own query must not return a partition column. The layered rail
/// under `multiples:` is layout's, by card width: a wide card raises `ERR-MULTIPLES-ENDPOINT-LABELS`, a tiny one draws a top
/// legend.
fn multiples(id: &ChartId, host: &Host<'_>, layers: &[Layer<'_>], base: &Dataset, run: &RunResult, placed: &Placed<'_>) -> Result<(), Diagnostic> {
    let Some(multiples) = &host.fields.multiples else { return Ok(()) };
    let partition: Vec<&str> = [multiples.rows.as_deref(), multiples.columns.as_deref()].into_iter().flatten().collect();
    for layer in layers {
        if layer.base().query.is_none() {
            continue;
        }
        let own = crate::layers::layer_dataset(id, *layer, base, run)?;
        if std::ptr::eq(own, base) {
            continue;
        }
        let Some(first) = own.rows.first() else { continue };
        let offending: Vec<&str> = partition.iter().copied().filter(|field| first.contains_key(*field)).collect();
        if !offending.is_empty() {
            return Err(diag::err_multiples_layer_partition(placed.public_id, offending.join(", ")));
        }
    }
    Ok(())
}

/// A layer on a log axis it shares draws no value `<= 0`. On `Side::X`
/// a layer without its own `x:` reads the base's `x_field`.
pub fn require_positive_layers(id: &ChartId, host: &Host<'_>, layers: &[Layer<'_>], run: &RunResult, placed: &Placed<'_>, side: crate::plot::domain::Side, x_field: &str) -> Result<(), Diagnostic> {
    let query = crate::hoisted(host.fields.shared.base.query.as_ref())?;
    let base = run.rows_of(query, id)?;
    for layer in layers {
        let field = match side {
            crate::plot::domain::Side::X => layer.base().x.as_deref().unwrap_or(x_field),
            crate::plot::domain::Side::Y => {
                let Some(y) = layer.base().y.as_deref() else { continue };
                if layer.base().axis_y.as_ref().is_some_and(|axis| axis.position == Some(board_model::style::axis::YAxisPosition::Right)) {
                    continue;
                }
                y
            }
        };
        let own = crate::layers::layer_dataset(id, *layer, base, run)?;
        let values: Vec<f64> = own.rows.iter().filter_map(|row| crate::rows::row_num(row, field)).collect();
        crate::plot::domain::require_positive(placed.public_id, side, field, &values)?;
    }
    Ok(())
}

/// `cartesian_errors.rs::layers`' own-x check, which needs the base's x type under its x-axis law (`facts`, a family's Prelude):
/// a layer authoring its own `x:` shares the base's x scale, so its type must be one that scale takes.
/// A horizontal base raises its own errors first and has no shared x to check.
pub fn layer_x(id: &ChartId, host: &Host<'_>, layers: &[Layer<'_>], run: &RunResult, placed: &Placed<'_>, facts: &XFacts<'_>) -> Result<(), Diagnostic> {
    if host.horizontal || layers.is_empty() {
        return Ok(());
    }
    let query = crate::hoisted(host.fields.shared.base.query.as_ref())?;
    let base = run.rows_of(query, id)?;
    if layers.iter().any(|layer| layer.base().x.is_some()) {
        own_x(id, layers, base, run, placed, facts)?;
    }
    Ok(())
}

/// `apply_step_band` rejects a data-driven color on a band-aware step, which is a single-series idiom. Every step layer is a
/// refusal further on, so this reads the base's x type itself, and only when a colored step layer asks.
fn step_band(host: &Host<'_>, board: &Board, layers: &[Layer<'_>], base: &Dataset, placed: &Placed<'_>) -> Result<(), Diagnostic> {
    let mut colored = false;
    for layer in layers {
        colored |= layer.base().color.is_some() && steps(layer, placed)?;
    }
    let (true, Some(Columns::One(_)), Some(x)) = (colored, &host.fields.y, host.fields.x.as_ref()) else { return Ok(()) };
    let x_type = field_channel(&base.schema, &base.rows, x.as_str(), Role::Dimension)?;
    let p = crate::families::cartesian::Prelude::of(host.fields, board, x_type, ChannelType::Quantitative, placed)?;
    let band = crate::families::cartesian::with_x_facts(placed, &p, host.family.name(), host.horizontal, (host.fields.color.as_ref().map(|color| color.as_str()), None), &[], |facts| x_errors::x_is_band(facts, &base.schema, &base.rows))?;
    if band {
        return Err(diag::err_step_band_multi_series(placed.public_id));
    }
    Ok(())
}

fn own_x(id: &ChartId, layers: &[Layer<'_>], base: &Dataset, run: &RunResult, placed: &Placed<'_>, facts: &XFacts<'_>) -> Result<(), Diagnostic> {
    let base_type = x_errors::base_x_type(facts, &base.schema, &base.rows)?;
    let base_rows = facts.law.law_rows(&base.schema, &base.rows, facts.x).map_err(Diagnostic::refused)?;
    let mut base_values = base_rows.iter().filter_map(|row| row.get(facts.x)).filter(|value| !value.is_null()).peekable();
    // Only a date-like base takes a temporal layer.
    let base_date_shaped = base_values.peek().is_some() && base_values.all(|value| value.as_str().is_some_and(is_date_like_string));
    for layer in layers.iter().filter(|layer| layer.base().y.is_some()) {
        let Some(x_field) = layer.base().x.as_deref() else { continue };
        let own = crate::layers::layer_dataset(id, *layer, base, run)?;
        let own_rows = if layer.base().query.is_none() { Cow::Borrowed(&own.rows[..]) } else { facts.law.law_rows(&own.schema, &own.rows, x_field).map_err(Diagnostic::refused)? };
        let layer_type = infer_vega_type(&own.schema, &own_rows, x_field).map_err(Diagnostic::refused)?;
        let error = if base_type == VegaType::Quantitative && own_rows.first().is_some_and(|row| row.contains_key(x_field)) && layer_type != VegaType::Quantitative {
            diag::err_layer_x_not_quantitative
        } else if !matches!(base_type, VegaType::Nominal | VegaType::Ordinal) || matches!(layer_type, VegaType::Nominal | VegaType::Ordinal) || (layer_type == VegaType::Temporal && base_date_shaped) {
            continue;
        } else {
            diag::err_layer_x_domain_mismatch
        };
        return Err(error(placed.public_id, x_field, layer_type.name(), facts.x, base_type.name()));
    }
    Ok(())
}
