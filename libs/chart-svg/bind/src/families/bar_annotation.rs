//! A bar's rules, bands and notes baked into [`bound::Annotation`] (production's
//! `resolve/chart/_annotations.py` for a bar, vertical or horizontal): the category x is a slot per band, the
//! `y` the measure on either axis. The shapes the engine's layout does not follow yet refuse by name here.

use board_model::chart::{BarChart, Columns};
use board_model::style::bar::StackMode;
use color::Rgba;
use diagnostic::diag::{err_annotation_unsupported, err_internal};
use diagnostic::{py_str, Diagnostic};
use serde_json::Value;

use crate::annotation::{self, Point, XKind};
use crate::bound::{self, BandDomain, Key, Pos};
use crate::category_colors::CategoryColorScale;
use crate::column_kind::ChannelType;
use crate::derived::Placed;
use crate::families::cartesian::ColorSeries;
use crate::formats::{Formats, ResolvedFormat};
use crate::rows::row_str;
use crate::run::RunResult;
use crate::time_axis::TimeAxis;
use column_types::Dataset;

/// What a bar's annotations read of it.
pub struct Plotted<'a> {
    pub chart: &'a BarChart,
    pub placed: &'a Placed<'a>,
    pub run: &'a RunResult,
    pub canvas: Rgba,
    pub horizontal: bool,
    pub x_type: ChannelType,
    /// Where each row sits when the x draws on a continuous time scale rather than a band.
    pub(crate) time_x: Option<&'a [Option<Pos>]>,
    /// Where each row sits when the x draws on a continuous number scale (`bar/continuous.rs`).
    pub(crate) number_x: Option<&'a [Option<Pos>]>,
    /// The dates stand on the point scale value labels give them: production still reads them as a time axis (`vertical.rs`: `time`).
    pub(crate) on_point: bool,
    pub x_field: &'a str,
    pub y_field: &'a str,
    pub y_format: &'a ResolvedFormat,
    pub formats: Formats<'a>,
    pub dataset: &'a Dataset,
    pub categories: &'a BandDomain,
    pub xs: &'a [Key],
    /// The dataset rows of each small-multiples panel (one entry for a chart with none).
    pub panels: &'a [Vec<usize>],
    /// Each dataset row's measure, `None` for a null.
    pub y_values: &'a [Option<f64>],
    /// The `color:` field, its series, the palette they paint in and the board's scales for it.
    pub color: Option<(&'a str, &'a ColorSeries, &'a [String], &'a [CategoryColorScale])>,
    /// Each layer's y column an annotation can name, over the layer's own rows.
    pub layer_columns: &'a [annotation::LayerColumn<'a>],
}

