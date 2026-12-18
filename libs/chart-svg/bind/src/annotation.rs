//! A line chart's rules, bands, notes and trends baked into [`bound::Annotation`]: the engine's
//! `resolve_annotations` for the two annotation types and the
//! one chart shape the engine binds so far, a series on its base y scale, with or without `color:` or `layers:` (a layer's
//! column or axis is refused by the line family), and no `multiples:`. The values a drawn annotation needs are data-derived and fixed here
//! (anchors, aggregates over the plotted rows, the cascaded style, the ink ladder of an `auto`
//! rule); the pixels are layout's.
//!
//! The engine's reasons are `ERR-ANNOTATION-INVALID`'s, word for word.

use crate::context::Context;
use board_model::chart::annotation::{
    Anchor, AnchorScalar, AggregateFn, Annotation, AnnotationBase, ClockAnchorPatch, ClockFn, ClockUnit, AnnotationPlane as AuthoredPlane, NoteAnchor, NoteConnector, NoteEnclose, SeriesSelection, TrendAnnotation,
};
use board_model::facet::Color;
use board_model::palette::{self, ThemeColors};
use board_model::rule::Auto;
use board_model::style::annotations::{
    AnnotationFontWeight, AnnotationStrokeStyle, AnnotationsStyle, Dasharray, FontSlot, RegionPattern, RuleAnnotationMarksStyle, TextMarkLook, TextMarkNudge,
};
use board_model::style::font::FontSlant;
use board_model::style::legend::{LegendAlign, LegendEdge};
use indexmap::IndexMap;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use pyrepr::{py_str, py_str_repr};
use serde_json::Value;
use d3rs::css_weight::CSS_WEIGHT_KEYWORDS;
use d3rs::py_float::py_fsum;
use pyrepr::float_repr;
use model_core::{first_set, Engine, Patch, Resolved, Tri};

use crate::annotation_stats::{self, StatsError};
use crate::annotation_text::{self, Failure};
use crate::category_colors::{scale_for, series_colors, CategoryColorScale};
use crate::derived::{secondary_ink, Placed};
use crate::families::cartesian::ColorSeries;
use crate::formats::{Formats, ResolvedFormat};
use column_types::Dataset;
use crate::bound::{Key,
    self, AnnotationAnchor, AnnotationBox, AnnotationBoxStroke, AnnotationFont, AnnotationKind, AnnotationPosition,
    AnnotationRect, AnnotationRule, AnnotationScalar, AnnotationSize, AnnotationStroke, AnnotationStyle, AnnotationText, AnnotationCircle, AnnotationLine, AnnotationArea,
    AnnotationTrend,
};
use crate::column_kind::{is_year_number, is_year_text};
use color::Rgba;

/// `core/constants/contrast.py`'s `RULE_GRAY_FIRST_STEP` and `RULE_GRAY_LAST_STEP`: the chrome
/// steps an `auto` rule picks its gray from.
const RULE_GRAY_STEPS: std::ops::RangeInclusive<u8> = 3..=10;

/// `core/constants/marks.py`'s `TREND_SAMPLES`: the points a trend over a span, or over many rows, is sampled at.
const TREND_SAMPLES: usize = 64;
/// An `auto` halo's width, px.
const AUTO_HALO: f64 = 3.0;
/// One plotted row of the chart: its x as the time axis reads it and its finite y.
#[derive(Clone)]
pub struct Point {
    /// The row's x as the axis orders it: days on a time x, the number on a number x, the slot on a category x (which
    /// no anchor computes over).
    pub x: f64,
    /// The row's own x cell as ISO text, which a note derived from this row anchors at and prints.
    pub cell: String,
    pub y: f64,
}

/// A plotted temporal x cell as the annotation grid reads it, from its decoded key and the instant the time axis read it
/// at: a labeled bucket (`Aug 2026`) is the ISO start the axis rewrote it to.
pub fn time_cell(key: &Key, instant: &crate::time_axis::Instant) -> Result<String, Diagnostic> {
    match key {
        Key::Text(_) | Key::Date { .. } => cell_iso(&instant.iso),
        Key::Int(year) => cell_iso(&year.to_string()),
        other => Err(diag::err_internal(format!("a plotted temporal x cell decoded to {other:?}"))),
    }
}

/// The ISO text of a temporal x cell.
pub fn cell_iso(text: &str) -> Result<String, Diagnostic> {
    match literal_value(Axis::X, &AnchorScalar::Text(text.to_string()), XKind::Time) {
        Ok(AnnotationScalar::Date(iso)) => Ok(iso),
        _ => Err(diag::err_internal(format!("a plotted x cell {text:?} is not a date"))),
    }
}

/// What the x column is: a date, a number, or the categories (sorted) of a text x.
#[derive(Clone, Copy)]
pub enum XKind<'a> {
    Time,
    Number,
    Category(&'a [String]),
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    X,
    Y,
}

impl Axis {
    fn name(self) -> &'static str {
        match self {
            Axis::X => "x",
            Axis::Y => "y",
        }
    }
}

/// The chart's columns: each y column the chart plots (a list `y:` plots one per measure); a layer's is a [`LayerColumn`].
pub fn plotted_columns<'a>(y: Option<&'a board_model::chart::Columns>, y_field: &'a str, area: bool) -> Vec<PlottedColumn<'a>> {
    let measures: Vec<&str> = match y {
        Some(board_model::chart::Columns::Many(measures)) => measures.iter().map(|measure| measure.as_str()).collect(),
        _ => vec![y_field],
    };
    measures.into_iter().map(|name| PlottedColumn { name, place: "y".to_string(), area, reads: None }).collect()
}

/// The series a chart with `color:` splits its rows into, as an annotation's scope sees one.
pub struct SeriesPoints<'a> {
    pub name: &'a str,
    /// The ink `theme.series` stands for in the scope of this series (the series' color).
    pub ink: &'a str,
    /// The series' plotted points.
    pub points: Vec<Point>,
}

/// A `color:` chart's split, as an annotation's scopes read it.
pub struct Coloring<'a> {
    pub rows: &'a Dataset,
    pub field: &'a str,
    pub palette: &'a [String],
    pub scales: &'a [CategoryColorScale],
}

/// The ink an annotation's `theme.series` stands for, owned so [`Series`] can borrow it: the chart's one ink, or a
/// `color:` chart's sorted values of the field, each one's palette color and the secondary ink of several series at once.
pub enum SeriesInk<'a> {
    One(String),
    Split(Split<'a>),
}

pub struct Split<'a> {
    by: &'a str,
    sorted: Vec<String>,
    inks: Vec<String>,
    shared: String,
}

impl<'a> SeriesInk<'a> {
    /// The series domain (the palette over the field's sorted values, whatever order a family paints its series in) and
    /// the series ink (`secondary_ink` for several at once); a chart with no `coloring` is its one ink.
    pub fn of(placed: &Placed, coloring: Option<Coloring<'a>>) -> Result<Self, Diagnostic> {
        let Some(Coloring { rows, field, palette, scales }) = coloring else { return Ok(Self::One(placed.single_series_ink()?)) };
        let sorted = series_domain(&rows.rows, field);
        let inks = series_colors(&sorted, palette, scale_for(scales, field, palette))?;
        Ok(Self::Split(Split { by: field, sorted, inks, shared: secondary_ink(placed.style)? }))
    }

    /// A wide chart's annotations are one ink's (`annotation_chart` gets no `color:`): the single-series palette at the chart's
    /// slot, which a chart that splits its series holds as 0 where normalize gave it none.
    pub fn wide(placed: &Placed) -> Result<Self, Diagnostic> {
        Ok(Self::One(placed.pattern_ink()?))
    }

    /// The chart's [`Series`], a `color:` chart's with one [`SeriesPoints`] per sorted value, its points read by
    /// `points_of` over the value's name.
    pub fn series(&self, mut points_of: impl FnMut(&str) -> Result<Vec<Point>, Diagnostic>, stacked_total: Option<Vec<Point>>) -> Result<Series<'_>, Diagnostic> {
        let split = match self {
            Self::One(one) => return Ok(Series::One(one)),
            Self::Split(split) => split,
        };
        let series = split
            .sorted
            .iter()
            .zip(&split.inks)
            .map(|(name, ink)| {
                Ok(SeriesPoints { name, ink, points: points_of(name)? })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        Ok(Series::Colored { by: split.by, shared: &split.shared, series, stacked_total })
    }
}

impl SeriesInk<'_> {
    /// The one ink of a chart that is not split by a `color:` field.
    pub fn one(&self) -> Option<&str> {
        match self {
            Self::One(one) => Some(one),
            Self::Split(_) => None,
        }
    }
}

/// A wide chart's plotted columns over one panel: each measure reads its own rows, in the chart's one ink, as `_target` scopes a
/// `y_column` that names it. `measure_points` is each measure's points in the panel, in the order of the `y:` list.
pub fn wide_columns<'a>(mut columns: Vec<PlottedColumn<'a>>, measure_points: &'a [Vec<Point>], ink: &'a str) -> Vec<PlottedColumn<'a>> {
    for (column, points) in columns.iter_mut().zip(measure_points) {
        column.reads = Some(ColumnReads { points: points.into(), series: Series::One(ink) });
    }
    columns
}

/// The sorted `str()` of the field's non-null values.
pub(crate) fn series_domain(rows: &[serde_json::Map<String, Value>], field: &str) -> Vec<String> {
    let names: std::collections::BTreeSet<String> = rows
        .iter()
        .filter(|row| row.get(field).is_some_and(|cell| !cell.is_null()))
        .map(|row| row_name(row, field))
        .collect();
    names.into_iter().collect()
}

/// The series a row belongs to by its `color:` cell (`str(row[field])`).
pub fn row_name(row: &serde_json::Map<String, Value>, field: &str) -> String {
    py_str(row.get(field).unwrap_or(&Value::Null))
}

/// The seat a series' name holds in a coloring.
pub fn seat(colors: &ColorSeries, name: &str) -> Result<usize, Diagnostic> {
    colors.series.iter().position(|series| series.display == name).ok_or_else(|| diag::err_internal("a color value of the rows is a series"))
}

