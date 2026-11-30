//! The render-time warnings production reads off a chart's spec and rows after resolve:
//! `WARN-REDUNDANT-ENCODING`, `WARN-TREND-ON-BARS` and `WARN-SCATTER-STACKED-IN-COLUMNS`, and the
//! `ERR-SCATTER-MULTI-Y-NOT-NUMERIC` and scatter `ERR-ANNOTATION-INVALID` refusals resolve raises.
//! They read the authored chart and its rows, never a family's bound plot, so every family shares
//! them. Each returns the code, params and path production's detector did.

use board_model::chart::annotation::Annotation;
use board_model::style::bar::StackMode;
use board_model::chart::layer::CartesianLayer;
use board_model::chart::{CartesianChartFields, Chart, Columns, ScatterChart};
use diagnostic::{codes, diag, py_repr, Diagnostic, ModelPath};
use serde_json::{Map, Value};
use std::collections::HashSet;

use crate::column_kind::{field_channel, y_is_numeric, ChannelType, Role};
use column_types::{ColumnTypes, Dataset, QueryCut};

/// Production's `_MAX_DISTINCT` and `_MIN_POINTS_PER_VALUE`.
const MAX_DISTINCT: usize = 5;
const MIN_POINTS_PER_VALUE: usize = 4;

/// Production's `_MAX_CATEGORIES` (`too_many_x_categories.py`).
const MAX_X_CATEGORIES: usize = 50;

const LEGEND_CHANNELS: [&str; 3] = ["color", "size", "shape"];
const FACET_CHANNELS: [&str; 2] = ["multiples.rows", "multiples.columns"];

fn at(id: &str, leaf: &str) -> ModelPath {
    ModelPath(["charts", id].into_iter().chain(leaf.split('.')).map(String::from).collect())
}

fn cartesian(chart: &Chart) -> Option<&CartesianChartFields> {
    match chart {
        Chart::Scatter(c) => Some(&c.cartesian),
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => Some(&c.cartesian),
        Chart::Line(c) => Some(&c.cartesian),
        Chart::Area(c) => Some(&c.cartesian),
        Chart::Heatmap(c) => Some(&c.cartesian),
        _ => None,
    }
}

/// `redundant_encoding.py`: one warning per field bound to two or more of a chart's channels.
pub fn redundant_encoding(id: &str, chart: &Chart) -> Vec<Diagnostic> {
    let mut bound: Vec<(&str, Vec<&'static str>)> = Vec::new();
    fn bind<'a>(bound: &mut Vec<(&'a str, Vec<&'static str>)>, field: &'a str, channel: &'static str) {
        match bound.iter_mut().find(|(f, _)| *f == field) {
            Some((_, channels)) => channels.push(channel),
            None => bound.push((field, vec![channel])),
        }
    }
    if let Some(c) = cartesian(chart) {
        if let Some(x) = &c.x {
            bind(&mut bound, x.as_str(), "x");
        }
        if let Some(Columns::One(y)) = &c.y {
            bind(&mut bound, y.as_str(), "y");
        }
        if let Some(m) = &c.multiples {
            if let Some(rows) = &m.rows {
                bind(&mut bound, rows, "multiples.rows");
            }
            if let Some(columns) = &m.columns {
                bind(&mut bound, columns, "multiples.columns");
            }
        }
    }
    if let Chart::Scatter(c) = chart {
        if let Some(size) = &c.size {
            bind(&mut bound, size.as_str(), "size");
        }
        if let Some(shape) = &c.shape {
            bind(&mut bound, shape.as_str(), "shape");
        }
    }
    if let Chart::Pie(c) | Chart::Donut(c) = chart {
        if let Some(theta) = &c.radial.theta {
            bind(&mut bound, theta.as_str(), "theta");
        }
    }
    let color = match chart {
        Chart::Pie(c) | Chart::Donut(c) => c.radial.color.as_ref(),
        other => cartesian(other).and_then(|c| c.color.as_ref()),
    };
    if let Some(color) = color {
        bind(&mut bound, color.as_str(), "color");
    }
    let is_bar = matches!(chart, Chart::Bar(_) | Chart::Funnel(_));
    bound
        .into_iter()
        .filter(|(_, channels)| channels.len() >= 2)
        .filter(|(_, channels)| !(is_bar && channels.len() == 2 && channels.contains(&"x") && channels.contains(&"color")))
        .filter(|(_, channels)| {
            let faceted = channels.iter().any(|c| FACET_CHANNELS.contains(c));
            !(faceted && channels.iter().all(|c| FACET_CHANNELS.contains(c) || LEGEND_CHANNELS.contains(c)))
        })
        .map(|(field, mut channels)| {
            channels.sort_unstable();
            let first = channels.remove(0);
            let shown = py_repr(&Value::String(field.into()));
            let mut warning = diag::warn_redundant_encoding(id, field, [first].iter().chain(&channels).copied().collect::<Vec<_>>().join(", "))
                .at_path(at(id, first));
            for channel in channels {
                warning = warning.relating_path(at(id, channel), format!("also bound to {shown} — this is the redundant binding"));
            }
            warning
        })
        .collect()
}

