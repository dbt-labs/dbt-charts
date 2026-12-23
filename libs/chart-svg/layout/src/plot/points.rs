//! A point layer's marks in plot-local coordinates: one Vega symbol per datum, each in its own
//! symbol mark group (`scatter/layout.rs`: `point_glyph`, `mark_group`).
//! Bind draws points as one Vega symbol per datum (the point mark's authored one, or its shape channel's)
//! at numbers on linear scales, at instants on a time scale (kept off the plot edge by the layer's
//! [`edge_pad`]) or at the band centers of a point scale, in an opaque fill or as a ring over the mark's
//! interior, sized by the point mark or by a size scale, so anything else reaching the painter is an engine bug.

use std::collections::HashSet;

use bind::context::Context;
use crate::plot::constants::{LIGHT_INK_RING_RADIUS_PX, LIGHT_INK_RING_STROKE_PX};
use bind::bound::{self, x_edge_pad, AUTO_POINT_MAX_AREA, Datum, Mark, MarkLayer, Orient, Plane, Pos, Scale, ScaleKind, Shape, SizeScale, TimeDomain, Unfilled, ValueAxis};
use d3rs::vega_symbol::VegaSymbol;
use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Node, Role};
use measure::shaped::FontBook;

use crate::contract::{aria_attrs, ghost_symbol, ghost_symbol_layer, layer_point, mark_group, ItemRole, RULE_POINT_AREA};
use crate::geom::{Insets, EdgePad, Size};
use crate::plot::band_axis::BandGeometry;
use crate::plot::bars::{band_of, hover_label};
use crate::plot::lines::{layer_of, series_ink};
use crate::plot::time_axis::{day_extent, x_on_range};
use crate::plot::tear;
use crate::plot::value_axis::pixel;
use crate::scene_path::scene_path;

/// The value axis of a linear `scale`; any other scale is an engine bug in a caller that routes it
/// to a value-axis law.
pub(crate) fn linear<'a>(scale: &'a Scale, axis: &str) -> Result<&'a ValueAxis, Diagnostic> {
    match &scale.kind {
        ScaleKind::Linear(value) => Ok(value),
        _ => Err(diag::err_internal(format!("points on a non-linear {axis} scale"))),
    }
}

/// The plot's point mark; [`bound::Plane::new`] holds that a plot with a point layer carries one.
fn point_style(plot: &bound::Plane) -> Result<&bound::PointStyle, Diagnostic> {
    plot.mark_style().points.as_ref().ok_or_else(|| diag::err_internal("a point layer on a plot with no point mark"))
}

/// An automatic point's area over the square root of the plot area each spot has, and its smallest area.
const AUTO_POINT_AREA_RATIO: f64 = 1.6;
const AUTO_POINT_MIN_AREA: f64 = 9.0;

/// The distinct (x, y) positions `datums` stand on: points sharing one, of any series, take one point's room.
fn spots(datums: &[Datum]) -> usize {
    // `-0.0 + 0.0` is `0.0`, so both zeros are one position.
    let bits = |value: f64| (value + 0.0).to_bits();
    let x = |pos: &Pos| match pos {
        Pos::Band(slot) => (*slot as u64, 0),
        Pos::Num(value) => (bits(*value), 0),
        Pos::Span(start, end) => (bits(*start), bits(*end)),
        Pos::Time(instant) => (bits(instant.pos), 0),
    };
    datums.iter().map(|datum| (x(&datum.x), bits(datum.y1))).collect::<HashSet<_>>().len()
}

/// The area of each point a size scale does not size, on a plot (a facet's panel) of `size`: the authored one, else
/// `1.6 · √(plot area / spots)` over the fullest panel, so every panel draws the same point.
pub(crate) fn point_area(plot: &bound::Plane, size: Size) -> Result<f64, Diagnostic> {
    if let Some(authored) = point_style(plot)?.size {
        return Ok(authored);
    }
    let fullest = plot.layers().first().and_then(|layer| layer.panels.iter().map(|datums| spots(datums)).max()).unwrap_or(0);
    Ok(auto_area(fullest, size))
}

/// The scatter rule: `1.6 · √(plot area / spots)` on a plot of `size`, within the auto point's floor and ceiling.
pub(crate) fn auto_area(spots: usize, size: Size) -> f64 {
    (AUTO_POINT_AREA_RATIO * (size.width * size.height / spots.max(1) as f64).max(0.0).sqrt()).clamp(AUTO_POINT_MIN_AREA, AUTO_POINT_MAX_AREA)
}

/// Where a point scale of `padding` places band `slot` of the domain `keys`, on an axis `extent` px long.
fn point_at(keys: usize, (padding, as_band, round, inset): (f64, bool, bool, f64), slot: usize, extent: f64) -> f64 {
    BandGeometry::point(padding, as_band, round, inset).center(keys, slot, extent)
}

