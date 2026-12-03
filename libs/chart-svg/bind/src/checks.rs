//! The render-time warnings production reads off a chart's spec and rows after resolve:
//! `WARN-REDUNDANT-ENCODING`, `WARN-TREND-ON-BARS` and `WARN-SCATTER-STACKED-IN-COLUMNS`, and the
//! `ERR-SCATTER-MULTI-Y-NOT-NUMERIC` and scatter `ERR-ANNOTATION-INVALID` refusals resolve raises.
//! They read the authored chart and its rows, never a family's bound plot, so every family shares
//! them. Each returns the code, params and path production's detector did.

use board_model::chart::annotation::Annotation;
use board_model::style::bar::StackMode;
use board_model::chart::layer::CartesianLayer;
use board_model::chart::{CartesianChartFields, Chart, Columns, ScatterChart};
use diagnostic::{codes, diag, py_repr, py_str_repr, Diagnostic, ModelPath};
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

pub(crate) fn cartesian(chart: &Chart) -> Option<&CartesianChartFields> {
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
            let mut warning = diag::warn_redundant_encoding(
                id,
                field,
                [first]
                    .iter()
                    .chain(&channels)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", "),
            )
            .at_path(at(id, first))
            .with_field(field);
            for channel in channels {
                warning = warning.relating_path(at(id, channel), format!("also bound to {shown} — this is the redundant binding"));
            }
            warning
        })
        .collect()
}

fn layer_y(layer: &CartesianLayer) -> (bool, Option<&str>) {
    match layer {
        CartesianLayer::Bar(l) => (true, l.base.y.as_deref()),
        CartesianLayer::Line(l) => (false, l.base.y.as_deref()),
        CartesianLayer::Area(l) => (false, l.base.y.as_deref()),
        CartesianLayer::Scatter(l) => (false, l.base.y.as_deref()),
    }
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
    let plotted = match y {
        Some(Columns::One(y)) => vec![y.as_str()],
        Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
        None => Vec::new(),
    };
    // A trend naming no column over a chart that plots several is resolve's `ERR-ANNOTATION-INVALID` (ambiguous), not this warning.
    let Some(column) = y_column else {
        let plotted_columns = plotted.len() + layers.iter().filter(|layer| layer_y(layer).1.is_some()).count();
        return family_bar && plotted_columns <= 1;
    };
    if plotted.contains(&column) {
        return family_bar;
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

/// The index of each `trend` annotation that fits a bar mark.
fn bar_trend_indices(chart: &Chart) -> Vec<usize> {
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
        .map(|(index, _)| index)
        .collect()
}

/// `trend_on_bars.py`: one warning per `trend` annotation that fits a bar mark.
pub fn trend_on_bars(id: &str, chart: &Chart) -> Vec<Diagnostic> {
    bar_trend_indices(chart)
        .into_iter()
        .map(|index| diag::warn_trend_on_bars(id, index))
        .collect()
}

/// `scatter_stacked_in_columns.py`: a numeric x or y of at most five distinct values with four
/// or more points each draws columns of dots.
pub fn stacked_in_columns(id: &str, chart: &ScatterChart, rows: &[Map<String, Value>]) -> Vec<Diagnostic> {
    let y = match &chart.cartesian.y {
        Some(Columns::One(y)) => Some(y.as_str()),
        _ => None,
    };
    [
        ("x", chart.cartesian.x.as_ref().map(|x| x.as_str())),
        ("y", y),
    ]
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
        let stacked =
            0 < distinct && distinct <= MAX_DISTINCT && points >= MIN_POINTS_PER_VALUE * distinct;
        stacked.then(|| {
            diag::warn_scatter_stacked_in_columns(channel, distinct, points)
                .at_path(at(id, channel))
                .with_sink_param("chart_id", id.into())
                .with_field(field)
        })
    })
    .collect()
}

/// `pie_dominant_segment.py` for a pie the engine did not bind: the one law, [`crate::pie::dominant_slice`], over the rows' positive theta values.
pub fn pie_dominant_segment(id: &str, chart: &Chart, rows: &[Map<String, Value>]) -> Option<Diagnostic> {
    let (Chart::Pie(pie) | Chart::Donut(pie)) = chart else {
        return None;
    };
    let theta = pie.radial.theta.as_ref()?.as_str();
    let thetas: Vec<f64> = rows.iter().filter_map(|row| row.get(theta)?.as_f64()).collect();
    crate::pie::dominant_slice(&thetas, theta).map(|dominant| dominant.warning(id))
}

