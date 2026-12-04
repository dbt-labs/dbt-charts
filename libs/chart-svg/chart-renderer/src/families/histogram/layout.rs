//! Histogram layout: every pixel decision. Vega's `autosize: fit` negotiation runs over the
//! plot rect, both axes' label ink and the legend's box; the bars are Vega-Lite's binned rect
//! positioning over the x scale. Axis and chart titles that overflow are cut here and returned
//! in `Layout.diagnostics`.

use scene::{Attrs, Node, PathData, Role};

use super::bind::{Bound, LegendPaint};
use super::Resolved;
use crate::common::{format_y_label, Labeling, XEdge};
use diagnostic::Diagnostic;
use crate::families::axis_caption::value_axis_caption;
use crate::families::cartesian::{vl_default_tick_count};
use d3rs::scale::Continuous;
use crate::families::color_scale::GradientAt;
use crate::families::heatmap::{flat_label, rotated_label, svg_text_anchor, tick_line, LabelFace};
use crate::families::legend;
use ::layout::chrome::frame::ChartFrame;
use crate::frame::{ChartFrameExt, FrameTitle};
use crate::layout::{IntrinsicWidth, Layout, Rect};
use crate::vega_fit;
use measure::Measure;

/// A histogram fills the width it is given: nothing to hug.
pub fn intrinsic(_bound: &Bound, _measure: &Measure) -> Result<Option<IntrinsicWidth>, Diagnostic> {
    Ok(None)
}

/// A histogram draws in the slot sizing hands it: that slot's height is its natural height at
/// any width, and [`layout`] draws the cell it is given.
pub fn height_for_width(bound: &Bound, _width: f64, _measure: &Measure) -> Result<f64, Diagnostic> {
    Ok(bound.height)
}

/// `(left_edge_px, right_edge_px)` of the rect Vega draws for one bin, given
/// its pixel span `[bin_start_px, bin_end_px]`: the time bucket's bar law
/// (`bucket_bar_extent`).
fn bar_edges(bin_start_px: f64, bin_end_px: f64, band_width: f64) -> (f64, f64) {
    let (left, width) = layout::plot::bins::bucket_bar_extent(bin_start_px, bin_end_px, band_width);
    (left, left + width)
}

/// One stack segment, `(top, bottom)` px at `(x, width)`. A bin's stack is
/// clipped to one rect whose top corners take radius `r` from `stack_top`, so a
/// segment reaching into the curve follows its arc. `None` is a null color's
/// mark, which Vega leaves unfilled under its root group's `fill: none`.
fn stack_segment(
    (x, w): (f64, f64),
    (top, bottom): (f64, f64),
    (stack_top, r): (f64, f64),
    (role, fill): (Role, Option<&str>),
    aria: Attrs,
) -> Node {
    let paint = Attrs::new().set("fill", fill.unwrap_or("none")).set("stroke-width", "0").extend(aria);
    if r <= 0.0 || top >= stack_top + r {
        return Node::rect(role, (x, top, w, bottom - top), paint);
    }
    // The clip's corner circles are centered `r` below the stack top, `r` in
    // from each side; a segment's side runs along the circle down to the
    // curve's end `stack_top + r` and straight below it.
    let arc_end = bottom.min(stack_top + r);
    let side = |y: f64| r - (r * r - (stack_top + r - y).powi(2)).max(0.0).sqrt();
    let x2 = x + w;
    let straight = bottom > arc_end;
    let start = if straight {
        PathData::new().move_to(x, bottom).line_to(x, arc_end)
    } else {
        PathData::new().move_to(x + side(arc_end), arc_end)
    };
    let d = start
        .arc_to(r, true, x + side(top), top)
        .line_to(x2 - side(top), top)
        .arc_to(r, true, x2 - side(arc_end), arc_end);
    let d = if straight { d.line_to(x2 - side(arc_end), bottom) } else { d };
    Node::path(role, d.close(), paint)
}