/// The pixels a continuous x range keeps off each plot edge: the largest dot the layer can draw and two
/// (`x_edge_pad`; with a size channel the scale's largest, `scatter.rs`: `x_edge_pad`), half a bar layer's widest bar on a time x
/// where that is more, or an authored `scale.padding` on a time x.
pub fn edge_pad(plot: &bound::Plane) -> Result<f64, Diagnostic> {
    let [layer, over @ ..] = plot.layers() else {
        return Err(diag::err_internal("an edge pad of a plot with no layer"));
    };
    if !over.iter().all(|layer| matches!(layer.mark, Mark::Dots(_) | Mark::Lines(_) | Mark::Areas(_) | Mark::BarLayer(_))) {
        return Err(diag::err_internal("an edge pad of a plot with a layer that is no dot or line layer over the points"));
    }
    let Mark::Points { size: sizes, .. } = &layer.mark else {
        return Err(diag::err_internal(format!("an edge pad of a {:?} layer", layer.mark)));
    };
    match &plot.x().kind {
        ScaleKind::Time(TimeDomain { pad: Some(authored), .. }) => Ok(*authored),
        _ => {
            let bars = over.iter().filter_map(|layer| match &layer.mark {
                Mark::BarLayer(bar) => bar.bars.time.as_ref().map(|time| time.pad),
                _ => None,
            });
            Ok(bars.fold(x_edge_pad(bound::largest_area(point_style(plot)?.size.unwrap_or(AUTO_POINT_MAX_AREA), sizes.as_ref())), f64::max))
        }
    }
}

/// The area whose radius is the outer radius of the dots an annotation clears (`point_radius`): the largest dot's, and
/// an unfilled one's ring on top of it.
pub(crate) fn annotated_area(plot: &bound::Plane) -> Result<f64, Diagnostic> {
    let Some(Mark::Points { size: sizes, .. }) = plot.layers().first().map(|layer| &layer.mark) else {
        unreachable!("an annotated scatter's base layer is points")
    };
    let style = point_style(plot)?;
    let ring = if style.unfilled.is_some() { style.stroke_width } else { 0.0 };
    Ok((2.0 * (bound::largest_area(style.size.unwrap_or(AUTO_POINT_MAX_AREA), sizes.as_ref()).sqrt() / 2.0 + ring)).powi(2))
}

/// How far a layer over the points keeps its marks off each edge: the points' own pad on a time x, where the scale keeps
/// them off the edge; none on a linear one, whose domain already holds it.
pub fn layer_pad(plot: &bound::Plane) -> Result<EdgePad, Diagnostic> {
    match plot.x().kind {
        ScaleKind::Time(_) => edge_pad(plot).map(EdgePad::from),
        _ => Ok(EdgePad::default()),
    }
}

/// The inset a time x keeps off the plot's edges: a line's marks stand `pad` off each edge, a scatter's (which insets nothing) none.
pub(crate) fn time_inset(plot: &bound::Plane, pad: EdgePad) -> EdgePad {
    if matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Points { .. })) { EdgePad::default() } else { pad }
}

/// Where `pos` stands on the x scale of a plot `width` across, as an offset from its left edge: an instant on
/// the range `pad` px off each edge leaves, a number by its fraction of the domain on the range `linear_inset`
/// leaves (a scatter pads its linear domain instead, so it insets none), a category at its point.
pub(crate) fn x_at(context: &Context, scale: &Scale, pos: &Pos, pad: impl Into<EdgePad>, linear_inset: impl Into<EdgePad>, width: f64) -> Result<f64, Diagnostic> {
    let (pad, linear_inset) = (pad.into(), linear_inset.into());
    match (&scale.kind, pos) {
        (ScaleKind::Linear(axis), Pos::Num(value)) => Ok(pixel(&axis.domain, *value, linear_inset.left, linear_inset.left + linear_inset.span(width))),
        // A padded numeric scale settles its domain at the plot's width (the bars' own pad), so no inset of its own.
        (ScaleKind::Padded(padded), Pos::Num(value)) => Ok(pixel(&padded.domain_at(context, width)?, *value, 0.0, width)),
        // Vega reads a year below 100 as NaN, which paints at the start of the range: a scatter's (no inset) is the plot's left edge,
        // a line's the pad.
        (ScaleKind::Time(_), Pos::Time(instant)) if instant.nan => Ok(linear_inset.left),
        (ScaleKind::Time(domain), Pos::Time(instant)) => Ok(x_on_range(day_extent(domain, false), pad, instant.pos, width)),
        (ScaleKind::Point { domain, padding, as_band, round, inset, .. }, Pos::Band(slot)) => Ok(point_at(domain.keys().len(), (*padding, *as_band, *round, *inset), *slot, width)),
        // A plateau owns its whole band, so a label on it stands at the band's middle.
        (ScaleKind::Plateau { domain, padding, .. }, Pos::Band(slot)) => Ok(BandGeometry { padding_inner: padding.min(1.0), padding_outer: *padding, align: 0.5, round: false, lone_at_edge: false, at_start: false, inset: 0.0 }.center(domain.keys().len(), *slot, width)),
        _ => Err(diag::err_internal(format!("a point at x {pos:?} on a {:?} scale", scale.kind))),
    }
}