/// `too_many_x_categories.py`: an x of more than 50 distinct values (a null is one) on a categorical axis, or on a bar's temporal
/// one (`temporal`), whose own wording and fix say only that the bands are too thin: a temporal axis thins its own tick labels, and
/// its fix is a coarser grain, not a top-N filter.
pub fn too_many_x_categories(
    id: &str,
    x: &str,
    rows: &[Map<String, Value>],
    temporal: bool,
) -> Option<Diagnostic> {
    let distinct = rows
        .iter()
        .filter_map(|row| row.get(x))
        .map(Value::to_string)
        .collect::<HashSet<_>>()
        .len();
    if distinct <= MAX_X_CATEGORIES {
        return None;
    }
    let (chart, field) = (py_repr(&id.into()), py_repr(&x.into()));
    let (message, fix) = if temporal {
        (
            format!("Chart {chart}: x field {field} has {distinct} distinct time buckets; a bar draws one band per bucket, so the bands are too thin to read (limit: {MAX_X_CATEGORIES})."),
            "Widen the chart, roll the buckets up to a coarser time grain (e.g. day -> week or month), or switch to a line chart.",
        )
    } else {
        (
            format!("Chart {chart}: x field {field} has {distinct} distinct values; labels collide and marks are too thin to read (limit: {MAX_X_CATEGORIES})."),
            "Filter to the top N categories by value, roll up to a coarser grouping, or switch to a scrollable table for wide categorical data.",
        )
    };
    Some(
        diag::warn_too_many_x_categories(message, fix)
            .with_sink_param("chart_id", id.into())
            .with_sink_param("field", x.into())
            .with_sink_param("count", distinct.into())
            .with_sink_param("max_categories", MAX_X_CATEGORIES.into())
            .at_path(at(id, "x"))
            .with_field(x),
    )
}

/// [`too_many_x_categories`] for a chart the engine refuses to draw, whose bind therefore decided no x type: the x reads as its
/// column does (`field_channel`), a heatmap's always as a category and a horizontal bar's not at all.
pub fn too_many_x_categories_by_column(
    id: &str,
    chart: &Chart,
    dataset: &Dataset,
) -> Option<Diagnostic> {
    use board_model::style::bar::Orientation;
    let (x, temporal_counts) = match chart {
        Chart::Heatmap(c) => {
            return too_many_x_categories(
                id,
                c.cartesian.x.as_ref()?.as_str(),
                &dataset.rows,
                false,
            )
        }
        Chart::Bar(c) | Chart::Funnel(c) => {
            if matches!(
                c.style.orientation,
                Some(model_core::Engine::Value(Orientation::Horizontal))
            ) {
                return None;
            }
            (c.cartesian.x.as_ref()?.as_str(), true)
        }
        Chart::Line(c) => (c.cartesian.x.as_ref()?.as_str(), false),
        Chart::Area(c) => (c.cartesian.x.as_ref()?.as_str(), false),
        Chart::Scatter(c) => (c.cartesian.x.as_ref()?.as_str(), false),
        _ => return None,
    };
    match field_channel(&dataset.schema, &dataset.rows, x, Role::Dimension).ok()? {
        ChannelType::Nominal => too_many_x_categories(id, x, &dataset.rows, false),
        ChannelType::Temporal if temporal_counts => {
            too_many_x_categories(id, x, &dataset.rows, true)
        }
        _ => None,
    }
}

/// What a cartesian chart's series are drawn from: a `color:` column, or the measures of a wide `y: [..]` crossed with its `color:`
/// dimension.
#[derive(Clone, Copy)]
pub enum Series<'a> {
    Field(&'a str),
    Wide {
        measures: &'a [String],
        dimension: Option<&'a str>,
    },
}

/// A reader tells about eight hues apart (`_READABLE_CATEGORIES` in `too_many_color_categories.py`).
const READABLE_CATEGORIES: usize = 8;

