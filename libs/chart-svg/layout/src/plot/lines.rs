//! A line layer's marks in plot-local coordinates: the series of one line mark
//! on a time x (`line/layout.rs`: the halo, the main line, the point companions and the hover
//! targets): a canvas-colored halo line per series and one group of halo symbols, a line per series,
//! a point at each defined datum, and an invisible hover target at each. The datums run series by
//! series, each in x order.
//!
//! Unless a stroke width is authored, the stroke and the point size are no style leaf: they derive
//! from how many pixels of the chart each distinct x gets ([`Metrics`]), so they wait for the cell here. Bind hands the series on a time x with its curve, each datum's hover text, and
//! the halo pad; anything else reaching the painter is an engine bug. A null y, or a gap the
//! data does not fill ([`split_at_large_gaps`], judged series by series), breaks a series' path into
//! runs, and a point is drawn only for a defined datum.
//!
//! The value axis paints before the x axis, both over the marks ([`Painted::y_first`]).
//!
//! A `type: line` or `type: area` layer over a bar's band x ([`layer_lines`]) is the same marks under the layer law
//! (`layers.rs`: `line_layer_marks`): no halo, the fixed fallback stroke, a vertex at each band's
//! center, and a hover target at each datum announcing it. An area's fill spans each datum's pile.

use bind::context::Context;
use std::collections::{HashMap, HashSet};

use bind::bound::{self, x_edge_pad, Datum, EdgeInk, LineStyle, Mark, Orient, Pos, ScaleKind};
use d3rs::shape::{area_path, area_segments, line_path, line_segments, stacked_area_path, stacked_area_path_horizontal};
use d3rs::scale::Band;
use d3rs::vega_symbol::VegaSymbol;
use diagnostic::{diag, Diagnostic};

use crate::facet::budget::facet_panel_width;
use crate::plot::annotation::axis_map::band_edge;
use crate::step_band::{band_step_edges, band_step_runs, Cell};
use measure::shaped::FontBook;
use board_model::primitives::LinkOpen;
use scene::{Attrs, Node, PathData, Role};

use crate::contract::{aria_attrs, connected_group, hidden_mark_group, layer_point, linked, mark_group, ItemRole, SERIES_KEY};
use crate::geom::{Insets, EdgePad, Size};
use crate::knockout::safe_scope;
use crate::plot::bars::{band_of, hover_label};
use crate::plot::annotation;
use crate::plot::tear::{self, LineTear};
use crate::pattern::Paint;
use crate::plot::areas;
use crate::plot::line_labels::Ground;
use crate::plot::patterns;
use crate::plot::cartesian::Painted;
use crate::plot::points::{linear, x_at};
use crate::plot::segments;
use crate::plot::time_axis::day_extent;
use crate::plot::value_axis::pixel;
use crate::vega_bounds::Bounds;
use crate::scene_path::scene_path;

/// The clamp of the stroke, a point's diameter as a multiple of it, and the pixels per distinct x a
/// point needs to show: the engine's copy of the generated
/// `constants/marks.rs` (`STROKE_MIN_WIDTH`, `STROKE_MAX_WIDTH`, `POINT_DIAMETER_RATIO`,
/// `POINT_MIN_PX_PER_POINT`), which the engine may not import.
const STROKE_MIN_WIDTH: f64 = 1.5;
const STROKE_MAX_WIDTH: f64 = 4.0;
const POINT_DIAMETER_RATIO: f64 = 1.7;
const POINT_MIN_PX_PER_POINT: f64 = 22.5;
/// The area of the dot a series of one defined datum draws (9 px across): with no line or band to sweep, the point
/// is the whole series. An authored `marks.point.size` wins.
const LONE_POINT_AREA: f64 = 81.0;
/// The ring width of a hollow point a rule unfills, where the rule sets none.
const HOLLOW_POINT_STROKE_W: f64 = 2.0;

/// The area of the halo symbol under a point of area `size`: `pad` px wider than the point, half on each side whatever
/// its size, the gap a line's halo leaves.
fn halo_area(size: f64, pad: f64) -> f64 {
    (size.sqrt() + pad).powi(2)
}
/// The area of a hover target's symbol (`common.rs`: `HOVER_TARGET_SIZE`).
const HOVER_TARGET_SIZE: f64 = 320.0;
/// A line layer's stroke when nothing measures density (`STROKE_FALLBACK_WIDTH`, the same constants file).
const STROKE_FALLBACK_WIDTH: f64 = 2.5;
pub use bind::plot::line_gaps::split_at_large_gaps;

/// How many series the first layer draws: its datums name them 0 up, and a layer's own series follow.
fn own_series(datums: &[Datum]) -> usize {
    datums.iter().map(|datum| datum.series + 1).max().unwrap_or(0)
}

/// `max_points_per_series` over one panel: the distinct x values of the series holding the most. A color series
/// is a group of its own; the measures of a wide `y:` share rows, so they are one group.
fn densest_series(plot: &bound::Plane, datums: &[Datum]) -> usize {
    let x_key = |pos: &Pos| match pos {
        Pos::Band(i) => (0, *i as u64, 0),
        Pos::Num(v) => (1, v.to_bits(), 0),
        Pos::Span(a, b) => (2, a.to_bits(), b.to_bits()),
        Pos::Time(t) => (3, t.at.to_bits(), 0),
    };
    let mut groups: HashMap<Option<usize>, HashSet<(u8, u64, u64)>> = HashMap::new();
    for datum in datums.iter().filter(|datum| !datum.x_null) {
        let group = match plot.series()[datum.series].key {
            bound::SeriesKey::Measure(_) => None,
            _ => Some(datum.series),
        };
        groups.entry(group).or_default().insert(x_key(&datum.x));
    }
    groups.values().map(HashSet::len).max().unwrap_or(0)
}

/// How many series the first layer draws: [`own_series`], and past it each series no layer holds a datum of. That is a
/// measure of the base that holds no value, which is faceted with its null rows and drawn as an
/// empty path.
fn drawn_series(plot: &bound::Plane, datums: &[Datum]) -> usize {
    // A base with no row at all draws no path, though it keeps its legend entry.
    if datums.is_empty() {
        return 0;
    }
    let mut held = vec![false; plot.series().len()];
    for datum in plot.layers().iter().flat_map(|layer| layer.panels.iter().flatten()) {
        held[datum.series] = true;
    }
    // A layer none of whose rows place draws nothing, and the series it claimed is not a base measure with no value.
    for layer in plot.layers().iter().skip(1).filter(|layer| layer.panels.iter().all(Vec::is_empty)) {
        for (series, _) in plot.series().iter().enumerate().filter(|(_, series)| series.display == layer.name) {
            held[series] = true;
        }
    }
    held.iter().rposition(|held| !held).map_or(0, |last| last + 1).max(own_series(datums))
}

/// The series that hold exactly one defined datum.
fn lone_series(datums: &[Datum]) -> HashSet<usize> {
    let mut defined: HashMap<usize, usize> = HashMap::new();
    for datum in datums.iter().filter(|datum| datum.defined) {
        *defined.entry(datum.series).or_default() += 1;
    }
    defined.into_iter().filter(|(_, count)| *count == 1).map(|(series, _)| series).collect()
}

/// The area of the dot under a value label on a line `width` wide: its radius never less than the width, rounded up to a quarter
/// pixel, so a labeled point never reads narrower than its own line.
fn label_dot(size: f64, width: f64) -> f64 {
    ((VegaSymbol::radius(size).max(width) * 4.0).ceil() / 2.0).powi(2)
}

/// The area of the dot `series` draws for a point of area `point`: on a line that draws dots at its labels alone, `label_dot` by the
/// series' own line width. The dot, its halo and its label's clearance all read this.
fn series_dot(plot: &bound::Plane, slots: &[usize], metrics: Metrics, series: usize, point: f64) -> f64 {
    if !metrics.labeled_only {
        return point;
    }
    label_dot(point, slots.get(series).map_or(metrics.stroke, |slot| ink_width(&plot.line_palette()[*slot])))
}

/// The width a line reads at: a cased style's casing less its canvas inlay, else its stroke.
fn ink_width(style: &board_model::palette::LineStyle) -> f64 {
    style.width - style.inline.as_ref().map_or(0.0, |inline| inline.width)
}

/// The area of the point a datum draws: a rule's size, else the lone dot of a one-point series, else the density's point; 0 draws none.
fn drawn_point(patch: Option<f64>, lone: bool, metrics: Metrics) -> Option<f64> {
    patch.or_else(|| lone.then_some(LONE_POINT_AREA)).or(metrics.point).filter(|size| *size > 0.0)
}

/// What the cell's width and the data's density make of a line chart's marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// The line's stroke width (`adaptive_stroke`).
    pub stroke: f64,
    /// The widest the line's ink reaches: the stroke, or a line palette's widest style (`line_stroke_w`), which the fit reserves.
    pub reach: f64,
    /// The area of each point; `None` once the points would bead into a caterpillar.
    pub point: Option<f64>,
    /// The pixels the x range keeps off each plot edge: a point's radius and two, so the gap holds
    /// whether or not the points draw (`x_edge_pad`), and nothing where a drawn line stands on that end ([`Self::seated`]).
    pub pad: EdgePad,
    /// The room each seated end gave up (`Env::x_spill`): its marks hang that much further past the plot into free space,
    /// unreserved, so no margin grows for them. Zero off a seated end.
    pub spill: EdgePad,
    /// The area of the biggest point a datum can draw: the base's, or a `style.conditional` rule's size, matched or not
    /// (`point_size_ceiling`). The fit reserves its reach, and it draws points where the density draws none.
    pub ceiling: Option<f64>,
    /// The width the density was read at: the layers' reach is baked at it, whatever width a fit pass lays the plot out at.
    pub basis: f64,
    /// The line draws points only at its labeled datums (`LineLabels::anchored_only`), each sized by the stroke.
    pub labeled_only: bool,
}

impl Metrics {
    /// The marks of a chart `width` px wide with `distinct_x` distinct x values in its densest
    /// series: `stroke = snap_half(clamp(1 + ln(px per point)))`, points of area
    /// `(1.7 stroke)^2` from 22.5 px per point. An `authored` stroke width pins the stroke and the
    /// points follow it (a pinned width wins over the adaptive one). An `authored_point` area is
    /// the
    /// point's whatever the density, and 0 draws none (`bake_point_companions` leaves a set size alone); the edge pad
    /// clears it where it is positive (`bake_edge_size`).
    pub fn of(width: f64, distinct_x: usize, authored: Option<f64>, authored_point: Option<f64>) -> Result<Self, Diagnostic> {
        let px_per_point = width / distinct_x as f64;
        if !(px_per_point > 0.0 && px_per_point.is_finite()) {
            return Err(diag::err_internal(format!("a line over {distinct_x} x values in a {width} px chart has no density")));
        }
        let adaptive = ((1.0 + px_per_point.ln()).clamp(STROKE_MIN_WIDTH, STROKE_MAX_WIDTH) * 2.0).round() / 2.0;
        let stroke = authored.unwrap_or(adaptive);
        let size = (POINT_DIAMETER_RATIO * stroke).powi(2);
        let (point, edge) = match authored_point {
            Some(point) => ((point > 0.0).then_some(point), if point > 0.0 { point } else { size }),
            None => ((px_per_point >= POINT_MIN_PX_PER_POINT && stroke > 0.0).then_some(size), size),
        };
        Ok(Self { stroke, reach: stroke, point, pad: x_edge_pad(edge).into(), spill: EdgePad::default(), ceiling: point, basis: width, labeled_only: false })
    }

    /// The marks of a line where nothing measures density (`resolve_px_per_point` is 0): the stroke is the authored one or the
    /// fallback, no point is baked beyond an authored size, and the edge pad keeps the size the stroke would give (`bake_edge_size`).
    fn undensed(authored: Option<f64>, authored_point: Option<f64>) -> Self {
        let stroke = authored.unwrap_or(STROKE_FALLBACK_WIDTH);
        let size = (POINT_DIAMETER_RATIO * stroke).powi(2);
        let (point, edge) = match authored_point {
            Some(point) => ((point > 0.0).then_some(point), if point > 0.0 { point } else { size }),
            None => (None, size),
        };
        Self { stroke, reach: stroke, point, pad: x_edge_pad(edge).into(), spill: EdgePad::default(), ceiling: point, basis: 0.0, labeled_only: false }
    }

    /// The metrics of the one line or area layer of `plot` in a chart `width` px wide, by its densest
    /// series. An area draws a point only at an authored size (the recipe bakes none), and the edge
    /// pad keeps
    /// the size an automatic point would take.
    ///
    /// Under `multiples:` the width is a panel's (`facet_panel_width`, which resolve bakes the stroke from) and
    /// the densest series is the densest panel's.
    pub fn of_plot(plot: &bound::Plane, width: f64) -> Result<Self, Diagnostic> {
        Self::of_layer(plot, width, 0)
    }

    /// The density a line's marks are sized by: the most points of any series of the plot's first layer in any panel, since its
    /// layers share its x.
    pub fn densest(plot: &bound::Plane) -> usize {
        plot.layers().first().map_or(0, |layer| layer.panels.iter().map(|datums| densest_series(plot, datums)).max().unwrap_or(0))
    }

    /// The marks of line layer `index` over the density of the plot's first layer: layers share the base's x, and a
    /// layer's own authored width pins its stroke, which its points follow.
    ///
    /// Under `multiples:` the width is a panel's (`facet_panel_width`, which resolve bakes the stroke from) and
    /// the densest series is the densest panel's.
    pub fn of_layer(plot: &bound::Plane, width: f64, index: usize) -> Result<Self, Diagnostic> {
        // A layered line's marks are sized by the base's own density: its layers share the base's x.
        let layer = plot.layers().first().ok_or_else(|| diag::err_internal("line metrics of a plot with no layer"))?;
        let width = match plot.panels() {
            bound::Panels::Single => plot.sized_width(width),
            bound::Panels::Grid(grid) => facet_panel_width(width, grid.cols().map_or(1, <[bind::bound::Key]>::len), grid.mirror(), 0.0),
        };
        let drawn = plot.layers().get(index).ok_or_else(|| diag::err_internal("line metrics of a layer the plot lacks"))?;
        let (style, area) = edge_of(&drawn.mark)?;
        let densest = Self::densest(plot);
        // A facet whose budget leaves no panel width has no density to measure; a lone line is sized at the view width (`Plane::sized_width`).
        // A base with no measurable x has no density either: its marks are sized undensed.
        let undensable = densest == 0 || (plot.panels() != &bound::Panels::Single && width <= 0.0);
        let metrics = if undensable { Self::undensed(style.width, style.point_size) } else { Self::of(width, densest, style.width, style.point_size)? };
        // Labels on anchors size the anchored points by the stroke, whatever the density (`anchored_only`); labels on every
        // point do so only where the density draws none. The edge and the ceiling keep room for the widest line's dot.
        let widest = plot.line_palette().iter().map(|line| line.width).fold(metrics.stroke, f64::max);
        // An area draws no dot under its labels, so its edge keeps the stroke-sized point it reserves, not a floored dot.
        let flanked = area.and_then(|area| area.flank_dot);
        let dotted = flanked.is_some() || (area.is_none() && !matches!(layer.mark, Mark::Areas(_)));
        let metrics = match &style.labels {
            Some(labels) if labels.anchored_only.is_some() && metrics.stroke > 0.0 && !(labels.dense_only && metrics.point.is_some()) => {
                // A flanked area's dots are a line's, sized by a line's stroke, not by the area's edge.
                let stroke = match flanked {
                    Some(dot) if !undensable => Self::of(width, densest, dot.width, None)?.stroke,
                    _ => metrics.stroke,
                };
                let size = (POINT_DIAMETER_RATIO * stroke).powi(2);
                let size = if flanked.is_some() { label_dot(size, metrics.stroke) } else { size };
                Self { point: Some(size), pad: x_edge_pad(if dotted && flanked.is_none() { label_dot(size, widest) } else { size }).into(), labeled_only: true, ..metrics }
            }
            _ => metrics,
        };
        // An area (or a layer over one) takes no density-derived point (its recipe bakes none); an authored size draws one.
        let metrics = if dotted { metrics } else { Self { point: style.point_size.filter(|size| *size > 0.0), ..metrics } };
        let lone = style.point_size.is_none() && layer.panels.iter().any(|datums| !lone_series(datums).is_empty());
        let widest_dot = metrics.labeled_only.then(|| metrics.point.map(|size| label_dot(size, widest))).flatten();
        let metrics = Self { ceiling: [metrics.point, widest_dot, style.point_ceiling, lone.then_some(LONE_POINT_AREA)].into_iter().flatten().reduce(f64::max), ..metrics };
        let metrics = match plot.line_palette().iter().map(|style| style.width).reduce(f64::max) {
            Some(widest) if area.is_none() => Self { reach: widest, ..metrics },
            _ => metrics,
        };
        // A point scale insets nothing: `x_scale_pad` is the authored `scale.padding`, which the walk holds at 0. A
        // plateau stands on its band edges, the plot's own.
        Ok(match plot.x().kind {
            ScaleKind::Point { .. } | ScaleKind::Plateau { .. } => Self { pad: EdgePad::default(), ..metrics },
            ScaleKind::Linear(ref axis) if axis.ordinal => Self { pad: EdgePad::default(), ..metrics },
            // An authored `scale.padding` replaces the edge pad (`authored_x_padding`).
            _ if style.x_padding != 0.0 => Self { pad: style.x_padding.into(), ..metrics },
            _ => metrics,
        })
    }
}