/// Where the value `y1` stands on the y scale of a plot `height` across, as an offset from its top edge:
/// a number by its fraction of the domain, a band's index at its center.
fn y_at(plot: &Plane, index: usize, y1: f64, height: f64) -> Result<f64, Diagnostic> {
    match &plot.y()[index].kind {
        ScaleKind::Linear(axis) => Ok(tear::down(tear::LineTear::on(plot, index).as_ref(), &axis.domain, y1, height)),
        ScaleKind::Point { domain, padding, as_band, round, inset, .. } => Ok(point_at(domain.keys().len(), (*padding, *as_band, *round, *inset), y1 as usize, height)),
        _ => Err(diag::err_internal(format!("a point at y {y1} on a {:?} scale", plot.y()[index].kind))),
    }
}

/// A datum's drawn area: the size scale's, else the point mark's constant size. [`bound::Plane::new`]
/// holds that a sized layer has a size for every datum's row.
fn area_of(constant: f64, sizes: Option<&SizeScale>, datum: &Datum) -> f64 {
    sizes.map_or(constant, |sizes| sizes.area(sizes.by_row[&datum.row.0]))
}

/// Each point of facet panel `panel` (`None`: of every panel) on a plot of `size`: its center in plot
/// coordinates and how far its ink reaches from it. `boundStroke` grows an unfilled symbol's ink by the
/// full stroke width, a filled one's by nothing (`symbol_stroke_ink`), whatever its shape: the ink reaches
/// by the circle's radius. Empty for a plot without a point layer.
pub fn reaches(plot: &bound::Plane, panel: Option<usize>, size: Size) -> Result<Vec<(f64, f64, f64)>, Diagnostic> {
    placed(plot, panel, size, true)
}

/// Each point's center and its symbol's radius, its ring's stroke added where `ringed`.
fn placed(plot: &bound::Plane, panel: Option<usize>, size: Size, ringed: bool) -> Result<Vec<(f64, f64, f64)>, Diagnostic> {
    let context = plot.context();
    let [layer, ..] = plot.layers() else { return Ok(Vec::new()) };
    let Mark::Points { size: sizes, .. } = &layer.mark else { return Ok(Vec::new()) };
    let (pad, style, area) = (edge_pad(plot)?, point_style(plot)?, point_area(plot, size)?);
    let ring = style.unfilled.as_ref().filter(|_| ringed).map_or(0.0, |_| style.stroke_width);
    let panels: Vec<(usize, &Vec<Datum>)> = match panel {
        Some(index) => vec![(index, layer.panels.get(index).ok_or_else(|| diag::err_internal(format!("no facet panel {index}")))?)],
        None => layer.panels.iter().enumerate().collect(),
    };
    panels
        .into_iter()
        .flat_map(|(index, datums)| {
            datums.iter().map(move |datum| (index, datum))
        })
        .map(|(index, datum)| {
            let radius = VegaSymbol::radius(area_of(area, sizes.as_ref(), datum)) + ring;
            Ok((x_at(context, plot.x(), &datum.x, pad, 0.0, size.width)?, y_at(plot, plot.y_scale(layer, index), datum.y1, size.height)?, radius))
        })
        .collect()
}

/// How far a point's ink (an unfilled point's ring included) reaches past the plot's left and right edges on a
/// plot of `size`, at most each: both join the fit as mark ink ([`stand_off`] places a right value axis). `panel` reads one facet panel's points, `None` every panel's. Zero for
/// a plot without a point layer.
pub fn edge_overhang(plot: &bound::Plane, panel: Option<usize>, size: Size) -> Result<(f64, f64), Diagnostic> {
    let dots = dot_reaches(plot, size)?;
    Ok(reaches(plot, panel, size)?.into_iter().chain(dots).fold((0.0_f64, 0.0_f64), |(left, right), (x, _, radius)| (left.max(radius - x), right.max(x + radius - size.width))))
}

/// How far a point's ink reaches past the plot's top and bottom edges on a plot of `size`, at most each: a point beyond its
/// authored y domain is not clipped, so its ink joins the fit like any mark. Zero for a plot without a point layer.
pub fn y_overhang(plot: &bound::Plane, panel: Option<usize>, size: Size) -> Result<Insets, Diagnostic> {
    Ok(reaches(plot, panel, size)?.into_iter().fold(Insets::ZERO, |ink, (_, y, radius)| Insets { top: ink.top.max(radius - y), bottom: ink.bottom.max(y + radius - size.height), ..ink }))
}