/// `too_many_color_categories.py` for a cartesian chart: more distinct series than `max(palette, 8)` colors, over a column that
/// reads as categories (`infer_vega_type`: a number or a date draws a ramp) or a wide fold's measures. `palette_len` is the chart's own palette; an
/// empty one is legal and recycles nothing, so it never warns.
pub fn too_many_color_categories(
    id: &str,
    series: Option<Series<'_>>,
    dataset: &Dataset,
    palette_len: usize,
) -> Option<Diagnostic> {
    use crate::temporal::VegaType;
    if palette_len == 0 {
        return None;
    }
    let (key, field, distinct) = match series? {
        Series::Field(field) => {
            let categorical = matches!(
                crate::temporal::infer_vega_type(&dataset.schema, &dataset.rows, field).ok()?,
                VegaType::Nominal | VegaType::Ordinal
            );
            let distinct = dataset
                .rows
                .iter()
                .filter_map(|row| row.get(field))
                .map(Value::to_string)
                .collect::<HashSet<_>>()
                .len();
            (("color"), field, if categorical { distinct } else { 0 })
        }
        Series::Wide {
            measures,
            dimension,
        } => {
            let distinct = match dimension {
                None => measures.len(),
                Some(dimension) => dataset
                    .rows
                    .iter()
                    .filter(|row| row.get(dimension).is_some_and(|value| !value.is_null()))
                    .flat_map(|row| {
                        measures.iter().filter_map(move |measure| {
                            row.get(measure.as_str())
                                .filter(|value| !value.is_null())
                                .map(|_| (row[dimension].to_string(), measure.as_str()))
                        })
                    })
                    .collect::<HashSet<_>>()
                    .len(),
            };
            match dimension {
                Some(dimension) => ("color", dimension, distinct),
                None => ("y", "y", distinct),
            }
        }
    };
    let max_categories = palette_len.max(READABLE_CATEGORIES);
    (distinct > max_categories).then(|| excess_warning(id, key, field, distinct, max_categories))
}

/// `query_returned_zero_rows.py`: the chart's query came back empty without a limit having cut it to nothing.
pub fn zero_rows_warning(id: &str) -> Diagnostic {
    diag::warn_query_returned_zero_rows(id).at_path(at(id, "query"))
}

/// The warning for a color channel past `max_categories` distinct values, anchored at the authored `key` it came from.
pub fn excess_warning(id: &str, key: &str, field: &str, distinct: usize, max_categories: usize) -> Diagnostic {
    diag::warn_too_many_color_categories(id, field, distinct, max_categories)
        .at_path(at(id, key))
        .with_field(field)
}

