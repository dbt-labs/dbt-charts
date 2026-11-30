//! Scatter layout: every pixel decision. Vega's `autosize: fit` negotiation runs over the plot rect,
//! both axes' label ink, the legends' stack and the annotations' reach; the marks, axes, legends and
//! annotations are placed in the plot it settles on and returned as nodes.

use ::bind::formats::locale::active_number_locale;
use std::borrow::Cow;

use measure::Measure;
use scene::{Attrs, Node, PathData, Role};

use super::bind::Bound;
use super::Frame;
use super::{BarX, LogX, NominalRound, PlainXPaint, FacetX, LayeredLegend, LegendStack, LinearX, LogAxis, NO_EXTENT, PlainXAxis, PointDatum, RULE_POINT_AREA, RuleFires, ScatterPanelOpts, XFrame, XLayers, YScale, category_text, color_legend_glyph_names, color_legend_layout, column_extent, date_axis, finite_frac, kept_reading, legend_entry_order, legend_gradient_id, linear_x_scale, log_x_axis, x_edge_pad, needs_band, plain_x_axis, point_glyph, point_scale_domain, point_x_padding, point_x_scale, quantitative_color, reads_chart_rows, rows_at, rule_aria, rule_point, shape_legend_fill, shape_merges_into_color, shape_scale_domain, size_legend, size_legend_nodes, unfilled_stroke, visible_tick_labels, x_has_nan_years, y_when_x_invalid};
use crate::{Padding, Payload};
use crate::common::{AxisStyle, format_y_label, symbol_radius};
use ::bind::rows::{row_num, row_str};
use diagnostic::Diagnostic;
use crate::families::{facet_compose, legend};
use ::layout::facet::budget;
use crate::families::axis_caption::{AxisCaption, CaptionScale, NumericScale, vega_axis_format};
use crate::families::color_scale::{ContinuousColor, GradientAt};
use crate::families::facet_compose::{GhostStyle, PanelGeometry, PanelXAxis};
use crate::families::facet_title::{TitleLayout, layout_title};
use crate::families::layers::{DualAxisTitles, LayerAxis, LayerAxisFrame, LayerAxisInk, LayerLabelStyle, LayerSide, MOVED_BASE_LABEL_PAD, OverlayBarLayer, OverlayLayer, YSides, layers_value_extent, panel_layer_rows, placed_bar_layer_marks};
use crate::families::legend::{stack_legends};
use ::bind::temporal::{VegaType, infer_vega_type};
use ::layout::chrome::frame::ChartFrame;
use measure::FontBook;
use serde_json::Value;
use crate::vega_fit;
use d3rs::scale::{Band, Continuous};
use crate::layout::{IntrinsicWidth, Layout, Rect};

/// A scatter fills the width it is given: nothing to hug.
pub fn intrinsic(_bound: &Bound, _measure: &Measure) -> Result<Option<IntrinsicWidth>, Diagnostic> {
    Ok(None)
}

/// A scatter draws in the slot sizing hands it: that slot's height is its natural height at any
/// width, and [`layout`] draws the cell it is given.
pub fn height_for_width(bound: &Bound, _width: f64, _measure: &Measure) -> Result<f64, Diagnostic> {
    Ok(bound.payload.height)
}

/// One plot in `cell`. A `multiples` chart is composed panel by panel at `render`'s string boundary.
pub fn layout(bound: &Bound, cell: Rect, measure: &Measure) -> Result<Layout, Diagnostic> {
    if bound.r.multiples.is_some() {
        return Err("scatter: layout draws one plot; a multiples chart is composed by render".into());
    }
    ::layout::plot::annotation::reserve_key(
        || layout_once(bound, cell, measure),
        || {
            ::layout::plot::annotation::force_numbers(&bound.r.annotations);
            layout_once(bound, cell, measure)
        },
        |laid| &laid.diagnostics,
    )
}

fn layout_once(bound: &Bound, cell: Rect, measure: &Measure) -> Result<Layout, Diagnostic> {
    let Some(unviewed) = &bound.r.unviewed else { return laid_out(bound, cell, measure, None) };
    let whole = super::bind::bind(unviewed)?;
    let whole_box = laid_out(&whole, cell, measure, None)?.data_box;
    crate::legend_view::pin_plot_box(whole_box, bound.payload.padding, |padding| {
        laid_out(bound, cell, measure, Some(padding)).map(|laid| (laid.data_box, laid))
    })
}

/// `bound` laid out in `cell`, its card padded by `padding` when given.
fn laid_out(bound: &Bound, cell: Rect, measure: &Measure, padding: Option<Padding>) -> Result<Layout, Diagnostic> {
    let payload: Cow<Payload> = if padding.is_none() && (cell.width, cell.height) == (bound.payload.width, bound.payload.height) {
        Cow::Borrowed(&*bound.payload)
    } else {
        Cow::Owned(Payload { width: cell.width, height: cell.height, padding: padding.or(bound.payload.padding), ..Payload::clone(&bound.payload) })
    };
    if bound.r.style.frame == Frame::Range {
        return super::frame::layout(bound, &payload, measure);
    }
    let (fitted, diagnostics) = diagnostic::collect(|| fit(bound, &payload, measure.fonts, None, None));
    let fitted = fitted?;
    Ok(Layout {
        insets: fitted.canvas.insets_of(&fitted.data_box),
        data_box: fitted.data_box,
        nodes: ::layout::contract::tick_stubs_under_marks(vec![fitted.svg]),
        diagnostics,
        title_pos: fitted.title_pos,
    })
}