/// Each dot of a scatter layer: where it stands along x and how far its ink reaches, its circle and a hollow
/// one's full ring (`mark_reach`), which the plot's fit ink counts.
fn dot_reaches(plot: &bound::Plane, size: Size) -> Result<Vec<(f64, f64, f64)>, Diagnostic> {
    let mut found = Vec::new();
    for layer in plot.layers() {
        let Mark::Dots(style) = &layer.mark else { continue };
        // A horizontal bar's fit adds a point layer's reach only on a date measure (`horizontal.rs:1404-1415`),
        // which bind refuses, so its dots reach nothing.
        if plot.orient() == Orient::Horizontal {
            continue;
        }
        let reach = VegaSymbol::radius(style.size) + style.ring.as_ref().map_or(0.0, |ring| ring.stroke_width);
        for datum in layer.panels.iter().flatten() {
            found.push((dot_x(plot, &datum.x, size.width, EdgePad::default())?, 0.0, reach));
        }
    }
    Ok(found)
}

/// Where a dot at `pos` stands along x on a plot `width` across: at its band's center over bars, at its value on a
/// linear x (a scatter's, which pads its domain instead of insetting its range).
/// A time x (a line's) keeps its dots `pad` px off each edge.
fn dot_x(plot: &bound::Plane, pos: &Pos, width: f64, pad: EdgePad) -> Result<f64, Diagnostic> {
    let context = plot.context();
    match pos {
        // A line's text x is a point scale: its dots stand where its stroke's datums do.
        Pos::Band(_) if matches!(plot.x().kind, ScaleKind::Point { .. } | ScaleKind::Plateau { .. }) => x_at(context, plot.x(), pos, pad, pad, width),
        Pos::Band(slot) => {
            let (band, _) = band_of(plot, 0, width)?;
            Ok(band.position(*slot) + band.bandwidth / 2.0)
        }
        // A line's linear x insets its marks `pad` off each edge, the dots' with them; a scatter's and a bar's pad is 0.
        Pos::Num(_) => x_at(context, plot.x(), pos, pad, pad, width),
        Pos::Time(instant) if plot.mark_style().bars.is_some() => bars_time_x(plot, instant, width),
        // A line's time x keeps its marks `pad` px off each edge, the dots' with them; a scatter's keeps none.
        Pos::Time(_) => x_at(context, plot.x(), pos, pad, time_inset(plot, pad), width),
        other => Err(diag::err_internal(format!("a dot at x {other:?}"))),
    }
}

/// How far a right value axis stands off a plot of `size`: how far a point's symbol reaches past its right
/// edge, an unfilled point's ring left out (`scatter/layout.rs`: `edge_reach` reads the mark's radius alone).
pub fn stand_off(plot: &bound::Plane, panel: Option<usize>, size: Size) -> Result<f64, Diagnostic> {
    Ok(placed(plot, panel, size, false)?.into_iter().fold(0.0_f64, |right, (x, _, radius)| right.max(x + radius - size.width)))
}

/// The Vega symbol a rule's `shape` names.
pub(crate) fn named_symbol(name: &str) -> Result<VegaSymbol, Diagnostic> {
    VegaSymbol::from_name(name).ok_or_else(|| diag::err_internal(format!("the point shape {name:?} is no Vega symbol")))
}