/// `series_labels_repeat_word.py`: every label of a multi-series chart shares a leading or trailing word that belongs in the title or
/// `y_label`. The labels are a wide chart's measure labels (a wide chart crossed with a `color:` dimension is skipped: its labels are
/// composites) or a `color:` column's distinct values, which fire only when the title or `y_label` already says the word.
pub fn series_labels_repeat_word(id: &str, fields: &CartesianChartFields, series: Option<Series<'_>>, dataset: &Dataset) -> Option<Diagnostic> {
    const MIN_REPEAT_LEN: usize = 3;
    // `[\W_]+` and `str.isalpha()` of Python's `re`/`str`, over the generated word table and the general categories L*.
    let tokens = |text: &str| -> Vec<String> { text.split(|c: char| c == '_' || !d3rs::py_str::is_py_word(c)).filter(|t| !t.is_empty()).map(str::to_string).collect() };
    let is_alpha = |c: char| {
        use unicode_properties::{GeneralCategory as C, UnicodeGeneralCategory};
        matches!(c.general_category(), C::UppercaseLetter | C::LowercaseLetter | C::TitlecaseLetter | C::ModifierLetter | C::OtherLetter)
    };
    let is_word = |token: &str| token.chars().count() >= MIN_REPEAT_LEN && token.chars().any(is_alpha);
    // `str.casefold()` (full case folding) with one trailing 's' stripped, so a label's "Documents" lines up with a title's "Document".
    let normal = |token: &str| {
        let folded = crate::column_refs::casefold(token);
        folded.strip_suffix('s').map_or_else(|| folded.clone(), str::to_string)
    };
    let (authored_key, wide, labels): (&str, bool, Vec<String>) = match series? {
        Series::Wide { dimension: Some(_), .. } => return None,
        Series::Wide { measures, dimension: None } => {
            let field_labels = fields.labels.field_labels.clone().into_iter().collect();
            let derived = display_text::wide_measure_labels(measures, &field_labels).ok()?;
            ("y", true, measures.iter().map(|measure| derived.labels.get(measure).cloned()).collect::<Option<Vec<_>>>()?)
        }
        Series::Field(field) => {
            let mut distinct: Vec<String> = dataset.rows.iter().filter_map(|row| row.get(field)).filter(|value| !value.is_null()).map(crate::rows::python_str).collect::<HashSet<_>>().into_iter().collect();
            distinct.sort();
            ("color", false, distinct)
        }
    };
    let label_tokens: Vec<Vec<String>> = labels.iter().map(|label| tokens(label)).collect();
    if labels.len() < 2 || label_tokens.iter().any(Vec::is_empty) {
        return None;
    }
    let first = &label_tokens[0];
    let shortest = label_tokens.iter().map(Vec::len).min()?;
    let shared = |reverse: bool| {
        (0..shortest).take_while(|run| {
            let index = |t: &Vec<String>| if reverse { t.len() - 1 - run } else { *run };
            let candidate = normal(&first[index(first)]);
            label_tokens[1..].iter().all(|t| normal(&t[index(t)]) == candidate)
        }).count()
    };
    let leading: Vec<usize> = (0..shared(false)).filter(|i| is_word(&first[*i])).collect();
    // Counted from the end: labels differ in length, so a trailing word has no common forward index.
    let trailing: Vec<usize> = (1..=shared(true)).filter(|back| is_word(&first[first.len() - back])).collect();
    if leading.is_empty() && trailing.is_empty() {
        return None;
    }
    let shortened: Vec<String> = label_tokens.iter().map(|t| t.iter().enumerate().filter(|(i, _)| !leading.contains(i) && !trailing.contains(&(t.len() - i))).map(|(_, token)| token.as_str()).collect::<Vec<_>>().join(" ")).collect();
    // A fix that folds two series into one, or leaves a stub that can't stand alone ("Region A" -> "A"), is no fix.
    if shortened.iter().collect::<HashSet<_>>().len() != shortened.len() || shortened.iter().any(|label| label.chars().count() < MIN_REPEAT_LEN) {
        return None;
    }
    let mut repeated: Vec<&str> = Vec::new();
    for word in leading.iter().map(|i| first[*i].as_str()).chain(trailing.iter().rev().map(|back| first[first.len() - back].as_str())) {
        if !repeated.contains(&word) {
            repeated.push(word);
        }
    }
    let said: HashSet<String> = repeated.iter().map(|word| normal(word)).collect();
    let stated_in = [fields.shared.title.as_ref().map(board_model::facet::DisplayText::as_str), fields.y_label.as_deref()].into_iter().flatten().find(|text| !text.is_empty() && said.is_subset(&tokens(text).iter().map(|token| normal(token)).collect::<HashSet<_>>()));
    // `color:` values are data, and a shared word is often part of the name ("North America" / "South America"); only the chart restating
    // it proves it redundant. Wide measure aliases are the author's own.
    if stated_in.is_none() && !wide {
        return None;
    }
    let once = match stated_in {
        Some(text) => format!("{} already says it, so drop it from the labels.", py_str_repr(text)),
        None => "Say it once, in the chart title or `y_label`, not in every label.".to_string(),
    };
    let listed = |items: &[String]| -> String {
        let quoted: Vec<String> = items.iter().map(|item| py_str_repr(item)).collect();
        if quoted.len() <= 3 { quoted.join(", ") } else { format!("{} and {} more", quoted[..3].join(", "), quoted.len() - 3) }
    };
    let repeated: Vec<String> = repeated.into_iter().map(str::to_string).collect();
    Some(diag::warn_series_labels_repeat_word(id, authored_key, listed(&repeated), listed(&labels), once, listed(&shortened)).at_path(at(id, authored_key)))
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
    // A measure the result lacks is the chart's own error (`ERR-CHART-COLUMN-NOT-IN-RESULT`), not a mostly-null column.
    if rows
        .first()
        .is_none_or(|first| measures.iter().any(|measure| !first.contains_key(*measure)))
    {
        return Vec::new();
    }
    measures
        .into_iter()
        .filter_map(|measure| {
            let nulls = rows.iter().filter(|row| row.get(measure).is_none_or(Value::is_null)).count();
            let share = nulls as f64 / rows.len() as f64;
            (share > 0.5).then(|| diag::warn_y_encoding_mostly_null(id, measure, share, rows.len()).at_path(at(id, "y")).with_field(measure))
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
                if !y_is_numeric(types, rows, y.as_str(), id)? {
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

/// `temporal_single_point.py`: a line or area whose x draws on a temporal scale over exactly one row says a one-point line
/// conveys no trend. An x the dataset does not declare is the chart's own error, not this warning.
pub fn temporal_single_point(id: &str, chart: &Chart, dataset: &Dataset) -> Option<Diagnostic> {
    let (kind, cartesian) = match chart {
        Chart::Line(c) => ("line", &c.cartesian),
        Chart::Area(c) => ("area", &c.cartesian),
        _ => return None,
    };
    let x = cartesian.x.as_ref()?.as_str();
    if dataset.rows.len() != 1 {
        return None;
    }
    let drawn = field_channel(&dataset.schema, &dataset.rows, x, Role::Dimension).ok()?;
    (drawn == ChannelType::Temporal).then(|| {
        diag::warn_temporal_single_point(id, kind)
            .at_path(at(id, "x"))
            .with_field(x)
    })
}

/// The warnings production's render-time detectors raise from the authored chart alone, with no row read: a field bound to two
/// channels, a trend on bars, a centered stack, a second y scale.
pub fn spec(id: &str, chart: &Chart) -> Vec<Diagnostic> {
    let mut out = redundant_encoding(id, chart);
    out.extend(trend_on_bars(id, chart));
    out.extend(centered_no_baseline(id, chart));
    out.extend(dual_axis_competing_scales(id, chart));
    out
}

/// Whether the chart names an `x`, `y` or `color` column its query's result lacks, which production's resolve raises
/// (`ERR-CHART-COLUMN-NOT-IN-RESULT`) before any detector runs.
pub fn names_missing_column(chart: &Chart, dataset: &Dataset) -> bool {
    let Some(fields) = cartesian(chart) else { return false };
    let ys: Vec<&str> = match &fields.y {
        Some(Columns::One(y)) => vec![y.as_str()],
        Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
        None => Vec::new(),
    };
    let named = fields.x.iter().map(|x| x.as_str()).chain(ys).chain(fields.color.iter().map(|color| color.as_str()));
    named.into_iter().any(|column| dataset.schema.get(column).is_err())
}

/// The warnings production's render-time detectors raise for the chart `chart`, named `id`,
/// over the `dataset` it reads, if it reads one.
pub fn data(id: &str, chart: &Chart, dataset: Option<&Dataset>) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if let (Chart::Scatter(scatter), Some(dataset)) = (chart, dataset) {
        out.extend(stacked_in_columns(id, scatter, &dataset.rows));
    }
    out
}

/// `wide_measure_label_collision.py`: one warning per label two measures of a wide `y: [..]` derive alike, from the authored list and the chart's
/// `field_labels` alone. A list whose labels refuse outright is the error `WideY::check` raises where the chart binds, not this warning.
pub fn wide_measure_label_collisions(id: &str, chart: &Chart) -> Vec<Diagnostic> {
    let (
        Chart::Bar(_) | Chart::Line(_) | Chart::Area(_) | Chart::Scatter(_) | Chart::Heatmap(_),
        Some(fields),
    ) = (chart, cartesian(chart))
    else {
        return Vec::new();
    };
    let Some(Columns::Many(ys)) = &fields.y else {
        return Vec::new();
    };
    let measures: Vec<String> = ys.iter().map(|y| y.as_str().to_string()).collect();
    let field_labels = fields.labels.field_labels.clone().into_iter().collect();
    let wide = crate::plot::wide::WideY {
        chart: id,
        measures: &measures,
        field_labels: &field_labels,
        dimension: None,
    };
    wide.check()
        .map(|labels| {
            wide.warnings(&labels)
                .into_iter()
                .map(|warning| warning.at_path(at(id, "y")))
                .collect()
        })
        .unwrap_or_default()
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
        &codes::ERR_TABLE_ROW_ROLE_NOT_FOUND,
        &codes::ERR_CHART_CELL_TYPE_MISMATCH,
        &codes::ERR_TABLE_TRANSPOSE_ROW_COUNT,
        &codes::ERR_TABLE_TRANSPOSE_VISIBLE_UNKNOWN_COLUMN,
        &codes::ERR_TABLE_VISIBLE_UNKNOWN_COLUMN,
    ]
    .iter()
    .any(|code| error.code == code.id)
}

/// Whether production raises `error` while it resolves a table, before any measure: a sign placement a table cannot carry, a percent
/// range, or any exception its resolve raises (a d3 spec error). Its slot keeps the configured width.
pub fn raised_at_table_resolve(error: &Diagnostic) -> bool {
    use diagnostic::codes;
    error.is_raised_by_resolve() || crate::table_text_format::is_numbers_under_text_name(error) || [&codes::ERR_FORMAT_SIGN_PLACEMENT_TABLE_UNSUPPORTED, &codes::ERR_PERCENT_RANGE].iter().any(|code| error.code == code.id)
}

/// Whether production raises `error` only while the engine builds the table at render, where its error card is banded by the table's
/// drawn title block, subtitle included (`table_title_geometry`): every `ERR-TABLE-` check but the one Python also raises while it
/// resolves the table, a number under a text format name (`_text_link_field`). Execute's missing schema table never reaches here: it
/// fails the chart before it resolves.
pub fn raised_at_table_render(error: &Diagnostic) -> bool {
    error.code.starts_with("ERR-TABLE-") && error.code != diagnostic::codes::ERR_TABLE_NOT_FOUND.id && !crate::table_text_format::is_numbers_under_text_name(error)
}

/// The detectors whose warnings a chart reports beside an error production raised after they ran.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Detector {
    /// The detectors that read the authored chart alone ([`spec`]).
    Spec,
    /// The detectors that read a chart's rows without resolving the chart: a percent format on raw counts, a mostly-null y.
    Rows,
    /// `legend_values_unresolved`.
    LegendValues,
    /// `layered_chart_shared_y_axis_scale_mismatch`.
    LayeredScale,
    /// Every other data detector ([`data`], the category counts, the series words, the number formats, ...).
    Data,
}

/// For each error production raises after its data detectors ran (`validate_color_series` at render, a layer's all-null color, a text
/// measure, a bar's repeated rows), the detectors that still report beside it. The color errors keep them all; main's Python warns
/// beside the other two with the spec-level and legend-values detectors only.
const AFTER_ERROR: [(&str, &[Detector]); 6] = [
    (diagnostic::codes::ERR_COLOR_NULL_SERIES.id, &[Detector::Spec, Detector::Rows, Detector::LegendValues, Detector::LayeredScale, Detector::Data]),
    (diagnostic::codes::ERR_LAYER_AXIS_POSITION_ORIENTATION.id, &[Detector::Spec, Detector::Rows, Detector::LegendValues, Detector::LayeredScale, Detector::Data]),
    (diagnostic::codes::ERR_LAYER_COLOR_ALL_NULL.id, &[Detector::Spec, Detector::Rows, Detector::LegendValues, Detector::LayeredScale, Detector::Data]),
    (diagnostic::codes::ERR_BAR_NORMALIZE_NEEDS_COLOR.id, &[Detector::Spec, Detector::Rows, Detector::LegendValues]),
    (diagnostic::codes::ERR_CHART_MEASURE_IS_TEXT.id, &[Detector::Spec, Detector::LegendValues]),
    (diagnostic::codes::ERR_BAR_DUPLICATE_ROWS.id, &[Detector::Spec, Detector::LegendValues]),
];

/// Whether production raises `error` after its data detectors ran over the chart's rows, so the chart reports their warnings ahead of it.
pub fn raised_after_detectors(error: &Diagnostic) -> bool {
    AFTER_ERROR.iter().any(|(code, _)| error.code == *code)
}

/// Whether `detector` still reports beside the error `code` ([`AFTER_ERROR`]).
pub fn keeps(code: &str, detector: Detector) -> bool {
    AFTER_ERROR.iter().any(|(error, kept)| *error == code && kept.contains(&detector))
}

/// Whether production raises `error` while it renders a plot, after sizing placed the chart as one: the
/// error card then takes the plot's slot, not the board's width (`cartesian_errors.rs`). A custom chart's
/// template fails the same way: its card takes the slot of the chart's aspect-ratio box.
pub fn raised_at_render(error: &Diagnostic) -> bool {
    use diagnostic::codes;
    [&codes::ERR_CHART_MEASURE_IS_TEXT, &codes::ERR_BAR_DUPLICATE_ROWS, &codes::ERR_BAR_NORMALIZE_NEEDS_COLOR, &codes::ERR_BAR_NORMALIZE_NO_SHARE, &codes::ERR_BAR_NORMALIZE_TOTAL_LABELS, &codes::ERR_BAR_GROUPED_TIME_SUPPORT_TABLE, &codes::ERR_BAR_HORIZONTAL_TOP_AXIS_COMBO, &codes::ERR_HISTOGRAM_PREAGGREGATED, &codes::ERR_STEP_BAND_MULTI_SERIES, &codes::ERR_BAND_STEP_MULTI_METRIC, &codes::ERR_CUSTOM_RENDER, &codes::ERR_CUSTOM_SVG, &codes::ERR_COLOR_NULL_SERIES, &codes::ERR_LEGEND_ALIGN_UNSUPPORTED, &codes::ERR_CHART_PAINTED_NO_MARKS, &codes::ERR_LABELS_FIELD_NOT_FOUND, &codes::ERR_SPAN_MIDDLE_ALIGNED_LABELS, &codes::ERR_STACKED_MIDDLE_ALIGNED_LABELS, &codes::ERR_ANNOTATION_UNSUPPORTED, &codes::ERR_PATTERN_FALLBACK_FLAT].iter().any(|code| error.code == code.id) || crate::x_errors::is_x_error(error) || crate::mirror::is_render_error(error) || crate::layer_checks::is_render_error(error)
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
            // Python's dict merges 1 and 1.0 into one group.
            let group = x.as_f64().map_or_else(|| crate::multiples::canonical_key(x), |number| format!("n{}", number + 0.0));
            *sums.entry(group).or_insert(0.0) += value;
        }
        sums.into_values().find(|total| total.abs() > ZERO_EPSILON && (total - 1.0).abs() > SUMS_TO_ONE_TOLERANCE)
    })?;
    Some(diag::warn_normalize_percent_format_reads_raw_value(id, format, field, d3rs::py_float::format_g(total)).at_path(at(id, "style.axis_y.labels.format")).with_field(field))
}