/// The chart's annotations baked, and the gaps they draw nothing in.
pub fn bake(plotted: &Plotted<'_>) -> Result<(Vec<Vec<bound::Annotation>>, Vec<Diagnostic>), Diagnostic> {
    let chart = plotted.chart;
    if chart.annotations.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // A numeric x lands on a category axis as strings, which a number anchor cannot name (`bar/vertical.rs` and `bar/horizontal.rs`,
    // `refuse_numeric_x_on_bands`): any annotation placing a number on x, an anchor, a range's bound or a trend's samples (the numeric x column).
    if plotted.time_x.is_none() && plotted.number_x.is_none() && plotted.x_type == ChannelType::Quantitative && chart.annotations.iter().any(places_a_number_on_x) {
        return Err(err_annotation_unsupported(plotted.placed.public_id, "numeric-x category-axis bar"));
    }
    // A category is the cell's `str()` (`_annotations.py`: `str(cell)`), so a null reads `None` and a boolean `True`, where a
    // band is keyed by its Vega text (`row_str`): the slot is the band the row stands in.
    // A date x on a band reads each row's date as a time x does (`_annotations.py`: `_x_days`), so a date anchor, a range, a computed
    // `min()`/`max()` and a trend's samples are dates the layout places by interpolating over the bands' own days. A row whose x
    // reads as no date stands in no band and anchors nothing.
    let dated_band = plotted.time_x.is_none() && plotted.number_x.is_none() && plotted.x_type == ChannelType::Temporal;
    let dates = dated_band.then(|| TimeAxis::over(plotted.dataset.rows.iter().map(|row| row_str(row, plotted.x_field))));
    let point = |row: usize, y: f64| {
        if let Some(number) = plotted.number_x {
            let Some(Pos::Num(at)) = number[row] else { return Err(err_internal("every row of a number x has a number")) };
            return Ok(Point { x: at, cell: py_str(plotted.dataset.rows[row].get(plotted.x_field).unwrap_or(&Value::Null)), y });
        }
        if dates.is_some() || plotted.time_x.is_some() {
            let instant = match (&dates, plotted.time_x) {
                (Some(dates), _) => dates.get(&row_str(&plotted.dataset.rows[row], plotted.x_field)),
                (None, Some(time)) => match &time[row] { Some(Pos::Time(instant)) => Some(instant), _ => None },
                (None, None) => None,
            }
            .ok_or_else(|| err_internal("every row of a time x has an instant"))?;
            return Ok(Point { x: instant.at, cell: annotation::time_cell(&plotted.xs[row], instant)?, y });
        }
        let slot = plotted.categories.keys().iter().position(|band| band == &plotted.xs[row]).ok_or_else(|| err_internal("a row's category is a band"))?;
        Ok(Point { x: slot as f64, cell: py_str(plotted.dataset.rows[row].get(plotted.x_field).unwrap_or(&Value::Null)), y })
    };
    let dated_row = |row: usize| dates.as_ref().is_none_or(|dates| dates.get(&row_str(&plotted.dataset.rows[row], plotted.x_field)).is_some());
    let rows = |rows: &mut dyn Iterator<Item = usize>| rows.filter(|&row| dated_row(row)).filter_map(|row| plotted.y_values[row].map(|y| point(row, y))).collect::<Result<Vec<_>, Diagnostic>>();
    // A list `y:` folds its measures into one series each; its annotations are one ink's, its base scope reads the first measure's rows
    // alone, and each measure its own when a `y_column` names it.
    let wide_measures: Vec<&str> = match &chart.cartesian.y {
        Some(Columns::Many(measures)) => measures.iter().map(|measure| measure.as_str()).collect(),
        _ => Vec::new(),
    };
    let first_measure = wide_measures.first().copied();
    let points = match first_measure {
        Some(first) => rows(&mut (0..plotted.dataset.rows.len()).filter(in_measure(plotted.dataset, first)))?,
        None => rows(&mut (0..plotted.dataset.rows.len()))?,
    };
    let categories: Vec<String> = points.iter().map(|point| point.cell.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let coloring = plotted.color.filter(|_| wide_measures.is_empty()).map(|(field, _, palette, scales)| annotation::Coloring { rows: plotted.dataset, field, palette, scales });
    let ink = if wide_measures.is_empty() { annotation::SeriesInk::of(plotted.placed, coloring)? } else { annotation::SeriesInk::wide(plotted.placed)? };
    // A computed anchor reads its own panel's rows (`_scopes`); a panel's key is its facet values as production's `_panel_key` writes them.
    let panel_points = plotted
        .panels
        .iter()
        .map(|panel| match first_measure {
            Some(first) => rows(&mut panel.iter().copied().filter(in_measure(plotted.dataset, first))),
            None => rows(&mut panel.iter().copied()),
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let measure_points = plotted
        .panels
        .iter()
        .map(|panel| wide_measures.iter().map(|measure| rows(&mut panel.iter().copied().filter(in_measure(plotted.dataset, measure)))).collect::<Result<Vec<_>, Diagnostic>>())
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let stacked = plotted.color.is_some() && chart.style.stack != StackMode::None;
    let series = plotted
        .panels
        .iter()
        .zip(&panel_points)
        .map(|(panel, points)| {
            ink.series(
                |name| {
                    let (_, colors, ..) = plotted.color.expect("a split series has colors");
                    let seat = annotation::seat(colors, name)?;
                    rows(&mut panel.iter().copied().filter(|&row| colors.of_row[row] == seat))
                },
                stacked.then(|| annotation::stacked_total(points)),
            )
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let keys = plotted
        .panels
        .iter()
        .map(|panel| {
            let Some(multiples) = &chart.cartesian.multiples else { return Ok(None) };
            let row = &plotted.dataset.rows[panel[0]];
            let cells: Vec<&Value> = [&multiples.rows, &multiples.columns].into_iter().flatten().map(|field| &row[field.as_str()]).collect();
            serde_json::to_string(&cells).map(Some).map_err(|error| err_internal(error.to_string()))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let layers = crate::layers::drawn_layers(&chart.layers);
    let shared_ink = crate::derived::secondary_ink(plotted.placed.style)?;
    let columns_by_panel: Vec<Vec<annotation::PlottedColumn>> = measure_points
        .iter()
        .map(|per_measure| {
            let y_columns = annotation::plotted_columns(chart.cartesian.y.as_ref(), plotted.y_field, false);
            let y_columns = match ink.one() {
                Some(one) if !wide_measures.is_empty() => annotation::wide_columns(y_columns, per_measure, one),
                _ => y_columns,
            };
            y_columns.into_iter().chain(plotted.layer_columns.iter().map(|column| column.column(None, &shared_ink))).collect()
        })
        .collect();
    let panels: Vec<annotation::Plotted> = panel_points
        .iter()
        .zip(series)
        .zip(&keys)
        .zip(&columns_by_panel)
        .map(|(((points, series), key), columns)| annotation::Plotted {
            panel: key.as_deref(),
            chart_id: plotted.placed.public_id,
            columns,
            x_more: &[],
            horizontal: plotted.horizontal,
            band: plotted.x_type == ChannelType::Temporal,
            points,
            x: match (plotted.time_x, plotted.number_x) { (Some(_), _) => XKind::Time, _ if dated_band => XKind::Time, (_, Some(_)) => XKind::Number, _ => XKind::Category(&categories) },
            y_categories: None,
            family: plotted.placed.style.charts.bar.annotated.annotations.as_ref(),
            scope: plotted.placed.scope,
            canvas: plotted.canvas,
            series,
            rendered_at: plotted.run.env.rendered_at,
            y_format: plotted.y_format,
            x_format: None,
            formats: plotted.formats,
        })
        .collect();
    let mut baked = annotation::bake(&panels, &chart.annotations)?;
    // Once a layer pins a side every layer reads its own scale: a y anchor naming a layer's column sits on that layer's axis.
    if crate::layer_axis::pins_a_side(&layers) {
        for annotation in baked.0.iter_mut().flatten() {
            let reads = annotation::reads(&chart.annotations[annotation.index]);
            if let Some(name) = reads.y_column.filter(|_| reads.reads_y) {
                annotation.layer = layers.iter().position(|layer| layer.base().y.as_deref() == Some(name));
            }
        }
    }
    // Production resolves every annotation first, then draws none over a vertical bar on a time axis (`vertical.rs`); the
    // horizontal one never gets here.
    if plotted.time_x.is_some() || plotted.on_point {
        return Err(err_annotation_unsupported(plotted.placed.public_id, "time-axis bar"));
    }
    Ok(baked)
}

/// The rows of one measure of a list `y:`'s fold.
fn in_measure<'a>(dataset: &'a Dataset, measure: &'a str) -> impl Fn(&usize) -> bool + 'a {
    move |row| dataset.rows[*row].get(crate::wide::WIDE_KEY_FIELD).and_then(Value::as_str) == Some(measure)
}

/// Whether an annotation places a number on x (`Annotation::x_numbers`): a number anchor, a range bound, or a trend, whose samples are the x column.
fn places_a_number_on_x(annotation: &board_model::chart::annotation::Annotation) -> bool {
    use board_model::chart::annotation::{Anchor, Annotation, AnchorScalar};
    let number = |scalar: &AnchorScalar| matches!(scalar, AnchorScalar::Number(_));
    let bound = |bound: &model_core::Tri<AnchorScalar>| matches!(bound, model_core::Tri::Value(AnchorScalar::Number(_)));
    let anchored = |anchor: &Option<Anchor>| match anchor {
        Some(Anchor::Scalar(scalar)) => number(scalar),
        Some(Anchor::Range(range)) => bound(&range.from) || bound(&range.to),
        None => false,
    };
    match annotation {
        Annotation::Rule(rule) => anchored(&rule.x),
        Annotation::Band(band) => anchored(&band.x),
        Annotation::Note(note) => note.x.as_ref().is_some_and(|anchor| number(&anchor.0)),
        Annotation::Trend(_) => true,
    }
}
