//! A scatter's rules, bands, notes and trends baked into [`bound::Annotation`] (the engine's
//! `resolve_annotations` for a scatter): the number x is plotted as its value, the number y as its own.
//! An ordinal date x is the engine's own payload error.

use crate::context::Context;
use board_model::chart::{Columns, ScatterChart};
use diagnostic::{diag, Diagnostic};

use crate::annotation::{self, ColumnReads, Point, PlottedColumn, Series, XKind, YCategories};
use crate::bound::{self, Key, Pos};
use crate::category_colors::{series_colors, CategoryColorScale};
use crate::decode::decode;
use crate::column_kind::ChannelType;
use crate::derived::Placed;
use crate::families::cartesian::{value, ColorSeries, Prelude};
use crate::formats::ResolvedFormat;
use crate::run::RunResult;
use column_types::Dataset;
use color::Rgba;

/// What a scatter's annotations read of it.
pub struct Plotted<'a> {
    pub chart: &'a ScatterChart,
    pub placed: &'a Placed<'a>,
    pub prelude: &'a Prelude<'a>,
    pub run: &'a RunResult,
    pub canvas: Rgba,
    pub types: (ChannelType, ChannelType),
    pub y_format: &'a ResolvedFormat,
    pub x_format: &'a ResolvedFormat,
    pub dataset: &'a Dataset,
    /// The query's own rows, which a list `y:` annotates (`dataset` is its fold).
    pub source: &'a Dataset,
    pub xs: &'a [Key],
    pub ys: &'a [Key],
    /// Where each drawn row stands on a time or text x and the header it prints, parallel to `drawn`; a number x has none.
    pub x: Option<(&'a [Pos], &'a [String], bool)>,
    /// The dataset rows of each panel under `multiples:`, one panel holding every row without it.
    pub panels: Vec<&'a [usize]>,
    /// Where a source row's x cell stands on a time or text x, with the cell's own text; `None` where it stands nowhere. A number x has none.
    pub place: Option<&'a PlaceX<'a>>,
    /// A text y's every category, its categories in slot order (one list for the shared axis or one per panel that narrows to its own) and each
    /// drawn row's slot on its panel's, parallel to `drawn`; `None` for a number y.
    pub y: Option<YPlaced<'a>>,
    /// The dataset rows the scatter draws a point for.
    pub drawn: &'a [usize],
    /// The `color:` is a number ramp, which names no series.
    pub gradient: bool,
    /// The categorical `color:`'s series, when the chart has one.
    pub colors: Option<&'a ColorSeries>,
    pub palette: &'a [String],
    pub scales: &'a [CategoryColorScale],
}

/// A number x's value and its cell text, or `None` where the row has none.
fn number_x(x: &Key) -> Result<Option<(f64, String)>, Diagnostic> {
    let cell = match x {
        Key::Null => return Ok(None),
        Key::Int(x) => x.to_string(),
        Key::Num { text, .. } => text.clone(),
        other => unreachable!("a number x is a number: {other:?}"),
    };
    Ok(value(x)?.map(|x| (x, cell)))
}

/// A row's plotted point, or `None` where it has no number x or no number y.
fn point(x: &Key, y: &Key) -> Result<Option<Point>, Diagnostic> {
    let (Some((x, cell)), Some(y)) = (number_x(x)?, value(y)?) else { return Ok(None) };
    Ok(Some(Point { x, cell, y }))
}

/// Where a source row's x cell stands on a time or text x.
pub type PlaceX<'a> = dyn Fn(&Key) -> Result<Option<(f64, String)>, Diagnostic> + 'a;

/// A text y's every category, one list of slot categories per panel and the slot of each drawn row.
pub type YPlaced<'a> = (&'a [String], Vec<&'a [String]>, &'a [f64]);

/// A text y's every category, each panel's categories in slot order and each drawn row's slot on its panel's.
pub type YRows = (Vec<String>, Vec<Vec<String>>, Vec<f64>);

/// A source row's plotted point where its x stands on a time or text x, else on the number one.
fn located(plotted: &Plotted<'_>, x: &Key, y: &Key) -> Result<Option<Point>, Diagnostic> {
    let Some(place) = plotted.place else { return point(x, y) };
    let Some(y) = value(y)? else { return Ok(None) };
    let Some((x, cell)) = place(x)? else { return Ok(None) };
    Ok(Some(Point { x, cell, y }))
}