/// The datums of `marks`, the plot's layer `layer`, in one panel on a plot of `size`, under the
/// plot's point mark. `group` is the mark group's name, which is numbered after the rule
/// layers drawn before it. A solid, opaque point stands on a ring of the mark's `halo` in `canvas`, in its own group so each
/// later point's ring cuts the points under it. [`Plot::new`] holds that every layer's y scale and every datum's
/// series exist, and that a plot with a point layer carries its point mark.
pub fn points(plot: &bound::Plane, (layer, panel): (usize, usize), marks: &MarkLayer, datums: &[Datum], size: Size, group: &str, canvas: &str) -> Result<Vec<Node>, Diagnostic> {
    let context = plot.context();
    let Mark::Points { shape, size: sizes } = &marks.mark else {
        return Err(diag::err_internal(format!("points painting a {:?} layer", marks.mark)));
    };
    let style = point_style(plot)?;
    let pad = edge_pad(plot)?;
    let panel_area = point_area(plot, size)?;
    let y_index = plot.y_scale(marks, panel);
    let single = plot.series().len() == 1;
    datums
        .iter()
        .enumerate()
        .map(|(index, datum)| {
            let Datum { x: pos, y1, series, tooltip, .. } = datum;
            let drawn = &plot.series()[*series];
            let patch = style.patches.get(&datum.row.0);
            // A matched rule's shape and size replace the point's own, over its channels'.
            let symbol = match (patch.and_then(|patch| patch.shape.as_deref()), shape) {
                (Some(name), _) => named_symbol(name)?,
                (None, Shape::Symbol(symbol)) => *symbol,
                (None, Shape::Channel(scale)) => scale.of_row(datum.row),
            };
            let area = patch.and_then(|patch| patch.size).unwrap_or_else(|| area_of(panel_area, sizes.as_ref(), datum));
            let opacity = patch.and_then(|patch| patch.opacity).unwrap_or(style.opacity);
            let fill = drawn.paint.rgba();
            if fill.3 != 1.0 {
                return Err(diag::err_internal(format!("a translucent point fill {fill:?}")));
            }
            let series_hex = dbt_charts_color::rgb01_to_hex(fill.0, fill.1, fill.2);
            let ruled = |leaf: fn(&bind::mark_conditional::MarkPatch) -> Option<f64>| patch.and_then(leaf);
            let stroke_width = ruled(|patch| patch.stroke_width).unwrap_or(style.stroke_width);
            // A rule's `filled` over the mark's own: either way the ring is the mark's `hollow` one, its ink the rule's `color`.
            let ring = match (patch.and_then(|patch| patch.filled), &style.unfilled) {
                (Some(filled), _) => (!filled).then_some(&style.hollow),
                // A gray series draws the light form of a point: the mark's hollow ring, in its ink.
                (None, None) if drawn.gray => Some(&style.hollow),
                (None, unfilled) => unfilled.as_ref(),
            };
            // Where size is a value, an outlined point's stroke sits inside its radius, so a circle's or square's outer edge is a
            // filled one's (a mitered vertex still reaches a little past); a fixed size is a look, and keeps its stroke outside.
            let d = scene_path(&symbol.draw(if ring.is_some() && sizes.is_some() { inset_area(area, stroke_width) } else { area }));
            let attrs = match ring {
                // An unfilled point keeps the authored interior and rings it in the series color, or in
                // the mark's own with no color channel (`point_unfilled` in `scatter/layout.rs`).
                Some(Unfilled { interior, stroke }) => Attrs::new()
                    .set("fill", patch.and_then(|patch| patch.fill.as_deref()).unwrap_or(interior))
                    .set("stroke", patch.and_then(|patch| patch.color.as_deref()).or(stroke.as_deref()).unwrap_or(&series_hex))
                    .num("stroke-width", stroke_width)
                    .set_if(miter_limit(symbol).is_some(), "stroke-miterlimit", miter_limit(symbol).unwrap_or_default()),
                // A filled point's width prints only when it draws one.
                None => {
                    let attrs = Attrs::new().set("fill", patch.and_then(|patch| patch.color.as_deref()).unwrap_or(&series_hex));
                    if stroke_width > 0.0 { attrs.num("stroke-width", stroke_width) } else { attrs }
                }
            };
            let halo = style.halo.filter(|halo| *halo > 0.0 && ring.is_none() && opacity == 1.0 && area >= RING_MIN_AREA);
            let attrs = attrs.num("opacity", opacity).extend(aria_attrs((!tooltip.heads.is_empty() || !tooltip.entries.is_empty()).then(|| tooltip.text()).as_deref(), ItemRole::Point).map_err(diag::err_internal)?);
            let role = Role::Mark { layer, series: (!single).then(|| drawn.display.clone()), datum: Some(index) };
            let at = (x_at(context, plot.x(), pos, pad, 0.0, size.width)?, y_at(plot, y_index, *y1, size.height)?);
            // A translucent point's translucency separates it, and a hollow one shows the canvas through itself.
            let ring = halo.map(|halo| canvas_ring(&d, canvas, halo, at));
            let mark = crate::contract::linked(datum.href.as_ref(), style.link_open, Node::path(role, d, attrs).translate(at.0, at.1));
            mark_group("symbol", group, ring.into_iter().chain([mark]).collect()).map_err(diag::err_internal)
        })
        .collect()
}

/// The smallest point area that stands on a ring, 4.5 px across: under it the ring is most of what shows.
pub(crate) const RING_MIN_AREA: f64 = 20.25;

/// A disc of radius `r` centered on the origin.
pub(crate) fn disc(r: f64) -> scene::PathData {
    scene::PathData::new().move_to(r, 0.0).arc_to(r, true, -r, 0.0).arc_to(r, true, r, 0.0).close()
}

/// The canvas-colored ring of `halo` px a solid point of path `d` at `at` stands on, which cuts the points under it.
pub(crate) fn canvas_ring(d: &scene::PathData, canvas: &str, halo: f64, at: (f64, f64)) -> Node {
    Node::path(Role::Chrome, d.clone(), Attrs::new().set("fill", canvas).set("stroke", canvas).num("stroke-width", 2.0 * halo).set("stroke-linejoin", "round").set("pointer-events", "none")).translate(at.0, at.1)
}

/// The area of the symbol an outline of `stroke_width` is drawn on, so that the stroke's outer edge falls on the radius of a symbol of
/// `area`: the radius less half the stroke. Exact for a circle and a square; a mitered vertex reaches a little past.
pub(crate) fn inset_area(area: f64, stroke_width: f64) -> f64 {
    (2.0 * (VegaSymbol::radius(area) - stroke_width / 2.0).max(0.0)).powi(2)
}

