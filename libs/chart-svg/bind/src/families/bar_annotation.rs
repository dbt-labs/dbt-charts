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
    pub x_field: &'a str,
    pub y_field: &'a str,
    pub y_format: &'a ResolvedFormat,
    pub formats: Formats<'a>,
    pub dataset: &'a Dataset,
    pub categories: &'a BandDomain,
    pub xs: &'a [Key],
    /// Each dataset row's measure, `None` for a null.
    pub y_values: &'a [Option<f64>],
    /// The `color:` field, its series, the palette they paint in and the board's scales for it.
    pub color: Option<(&'a str, &'a ColorSeries, &'a [String], &'a [CategoryColorScale])>,
}

/// The chart's annotations baked, and the gaps they draw nothing in.
pub fn bake(plotted: &Plotted<'_>) -> Result<(Vec<bound::Annotation>, Vec<Diagnostic>), Diagnostic> {
    let chart = plotted.chart;
    if chart.annotations.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    if !chart.layers.is_empty() {
        return Err(unsupported(refuse!("a bar with `layers:` and `annotations:` is not supported")));
    }
    if chart.cartesian.multiples.is_some() {
        return Err(unsupported(refuse!("a bar with `annotations:` under `multiples:` is not supported")));
    }
    if plotted.color.is_some() && chart.style.stack != StackMode::None {
        return Err(unsupported(refuse!("a stacked bar with `annotations:` is not supported")));
    }
    if plotted.time_x.is_none() && plotted.x_type != ChannelType::Nominal {
        return Err(unsupported(refuse!("a bar with `annotations:` and a time or number x is not supported")));
    }
    // A category is the cell's `str()` (`_annotations.py`: `str(cell)`), so a null reads `None` and a boolean `True`, where a
    // band is keyed by its Vega text (`row_str`): the slot is the band the row stands in.
    let point = |row: usize, y: f64| {
        if let Some(time) = plotted.time_x {
            let Some(Pos::Time(instant)) = &time[row] else { unreachable!("a time x places each row at an instant: a null x was refused") };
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
    let series = ink.series(
        |name| {
            let (_, colors, ..) = plotted.color.expect("a split series has colors");
            let seat = annotation::seat(colors, name)?;
            rows(&mut (0..plotted.dataset.rows.len()).filter(|&row| colors.of_row[row] == seat))
        },
        None,
    )?;
    let columns = [annotation::PlottedColumn { name: plotted.y_field, place: "y".to_string(), reads: None }];
    let baked = annotation::bake_one(
        annotation::Plotted {
            panel: None,
            chart_id: plotted.placed.public_id,
            columns: &columns,
            refuse: None,
            area: false,
            horizontal: plotted.horizontal,
            points: &points,
            x: if plotted.time_x.is_some() { XKind::Time } else { XKind::Category(&categories) },
            family: plotted.placed.style.charts.bar.annotated.annotations.as_ref(),
            scope: plotted.placed.scope,
            canvas: plotted.canvas,
            series,
            rendered_at: plotted.run.env.rendered_at,
            y_format: plotted.y_format,
            x_format: None,
            formats: plotted.formats,
        },
        &chart.annotations,
    )?;
    // Production resolves every annotation first, then draws none over a vertical bar on a time axis (`vertical.rs`); the
    // horizontal one never gets here.
    if plotted.time_x.is_some() {
        return Err(err_annotation_unsupported(plotted.placed.public_id, "time-axis bar"));
    }
    Ok(baked)
}