/// The chart's annotations baked, and the gaps they draw nothing in.
pub fn bake(context: &Context, plotted: &Plotted<'_>) -> Result<(Vec<Vec<bound::Annotation>>, Vec<diagnostic::Diagnostic>), Diagnostic> {
    let chart = plotted.chart;
    if chart.annotations.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // The engine maps a date x's annotations through its time scale, which an ordinal date x's bands are not (`annotation_ctx`).
    if plotted.types.0 == ChannelType::Temporal && !plotted.x.is_some_and(|(at, _, _)| at.iter().all(|pos| matches!(pos, Pos::Time(_)))) {
        return Err(diagnostic::annotation_reason::date_x_needs_a_time_scale(plotted.placed.public_id, 0));
    }
    // A list `y:` annotates the query's own rows, not the fold: each listed y reads the rows with a number x and its own number.
    let listed: Vec<&str> = match &chart.cartesian.y {
        Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
        _ => Vec::new(),
    };
    let listed_rows: Vec<Vec<(usize, Point)>> = if listed.is_empty() {
        Vec::new()
    } else {
        let source = decode(context, plotted.source)?;
        let xs = source.keys(plotted.prelude.x_field)?;
        listed
            .iter()
            .map(|y| {
                let ys = source.keys(y)?;
                xs.iter().zip(ys).enumerate().filter_map(|(row, (x, y))| located(plotted, x, y).transpose().map(|point| point.map(|point| (row, point)))).collect::<Result<Vec<_>, Diagnostic>>()
            })
            .collect::<Result<_, _>>()?
    };
    // A drawn row of a number x and y holds a number in each (`bind`'s `drawn`).
    let drawn_rows: Vec<(usize, Point)> = if listed.is_empty() {
        plotted
            .drawn
            .iter()
            .enumerate()
            .map(|(at, &row)| {
                let y = match &plotted.y {
                    Some((_, _, slots)) => slots[at],
                    None => value(&plotted.ys[row])?.expect("a drawn row has a number y"),
                };
                let (x, cell) = match plotted.x {
                    None => number_x(&plotted.xs[row])?.expect("a drawn row has a number x"),
                    Some((places, headers, _)) => match &places[at] {
                        Pos::Time(instant) => (instant.at, annotation::time_cell(&plotted.xs[row], instant)?),
                        Pos::Band(slot) => (*slot as f64, headers[at].clone()),
                        other => unreachable!("a time or text x stands on a time or band: {other:?}"),
                    },
                };
                Ok((row, Point { x, cell, y }))
            })
            .collect::<Result<_, Diagnostic>>()?
    } else {
        Vec::new()
    };
    // A number `color:` is a ramp on the chart, yet its annotations split by the `str()` of each value.
    let coloring = match chart.cartesian.color.as_ref() {
        Some(field) if !listed.is_empty() => Some(annotation::Coloring { rows: plotted.source, field: field.as_str(), palette: plotted.palette, scales: plotted.scales }),
        Some(field) if plotted.colors.is_some() || plotted.gradient => Some(annotation::Coloring { rows: plotted.dataset, field: field.as_str(), palette: plotted.palette, scales: plotted.scales }),
        _ => None,
    };
    // A list `y:` is no single-ink chart, so normalize allocates no slot: its `series_fill` is slot 0 (`rhythm_slot` defaults to 0).
    let ink = match (&coloring, listed.is_empty()) {
        (None, false) => annotation::SeriesInk::One(plotted.placed.pattern_ink()?),
        _ => annotation::SeriesInk::of(plotted.placed, coloring)?,
    };
    // The series come from the `color:` column of the rows the points are, never from the fold.
    let series_over = |rows: &[(usize, Point)], dataset: &Dataset| {
        ink.series(
            |name| {
                let field = chart.cartesian.color.as_ref().expect("a split series has a color field").as_str();
                Ok(rows.iter().filter(|(row, _)| annotation::row_name(&dataset.rows[*row], field) == name).map(|(_, point)| point.clone()).collect())
            },
            None,
        )
    };
    let mut panel_of = vec![0; plotted.dataset.rows.len()];
    for (panel, rows) in plotted.panels.iter().enumerate() {
        for &row in *rows {
            panel_of[row] = panel;
        }
    }
    let panel_count = plotted.panels.len().max(1);
    // A panel's key is its facet values; a chart with no `multiples:` has none.
    let key_of = |row: &serde_json::Map<String, serde_json::Value>| -> Result<Option<String>, Diagnostic> {
        let Some(multiples) = &chart.cartesian.multiples else { return Ok(None) };
        let cells: Vec<&serde_json::Value> = [&multiples.rows, &multiples.columns].into_iter().flatten().map(|field| &row[field.as_str()]).collect();
        serde_json::to_string(&cells).map(Some).map_err(|error| diag::err_internal(error.to_string()))
    };
    let keys: Vec<Option<String>> = (0..panel_count).map(|panel| key_of(&plotted.dataset.rows[plotted.panels[panel][0]])).collect::<Result<_, _>>()?;
    // A list `y:` reads the query's own rows, each in the panel its facet values name.
    let listed_in: Vec<Vec<Vec<(usize, Point)>>> = (0..panel_count)
        .map(|panel| {
            listed_rows
                .iter()
                .map(|rows| rows.iter().filter(|(row, _)| key_of(&plotted.source.rows[*row]).is_ok_and(|key| key == keys[panel])).cloned().collect())
                .collect()
        })
        .collect();
    // A panel's own rows read each computed anchor (`_scopes`).
    let (points, series): (Vec<Vec<Point>>, Vec<Series>) = if listed.is_empty() {
        (0..panel_count)
            .map(|panel| {
                let rows: Vec<(usize, Point)> = drawn_rows.iter().filter(|(row, _)| panel_of[*row] == panel).cloned().collect();
                Ok((rows.iter().map(|(_, point)| point.clone()).collect(), series_over(&rows, plotted.dataset)?))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
            .into_iter()
            .unzip()
    } else {
        listed_in.iter().map(|rows| Ok((rows[0].iter().map(|(_, point)| point.clone()).collect(), series_over(&rows[0], plotted.source)?))).collect::<Result<Vec<_>, Diagnostic>>()?.into_iter().unzip()
    };
    // Several listed y's wear a palette over their sorted names when an annotation names one and no `color:` splits (`shared_ink`).
    let mut sorted: Vec<String> = listed.iter().map(|y| y.to_string()).collect();
    sorted.sort();
    let measure_inks = series_colors(&sorted, plotted.palette, None)?;
    let listed_points: Vec<Vec<Vec<Point>>> = listed_in.iter().map(|rows| rows.iter().map(|rows| rows.iter().map(|(_, point)| point.clone()).collect()).collect()).collect();
    let columns: Vec<Vec<PlottedColumn>> = (0..panel_count)
        .map(|panel| {
            if listed.len() > 1 {
                let ink_of = |name: &str| &measure_inks[sorted.iter().position(|sorted| sorted == name).expect("a listed y is sorted")];
                listed
                    .iter()
                    .zip(&listed_in[panel])
                    .zip(&listed_points[panel])
                    .map(|((&name, rows), points)| {
                        let series = if chart.cartesian.color.is_some() { series_over(rows, plotted.source)? } else { Series::One(ink_of(name)) };
                        Ok(PlottedColumn { name, place: "y".to_string(), area: false, reads: Some(ColumnReads { points: points.into(), series }) })
                    })
                    .collect::<Result<_, Diagnostic>>()
            } else {
                Ok(vec![PlottedColumn { name: listed.first().copied().unwrap_or(plotted.prelude.y_field), place: "y".to_string(), area: false, reads: None }])
            }
        })
        .collect::<Result<_, Diagnostic>>()?;
    let categories: Vec<String> = match plotted.x {
        Some((_, headers, true)) => headers.iter().cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
        _ => Vec::new(),
    };
    let x_kind = match (plotted.types.0, plotted.x) {
        (ChannelType::Temporal, _) => XKind::Time,
        (ChannelType::Nominal, _) => XKind::Category(&categories),
        _ => XKind::Number,
    };
    let panels: Vec<annotation::Plotted> = points
        .iter()
        .zip(series)
        .zip(&keys)
        .zip(&columns)
        .enumerate()
        .map(|(panel, (((points, series), key), columns))| annotation::Plotted {
            panel: key.as_deref(),
            chart_id: plotted.placed.public_id,
            columns,
            x_more: &[],
            horizontal: false,
            band: false,
            points,
            x: x_kind,
            y_categories: plotted.y.as_ref().map(|(known, slots, _)| YCategories { known, slots: slots[panel.min(slots.len() - 1)] }),
            family: plotted.placed.style.charts.scatter.annotated.annotations.as_ref(),
            scope: plotted.placed.scope,
            canvas: plotted.canvas,
            series,
            rendered_at: plotted.run.env.rendered_at,
            y_format: plotted.y_format,
            x_format: Some(plotted.x_format),
            formats: plotted.prelude.formats(context),
        })
        .collect();
    let (baked, gaps) = annotation::bake(context, &panels, &chart.annotations)?;
    // The engine: the first annotation with a base y at or below zero on a log y. Over no data a range
    // pins at its low end, the one a log scale must read as positive.
    if plotted.prelude.y_scale.is_log() {
        if let Some(annotation) = baked.iter().flatten().find(|annotation| annotation::y_values(std::slice::from_ref(annotation), (f64::INFINITY, f64::NEG_INFINITY)).iter().any(|y| *y <= 0.0)) {
            return Err(diag::err_annotation_invalid(plotted.placed.public_id, annotation.index, "annotation values on a log y axis must be positive"));
        }
    }
    Ok((baked, gaps))
}