/// `raise_missing_chart_column` over a bar, line, area or scatter's `tooltip:` columns: the first naming a column its query's rows lack. A
/// result with no column passes.
pub fn tooltip_missing_column(styles: &crate::board::ChartStyles, chart: &Chart, run: &crate::run::RunResult, id: &board_model::ids::ChartId) -> Result<Option<Diagnostic>, Diagnostic> {
    let tooltip = match chart {
        Chart::Bar(c) => &c.tooltip.tooltip,
        Chart::Line(c) => &c.tooltip.tooltip,
        Chart::Area(c) => &c.tooltip.tooltip,
        Chart::Scatter(c) => &c.tooltip.tooltip,
        _ => return Ok(None),
    };
    let Some(query) = crate::query_id(chart)? else { return Ok(None) };
    let rows = &run.dataset(query, id)?.rows;
    let mut available: Vec<&str> = rows.iter().flat_map(|row| row.keys().map(String::as_str)).collect();
    available.sort_unstable();
    available.dedup();
    let missing = tooltip.iter().enumerate().find(|(_, entry)| !available.is_empty() && !available.contains(&entry.column.as_str()));
    missing.map(|(i, entry)| Ok(diag::err_chart_column_not_in_result(styles.public_id(id)?, format!("tooltip[{i}]"), entry.column.as_str(), query.name().as_str().to_string(), available))).transpose()
}

