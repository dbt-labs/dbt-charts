//! A scatter's rules, bands, notes and trends baked into [`bound::Annotation`] (production's
//! `resolve/chart/_annotations.py` for a scatter): the number x is plotted as its value, the number y as its own.
//! The shapes the engine's layout does not follow yet refuse by name here.

use board_model::chart::{Columns, ScatterChart};
use diagnostic::{diag, refuse, Diagnostic};

use crate::annotation::{self, ColumnReads, Point, PlottedColumn, Series, XKind};
use crate::bound::{self, Key, ValueScale};
use crate::category_colors::{series_colors, CategoryColorScale};
use crate::decode::decode;
use crate::column_kind::ChannelType;
use crate::derived::Placed;
use crate::families::cartesian::{unsupported, value, ColorSeries, Prelude};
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
    /// The dataset rows the scatter draws a point for.
    pub drawn: &'a [usize],
    /// The `color:` is a number ramp, which names no series.
    pub gradient: bool,
    /// The categorical `color:`'s series, when the chart has one.
    pub colors: Option<&'a ColorSeries>,
    pub palette: &'a [String],
    pub scales: &'a [CategoryColorScale],
}

/// A row's plotted point, or `None` where it has no number x or no number y.
fn point(x: &Key, y: &Key) -> Result<Option<Point>, Diagnostic> {
    let cell = match x {
        Key::Null => return Ok(None),
        Key::Int(x) => x.to_string(),
        Key::Num { text, .. } => text.clone(),
        other => unreachable!("a number x is a number: {other:?}"),
    };
    let (Some(x), Some(y)) = (value(x)?, value(y)?) else { return Ok(None) };
    Ok(Some(Point { x, cell, y }))
}

/// The chart's annotations baked, and the gaps they draw nothing in.
pub fn bake(plotted: &Plotted<'_>) -> Result<(Vec<bound::Annotation>, Vec<diagnostic::Diagnostic>), Diagnostic> {
    let chart = plotted.chart;
    if chart.annotations.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let bent = ("a log or bent x or y", !matches!((&plotted.prelude.x_scale, &plotted.prelude.y_scale), (ValueScale::Linear, ValueScale::Linear)));
    let unbakeable = [
        ("`layers:`", !chart.layers.is_empty()),
        ("`multiples:`", chart.cartesian.multiples.is_some()),
        ("a time or text x or y", plotted.types != (ChannelType::Quantitative, ChannelType::Quantitative)),
    ];
    let refusal = unbakeable.iter().chain([&bent]).find(|(_, set)| *set).map(|(beside, _)| unsupported(refuse!("a scatter with `annotations:` and {beside} is not supported")));
    // A log or bent axis still bakes: production's own error on a log y comes before the layout the engine lacks.
    let bakes = unbakeable.iter().all(|(_, set)| !set);
    if let (Some(refusal), false) = (&refusal, bakes) {
        return Err(refusal.clone());
    }
    // A list `y:` annotates the query's own rows, not the fold: each listed y reads the rows with a number x and its own number.
    let listed: Vec<&str> = match &chart.cartesian.y {
        Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
        _ => Vec::new(),
    };
    let listed_rows: Vec<Vec<(usize, Point)>> = if listed.is_empty() {
        Vec::new()
    } else {
        let source = decode(plotted.source)?;
        let xs = source.keys(plotted.prelude.x_field)?;
        listed
            .iter()
            .map(|y| {
                let ys = source.keys(y)?;
                xs.iter().zip(ys).enumerate().filter_map(|(row, (x, y))| point(x, y).transpose().map(|point| point.map(|point| (row, point)))).collect::<Result<Vec<_>, Diagnostic>>()
            })
            .collect::<Result<_, _>>()?
    };
    let listed_points: Vec<Vec<Point>> = listed_rows.iter().map(|rows| rows.iter().map(|(_, point)| point.clone()).collect()).collect();
    // A drawn row of a number x and y holds a number in each (`bind`'s `drawn`).
    let drawn_rows: Vec<(usize, Point)> = if listed.is_empty() {
        plotted.drawn.iter().map(|&row| Ok((row, point(&plotted.xs[row], &plotted.ys[row])?.expect("a drawn row has a number x and y")))).collect::<Result<_, Diagnostic>>()?
    } else {
        Vec::new()
    };
    let drawn_points: Vec<Point> = drawn_rows.iter().map(|(_, point)| point.clone()).collect();
    // A number `color:` is a ramp on the chart, yet its annotations split by the `str()` of each value (`_series_domain`).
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
    let (points, series) = match listed_rows.first() {
        Some(rows) => (&listed_points[0], series_over(rows, plotted.source)?),
        None => (&drawn_points, series_over(&drawn_rows, plotted.dataset)?),
    };
    // Several listed y's wear a palette over their sorted names when an annotation names one and no `color:` splits (`shared_ink`).
    let mut sorted: Vec<String> = listed.iter().map(|y| y.to_string()).collect();
    sorted.sort();
    let measure_inks = series_colors(&sorted, plotted.palette, None)?;
    let columns: Vec<PlottedColumn> = if listed.len() > 1 {
        let ink_of = |name: &str| &measure_inks[sorted.iter().position(|sorted| sorted == name).expect("a listed y is sorted")];
        listed
            .iter()
            .zip(&listed_rows)
            .zip(&listed_points)
            .map(|((&name, rows), points)| {
                let series = if chart.cartesian.color.is_some() { series_over(rows, plotted.source)? } else { Series::One(ink_of(name)) };
                Ok(PlottedColumn { name, place: "y".to_string(), reads: Some(ColumnReads { points, series }) })
            })
            .collect::<Result<_, Diagnostic>>()?
    } else {
        vec![PlottedColumn { name: listed.first().copied().unwrap_or(plotted.prelude.y_field), place: "y".to_string(), reads: None }]
    };
    let (baked, gaps) = annotation::bake_one(
        annotation::Plotted {
            panel: None,
            chart_id: plotted.placed.public_id,
            columns: &columns,
            refuse: None,
            area: false,
            horizontal: false,
            points,
            x: XKind::Number,
            family: plotted.placed.style.charts.scatter.annotated.annotations.as_ref(),
            scope: plotted.placed.scope,
            canvas: plotted.canvas,
            series,
            rendered_at: plotted.run.env.rendered_at,
            y_format: plotted.y_format,
            x_format: Some(plotted.x_format),
            formats: plotted.prelude.formats(),
        },
        &chart.annotations,
    )?;
    // `resolve/chart/scatter.py`: the first annotation with a base y at or below zero on a log y.
    if plotted.prelude.y_scale.is_log() {
        if let Some(annotation) = baked.iter().find(|annotation| annotation::y_values(std::slice::from_ref(annotation)).iter().any(|y| *y <= 0.0)) {
            return Err(diag::err_annotation_invalid(plotted.placed.public_id, annotation.index, "annotation values on a log y axis must be positive"));
        }
    }
    match refusal {
        Some(refusal) => Err(refusal),
        None => Ok((baked, gaps)),
    }
}