/// What `theme.series` names and which rows a computed anchor reads: the chart's one series, or the series of a `color:`.
pub enum Series<'a> {
    /// The chart's own color as authored (`series_fill`).
    One(&'a str),
    /// A `color:` chart's series in the order of the field's sorted values; `shared` is the ink of
    /// several of them at once (`secondary_ink`), which a literal anchor and a `series: total` scope wear.
    /// `stacked_total` is set when the chart stacks: its `series: total` computes over the per-x sums and no other series
    /// is named.
    Colored { by: &'a str, shared: &'a str, series: Vec<SeriesPoints<'a>>, stacked_total: Option<Vec<Point>> },
}

/// `_points` over a stacked chart: the sum of the series' y at each x, in the order the x first appears.
pub fn stacked_total(points: &[Point]) -> Vec<Point> {
    let mut totals: IndexMap<u64, Point> = IndexMap::new();
    for point in points {
        totals.entry(point.x.to_bits()).and_modify(|total| total.y += point.y).or_insert_with(|| Point { x: point.x, cell: point.cell.clone(), y: point.y });
    }
    totals.into_values().collect()
}

/// What the bake reads of the chart.
pub struct Plotted<'a> {
    pub chart_id: &'a str,
    /// Every y column the chart plots, base first: the law `y_column:` resolves against.
    pub columns: &'a [PlottedColumn<'a>],
    /// The x of rows a layer on its own query plots: an x aggregate spans them with the chart's points.
    pub x_more: &'a [f64],
    /// The canonical key of the facet panel these points are, which names it in a gap; `None` for a chart with no `multiples:`.
    pub panel: Option<&'a str>,
    /// The bars run sideways: x runs down the screen, y across it, which moves a band's and a note's `auto` edge.
    pub horizontal: bool,
    /// A bar on a date x, which draws a trend across whole bands (`_trend`'s `band`).
    pub band: bool,
    pub points: &'a [Point],
    pub x: XKind<'a>,
    /// A text y's categories, each point's `y` being its slot; `None` for a number y.
    pub y_categories: Option<YCategories<'a>>,
    /// The chart's own and its family's `annotations` style, over the board's.
    pub family: Option<&'a Patch<AnnotationsStyle>>,
    pub scope: &'a Resolved<Style>,
    /// The instant a clock anchor (`now()`, `current()`) reads.
    pub rendered_at: jiff::Timestamp,
    /// The canvas the chart's frame settled on, which `theme.background` names.
    pub canvas: Rgba,
    pub series: Series<'a>,
    /// The chart's y axis format, which `{{ value | format }}` prints a y value in.
    pub y_format: &'a ResolvedFormat,
    /// The chart's x axis format, which it prints an x number in; a chart whose x is never a number has none.
    pub x_format: Option<&'a ResolvedFormat>,
    pub formats: Formats<'a>,
}

/// A text y's categories: every one the column holds, which an anchor names, and this panel's own in slot order (a panel that narrows
/// to its own categories stands on fewer).
#[derive(Clone, Copy)]
pub struct YCategories<'a> {
    pub known: &'a [String],
    pub slots: &'a [String],
}

/// One y column a chart plots: its name and where it is authored (`y`, `layers[i].y`), which the errors list.
pub struct PlottedColumn<'a> {
    pub name: &'a str,
    pub place: String,
    /// The column draws as an area, whose fill reads as magnitude from zero: a fit is refused over it.
    pub area: bool,
    /// What an annotation naming this column computes over, where it is not the chart's own `points` and `series`.
    pub reads: Option<ColumnReads<'a>>,
}

/// Whether an annotation reads the y column of one of `layers` (`y_column:` on an anchor that reads y): the ones whose ink is claimed
/// only once the layers have claimed theirs.
pub fn names_a_column(annotations: &[Annotation], layers: &[&str]) -> bool {
    annotations.iter().any(|annotation| {
        let reads = reads(annotation);
        reads.reads_y && reads.y_column.is_some_and(|name| layers.contains(&name))
    })
}

/// A layer's y column as an annotation naming it reads it (`_target`): the layer's own rows that place on the x, each
/// with its facet panel, and the ink its `theme.series` stands for (`LayerY.ink`).
pub struct LayerColumn<'a> {
    name: &'a str,
    place: String,
    area: bool,
    by: Option<&'a str>,
    rows: &'a [serde_json::Map<String, Value>],
    /// Each point with its facet panel and the row of the layer's dataset it is.
    points: Vec<(usize, usize, Point)>,
    ink: String,
    /// A colored layer's values, sorted, each with its ink (`series_inks`).
    inks: Vec<(String, String)>,
}