/// The error production raises on `chart`'s own rows that the engine refuses the chart for before it can name it: a plotted measure that is text
/// (`ERR-CHART-MEASURE-IS-TEXT`) or a bar's category in more than one row (`ERR-BAR-DUPLICATE-ROWS`), both in [`AFTER_ERROR`].
pub fn refused_error(chart: &Chart, dataset: &Dataset) -> Option<&'static str> {
    use crate::column_kind::{field_channel, Role};
    let (fields, bar) = match chart {
        Chart::Bar(c) => (&c.cartesian, true),
        Chart::Line(c) => (&c.cartesian, false),
        Chart::Area(c) => (&c.cartesian, false),
        Chart::Scatter(c) => (&c.cartesian, false),
        _ => return None,
    };
    let Some(Columns::One(y)) = &fields.y else { return None };
    let text = field_channel(&dataset.schema, &dataset.rows, y.as_str(), Role::Measure).err().filter(raised_after_detectors);
    let repeated = || {
        let x = fields.x.as_ref()?;
        (bar && fields.multiples.is_none()).then_some(())?;
        plot_key_fields("bar", &dataset.schema, &dataset.rows, x.as_str(), &[y.as_str()], fields.color.as_ref().map(|color| color.as_str())).and_then(|key| duplicate_rows("", "Bar", &key, &dataset.rows)).err().filter(raised_after_detectors)
    };
    text.or_else(repeated).map(|error| error.code)
}