/// The mark a trend annotation fits: the one plotting its `y_column`, else the chart's own. A
/// column no mark plots is resolve's `ERR-ANNOTATION-INVALID`, not this warning.
fn is_bar_trend(chart: &Chart, y_column: Option<&str>) -> bool {
    let (family_bar, y, layers) = match chart {
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => (true, &c.cartesian.y, &c.layers),
        Chart::Line(c) => (false, &c.cartesian.y, &c.layers),
        Chart::Area(c) => (false, &c.cartesian.y, &c.layers),
        Chart::Scatter(c) => (false, &c.cartesian.y, &c.layers),
        _ => return false,
    };
    let Some(column) = y_column else { return family_bar };
    let plotted = match y {
        Some(Columns::One(y)) => vec![y.as_str()],
        Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
        None => Vec::new(),
    };
    if plotted.contains(&column) {
        return family_bar;
    }
    fn layer_y(layer: &CartesianLayer) -> (bool, Option<&str>) {
        match layer {
            CartesianLayer::Bar(l) => (true, l.base.y.as_deref()),
            CartesianLayer::Line(l) => (false, l.base.y.as_deref()),
            CartesianLayer::Area(l) => (false, l.base.y.as_deref()),
            CartesianLayer::Scatter(l) => (false, l.base.y.as_deref()),
        }
    }
    layers.iter().map(layer_y).find(|(_, y)| *y == Some(column)).is_some_and(|(bar, _)| bar)
}

/// `bar_centered_no_baseline.py`: one warning per bar or funnel chart whose resolved stack is `center`, read off the chart
/// alone, so a chart with no rows warns too. A `y_start:` bar resolves to no stack.
pub fn centered_no_baseline(id: &str, chart: &Chart) -> Option<Diagnostic> {
    let (Chart::Bar(bar) | Chart::Funnel(bar)) = chart else { return None };
    (crate::families::bar::stack_of(bar) == StackMode::Center).then(|| {
        Diagnostic::new(&codes::WARN_BAR_CENTERED_NO_BASELINE, []).with_sink_param("chart_id", id.into()).at_path(ModelPath(vec!["charts".into(), id.into(), "style".into(), "stack".into()]))
    })
}

/// `bar_category_ticks.py`: a vertical bar chart whose category axis draws a tick under every bar. The caller reads the resolved
/// `axis_x.ticks.visible` and the x scale's kind, which only the bar's bind has.
pub fn bar_category_ticks(id: &str) -> Diagnostic {
    Diagnostic::new(&codes::WARN_BAR_CATEGORY_TICKS, []).with_sink_param("chart_id", id.into()).at_path(ModelPath(vec!["charts".into(), id.into(), "style".into(), "axis_x".into(), "ticks".into(), "visible".into()]))
}

/// `trend_on_bars.py`: one warning per `trend` annotation that fits a bar mark.
pub fn trend_on_bars(id: &str, chart: &Chart) -> Vec<Diagnostic> {
    let annotations: &[Annotation] = match chart {
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => &c.annotations,
        Chart::Line(c) => &c.annotations,
        Chart::Area(c) => &c.annotations,
        Chart::Scatter(c) => &c.annotations,
        _ => return Vec::new(),
    };
    annotations
        .iter()
        .enumerate()
        .filter_map(|(index, a)| match a {
            Annotation::Trend(t) => Some((index, t)),
            _ => None,
        })
        .filter(|(_, t)| is_bar_trend(chart, t.base.y_column.as_ref().map(|c| c.as_str())))
        .map(|(index, _)| diag::warn_trend_on_bars(id, index))
        .collect()
}