impl<'a> LayerColumn<'a> {
    /// `claimed` is the layer's ink once the layers have claimed theirs; before that it wears `base_ink`.
    pub fn new(at: usize, name: &'a str, area: bool, by: Option<&'a str>, rows: &'a [serde_json::Map<String, Value>], points: Vec<(usize, usize, Point)>, (claimed, base_ink): (Option<&crate::layers::LayerInk>, &str)) -> Result<Self, Diagnostic> {
        let inks = match by {
            None => Vec::new(),
            Some(field) => series_domain(rows, field)
                .into_iter()
                .map(|value| {
                    let ink = match claimed {
                        Some(claimed) => claimed.series.iter().find(|(seen, _)| *seen == value).map(|(_, ink)| ink.clone()).expect("every color value of a layer has an ink"),
                        None => base_ink.to_string(),
                    };
                    Ok((value, ink))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?,
        };
        let ink = claimed.and_then(|claimed| claimed.ink.clone()).unwrap_or_else(|| base_ink.to_string());
        Ok(Self { name, place: format!("layers[{at}].y"), area, by, rows, points, ink, inks })
    }

    /// The column as one panel reads it (`None`: every row), `shared` being the secondary ink of several series at once.
    pub fn column<'b>(&'b self, panel: Option<usize>, shared: &'b str) -> PlottedColumn<'b> {
        let rows = || self.points.iter().filter(move |(of, ..)| panel.is_none_or(|panel| *of == panel));
        let series = match self.by {
            Some(field) => Series::Colored {
                by: field,
                shared,
                series: self.inks.iter().map(|(name, ink)| SeriesPoints { name, ink, points: rows().filter(|(_, row, _)| row_name(&self.rows[*row], field) == *name).map(|(_, _, point)| point.clone()).collect() }).collect(),
                stacked_total: None,
            },
            None => Series::One(&self.ink),
        };
        PlottedColumn { name: self.name, place: self.place.clone(), area: self.area, reads: Some(ColumnReads { points: rows().map(|(_, _, point)| point.clone()).collect::<Vec<_>>().into(), series }) }
    }
}

pub struct ColumnReads<'a> {
    pub points: std::borrow::Cow<'a, [Point]>,
    pub series: Series<'a>,
}

/// `resolve_annotations` for a line's rules, bands and notes, in authored order, over each facet panel's
/// points (`panels` is one entry for a chart with no `multiples:`): the annotations each panel draws, in order. A computed
/// anchor resolves once per panel (`_scopes`); a literal one resolves once and every panel draws it. `panels` is never empty.
pub fn bake(context: &Context, panels: &[Plotted<'_>], annotations: &[Annotation]) -> Result<(Vec<Vec<bound::Annotation>>, Vec<Diagnostic>), Diagnostic> {
    let first = &panels[0];
    let mut baked: Vec<Vec<bound::Annotation>> = vec![Vec::new(); panels.len()];
    let mut gaps = Vec::new();
    for (index, annotation) in annotations.iter().enumerate() {
        let note = |anchor: &Option<NoteAnchor>| anchor.as_ref().map(|anchor| Anchor::Scalar(anchor.0.clone()));
        let (kind, base, x, y) = match annotation {
            Annotation::Rule(a) => (AnnotationKind::Rule, &a.base, a.x.clone(), a.y.clone()),
            Annotation::Band(a) => (AnnotationKind::Band, &a.base, a.x.clone(), a.y.clone()),
            Annotation::Note(a) => (AnnotationKind::Note, &a.base, note(&a.x), note(&a.y)),
            Annotation::Trend(a) => (AnnotationKind::Trend, &a.base, None, None),
        };
        let trend = match annotation {
            Annotation::Trend(trend) => Some(trend),
            _ => None,
        };
        let invalid = |reason| match reason {
            Reason::Invalid(reason) => diag::err_annotation_invalid(first.chart_id, index, reason),
            Reason::Internal(error) => error,
            // `_NoFit` is an `_Invalid`: outside a scope's gap it is the annotation's error.
            Reason::NoFit(reason) => diag::err_annotation_invalid(first.chart_id, index, reason),
        };
        let computed = One { plotted: first, points: first.points, series: &first.series, computes_on_y: reads(annotation).computes_on_y, kind, base, x: x.as_ref(), y: y.as_ref(), trend }.computed();
        let mut empty = Vec::new();
        for (panel, plotted) in panels.iter().enumerate().take(if computed { panels.len() } else { 1 }) {
            let own = One { plotted, points: plotted.points, series: &plotted.series, computes_on_y: reads(annotation).computes_on_y, kind, base, x: x.as_ref(), y: y.as_ref(), trend };
            let (points, series, area) = own.check_target().map_err(invalid)?;
            let whole = One { points, series, ..own };
            if kind == AnnotationKind::Trend && area {
                return Err(invalid(Reason::from("a trend on an area mark; draw that column as a line or scatter to fit a trend".to_string())));
            }
            let (scopes, scoped_empty) = whole.scopes().map_err(invalid)?;
            empty.extend(scoped_empty);
            for scope in scopes {
                if computed && scope.points.is_empty() {
                    empty.push(format!("no plotted rows in {}", describe(scope.name, plotted.panel)));
                    continue;
                }
                let one = One { points: scope.points, ..whole };
                let placements = match one.placements() {
                    // A scope the fit cannot carry draws nothing and says so (`_NoFit`).
                    Err(Reason::NoFit(why)) => {
                        empty.push(format!("{why} in {}", describe(scope.name, plotted.panel)));
                        continue;
                    }
                    placements => placements.map_err(invalid)?,
                };
                for placement in placements {
                    let anchors = (placement.x, placement.y);
                    let style = style(plotted, annotation, &anchors, &scope)?;
                    let plane = match (base.plane, kind) {
                        (Some(AuthoredPlane::Background), _) | (None, AnnotationKind::Band) => bound::AnnotationPlane::Background,
                        (Some(AuthoredPlane::Foreground), _) | (None, _) => bound::AnnotationPlane::Foreground,
                    };
                    let text = base.text.as_ref().map(|text| text_of(context, plotted, text.as_str(), placement.value.as_ref(), scope.name, placement.on_y)).transpose().map_err(|failure| match failure {
                        Failure::Reason(reason) => diag::err_annotation_invalid(plotted.chart_id, index, reason),
                        Failure::Diagnostic(diagnostic) => diagnostic,
                    })?;
                    let text_source = base.text.as_ref().map(|template| bound::AnnotationTextSource { template: template.as_str().to_string(), value: placement.value.clone(), series: scope.name.map(str::to_string), colored: matches!(plotted.series, Series::Colored { .. }), on_y: placement.on_y });
                    let (connector, enclose) = match annotation {
                        Annotation::Note(note) => (
                            match note.connector {
                                None => bound::AnnotationConnector::None,
                                Some(NoteConnector::Line) => bound::AnnotationConnector::Line,
                                Some(NoteConnector::Arrow) => bound::AnnotationConnector::Arrow,
                            },
                            note.enclose.map(|enclose| match enclose {
                                NoteEnclose::Circle => bound::AnnotationEnclose::Circle,
                                NoteEnclose::Rect => bound::AnnotationEnclose::Rect,
                            }),
                        ),
                        _ => (bound::AnnotationConnector::None, None),
                    };
                    let drawn = bound::Annotation { index, kind, plane, x: anchors.0, y: anchors.1, text, text_source, connector, enclose, trend: placement.trend, style, layer: None, tip: None, panel: computed.then_some(panel), numbered: std::sync::OnceLock::new() };
                    if computed {
                        baked[panel].push(drawn);
                    } else {
                        baked.iter_mut().for_each(|own| own.push(drawn.clone()));
                    }
                }
            }
        }
        // An annotation with an empty scope draws nothing there and says so, once, with its reasons joined (`resolve_annotations`' gap).
        if !empty.is_empty() {
            gaps.push(nothing_drawn(first.chart_id, index, empty.join("; ")));
        }
    }
    // A rule's hover tip names the anchors of the chart's first annotation of its index (`rule_tip`'s lookup over the whole list), whatever
    // panel or series the rule is drawn for.
    let mut first = std::collections::HashMap::new();
    for ann in baked.iter().flatten() {
        first.entry(ann.index).or_insert_with(|| (ann.x.clone(), ann.y.clone()));
    }
    for ann in baked.iter_mut().flatten() {
        let named = (ann.x.clone(), ann.y.clone());
        if first[&ann.index] != named {
            ann.tip = Some(first[&ann.index].clone());
        }
    }
    Ok((baked, gaps))
}

/// `WARN-ANNOTATION-NOTHING-DRAWN` for annotation `index` of `chart_id`: the one finding the bake and the layout
/// all raise. Its `path` is the chart, which the host anchors a relayed copy on.
pub fn nothing_drawn(chart_id: &str, index: usize, reason: impl Into<String>) -> Diagnostic {
    diag::warn_annotation_nothing_drawn(chart_id, index, reason.into()).with_sink_param("path", serde_json::Value::String(format!("charts.{chart_id}")))
}

/// `_describe`: where a scope computes, for a gap's reason.
fn describe(series: Option<&str>, panel: Option<&str>) -> String {
    let wheres: Vec<String> = series.map(py_str_repr).map(|name| format!("series {name}")).into_iter().chain(panel.map(|key| format!("panel {key}"))).collect();
    if wheres.is_empty() { "the chart".to_string() } else { wheres.join(" of ") }
}

/// The texts of `annotations` printed again through `y_format`, the format the y axis' own ladder gives `{{ value | format }}`
/// (`render`, after the axes resolve). A value on x keeps its first-pass text, printed in the x axis' own format.
pub fn retext(context: &Context, annotations: &mut [Vec<bound::Annotation>], chart_id: &str, y_format: &ResolvedFormat, formats: Formats<'_>) -> Result<(), Diagnostic> {
    for annotation in annotations.iter_mut().flatten() {
        let Some(source) = annotation.text_source.as_ref().filter(|source| source.on_y) else { continue };
        let reads = annotation_text::Reads { number_format: y_format, formats, colored: source.colored };
        annotation.text = Some(annotation_text::render(context, &source.template, source.value.as_ref(), source.series.as_deref(), &reads).map_err(|failure| match failure {
            Failure::Reason(reason) => diag::err_annotation_invalid(chart_id, annotation.index, reason),
            Failure::Diagnostic(diagnostic) => diagnostic,
        })?);
    }
    Ok(())
}

/// [`bake`] for a chart with no `multiples:`: its one list of annotations.
pub fn bake_one(context: &Context, plotted: Plotted<'_>, annotations: &[Annotation]) -> Result<(Vec<bound::Annotation>, Vec<Diagnostic>), Diagnostic> {
    let (mut lists, gaps) = bake(context, std::slice::from_ref(&plotted), annotations)?;
    Ok((lists.remove(0), gaps))
}

/// A plot's per-panel annotation lists for a chart with one panel: none where it has no annotation.
pub fn one_panel(baked: Vec<bound::Annotation>) -> Vec<Vec<bound::Annotation>> {
    if baked.is_empty() { Vec::new() } else { vec![baked] }
}

/// `{{ value }}`: the one value a mark prints, y's else x's.
fn single_value(x: &Option<AnnotationAnchor>, y: &Option<AnnotationAnchor>) -> Option<AnnotationScalar> {
    fn single(anchor: &Option<AnnotationAnchor>) -> Option<AnnotationScalar> {
        match anchor {
            Some(AnnotationAnchor::Value { value }) => Some(value.clone()),
            Some(AnnotationAnchor::Category { value }) => Some(AnnotationScalar::Text(value.clone())),
            _ => None,
        }
    }
    single(y).or_else(|| single(x))
}

fn text_of(context: &Context, plotted: &Plotted<'_>, text: &str, value: Option<&AnnotationScalar>, series: Option<&str>, on_y: bool) -> Result<String, Failure> {
    let colored = matches!(plotted.series, Series::Colored { .. });
    let number_format = if on_y { plotted.y_format } else { plotted.x_format.unwrap_or(plotted.y_format) };
    annotation_text::render(context, text, value, series, &annotation_text::Reads { number_format, formats: plotted.formats, colored })
}

/// Where a range pins an axis whose data spans `data`: nowhere when it meets the data, else at its edge nearest
/// the data. An annotation pins its axis at its own point, never to show its whole span: the axis reaches the band
/// and clips the rest. An unset bound runs to the axis edge.
pub fn range_pin(data: (f64, f64), from: Option<f64>, to: Option<f64>) -> Option<f64> {
    let (lo, hi) = match (from, to) {
        (Some(a), Some(b)) => (a.min(b), a.max(b)),
        (from, to) => (from.unwrap_or(f64::NEG_INFINITY), to.unwrap_or(f64::INFINITY)),
    };
    if lo > data.1 {
        Some(lo)
    } else if hi < data.0 {
        Some(hi)
    } else {
        None
    }
}

/// The smallest and largest of `values`; `(inf, -inf)` for none.
pub fn extent_of<'a>(values: impl IntoIterator<Item = &'a f64>) -> (f64, f64) {
    values.into_iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)))
}

fn number(scalar: &AnnotationScalar) -> Option<f64> {
    match scalar {
        AnnotationScalar::Number(n) => Some(*n),
        AnnotationScalar::Date(_) | AnnotationScalar::Text(_) => None,
    }
}

/// The numbers the baked annotations pin the y domain at over data spanning `data`: a point, a range's
/// [`range_pin`], and a trend's curve and interval, which join it as data does.
pub fn y_values(annotations: &[bound::Annotation], data: (f64, f64)) -> Vec<f64> {
    annotations
        .iter()
        .flat_map(|annotation| {
            let anchored = annotation.y.iter().flat_map(|anchor| match anchor {
                AnnotationAnchor::Value { value } => vec![number(value)],
                AnnotationAnchor::Range { from, to } => vec![range_pin(data, from.as_ref().and_then(number), to.as_ref().and_then(number))],
                AnnotationAnchor::Category { .. } => Vec::new(),
            });
            let fitted = annotation.trend.iter().flat_map(|trend| {
                let band = trend.interval.iter().flatten().flat_map(|(_, low, high)| [Some(*low), Some(*high)]);
                trend.line.iter().map(|(_, y)| Some(*y)).chain(band)
            });
            anchored.chain(fitted)
        })
        .flatten()
        .collect()
}

/// The days the baked annotations pin a time axis at over data spanning `data` (days): a point, a trend's samples,
/// and a range's [`range_pin`] over the days it covers (its `to` is exclusive).
pub fn x_pin_days(annotations: &[bound::Annotation], data: (f64, f64)) -> Result<Vec<f64>, Diagnostic> {
    let mut days = Vec::new();
    for annotation in annotations {
        match &annotation.x {
            Some(AnnotationAnchor::Value { value }) => days.push(day(value)?),
            Some(AnnotationAnchor::Range { from, to }) => {
                let from = from.as_ref().map(day).transpose()?;
                let to = to.as_ref().map(day).transpose()?.map(|to| to.ceil() - 1.0);
                days.extend(range_pin(data, from, to));
            }
            Some(AnnotationAnchor::Category { .. }) | None => {}
        }
        for (x, _) in annotation.trend.iter().flat_map(|trend| &trend.line) {
            days.push(day(x)?);
        }
    }
    Ok(days)
}

/// The days the authored annotations pin a dated band at over data spanning `data` (days), before they are baked: [`x_pin_days`]'s
/// reading of a date or `now()` anchor, and of a range's dates and `current()` periods (its end exclusive). An anchor that reads as no
/// date pins nothing here; the bake refuses it by name.
pub fn authored_x_pin_days(annotations: &[Annotation], data: (f64, f64), rendered_at: jiff::Timestamp) -> Vec<f64> {
    let day_of_text = |text: String| day(&AnnotationScalar::Date(text)).ok();
    let day_of = |date: jiff::civil::Date| day_of_text(date_text(date));
    let value = |scalar: &AnchorScalar| match scalar {
        AnchorScalar::Date(text) => day_of_text(text.clone()),
        AnchorScalar::Text(text) => iso_text(text).ok().and_then(day_of_text),
        AnchorScalar::Clock(clock) if clock.r#fn == Some(ClockFn::Now) => day_of_text(datetime_text(rendered_at.to_zoned(jiff::tz::TimeZone::UTC).datetime())),
        _ => None,
    };
    let bound = |scalar: &AnchorScalar, end: End| match scalar {
        AnchorScalar::Clock(clock) if clock.r#fn == Some(ClockFn::Current) => {
            let (start, stop) = period(first_set([clock.unit.as_ref()]).copied()?, rendered_at).ok()?;
            day_of(if end == End::From { start } else { stop })
        }
        other => value(other),
    };
    let mut days = Vec::new();
    for annotation in annotations {
        let x = match annotation {
            Annotation::Rule(a) => a.x.clone(),
            Annotation::Band(a) => a.x.clone(),
            Annotation::Note(a) => a.x.as_ref().map(|anchor| Anchor::Scalar(anchor.0.clone())),
            Annotation::Trend(_) => None,
        };
        match x {
            Some(Anchor::Scalar(scalar)) => days.extend(value(&scalar)),
            Some(Anchor::Range(range)) => {
                let from = bound_of(&range.from).and_then(|from| bound(from, End::From));
                let to = bound_of(&range.to).and_then(|to| bound(to, End::To)).map(|to| to.ceil() - 1.0);
                days.extend(range_pin(data, from, to));
            }
            None => {}
        }
    }
    days
}