/// WARN-SINGLE-SERIES-PALETTE-EXTRA-COLORS: the chart's own `single_series_palette` lists several colors on a bar, line,
/// area or scatter chart with no `color:`, one y column and no layers, which paints every mark in one color.
pub fn one_color_palette(placed: &crate::derived::Placed<'_>, chart_type: &str) -> Result<Option<Diagnostic>, Diagnostic> {
    let one_color = match placed.chart {
        Chart::Bar(c) => c.layers.is_empty() && single_series(&c.cartesian),
        Chart::Line(c) => c.layers.is_empty() && single_series(&c.cartesian),
        Chart::Area(c) => c.layers.is_empty() && single_series(&c.cartesian),
        Chart::Scatter(c) => c.layers.is_empty() && single_series(&c.cartesian),
        _ => false,
    };
    let count = if one_color { placed.own_single_series_colors()? } else { 0 };
    if count < 2 {
        return Ok(None);
    }
    let path = format!("charts.{}.style.color.categorical.single_series_palette", placed.public_id);
    Ok(Some(diag::warn_single_series_palette_extra_colors(path, count, chart_type, placed.single_series_ink()?)))
}

/// WARN-POINT-SIZE-SET-WITH-SIZE-CHANNEL: the chart's own `marks.point.size` on a scatter chart that binds `size:`, whose
/// column gives each point its own size, so the one constant the key sets is never drawn.
pub fn point_size_with_size_channel(placed: &crate::derived::Placed<'_>) -> Option<Diagnostic> {
    use model_core::LeafValues;
    let Chart::Scatter(chart) = placed.chart else { return None };
    let field = chart.size.as_ref()?.as_str();
    let mut authored = None;
    placed.own.charts.scatter.leaf_values("", &mut |path, value| {
        if path == "marks.point.size" {
            authored = Some(value.spell());
        }
    });
    let path = format!("charts.{}.style.marks.point.size", placed.public_id);
    authored.map(|value| diag::warn_point_size_set_with_size_channel(path, value.to_string(), field))
}

