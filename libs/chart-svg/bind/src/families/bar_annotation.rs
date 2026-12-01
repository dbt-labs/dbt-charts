//! A bar's rules, bands and notes baked into [`bound::Annotation`] (production's
//! `resolve/chart/_annotations.py` for a bar, vertical or horizontal): the category x is a slot per band, the
//! `y` the measure on either axis. The shapes the engine's layout does not follow yet refuse by name here.

use board_model::chart::BarChart;
use board_model::style::bar::StackMode;
use color::Rgba;
use diagnostic::diag::{err_annotation_unsupported, err_internal};
use diagnostic::{py_str, refuse, Diagnostic};
use serde_json::Value;

use crate::annotation::{self, Point, XKind};
use crate::bound::{self, BandDomain, Key, Pos};
use crate::category_colors::CategoryColorScale;
use crate::column_kind::ChannelType;
use crate::derived::Placed;
use crate::families::cartesian::{unsupported, ColorSeries};
use crate::formats::{Formats, ResolvedFormat};
use crate::run::RunResult;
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
}

/// The chart's annotations baked, and the gaps they draw nothing in.
pub fn bake(plotted: &Plotted<'_>) -> Result<(Vec<Vec<bound::Annotation>>, Vec<Diagnostic>), Diagnostic> {
    let chart = plotted.chart;
    if chart.annotations.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // A rule's hover under `multiples:` names the value its first panel computed in every panel, which the bake does not carry.
    // Its label's headroom above the panels is production's for a y rule on a vertical bar alone.
    let beyond = |annotation: &board_model::chart::annotation::Annotation| match annotation {
        board_model::chart::annotation::Annotation::Rule(rule) => rule.base.text.is_some() && (plotted.horizontal || rule.x.is_some()),
        board_model::chart::annotation::Annotation::Note(_) => true,
        board_model::chart::annotation::Annotation::Band(_) | board_model::chart::annotation::Annotation::Trend(_) => false,
    };
    if plotted.panels.len() > 1 && chart.annotations.iter().any(|annotation| annotation::reads(annotation).computes_on_y || beyond(annotation)) {
        return Err(unsupported(refuse!("a bar with a computed or labeled annotation under `multiples:` is not supported")));
    }
    // A numeric x lands on a category axis as strings, which a number anchor cannot name (`bar/vertical.rs` and `bar/horizontal.rs`,
    // `refuse_numeric_x_on_bands`): any annotation placing a number on x, an anchor, a range's bound or a trend's samples (the numeric x column).
    if plotted.time_x.is_none() && plotted.number_x.is_none() && plotted.x_type == ChannelType::Quantitative && chart.annotations.iter().any(places_a_number_on_x) {
        return Err(err_annotation_unsupported(plotted.placed.public_id, "numeric-x category-axis bar"));
    }
    // A date x stands on a band whose cells are the rows' own text; an anchor on that x (a rule, a band, a note, a computed one) lands
    // where production's axis places it, and a trend fits over it: the bake follows neither.
    if plotted.time_x.is_none() && plotted.x_type == ChannelType::Temporal && chart.annotations.iter().any(|annotation| matches!(annotation, board_model::chart::annotation::Annotation::Trend(_)) || annotation::reads(annotation).anchors_x || annotation::reads(annotation).computes_on_x) {
        return Err(unsupported(refuse!("a bar with a trend or an `x` anchor on a date x is not supported")));
    }
    // A category is the cell's `str()` (`_annotations.py`: `str(cell)`), so a null reads `None` and a boolean `True`, where a
    // band is keyed by its Vega text (`row_str`): the slot is the band the row stands in.
    let point = |row: usize, y: f64| {
        if let Some(number) = plotted.number_x {
            let Some(Pos::Num(at)) = number[row] else { return Err(err_internal("every row of a number x has a number")) };
            return Ok(Point { x: at, cell: py_str(plotted.dataset.rows[row].get(plotted.x_field).unwrap_or(&Value::Null)), y });
        }
        if let Some(time) = plotted.time_x {
            let instant = match &time[row] { Some(Pos::Time(instant)) => Some(instant), _ => None }.ok_or_else(|| err_internal("every row of a time x has an instant"))?;
            return Ok(Point { x: instant.at, cell: annotation::time_cell(&plotted.xs[row], instant)?, y });
        }
        let slot = plotted.categories.keys().iter().position(|band| band == &plotted.xs[row]).ok_or_else(|| err_internal("a row's category is a band"))?;
        Ok(Point { x: slot as f64, cell: py_str(plotted.dataset.rows[row].get(plotted.x_field).unwrap_or(&Value::Null)), y })
    };
    let rows = |rows: &mut dyn Iterator<Item = usize>| rows.filter_map(|row| plotted.y_values[row].map(|y| point(row, y))).collect::<Result<Vec<_>, Diagnostic>>();
    let points = rows(&mut (0..plotted.dataset.rows.len()))?;
    let categories: Vec<String> = points.iter().map(|point| point.cell.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let coloring = plotted.color.map(|(field, _, palette, scales)| annotation::Coloring { rows: plotted.dataset, field, palette, scales });
    let ink = annotation::SeriesInk::of(plotted.placed, coloring)?;
    // A computed anchor reads its own panel's rows (`_scopes`); a panel's key is its facet values as production's `_panel_key` writes them.
    let panel_points = plotted.panels.iter().map(|panel| rows(&mut panel.iter().copied())).collect::<Result<Vec<_>, Diagnostic>>()?;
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
    let columns: Vec<annotation::PlottedColumn> = std::iter::once(annotation::PlottedColumn { name: plotted.y_field, place: "y".to_string(), reads: None })
        .chain(layers.iter().copied().enumerate().filter_map(|(at, layer)| Some(annotation::PlottedColumn { name: layer.base().y.as_deref()?, place: format!("layers[{at}].y"), reads: None })))
        .collect();
    let refuse = |annotation: &board_model::chart::annotation::Annotation| super::line::refuse_layered_annotations("a bar", &layers, annotation, true);
    let panels: Vec<annotation::Plotted> = panel_points
        .iter()
        .zip(series)
        .zip(&keys)
        .map(|((points, series), key)| annotation::Plotted {
            panel: key.as_deref(),
            chart_id: plotted.placed.public_id,
            columns: &columns,
            refuse: Some(&refuse),
            area: false,
            horizontal: plotted.horizontal,
            points,
            x: match (plotted.time_x, plotted.number_x) { (Some(_), _) => XKind::Time, (_, Some(_)) => XKind::Number, _ => XKind::Category(&categories) },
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
    if plotted.time_x.is_some() {
        return Err(err_annotation_unsupported(plotted.placed.public_id, "time-axis bar"));
    }
    Ok(baked)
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