pub fn layout(bound: &Bound, cell: Rect, measure: &Measure) -> Result<Layout, Diagnostic> {
    let r: &Resolved = &bound.r;
    let fonts = measure.fonts;
    let ax_x = &r.style.axis_x;
    let ax_y = &r.style.axis_y;
    let x_edge = ax_x.x_edge();
    let val_on_right = bound.val_on_right;
    let ghost = &bound.ghost;
    let mirror_active = ghost.is_some();
    let measure_ghost =
        |label: &str| fonts.measure_shaped(label, ax_y.labels.font.family_or("sans-serif"), ax_y.labels.font.size_or(11.0));
    let (bin_start, bin_stop) = bound.x_extent;
    let (max_count, y_domain_max) = (bound.max_count, bound.y_domain_max);
    let x_ticks_domain = &bound.x_ticks;
    let x_tick_labels: &Vec<String> = &{
        let slot = ax_x.labels.format.as_ref();
        let labeling = if x_ticks_domain.is_empty() { Labeling::default() } else { ax_x.labeling(x_ticks_domain, fonts)? };
        x_ticks_domain
            .iter()
            .enumerate()
            .map(|(i, &tv)| {
                let label = format_y_label(tv, labeling.ruler.as_ref(), labeling.tick_label.as_ref(), slot, i, x_ticks_domain.len())
                    .map_err(|e| format!("histogram x label format: {e}"))?;
                ax_x.labels.apply_expr("x", tv, label, i, x_ticks_domain.len())
            })
            .collect::<Result<Vec<String>, String>>()?
    };
    let mut diagnostics = Vec::new();

    // The chart's OWN effective background — see `Resolved::background`.
    let frame = ChartFrame::at_view(
        cell.width,
        cell.height,
        bound.padding.as_ref(),
        bound.board_style.as_ref(),
        r.background.as_str(),
        crate::ViewScale::Continuous,
    )?;

    let y_fmt = ax_y.labels.format.as_ref();
    // The count ladder is drawn at render time; its labels share one tier.
    let y_label_texts = |ticks: &[f64]| -> Result<Vec<String>, String> {
        let labeling = ax_y.labeling(ticks, fonts)?;
        ticks
            .iter()
            .enumerate()
            .map(|(i, &tv)| {
                let label = format_y_label(tv, labeling.ruler.as_ref(), labeling.tick_label.as_ref(), y_fmt, i, ticks.len())?;
                ax_y.labels.apply_expr("y", tv, label, i, ticks.len())
            })
            .collect()
    };
    let unbaked_y_ticks = |plot_h: f64| -> Vec<f64> {
        // The `tickCount` expression, `max(1, min(ceil(height / 40), domain('y')[1]))`: never more
        // ticks than the domain's top count. A nice domain over whole counts tops out whole.
        let count = (vl_default_tick_count(plot_h) as f64)
            .min(y_domain_max)
            .max(1.0) as usize;
        crate::families::cartesian::unbaked_ticks(ax_y, 0.0, y_domain_max, count)
    };

    let title = FrameTitle::new(
        r.title.as_deref(),
        r.subtitle.as_deref(),
        r.style.title_font.as_ref(),
        r.title_style.as_ref(),
        frame.avail_w(),
        fonts,
    )?;
    diagnostics.extend(title.truncations(&r.id));

    let swatch = legend::LegendSymbol::Square(r.style.mark.border.color.as_deref().unwrap_or("none"));
    let symbol_entries: Vec<legend::LegendEntry> = match &bound.legend {
        Some(LegendPaint::Symbols(entries)) if r.legend.visible => entries
            .iter()
            .map(|(label, fill)| legend::LegendEntry { label, fill, symbol: Some(swatch), series_key: None, recede: None, action: None })
            .collect(),
        _ => Vec::new(),
    };
    let symbol_legend = (r.legend.visible
        && matches!(&bound.legend, Some(LegendPaint::Symbols(_)))
        && !(symbol_entries.is_empty() && bound.legend_title.is_empty()))
    .then(|| legend::vega_legend(&symbol_entries, false, &bound.legend_title, &r.legend, fonts))
    .transpose()?;
    let gradient_color = match &bound.legend {
        Some(LegendPaint::Gradient(color)) if r.legend.visible => Some(color),
        _ => None,
    };
    let gradient_id = bound.gradient_id.as_str();
    // The legend's origin in plot coordinates, set on every fit pass (the last
    // is the fitted layout).
    let legend_xy = std::cell::Cell::new((0.0, 0.0));

    let x_font_size = ax_x.labels.font.size_or(11.0);
    let x_family = ax_x.labels.font.family_or("sans-serif");
    let x_label_pad = ax_x.labels.padding.unwrap_or(6.0);
    let x_axis_offset = ax_x.ticks.offset.unwrap_or(0.0);
    let x_ticks_visible = ax_x.ticks.visible.unwrap_or(true);
    let x_tick_len = ax_x.ticks.length.unwrap_or(6.0);
    let x_limit = ax_x.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    let x_label_ws = measure.widths(x_tick_labels, x_family, x_font_size)?;

    let y_font_size = ax_y.labels.font.size_or(11.0);
    let y_family = ax_y.labels.font.family_or("sans-serif");
    let y_label_pad = ax_y.labels.padding.unwrap_or(6.0);
    let y_ticks_visible = ax_y.ticks.visible.unwrap_or(true);
    let y_tick_len = ax_y.ticks.length.unwrap_or(6.0);
    let y_tick_eff = if y_ticks_visible { y_tick_len } else { 0.0 };
    let y_limit = ax_y.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    // The measured shape replaces the themed `labelPadding` with the
    // cover-ladder estimate over the authored domain — the same law `bar.rs` and `line.rs` apply, one function.
    let measured_label_pad = if bound.own_side_measured {
        Some(crate::common::estimated_tick_label_gutter(
            fonts,
            y_family,
            y_font_size,
            y_limit,
            ax_y.tick_label.as_ref(),
            y_fmt,
            ax_y,
            0.0,
            max_count,
        )?)
    } else {
        None
    };
    // Vega anchors a label `tick + labelPadding` from the axis line. The
    // default alignment grows its ink away from the plot, so the gutter adds
    // the widest label; the own-side one grows back toward the plot, so the
    // anchor is the gutter's far edge and the ink adds nothing.
    let y_label_gap = measured_label_pad.unwrap_or(y_label_pad);
    let y_labels_flipped = measured_label_pad.is_some();
    let y_labels_start = val_on_right != y_labels_flipped;
    let y_angle = ax_y.labels.angle.unwrap_or(0.0);
    // Vega-Lite's default label anchor for a rotated y axis; a measured own-side
    // `labelAlign` is authored, so only the baseline follows the angle.
    let y_angle_norm = vega_fit::normalize_angle(y_angle);
    let (vl_align, y_baseline) = vega_fit::vl_y_label_anchor(y_angle_norm, !val_on_right);
    let y_align = if y_labels_flipped || y_angle == 0.0 {
        if y_labels_start { "left" } else { "right" }
    } else {
        vl_align
    };
    // The ghost keeps a measured own-side `labelAlign` verbatim (it is authored,
    // `mirror_axis` copies the primary's axis); otherwise it takes
    // Vega-Lite's default for its own edge.
    let (ghost_default_align, ghost_baseline) = vega_fit::vl_y_label_anchor(y_angle_norm, val_on_right);
    let ghost_align = if y_labels_flipped { y_align } else { ghost_default_align };
    // Labels above their gridlines sit flush to the gutter's outer edge: a right axis ends there, a left axis
    // authored `labels.align: left` starts there. A measured own-side axis already anchors on that edge.
    let y_above = ax_y.labels_above();
    let y_value_baseline = ax_y.value_label_baseline();
    let y_flush = y_above && !y_labels_flipped && (val_on_right || ax_y.labels.align.as_deref() == Some("left"));
    // The value labels' anchor x and align on a plot `pw` wide whose label gutter is `gutter` wide.
    let y_anchor_at = |pw: f64, gutter: f64| -> (f64, &'static str) {
        if y_flush {
            return ::layout::chrome::axis_style::value_label_x(::layout::chrome::axis_style::LabelSide::of(val_on_right, false), true, !val_on_right, pw, y_tick_eff, y_label_gap, y_label_gap + gutter);
        }
        (if val_on_right { pw + y_tick_eff + y_label_gap } else { -(y_tick_eff + y_label_gap) }, y_align)
    };
    // The mirror ghost's anchor x and align when `ghost_w` is its widest label.
    let ghost_anchor_at = |pw: f64, ghost_w: f64| -> (f64, &'static str, &'static str) {
        let x = ::layout::plot::value_axis::ghost_x(val_on_right, y_above, pw, y_tick_eff + y_label_gap, ghost_w);
        match (y_above, val_on_right) {
            (false, _) => (x, ghost_align, ghost_baseline),
            (true, true) => (x, "left", y_value_baseline),
            (true, false) => (x, "right", y_value_baseline),
        }
    };
    // A ghost whose labels start at its x stands on their decimal marks, and reaches the farther by each label's slide.
    let ghost_starts = y_angle == 0.0 && ghost_anchor_at(0.0, 0.0).1 == "left";
    let ghost_slides = |texts: &[String]| -> Result<Vec<f64>, String> {
        match ghost_starts {
            true => ::layout::text_ink::decimal_shifts(&texts.iter().map(String::as_str).collect::<Vec<_>>(), &::bind::formats::locale::active_number_locale().locale, &measure_ghost),
            false => Ok(vec![0.0; texts.len()]),
        }
    };
    let ghost_widths = |ticks: &[f64], labels: &[String], widths: &[f64]| -> Result<Vec<f64>, String> {
        let Some(g) = ghost.as_ref() else { return Ok(Vec::new()) };
        let slides = ghost_slides(&g.texts(ticks, labels)?)?;
        Ok(g.widths(ticks, labels, widths, &measure_ghost)?.into_iter().zip(slides).map(|(width, slide)| width + slide).collect())
    };
    // How far the labels' ink reaches past their anchor, away from the plot
    // (`s = -bounds.x1` for a left axis): the widest label, or the widest
    // rotated ink about each label's own anchor.
    let y_ink_gutter = |widths: &[f64], ticks: &[f64], ph: f64| -> f64 {
        if y_labels_flipped {
            return 0.0;
        }
        if y_angle == 0.0 {
            return widths.iter().cloned().fold(0.0_f64, f64::max).min(y_limit);
        }
        widths
            .iter()
            .zip(ticks)
            .map(|(&w, &tv)| {
                let y = ph * (1.0 - tv / y_domain_max);
                let ink = vega_fit::text_ink(0.0, y, w.min(y_limit), y_font_size, y_align, y_baseline).rotate(y_angle, 0.0, y);
                if val_on_right { ink.x2 } else { -ink.x1 }
            })
            .fold(0.0_f64, f64::max)
    };

    let (x_title_paint, x_cut) =
        crate::common::axis_title_lines(&r.id, "x_label", &bound.x_title, &ax_x.title.font, frame.w, 1.0, fonts)?;
    diagnostics.extend(x_cut);
    let y_title_paint = bound.y_title.as_str();
    let y_title_extra = crate::common::y_title_extra(&ax_y.title, y_title_paint);
    let x_title_extra = crate::common::x_title_extra(&ax_x.title, &x_title_paint);
    let x_title_w = ::layout::chrome::axis_style::widest_title_line(&ax_x.title, &x_title_paint, fonts)?;
    let y_title_w = ::layout::chrome::axis_style::widest_title_line(&ax_y.title, y_title_paint, fonts)?;

    let corner_r = r.style.mark.border.radius;
    let band_width = r.style.mark.band_width;

    let x_flush = crate::families::bar::axes::flush_threshold(ax_x.labels.flush.as_ref())?;
    // Vega's `labelOverlap` thins the bin-edge labels by parity on a plot `pw` wide, as on every
    // other linear axis; the row's height plays no part, so any y serves.
    let x_visible = |pw: f64| -> Vec<bool> {
        let x_scale = Continuous::linear([bin_start, bin_stop], [0.0, pw]);
        crate::families::scatter::visible_tick_labels(x_tick_labels, ax_x.labels.min_gap.unwrap_or(0.0), None, |i| {
            let pos = x_scale.scale(x_ticks_domain[i]);
            let align = crate::families::line::flush_align(pos, pw, x_flush);
            vega_fit::text_ink_rows(pos, 0.0, x_label_ws[i].min(x_limit), x_font_size, align, x_edge.baseline(), crate::text::line_count(&x_tick_labels[i]))
        })
    };
    let mut fit_err: Option<String> = None;
    let m = frame.fit(&title, |pw, ph, b| {
        if fit_err.is_some() {
            return;
        }
        let ink = |b: &mut vega_fit::Bounds| -> Result<(), String> {
            let y_ticks = unbaked_y_ticks(ph);
            let y_labels = y_label_texts(&y_ticks)?;
            let y_label_ws = measure.shaped_widths(&y_labels, y_family, y_font_size)?;
            let y_gutter = y_ink_gutter(&y_label_ws, &y_ticks, ph);
            let ghost_ws = ghost_widths(&y_ticks, &y_labels, &y_label_ws)?;
            // The FREE edge (no value axis) still keeps a minimum
            // breathing room past the plot (`AXIS_FREE_EDGE_PAD`, same
            // small reservation `bar.rs`'s own axis-free edge uses) —
            // probed: the reference's free-edge margin is 2px past an
            // edge-flush label whose own ink stays inside the plot, so
            // this floor is the only source of it. The gutter side
            // mirrors around `pw` when the value axis is on the right.
            let gutter_reserve = y_tick_eff + y_label_gap + y_gutter + y_title_extra;
            if val_on_right {
                b.union(&vega_fit::Bounds::new(-crate::common::AXIS_FREE_EDGE_PAD, 0.0, pw + gutter_reserve, ph));
            } else {
                b.union(&vega_fit::Bounds::new(-gutter_reserve, 0.0, pw + crate::common::AXIS_FREE_EDGE_PAD, ph));
            }
            if y_title_extra > 0.0 {
                let x = if val_on_right { pw + gutter_reserve } else { -gutter_reserve };
                b.union(&vega_fit::Bounds::new(x, ph / 2.0 - y_title_w / 2.0, x, ph / 2.0 + y_title_w / 2.0));
            }
            if mirror_active {
                let ghost_w = ghost_ws.iter().fold(0.0_f64, |w, &lw| w.max(lw.min(y_limit)));
                let (x, align, baseline) = ghost_anchor_at(pw, ghost_w);
                for (&lw, &tv) in ghost_ws.iter().zip(&y_ticks) {
                    let y = ph * (1.0 - tv / y_domain_max);
                    let ink = vega_fit::text_ink(x, y, lw.min(y_limit), y_font_size, align, baseline);
                    b.union(&if y_angle == 0.0 { ink } else { ink.rotate(y_angle, x, y) });
                }
            }
            for ((&lw, &tv), lbl) in y_label_ws.iter().zip(&y_ticks).zip(&y_labels) {
                let (x, align) = y_anchor_at(pw, y_gutter);
                let y = ph * (1.0 - tv / y_domain_max);
                if y_angle == 0.0 {
                    b.union(&vega_fit::text_ink_rows(x, y, lw.min(y_limit), y_font_size, align, y_value_baseline, crate::text::line_count(lbl)));
                } else {
                    let ink = vega_fit::text_ink(x, y, lw.min(y_limit), y_font_size, y_align, y_baseline);
                    b.union(&ink.rotate(y_angle, x, y));
                }
            }
            let row_y = x_edge.at(ph, x_axis_offset + x_label_pad);
            let pass_x_scale = Continuous::linear([bin_start, bin_stop], [0.0, pw]);
            let shown = x_visible(pw);
            for (((&tv, &lw), lbl), _) in x_ticks_domain.iter().zip(x_label_ws.iter()).zip(x_tick_labels).zip(&shown).filter(|(_, &v)| v) {
                let pos = pass_x_scale.scale(tv);
                let align = crate::families::line::flush_align(pos, pw, x_flush);
                b.union(&vega_fit::text_ink_rows(pos, row_y, lw.min(x_limit), x_font_size, align, x_edge.baseline(), crate::text::line_count(lbl)));
            }
            // The x axis's own vertical extent, plot rect included.
            let (mut x_axis_y1, mut x_axis_y2) = match x_edge {
                XEdge::Bottom => (0.0, b.y2.max(ph)),
                XEdge::Top => (b.y1.min(0.0), ph),
            };
            if x_title_extra > 0.0 {
                match x_edge {
                    XEdge::Bottom => x_axis_y2 = ph + (b.y2 - ph).max(0.0) + x_title_extra,
                    XEdge::Top => x_axis_y1 = -((-b.y1).max(0.0) + x_title_extra),
                }
                b.union(&vega_fit::Bounds::new(pw / 2.0 - x_title_w / 2.0, x_axis_y1, pw / 2.0 + x_title_w / 2.0, x_axis_y2));
            }
            // The legend anchors on Vega's `xBounds`/`yBounds`: the plot
            // rect and its axes of that orientation.
            let legend_size = match (&symbol_legend, gradient_color) {
                (Some(lg), _) => Some((lg.box_w, lg.box_h())),
                (None, Some(color)) => {
                    let at = GradientAt::new(&r.legend, r.color_format.as_ref(), color, (pw, ph))?;
                    let legend = at.legend(&r.legend, color, gradient_id, &bound.legend_title, fonts)?;
                    Some((legend.box_width(at.length), legend.height(at.length)))
                }
                (None, None) => None,
            };
            if let Some(size) = legend_size {
                let mut x_bounds = if val_on_right { (0.0, pw + gutter_reserve) } else { (-gutter_reserve, pw) };
                if mirror_active {
                    let far = if val_on_right { -(y_tick_eff + y_label_gap) } else { pw + y_tick_eff + y_label_gap };
                    let reach = ghost_ws.iter().fold(0.0_f64, |w, &lw| w.max(lw.min(y_limit)));
                    x_bounds = if val_on_right { (far - reach, x_bounds.1) } else { (x_bounds.0, far + reach) };
                }
                let origin = legend::legend_origin(&r.legend.position, x_bounds, (x_axis_y1, x_axis_y2), (pw, ph), size);
                legend_xy.set(origin);
                if let Some(reach) = legend::legend_fit_bounds(&r.legend.position, origin, size) {
                    b.union(&reach);
                }
            }
            // Bar rect ink (top corner radius only — never exceeds the
            // straight rect bounds).
            let y0 = ph;
            for bin in &bound.bins {
                let x_scale = Continuous::linear([bin_start, bin_stop], [0.0, pw]);
                let (left, right) = bar_edges(x_scale.scale(bin.start), x_scale.scale(bin.end), band_width);
                let top = ph * (1.0 - bin.count as f64 / y_domain_max);
                b.union(&vega_fit::Bounds::new(left, top.min(y0), right, top.max(y0)));
            }
            Ok(())
        };
        if let Err(e) = ink(b) {
            fit_err = Some(e);
        }
    });
    if let Some(e) = fit_err {
        return Err(e.into());
    }
    let (plot_w, plot_h) = (m.plot_w, m.plot_h);
    let x_scale = Continuous::linear([bin_start, bin_stop], [0.0, plot_w]);
    if ::layout::labels_expr::view::active() {
        use ::layout::labels_expr::view::{register_axis, register_linear, AxisSpec, Orient, Span};
        register_linear("x", bin_start, bin_stop, Span::Width);
        register_linear("y", 0.0, y_domain_max, Span::Height);
        let x_spec = AxisSpec { orient: Orient::Bottom, offset: x_label_pad, shift: 0.0, align: None, baseline: None, angle: 0.0, flush: x_flush, style: ax_x.labels.item_style()? };
        if ax_x.labels.upright() {
            register_axis("x", x_spec);
        }
        if y_angle == 0.0 {
            let orient = if val_on_right { Orient::Right } else { Orient::Left };
            let y_spec = AxisSpec { orient, offset: y_tick_eff + y_label_gap, shift: 0.0, align: Some(y_align), baseline: None, angle: 0.0, flush: None, style: ax_y.labels.item_style()? };
            register_axis("y", y_spec);
        }
    }
    let y_ticks = unbaked_y_ticks(plot_h);
    let y_labels = y_label_texts(&y_ticks)?;
    let y_label_ws = measure.shaped_widths(&y_labels, y_family, y_font_size)?;
    let y_gutter = y_ink_gutter(&y_label_ws, &y_ticks, plot_h);
    let y_pos = |count: f64| plot_h * (1.0 - count / y_domain_max);
    let ghost_ws = ghost_widths(&y_ticks, &y_labels, &y_label_ws)?;
    let ghost_w = ghost_ws.iter().fold(0.0_f64, |w, &lw| w.max(lw.min(y_limit)));
    // `label_edge_x` is the gutter's OUTER edge: the label anchor plus/minus the gutter width, carrying the
    // same +0.5 crisp shift. Under the measured own-side shape the gutter is 0, so the outer edge is the anchor
    // itself (tick plus `labelPadding`). Line's rail-concat left-axis title uses this identical
    // `0.5 - pad - tick - gutter` shape (`line.rs`'s `Shape::RailConcat` arm); the right-axis case mirrors it
    // around `plot_w` with `sign: 1.0`.
    let (label_edge_x, sign) = if val_on_right {
        (plot_w + 0.5 + y_tick_eff + y_label_gap + y_gutter, 1.0)
    } else {
        (0.5 - y_tick_eff - y_label_gap - y_gutter, -1.0)
    };
    // Where above-gridline labels sit flush and the gridlines run out to.
    let y_label_edges: Vec<f64> = if y_above {
        let ghost_edge = mirror_active.then(|| ghost_anchor_at(plot_w, ghost_w).0 + 0.5);
        std::iter::once(label_edge_x).chain(ghost_edge).collect()
    } else {
        Vec::new()
    };

    let (group_x, group_y) = frame.origin(&m);
    let mut body = title.nodes(m.title_pos, (group_x, group_y));
    let mut plot = Vec::new();

    if ax_y.grid.visible.unwrap_or(false) {
        let gc = crate::common::required_ink(ax_y.grid.color.as_deref(), "histogram", "axis_y.grid.color")?;
        let gw = ax_y.grid.width.unwrap_or(1.0);
        let go = ax_y.grid.opacity.unwrap_or(1.0);
        // The gridline on the axis edge also reaches under the outermost tick strokes.
        let (floor_x1, floor_x2) =
            crate::common::floor_rule_span(plot_w, ax_x, x_ticks_visible, x_ticks_domain.iter().map(|&tv| crate::common::tick_round(x_scale.scale(tv))));
        let lines = y_ticks
            .iter()
            .map(|&tv| {
                let gy = crate::common::tick_round(y_pos(tv));
                let (x1, x2) = if crate::common::rule_on_edge([gy - 0.5], x_edge.edge_y(plot_h)) {
                    (floor_x1.min(0.5), floor_x2.max(plot_w + 0.5))
                } else {
                    (0.5, plot_w + 0.5)
                };
                let (x1, x2) = crate::common::reach_label_edges((x1, x2), &y_label_edges);
                crate::dash::line(Role::Grid, (x1, gy), (x2, gy), ax_y.grid.stroke(gc, gw).num("opacity", go))
            })
            .collect();
        plot.push(::layout::contract::grid_group(lines));
    }

    // Bars: an empty bin has no segments.
    let mut marks = Vec::new();
    // The mirror's invisible rule layer carries each segment's label at its own count (the rules do not stack).
    let mut ghosts: Vec<(&str, f64, f64, &str, Option<&str>)> = Vec::new();
    for (datum, bin) in bound.bins.iter().enumerate().filter(|(_, b)| b.count > 0) {
        let (left, right) = bar_edges(x_scale.scale(bin.start), x_scale.scale(bin.end), band_width);
        // One rounded clip over the whole stack: it rounds the stack's top
        // corners, and a segment inside the curve follows it.
        let stack_h = plot_h - y_pos(bin.count as f64);
        let corner = crate::common::bar_corner_radius(corner_r, right - left, stack_h);
        let stack_top = y_pos(bin.count as f64);
        let piled = ::bind::stack::zero_piles(bin.segments.iter().map(|segment| ((), segment.n as f64)));
        for (segment, (below, end)) in bin.segments.iter().zip(piled) {
            let bottom = y_pos(below);
            let top = y_pos(end);
            let Some(mark) = &segment.mark else { continue };
            let aria = ::layout::contract::aria_attrs(Some(&mark.label), ::layout::contract::ItemRole::Bar)?;
            let role = Role::Mark { layer: 0, series: None, datum: Some(datum) };
            let rect = stack_segment((left, right - left), (top, bottom), (stack_top, corner), (role, mark.fill.as_deref()), aria);
            marks.push(crate::href::linked(r.link_open.anchor(mark.href.as_deref()), rect));
            if mirror_active {
                let ink = match mark.fill.as_deref() {
                    Some(fill) if bound.colored => fill,
                    _ => crate::common::required_ink(ax_y.labels.font.color.as_deref(), "histogram", "axis_y.labels.font.color")?,
                };
                ghosts.push((
                    &mark.label,
                    (x_scale.scale(bin.start) + x_scale.scale(bin.end)) / 2.0,
                    y_pos(segment.n as f64),
                    ink,
                    mark.href.as_deref(),
                ));
            }
        }
    }
    plot.push(::layout::contract::mark_group("rect", "marks", marks)?);
    if mirror_active {
        let rules: Vec<crate::contract::GhostRule> = ghosts
            .iter()
            .map(|&(label, x, y, stroke, href)| crate::contract::GhostRule {
                aria: Some(label),
                x,
                y,
                stroke,
                anchor: r.link_open.anchor(href),
            })
            .collect();
        plot.push(crate::contract::ghost_layer(&rules, crate::contract::GhostRun::Down(plot_h))?);
    }

    let (lx, ly) = legend_xy.get();
    if let Some(lg) = &symbol_legend {
        let (slide_x, slide_y) = legend::legend_slide(&r.id, &r.legend.position, lg, (plot_w, plot_h))?;
        let (corner_x, corner_y) = legend::overlay_corner_shift(&r.legend.position, (plot_w, plot_h), (lg.box_w, lg.box_h()), || ::layout::plot::annotation::DataMark::plot_marks(&plot));
        let (dx, dy) = (slide_x + corner_x, slide_y + corner_y);
        plot.extend(legend::drawn_symbol_legend(&symbol_entries, lg, &r.legend, swatch, lx + dx, ly + dy, false, r.canvas.as_str()));
    } else if let Some(color) = gradient_color {
        let at = GradientAt::new(&r.legend, r.color_format.as_ref(), color, (plot_w, plot_h))?;
        let legend = at.legend(&r.legend, color, gradient_id, &bound.legend_title, fonts)?;
        let block = (legend.box_width(at.length), legend.height(at.length));
        let (slide_x, slide_y) = legend::slide_block(&r.id, &r.legend.position, block, (plot_w, plot_h))?;
        let (corner_x, corner_y) = legend::overlay_corner_shift(&r.legend.position, (plot_w, plot_h), block, || ::layout::plot::annotation::DataMark::plot_marks(&plot));
        let (dx, dy) = (slide_x + corner_x, slide_y + corner_y);
        plot.extend(legend.nodes(lx + dx, ly + dy, at.length, r.canvas.as_str()));
    }

    // X ticks + labels.
    // Vega's crisp half pixel shifts both axis groups by +0.5 in both directions
    // (`docs/laws-shared.md#tickround`): a tick rounds its own position first, a
    // label keeps its exact scale position and inherits the group's shift.
    let x_group_y = x_edge.at(plot_h, x_axis_offset) + 0.5;
    let mut x_items = Vec::new();
    if x_ticks_visible {
        let xs = x_ticks_domain.iter().map(|&tv| crate::common::tick_round(x_scale.scale(tv)));
        let end_y = x_group_y + x_edge.sign() * x_tick_len;
        x_items.extend(crate::common::x_tick_marks(&ax_x.ticks, None, &[], xs, (x_edge.edge_y(plot_h), end_y))?);
    }
    let x_label_color = ax_x.labels.font.color.as_deref().unwrap_or("#626366");
    let x_label_weight = ax_x.labels.font.weight_str();
    let x_label_y =
        x_group_y + x_edge.sign() * x_label_pad + measure::baseline_shift(x_edge.baseline(), x_font_size);
    for ((&tv, lbl), _) in x_ticks_domain.iter().zip(x_tick_labels.iter()).zip(x_visible(plot_w)).filter(|(_, v)| *v) {
        let pos = x_scale.scale(tv);
        // The edges flush-anchor (VL's default labelFlush on a continuous scale).
        let face = LabelFace {
            anchor: crate::families::line::flush_anchor_px(pos, plot_w, x_flush),
            family: x_family,
            size: x_font_size,
            weight: &x_label_weight,
            style: ax_x.labels.font.style.as_deref(),
            fill: x_label_color,
        };
        // `x_label_y` carries the crisp shift on the constant coordinate; this is the
        // same term on the label's own varying position.
        x_items.push(flat_label(Role::Axis, (pos + 0.5, x_label_y), &face, false, &ax_x.labels.clip(lbl, fonts)?));
    }
    let x_label_rows = x_tick_labels.iter().map(|l| crate::text::line_count(l)).max().unwrap_or(1);
    x_items.extend(crate::common::axis_title_flat(
        &x_title_paint,
        &ax_x.title,
        plot_w / 2.0,
        x_label_y + (x_label_rows - 1) as f64 * crate::text::line_height(x_font_size),
        x_font_size,
        Some(crate::contract::LabelKey::X),
        x_edge,
    ));
    plot.extend(crate::contract::axis_group(
        crate::contract::AxisChannel::X,
        &value_axis_caption(&x_title_paint, &ax_x.title, ax_x, (bin_start, bin_stop), false)?,
        (0.5, x_group_y),
        x_items,
    )?);

    // Y ticks + labels — left or right, per `val_on_right`: a right-side value axis
    // mirrors the left one exactly, with no breathing room.
    let y_caption = value_axis_caption(y_title_paint, &ax_y.title, ax_y, (0.0, y_domain_max), false)?;
    let y_ticks_nodes = |(tick_x1, tick_x2): (f64, f64)| -> Result<Vec<Node>, String> {
        if y_tick_eff <= 0.0 || y_above {
            return Ok(Vec::new());
        }
        let tc = crate::common::required_ink(ax_y.ticks.color.as_deref(), "histogram", "axis_y.ticks.color")?;
        let tw = ax_y.ticks.width.unwrap_or(1.0);
        Ok(y_ticks
            .iter()
            .map(|&tv| {
                let gy = crate::common::tick_round(y_pos(tv));
                tick_line(Role::Axis, (tick_x1, gy), (tick_x2, gy), tc, tw)
            })
            .collect())
    };
    let y_label_color = ax_y.labels.font.color.as_deref().unwrap_or("#626366");
    let y_label_weight = ax_y.labels.font.weight_str();
    let y_label = |x: f64, (align, baseline): (&str, &str), tv: f64, lbl: &str| -> Result<Node, String> {
        let face = LabelFace {
            anchor: svg_text_anchor(align),
            family: y_family,
            size: y_font_size,
            weight: &y_label_weight,
            style: ax_y.labels.font.style.as_deref(),
            fill: y_label_color,
        };
        let text = ax_y.labels.clip(lbl, fonts)?;
        // +0.5 on the label's varying position; `y_label_x` carries it on the constant one.
        let y = y_pos(tv) + 0.5;
        Ok(if y_angle != 0.0 {
            rotated_label((x, y, y_angle, measure::baseline_shift(baseline, y_font_size)), &face, (&text, ""), false)
        } else {
            flat_label(Role::Axis, (x, y + measure::baseline_shift(baseline, y_font_size)), &face, false, &text)
        })
    };
    let (y_label_x, y_value_align) = y_anchor_at(plot_w, y_gutter);
    let y_label_x = y_label_x + 0.5;
    let mut y_items = y_ticks_nodes(if val_on_right { (plot_w, plot_w + y_tick_eff) } else { (-y_tick_eff, 0.0) })?;
    for (&tv, lbl) in y_ticks.iter().zip(y_labels.iter()) {
        y_items.push(y_label(y_label_x, (y_value_align, if y_angle == 0.0 { y_value_baseline } else { y_baseline }), tv, lbl)?);
    }
    y_items.extend(crate::common::axis_title_rotated(
        y_title_paint,
        &ax_y.title,
        label_edge_x,
        plot_h / 2.0,
        sign,
        Some(crate::contract::LabelKey::Y),
    ));
    plot.extend(crate::contract::axis_group(
        crate::contract::AxisChannel::Y,
        &y_caption,
        (if val_on_right { plot_w + 0.5 } else { 0.5 }, 0.0),
        y_items,
    )?);
    if mirror_active {
        let mut ghost_items = y_ticks_nodes(if val_on_right { (-y_tick_eff, 0.0) } else { (plot_w, plot_w + y_tick_eff) })?;
        let (ghost_x, ghost_align, ghost_baseline) = ghost_anchor_at(plot_w, ghost_w);
        let ghost_x = ghost_x + 0.5;
        let ghost_texts = ghost.as_ref().map_or(Ok(Vec::new()), |g| g.texts(&y_ticks, &y_labels))?;
        for ((&tv, lbl), slide) in y_ticks.iter().zip(ghost_texts.iter()).zip(ghost_slides(&ghost_texts)?) {
            ghost_items.push(y_label(ghost_x + slide, (ghost_align, ghost_baseline), tv, lbl)?);
        }
        plot.extend(crate::contract::axis_group(
            crate::contract::AxisChannel::Y,
            &y_caption.untitled(),
            (if val_on_right { 0.5 } else { plot_w + 0.5 }, 0.0),
            ghost_items,
        )?);
    }

    body.push(Node::group(Role::Chrome, Attrs::new(), plot).translate(group_x, group_y));
    let canvas = Rect { x: 0.0, y: 0.0, width: frame.view_w, height: frame.h };
    let data_box = Rect { x: group_x, y: group_y, width: plot_w, height: plot_h };
    Ok(Layout {
        insets: canvas.insets_of(&data_box),
        data_box,
        nodes: ::layout::contract::tick_stubs_under_marks(vec![frame.svg(body)]),
        diagnostics,
        title_pos: m.title_pos,
    })
}