fn single_series(fields: &CartesianChartFields) -> bool {
    fields.color.is_none() && !matches!(fields.y, Some(Columns::Many(_)))
}

/// WARN-LABEL-STYLE-WITHOUT-LABELS: the chart's own value-label styling (a leaf under `marks.<mark>.labels` other than
/// `visible`, or under `marks.text` on a chart with no annotations, which it also styles) on a bar, line or scatter chart
/// that draws no value labels. `drawn` is the family's own verdict: a line's counts the last-value labels its names inside the
/// plot add (`line::attempt_labels`), which `marks.line.labels` styles.
pub fn label_style_without_labels(placed: &crate::derived::Placed<'_>, drawn: bool) -> Vec<Diagnostic> {
    use model_core::{LeafValues, Spell};
    let own = &placed.own.charts;
    let (chart_type, mark, visible, annotated, own): (_, _, _, _, &dyn LeafValues) = match placed.chart {
        Chart::Bar(c) => ("bar", "bar", &c.style.marks.bar.labels.labels.base.visible, !c.annotations.is_empty(), &own.bar),
        Chart::Line(c) => ("line", "line", &c.style.marks.line.labels.base.visible, !c.annotations.is_empty(), &own.line),
        Chart::Scatter(c) => ("scatter", "point", &c.style.marks.point.point.labels.base.visible, !c.annotations.is_empty(), &own.scatter),
        _ => return Vec::new(),
    };
    if drawn {
        return Vec::new();
    }
    let labels = format!("marks.{mark}.labels.");
    let visible_leaf = format!("{labels}visible");
    let mut leaves: Vec<(String, Value)> = Vec::new();
    own.leaf_values("", &mut |path, value| {
        if (path.starts_with(&labels) && path != visible_leaf) || (!annotated && path.starts_with("marks.text.")) {
            leaves.push((path.to_string(), value.spell()));
        }
    });
    // A model reports its own path beside its leaves: the deepest ones are the authored keys.
    let deepest = |path: &str| !leaves.iter().any(|(other, _)| other.len() > path.len() && other.starts_with(path) && other.as_bytes()[path.len()] == b'.');
    let base = format!("charts.{}.style", placed.public_id);
    let visible_path = format!("{base}.{visible_leaf}");
    let visible = format!("`{}`", visible.spell());
    leaves
        .iter()
        .filter(|(path, _)| deepest(path))
        .map(|(path, value)| diag::warn_label_style_without_labels(format!("{base}.{path}"), value.to_string(), chart_type, visible_path.as_str(), visible.as_str()))
        .collect()
}