/// `scatter_stacked_in_columns.py`: a numeric x or y of at most five distinct values with four
/// or more points each draws columns of dots.
pub fn stacked_in_columns(id: &str, chart: &ScatterChart, rows: &[Map<String, Value>]) -> Vec<Diagnostic> {
    let y = match &chart.cartesian.y {
        Some(Columns::One(y)) => Some(y.as_str()),
        _ => None,
    };
    [("x", chart.cartesian.x.as_ref().map(|x| x.as_str())), ("y", y)]
        .into_iter()
        .filter_map(|(channel, field)| Some((channel, field?)))
        .filter_map(|(channel, field)| {
            let mut values: Vec<f64> = rows
                .iter()
                .filter_map(|row| row.get(field)?.as_f64())
                .map(|v| if v == 0.0 { 0.0 } else { v })
                .collect();
            let points = values.len();
            values.sort_by(f64::total_cmp);
            values.dedup();
            let distinct = values.len();
            let stacked = 0 < distinct && distinct <= MAX_DISTINCT && points >= MIN_POINTS_PER_VALUE * distinct;
            stacked.then(|| {
                diag::warn_scatter_stacked_in_columns(channel, distinct, points)
                    .at_path(at(id, channel))
                    .with_sink_param("chart_id", id.into())
                    .with_sink_param("field", field.into())
            })
        })
        .collect()
}

/// `too_many_x_categories.py`: an x of more than 50 distinct values (a null is one): a categorical x, which a scatter's
/// text x and a vertical bar's are, or a temporal bar's (`temporal`), whose own wording and fix the Python sink reads off
/// the `temporal` param (`_TEMPORAL_MESSAGE_TEMPLATE`). A heatmap, line or area text x is refused where the engine
/// draws it.
pub fn too_many_x_categories(id: &str, x: &str, rows: &[Map<String, Value>], temporal: bool) -> Option<Diagnostic> {
    let distinct = rows.iter().filter_map(|row| row.get(x)).map(Value::to_string).collect::<HashSet<_>>().len();
    (distinct > MAX_X_CATEGORIES).then(|| {
        let warning = diag::warn_too_many_x_categories(id, x, distinct, MAX_X_CATEGORIES).at_path(at(id, "x"));
        if temporal { warning.with_sink_param("temporal", true.into()) } else { warning }
    })
}

/// `WARN-QUERY-RESULT-TRUNCATED` for a query `cut`: `chart` names the chart that reads it, `None` a query no chart reads (a cache-ref
/// upstream). A result built from `{{ queries.X.cache }}` upstreams keeps a row count that says nothing about the cut (a `count(*)` keeps
/// one row), so it names what it reads instead of the count.
pub fn query_result_truncated(chart: Option<&str>, cut: &QueryCut) -> Diagnostic {
    let repr = |name: &str| py_repr(&name.into());
    let subject = match chart {
        Some(id) => format!("Chart {}", repr(id)),
        None => format!("Query {}", repr(&cut.query_name)),
    };
    let reason = cut.reason.as_str();
    let detail = if cut.upstreams.is_empty() {
        format!("query result exceeded the {reason} limit; truncated to {} rows.", cut.kept_row_count)
    } else {
        let upstreams = cut.upstreams.iter().map(|name| repr(name)).collect::<Vec<_>>().join(", ");
        format!(
            "query {} is built from {upstreams}, and its data was cut by the {reason} limit, so the values shown are incomplete.",
            repr(&cut.query_name)
        )
    };
    let warning = diag::warn_query_result_truncated(subject, detail);
    match chart {
        Some(id) => warning.with_sink_param("chart_id", id.into()).at_path(at(id, "query")),
        None => warning
            .with_sink_param("query_name", cut.query_name.as_str().into())
            .at_path(ModelPath(vec!["queries".to_string(), cut.query_name.clone()])),
    }
}