/// Scatter through Vega's own fit-margin algebra
/// (`vega_fit::fit_plot`), the same port bar and line/area render through.
/// Layout facts are pinned against the captured VL/Vega/scenegraph specs:
/// a continuous axis is linear with `nice: true` (d3 nice, default count 10)
/// and `zero` unless authored off, ticked by d3 inside-domain ticks at the
/// axis `tickCount`; y additionally renders the baked ladder/domain when it
/// is the measure axis; whichever of x/y is the categorical channel takes
/// Vega's `point` scale (one band center per sorted domain value, `padding`
/// read from the resolved axis's own `scale.padding` — the theme bakes
/// `axis_x.scale.padding: 0` but leaves `axis_y.scale.padding` unset, so a
/// nominal x's bands run edge-to-edge while a nominal y's dot plot keeps
/// VL's own raw default of 0.5); grid and tick positions round to whole
/// pixels while labels keep exact positions; the symbol radius is √size/2
/// (Vega's square-area convention). x and y are never both categorical —
/// the caller already refuses that shape.
///
/// `payload` is the card to draw: `bound.payload` sized to the cell, or a facet panel's own rows. `panel` is
/// the facet panel's overrides.
pub(super) fn fit(
    bound: &Bound,
    payload: &Payload,
    fonts: &FontBook,
    panel: Option<&ScatterPanelOpts>,
    y_ladder: Option<(usize, u8, f64)>,
) -> Result<Fitted, Diagnostic> {
    let Bound { r, overlays, wide_series, shape, time, .. } = bound;
    let (y_nominal, x_nominal, x_dates) = (shape.y_nominal, shape.x_nominal, shape.x_dates);
    let svg_w = payload.width;
    let view_w = payload.view_width(if x_nominal { crate::ViewScale::Discrete } else { crate::ViewScale::Continuous })?;
    let svg_h = payload.height;
    // A facet panel is laid out by `pad_plot` against its composite's
    // padding, never its own: the card padding belongs to the composite.
    let pad = if panel.is_some() { None } else { payload.padding.as_ref() };
    let domain_rows: &[serde_json::Map<String, Value>] = panel.map_or_else(|| r.whole_rows.as_deref().unwrap_or(&payload.rows), |o| o.shared_rows);
    // Each layer's rows: a layer on the base query draws over this panel's
    // own rows, while the scales read the whole chart's.
    let layer_rows = overlays
        .iter()
        .map(|o| {
            // A panel's payload carries only its own rows; the chart's are the shared ones.
            if panel.is_some() && reads_chart_rows(o, x_nominal) {
                return Ok(domain_rows);
            }
            panel_layer_rows(&payload.rows, panel.is_some(), false, payload, o.query_name(), r.query_name.as_deref(), "scatter")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let layer_domain_rows = overlays
        .iter()
        .map(|o| panel_layer_rows(domain_rows, panel.is_some(), false, payload, o.query_name(), r.query_name.as_deref(), "scatter"))
        .collect::<Result<Vec<_>, _>>()?;
    // Once a layer pins a side, or a categorical base y cannot share its scale with a
    // measure, every layer owns its value scale and axis (`resolve.scale.y:
    // independent`); the base takes the side the first pinned layer leaves.
    let baked_left = r.style.axis_y.position.as_deref() == Some("left");
    let y_sides = YSides::of(overlays).or_else(|| {
        let side = if baked_left { LayerSide::Left } else { LayerSide::Right };
        (y_nominal && !overlays.is_empty()).then(|| YSides { base: side, layers: vec![side; overlays.len()] })
    });
    let independent = y_sides.is_some();
    let shared_layers: Vec<(&OverlayLayer, &[serde_json::Map<String, Value>])> = if independent {
        Vec::new()
    } else {
        overlays.iter().zip(layer_domain_rows.iter().copied()).collect()
    };
    let nan_years = x_dates && x_has_nan_years(payload, r)?;
    let nan_x = |date: &str| nan_years && time.get(date).is_some_and(|instant| instant.nan);
    let layer_y_extent =
        if shared_layers.is_empty() { NO_EXTENT } else { layers_value_extent(&shared_layers, &r.x, &nan_x) };
    // Every layer's x column joins the shared x scale, a pinned layer's included:
    // only the value scale is independent.
    let layer_x_extent = overlays
        .iter()
        .zip(layer_domain_rows.iter())
        .map(|(overlay, rows)| column_extent(rows.iter(), overlay.x().unwrap_or(&r.x)))
        .fold(NO_EXTENT, |(lo, hi), (l, h)| (lo.min(l), hi.max(h)));
    let pad_l = pad.map(|p| p.left).unwrap_or(0.0);
    let pad_r = pad.map(|p| p.right).unwrap_or(0.0);
    let pad_t = pad.map(|p| p.top).unwrap_or(0.0);
    let pad_b = pad.map(|p| p.bottom).unwrap_or(0.0);
    // The chart's OWN effective background — see `ScatterResolved::background`.
    let bg = r.background.as_str();
    let avail_w = svg_w - pad_l - pad_r;
    let ax_x = &r.style.axis_x;
    let x_edge = ax_x.x_edge();
    let ax_y = &r.style.axis_y;
    // `mirror_axis.py` appends an invisible rule layer on the same x, and a
    // layered nominal x compiles to a band scale (padding 0) instead of the
    // theme's point scale: centers at `(i + 0.5) / n`.
    let mirror_wants_band = x_nominal
        && match panel {
            None => ax_y.mirror_requested("scatter")?,
            Some(o) => o.has_mirror,
        };
    // The unbaked y ladder's tick count and which pass of the settling loop
    // this is; the first pass guesses the card's own height.
    // `scale.padding` widens an authored domain by pixels of the plot's own
    // height, so the same pass also carries that height; `scale.round` rounds
    // every position the scale yields.
    let y_pad = ax_y.scale.get("padding").and_then(Value::as_f64).unwrap_or(0.0);
    let y_round = ax_y.scale.get("round").and_then(Value::as_bool) == Some(true);
    let y_ladder_pass = y_ladder.unwrap_or_else(|| {
        let plot_h = panel.map_or(svg_h - pad_t - pad_b, |o| o.plot_h);
        (crate::families::cartesian::vl_default_tick_count(plot_h).max(1), 0, plot_h)
    });

    // ── BaselineFeature's zero rule, scatter's half (#8241) ───────────────
    // Production's `_insert_zero_rule`: a `datum: 0` rule on the measure y,
    // gated off a rotated (dot-plot) axis by `_y_carries_the_measure`
    // (`chart.style.axis_y.is_quantitative`, the RESOLVED classification —
    // never re-derived from `y_nominal` here, which is this file's own
    // channel-kind heuristic and would answer the same on every swept case
    // but is a different fact). `y_zero_rule_fires` (shared with
    // `render_legacy`, see its own doc comment) carries the rest of the
    // gate. Scatter carries no `layers` (`bind` rejects them); its own wide-
    // measure fold runs in `bind`, before this point, so
    // `payload.rows`/`r.y` are already the FOLDED long rows/`WIDE_VALUE_
    // FIELD` on a wide chart — production's shared-domain union (both the
    // zero rule's straddle check and the unity rule's `effective_measure_
    // domain` data fallback) is exactly the base y column's own raw extent
    // over those folded rows (`column_extent`, unconditioned on whether x
    // parsed, matching production's `numeric_column_values` scan), with no
    // separate union step needed.
    // BaselineFeature asks whether 0 lies in the domain every mark on the scale
    // shares: a bar layer always counts, as it paints from 0.
    let rule_layer_y = if shared_layers.iter().any(|(o, _)| matches!(o, OverlayLayer::Bar(_))) {
        (layer_y_extent.0.min(0.0), layer_y_extent.1.max(0.0))
    } else {
        layer_y_extent
    };
    // `BaselineFeature` skips a chart under an independent facet scale. The x
    // threshold rules read the base's own x column; only the shared y domain
    // unions the layers'.
    let independent_scale = panel.is_some_and(|o| o.independent_scale);
    let whole_y = column_extent(domain_rows, &r.y);
    let fires = if independent_scale { RuleFires::none() } else { RuleFires::of(r, domain_rows, rule_layer_y, !overlays.is_empty()) };
    let zero_rule_fires = fires.y_zero;
    // ── BaselineFeature's unity rule, scatter's other half ────────────────
    // Production's `_apply_unity`: a percent-formatted measure axis with a
    // visible grid draws a `datum: 1` rule wherever the domain the emitter
    // PINS reaches 1.0 — `common::unity_rule_fires`, the exact gate
    // `line.rs` already ports (`effective_measure_domain`), reused verbatim
    // rather than copied; it owns its own `_y_carries_the_measure`
    // (`is_quantitative`) check, gating off a dot plot's categorical y the
    // same as the zero rule above. Unlike the zero rule this one never
    // pulls its datum into the domain: the gate already demands the pinned
    // domain contain 1.0.
    // A pinned layer makes the scale independent, which skips `BaselineFeature`.
    let unity_rule_fires = fires.y_unity && !independent;

    // ── BaselineFeature's x-threshold rules, independent of the y ones ────
    // Production's `_apply_x_threshold` (`baseline.py`): a `datum: 0`/
    // `datum: 1` rule on a QUANTITATIVE x axis — a chart can straddle 0 (or
    // reach 1.0 on a ratio) on x AND y at once, an ordinary x-y scatter, and
    // each axis earns its own rule. `x_data_min`/`x_data_max` mirror the
    // y-side raw scan above, over the base x column alone.
    let (x_zero_rule_fires, x_unity_rule_fires) = (fires.x_zero, fires.x_unity);
    let rule_shape = fires.shape_layer(r);

    // `BaselineFeature`'s `datum` rule fracs, in PRODUCTION'S paint order —
    // `apply()` calls `_apply_zero_or_top`, `_apply_unity`, then
    // `_apply_x_threshold` for datum 0 and 1, and `_insert_rule` routes
    // every one of a scatter's rules to `spec.underlays` (beneath the
    // points, #8343), appended in that call order. `baseline_rule_fracs`
    // holds the two Y rules (index 0 zero, index 1 unity, as a fraction of
    // plot HEIGHT); `baseline_rule_fracs_x` holds the two X rules (index 0
    // zero, index 1 unity, as a fraction of plot WIDTH) — a separate array
    // since the two scales are independent. Finalized once each axis's own
    // domain is known (below); `None` means that rule does not fire. Read
    // by both the ink union and the emission below (mirrors `line.rs`'s
    // `baseline_rule_data`), so neither can disagree about which rule is
    // which or draw them out of order.
    let mut baseline_rule_fracs: [Option<f64>; 2] = [None, None];

    // ── Rows Vega keeps (`data_0`: every measure a finite number) ────────
    // `kept_reading` is the one predicate; a size channel joins the SAME
    // filter as x/y, so a null size drops its row from the marks AND from
    // every domain, x and y included.
    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    let mut y_dmin = f64::INFINITY;
    let mut y_dmax = f64::NEG_INFINITY;
    let mut kept: Vec<(f64, &serde_json::Map<String, Value>)> = Vec::new();
    // The measure y of each kept row, parallel to `kept` — empty when y is
    // the categorical channel.
    let mut kept_y: Vec<f64> = Vec::new();
    // The size value of each kept row, parallel to `kept` — empty when no
    // size channel is bound.
    let mut kept_size: Vec<f64> = Vec::new();
    let mut cut_marks = 0;
    let mut shown_kept: Vec<(f64, &serde_json::Map<String, Value>)> = Vec::new();
    let y_pair = drawn_y_domain(ax_y, y_ladder_pass.2, !shared_layers.is_empty()).filter(|_| !ax_y.is_log_scale() && !y_nominal);
    // A layered facet's base layer carries the whole chart's data of its own, so
    // every panel draws every base mark.
    let base_rows: &[serde_json::Map<String, Value>] =
        if panel.is_some() && x_dates && !overlays.is_empty() { domain_rows } else { &payload.rows };
    let shown_by_view = |row: &serde_json::Map<String, Value>| {
        r.color.as_deref().is_none_or(|color| crate::legend_view::shown(r.legend_view.as_ref(), &row_str(row, color)))
    };
    // The numeric and date axes fit what a legend view draws; a view that draws nothing leaves the
    // axes of the whole chart.
    let axis_rows = crate::legend_view::axis_rows(r.whole_rows.as_deref(), base_rows);
    for row in axis_rows {
        let Some((xv, yv, sv)) = kept_reading(row, r, x_nominal, x_dates, y_nominal) else {
            // A row with no valid x draws no mark but still shows in the y domain.
            if let Some(yv) = y_when_x_invalid(row, r, x_nominal, x_dates, y_nominal) {
                y_dmin = y_dmin.min(yv);
                y_dmax = y_dmax.max(yv);
            }
            continue;
        };
        if let Some(yv) = yv {
            y_dmin = y_dmin.min(yv);
            y_dmax = y_dmax.max(yv);
        }
        if !x_nominal {
            x_min = x_min.min(xv);
            x_max = x_max.max(xv);
        }
        if !shown_by_view(row) {
            continue;
        }
        // A cut mark still names its x category.
        shown_kept.push((xv, row));
        if yv.zip(y_pair).is_some_and(|(yv, (a, b))| !(a.min(b)..=a.max(b)).contains(&yv)) {
            cut_marks += 1;
            continue;
        }
        if let Some(yv) = yv {
            kept_y.push(yv);
        }
        if let Some(sv) = sv {
            kept_size.push(sv);
        }
        kept.push((xv, row));
    }
    if let Some((lo, hi)) = y_pair.filter(|_| cut_marks > 0) {
        diagnostic::warn(diagnostic::diag::warn_layer_data_outside_domain(r.id.as_str(), r.y.as_str(), y_dmin, y_dmax, lo, hi));
    }
    // Layers on the shared scales join their domains (Vega-Lite unions them).
    y_dmin = y_dmin.min(layer_y_extent.0);
    y_dmax = y_dmax.max(layer_y_extent.1);
    (y_dmin, y_dmax) = ::layout::plot::annotation::widen_y((y_dmin, y_dmax), &r.annotations, ::layout::plot::annotation::YAxis::Base, panel.filter(|o| o.independent_scale).map(|o| o.panel_key), ax_y.is_log_scale());
    if !x_nominal {
        x_min = x_min.min(layer_x_extent.0);
        x_max = x_max.max(layer_x_extent.1);
        // Annotation numbers join the extent as data does; a date axis takes
        // its annotation days in `date_axis`.
        if !x_dates {
            (x_min, x_max) = ::layout::plot::annotation::widen_numbers((x_min, x_max), &r.annotations);
        }
    }
    // The color and shape scales read the rows Vega keeps over the whole
    // chart (`domain_rows`), not this panel's own `kept`.
    let drawn = rows_at(domain_rows, &bound.drawn);
    let shown_drawn: Vec<&serde_json::Map<String, Value>> = Some(drawn.iter().copied().filter(|row| shown_by_view(row)).collect::<Vec<_>>())
        .filter(|shown| !shown.is_empty())
        .unwrap_or_else(|| drawn.clone());
    let whole_kept: Vec<(f64, &serde_json::Map<String, Value>)> = drawn.iter().map(|&row| (0.0, row)).collect();
    let (category_rows, category_kept) = if r.whole_rows.is_some() { (domain_rows, whole_kept.as_slice()) } else { (payload.rows.as_slice(), shown_kept.as_slice()) };
    // `_value_tooltip_field`'s own type inference (`infer_vega_type_from_
    // data`) would call an all-date-like nominal y "temporal" and format it
    // through `tooltip_header_date_expr` -- this port has no ported
    // detection for that. Same posture as line/area's own unmodeled shapes:
    // gated off silently rather than refused, since the points already
    // render correctly today and a new `Err` here would regress an
    // already-passing pixel row. No corpus row hits this: every dot-plot y
    // in the swept corpus is a plain category.
    let y_is_date_like = y_nominal
        && kept.iter().all(|&(_, row)| {
            ::bind::time_axis::parse_iso_date(&row_str(row, &r.y)).is_some()
        });
    // `StructuredTooltipFeature.applies_to` refuses a wide scatter outright
    // (`features/structured_tooltip.py`: "a wide scatter falls back to the
    // plain per-mark VL tooltip instead of reading a field that isn't
    // there") — a wide chart's own point aria is built separately below
    // (`wide_tooltip`), and a baseline rule fired on a wide chart (no
    // corpus row does) silently paints with none, the same accepted
    // "skip wiring rather than refuse" convention every unmodeled aria
    // shape in this crate already follows.

    // A quantitative x row paints its own `x_tooltip_format` when the resolve
    // bakes one, else the measure's digits bare: the affix is y's own
    // currency/unit label and never paints x's unrelated measure
    // (`_scatter_roles`, `structured_tooltip.py:567`).
    let x_tooltip_format = r.x_tooltip_row_format();
    let tooltip_labels =
        r.wide_measures.is_empty() && !r.style.tooltip_format.spec.is_empty() && !y_is_date_like;
    // ── Size scale: linear, zero-anchored, over Vega-Lite's fixed default
    // point-mark range — `symbol_radius` (√size/2) turns a scaled AREA back
    // into the drawn circle's radius, same convention the marks already use.
    let size_domain = bound.size_domain;
    let edge_pad = x_edge_pad(r, size_domain);
    // ── X scale: nominal (`point`, `scale.padding`) or continuous (zero
    // unless authored off, then d3 nice count 10) ────────────────────────
    // Both shapes resolve to a FRACTION of the plot width (0 at the left),
    // the same convention `y_ticks`/`y_nominal` below already keeps for y —
    // `x_ticks` holds fractions in both branches, never a raw tick value,
    // so every later consumer (grid, ticks, labels, points) reads one
    // uniform `frac * plot_w`. `kept_x_frac` is `kept`'s own per-row x
    // fraction, index-parallel with `kept`.
    let mut x_ticks: Vec<f64> = Vec::new();
    let mut x_labels: Vec<String> = Vec::new();
    // What the category axis paints: the categories, or what an authored `labels.expr` makes of each.
    let mut x_shown: Vec<String> = Vec::new();
    // Nominal-x category tilt ladder: bar's own law
    // (`vega_fit::category_label_layout`'s crowding ladder,
    // `vega_fit::vl_x_label_anchor`'s anchor — both already shared
    // functions every cartesian family calls directly) reused verbatim for
    // scatter's point-scale x. Stays flat off the nominal-x arm — the
    // continuous-x arm has no categorical labels to tilt.
    let mut x_cat_angle = 0.0_f64;
    let mut x_cat_align = "center";
    let mut x_cat_baseline = "top";
    let x_title_plain = crate::common::axis_title_text(&r.x, r.x_label.as_deref(), &r.field_labels)?;
    let facet_grid = ::bind::multiples::grid_counts(r.multiples.as_ref(), &r.panel_axes);
    let (x_box, y_box) = if panel.is_some() {
        budget::facet_title_boxes((payload.width, payload.height), (facet_grid.1, facet_grid.0), ax_y.mirror_requested("scatter")?, 0.0)
    } else {
        ((svg_w, 1.0), (svg_h, 1.0))
    };
    let x_title_text = crate::common::wrapped_axis_title(&r.id, "x_label", &x_title_plain, &ax_x.title.font, x_box.0, x_box.1, fonts)?;
    // A date x: one UTC time scale over the distinct dates, the labels and
    // gridlines at the shared temporal ladder's openers.
    let plain_x: Option<&PlainXAxis> = panel.and_then(|o| match &o.x_axis {
        FacetX::Plain(axis) => Some(*axis),
        FacetX::Date(_) => None,
    });
    let temporal_x: Option<crate::families::scatter_axis::TemporalXAxis> = if let Some(opts) = panel {
        match &opts.x_axis {
            FacetX::Date(axis) => Some((*axis).clone()),
            FacetX::Plain(_) => None,
        }
    } else if x_dates {
        let axis = date_axis(
            r,
            &payload.schema.rows,
            time,
            &shown_drawn,
            &XLayers::of(r, overlays, &layer_domain_rows),
            axis_rows,
            svg_w,
            edge_pad,
            x_title_text.clone(),
            panel.is_none().then_some(crate::contract::LabelKey::X),
            fonts,
        )?;
        if axis.raises_no_marks() {
            return Err(crate::labels_expr::throw_diagnostic(payload));
        }
        if let Some(label_count) = axis.collision.filter(|_| r.style.axis_x.labels.visible != Some(false)) {
            crate::families::cartesian::warn_axis_label_collision(&r.id, &r.x, label_count);
        }
        Some(axis)
    } else {
        None
    };
    // A date axis places its ticks and points per plot width (`x_frame`).
    let mut linear_x: Option<LinearX> = None;
    let mut log_x: Option<(f64, f64)> = None;
    // A band x's bandwidth as a fraction of the plot width.
    let mut x_bandwidth: Option<f64> = None;
    let kept_x_frac: Vec<f64> = if temporal_x.is_some() || plain_x.is_some() {
        vec![0.0; kept.len()]
    } else if x_nominal {
        // Production orders only a categorical y (a dot plot) by `chart.sort`.
        // The layers' union scale lists its categories in paint order, never sorted.
        let domain = if overlays.is_empty() {
            point_scale_domain(category_rows, category_kept, &r.x, None)?
        } else {
            let mut seen: Vec<String> = Vec::new();
            for &(_, row) in &shown_kept {
                let category = category_text(row, &r.x);
                if !seen.contains(&category) {
                    seen.push(category);
                }
            }
            let layer_x_rows: Vec<(&[serde_json::Map<String, Value>], &str)> = overlays
                .iter()
                .zip(layer_domain_rows.iter())
                .map(|(overlay, rows)| (*rows, overlay.x().unwrap_or(r.x.as_str())))
                .collect();
            crate::families::layers::union_x_domain(&seen, &layer_x_rows, false).domain
        };
        let (fracs, bandwidth) = if overlays.iter().any(needs_band) {
            point_x_scale(ax_x, domain.len(), true)
        } else {
            (Band::point(domain.len(), [0.0, 1.0], if mirror_wants_band { 0.5 } else { point_x_padding(ax_x) }, 0.5, false).positions(), None)
        };
        x_bandwidth = bandwidth;
        for (category, &frac) in domain.iter().zip(&fracs) {
            x_ticks.push(frac);
            x_labels.push(category.clone());
        }
        x_shown = crate::labels_expr::band_texts("x", &x_labels, &ax_x.labels).map_err(|e| format!("scatter: {e}"))?;
        // `resolve_axis_x_overlap` (`emitters/_label_overlap.py:718-731`)
        // short-circuits on an AUTHORED `labels.angle` before the crowding
        // ladder ever runs — bar's own category axis reads it the same way
        // (`bar.rs`'s own `cat_angle` match, `Some(angle) => angle` first).
        let x_label_font_size = ax_x.labels.font.size_or(11.0);
        let x_label_layout = match ax_x.labels.angle {
            Some(angle) => vega_fit::CategoryLabels { angle, collision: None },
            None => vega_fit::category_label_layout(
                &ax_x.labels,
                &x_labels,
                payload.width,
                r.style.label_usable_ratio,
                fonts,
                x_label_font_size,
            )?,
        };
        if let Some(label_count) = x_label_layout.collision.filter(|_| ax_x.labels.visible != Some(false)) {
            crate::families::cartesian::warn_axis_label_collision(&r.id, &r.x, label_count);
        }
        x_cat_angle = vega_fit::normalize_angle(x_label_layout.angle);
        (x_cat_align, x_cat_baseline) = if x_cat_angle == 0.0 {
            ("center", x_edge.baseline())
        } else {
            vega_fit::vl_x_label_anchor(x_cat_angle, x_edge == crate::common::XEdge::Bottom)
        };
        kept.iter()
            .map(|&(_, row)| {
                let category = category_text(row, &r.x);
                domain.iter().position(|d| *d == category).map(|i| fracs[i]).ok_or_else(|| {
                    format!("scatter: x value {category:?} is outside the point-scale domain")
                })
            })
            .collect::<Result<_, String>>()?
    } else if x_min > x_max && overlays.is_empty() {
        // No row, shown or hidden by a legend view, has an x: the scale's domain is empty, so its axis draws no gridline, tick or label.
        Vec::new()
    } else if ax_x.is_quantitative && ax_x.is_log_scale() {
        log_x = Some((x_min, x_max));
        vec![0.0; kept.len()]
    } else {
        let lin = linear_x_scale(r, x_min, x_max, (x_zero_rule_fires, x_unity_rule_fires), edge_pad)?.torn_by(ax_x);
        linear_x = Some(lin);
        vec![0.0; kept.len()]
    };
    // Continuous x's own labelFlush behavior (edges anchor start/end, not
    // centered) only applies to that scale; a nominal x's point-scale bands
    // always center their label under the band, at every position including
    // the two edge bands.
    let x_label_flush = if x_nominal { None } else { crate::families::bar::axes::flush_threshold(ax_x.labels.flush.as_ref())? };
    if let Some(plain) = plain_x {
        x_bandwidth = plain.bandwidth();
    }
    let x_round = ax_x.scale.get("round").and_then(Value::as_bool) == Some(true);
    // d3's band and point scales floor the step and round the start under
    // `scale.round`, where a continuous scale rounds each position.
    let nominal_round = match plain_x {
        Some(plain) => plain.nominal_round,
        None => (x_round && x_nominal).then(|| {
            // A lone chart's mirror ghost builds a point scale at padding 0.5.
            let band = x_bandwidth.is_some();
            let padding = if mirror_wants_band && !band { 0.5 } else { point_x_padding(ax_x) };
            let (inner, outer) = if band { (padding, padding) } else { (1.0, padding) };
            NominalRound { inner, outer, n: x_ticks.len() }
        }),
    };
    let bar_x = BarX {
        linear: linear_x.as_ref().or_else(|| plain_x.and_then(PlainXAxis::linear)),
        log: log_x.map(|extent| LogX { ax: ax_x, extent }).or_else(|| plain_x.and_then(PlainXAxis::log)),
        bandwidth: x_bandwidth,
        nominal_round,
        temporal: temporal_x.as_ref(),
    };
    // A band x's step geometry at a plot `pw` wide, which a step layer's plateaus
    // fill: its bandwidth and the centers of its first and last band.
    let step_band = |pw: f64| -> Option<crate::families::layers::StepBand> {
        let bandwidth = bar_x.bandwidth(pw)? * pw;
        let (first, last) = match (&temporal_x, plain_x) {
            (Some(axis), _) => axis.band_ends(pw)?,
            (None, Some(plain)) => plain.band_ends()?,
            (None, None) => (*x_ticks.first()?, *x_ticks.last()?),
        };
        let (first, last) = match (&nominal_round, plain_x) {
            (Some(round), Some(plain)) => {
                let centers = plain.category_centers();
                (round.snap(first, centers, pw), round.snap(last, centers, pw))
            }
            (Some(round), None) => (round.snap(first, &x_ticks, pw), round.snap(last, &x_ticks, pw)),
            (None, _) => (first, last),
        };
        Some(crate::families::layers::StepBand { bandwidth, first: first * pw, last: last * pw })
    };
    // A layer row's x as a fraction of a plot `pw` wide, on the base's own x
    // scale; `None` where the row has no position on it (Vega drops the mark).
    let layer_x_frac = |row: &serde_json::Map<String, Value>, field: &str, pw: f64| -> Option<f64> {
        if let Some(axis) = &temporal_x {
            row.get(field).filter(|v| !v.is_null() && v.as_str() != Some("")).map(|_| axis.frac(&row_str(row, field), pw))
        } else if let Some(plain) = plain_x {
            let frac = plain.layer_frac(row, field, pw)?;
            Some(match &nominal_round {
                Some(round) => round.snap(frac, plain.category_centers(), pw),
                None => frac,
            })
        } else if let Some(lin) = &linear_x {
            row_num(row, field).map(|v| lin.frac(lin.domain_at(pw), v))
        } else if let Some((lo, hi)) = log_x {
            let ladder = log_x_axis(ax_x, lo, hi, pw).ok()?.0;
            row_num(row, field).map(|v| ladder.frac_from_left(v))
        } else {
            let category = category_text(row, field);
            let frac = x_labels.iter().position(|label| *label == category).map(|i| x_ticks[i])?;
            Some(match &nominal_round {
                Some(round) => round.snap(frac, &x_ticks, pw),
                None => frac,
            })
        }
    };

    // A bar layer's value labels are a text layer on the base's own x field: per
    // rect that has a base x, the rect and the x its label centers on.
    let bar_label_sites = |bl: &OverlayBarLayer,
                           rows: &[serde_json::Map<String, Value>],
                           marks: &[crate::families::layers::BarLayerMark<'_>],
                           pw: f64|
     -> Result<(Vec<usize>, Vec<f64>), String> {
        let mut sited = Vec::with_capacity(marks.len());
        let mut centers = Vec::with_capacity(marks.len());
        for (i, mark) in marks.iter().enumerate() {
            let Some(x_frac) = layer_x_frac(mark.row, &r.x, pw) else { continue };
            let (_, _, label_x) = bar_x.slot(bl, (rows, r.x.as_str()), (mark.row, x_frac * pw), pw, true)?;
            sited.push(i);
            centers.push(label_x);
        }
        Ok((sited, centers))
    };

    // ── Y scale ──────────────────────────────────────────────────────────
    // Both shapes resolve to a fraction of the plot height (0 at the top):
    // the measure from production's baked ladder and domain, a categorical
    // channel from Vega's point scale (`padding 0.5` — step = extent / n,
    // band center i = step · (0.5 + i)).
    let series_of = |row: &serde_json::Map<String, Value>| {
        r.color.as_deref().map(|cf| row_str(row, cf)).unwrap_or_default()
    };
    // Per-point radius: from the size scale when bound (index-parallel with
    // `kept`/`kept_size`), else the mark's own constant literal size — same
    // `symbol_radius` (√size/2) convention either way.
    let mark_radii: Vec<f64> = if let Some(domain) = size_domain {
        kept_size.iter().map(|&sv| symbol_radius(r.style.size.area(domain, sv))).collect()
    } else {
        vec![symbol_radius(r.style.point_mark.size); kept.len()]
    };
    let mut y_ticks: Vec<f64> = Vec::new();
    let mut y_labels: Vec<String> = Vec::new();
    // Each tick's value, the number a mirror ghost's own format paints.
    let mut y_tick_values: Vec<f64> = Vec::new();
    let mut points_data: Vec<PointDatum> = Vec::new();
    // A layer's value as a fraction of the plot height from its top.
    let mut layer_y_frac: Box<dyn Fn(f64) -> f64> = Box::new(|_| f64::NAN);
    // The base y scale an annotation maps through; every branch below sets it.
    let mut y_scale: Option<YScale> = None;
    let mut y_tear: Option<YTear> = None;
    let y_scale_caption: CaptionScale;
    if y_nominal {
        // A facet's panels share the whole chart's categories unless each
        // draws its own.
        let domain = if panel.is_some_and(|o| !o.embedded_y) {
            let every: Vec<(f64, &serde_json::Map<String, Value>)> = drawn.iter().map(|&row| (0.0, row)).collect();
            point_scale_domain(domain_rows, &every, &r.y, r.sort.as_ref())?
        } else {
            point_scale_domain(category_rows, category_kept, &r.y, r.sort.as_ref())?
        };
        y_scale_caption = CaptionScale::Discrete { values: domain.clone(), format: vega_axis_format(ax_y, false)? };
        let bands = domain.len() as f64;
        let band = |i: usize| (0.5 + i as f64) / bands;
        let time_format = r
            .style
            .axis_y
            .labels
            .spec()
            .filter(|s| d3rs::format_spec::is_time_format(s))
            .map(|spec| ::bind::time_format::AuthoredTimeFormat::parse("scatter", Some(spec)))
            .transpose()?
            .flatten();
        let spoken = crate::labels_expr::band_texts("y", &domain, &ax_y.labels).map_err(|e| format!("scatter: {e}"))?;
        for (i, category) in domain.iter().enumerate() {
            y_ticks.push(band(i));
            y_tick_values.push(crate::common::js_number(category));
            y_labels.push(ax_y.labels.cased(&match (ax_y.labels.expr.as_ref(), time_format, ::bind::time_axis::parse_iso_date(category)) {
                (Some(_), ..) => spoken[i].clone(),
                (None, Some(format), Some((y, m, d))) => format.text(y, m, d),
                _ => category.clone(),
            })?);
        }
        for (idx, &(_, row)) in kept.iter().enumerate() {
            let category = category_text(row, &r.y);
            let i = domain.iter().position(|d| *d == category).ok_or_else(|| {
                format!("scatter: y value {category:?} is outside the point-scale domain")
            })?;
            points_data.push((kept_x_frac[idx], band(i), series_of(row), mark_radii[idx], row));
        }
        y_scale = Some(YScale::Points { fracs: (0..domain.len()).map(band).collect(), domain });
    } else if ax_y.is_log_scale() {
        // A shared facet scale spans every panel's rows; an independent one fits
        // the panel's own.
        let extent_rows: Vec<&serde_json::Map<String, Value>> = if independent_scale {
            kept.iter().map(|&(_, row)| row).collect()
        } else {
            domain_rows.iter().collect()
        };
        let (y_lo, y_hi) = extent_rows
            .iter()
            .filter_map(|row| kept_reading(row, r, x_nominal, x_dates, y_nominal)?.1)
            .fold(layer_y_extent, |(lo, hi), yv| (lo.min(yv), hi.max(yv)));
        let (y_lo, y_hi) = ::layout::plot::annotation::widen_y((y_lo, y_hi), &r.annotations, ::layout::plot::annotation::YAxis::Base, panel.filter(|o| o.independent_scale).map(|o| o.panel_key), true);
        // A layered spec reads the axis's own baked count where a lone chart's
        // log axis keeps d3's default.
        let y_tick_count = if overlays.is_empty() { 10 } else { ax_y.ticks.count.unwrap_or(6.0) as usize };
        let ladder = LogAxis::new(ax_y, y_lo, y_hi, y_tick_count, None, y_ladder_pass.2)?;
        if ::layout::labels_expr::view::active() {
            ::layout::labels_expr::view::register_log("y", ladder.lo, ladder.hi, ::layout::labels_expr::view::Span::Height);
        }
        y_scale_caption = CaptionScale::Numeric { kind: NumericScale::Log, domain: (ladder.lo, ladder.hi), format: vega_axis_format(ax_y, true)? };
        for (i, &tv) in ladder.ticks.iter().enumerate() {
            y_ticks.push(ladder.frac_from_top(tv));
            y_tick_values.push(tv);
            y_labels.push(if ladder.mantissa_visible[i] {
                ax_y.labels.apply_expr("y", tv, format_y_label(
                    tv,
                    ax_y.ruler.as_ref(),
                    ax_y.tick_label.as_ref(),
                    ax_y.labels.format.as_ref(),
                    i,
                    ladder.ticks.len(),
                )?, i, ladder.ticks.len())?
            } else {
                String::new()
            });
        }
        if unity_rule_fires {
            baseline_rule_fracs[1] = Some(ladder.frac_from_top(1.0));
        }
        for (idx, (&(_, row), &yv)) in kept.iter().zip(kept_y.iter()).enumerate() {
            points_data.push((kept_x_frac[idx], ladder.frac_from_top(yv), series_of(row), mark_radii[idx], row));
        }
        y_scale = Some(YScale::Bent(ax_y.transform(), (ladder.lo, ladder.hi)));
        layer_y_frac = Box::new(move |v| ladder.frac_from_top(v));
    } else {
        let (y_min, y_max) = match drawn_y_domain(ax_y, y_ladder_pass.2, !shared_layers.is_empty()) {
            Some(pair) => pair,
            None => unauthored_measure_domain(ax_y, y_dmin, y_dmax, y_ladder_pass.2, !shared_layers.is_empty()),
        };
        // d3 maps a collapsed domain onto the range's midpoint with the one
        // value as its only tick; a `NaN` one (an unparsable authored pair)
        // has neither ticks nor positions.
        let y_span = y_max - y_min;
        let y_transform = ax_y.transform();
        y_tear = crate::torn::ValueTear::of(ax_y.grid.torn_baseline.as_ref(), y_min.min(y_max), y_min.max(y_max)).map(|tear| YTear {
            padded: authored_y_domain(ax_y, y_ladder_pass.2).is_none(),
            bottom: tear.edge == y_min,
            tear,
        });
        // The ladder is the fitted domain's; the scale every consumer reads is widened past a padded tear.
        let (y_lo, y_hi) = match &y_tear {
            Some(t) if t.padded => crate::torn::widen_past(y_transform, (y_min, y_max), t.tear.edge, crate::torn::pad(t.tear.tear.amplitude) / y_ladder_pass.2),
            _ => (y_min, y_max),
        };
        y_scale_caption = CaptionScale::Numeric { kind: NumericScale::of_axis(ax_y)?, domain: (y_lo, y_hi), format: vega_axis_format(ax_y, true)? };
        if ::layout::labels_expr::view::active() {
            ::layout::labels_expr::view::register_continuous("y", y_transform, y_lo, y_hi, ::layout::labels_expr::view::Span::Height);
        }
        let y_from_top = Continuous::new(y_transform, [y_lo, y_hi], [1.0, 0.0]);
        let y_frac = move |v: f64| finite_frac(y_from_top.scale(v));
        if zero_rule_fires {
            baseline_rule_fracs[0] = Some(y_frac(0.0));
        }
        if unity_rule_fires {
            baseline_rule_fracs[1] = Some(y_frac(1.0));
        }
        y_scale = Some(YScale::Bent(y_transform, (y_lo, y_hi)));
        layer_y_frac = Box::new(y_frac.clone());
        let y_eps = y_span.abs() * 1e-9;
        // A ladder production bakes is drawn as is; an unbaked one is Vega's
        // own d3 ticks at `ceil(height / 40)`, which the fitted height decides
        // (settled below, one pass per change).
        let ladder: Vec<f64> = if y_span.is_nan() {
            Vec::new()
        } else if y_span == 0.0 {
            vec![y_min]
        } else if ax_y.tick_values.is_empty() {
            let (count, ..) = y_ladder_pass;
            crate::families::cartesian::unbaked_ticks(ax_y, y_min, y_max, count)
        } else {
            ax_y.tick_values
                .iter()
                .copied()
                .filter(|&tv| tv >= y_min.min(y_max) - y_eps && tv <= y_min.max(y_max) + y_eps)
                .collect()
        };
        let labeling = ax_y.labeling(&ladder, fonts)?;
        for (i, &tv) in ladder.iter().enumerate() {
            y_ticks.push(y_frac(tv));
            y_tick_values.push(tv);
            y_labels.push(ax_y.labels.apply_expr("y", tv, format_y_label(
                tv,
                labeling.ruler.as_ref(),
                labeling.tick_label.as_ref(),
                ax_y.labels.format.as_ref(),
                i,
                ladder.len(),
            )?, i, ladder.len())?);
        }
        for (idx, (&(_, row), &yv)) in kept.iter().zip(kept_y.iter()).enumerate() {
            points_data.push((kept_x_frac[idx], y_frac(yv), series_of(row), mark_radii[idx], row));
        }
    }

    // A torn edge on the plot's own end is no floor: its rung goes unlabeled.
    let y_torn_rung = y_tear.as_ref().filter(|t| !t.padded).map(|t| t.tear.edge);
    let y_is_torn_rung = |value: f64| y_torn_rung.is_some_and(|edge| crate::torn::same_value(value, edge));
    for (label, &value) in y_labels.iter_mut().zip(&y_tick_values) {
        if y_is_torn_rung(value) {
            label.clear();
        }
    }

    // ── Fonts and paddings ───────────────────────────────────────────────
    let x_font_size = ax_x.labels.font.size_or(11.0);
    let x_family = ax_x.labels.font.family_or("sans-serif");
    let x_labels_hidden = ax_x.labels.visible == Some(false);
    let x_label_pad = if x_labels_hidden { 0.0 } else { ax_x.labels.padding.unwrap_or(6.0) };
    let x_axis_offset = ax_x.ticks.offset.unwrap_or(0.0);
    let x_ticks_visible = ax_x.ticks.visible.unwrap_or(true);
    let x_tick_len = ax_x.ticks.length.unwrap_or(6.0);
    let x_limit = ax_x.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    // The x label's `labelFlush` anchor at a position on a plot `pw` wide.
    let x_flush_align =
        |pos: f64, pw: f64| crate::families::line::flush_align(pos, pw, x_label_flush);
    let y_font_size = ax_y.labels.font.size_or(11.0);
    let y_family = ax_y.labels.font.family_or("sans-serif");
    let y_limit = ax_y.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);

    // Visible y tick marks sit between the plot edge and the labels.
    let y_tick_eff = ax_y.tick_len();
    let y_labels_hidden = ax_y.labels.visible == Some(false);
    let y_label_ws: Vec<f64> = y_labels
        .iter()
        .map(|lbl| if y_labels_hidden { Ok(0.0) } else { fonts.measure_shaped(lbl, y_family, y_font_size) })
        .collect::<Result<_, _>>()?;
    // Right-axis label geometry: `y_label_off` is the labels' anchor past
    // the plot edge, `y_label_edge` the ink the rotated title clears. The
    // measure ladder is right-aligned against production's baked gutter
    // (the measured labelPadding of the DRAWN ladder, `axis.drawn_tick_values`:
    // the baked rungs inside the baked domain, `common::drawn_tick_values`,
    // in the proportional Inter stand-in); a point scale's categories are
    // start-aligned at labelPadding and run outward, so their own width is
    // the edge.
    // An unset `labels.align` is Vega's own default for a right axis: labels
    // start at `labelPadding` and run outward, as a point scale's do.
    // The measured `labelPadding` of the DRAWN ladder, the gutter a right-aligned
    // axis reserves past the tick (`mirror_axis.py` re-measures the ghost's the same way).
    let measured_off = || -> Result<f64, String> {
        if y_labels_hidden {
            return Ok(y_tick_eff);
        }
        let mf = measure::stand_in_family(y_family);
        let mut max_w = 0.0_f64;
        // An axis with no baked ladder reserves the cover estimate instead of
        // measuring rungs it never bakes.
        if ax_y.is_log_scale() || ax_y.tick_values.is_empty() {
            max_w = crate::common::estimated_tick_label_gutter(
                fonts,
                y_family,
                y_font_size,
                y_limit,
                ax_y.tick_label.as_ref(),
                ax_y.labels.format.as_ref(),
                ax_y,
                // Production sizes the gutter once over the whole dataset.
                if independent_scale { whole_y.0 } else { y_dmin },
                if independent_scale { whole_y.1 } else { y_dmax },
            )? - crate::common::VALUE_AXIS_BREATHING_ROOM;
        }
        let drawn = crate::common::drawn_tick_values(ax_y);
        for (i, &tv) in drawn.iter().enumerate() {
            let lbl = ax_y.labels.apply_expr("y", tv, format_y_label(
                tv,
                ax_y.ruler.as_ref(),
                ax_y.tick_label.as_ref(),
                ax_y.labels.format.as_ref(),
                i,
                drawn.len(),
            )?, i, drawn.len())?;
            max_w = max_w.max(fonts.measure(&lbl, mf, y_font_size)?);
        }
        Ok(y_tick_eff + max_w.min(y_limit) + crate::common::VALUE_AXIS_BREATHING_ROOM)
    };
    // A left axis puts its labels end-anchored `labelPadding` past the tick, so
    // the gutter is the widest label itself; `labels.align` is a right-axis
    // control. A pinned layer forces the base to the complementary side regardless of
    // its own baked position (`_resolved_layer_y_orients`, `_overlay.py`), where Vega
    // pops the base axis's own `labelAlign` and `labelPadding`.
    let y_left = y_sides.as_ref().map_or(baked_left, |s| s.base == LayerSide::Left);
    // A facet's shared left value axis is the composite's `row_header`, a role apart from the cell.
    let shared_left = y_left && panel.is_some_and(|o| !o.embedded_y);
    let base_moved = y_left != baked_left;
    let y_label_pad = if y_labels_hidden { 0.0 } else if base_moved { MOVED_BASE_LABEL_PAD } else { ax_y.labels.padding.unwrap_or(6.0) };
    let (y_label_off, y_label_align, y_label_anchor, y_label_edge) = if y_ticks.is_empty() {
        // A scale with no ticks draws no tick marks and no labels to reserve.
        (0.0, if y_left { "right" } else { "left" }, if y_left { "end" } else { "start" }, 0.0)
    } else if y_left {
        let off = y_tick_eff + y_label_pad;
        let widest = y_label_ws.iter().fold(0.0_f64, |acc, &w| acc.max(w)).min(y_limit);
        (off, "right", "end", off + widest)
    } else if y_nominal || ax_y.labels.align_kept("right").is_none() || base_moved {
        let off = y_tick_eff + y_label_pad;
        let widest = y_label_ws.iter().fold(0.0_f64, |acc, &w| acc.max(w)).min(y_limit);
        (off, "left", "start", off + widest)
    } else {
        let off = measured_off()?;
        (off, "right", "end", off)
    };
    // Labels above their gridlines sit flush to the gutter's outer edge: a start-anchored right axis ends
    // there, a left axis authored `labels.align: left` starts there. A band y axis keeps its labels centered.
    let y_above = ax_y.labels_above();
    let y_baseline = ax_y.value_label_baseline();
    let (y_text_off, y_text_align, y_text_anchor) = match (y_above, y_left, y_label_align) {
        (true, true, _) if ax_y.labels.align.as_deref() == Some("left") => (y_label_edge, "left", "start"),
        (true, false, "left") => (y_label_edge, "right", "end"),
        _ => (y_label_off, y_label_align, y_label_anchor),
    };
    if ::layout::labels_expr::view::active() && panel.is_none() && ax_y.labels.upright() {
        use ::layout::labels_expr::view::{register_axis, AxisSpec, Orient};
        let orient = if y_left { Orient::Left } else { Orient::Right };
        register_axis("y", AxisSpec { orient, offset: y_label_off, shift: 0.0, align: Some(y_label_align), baseline: None, angle: 0.0, flush: None, style: ax_y.labels.item_style()? });
    }

    // `axis_y.mirror: true`: a ghost axis on the opposite edge repeating the
    // primary's labels and ticks at the primary's own reserved offset
    // (`mirror_axis.py`); a facet's panels paint theirs through the composer.
    let ghost = ax_y.mirror_ghost("scatter")?;
    let mirror_active = panel.is_none() && ghost.is_some();
    // The ghost's own labels and their widths (a format or ruler of its own relabels the primary's).
    let ghost_texts = match &ghost {
        Some(g) => g.texts(&y_tick_values, &y_labels)?,
        None => Vec::new(),
    };
    let ghost_ws = ghost
        .as_ref()
        .map_or(Ok(Vec::new()), |g| g.widths(&y_tick_values, &y_labels, &y_label_ws, |label| if y_labels_hidden { Ok(0.0) } else { fonts.measure_shaped(label, y_family, y_font_size) }))?;
    // A left axis authored `labels.align: right` is the ghost's own edge: the
    // ghost copies it and `mirror_axis.py` re-measures its `labelPadding` over
    // the labels, so they end-anchor one label width past the start-anchored spot.
    let ghost_widest = ghost_ws.iter().fold(0.0_f64, |acc, &w| acc.max(w.min(y_limit)));
    let (ghost_off, ghost_anchor) = if y_left && mirror_active && ax_y.labels.align.as_deref() == Some("right") {
        (measured_off()?, "end")
    } else if y_above && y_left {
        (y_label_off + ghost_widest, "end")
    } else if y_above {
        (y_label_off + ghost_widest, "start")
    } else {
        (y_label_off, if y_left { "start" } else { "end" })
    };

    // A start-aligned (or left-axis) log gutter ends at its widest label Vega keeps: a
    // label `labelOverlap: greedy` hides is drawn at opacity 0 and adds no
    // ink, so the edge depends on the plot size.
    // The ink of rung `i`'s label on a plot `pw` wide and `ph` tall.
    let x_labels_drawn = panel.is_none() && ax_x.labels.visible.unwrap_or(true);
    let y_corners = crate::common::YEdges {
        below: x_labels_drawn && x_edge == crate::common::XEdge::Bottom,
        above: x_labels_drawn && x_edge == crate::common::XEdge::Top,
        base: y_baseline,
    };
    let y_label_ink = |pw: f64, ph: f64, i: usize| {
        let anchor_x = if y_left { -y_text_off } else { pw + y_text_off };
        let y = y_px(ph, y_ticks[i], y_round);
        vega_fit::text_ink_rows(anchor_x, y, y_label_ws[i].min(y_limit), y_font_size, y_text_align, y_corners.baseline(y, ph), crate::text::line_count(&y_labels[i]))
    };
    // Vega's `labelOverlap` thins a measure axis (parity, greedy on a log one); a point scale's
    // categories all draw.
    let y_thinned = |pw: f64, ph: f64| -> Vec<bool> {
        if y_nominal && !ax_y.is_log_scale() {
            vec![true; y_labels.len()]
        } else {
            visible_tick_labels(&y_labels, ax_y.labels.min_gap.unwrap_or(0.0), ax_y.is_log_scale(), |i| y_label_ink(pw, ph, i))
        }
    };
    let y_edge_at = |pw: f64, ph: f64| -> f64 {
        if y_above || !(y_label_align == "left" || y_left) {
            return y_label_edge;
        }
        let visible = y_thinned(pw, ph);
        let widest = y_label_ws.iter().zip(&visible).filter(|(_, &v)| v).fold(0.0_f64, |acc, (&w, _)| acc.max(w.min(y_limit)));
        y_label_off + widest
    };
    // The far edge of a left axis's mirrored ghost, which the legend clears.
    let ghost_edge_at = |pw: f64, ph: f64| -> f64 { if ghost_anchor == "end" { ghost_off } else { y_edge_at(pw, ph) } };

    // `r.y` is the synthetic `WIDE_VALUE_FIELD` on a wide chart — its own
    // default title is production's joined measure-name list
    // (`wide_measures_title`, mirrors `emitters/scatter.py`'s own
    // `chart.y_label or wide_measures_title(chart.wide_measures)?`), never
    // `slug_to_text` on the synthetic field name.
    let y_title_plain = crate::common::measure_title(&r.y, r.y_label.as_deref(), &r.wide_measures, &r.field_labels)?;
    let y_title_plain = if overlays.is_empty() || independent {
        y_title_plain
    } else {
        let layer_titles = overlays
            .iter()
            .map(|o| crate::common::axis_title_text(o.y(), o.label(), &r.field_labels))
            .collect::<Result<Vec<_>, _>>()?;
        ::bind::layers::merged_axis_title(y_title_plain, r.y_label.is_some(), layer_titles)
    };
    let y_title_text = crate::common::wrapped_axis_title(&r.id, "y_label", &y_title_plain, &ax_y.title.font, y_box.0, y_box.1, fonts)?;
    let dual_titles = DualAxisTitles::new(independent, ax_y, r.y_label.as_deref());
    let (val_title_style, layer_title_style) = (dual_titles.base(ax_y), dual_titles.layer(ax_y));
    let y_title_extra = crate::common::y_title_extra(val_title_style, &y_title_text);
    let x_title_w = ::layout::chrome::axis_style::widest_title_line(&ax_x.title, &x_title_text, fonts)?;
    let y_title_w = ::layout::chrome::axis_style::widest_title_line(val_title_style, &y_title_text, fonts)?;
    // Each independent layer's own scale, ladder, labels and title; an unpinned one
    // sits on the base's side.
    let (independents, layer_zero_rules) =
        y_sides.as_ref().map_or_else(Default::default, |sides| sides.scaled(overlays, &layer_rows, &r.x, ax_y));
    let layer_axes: Vec<LayerAxis> = independents
        .iter()
        .zip(overlays)
        .enumerate()
        .map(|(i, (p, overlay))| {
            let extent = match overlay {
                OverlayLayer::Bar(bl) => placed_bar_layer_marks(bl, p.rows, p.x, &nan_x, |row| layer_x_frac(row, p.x, 1.0).is_some())
                    .iter()
                    .fold((0.0_f64, 0.0_f64), |(lo, hi), m| (lo.min(m.from).min(m.to), hi.max(m.from).max(m.to))),
                OverlayLayer::Line(_) | OverlayLayer::Scatter(_) => p.value_extent(p.rows.iter()),
            };
            let extent = ::layout::plot::annotation::widen_y(extent, &r.annotations, ::layout::plot::annotation::YAxis::Layer(i), None, false);
            let frame = LayerAxisFrame {
                family: "scatter",
                ax_y,
                fonts,
                font_family: y_family,
                font_size: y_font_size,
                label_limit: y_limit,
                tick_size: y_tick_eff,
                title_style: layer_title_style,
                field_labels: &r.field_labels,
            };
            // A layer over a categorical y inherits no baked ladder: Vega's own count
            // follows the plot height, settled below like an unbaked base ladder.
            match (y_nominal, p.axis_y.ticks.as_ref().and_then(|t| t.count)) {
                (true, None) => p.axis_at(extent, &frame, y_ladder_pass.0),
                _ => p.axis(extent, &frame),
            }
        })
        .collect::<Result<_, String>>()?;
    // A layer value's offset from the plot top: on the layer's own scale, else the shared one.
    let layer_y_at = |index: usize, v: f64, ph: f64| match layer_axes.get(index) {
        Some(la) => la.scale(ph).scale(v),
        None => ph * layer_y_frac(v),
    };
    // A line or scatter layer's value labels join the fit like any text mark: per
    // layer row its measure, caption width and spot.
    let layer_label_fit = overlays
        .iter()
        .zip(&layer_rows)
        .enumerate()
        .filter_map(|(index, (overlay, rows))| {
            let ml = match overlay {
                OverlayLayer::Line(l) => l.visible_labels(),
                OverlayLayer::Scatter(sl) => sl.point_mark.labels.visible.then_some(&sl.point_mark.labels),
                OverlayLayer::Bar(_) => None,
            }?;
            let is_house = match overlay {
                OverlayLayer::Line(l) => l.label_is_house,
                OverlayLayer::Scatter(sl) => sl.label_is_house,
                OverlayLayer::Bar(_) => unreachable!("a bar layer carries no line or scatter labels"),
            };
            Some((index, overlay, ml, is_house, *rows))
        })
        .map(|(index, overlay, ml, is_house, rows)| {
            ml.refuse_anchors("scatter")?;
            let style = LayerLabelStyle::new(ml, is_house, rows, payload.board_style.as_ref())?;
            let items = ::bind::rows::valued_rows(rows.iter(), overlay.y())
                .into_iter()
                .map(|(row, val)| {
                    let caption = style.caption(row, val, None)?;
                    Ok((row, val, style.width(fonts, &caption.text)?, caption.spot))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok((index, style, r.x.as_str(), items))
        })
        .collect::<Result<Vec<_>, String>>()?;
    // A bar layer's rects over the rows that have an x, per overlay.
    let layer_bar_marks: Vec<Option<Vec<crate::families::layers::BarLayerMark>>> = overlays
        .iter()
        .zip(&layer_rows)
        .map(|(overlay, rows)| match overlay {
            OverlayLayer::Bar(bl) => {
                let x_field = bl.x.as_deref().unwrap_or(r.x.as_str());
                Ok(Some(placed_bar_layer_marks(bl, rows, x_field, &nan_x, |row| layer_x_frac(row, x_field, 1.0).is_some())))
            }
            OverlayLayer::Line(_) | OverlayLayer::Scatter(_) => Ok(None),
        })
        .collect::<Result<_, String>>()?;
    let x_title_extra = crate::common::x_title_extra(&ax_x.title, &x_title_text);

    // ── Title (width-resolved font slot) ────────────────────────────────
    // An over-wide title or subtitle takes the two-line law on every channel shape.
    // A facet panel carries no title: the composite owns it.
    let title_plan = if panel.is_some() {
        None
    } else {
        match layout_title(&r.title_source(), fonts, avail_w)? {
            TitleLayout::Untitled => None,
            TitleLayout::Plan(plan) => {
                plan.warn_truncated(&r.id);
                Some(plan)
            }
        }
    };
    let title_ink = title_plan.as_ref().map(|plan| plan.ink.clone());

    // ── Legend entries + panel width ─────────────────────────────────────
    // `wide_series` (the authored-measure-COMPLETE domain,
    // `bind::wide::wide_series_names` + humanization) feeds a wide chart's
    // domain instead of a row scan — a measure null on every row still owns
    // a domain/palette slot, same law bar.rs's own `color_domain` split
    // applies (`build_chart_domains`).
    let color_domain: &Vec<String> = &bound.color_domain;
    // The board's plan for this chart's color field, if it binds one
    // (#7167) — the point/legend fill defers to it over the local
    // alphabetical color_domain position.
    let category_scale: Option<&crate::common::CategoryColorScale> =
        r.color.as_deref().and_then(|cf| crate::common::category_scale_for(&r.category_colors, cf));
    // `_dot_plot_roles`: one category axis, one measure axis, a color split.
    let dot_plot = r.color.is_some()
        && match (infer_vega_type(&payload.schema.rows, &payload.rows, &r.x)?, infer_vega_type(&payload.schema.rows, &payload.rows, &r.y)?) {
            (VegaType::Nominal, VegaType::Quantitative) | (VegaType::Quantitative, VegaType::Nominal) => true,
            _ => false,
        };
    let layered = !overlays.is_empty();
    let layered_legend =
        LayeredLegend::new(r, payload, overlays, color_domain.as_slice(), category_scale, y_nominal)?;
    let layered_entries = layered_legend.entries(&r.legend);
    let numeric_legends = crate::families::bar::legend::numeric_legends_of(
        None,
        overlays.iter().zip(&layered_legend.plan),
        &r.legend,
        &r.id,
    )?;
    // A layer forces the legend on over a colorless base: one entry per painted
    // series, each carrying its own mark's glyph. A quantitative color keeps
    // only its gradient.
    let legend_shown = panel.is_none()
        && r.legend.visible
        && (layered && !quantitative_color(r) && !layered_entries.is_empty()
            || r.color.is_some() && !color_domain.is_empty());
    let color_scale = bound.color_range.map(|(lo, hi)| ContinuousColor::blues(lo, hi));
    let gradient_title = match (&color_scale, r.color.as_deref()) {
        (Some(_), Some(cf)) if r.legend.visible && panel.is_none() => {
            Some(legend::legend_title_text(cf, &r.legend, &r.field_labels)?)
        }
        _ => None,
    };
    let gradient_id = legend_gradient_id(r);
    // The gradient legend's box at a plot size: its bar follows the plot.
    let gradient_block = |pw: f64, ph: f64| -> Result<Option<(f64, f64)>, String> {
        let (Some(scale), Some(title)) = (&color_scale, &gradient_title) else { return Ok(None) };
        GradientAt::measure(&r.legend, r.color_format.as_ref(), scale, (&gradient_id, title), fonts, (pw, ph)).map(Some)
    };
    // The shape scale: one Vega symbol per category of the shape field's
    // sorted domain, `range.symbol` order. The same field on color merges the
    // two encodings into the color legend (its symbols vary); a shape alone
    // draws its own unconfigured legend.
    let shape_domain =
        r.shape.as_deref().map_or_else(Vec::new, |sf| shape_scale_domain(drawn.iter().copied(), sf, rule_shape));
    let merged_shape = shape_merges_into_color(r, rule_shape, panel.is_none() && ax_y.mirror_requested("scatter")?);
    let shape_legend = match r.shape.as_deref().filter(|_| panel.is_none() && !merged_shape) {
        Some(shape_field) => Some(crate::families::scatter_shape::ShapeLegend::new(
            fonts,
            payload,
            &r.legend,
            shape_field.to_string(),
            shape_domain.clone(),
        )?),
        None => None,
    };
    // A shape channel on the color field merges into the color legend with
    // its own glyphs.
    let mut wide_raw: Vec<&str> = r.wide_measures.iter().map(String::as_str).collect();
    // Without a `color:` dimension the domain is the authored `y:` order; with one it is the sorted cross.
    if r.link_color.as_deref() != Some(::bind::wide::WIDE_KEY_FIELD) {
        wide_raw.sort_unstable();
    }
    let legend_order = if legend_shown {
        let raw_measures = (!wide_series.is_empty()).then_some(wide_raw.as_slice());
        legend_entry_order(&r.legend, &color_domain, raw_measures, super::own_series_order(r, &color_domain, r.whole_rows.as_deref().unwrap_or(&bound.payload.rows)).as_deref())?
    } else {
        Vec::new()
    };
    let unfilled = r.style.point_mark.filled == Some(false);
    let mark_symbol = r.style.point_mark.shape.as_ref().and_then(Value::as_str).filter(|_| r.shape.is_none());
    let legend_glyph_names = color_legend_glyph_names(r, color_domain.len(), merged_shape);
    let base_glyph = layered_legend.base_glyph;
    let color_legend = if legend_shown && layered {
        let layout = legend::vega_legend(&layered_entries, layered_legend.mixed_marks, &layered_legend.title(r)?, &r.legend, fonts)?;
        let layout = numeric_legends.stack_onto(layout, &r.legend, fonts, (payload.width, payload.height))?;
        Some((layered_entries.iter().map(|e| e.label.to_string()).collect(), layout))
    } else if legend_shown {
        let ring = unfilled.then_some(legend_glyph_names.as_slice());
        Some(color_legend_layout(r, &color_domain, &legend_order, fonts, ring, mirror_active)?)
    } else {
        None
    };
    // `_stamp_series_keys` (`converters/chart.py:467-488`) stamps a legend
    // label when a tooltip names a series row and none ranks it with a
    // `ROLE_ORDER`: a dot plot's tooltip always names its series
    // (`_dot_plot_roles`) and ranks it only under a board color scale.
    let stamp_legend_series = tooltip_labels && dot_plot && category_scale.is_none();
    let (legend_w, legend_h) = color_legend.as_ref().map_or((0.0, 0.0), |(_, lg)| (lg.box_w, lg.box_h()));

    // The size legend's symbols follow an authored point shape, unless a shape
    // channel owns the mark's glyph.
    let size_legend_shown = panel.is_none() && r.size.is_some() && r.legend.visible;
    let size_legend = match size_domain.filter(|_| size_legend_shown) {
        Some(domain) => Some(size_legend(r, fonts, domain, mark_symbol.unwrap_or("circle"), payload.board_style.as_ref())?),
        None => None,
    };
    let (size_legend_w, size_legend_h) = size_legend.as_ref().map_or((0.0, 0.0), |sl| (sl.w, sl.h));
    // The size legend stacks under the color legend at Vega's fixed
    // inter-legend margin; with no color legend drawn it is the only legend
    // and sits at the legend column's origin.
    // The shape legend registers last (`encoding` order: color, size, shape).
    // Color and size follow `legend.position`; a shape legend always stacks
    // at the right, under them when that is the edge. Beside a side edge the
    // legends flow downward, beside a top or bottom one along it, each
    // `VEGA_LEGEND_GROUP_MARGIN` past the last; the stack shares its origin.
    let edge = r.legend.position.edge.as_str();
    let stack_vertical = matches!(edge, "left" | "right");
    // A rule layer's shape legend registers ahead of the others and sits above
    // them on the right edge.
    let right_strip = edge == "right" && !r.legend.position.overlay;
    let shape_block = shape_legend.as_ref().filter(|_| right_strip).map(|sl| (sl.w, sl.h));
    // Where each legend sits in the shared stack, given the color legend's
    // box (a gradient's follows the plot, so the stack is laid out per fit
    // pass).
    let legend_stack = |color_block: Option<(f64, f64)>| -> LegendStack {
        let size_block = size_legend_shown.then_some((size_legend_w, size_legend_h));
        let (lead, trail) = if rule_shape { (shape_block, None) } else { (None, shape_block) };
        let slots = [lead, color_block, size_block, trail];
        let placed: Vec<(usize, (f64, f64))> = slots.iter().enumerate().filter_map(|(i, b)| Some((i, (*b)?))).collect();
        let (along, _) = stack_legends(&placed.iter().map(|&(_, b)| b).collect::<Vec<_>>(), !stack_vertical);
        let mut offsets = [0.0_f64; 4];
        for (&(slot, _), off) in placed.iter().zip(along) {
            offsets[slot] = off;
        }
        let at = |off: f64| if stack_vertical { (0.0, off) } else { (off, 0.0) };
        let (_, size) = stack_legends(&[color_block, size_block].into_iter().flatten().collect::<Vec<_>>(), !stack_vertical);
        LegendStack { color_off: at(offsets[1]), size_off: at(offsets[2]), shape_y: offsets[if rule_shape { 0 } else { 3 }], size }
    };
    let color_legend_shown = legend_shown || gradient_title.is_some();
    let edge_stack = color_legend_shown || size_legend_shown;

    // Production's `value_labels` text layer (`_POINT_POS_MAP`) draws one label
    // per kept point at the board font; its ink joins the fit like any mark's,
    // so text and measured advance are fixed ahead of the plot rect.
    let value_labels = r.style.point_mark.labels.as_ref().filter(|l| l.visible);
    value_labels.map(|ml| ml.refuse_anchors("scatter")).transpose()?;
    let value_label_font = value_labels.and_then(|ml| ml.font.as_ref());
    let value_label_family = match (value_labels, value_label_font.and_then(|f| f.family.as_deref())) {
        (None, _) => "",
        (Some(_), Some(f)) => f,
        (Some(_), None) => payload
            .board_style
            .as_ref()
            .and_then(|b| b.font.as_deref())
            .ok_or("scatter: point value labels need board_style.font")?,
    };
    let value_label_size = value_label_font.and_then(|f| f.size).unwrap_or(11.0);
    let spot = value_labels
        .map(|ml| ::layout::plot::placement::CaptionSpot::of(ml.position.as_deref().unwrap_or("top"), (ml.dx, ml.dy), None))
        .transpose()
        .map_err(|e| format!("scatter: {e}"))?;
    // Unread when no labels are drawn.
    let (value_label_align, value_label_baseline, value_label_dx, value_label_dy) =
        spot.map_or(("center", "bottom", 0.0, 0.0), |s| (s.align, s.baseline, s.dx, s.dy));
    // (text, shaped advance) per point, parallel to `points_data`.
    // A categorical y gives the text layer's quantitative `y` no position, so
    // Vega draws none of it.
    let mut value_label_texts: Vec<(String, f64)> = Vec::new();
    if let Some(ml) = value_labels.filter(|_| !y_nominal) {
        let field_is_text = ml.field_is_text(&payload.rows);
        for &(_, _, _, _, row) in &points_data {
            let yv = row_num(row, &r.y)
                .ok_or_else(|| "scatter: internal error: value label y missing".to_string())?;
            let (text, _) = ml
                .field_text(r.style.label_is_house, field_is_text, Some(row), yv)
                .map_err(|e| format!("scatter: {e}"))?;
            let width = fonts.measure_shaped(&text, value_label_family, value_label_size)?;
            value_label_texts.push((text, width));
        }
    }

    // ── Mark geometry ────────────────────────────────────────────────────
    // Vega symbol size is the AREA of the bounding square (data mark
    // d="M3.873,0A…" for size 60; legend symbol r=5 at size 100) — each
    // point's own radius already lives in `points_data` (`mark_radii`,
    // above), constant with no size channel and per-point scaled with one.
    let mark_sw = r.style.point_mark.stroke_width.unwrap_or(0.0);
    let mark_opacity = r.style.point_mark.opacity.unwrap_or(1.0);
    let symbol_stroke_ink = crate::common::symbol_stroke_ink(r.style.point_mark.filled, mark_sw);

    // The x scale's ticks and points at a plot `pw` wide: a date axis moves
    // with the width (a padded scale, Vega's own bare ticks), every other
    // axis was placed above.
    let x_frame_unrounded = |pw: f64| -> Result<XFrame, String> {
        if let Some(axis) = &temporal_x {
            if ::layout::labels_expr::view::active() {
                axis.register(pw);
            }
            return Ok(XFrame {
                ticks: axis.tick_fracs(pw, fonts)?,
                labels: Vec::new(),
                scale: None,
                points: kept.iter().map(|&(_, row)| axis.frac(&row_str(row, &r.x), pw)).collect(),
                rules: [None, None],
            });
        }
        if let Some(axis) = plain_x {
            if ::layout::labels_expr::view::active() {
                axis.register(pw)?;
            }
            let (mut ticks, labels, rules) = axis.ticks_at(pw, ax_x, fonts)?;
            // A band axis sits half a pixel left of its band centers.
            if axis.bandwidth().is_some() {
                ticks.iter_mut().for_each(|t| *t -= 0.5 / pw);
            }
            let points = kept.iter().map(|&(xv, row)| axis.frac(xv, row, &r.x, pw)).collect::<Result<_, String>>()?;
            return Ok(XFrame { ticks, labels, scale: Some(axis.caption_scale(ax_x, pw)?), points, rules });
        }
        if let Some((lo, hi)) = log_x {
            let (ladder, labels) = log_x_axis(ax_x, lo, hi, pw)?;
            if ::layout::labels_expr::view::active() {
                ::layout::labels_expr::view::register_log("x", ladder.lo, ladder.hi, ::layout::labels_expr::view::Span::Width);
            }
            return Ok(XFrame {
                ticks: ladder.ticks.iter().map(|&tv| ladder.frac_from_left(tv)).collect(),
                labels,
                scale: Some(CaptionScale::Numeric { kind: NumericScale::Log, domain: (ladder.lo, ladder.hi), format: vega_axis_format(ax_x, true)? }),
                points: kept.iter().map(|&(xv, _)| ladder.frac_from_left(xv)).collect(),
                rules: [None, None],
            });
        }
        if let Some(lin) = &linear_x {
            let (ticks, labels, rules, domain) = lin.at(pw, |ticks| ax_x.labeling(ticks, fonts))?;
            if ::layout::labels_expr::view::active() {
                ::layout::labels_expr::view::register_continuous("x", lin.transform, domain.0, domain.1, ::layout::labels_expr::view::Span::Width);
            }
            return Ok(XFrame {
                ticks,
                labels,
                scale: Some(CaptionScale::Numeric { kind: NumericScale::of_axis(ax_x)?, domain, format: vega_axis_format(ax_x, true)? }),
                points: kept.iter().map(|&(xv, _)| lin.frac(domain, xv)).collect(),
                rules,
            });
        }
        // A band axis sits half a pixel left of its band centers (Vega places a
        // band tick at `scale(d) + bandwidth / 2` under the axis's own +0.5 shift).
        let band_shift = if x_bandwidth.is_some() { 0.5 / pw } else { 0.0 };
        if ::layout::labels_expr::view::active() && x_nominal {
            use ::layout::labels_expr::view::{register_band, register_point_padded, Span};
            let padding = if mirror_wants_band && x_bandwidth.is_none() { 0.5 } else { point_x_padding(ax_x) };
            if x_bandwidth.is_some() {
                register_band("x", &x_labels, padding, padding, Span::Width)?;
            } else {
                register_point_padded("x", &x_labels, padding, Span::Width)?;
            }
        }
        Ok(XFrame {
            ticks: x_ticks.iter().map(|t| t - band_shift).collect(),
            labels: x_shown.clone(),
            scale: Some(CaptionScale::Discrete { values: x_labels.clone(), format: vega_axis_format(ax_x, false)? }),
            points: kept_x_frac.clone(),
            rules: [None, None],
        })
    };

    // `scale.round` rounds every position the scale yields.
    let x_frame = |pw: f64| -> Result<XFrame, String> {
        let mut frame = x_frame_unrounded(pw)?;
        if let Some(round) = &nominal_round {
            let shift = if x_bandwidth.is_some() { 0.5 / pw } else { 0.0 };
            // A facet's ticks are already rounded, so its unrounded centers come from the scale.
            let centers: Vec<f64> = match plain_x {
                Some(plain) => plain.category_centers().to_vec(),
                None => frame.ticks.iter().map(|t| t + shift).collect(),
            };
            for frac in &mut frame.points {
                *frac = round.snap(*frac, &centers, pw);
            }
            for (tick, center) in frame.ticks.iter_mut().zip(&centers) {
                *tick = round.snap(*center, &centers, pw) - shift;
            }
        } else if x_round {
            let round = |frac: &mut f64| *frac = (*frac * pw).round() / pw;
            frame.ticks.iter_mut().for_each(round);
            frame.points.iter_mut().for_each(round);
            frame.rules.iter_mut().flatten().for_each(round);
        }
        Ok(frame)
    };

    // The ink of every layer's marks and value labels at a plot `pw` by `ph`, in the plot's frame.
    let layer_ink = |pw: f64, ph: f64| -> Result<vega_fit::Bounds, String> {
        let mut b = vega_fit::Bounds::empty_new();
        let b = &mut b;
        // A shared-scale layer's marks reach past a datum by their stroke
        // or point ring.
        for (overlay_index, (overlay, rows)) in overlays.iter().zip(&layer_rows).enumerate() {
            let reach = match overlay {
        OverlayLayer::Line(l) => l.mark_reach(),
        OverlayLayer::Scatter(sl) => {
            symbol_radius(sl.size())
                + crate::common::symbol_stroke_ink(sl.point_mark.filled, sl.point_mark.stroke_width)
        }
        OverlayLayer::Bar(bl) => {
            // A clipped layer adds no ink past the plot.
            if crate::families::layers::layer_clip(overlay.layer_type(), overlay.y(), rows, ax_y, false, independent) {
                continue;
            }
            let stroke = bl.bar_mark.border.width.unwrap_or(0.0);
            let x_field = overlay.x().unwrap_or(&r.x);
            let marks = layer_bar_marks[overlay_index].as_ref().expect("a bar layer has its marks");
            for mark in marks {
                let x_frac = layer_x_frac(mark.row, x_field, pw).expect("marks keep rows with an x");
                let (left, width, _) = bar_x.slot(bl, (rows, x_field), (mark.row, x_frac * pw), pw, bl.x.is_none())?;
                let (y1, y2) = (layer_y_at(overlay_index, mark.from, ph), layer_y_at(overlay_index, mark.to, ph));
                b.union(
                    &vega_fit::Bounds::new(left, y1.min(y2), left + width, y1.max(y2)).expand(stroke),
                );
            }
            continue;
        }
            };
            // A band-step layer's plateaus reach its band edges, where its stroke adds ink.
            let plateaus = match (overlay, step_band(pw)) {
        (OverlayLayer::Line(l), Some(band)) => l.band_step_ink()?.map(|(plateau, reach)| (band, plateau, reach)),
        _ => None,
            };
            for row in *rows {
        let (Some(x_frac), Some(v)) =
            (layer_x_frac(row, overlay.x().unwrap_or(&r.x), pw), row_num(row, overlay.y()))
        else {
            continue;
        };
        let (px, py) = (x_frac * pw, layer_y_at(overlay_index, v, ph));
        b.union(&vega_fit::Bounds::new(px, py, px, py).expand(reach));
        if let Some((band, plateau, plateau_reach)) = &plateaus {
            let (lo, hi) = crate::step_band::band_step_edges(*plateau);
            let left = px - band.bandwidth / 2.0;
            b.union(
                &vega_fit::Bounds::new(left + band.bandwidth * lo, py, left + band.bandwidth * hi, py)
                    .expand(*plateau_reach),
            );
        }
            }
        }
        for (overlay_index, style, x_field, items) in &layer_label_fit {
            for (row, val, width, spot) in items {
        let Some(x_frac) = layer_x_frac(row, x_field, pw) else { continue };
        b.union(&style.ink(x_frac * pw, layer_y_at(*overlay_index, *val, ph), *width, spot));
            }
        }
        for (overlay_index, ((overlay, rows), marks)) in overlays.iter().zip(&layer_rows).zip(&layer_bar_marks).enumerate() {
            let (OverlayLayer::Bar(bl), Some(marks)) = (overlay, marks) else { continue };
            let (sited, centers) = bar_label_sites(bl, rows, marks, pw)?;
            let label_marks: Vec<_> = sited.iter().map(|&i| marks[i]).collect();
            // A bucketed date axis seats its labels at the bucket start, which Vega's fit
            // never reads as ink.
            let bucketed = bar_x
                .temporal
                .zip(label_marks.first())
                .is_some_and(|(axis, mark)| axis.bucket_span(&row_str(mark.row, &r.x), pw).is_some());
            if !bucketed {
                crate::families::bar::marks::layer_bar_label_ink(
        bl, rows, &label_marks, &centers, &|v| layer_y_at(overlay_index, v, ph), ph, fonts, payload.board_style.as_ref(), b,
                )?;
            }
        }
        Ok(*b)
    };

    // The chart's own ink past the plot, set by the fit's ink closure on every
    // pass; the last write is the drawn size's.
    let annotation_reach = std::cell::Cell::new(::layout::plot::annotation::Reach::default());
    // The annotation maps at a plot size: the scales the marks draw with. A
    // scale an annotation cannot be mapped through is refused by name.
    let annotation_ctx = |pw: f64, ph: f64| -> Result<::layout::plot::annotation::AnnotationCtx, Diagnostic> {
        use ::layout::plot::annotation::{AnnotationCtx, AxisMap, Orientation, PlotRect};
        let refuse = |reason: &str| {
            let index = r.annotations.first().map_or(0, |a| a.index);
            ::layout::plot::annotation::model::payload_error(&r.id, index, reason)
        };
        let x = if x_nominal {
            let frame = x_frame(pw)?;
            let shift = if x_bandwidth.is_some() { 0.5 / pw } else { 0.0 };
            let positions = frame.ticks.iter().map(|t| (t + shift) * pw).collect();
            AxisMap::Point { domain: plain_x.and_then(PlainXAxis::raw_domain).map_or_else(|| x_labels.clone(), <[String]>::to_vec), positions, days: None, range: (0.0, pw) }
        } else if let Some(axis) = bar_x.temporal {
            axis.day_domain(pw).map(|extent| AxisMap::Time { extent, range: (0.0, pw), grain: None }).ok_or_else(|| refuse("annotations on a date x need its time scale, not a point scale"))?
        } else if let Some(lin) = bar_x.linear {
            let domain = lin.domain_at(pw);
            match lin.transform {
                d3rs::scale::Transform::Identity => AxisMap::Linear { domain, range: (0.0, pw) },
                transform => AxisMap::Bent { transform, domain, range: (0.0, pw) },
            }
        } else if let Some(log) = &bar_x.log {
            let ladder = log.ladder(pw)?;
            AxisMap::Log { domain: (ladder.lo, ladder.hi), range: (0.0, pw) }
        } else {
            return Err(refuse("annotations cannot map this x axis"));
        };
        let y = match y_scale.as_ref().expect("every y branch sets its scale") {
            YScale::Bent(d3rs::scale::Transform::Identity, domain) => AxisMap::Linear { domain: *domain, range: (ph, 0.0) },
            YScale::Bent(d3rs::scale::Transform::Log { .. }, domain) => AxisMap::Log { domain: *domain, range: (ph, 0.0) },
            YScale::Bent(transform, domain) => AxisMap::Bent { transform: *transform, domain: *domain, range: (ph, 0.0) },
            YScale::Points { fracs, domain } => AxisMap::Point {
                domain: domain.clone(),
                positions: fracs.iter().map(|f| f * ph).collect(),
                days: None,
                range: (ph, 0.0),
            },
        };
        let layer_y = crate::families::layers::layer_y_maps(&y, &layer_axes, overlays.len(), ph);
        Ok(AnnotationCtx {
            annotations: &r.annotations,
            chart_id: &r.id,
            panel: panel.map(|o| o.panel_key),
            plot: PlotRect { x: 0.0, y: 0.0, w: pw, h: ph },
            reach: annotation_reach.get(),
            x,
            y,
            layer_y,
            orientation: Orientation::Vertical,
            fonts,
            canvas: bg,
            clip_id: format!("{}-ann{}", crate::contract::scoped_id(&r.id), panel.map_or(0, |o| o.panel_ordinal)),
            occupied: Vec::new(),
            tear: None,
        })
    };
    if !r.annotations.is_empty() {
        annotation_ctx(svg_w, svg_h)?;
    }

    // ── Fit ──────────────────────────────────────────────────────────────
    let mut fit_err: Option<String> = None;
    // How far the topmost drawn value label reaches above the plot's y=0
    // (see `PanelGeometry::top_axis_overhang`); only a facet reads it.
    let top_overhang = std::cell::Cell::new(0.0_f64);
    // A color legend off the right edge: its origin in plot coordinates, set
    // on every pass (the last is the fitted layout).
    let legend_xy = std::cell::Cell::new((0.0, 0.0));
    let mut ink_pass = |pw: f64, ph: f64, b: &mut vega_fit::Bounds| {
            top_overhang.set(0.0);
            if fit_err.is_some() {
                return;
            }
            let ink = |b: &mut vega_fit::Bounds| -> Result<(), String> {
                let xf = x_frame(pw)?;
                // Label band + rotated y title, on the axis's own side.
                let y_reach = if shared_left { 0.0 } else { y_edge_at(pw, ph) + y_title_extra };
                b.union(&if y_left {
                    vega_fit::Bounds::new(-y_reach, 0.0, pw, ph)
                } else {
                    vega_fit::Bounds::new(0.0, 0.0, pw + y_reach, ph)
                });
                if y_title_extra > 0.0 && panel.is_none_or(|o| o.paint_value_axis) {
                    let x = if y_left { -y_reach } else { pw + y_reach };
                    b.union(&vega_fit::Bounds::new(x, ph / 2.0 - y_title_w / 2.0, x, ph / 2.0 + y_title_w / 2.0));
                }
                let log_visible = Some(y_thinned(pw, ph));
                for (i, &frac) in y_ticks.iter().enumerate() {
                    if y_labels_hidden || log_visible.as_ref().is_some_and(|v| !v[i]) {
                        continue;
                    }
                    let mut label = y_label_ink(pw, ph, i);
                    // A facet's value axis is the composite's `row_footer`, a
                    // role apart from the cell: a label overhanging its own
                    // row's top or bottom edge never moves the row's marks —
                    // only the gutter's WIDTH reaches the cell.
                    if panel.is_some() {
                        top_overhang.set(top_overhang.get().min(label.y1));
                        label.y1 = label.y1.max(0.0);
                        label.y2 = label.y2.min(ph);
                    }
                    if shared_left {
                        continue;
                    }
                    b.union(&label);
                    if mirror_active {
                        let x = if y_left { pw + ghost_off } else { -ghost_off };
                        let align = if ghost_anchor == "end" { "right" } else { "left" };
                        b.union(&vega_fit::text_ink(x, y_px(ph, frac, y_round), ghost_ws[i].min(y_limit), y_font_size, align, y_baseline));
                    }
                }
                // X labels: flush anchors at the plot edges on a continuous
                // scale (labelFlush default true); a nominal scale's bands
                // always center, edges included — tilted per the ladder
                // above (`x_cat_angle`), reusing bar's own rotated-ink law
                // (`common::rotated_category_label_ink`).
                let row_y = x_edge.at(ph, x_axis_offset + x_label_pad);
                // The x axis's own bounds: Vega's `yBounds` beyond the plot
                // rect (`ViewLayout.js:62-65`), read by a bottom legend.
                let mut x_axis = vega_fit::Bounds::new(0.0, 0.0, pw, ph);
                // A facet draws its shared x axis once, below the last row:
                // no panel reserves ink for it.
                if panel.is_none() {
                    if let Some(axis) = &temporal_x {
                        axis.union_label_ink(pw, ph, &mut x_axis, fonts)?;
                    }
                }
                let x_label_visible = (ax_x.is_quantitative && panel.is_none()).then(|| {
                    let widths = xf
                        .labels
                        .iter()
                        .map(|lbl| fonts.measure(lbl, x_family, x_font_size))
                        .collect::<Result<Vec<f64>, _>>()?;
                    Ok::<Vec<bool>, String>(visible_tick_labels(&xf.labels, ax_x.labels.min_gap.unwrap_or(0.0), ax_x.is_log_scale(), |i| {
                        let pos = xf.ticks[i] * pw;
                        vega_fit::text_ink_rows(
                            pos,
                            row_y,
                            widths[i].min(x_limit),
                            x_font_size,
                            x_flush_align(pos, pw),
                            x_edge.baseline(),
                            crate::text::line_count(&xf.labels[i]),
                        )
                    }))
                });
                let x_label_visible = x_label_visible.transpose()?;
                for (i, (&frac, lbl)) in
                    xf.ticks.iter().zip(xf.labels.iter()).enumerate().filter(|_| panel.is_none() && !x_labels_hidden)
                {
                    if x_label_visible.as_ref().is_some_and(|v| !v[i]) {
                        continue;
                    }
                    let pos = frac * pw;
                    // Shaped: Vega bounds the drawn label (laws-shared.md, shaped vs raw).
                    let w = fonts.measure_shaped(lbl, x_family, x_font_size)?;
                    if x_cat_angle != 0.0 {
                        x_axis.union(&crate::common::rotated_category_label_ink(
                            pos,
                            row_y,
                            w.min(x_limit),
                            x_font_size,
                            x_cat_align,
                            x_cat_baseline,
                            x_cat_angle,
                            crate::text::line_count(lbl) - 1,
                        ));
                        continue;
                    }
                    let align = x_flush_align(pos, pw);
                    x_axis.union(&vega_fit::text_ink_rows(
                        pos,
                        row_y,
                        w.min(x_limit),
                        x_font_size,
                        align,
                        x_edge.baseline(),
                        crate::text::line_count(lbl),
                    ));
                }
                // Outermost drawn tick strokes.
                if x_ticks_visible && panel.is_none() {
                    let tw = ax_x.ticks.width.unwrap_or(1.0);
                    if let (Some(&first), Some(&last)) = (xf.ticks.first(), xf.ticks.last()) {
                        for frac in [first, last] {
                            let pos = frac * pw;
                            let (near, far) = (x_edge.at(ph, x_axis_offset), x_edge.at(ph, x_axis_offset + x_tick_len));
                            x_axis.union(&vega_fit::Bounds::new(pos, near.min(far), pos, near.max(far)).expand(tw));
                        }
                    }
                }
                b.union(&x_axis);
                if x_title_extra > 0.0 && panel.is_none() {
                    let (y1, y2) = match x_edge {
                        crate::common::XEdge::Bottom => (0.0, ph + (b.y2 - ph).max(x_axis_offset) + x_title_extra),
                        crate::common::XEdge::Top => (-((-b.y1).max(x_axis_offset) + x_title_extra), ph),
                    };
                    x_axis.union(&vega_fit::Bounds::new(pw / 2.0 - x_title_w / 2.0, y1, pw / 2.0 + x_title_w / 2.0, y2));
                    b.union(&x_axis);
                }
                // Symbol ink: every point expanded by its own circle radius
                // and, when unfilled, its stroke (a filled point has no stroke
                // color, so boundStroke adds none).
                for (&(_, y_frac, _, pr, _), &x_frac) in points_data.iter().zip(&xf.points) {
                    let px = x_frac * pw;
                    let py = y_px(ph, y_frac, y_round);
                    b.union(&vega_fit::Bounds::new(px, py, px, py).expand(pr + symbol_stroke_ink));
                }
                for ((&(_, y_frac, _, _, _), &x_frac), (_, w)) in points_data.iter().zip(&xf.points).zip(&value_label_texts) {
                    b.union(&vega_fit::text_ink(
                        x_frac * pw + value_label_dx,
                        y_px(ph, y_frac, y_round) + value_label_dy,
                        *w,
                        value_label_size,
                        value_label_align,
                        value_label_baseline,
                    ));
                }
                b.union(&layer_ink(pw, ph)?);
                for (la, zero_rule) in layer_axes.iter().zip(&layer_zero_rules) {
                    la.union_axis_ink(b, (pw, ph), 0.0, y_limit, y_font_size);
                    if let Some(width) = zero_rule {
                        let y = la.scale(ph).scale(0.0);
                        b.union(&vega_fit::Bounds::new(0.0, y, pw, y).expand(*width));
                    }
                }
                // Baseline rules' own ink — each a full-plot-width (Y) or
                // full-plot-height (X) stroke at its exact scale position,
                // unioned the way `line.rs`'s ink pass does, or the fitted
                // margins are wrong once it paints (it can land outside
                // [0, ph]/[0, pw] entirely, e.g. an all-negative measure
                // axis). Each pair shares ONE `grid.threshold` style
                // (production styles them from the same zero_style object
                // per axis), so the width is read once per axis.
                if let Some(z) = ax_y.grid.threshold.as_ref() {
                    for frac in baseline_rule_fracs.into_iter().flatten() {
                        let ry = y_px(ph, frac, y_round);
                        b.union(
                            &vega_fit::Bounds::new(0.0, ry, pw, ry).expand(z.width.unwrap_or(2.0)),
                        );
                        if rule_shape {
                            b.union(
                                &vega_fit::Bounds::new(0.0, ry, 0.0, ry)
                                    .expand(crate::common::symbol_radius(RULE_POINT_AREA)),
                            );
                        }
                    }
                }
                if let Some(zx) = ax_x.grid.threshold.as_ref() {
                    for frac in xf.rules.into_iter().flatten() {
                        let rx = pw * frac;
                        b.union(
                            &vega_fit::Bounds::new(rx, 0.0, rx, ph).expand(zx.width.unwrap_or(2.0)),
                        );
                        if rule_shape {
                            b.union(
                                &vega_fit::Bounds::new(rx, 0.0, rx, 0.0)
                                    .expand(crate::common::symbol_radius(RULE_POINT_AREA)),
                            );
                        }
                    }
                }
                // Annotation text clears the ink so far: axes, titles, marks.
                annotation_reach.set(::layout::plot::annotation::Reach::past(b, pw, ph));
                let mut annotation_x2 = 0.0_f64;
                if !r.annotations.is_empty() {
                    if let Some(ab) = annotation_ctx(pw, ph).ok().and_then(|ctx| ::layout::plot::annotation::bounds(&ctx)) {
                        b.union(&ab);
                        annotation_x2 = ab.x2;
                    }
                }
                // Legend: a right one (with the size and shape legends
                // stacked under it) at the view ink's right edge + offset;
                // any other edge through `legendParams`, the y axis sitting
                // right so `xBounds.x1` is the plot's own 0.
                let ghost_reach = if y_left && mirror_active { ghost_edge_at(pw, ph) } else { 0.0 };
                let right_edge = layer_axes.iter().fold(if y_left { pw + ghost_reach } else { pw + y_reach }, |edge, la| {
                    la.widen_axes((0.0, edge), pw, 0.0).1
                });
                // A side legend clears annotation text past the plot too.
                let right_edge = right_edge.max(annotation_x2);
                let lx = right_edge + ::layout::plot::legend::OFFSET;
                let color_block = if legend_shown { Some((legend_w, legend_h)) } else { gradient_block(pw, ph)? };
                let stack = legend_stack(color_block);
                if edge_stack && !right_strip {
                    let x_bounds = (if y_left { -y_reach } else { 0.0 }, pw + ghost_reach);
                    let x_bounds = layer_axes.iter().fold(x_bounds, |bounds, la| la.widen_axes(bounds, pw, 0.0));
                    let x_bounds = (x_bounds.0, x_bounds.1.max(annotation_x2));
                    let origin = legend::legend_origin(&r.legend.position, x_bounds, (x_axis.y1.min(annotation_ctx(pw, ph).ok().map_or(0.0, |c| ::layout::plot::annotation::text_y1(&c))), x_axis.y2), (pw, ph), stack.size);
                    legend_xy.set(origin);
                    if let Some(reach) = legend::legend_fit_bounds(&r.legend.position, origin, stack.size) {
                        b.union(&reach);
                    }
                } else {
                    // A side legend joins the view bounds by its far edge alone
                    // (`legend_fit_bounds`), so one taller than its plot costs
                    // the plot nothing.
                    let widths = [
                        color_block.map(|(w, _)| w),
                        size_legend_shown.then_some(size_legend_w),
                        shape_legend.as_ref().map(|sl| sl.w),
                    ];
                    for w in widths.into_iter().flatten() {
                        b.union(&vega_fit::Bounds::new(lx + w, 0.0, lx + w, 0.0));
                    }
                }
                if let Some(sl) = shape_legend.as_ref().filter(|_| !right_strip) {
                    b.union(&vega_fit::Bounds::new(lx, stack.shape_y, lx + sl.w, stack.shape_y + sl.h));
                }
                Ok(())
            };
            if let Err(e) = ink(b) {
                fit_err = Some(e);
            }
    };
    let m = match panel {
        Some(o) => vega_fit::pad_plot(o.plot_w, o.plot_h, &mut ink_pass, None),
        None => vega_fit::fit_plot(view_w, svg_h, (pad_l, pad_r, pad_t, pad_b), &mut ink_pass, title_ink.as_ref()),
    };
    if let Some(e) = fit_err {
        return Err(e.into());
    }
    let (plot_w, plot_h) = (m.plot_w, m.plot_h);
    // Vega counts the unbaked ladder against the plot it lands in; the labels
    // move the plot only by their width, so the count settles in a pass or two.
    let nominal_layer_ladder = y_nominal && independent;
    if (!y_nominal && !ax_y.is_log_scale() && ax_y.tick_values.is_empty() || nominal_layer_ladder)
        && (panel.is_none() || independent_scale)
    {
        let (count, pass, _) = y_ladder_pass;
        let settled = crate::families::cartesian::vl_default_tick_count(plot_h).max(1);
        if settled != count {
            if pass >= 4 {
                return Err(format!("scatter: the y ladder of {:?} does not settle on a tick count", r.y).into());
            }
            return fit(bound, payload, fonts, panel, Some((settled, pass + 1, plot_h)));
        }
    }
    // A padded domain is drawn over the height it was widened for.
    if (y_pad != 0.0 || y_tear.as_ref().is_some_and(|t| t.padded)) && panel.is_none() && (plot_h - y_ladder_pass.2).abs() > 1e-9 {
        let (count, pass, _) = y_ladder_pass;
        if pass >= 4 {
            return Err(format!("scatter: the padded y domain of {:?} does not settle on a plot height", r.y).into());
        }
        return fit(bound, payload, fonts, panel, Some((count, pass + 1, plot_h)));
    }
    // A facet panel's canvas starts at its plot's top edge: Vega's grid
    // layout works in the cell's own frame, where a mark reaching above the
    // plot has a NEGATIVE bound that the composite (not the panel) turns into
    // row spacing and its top margin. Only the left ink is kept as a margin,
    // which `compose_facet`'s `canvas_x` already subtracts back out.
    let (left_margin, top_margin) = (
        panel.map_or(m.left, |o| m.left.max(o.left_overhang)),
        if panel.is_some() { 0.0 } else { m.top },
    );

    // ── Emission ─────────────────────────────────────────────────────────
    // A panel's canvas is its plot plus the ink margins the fit measured.
    let (canvas_w, canvas_h) = match panel {
        Some(_) => (left_margin + plot_w + m.right, top_margin + plot_h),
        None => (view_w, svg_h),
    };
    let frame = ChartFrame::new(canvas_w, canvas_h, (pad_l, pad_r, pad_t, pad_b), bg);
    let head = match (m.title_pos, &title_plan) {
        (Some((tx, ty)), Some(plan)) => plan.nodes(&r.title_source(), pad_l + left_margin + tx, pad_t + top_margin + ty),
        _ => Vec::new(),
    };

    let group_x = pad_l + left_margin;
    let group_y = pad_t + top_margin;
    let mut plot: Vec<Node> = Vec::new();

    let xf = x_frame(plot_w)?;
    let points_data: Vec<PointDatum> =
        points_data.into_iter().zip(&xf.points).map(|(mut point, &x_frac)| { point.0 = x_frac; point }).collect();
    let x_pos = |frac: f64| frac * plot_w;
    let y_pos = |frac: f64| y_px(plot_h, frac, y_round);
    let (rx1, rx2) = crate::common::floor_rule_span(plot_w, ax_x, ax_x.ticks.visible.unwrap_or(true) || temporal_x.as_ref().is_some_and(|axis| axis.draws_ticks()), xf.ticks.iter().map(|&frac| crate::common::tick_round(x_pos(frac))));
    // The floor rule also spans the full stroke of a vertical rule standing on its edge.
    let x_rule_w = ax_x.grid.threshold.as_ref().map_or(0.0, |zx| zx.width.unwrap_or(2.0));
    let floor_span = xf.rules.iter().flatten().fold((rx1, rx2), |(lo, hi), &frac| (lo.min(x_pos(frac) - x_rule_w / 2.0), hi.max(x_pos(frac) + x_rule_w / 2.0)));
    let paint_value_axis = panel.is_none_or(|o| o.paint_value_axis);
    // A point on a right axis' edge overhangs the plot by its radius; the axis stands off it.
    let edge_reach = points_data.iter().filter(|_| !y_left && !x_nominal && !y_nominal).map(|p| x_pos(p.0) + p.3 - plot_w).fold(0.0, f64::max);
    let value_axis_dx = panel.filter(|o| !o.embedded_y).map_or(0.0, |o| o.value_axis_right_overhang) + edge_reach;
    // The value axis edges the ticks start from: a baseline rule reaches them so its continued tick meets it.
    let y_edge_x = if y_left { 0.5 } else { plot_w + value_axis_dx + 0.5 };
    let y_edges: Vec<f64> = if y_tick_eff > 0.0 && paint_value_axis {
        std::iter::once(y_edge_x).chain(mirror_active.then_some(if y_left { plot_w + 0.5 } else { 0.5 })).collect()
    } else {
        Vec::new()
    };
    // Outer edges of the value-label gutters, where above-gridline labels sit flush and the rules run out to;
    // a panel that paints no value axis keeps its rules in.
    let y_label_edges: Vec<f64> = if y_above && paint_value_axis {
        let primary = if y_left { 0.5 - y_label_edge } else { plot_w + value_axis_dx + 0.5 + y_label_edge };
        let ghost_edge = mirror_active.then(|| if y_left { plot_w + 0.5 + ghost_off } else { 0.5 - ghost_off });
        std::iter::once(primary).chain(ghost_edge).collect()
    } else {
        Vec::new()
    };
    let y_plot_edge_x = if y_left { 0.5 } else { plot_w + 0.5 };
    let (rx1, rx2) = {
        let joined = crate::common::join_rule_to_edges(floor_span, &y_edges);
        if crate::common::rule_reaches(floor_span, y_plot_edge_x) { crate::common::reach_label_edges(joined, &y_label_edges) } else { joined }
    };

    // Each tear rests on its plot edge. Where the two meet, each stops at the other's torn edge, so
    // neither overshoots into paper the other has torn away.
    let x_rest = linear_x.as_ref().or_else(|| plain_x.and_then(PlainXAxis::linear)).zip(ax_x.grid.torn_baseline.as_ref()).and_then(|(lin, tear)| {
        let value = lin.torn_edge(plot_w)?;
        let edge_px = if lin.frac(lin.domain_at(plot_w), value) < 0.5 { 0.5 } else { plot_w + 0.5 };
        let inward = crate::torn::torn_inward(edge_px, 0.0, plot_w);
        Some((inward, edge_px, crate::torn::tear_cubics(tear.amplitude, (0.5, plot_h + 0.5), edge_px, inward, value)))
    });
    let y_rest = y_tear.as_ref().map(|t| {
        let edge_px = if t.bottom { plot_h + 0.5 } else { 0.5 };
        let inward = crate::torn::torn_inward(edge_px, 0.0, plot_h);
        (inward, edge_px, crate::torn::tear_cubics(t.tear.tear.amplitude, (0.5, plot_w + 0.5), edge_px, inward, t.tear.edge))
    });
    // The tears' cubics, which the gridlines below run onto.
    let x_torn = x_rest.as_ref().map(|(inward, edge_px, cubics)| match &y_rest {
        Some((y_inward, _, y_cubics)) => {
            let at = crate::torn::torn_across_at(y_cubics, *edge_px);
            let (from, to) = if *y_inward < 0.0 { (0.5, at) } else { (at, plot_h + 0.5) };
            (*inward, crate::torn::torn_slice(cubics, from, to, 0.0))
        }
        None => (*inward, cubics.clone()),
    });
    let torn = y_rest.as_ref().map(|(inward, edge_px, cubics)| match &x_rest {
        Some((x_inward, _, x_cubics)) => {
            let at = crate::torn::torn_across_at(x_cubics, *edge_px);
            let (from, to) = if *x_inward > 0.0 { (at, plot_w + 0.5) } else { (0.5, at) };
            (*inward, crate::torn::torn_slice(cubics, from, to, 0.0))
        }
        None => (*inward, cubics.clone()),
    });

    // Gridlines — grid/tick positions round to whole pixels (Vega
    // tickRound), then take the axis group's +0.5 crispness shift; labels
    // keep exact positions.
    if ax_x.grid.visible.unwrap_or(false) {
        let gc = crate::common::required_ink(ax_x.grid.color.as_deref(), "scatter", "axis_x.grid.color")?;
        let gw = ax_x.grid.width.unwrap_or(1.0);
        let go = ax_x.grid.opacity.unwrap_or(1.0);
        let lines = xf
            .ticks
            .iter()
            .map(|&frac| {
                let gx = crate::common::tick_round(x_pos(frac));
                let (gy1, gy2) = match &torn {
                    Some((inward, cubics)) if *inward < 0.0 => (0.5, crate::torn::torn_across_at(cubics, gx)),
                    Some((_, cubics)) => (crate::torn::torn_across_at(cubics, gx), plot_h + 0.5),
                    None => (0.5, plot_h + 0.5),
                };
                crate::dash::line(
                    Role::Grid,
                    (gx, gy1),
                    (gx, gy2),
                    ax_x.grid.stroke(gc, gw).num("opacity", go),
                )
            })
            .collect();
        plot.push(::layout::contract::grid_group(lines));
    }
    if ax_y.grid.visible.unwrap_or(false) {
        let gc = crate::common::required_ink(ax_y.grid.color.as_deref(), "scatter", "axis_y.grid.color")?;
        let gw = ax_y.grid.width.unwrap_or(1.0);
        let go = ax_y.grid.opacity.unwrap_or(1.0);
        let reach = crate::common::reach_label_edges((0.5, plot_w + 0.5), &y_label_edges);
        let labeled = y_thinned(plot_w, plot_h);
        let lines = y_ticks
            .iter()
            .enumerate()
            .filter(|&(i, _)| !y_is_torn_rung(y_tick_values[i]))
            .map(|(i, &frac)| {
                let gy = crate::common::tick_round(y_pos(frac));
                // A rule whose label thinned away has nothing to carry in the gutter.
                let (gx1, gx2) = if labeled[i] { reach } else { (0.5, plot_w + 0.5) };
                let (gx1, gx2) = match &x_torn {
                    Some((inward, cubics)) if *inward < 0.0 => (gx1, gx2.min(crate::torn::torn_across_at(cubics, gy))),
                    Some((_, cubics)) => (gx1.max(crate::torn::torn_across_at(cubics, gy)), gx2),
                    None => (gx1, gx2),
                };
                crate::dash::line(
                    Role::Grid,
                    (gx1, gy),
                    (gx2, gy),
                    ax_y.grid.stroke(gc, gw).num("opacity", go),
                )
            })
            .collect();
        plot.push(::layout::contract::grid_group(lines));
    }

    if let (Some(t), Some((_, cubics))) = (&y_tear, &torn) {
        // The tear takes the x gridlines' ink, a rung quieter than the y rung it replaces.
        let gc = crate::common::required_ink(ax_x.grid.color.as_deref(), "scatter", "axis_x.grid.color")?;
        plot.push(crate::torn::torn_node(cubics, false, gc, ax_x.grid.width.unwrap_or(1.0)));
    }

    if let Some((_, cubics)) = &x_torn {
        let gc = crate::common::required_ink(ax_y.grid.color.as_deref(), "scatter", "axis_y.grid.color")?;
        plot.push(crate::torn::torn_node(cubics, true, gc, ax_y.grid.width.unwrap_or(1.5)));
    }

    plot.extend(crate::families::layers::layer_grids(&layer_axes, ax_y, (plot_w, plot_h), "scatter")?);
    let annotations = (!r.annotations.is_empty()).then(|| annotation_ctx(plot_w, plot_h)).transpose()?;
    let under_annotations = plot.len();
    if let Some(ctx) = &annotations {
        plot.extend(::layout::plot::annotation::nodes(ctx, ::layout::plot::annotation::Plane::Background)?);
    }

    // Points.
    let color_for = |series: &str| -> Result<String, String> {
        if color_domain.is_empty() {
            return Ok(r.style.single_series_fill.clone());
        }
        crate::common::series_color(series, &color_domain, &r.series_palette, category_scale, &::layout::pattern::PatternPlan::default()).map(::layout::pattern::Paint::into_color)
    };
    // Any date x, even one typed ordinal, links as its ISO date.
    let x_law = if x_dates {
        let panel_fields: Vec<&str> = r.panel_axes.iter().map(|a| a.field.as_str()).collect();
        Some(::bind::x_type::resolve_cartesian_x_type(
            &payload.schema.rows,
            &payload.rows,
            &r.x,
            &r.style.axis_x.x_axis(),
            "scatter",
            false,
            &panel_fields,
        )?)
    } else {
        None
    };
    let x_link_text = match &x_law {
        _ if !r.style.axis_x.x_axis().is_nominal() && ::bind::temporal::has_labeled_bucket(&payload.rows, &r.x) => crate::href::LinkText::Date,
        Some(_) => crate::href::LinkText::Date,
        None => crate::href::LinkText::Raw,
    };
    let datum_link = r.link.as_deref().map(|template| crate::href::DatumLink {
        template,
        open: r.link_open,
        x: crate::href::LinkField { name: &r.x, text: x_link_text },
        y: Some(crate::href::LinkField::raw(&r.link_y)),
        color: r.link_color.as_deref().map(crate::href::LinkField::raw),
        context: r.link_context.as_ref(),
    });
    // A layered base whose x rows were rewritten (labeled buckets, or canonicalized to a bucketed
    // calendar grain) carries its own data and loses its links (`_disable_private_data_channel`).
    let base_has_own_data = x_law.as_ref().is_some_and(|law| matches!(law.fill_grain, ::bind::x_type::Grain::Calendar(_)))
        || r.link_x_labeled;
    let base_linked = overlays.is_empty() || !base_has_own_data;
    let miter_limit = r
        .style
        .point_mark
        .shape
        .as_ref()
        .and_then(Value::as_str)
        .and_then(|symbol| crate::families::scatter_shape::miter_limit(crate::families::scatter_shape::half_extents(symbol, 1.0)));
    // Front-end contract: `_scatter_roles`, ported. y (dependent) leads, x
    // (independent) follows; a bound color channel promotes to a swatched
    // header. `xv` here is already the row's raw x reading (not the scaled
    // position) -- reused directly rather than re-reading the row.
    let y_axis_title = crate::common::measure_title(&r.y, crate::common::hover_label(r.y_label.as_deref()), &r.wide_measures, &r.field_labels)?;
    let x_axis_title = crate::common::axis_title_text(&r.x, crate::common::hover_label(r.x_label.as_deref()), &r.field_labels)?;
    let color_title = match r.color.as_deref() {
        Some(cf) => legend::color_channel_title(cf, &r.legend, &r.field_labels)?,
        None => String::new(),
    };
    // Baseline rules — `BaselineFeature`'s `datum: 0`/`datum: 1` layers.
    // Production's `_insert_rule` (#8343) routes a scatter's rule to
    // `spec.underlays`, painted BENEATH the points. `apply()` calls
    // `_apply_zero_or_top`, `_apply_unity`, then `_apply_x_threshold` for
    // datum 0 and 1 — so the Y-zero rule (`baseline_rule_fracs[0]`) always
    // paints before the Y-unity rule (`baseline_rule_fracs[1]`), which
    // paints before the X-zero rule (`baseline_rule_fracs_x[0]`), which
    // paints before the X-unity rule (`baseline_rule_fracs_x[1]`) — each
    // array's own index order, Y before X. Each paints at its EXACT scale
    // position — Vega rounds grid and tick positions but never a rule mark.
    //
    // Mark-group ids: `translate.py`'s `_translate_standard` only promotes
    // to a VL `layer[]` spec when a baseline feature actually appends an
    // underlay/rule layer — `vl["layer"] = [*under_layers, main_layer,
    // *rule_layers]` — so a fired rule's layer index is its position in
    // the UNDERLAYS list (only the rules that actually fire), not its
    // fixed slot in `baseline_rule_fracs`/`baseline_rule_fracs_x`.
    // `fired_rule_count` tracks that running position across BOTH loops;
    // the points inherit whatever index comes after the last fired rule.
    let mut fired_rule_count = 0;
    if let Some(z) = ax_y.grid.threshold.as_ref() {
        let zc = z.stroke();
        let zw = z.width.unwrap_or(2.0);
        for (i, frac) in baseline_rule_fracs.iter().enumerate() {
            let Some(frac) = frac else { continue };
            let gy = y_pos(*frac);
            let rule_layer_name = if rule_shape {
                format!("layer_{fired_rule_count}_layer_0_marks")
            } else {
                format!("layer_{fired_rule_count}_marks")
            };
            plot.push(crate::contract::item_group(
                "rule",
                &rule_layer_name,
                ::layout::contract::ItemRole::RuleMark,
                crate::contract::Reads::Hidden,
                |aria| {
                    Node::line(Role::Rule, (rx1, gy), (rx2, gy), Attrs::new().set("stroke", zc).num("stroke-width", zw).extend(aria))
                },
            )?);
            if let Some(shape_field) = r.shape.as_deref().filter(|_| rule_shape) {
                let rule_value = if i == 0 { 0.0 } else { 1.0 };
                let aria = rule_aria(tooltip_labels, &r.style.tooltip_format.spec, &y_axis_title, rule_value)?;
                plot.extend(rule_point((0.0, gy), (shape_field, aria.as_ref(), fired_rule_count), (zc, zw))?);
            }
            fired_rule_count += 1;
        }
    }
    if let Some(zx) = ax_x.grid.threshold.as_ref() {
        let zc = zx.stroke();
        let zw = zx.width.unwrap_or(2.0);
        for (i, frac) in xf.rules.iter().enumerate() {
            let Some(frac) = frac else { continue };
            let gx = x_pos(*frac);
            let layer = fired_rule_count;
            let rule_layer_name = if rule_shape {
                format!("layer_{layer}_layer_0_marks")
            } else {
                format!("layer_{layer}_marks")
            };
            fired_rule_count += 1;
            plot.push(crate::contract::item_group(
                "rule",
                &rule_layer_name,
                ::layout::contract::ItemRole::RuleMark,
                crate::contract::Reads::Hidden,
                |aria| {
                    Node::line(Role::Rule, (gx, 0.0), (gx, plot_h), Attrs::new().set("stroke", zc).num("stroke-width", zw).extend(aria))
                },
            )?);
            if let Some(shape_field) = r.shape.as_deref().filter(|_| rule_shape) {
                let rule_value = if i == 0 { 0.0 } else { 1.0 };
                let aria = rule_aria(tooltip_labels, &r.style.tooltip_format.spec, &x_axis_title, rule_value)?;
                plot.extend(rule_point((gx, 0.0), (shape_field, aria.as_ref(), layer), (zc, zw))?);
            }
        }
    }

    // The points sit one layer index past the last fired rule (`main_layer`
    // in `_translate_standard`'s `[*under_layers, main_layer,
    // *rule_layers]`); with no fired rule the spec stays un-layered, so
    // Vega's own default group name ("marks") applies instead.
    let points_layer_name = if fired_rule_count > 0 || value_labels.is_some() {
        format!("layer_{fired_rule_count}_marks")
    } else {
        "marks".to_string()
    };

    let ghosts_on = (panel.is_some_and(|o| o.has_mirror) || mirror_active) && tooltip_labels;
    let ghost_ink = if ghosts_on {
        r.style.axis_y.labels.font.color.clone().ok_or("scatter: axis_y.labels.font.color absent (theme required)")?
    } else {
        String::new()
    };
    let mut ghost_points: Vec<(String, f64, f64, String, Option<String>)> = Vec::new();
    // With a shape channel the ghost rule layer carries a small point per datum beside its rule.
    let mut ghost_symbols: Vec<(PathData, f64, f64, String, String, Option<String>)> = Vec::new();
    // Only an unauthored value label reads the board's text ink.
    let value_label_ink = match (value_labels, value_label_font.and_then(|f| f.color.clone())) {
        (_, Some(color)) => color,
        (Some(_), None) => crate::common::canvas_label_ink(payload.board_style.as_ref(), &r.canvas)?,
        (None, None) => String::new(),
    };
    let mut value_label_marks: Vec<(f64, f64, Option<String>, String, Option<String>, Option<String>, f64)> = Vec::new();
    for (datum, (x_frac, y_frac, series, mark_r, row)) in points_data.iter().enumerate() {
        let (cx, cy) = (x_pos(*x_frac), y_pos(*y_frac));
        let patch = crate::point_conditional::patch_of(r.style.conditional.as_ref(), row, &r.wide_measures)?;
        let mark_r = &patch.size.map_or(*mark_r, crate::common::symbol_radius);
        let channel_ink = match &color_scale {
            Some(scale) => {
                let field = r.color.as_deref().expect("a color scale implies a color channel");
                scale.fill(row_num(row, field).expect("a drawn row carries its quantitative color reading"))
            }
            None => color_for(series)?,
        };
        // An unfilled mark keeps the authored interior and strokes in the
        // color channel's ink, or the mark's own color with no channel.
        let point_unfilled = patch.filled.map_or(unfilled, |filled| !filled);
        let (fill, stroke) = if point_unfilled {
            let stroke = match &patch.color {
                Some(color) => color.as_str(),
                None if r.color.is_some() => channel_ink.as_str(),
                None => unfilled_stroke(r),
            };
            let interior = patch
                .fill
                .clone()
                .or_else(|| r.style.point_mark.fill.clone())
                .ok_or("scatter: a conditional rule that unfills a point needs a fill")?;
            (interior, Some(stroke.to_string()))
        } else {
            (patch.color.clone().unwrap_or_else(|| channel_ink.clone()), None)
        };
        let point_sw = patch.stroke_width.unwrap_or(mark_sw);
        let point_opacity = patch.opacity.unwrap_or(mark_opacity);
        let extra = crate::families::tooltip_extra::rows_for(&r.tooltip, row, &bound.payload.schema.rows)?;
        let aria = if tooltip_labels && dot_plot {
            let (category_field, measure_field, value_title) =
                if y_nominal { (&r.y, &r.x, &x_axis_title) } else { (&r.x, &r.y, &y_axis_title) };
            let series_field = r.color.as_deref().expect("dot_plot implies a color channel");
            let value = row_num(row, measure_field)
                .expect("a dot plot's measure axis is quantitative");
            let series_value = row_str(row, series_field);
            Some(crate::contract::dot_plot_aria_label(&crate::contract::DotPlotTooltip {
                category: &row_str(row, category_field),
                // A bound category-color scale bakes its domain, and the
                // tooltip then ranks the series in it (`_series_order_role`).
                order: category_scale.map(|_| crate::contract::tooltip_order_rank(&color_domain, &series_value)),
                series: &series_value,
                value_title,
                value,
                value_format: &r.style.tooltip_format,
                extra: &extra,
            })?)
        } else if tooltip_labels && panel.is_some() {
            // A facet panel's marks carry Vega-Lite's own description (the
            // structured tooltip does not apply under `multiples`): x, y, then
            // the color channel, each as `title: value`.
            let x_value = match &temporal_x {
                Some(axis) => axis.native_date(&row_str(row, &r.x))?,
                None => row_str(row, &r.x),
            };
            let y_value = if y_nominal {
                category_text(row, &r.y)
            } else {
                let yv = row_num(row, &r.y)
                    .ok_or_else(|| "scatter: internal error: tooltip y value missing".to_string())?;
                r.style.tooltip_format.paint(&active_number_locale(), yv).map_err(|e| format!("scatter: tooltip value {e}"))?
            };
            let mut rows = vec![(x_axis_title.as_str(), x_value), (y_axis_title.as_str(), y_value)];
            if let Some(cf) = r.color.as_deref() {
                rows.push((color_title.as_str(), row_str(row, cf)));
            }
            let mut label = crate::contract::native_label(&rows);
            for row in &extra {
                label.push_str("; ");
                label.push_str(row);
            }
            Some(label)
        } else if tooltip_labels {
            let header = r.color.as_deref().map(|cf| row_str(row, cf));
            let y_nominal_str;
            let y_value = if y_nominal {
                y_nominal_str = category_text(row, &r.y);
                crate::contract::ScatterValue::Nominal(&y_nominal_str)
            } else {
                let yv = row_num(row, &r.y)
                    .ok_or_else(|| "scatter: internal error: tooltip y value missing".to_string())?;
                crate::contract::ScatterValue::Quantitative(yv, &r.style.tooltip_format)
            };
            let x_nominal_str;
            let x_value = if let Some(axis) = &temporal_x {
                x_nominal_str = axis.tooltip_date(&row_str(row, &r.x))?;
                crate::contract::ScatterValue::Nominal(&x_nominal_str)
            } else if x_nominal {
                x_nominal_str = category_text(row, &r.x);
                crate::contract::ScatterValue::Nominal(&x_nominal_str)
            } else {
                let xv = row_num(row, &r.x)
                    .ok_or_else(|| "scatter: internal error — tooltip x value missing".to_string())?;
                crate::contract::ScatterValue::Quantitative(xv, &x_tooltip_format)
            };
            let tt = crate::contract::ScatterTooltip {
                header: header.as_deref(),
                y_title: &y_axis_title,
                y_value,
                x_title: &x_axis_title,
                x_value,
                extra: &extra,
            };
            Some(crate::contract::scatter_aria_label(&tt)?)
        } else if !r.wide_measures.is_empty() && !r.style.tooltip_format.spec.is_empty() {
            // `StructuredTooltipFeature` refuses a wide scatter (see
            // `tooltip_labels`'s own doc comment above), so production's
            // `NativeTooltipAffixFeature` (`native_tooltip.py:213`) writes the
            // description straight off `_emit_wide_scatter`'s own
            // `encoding.tooltip` array: `[x, value, Series]`, plain
            // "title: value" rows joined "; ", no `ROLE_HEADER`/swatch markers
            // at all, the measure composed like every other affix. The x row
            // names no format of its own: a date prints its unit's `timeUnit`
            // text, any other x its value.
            let x_str = match &temporal_x {
                Some(axis) => axis.tooltip_date(&row_str(row, &r.x))?,
                None => match row.get(&r.x).and_then(Value::as_f64) {
                    Some(v) => d3rs::js_math::js_number_string(v),
                    None => category_text(row, &r.x),
                },
            };
            let yv = row_num(row, &r.y)
                .ok_or_else(|| "scatter: internal error: tooltip y value missing".to_string())?;
            let ys = r.style.tooltip_format.paint(&active_number_locale(), yv).map_err(|e| format!("scatter: tooltip value {e}"))?;
            let series_title = display_text::language::tr("tooltip.series", None, &[])?;
            Some(format!("{x_axis_title}: {x_str}; {y_axis_title}: {ys}; {series_title}: {series}"))
        } else {
            None
        };
        let label_attrs = ::layout::contract::aria_attrs(aria.as_deref(), ::layout::contract::ItemRole::Point)?;
        let d = point_glyph(r, row, &shape_domain, *mark_r, patch.shape.as_deref())?;
        let href = datum_link.as_ref().filter(|_| base_linked).map(|link| link.href(row)).transpose()?;
        let anchor = r.link_open.anchor(href.as_deref());
        let glyph = Attrs::new().set("fill", fill.as_str());
        let glyph = match &stroke {
            Some(stroke) => glyph
                .set("stroke", stroke.as_str())
                .num("stroke-width", point_sw)
                .set_if(miter_limit.is_some(), "stroke-miterlimit", miter_limit.unwrap_or_default()),
            None if point_sw > 0.0 => glyph.num("stroke-width", point_sw),
            None => glyph,
        };
        let role = Role::Mark { layer: 0, series: Some(series.clone()).filter(|series| !series.is_empty()), datum: Some(datum) };
        let mark = crate::href::linked(anchor, Node::path(role, d, glyph.num("opacity", point_opacity).extend(label_attrs)).translate(cx, cy));
        plot.push(if aria.is_some() { ::layout::contract::mark_group("symbol", &points_layer_name, vec![mark])? } else { mark });
        if value_labels.is_some() && !y_nominal {
            let ink = match value_label_font.and_then(|f| f.color.as_deref()) {
                Some(crate::common::SERIES_INK) => channel_ink.clone(),
                Some(authored) => authored.to_string(),
                None if r.color.is_some() => channel_ink.clone(),
                None => value_label_ink.to_string(),
            };
            let ink = patch.label_color.clone().unwrap_or(ink);
            value_label_marks.push((cx, cy, aria.clone(), ink, patch.label_weight.clone(), href.clone(), *mark_r));
        }
        if let (true, Some(label)) = (ghosts_on, &aria) {
            let stroke = if r.color.is_some() { channel_ink.clone() } else { ghost_ink.clone() };
            ghost_points.push((label.clone(), cx, cy, stroke, href.clone()));
            if r.shape.is_some() {
                let glyph = point_glyph(r, row, &shape_domain, crate::common::symbol_radius(RULE_POINT_AREA), None)?;
                ghost_symbols.push((glyph, cx, cy, fill.clone(), label.clone(), href.clone()));
            }
        }
    }
    // A tick at a painted baseline rule's value is that rule continued.
    let y_rules = ax_y.grid.threshold.as_ref().filter(|_| crate::common::rule_reaches(floor_span, y_edge_x)).map_or_else(Vec::new, |zl| {
        crate::common::value_axis_rules(0.0, baseline_rule_fracs.iter().flatten().map(|&frac| y_pos(frac)), zl.stroke(), zl.width.unwrap_or(2.0))
    });
    let y_threshold_rules: Vec<_> = crate::common::thresholds(&y_rules);
    let y_label_at = |frac: f64| {
        if y_above {
            crate::common::above_label_y(&y_threshold_rules, crate::common::tick_round(y_pos(frac)), ax_y.grid.width.unwrap_or(1.0), y_font_size)
        } else {
            y_pos(frac) + 0.5 + measure::baseline_shift(y_corners.baseline(y_pos(frac), plot_h), y_font_size)
        }
    };
    // The value axis: drawn by the panel that owns it (a facet's last
    // column), anchored `value_axis_dx` past the plot edge.
    // The axis group's origin and the direction its ticks, labels and title run.
    let (y_axis_x, y_outward) = if y_left { (0.5, -1.0) } else { (plot_w + value_axis_dx + 0.5, 1.0) };
    let y_caption = AxisCaption::new(&y_title_text, val_title_style, y_scale_caption).bare_if_undrawn(ax_y);
    let y_label_color = ax_y.labels.font.color.as_deref().unwrap_or("#626366");
    let y_label_weight = ax_y.labels.font.weight_str();
    let log_visible = Some(y_thinned(plot_w + value_axis_dx, plot_h));
    let value_axis_nodes: Vec<Node> = if paint_value_axis {
        let mut items = Vec::new();
        // Y tick marks: 6px lines between the plot edge and the label gutter.
        if y_tick_eff > 0.0 && !y_above {
            let tc = crate::common::required_ink(ax_y.ticks.color.as_deref(), "scatter", "axis_y.ticks.color")?;
            let tw = ax_y.ticks.width.unwrap_or(1.0);
            for (&frac, _) in y_ticks.iter().zip(&y_tick_values).filter(|&(_, &value)| !y_is_torn_rung(value)) {
                let (gy, tc, tw) = crate::common::tick_look(&y_threshold_rules, crate::common::tick_round(y_pos(frac)), tc, tw);
                items.push(Node::line(
                    Role::Axis,
                    (y_axis_x, gy),
                    (y_axis_x + y_outward * y_tick_eff, gy),
                    Attrs::new().set("stroke", tc).num("stroke-width", tw),
                ));
            }
        }
        // Y labels: right-aligned at the gutter's outer edge, middle baseline.
        let y_label_x = y_axis_x + y_outward * y_text_off;
        for (i, (&frac, lbl)) in y_ticks.iter().zip(y_labels.iter()).enumerate() {
            if y_labels_hidden || log_visible.as_ref().is_some_and(|v| !v[i]) {
                continue;
            }
            let gy = y_label_at(frac);
            items.push(crate::text::label(
                Role::Axis,
                (y_label_x, gy),
                Attrs::new()
                    .set("text-anchor", y_text_anchor)
                    .vega("font-family", y_family)
                    .num("font-size", y_font_size)
                    .quick_some("font-style", ax_y.labels.font.style.as_deref())
                    .set("font-weight", y_label_weight.as_str())
                    .set("fill", y_label_color),
                ax_y.labels.clip(lbl, fonts)?,
            )
            .with_text_bounds(y_label_ink(plot_w + value_axis_dx, plot_h, i).into()));
        }
        items.extend(crate::common::axis_title_rotated(
            &y_title_text,
            val_title_style,
            y_axis_x + y_outward * y_edge_at(plot_w, plot_h),
            plot_h / 2.0,
            y_outward,
            panel.is_none().then_some(crate::contract::LabelKey::Y),
        ));
        crate::contract::axis_group(crate::contract::AxisChannel::Y, &y_caption, (y_axis_x, 0.0), items)?
    } else {
        Vec::new()
    };
    if !value_label_marks.is_empty() {
        let weight = value_label_font.map(|f| f.weight_str()).unwrap_or_else(|| "400".into());
        let font_style = value_label_font.and_then(|f| f.style.as_deref());
        let mut labels = Vec::new();
        let movable = value_labels.is_some_and(|ml| ml.auto);
        // An auto label of a point on the y axis that reads its tick's text only repeats the axis.
        let (value_label_marks, value_label_texts): (Vec<_>, Vec<_>) = if movable && paint_value_axis {
            let ticks = ::layout::plot::placement::tick_labels(&[(&value_axis_nodes, (0.0, 0.0))]);
            let edge_x = if y_left { 0.0 } else { plot_w };
            value_label_marks
                .iter()
                .cloned()
                .zip(value_label_texts.iter().cloned())
                .filter(|((cx, cy, ..), (text, _))| !((cx - edge_x).abs() < 1.0 && ::layout::plot::placement::repeats_axis(*cy, text, &ticks).is_some()))
                .unzip()
        } else {
            (value_label_marks.clone(), value_label_texts.clone())
        };
        let preferred = ::layout::plot::placement::CaptionSpot { edge: None, align: value_label_align, baseline: value_label_baseline, dx: value_label_dx, dy: value_label_dy };
        let anchors: Vec<(f64, f64)> = value_label_marks.iter().map(|m| (m.0, m.1)).collect();
        let sides = ::layout::plot::placement::pair_sides(&anchors);
        let grid_rows = ::layout::plot::placement::grid_rows(&plot);
        let reqs: Vec<::layout::plot::placement::LabelReq> = value_label_marks
            .iter()
            .zip(&value_label_texts)
            .enumerate()
            .map(|(owner, ((cx, cy, _, _, _, _, mark_r), (_, w)))| ::layout::plot::placement::LabelReq {
                anchor: (*cx, *cy),
                width: *w,
                preferred: sides[owner].filter(|_| movable).map_or(preferred, |side| ::layout::plot::placement::pair_spot(side, (*cx, *cy), *w, value_label_size, plot_w, &grid_rows)),
                movable,
                owner,
                group: 0,
                own_radius: *mark_r,
                outside: false,
                gutter: None,
            })
            .collect();
        let obstacles = ::layout::plot::placement::obstacles(&plot, &[(&value_axis_nodes, (0.0, 0.0))], &r.canvas).map_err(|e| e.to_string())?;
        let mut field = ::layout::plot::placement::Field { plot: (plot_w, plot_h), obstacles, paths: reqs.iter().map(|req| vec![req.anchor]).collect() };
        let order: Vec<usize> = (0..reqs.len()).collect();
        let spots = ::layout::plot::placement::place_value_labels(&reqs, &order, value_label_size, &mut field);
        for ((cx, cy, aria, color, label_weight, href, _), ((text, w), spot)) in value_label_marks.iter().zip(value_label_texts.iter().zip(&spots)) {
            let Some(spot) = spot else { continue };
            let ink = vega_fit::text_ink(cx + spot.dx, cy + spot.dy, *w, value_label_size, spot.align, spot.baseline);
            let label_attrs = ::layout::contract::aria_attrs(aria.as_deref(), ::layout::contract::ItemRole::TextMark)?.extend(crate::contract::owner_attrs(aria.as_deref()));
            let anchor = r.link_open.anchor(href.as_deref());
            let label = crate::common::value_label(
                cx + spot.dx,
                cy + spot.dy + measure::baseline_shift(spot.baseline, value_label_size),
                spot.align,
                value_label_family,
                value_label_size,
                label_weight.as_deref().unwrap_or(&weight),
                font_style,
                color,
                label_attrs,
                text,
            )
            .with_text_bounds(ink.into());
            labels.push(crate::href::linked(anchor, label));
        }
        let dropped = spots.iter().filter(|spot| spot.is_none()).count();
        if movable {
            ::layout::plot::placement::warn_value_labels_thinned(&r.id, dropped, spots.len());
        }
        if tooltip_labels {
            plot.push(::layout::contract::value_label_group(&format!("layer_{}_marks", fired_rule_count + 1), labels)?);
        } else {
            plot.extend(labels);
        }
    }
    let native_affix = r.style.tooltip_format.has_affix()
        || x_tooltip_format.has_affix()
        || overlays.iter().any(|o| o.axis_y().tooltip_format_or(&r.style.tooltip_format).has_affix());
    // Overlay layers paint after the base's marks, on its x scale and the
    // shared value scale.
    let clips = crate::families::layers::PlotClips::new(&r.id);
    for (index, (overlay, claim)) in overlays.iter().zip(&layered_legend.plan).enumerate() {
        let label = &claim.label;
        let claimed_fill = &claim.fill.clone().unwrap_or_default();
        let rows = layer_rows[index];
        let x_field = overlay.x().unwrap_or(&r.x);
        let x_title = if overlay.x().is_some() { x_field } else { x_axis_title.as_str() };
        let x_of = |row: &serde_json::Map<String, Value>| layer_x_frac(row, x_field, plot_w).map(|f| f * plot_w);
        let y_of = |val: f64| layer_y_at(index, val, plot_h);
        // A line or area layer reads a NaN x as undefined at that row.
        let line_x_of = |row: &serde_json::Map<String, Value>| {
            let x = x_of(row)?;
            Some(if temporal_x.as_ref().is_some_and(|axis| axis.is_nan_at(&row_str(row, x_field))) { f64::NAN } else { x })
        };
        let layer_format = overlay.axis_y().tooltip_format_or(&r.style.tooltip_format);
        let describe_at = |x_field: &str, x_title: &str, row: &serde_json::Map<String, Value>, val: f64| -> Result<Option<String>, String> {
            if !tooltip_labels {
                return Ok(None);
            }
            // A layered chart has no structured card: with any affixed measure format the card is
            // rewritten row by row (`NativeTooltipAffixFeature`), x through its own format.
            let x_text = match &temporal_x {
                Some(axis) => axis.tooltip_date(&row_str(row, x_field))?,
                None if native_affix && !x_nominal && x_field == r.x.as_str() => match row_num(row, x_field) {
                    Some(xv) => x_tooltip_format.paint(&active_number_locale(), xv).map_err(|e| e.to_string())?,
                    None => row_str(row, x_field),
                },
                None => row_str(row, x_field),
            };
            let val_text = if native_affix { layer_format.paint(&active_number_locale(), val).map_err(|e| e.to_string())? } else { val.to_string() };
            Ok(Some(crate::contract::native_label(&[(x_title, x_text), (label.as_str(), val_text)])))
        };
        let caption = |row: &serde_json::Map<String, Value>, val: f64| describe_at(x_field, x_title, row, val);
        // A scatter base's value labels are a text layer on the base's own x field,
        // whatever x the layer's marks sit at.
        let label_x_of = |row: &serde_json::Map<String, Value>| layer_x_frac(row, &r.x, plot_w).map(|f| f * plot_w);
        let label_caption = |row: &serde_json::Map<String, Value>, val: f64| describe_at(&r.x, x_axis_title.as_str(), row, val);
        match overlay {
            OverlayLayer::Line(l) => {
                let under = ::layout::plot::annotation::DataMark::plot_marks(&plot);
                let line_subset = |subset: &[serde_json::Map<String, Value>], series_color: &str| -> Result<Vec<Node>, String> {
                    crate::families::layers::line_layer_marks(
                        index + 1,
                        l,
                        subset,
                        line_x_of,
                        Some(&label_x_of),
                        y_of,
                        &crate::families::layers::AreaFrame {
                            free_y: &y_of,
                            plot: (plot_w, plot_h),
                            clip: crate::families::layers::layer_clip(overlay.layer_type(), overlay.y(), rows, ax_y, false, independent),
                            domain: y_pair,
                            clips: &clips,
                        },
                        false,
                        series_color,
                        bg,
                        caption,
                        payload.board_style.as_ref(),
                        label_caption,
                        step_band(plot_w),
                        crate::families::layers::layer_link(datum_link.as_ref(), (l.query_name.as_deref(), r.query_name.as_deref())),
                        crate::families::layers::LabelCrowd { chart_id: &r.id, layer: index, fonts },
                        &under,
        None,
                    )
                    .map_err(|e| format!("scatter: {e}"))
                };
                match l.color.as_deref() {
                    Some(cf) => {
                        for (value, subset) in ::bind::layers::layer_color_groups(rows, cf) {
                            plot.extend(line_subset(&subset, &claim.group_color(&layered_legend.scale, cf, value.as_deref(), &subset))?);
                        }
                    }
                    None => plot.extend(line_subset(rows, claimed_fill)?),
                }
            }
            OverlayLayer::Scatter(sl) => {
                let encoded = |row: &serde_json::Map<String, Value>| {
                    claim.row_color(&layered_legend.scale, sl.color.as_deref().expect("an encoded layer groups by color"), row)
                };
                let under = ::layout::plot::annotation::DataMark::plot_marks(&plot);
                plot.extend(
                    crate::families::layers::scatter_layer_marks(
                        sl,
                        rows,
                        sl.size(),
                        1 + index,
                        false,
                        x_of,
                        Some(&label_x_of),
                        y_of,
                        caption,
                        if sl.color.is_some() {
                            crate::families::layers::PointColor::Encoded(&encoded)
                        } else {
                            crate::families::layers::PointColor::Claimed(claimed_fill)
                        },
                        bg,
                        payload.board_style.as_ref(),
                        label_caption,
                        crate::families::layers::layer_link(datum_link.as_ref(), (sl.query_name.as_deref(), r.query_name.as_deref())),
                        crate::families::layers::layer_clip(overlay.layer_type(), overlay.y(), rows, ax_y, false, independent).then_some(((plot_w, plot_h), &clips)),
                        crate::families::layers::LabelCrowd { chart_id: &r.id, layer: index, fonts },
                        &under,
                    )
                    .map_err(|e| format!("scatter: {e}"))?,
                );
            }
            OverlayLayer::Bar(bl) => {
                let marks = layer_bar_marks[index].as_ref().expect("a bar layer has its marks");
                let clip = crate::families::layers::layer_clip(overlay.layer_type(), overlay.y(), rows, ax_y, false, independent);
                let mut bars = Vec::new();
                let mut bar_widths = Vec::with_capacity(marks.len());
                for mark in marks {
                    let cx = x_of(mark.row).expect("marks keep rows with an x");
                    let (left, width, _) = bar_x.slot(bl, (rows, x_field), (mark.row, cx), plot_w, bl.x.is_none())?;
                    bar_widths.push(width);
                    let fill = match bl.color.as_deref() {
                        Some(cf) => claim.row_color(&layered_legend.scale, cf, mark.row),
                        None => claimed_fill.clone(),
                    };
                    let aria = caption(mark.row, mark.value)?;
                    bars.extend(crate::families::bar::marks::layer_bar(
                        index + 1,
                        &y_of,
                        plot_h,
                        clip,
                        bl,
                        mark,
                        (left, width),
                        &fill,
                        aria.as_deref(),
                        crate::families::layers::layer_link(datum_link.as_ref(), (bl.query_name.as_deref(), r.query_name.as_deref())),
                    )?);
                }
                let knocked = crate::knockout::knock_out(
                    bars,
                    &r.canvas,
                    &format!("ko{}-layer{index}", panel.map_or(0, |o| o.panel_ordinal)),
                    &crate::contract::scoped_id(&r.id),
                    (0.0, 0.0, plot_w, plot_h),
                );
                let undercoat = if clip { clips.wrap((plot_w, plot_h), knocked.undercoat) } else { knocked.undercoat };
                plot.splice(under_annotations..under_annotations, undercoat);
                let mut bars = knocked.marks;
                let (sited, label_centers) = bar_label_sites(bl, rows, marks, plot_w)?;
                let label_marks: Vec<_> = sited.iter().map(|&i| marks[i]).collect();
                let under = ::layout::plot::annotation::DataMark::plot_marks(&bars);
                bars.extend(crate::families::bar::marks::layer_bar_labels(
                    bl,
                    rows,
                    &label_marks,
                    &label_centers,
                    &y_of,
                    plot_h,
                    |mark| label_caption(mark.row, mark.value).expect("a plotted date parsed at resolve"),
                    crate::families::layers::layer_link(datum_link.as_ref(), (bl.query_name.as_deref(), r.query_name.as_deref())),
                    (payload.board_style.as_ref(), bg, &under, &::layout::plot::placement::strikes(&plot, &r.canvas)?),
                    (
                        crate::families::layers::LabelCrowd { chart_id: &r.id, layer: index, fonts },
                        &sited.iter().map(|&i| bar_widths[i]).collect::<Vec<_>>(),
                    ),
                )?);
                if clip {
                    plot.extend(clips.wrap((plot_w, plot_h), bars));
                } else {
                    plot.extend(bars);
                }
            }
        }
        // A layer with its own scale carries its own zero rule over its own marks.
        if let (Some(la), Some(Some(width)), Some(zl)) =
            (layer_axes.get(index), layer_zero_rules.get(index), ax_y.grid.threshold.as_ref())
        {
            let zc = zl.stroke();
            let gy = la.scale(plot_h).scale(0.0);
            let layer_edge = if la.side == LayerSide::Right { plot_w + 0.5 } else { 0.5 };
            let joined = crate::common::join_rule_to_edges(floor_span, &[layer_edge]);
            let (lx1, lx2) = if paint_value_axis { crate::common::reach_label_edges(joined, la.label_edge(plot_w, 0.0).as_slice()) } else { joined };
            plot.push(crate::contract::item_group(
                "rule",
                &format!("layer_{}_marks", 1 + overlays.len() + index),
                ::layout::contract::ItemRole::RuleMark,
                crate::contract::Reads::Hidden,
                |aria| {
                    Node::line(Role::Rule, (lx1, gy), (lx2, gy), Attrs::new().set("stroke", zc).num("stroke-width", *width).extend(aria))
                },
            )?);
        }
    }
    let annotations = annotations.map(|ctx| {
        let mut occupied = ::layout::plot::annotation::DataMark::plot_marks(&plot);
        occupied.extend(::layout::plot::annotation::DataMark::labels_in(&plot, (0.0, 0.0)));
        ::layout::plot::annotation::AnnotationCtx { occupied, ..ctx }
    });
    // Built where the data marks are known, painted right after the x axis so a rule on the plot edge covers its ticks.
    let foreground_annotations = match &annotations {
        Some(ctx) => ::layout::plot::annotation::nodes(ctx, ::layout::plot::annotation::Plane::Foreground)?,
        None => Vec::new(),
    };
    if ghosts_on {
        let rules: Vec<crate::contract::GhostRule> = ghost_points
            .iter()
            .map(|(aria, x, y, stroke, href)| crate::contract::GhostRule {
                aria: Some(aria),
                x: *x,
                y: *y,
                stroke,
                anchor: r.link_open.anchor(href.as_deref()),
            })
            .collect();
        plot.push(crate::contract::ghost_layer(&rules, crate::contract::GhostRun::Down(plot_h))?);
        if !ghost_symbols.is_empty() {
            let mut symbols = Vec::new();
            for (glyph, cx, cy, fill, label, href) in &ghost_symbols {
                let anchor = r.link_open.anchor(href.as_deref());
                symbols.push(crate::href::linked(anchor, ::layout::contract::ghost_symbol(glyph.clone(), (*cx, *cy), fill, label)?));
            }
            plot.push(::layout::contract::ghost_symbol_layer(symbols)?);
        }
    }

    // X ticks + labels.
    let floor_rule = ax_y.grid.threshold.as_ref().and_then(|zl| {
        let base = baseline_rule_fracs.iter().flatten().map(|&frac| y_pos(frac));
        let nested = layer_axes.iter().zip(&layer_zero_rules).filter(|(_, width)| width.is_some()).map(|(la, _)| la.scale(plot_h).scale(0.0));
        crate::common::rule_on_edge(base.chain(nested), x_edge.edge_y(plot_h)).then(|| zl.stroke().to_string())
    });
    let x_rules = ax_x.grid.threshold.as_ref().map_or_else(Vec::new, |zx| {
        let at_rules = xf.rules.iter().flatten().map(|&frac| x_pos(frac));
        at_rules.map(|at| crate::common::PaintedRule { at, tick_at: crate::common::tick_round(at), stroke: zx.stroke().to_string(), width: zx.width.unwrap_or(2.0) }).collect()
    });
    let x_threshold_rules: Vec<_> = crate::common::thresholds(&x_rules);
    if let Some(axis) = temporal_x.as_ref().filter(|_| panel.is_none()) {
        let mut axis = axis.clone();
        axis.floor_rule = floor_rule.clone();
        plot.extend(axis.nodes(ax_x, 0.0, plot_w, (x_edge.edge_y(plot_h), x_edge.edge_y(plot_h)), fonts)?);
    }
    if temporal_x.is_none() && plain_x.is_none() {
        plot.extend(plain_x_axis(
            &PlainXPaint {
                ax_x,
                ticks: &xf.ticks,
                labels: &xf.labels,
                plot_left: 0.0,
                plot_w,
                plot_bottom: x_edge.edge_y(plot_h),
                floor_y: x_edge.edge_y(plot_h),
                floor_rule: floor_rule.as_deref(),
                x_rules: &x_threshold_rules,
                angle: x_cat_angle,
                align: x_cat_align,
                baseline: x_cat_baseline,
                continuous: !x_nominal,
                flush: x_label_flush,
                point_label_crisp: 0.5,
                title: &x_title_text,
                caption: &AxisCaption::new(&x_title_text, &ax_x.title, xf.scale.clone().expect("a plain x axis names its scale")).bare_if_undrawn(ax_x),
                title_key: panel.is_none().then_some(crate::contract::LabelKey::X),
                torn_floor: torn.as_ref().is_some_and(|(inward, _)| (*inward < 0.0) == (x_edge == crate::common::XEdge::Bottom)),
            },
            fonts,
        )?);
    }

    plot.extend(foreground_annotations);
    let value_axis_from = plot.len();
    plot.extend(value_axis_nodes);
    let value_axis = value_axis_from..plot.len();
    // Each layer's own axis, on the side it sits; only the first y title
    // of the chart edits its label, so the first layer's stands in for a base title
    // that draws nothing.
    for (axis_index, (la, zero_width)) in layer_axes.iter().zip(&layer_zero_rules).enumerate() {
        let edge_x = match la.side {
            LayerSide::Right => plot_w + 0.5,
            LayerSide::Left => 0.5,
        };
        plot.extend(crate::families::layers::layer_axis(
            la,
            &la.scale(plot_h),
            edge_x,
            (0.0, plot_h),
            &LayerAxisInk {
                font_family: y_family,
                font_size: y_font_size,
                font_weight: &y_label_weight,
                font_style: ax_y.labels.font.style.as_deref(),
                font_color: y_label_color,
                tick_size: y_tick_eff,
                grid_width: ax_y.grid.width.unwrap_or(1.0),
                ticks: &ax_y.ticks,
                title_style: layer_title_style,
                zero_rule: zero_width.zip(ax_y.grid.threshold.as_ref()).filter(|_| crate::common::rule_reaches(floor_span, edge_x)).map(|(width, zl)| (zl.stroke(), width)),
            },
            (axis_index == 0 && panel.is_none() && crate::common::axis_title_band(val_title_style, &y_title_text) == 0.0)
                .then_some(crate::contract::LabelKey::Y),
        )?);
    }
    if mirror_active {
        // The ghost is `dict(primary_axis)` but for `orient`/`grid`/`title`, so
        // its ticks and labels repeat the primary's on the opposite edge, in
        // that edge's own 0.5 crisp frame.
        let (ghost_x, ghost_out) = if y_left { (plot_w + 0.5, 1.0) } else { (0.5, -1.0) };
        let mut items = Vec::new();
        if y_tick_eff > 0.0 && !y_above {
            let tc = crate::common::required_ink(ax_y.ticks.color.as_deref(), "scatter", "axis_y.ticks.color")?;
            let tw = ax_y.ticks.width.unwrap_or(1.0);
            for (&frac, _) in y_ticks.iter().zip(&y_tick_values).filter(|&(_, &value)| !y_is_torn_rung(value)) {
                let (gy, tc, tw) = crate::common::tick_look(&y_threshold_rules, crate::common::tick_round(y_pos(frac)), tc, tw);
                items.push(Node::line(
                    Role::Axis,
                    (ghost_x, gy),
                    (ghost_x + ghost_out * y_tick_eff, gy),
                    Attrs::new().set("stroke", tc).num("stroke-width", tw),
                ));
            }
        }
        for (i, (&frac, lbl)) in y_ticks.iter().zip(ghost_texts.iter()).enumerate() {
            if y_labels_hidden || log_visible.as_ref().is_some_and(|v| !v[i]) {
                continue;
            }
            let gy = y_label_at(frac);
            items.push(crate::text::label(
                Role::Chrome,
                (ghost_x + ghost_out * ghost_off, gy),
                Attrs::new()
                    .set("text-anchor", ghost_anchor)
                    .vega("font-family", y_family)
                    .num("font-size", y_font_size)
                    .quick_some("font-style", ax_y.labels.font.style.as_deref())
                    .set("font-weight", y_label_weight.as_str())
                    .set("fill", y_label_color),
                ax_y.labels.clip(lbl, fonts)?,
            ));
        }
        plot.extend(crate::contract::axis_group(
            crate::contract::AxisChannel::Y,
            &y_caption.untitled(),
            (ghost_x, 0.0),
            items,
        )?);
    }

    // Legend. The group's x is `ceil(x2) + 18`, `x2` the y-axis chrome's
    // right edge — `layoutAxis` translates an axis's bounds by its POSITION
    // only, without the axis group's own +0.5 crisp translate (the label's
    // drawn x carries that shift; this quantity does not), so `x2` is the
    // plot rect's own width plus the label gutter and title band, unshifted.
    // Vega ceils this integer AFTER the fit resolves, a separate rounding
    // rule from the exact-float ink union that negotiated the fit itself.
    let x2 = match (y_left, mirror_active) {
        (true, false) => plot_w,
        (true, true) => plot_w + ghost_edge_at(plot_w, plot_h),
        (false, _) => plot_w + y_edge_at(plot_w, plot_h) + y_title_extra,
    };
    let x2 = layer_axes.iter().fold(x2, |edge, la| la.widen_axes((0.0, edge), plot_w, 0.0).1);
    let annotation_x2 = annotations.as_ref().and_then(::layout::plot::annotation::bounds).map_or(0.0, |b| b.x2);
    let x2 = x2.max(annotation_x2);
    let lx = x2.ceil() + ::layout::plot::legend::OFFSET;
    // The stack's origin: at the view ink's right edge on the right, else
    // where `legendParams` anchored it. A centered or end-aligned legend
    // slides every legend of the view together (`legend_shifts`).
    let base = if right_strip { (lx, 0.0) } else { legend_xy.get() };
    let color_block = if legend_shown { Some((legend_w, legend_h)) } else { gradient_block(plot_w, plot_h)? };
    let LegendStack { color_off, size_off, shape_y, .. } = legend_stack(color_block);
    let shape_x = lx;
    let mut rects = Vec::new();
    if let Some((w, h)) = color_block {
        rects.push((base.0 + color_off.0, base.1 + color_off.1, w, h));
    }
    if size_legend_shown {
        rects.push((base.0 + size_off.0, base.1 + size_off.1, size_legend_w, size_legend_h));
    }
    if let Some(sl) = &shape_legend {
        rects.push((shape_x, shape_y, sl.w, sl.h));
    }
    // Production slides only a shown legend (`vega_lite.py`'s `needs_slide`).
    let slide = if r.legend.visible {
        legend::slide_union(&r.id, &r.legend.position, &rects, (plot_w, plot_h)).map_err(|d| d.to_string())?
    } else {
        (0.0, 0.0)
    };
    // A shape legend stays on the right strip, so only a stack of floating color and size legends searches for a free corner.
    let block = rects.iter().fold((0.0_f64, 0.0_f64), |(w, h), &(x, y, rw, rh)| (w.max(x + rw - base.0), h.max(y + rh - base.1)));
    let corner = if shape_legend.is_none() {
        legend::overlay_corner_shift(&r.legend.position, (plot_w, plot_h), block, || {
            let mut occupied = ::layout::plot::annotation::DataMark::plot_marks(&plot);
            occupied.extend(::layout::plot::annotation::DataMark::labels_in(&plot, (0.0, 0.0)));
            occupied
        })
    } else {
        (0.0, 0.0)
    };
    let slide = (slide.0 + corner.0, slide.1 + corner.1);
    if let Some((_, lg)) = color_legend.as_ref().filter(|_| layered) {
        let (x, y) = (base.0 + color_off.0 + slide.0, base.1 + color_off.1 + slide.1);
        plot.extend(legend::drawn_symbol_legend(&layered_entries, lg, &r.legend, base_glyph, x, y, false, r.canvas.as_str()));
        plot.extend(numeric_legends.nodes_after(lg, &r.legend, fonts, (plot_w, plot_h), (x, y), r.canvas.as_str())?);
    }
    if let Some((labels, lg)) = color_legend.as_ref().filter(|_| !layered) {
        let fills = color_domain
            .iter()
            .map(|label| crate::common::series_color(label, &color_domain, &r.series_palette, category_scale, &::layout::pattern::PatternPlan::default()).map(::layout::pattern::Paint::into_color))
            .collect::<Result<Vec<_>, _>>()?;
        let glyphs = legend_glyph_names
            .iter()
            .map(|name| crate::families::scatter_shape::path(name, 5.0))
            .collect::<Result<Vec<_>, _>>()?;
        let interior = r.style.point_mark.fill.as_deref().filter(|_| unfilled);
        let entries: Vec<legend::LegendEntry> = legend_order
            .iter()
            .zip(labels)
            .map(|(&idx, label)| legend::LegendEntry {
                label,
                fill: &fills[idx],
                symbol: Some(match interior {
                    Some(interior) => legend::LegendSymbol::Ring(
                        &glyphs[idx],
                        interior,
                        mark_opacity,
                        crate::families::scatter_shape::half_extents(legend_glyph_names[idx], 5.0),
                    ),
                    None if mirror_active => legend::LegendSymbol::Circle,
                    None => legend::LegendSymbol::FilledGlyph(&glyphs[idx]),
                }),
                series_key: Some(&color_domain[idx]),
                recede: None,
                action: None,
            })
            .collect();
        let keys: Vec<Option<&str>> = legend_order.iter().map(|&idx| Some(color_domain[idx].as_str())).collect();
        let entries = match &r.legend_view {
            Some(view) => crate::legend_view::entries(view, entries, &keys),
            None => entries,
        };
        let (x, y) = (base.0 + color_off.0 + slide.0, base.1 + color_off.1 + slide.1);
        plot.extend(legend::drawn_symbol_legend(
            &entries,
            lg,
            &r.legend,
            if mirror_active { legend::LegendSymbol::Circle } else { legend::LegendSymbol::FilledCircle },
            x,
            y,
            stamp_legend_series,
            r.canvas.as_str(),
        ));
    }

    if let (Some(scale), Some(title)) = (&color_scale, &gradient_title) {
        let at = (base.0 + color_off.0 + slide.0, base.1 + color_off.1 + slide.1);
        plot.extend(GradientAt::nodes(&r.legend, r.color_format.as_ref(), scale, (&gradient_id, title), fonts, (plot_w, plot_h), at, r.canvas.as_str())?);
    }

    if let Some(sl) = &shape_legend {
        let fill = shape_legend_fill(r, &fires);
        plot.extend(sl.nodes(&r.legend, shape_x + slide.0, shape_y + slide.1, fill, mark_opacity, r.canvas.as_str()));
    }

    if let Some(sl) = &size_legend {
        plot.extend(size_legend_nodes(sl, r, base.0 + size_off.0 + slide.0, base.1 + size_off.1 + slide.1));
    }

    // The panel's ink in its own canvas frame: the plot rect, every mark's
    // reach past it, and — on a single-column facet — the value-axis gutter.
    // A log axis's labels that Vega's greedy overlap keeps at this plot size.
    let y_drawn = y_thinned(plot_w, plot_h);
    let panel_axis: Option<PanelXAxis> = panel
        .map(|o| -> Result<PanelXAxis, String> {
            Ok(match &o.x_axis {
                FacetX::Date(axis) => {
                    let mut axis = (*axis).clone();
                    axis.floor_rule = floor_rule.clone();
                    PanelXAxis::Temporal(axis)
                }
                FacetX::Plain(axis) => {
                    let mut axis = axis.sized_for(ax_x, plot_w, fonts)?;
                    axis.floor_rule = floor_rule.clone();
                    axis.x_rules = x_rules.clone();
                    PanelXAxis::Plain(axis)
                }
            })
        })
        .transpose()?;
    let panel_layer_ink = panel.map(|_| layer_ink(plot_w, plot_h)).transpose()?;
    let plot_group = |children: Vec<Node>| Node::group(Role::Chrome, Attrs::new(), children).translate(group_x, group_y);
    let cuts = panel.map(|_| crate::families::facet_compose::PanelInk::new(&head, &plot_group, &plot, &[], Some(crate::families::facet_compose::ValueAxisAt::Plot(value_axis))));
    let ghost_caption = ::layout::facet::compose::GhostCaption::of(&y_caption)?;
    let geometry = panel.zip(cuts).map(|(o, cuts)| {
        let (plot_left, plot_top) = (pad_l + left_margin, pad_t + top_margin);
        let (plot_right, plot_bottom) = (plot_left + plot_w, plot_top + plot_h);
        let mut ink = vega_fit::Bounds::new(plot_left, plot_top, plot_right, plot_bottom);
        // The layers' marks past the plot are cell ink too.
        if let Some(mut marks) = panel_layer_ink {
            marks.translate(plot_left, plot_top);
            ink.union(&marks);
        }
        // So are the annotations' text and strokes, which the composite sizes
        // its row spacing from.
        if let Some(mut marks) = annotations.as_ref().and_then(::layout::plot::annotation::bounds) {
            marks.translate(plot_left, plot_top);
            ink.union(&marks);
        }
        for &(x_frac, y_frac, _, mark_r, _) in &points_data {
            let (px, py) = (plot_left + x_pos(x_frac), plot_top + y_pos(y_frac));
            ink.union(&vega_fit::Bounds::new(px, py, px, py).expand(mark_r + symbol_stroke_ink));
        }
        for (&(x_frac, y_frac, _, _, _), (_, w)) in points_data.iter().zip(&value_label_texts) {
            ink.union(&vega_fit::text_ink(
                plot_left + x_pos(x_frac) + value_label_dx,
                plot_top + y_pos(y_frac) + value_label_dy,
                *w,
                value_label_size,
                value_label_align,
                value_label_baseline,
            ));
        }
        // The cell's x gridlines run to `axis.offset` past the plot, on the side its axis hangs from
        // (`bboxFull` counts a cell's axis-grid child), whatever their stroke.
        if ax_x.grid.visible.unwrap_or(false) {
            for &frac in &xf.ticks {
                let gx = plot_left + x_pos(frac);
                let (y1, y2) = match ax_x.x_edge() {
                    crate::common::XEdge::Bottom => (plot_top, plot_bottom + x_axis_offset),
                    crate::common::XEdge::Top => (plot_top - x_axis_offset, plot_bottom),
                };
                ink.union(&vega_fit::Bounds::new(gx, y1, gx, y2));
            }
        }
        if o.fold_axis_gutter {
            ink.union(&vega_fit::Bounds::new(
                pad_l,
                plot_top,
                plot_right + if o.embedded_y { 0.0 } else { o.value_axis_right_overhang } + m.right,
                plot_bottom,
            ));
        }
        if let Some(zx) = ax_x.grid.threshold.as_ref() {
            for frac in xf.rules.into_iter().flatten() {
                let rx = plot_left + x_pos(frac);
                ink.union(&vega_fit::Bounds::new(rx, plot_top, rx, plot_bottom).expand(zx.width.unwrap_or(2.0)));
            }
        }
        // An independent scale embeds the value axis in the cell: a tick label
        // reaching past the plot is cell ink.
        if o.embedded_y {
            for (&frac, _) in y_ticks.iter().zip(&y_drawn).filter(|(_, &drawn)| drawn) {
                facet_compose::union_embedded_label_ink(
                    &mut ink,
                    plot_top + y_pos(frac),
                    y_font_size,
                    y_baseline,
                    (plot_left, plot_top, plot_right, plot_bottom),
                );
            }
        }
        let label_shift = measure::baseline_shift(y_baseline, y_font_size) + 0.5;
        PanelGeometry {
            content: cuts.content.clone(),
            ink,
            axis_w_overhang: left_margin + m.right,
            left_mark_overhang: left_margin,
            plot_top,
            // `raw_left` is the left reach, which stands for the right one when
            // every mark is the same size; a size channel puts a differently
            // sized mark at each edge, so the marks' own reaches differ.
            raw_right_reach: {
                let reach = |edge_of: fn(f64, f64, f64) -> f64| {
                    points_data.iter().map(|p| edge_of(p.0 * plot_w, p.3 + symbol_stroke_ink, plot_w)).fold(0.0_f64, f64::max)
                };
                let (left_marks, right_marks) = (reach(|x, r, _| r - x), reach(|x, r, w| x + r - w));
                (m.raw_left - left_marks + right_marks).max(0.0)
            },
            widest_val_tick_label_width: y_label_ws
                .iter()
                .zip(&y_drawn)
                .filter(|(_, &drawn)| drawn)
                .fold(0.0_f64, |acc, (&w, _)| acc.max(w.min(y_limit))),
            val_gutter: y_label_off - y_tick_eff,
            val_tick_size: y_tick_eff,
            val_tick_marks: if y_tick_eff > 0.0 {
                y_ticks.iter().map(|&frac| crate::common::tick_row(plot_top, y_pos(frac))).collect()
            } else {
                Vec::new()
            },
            val_ticks: y_ticks
                .iter()
                .zip(&y_labels)
                .zip(&y_drawn)
                .filter(|(_, &drawn)| drawn && !y_labels_hidden)
                .map(|((&frac, label), _)| (plot_top + y_pos(frac) + label_shift, label.clone()))
                .collect(),
            val_label_ys: y_ticks
                .iter()
                .zip(&y_drawn)
                .filter(|(_, &drawn)| drawn && !y_labels_hidden)
                .map(|(&frac, _)| if y_above { plot_top + y_label_at(frac) } else { plot_top + y_pos(frac) + label_shift })
                .collect(),
            ghost_labels: if ghost.is_some() {
                ghost_texts.iter().zip(&y_drawn).filter(|(_, &drawn)| drawn && !y_labels_hidden).map(|(label, _)| label.clone()).collect()
            } else {
                Vec::new()
            },
            mirror_style: Some(GhostStyle {
                caption: ghost_caption,
                val_font_size: y_font_size,
                val_weight: y_label_weight.clone(),
                val_style: ax_y.labels.font.style.clone(),
                val_color: y_label_color.to_string(),
                val_family: y_family.to_string(),
            }),
            axis: panel_axis.expect("a panel render carries its x axis"),
            top_axis_overhang: (-top_overhang.get()).max(0.0),
            value_title_w: if o.paint_value_axis && y_title_extra > 0.0 { y_title_w } else { 0.0 },
            legend: None,
            value_axis: paint_value_axis
                .then(|| cuts.value_axis((group_x, group_y))),
        }
    });
    let mut body = head;
    body.push(plot_group(plot));
    Ok(Fitted {
        svg: frame.svg(body),
        data_box: Rect { x: group_x, y: group_y, width: plot_w, height: plot_h },
        canvas: Rect { x: 0.0, y: 0.0, width: canvas_w, height: canvas_h },
        title_pos: m.title_pos,
        geometry,
    })
}

/// A fitted chart: the card as a node, the box its plot occupies in it, and, for a facet panel,
/// the ink the composite sizes its cells from.
pub(super) struct Fitted {
    pub(super) svg: Node,
    pub(super) data_box: Rect,
    pub(super) canvas: Rect,
    pub(super) title_pos: Option<(f64, f64)>,
    pub(super) geometry: Option<PanelGeometry>,
}

/// The fit arm's y domain when the author pinned `scale.continuous.domain`
/// (a descending pair keeps its order and inverts the axis). Production hands
/// the pair to Vega verbatim (`emitters/scatter.py:354-369`, through
/// `vl_field_maps.py:114-119`'s `emit_resolved_scale_vl`); resolve bakes no
/// `domain_min`/`domain_max` beside it and the baked ladder spans the pair,
/// so the axis draws the rungs that land inside it (the caller's range
/// filter, `validTicks`, `vega.js:14547-14572`).
///
/// An authored `scale.nice: true` re-rounds the pair outward at d3's count 10
/// (`authored_domain_pair`), exactly as the legacy arm does. `scale.padding`
/// widens the pair by that many pixels of the `plot_h`-tall range first
/// (Vega's `padLinear`), and the nice rounding runs on the padded pair. A
/// datum outside the (niced) pair is not drawn and is warned on a linear axis; a log axis still
/// draws it past the plot edge.
pub(super) fn authored_y_domain(ax_y: &AxisStyle, plot_h: f64) -> Option<(f64, f64)> {
    let (lo, hi) = ax_y.coerced_continuous_domain()?;
    let pad = ax_y.scale.get("padding").and_then(Value::as_f64).unwrap_or(0.0);
    let (lo, hi) = d3rs::zoom::pad_domain((lo, hi), plot_h, pad, ax_y.transform());
    Some(crate::families::cartesian::authored_domain_pair(ax_y, lo, hi))
}

/// The y pair a linear scatter draws when one is authored: `authored_y_domain`, niced again when
/// layers share the scale (their union brings Vega-Lite's default `nice` back).
pub(super) fn drawn_y_domain(ax_y: &AxisStyle, plot_h: f64, layered: bool) -> Option<(f64, f64)> {
    let (lo, hi) = authored_y_domain(ax_y, plot_h)?;
    Some(match (layered, lo > hi) {
        (false, _) => (lo, hi),
        (true, true) => {
            let (nice_hi, nice_lo) = d3rs::ticks::d3_nice(hi, lo, 10);
            (nice_lo, nice_hi)
        }
        (true, false) => d3rs::ticks::d3_nice(lo, hi, 10),
    })
}

/// A y fraction's pixel position on a plot `extent` tall; `scale.round` rounds
/// what the scale yields.
pub(super) fn y_px(extent: f64, frac: f64, round: bool) -> f64 {
    let px = extent * frac;
    if round { px.round() } else { px }
}

/// The `(lo, hi)` of a measure axis with no authored domain. It is Vega's
/// linear scale as the scatter emitter compiles it (`emitters/scatter.py:282`
/// for x, `:354-358` for y), in `configureDomain` order: the column's extent
/// joined with 0 (Vega-Lite's default `zero: true`; `scale.continuous.zero:
/// false` skips the join), a baked `domain_min`/`domain_max` overwriting its
/// edge verbatim (`apply_domain_headroom_bounds`, `emitters/_cartesian.py:
/// 1265-1287`), `scale.padding` pixels widening the pair, then d3 nice at
/// count 10 (the default `nice: true`) only when neither edge is baked,
/// since Vega-Lite drops `nice` once `domainMin`/`domainMax` is set. A scale
/// shared with layers (`layered`) brings Vega-Lite's default `nice` back, which
/// rounds a baked bound too. A `zero: false` domain with neither edge baked
/// then clears a non-zero edge a data value sits on by one tick step
/// (`nice_clear_of_data`), never across zero.
/// Headroom reaches an edge only as a baked bound (`_domain.py:456-661`).
/// `data_lo`/`data_hi` are the extent of the rows Vega keeps and `extent` the
/// plot length the padding is measured on.
pub(super) fn unauthored_measure_domain(ax: &AxisStyle, data_lo: f64, data_hi: f64, extent: f64, layered: bool) -> (f64, f64) {
    let pad = ax.scale.get("padding").and_then(Value::as_f64).unwrap_or(0.0);
    let (lo, hi) = if ax.is_zero_false() { (data_lo, data_hi) } else { (data_lo.min(0.0), data_hi.max(0.0)) };
    let (lo, hi) = (ax.domain_min.unwrap_or(lo), ax.domain_max.unwrap_or(hi));
    let (lo, hi) = d3rs::zoom::pad_domain((lo, hi), extent, pad, ax.transform());
    let rounds = ax.scale.get("nice").and_then(Value::as_bool).unwrap_or(layered || !ax.has_baked_edge());
    if !rounds || hi <= lo {
        (lo, hi)
    } else if ax.is_zero_false() && ax.domain_min.is_none() && ax.domain_max.is_none() {
        ::bind::plot::domain::nice_clear_of_data(lo, hi, (data_lo, data_hi), 10, ax.ticks.step)
    } else {
        d3rs::ticks::d3_nice(lo, hi, 10)
    }
}

struct YTear<'a> {
    tear: crate::torn::ValueTear<'a>,
    /// Past the domain's end, which then draws as a rung of its own; else on it.
    padded: bool,
    bottom: bool,
}