/// Whether the plot is a line or an area over a continuous x with no authored `scale.padding`: the edge pad of a point's
/// radius and two that a drawn line standing on an end replaces with none. A point scale and an ordinal number keep none.
pub fn seatable(plot: &bound::Plane) -> bool {
    let authored = match plot.layers().first().map(|layer| &layer.mark) {
        Some(Mark::Lines(style)) => style.x_padding,
        Some(Mark::Areas(area)) => area.edge.x_padding,
        _ => return false,
    };
    authored == 0.0 && matches!(&plot.x().kind, ScaleKind::Time(_) | ScaleKind::Linear(_)) && !matches!(&plot.x().kind, ScaleKind::Linear(axis) if axis.ordinal)
}

/// The two edges of the plateau on band `slot` of `count` unpadded bands across `width` px, `share` of the band wide: where its datum stands.
fn plateau_edges(count: usize, slot: usize, width: f64, share: f64, padding: f64) -> (f64, f64) {
    let bands = plateau_band(count, width, padding);
    let (lo, hi) = band_step_edges(share);
    (band_edge(&bands, slot, lo), band_edge(&bands, slot, hi))
}

/// The plateau bands of `count` categories across `width` px under an authored `scale.padding` (d3's band padding: the inner gap is
/// capped at one band, the outer one is the padding itself).
fn plateau_band(count: usize, width: f64, padding: f64) -> Band {
    Band::new(count, [0.0, width], padding.min(1.0), padding, 0.5, false)
}

/// Whether band `slot` of `count` has no room for a caption on `side`: the first band on the left, the last on the right.
fn plateau_blocked(count: usize, slot: usize, side: &str) -> bool {
    if side == "left" { slot == 0 } else { slot + 1 == count }
}

/// The base layer of a line plot and the datums of its panel `panel`.
fn panel_of(plot: &bound::Plane, panel: usize) -> Result<(&bound::MarkLayer, &[Datum]), Diagnostic> {
    let layer = plot.layers().first().ok_or_else(|| diag::err_internal("a line painter over a plot with no layer"))?;
    let datums = layer.panels.get(panel).ok_or_else(|| diag::err_internal(format!("no line panel {panel}")))?;
    Ok((layer, datums))
}

/// The line style of a line layer, or the edge of an area layer with the area's own style.
fn edge_of(mark: &Mark) -> Result<(&LineStyle, Option<&bound::AreaStyle>), Diagnostic> {
    match mark {
        Mark::Lines(style) => Ok((style, None)),
        Mark::Areas(area) => Ok((&area.edge, Some(area))),
        other => Err(diag::err_internal(format!("a line painter over a {other:?} layer"))),
    }
}

/// How far a mark of `reach` px passes the plot edge when its datum sits `pad` px inside it (`line/layout.rs`:
/// `x_overhang`). A point scale seats its end datums on the edge (`pad` 0), so the whole reach hangs out.
/// The one copy.
pub fn x_overhang(reach: f64, pad: f64) -> f64 {
    (reach - pad).max(0.0)
}

/// How far a datum's marks reach from it: the main line's full stroke width or the biggest bare point's radius,
/// whichever is wider. A halo is background, never edge room.
fn mark_reach(metrics: Metrics) -> f64 {
    metrics.reach.max(ceiling_reach(metrics))
}

/// The radius of the biggest point a datum can draw; 0 where none can.
pub fn ceiling_reach(metrics: Metrics) -> f64 {
    metrics.ceiling.filter(|ceiling| *ceiling > 0.0).map_or(0.0, VegaSymbol::radius)
}

/// How far line layer `index`'s ink reaches from a datum on a plot `width` across: over a line's own x the base's density sizes
/// its stroke and points, over bars its stroke is its own (`mark_reach`, `STROKE_FALLBACK_WIDTH`).
pub fn layer_reach(plot: &bound::Plane, index: usize, width: f64) -> Result<f64, Diagnostic> {
    let mark = &plot.layers().get(index).ok_or_else(|| diag::err_internal("a reach of a layer the plot lacks"))?.mark;
    let Mark::Lines(style) = mark else { return Err(diag::err_internal("a line reach of a layer that is not a line layer")) };
    if matches!(plot.layers()[0].mark, Mark::Lines(_)) {
        return Ok(mark_reach(Metrics::of_layer(plot, width, index)?));
    }
    Ok(edge_width(style))
}

/// The stroke of a layer's line over bars, where no density sizes it: its own, else the fallback.
pub fn edge_width(style: &LineStyle) -> f64 {
    style.width.unwrap_or(STROKE_FALLBACK_WIDTH)
}

/// Where the shared x scale's range ends seat the ink: a continuous x insets `metrics.pad` from each edge; a point
/// scale's fit seats it on the range's ends, or, padded, at its first and last category.
fn x_ends(context: &Context, scale: &bound::Scale, metrics: Metrics, width: f64) -> Result<(f64, f64), Diagnostic> {
    match &scale.kind {
        ScaleKind::Point { as_band: false, inset, .. } => Ok((*inset, width - inset)),
        ScaleKind::Plateau { domain, padding, .. } => {
            let bands = plateau_band(domain.keys().len(), width, *padding);
            Ok((bands.position(0), bands.position(domain.keys().len().saturating_sub(1)) + bands.bandwidth))
        }
        ScaleKind::Point { domain, .. } => Ok((x_at(context, scale, &Pos::Band(0), 0.0, 0.0, width)?, x_at(context, scale, &Pos::Band(domain.keys().len().saturating_sub(1)), 0.0, 0.0, width)?)),
        _ => Ok((metrics.pad.left, width - metrics.pad.right)),
    }
}

/// The box panel `panel`'s defined datums span on a plot of `size`, in plot coordinates, grown by how far the marks'
/// ink reaches around it: a facet cell's ink (`line/layout.rs`: the `ink.union` of the panel's own extent; a layer's marks are
/// cell ink the same way, `layer` naming it). A seated end's marks hang past it unreserved by its spill ([`Metrics::spill`]). `None` for a panel
/// with no defined datum.
pub fn ink_box(plot: &bound::Plane, (index, panel): (usize, usize), metrics: Metrics, size: Size) -> Result<Option<Bounds>, Diagnostic> {
    let context = plot.context();
    let (layer, datums) = layer_of(plot, index, panel)?;
    let y = &linear(&plot.y()[plot.y_scale(layer, panel)], "y")?.domain;
    // x spans the shared scale's range ends (`geom_datum_x0..x1`); only y is the panel's own.
    let (from, to) = x_ends(context, plot.x(), metrics, size.width)?;
    let mut span: Option<Bounds> = None;
    for datum in datums.iter().filter(|datum| datum.defined) {
        let at_y = tear::down(LineTear::on(plot, plot.y_scale(layer, panel)).as_ref(), y, datum.y1, size.height);
        let point = Bounds::new(from, at_y, to, at_y);
        match span.as_mut() {
            Some(held) => held.union(&point),
            None => span = Some(point),
        }
    }
    let reach = match &layer.mark {
        Mark::Dots(dots) => VegaSymbol::radius(dots.size),
        _ => mark_reach(metrics),
    };
    let spill = metrics.spill;
    Ok(span.map(|span| {
        let grown = span.expand(reach);
        Bounds { x1: span.x1 - x_overhang(reach, spill.left), x2: span.x2 + x_overhang(reach, spill.right), ..grown }
    }))
}

/// How far the marks' ink reaches past the plot's top and bottom: Vega's fit unions the box the datums span, on the
/// plot, grown by the mark's reach (`line/layout.rs`: `mark_span`): the stroke or the point ceiling's ring, an area's edge
/// stroke included. The union is ceiled per side, as `pad_plot` does. A stacked area spans from its baseline to its tallest pile.
pub fn y_ink(plot: &bound::Plane, metrics: Metrics, size: Size) -> Result<Insets, Diagnostic> {
    let (layer, datums) = panel_of(plot, 0)?;
    let reach = mark_reach(metrics);
    let y = &linear(&plot.y()[plot.y_scale(layer, 0)], "y")?.domain;
    let tear = LineTear::on(plot, plot.y_scale(layer, 0));
    let at = |value: f64| tear::down(tear.as_ref(), y, value, size.height).clamp(0.0, size.height);
    let stacked = matches!(&layer.mark, Mark::Areas(area) if area.stacked);
    let ends: Vec<f64> = datums
        .iter()
        .filter(|datum| datum.defined)
        .flat_map(|datum| match datum.pile.filter(|_| stacked) {
            Some((below, end)) => vec![below, end],
            None => vec![datum.y1],
        })
        .collect();
    let (Some(lo), Some(hi)) = (ends.iter().copied().reduce(f64::min), ends.iter().copied().reduce(f64::max)) else { return Ok(Insets::ZERO) };
    let (top, bottom) = (at(hi).min(at(lo)), at(hi).max(at(lo)));
    let bottom = if stacked { size.height } else { bottom };
    Ok(Insets { top: (reach - top).max(0.0).ceil(), bottom: (bottom + reach - size.height).max(0.0).ceil(), ..Insets::ZERO })
}

/// Where each defined datum of panel `panel` stands on a plot of `size`, with the description it announces and its series: what a
/// mirror's invisible rule layer stands on (`mirror_axis.py`).
pub fn datum_places(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size) -> Result<Vec<(f64, f64, String, usize)>, Diagnostic> {
    let context = plot.context();
    let (layer, datums) = panel_of(plot, panel)?;
    let y = &linear(&plot.y()[plot.y_scale(layer, panel)], "y")?.domain;
    let pair = cut_pair(plot, y);
    datums
        .iter()
        .filter(|datum| datum.defined && !is_past(pair, datum))
        .map(|datum| Ok((x_at(context, plot.x(), &datum.x, metrics.pad, super::points::time_inset(plot, metrics.pad), size.width)?, tear::down(LineTear::on(plot, plot.y_scale(layer, panel)).as_ref(), y, datum.y1, size.height), datum.tooltip.text(), datum.series)))
        .collect()
}

/// The base's series in the order their colors' slots place them (`bound::style_ranks`), ahead of the layers', so a series' stroke style
/// never depends on the data. The plane itself lists the series by the value each ends on.
fn in_style_order(plot: &bound::Plane, pool: &mut [(usize, usize)]) {
    let ranks = bound::style_ranks(plot.series().iter().map(|series| series.slot));
    pool.sort_by_key(|&(layer, series)| if layer == 0 { (0, ranks[series]) } else { (1, 0) });
}

/// Whether the base layer's series draw in the line palette: a line's do, an area's edge under line layers does not.
fn styles_base(plot: &bound::Plane) -> bool {
    matches!(plot.layers()[0].mark, Mark::Lines(_))
}

/// A series a stop pin seats takes the style of its step, wrapped past the palette's end, so it draws the same on every chart.
fn seated_styles(plot: &bound::Plane, by_layer: &mut [Vec<usize>]) {
    for (series, drawn) in plot.series().iter().enumerate().filter(|_| styles_base(plot)) {
        if let Some((step, _)) = drawn.rung {
            by_layer[0][series] = step % plot.line_palette().len();
        }
    }
}

/// The slot of the line palette's styles each series of each line layer draws in panel 0, by layer then series: the base's series,
/// then each line layer's, in plain order for a few lines, then sharing between lines that stay apart, over the plot's own pixels
/// (`layer_pool_key`: a layer's series are its own, whatever a base series is called). A base that draws no line
/// (`styles_base`) takes no slot and its entry is empty.
pub fn line_slots(plot: &bound::Plane, metrics: Metrics, size: Size) -> Result<Vec<Vec<usize>>, Diagnostic> {
    // Under `multiples:` the composer chooses one slot per series across every panel, so a series draws the same style in each (`line_slots` of the facet).
    if let bound::Panels::Grid(_) = plot.panels() {
        let panel_count = plot.layers()[0].panels.len();
        // The pool is the base's series, then, panel by panel, each line layer's series as that
        // panel first shows them (each
        // panel's own order, first seen, is joined): a series absent from a panel has no trace
        // there.
        let mut pool: Vec<(usize, usize)> = (0..plot.series().len()).filter(|series| styles_base(plot) && plot.layers()[0].panels.iter().flatten().any(|datum| datum.series == *series)).map(|series| (0, series)).collect();
        for panel in 0..panel_count {
            for (index, marks) in plot.layers().iter().enumerate().skip(1).filter(|(_, marks)| matches!(marks.mark, Mark::Lines(_))) {
                for datum in marks.panels.get(panel).into_iter().flatten() {
                    if !pool.contains(&(index, datum.series)) {
                        pool.push((index, datum.series));
                    }
                }
            }
        }
        in_style_order(plot, &mut pool);
        let mut per_panel: Vec<Vec<crate::plot::line_styles::Trace>> = Vec::with_capacity(panel_count);
        for panel in 0..panel_count {
            let mut traces: std::collections::HashMap<(usize, usize), crate::plot::line_styles::Trace> = std::collections::HashMap::new();
            for (index, marks) in plot.layers().iter().enumerate().filter(|(index, marks)| *index == 0 || matches!(marks.mark, Mark::Lines(_))) {
                let at = layer_line_at(plot, (marks, panel), Some(metrics), size)?;
                for datum in marks.panels.get(panel).into_iter().flatten().filter(|datum| datum.defined) {
                    traces.entry((index, datum.series)).or_default().push(at(datum)?);
                }
            }
            per_panel.push(pool.iter().map(|key| traces.remove(key).unwrap_or_default()).collect());
        }
        let slots = crate::plot::line_styles::assign_slots(&per_panel, plot.line_palette().len());
        let mut by_layer = vec![vec![0; plot.series().len()]; plot.layers().len()];
        for ((layer, series), slot) in pool.into_iter().zip(slots) {
            by_layer[layer][series] = slot;
        }
        seated_styles(plot, &mut by_layer);
        if !styles_base(plot) {
            by_layer[0].clear();
        }
        return Ok(by_layer);
    }
    let mut traces: std::collections::HashMap<(usize, usize), crate::plot::line_styles::Trace> = std::collections::HashMap::new();
    let mut pool: Vec<(usize, usize)> = Vec::new();
    let mut base: Vec<usize> = plot.layers()[0].panels.first().into_iter().flatten().filter(|_| styles_base(plot)).map(|datum| datum.series).collect();
    base.sort_unstable();
    base.dedup();
    pool.extend(base.into_iter().map(|series| (0, series)));
    // A value past the domain keeps the plot's edge, which the lines draw at and the slots read (`layer_line_at`).
    let at = layer_line_at(plot, (&plot.layers()[0], 0), Some(metrics), size)?;
    for datum in plot.layers()[0].panels.first().into_iter().flatten().filter(|datum| datum.defined) {
        traces.entry((0, datum.series)).or_default().push(at(datum)?);
    }
    for (index, marks) in plot.layers().iter().enumerate().skip(1).filter(|(_, marks)| matches!(marks.mark, Mark::Lines(_))) {
        let at = layer_line_at(plot, (marks, 0), Some(metrics), size)?;
        for datum in marks.panels.first().into_iter().flatten() {
            if !pool.contains(&(index, datum.series)) {
                pool.push((index, datum.series));
            }
            if datum.defined {
                traces.entry((index, datum.series)).or_default().push(at(datum)?);
            }
        }
    }
    in_style_order(plot, &mut pool);
    // In one ink the stroke alone tells the lines apart, so none shares a stroke while the palette lasts.
    let slots = if plot.one_ink() && pool.len() <= plot.line_palette().len() {
        (0..pool.len()).collect()
    } else {
        crate::plot::line_styles::assign_slots(&[pool.iter().map(|key| traces.get(key).cloned().unwrap_or_default()).collect()], plot.line_palette().len())
    };
    let mut by_layer = vec![vec![0; plot.series().len()]; plot.layers().len()];
    for ((layer, series), slot) in pool.into_iter().zip(slots) {
        by_layer[layer][series] = slot;
    }
    seated_styles(plot, &mut by_layer);
    if !styles_base(plot) {
        by_layer[0].clear();
    }
    Ok(by_layer)
}

