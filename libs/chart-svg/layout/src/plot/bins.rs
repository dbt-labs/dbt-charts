//! A histogram layer's marks in plot-local coordinates: one stack per populated bin, a segment per series, as
//! laid out in `histogram/layout.rs` (`bar_edges`, `stack_segment`). A bin spans its edges on the
//! linear x scale and its stack fills `band_width` of that span (`bucket_bar_extent`); the stack's top corners
//! take the authored radius, held to a quarter of its width and half its height (`bar_corner_radius`), and a
//! segment that reaches into the curve follows it. A null color's segment is unfilled (Vega leaves it under its
//! root group's `fill: none`). Bind draws bins only on a linear x of fixed ladder, so anything else reaching
//! the painter is an engine bug. A datum that carries an `href` is wrapped in its `<a>`, its mirror rule too
//! (`href::linked`).

use bind::bound::{Datum, Mark, MarkLayer, Plane, Pos, SeriesKey};
use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Node, PathData, Role};

use crate::contract::{aria_attrs, ghost_layer, ghost_rule, linked, mark_group, GhostRule, GhostRun, ItemRole};
use crate::geom::Size;
use crate::plot::points::linear;
use crate::plot::value_axis::pixel;

/// A bar a bucket draws is never narrower than this (`MIN_BAR_PX`).
const MIN_BAR_PX: f64 = 1.0;

/// A corner is at most this share of the bar's width (`BAR_CORNER_THICKNESS_SHARE`).
const CORNER_THICKNESS_SHARE: f64 = 0.25;

/// Days a bucket spans in the reference month Vega-Lite sizes a grouped bar's offset scale against;
/// probe-pinned per grain by the `bar-continuous-time-x` grouped fixtures (month, quarter, year, week, day).
pub fn canonical_days(unit: bind::temporal::TimeUnit) -> f64 {
    use bind::temporal::TimeUnit;
    match unit {
        TimeUnit::Year => 365.0,
        TimeUnit::YearQuarter => 90.0,
        TimeUnit::YearMonth => 31.0,
        TimeUnit::YearWeek => 7.0,
        TimeUnit::YearMonthDate => 1.0,
    }
}

/// The reference bucket a grouped time bar's offset scale divides: the grain's canonical days, scaled by the pixels
/// `span` the first bucket covers over its days `[start, end)`.
pub fn bucket_reference(unit: bind::temporal::TimeUnit, span: f64, start: f64, end: f64) -> f64 {
    canonical_days(unit) * span / (end.floor() - start.floor())
}

/// The grouped columns of a time bucket as `(step, width, pad)`: Vega-Lite divides `0.8` of the grain's `reference`
/// bucket among `slots` series, ignoring the mark's `band_width`, and widens each column by the overlap's `steps`.
pub fn offset_columns(reference: f64, slots: usize, steps: f64) -> (f64, f64, f64) {
    let step = 0.8 * reference / slots as f64;
    let width = steps * step;
    (step, width, 0.1 * reference + (step - width) / 2.0)
}

/// A time bucket's bar as `(left, width)` over its pixel edges `[start, end]`: its inner `band_width` share,
/// offset by Vega-Lite so it is `span * band_width - 1` wide. A bucket whose bar would be under a pixel wide draws
/// whole, a pixel wide at least, so a dense series stays visible.
pub fn bucket_bar_extent(start: f64, end: f64, band_width: f64) -> (f64, f64) {
    let span = (end - start).abs();
    if span * band_width - 1.0 < MIN_BAR_PX {
        return (start.min(end), span.max(MIN_BAR_PX));
    }
    let edge = (1.0 - band_width) / 2.0;
    let (from, to) = (start + (1.0 - edge) * span, start + edge * span + 1.0);
    (from.min(to), (to - from).abs())
}

/// The segment from `top` down to `bottom` over `[x, x + w]`, of a stack whose top is `stack_top` and whose top
/// corners are rounded by `r`: a rect, or, where it reaches into the curve, the path that follows the clip's
/// corner circles centered `r` below the stack's top and `r` in from each side, down to where the curve ends
/// and straight below it.
fn stack_segment(role: Role, (x, w): (f64, f64), (top, bottom): (f64, f64), (stack_top, r): (f64, f64), attrs: Attrs) -> Node {
    if r <= 0.0 || top >= stack_top + r {
        return Node::rect(role, (x, top, w, bottom - top), attrs);
    }
    let arc_end = bottom.min(stack_top + r);
    let side = |y: f64| r - (r * r - (stack_top + r - y).powi(2)).max(0.0).sqrt();
    let x2 = x + w;
    let straight = bottom > arc_end;
    let start = if straight {
        PathData::new().move_to(x, bottom).line_to(x, arc_end)
    } else {
        PathData::new().move_to(x + side(arc_end), arc_end)
    };
    let d = start.arc_to(r, true, x + side(top), top).line_to(x2 - side(top), top).arc_to(r, true, x2 - side(arc_end), arc_end);
    let d = if straight { d.line_to(x2 - side(arc_end), bottom) } else { d };
    Node::path(role, d.close(), attrs)
}