/// The numbers the baked annotations pin a number x at over data spanning `data`: a point, a range's
/// [`range_pin`] and a trend's samples.
pub fn x_numbers(annotations: &[bound::Annotation], data: (f64, f64)) -> Vec<f64> {
    annotations
        .iter()
        .flat_map(|annotation| {
            let anchored = match &annotation.x {
                Some(AnnotationAnchor::Value { value }) => vec![number(value)],
                Some(AnnotationAnchor::Range { from, to }) => vec![range_pin(data, from.as_ref().and_then(number), to.as_ref().and_then(number))],
                Some(AnnotationAnchor::Category { .. }) | None => Vec::new(),
            };
            anchored.into_iter().chain(annotation.trend.iter().flat_map(|trend| trend.line.iter().map(|(x, _)| number(x))))
        })
        .flatten()
        .collect()
}

/// The bound a range sets: an unset or null one runs to the axis edge.
fn bound_of(bound: &Tri<AnchorScalar>) -> Option<&AnchorScalar> {
    first_set([bound.as_ref()])
}

#[derive(Clone, Copy)]
/// What an annotation reads beyond the base's own rows, for a chart with `layers:`: its `y_column`, whether a computed
/// anchor sits on y (a trend and a derived note, a note with one coordinate, count), and whether one sits on x.
pub(crate) struct Reads<'a> {
    pub y_column: Option<&'a str>,
    /// A y anchor, a trend or a computed anchor; a `y_column` on one that reads none has no effect.
    pub reads_y: bool,
    pub computes_on_y: bool,
}

pub(crate) fn reads(annotation: &Annotation) -> Reads<'_> {
    let scalar = |anchor: &Option<NoteAnchor>| anchor.as_ref().map(|anchor| Anchor::Scalar(anchor.0.clone()));
    let (base, x, y, always_y) = match annotation {
        Annotation::Rule(a) => (&a.base, a.x.clone(), a.y.clone(), false),
        Annotation::Band(a) => (&a.base, a.x.clone(), a.y.clone(), false),
        Annotation::Note(a) => (&a.base, scalar(&a.x), scalar(&a.y), a.x.is_some() != a.y.is_some()),
        Annotation::Trend(a) => (&a.base, None, None, true),
    };
    let computes = |anchor: &Option<Anchor>| match anchor {
        None => false,
        Some(Anchor::Scalar(scalar)) => is_aggregate(scalar),
        Some(Anchor::Range(range)) => [bound_of(&range.from), bound_of(&range.to)].into_iter().flatten().any(is_aggregate),
    };
    let (computes_on_y, computes_on_x) = (always_y || computes(&y), computes(&x));
    Reads { y_column: base.y_column.as_ref().map(|name| name.as_str()), reads_y: y.is_some() || computes_on_y || computes_on_x, computes_on_y }
}

struct One<'a> {
    plotted: &'a Plotted<'a>,
    /// The plotted points of the scope the anchors resolve over.
    points: &'a [Point],
    series: &'a Series<'a>,
    /// A trend, a derived note or a y aggregate reads a y column, which several plotted make ambiguous.
    computes_on_y: bool,
    kind: AnnotationKind,
    base: &'a AnnotationBase,
    x: Option<&'a Anchor>,
    y: Option<&'a Anchor>,
    trend: Option<&'a TrendAnnotation>,
}

/// Why an anchor does not resolve: the engine's reason, or a bug of this bake.
enum Reason {
    Invalid(String),
    Internal(Diagnostic),
    /// The scope cannot carry the fit: it draws nothing there, which is a gap and not an error (`_NoFit`).
    NoFit(String),
}

impl From<String> for Reason {
    fn from(reason: String) -> Self {
        Reason::Invalid(reason)
    }
}

fn internal(why: impl Into<String>) -> Reason {
    Reason::Internal(diag::err_internal(why.into()))
}

type Anchors = (Option<AnnotationAnchor>, Option<AnnotationAnchor>);

/// One place an annotation draws, with the value `{{ value }}` prints there.
struct Placement {
    x: Option<AnnotationAnchor>,
    y: Option<AnnotationAnchor>,
    trend: Option<AnnotationTrend>,
    value: Option<AnnotationScalar>,
    /// `value` sits on the y axis (`_placements`' `value_axis`): a y value anchor, or a note derived from a y extreme.
    on_y: bool,
}

/// The plotted points one expansion computes over, and the ink `theme.series` is in it (`_Scope`).
struct Scope<'a> {
    /// The series the scope computes over: `{{ series }}`.
    name: Option<&'a str>,
    points: &'a [Point],
    ink: &'a str,
}

fn is_aggregate(scalar: &AnchorScalar) -> bool {
    matches!(scalar, AnchorScalar::Aggregate(_))
}

impl<'a> One<'a> {
    /// An aggregate anchor, alone or as a range bound.
    fn computed(&self) -> bool {
        self.kind == AnnotationKind::Trend
            || [self.x, self.y].into_iter().flatten().any(|anchor| match anchor {
            Anchor::Scalar(scalar) => is_aggregate(scalar),
            Anchor::Range(range) => [bound_of(&range.from), bound_of(&range.to)].into_iter().flatten().any(is_aggregate),
        })
    }

    /// `_target`: the plotted column the annotation reads, and the points and series it computes over.
    fn check_target(&self) -> Result<(&'a [Point], &'a Series<'a>, bool), Reason> {
        let columns = self.plotted.columns;
        let listed = || columns.iter().map(|column| format!("{} ({})", column.name, column.place)).collect::<Vec<_>>().join(", ");
        let own = (self.plotted.points, &self.plotted.series, columns.first().is_some_and(|base| base.area));
        let Some(name) = &self.base.y_column else {
            if self.computes_on_y && columns.len() > 1 {
                return Err(Reason::from(format!("the chart plots several y columns, so a computed y anchor, trend or derived note is ambiguous; set y_column to one of: {}", listed())));
            }
            return Ok(own);
        };
        if self.y.is_none() && !self.computed() {
            let kind = match self.kind {
                AnnotationKind::Rule => "rule",
                AnnotationKind::Band => "band",
                AnnotationKind::Note => "note",
                AnnotationKind::Trend => "trend",
            };
            return Err(Reason::from(format!("y_column {} has no effect: this {kind} has no y anchor", py_str_repr(name.as_str()))));
        }
        let Some(column) = columns.iter().find(|column| column.name == name.as_str()) else {
            return Err(Reason::from(format!("y_column {} is not a plotted y column; plotted: {}", py_str_repr(name.as_str()), listed())));
        };
        Ok(column.reads.as_ref().map_or((own.0, own.1, column.area), |reads| (&reads.points[..], &reads.series, column.area)))
    }

    /// The points each scope computes over and the ink `theme.series` is in it. A literal anchor
    /// has one scope, wearing the chart's own ink, or the shared one over several series; a computed anchor over a `color:`
    /// chart takes one scope per series it names (`each`: those with rows).
    fn scopes(&self) -> Result<(Vec<Scope<'a>>, Vec<String>), Reason> {
        let selection = self.base.series.as_ref();
        let chart = Scope { name: None, points: self.points, ink: match self.series { Series::One(ink) => ink, Series::Colored { shared, .. } => shared } };
        if !self.computed() {
            if selection.is_some() {
                return Err(Reason::from("series applies only to computed anchors and trends; this annotation's anchors are literal".to_string()));
            }
            return Ok((vec![chart], Vec::new()));
        }
        let Series::Colored { by, series, stacked_total, .. } = self.series else {
            if selection.is_some() {
                return Err(Reason::from("series needs a chart with color".to_string()));
            }
            return Ok((vec![chart], Vec::new()));
        };
        match selection {
            None => Err(Reason::from(format!("the chart colors by {}; set series to each, total or a list of series", py_str_repr(by)))),
            Some(_) if stacked_total.is_some() && !matches!(selection, Some(SeriesSelection::Total)) => Err(Reason::from("a stacked chart takes only series: total".to_string())),
            Some(SeriesSelection::Total) => Ok((vec![Scope { points: stacked_total.as_deref().unwrap_or(chart.points), ..chart }], Vec::new())),
            Some(SeriesSelection::Each) => Ok((series.iter().filter(|series| !series.points.is_empty()).map(|series| Scope { name: Some(series.name), points: &series.points, ink: series.ink }).collect(), Vec::new())),
            Some(SeriesSelection::Names(names)) => {
                let unknown: Vec<String> = names.iter().filter(|name| !series.iter().any(|series| series.name == name.as_str())).map(|name| py_str_repr(name)).collect();
                if !unknown.is_empty() {
                    return Err(Reason::from(format!("series {} not in the chart's {} values", unknown.join(", "), py_str_repr(by))));
                }
                let mut scopes = Vec::new();
                let mut empty = Vec::new();
                for name in names {
                    let named = series.iter().find(|series| series.name == name.as_str()).ok_or_else(|| internal("a listed series is one of the chart's"))?;
                    if named.points.is_empty() {
                        empty.push(format!("no plotted rows in {}", describe(Some(name), self.plotted.panel)));
                    } else {
                        scopes.push(Scope { name: Some(named.name), points: &named.points, ink: named.ink });
                    }
                }
                Ok((scopes, empty))
            }
        }
    }