/// The value labels of the points of panel `panel`, on a plot of `size`: placed once the y axis exists, as a line's are.
pub fn late_labels(plot: &bound::Plane, panel: usize, size: Size, (book, chart_id): (&FontBook, &str)) -> Result<Option<crate::plot::line_labels::Late>, Diagnostic> {
    let context = plot.context();
    let Some(style) = plot.mark_style().points.as_ref() else { return Ok(None) };
    let Some(labels) = &style.labels else { return Ok(None) };
    let [layer, ..] = plot.layers() else { return Err(diag::err_internal("point labels on a plot with no layer")) };
    let Mark::Points { size: sizes, .. } = &layer.mark else { return Err(diag::err_internal(format!("point labels on a {:?} layer", layer.mark))) };
    let pad = edge_pad(plot)?;
    let y_scale = plot.y_scale(layer, panel);
    let at = |datum: &Datum| Ok((x_at(context, plot.x(), &datum.x, pad, 0.0, size.width)?, y_at(plot, y_scale, datum.y1, size.height)?));
    let fills = labels.series_ink.then(|| plot.series().iter().map(|series| {
        let ink = series.paint.rgba();
        dbt_charts_color::rgb01_to_hex(ink.0, ink.1, ink.2)
    }).collect());
    let area = point_area(plot, size)?;
    let radius = |datum: &Datum| VegaSymbol::radius(style.patches.get(&datum.row.0).and_then(|patch| patch.size).unwrap_or_else(|| area_of(area, sizes.as_ref(), datum)));
    let marks = crate::plot::line_labels::Marks { law: crate::plot::line_labels::Law::Points { group: crate::plot::rules::labels_group(plot) }, drawn: true, labeled_only: false, radius: &radius, names: crate::plot::line_labels::series_names(plot.series()) };
    let datums = layer.panels.get(panel).ok_or_else(|| diag::err_internal(format!("no panel {panel}")))?;
    let late = crate::plot::line_labels::plan(context, labels, panel, datums, at, marks, size, fills, match &plot.y()[y_scale].kind {
        ScaleKind::Linear(axis) => Some(axis),
        _ => None,
    }, (book, chart_id))?;
    let patched = |datum: &Datum| style.patches.get(&datum.row.0).map(|patch| (patch.label_color.clone(), patch.label_weight.clone()));
    Ok(Some(late.patched(patched, datums).opening(style.link_open)))
}

/// The ink of each point label of panel `panel` at its preferred spot, which the fit unions in.
pub fn label_inks(plot: &bound::Plane, panel: usize, size: Size, chart: (&FontBook, &str)) -> Result<Vec<scene::Bounds>, Diagnostic> {
    Ok(late_labels(plot, panel, size, chart)?.map_or_else(Vec::new, |late| late.inks().into_iter().map(scene::Bounds::from).collect()))
}

/// The ring and radius a layer point of `series` draws in. A gray series (`bound::Series::gray`) draws the light form of a point
/// ([`light_point`]), which replaces the mark's own ring and size; any other series keeps them.
pub fn light_ring<'a>(plot: &bound::Plane, series: usize, (ring, radius): (Option<(&'a str, f64)>, f64), canvas: &'a str) -> (Option<(&'a str, f64)>, f64) {
    if plot.series()[series].gray {
        let (ring, radius) = light_point(canvas);
        (Some(ring), radius)
    } else {
        (ring, radius)
    }
}

/// The light form of a point, the one copy: a ring [`LIGHT_INK_RING_STROKE_PX`] wide around the `canvas`, [`LIGHT_INK_RING_RADIUS_PX`]
/// in radius.
pub fn light_point(canvas: &str) -> ((&str, f64), f64) {
    ((canvas, LIGHT_INK_RING_STROKE_PX), LIGHT_INK_RING_RADIUS_PX)
}

