//! Area: one filled region under the line of `families::line`, on the same time x and quantitative y. The
//! rows, the axes, the zero verdict, the hover text and the edge line are the line's laws (`line::plotted`,
//! `Kind::Area`); what is the area's own is the fill (`bound::AreaStyle`): its opacity,
//! backdrop, the curve both share, and the edge's stroke and halo.
//!
//! One series always takes the engine's `stacked` recipe (`on_stacked_recipe`): its opacity, perimeter stroke
//! and halo replace the overlap recipe's; a `color:` keeps the overlap recipe, one translucent fill per series,
//! unless `style.stack` piles them: a pile takes the `stacked` recipe too, each series a solid band whose edge is
//! its perimeter (`line::pile`). What the bind does not model refuses by name: layers, conditional rules,
//! a stack of one series, a stack in small multiples, and a `pattern:` with a list `y:` or under `multiples:`. A `pattern:` that names no axis is
//! the series field, as a `color:` is; the chart's tiles are `layout::pattern`'s.
//! `tests/it/area.rs` replays `area_recording.json`.

use board_model::style::marks::{LabelAnchor, LabelVisible};
use board_model::board::Board;
use board_model::chart::AreaChart;
use board_model::ids::ChartId;
use board_model::primitives::{LineCap, LineJoin, LinkOpen};
use board_model::style::area::AreaChartMarksStyle;
use board_model::style::marks::PointLabelsStyle;
use board_model::style::bar::StackMode;
use board_model::style::marks::labels_drawn;
use diagnostic::{codes, diag, refuse, Diagnostic};
use model_core::Engine;

use crate::bound::{self, AreaStyle, EdgeInk, LineStyle, Mark};
use crate::category_colors::CategoryColorScale;
use crate::derived::Placed;
use crate::layers;
use crate::families::line::{attempt_labels, bind_plotted, dashes_of, drawn_labels, drawn_rules, failure_card, ink_of, labels_unplaced, lone_band, pointed, read_stroke, series_color, shape_curve, wide_series, Kind, Pile};
use crate::run::RunResult;

/// The area's walked leaves as the engine's resolve bakes them. A chart that overlaps series
/// (a `color:`) keeps the overlap recipe: the fill's own opacity under `marks.line`'s stroke, adaptive width and
/// halo. A single series takes the `stacked` recipe instead (`on_stacked_recipe`): its opacity, perimeter
/// stroke and halo. A leaf the engine reads and this does not model refuses by name.
fn area_style(id: &ChartId, chart: &AreaChart, banded: bool) -> Result<Mark, Diagnostic> {
    let marks = &chart.style.marks;
    let fill = &marks.area;
    let curve = match &fill.curve {
        // `auto` is the palette's, which the line and the area both take as the series fill.
        Engine::Rule(_) => d3rs::shape::Curve::Linear,
        Engine::Value(curve) => shape_curve(*curve),
    };
    // Band count, not y's spelling, is the question: a one-measure list draws one band (`is_single_series`). A pile
    // takes the `stacked` recipe whatever its band count (`is_stacked`).
    let piled = chart.style.stack != StackMode::None;
    let overlaps = !piled && (series_color(&chart.cartesian, chart.pattern.pattern.as_ref().map(|column| column.as_str())).is_some() || wide_series(&chart.cartesian.y) || !chart.layers.is_empty());
    if overlaps {
        let line = &marks.line;
        let edge = pointed(LineStyle { ink: ink_of(&line.stroke.color), ..read_stroke(&line.stroke, curve, line.halo_pad, (LineCap::Butt, LineJoin::Miter))? }, &marks.point)?;
        return Ok(Mark::Areas(AreaStyle { stacked: false, opacity: if banded { 1.0 } else { fill.opacity.get() }, backdrop: fill.backdrop, edge, scoped: false, clip: false, total: None, flank_dot: None }));
    }
    let stacked = &fill.stacked;
    let stroke = &stacked.stroke;
    let dash = bound::Dash::authored(dashes_of(stroke));
    // The engine's single-series resolve drops an `auto` leaf and refuses the stroke for lacking it: the edge
    // is a separator, never density-derived, and an unset cap or join would spike each vertex.
    let incomplete = || diag::err_area_stacked_stroke_incomplete(id.as_str());
    let width = match stroke.width {
        Engine::Rule(_) => return Err(incomplete()),
        Engine::Value(width) => Some(width.get()),
    };
    let (Some(Engine::Value(cap)), Some(Engine::Value(join))) = (&stroke.cap, &stroke.join) else { return Err(incomplete()) };
    let edge = LineStyle { halo_pad: stacked.halo_pad, curve, width, dash, point_size: None, cap: *cap, join: *join, connect: false, x_padding: 0.0, ink: ink_of(&stroke.color), point_color: None, ring: None, point_opacity: None, point_stroke_width: None, labels: None, link_open: LinkOpen::Page, clip: false, cut: None, patches: Default::default(), point_ceiling: None, band_step: None, unfit_dash: None, fill_between: None };
    let edge = pointed(edge, &marks.point)?;
    // A pile paints each band's perimeter in the stroke's own color, which the engine's resolve requires of it.
    if piled && edge.ink == EdgeInk::Series {
        return Err(Diagnostic::refused("area: stacked area's line_mark.stroke.color is required"));
    }
    Ok(Mark::Areas(AreaStyle { stacked: piled, opacity: stacked.opacity, backdrop: fill.backdrop, edge, scoped: false, clip: false, total: (chart.style.stack == StackMode::Zero && labels_drawn(&fill.total_label.visible)).then(|| Box::new(fill.total_label.clone())), flank_dot: None }))
}