    /// `_trend` over the date x of a line: the fit of the scope's points sampled across the points' span, or the authored
    /// range's, with the interval band at the same samples.
    fn fit(&self, trend: &TrendAnnotation, span: &Option<AnnotationAnchor>) -> Result<AnnotationTrend, Reason> {
        for (axis, name) in [(Axis::X, "x"), (Axis::Y, "y")] {
            if self.category(axis) {
                return Err(Reason::from(diagnostic::annotation_reason::trend_on_a_category(name)));
            }
        }
        let (xs, ys): (Vec<f64>, Vec<f64>) = self.points.iter().map(|point| (point.x, point.y)).unzip();
        let mut distinct = xs.clone();
        distinct.sort_by(f64::total_cmp);
        distinct.dedup();
        if distinct.len() < 2 {
            return Err(Reason::NoFit("fewer than two distinct plotted x values to fit".to_string()));
        }
        let kind = trend.fit.0.kind.ok_or_else(|| internal("the parser requires a fit's kind"))?;
        let stats = |error: StatsError| match error {
            StatsError::TooFewRows(why) => Reason::NoFit(why),
            StatsError::Fit(why) => Reason::Invalid(why),
            StatsError::Unreachable(why) => Reason::Invalid(format!("the {} fit cannot reach x {why}", kind.as_str())),
        };
        let curve = annotation_stats::fit(kind, first_set([trend.fit.0.order.as_ref()]).copied(), &xs, &ys).map_err(stats)?;
        let (from, to) = match span {
            Some(AnnotationAnchor::Range { from, to }) => (from.as_ref(), to.as_ref()),
            _ => (None, None),
        };
        // `_trend`: date bars draw a trend across whole bands, so the fit is evaluated half a band past the first and last bar; a
        // range gets two median gaps of slack each side for layout to cut at its bands' edges.
        let gaps: Vec<f64> = distinct.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let (reach_low, reach_high) = match (self.plotted.band, span) {
            (false, _) => (0.0, 0.0),
            (true, None) => (gaps[0] / 2.0, gaps[gaps.len() - 1] / 2.0),
            (true, Some(_)) => {
                let mut sorted = gaps.clone();
                sorted.sort_by(f64::total_cmp);
                let middle = sorted.len() / 2;
                let median = if sorted.len() % 2 == 1 { sorted[middle] } else { (sorted[middle - 1] + sorted[middle]) / 2.0 };
                (2.0 * median, 2.0 * median)
            }
        };
        let low = from.map_or(Ok(distinct[0]), order)? - reach_low;
        let high = to.map_or(Ok(distinct[distinct.len() - 1]), order)? + reach_high;
        let samples: Vec<f64> = if span.is_none() && distinct.len() < TREND_SAMPLES {
            if self.plotted.band { std::iter::once(low).chain(distinct).chain([high]).collect() } else { distinct }
        } else {
            (0..TREND_SAMPLES).map(|i| low + (high - low) * i as f64 / (TREND_SAMPLES - 1) as f64).collect()
        };
        let at = samples
            .iter()
            .map(|x| match self.plotted.x {
                XKind::Time => iso_days(*x).map(AnnotationScalar::Date),
                _ => Ok(AnnotationScalar::Number(*x)),
            })
            .collect::<Result<Vec<_>, Reason>>()?;
        let predicted = samples.iter().map(|day| curve.predict(*day)).collect::<Result<Vec<_>, StatsError>>().map_err(stats)?;
        let interval = trend
            .interval
            .as_ref()
            .map(|interval| {
                let (kind, percent) = interval.0.kind.zip(interval.0.percent).ok_or_else(|| internal("the parser requires an interval's kind and percent"))?;
                let band = samples.iter().map(|day| curve.interval(*day, kind, percent)).collect::<Result<Vec<_>, StatsError>>().map_err(stats)?;
                Ok::<_, Reason>(at.iter().zip(band).map(|(x, (low, high))| (x.clone(), low, high)).collect())
            })
            .transpose()?;
        if predicted.iter().any(|y| !y.is_finite()) {
            return Err(Reason::Invalid(format!("the {} fit overflows over this x range", kind.as_str())));
        }
        Ok(AnnotationTrend { line: at.into_iter().zip(predicted).collect(), interval })
    }

    /// `_anchors`' rule and band arms.
    fn anchors(&self) -> Result<Anchors, Reason> {
        let is_range = |anchor: &Option<AnnotationAnchor>| matches!(anchor, Some(AnnotationAnchor::Range { .. }));
        match self.kind {
            AnnotationKind::Rule => {
                let (x, y) = (self.anchor(Axis::X, self.x)?, self.anchor(Axis::Y, self.y)?);
                let ranged = |anchor: &Option<AnnotationAnchor>| anchor.is_none() || is_range(anchor);
                if ranged(&x) && ranged(&y) {
                    return Err(Reason::from("a rule needs a single value on x or y; a range only limits how far it runs".to_string()));
                }
                if !ranged(&x) && !ranged(&y) {
                    return Err(Reason::from("a rule takes a value on one axis; use a note for a point".to_string()));
                }
                Ok((x, y))
            }
            AnnotationKind::Band => Ok((self.band_anchor(Axis::X, self.x)?, self.band_anchor(Axis::Y, self.y)?)),
            AnnotationKind::Note => match (self.x, self.y) {
                (Some(x), Some(y)) => Ok((self.anchor(Axis::X, Some(x))?, self.anchor(Axis::Y, Some(y))?)),
                _ => Ok((None, None)),
            },
            AnnotationKind::Trend => Ok((None, None)),
        }
    }

    /// `_placements`: each place the annotation draws in this scope. A note with `min()` or `max()` on one axis and
    /// the other omitted sits at every row holding that extreme, `{{ value }}` the derived axis's.
    fn placements(&self) -> Result<Vec<Placement>, Reason> {
        if let Some(trend) = self.trend {
            let span = trend.x.as_ref().map(|range| self.range(Axis::X, range.from.as_ref(), range.to.as_ref())).transpose()?;
            let fitted = self.fit(trend, &span)?;
            return Ok(vec![Placement { x: span, y: None, trend: Some(fitted), value: None, on_y: false }]);
        }
        let derived = if self.kind == AnnotationKind::Note && self.x.is_some() != self.y.is_some() {
            Some(if self.x.is_some() { (Axis::X, self.x) } else { (Axis::Y, self.y) })
        } else {
            None
        };
        let Some((axis, anchor)) = derived else {
            let (x, y) = self.anchors()?;
            let value = single_value(&x, &y);
            let on_y = matches!(y, Some(AnnotationAnchor::Value { .. }));
            return Ok(vec![Placement { x, y, trend: None, value, on_y }]);
        };
        let function = match anchor {
            Some(Anchor::Scalar(AnchorScalar::Aggregate(aggregate))) => aggregate.r#fn.filter(|function| matches!(function, AggregateFn::Min | AggregateFn::Max)),
            _ => None,
        };
        let function = function.ok_or_else(|| internal("a note with one anchor derives the other from min() or max()"))?;
        if self.category(axis) {
            return Err(Reason::from(format!("{}() on a category {}", function.as_str(), axis.name())));
        }
        let keys: Vec<f64> = self.points.iter().map(|point| if axis == Axis::X { point.x } else { point.y }).collect();
        let extreme = aggregate(function, None, &keys).map_err(Reason::Internal)?;
        let mut placed: Vec<(u64, u64)> = Vec::new();
        let mut placements = Vec::new();
        for (point, key) in self.points.iter().zip(keys) {
            let at = (point.x.to_bits(), point.y.to_bits());
            if key != extreme || placed.contains(&at) {
                continue;
            }
            placed.push(at);
            let y = AnnotationScalar::Number(point.y);
            let y_anchor = match self.plotted.y_categories {
                Some(categories) => AnnotationAnchor::Category { value: categories.slots[point.y as usize].clone() },
                None => AnnotationAnchor::Value { value: y.clone() },
            };
            // The row's own x, a category's slot, a date's ISO text or a number.
            let x = match self.plotted.x {
                XKind::Time => AnnotationAnchor::Value { value: AnnotationScalar::Date(point.cell.clone()) },
                XKind::Number => AnnotationAnchor::Value { value: AnnotationScalar::Number(point.x) },
                XKind::Category(_) => AnnotationAnchor::Category { value: point.cell.clone() },
            };
            let value = if axis == Axis::X { single_value(&Some(x.clone()), &None) } else { Some(y.clone()) };
            placements.push(Placement { x: Some(x), y: Some(y_anchor), trend: None, value, on_y: axis == Axis::Y });
        }
        Ok(placements)
    }

    /// A text x or a text y.
    fn category(&self, axis: Axis) -> bool {
        match axis {
            Axis::X => matches!(self.plotted.x, XKind::Category(_)),
            Axis::Y => self.plotted.y_categories.is_some(),
        }
    }

    /// `_AnchorResolver.category`: a slot named by one of the `axis` column's own categories.
    fn category_anchor(&self, axis: Axis, scalar: &AnchorScalar) -> Result<AnnotationAnchor, Reason> {
        let (categories, name) = match (axis, self.plotted.x, self.plotted.y_categories) {
            (Axis::X, XKind::Category(categories), _) => (categories, "x"),
            (Axis::Y, _, Some(categories)) => (categories.known, "y"),
            _ => return Err(internal("a category anchor reads a text x")),
        };
        match scalar {
            AnchorScalar::Text(text) if text.contains("{{") || text.contains("{%") => literal_value(axis, scalar, XKind::Time).map(|_| unreachable!("a template is rejected")),
            AnchorScalar::Text(text) if categories.contains(text) => Ok(AnnotationAnchor::Category { value: text.clone() }),
            AnchorScalar::Aggregate(_) | AnchorScalar::Clock(_) => Err(Reason::from(diagnostic::annotation_reason::computed_on_a_category(&computed_name(scalar)?, name))),
            other => {
                let shown = match other {
                    AnchorScalar::Number(number) => float_or_int(*number),
                    AnchorScalar::Text(text) => py_str_repr(text),
                    AnchorScalar::Date(text) => date_repr(text)?,
                    AnchorScalar::Aggregate(_) | AnchorScalar::Clock(_) => unreachable!("computed anchors are named above"),
                };
                Err(Reason::from(diagnostic::annotation_reason::not_a_category(name, &shown, categories)))
            }
        }
    }

    /// `_anchor`: a value, a category, or a range.
    fn anchor(&self, axis: Axis, anchor: Option<&Anchor>) -> Result<Option<AnnotationAnchor>, Reason> {
        Ok(match anchor {
            None => None,
            Some(Anchor::Range(range)) => Some(self.range(axis, bound_of(&range.from), bound_of(&range.to))?),
            Some(Anchor::Scalar(scalar)) if self.category(axis) => Some(self.category_anchor(axis, scalar)?),
            Some(Anchor::Scalar(scalar)) => Some(AnnotationAnchor::Value { value: self.value(axis, scalar)? }),
        })
    }