/// The datums of `marks`, the plot's layer `layer`, in one panel on a plot of `size`, under the plot's bin
/// style: each bin's segments are contiguous, base first. `group` is the mark group's name. A mirrored count
/// axis adds the invisible rule layer a mirror draws after the marks: a rule per segment at the bin's
/// center and the segment's own count (the rules do not stack), described as its bar, stroked in the segment's
/// fill on a colored chart and in the count labels' ink otherwise.
pub fn bins(plot: &Plane, layer: usize, marks: &MarkLayer, datums: &[Datum], size: Size, (group, chart_id): (&str, &str)) -> Result<(Vec<Node>, Option<Node>), Diagnostic> {
    if marks.mark != Mark::Bins {
        return Err(diag::err_internal(format!("bins painting a {:?} layer", marks.mark)));
    }
    let Some(style) = &plot.mark_style().bins else {
        return Err(diag::err_internal("a bin layer on a plot with no bin style"));
    };
    let y = &linear(&plot.y()[marks.y_scale], "y")?.domain;
    let mirrored = plot.axis_styles().y[marks.y_scale].mirror;
    let patterns = crate::plot::patterns::plan(plot, chart_id)?;
    let paints = crate::plot::patterns::series_paints(&patterns, plot)?;
    // One tile size fits the narrowest bin, as a bar chart's fits its narrowest bar.
    if let Some(widest) = datums.chunk_by(|a, b| a.row == b.row).map(|stack| match stack[0].x {
        Pos::Span(start, end) => linear(plot.x(), "x").map(|x| bucket_bar_extent(pixel(&x.domain, start, 0.0, size.width), pixel(&x.domain, end, 0.0, size.width), style.band_width).1),
        _ => Ok(f64::INFINITY),
    }).collect::<Result<Vec<_>, _>>()?.into_iter().reduce(f64::min) {
        patterns.fit_tiles(widest);
    }
    let (mut bars, mut ghosts) = (Vec::new(), Vec::new());
    for stack in datums.chunk_by(|a, b| a.row == b.row) {
        // A bin stands on a numeric x; a plot over no numbers has none to draw.
        let x = &linear(plot.x(), "x")?.domain;
        let Pos::Span(start, end) = stack[0].x else {
            return Err(diag::err_internal(format!("a bin at x {:?}", stack[0].x)));
        };
        let y0 = stack[0].y0;
        if y0 != 0.0 {
            return Err(diag::err_internal(format!("a bin that starts at {y0}, not at the count axis's zero")));
        }
        let (left, width) = bucket_bar_extent(pixel(x, start, 0.0, size.width), pixel(x, end, 0.0, size.width), style.band_width);
        let stack_top = pixel(y, stack[stack.len() - 1].y1, size.height, 0.0);
        let radius = style.radius.min(CORNER_THICKNESS_SHARE * width).min((size.height - stack_top) / 2.0);
        for datum in stack {
            // An undrawn segment (a continuous color's null) still stacks, and the stack's top counts it.
            if !datum.defined {
                continue;
            }
            let fill = plot.series()[datum.series].paint.rgba();
            let edges = (pixel(y, datum.y1, size.height, 0.0), pixel(y, datum.y0, size.height, 0.0));
            // A transparent series (a nominal color's null) is unfilled.
            let mark = if fill.3 == 0.0 {
                None
            } else if fill.3 != 1.0 {
                return Err(diag::err_internal(format!("a translucent bin fill {fill:?}")));
            } else {
                Some(paints[datum.series].for_mark(width.min(edges.1 - edges.0), "none", 0.0))
            };
            let fill = mark.as_ref().map_or("none".to_string(), |mark| mark.fill.clone());
            let attrs = Attrs::new()
                .set("fill", fill.as_str())
                .quick_some("data-dbt-ink", mark.as_ref().and_then(|mark| mark.ink.as_deref()));
            let attrs = if mark.is_some() && style.border_width > 0.0 {
                attrs.set("stroke", style.border.as_str()).num("stroke-width", style.border_width)
            } else {
                attrs.set("stroke-width", "0")
            }
                .extend(aria_attrs(Some(&datum.tooltip.text()), ItemRole::Bar).map_err(diag::err_internal)?);
            let role = Role::Mark { layer, series: None, datum: Some(datum.row.0) };
            bars.push(linked(datum.href.as_ref(), style.link_open, stack_segment(role, (left, width), edges, (stack_top, radius), attrs)));
            if mirrored {
                let stroke = if matches!(plot.series()[datum.series].key, SeriesKey::Value(_)) {
                    mark.as_ref().and_then(|mark| mark.ink.clone()).unwrap_or_else(|| fill.clone())
                } else {
                    let Some(labels) = &plot.axis_styles().y[marks.y_scale].labels else {
                        return Err(diag::err_internal("a mirrored count axis with no labels"));
                    };
                    labels.face.color.clone()
                };
                let (center, count) = ((pixel(x, start, 0.0, size.width) + pixel(x, end, 0.0, size.width)) / 2.0, pixel(y, datum.y1 - datum.y0, size.height, 0.0));
                ghosts.push((datum.tooltip.text(), center, count, stroke, datum.href.as_ref()));
            }
        }
    }
    let mut nodes = vec![mark_group("rect", group, bars).map_err(diag::err_internal)?];
    if mirrored {
        let rules = ghosts
            .iter()
            .map(|(label, x, y, stroke, href)| ghost_rule(&GhostRule { aria: Some(label), x: *x, y: *y, stroke }, GhostRun::Down(size.height)).map(|rule| linked(*href, style.link_open, rule)))
            .collect::<Result<_, _>>()
            .map_err(diag::err_internal)?;
        nodes.push(ghost_layer(rules).map_err(diag::err_internal)?);
    }
    Ok((nodes, patterns.finish(true)?))
}