/// `y_encoding_mostly_null.py`: one warning per `y` measure that is null (or absent) in more than half of a non-empty
/// query result's `rows`, in authored order. Any cartesian family may call it; a zero-row result is
/// `WARN-QUERY-RETURNED-ZERO-ROWS`'s.
pub fn y_encoding_mostly_null(id: &str, fields: &CartesianChartFields, rows: &[Map<String, Value>]) -> Vec<Diagnostic> {
    let measures: Vec<&str> = match &fields.y {
        Some(Columns::One(y)) => vec![y.as_str()],
        Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
        None => return Vec::new(),
    };
    if rows.is_empty() {
        return Vec::new();
    }
    measures
        .into_iter()
        .filter_map(|measure| {
            let nulls = rows.iter().filter(|row| row.get(measure).is_none_or(Value::is_null)).count();
            let share = nulls as f64 / rows.len() as f64;
            (share > 0.5).then(|| diag::warn_y_encoding_mostly_null(id, measure, share, rows.len()).at_path(at(id, "y")))
        })
        .collect()
}

/// `resolve/chart/scatter.py`'s refusals: a non-numeric measure in a list `y`, and an annotation
/// on a temporal `y`. `Ok(Some(_))` is production's error for the chart; `Err` is a column the
/// engine cannot classify.
pub fn scatter_invalid(id: &str, chart: &ScatterChart, types: &ColumnTypes, rows: &[Map<String, Value>]) -> Result<Option<Diagnostic>, Diagnostic> {
    match &chart.cartesian.y {
        Some(Columns::Many(ys)) => {
            for y in ys {
                if !y_is_numeric(types, rows, y.as_str())? {
                    return Ok(Some(diag::err_scatter_multi_y_not_numeric(id, y.as_str())));
                }
            }
        }
        Some(Columns::One(y)) if !chart.annotations.is_empty() && field_channel(types, rows, y.as_str(), Role::Free)? == ChannelType::Temporal => {
            return Ok(Some(diag::err_annotation_invalid(id, 0, "annotations on a scatter need a numeric or category y")));
        }
        _ => {}
    }
    Ok(None)
}

/// Every warning production's render-time detectors raise for the chart `chart`, named `id`,
/// over the `dataset` it reads, if it reads one.
pub fn of(id: &str, chart: &Chart, dataset: Option<&Dataset>) -> Vec<Diagnostic> {
    let mut out = redundant_encoding(id, chart);
    out.extend(trend_on_bars(id, chart));
    out.extend(centered_no_baseline(id, chart));
    out.extend(dual_axis_competing_scales(id, chart));
    if let (Chart::Scatter(scatter), Some(dataset)) = (chart, dataset) {
        out.extend(stacked_in_columns(id, scatter, &dataset.rows));
    }
    out
}

/// `dual_axis_competing_scales.py`: one warning per layered chart with a layer on a y scale of its own. The engine makes y
/// independent whenever any layer pins `axis_y.position`, even one without a `y` (skipped when drawn); the named layer is the first
/// pinned layer with a `y`, else the first with a `y`, and a chart where no layer has a `y` draws nothing on a second scale and stays
/// silent. It anchors on the first authored pin and relates the chart's own `y`, and the named layer's when that is another layer.
pub fn dual_axis_competing_scales(id: &str, chart: &Chart) -> Option<Diagnostic> {
    let (y, layers) = match chart {
        Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => (&c.cartesian.y, &c.layers),
        Chart::Line(c) => (&c.cartesian.y, &c.layers),
        Chart::Area(c) => (&c.cartesian.y, &c.layers),
        Chart::Scatter(c) => (&c.cartesian.y, &c.layers),
        _ => return None,
    };
    let base = |layer: &CartesianLayer| match layer {
        CartesianLayer::Bar(l) => l.base.clone(),
        CartesianLayer::Line(l) => l.base.clone(),
        CartesianLayer::Area(l) => l.base.clone(),
        CartesianLayer::Scatter(l) => l.base.clone(),
    };
    let bases: Vec<_> = layers.iter().map(base).collect();
    let pins = |at: usize| bases[at].axis_y.as_ref().is_some_and(|axis| axis.position.is_some());
    let pinned = (0..bases.len()).find(|&at| pins(at))?;
    let with_y: Vec<(usize, &str)> = bases.iter().enumerate().filter_map(|(at, base)| base.y.as_deref().filter(|y| !y.is_empty()).map(|y| (at, y))).collect();
    let (named, layer_y) = with_y.iter().copied().find(|&(at, _)| pins(at)).or_else(|| with_y.first().copied())?;
    let shown = match y {
        Some(Columns::One(y)) => py_repr(&Value::String(y.as_str().to_string())),
        Some(Columns::Many(ys)) => py_repr(&Value::Array(ys.iter().map(|y| Value::String(y.as_str().to_string())).collect())),
        None => py_repr(&Value::Null),
    };
    let mut warning = diag::warn_dual_axis_competing_scales(id, layer_y, shown.clone())
        .at_path(at(id, &format!("layers.{pinned}.axis_y.position")))
        .relating_path(at(id, "y"), format!("{shown} is on the other scale"));
    if named != pinned {
        warning = warning.relating_path(at(id, &format!("layers.{named}.y")), format!("{} is drawn on the independent scale", py_repr(&Value::String(layer_y.to_string()))));
    }
    Some(warning)
}