    /// A band takes a range on a continuous axis.
    fn band_anchor(&self, axis: Axis, anchor: Option<&Anchor>) -> Result<Option<AnnotationAnchor>, Reason> {
        match anchor {
            None => Ok(None),
            Some(Anchor::Range(range)) => Ok(Some(self.range(axis, bound_of(&range.from), bound_of(&range.to))?)),
            Some(Anchor::Scalar(period @ AnchorScalar::Clock(clock))) if clock.r#fn == Some(ClockFn::Current) => Ok(Some(self.range(axis, Some(period), Some(period))?)),
            Some(Anchor::Scalar(scalar)) if self.category(axis) => Ok(Some(self.category_anchor(axis, scalar)?)),
            Some(Anchor::Scalar(_)) => Err(Reason::from(format!(
                "a band on {} takes a range (from, to){}",
                axis.name(),
                if axis == Axis::X && matches!(self.plotted.x, XKind::Time) { " or current(<unit>)" } else { "" }
            ))),
        }
    }

    /// `_range`: the bounds in order.
    fn range(&self, axis: Axis, from: Option<&AnchorScalar>, to: Option<&AnchorScalar>) -> Result<AnnotationAnchor, Reason> {
        let (from, to) = (self.bound(axis, from, End::From)?, self.bound(axis, to, End::To)?);
        if let (Some(low), Some(high)) = (&from, &to) {
            if order(low)? > order(high)? {
                return Err(Reason::from(format!("{} range from {} is past to {}", axis.name(), scalar_repr(low), scalar_repr(high))));
            }
        }
        Ok(AnnotationAnchor::Range { from, to })
    }