/// How far the line's ink reaches past the plot's left and right edges on a plot of `size`: the main line's
/// full stroke width or the point's edge room, whichever is wider (`mark_reach`), less how far the first and last datum stand inside the edge. A continuous x seats them
/// where the scale does (`metrics.pad` in from the ends, at the middle for one instant, as d3 centers a
/// degenerate domain); a point scale's fit seats them on the edges whatever its categories draw, and a
/// plateau's end datums stand on the edges.
pub fn edge_overhang(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size) -> Result<(f64, f64), Diagnostic> {
    overhang(plot, panel, metrics, size, mark_reach(metrics).max(shared_layer_reach(plot, metrics.basis)?))
}

/// How far the line layers on the shared y scale reach from their datums, where every one of a layer's values stands inside
/// the domain: the spec clips the rest, so only a layer wholly inside widens the plot's fit ink (`line/layout.rs`:
/// `shared_layer_reach`). A facet's panels are laid out by `line/facet.rs`, which holds no such reach.
fn shared_layer_reach(plot: &bound::Plane, width: f64) -> Result<f64, Diagnostic> {
    if plot.panels() != &bound::Panels::Single {
        return Ok(0.0);
    }
    let domain = &linear(&plot.y()[0], "y")?.domain;
    let (lo, hi) = (domain.bounds.extent.lo(), domain.bounds.extent.hi());
    let mut reach = 0.0_f64;
    for (index, layer) in plot.layers().iter().enumerate().skip(1) {
        if !matches!(layer.mark, Mark::Lines(_)) || layer.y_scale >= plot.layer_scales_from() {
            continue;
        }
        if layer.panels.iter().flatten().filter(|datum| datum.defined).all(|datum| (lo.min(hi)..=lo.max(hi)).contains(&datum.y1)) {
            reach = reach.max(layer_reach(plot, index, width)?);
        }
    }
    Ok(reach)
}

/// [`edge_overhang`] of the line's stroke alone, the ink a side legend clears (`legendParams`' `xBounds` takes the line's
/// scope group, whose points are bare marks). A layered plot clips its base line to the plot, so it reaches no further, but for a line
/// layer colored by a field or a number: its paths are scope groups of their own, unclipped (`line/layout.rs`'s `x_bounds`).
pub fn stroke_overhang(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size, left_strip: bool) -> Result<(f64, f64), Diagnostic> {
    let colored_line_layer = plot.layers().iter().skip(1).any(|layer| {
        matches!(layer.mark, Mark::Lines(_)) && (!plot.layer_gradients().is_empty() || layer.panels.iter().flatten().map(|datum| datum.series).collect::<std::collections::BTreeSet<_>>().len() > 1)
    });
    overhang(plot, panel, metrics, size, if plot.layers().len() > 1 && !(left_strip && colored_line_layer) { 0.0 } else { metrics.reach })
}

/// How far a panel's ink on a degenerate time axis reaches past each plot edge, `None` on any other axis. The datum stands
/// at the middle, but the cell ink seats the marks at the range's ends, which a continuous axis
/// with no extent insets
/// by no pad (`geom_datum_x0`, `geom_datum_x1`): the cell's bounds take the full reach on both sides, the plot's own margin none.
pub fn lone_edge_ink(plot: &bound::Plane, metrics: Metrics) -> Option<f64> {
    matches!(&plot.x().kind, ScaleKind::Time(domain) if domain.is_lone()).then(|| mark_reach(metrics))
}

fn overhang(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size, ink: f64) -> Result<(f64, f64), Diagnostic> {
    let context = plot.context();
    let (layer, datums) = panel_of(plot, panel)?;
    if matches!(plot.x().kind, ScaleKind::Point { .. } | ScaleKind::Plateau { .. }) {
        let (first, last) = x_ends(context, plot.x(), metrics, size.width)?;
        // A disconnected plateau stands inside its band by the share it leaves out.
        let inset = match (&plot.x().kind, &layer.mark) {
            (ScaleKind::Plateau { domain, padding, .. }, Mark::Lines(LineStyle { band_step: Some(step), .. })) => (1.0 - step.share) / 2.0 * plateau_band(domain.keys().len(), size.width, *padding).bandwidth,
            _ => 0.0,
        };
        let (mut left, mut right) = (x_overhang(ink, first + inset), x_overhang(ink, size.width - last + inset));
        // A step layer's plateaus reach its band edges, where its stroke adds ink (`boundStroke`).
        if let ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } = &plot.x().kind {
            for (index, layer) in plot.layers().iter().enumerate().skip(1) {
                if let Mark::Lines(LineStyle { band_step: Some(step), .. }) = &layer.mark {
                    let step_inset = (1.0 - step.share) / 2.0 * size.width / domain.keys().len() as f64;
                    let reach = x_overhang(layer_reach(plot, index, size.width)?, step_inset);
                    (left, right) = (left.max(reach), right.max(reach));
                }
            }
        }
        return Ok((left, right));
    }
    // Panels share one x scale: the fit seats the ink at the shared domain's first and last
    // instants (the
    // range's ends, or its middle for one instant), read over every panel's datums, not at the panel's own.
    // A line layer on an x of its own that stands past the base's ends (a number x is placed on the base's scale, past its ends) widens the ink.
    let shared: Vec<&bound::Datum> = if matches!(plot.panels(), bound::Panels::Grid(_)) {
        layer.panels.iter().flatten().collect()
    } else {
        datums.iter().chain(plot.layers().iter().skip(1).filter(|over| matches!(over.mark, Mark::Lines(_))).flat_map(|over| over.panels.iter().flatten()).filter(|datum| datum.defined)).collect()
    };
    let mut ends: Option<(f64, f64)> = None;
    for datum in shared {
        let at = x_at(context, plot.x(), &datum.x, metrics.pad, super::points::time_inset(plot, metrics.pad), size.width)?;
        ends = Some(ends.map_or((at, at), |(first, last)| (first.min(at), last.max(at))));
    }
    let spill = metrics.spill;
    Ok(ends.map_or((0.0, 0.0), |(first, last)| (x_overhang(ink, first + spill.left), x_overhang(ink, size.width - last + spill.right))))
}