/// The area mark of a bar's `type: area` layer: the fill's opacity and curve, and the edge line's
/// stroke, which a layer draws without a halo and, absent a cap or join, as the SVG does. The fill's `color` is never
/// read: an area layer's fill always comes from the palette. A leaf the engine reads and this does
/// not model refuses by name.
pub(crate) fn layer_style(marks: &AreaChartMarksStyle, band: bool) -> Result<AreaStyle, Diagnostic> {
    let curve = match &marks.area.curve {
        Engine::Rule(_) => d3rs::shape::Curve::Linear,
        Engine::Value(curve) => shape_curve(*curve),
    };
    let stroke = &marks.line.stroke;
    // An area layer's step over a band x is always connected.
    let band_step = (band && curve == d3rs::shape::Curve::Step).then_some(bound::BandStep { dated: false, disconnected: false, share: 1.0, cap: LineCap::Butt });
    let edge = pointed(LineStyle { ink: ink_of(&stroke.color), band_step, ..read_stroke(stroke, curve, 0.0, (LineCap::Butt, LineJoin::Miter))? }, &marks.point)?;
    Ok(AreaStyle { stacked: false, opacity: marks.area.opacity.get(), backdrop: marks.area.backdrop, edge, scoped: false, clip: false, total: None, flank_dot: None })
}

/// The value labels an area layer draws, as a line layer's (`layer_drawn_labels`).
pub(crate) fn layer_drawn_labels(marks: &AreaChartMarksStyle) -> Option<PointLabelsStyle> {
    drawn_labels(&marks.line.labels, &marks.point.labels).cloned()
}

/// `chart` bound over its run, in the style of the board body that places it (see `line::bind`).
pub fn bind(id: &ChartId, chart: &AreaChart, board: &Board, run: &RunResult, placed: &Placed<'_>, scales: &[CategoryColorScale]) -> Result<bound::Chart, Diagnostic> {
    let host = crate::layer_checks::Host { family: crate::layer_checks::Family::Area, fields: &chart.cartesian, horizontal: false, y_start: None };
    crate::layer_checks::check_layers(id, board, &host, &crate::layers::drawn_layers(&chart.layers), run, placed)?;
    crate::layer_checks::base_labels_field(id, &host, &[chart.style.marks.line.labels.base.field.as_deref(), chart.style.marks.point.labels.base.field.as_deref()], &crate::layers::drawn_layers(&chart.layers), run, placed)?;
    // A theme turns totals on for every area; only a `zero` stack has a total to print (`area_style`).
    let totaled = chart.style.stack == StackMode::Zero && labels_drawn(&chart.style.marks.area.total_label.visible);
    let positioned = drawn_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels).is_some_and(|labels| !labels_unplaced(labels));
    if totaled && positioned {
        return Err(Diagnostic::refused(refuse!("area with total_label beside positioned value labels is not supported")));
    }
    // The band's lightest-rung pattern (`hollowed`) is opaque; its see-through ink is the theme with no ladder.
    let drawn = layers::drawn_layers(&chart.layers);
    let banded = placed.style.palettes.contains_key(crate::pattern::FILL_CATEGORY) && lone_band(&chart.cartesian, chart.pattern.pattern.as_ref().map(|column| column.as_str()), !drawn.is_empty(), chart.style.stack != StackMode::None);
    let layer = match area_style(id, chart, banded) {
        Err(error) if error.code == codes::ERR_AREA_STACKED_STROKE_INCOMPLETE.id => return Ok(failure_card(id, error)),
        other => other?,
    };
    let pile = (chart.style.stack != StackMode::None).then_some(Pile { mode: chart.style.stack, order: chart.style.series_order });
    let lone = pile.is_none() && series_color(&chart.cartesian, chart.pattern.pattern.as_ref().map(|column| column.as_str())).is_none() && !wide_series(&chart.cartesian.y) && chart.layers.is_empty();
    let labels = drawn_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels);
    let mut layer = layer;
    let mut labels = labels.cloned();
    if let Mark::Areas(area) = &mut layer {
        let flanked = lone && labels.as_ref().is_some_and(labels_unplaced) && labels_drawn(&chart.style.marks.area.total_label.visible);
        let line = &chart.style.marks.line;
        let width = match line.stroke.width {
            Engine::Rule(_) => None,
            Engine::Value(width) => Some(width.get()),
        };
        // A lone area names its high and low beside its ends, unless the chart says which values print. Only where the
        // resolved anchors are the ends alone: a theme asking for anything else gets what it asked for.
        let mut extremes = false;
        if let Some(Engine::Value(LabelVisible::Anchors(anchors))) = labels.as_mut().map(|labels| &mut labels.base.visible) {
            if flanked && !placed.authored("area_labels") && *anchors == [LabelAnchor::First, LabelAnchor::Last] {
                anchors.extend([LabelAnchor::Max, LabelAnchor::Min]);
                extremes = true;
            }
        }
        area.flank_dot = flanked.then_some(bound::EndDot { width, halo_pad: line.halo_pad, extremes });
    }
    // An area's band step hardcodes `connect=True`.
    bind_plotted(Kind::Area, id, &chart.cartesian, &chart.annotations, &layers::drawn_layers(&chart.layers), layer, &chart.style.cartesian.support_table, pile, chart.pattern.pattern.as_ref().map(|column| column.as_str()), labels.as_ref(), None, &chart.tooltip.tooltip, &drawn_rules(&chart.style.conditional), board, run, placed, scales, None, attempt_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels))
}