    /// `_AnchorResolver.bound`: a range bound; a `current()` period gives its start or its end.
    fn bound(&self, axis: Axis, scalar: Option<&AnchorScalar>, end: End) -> Result<Option<AnnotationScalar>, Reason> {
        let Some(scalar) = scalar else { return Ok(None) };
        let AnchorScalar::Clock(clock) = scalar else { return self.bound_value(axis, scalar).map(Some) };
        if clock.r#fn != Some(ClockFn::Current) {
            return self.bound_value(axis, scalar).map(Some);
        }
        let (_, unit) = clock_axis(axis, self.plotted.x, clock)?;
        let unit = unit.ok_or_else(|| internal("the parser requires current()'s unit"))?;
        let (start, stop) = period(unit, self.plotted.rendered_at)?;
        Ok(Some(AnnotationScalar::Date(date_text(if end == End::From { start } else { stop }))))
    }

    /// A bound that is no `current()` period: a category axis takes no range.
    fn bound_value(&self, axis: Axis, scalar: &AnchorScalar) -> Result<AnnotationScalar, Reason> {
        if self.category(axis) {
            return Err(Reason::from(format!("a range on a category {}; name one category instead", axis.name())));
        }
        self.value(axis, scalar)
    }

    /// `_AnchorResolver.value`: one value on a continuous axis.
    fn value(&self, axis: Axis, scalar: &AnchorScalar) -> Result<AnnotationScalar, Reason> {
        match scalar {
            AnchorScalar::Aggregate(aggregate) => self.aggregate(axis, aggregate.r#fn.ok_or_else(|| internal("an aggregate anchor names its function"))?, first_set([aggregate.percent.as_ref()]).copied()),
            AnchorScalar::Clock(clock) => {
                let (function, unit) = clock_axis(axis, self.plotted.x, clock)?;
                if function == ClockFn::Current {
                    let unit = unit.ok_or_else(|| internal("the parser requires current()'s unit"))?;
                    return Err(Reason::from(format!("current({}) is a period; use it on a band or as a range bound", unit.as_str())));
                }
                Ok(AnnotationScalar::Date(datetime_text(self.plotted.rendered_at.to_zoned(jiff::tz::TimeZone::UTC).datetime())))
            }
            literal => literal_value(axis, literal, self.plotted.x),
        }
    }

    /// `_AnchorResolver._aggregate`.
    fn aggregate(&self, axis: Axis, function: AggregateFn, percent: Option<f64>) -> Result<AnnotationScalar, Reason> {
        let points = self.points;
        match axis {
            Axis::Y => {
                let ys: Vec<f64> = points.iter().map(|point| point.y).collect();
                Ok(AnnotationScalar::Number(aggregate(function, percent, &ys).map_err(Reason::Internal)?))
            }
            Axis::X if matches!(self.plotted.x, XKind::Number) => {
                let xs: Vec<f64> = points.iter().map(|point| point.x).chain(self.plotted.x_more.iter().copied()).collect();
                Ok(AnnotationScalar::Number(aggregate(function, percent, &xs).map_err(Reason::Internal)?))
            }
            Axis::X => {
                let pick = match function {
                    AggregateFn::Min => f64::min,
                    AggregateFn::Max => f64::max,
                    AggregateFn::Avg | AggregateFn::Median | AggregateFn::Percentile => {
                        let name = if function == AggregateFn::Percentile { "percentile()" } else { function.as_str() };
                        return Err(Reason::from(format!("{name}() on a date x; only min() and max()")));
                    }
                };
                let days: Vec<f64> = points.iter().map(|point| point.x).chain(self.plotted.x_more.iter().copied()).collect();
                let extreme = days.iter().copied().reduce(pick).ok_or_else(|| internal("a computed anchor reads a chart with a plotted row"))?;
                Ok(AnnotationScalar::Date(iso_days(extreme)?))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    From,
    To,
}

/// A clock reads the date x only. Its function and unit.
fn clock_axis(axis: Axis, x: XKind<'_>, clock: &ClockAnchorPatch) -> Result<(ClockFn, Option<ClockUnit>), Reason> {
    let function = clock.r#fn.ok_or_else(|| internal("a clock anchor names its function"))?;
    if axis != Axis::X || !matches!(x, XKind::Time) {
        return Err(Reason::from(format!("{}() needs a date or timestamp x", function.as_str())));
    }
    Ok((function, first_set([clock.unit.as_ref()]).copied()))
}

/// `_period`: the calendar period holding the render day (UTC), `[start, next start)`.
fn period(unit: ClockUnit, at: jiff::Timestamp) -> Result<(jiff::civil::Date, jiff::civil::Date), Reason> {
    let today = at.to_zoned(jiff::tz::TimeZone::UTC).date();
    let span = |years: i32, months: i32, days: i32| jiff::Span::new().years(years).months(months).days(days);
    let (start, step) = match unit {
        ClockUnit::Day => (today, span(0, 0, 1)),
        ClockUnit::Week => (today.checked_sub(jiff::Span::new().days(i64::from(today.weekday().to_monday_zero_offset()))).map_err(|e| internal(format!("the week of {today} is outside the calendar: {e}")))?, span(0, 0, 7)),
        ClockUnit::Month => (today.first_of_month(), span(0, 1, 0)),
        ClockUnit::Quarter => (today.first_of_month().checked_sub(jiff::Span::new().months(i64::from((today.month() - 1) % 3))).map_err(|e| internal(format!("the quarter of {today} is outside the calendar: {e}")))?, span(0, 3, 0)),
        ClockUnit::Year => (today.first_of_year(), span(1, 0, 0)),
    };
    let stop = start.checked_add(step).map_err(|e| internal(format!("the period of {today} is outside the calendar: {e}")))?;
    Ok((start, stop))
}

/// A baked date anchor's day count, the one reader of anchor text (the engine's `annotation/model.rs`
/// `days`); a number on a time axis is the bake's bug.
pub fn day(scalar: &AnnotationScalar) -> Result<f64, Diagnostic> {
    match scalar {
        AnnotationScalar::Date(text) => crate::time_axis::date_text_day(text).ok_or_else(|| diag::err_internal(format!("the baked date {text:?} does not parse"))),
        AnnotationScalar::Number(_) | AnnotationScalar::Text(_) => Err(diag::err_internal("a baked number or text on a time axis")),
    }
}

/// `aggregate`: `percentile` interpolates linearly between ranks.
pub(crate) fn aggregate(function: AggregateFn, percent: Option<f64>, values: &[f64]) -> Result<f64, Diagnostic> {
    let mut ordered = values.to_vec();
    ordered.sort_by(f64::total_cmp);
    let (first, last) = (*ordered.first().ok_or_else(|| diag::err_internal("a computed anchor reads a chart with a plotted row"))?, ordered[ordered.len() - 1]);
    Ok(match function {
        AggregateFn::Min => first,
        AggregateFn::Max => last,
        AggregateFn::Avg => py_fsum(values) / values.len() as f64,
        AggregateFn::Median => {
            let middle = ordered.len() / 2;
            if ordered.len() % 2 == 1 { ordered[middle] } else { (ordered[middle - 1] + ordered[middle]) / 2.0 }
        }
        AggregateFn::Percentile => {
            let percent = percent.ok_or_else(|| diag::err_internal("percentile() needs its argument"))?;
            let rank = percent / 100.0 * (ordered.len() - 1) as f64;
            let low = rank.floor();
            let high = (low as usize + 1).min(ordered.len() - 1);
            ordered[low as usize] + (ordered[high] - ordered[low as usize]) * (rank - low)
        }
    })
}

/// `_AnchorResolver._literal` over a date x and a numeric y.
fn literal_value(axis: Axis, scalar: &AnchorScalar, x: XKind<'_>) -> Result<AnnotationScalar, Reason> {
    if let AnchorScalar::Text(text) = scalar {
        if text.contains("{{") || text.contains("{%") {
            return Err(Reason::from(format!(
                "{} is a template, but annotation values are literals and do not render Jinja. To mark the peak or low of the plotted data use `type: note` with `y: max()` or `y: min()`; the other computed anchors are avg(), median(), percentile(), now() and current().",
                py_str_repr(text)
            )));
        }
    }
    match (axis, scalar) {
        (Axis::Y, AnchorScalar::Number(number)) => Ok(AnnotationScalar::Number(*number)),
        (Axis::Y, AnchorScalar::Text(text)) => Err(Reason::from(format!("y {} is not a number", py_str_repr(text)))),
        (Axis::Y, AnchorScalar::Date(text)) => Err(Reason::from(format!("y {} is not a number", date_repr(text)?))),
        (Axis::X, AnchorScalar::Number(number)) if matches!(x, XKind::Number) => Ok(AnnotationScalar::Number(*number)),
        (Axis::X, AnchorScalar::Text(text)) if matches!(x, XKind::Number) => Err(Reason::from(format!("x {} is not a number", py_str_repr(text)))),
        (Axis::X, AnchorScalar::Date(text)) if matches!(x, XKind::Number) => Err(Reason::from(format!("x {} is not a number", date_repr(text)?))),
        (Axis::X, AnchorScalar::Number(number)) => {
            if is_year_number(&serde_json::Value::from(*number)) {
                return Ok(AnnotationScalar::Date(format!("{:04}-01-01", *number as i64)));
            }
            Err(Reason::from(format!("x {} is not a date", float_or_int(*number))))
        }
        (Axis::X, AnchorScalar::Text(text)) => {
            let year = text.strip_suffix('\n').unwrap_or(text);
            if is_year_text(year) {
                return Ok(AnnotationScalar::Date(format!("{year}-01-01")));
            }
            // A labeled bucket (`Sep 2026`, `2026-Q3`) anchors at the first day a time axis rewrites it to.
            let iso = iso_text(text).or_else(|refused| crate::temporal::parse_bucket_string(text).map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}")).ok_or(refused))?;
            Ok(AnnotationScalar::Date(iso))
        }
        (Axis::X, AnchorScalar::Date(text)) => Ok(AnnotationScalar::Date(iso_text(text)?)),
        (_, AnchorScalar::Aggregate(_) | AnchorScalar::Clock(_)) => Err(internal("a computed anchor is not a literal")),
    }
}

/// `{anchor.fn}()` of a computed anchor, as a message names it.
fn computed_name(scalar: &AnchorScalar) -> Result<String, Reason> {
    let name = match scalar {
        AnchorScalar::Aggregate(aggregate) => aggregate.r#fn.ok_or_else(|| internal("an aggregate anchor names its function"))?.as_str(),
        AnchorScalar::Clock(clock) => clock.r#fn.ok_or_else(|| internal("a clock anchor names its function"))?.as_str(),
        _ => return Err(internal("a literal anchor is not computed")),
    };
    Ok(format!("{name}()"))
}

/// A YAML number as Python's `repr` shows it: an integer reads as one.
fn float_or_int(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 { format!("{number:.0}") } else { float_repr(number) }
}

fn date_text(date: jiff::civil::Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

fn datetime_text(at: jiff::civil::DateTime) -> String {
    format!("{}T{:02}:{:02}:{:02}", date_text(at.date()), at.hour(), at.minute(), at.second())
}

/// The ISO date, or timestamp, `days` after the epoch names.
pub(crate) fn day_text(days: f64) -> Result<String, Diagnostic> {
    iso_days(days).map_err(|_| diag::err_internal(format!("the day {days} is outside the calendar")))
}

/// Whole days are a date, anything else a timestamp to the second.
fn iso_days(days: f64) -> Result<String, Reason> {
    let epoch = jiff::civil::date(1970, 1, 1);
    let whole = days.floor();
    let shifted = if days == whole {
        epoch.checked_add(jiff::Span::new().days(whole as i64)).map(date_text)
    } else {
        epoch.at(0, 0, 0, 0).checked_add(jiff::Span::new().seconds((days * 86400.0).round() as i64)).map(datetime_text)
    };
    shifted.map_err(|e| internal(format!("the day {days} is outside the calendar: {e}")))
}

/// Text as the ISO text the engine reads, a timestamp in UTC.
fn iso_text(text: &str) -> Result<String, String> {
    if text.len() <= 10 {
        return text
            .parse::<jiff::civil::Date>()
            .map(date_text)
            .map_err(|_| format!("{} is not a date (YYYY-MM-DD)", py_str_repr(text)));
    }
    let naive = text.parse::<jiff::civil::DateTime>().map(datetime_text);
    naive
        .or_else(|_| text.parse::<jiff::Timestamp>().map(|at| datetime_text(at.to_zoned(jiff::tz::TimeZone::UTC).datetime())))
        .map_err(|_| format!("{} is not a timestamp (YYYY-MM-DDTHH:MM[:SS])", py_str_repr(text)))
}

/// Python's `repr` of the `datetime.date` or `datetime.datetime` a YAML date or timestamp loads as.
fn date_repr(text: &str) -> Result<String, Reason> {
    let iso = iso_text(text)?;
    let numbers = |digits: &str| digits.split(['-', 'T', ':']).map(|n| n.parse::<u32>().map(|n| n.to_string())).collect::<Result<Vec<_>, _>>();
    let parts = numbers(&iso).map_err(|_| internal(format!("the ISO text {iso} of {text:?} is not numbers")))?;
    Ok(match parts.as_slice() {
        [y, m, d] => format!("datetime.date({y}, {m}, {d})"),
        [y, m, d, h, mi, s] if s == "0" => format!("datetime.datetime({y}, {m}, {d}, {h}, {mi})"),
        [y, m, d, h, mi, s] => format!("datetime.datetime({y}, {m}, {d}, {h}, {mi}, {s})"),
        _ => return Err(internal(format!("the ISO text {iso} of {text:?} is neither a date nor a timestamp"))),
    })
}

/// `_order`: dates by day, numbers as they are.
fn order(scalar: &AnnotationScalar) -> Result<f64, Reason> {
    match scalar {
        AnnotationScalar::Number(number) => Ok(*number),
        AnnotationScalar::Date(text) => {
            let iso = if text.len() <= 10 { format!("{text}T00:00:00") } else { text.clone() };
            let at = iso.parse::<jiff::civil::DateTime>().map_err(|_| internal(format!("the resolved date {text:?} does not parse")))?;
            let zoned = at.to_zoned(jiff::tz::TimeZone::UTC).map_err(|_| internal(format!("the resolved date {text:?} is outside the calendar")))?;
            Ok(zoned.timestamp().as_millisecond() as f64 / 86_400_000.0)
        }
        AnnotationScalar::Text(_) => Err(internal("a category has no order")),
    }
}

fn scalar_repr(scalar: &AnnotationScalar) -> String {
    match scalar {
        AnnotationScalar::Number(number) => float_repr(*number),
        AnnotationScalar::Date(text) | AnnotationScalar::Text(text) => py_str_repr(text),
    }
}

fn series_color(series: &Scope<'_>) -> Result<Color, Diagnostic> {
    Color::try_from(series.ink).map_err(|e| diag::err_internal(format!("the series color {:?} is not a color: {e}", series.ink)))
}

/// `_style`: the type's defaults (theme and board, then the chart's own and family's), then the annotation's
/// own, with the `auto` keys at their preferred side.
fn style(plotted: &Plotted<'_>, annotation: &Annotation, anchors: &Anchors, series: &Scope<'_>) -> Result<AnnotationStyle, Diagnostic> {
    let mut upper = Patch::<Style>::default();
    if let Some(family) = plotted.family {
        upper.annotations = family.clone();
    }
    let apply = |upper: &Patch<Style>| {
        plotted.scope.apply(upper).map_err(|e| diag::err_internal(format!("an annotation's style failed to lay over its scope: {e:?}")))
    };
    let frame_note = matches!(annotation, Annotation::Note(note) if note.x.is_none() && note.y.is_none());
    match annotation {
        Annotation::Rule(rule) => {
            // A rule scoped to a series wears its color on its line and text.
            if series.name.is_some() {
                let marks = &mut upper.annotations.rule.marks;
                marks.rule.stroke.color = Some(Engine::Value(series_color(series)?));
                marks.text.font.color = Some(Engine::Value(series_color(series)?));
            }
            if let Some(own) = &rule.style {
                upper.annotations.rule.merge(own.clone());
            }
        }
        Annotation::Band(band) => {
            // A band scoped to a series wears its color on its region and text.
            if series.name.is_some() {
                let marks = &mut upper.annotations.band.marks;
                marks.rect.rect.fill = Some(series_color(series)?);
                marks.text.font.color = Some(series_color(series)?);
            }
            if let Some(own) = &band.style {
                upper.annotations.band.merge(own.clone());
            }
        }
        Annotation::Note(note) => {
            if frame_note {
                // A note with no anchor starts from the frame's own position, over the chart's defaults and under its own style.
                let defaults = apply(&upper)?;
                let at = &defaults.total.annotations.note.frame.text.position;
                let position = &mut upper.annotations.note.note.marks.text.position;
                position.edge = Some(Engine::Value(at.edge));
                position.align = Some(Engine::Value(at.align));
                position.overlay = Some(at.overlay);
            }
            // A note scoped to a series wears its color on its connector, circle and text, but not its box.
            if series.name.is_some() {
                let marks = &mut upper.annotations.note.note.marks;
                marks.line.line.stroke.color = Some(series_color(series)?);
                marks.circle.stroke.color = Some(series_color(series)?);
                marks.text.font.color = Some(series_color(series)?);
            }
            if let Some(own) = &note.style {
                upper.annotations.note.note.merge(own.clone());
            }
        }
        Annotation::Trend(trend) => {
            if let Some(own) = &trend.style {
                upper.annotations.trend.trend.merge(own.clone());
            }
        }
    }
    let scope = apply(&upper)?;
    let total = &scope.total;
    // What `theme.series` names in this annotation's style.
    let series = series.ink;
    match annotation {
        Annotation::Rule(_) => {
            let marks = &total.annotations.rule.marks;
            let rule = rule_mark(marks, total, series)?;
            let font_color = match &marks.text.font.color {
                Engine::Value(color) => ink(color.as_str(), series)?,
                Engine::Rule(_) => rule.stroke.color.clone(),
            };
            let font = font(&marks.text.font.slot, font_color)?;
            let at = &marks.text.position;
            let position = place(named(&at.edge, LegendEdge::as_str), named(&at.align, LegendAlign::as_str), Some(at.overlay), ("top", "end"));
            Ok(AnnotationStyle { rule: Some(rule), rect: None, line: None, area: None, circle: None, text: text_mark(&marks.text.look, &marks.text.nudge, font, position, None, series)? })
        }
        Annotation::Band(_) => {
            let marks = &total.annotations.band.marks;
            let rect = AnnotationRect {
                opacity: marks.rect.rect.opacity.get(),
                fill: ink(marks.rect.rect.fill.as_str(), series)?,
                stroke: marks.rect.rect.stroke.as_ref().map(|s| stroke_of(s, series)).transpose()?,
                padding: None,
                halftone: marks.rect.pattern == Some(RegionPattern::Halftone),
            };
            let font = font(&marks.text.font.slot, ink(marks.text.font.color.as_str(), series)?)?;
            let at = &marks.text.position;
            let overlay = match &at.overlay {
                Engine::Value(overlay) => Some(*overlay),
                Engine::Rule(_) => None,
            };
            let position = place(named(&at.edge, LegendEdge::as_str), named(&at.align, LegendAlign::as_str), overlay, (band_edge(plotted.horizontal, anchors), "center"));
            Ok(AnnotationStyle { rule: None, rect: Some(rect), line: None, area: None, circle: None, text: text_mark(&marks.text.look, &marks.text.nudge, font, position, None, series)? })
        }
        Annotation::Note(_) => {
            let marks = &total.annotations.note.note.marks;
            let theme = &total.annotations.note;
            let rect = AnnotationRect {
                opacity: marks.rect.rect.opacity.get(),
                fill: ink(marks.rect.rect.fill.as_str(), series)?,
                stroke: marks.rect.rect.stroke.as_ref().map(|s| stroke_of(s, series)).transpose()?,
                padding: Some(marks.rect.padding.get()),
                halftone: false,
            };
            let line = &marks.line;
            let line = AnnotationLine {
                opacity: line.line.opacity.get(),
                curve: line.line.curve.as_str(),
                stroke: stroke_of(&line.line.stroke, series)?,
                length: Some(line.length.get()),
            };
            let circle = &marks.circle;
            let circle = AnnotationCircle { opacity: circle.opacity.get(), radius: size_of(&circle.radius, |px| px.get()), stroke: stroke_of(&circle.stroke, series)? };
            let text = &marks.text;
            let font = font(&text.font.slot, ink(text.font.color.as_str(), series)?)?;
            let at = &text.position;
            let edge = match (frame_note, plotted.horizontal) {
                (true, _) => theme.frame.text.position.edge.as_str(),
                (false, true) => "right",
                (false, false) => "top",
            };
            let position = place(named(&at.edge, LegendEdge::as_str), named(&at.align, LegendAlign::as_str), Some(at.overlay), (edge, "center"));
            let wrap = frame_note.then(|| size_of(&text.max_width, |px| *px));
            Ok(AnnotationStyle { rule: None, rect: Some(rect), line: Some(line), area: None, circle: Some(circle), text: text_mark(&text.look, &text.nudge, font, position, wrap.map(|width| (width, None)), series)? })
        }
        Annotation::Trend(_) => {
            let marks = &total.annotations.trend.trend.marks;
            let line = AnnotationLine {
                opacity: marks.line.opacity.get(),
                curve: marks.line.curve.as_str(),
                stroke: stroke_of(&marks.line.stroke, series)?,
                length: None,
            };
            let area = AnnotationArea { opacity: marks.area.opacity.get(), fill: ink(marks.area.fill.as_str(), series)? };
            let text = &marks.text.text;
            // A trend's label wears its line's color unless the author set the label's.
            let font_color = match text.font.color.as_str() {
                SERIES_COLOR_TOKEN => marks.line.stroke.color.as_str(),
                set => set,
            };
            let font = font(&text.font.slot, ink(font_color, series)?)?;
            let at = &text.position;
            let position = place(Some(at.edge.as_str()), Some(at.align.as_str()), Some(at.overlay), ("top", "center"));
            let wrap = (size_of(&marks.text.max_width, |px| *px), Some(total.annotations.trend.label.max_share));
            Ok(AnnotationStyle { rule: None, rect: None, line: Some(line), area: Some(area), circle: None, text: text_mark(&text.look, &text.nudge, font, position, Some(wrap), series)? })
        }
    }
}

/// The color token a style names to mean the series' own ink.
const SERIES_COLOR_TOKEN: &str = "theme.series";

/// An `auto` length stays the engine's to measure; a set one is its pixels.
fn size_of<T>(rule: &Engine<T, Auto>, px: impl Fn(&T) -> f64) -> AnnotationSize {
    match rule {
        Engine::Value(value) => AnnotationSize::Px(px(value)),
        Engine::Rule(_) => AnnotationSize::Auto,
    }
}

fn stroke_of(stroke: &AnnotationStrokeStyle, series: &str) -> Result<AnnotationStroke, Diagnostic> {
    self::stroke(stroke.color.as_str(), stroke.width.get(), stroke.dasharray.as_ref(), series)
}

/// Top on a stripe spanning the screen's x, else right; a band spanning both axes reads as an x band.
/// A horizontal bar's y runs across the screen and its x down it.
fn band_edge(horizontal: bool, (x, y): &Anchors) -> &'static str {
    let (across, down) = if horizontal { (y, x) } else { (x, y) };
    if down.is_some() && across.is_none() { "right" } else { "top" }
}

/// The name an explicit side or spot carries; `None` is `auto`.
fn named<T: Copy>(rule: &Engine<T, Auto>, name: impl Fn(T) -> &'static str) -> Option<&'static str> {
    match rule {
        Engine::Value(value) => Some(name(*value)),
        Engine::Rule(_) => None,
    }
}

/// Each `auto` key at its preferred side, remembered as free.
fn place(edge: Option<&'static str>, align: Option<&'static str>, overlay: Option<bool>, preferred: (&'static str, &'static str)) -> AnnotationPosition {
    AnnotationPosition {
        edge: edge.unwrap_or(preferred.0),
        align: align.unwrap_or(preferred.1),
        overlay: overlay.unwrap_or(true),
        auto_edge: edge.is_none(),
        auto_align: align.is_none(),
    }
}

/// A resolved color: `theme.series` is the series' own color (the compile already wrote the canvas
/// over every `theme.background`).
fn ink(color: &str, series: &str) -> Result<String, Diagnostic> {
    match color {
        "theme.series" => Ok(series.to_string()),
        other => Ok(other.to_string()),
    }
}

/// `_stroke`: `auto` dashes are three widths of dash and two and a half of gap, each at least 1px.
fn stroke(color: &str, width: f64, dasharray: Option<&Dasharray>, series: &str) -> Result<AnnotationStroke, Diagnostic> {
    let dasharray = dasharray.map(|dash| match dash.as_str() {
        "auto" => [3.0, 2.5].map(|k| ((k * width + 0.5).floor().max(1.0) as i64).to_string()).join(" "),
        other => other.to_string(),
    });
    Ok(AnnotationStroke { color: ink(color, series)?, width, dasharray })
}

/// An `auto` stroke carries the chrome ladder it picks from and the gridline
/// colors it keeps clear of.
fn rule_mark(marks: &RuleAnnotationMarksStyle, total: &Style, series: &str) -> Result<AnnotationRule, Diagnostic> {
    let line = &marks.rule.stroke;
    let (width, dasharray) = (line.width.get(), line.dasharray.as_ref());
    let (color, auto) = match &line.color {
        Engine::Value(color) => (color.as_str(), false),
        Engine::Rule(_) => ("auto", true),
    };
    let (mut ladder, mut avoid) = (Vec::new(), Vec::new());
    if auto {
        let palettes: IndexMap<String, String> = total.palettes.iter().map(|(role, name)| (role.clone(), name.as_str().to_string())).collect();
        let theme = ThemeColors { palettes: &palettes, roles: &total.roles, single_series: None, category: None };
        for step in RULE_GRAY_STEPS {
            let gray = palette::color_from_theme(&format!("chrome[{step}]"), &theme)
                .map_err(|e| diag::err_internal(format!("the chrome ladder's step {step} does not resolve: {e}")))?;
            ladder.push(gray);
        }
        let charts = &total.charts;
        let grids = [Some(charts.axis.grid.color.as_str()), charts.axis_x.grid.color.as_ref().map(|c| c.as_str()), charts.axis_y.grid.color.as_ref().map(|c| c.as_str())];
        for color in grids.into_iter().flatten() {
            if !avoid.iter().any(|seen| seen == color) {
                avoid.push(color.to_string());
            }
        }
    }
    Ok(AnnotationRule { opacity: marks.rule.opacity.get(), stroke: stroke(color, width, dasharray, series)?, ladder, avoid })
}

/// The text's font: the family list and the weight on the axis.
fn font(slot: &FontSlot, color: String) -> Result<AnnotationFont, Diagnostic> {
    let family = slot.family.as_str();
    let weight = match &slot.weight {
        AnnotationFontWeight::Number(number) => *number,
        AnnotationFontWeight::Name(name) => CSS_WEIGHT_KEYWORDS
            .iter()
            .find(|(keyword, _)| *keyword == name.as_str())
            .map(|(_, axis)| f64::from(*axis))
            .ok_or_else(|| diag::err_internal(format!("the weight name {} is not a CSS keyword", name.as_str())))?,
    };
    Ok(AnnotationFont {
        family: family.split(',').map(|entry| entry.trim().trim_matches(['\'', '"']).to_string()).collect(),
        features: slot.features.iter().map(|tag| tag.as_ref().to_string()).collect(),
        size: slot.size,
        weight,
        style: match slot.style {
            FontSlant::Normal => "normal",
            FontSlant::Italic => "italic",
        },
        line_height: slot.line_height,
        color,
    })
}

/// An `auto` halo is 3px, drawn only over marks.
fn text_mark(look: &TextMarkLook, nudge: &TextMarkNudge, font: AnnotationFont, position: AnnotationPosition, wrap: Option<(AnnotationSize, Option<f64>)>, series: &str) -> Result<AnnotationText, Diagnostic> {
    let (halo, halo_over_marks) = match &look.halo {
        Engine::Value(width) => (width.get(), false),
        Engine::Rule(_) => (AUTO_HALO, true),
    };
    let frame = &look.r#box;
    Ok(AnnotationText {
        font,
        halo,
        halo_opacity: look.halo_opacity.get(),
        halo_over_marks,
        frame: AnnotationBox {
            visible: frame.visible,
            fill: ink(frame.fill.as_str(), series)?,
            opacity: frame.opacity.get(),
            padding: frame.padding.get(),
            radius: frame.radius.get(),
            stroke: frame
                .stroke
                .as_ref()
                .map(|s| Ok::<_, Diagnostic>(AnnotationBoxStroke { color: ink(s.color.as_str(), series)?, width: s.width.get() }))
                .transpose()?,
        },
        position,
        dx: nudge.dx,
        dy: nudge.dy,
        max_width: wrap.map(|(width, _)| width),
        max_share: wrap.and_then(|(_, share)| share),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A series is `str(row[field])`: Python's `True` and `None`, not JSON's `true` and `null`.
    #[test]
    fn a_series_name_is_pythons_str_of_the_cell() {
        let row = serde_json::json!({"on": true, "none": null, "n": 2.5, "s": "a"});
        let row = row.as_object().unwrap();
        let names: Vec<String> = ["on", "none", "n", "s"].iter().map(|field| row_name(row, field)).collect();
        assert_eq!(names, ["True", "None", "2.5", "a"]);
    }

    /// A year text is read with its trailing newline dropped (`re.fullmatch` on `\d{4}`
    /// lets `$` match before it) and builds the date from that year.
    #[test]
    fn a_year_text_with_a_trailing_newline_is_the_first_of_that_year() {
        let Ok(date) = literal_value(Axis::X, &AnchorScalar::Text("2024\n".to_string()), XKind::Time) else { panic!("a year text") };
        assert_eq!(date, AnnotationScalar::Date("2024-01-01".to_string()));
    }
}