/// The datums of the plot's one line or area layer, drawn on a plot of `size` under `metrics`, over a
/// chart painted on `canvas`. [`bound::Plane::new`] holds that every datum names a series and sits
/// where the x scale places it; the plot is on a time x.
pub fn lines(plot: &bound::Plane, panel: usize, metrics: Metrics, chart_id: &str, (canvas, scope): (&str, &str), book: &FontBook, size: Size, reach: annotation::Reach, clip_defined: &mut bool, line_slots: &[Vec<usize>]) -> Result<Painted, Diagnostic> {
    let context = plot.context();
    let (layer, datums) = panel_of(plot, panel)?;
    let (style, area) = edge_of(&layer.mark)?;
    let x_kind = &plot.x().kind;
    let y = &linear(&plot.y()[plot.y_scale(layer, panel)], "y")?.domain;
    // A layered plot's base draws its own series, the layers' come after; a panel's are every series of the plot.
    let own = match plot.panels() {
        bound::Panels::Single => drawn_series(plot, datums),
        bound::Panels::Grid(_) => plot.series().len(),
    };
    let colors: Vec<String> = plot
        .series()
        .iter()
        .take(own)
        .map(|drawn| {
            let ink = drawn.paint.rgba();
            dbt_charts_color::rgb01_to_hex(ink.0, ink.1, ink.2)
        })
        .collect();
    let patterns = crate::plot::patterns::plan(plot, chart_id)?;
    // What each area band drew, by series: its hover target takes the band's fill and ink.
    let mut bands_drawn: Vec<Option<crate::pattern::MarkPaint>> = vec![None; plot.series().len()];
    let px = |value: f64| tear::down(LineTear::on(plot, plot.y_scale(layer, panel)).as_ref(), y, value, size.height);
    // A plateau's datum is the pair of points on its band's two edges (`step_band.apply_step_band` doubles each
    // row); any other datum stands at its x.
    let plateau = matches!(x_kind, ScaleKind::Plateau { .. });
    let disconnected = style.band_step.filter(|step| step.disconnected);
    let share = style.band_step.map_or(1.0, |step| step.share);
    let plateau_span = match (x_kind, disconnected) {
        (ScaleKind::Plateau { domain, padding, .. }, Some(step)) => Some(plateau_band(domain.keys().len(), size.width, *padding).bandwidth * step.share),
        _ => None,
    };
    if plateau && style.curve != d3rs::shape::Curve::StepAfter {
        return Err(diag::err_internal(format!("a plateau line drawn through {:?}, not `StepAfter`", style.curve)));
    }
    let at = |datum: &Datum| -> Result<Vec<(f64, f64)>, Diagnostic> {
        let y = px(datum.y1);
        match (x_kind, &datum.x) {
            (ScaleKind::Plateau { domain, padding, .. }, Pos::Band(slot)) => {
                let (lo, hi) = plateau_edges(domain.keys().len(), *slot, size.width, share, *padding);
                Ok(vec![(lo, y), (hi, y)])
            }
            _ => Ok(vec![(x_at(context, plot.x(), &datum.x, metrics.pad, super::points::time_inset(plot, metrics.pad), size.width)?, y)]),
        }
    };
    let stacked = area.is_some_and(|area| area.stacked);
    let cut_pair = cut_pair(plot, y);
    let past = |datum: &Datum| is_past(cut_pair, datum);
    // Labels on anchors draw the points at the anchored datums alone.
    let keeps_point = |index: usize| !metrics.labeled_only || style.labels.as_ref().and_then(|labels| labels.anchored_only.as_ref()).is_none_or(|kept| kept.contains(&(panel, index)));
    // A rule's size replaces the point's own, and 0 hides it; a rule may draw points a sparse density does not.
    let patch_of = |datum: &Datum| style.patches.get(&(datum.series, datum.row.0));
    let lone = if style.point_size.is_none() { lone_series(datums) } else { HashSet::new() };
    let point_of = |datum: &Datum| drawn_point(patch_of(datum).and_then(|patch| patch.size), lone.contains(&datum.series), metrics);
    let has_points = metrics.ceiling.is_some_and(|ceiling| ceiling > 0.0);
    let dated = matches!(x_kind, ScaleKind::Time(_));
    // Only a continuous x draws a gap at its true width; a point scale spaces its categories evenly, and a plateau
    // breaks only where a band holds no datum.
    let breaks_gaps = !matches!(x_kind, ScaleKind::Point { .. } | ScaleKind::Plateau { .. }) && !style.connect;
    // Each series' defined points, and the path its runs draw: a break is judged against the series' own steps.
    let mut points: Vec<(usize, usize, &Datum, (f64, f64))> = Vec::new();
    // A panel draws the series it holds, in the order its own rows first show them (Vega facets a panel's marks by
    // the color field); one plot draws them in the order bind seated them.
    let order: Vec<usize> = match plot.panels() {
        // An unstacked area on a ladder draws its largest series at the back.
        bound::Panels::Single => crate::plot::patterns::by_size(&patterns, plot).map_or_else(|| (0..own).collect(), |order| order.into_iter().filter(|&series| series < own).collect()),
        bound::Panels::Grid(_) => {
            let mut held: Vec<(usize, usize)> = (0..own).filter_map(|series| datums.iter().filter(|datum| datum.series == series).map(|datum| datum.row.0).min().map(|first| (first, series))).collect();
            held.sort_unstable();
            held.into_iter().map(|(_, series)| series).collect()
        }
    };
    // A held legend view leaves the rows of the series it hides out of the data, so they draw no
    // mark at all.
    let order: Vec<usize> = if plot.view().is_some() { order.into_iter().filter(|&series| datums.iter().any(|datum| datum.series == series && datum.defined)).collect() } else { order };
    let mut paths: Vec<PathData> = Vec::with_capacity(order.len());
    // A pile's halo traces each series' own values, broken where it holds none, not the edges its band is piled to.
    let mut halo_paths: Vec<PathData> = Vec::new();
    let mut all_own_runs: Vec<Vec<Vec<(f64, f64)>>> = Vec::new();
    let mut all_own_datum_runs: Vec<Vec<Vec<&Datum>>> = Vec::new();
    let mut all_runs: Vec<Vec<Vec<(f64, f64)>>> = Vec::with_capacity(order.len());
    // The datums of each drawn run, which a rule's segment style reads: one source of truth for the runs and what they draw.
    let mut all_datum_runs: Vec<Vec<Vec<&Datum>>> = Vec::with_capacity(order.len());
    for &series in &order {
        let first = points.len();
        let mut days: Vec<f64> = Vec::new();
        let mut defined_runs: Vec<Vec<usize>> = Vec::new();
        let mut open = false;
        let mut cells: Vec<Cell> = Vec::new();
        let mut pair_datums: Vec<&Datum> = Vec::new();
        let mut last_band: Option<usize> = None;
        let mut own_runs: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut own_datums: Vec<Vec<&Datum>> = Vec::new();
        let mut own_open = false;
        for (index, datum) in datums.iter().enumerate().filter(|(_, datum)| datum.series == series) {
            if stacked {
                match datum.own {
                    Some(own) => {
                        if !own_open {
                            own_runs.push(Vec::new());
                            own_datums.push(Vec::new());
                            own_open = true;
                        }
                        for (x, _) in at(datum)? {
                            own_runs.last_mut().into_iter().for_each(|run| run.push((x, px(own))));
                            own_datums.last_mut().into_iter().for_each(|run| run.push(datum));
                        }
                    }
                    None => own_open = false,
                }
            }
            // A stack's band runs through the zero wedge imputed where a series holds no value,
            // which no
            // hover announces.
            if !datum.defined && !stacked {
                open = false;
                cells.push(Cell::Null);
                continue;
            }
            // A domain band no row holds is a gap-filled bucket, a null row.
            if let (Pos::Band(slot), ScaleKind::Plateau { domain, .. }) = (&datum.x, x_kind) {
                // A category domain holds only the rows' bands (a `sort:` seats them out of row order): only a calendar one has empty buckets.
                if domain.grain().is_some() && last_band.is_some_and(|last| *slot != last + 1) {
                    cells.push(Cell::Null);
                }
                last_band = Some(*slot);
            }
            let places = at(datum)?;
            // Vega reads a year below 100 as NaN: its point paints, and its line draws nothing through it.
            if matches!(&datum.x, Pos::Time(instant) if instant.nan) {
                open = false;
                cells.push(Cell::Null);
                points.extend(places.into_iter().map(|place| (series, index, datum, place)));
                continue;
            }
            if !open {
                defined_runs.push(Vec::new());
                open = true;
            }
            if let [lo, hi] = places[..] {
                cells.push(Cell::Pair([lo, hi]));
                pair_datums.push(datum);
            }
            for place in places {
                defined_runs.last_mut().into_iter().for_each(|run| run.push(points.len() - first));
                points.push((series, index, datum, place));
            }
            if let Pos::Time(instant) = &datum.x {
                days.push(instant.pos);
            }
        }
        let own = &points[first..];
        let xs: Vec<f64> = own.iter().map(|(_, _, _, (x, _))| *x).collect();
        let (runs, datum_runs): (Vec<Vec<(f64, f64)>>, Vec<Vec<&Datum>>) = if plateau {
            // Each row stands on two vertices of its band's edges, so a run holds its rows' datums twice over.
            let runs = band_step_runs(cells, disconnected.is_some());
            let mut rows = pair_datums.into_iter();
            let datums = runs.iter().map(|run| run.chunks(2).flat_map(|_| rows.next().into_iter().flat_map(|datum| [datum, datum])).collect()).collect();
            (runs, datums)
        } else {
            // A stack's band runs through every column: a gap in x is no break (the cells it leaves
            // are imputed).
            let index_runs = if breaks_gaps && !stacked {
                split_at_large_gaps(defined_runs, |i| i, |i| xs[i], dated.then_some(days.as_slice()), size.width)
            } else {
                defined_runs
            };
            (
                index_runs.iter().map(|run| run.iter().map(|&p| own[p].3).collect()).collect(),
                index_runs.iter().map(|run| run.iter().map(|&p| own[p].2).collect()).collect(),
            )
        };
        all_datum_runs.push(datum_runs);
        paths.push(scene_path(&line_path(&runs, style.curve)));
        all_runs.push(runs);
        if stacked {
            halo_paths.push(scene_path(&line_path(&own_runs, style.curve)));
            all_own_runs.push(own_runs);
            all_own_datum_runs.push(own_datums);
        }
    }
    // Only a datum with a value of its own is announced, drawn as a point or hovered.
    let hovered = || points.iter().filter(|(_, _, datum, _)| datum.defined && !past(datum));
    // A stack's band is one run of `(x, top, bottom)` through every column, in paint order.
    let (bands, band_datums): (Vec<Vec<(f64, f64, f64)>>, Vec<Vec<&Datum>>) = if stacked {
        (0..plot.series().len())
            .map(|series| {
                let held: Vec<_> = points.iter().filter(|(own, ..)| *own == series).collect();
                (held.iter().map(|(_, _, datum, (x, top))| (*x, *top, px(datum.y0))).collect(), held.iter().map(|(_, _, datum, _)| *datum).collect())
            })
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    // Several series each stamp their name on their own ink.
    // A `color:` stamps its series' name on its marks even when it holds one.
    let stamped = match plot.panels() {
        bound::Panels::Single => own,
        bound::Panels::Grid(_) => drawn_series(plot, datums),
    };
    let named = |series: usize| (stamped > 1 || matches!(plot.series()[series].key, bound::SeriesKey::Value(_))).then(|| plot.series()[series].display.clone());
    let keyed = |series: usize, attrs: Attrs| match named(series) {
        Some(name) => attrs.set(SERIES_KEY, name),
        None => attrs,
    };

    // A path's link is its series' first datum's, in x order (`series_href`).
    let series_href = |series: usize| points.iter().find(|(own, ..)| *own == series).and_then(|(_, _, datum, _)| datum.href.as_ref());
    let wrap_series = |series: usize, node: Node| linked(series_href(series), style.link_open, node);
    let cap = style.band_step.map_or(style.cap.as_str(), |step| step.cap.as_str());
    let line = |color: &str, width: f64| stroke_attrs(color, width, cap, style.join.as_str());
    // A series' own dash (`style.dashes`' strokeDash encoding) draws its halo and its line (`line/layout.rs`: `dash_of`); the mark's
    // authored dash is the line's alone. An empty list is a solid line.
    let series_dash = |series: usize| -> Option<String> {
        match &style.dash {
            bound::Dash::PerSeries(lists) => Some(&lists[series]).filter(|lengths| !lengths.is_empty()).map(|lengths| crate::dash::svg_value(lengths, false)),
            bound::Dash::Solid | bound::Dash::Authored(_) => None,
        }
    };
    let dashed = |series: usize, attrs: Attrs| match (&style.dash, series_dash(series)) {
        (_, Some(list)) => attrs.set("stroke-dasharray", list),
        (bound::Dash::Authored(lengths), None) => attrs.set("stroke-dasharray", crate::step_band::dasharray(lengths, plateau_span)),
        _ => attrs,
    };

    // A dash is stretched to the path it strokes, so the line starts and ends on ink; a plateau's is already fitted to it.
    let fitted = |attrs: Attrs, d: &PathData| if plateau { attrs } else { crate::dash::fit_attrs(attrs, d.length(), false) };

    // What a datum's rules set on the line or edge stroke that starts or ends at it.
    let run_line_style = |datum: &Datum| match patch_of(datum) {
        Some(patch) => segments::LineStyle { color: patch.line_color.clone(), width: patch.line_width, dasharray: patch.line_dash.as_deref().map(|lengths| crate::dash::svg_value(lengths, false)) },
        None => segments::LineStyle::default(),
    };
    // What a datum's rules set on the fill of the area that starts or ends at it.
    let run_area_style = |datum: &Datum| match patch_of(datum) {
        Some(patch) => segments::AreaStyle { color: patch.area_color.clone(), opacity: patch.area_opacity },
        None => segments::AreaStyle::default(),
    };
    // A pile's halo traces each series' own values, which no run of the band's own edges shares.
    let (traced_runs, traced_datums, whole_paths) = if stacked { (&all_own_runs, &all_own_datum_runs, &halo_paths) } else { (&all_runs, &all_datum_runs, &paths) };
    // A rule restyles the segment between two matching points: the line or the fill of `position`'s series as paths of one style each,
    // or `None` where no segment is restyled and the series draws whole.
    let line_spans = |position: usize| {
        // A held view's hidden series has no row left, so it is drawn no group at all.
        if plot.view().is_some() && traced_runs[position].is_empty() {
            return Ok::<_, Diagnostic>(Vec::new());
        }
        let lone = |run: &[(f64, f64)]| scene_path(&line_path(std::slice::from_ref(&run.to_vec()), style.curve));
        let cut = |run: &[(f64, f64)]| {
            let cut = line_segments(run, style.curve)?;
            Ok(Box::new(move |from, to| Ok(scene_path(&cut.path(from, to)?))) as Cut)
        };
        let drawn = cut_spans(&traced_runs[position], &traced_datums[position], run_line_style, lone, cut)?;
        Ok::<_, Diagnostic>(drawn.unwrap_or_else(|| vec![(whole_paths[position].clone(), series_href(order[position]), segments::LineStyle::default())]))
    };
    let spans: Vec<Vec<(PathData, Option<&bound::Href>, segments::LineStyle)>> = (0..order.len()).map(line_spans).collect::<Result<_, _>>()?;

    let mut marks = Vec::new();
    // An area keeps its tints under the whole stack, then paints the backdrop, the halo and the fill.
    let maps = annotation_maps(plot, panel, metrics, size, reach, (book, chart_id, canvas, scope))?;
    let floor = area
        .map(|_| {
            let (lo, hi) = crate::plot::value_axis::direction(y);
            let (lo, hi) = (lo.min(hi), lo.max(hi));
            let log = y.scale.is_log();
            let dropped = y.zero == bound::Zero::Pinned(false) && y.authored.is_none();
            areas::floor_y(lo, hi, log, dropped, pixel(y, 0.0, size.height, 0.0), size.height)
        });
    // Crossing areas draw their smaller step when the thinnest is small by the bars' rule: its tallest column, as a bar's
    // thickness. A series of nulls draws no area, so it is not the thinnest.
    if let Some(floor) = floor.filter(|_| crate::plot::patterns::crosses(&patterns, plot)) {
        let tallest = |runs: &[Vec<(f64, f64)>]| runs.iter().flatten().map(|&(_, y)| (floor - y).abs()).fold(0.0, f64::max);
        patterns.fit_tiles(all_runs.iter().filter(|runs| !runs.is_empty()).map(|runs| tallest(runs)).fold(f64::INFINITY, f64::min));
    }
    let paints = crate::plot::patterns::series_paints(&patterns, plot)?;
    let paints = if area.is_some() { crate::plot::patterns::hollowed(paints, &patterns, plot, canvas)? } else { paints };
    // The lines are drawn after the tints, so a halftone reads their runs: the widest stroke along every segment.
    let inked = || -> Vec<annotation::DataMark> {
        let width = plot.line_palette().iter().map(|style| style.width).fold(metrics.stroke, f64::max);
        all_runs.iter().flatten().flat_map(|run| run.windows(2).map(|pair| annotation::DataMark::Line { points: pair.to_vec(), width })).collect()
    };
    // The tints draw here but seat their text against every mark, so they are built once the marks are.
    let mut tints_at = area.and(maps.as_ref()).map(|_| marks.len());
    let runs_of = |series: usize| -> &[Vec<(f64, f64)>] { &all_runs[series] };
    // A line palette hands each series a stroke style by slot: plain order for a few lines, then sharing between lines that stay apart.
    let palette: Vec<crate::plot::line_styles::PaletteLineStyle> = plot.line_palette().iter().map(Into::into).collect();
    let slots: &[usize] = line_slots.first().map_or(&[], Vec::as_slice);
    let mut base_ink_from = marks.len();
    if let (Some(area), Some(floor)) = (area, floor) {
        if area.backdrop && !stacked {
            for (position, &series) in order.iter().enumerate() {
                marks.push(areas::backdrop(runs_of(position), floor, style.curve, canvas, |path| wrap_series(series, path)));
            }
        }
    }
    let mut backdrop_end = marks.len();
    let dot = |series: usize, point: f64| series_dot(plot, slots, metrics, series, point);
    if style.halo_pad != 0.0 && metrics.stroke != 0.0 {
        // The halo is solid under any dash.
        for (position, series_spans) in spans.iter().enumerate() {
            for (d, href, run) in series_spans {
                let own = slots.get(order[position]).map_or(metrics.stroke, |slot| palette[*slot].width);
                let width = run.width.unwrap_or(own);
                let halo = line(canvas, width + style.halo_pad);
                marks.push(connected_group("line", "layer_1_marks", vec![linked(*href, style.link_open, Node::path(Role::Chrome, d.clone(), halo))]));
            }
        }
        if has_points && area.is_none() {
            let ring = Attrs::new().set("fill", canvas);
            let halos = hovered()
                .filter(|(_, index, _, _)| keeps_point(*index))
                .filter_map(|(series, _, datum, at)| point_of(datum).map(|point| (datum, dot(*series, point), at)))
                .map(|(datum, point, (x, y))| {
                    let halo = symbol(patch_of(datum).and_then(|patch| patch.shape.as_deref()), Role::Chrome, halo_area(point, style.halo_pad), ring.clone())?;
                    Ok(linked(datum.href.as_ref(), style.link_open, halo.translate(*x, *y)))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            marks.push(hidden_mark_group("symbol", "layer_1_marks", halos));
        }
    }
    // A line's tints sit above all of the halo and below the rules and the main line (`line/layout.rs`).
    if area.is_none() && maps.is_some() {
        tints_at = Some(marks.len());
    }
    // A fill between series lies over the halo and under the main lines, as an area's fill does.
    if let Some(fill_between) = &style.fill_between {
        // The base's series: a layer's come after them and shade nothing.
        let base_series = plot.series().iter().filter(|series| !matches!(series.key, bind::bound::SeriesKey::Layer(_))).count();
        if base_series != 2 {
            return Err(diag::err_fill_between_needs_two_series(chart_id, base_series));
        }
        // A panel (or a held legend view) that holds one of the two has no pair to shade.
        if order.len() == 2 {
            let (first, second) = crate::plot::fill_between::inks(fill_between, (&colors[order[0]], &colors[order[1]]), canvas)?;
            let runs = crate::plot::fill_between::paired(&crate::plot::fill_between::drawn(&paths[0], chart_id)?, &crate::plot::fill_between::drawn(&paths[1], chart_id)?);
            marks.push(crate::plot::fill_between::fill(&runs, (&first, &second), fill_between.opacity));
        }
    }
    if let (Some(area), Some(floor)) = (area, floor) {
        if stacked {
            // Each band is a fill with no outline; a seam runs along its top, drawn once every fill is down so the band above covers none of it,
            // in a clip of the bands' own extent so it ends square and flush with their edges.
            let (cap, join) = (style.cap.as_str(), style.join.as_str());
            let stroke = ink_of(&style.ink, "");
            let mut nodes: Vec<Node> = Vec::with_capacity(colors.len());
            let mut seams: Vec<Node> = Vec::new();
            // The patterned bands' outlines draw over every fill once all are laid down.
            let mut band_rules: Vec<areas::BandRule> = Vec::new();
            for series in 0..colors.len() {
                // A series a held legend view hides holds no datum.
                if bands[series].is_empty() {
                    continue;
                }
                let role = Role::Mark {
                    layer: 0,
                    series: named(series),
                    datum: None,
                };
                let d = scene_path(&stacked_area_path(std::slice::from_ref(&bands[series]), style.curve));
                // A band's thickness is its thickest column, which decides whether its tile or a flat tint draws.
                let thickest = bands[series].iter().map(|&(_, top, bottom)| (bottom - top).abs()).fold(0.0, f64::max);
                let mark = paints[series].for_mark(thickest, &stroke, metrics.stroke);
                // A rule that restyles the band cuts its fills apart, and its seam runs whole so no separator crosses the band where two fills
                // meet; a restyled stretch of the seam is stroked in its own style instead.
                let band = &bands[series];
                let fills = cut_spans(
                    std::slice::from_ref(band),
                    std::slice::from_ref(&band_datums[series]),
                    run_area_style,
                    |run| scene_path(&stacked_area_path(std::slice::from_ref(&run.to_vec()), style.curve)),
                    |run| {
                        let cut = area_segments(run, style.curve)?;
                        Ok(Box::new(move |from, to| Ok(scene_path(&cut.path(from, to)?))) as Cut)
                    },
                )?;
                let edges: Vec<(usize, usize, segments::LineStyle)> = if band.len() > 1 {
                    segments::style_runs(&segments::segment_styles(&band_datums[series].iter().map(|datum| run_line_style(datum)).collect::<Vec<_>>())).into_iter().filter(|(_, _, run)| *run != segments::LineStyle::default()).collect()
                } else {
                    Vec::new()
                };
                if fills.is_some() || !edges.is_empty() {
                    let fills = fills.unwrap_or_else(|| vec![(d.clone(), band_datums[series][0].href.as_ref(), segments::AreaStyle::default())]);
                    let group: Vec<Node> = fills
                        .into_iter()
                        .map(|(piece, href, run)| {
                            let (color, ink) = run_fill(&patterns, plot, series, (&mark, thickest, (&stroke, metrics.stroke)), run.color.as_deref())?;
                            let fill = areas::fill_attrs(&color, run.opacity.unwrap_or(area.opacity), ink.as_deref());
                            Ok(linked(href, style.link_open, Node::path(role.clone(), piece, keyed(series, fill))))
                        })
                        .collect::<Result<_, Diagnostic>>()?;
                    let mut restyled = vec![false; band.len().saturating_sub(1)];
                    for &(from, to, _) in &edges {
                        restyled[from..to].fill(true);
                    }
                    let top: Vec<(f64, f64)> = band.iter().map(|&(x, top, _)| (x, top)).collect();
                    let top_cut = line_segments(&top, style.curve).map_err(cut_error)?;
                    let mut plain = Vec::new();
                    for (k, _) in restyled.iter().enumerate().filter(|(_, restyled)| !**restyled) {
                        match plain.last_mut() {
                            Some((_, to)) if *to == k => *to = k + 1,
                            _ => plain.push((k, k + 1)),
                        }
                    }
                    for (from, to) in plain {
                        seams.push(Node::path(role.clone(), scene_path(&top_cut.path(from, to).map_err(cut_error)?), keyed(series, stroke_attrs(&mark.stroke, mark.stroke_w, cap, join))));
                    }
                    for (from, to, run) in edges {
                        let edge = stroke_attrs(run.color.as_deref().unwrap_or(&mark.stroke), run.width.unwrap_or(mark.stroke_w), cap, join);
                        let cut = scene_path(&top_cut.path(from, to).map_err(cut_error)?);
                        let edge = keyed(series, match run.dasharray {
                            Some(list) => fitted(edge.set("stroke-dasharray", list), &cut),
                            None => edge,
                        });
                        seams.push(linked(band_datums[series][from].href.as_ref(), style.link_open, Node::path(role.clone(), cut, edge)));
                    }
                    marks.push(connected_group("area", areas::FILL_LAYER, group));
                    bands_drawn[series] = Some(mark);
                    continue;
                }
                let fill = areas::fill_attrs(&mark.fill, area.opacity, mark.ink.as_deref());
                // A patterned band draws fill-only; its outline joins `band_rules`.
                let path = match &mark.ink {
                    Some(_) => {
                        let (ink, width) = mark.seam();
                        let (tops, bottoms): (Vec<(f64, f64)>, Vec<(f64, f64)>) = bands[series].iter().map(|&(x, top, bottom)| ((x, top), (x, bottom))).unzip();
                        band_rules.push(areas::BandRule { tops, bottoms, ink_heavy: mark.ink_heavy, ink: ink.to_string(), width });
                        Node::path(role, d, keyed(series, fill))
                    }
                    None => {
                        let top: Vec<(f64, f64)> = bands[series].iter().map(|&(x, top, _)| (x, top)).collect();
                        seams.push(Node::path(role.clone(), scene_path(&line_path(&[top], style.curve)), keyed(series, stroke_attrs(&mark.stroke, mark.stroke_w, cap, join))));
                        Node::path(role, d, keyed(series, fill))
                    }
                };
                // A linked band links to its series' first datum, in x order, as its fill pieces do.
                nodes.push(connected_group("area", areas::FILL_LAYER, vec![linked(band_datums[series][0].href.as_ref(), style.link_open, path)]));
                bands_drawn[series] = Some(mark);
            }
            // A patterned band's outline (`band_rules`) already runs along its bottom.
            let lower = if bands_drawn.iter().flatten().any(|mark| mark.ink.is_some()) { None } else { areas::lower_edge(&bands, floor)? };
            if let Some(edge) = &lower {
                seams.push(Node::path(Role::Chrome, scene_path(&line_path(std::slice::from_ref(edge), style.curve)), stroke_attrs(&stroke, metrics.stroke, cap, join)));
            }
            let extent = bands.iter().filter_map(|band| Some((band.first()?.0, band.last()?.0))).fold((f64::INFINITY, f64::NEG_INFINITY), |(left, right), (first, last)| (left.min(first), right.max(last)));
            let clip = (!seams.is_empty()).then(|| areas::seam_clip(scope, panel, extent, size.height, metrics.stroke));
            if let Some((def, url)) = &clip {
                marks.push(def.clone());
                let mut group = connected_group("area", areas::SEAM_LAYER, seams);
                group.attrs = std::mem::take(&mut group.attrs).set("clip-path", url);
                nodes.push(group);
            }
            nodes.extend(areas::band_rules_nodes(&band_rules, canvas, style.curve, cap, join).map_err(cut_error)?);
            if areas::edge_is_halo(&stroke, canvas, metrics.stroke) && bands_drawn.iter().flatten().all(|mark| mark.ink.is_none()) {
                let knocked = areas::knock_out_envelope(
                    nodes,
                    &bands.iter().map(|band| band.iter().map(|&(x, top, _)| (x, top)).collect()).chain(lower).collect::<Vec<_>>(),
                    style.curve,
                    canvas,
                    scope,
                    (size.width, size.height),
                    (cap, join),
                    metrics.stroke,
                );
                tints_at = tints_at.map(|at| at + knocked.undercoat.len());
                let undercoat = knocked.undercoat.into_iter().map(|mut node| {
                    if let Some((_, url)) = &clip {
                        node.attrs = std::mem::take(&mut node.attrs).set("clip-path", url);
                    }
                    node
                });
                marks.splice(0..0, undercoat);
                marks.extend(knocked.marks);
            } else {
                marks.extend(nodes);
            }
        } else {
            for (position, &series) in order.iter().enumerate() {
                let role = Role::Mark { layer: 0, series: named(series), datum: None };
                let thickest = runs_of(position).iter().flatten().map(|&(_, y)| (floor - y).abs()).fold(0.0, f64::max);
                let mark = paints[series].for_mark(thickest, "none", 0.0);
                let drawn = cut_spans(
                    runs_of(position),
                    &all_datum_runs[position],
                    run_area_style,
                    |run| scene_path(&area_path(std::slice::from_ref(&run.to_vec()), floor, style.curve)),
                    |run| {
                        let triples: Vec<(f64, f64, f64)> = run.iter().map(|&(x, y)| (x, y, floor)).collect();
                        let cut = area_segments(&triples, style.curve)?;
                        Ok(Box::new(move |from, to| Ok(scene_path(&cut.path(from, to)?))) as Cut)
                    },
                )?;
                let drawn = drawn.unwrap_or_else(|| vec![(scene_path(&area_path(runs_of(position), floor, style.curve)), series_href(series), segments::AreaStyle::default())]);
                for (d, href, run) in drawn {
                    let (color, ink) = run_fill(&patterns, plot, series, (&mark, thickest, ("none", 0.0)), run.color.as_deref())?;
                    let fill = areas::fill_attrs(&color, run.opacity.unwrap_or(area.opacity), ink.as_deref());
                    let fill = match &ink {
                        Some(outline) => fill.set("stroke", outline.as_str()).num("stroke-width", mark.stroke_w),
                        None => fill,
                    };
                    let path = linked(href, style.link_open, Node::path(role.clone(), d, keyed(series, fill)));
                    marks.push(connected_group("area", areas::FILL_LAYER, vec![path]));
                }
                bands_drawn[series] = Some(mark);
            }
        }
    }
    // The rules lie over an area's fills and a line's halo, which never erases axis ink; an area's lie over its edge too
    // when the edge is the canvas's separator.
    let rules_at = marks.len();
    // Each series paints as one unit, its line then its dots, in series order: a later series lies wholly over an earlier one.
    let mut units: Vec<(Vec<Node>, Option<Node>)> = order.iter().map(|_| (Vec::new(), None)).collect();
    // A band's perimeter already outlines it: no edge line draws over a stack.
    for ((&series, series_spans), (edges, _)) in order.iter().zip(spans).zip(&mut units).filter(|_| !stacked) {
        for (d, href, run) in series_spans {
            let role = Role::Mark { layer: 0, series: named(series), datum: None };
            let ink = run.color.unwrap_or_else(|| ink_of(&style.ink, &colors[series]));
            // A gray series draws the one light-ink line whatever its slot; a rule's own dash still outranks it.
            if plot.series()[series].gray && run.dasharray.is_none() {
                let attrs = keyed(series, crate::dash::light_ink(&ink, style.join.as_str()));
                marks.push(connected_group("line", "layer_3_marks", vec![linked(href, style.link_open, Node::path(role, d, attrs))]));
                continue;
            }
            if let Some(slot) = slots.get(series) {
                // The palette's style draws the ink and an inline of the canvas over it; a rule's dash and the mark's authored one outrank its own.
                let authored = run.dasharray.clone().or_else(|| match &style.dash {
                    bound::Dash::Authored(lengths) => Some(crate::dash::svg_value(lengths, false)),
                    bound::Dash::Solid | bound::Dash::PerSeries(_) => None,
                });
                let authored = authored.map(|list| crate::dash::fit_pattern(&list, d.length(), false));
                let attrs = keyed(series, palette[*slot].ink(&ink, style.join.as_str(), run.width, authored));
                let inline = palette[*slot].inline(canvas, style.join.as_str());
                let mut group = vec![linked(href, style.link_open, Node::path(role, d.clone(), attrs))];
                group.extend(inline.map(|attrs| Node::path(Role::Chrome, d, attrs)));
                edges.push(connected_group("line", "layer_3_marks", group));
                continue;
            }
            let attrs = line(&ink, run.width.unwrap_or(metrics.stroke));
            // A span's own dash comes after the series' key.
            let attrs = match run.dasharray {
                Some(list) => keyed(series, attrs).set("stroke-dasharray", list),
                None => keyed(series, dashed(series, attrs)),
            };
            let attrs = fitted(attrs, &d);
            edges.push(connected_group("line", "layer_3_marks", vec![linked(href, style.link_open, Node::path(role, d, attrs))]));
        }
    }
    // The edge is a separator when it is stroked in the canvas (`edge_is_separator`: the resolved ink equals the canvas, case aside).
    let separator = area.is_some()
        && !stacked
        && match &style.ink {
            EdgeInk::Fixed(ink) => ink.eq_ignore_ascii_case(canvas),
            EdgeInk::Series => false,
        };

    if has_points {
        let mut circles: Vec<Vec<Node>> = order.iter().map(|_| Vec::new()).collect();
        for (series, halo, dot) in hovered()
            .filter(|(_, index, _, _)| keeps_point(*index))
            .filter_map(|(series, index, datum, at)| point_of(datum).map(|point| (series, index, datum, dot(*series, point), at)))
            .map(|(series, index, datum, point, (x, y))| {
                let patch = patch_of(datum);
                let ink = patch.and_then(|patch| patch.color.as_deref()).or(style.point_color.as_deref()).unwrap_or(colors[*series].as_str());
                // A hollow point is a ring in its ink around its fill, else the canvas; a gray series' point is the light ring unless a rule decides or its own style hollows it.
                let (paint, point) = match patch.and_then(|patch| patch.filled).or(style.ring.is_some().then_some(false)) {
                    None if plot.series()[*series].gray => {
                        let ((interior, width), radius) = crate::plot::points::light_point(canvas);
                        (Attrs::new().set("fill", interior).set("stroke", ink).num("stroke-width", width), (2.0 * radius).powi(2))
                    }
                    Some(true) | None => (Attrs::new().set("fill", ink), point),
                    Some(false) => (Attrs::new().set("fill", patch.and_then(|patch| patch.fill.as_deref()).or(style.ring.as_deref()).unwrap_or(canvas)).set("stroke", ink).num("stroke-width", patch.and_then(|patch| patch.stroke_width).or(style.point_stroke_width).unwrap_or(HOLLOW_POINT_STROKE_W)), point),
                };
                let opacity = patch.and_then(|patch| patch.opacity).or(style.point_opacity);
                let attrs = keyed(*series, paint);
                let attrs = if opacity.is_none() { attrs.num("opacity", 1.0) } else { attrs };
                // A dot a dropped label can take away leaves its datum's description to the hover target, which stays.
                let attrs = if metrics.labeled_only { attrs } else { described(&datum.tooltip.text(), attrs)? };
                let attrs = match opacity {
                    Some(opacity) => attrs.num("opacity", opacity),
                    None => attrs,
                };
                let role = Role::Mark { layer: 0, series: named(*series), datum: Some(*index) };
                let halo = area.and_then(|area| area.flank_dot).map(|dot| symbol(patch.and_then(|patch| patch.shape.as_deref()), Role::Chrome, halo_area(point, dot.halo_pad), Attrs::new().set("fill", canvas))).transpose()?.map(|halo| halo.translate(*x, *y));
                Ok((*series, halo, linked(datum.href.as_ref(), style.link_open, symbol(patch.and_then(|patch| patch.shape.as_deref()), role, point, attrs)?.translate(*x, *y))))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
        {
            let held = &mut circles[order.iter().position(|&own| own == series).unwrap_or_else(|| unreachable!("a point's series is drawn"))];
            held.extend(halo);
            held.push(dot);
        }
        for ((_, dots), circles) in units.iter_mut().zip(circles).filter(|(_, circles)| !circles.is_empty()) {
            *dots = Some(if metrics.labeled_only { hidden_mark_group("symbol", "layer_3_marks", circles) } else { mark_group("symbol", "layer_3_marks", circles).map_err(diag::err_internal)? });
        }
    }
    // An edge stroked in the canvas separates the fills: the rules lie over every edge and under every dot.
    let mut rules_at = if separator {
        let (edges, dots): (Vec<_>, Vec<_>) = units.into_iter().unzip();
        marks.extend(edges.into_iter().flatten());
        let at = marks.len();
        marks.extend(dots.into_iter().flatten());
        at
    } else {
        marks.extend(units.into_iter().flat_map(|(edges, dots)| edges.into_iter().chain(dots)));
        rules_at
    };
    // A drawn point already announces its datum; with none, one an anchor filter withholds, or a dot a dropped label can take
    // away, the hover target does.
    marks.extend(hover_targets(
        hovered().map(|(series, index, datum, at)| {
            // A patterned band is hovered as the band it is: its target takes the band's fill and ink.
            let band = bands_drawn[*series].as_ref().filter(|mark| mark.ink.is_some());
            (datum.tooltip.text(), band.map_or(colors[*series].as_str(), |mark| mark.fill.as_str()), band.and_then(|mark| mark.ink.as_deref()), *at, datum.href.as_ref(), point_of(datum).is_none() || !keeps_point(*index) || metrics.labeled_only)
        }),
        has_points,
        style.link_open,
    )?);
    if let (Some(at), Some(maps)) = (tints_at, &maps) {
        let tints = annotation::background(context, maps, plot.annotations(panel), annotation::DataMark::plot_marks(&marks), inked())?;
        let drawn = tints.len();
        marks.splice(at..at, tints);
        rules_at += drawn;
        if area.is_some() {
            base_ink_from += drawn;
            backdrop_end += drawn;
        }
    }
    let foreground = match &maps {
        Some(maps) => annotation::foreground(context, maps, plot.annotations(panel), annotation::DataMark::plot_marks(&marks))?,
        None => Vec::new(),
    };
    // An unstacked area's labels read over its fill: with no authored color they take the series ink or the canvas, whichever holds more contrast there.
    let over = area.filter(|area| !area.stacked).map(|_| canvas);
    let late = late_labels(plot, panel, metrics, size, (book, chart_id), slots)?.map(|late| late.over_fills(over).opening(style.link_open));
    // A series cut at a pinned domain keeps its true vertices; the plot's clip trims the ink. Only the series ink clips:
    // the rules run past the plot on purpose, and annotations are not data.
    if datums.iter().any(past) {
        let id = crate::knockout::plot_clip_id(scope, 0);
        let url = format!("url(#{id})");
        for (at, node) in marks.iter_mut().enumerate().skip(base_ink_from) {
            if at >= backdrop_end && !is_series_ink(node) {
                continue;
            }
            let [wrapped] = crate::knockout::clip(vec![std::mem::replace(node, Node::group(Role::Chrome, Attrs::new(), Vec::new()))], &url).try_into().unwrap_or_else(|_| unreachable!("one node clips to one node"));
            *node = wrapped;
        }
        *clip_defined = true;
        marks.insert(base_ink_from, crate::knockout::plot_clip(&id, (size.width, size.height)));
        if rules_at >= base_ink_from {
            rules_at += 1;
        }
    }
    let names = match plot.names_in_plot().filter(|_| area.is_none_or(|area| area.stacked)) {
        Some(in_plot) => {
            let font = &in_plot.font;
            let series = order
                .iter()
                .zip(&all_runs)
                .map(|(&index, runs)| {
                    let drawn = &plot.series()[index];
                    let prefer_x = match (&maps, plot.overlay_x(&drawn.display)) {
                        (Some(maps), Some(x)) => annotation::overlay_x_at(maps, x)?,
                        _ => None,
                    };
                    let (r, g, b, _) = drawn.ink;
                    let ink = dbt_charts_color::rgb01_to_hex(r, g, b);
                    let recede = crate::plot::bars::series_recede(plot, &drawn.display);
                    Ok(match area {
                        Some(area) => crate::plot::in_plot_names::Named {
                            text: drawn.display.clone(),
                            ink,
                            geometry: crate::plot::series_names::Geometry::Band(crate::plot::series_names::band_of(std::slice::from_ref(&bands[index]))),
                            prefer_x,
                            band: Some(crate::plot::series_names::BandFill {
                                on: paints[index].for_mark(bands[index].iter().map(|&(_, top, bottom)| (bottom - top).abs()).fold(0.0, f64::max), "none", 0.0).label_on,
                                paint: paints[index].clone().into_color(),
                                opacity: area.opacity,
                            }),
                            recede,
                        },
                        None => crate::plot::in_plot_names::Named { text: drawn.display.clone(), ink, geometry: crate::plot::series_names::Geometry::Line(runs.clone()), prefer_x, band: None, recede },
                    })
                })
                .collect::<Result<_, Diagnostic>>()?;
            let annotations = match &maps {
                Some(maps) => annotation::baked_name_obstacles(context, maps, plot.annotations(panel))?,
                None => Vec::new(),
            };
            let face = (font.font.family.as_ref().to_string(), font.font.size, bind::table::css_weight(&font.font.weight), if font.font.style == board_model::style::font::FontSlant::Normal { "normal" } else { "italic" });
            Some(crate::plot::in_plot_names::Names::of(series, face, annotations, (size.width, size.height), (canvas, &in_plot.neutral), !matches!(style.curve, d3rs::shape::Curve::Step | d3rs::shape::Curve::StepBefore | d3rs::shape::Curve::StepAfter | d3rs::shape::Curve::Basis), plot.keyed(), (plot.direct_placement() == bound::DirectPlacement::Overlay).then_some(chart_id), book)?.pressed(plot.legends().first().and_then(|legend| legend.toggle.as_ref()).map(crate::legend_view::LegendView::of_toggle)))
        }
        None => None,
    };
    let early_ends = plot.naming().rail.as_ref().filter(|rail| !rail.early.is_empty()).map(|rail| early_ends_of(plot, panel, rail, metrics, size, (chart_id, canvas))).transpose()?;
    Ok(Painted { marks, y_first: true, rules_at, nested_rules: Vec::new(), labels: Vec::new(), late, names, early_ends, diagnostics: Vec::new(), foreground, defs: patterns.finish(plot.panels() == &bound::Panels::Single)?, line_slots: line_slots.to_vec() })
}

/// The authored pairs a base series is cut at: a y domain's (a pile at its tops, `y1`), and a continuous x domain's.
#[derive(Clone, Copy)]
struct CutPairs {
    y: Option<(f64, f64)>,
    x: Option<(f64, f64)>,
}

fn cut_pair(plot: &bound::Plane, y: &bound::ValueDomain) -> CutPairs {
    let x = match &plot.x().kind {
        ScaleKind::Time(domain) => domain.pinned,
        ScaleKind::Linear(axis) => axis.domain.authored.map(|_| (axis.domain.bounds.extent.lo(), axis.domain.bounds.extent.hi())),
        _ => None,
    };
    CutPairs { y: y.authored.is_some().then(|| (y.bounds.extent.lo(), y.bounds.extent.hi())), x: x.map(|(a, b)| (a.min(b), a.max(b))) }
}

/// A defined datum whose value or x lies outside the cut: its line is cut at the plot clip and nothing else of it draws.
fn is_past(cut: CutPairs, datum: &Datum) -> bool {
    let x = match &datum.x {
        Pos::Num(x) => Some(*x),
        Pos::Time(instant) if !instant.nan => Some(instant.pos),
        _ => None,
    };
    datum.defined && (cut.y.is_some_and(|(lo, hi)| !(lo..=hi).contains(&datum.y1)) || cut.x.zip(x).is_some_and(|((lo, hi), x)| !(lo..=hi).contains(&x)))
}

/// The fill and pattern ink of a stretch of an area a rule colors `color`: a plain fill takes the color; a patterned one keeps its
/// series' motif and draws it in that color.
fn run_fill(patterns: &crate::pattern::PatternPlan, plot: &bound::Plane, series: usize, (mark, thickest, (stroke, stroke_w)): (&crate::pattern::MarkPaint, f64, (&str, f64)), color: Option<&str>) -> Result<(String, Option<String>), Diagnostic> {
    match (&mark.ink, color) {
        (Some(_), Some(color)) => {
            let painted = crate::plot::patterns::recolored(patterns, plot, series, Some(color))?.for_mark(thickest, stroke, stroke_w);
            Ok((painted.fill, painted.ink))
        }
        (_, color) => Ok((color.unwrap_or(&mark.fill).to_string(), mark.ink.clone())),
    }
}

/// Only the base's series ink is clipped.
fn is_series_ink(node: &Node) -> bool {
    matches!(node.role, Role::Mark { .. }) || node.attrs.get("class").is_some_and(|class| !class.starts_with("mark-rule") && ["layer_1_marks", "layer_2_marks", "layer_3_marks"].iter().any(|layer| class.ends_with(layer)))
}

/// A curve that cannot be cut at the points it was drawn through is an engine bug.
fn cut_error(error: String) -> Diagnostic {
    diag::err_internal(format!("a curve drawn through distinct points cannot be cut at them: {error}"))
}

/// A run's cut: the path of its segments `from..to`, traced from the curve computed over the whole run.
type Cut = Box<dyn Fn(usize, usize) -> Result<PathData, String>>;

/// A series' `runs` as paths of one style each, from what its datums' rules set ([`segments`]): each run is cut at the points where its
/// segments' style changes, from the curve over the whole run, so a restyled line traces the unstyled geometry. `datum_runs` are the
/// datums of every point of `runs`. A run of one point is drawn whole by `lone`, in the base style. `None` when no segment is
/// restyled, which the caller draws as the one path it always did.
fn cut_spans<'a, P, S: segments::Agree + Default + PartialEq + Clone>(
    runs: &[Vec<P>],
    datum_runs: &[Vec<&'a Datum>],
    point_style: impl Fn(&Datum) -> S,
    lone: impl Fn(&[P]) -> PathData,
    cut: impl Fn(&[P]) -> Result<Cut, String>,
) -> Result<Option<Vec<(PathData, Option<&'a bound::Href>, S)>>, Diagnostic> {
    let styles: Vec<Vec<S>> = datum_runs.iter().map(|run| segments::segment_styles(&run.iter().map(|datum| point_style(datum)).collect::<Vec<_>>())).collect();
    if styles.iter().flatten().all(|style| *style == S::default()) {
        return Ok(None);
    }
    let mut spans = Vec::new();
    for ((run, datums), styles) in runs.iter().zip(datum_runs).zip(&styles) {
        if run.len() < 2 {
            spans.push((lone(run), datums[0].href.as_ref(), S::default()));
            continue;
        }
        let traced = cut(run).map_err(cut_error)?;
        for (from, to, style) in segments::style_runs(styles) {
            spans.push((traced(from, to).map_err(cut_error)?, datums[from].href.as_ref(), style));
        }
    }
    Ok(Some(spans))
}

/// The scales a line plot's annotations read on a plot of `size`; none when the plot has no annotation.
fn annotation_maps<'a>(plot: &'a bound::Plane, panel: usize, metrics: Metrics, size: Size, reach: annotation::Reach, (book, chart_id, canvas, scope): (&'a FontBook, &'a str, &'a str, &'a str)) -> Result<Option<annotation::Maps<'a>>, Diagnostic> {
    let context = plot.context();
    if plot.annotations(panel).is_empty() && !(plot.names_in_plot().is_some() && plot.has_overlay_x()) {
        return Ok(None);
    }
    let (layer, _) = panel_of(plot, panel)?;
    let y = &linear(&plot.y()[plot.y_scale(layer, panel)], "y")?.domain;
    let x = match &plot.x().kind {
        ScaleKind::Time(time) => annotation::XMap::Time { time, extent: day_extent(time, false), grained: true },
        ScaleKind::Linear(axis) => annotation::XMap::Linear { extent: crate::plot::value_axis::direction(&axis.domain), scale: axis.domain.scale },
        ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } => {
            let positions = (0..domain.keys().len()).map(|slot| x_at(context, plot.x(), &Pos::Band(slot), metrics.pad, metrics.pad, size.width)).collect::<Result<_, _>>()?;
            // A calendar band's buckets stand at their start dates, which a date anchor reads between.
            let days = domain.grain().and_then(|_| domain.keys().iter().map(|key| match key {
                bound::Key::Text(start) => annotation::model::Scalar::Date(start.clone()).days(),
                _ => None,
            }).collect::<Option<Vec<f64>>>());
            annotation::XMap::Points { domain: domain.text(), positions, days }
        }
        _ => return Err(diag::err_internal("annotations on a line whose x is neither a time, a number nor a text scale")),
    };
    // Once a layer pins its own axis every layer reads its own scale; the base's answers for the annotations on the base axis.
    let own_axes = (1..plot.layers().len()).any(|at| matches!(plot.layer_scale(at, panel), Some(bound::LayerScale::Own { .. })));
    let layers = if own_axes {
        (1..plot.layers().len())
            .map(|at| match plot.layer_scale(at, panel) {
                Some(bound::LayerScale::Own { scale, .. }) => Ok(&linear(scale, "y")?.domain),
                _ => Ok(y),
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
    } else {
        Vec::new()
    };
    Ok(Some(annotation::Maps { x, pad: metrics.pad, y: annotation::YMap::Value(y), layers, tear: LineTear::on(plot, layer.y_scale), point: metrics.point, size, chart_id, panel, panel_key: panel.to_string(), canvas, scope, book, reserved: plot.naming().rail.is_some().then(|| annotation::Reserved { top: plot.support().is_none(), right: true }), reach }))
}

/// How far the plot's annotation text reaches past each edge of a plot of `size`: the room a fit-shape chart grows its margin by.
pub fn annotation_ink(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size, reach: annotation::Reach, (book, chart_id, canvas): (&FontBook, &str, &str)) -> Result<(Insets, f64), Diagnostic> {
    let context = plot.context();
    // The overhang reads no id, so the chart's own scope stands in for the placement's.
    let scope = safe_scope(chart_id);
    match annotation_maps(plot, panel, metrics, size, reach, (book, chart_id, canvas, &scope))? {
        Some(maps) => annotation::overhang(context, &maps, plot.annotations(panel)),
        None => Ok((Insets::ZERO, 0.0)),
    }
}

/// The labels of a rail's early-ending series, each at the pixel of its last point.
fn early_ends_of(plot: &bound::Plane, panel: usize, rail: &bound::Rail, metrics: Metrics, size: Size, (chart_id, canvas): (&str, &str)) -> Result<crate::plot::early_ends::EarlyEnds, Diagnostic> {
    let context = plot.context();
    let (layer, datums) = panel_of(plot, panel)?;
    let (style, _) = edge_of(&layer.mark)?;
    let scale = plot.y_scale(layer, panel);
    let y = &linear(&plot.y()[scale], "y")?.domain;
    let lone = if style.point_size.is_none() { lone_series(datums) } else { HashSet::new() };
    let ends = rail
        .early
        .iter()
        .map(|end| {
            let datum = datums.iter().rev().find(|datum| datum.series == end.series && datum.defined).ok_or_else(|| diag::err_internal("an early series has a last point"))?;
            let x = x_at(context, plot.x(), &datum.x, metrics.pad, super::points::time_inset(plot, metrics.pad), size.width)?;
            let name = plot.series()[end.series].display.clone();
            let radius = drawn_point(style.patches.get(&(datum.series, datum.row.0)).and_then(|patch| patch.size), lone.contains(&datum.series), metrics).map_or(0.0, VegaSymbol::radius);
            let ink = crate::selected::ink(crate::plot::bars::series_recede(plot, &name), &crate::plot::endpoint_rail::Face::fill(end));
            let text = if rail.shows_values { format!("{} {name}", end.value) } else { name.clone() };
            Ok(crate::plot::early_ends::End { name, text, ink, at: (x, tear::down(LineTear::on(plot, scale).as_ref(), y, datum.y1, size.height)), radius })
        })
        .collect::<Result<_, Diagnostic>>()?;
    Ok(crate::plot::early_ends::EarlyEnds { chart_id: chart_id.to_string(), ends, offset: rail.label_offset, plot: (size.width, size.height), canvas: canvas.to_string(), view: rail.toggle.as_ref().map(crate::legend_view::LegendView::of_toggle) })
}

/// The value labels a line plot's base layer binds, over its panel `panel`'s datums on a plot of `size`.
/// `slots` are the lines' palette slots as drawn (`line_slots`), which size each series' dot (`series_dot`).
fn late_labels(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size, (book, chart_id): (&FontBook, &str), slots: &[usize]) -> Result<Option<crate::plot::line_labels::Late>, Diagnostic> {
    let context = plot.context();
    let (layer, datums) = panel_of(plot, panel)?;
    let (LineStyle { labels: Some(labels), .. }, _) = edge_of(&layer.mark)? else { return Ok(None) };
    let scale = plot.y_scale(layer, panel);
    let y = &linear(&plot.y()[scale], "y")?.domain;
    // A plateau's `left` and `right` captions anchor at their band's edge, except where its band is the domain's first or last,
    // which has no room on that side and stands at the band's middle (`CaptionSpot::of`).
    let at = |datum: &Datum| {
        let x = match (&plot.x().kind, &datum.x, labels.position.as_str()) {
            (ScaleKind::Plateau { domain, padding, .. }, Pos::Band(slot), side @ ("left" | "right")) if !plateau_blocked(domain.keys().len(), *slot, side) => {
                let (lo, hi) = plateau_edges(domain.keys().len(), *slot, size.width, 1.0, *padding);
                if side == "left" { lo } else { hi }
            }
            _ => x_at(context, plot.x(), &datum.x, metrics.pad, super::points::time_inset(plot, metrics.pad), size.width)?,
        };
        Ok((x, tear::down(LineTear::on(plot, scale).as_ref(), y, datum.y1, size.height)))
    };
    let inks: Vec<String> = plot.series().iter().map(|series| dbt_charts_color::rgb01_to_hex(series.ink.0, series.ink.1, series.ink.2)).collect();
    let fills = labels.series_ink.then(|| inks.clone());
    let (LineStyle { patches, .. }, _) = edge_of(&layer.mark)?;
    let style = edge_of(&layer.mark)?.0;
    let lone = if style.point_size.is_none() { lone_series(datums) } else { HashSet::new() };
    let radius = |datum: &Datum| drawn_point(patches.get(&(datum.series, datum.row.0)).and_then(|patch| patch.size), lone.contains(&datum.series), metrics).map(|point| series_dot(plot, slots, metrics, datum.series, point)).map_or(0.0, VegaSymbol::radius);
    let marks = crate::plot::line_labels::Marks { law: crate::plot::line_labels::Law::Line { named: plot.series().iter().map(|series| plot.series().len() > 1 || !matches!(series.key, bound::SeriesKey::Measure(_))).collect() }, drawn: metrics.ceiling.is_some_and(|ceiling| ceiling > 0.0), labeled_only: metrics.labeled_only, radius: &radius, one_ink: plot.one_ink(), names: crate::plot::line_labels::series_names(plot.series()), inks: (!labels.series_ink && matches!(layer.mark, Mark::Lines(_)) && inks.iter().any(|ink| *ink != inks[0])).then_some(inks), flanks: matches!(&layer.mark, Mark::Areas(area) if area.flank_dot.is_some()), extremes: matches!(&layer.mark, Mark::Areas(area) if area.flank_dot.is_some_and(|dot| dot.extremes)) };
    // A cut datum draws no label.
    let pair = cut_pair(plot, y);
    let labels = &bound::LineLabels { sites: labels.sites.iter().filter(|site| site.panel == panel && !is_past(pair, &datums[site.datum])).cloned().collect(), ..labels.clone() };
    let late = crate::plot::line_labels::plan(context, labels, panel, datums, at, marks, size, fills, Some(linear(&plot.y()[scale], "y")?), (book, chart_id))?;
    let band_of = |datum: &Datum| match (&plot.x().kind, &datum.x) {
        (ScaleKind::Plateau { domain, .. }, Pos::Band(slot)) => Some((*slot == 0, *slot + 1 == domain.keys().len())),
        _ => None,
    };
    let ground = match &layer.mark {
        bound::Mark::Areas(area) if !area.stacked => {
            let base = |datum: &Datum| tear::down(LineTear::on(plot, scale).as_ref(), y, datum.y0, size.height);
            Some(area_ground(plot, datums, at, base, metrics.stroke, chart_id)?)
        }
        _ => None,
    };
    let late = late.banded(band_of, datums, labels)?.of_area(ground.as_ref());
    let patched = |datum: &Datum| patches.get(&(datum.series, datum.row.0)).map(|patch| (patch.label_color.clone(), patch.label_weight.clone()));
    Ok(Some(late.patched(patched, datums)))
}

/// What an unstacked area's start values are read against: each series' edge as segments of `stroke` width between its defined
/// datums (`top`), and the fill under the edge down to its `base` where the series draws a pattern.
fn area_ground(plot: &bound::Plane, datums: &[Datum], top: impl Fn(&Datum) -> Result<(f64, f64), Diagnostic>, base: impl Fn(&Datum) -> f64, stroke: f64, chart_id: &str) -> Result<Ground, Diagnostic> {
    let mut runs: Vec<(usize, Vec<((f64, f64), f64)>)> = Vec::new();
    let mut last: Option<usize> = None;
    for datum in datums {
        if !datum.defined {
            last = None;
            continue;
        }
        if last != Some(datum.series) {
            runs.push((datum.series, Vec::new()));
        }
        last = Some(datum.series);
        runs.last_mut().expect("a run was just opened").1.push((top(datum)?, base(datum)));
    }
    let patterned: Vec<bool> = match plot.pattern() {
        Some(pattern) => {
            let plan = patterns::plan(plot, chart_id)?;
            patterns::hollowed(patterns::series_paints(&plan, plot)?, &plan, plot, &pattern.canvas)?.iter().map(|paint| matches!(paint, Paint::Pattern(_))).collect()
        }
        None => vec![false; plot.series().len()],
    };
    let edges = runs.iter().flat_map(|(_, run)| run.windows(2).map(|pair| annotation::DataMark::Line { points: vec![pair[0].0, pair[1].0], width: stroke })).collect();
    let patterned = runs
        .iter()
        .filter(|(series, _)| patterned[*series])
        .map(|(series, run)| (*series, annotation::DataMark::Polygon(run.iter().map(|(top, _)| *top).chain(run.iter().rev().map(|&(top, base)| (top.0, base))).collect())))
        .collect();
    Ok(Ground { edges, patterned })
}

/// The ink of each of the plot's value labels at its preferred spot, which grows the plot's margins.
pub fn label_inks(plot: &bound::Plane, panel: usize, metrics: Metrics, size: Size, chart: (&FontBook, &str)) -> Result<Vec<scene::Bounds>, Diagnostic> {
    // A theme with no line palette assigns no slots (`assign_slots` needs one).
    let slots = if plot.line_palette().is_empty() { Vec::new() } else { line_slots(plot, metrics, size)? };
    Ok(late_labels(plot, panel, metrics, size, chart, slots.first().map_or(&[], Vec::as_slice))?.map_or_else(Vec::new, |late| late.inks().into_iter().map(scene::Bounds::from).collect()))
}

/// The ink a line is stroked in: `series`' own or an authored color.
fn ink_of(ink: &EdgeInk, series: &str) -> String {
    match ink {
        EdgeInk::Series => series.to_string(),
        EdgeInk::Fixed(ink) => ink.clone(),
    }
}

/// A stroked, unfilled path of `color` and `width` capped and joined as named.
fn stroke_attrs(color: &str, width: f64, cap: &str, join: &str) -> Attrs {
    Attrs::new().set("fill", "none").set("stroke", color).num("stroke-width", width).set("stroke-linecap", cap).set("stroke-linejoin", join)
}

/// `attrs` with the datum's hover text as its description; a mark with no hover carries none.
fn described(hover: &str, attrs: Attrs) -> Result<Attrs, Diagnostic> {
    Ok(attrs.extend(aria_attrs((!hover.is_empty()).then_some(hover), ItemRole::Point).map_err(diag::err_internal)?))
}

/// An invisible hover target at each drawn datum, in its own color. A target whose datum draws no point describes it to the
/// accessibility tree; one beside a drawn point is hidden from it. `has_points` says whether any datum draws one: a set with
/// none still has its announcing group, and one with some its hidden group.
fn hover_targets<'a>(at: impl Iterator<Item = (String, &'a str, Option<&'a str>, (f64, f64), Option<&'a bound::Href>, bool)>, has_points: bool, open: LinkOpen) -> Result<Vec<Node>, Diagnostic> {
    let (mut announcing, mut hidden) = (Vec::new(), Vec::new());
    for (hover, color, ink, (x, y), href, announce) in at.filter(|target| !target.0.is_empty()) {
        let base = Attrs::new().set("fill", color).quick_some("data-dbt-ink", ink).set("opacity", "0");
        let attrs = if announce { described(&hover, base)? } else { base };
        let target = linked(href, open, Node::circle(Role::Chrome, (0.0, 0.0), VegaSymbol::radius(HOVER_TARGET_SIZE), attrs).translate(x, y));
        if announce { announcing.push(target) } else { hidden.push(target) }
    }
    let mut groups = Vec::new();
    if !announcing.is_empty() || !has_points {
        groups.push(mark_group("symbol", "layer_3_marks", announcing).map_err(diag::err_internal)?);
    }
    if !hidden.is_empty() || has_points {
        groups.push(hidden_mark_group("symbol", "layer_3_marks", hidden));
    }
    Ok(groups)
}

/// A symbol of `area` square pixels in the named Vega shape; a circle with none.
fn symbol(shape: Option<&str>, role: Role, area: f64, attrs: Attrs) -> Result<Node, Diagnostic> {
    match shape {
        None | Some("circle") => Ok(Node::circle(role, (0.0, 0.0), VegaSymbol::radius(area), attrs)),
        Some(name) => {
            Ok(Node::path(role, scene_path(&crate::plot::points::named_symbol(name)?.draw(area)), attrs))
        }
    }
}

/// The captions of layer `layer`'s value labels in panel `panel` on a plot of `size`, each beside its datum. A line layer
/// stands where [`layer_line_at`] puts it and a dot layer where `dot_at` does; `metrics` is a line base's density, whose inset
/// its layers keep. The one placement the layer's marks, its fit ink and its nodes all read.
pub fn layer_label_captions(plot: &bound::Plane, (layer, panel): (usize, usize), metrics: Option<Metrics>, size: Size, book: &FontBook) -> Result<Vec<crate::plot::layer_labels::Caption>, Diagnostic> {
    captions_on(plot, layer, (panel, panel), metrics, size, book)
}

/// [`layer_label_captions`] of panel `rows`' datums placed on panel `scale`'s y scale.
fn captions_on(plot: &bound::Plane, layer: usize, (rows, scale): (usize, usize), metrics: Option<Metrics>, size: Size, book: &FontBook) -> Result<Vec<crate::plot::layer_labels::Caption>, Diagnostic> {
    let (marks, datums) = layer_of(plot, layer, rows)?;
    let Some(labels) = &marks.labels else { return Ok(Vec::new()) };
    match &marks.mark {
        Mark::Dots(_) => super::points::dot_captions(plot, (layer, rows, scale), size, layer_pad_of(plot, metrics)?, book),
        _ => {
            let at = layer_line_at(plot, (marks, scale), metrics, size)?;
            let plateau = match &marks.mark {
                Mark::Lines(LineStyle { band_step: Some(_), .. }) => Some(band_of(plot, rows, size.width)?.0),
                _ => None,
            };
            let mut captions = crate::plot::layer_labels::captions(labels, (rows, datums), size.width, |site| Ok((at(&datums[site.datum])?, caption_color(plot, datums[site.datum].series)?)), plateau.as_ref(), plot.orient() == bound::Orient::Horizontal, book)?;
            // A value the layer's scale cuts is dropped with its mark, label and all (`line_layer_marks`: `is_outside`).
            if let Mark::Lines(LineStyle { cut: Some((lo, hi)), .. }) = &marks.mark {
                captions.retain(|caption| (*lo..=*hi).contains(&datums[caption.datum].y1));
            }
            Ok(captions)
        }
    }
}

/// Layer `layer` of the plot and its datums in panel `panel`.
pub(crate) fn layer_of(plot: &bound::Plane, layer: usize, panel: usize) -> Result<(&bound::MarkLayer, &[Datum]), Diagnostic> {
    let marks = plot.layers().get(layer).ok_or_else(|| diag::err_internal(format!("a line layer {layer} of a plot that has none")))?;
    let datums = marks.panels.get(panel).ok_or_else(|| diag::err_internal(format!("no panel {panel} of line layer {layer}")))?;
    Ok((marks, datums))
}

/// The ink series `series` paints its marks in.
/// A caption's color in series `series`: the palette's own spelling where it has one, which prints
/// as written.
pub(crate) fn caption_color(plot: &bound::Plane, series: usize) -> Result<String, Diagnostic> {
    let canonical = series_ink(plot, series)?;
    Ok(plot.series()[series].authored.clone().unwrap_or(canonical))
}

pub(crate) fn series_ink(plot: &bound::Plane, series: usize) -> Result<String, Diagnostic> {
    Ok(plot.series().get(series).ok_or_else(|| diag::err_internal("a line layer names no series"))?.paint.css())
}

/// The ink of every layer's value labels in panel `panel` at the fixed spots they are drawn at, which the fit unions in.
pub fn layer_label_inks(plot: &bound::Plane, panel: usize, metrics: Option<Metrics>, size: Size, book: &FontBook) -> Result<Vec<scene::Bounds>, Diagnostic> {
    layer_label_inks_on(plot, (panel, panel), metrics, size, book)
}

/// [`layer_label_inks`] of panel `rows`' datums placed on panel `scale`'s y scale: the fit of one
/// panel reads the layer's
/// rows of the whole chart, each caption standing where this panel's own scale puts its value.
pub fn layer_label_inks_on(plot: &bound::Plane, (rows, scale): (usize, usize), metrics: Option<Metrics>, size: Size, book: &FontBook) -> Result<Vec<scene::Bounds>, Diagnostic> {
    let mut inks = Vec::new();
    for (layer, marks) in plot.layers().iter().enumerate().skip(1) {
        // The captions of a layer the plot clip cuts are cut with it, so no fit reserves room for them, except over a scatter, a line or an
        // area, whose fit is drawn around them at the value's own place.
        let over_points = matches!(plot.layers().first().map(|base| &base.mark), Some(Mark::Points { .. } | Mark::Lines(_) | Mark::Areas(_)));
        if let Some(labels) = marks.labels.as_ref().filter(|_| over_points || !matches!(&marks.mark, Mark::Lines(style) if style.clip)) {
            let captions = captions_on(plot, layer, (rows, scale), metrics, size, book)?;
            inks.extend(crate::plot::layer_labels::inks(labels, &captions).into_iter().map(scene::Bounds::from));
        }
    }
    Ok(inks)
}

/// The area of a line layer's points, `None` where it draws none. An authored size wins whatever the base's density
/// (`point_mark.size` is the layer's, 0 drawing none); an automatic one follows the density of a line base (`metrics`, none
/// over bars) and skips a layer holding one value across several rows, which marks a level, not observations.
pub(crate) fn layer_point_area(style: &LineStyle, datums: &[bound::Datum], metrics: Option<Metrics>) -> Option<f64> {
    let defined: Vec<f64> = datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1).collect();
    let level = defined.len() > 1 && defined.iter().all(|y| *y == defined[0]);
    match style.point_size {
        Some(size) => (size > 0.0).then_some(size),
        None => metrics.and_then(|metrics| metrics.point).filter(|_| !level),
    }
}

/// The marks of the plot's layer `layer`, a line or an area over a bar's band x on the bars' shared y, on a plot
/// of `size` (`line_layer_marks`): per series in order of first appearance, an area's fill over its datums' piles,
/// then one path per run through the datums at their band's center in the layer's own style, then a hover target at
/// each. Vega sorts a line's vertices along the dimension channel, a datum with no value ending the run it falls in
/// at its own place in that order, while the targets keep the data's order. Past its domain a value keeps the plot's
/// edge, where an area's fill, placed on the unclamped scale, does not.
/// Over a line's own x (`metrics`) a layer wears the base's density; over bars it has none. A layer holds the base's panels, one under no `multiples:`.
/// `clip` is the chart's scope and whether its plot-sized clip is defined yet: a line layer under the clip paints its marks as one clipped
/// group, an area layer's fill takes the clip where it leaves the plot (`AreaFrame::clip`). Each color group's captions follow its
/// marks, outside the clip.
pub fn layer_lines(plot: &bound::Plane, (layer, panel): (usize, usize), metrics: Option<Metrics>, size: Size, mut clip: Option<(&str, &mut bool)>, (book, chart_id): (&FontBook, &str), ground: (&str, &[Node], &crate::plot::seat::Seats), line_slots: &[Vec<usize>]) -> Result<Vec<Node>, Diagnostic> {
    let (marks, datums) = layer_of(plot, layer, panel)?;
    let (style, area) = match &marks.mark {
        Mark::Lines(style) => (style, None),
        Mark::Areas(area) => (&area.edge, Some(area)),
        _ => return Err(diag::err_internal(format!("layer {layer} is not a line or area layer"))),
    };
    let y = &linear(&plot.y()[plot.y_scale(marks, panel)], "y")?.domain;
    let horizontal = plot.orient() == Orient::Horizontal;
    let band = matches!(plot.x().kind, ScaleKind::Band(_)).then(|| band_of(plot, panel, if horizontal { size.height } else { size.width })).transpose()?;
    // The width a step layer's rows double across: a bar's band, or a text x's (a point scale compiled as a band by the step layer).
    let step_width = match (&plot.x().kind, style.band_step) {
        (ScaleKind::Band(_), _) => band.as_ref().map(|(band, _)| band.bandwidth),
        (ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. }, Some(_)) => Some(size.width / domain.keys().len() as f64),
        _ => None,
    };
    let at = layer_line_at(plot, (marks, panel), metrics, size)?;
    let mut groups: Vec<usize> = Vec::new();
    for datum in datums {
        if !groups.contains(&datum.series) {
            groups.push(datum.series);
        }
    }
    // Over a line's x a layer wears the base's density: its adaptive stroke and, where the density allows, points.
    let width = metrics.map_or_else(|| style.width.unwrap_or(STROKE_FALLBACK_WIDTH), |metrics| metrics.stroke);
    let point = layer_point_area(style, datums, metrics);
    let (cap, join) = (style.band_step.map_or(style.cap.as_str(), |step| step.cap.as_str()), style.join.as_str());
    // A line palette hands the layer's series their styles with the base's, from the one pool.
    let palette: Vec<crate::plot::line_styles::PaletteLineStyle> = plot.line_palette().iter().map(Into::into).collect();
    let style_dash = style.dash.clone();
    let slots: &[usize] = line_slots.get(layer).map_or(&[], Vec::as_slice);
    let at_y = |value: f64| tear::down(LineTear::on(plot, plot.y_scale(marks, panel)).as_ref(), y, value, size.height);
    let at_x = |value: f64| pixel(y, value, 0.0, size.width);
    if style.clip && clip.is_none() {
        return Err(diag::err_internal("a clipped layer is painted with no plot clip"));
    }
    // Along a horizontal bar's bands a monotone curve runs monotone in y.
    let curve = match style.curve {
        d3rs::shape::Curve::MonotoneX if horizontal => d3rs::shape::Curve::MonotoneY,
        // A band step draws every row's two edge vertices `StepAfter` (`step_band.BAND_STEP_INTERPOLATE`); down a horizontal bar's
        // bands it runs along its band first, then across to the next value: `StepBefore`.
        d3rs::shape::Curve::Step if style.band_step.is_some() && horizontal => d3rs::shape::Curve::StepBefore,
        d3rs::shape::Curve::Step if style.band_step.is_some() => d3rs::shape::Curve::StepAfter,
        other => other,
    };
    let mut nodes = Vec::new();
    // A clipped layer's captions lie past its clipped group, unclipped.
    let mut outside_captions = Vec::new();
    let split = datums.first().is_some_and(|first| datums.iter().any(|datum| datum.series != first.series));
    for series in groups {
        let color = series_ink(plot, series)?;
        let stroke = ink_of(&style.ink, &color);
        // Each datum's place along the band axis, then the path's order: points by their band (ties in data
        // order), a gap before the point that follows it in the data.
        let mut order: Vec<(f64, usize, Option<usize>)> = Vec::new();
        let mut points: Vec<(&Datum, (f64, f64))> = Vec::new();
        for datum in datums.iter().filter(|datum| datum.series == series) {
            let placed = at(datum)?;
            let x = if horizontal { placed.1 } else { placed.0 };
            // A year below 100 is Vega's NaN position: its symbol stands at 0, but a path has no point there to join.
            if datum.defined {
                if !matches!(&datum.x, Pos::Time(instant) if instant.nan) {
                    order.push((x, 2 * points.len() + 1, Some(points.len())));
                }
                points.push((datum, placed));
            } else {
                order.push((x, 2 * points.len(), None));
            }
        }
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut runs: Vec<Vec<usize>> = vec![Vec::new()];
        for (_, _, point) in order {
            match point {
                Some(i) => runs.last_mut().into_iter().for_each(|run| run.push(i)),
                None if runs.last().is_some_and(|run| !run.is_empty()) => runs.push(Vec::new()),
                None => {}
            }
        }
        if runs.len() > 1 && runs.last().is_some_and(Vec::is_empty) {
            runs.pop();
        }
        // A band step doubles every row onto its band's two edges (`step_band.apply_step_band`): the points ride the doubled
        // rows, each run holds both of a row's, and `connect: false` makes every band a run of its own, the band's rows in data order.
        // A horizontal bar's bands run down the plot, so the edges stand along y.
        if let (Some(step), Some(bandwidth)) = (style.band_step, step_width) {
            let center = |&(x, y): &(f64, f64)| if horizontal { y } else { x };
            let doubled: Vec<(&Datum, (f64, f64))> = points
                .iter()
                .flat_map(|(datum, at)| crate::step_band::band_step_pair(center(at), bandwidth, step.share).map(|edge| (*datum, if horizontal { (at.0, edge) } else { (edge, at.1) })))
                .collect();
            runs = if step.disconnected {
                let mut bands: Vec<(u64, Vec<usize>)> = Vec::new();
                for (i, (_, at)) in points.iter().enumerate() {
                    let key = center(at).to_bits();
                    match bands.iter_mut().find(|(band, _)| *band == key) {
                        Some((_, rows)) => rows.extend([2 * i, 2 * i + 1]),
                        None => bands.push((key, vec![2 * i, 2 * i + 1])),
                    }
                }
                bands.into_iter().map(|(_, rows)| rows).collect()
            } else {
                // A connected step walks the rows in data order (`order: False`), a row with no value ending the run it falls in
                // (`runs_cut_before`): out of band order it doubles back across the bands.
                let mut walked: Vec<Vec<usize>> = vec![Vec::new()];
                let (mut defined, mut cut) = (0, false);
                for datum in datums.iter().filter(|datum| datum.series == series) {
                    if !datum.defined {
                        cut = true;
                        continue;
                    }
                    if cut && walked.last().is_some_and(|run| !run.is_empty()) {
                        walked.push(Vec::new());
                    }
                    cut = false;
                    walked.last_mut().into_iter().for_each(|run| run.extend([2 * defined, 2 * defined + 1]));
                    defined += 1;
                }
                if step.dated {
                    walked.truncate(1);
                }
                walked
            };
            points = doubled;
        }
        // Each run's link is its first point's; a row with no value leads the first run's (`line_layer_marks`).
        let mut run_hrefs: Vec<Option<&bound::Href>> = runs.iter().map(|run| run.first().and_then(|&i| points[i].0.href.as_ref())).collect();
        if let (Some(first), Some(undefined)) = (run_hrefs.first_mut(), datums.iter().find(|datum| datum.series == series && !datum.defined)) {
            *first = undefined.href.as_ref();
        }
        // A band step's marks are drawn from data Vega-Lite rewrites, so they carry no link; its labels still do.
        if style.band_step.is_some() {
            run_hrefs.iter_mut().for_each(|href| *href = None);
        }
        if let Some(area) = area {
            // The fill spans each datum's pile on the unclamped scale, all runs in one path.
            let spans = runs
                .iter()
                .map(|run| {
                    run.iter()
                        .map(|&i| {
                            let (below, end) = points[i].0.pile.ok_or_else(|| diag::err_internal("an area layer's datum carries its pile"))?;
                            let (along, pile) = if horizontal { (points[i].1 .1, (at_x(end), at_x(below))) } else { (points[i].1 .0, (at_y(end), at_y(below))) };
                            Ok((along, pile.0, pile.1))
                        })
                        .collect::<Result<Vec<_>, Diagnostic>>()
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            let d = scene_path(&if horizontal { stacked_area_path_horizontal(&spans, curve) } else { stacked_area_path(&spans, curve) });
            let mut fill = Attrs::new().set("fill", color.as_str()).num("fill-opacity", area.opacity).num("stroke-opacity", 0.0).num("opacity", 1.0);
            // A clipped pile is cut at the plot rect where it leaves it, never squeezed onto the edge.
            let leaves = spans.iter().flatten().any(|&(_, top, bottom)| [top, bottom].iter().any(|v| *v < 0.0 || *v > if horizontal { size.width } else { size.height }));
            if let (true, true, Some((scope, defined))) = (area.clip && !style.clip, leaves, clip.as_mut()) {
                let id = crate::knockout::plot_clip_id(scope, 0);
                if !std::mem::replace(*defined, true) {
                    nodes.push(crate::knockout::plot_clip(&id, (size.width, size.height)));
                }
                fill = fill.set("clip-path", format!("url(#{id})"));
            }
            nodes.push(connected_group("area", "layer_1_marks", vec![linked(run_hrefs.first().copied().flatten(), style.link_open, Node::path(Role::Mark { layer, series: None, datum: None }, d, fill))]));
        }
        // Each run is a mark of its own, as Vega breaks a line at a gap.
        // A series with no point to join keeps its one mark, a path with no data.
        let bare = runs.iter().all(Vec::is_empty);
        for (run, href) in runs.iter().zip(&run_hrefs).filter(|(run, _)| bare || !run.is_empty()) {
            let first = points.get(run.first().copied().unwrap_or_default()).map(|(datum, _)| *datum);
            let run: Vec<(f64, f64)> = run.iter().map(|&i| points[i].1).collect();
            let d = scene_path(&line_path(std::slice::from_ref(&run), curve));
            let styled = slots.get(series).map(|slot| &palette[*slot]);
            // A gray series draws the one light-ink line, with no dash or inline of its own.
            let gray = plot.series()[series].gray;
            let attrs = match styled {
                _ if gray => crate::dash::light_ink(&stroke, join),
                Some(style) => {
                    // The mark's authored dash outranks the style's own, fitted to the path.
                    let authored = match &style_dash {
                        bound::Dash::Authored(lengths) => Some(crate::dash::fit_pattern(&crate::dash::svg_value(lengths, false), d.length(), false)),
                        bound::Dash::Solid | bound::Dash::PerSeries(_) => None,
                    };
                    style.ink(&stroke, join, None, authored)
                }
                None => stroke_attrs(&stroke, width, cap, join),
            };
            // A disconnected plateau names its row's hover point, so hover recedes it with the bars at its band.
            let attrs = match first.filter(|_| style.band_step.is_some_and(|step| step.disconnected)) {
                Some(first) => attrs.set("data-dbt-plateau", hover_label(plot, panel, first)?),
                None => attrs,
            };
            let attrs = if styled.is_some() || gray { attrs } else { match &style.dash {
                // A disconnected plateau holds a whole number of dash periods (`fit_dash_to_plateau`).
                bound::Dash::Authored(lengths) => match (style.band_step.filter(|step| step.disconnected), step_width) {
                    (Some(step), Some(bandwidth)) => attrs.set("stroke-dasharray", crate::step_band::dasharray(lengths, Some(bandwidth * step.share))),
                    _ => attrs.set("stroke-dasharray", crate::dash::svg_value(lengths, false)),
                },
                bound::Dash::Solid | bound::Dash::PerSeries(_) => attrs,
            } };
            let attrs = if styled.is_some() || gray { attrs } else { crate::dash::fit_attrs(attrs, d.length(), false) };
            let inline = styled.filter(|_| !gray).and_then(|style| style.inline(ground.0, join));
            let line = linked(*href, style.link_open, Node::path(Role::Mark { layer, series: None, datum: None }, d.clone(), attrs));
            let mut group = vec![line];
            group.extend(inline.map(|attrs| Node::path(Role::Chrome, d, attrs)));
            nodes.push(connected_group("line", "layer_1_marks", group));
        }
        // A datum the clip cuts draws no point, hover or caption (`line_layer_marks`' `outside`).
        let cut = |datum: &Datum| style.cut.is_some_and(|(lo, hi)| !(lo..=hi).contains(&datum.y1));
        if points.iter().any(|(datum, _)| !cut(datum)) {
            let hovers = points.iter().filter(|(datum, _)| !cut(datum)).map(|(datum, at)| Ok((if band.is_some() { hover_label(plot, panel, datum)? } else { datum.tooltip.text() }, color.as_str(), *at, datum.href.as_ref().filter(|_| style.band_step.is_none())))).collect::<Result<Vec<_>, Diagnostic>>()?;
            if let Some(size) = point {
                let (ring, radius) = crate::plot::points::light_ring(plot, series, (style.ring.as_deref().map(|interior| (interior, width)), VegaSymbol::radius(size)), ground.0);
                let drawn = hovers.iter().map(|(hover, color, at, href)| Ok(linked(*href, style.link_open, layer_point(layer, ring, *at, radius, style.point_color.as_deref().unwrap_or(color), (!hover.is_empty()).then_some(hover.as_str())).map_err(diag::err_internal)?))).collect::<Result<Vec<_>, Diagnostic>>()?;
                nodes.push(mark_group("symbol", "layer_2_marks", drawn).map_err(diag::err_internal)?);
            }
            nodes.extend(hover_targets(hovers.into_iter().map(|(hover, color, at, href)| (hover, color, None, at, href, point.is_none())), point.is_some(), style.link_open)?);
        }
        // Each color group's marks paint, then its captions.
        if let Some(labels) = &marks.labels {
            let mut captions = layer_label_captions(plot, (layer, panel), metrics, size, book)?;
            captions.retain(|caption| datums[caption.datum].series == series);
            let earlier = [&nodes[..], &outside_captions[..]].concat();
            let mut seats = crate::plot::layer_labels::seats_over(ground.1, &earlier, &earlier, ground.2);
            let under = annotation::DataMark::plot_marks(ground.1);
            let over_bars = matches!(marks.mark, Mark::Lines(_)) && plot.mark_style().bars.is_some();
            let quiet = labels.untied.as_ref().filter(|_| over_bars && !crate::plot::layer_labels::crowds_bars(&points.iter().map(|(_, at)| *at).collect::<Vec<_>>(), &under));
            let labels = &match quiet {
                Some(ink) => bound::LayerLabels { ink: ink.clone(), ..labels.clone() },
                None => labels.clone(),
            };
            if quiet.is_some() {
                captions.iter_mut().for_each(|caption| caption.color = crate::plot::layer_labels::ink_color(labels, std::mem::take(&mut caption.color)));
            }
            // Over bars, a line that draws no points of its own dots each point whose value prints: the value has its point to read from.
            // The dot is a scatter point's, unless the bars stand too dense for a line's own points (`Metrics::of`), where it is a line point's.
            // A step or a tick across each band is flat at every value: its value reads from the level, not from a point, so it takes no dot.
            let flat = style.band_step.is_some();
            let dotted = point.is_none() && plot.mark_style().bars.is_some() && !flat;
            let dot = if dotted {
                let fits = Metrics::of(if horizontal { size.height } else { size.width }, Metrics::densest(plot).max(1), Some(width), None)?.point.is_some();
                VegaSymbol::radius(if fits { labels.dot } else { (POINT_DIAMETER_RATIO * width).powi(2) })
            } else {
                0.0
            };
            // A label stands off the dot's canvas ring as it does off the dot.
            let ring = labels.halo.filter(|_| dotted).unwrap_or(0.0);
            // A caption's own mark is its line's point, else the dot its printed value takes (the bars' early pass already drew it).
            let (seated, repeats) = crate::plot::layer_labels::seat(labels, &captions, (size.width, size.height), &mut seats, (ground.0, &under), (true, point.map_or(dot + ring, VegaSymbol::radius), dot + ring))?;
            crate::plot::layer_labels::warn_left_out(chart_id, (layer - 1, panel), labels, crate::plot::line_labels::series_names(plot.series()).swap_remove(series), (&seated, &repeats));
            // A value printed once for a flat run reads from the run, not from a point, so it takes no dot.
            if dotted {
                let dot_color = style.point_color.as_deref().unwrap_or(color.as_str());
                let lone: Vec<usize> = crate::plot::layer_labels::flat_runs(&captions).into_iter().filter(|run| run.len() == 1).map(|run| run.start).collect();
                let dots = lone
                    .iter()
                    .filter(|index| seated[**index].is_some())
                    .map(|index| {
                        let point = at(&datums[captions[*index].datum])?;
                        Ok(crate::contract::haloed(layer_point(layer, None, point, dot, dot_color, None).map_err(diag::err_internal)?, point, dot, labels.halo, ground.0))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?
                    .concat();
                if !dots.is_empty() {
                    nodes.push(mark_group("symbol", "layer_2_marks", dots).map_err(diag::err_internal)?);
                }
            }
            let painted = crate::plot::layer_labels::nodes(labels, &captions, &seated, style.link_open, (ground.0, &under))?;
            // Over a scale of its own the captions are cut with the marks; over a floored shared scale they stand outside the clip.
            // A layer split by `color:` paints each group's captions inside the group the clip cuts.
            if style.clip && plot.y_scale(marks, panel) < plot.layer_scales_from() && !split { outside_captions.extend(painted) } else { nodes.extend(painted) }
        }
    }
    let mut nodes = match clip {
        Some((scope, defined)) if style.clip => crate::knockout::plot_clipped(scope, (size.width, size.height), defined, nodes),
        _ => nodes,
    };
    nodes.extend(outside_captions);
    Ok(nodes)
}

/// Where a line or area layer's datum stands on a plot of `size`: over bars at its band's center, on a line's own x where the
/// scale places it (`metrics`' inset; over points a time x keeps theirs). A horizontal bar's bands run down the plot and its
/// measure along it: the one place a datum's two coordinates swap. Only the value coordinate clamps
/// (`clamp_unless_clipped` on `y_of`, `layers.rs:1149`).
fn layer_line_at<'a>(plot: &'a bound::Plane, (marks, panel): (&'a bound::MarkLayer, usize), metrics: Option<Metrics>, size: Size) -> Result<impl Fn(&Datum) -> Result<(f64, f64), Diagnostic> + 'a, Diagnostic> {
    let context = plot.context();
    let pad = layer_pad_of(plot, metrics)?;
    let scale = plot.y_scale(marks, panel);
    let y = &linear(&plot.y()[scale], "y")?.domain;
    let torn = LineTear::on(plot, scale);
    let horizontal = plot.orient() == Orient::Horizontal;
    // A layer over a line or area base is unclamped (`layer_clip`).
    let over_lines = matches!(plot.layers().first().map(|base| &base.mark), Some(Mark::Lines(_) | Mark::Areas(_)));
    let unclamped = matches!(&marks.mark, Mark::Lines(style) | Mark::Areas(bind::bound::AreaStyle { edge: style, .. }) if over_lines || style.cut.is_some() || scale >= plot.layer_scales_from());
    let clamp = move |value: f64, extent: f64| if unclamped { value } else { value.clamp(0.0, extent) };
    let band = matches!(plot.x().kind, ScaleKind::Band(_)).then(|| band_of(plot, panel, if horizontal { size.height } else { size.width }).map(|(band, _)| band)).transpose()?;
    Ok(move |datum: &Datum| {
        let along = match (&datum.x, &band) {
            (Pos::Band(slot), Some(band)) => band.position(*slot) + band.bandwidth / 2.0,
            (Pos::Time(instant), None) if plot.mark_style().bars.is_some() => super::points::bars_time_x(plot, instant, size.width)?,
            (_, None) => x_at(context, plot.x(), &datum.x, pad, super::points::time_inset(plot, pad), size.width)?,
            (other, Some(_)) => return Err(diag::err_internal(format!("a line over bars at x {other:?}"))),
        };
        let value = datum.y1;
        Ok(if horizontal { (clamp(pixel(y, value, 0.0, size.width), size.width), along) } else { (along, clamp(tear::down(torn.as_ref(), y, value, size.height), size.height)) })
    })
}

/// The inset a layer's x keeps off the plot's edges: a line base's (`metrics`), the points' over a time x, none over bars.
pub fn layer_pad_of(plot: &bound::Plane, metrics: Option<Metrics>) -> Result<EdgePad, Diagnostic> {
    Ok(match (metrics, plot.layers().first().map(|base| &base.mark)) {
        (Some(metrics), _) => metrics.pad,
        (None, Some(Mark::Points { .. })) => super::points::layer_pad(plot)?,
        (None, _) => EdgePad::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::{ink_width, label_dot, plateau_edges};
    use board_model::palette::{LineCap, LineStyle, LineStyleInline};

    /// A cased line's dot is sized by the ink the eye reads as the line, its casing less the inlay, so it stands no bigger than
    /// a plain line's of the same ink.
    #[test]
    fn a_cased_lines_dot_is_sized_by_its_ink_not_its_casing() {
        let plain = LineStyle { width: 2.1, dash: Vec::new(), cap: LineCap::Butt, inline: None };
        let cased = LineStyle { width: 4.5, inline: Some(LineStyleInline { width: 2.4, dash: vec![0.1, 7.0], cap: LineCap::Round, offset: -4.0 }), ..plain.clone() };
        assert_eq!(label_dot(9.0, ink_width(&cased)), label_dot(9.0, ink_width(&plain)));
        assert!(label_dot(9.0, ink_width(&cased)) < label_dot(9.0, cased.width));
    }

    /// Unpadded bands tile the plot: each datum stands on its band's two edges, the first on the plot's left edge and the
    /// last on its right.
    #[test]
    fn plateaus_tile_the_plot_edge_to_edge() {
        for (count, slot, width, edges) in [(4, 0, 400.0, (0.0, 100.0)), (4, 3, 400.0, (300.0, 400.0)), (8, 5, 471.0, (294.375, 353.25)), (1, 0, 300.0, (0.0, 300.0))] {
            assert_eq!(plateau_edges(count, slot, width, 1.0, 0.0), edges, "band {slot} of {count} across {width}");
        }
    }
}