/// `validation.py::_plot_key_fields`: the columns a `chart_type` chart over `x`, the measures `ys` and the
/// series column `color` holds one row per key of. A bar keys on its category, the x when every measure is a
/// number on a non-number x, the y when one category y lies along a number x; a line or an area keys on its x
/// when every measure is a number. Any other shape keys on nothing.
pub fn plot_key_fields(chart_type: &str, types: &ColumnTypes, rows: &[Map<String, Value>], x: &str, ys: &[&str], color: Option<&str>) -> Result<Vec<String>, Diagnostic> {
    use crate::temporal::{infer_vega_type, VegaType};
    if x.is_empty() || ys.is_empty() {
        return Ok(Vec::new());
    }
    let y_types: Vec<VegaType> = ys.iter().map(|f| infer_vega_type(types, rows, f)).collect::<Result<_, _>>()?;
    let mut fields = if chart_type == "bar" {
        let x_type = infer_vega_type(types, rows, x)?;
        if x_type != VegaType::Quantitative && y_types.iter().all(|t| *t == VegaType::Quantitative) {
            vec![x.to_string()]
        } else if let ([y], [VegaType::Nominal | VegaType::Ordinal], VegaType::Quantitative) = (ys, y_types.as_slice(), x_type) {
            vec![(*y).to_string()]
        } else {
            return Ok(Vec::new());
        }
    } else if y_types.iter().any(|t| *t != VegaType::Quantitative) {
        return Ok(Vec::new());
    } else {
        vec![x.to_string()]
    };
    fields.extend(color.map(str::to_string));
    Ok(fields)
}

/// `validation.py::_forms_gapless_integer_run`: whole numbers that cover every integer between their min and max exactly once,
/// the shape `GROUP BY` makes.
fn gapless_integer_run(values: &[Option<&Value>]) -> bool {
    if values.len() < 5 {
        return false;
    }
    let mut whole = std::collections::BTreeSet::new();
    for value in values {
        let Some(Value::Number(n)) = value else { return false };
        let Some(f) = n.as_f64().filter(|f| f.fract() == 0.0) else { return false };
        if !whole.insert(f as i64) {
            return false;
        }
    }
    whole.last().zip(whole.first()).is_some_and(|(max, min)| max - min + 1 == whole.len() as i64)
}

/// `validation.py::validate_raw_rows_for_histogram`'s pre-aggregated arm: `ERR-HISTOGRAM-PREAGGREGATED` when a histogram's `x`
/// forms a gapless run of whole numbers beside a numeric column it does not use, the one-row-per-bucket shape of `GROUP BY x`.
/// `rows` holds at least one row.
pub fn histogram_preaggregated(chart_id: &str, x: &str, color: Option<&str>, types: &ColumnTypes, rows: &[Map<String, Value>]) -> Result<(), Diagnostic> {
    let Some(first) = rows.first() else { return Ok(()) };
    let mut numeric_extra: Vec<&String> = Vec::new();
    for column in first.keys().filter(|column| column.as_str() != x && Some(column.as_str()) != color) {
        if crate::temporal::infer_vega_type(types, rows, column).map_err(Diagnostic::refused)? == crate::temporal::VegaType::Quantitative {
            numeric_extra.push(column);
        }
    }
    let x_values: Vec<Option<&Value>> = rows.iter().map(|row| row.get(x)).collect();
    if numeric_extra.is_empty() || !gapless_integer_run(&x_values) {
        return Ok(());
    }
    let count_fields: Vec<String> = numeric_extra.iter().map(|c| py_repr(&serde_json::json!(c))).collect();
    Err(Diagnostic::new(&codes::ERR_HISTOGRAM_PREAGGREGATED, [("chart_id", serde_json::json!(chart_id)), ("count_fields", serde_json::json!(count_fields.join(", "))), ("field", serde_json::json!(x))]))
}

