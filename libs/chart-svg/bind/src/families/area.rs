//! Area: one filled region under the line of `families::line`, on the same time x and quantitative y. The
//! rows, the axes, the zero verdict, the hover text and the edge line are the line's laws (`line::plotted`,
//! `Kind::Area`); what is the area's own is the fill (`bound::AreaStyle`, `_resolve_area`): its opacity,
//! backdrop, the curve both share, and the edge's stroke and halo.
//!
//! One series always takes production's `stacked` recipe (`on_stacked_recipe`): its opacity, perimeter stroke
//! and halo replace the overlap recipe's; a `color:` keeps the overlap recipe, one translucent fill per series,
//! unless `style.stack` piles them: a pile takes the `stacked` recipe too, each series a solid band whose edge is
//! its perimeter (`line::pile`). What the bind does not model refuses by name: layers, conditional rules,
//! a stack of one series, a stack in small multiples, and a `pattern:` with a list `y:` or under `multiples:`. A `pattern:` that names no axis is
//! the series field, as a `color:` is; the chart's tiles are `layout::pattern`'s.
//! `tests/it/area.rs` replays `area_production.json`, recorded by `record_area_bind.py`.

use board_model::board::Board;
use board_model::chart::{AreaChart, Columns};
use board_model::ids::ChartId;
use board_model::primitives::{LineCap, LineJoin, LinkOpen};
use board_model::style::area::AreaChartMarksStyle;
use board_model::style::bar::StackMode;
use diagnostic::{codes, diag, Diagnostic};
use model_core::Engine;

use crate::bound::{self, AreaStyle, EdgeInk, LineStyle, Mark};
use crate::category_colors::CategoryColorScale;
use crate::derived::Placed;
use crate::families::line::{attempt_labels, authored_point_size, bind_plotted, dashes_of, drawn_labels, drawn_rules, failure_card, ink_of, layer_curve, layer_point_paint_unported, line_layers, read_stroke, refuse_unported, series_color, shape_curve, value_labels_unported, wide_series, Kind, Pile};
use crate::run::RunResult;

/// The fields of an area chart this bind does not model, each with whether the chart sets it.
fn chart_fields(chart: &AreaChart) -> [(&'static str, bool); 1] {
    let fields = &chart.cartesian;
    [
        ("a list `y:` and `annotations:`", matches!(fields.y, Some(Columns::Many(_))) && !chart.annotations.is_empty()),
    ]
}

/// The area's walked leaves as production's resolve bakes them (`_resolve_area`). A chart that overlaps series
/// (a `color:`) keeps the overlap recipe: the fill's own opacity under `marks.line`'s stroke, adaptive width and
/// halo. A single series takes the `stacked` recipe instead (`on_stacked_recipe`): its opacity, perimeter
/// stroke and halo. A leaf production reads and this does not model refuses by name.
fn area_style(id: &ChartId, chart: &AreaChart) -> Result<Mark, Diagnostic> {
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
        let edge = LineStyle { ink: ink_of(&line.stroke.color), point_size: authored_point_size(&marks.point.size), ..read_stroke("line", &line.stroke, curve, line.halo_multiplier, (LineCap::Butt, LineJoin::Miter))? };
        return Ok(Mark::Areas(AreaStyle { stacked: false, opacity: fill.opacity.get(), backdrop: fill.backdrop, edge, scoped: false, clip: false }));
    }
    let stacked = &fill.stacked;
    let stroke = &stacked.stroke;
    let dash = bound::Dash::authored(dashes_of("line", stroke)?);
    // Production's single-series resolve drops an `auto` leaf and refuses the stroke for lacking it: the edge
    // is a separator, never density-derived, and an unset cap or join would spike each vertex.
    let incomplete = || diag::err_area_stacked_stroke_incomplete(id.as_str());
    let width = match stroke.width {
        Engine::Rule(_) => return Err(incomplete()),
        Engine::Value(width) => Some(width.get()),
    };
    let (Some(Engine::Value(cap)), Some(Engine::Value(join))) = (&stroke.cap, &stroke.join) else { return Err(incomplete()) };
    let edge = LineStyle { halo_multiplier: stacked.halo_multiplier, curve, width, dash, point_size: authored_point_size(&marks.point.size), cap: *cap, join: *join, connect: false, x_padding: 0.0, ink: ink_of(&stroke.color), point_color: None, ring: None, labels: None, link_open: LinkOpen::Page, clip: false, cut: None, patches: Default::default(), point_ceiling: None, band_step: None };
    // A pile paints each band's perimeter in the stroke's own color, which production's resolve requires of it.
    if piled && edge.ink == EdgeInk::Series {
        return Err(Diagnostic::refused("area: stacked area's line_mark.stroke.color is required"));
    }
    Ok(Mark::Areas(AreaStyle { stacked: piled, opacity: stacked.opacity, backdrop: fill.backdrop, edge, scoped: false, clip: false }))
}

/// The area mark of a bar's `type: area` layer (`_resolve_one_layer`): the fill's opacity and curve, and the edge line's
/// stroke, which a layer draws without a halo and, absent a cap or join, as the SVG does. The fill's `color` is never
/// read: an area layer's fill always comes from the palette (`_authored_ink`). A leaf production reads and this does
/// not model refuses by name.
pub(crate) fn layer_style(marks: &AreaChartMarksStyle) -> Result<AreaStyle, Diagnostic> {
    refuse_unported(Kind::Area, &[value_labels_unported(&marks.line.labels.base.visible, &marks.point.labels.base.visible), layer_point_paint_unported(&marks.point)])?;
    let curve = match &marks.area.curve {
        Engine::Rule(_) => d3rs::shape::Curve::Linear,
        Engine::Value(curve) => layer_curve(Kind::Area, *curve)?,
    };
    let stroke = &marks.line.stroke;
    let edge = LineStyle { ink: ink_of(&stroke.color), point_size: authored_point_size(&marks.point.size), ..read_stroke("layer", stroke, curve, 0.0, (LineCap::Butt, LineJoin::Miter))? };
    Ok(AreaStyle { stacked: false, opacity: marks.area.opacity.get(), backdrop: marks.area.backdrop, edge, scoped: false, clip: false })
}

/// `chart` bound over its run, in the style of the board body that places it (see `line::bind`).
pub fn bind(id: &ChartId, chart: &AreaChart, board: &Board, run: &RunResult, placed: &Placed<'_>, scales: &[CategoryColorScale]) -> Result<bound::Chart, Diagnostic> {
    let host = crate::layer_checks::Host { family: crate::layer_checks::Family::Area, fields: &chart.cartesian, horizontal: false, y_start: None };
    crate::layer_checks::check_layers(id, board, &host, &crate::layers::drawn_layers(&chart.layers), run, placed)?;
    refuse_unported(Kind::Area, &chart_fields(chart))?;
    let layer = match area_style(id, chart) {
        Err(error) if error.code == codes::ERR_AREA_STACKED_STROKE_INCOMPLETE.id => return Ok(failure_card(id, error)),
        other => other?,
    };
    let pile = (chart.style.stack != StackMode::None).then_some(Pile { mode: chart.style.stack, order: chart.style.series_order });
    // An area's band step hardcodes `connect=True` (`_apply_area_step_band`).
    bind_plotted(Kind::Area, id, &chart.cartesian, &chart.annotations, &line_layers(Kind::Area, &chart.layers)?, layer, &chart.style.cartesian.support_table, pile, chart.pattern.pattern.as_ref().map(|column| column.as_str()), drawn_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels), None, &chart.tooltip.tooltip, &drawn_rules(&chart.style.conditional), board, run, placed, scales, None, attempt_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels))
}