/// A scatter layer `layer` of `plot`, whose dots stand at their band's center over bars, or at their value on a linear
/// x, and at their value on the shared y scale, kept on the plot (`scatter_layer_marks`): one `layer_N_marks` group holding every dot of facet panel `panel`, each
/// in its series' paint, as the layer painter lays them down, then its captions. On a line's time x
/// `pad` is how far the scale keeps its marks off each edge; elsewhere zero.
pub fn layer_dots(plot: &bound::Plane, (layer, panel): (usize, usize), size: Size, pad: EdgePad, (book, chart_id): (&FontBook, &str), ground: (&str, &[Node], &crate::plot::seat::Seats), clip: Option<(&str, &mut bool)>) -> Result<Vec<Node>, Diagnostic> {
    let (marks, datums) = layer_of(plot, layer, panel)?;
    let Mark::Dots(style) = &marks.mark else {
        return Err(diag::err_internal(format!("layer {layer} is not a dot layer")));
    };
    let y_scale = plot.y_scale(marks, panel);
    if style.clip && clip.is_none() {
        return Err(diag::err_internal("a clipped dot layer is painted with no plot clip"));
    }
    // A dot layer on a scale of its own that the plot clip cuts keeps its dots where the scale puts them.
    let unclamped = layer_unclamped(plot, y_scale, style.clip);
    let radius = VegaSymbol::radius(style.size);
    let ring = style.ring.as_ref().map(|ring| (ring.interior.as_str(), ring.stroke_width));
    let dots = datums
        .iter()
        .map(|datum| {
            // A facet panel's scatter layer over bars may carry Vega-Lite's own description with no heading, which bind wrote whole.
            let described = datum.tooltip.heads.is_empty() && matches!(plot.panels(), bind::bound::Panels::Grid(_)) && plot.orient() == bind::bound::Orient::Vertical && matches!(plot.x_scale(panel).kind, bind::bound::ScaleKind::Band(_));
            let label = (!datum.tooltip.heads.is_empty() || !datum.tooltip.entries.is_empty()).then(|| if described { Ok(datum.tooltip.text()) } else { hover_label(plot, panel, datum) }).transpose()?;
            let (ring, radius) = light_ring(plot, datum.series, (ring, radius), ground.0);
            let at = dot_at(plot, y_scale, datum, size, pad, unclamped)?;
            let dot = crate::contract::linked(datum.href.as_ref(), style.link_open, layer_point(layer, ring, at, radius, &series_ink(plot, datum.series)?, label.as_deref()).map_err(diag::err_internal)?);
            Ok(crate::contract::haloed(dot, at, radius, style.halo.filter(|_| ring.is_none()), ground.0))
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?
        .concat();
    let group = vec![mark_group("symbol", &format!("layer_{layer}_marks"), dots).map_err(diag::err_internal)?];
    let mut nodes = match clip {
        Some((scope, defined)) if style.clip => crate::knockout::plot_clipped(scope, (size.width, size.height), defined, group),
        _ => group,
    };
    if let Some(labels) = &marks.labels {
        let captions = dot_captions(plot, (layer, panel, panel), size, pad, book)?;
        let mut seats = crate::plot::layer_labels::seats_over(ground.1, &nodes, &[], ground.2);
        let under = crate::plot::annotation::DataMark::plot_marks(ground.1);
        let (seated, repeats) = crate::plot::layer_labels::seat(labels, &captions, (size.width, size.height), &mut seats, (ground.0, &under), (false, radius + style.halo.unwrap_or(0.0), 0.0))?;
        let name = datums.first().and_then(|datum| crate::plot::line_labels::series_names(plot.series()).swap_remove(datum.series));
        crate::plot::layer_labels::warn_left_out(chart_id, (layer - 1, panel), labels, name, (&seated, &repeats));
        nodes.extend(crate::plot::layer_labels::nodes(labels, &captions, &seated, style.link_open, (ground.0, &under))?);
    }
    Ok(nodes)
}

/// Where a dot layer's datum stands on a plot of `size`, its x `pad` px off the edges: a horizontal bar's categories run down
/// its band axis, so a dot centers on its band along the height. Only the value coordinate clamps.
pub(crate) fn dot_at(plot: &bound::Plane, y_scale: usize, datum: &Datum, size: Size, pad: EdgePad, unclamped: bool) -> Result<(f64, f64), Diagnostic> {
    let clamp = |value: f64, extent: f64| if unclamped { value } else { value.clamp(0.0, extent) };
    let y = &linear(&plot.y()[y_scale], "y")?.domain;
    Ok(if plot.orient() == Orient::Horizontal {
        (clamp(pixel(y, datum.y1, 0.0, size.width), size.width), dot_x(plot, &datum.x, size.height, pad)?)
    } else {
        (dot_x(plot, &datum.x, size.width, pad)?, clamp(tear::down(tear::LineTear::on(plot, y_scale).as_ref(), y, datum.y1, size.height), size.height))
    })
}

/// Whether a dot layer's dots keep the place their scale gives them past the plot's edge: on a scale of its own that the plot clip cuts, and
/// over a scatter base, whose shared scale an authored domain can leave a layer's value past
/// (neither is clamped), and under
/// a plot clip of the shared scale (`clamp_unless_clipped`).
fn layer_unclamped(plot: &bound::Plane, y_scale: usize, clipped: bool) -> bool {
    clipped || y_scale >= plot.layer_scales_from() || matches!(plot.layers()[0].mark, Mark::Points { .. })
}

/// The captions of dot layer `layer`'s value labels over panel `rows`' datums, each at its dot on panel `scale`'s y scale, its x `pad` px
/// off the edges.
pub(crate) fn dot_captions(plot: &bound::Plane, (layer, rows, scale): (usize, usize, usize), size: Size, pad: EdgePad, book: &FontBook) -> Result<Vec<crate::plot::layer_labels::Caption>, Diagnostic> {
    let (marks, datums) = layer_of(plot, layer, rows)?;
    let Some(labels) = &marks.labels else { return Ok(Vec::new()) };
    let y_scale = plot.y_scale(marks, scale);
    // A caption stands where its dot does: on a scale of its own that the plot clip cuts, past the plot's edge.
    let unclamped = layer_unclamped(plot, y_scale, matches!(&marks.mark, Mark::Dots(style) if style.clip));
    crate::plot::layer_labels::captions(labels, (rows, datums), size.width, |site| {
        let datum = &datums[site.datum];
        let moved = site.x.as_ref().map(|x| Datum { x: x.clone(), ..datum.clone() });
        Ok((dot_at(plot, y_scale, moved.as_ref().unwrap_or(datum), size, pad, unclamped)?, super::lines::caption_color(plot, datum.series)?))
    }, None, false, book)
}

/// The points a mirror's rule layer draws under a shape channel ([`ghost_symbol`]), one per datum of `marks`
/// in one panel on a plot of `size`, in the point's own fill (an unfilled point's interior). `None` without a
/// shape channel.
pub fn ghost_symbols(plot: &bound::Plane, marks: &MarkLayer, datums: &[Datum], size: Size) -> Result<Option<Node>, Diagnostic> {
    let context = plot.context();
    let Mark::Points { shape: Shape::Channel(scale), .. } = &marks.mark else { return Ok(None) };
    let style = point_style(plot)?;
    let pad = edge_pad(plot)?;
    let symbols = datums
        .iter()
        .map(|datum| {
            let fill = match &style.unfilled {
                Some(Unfilled { interior, .. }) => interior.clone(),
                None => {
                    let fill = plot.series()[datum.series].paint.rgba();
                    dbt_charts_color::rgb01_to_hex(fill.0, fill.1, fill.2)
                }
            };
            let at = (x_at(context, plot.x(), &datum.x, pad, 0.0, size.width)?, y_at(plot, marks.y_scale, datum.y1, size.height)?);
            ghost_symbol(scene_path(&scale.of_row(datum.row).draw(RULE_POINT_AREA)), at, &fill, &datum.tooltip.text()).map_err(diag::err_internal)
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    ghost_symbol_layer(symbols).map(Some).map_err(diag::err_internal)
}

/// The `stroke-miterlimit` a stroked glyph carries: Vega's 10 where a corner is sharp enough that the SVG
/// default of 4 would bevel it, which only the wedge's tip is (`scatter_shape.rs`: `miter_limit`).
pub(crate) fn miter_limit(symbol: VegaSymbol) -> Option<&'static str> {
    (symbol == VegaSymbol::Wedge).then_some("10")
}

/// Where a point mark of a layer over bars on a time scale stands on a plot `width` across: on its instant, or at the middle
/// of the bucket its bar spans, so a combo chart's line meets its bars' centers (`TimeX::anchors`).
pub(crate) fn bars_time_x(plot: &bound::Plane, instant: &bind::time_axis::Instant, width: f64) -> Result<f64, Diagnostic> {
    let (ScaleKind::Time(domain), Some(bars)) = (&plot.x().kind, &plot.mark_style().bars) else {
        return Err(diag::err_internal("a time x under bars"));
    };
    let time = bars.time.as_ref().ok_or_else(|| diag::err_internal("bars on a time scale carry their sizing"))?;
    let bucketed = time.sizing == bound::TimeSizing::Bucket;
    let extent = super::time_axis::day_extent(domain, bucketed);
    let at = |day: f64| super::time_axis::x_on_range(extent, time.pad, day, width);
    match (bucketed, instant.end) {
        (true, Some(end)) => Ok(at(instant.pos) + (at(end) - at(instant.pos)) / 2.0),
        (true, None) => Err(diag::err_internal("a bucketed bar's instant has its bucket's end")),
        (false, _) => Ok(at(instant.pos)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use board_model::primitives::{AreaRange, SizeScaleStyle, SizeScaleType};

    /// The pinned size-scale area cases.
    #[test]
    fn size_scale_area_maps_the_shared_cases() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../../fixtures/size-scale/cases.json")).unwrap();
        for case in cases["cases"].as_array().unwrap() {
            let num = |v: &serde_json::Value| v.as_f64().unwrap();
            let range = case["range"].as_array().unwrap();
            let domain = case["domain"].as_array().unwrap();
            let r#type = match case["type"].as_str().unwrap() {
                "linear" => SizeScaleType::Linear,
                "sqrt" => SizeScaleType::Sqrt,
                _ => SizeScaleType::Log,
            };
            let size = SizeScale {
                title: String::new(),
                domain: bind::bound::SizeDomain::of([num(&domain[0]), num(&domain[1])], r#type),
                format: bind::formats::ResolvedFormat::default(),
                style: SizeScaleStyle { range: AreaRange { low: num(&range[0]), high: num(&range[1]) }, r#type },
                by_row: Default::default(),
                footnote: None,
            };
            let area = size.area(num(&case["value"]));
            assert!((area - num(&case["area"])).abs() < 1e-9, "{case}: drew {area}");
        }
    }
}