/// `validation.py::validate_preaggregated_data` over one panel's `rows`: `ERR-BAR-DUPLICATE-ROWS` when two
/// rows share a key of `fields` (Python's equality: `1 == 1.0 == True`), previewing the first three
/// duplicated keys in first-seen order. `chart_type` is the type as production titles it (`Line`).
pub fn duplicate_rows(chart_id: &str, chart_type: &str, fields: &[String], rows: &[Map<String, Value>]) -> Result<(), Diagnostic> {
    use crate::rows::{py_scalar_key, PyKey};
    if fields.is_empty() {
        return Ok(());
    }
    let mut counts: std::collections::HashMap<Vec<PyKey>, usize> = std::collections::HashMap::new();
    let mut first_seen: Vec<(Vec<PyKey>, Vec<&Value>)> = Vec::new();
    for row in rows {
        let key: Vec<&Value> = fields.iter().map(|f| row.get(f).unwrap_or(&Value::Null)).collect();
        let identity: Vec<PyKey> = key.iter().map(|v| py_scalar_key(v)).collect();
        let count = counts.entry(identity.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            first_seen.push((identity, key));
        }
    }
    let preview: Vec<String> = first_seen
        .iter()
        .filter(|(identity, _)| counts[identity] > 1)
        .take(3)
        .map(|(_, key)| fields.iter().zip(key).map(|(f, v)| format!("{f}={}", py_repr(v))).collect::<Vec<_>>().join(", "))
        .collect();
    if preview.is_empty() {
        return Ok(());
    }
    Err(diag::err_bar_duplicate_rows(chart_type, chart_id, fields.join(", "), preview.join("; ")))
}

/// Whether production raises `error` while the engine measures a callout or spark_bar in its cell: the chart
/// had resolved, so its error card's title keeps the root board's fonts (`_sizing_render_failed`).
pub fn raised_at_measure(error: &Diagnostic) -> bool {
    [diagnostic::codes::ERR_SPARK_BAR_VALUE_FIELD_NOT_FOUND.id, diagnostic::codes::ERR_SPARK_BAR_VALUE_NOT_NUMERIC.id, diagnostic::codes::ERR_IMAGE_REF_UNRESOLVED.id].contains(&error.code)
}

/// Whether production's width measure raises `error` as well as its draw: `measure_table_natural_width` runs only the rows check and
/// the bind (`natural_width_in_scope`), so a table failing one of these keeps its configured width. Every other table failure
/// (a link, spark, color, spanner or swatch check) is raised at draw, after the measure hugged the table to a natural width.
pub fn raised_at_table_measure(error: &Diagnostic) -> bool {
    use diagnostic::codes;
    [
        &codes::ERR_TABLE_PIVOT_DIMENSIONS_AMBIGUOUS,
        &codes::ERR_TABLE_PIVOT_DUPLICATE_CELL,
        &codes::ERR_TABLE_PIVOT_FIELD_NOT_FOUND,
        &codes::ERR_TABLE_PIVOT_NO_MEASURES,
        &codes::ERR_TABLE_PIVOT_ROW_ROLE_CONFLICT,
        &codes::ERR_TABLE_TRANSPOSE_ROW_COUNT,
        &codes::ERR_TABLE_TRANSPOSE_VISIBLE_UNKNOWN_COLUMN,
        &codes::ERR_TABLE_VISIBLE_UNKNOWN_COLUMN,
    ]
    .iter()
    .any(|code| error.code == code.id)
}

/// Whether production raises `error` only while the engine builds the table at render, where its error card is banded by the table's
/// drawn title block, subtitle included (`table_title_geometry`): every `ERR-TABLE-` check but the one Python also raises while it
/// resolves the table, a number under a text format name (`_text_link_field`). Execute's missing schema table never reaches here: it
/// fails the chart before it resolves.
pub fn raised_at_table_render(error: &Diagnostic) -> bool {
    error.code.starts_with("ERR-TABLE-") && error.code != diagnostic::codes::ERR_TABLE_NOT_FOUND.id && !crate::table_text_format::is_numbers_under_text_name(error)
}

/// Whether production raises `error` after its data detectors ran over the chart's rows (`validate_color_series` at render), so the
/// chart reports their warnings ahead of it.
pub fn raised_after_detectors(error: &Diagnostic) -> bool {
    error.code == diagnostic::codes::ERR_COLOR_NULL_SERIES.id || error.code == diagnostic::codes::ERR_LAYER_AXIS_POSITION_ORIENTATION.id
}

/// Whether production raises `error` while it renders a plot, after sizing placed the chart as one: the
/// error card then takes the plot's slot, not the board's width (`cartesian_errors.rs`). A custom chart's
/// template fails the same way: its card takes the slot of the chart's aspect-ratio box.
pub fn raised_at_render(error: &Diagnostic) -> bool {
    use diagnostic::codes;
    [&codes::ERR_CHART_MEASURE_IS_TEXT, &codes::ERR_BAR_DUPLICATE_ROWS, &codes::ERR_BAR_NORMALIZE_NEEDS_COLOR, &codes::ERR_BAR_NORMALIZE_NO_SHARE, &codes::ERR_BAR_NORMALIZE_TOTAL_LABELS, &codes::ERR_BAR_GROUPED_TIME_SUPPORT_TABLE, &codes::ERR_BAR_HORIZONTAL_TOP_AXIS_COMBO, &codes::ERR_HISTOGRAM_PREAGGREGATED, &codes::ERR_STEP_BAND_MULTI_SERIES, &codes::ERR_BAND_STEP_MULTI_METRIC, &codes::ERR_CUSTOM_RENDER, &codes::ERR_CUSTOM_SVG, &codes::ERR_COLOR_NULL_SERIES, &codes::ERR_LEGEND_ALIGN_UNSUPPORTED, &codes::ERR_CHART_PAINTED_NO_MARKS, &codes::ERR_LABELS_FIELD_NOT_FOUND, &codes::ERR_SPAN_MIDDLE_ALIGNED_LABELS, &codes::ERR_STACKED_MIDDLE_ALIGNED_LABELS, &codes::ERR_ANNOTATION_UNSUPPORTED].iter().any(|code| error.code == code.id) || crate::x_errors::is_x_error(error) || crate::mirror::is_render_error(error) || crate::layer_checks::is_render_error(error)
}

/// How far a stack group's total may sit from 1 and still read as a share (`_SUMS_TO_ONE_TOLERANCE`): a share rounded for display
/// accumulates its error per segment, a raw count lands orders of magnitude away.
const SUMS_TO_ONE_TOLERANCE: f64 = 0.05;

/// What counts as a zero total, where a share is undefined (`_ZERO_EPSILON`): float epsilon, so a per-mille measure summing to
/// 0.008 is still reported.
const ZERO_EPSILON: f64 = 1e-9;

/// `normalize_percent_format_reads_raw_value.py`: a normalized stack whose measure format carries a percent sign reads the RAW value
/// in its hover rows and labels, so a count of 20 prints as `2000%`. The first (panel, x) group whose signed raw total is neither
/// zero nor within [`SUMS_TO_ONE_TOLERANCE`] of 1 is the proof. `panels` are the row indices of each small-multiples panel, `field`
/// the measure name the message shows (a wide chart's measures joined) and `value_field` the column the sums read.
pub fn normalize_percent_reads_raw(id: &str, format: &str, field: &str, (x_field, value_field): (&str, &str), rows: &[Map<String, Value>], panels: &[&[usize]]) -> Option<Diagnostic> {
    let total = panels.iter().find_map(|panel| {
        let mut sums: indexmap::IndexMap<String, f64> = indexmap::IndexMap::new();
        for row in panel.iter().map(|&at| &rows[at]) {
            let (Some(x), Some(value)) = (row.get(x_field).filter(|x| !x.is_null()), crate::rows::coerce_numeric_cell(row.get(value_field))) else { continue };
            *sums.entry(crate::multiples::canonical_key(x)).or_insert(0.0) += value;
        }
        sums.into_values().find(|total| total.abs() > ZERO_EPSILON && (total - 1.0).abs() > SUMS_TO_ONE_TOLERANCE)
    })?;
    Some(diag::warn_normalize_percent_format_reads_raw_value(id, format, field, d3rs::py_float::format_g(total)).at_path(at(id, "style.axis_y.labels.format")).with_field(field))
}
