//! The horizontal bar panel: categories down the band axis, the value along the linear one.

use crate::common::axis_title_text;
use ::bind::rows::{distinct_values, row_num, row_str};
use diagnostic::Diagnostic;
use crate::families::axis_caption::{category_axis_caption, date_value_caption, value_axis_caption};
use crate::families::cartesian::{BandScale, vl_default_tick_count};
use d3rs::scale::{Band, Continuous};
use crate::families::facet_compose::{GhostStyle, PanelGeometry};
use crate::families::layers::{AreaFrame, LayerClaim, LayerScale, OverlayBarLayer, OverlayLayer, PointColor, claim_layers, layer_series_swatches, layer_series_text, merged_legend_title, panel_layer_rows, resolve_layer_rows, union_x_domain};
use ::bind::layers::{layer_color_groups, layer_color_promoted, layer_color_text};
use crate::families::legend::{LegendEntry, LegendSymbol, drawn_symbol_legend, fold_to_height, folded_entries, legend_fit_bounds, legend_origin, legend_room, legend_slide, limited_labels, title_only_legend, vega_legend, with_drawn_labels};
use crate::families::span::RangedBars;
use ::layout::plot::support_table_columns::{ColumnBlock, Side};
use ::bind::time_format::AuthoredTimeFormat;
use crate::families::temporal::{axis_time_format, grain_format};
use ::layout::time_labels::build_all_temporal_labels;
use ::bind::temporal::{detect_time_unit};
use crate::families::{facet_compose, span};
use ::layout::plot::{support_table, support_table_columns};
use ::layout::facet::budget;
use ::layout::chrome::frame::ChartFrame;
use crate::frame::FrameTitle;
use crate::layout::Rect;
use ::bind::time_axis::TimeAxis;
use crate::{Padding, Payload, vega_fit};
use diagnostic::codes;

use measure::FontBook;
use scene::{Attrs, Node, Role};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::axes::{HorizontalValueAxis, flush_edge, flush_threshold, format_tick_labels};
use super::BarResolved;
use super::bind::zero_label;
use super::ribbons::{RibbonDraft, RibbonLabelCtx};
use crate::constants::bar::{NAME_ABOVE_BAR_PX, NAME_ABOVE_BASELINE_GAP_PX, NAME_ABOVE_ROW_PX};
use super::domain::{cat_values, BarChartState, CategoryGutter, names_above, capped_category_extent, CenterStack, SegmentSpans, top_rail as rail_strip, bar_value_extent, base_series, build_chart_domains, build_data_map, Extras, category_totals, collapsed_authored_domain, grouped_spans, horizontal_min_height, is_tier, layered_by_sign, nice_shared_scale, niced_rail_domain, outer_segments, stack_label_spans, stack_spans, tier_depths, tier_name, unbaked_rungs, value_domain_and_ticks, with_tiers, warn_floor_above_own_cap};
use super::facet::color_1to1_with_cat;
use super::labels::{LabelBuild, LabelDecor, LabelDecors, LabelGeometry, LabelLayer, LabelSpec, LayerLabelFit, LayerLabelFitItem, LayerCaptions, category_clearance, mark_labels, plain_sites, value_label_layers};
use super::layout::{Drawn, clipped_if};
use ::layout::plot::continuous_bars::band_too_narrow;
use super::legend::{LayeredBarLegend, LegendState, bar_link_keys, build_legend_state, numeric_legends_of};
use super::marks::{auto_leader, leader_first, RangedLayerAria, Rounded, anchored, bar_passes, base_mark, baseline_rule_layers, datum_by_key, layer_mark, baseline_rules, band_thickness, capped_thickness, direction_layers, grouped_overlap_fraction, horizontal_bar_layer_marks, hover_band_for, layer_block_rows, layer_day_numbers, link_hrefs, painted_series_bars, ranged_extent, strip_cell_aria, touching_width, unity_rule};
use super::torn_outlier::{Caps, Seg, Torn, torn_of};
use crate::families::bar_hover_band::HoverBand;
use super::tooltip::{bar_datum_aria, stack_group_total, tooltip_order_domain};
use super::vertical::refuse_numeric_x_on_bands;

/// Each layer's own rows; a facet panel's layer on the base query draws that panel's slice.
pub(super) fn horizontal_layer_rows<'a>(
    payload: &'a Payload,
    r: &BarResolved,
    layers: &'a [OverlayLayer],
    panel_rows: Option<&'a [serde_json::Map<String, Value>]>,
) -> Result<Vec<(&'a OverlayLayer, &'a [serde_json::Map<String, Value>])>, String> {
    layers
        .iter()
        .map(|l| {
            let rows = match panel_rows {
                Some(panel_rows) => panel_layer_rows(panel_rows, true, false, payload, l.query_name(), r.query_name.as_deref(), "bar"),
                None => resolve_layer_rows(payload, l.query_name(), r.query_name.as_deref(), "bar"),
            }?;
            Ok((l, rows))
        })
        .collect()
}

/// Thin wrapper: reads the whole-chart box/rows off `payload` and calls
/// `render_horizontal_panel` — the single-chart path's own "one panel, the
/// whole card" call. A facet composite calls `render_horizontal_panel`
/// directly, once per panel, with that panel's own rows and its own
/// (narrower) box instead of the whole payload's.
pub(super) fn render_horizontal(
    payload: &Payload,
    fonts: &FontBook,
    r: &BarResolved,
    wide_series: &[String],
    layers: &[OverlayLayer],
    support_table: Option<&::bind::support_table::SupportTableConfig>,
) -> Result<Drawn, Diagnostic> {
    // The chart's OWN effective background — see `BarResolved::background`.
    let bg = r.background.clone();
    let layers = horizontal_layer_rows(payload, r, layers, None)?;
    render_horizontal_panel(
        payload.chart_id()?,
        payload.authored_height,
        &payload.rows,
        payload.width,
        payload.height,
        payload.padding.as_ref(),
        &bg,
        fonts,
        r,
        wide_series,
        &layers,
        support_table,
        payload.board_style.as_ref(),
        None,
    )
    .map(|(drawn, _)| drawn)
}

/// Facet-only inputs of one `render_horizontal_panel` call; `None` from the
/// single-chart wrapper. The facet composer owns the title, the legend, the
/// category axis (the `row_header` role) and the value axis (`column_footer`),
/// so a panel paints and reserves cell ink only.
pub(crate) struct HorizontalFacetPanel {
    pub(crate) geometry: PanelGeometry,
    /// `None` when the left edge carries no copy of the category axis.
    pub(crate) row_axis: Option<RowAxisPlacement>,
}

/// Inter's cap height, in ems.
const CAP_HEIGHT_EM: f64 = 0.73;

/// One category label as painted: the first line's baseline, its lines, and the full name when
/// the lines cut it.
struct CatLabel {
    /// The category the label names.
    cat: String,
    y: f64,
    lines: Vec<String>,
    full: Option<String>,
}

/// One edge's copy of the category axis: where its labels anchor from the plot
/// edge, and how far it reaches outward.
pub(super) struct EdgeCopy {
    pub(super) dx: f64,
    pub(super) anchor: &'static str,
    pub(super) reach: f64,
}

/// Where the category axis paints in the composer's `row_header` role, in the
/// panel's canvas frame.
pub(crate) struct RowAxisPlacement {
    /// How far left of the plot the axis reaches (labels and title).
    pub(crate) reserve: f64,
    pub(crate) label_x: f64,
    pub(crate) label_anchor: &'static str,
    /// The primary axis carries the title; a mirror's ghost has none.
    pub(crate) titled: bool,
    pub(crate) title_x: f64,
}

pub(crate) struct HorizontalFacetOpts<'a> {
    /// The whole chart's rows: the color scale, stack order and legend are
    /// chart-level, as is the value axis' domain under a shared scale.
    pub(crate) chart_rows: &'a [serde_json::Map<String, Value>],
    /// Where the category domain comes from: every panel's rows when the
    /// category scale is shared, this panel's own when it is narrowed.
    pub(crate) cat_rows: &'a [serde_json::Map<String, Value>],
    /// `emitters/bar.py::_is_color_1to1_with_x`, folded over the panels.
    pub(crate) color_one_to_one: bool,
    /// The rows the value axis' domain reads: every panel's under a shared
    /// scale, this panel's own under an independent one.
    pub(crate) value_domain_rows: &'a [serde_json::Map<String, Value>],
    /// `multiples.scale: "independent"`: no zero rule, and the value axis sits
    /// in the cell.
    pub(crate) independent_scale: bool,
    /// A narrowed category scale: Vega draws the category axis inside each
    /// cell instead of the shared `row_header` role.
    pub(crate) cell_cat_axis: bool,
    /// A `center` stack's tallest pile across every panel, which each panel
    /// floats its categories against; `None` once the spec is layered.
    pub(crate) center_stack: Option<CenterStack>,
    /// The both-signs stack across every panel that a `middle` label centers on.
    pub(crate) center_label_stack: CenterStack,
    /// The right edge's copy of the category axis (`axis_y.position: right`, or a mirror's ghost).
    pub(crate) right_edge: RightEdge,
    /// This panel's canonical key, the `panel` an annotation names.
    pub(crate) panel_key: &'a str,
    /// This panel's place in `::bind::multiples::regroup` order; keeps clip ids unique.
    pub(crate) panel_ordinal: usize,
    /// What the axis titles wrap against.
    pub(crate) title_boxes: budget::FacetTitleBoxes,
    /// The card's width, the room the chart-level legend fits in.
    pub(crate) legend_w: f64,
}

/// Where a panel stands relative to the category axis' `row_footer` copy.
pub(crate) struct RightEdge {
    /// Only the last column of a row paints the copy.
    pub(crate) paint: bool,
    /// A rows-only facet folds the copy into the cell's ink; a wider grid reserves it once.
    pub(crate) fold: bool,
    /// `ceil(cell x2) - plot_w`: where the `row_footer` anchors past the plot.
    pub(crate) overhang: f64,
}


/// One panel's worth of axes + marks + grid + title/legend chrome for a
/// horizontal bar — `rows`/`w`/`payload_height`/`pad`/`bg` are the panel's
/// OWN data and box (the single-chart wrapper above passes the whole
/// `Payload`'s; a facet composite passes one row group and one narrower
/// panel box per call). `payload_height` is the FLOOR `h` derives from
/// (`h = payload_height.max(derived)` below). `render_horizontal` resolves
/// each scatter layer's own rows before the call and passes the support_table
/// config and the board's support-table ink in, so unlike
/// `render_vertical_panel` this needs no whole `&Payload` alongside `rows`.
pub(super) fn render_horizontal_panel(
    chart_id: &str,
    authored_height: Option<f64>,
    rows: &[serde_json::Map<String, Value>],
    w: f64,
    payload_height: f64,
    pad: Option<&Padding>,
    bg: &str,
    fonts: &FontBook,
    r: &BarResolved,
    wide_series: &[String],
    layers: &[(&OverlayLayer, &[serde_json::Map<String, Value>])],
    support_table: Option<&::bind::support_table::SupportTableConfig>,
    board_style: Option<&crate::BoardStyle>,
    facet: Option<&HorizontalFacetOpts>,
) -> Result<(Drawn, Option<HorizontalFacetPanel>), Diagnostic> {
    if facet.is_none() {
        r.patterns.reset_fallbacks();
    }
    let eff_title_style = ::layout::chrome::title_style::effective_title_style(
        r.style.title_font.as_ref(),
        r.title_style.as_ref(),
    );
    let title_ref = eff_title_style.as_ref().or(r.title_style.as_ref());
    let pad_l = pad.map(|p| p.left).unwrap_or(0.0);
    let pad_r = pad.map(|p| p.right).unwrap_or(0.0);
    let pad_t = pad.map(|p| p.top).unwrap_or(0.0);
    let pad_b = pad.map(|p| p.bottom).unwrap_or(0.0);
    let view_w = if facet.is_some() { w } else { crate::view_width(w, board_style, crate::ViewScale::Continuous)? };
    let mark_band_width = r.style.mark.band_width;

    let cat_field = &r.x;
    let val_field = &r.y;
    let color_field = r.color.as_deref();
    // Once-per-chart domains/series-order/palette — see `build_chart_domains`.
    // Horizontal: legend/scale domain display order IS the stack order
    // (production's `apply_legend_entry_order(encoding["color"], order)` —
    // no reversal, see `bind::stack::sorted_by_series_order`).
    let state = build_chart_domains(
        facet.map_or(r.whole_rows.as_deref().unwrap_or(rows), |f| f.chart_rows),
        facet.map_or(r.whole_rows.as_deref().or(r.all_rows.as_ref().map(|rows| rows.as_slice())).unwrap_or(rows), |f| f.cat_rows),
        facet.map(|f| f.color_one_to_one),
        cat_field,
        val_field,
        color_field,
        r.sort.as_ref(),
        r.sorts_by_value_by_default(),
        &r.stack,
        r.style.series_order.as_deref(),
        &r.wide_measures,
        wide_series,
        r.palette.is_empty(),
        r.legend_view.as_ref().and_then(|view| view.series()),
        color_field.and_then(|cf| crate::common::category_scale_for(&r.category_colors, cf)).map(|_| ::bind::stack::RankBy { start: r.y_start.as_deref(), ..r.style.axis_y.rank_by(false) }),
    )?;
    let BarChartState {
        mut cat_domain,
        color_domain,
        series_order,
        is_grouped,
        is_stacked,
        normalize,
        palette_domain,
        ..
    } = state;
    // Each layer's own x column widens the shared band domain, as on the vertical arm.
    let layer_x_columns: Vec<(&[serde_json::Map<String, Value>], &str)> =
        layers.iter().map(|(l, rows)| (*rows, l.x().unwrap_or(cat_field.as_str()))).collect();
    let x_union = union_x_domain(&cat_domain, &layer_x_columns, r.sort.is_some());
    if let Some(layer_only) = &x_union.paint_order {
        crate::families::cartesian::warn_x_domain_paint_order(&r.id, cat_field, layer_only);
    }
    // The label gutter is baked from the base's own categories, before any layer widens them.
    let base_cat_domain = std::mem::replace(&mut cat_domain, x_union.domain);
    // The board's plan for this chart's color field, if it binds one
    // (#7167) — every fill/ink lookup below defers to it over the local
    // palette_domain/color_domain position.
    let category_scale: Option<&crate::common::CategoryColorScale> =
        color_field.and_then(|cf| crate::common::category_scale_for(&r.category_colors, cf));

    // Front-end contract: computed here (ahead of `legend_entries_typed`
    // below) since the legend's own `data-dbt-series` stamp gate needs it.
    // See the module doc above `tooltip_header_text` for the full law. The
    // category axis is a band axis regardless of content, but the tooltip
    // header still reads the x as production does: formatted by the grain its
    // dates detect.
    let tooltip_labels = !r.style.tooltip_format.spec.is_empty();
    // A wide fold names its series by the measure's display label.
    let wide_labels = display_text::wide_measure_labels(&r.wide_measures, &r.field_labels)?.labels;
    let numeric_names = r.numeric_series_names(&color_domain)?;
    let series_text = |s: &str| {
        numeric_names.get(s).cloned().unwrap_or_else(|| ::bind::wide::wide_series_display(s, &wide_labels))
    };
    let horizontal_domain_strs: Vec<&str> = cat_domain.iter().map(String::as_str).collect();
    // The STRICT `all_temporal` fact `render_vertical` derives
    // (`x_values_are_standard_dates`): a standard-date x with no detected
    // bucket still headers through the continuous-date fallback.
    let x_is_standard_date =
        ::bind::temporal::x_is_standard_date(&r.column_types, &r.x, &horizontal_domain_strs)?;
    // The categories' instants: a horizontal bar has no chart axis, and its layers' categories are in the domain.
    let cat_axis = TimeAxis::over(&cat_domain);
    let tooltip_tu = detect_time_unit(&cat_axis.dates(&cat_domain));
    let grain_header_format =
        AuthoredTimeFormat::parse("bar", grain_format(&r.style.axis_x.grain_formats, tooltip_tu))?;
    let order_domain =
        tooltip_order_domain(is_stacked, is_grouped, false, &series_order, &color_domain, &r.legend, category_scale);
    // A wide fold bakes its measure order into the color scale's domain, which
    // the series rank reads back.
    let order_domain =
        order_domain.or_else(|| (is_grouped && !r.wide_measures.is_empty()).then(|| color_domain.clone()));
    // `_stamp_series_keys` (converters/chart.py:367-385): a promoted series
    // row with NO `ROLE_ORDER` rank baked alongside it. Stacked always
    // ranks (`order_domain` is `Some`), so this reduces to "grouped, no
    // board category-color scale".
    let stamp_legend_series = tooltip_labels && is_grouped && order_domain.is_none();

    // ── Canvas height derivation ───────────────────────────────────────────
    // derived = CHROME_PX + n_cats × band_step; payload_height is the floor.
    let ax_x = &r.style.axis_x;
    if ax_x.ticks.visible == Some(true) {
        return Err(diagnostic::refuse!("bar: axis_x.ticks.visible: true on a horizontal bar's category axis is not supported").into());
    }
    let cat_font_size = ax_x
        .labels.font.size
        .ok_or("bar: axis_x.labels.font.size absent (theme required)")?;
    let cat_pad = ax_x
        .labels.padding
        .ok_or("bar: axis_x.labels.padding absent (theme required)")?;
    let n_categories = ::bind::rows::count_horizontal_bar_categories(r.whole_rows.as_deref().unwrap_or(rows), cat_field);

    // ── Layout geometry ────────────────────────────────────────────────────
    // r.legend.visible is already the final decision: production folds
    // endpoint-label-vs-legend suppression into it at resolve
    // (compile/resolve/chart/_axes.py:723-731, _kwargs.py:122-124) — an
    // author who overrides the suppression (`style.legend.visible: true` on
    // a stacked bar) gets `legend.visible == true` from the payload, and
    // re-deriving the suppression here would silently override that choice.
    // A layer forces the legend on even off a colorless single-series base
    // (`force_legend_visible`); a stacked bar's per_series columns name every
    // series by their own headers, so the legend they would repeat is
    // suppressed (`apply_chart_support_table_post_pass`'s `_suppress_series_legend`)
    // — see `build_legend_state`'s own doc comment.
    let has_per_series = support_table.is_some_and(|c| c.entries.iter().any(|e| e.per_series.is_some()));
    // A linked legend lists its variable's options in their order, not the stack's.
    let legend_order = r.legend_view.as_ref().and_then(|view| view.series()).unwrap_or(&series_order);
    let legend = build_legend_state(
        &color_domain,
        legend_order,
        &palette_domain,
        is_stacked,
        &r.legend,
        &r.series_palette,
        category_scale,
        color_field,
        !layers.is_empty(),
        support_table.is_some_and(|c| c.retires_series_legend()) && is_stacked,
        false,
        &r.field_labels,
        &wide_labels,
        r.numeric_color.is_some(),
        &r.patterns,
    )?;
    let LegendState { shown: legend_shown, title: legend_title, entries: legend_entries } = legend;
    // The base series is named by its field label; `y_label` titles only the axis.
    let base_legend_label = axis_title_text(val_field, None, &r.field_labels)?;
    // The base's own entries come first on the shared scale: one palette slot per color
    // value of a split base, else the one labeled fill.
    let numeric_base = r.numeric_color.is_some();
    let base_scale_entries: Vec<(String, String)> = if numeric_base {
        // The base paints on its own continuous scale; only the layers claim the shared one.
        Vec::new()
    } else if color_domain.is_empty() {
        vec![(base_legend_label.clone(), r.style.single_series_fill.clone())]
    } else {
        color_domain
            .iter()
            .map(|v| {
                let domain = if is_stacked { &palette_domain } else { &color_domain };
                // A folded series is keyed by its display label, as the legend paints it.
                let label = if r.wide_measures.is_empty() { v.clone() } else { ::bind::wide::wide_series_display(v, &wide_labels) };
                Ok((label, crate::common::series_color(v, domain, &r.series_palette, category_scale, &r.patterns)?.swatch("none", 0.0).fill))
            })
            .collect::<Result<_, String>>()?
    };
    let mut layer_scale = LayerScale::new(&base_scale_entries, color_field.is_some() && !numeric_base);
    let claims = claim_layers(&mut layer_scale, layers, &r.field_labels)?;
    let numeric_legends = numeric_legends_of(r.numeric_base()?, layers.iter().zip(&claims).map(|((layer, _), claim)| (*layer, claim)), &r.legend, &r.id)?;
    let bar_layers: Vec<(&OverlayBarLayer, &[serde_json::Map<String, Value>])> = layers
        .iter()
        .filter_map(|&(layer, rows)| match layer {
            OverlayLayer::Bar(bl) => Some((bl.as_ref(), rows)),
            OverlayLayer::Line(_) | OverlayLayer::Scatter(_) => None,
        })
        .collect();
    let layered_legend = LayeredBarLegend::new(
        r,
        legend_shown,
        &base_legend_label,
        &legend_entries,
        &base_scale_entries,
        if numeric_base { &[] } else { &color_domain },
        &layer_scale,
        &claims,
        &layers.iter().map(|(l, _)| *l).collect::<Vec<_>>(),
    )?;
    let legend_entries_typed: Vec<LegendEntry> = layered_legend.entries(r, &layer_scale);
    let legend_title = merged_legend_title(
        legend_title,
        r.color.is_some(),
        crate::families::layers::shared_color_fields(layers.iter().map(|(l, rows)| (*l, *rows))),
        &r.legend,
    );

    // Endpoint-label top rail: production's `endpoint_rail_layout` fires
    // "top_rail" for every horizontal-orientation stacked bar with a series
    // color, unconditionally — it never falls back to a side pane the way
    // line/area do, and `r.legend.visible` above already reflects the
    // suppression this causes (an authored override that keeps the legend
    // visible gets both — see `stacked-bar-stress-test`'s cream-theme
    // default and `series-label-placement`'s stacked cases).
    let show_rail = is_stacked && r.style.endpoint_labels.visible;
    // The concat port of that rail (`TopRail`). A stacked base never carries
    // layers on this orientation (`validate_layers` admits a line layer over
    // a single-series bar and scatter layers over a ranged one), so the rail
    // and a layer never meet.
    let top_rail = show_rail.then(|| rail_strip(&r.style));

    let ax_y = &r.style.axis_y;
    // Zero rule fires only with a visible grid AND a visible threshold (see
    // `zero_w_for`); a normalize stack's 0%/100% top rules are gated
    // identically, not exempted from `grid.visible`.
    // An independent-scale panel draws no zero or threshold rule at all
    // (`BaselineFeature.apply` skips the chart: its pooled verdict would be
    // wrong for a panel with its own domain).
    let independent_scale = facet.is_some_and(|f| f.independent_scale);
    let value_rows = facet.map_or_else(|| crate::legend_view::axis_rows(r.whole_rows.as_deref(), rows), |f| f.value_domain_rows);
    let rules = if independent_scale {
        None
    } else {
        baseline_rules(ax_y, r.y_start.is_some(), unity_rule(&r, value_rows), !value_rows.is_empty())
    };
    let flush_thr = flush_threshold(ax_y.labels.flush.as_ref())?;
    // A bar between two date columns puts a time scale on the value axis
    // (the day-number rows come from `span::with_day_numbers`).
    // An unauthored tick count is Vega-Lite's `ceil(width/40)`, re-derived at the
    // fitted plot width below.
    let layer_days = layer_day_numbers(layers.iter().map(|(layer, rows)| (*layer, *rows)));
    let date_axis_at = |count: usize| match (r.measure_type.as_deref(), r.y_start.as_deref()) {
        (Some("temporal"), Some(start_field)) => {
            span::date_axis(value_rows, [val_field.as_str(), start_field], &layer_days, count)?
                .map(Some)
                .ok_or_else(|| crate::painted_no_marks(w, json!(chart_id), rows.len()))
        }
        _ => Ok(None),
    };
    let mut date_axis = date_axis_at(ax_y.ticks.count.map_or_else(|| vl_default_tick_count(w), |count| count as usize))?;
    if date_axis.is_none() && collapsed_authored_domain(ax_y, value_rows, &val_field) {
        return Err(crate::painted_no_marks(w, json!(chart_id), rows.len()));
    }
    let (mut linear_domain_min, mut linear_domain_max, mut tick_values) = match &date_axis {
        Some(axis) => (axis.domain.0, axis.domain.1, axis.ticks.clone()),
        None => value_domain_and_ticks(
            value_rows, cat_field, val_field, ax_y, &r.stack, r.stacked_domain_max, false, r.y_start.as_deref(),
            false,
        )?,
    };
    // `x_reverse` is a descending pair like an authored one: both put the value
    // axis's high end on the left, so bars grow leftward from the zero line.
    if ax_x.scale.get("x_reverse").and_then(Value::as_bool) == Some(true) && linear_domain_min < linear_domain_max {
        (linear_domain_min, linear_domain_max) = (linear_domain_max, linear_domain_min);
    }
    let reversed = linear_domain_min > linear_domain_max;
    if reversed && is_stacked {
        return Err(diagnostic::refuse!(
            "bar: chart {chart_id:?} is stacked under a reversed value axis (axis_x.scale.x_reverse or a descending axis_y domain), which is not supported"
        )
        .into());
    }
    // Ticks run left to right, which a reversed axis makes descending.
    if reversed {
        tick_values.sort_by(|a, b| b.total_cmp(a));
    }
    super::off_chart::warn_if_undrawable(&r);
    let mut torn = torn_of(&r, true)?;
    if torn.is_some() && reversed {
        return Err(diagnostic::refuse!(
            "bar: chart {chart_id:?} sets style.outliers.variant torn_with_cap under a reversed value axis (axis_x.scale.x_reverse or a descending axis_y domain), which is not supported"
        )
        .into());
    }
    if let Some(t) = &torn {
        t.pin_domain(&mut linear_domain_min, &mut linear_domain_max, &mut tick_values);
    }
    // A scatter layer shares the bar's one value scale, which then nices both
    // ends (`nice_shared_scale`), as does a line layer.
    // A torn plot ends exactly at its break; a nice would round the domain past it.
    if !layers.is_empty() && date_axis.is_none() && torn.is_none() {
        let (niced_min, niced_max, niced_ticks) = nice_shared_scale(ax_y, linear_domain_min, linear_domain_max);
        if let Some(ticks) = niced_ticks {
            tick_values = ticks;
        }
        (linear_domain_min, linear_domain_max) = (niced_min, niced_max);
    }
    if show_rail && !normalize {
        (linear_domain_max, tick_values) = niced_rail_domain(ax_y, linear_domain_max);
    }
    let mut val_tick_labels = match &date_axis {
        Some(axis) => axis.labels.clone(),
        None => format_tick_labels(&tick_values, ax_y, normalize, "x", fonts)?,
    };


    let cat_family = ax_x.labels.font.family.as_deref().unwrap_or("sans-serif");
    let h_labels_expr = ax_x
        .labels
        .expr
        .as_deref()
        .map(|expr| ::layout::labels_expr::Expr::parse(expr).map(|e| e.on("y")).map_err(|e| format!("bar: labels.expr {expr:?}: {e:?}")))
        .transpose()?;
    let date_format = AuthoredTimeFormat::parse("bar", axis_time_format(ax_x.labels.spec(), &ax_x.grain_formats, tooltip_tu))?;
    // A date category reads in its grain, as the vertical axis labels it; an authored format needs no grain.
    // Months and quarters in time order name their year as the x axis does (on the chronologically first row and at each
    // year start); rows in any other order have no year boundary to read, so each names its own.
    let year_context: Option<HashMap<usize, String>> = {
        let dates = cat_axis.dates(&cat_domain);
        let civils = dates.civils();
        let in_time_order = civils.windows(2).all(|w| w[0] <= w[1]) || civils.windows(2).all(|w| w[0] >= w[1]);
        match tooltip_tu {
            Some(tu @ (::bind::temporal::TimeUnit::YearMonth | ::bind::temporal::TimeUnit::YearQuarter))
                if x_is_standard_date && date_format.is_none() && in_time_order =>
            {
                let labels = build_all_temporal_labels(&dates, tu, ax_x.fiscal_year_start_month, None)?;
                Some(labels.into_iter().map(|l| (l.domain_idx, [l.row1, l.row2].join(" ").trim_end().to_string())).collect())
            }
            _ => None,
        }
    };
    let date_text = |c: &str| -> Result<Option<String>, String> {
        let Some((y, m, d)) = cat_axis.date(c).filter(|_| x_is_standard_date) else { return Ok(None) };
        if let Some(context) = &year_context {
            let idx = cat_domain.iter().position(|d| d == c).ok_or_else(|| format!("bar: category {c:?} is not on the domain"))?;
            return Ok(context.get(&idx).cloned());
        }
        match (date_format, tooltip_tu) {
            (Some(fmt), _) => Ok(Some(fmt.text(y, m, d))),
            (None, Some(tu)) => ::layout::time_labels::vl_default_format(y, m, d, tu).map(Some),
            (None, None) => Ok(None),
        }
    };
    let shown_cat = |c: &str| -> Result<String, String> {
        let text = match &h_labels_expr {
            Some(expr) => expr
                .rewrite_band(c, cat_domain.iter().position(|d| d == c).ok_or_else(|| format!("bar: category {c:?} is not on the domain"))?, cat_domain.len(), &crate::labels_expr::env())
                .map_err(|e| format!("bar: {e}"))?,
            None => date_text(c)?.unwrap_or_else(|| c.to_string()),
        };
        ax_x.labels.cased(&text)
    };
    // An authored expr drops the flip gutter production measured in
    // Python, so Vega's own (shaped) text measure sizes the labels.
    let cat_text_w = |text: &str| {
        if h_labels_expr.is_some() {
            fonts.measure_shaped(text, cat_family, cat_font_size)
        } else {
            fonts.measure(text, cat_family, cat_font_size)
        }
    };
    let max_cat_w = base_cat_domain
        .iter()
        .try_fold(0.0_f64, |acc, s| Ok::<f64, String>(acc.max(cat_text_w(&shown_cat(s)?)?)))?;
    // Hoisted ahead of the plot-rect negotiation: the fit closure below
    // needs each single-series bar's own value (and its label's measured
    // text) to reserve the value-label overhang before the plot width is
    // known.
    let data_map = build_data_map(rows, cat_field, val_field, color_field, r.y_start.is_none())?;
    // The leader is the whole chart's, so facet panels agree on who overlaps whom.
    let chart_cells = build_data_map(facet.map_or(rows, |f| f.chart_rows), cat_field, val_field, color_field, r.y_start.is_none())?;
    let leader = auto_leader(r.style.overlap.as_ref(), r.style.series_order.as_deref(), &color_domain, &chart_cells);
    // A legend view draws fewer series than the color domain names; the sub-bands split by those, the leader first.
    let layout_domain = leader_first(crate::legend_view::shown_among(r.legend_view.as_ref(), &color_domain), &color_domain, leader);
    let extras = Extras::build(rows, cat_field, color_field, r.y_start.is_none(), &r.tooltip, &r.column_types)?;
    // A horizontal band category is a nominal field, so a date prints verbatim.
    let link = r.datum_link(cat_field, crate::href::LinkText::Raw);
    // Under a layer, a date x that is not authored `temporal` leaves the base's own marks unlinked.
    let base_link = link.as_ref().filter(|_| layers.is_empty() || ax_x.resolved_authored_type() == Some("temporal") || !x_is_standard_date);
    let hrefs = link_hrefs(base_link, rows, (cat_field, color_field), r.y_start.is_none())?;
    let datum_of = datum_by_key(rows, (cat_field, color_field), r.y_start.is_none());
    let strip_links = crate::href::first_datum_links(base_link, rows, cat_field)?;
    let anchor_of = |key: &(String, String)| r.link_open.marked(&r.selection, hrefs.get(key).map(String::as_str));
    // Rows of one `(category, series)` stack over each other, in row order.
    let tier_depth = tier_depths(&data_map);
    let stack_paint_order = with_tiers(&series_order, &tier_depth);
    let ranged = r
        .y_start
        .as_deref()
        .map(|start_field| {
            let starts = build_data_map(rows, cat_field, start_field, color_field, false)?;
            RangedBars::new(start_field, &r.field_labels, starts, &data_map, date_axis.is_some())
        })
        .transpose()?;
    // Scatter layers over a ranged bar share its rows, so bar and dots all
    // carry the one combined block (`_span_values`); a layer with its own
    // query leaves the bar its own span label and the dots none.
    let block_layers: Vec<(&OverlayLayer, &LayerClaim)> = layers.iter().zip(&claims).map(|((layer, _), claim)| (*layer, claim)).collect();
    let shares_rows = |query: Option<&str>| query.is_none() || query == r.query_name.as_deref();
    let span_block = match &ranged {
        Some(rb) if tooltip_labels && !layers.is_empty() && layers.iter().all(|(l, _)| shares_rows(l.query_name())) => {
            let (named, bar_swatch) = layer_block_rows(&block_layers, &r.style.single_series_fill);
            let inner = layers
                .iter()
                .find_map(|(layer, _)| match layer {
                    OverlayLayer::Bar(l) => l.y_start.as_ref().map(|start| (l, start)),
                    _ => None,
                })
                .map(|(l, start)| {
                    Ok::<_, String>(span::Ends {
                        end: l.y.clone(),
                        end_title: display_text::field_title(&l.y, &r.field_labels)?,
                        start: start.clone(),
                        start_title: display_text::field_title(start, &r.field_labels)?,
                    })
                })
                .transpose()?;
            let base = span::Ends {
                end: val_field.clone(),
                end_title: axis_title_text(val_field, r.y_label.as_deref(), &r.field_labels)?,
                start: r.y_start.clone().expect("a ranged bar has a start column"),
                start_title: rb.start_title.clone(),
            };
            Some(span::SpanBlock::new(rows, &base, named, inner.as_ref(), bar_swatch.as_deref(), date_axis.is_some()))
        }
        _ => None,
    };
    let layer_series = if r.color.is_none() && span_block.is_some() {
        layer_series_swatches(layers.iter().zip(&claims).map(|((layer, layer_rows), claim)| (*layer, *layer_rows, claim)), &layer_scale, cat_field)
    } else {
        HashMap::new()
    };
    let center = r.stack == "center";
    let center_stack = center.then(|| match facet.and_then(|f| f.center_stack) {
        Some(whole) => whole,
        None => {
            let all_rows = facet.map_or(rows, |f| f.chart_rows);
            CenterStack::over([cat_values(rows, cat_field, val_field)], CenterStack::splits(r.style.mark.border.radius, cat_values(all_rows, cat_field, val_field).map(|(_, v)| v)))
        }
    });
    let stroke_color = r.style.mark.border.color.as_deref().unwrap_or("none");
    let stroke_w = r.style.mark.border.width.unwrap_or(0.0);
    let drawn_stroke_w = if stroke_color == "none" { 0.0 } else { stroke_w };
    let value_extent = bar_value_extent(
        rows,
        val_field,
        r.y_start.as_deref(),
        normalize,
        is_stacked,
        is_grouped,
        &data_map,
        &cat_domain,
        &stack_paint_order,
        &color_domain,
        &tier_depth,
        center_stack.as_ref(),
    );
    // Value-label ink for the fit closure — production's `autosize: fit`
    // unions every mark's bounds, including the value-label TEXT marks, so
    // a positive bar's label (production's `dx: 4, align: left` at the
    // value's own scale position) can be the rightmost ink on the whole
    // arm whenever the last visible tick sits short of a headroom-driven
    // domainMax. Grouped/stacked shapes never reach here (`mark_labels`
    // draws single-series labels only).
    let zero_text = zero_label(&r, rows, &Continuous::linear([linear_domain_min, linear_domain_max], [0.0, w]))?;
    // Axis titles: category (VL y, chart.x) on the left, measure (VL x,
    // chart.y) on the bottom — see common.rs's axis_title_band for the
    // measured constant. Horizontal-bar channel flip: category title uses
    // ax_x (chart.x's own axis style), matching production's
    // resolve_xy_titles(measure_field, cat_field, ..., ay, ax, ...) call in
    // emitters/bar.py, which threads chart.style.axis_x to the category
    // (VL-y) title and chart.style.axis_y to the measure (VL-x) title.
    // The end of a bar that rounds is the one away from the zero line: the right for a rising
    // value on a normal axis, the left on a reversed one.
    let far_end = |value: f64| Rounded::by_sign(if reversed { -value } else { value });
    let cat_title_text = axis_title_text(cat_field, r.x_label.as_deref(), &r.field_labels)?;
    // A folded val has no single measure field to title from — fall back to
    // the joined measure names (`wide_measures_title`), same as an authored
    // `y_label` always would override either fallback.
    let val_title_text = crate::common::measure_title(val_field, r.y_label.as_deref(), &r.wide_measures, &r.field_labels)?;
    // Grouped-bar outer band padding does NOT apply to a stacked (color +
    // stack != "none") band — production's `_resolve_overlap_fraction` early-
    // returns for any stack != "none", leaving the band at the plain
    // single-series padding (0/0). Stacked bars therefore reuse
    // `(0.0, 0.0)`, the same constants the single-series branch already uses.
    // A color 1:1 with the category is not grouped either: production's
    // `_is_color_1to1_with_x` suppresses the offset channel, so the band
    // stays plain and each category's one bar takes its own color.
    let one_to_one = is_grouped
        && !is_stacked
        && facet.map_or_else(
            || color_1to1_with_cat(rows, cat_field, color_field.expect("is_grouped implies color")),
            |f| f.color_one_to_one,
        );
    let split_columns = is_grouped && !is_stacked && !one_to_one;
    let (band_pi, band_po) = if split_columns {
        (r.style.grouped.padding_inner, r.style.grouped.padding_outer)
    } else {
        (0.0, 0.0)
    };
    // The category axis follows `axis_x.position` on a horizontal bar. Unset, it sits on the
    // zero line's side: a reversed value axis puts the zero line on the right.
    let cat_on_right = match ax_x.position.as_deref() {
        None => reversed,
        Some("left") => false,
        Some("right") => true,
        Some(other) => return Err(format!("bar: axis_x.position {other:?} is neither left nor right").into()),
    };
    let val_edge = match ax_y.position.as_deref() {
        Some("bottom") => crate::common::XEdge::Bottom,
        Some("top") => crate::common::XEdge::Top,
        Some(other) => return Err(format!("bar: axis_y.position {other:?} is neither top nor bottom").into()),
        None => return Err("bar: axis_y.position absent (theme required)".into()),
    };
    let label_side = if cat_on_right { Side::Right } else { Side::Left };
    let ax_off = ax_x.ticks.offset.unwrap_or(0.0);
    let cat_limit = ax_x.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    let cat_line_height = crate::text::line_height(cat_font_size);
    let cat_fits = |text: &str| Ok(fonts.measure(text, cat_family, cat_font_size)? <= cat_limit);
    let cat_cut = |text: &str| crate::common::truncate_label(text, cat_limit, cat_family, cat_font_size, fonts, false);
    // The lines a name paints: wrapped onto a second line when the row holds two (only that line
    // is cut), else the one-line cut.
    let cat_lines = |shown: &str, two_lines: bool| -> Result<Vec<String>, String> {
        if two_lines {
            Ok(crate::families::cartesian::two_line_label(shown, &cat_fits, &cat_cut, true)?
                .expect("a label that may be cut always has a layout"))
        } else {
            Ok(vec![cat_cut(shown)?])
        }
    };
    // The widest line the labels paint, as the gutter reserves: a wrapped label is narrower than
    // its one-line width.
    let widest_painted = |texts: &[String], two_lines: bool| -> Result<f64, String> {
        let mut widest = 0.0_f64;
        for text in texts {
            for line in cat_lines(text, two_lines)? {
                widest = widest.max(cat_text_w(&line)?);
            }
        }
        Ok(widest.min(cat_limit))
    };
    let shown_cats: Vec<String> = base_cat_domain.iter().map(|c| shown_cat(c)).collect::<Result<_, _>>()?;
    let cat_labels_hidden = ax_x.labels.visible == Some(false);
    // A label aligned to the axis's own side is the flip model; production maps
    // every other align, and an absent one, to the default.
    let own_side = if cat_on_right { "right" } else { "left" };
    let cat_flip = ax_x.labels.align_kept(own_side) == Some(own_side);
    let cat_center = ax_x.labels.align.as_deref() == Some("center");
    let anchor_at = |side: &str, own_aligned: bool| if (side == "left") == own_aligned { "start" } else { "end" };
    // `axis_y.mirror`: the value axis repeated on the opposite edge, relabeled by its own format
    // or expr off the same ticks.
    let ghost = ax_y.mirror_ghost("bar")?;
    let mirror_active = ghost.is_some();
    let ghost_edge = match val_edge {
        crate::common::XEdge::Bottom => crate::common::XEdge::Top,
        crate::common::XEdge::Top => crate::common::XEdge::Bottom,
    };
    // An axis above the plot would cross the strip, rail and panel chrome that stand there.
    if (mirror_active || val_edge == crate::common::XEdge::Top)
        && (facet.is_some() || support_table.is_some() || top_rail.is_some() || torn.is_some())
    {
        return Err(diagnostic::refuse!(
            "bar: chart {chart_id:?} puts a horizontal bar's value axis above the plot (axis_y.position: top or axis_y.mirror) with facets, a support table, a series label rail or a torn outlier, which is not supported"
        )
        .into());
    }
    if reversed && (facet.is_some() || support_table.is_some()) {
        return Err(diagnostic::refuse!(
            "bar: chart {chart_id:?} has a reversed value axis (axis_x.scale.x_reverse or a descending axis_y domain) with facets or a support table, which is not supported"
        )
        .into());
    }
    let mut gutter = CategoryGutter {
        hidden: cat_labels_hidden,
        domain: &cat_domain,
        band: (band_pi, band_po),
        line_height: cat_line_height,
        one_line: max_cat_w.min(cat_limit),
        wrapped: widest_painted(&shown_cats, true)?,
        flip: cat_flip,
        center: cat_center,
        pad: cat_pad,
        block_footprint: 0.0,
        above: false,
    };
    let names_above = names_above(
        r,
        &gutter,
        w,
        payload_height,
        facet.is_none() && !split_columns && support_table.is_none() && !mirror_active && val_edge == crate::common::XEdge::Bottom && !cat_on_right && top_rail.is_none(),
    );
    gutter.above = names_above;
    let name_room = NAME_ABOVE_ROW_PX - NAME_ABOVE_BAR_PX;
    let (band_pi, band_po) = if names_above { (name_room / NAME_ABOVE_ROW_PX, 0.0) } else { (band_pi, band_po) };
    let mark_band_width = if names_above { 1.0 } else { mark_band_width };
    let ax_off = if names_above { 0.0 } else { ax_off };
    let derived = horizontal_min_height(r, n_categories, names_above)?;
    // A facet panel's height is the composer's, which applied the floor to the whole card.
    let h = if facet.is_some() { payload_height } else { payload_height.max(derived) };
    let ((x_extent, x_panels), (y_extent, y_panels)) = facet.map_or(((w, 1.0), (h, 1.0)), |o| o.title_boxes);
    let cat_title_paint = crate::common::wrapped_axis_title(&r.id, "x_label", &cat_title_text, &ax_x.title.font, y_extent, y_panels, fonts)?;
    let val_title_paint = crate::common::wrapped_axis_title(&r.id, "y_label", &val_title_text, &ax_y.title.font, x_extent, x_panels, fonts)?;
    // Vega measures the title itself; it reaches past the plot's ends when
    // wider than the plot.
    let cat_title_w = ::layout::chrome::axis_style::widest_title_line(&ax_x.title, &cat_title_paint, fonts)?;
    let val_title_w = ::layout::chrome::axis_style::widest_title_line(&ax_y.title, &val_title_paint, fonts)?;

    let val_font_size = ax_y.labels.font.size_or(11.0);
    // `labels.visible: false` keeps ticks and grid but no label text, and no row for it.
    let val_labels_hidden = ax_y.labels.visible == Some(false);
    let val_pad = if val_labels_hidden { 0.0 } else { ax_y.labels.padding.unwrap_or(6.0) };
    let val_family = ax_y.labels.font.family.as_deref().unwrap_or("sans-serif");

    // ── Plot-rect negotiation ──────────────────────────────────────────────
    // Vega's own fit-margin algebra (vega_fit) on the resolved inputs — the
    // same negotiation vl-convert performs on the compiled spec, so margins
    // land on the identical ceil'd pixels. The endpoint-rail concat is the
    // `TopRail` pane layout on that same arm.
    // Assumed on the fit path (present in the payload, not read): no
    // authored category labels.expr (production drops the flip gutter for
    // one — see `cat_gutter`).
    // Production bakes the measured flip-aligned label gutter straight into
    // VL `labelPadding` — max label width (capped at the 180px label
    // limit) plus breathing room, the labels left-aligned at it — only
    // when `labels.align` is the axis's own side (`emitters/bar.py`:
    // `cat_align == cat_orient`). Otherwise the labels take Vega-Lite's
    // default, right-aligned at −labelPadding with their ink extending
    // left by the measured width (probe: margins 23 and 69 at padding 6
    // against the flip model's 21). The category axis also carries the
    // themed `axis.offset` (ticks.offset). Category ticks are not modeled
    // on this arm in either case (Vega shifts both label models out by
    // tickSize when they draw; no swept theme draws them).
    // Every stack segment's and grouped bar's span: what each bar is drawn
    // from and each value label anchors to.
    let category_totals_all =
        if is_stacked { category_totals(rows, cat_field, val_field) } else { HashMap::new() };
    let painted_grouped = (is_grouped && !is_stacked).then(|| {
        let (mut painted, layers) = painted_series_bars(
            &layout_domain,
            &cat_domain,
            &data_map,
            ranged.as_ref(),
            rows,
            (cat_field, color_field.expect("a grouped bar has a color field")),
            r.style.mark.border.radius,
            false,
        );
        // The rows stacked over a cell's first paint after it, at its series' slot.
        let tiers: Vec<(usize, String, String)> = painted
            .iter()
            .flat_map(|(si, series, cat)| {
                let depth = tier_depth.get(series).copied().unwrap_or(0);
                (1..=depth).map(move |tier| (*si, tier_name(series, tier), cat.clone()))
            })
            .filter(|(_, series, cat)| data_map.contains_key(&(cat.clone(), series.clone())))
            .collect();
        painted.extend(tiers);
        (painted, layers)
    });
    let spans = match &painted_grouped {
        _ if is_stacked => stack_spans(&cat_domain, &stack_paint_order, &data_map, normalize, center_stack.as_ref())?,
        Some((painted, _)) => grouped_spans(painted, &data_map, ranged.as_ref()),
        // A colorless `center` bar is a stack of one series.
        None if center_stack.is_some() => {
            stack_spans(&cat_domain, &[String::new()], &data_map, false, center_stack.as_ref())?
        }
        None if !tier_depth.is_empty() => {
            stack_spans(&cat_domain, &with_tiers(&[String::new()], &tier_depth), &data_map, false, None)?
        }
        None => SegmentSpans::new(),
    };
    // A site's band-axis center: the band's middle, or its series' sub-band's.
    let horizontal_center = |bw: f64| {
        let (n_series, one_to_one) = (layout_domain.len(), one_to_one);
        move |_: &str, band_y: f64, slot: Option<usize>| match slot {
            None => band_y + bw / 2.0,
            Some(si) => {
                let sub_step = support_table::sub_band_step(bw, n_series, one_to_one);
                ::layout::plot::bar_labels::sub_band_start(band_y, sub_step, si, !one_to_one) + sub_step / 2.0
            }
        }
    };
    let authored_labels = r.style.mark.labels.as_ref().filter(|ml| ml.visible && r.wide_measures.is_empty());
    let mut label_layers = {
        let plain_rows: Vec<&serde_json::Map<String, Value>> =
            cat_domain.iter().filter_map(|cat| rows.iter().find(|row| row_str(row, cat_field) == *cat)).collect();
        let label_stack = center.then(|| match facet {
            Some(f) => f.center_label_stack,
            None => CenterStack::over([cat_values(rows, cat_field, val_field)], false),
        });
        let label_spans =
            stack_label_spans(r, label_stack.as_ref(), &cat_domain, &series_order, &data_map)?;
        value_label_layers(&LabelBuild {
            r: &r,
            rows,
            plain_rows: &plain_rows,
            cat_field,
            cat_domain: &cat_domain,
            val_field,
            color_field,
            is_grouped,
            is_stacked,
            horizontal: true,
            spans: &spans,
            label_spans: label_spans.as_ref(),
            series_order: &series_order,
            totals: &category_totals_all,
            zero_text: zero_text.as_ref(),
            span: ranged.as_ref().filter(|_| authored_labels.is_some()),
            fonts,
            board_style,
            link: link.as_ref(),
        })?
    };
    if let Some(t) = &mut torn {
        super::torn_outlier::mute(t, &mut label_layers);
        t.size_band(w);
    }
    // The room the cap labels take past the band: no value above the break prints anywhere else.
    let torn_label_room = match &torn {
        Some(t) if is_stacked => super::torn_outlier::label_room(t, spans.values().map(|span| span.end), &r, board_style, fonts)?,
        Some(t) => super::torn_outlier::label_room(t, data_map.values().copied(), &r, board_style, fonts)?,
        None => 0.0,
    };
    // A scale pinned away from the 0 baseline clips every bar layer and drops its radius.
    let layer_clips: Vec<bool> = layers.iter().map(|(l, rows)| crate::families::layers::layer_clip(l.layer_type(), l.y(), rows, ax_y, normalize, independent_scale)).collect();
    let bar_layer_clips: Vec<bool> = layers.iter().zip(&layer_clips).filter(|((l, _), _)| matches!(l, OverlayLayer::Bar(_))).map(|(_, &c)| c).collect();
    let bar_layer_marks = bar_layers
        .iter()
        .map(|(bl, bl_rows)| horizontal_bar_layer_marks(bl, bl_rows, bl.x.as_deref().unwrap_or(cat_field), &cat_domain, if bl.color.as_deref() == r.color.as_deref() { &color_domain } else { &[] }))
        .collect::<Result<Vec<_>, String>>()?;
    // A bar layer's value labels, one layer each, laid out like the base's.
    let bar_layer_labels: Vec<Option<LabelLayer>> = bar_layers
        .iter()
        .map(|(bl, bl_rows)| {
            let Some(ml) = bl.bar_mark.labels.as_ref().filter(|ml| ml.visible) else { return Ok(None) };
            let spec = LabelSpec::new(ml, false, bl.label_is_house, bl_rows, &bl.y);
            let sites = plain_sites(bl_rows.iter(), (bl.x.as_deref().unwrap_or(cat_field), &bl.y), crate::families::layers::layer_link(link.as_ref(), (bl.query_name.as_deref(), r.query_name.as_deref())), &spec, None, None)?;
            LabelLayer::new(spec, sites, true, false, false, false, false, fonts, board_style).map(Some)
        })
        .collect::<Result<_, String>>()?;
    // A scatter layer's captions join the fit like any text mark: per row, its
    // measure, caption width, category and spot.
    let layer_caption_ink: Vec<LayerLabelFit> = layers
        .iter()
        .enumerate()
        .filter_map(|(layer, &(l, rows))| match l {
            OverlayLayer::Scatter(sl) if sl.point_mark.labels.visible => Some((layer, sl.as_ref(), rows)),
            OverlayLayer::Bar(_) | OverlayLayer::Line(_) | OverlayLayer::Scatter(_) => None,
        })
        .map(|(layer, sl, rows)| {
            let style = crate::families::layers::LayerLabelStyle::new(
                &sl.point_mark.labels,
                sl.label_is_house,
                rows,
                board_style,
            )?;
            let at_cat: Vec<_> = ::bind::rows::valued_rows(rows.iter(), &sl.y)
                .into_iter()
                .filter_map(|(row, val)| Some((row, cat_domain.iter().position(|cat| *cat == row_str(row, cat_field))? as f64, val)))
                .collect();
            let printed = style.printed(sl.color.as_deref(), &at_cat);
            let items = at_cat
                .iter()
                .zip(printed)
                .filter(|(_, printed)| *printed)
                .map(|(&(row, _, val), _)| {
                    let caption = style.caption(row, val, None).map_err(|e| format!("bar: {e}"))?;
                    Ok(LayerLabelFitItem {
                        val,
                        width: style.width(fonts, &caption.text)?,
                        cat: row_str(row, cat_field),
                        spot: caption.spot,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(LayerLabelFit { style, items, layer })
        })
        .collect::<Result<Vec<_>, String>>()?;
    if facet.is_none() {
        warn_floor_above_own_cap(r, n_categories, derived);
    }
    // The category floor `h` was grown to, against the height an ancestor authored.
    if let Some(authored) = authored_height {
        let distinct = n_categories;
        let min_height = derived;
        if distinct > 0 && min_height > authored {
            diagnostic::warn(Diagnostic::new(
                &codes::WARN_LAYOUT_MIN_EXCEEDS_HEIGHT,
                [
                    ("authored_height", json!(authored)),
                    ("chart_id", json!(chart_id)),
                    ("min_height", json!(min_height)),
                    ("n_categories", json!(distinct)),
                ],
            ));
        }
    }
    // An endpoint-label rail needs a stacked bar, which never splits its columns, so
    // a railed bar's bands are one series wide and never under the floor.
    let series = if split_columns { layout_domain.len() } else { 1 };
    band_too_narrow(chart_id, h, distinct_values(r.whole_rows.as_deref().unwrap_or(rows), cat_field), series).into_iter().for_each(diagnostic::warn);

    // ── Support-table column block (`attach_support_table_columns`) ────────
    let block: Option<ColumnBlock> = match support_table {
        None => None,
        Some(cfg) => {
            let style = r
                .effective_support_table_style
                .as_ref()
                .ok_or("bar: support_table present but effective_support_table_style absent")?;
            let band = BandScale::new(cat_domain.clone(), 0.0, h, band_pi, band_po);
            let centers: Vec<f64> = cat_domain
                .iter()
                .map(|c| band.position(c).map(|y| y + band.bandwidth() / 2.0))
                .collect::<Option<_>>()
                .ok_or("bar: a category has no band")?;
            // Column series: a stacked bar's segments share one band, so a
            // per_series entry gets a column per series, in stack order.
            let series_order: Vec<String> = match (has_per_series, is_stacked) {
                (false, _) => Vec::new(),
                (true, true) => series_order.clone(),
                (true, false) => color_domain.clone(),
            };
            // A per_series column paints its series' companion ink while
            // `font.color` is `auto`; an explicit color paints every cell.
            let series_ink: Option<Vec<String>> = if has_per_series {
                r.support_table_series_ink
                    .ok_or("bar: a per_series column needs resolved.support_table_series_ink")?
                    .then(|| {
                        series_order
                            .iter()
                            .map(|s| {
                                if is_stacked {
                                    crate::common::series_ink(
                                        s,
                                        &palette_domain,
                                        &r.series_palette,
                                        &r.style.series_label.dark_companion_palette,
                                        &r.style.series_label.pin_companions,
                                        category_scale,
                                        r.patterns.ladder_ink(),
                                    )
                                } else {
                                    let companions = board_style
                                        .and_then(|b| b.dark_companion_palette.as_deref())
                                        .ok_or_else(|| {
                                            "bar: board_style.dark_companion_palette absent (sent with a per_series column)".to_string()
                                        })?;
                                    crate::common::alphabetical_companion_ink(s, &series_order, companions)
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?
            } else {
                None
            };
            // A grouped bar's per_series entry puts every series' cell on its
            // own sub-band of the category band (the `yOffset` scale); a color
            // 1:1 with the category carries no offset and the cells share the
            // band center.
            let sub_offsets: Option<Vec<f64>> = (has_per_series && !is_stacked)
                .then(|| support_table::sub_band_center_offsets(band.bandwidth(), series_order.len(), one_to_one));
            let mut built = support_table_columns::build_block(
                cfg,
                rows,
                cat_field,
                &cat_domain,
                &centers,
                fonts,
                style,
                board_style
                    .and_then(|b| b.numeral_family.as_deref())
                    .ok_or("bar: board_style.numeral_family (style.fonts.numeral) is missing")?,
                Side::parse(&style.position)?,
                ax_y.labels.padding.ok_or("bar: axis_y.labels.padding absent (theme required)")?,
                color_field,
                &series_order,
                series_ink.as_deref(),
                sub_offsets.as_deref(),
                r.strip_linked().then_some(&strip_links),
                r.style.mark.ribbons.visible(),
            )?;
            built.describe(&strip_cell_aria(&r, &cat_title_text, &cat_domain, None, color_field)?);
            if let Some(warning) = support_table_columns::warn_block_share(
                &r.id,
                built.footprint(),
                w,
                board_style
                    .and_then(|b| b.column_block_share_warn_ratio)
                    .ok_or("bar: board_style.column_block_share_warn_ratio absent (sent with a support_table)")?,
            ) {
                diagnostic::warn(warning);
            }
            Some(built)
        }
    };
    let pad_t = pad_t
        + r.effective_support_table_style.as_ref().filter(|_| block.is_some() && top_rail.is_none()).map_or(0.0, support_table::row_height);
    // A block on the side opposite the category axis is not absorbed by the label gutter: the
    // legend row's room excludes it before the fit, and the fit itself counts its ink.
    let far_footprint = block.as_ref().filter(|b| b.side != label_side).map_or(0.0, ColumnBlock::footprint);

    let val_limit = ax_y.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    // The label anchor's distance from the axis, and the anchor side.
    let cat_anchor = if names_above { "start" } else if cat_center { "middle" } else { anchor_at(own_side, cat_flip) };
    // A block on the label side widens the axis's own `labelPadding` by its
    // footprint, opening the room between the labels and the plot edge.
    let block_footprint = block.as_ref().filter(|b| b.side == label_side).map_or(0.0, ColumnBlock::footprint);
    gutter.block_footprint = block_footprint;
    // How far the category labels move off the plot so an outside value
    // label overhanging the plot's category edge keeps `VALUE_AXIS_BREATHING_ROOM`
    // from its own row's label; set by the ink closure on every pass, read
    // after the fit like `legend_xy`.
    let side_clear = Cell::new(0.0_f64);
    let cat_ws: HashMap<String, f64> = cat_domain
        .iter()
        .map(|c| Ok((c.clone(), if cat_labels_hidden { 0.0 } else { fonts.measure(&shown_cat(c)?, cat_family, cat_font_size)?.min(cat_limit) })))
        .collect::<Result<_, String>>()?;


    // Vega's parity overlap on the value labels (`labelSeparation` is the
    // theme's min_gap; production forwards none when unset, Vega's 0). The
    // fit closure records the visible mask on every pass; the legacy arms
    // draw every label.
    let val_separation = ax_y.labels.min_gap.unwrap_or(0.0);
    let val_visible: RefCell<Option<Vec<bool>>> = RefCell::new(None);
    // Production compiles one title BLOCK for both orientations
    // (`resolve/chart/bar.py` sets `subtitle_present` with no orientation
    // branch) and runs it through `apply_title_overflow_to_spec` against the
    // padded card — this arm's vconcat top rail included, since production
    // stamps the width on the concat ROOT and defers only the hconcat pane
    // basis (`vega_lite.py`'s `if "hconcat" not in vl`).
    let title = FrameTitle::new(
        r.title.as_deref(),
        r.subtitle.as_deref(),
        r.style.title_font.as_ref(),
        r.title_style.as_ref(),
        w - pad_l - pad_r,
        fonts,
    )?;
    title.warn_truncated(&r.id);
    // A side legend starts at the plot's top, below the title, and may reach the bottom inset.
    let title_stack = title.ink().map_or(0.0, |ti| ti.ink_h + ti.offset - ti.dy_quirk);
    let folded_label;
    let unfolded_entries = legend_entries_typed;
    let legend_entries_typed = match (legend_shown && facet.is_none())
        .then(|| fold_to_height(&unfolded_entries, numeric_legends.unlisted_line, &legend_title, &r.legend, fonts, h - pad_t - pad_b - title_stack))
        .transpose()?
        .flatten()
    {
        Some((kept, label)) => {
            folded_label = label;
            folded_entries(&unfolded_entries, kept, &folded_label)
        }
        None => unfolded_entries,
    };
    refuse_numeric_x_on_bands(&r)?;
    let annotation_days: Option<Vec<f64>> = cat_axis.dates(&cat_domain).day.into_iter().collect();
    // The chart's own ink past the plot, set by the fit's ink closure on every
    // pass; the last write is the drawn size's.
    let annotation_reach = Cell::new(::layout::plot::annotation::Reach::default());
    // The annotation maps at a plot origin and size: the categories run down
    // the plot, the measure across it.
    let annotation_ctx = |origin: (f64, f64), pw: f64, ph: f64| {
        use ::layout::plot::annotation::{AnnotationCtx, AxisMap, Orientation, PlotRect};
        // Layers beside a horizontal bar share its measure scale.
        let y = AxisMap::Linear { domain: (linear_domain_min, linear_domain_max), range: (0.0, pw) };
        let layer_y = vec![y.clone(); layers.len()];
        AnnotationCtx {
            annotations: &r.annotations,
            chart_id: &r.id,
            panel: facet.map(|f| f.panel_key),
            plot: PlotRect { x: origin.0, y: origin.1, w: pw, h: ph },
            reach: annotation_reach.get(),
            x: AxisMap::Band {
                domain: cat_domain.clone(),
                geometry: Band::new(cat_domain.len(), [0.0, ph], band_pi, band_po, 0.5, false),
                days: annotation_days.clone(),
                range: (0.0, ph),
            },
            y,
            layer_y,
            orientation: Orientation::Horizontal,
            fonts,
            canvas: r.canvas.as_str(),
            clip_id: format!("{}-ann{}", crate::contract::scoped_id(&r.id), facet.map_or(0, |f| f.panel_ordinal)),
            occupied: Vec::new(),
            tear: None,
        }
    };
    let cat_title_extra = crate::common::y_title_extra(&ax_x.title, &cat_title_paint);
    // A top or bottom legend row starts at the plot's left edge and runs to the card's right padding,
    // so its room is what the category gutter leaves, at the nominal plot height.
    let legend_span = facet.map_or_else(
        || view_w - pad_r - far_footprint - (pad_l + ax_off + gutter.at(h).1 + cat_title_extra),
        |f| f.legend_w - ::layout::plot::legend::OFFSET,
    );
    let legend_labels = limited_labels(&legend_entries_typed, numeric_legends.unlisted_line, &legend_title, &r.legend, fonts, legend_room(&r.legend, legend_span))?;
    let series_keys = crate::selected::series_keys(&legend_entries_typed, &bar_link_keys(r, &color_domain, &wide_labels));
    let legend_entries_typed = crate::selected::legend(&r.selection, r.legend_view.as_ref(), with_drawn_labels(&legend_entries_typed, &legend_labels), &series_keys);
    // The header row is one row tall and rides in the top padding; a block on
    // the far side of the plot widens the canvas by its ink in the view bounds.
    // The title wraps against the card's own padding.
    // Under the endpoint-label rail the chart pane's bounds reach up to the
    // header's ink, and the concat spaces the rail from those bounds.
    let rail_pane_overhang = {
        let header_top = match (&block, r.effective_support_table_style.as_ref()) {
            (Some(block), Some(style)) => {
                let mut b = vega_fit::Bounds::new(0.0, 0.0, 0.0, 0.0);
                block.ink(&mut b, style, 0.0, 1.0);
                -b.y1
            }
            _ => 0.0,
        };
        // A top legend sits inside the chart pane and lifts the pane's bounds.
        let legend_top_reach = match top_rail {
            Some(_) if (legend_shown && (!legend_entries_typed.is_empty() || numeric_legends.len() > 0)) || title_only_legend(legend_shown, &r.legend) => {
                let lg = vega_legend(&legend_entries_typed, false, &legend_title, &r.legend, fonts)?;
                let size = (lg.box_w, lg.box_h());
                let origin = legend_origin(&r.legend.position, (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), size);
                legend_fit_bounds(&r.legend.position, origin, size).map_or(0.0, |reach| -reach.y1)
            }
            _ => 0.0,
        };
        rules.map_or(0.0, |b| b.width).max(header_top).max(legend_top_reach)
    };
    let cat_axis_in_panel = facet.map_or(true, |f| f.cell_cat_axis);
    let val_axis_in_panel = facet.map_or(true, |f| f.independent_scale);
    // The thickness a bar draws at a band's bandwidth: the one law the draw path and the max thickness share.
    let plain_thickness = |bw: f64| band_thickness((bw * mark_band_width).min(bw), r.style.mark.size, r.style.mark.max_size);
    let overlap_fraction = (is_grouped && !is_stacked && !one_to_one)
        .then(|| grouped_overlap_fraction(r.style.overlap.as_ref(), leader))
        .transpose()?;
    // A grouped band's `(bar thickness, bar offset in its sub-band, sub-band step)` at the category band's bandwidth.
    let grouped_marks = |outer_bw: f64| {
        let sub_step = support_table::sub_band_step(outer_bw, layout_domain.len(), one_to_one);
        let (mark_h, sub_pad) = match overlap_fraction {
            None => {
                let h = band_thickness((sub_step * mark_band_width).min(sub_step), r.style.mark.size, r.style.mark.max_size);
                (h, (sub_step - h) / 2.0)
            }
            Some(f) => {
                let b = (1.0 + f).max(0.05);
                let h = band_thickness(b * sub_step, r.style.mark.size, r.style.mark.max_size);
                let centered = f > 0.0 || r.style.mark.size.is_some() || r.style.mark.max_size.is_some();
                (h, if centered { (sub_step - h) / 2.0 } else { (1.0 - b) / 2.0 * outer_bw })
            }
        };
        // Patterned bars on the chart's own ground close the gaps between them and share one ink edge.
        if overlap_fraction.is_some() && mark_h < sub_step && r.patterns.is_active() {
            let touching = touching_width(color_domain.len(), sub_step, mark_h);
            (touching, sub_pad, touching)
        } else {
            (mark_h, sub_pad, sub_step)
        }
    };
    // The plot height and card height before a max thickness: a legend aligns to the one, the card keeps the other.
    let natural_plot_h = Cell::new(0.0_f64);
    let natural_canvas_h = Cell::new(0.0_f64);
    let (plot_left, plot_top, plot_w, plot_h, vega_title_pos, vega_legend, canvas_w, canvas_h, cell_ink) = {
        // The lines each value label paints on, kept beside the widths the last call returned.
        let val_label_rows = std::cell::RefCell::new(Vec::<usize>::new());
        // The mirror's labels on the far edge, kept beside the primary's like their line counts.
        let ghost_label_ws = std::cell::RefCell::new(Vec::<f64>::new());
        let measure_labels = |ticks: &[f64], labels: &[String]| -> Result<Vec<f64>, String> {
            *val_label_rows.borrow_mut() = labels.iter().map(|l| crate::text::line_count(l)).collect();
            let measure = |l: &str| fonts.measure_shaped(l, val_family, val_font_size);
            let ws: Vec<f64> = labels.iter().filter(|_| !val_labels_hidden).map(|l| measure(l)).collect::<Result<_, _>>()?;
            if let Some(g) = ghost.as_ref().filter(|_| !val_labels_hidden) {
                *ghost_label_ws.borrow_mut() = g.widths(ticks, labels, &ws, measure)?;
            }
            Ok(ws)
        };
        let mut val_label_ws = measure_labels(&tick_values, &val_tick_labels)?;
        // Rotated left axis title: ink extends `round(0.21·fs)+round(0.8·fs)`
        // past its anchor at −(labelPadding + titlePadding); bottom title:
        // one text row (with its own baseline-rounding quirk) below
        // labels + titlePadding.
        let val_title_extra = crate::common::x_title_extra(&ax_y.title, &val_title_paint);
        let legend = ((legend_shown && (!legend_entries_typed.is_empty() || numeric_legends.len() > 0)) || title_only_legend(legend_shown, &r.legend))
            .then(|| {
                vega_legend(&legend_entries_typed, numeric_legends.unlisted_line, &legend_title, &r.legend, fonts)
                    .and_then(|lg| numeric_legends.stack_onto(lg, &r.legend, fonts, (w, h)))
            })
            .transpose()?;
        // The legend's origin in plot coordinates, set by the ink closure
        // on every pass; the last write is `fit_plot`'s final layout at the
        // negotiated size, which is the size the chart is drawn at.
        let legend_xy = Cell::new((0.0, 0.0));
        let ink = |tick_values: &[f64], val_label_ws: &[f64], pw: f64, ph: f64, b: &mut vega_fit::Bounds| {
                // The category band: the label gutter (flip-aligned or
                // end-anchored, see `cat_gutter`) and title, shifted out by the
                // axis offset past the plot edge the axis sits on. A facet's
                // shared one is the composer's `row_header`.
                let cat_reach = ax_off + gutter.at(ph).1 + cat_title_extra;
                let (band_x1, band_x2) = if cat_on_right { (pw, pw + cat_reach) } else { (-cat_reach, 0.0) };
                if cat_axis_in_panel {
                    b.union(&vega_fit::Bounds::new(band_x1, 0.0, band_x2, ph));
                    if cat_title_extra > 0.0 {
                        let x = if cat_on_right { band_x2 } else { band_x1 };
                        b.union(&vega_fit::Bounds::new(x, ph / 2.0 - cat_title_w / 2.0, x, ph / 2.0 + cat_title_w / 2.0));
                    }
                }
                // The first name hangs above the plot in the room every row leaves for its name.
                if names_above {
                    b.union(&vega_fit::Bounds::new(0.0, -name_room, pw, 0.0));
                }
                let (axes_x1, axes_x2) = (band_x1.min(0.0), band_x2.max(pw));
                // A mirror keeps the primary's parity verdict so both edges label the same ticks.
                let rows = val_label_rows.borrow();
                let edge_ink = |edge: crate::common::XEdge, ws: &[f64]| -> Vec<vega_fit::Bounds> {
                    tick_values
                        .iter()
                        .zip(ws.iter())
                        .zip(rows.iter())
                        .map(|((&tv, &lw), &lines)| {
                            let span = linear_domain_max - linear_domain_min;
                            let x = if span != 0.0 { pw * (tv - linear_domain_min) / span } else { 0.0 };
                            let align = match flush_edge(x, pw, flush_thr) {
                                Some(true) => "left",
                                Some(false) => "right",
                                None => "center",
                            };
                            vega_fit::text_ink_rows(x, edge.at(ph, val_pad), lw.min(val_limit), val_font_size, align, edge.baseline(), lines)
                        })
                        .collect()
                };
                let label_ink = edge_ink(val_edge, val_label_ws);
                let visible = vega_fit::parity_visible(&label_ink, val_separation);
                let ghost_ws = ghost_label_ws.borrow();
                let ghost_ink: Vec<vega_fit::Bounds> = if mirror_active { edge_ink(ghost_edge, &ghost_ws) } else { Vec::new() };
                let (mut val_y1, mut val_y2) = (0.0_f64, ph);
                for (ink, _) in label_ink.iter().chain(ghost_ink.iter()).zip(visible.iter().chain(visible.iter())).filter(|(_, &v)| v) {
                    if val_axis_in_panel {
                        b.union(ink);
                    }
                    val_y1 = val_y1.min(ink.y1);
                    val_y2 = val_y2.max(ink.y2);
                }
                val_visible.replace(Some(visible));
                if val_title_extra > 0.0 {
                    let (y1, y2) = match val_edge {
                        crate::common::XEdge::Bottom => {
                            val_y2 += val_title_extra;
                            (0.0, val_y2)
                        }
                        crate::common::XEdge::Top => {
                            val_y1 -= val_title_extra;
                            (val_y1, ph)
                        }
                    };
                    if val_axis_in_panel {
                        b.union(&vega_fit::Bounds::new(pw / 2.0 - val_title_w / 2.0, y1, pw / 2.0 + val_title_w / 2.0, y2));
                    }
                }
                // The bars' own rects, stroke-expanded (`boundStroke`, full
                // width): a bar ending on the domain max overhangs the plot's
                // right edge by its stroke, and a bar past an authored domain
                // by its whole overflow; the fit reserves both. Only the x
                // extent is unioned; a bar's y stays inside its band.
                let bar_ink = (drawn_stroke_w > 0.0 || ax_y.authored_continuous_domain().is_some() || torn.is_some()).then(|| {
                    let span = linear_domain_max - linear_domain_min;
                    let at = |v: f64| if span != 0.0 { pw * (v - linear_domain_min) / span } else { 0.0 };
                    let (lo, hi) = value_extent;
                    // A torn chart's bars end at the break; its caps and their labels fill the band beyond.
                    let hi = torn.as_ref().map_or(at(hi), |t| pw + t.band_len() + torn_label_room);
                    vega_fit::Bounds::spanning(at(lo), ph / 2.0, hi, ph / 2.0).expand(drawn_stroke_w)
                });
                // Annotation text clears the ink so far: axes, titles, marks.
                annotation_reach.set(::layout::plot::annotation::Reach::past(b, pw, ph));
                if let Some(ab) = ::layout::plot::annotation::bounds(&annotation_ctx((0.0, 0.0), pw, ph)) {
                    b.union(&ab);
                }
                if let Some(lg) = legend.as_ref().filter(|_| facet.is_none()) {
                    // `xBounds` is the plot rect ∪ the category band (this arm's
                    // only y axis, and its ghost) ∪ the bars that overhang it;
                    // `yBounds` the plot rect ∪ the bottom value axis. The
                    // rules are bare marks that reach neither: the far rule does
                    // not move a right legend.
                    let x_bounds = bar_ink
                        .as_ref()
                        .map_or((axes_x1, axes_x2), |bars| (axes_x1.min(bars.x1), axes_x2.max(bars.x2)));
                    let size = (lg.box_w, lg.box_h());
                    let x_bounds = (x_bounds.0, x_bounds.1.max(::layout::plot::annotation::text_x2(&annotation_ctx((0.0, 0.0), pw, ph))));
                    let origin = legend_origin(&r.legend.position, x_bounds, (val_y1.min(::layout::plot::annotation::text_y1(&annotation_ctx((0.0, 0.0), pw, ph))), val_y2), (pw, ph), size);
                    legend_xy.set(origin);
                    if let Some(reach) = legend_fit_bounds(&r.legend.position, origin, size) {
                        b.union(&reach);
                    }
                }
                let span = linear_domain_max - linear_domain_min;
                let at = |v: f64| if span != 0.0 { pw * (v - linear_domain_min) / span } else { 0.0 };
                if let Some(bars) = &bar_ink {
                    b.union(bars);
                }
                // A bar layer's marks reach wherever their values do, past the plot
                // when a stack outgrows the shared domain.
                for (((bl, _), marks), _) in bar_layers.iter().zip(&bar_layer_marks).zip(&bar_layer_clips).filter(|(_, &clipped)| !clipped) {
                    let stroke = bl.bar_mark.border.width.unwrap_or(0.0);
                    for m in marks {
                        let (lo, hi) = (at(m.from.min(m.to)), at(m.from.max(m.to)));
                        b.union(&vega_fit::Bounds::new(lo, ph / 2.0, hi, ph / 2.0).expand(stroke));
                    }
                }
                // A line or scatter layer's points on a date axis land on the plot's ends: each
                // symbol's bounds, stroke included, reach past them.
                for (layer, rows) in layers.iter().filter(|(l, _)| r.measure_type.as_deref() == Some("temporal") && l.axis_y().position.is_none()) {
                    let (point, stroked) = match layer {
                        OverlayLayer::Line(l) => (&l.point_mark, true),
                        OverlayLayer::Scatter(l) => (&l.point_mark, l.point_mark.filled == Some(false)),
                        OverlayLayer::Bar(_) => continue,
                    };
                    let reach = point.size.unwrap_or(0.0).sqrt() / 2.0 + if stroked { point.stroke_width } else { 0.0 };
                    for v in rows.iter().filter_map(|row| row_num(row, layer.y())) {
                        b.union(&vega_fit::Bounds::new(at(v) - reach, ph / 2.0, at(v) + reach, ph / 2.0));
                    }
                }
                // Zero rule — boundStroke expands by the FULL stroke width.
                // A zero-anchored negative floor moves the rule OFF the
                // plot's left edge (x=0 is then the domain floor, not
                // zero); the "-1m" tick's own ink already unions that
                // edge, so only a genuinely interior rule needs its own
                // bounds. The 100% rule, when drawn, is a stroke of its own at
                // its scale position (the far edge for a normalize stack).
                if let Some(rules) = rules {
                    let span = linear_domain_max - linear_domain_min;
                    for (on, datum) in [(rules.zero, 0.0), (rules.unity, 1.0)] {
                        if on {
                            let x = if span != 0.0 { pw * (datum - linear_domain_min) / span } else { 0.0 };
                            b.union(&vega_fit::Bounds::new(x, 0.0, x, ph).expand(rules.width));
                        }
                    }
                }
                for LayerLabelFit { style, items, .. } in &layer_caption_ink {
                    let band = BandScale::new(cat_domain.clone(), 0.0, ph, band_pi, band_po);
                    let linear = Continuous::linear([linear_domain_min, linear_domain_max], [0.0, pw]);
                    for LayerLabelFitItem { val, width, cat, spot } in items {
                        let Some(band_y) = band.position(cat) else { continue };
                        b.union(&style.ink(
                            linear.scale(*val).clamp(0.0, pw),
                            band_y + band.bandwidth() / 2.0,
                            *width,
                            spot,
                        ));
                    }
                }
                if !label_layers.is_empty() || bar_layer_labels.iter().any(Option::is_some) {
                    let band = BandScale::new(cat_domain.clone(), 0.0, ph, band_pi, band_po);
                    let linear = Continuous::linear([linear_domain_min, linear_domain_max], [0.0, pw]);
                    let center = horizontal_center(band.bandwidth());
                    let geom = LabelGeometry { band: &band, center: &center, linear: &linear };
                    for layer in label_layers.iter().chain(bar_layer_labels.iter().flatten()) {
                        layer.ink(&geom, b);
                    }
                    if cat_axis_in_panel && !cat_on_right && !names_above {
                        let clear = label_layers
                            .iter()
                            .chain(bar_layer_labels.iter().flatten())
                            .filter(|layer| !layer.total)
                            .flat_map(|layer| layer.site_inks(&geom))
                            .filter(|(_, ink)| ink.x1 < 0.0)
                            .map(|(site, ink)| {
                                let row_w = if cat_flip { cat_ws[&site.cat] } else if cat_center { cat_ws[&site.cat] / 2.0 } else { 0.0 };
                                category_clearance(-ink.x1, gutter.at(ph).0 + ax_off - row_w)
                            })
                            .fold(0.0_f64, f64::max);
                        side_clear.set(clear);
                        b.union(&vega_fit::Bounds::new(-(ax_off + gutter.at(ph).1 + clear + cat_title_extra), ph / 2.0, 0.0, ph / 2.0));
                    }
                }
                // Concat layout stacks the rail pane `spacing` above the
                // chart pane's BOUNDS (the zero rule's expansion is this
                // arm's only ink above the plot; annotation text is refused
                // there), and the rail text's own
                // overhang above its pane is what the title stacks on.
                if let Some(rail) = &top_rail {
                    b.union(&vega_fit::Bounds::new(
                        0.0,
                        -rail.reach(rail_pane_overhang),
                        0.0,
                        0.0,
                    ));
                }
        };
        // A support_table switches the spec to `autosize: pad`: the pane is the
        // spec size verbatim and the block's own ink joins the view bounds the
        // margins ceil around. A facet cell is the same `pad` layout: the plot
        // rect is the composer's `w`x`h` verbatim and ink overflows outward.
        // Everything else fits the outer card.
        let fit_at = |tick_values: &[f64], val_label_ws: &[f64], fit_h: f64| match (&block, r.effective_support_table_style.as_ref()) {
            _ if facet.is_some() => {
                vega_fit::pad_plot(w, fit_h, |pw, ph, b| ink(tick_values, val_label_ws, pw, ph, b), title.ink())
            }
            (Some(block), Some(style)) if top_rail.is_none() => vega_fit::pad_plot(
                w,
                fit_h,
                |pw, ph, b| {
                    ink(tick_values, val_label_ws, pw, ph, b);
                    block.ink(b, style, pw, 1.0);
                },
                title.ink(),
            ),
            (Some(block), Some(style)) => vega_fit::fit_plot_height(
                w,
                fit_h,
                (pad_l, pad_r, pad_t, pad_b),
                |pw, ph, b| {
                    ink(tick_values, val_label_ws, pw, ph, b);
                    block.ink(b, style, pw, ph / h);
                },
                title.ink(),
            ),
            _ => vega_fit::fit_passes(
                view_w,
                fit_h,
                (pad_l, pad_r, pad_t, pad_b),
                if top_rail.is_some() { 1 } else { vega_fit::AUTOSIZE_PADDING_PASSES },
                false,
                |pw, ph, b| ink(tick_values, val_label_ws, pw, ph, b),
                title.ink(),
            ),
        };
        // A max thickness re-runs the fit in a card shortened by what the cap frees, so every fit decision is taken at the capped extent.
        let cap_horizontal = r.style.max_thickness.as_ref().map(|cap| cap.horizontal).filter(|_| facet.is_none() && r.style.mark.max_size.is_none() && r.style.mark.size.is_none());
        // Names above fix the row, so the plot packs from the top like a capped one.
        let packed_rows = names_above.then(|| cat_domain.len() as f64 * NAME_ABOVE_ROW_PX - name_room);
        let capped_extent = |plot_h: f64, plot_w: f64| {
            if let Some(rows) = packed_rows {
                return plot_h.min(rows);
            }
            cap_horizontal.map_or(plot_h, |cap| {
                capped_category_extent(
                    plot_h,
                    |extent| {
                        let bw = BandScale::new(cat_domain.clone(), 0.0, extent, band_pi, band_po).bandwidth();
                        if is_grouped && !is_stacked { grouped_marks(bw).0 } else { plain_thickness(bw) }
                    },
                    cap.px(plot_w),
                )
            })
        };
        let fit = |tick_values: &[f64], val_label_ws: &[f64]| {
            let natural = fit_at(tick_values, val_label_ws, h);
            natural_plot_h.set(natural.plot_h);
            natural_canvas_h.set(pad_t + natural.top + natural.plot_h + natural.bottom + pad_b);
            let extent = capped_extent(natural.plot_h, natural.plot_w);
            if extent < natural.plot_h { fit_at(tick_values, val_label_ws, h - (natural.plot_h - extent)) } else { natural }
        };
        let mut m = fit(&tick_values, &val_label_ws);
        // An unbaked, uncounted value axis takes Vega-Lite's default
        // `tickCount`, `ceil(width/40)`, evaluated at the plot's final
        // width (`unbaked_rungs`). The fit re-runs on the new rungs so the
        // bottom band sees their labels; value-label ink is bottom-only, so
        // `plot_w` (and with it the count) is the same in both passes and
        // one re-fit is exact.
        if let Some(rungs) = unbaked_rungs(ax_y, normalize, false, linear_domain_min, linear_domain_max, m.plot_w) {
            if rungs != tick_values {
                tick_values = rungs;
                val_tick_labels = format_tick_labels(&tick_values, ax_y, normalize, "x", fonts)?;
                val_label_ws = measure_labels(&tick_values, &val_tick_labels)?;
                m = fit(&tick_values, &val_label_ws);
            }
        }
        if date_axis.is_some() && ax_y.ticks.count.is_none() {
            let refit = date_axis_at(vl_default_tick_count(m.plot_w))?.expect("a date axis stays one");
            if refit.ticks != tick_values {
                tick_values = refit.ticks.clone();
                val_tick_labels = refit.labels.clone();
                date_axis = Some(refit);
                val_label_ws = measure_labels(&tick_values, &val_tick_labels)?;
                m = fit(&tick_values, &val_label_ws);
            }
        }
        if m.plot_w <= 0.0 && top_rail.is_some() {
            // `_correct_concat_overshoot`: the rail concat's pane gives up the
            // width its ink overshoots the target by; none left is a bug signal.
            let mut probe = vega_fit::Bounds::new(0.0, 0.0, w, h);
            ink(&tick_values, &val_label_ws, w, h, &mut probe);
            let overshoot = pad_l + pad_r + (-probe.x1).ceil().max(0.0) + (probe.x2 - w).ceil().max(0.0);
            return Err(::layout::plot::rail::overshoot_error(w - overshoot, w + overshoot, w));
        }
        let stroked_layer_marks = layers.iter().any(|(l, _)| matches!(l, OverlayLayer::Line(_) | OverlayLayer::Scatter(_)));
        ::layout::plot::bars::collapsed_bars(true, (m.plot_w, m.plot_h), stroked_layer_marks, (chart_id, w), rows.len(), rows.iter().any(|row| row_num(row, val_field).is_some_and(|v| v != 0.0)))?;
        // The cell's own bounds in plot coordinates: what a facet grid lays rows out around.
        let mut cell_ink = vega_fit::Bounds::new(0.0, 0.0, m.plot_w, m.plot_h);
        ink(&tick_values, &val_label_ws, m.plot_w, m.plot_h, &mut cell_ink);
        let legend_pos = legend.map(|lg| {
            let (x, y) = legend_xy.get();
            (pad_l + m.left + x, pad_t + m.top + y, lg)
        });
        let canvas = if block.is_some() {
            (
                pad_l + m.left + m.plot_w + m.right + pad_r,
                natural_canvas_h.get(),
            )
        } else {
            (view_w, h)
        };
        (pad_l + m.left, pad_t + m.top, m.plot_w, m.plot_h, m.title_pos, legend_pos, canvas.0, canvas.1, cell_ink)
    };
    // The fit arms settle the plot height themselves; the block's cells were
    // centered on the nominal `h`.
    let block = block.map(|mut b| {
        b.rescale(plot_h / h);
        b
    });
    let plot_right = plot_left + plot_w;
    let plot_bottom = plot_top + plot_h;
    let linear = Continuous::linear([linear_domain_min, linear_domain_max], [0.0, plot_w]);
    if ::layout::labels_expr::view::active() {
        use ::layout::labels_expr::view::{register_axis, register_band, register_linear, AxisSpec, Orient, Span};
        register_linear("x", linear_domain_min, linear_domain_max, Span::Width);
        register_band("y", &cat_domain, band_pi, band_po, Span::HeightDown)?;
        if facet.is_none() && ax_y.labels.upright() {
            let orient = match val_edge {
                crate::common::XEdge::Bottom => Orient::Bottom,
                crate::common::XEdge::Top => Orient::Top,
            };
            let spec = AxisSpec { orient, offset: val_pad, shift: 0.0, align: None, baseline: None, angle: 0.0, flush: flush_thr, style: ax_y.labels.item_style()? };
            register_axis("x", spec);
        }
        if facet.is_none() && ax_x.labels.upright() {
            let orient = if cat_on_right { Orient::Right } else { Orient::Left };
            let align = ::layout::labels_expr::view::anchor(match cat_anchor {
                "start" => "left",
                "end" => "right",
                "middle" => "center",
                other => return Err(format!("bar: category axis anchor {other:?} has no label align").into()),
            })?;
            let spec = AxisSpec { orient, offset: gutter.at(plot_h).0, shift: -0.5, align: Some(align), baseline: None, angle: 0.0, flush: None, style: ax_x.labels.item_style()? };
            register_axis("y", spec);
        }
    }

    // Only a numeric ranged bar's value scale can exclude zero by design.
    let tear = crate::torn::ValueTear::of(
        ax_y.grid.torn_baseline.as_ref().filter(|_| ranged.as_ref().is_some_and(|rb| !rb.is_date())),
        linear_domain_min,
        linear_domain_max,
    );
    let corner_r = r.style.mark.border.radius.unwrap_or(0.0);
    let value_axis = HorizontalValueAxis {
        edge: val_edge,
        ticks: tick_values.clone(),
        labels: val_tick_labels.iter().filter(|_| !val_labels_hidden).cloned().collect(),
        shown: val_tick_labels.iter().filter(|_| !val_labels_hidden).map(|l| ax_y.labels.clip(l, fonts)).collect::<Result<_, _>>()?,
        visible: crate::torn::unlabeled(val_visible.take(), &tick_values, tear.as_ref().map(|t| t.edge)),
        domain: (linear_domain_min, linear_domain_max),
        flush_threshold: flush_thr,
        pad: val_pad,
        font_size: val_font_size,
        family: val_family.to_string(),
        limit: val_limit,
        color: ax_y.labels.font.color.as_deref().unwrap_or("#626366").to_string(),
        weight: ax_y.labels.font.weight_str(),
        style: ax_y.labels.font.style.clone(),
        title: val_title_paint.clone(),
        title_key: facet.is_none().then_some(crate::contract::LabelKey::Y),
        caption: match &date_axis {
            Some(axis) => date_value_caption(&val_title_paint, ax_y, axis.domain)?,
            None => value_axis_caption(&val_title_paint, &ax_y.title, ax_y, (linear_domain_min, linear_domain_max), normalize)?,
        },
        left_reach: 0.0,
        right_reach: 0.0,
    }
    .with_reach(plot_w, fonts)?;
    // Hidden value labels hide the mirror's too.
    let mirror_axis = match ghost.as_ref().filter(|_| !val_labels_hidden) {
        Some(g) => {
            let labels = g.texts(&value_axis.ticks, &value_axis.labels)?;
            let shown = labels.iter().map(|l| ax_y.labels.clip(l, fonts)).collect::<Result<_, _>>()?;
            Some(HorizontalValueAxis {
                edge: ghost_edge,
                labels,
                shown,
                title: String::new(),
                title_key: None,
                caption: value_axis.caption.untitled(),
                ..value_axis.clone()
            })
        }
        None => None,
    };
    let cat_caption = category_axis_caption(&cat_title_paint, ax_x, &cat_domain)?;

    // ── SVG emission ───────────────────────────────────────────────────────
    let frame = ChartFrame::new(canvas_w, canvas_h, (pad_l, pad_r, pad_t, pad_b), bg);
    // What precedes the plot group: the title, the legend and the rail.
    let mut head: Vec<Node> = title.nodes(vega_title_pos, (plot_left, plot_top));
    if head.is_empty() {
        head.extend(r.title.as_deref().map(|text| crate::common::plain_title_node(text, title_ref, pad_l, pad_t)));
    }

    let band = BandScale::new(cat_domain.clone(), 0.0, plot_h, band_pi, band_po);

    let swatch_stroke = r.style.mark.border.color.as_deref().unwrap_or("none");
    // A facet's one legend hangs on the composite (`LegendChrome`), so the
    // panel hands it over painted at its own origin instead of placing it.
    let mut floating: Vec<Node> = Vec::new();
    let mut floating_box: Option<scene::Bounds> = None;
    let mut facet_legend: Option<facet_compose::FacetLegend> = None;
    if let Some((lx, ly, lg)) = &vega_legend {
        if facet.is_some() {
            let mut nodes: Vec<scene::Node> = drawn_symbol_legend(&legend_entries_typed, lg, &r.legend, LegendSymbol::Square(swatch_stroke), 0.0, 0.0, stamp_legend_series, r.canvas.as_str()).into_iter().collect();
            nodes.extend(numeric_legends.nodes_after(lg, &r.legend, fonts, (plot_w, plot_h), (0.0, 0.0), r.canvas.as_str())?);
            facet_legend = Some(facet_compose::FacetLegend { nodes, box_w: lg.box_w, box_h: lg.box_h() });
        } else {
            let (dx, dy) = legend_slide(&r.id, &r.legend.position, lg, (plot_w, natural_plot_h.get()))?;
            let inset = crate::legend_view::Inset::below_titles(&head, pad_t, canvas_w - pad_r, canvas_h - pad_b);
            // A floating legend paints over the plot, so it follows the marks.
            let drawn = if r.legend.position.overlay { &mut floating } else { &mut head };
            if r.legend.position.overlay {
                floating_box = Some(scene::Bounds { x1: *lx + dx, y1: *ly + dy, x2: *lx + dx + lg.box_w, y2: *ly + dy + lg.box_h() });
            }
            drawn.extend(drawn_symbol_legend(&legend_entries_typed, lg, &r.legend, LegendSymbol::Square(swatch_stroke), *lx + dx, *ly + dy, stamp_legend_series, r.canvas.as_str()));
            drawn.extend(numeric_legends.nodes_after(lg, &r.legend, fonts, (plot_w, plot_h), (*lx + dx, *ly + dy), r.canvas.as_str())?);
            drawn.extend(crate::legend_view::legend_clear(lg, &legend_entries_typed, &r.legend, (*lx + dx, *ly + dy), inset, fonts)?);
        }
    }

    // Rail: one label per series, centered on that series' segment within the
    // TOP category row (cat_domain's first entry — the row nearest the rail).
    if show_rail {
        if let Some(top_cat) = cat_domain.first() {
            let sl = &r.style.series_label;
            let rail = top_rail.as_ref().expect("a drawn rail has its pane");
            // The pane sits `spacing` below the rail's bottom edge, its own
            // top ink (the zero rule, the header) between them.
            let rail_y = rail.baseline(plot_top, rail_pane_overhang);
            let mut rail_labels: Vec<Node> = Vec::new();
            for series in &series_order {
                let key = (top_cat.clone(), series.clone());
                if data_map.get(&key).is_none_or(|&raw_val| raw_val <= 0.0) {
                    continue;
                }
                let span = spans[&key];
                let seg_start = linear.scale(span.start);
                let seg_end = linear.scale(span.end);
                let seg_mid = plot_left + ::layout::plot::top_rail::segment_mid(seg_start, seg_end);
                // Companion ink occupies the fill's palette slot — the
                // board slot when bound, else the local palette_domain
                // position the segment fills use.
                let rcolor = crate::common::series_ink(
                    series,
                    &palette_domain,
                    &r.series_palette,
                    &sl.dark_companion_palette,
                    &sl.pin_companions,
                    category_scale,
                    r.patterns.ladder_ink(),
                )?;
                let rail_label_attrs = match color_field.filter(|_| tooltip_labels) {
                    Some(field) => crate::contract::series_label_attrs(field, &series_text(series))?,
                    None => Attrs::new(),
                };
                let label_attrs = Attrs::new().set("text-anchor", "middle").vega("font-family", sl.font_family.as_str()).num("font-size", sl.font_size).set("font-weight", sl.font_weight.as_str()).set("font-style", sl.font_style.as_str()).set(::layout::contract::SERIES_KEY, series.as_str()).set("fill", rcolor.as_str()).extend(rail_label_attrs);
                let label_attrs = crate::legend_view::direct_label(r.legend_view.as_ref(), label_attrs, series);
                rail_labels.push(Node::text(Role::Label, (seg_mid, rail_y), label_attrs, series_text(series).as_str()));
            }
            if tooltip_labels {
                head.push(::layout::contract::mark_group("text", "concat_0_marks", rail_labels)?);
            } else {
                head.extend(rail_labels);
            }
        }
    }

    let mut plot: Vec<Node> = Vec::new();
    let clips = crate::families::layers::PlotClips::new(&r.id);

    // Gridlines: vertical lines at value ticks. The grid axis group carries
    // Vega's +0.5 crispness translate in both coordinates.
    let grid = &ax_y.grid;
    if grid.visible.unwrap_or(false) {
        let gc = crate::common::required_ink(grid.color.as_deref(), "bar", "grid.color")?;
        let gw = grid.width.unwrap_or(1.0);
        let gd = 0.5;
        let mut lines: Vec<Node> = Vec::new();
        for &tv in &tick_values {
            if tear.as_ref().is_some_and(|t| t.edge == tv) || torn.as_ref().is_some_and(|t| t.break_value == tv) {
                continue;
            }
            // Vega's tickRound (default true) snaps the grid rule's scale
            // position to a whole pixel inside the axis group's crisp
            // translate; the label keeps its exact position (`bar_review`
            // ref: labels 201.5/283.89/366.27/448.66/531.05, grid
            // 201.5/283.5/366.5/448.5/531.5 = floor(label) + 0.5).
            let pos = linear.scale(tv);
            let x = pos.round() + gd;
            // A rung on the domain max snaps OUTWARD by up to `1 −
            // frac(plot_w)`, and Vega draws it there (probe: plot 331.6,
            // grid 0/83/166/249/332) — the same whole-pixel allowance the
            // vertical arm's clip carries.
            if x < -0.5 || x > plot_w + 1.0 {
                continue;
            }
            lines.push(crate::dash::line(Role::Grid, (x, gd), (x, plot_h + gd), grid.faded_stroke(gc, gw)));
        }
        plot.push(::layout::contract::grid_group(lines));
    }
    if let Some(t) = &tear {
        // The category gridlines' ink, a rung quieter than the value rung it replaces.
        let gc = crate::common::required_ink(ax_x.grid.color.as_deref(), "bar", "axis_x.grid.color")?;
        plot.push(crate::torn::torn_node(&t.cubics(linear.scale(t.edge), plot_w, plot_h), true, gc, ax_x.grid.width.unwrap_or(1.0)));
    }

    // Category gridlines end at the break; the torn bars and their caps tear along one wave.
    let mut torn_caps = Caps::on(Vec::new());
    if let Some(t) = &torn {
        if ax_x.grid.visible.unwrap_or(false) {
            let xc = crate::common::required_ink(ax_x.grid.color.as_deref(), "bar", "axis_x.grid.color")?;
            let tops: Vec<f64> = cat_domain.iter().filter_map(|cat| band.position(cat)).collect();
            let boundaries = Torn::band_boundaries(&tops, band.bandwidth(), plot_h);
            let attrs = ax_x.grid.faded_stroke(xc, ax_x.grid.width.unwrap_or(1.0));
            plot.push(::layout::contract::grid_group(t.category_grid(&linear, &boundaries, linear.scale(0.0), &attrs)));
        }
        torn_caps = Caps::on(t.tear(&linear, plot_h, plot_w, band.bandwidth()));
    }

    // The rail sits a fixed distance above the plot and reserves no room for annotation text.
    let annotations = annotation_ctx((0.0, 0.0), plot_w, plot_h);
    if top_rail.is_some() {
        ::layout::plot::annotation::refuse_margin_ink(&annotations, ::layout::plot::annotation::Reserved::default())?;
    }
    let under_annotations = plot.len();
    plot.extend(::layout::plot::annotation::nodes(&annotations, ::layout::plot::annotation::Plane::Background)?);

    // Structured-tooltip content for the paint loop below (see the module
    // doc above `tooltip_header_text`); `tooltip_labels`/`order_domain`/
    // `stamp_legend_series` are computed earlier, ahead of the legend.
    let hover_title = crate::common::measure_title(val_field, crate::common::hover_label(r.y_label.as_deref()), &r.wide_measures, &r.field_labels)?;
    let value_title = hover_title.as_str();
    let tooltip_fmt = &r.style.tooltip_format;
    // The tooltip's group-total footer and `normalize`'s division read the
    // same per-category sum (`category_totals_all`, computed with the spans).
    let has_negative = rows.iter().any(|row| row_num(row, val_field).is_some_and(|v| v < 0.0));

    // What the bar loops below add to each row's label: its description and
    // inherited fill.
    let mut label_decors = LabelDecors::new();
    // The bar layers a ranged bar splits into (`direction_layers`): the zero
    // rule and the value labels number after them.
    let mut bar_layers_painted = 1usize;
    let mut hover_band = if names_above { Some(HoverBand::rows(NAME_ABOVE_ROW_PX)) } else { hover_band_for(&r, rows, facet.is_some()) };
    // `(label, x, y, stroke)` of each datum the mirror's ghost rule layer carries.
    let ghosts_on = mirror_active;
    let mut ghost_points: Vec<(Option<String>, f64, f64, String, Option<String>)> = Vec::new();
    let ghost_ink = if ghosts_on {
        ax_y.labels.font.color.clone().ok_or("bar: axis_y.labels.font.color absent (theme required)")?
    } else {
        String::new()
    };

    // Bars
    let bars_from = plot.len();
    // Where each category's bar starts on the plot, for a name that sits above it.
    let mut bar_left_of: HashMap<String, f64> = HashMap::new();
    let ribbon_labels = r
        .style
        .mark
        .ribbons
        .labeled()
        .then(|| -> Result<RibbonLabelCtx, String> {
            let ml = r.style.mark.labels.as_ref().ok_or("bar: style.mark.labels absent (ribbon labels use its font)")?;
            Ok(RibbonLabelCtx { rows, cat_field, val_field, color_field, font: super::labels::label_font(ml, board_style)?, fonts })
        })
        .transpose()?;
    let ribbons_by_category = color_field.is_some_and(|cf| facet.map_or_else(|| color_1to1_with_cat(rows, cat_field, cf), |f| f.color_one_to_one));
    let mut ribbons = RibbonDraft::new(&r.style.mark.ribbons, is_grouped && !is_stacked && !ribbons_by_category, ribbons_by_category, ribbon_labels)?;
    if is_stacked {
        let bw = band.bandwidth();
        let mark_h = plain_thickness(bw);
        r.patterns.fit_tiles(mark_h);
        let bar_pad = if names_above { bw - mark_h } else { (bw - mark_h) / 2.0 };

        for cat in &cat_domain {
            let Some(band_y) = band.position(cat) else { continue };
            let bar_y = band_y + bar_pad;
            let total = if normalize {
                let Some(&t) = category_totals_all.get(cat) else { continue };
                t
            } else {
                0.0 // unused when !normalize
            };
            let outers = outer_segments(&stack_paint_order, cat, &data_map);
            for series in layered_by_sign(&stack_paint_order, cat, &data_map) {
                let key = (cat.clone(), series.clone());
                // A row Vega has no datum for draws nothing.
                let Some(&raw_val) = data_map.get(&key) else { continue };
                let span = spans[&key];
                let aria = {
                    let total_row =
                        if has_negative || center { None } else { Some(stack_group_total(&category_totals_all, cat)?) };
                    bar_datum_aria(
                        tooltip_labels, cat, Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format, Some(series_text(base_series(series)).as_str()),
                        order_domain.as_deref().map(|d| crate::contract::tooltip_order_rank(d, base_series(series))),
                        value_title, tooltip_fmt, raw_val,
                        (normalize && !has_negative).then_some(raw_val / total), total_row, extras.of(&key)?, None,
                    )?
                };
                // A zero row still draws its (zero-width) bar and keeps its
                // label, at the stack as it stands (`y0 == y1 == the running
                // sum`).
                if let Some(band) = hover_band.as_mut() {
                    band.push(cat, series, aria.as_deref(), hrefs.get(&key).map(String::as_str), bar_y, mark_h, Some(raw_val));
                }
                let patch = r.patch_of(rows, &datum_of, &key)?;
                let x1 = linear.scale(span.start);
                let x2 = linear.scale(span.end);
                let (seg_start, seg_end) = if x1 <= x2 { (x1, x2) } else { (x2, x1) };
                bar_left_of.entry(cat.clone()).and_modify(|left| *left = left.min(seg_start)).or_insert(seg_start);
                let seg_w = seg_end - seg_start;
                let paint = crate::common::series_color(base_series(series), &palette_domain, &r.series_palette, category_scale, &r.patterns)?;
                if ghosts_on {
                    ghost_points.push((aria.clone(), x2, bar_y + mark_h / 2.0, paint.color().to_string(), hrefs.get(&key).cloned()));
                }
                let mark = paint.for_mark(seg_w.min(mark_h), stroke_color, stroke_w);
                label_decors.insert(key.clone(), LabelDecor { aria: aria.clone(), fill: None, color: patch.label_color.clone(), weight: patch.label_weight.clone(), on: patch.label_on(&mark), rect: Some(crate::vega_fit::Bounds::new(seg_start, bar_y, seg_start + seg_w, bar_y + mark_h)), paint_only: false });
                // Corner radius flips with sign (Vega's mixed-sign layer
                // split — see `bar_passes`'s doc comment and the vertical
                // arm's mirrored `Rounded::Negative`): a positive segment rounds
                // its right (far) end, a negative one its left.
                let outer = if raw_val < 0.0 { outers.1 } else { outers.0 } == Some(series);
                let (edge, edge_w) = mark.seam(::layout::pattern::STACK_EDGE_W);
                ribbons.record(&key, (seg_start, bar_y, seg_w, mark_h), aria.as_deref(), Some(series_text(base_series(series)).trim().to_string()), || {
                    crate::common::series_color(base_series(series), &palette_domain, &r.series_palette, category_scale, &::layout::pattern::PatternPlan::default()).map(::layout::pattern::Paint::into_color)
                })?;
                let segment_r = if outer { corner_r } else { 0.0 };
                let (ax, ay) = mark.anchor(linear.scale(0.0), bar_y + mark_h / 2.0);
                let nodes = anchored((ax, ay), bar_passes(base_mark(&datum_of, &key), true, seg_start - ax, bar_y - ay, seg_w, mark_h, patch.fill(&mark.fill), patch.ink(mark.ink.as_deref()), patch.opacity(r.style.mark.opacity), patch.stroke(edge), patch.stroke_w(edge_w), segment_r,
                    far_end(raw_val), false, None, aria.as_deref(), anchor_of(&key))?);
                plot.extend(match &torn {
                    Some(t) => t.segment(&mut torn_caps, Seg { span: (span.start, span.end), along: (bar_y, bar_y + mark_h), paint: (patch.fill(&mark.fill), patch.stroke(edge), patch.stroke_w(edge_w), patch.opacity(r.style.mark.opacity)), role: base_mark(&datum_of, &key), aria: aria.as_deref() }, &linear, nodes),
                    None => nodes,
                });
            }
        }
    } else if is_grouped {
        let outer_bw = band.bandwidth();
        // 1:1 color: one full-band bar per category (`one_to_one`) at the
        // theme's band_width. Otherwise the sub-band mark takes production's
        // overlap fraction: `height: {band: 1 + f}` (a gap or touching),
        // which Vega-Lite offsets by `(1 − band)/2` of the CATEGORY scale's
        // bandwidth — not the sub-step's — or, for a positive overlap, a
        // `(1 + f) × bandwidth('yOffset')` size centered on the sub-band.
        let sub_step = support_table::sub_band_step(outer_bw, layout_domain.len(), one_to_one);
        let (mark_h, sub_pad) = if one_to_one {
            let h = band_thickness((sub_step * mark_band_width).min(sub_step), r.style.mark.size, r.style.mark.max_size);
            (h, (sub_step - h) / 2.0)
        } else {
            let f = grouped_overlap_fraction(r.style.overlap.as_ref(), leader)?;
            let b = (1.0 + f).max(0.05);
            let h = band_thickness(b * sub_step, r.style.mark.size, r.style.mark.max_size);
            let centered = f > 0.0 || r.style.mark.size.is_some() || r.style.mark.max_size.is_some();
            (h, if centered { (sub_step - h) / 2.0 } else { (1.0 - b) / 2.0 * outer_bw })
        };
        // Patterned bars on the chart's own ground close the gaps between them and share one ink edge.
        let (mark_h, sub_step) = if !one_to_one && mark_h < sub_step && r.patterns.is_active() {
            let touching = touching_width(color_domain.len(), sub_step, mark_h);
            (touching, touching)
        } else {
            (mark_h, sub_step)
        };
        r.patterns.fit_tiles(mark_h);

        // Bars span the zero rule to their value, whichever side of it that
        // is; a mixed-sign measure paints its `>= 0` sub-layer and then its
        // `< 0` one (`sign_layers`).
        let (painted, layers) = painted_grouped.as_ref().expect("a grouped bar's painted series come with its spans");
        bar_layers_painted = *layers;
        for (si, series, cat) in painted {
            let paint = crate::common::series_color(base_series(series), &color_domain, &r.series_palette, category_scale, &r.patterns)?;
            let fill = paint.color().to_string();
            let Some(band_y) = band.position(cat) else { continue };
            let sub_start = ::layout::plot::bar_labels::sub_band_start(band_y, sub_step, *si, !one_to_one);
            let bar_y = sub_start + sub_pad;
            let key = (cat.clone(), series.clone());
            let Some(&val) = data_map.get(&key) else { continue };
            let start = ranged.as_ref().map(|rb| rb.starts.get(&key).copied());
            let (bar_x, bar_w, ends) = match (start, spans.get(&key)) {
                (Some(None), _) => continue,
                (Some(Some(start)), _) => ranged_extent(|v| linear.scale(v), val, Some(start)),
                // A row stacked over its cell's earlier ones spans from where they end.
                (None, Some(span)) if is_tier(series) => ranged_extent(|v| linear.scale(v), span.end, Some(span.start)),
                (None, _) => ranged_extent(|v| linear.scale(v), val, None),
            };
            let order = order_domain.as_deref().map(|d| crate::contract::tooltip_order_rank(d, base_series(series)));
            let plain = || {
                bar_datum_aria(
                    tooltip_labels, cat, Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format, Some(series_text(base_series(series)).as_str()), order,
                    value_title, tooltip_fmt, val, None, None, extras.of(&key)?, None,
                )
            };
            let aria = match (&ranged, start) {
                (Some(rb), Some(Some(start))) => rb.aria(
                    tooltip_labels, cat, &cat_axis, tooltip_tu, x_is_standard_date, grain_header_format, Some(series_text(base_series(series)).as_str()), order,
                    (value_title, tooltip_fmt), (start, val), plain,
                )?,
                _ => plain()?,
            };
            let patch = r.patch_of(rows, &datum_of, &key)?;
            if let Some(band) = hover_band.as_mut() {
                band.push(cat, series, aria.as_deref(), hrefs.get(&key).map(String::as_str), bar_y, mark_h, Some(val));
            }
            if ghosts_on {
                ghost_points.push((aria.clone(), linear.scale(val).clamp(0.0, plot_w), bar_y + mark_h / 2.0, fill.clone(), hrefs.get(&key).cloned()));
            }
            let mark = paint.for_mark(bar_w.min(mark_h), stroke_color, stroke_w);
            label_decors.insert(key.clone(), LabelDecor { aria: aria.clone(), fill: patch.label_fill(Some(fill.clone())), color: patch.label_color.clone(), weight: patch.label_weight.clone(), on: patch.label_on(&mark), rect: Some(crate::vega_fit::Bounds::new(bar_x, bar_y, bar_x + bar_w, bar_y + mark_h)), paint_only: false });
            let (edge, edge_w) = mark.seam(::layout::pattern::STACK_EDGE_W);
            ribbons.record(&key, (bar_x, bar_y, bar_w, mark_h), aria.as_deref(), Some(series_text(base_series(series)).trim().to_string()), || {
                crate::common::series_color(base_series(series), &color_domain, &r.series_palette, category_scale, &::layout::pattern::PatternPlan::default()).map(::layout::pattern::Paint::into_color)
            })?;
            let (ax, ay) = mark.anchor(linear.scale(0.0), bar_y + mark_h / 2.0);
            let nodes = anchored((ax, ay), bar_passes(base_mark(&datum_of, &key), true, bar_x - ax, bar_y - ay, bar_w, mark_h, patch.fill(&mark.fill), patch.ink(mark.ink.as_deref()), patch.opacity(r.style.mark.opacity), patch.stroke(edge), patch.stroke_w(edge_w), corner_r, ends, true, None, aria.as_deref(), anchor_of(&key))?);
            plot.extend(match &torn {
                Some(t) => {
                    let span = spans.get(&key).map_or((0.0, val), |span| (span.start, span.end));
                    t.segment(&mut torn_caps, Seg { span, along: (bar_y, bar_y + mark_h), paint: (patch.fill(&mark.fill), patch.stroke(edge), patch.stroke_w(edge_w), patch.opacity(r.style.mark.opacity)), role: base_mark(&datum_of, &key), aria: aria.as_deref() }, &linear, nodes)
                }
                None => nodes,
            });
        }
    } else {
        let bw = band.bandwidth();
        let mark_h = plain_thickness(bw);
        r.patterns.fit_tiles(mark_h);
        let bar_pad = if names_above { bw - mark_h } else { (bw - mark_h) / 2.0 };
        // Zero-anchored measure axis: bars split by sign at the zero rule's
        // own x, not a hardcoded local origin — a negative floor moves the
        // zero rule off the plot's left edge (see `value_domain_and_ticks`).
        let zero_x = linear.scale(0.0);
        // A ranged bar's rises and falls split into layers of their own on a
        // numeric axis; a date span has no sign (`bar_span_signs` reads only
        // numeric cells), so a gantt stays one layer that rounds both ends.
        let numeric_span = date_axis.is_none();
        let painted: Vec<&String> = match &ranged {
            Some(rb) if numeric_span => {
                let rises = |cat: &&String| {
                    let key = ((*cat).clone(), String::new());
                    rb.starts.get(&key).zip(data_map.get(&key)).is_some_and(|(start, end)| end >= start)
                };
                let (ordered, layers) = direction_layers(cat_domain.iter().collect(), rises, r.style.mark.border.radius);
                bar_layers_painted = layers;
                ordered
            }
            _ => cat_domain.iter().collect(),
        };
        let single_depth = tier_depth.get("").copied().unwrap_or(0);
        for (cat, key) in painted.into_iter().flat_map(|cat| (0..=single_depth).map(move |tier| (cat, (cat.clone(), tier_name("", tier))))) {
            let Some(band_y) = band.position(cat) else { continue };
            let bar_y = band_y + bar_pad;
            // A category with no row (a synthesized calendar bucket) has no datum.
            let Some(&val) = data_map.get(&key) else { continue };
            let val_x = linear.scale(val);
            let start = ranged.as_ref().and_then(|rb| rb.starts.get(&key).copied());
            let (bar_x, bar_w, ends) = match start {
                _ if spans.contains_key(&key) => {
                    let span = &spans[&key];
                    let (x, w, _) = ranged_extent(|v| linear.scale(v), span.end, Some(span.start));
                    (x, w, far_end(val))
                }
                None if val_x >= zero_x => (zero_x, val_x - zero_x, Rounded::Positive),
                None => (val_x, zero_x - val_x, Rounded::Negative),
                // Vega swaps a rect's `x`/`x2` into order (`adjustSpatial`,
                // `vega.js:35708-35740`); both ends round, but a numeric fall
                // keeps its left pair only (`bar_corner_props`).
                Some(start) => {
                    let start_x = linear.scale(start);
                    let ends = if numeric_span && val < start { Rounded::Fall } else { Rounded::Both };
                    (val_x.min(start_x), (val_x - start_x).abs(), ends)
                }
            };
            bar_left_of.entry(cat.clone()).and_modify(|left| *left = left.min(bar_x)).or_insert(bar_x);
            let plain = || {
                bar_datum_aria(
                    tooltip_labels, cat, Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format, (!layers.is_empty()).then_some(base_legend_label.as_str()), None, value_title, tooltip_fmt, val, None, None, extras.of(&key)?, None,
                )
            };
            let aria = match (&ranged, start, &span_block) {
                (Some(_), Some(_), Some(block)) => {
                    let datum = rows.iter().find(|row| row_str(row, cat_field) == *cat).expect("a ranged bar has its row");
                    Some(block.label(
                        &crate::contract::tooltip_header_text(cat, cat_axis.date(cat), tooltip_tu, x_is_standard_date, grain_header_format)?,
                        layer_series.get(cat).map(String::as_str),
                        datum,
                        tooltip_fmt,
                    )?)
                }
                (Some(rb), Some(start), None) => {
                    rb.aria(tooltip_labels, cat, &cat_axis, tooltip_tu, x_is_standard_date, grain_header_format, None, None, (value_title, tooltip_fmt), (start, val), plain)?
                }
                _ => plain()?,
            };
            let patch = r.patch_of(rows, &datum_of, &key)?;
            if let Some(band) = hover_band.as_mut() {
                band.push(cat, "", aria.as_deref(), hrefs.get(&key).map(String::as_str), bar_y, mark_h, Some(val));
            }
            if ghosts_on {
                ghost_points.push((aria.clone(), val_x, bar_y + mark_h / 2.0, ghost_ink.clone(), hrefs.get(&key).cloned()));
            }
            ribbons.record(&key, (bar_x, bar_y, bar_w, mark_h), aria.as_deref(), None, || Ok(r.style.single_series_fill.clone()))?;
            let mark = r.single_series_paint(rows, &cat_domain, cat)?.for_mark(bar_w.min(mark_h), stroke_color, stroke_w);
            label_decors.insert(key.clone(), LabelDecor { aria: aria.clone(), fill: None, color: patch.label_color.clone(), weight: patch.label_weight.clone(), on: patch.label_on(&mark), rect: Some(crate::vega_fit::Bounds::new(bar_x, bar_y, bar_x + bar_w, bar_y + mark_h)), paint_only: ranged.is_none() });
            let (ax, ay) = mark.anchor(linear.scale(0.0), bar_y + mark_h / 2.0);
            let nodes = anchored((ax, ay), bar_passes(base_mark(&datum_of, &key), true, bar_x - ax, bar_y - ay, bar_w, mark_h, patch.fill(&mark.fill), patch.ink(mark.ink.as_deref()), patch.opacity(r.style.mark.opacity), patch.stroke(&mark.stroke), patch.stroke_w(mark.stroke_w), corner_r,
                ends, true, None, aria.as_deref(), anchor_of(&key))?);
            plot.extend(match &torn {
                Some(t) => {
                    let span = spans.get(&key).map_or((0.0, val), |span| (span.start, span.end));
                    t.segment(&mut torn_caps, Seg { span, along: (bar_y, bar_y + mark_h), paint: (patch.fill(&mark.fill), patch.stroke(&mark.stroke), patch.stroke_w(mark.stroke_w), patch.opacity(r.style.mark.opacity)), role: base_mark(&datum_of, &key), aria: aria.as_deref() }, &linear, nodes)
                }
                None => nodes,
            });
        }
    }
    let ribbon_label_group = ribbons.paint(&mut plot, bars_from, true, &cat_domain, &r.canvas)?;
    let knocked = crate::knockout::knock_out(
        plot.split_off(bars_from),
        &r.canvas,
        &format!("ko{}", facet.map_or(0, |f| f.panel_ordinal)),
        &crate::contract::scoped_id(&r.id),
        (0.0, 0.0, plot_w, plot_h),
    );
    if let Some(band) = hover_band.as_ref().filter(|band| band.under_bars()) {
        plot.push(band.node(false, &linear, plot_w, r.link_open)?);
    }
    plot.extend(knocked.marks);
    plot.extend(ribbon_label_group);
    plot.splice(under_annotations..under_annotations, knocked.undercoat);
    if let Some(t) = &torn {
        plot.extend(super::torn_outlier::caps(t, torn_caps, &linear, &r, board_style, fonts)?);
    }

    // Layers paint on the base's own band scale and shared value scale in
    // authored order after the base (`layer_1_marks`, `layer_2_marks`, ...): a
    // bar layer at its own `bar_mark` (band width, border, corner radius), a
    // scatter point at its value's x on the row's band center.
    let mut bar_layer_index = 0;
    for (position, ((layer, layer_rows), claim)) in layers.iter().zip(&claims).enumerate() {
        match layer {
            OverlayLayer::Bar(bl) => {
                let (labels, marks) = (&bar_layer_labels[bar_layer_index], &bar_layer_marks[bar_layer_index]);
                bar_layer_index += 1;
                let layer_name = axis_title_text(&bl.y, bl.label.as_deref(), &r.field_labels)?;
                let color_promoted = bl
                    .color
                    .as_deref()
                    .is_some_and(|cf| layer_color_promoted(layer_rows, cf));
                let own_aria = bl
                    .y_start
                    .as_deref()
                    .map(|start| RangedLayerAria::new(bl, start, layer_rows, &r.field_labels, date_axis.is_some()))
                    .transpose()?;
                let describe = |row: &serde_json::Map<String, Value>, val: f64| {
                    if let Some(block) = &span_block {
                        let cat = row_str(row, bl.x.as_deref().unwrap_or(cat_field));
                        let header = crate::contract::tooltip_header_text(&cat, cat_axis.date(&cat), tooltip_tu, x_is_standard_date, grain_header_format)?;
                        let series = layer_series.get(&cat).map(String::as_str);
                        let label = if bl.y_start.is_some() {
                            block.layer_bar_label(&header, series, row, tooltip_fmt)
                        } else {
                            block.label(&header, series, row, tooltip_fmt)
                        };
                        return label.map(Some);
                    }
                    if let Some(own) = own_aria.as_ref().filter(|_| tooltip_labels) {
                        let cat = row_str(row, bl.x.as_deref().unwrap_or(cat_field));
                        let header = crate::contract::tooltip_header_text(&cat, cat_axis.date(&cat), tooltip_tu, x_is_standard_date, grain_header_format)?;
                        return own.label(bl, &header, row, bl.axis_y.tooltip_format_or(tooltip_fmt)).map(Some);
                    }
                    let color_value = bl.color.as_deref().filter(|_| color_promoted).map(|cf| layer_color_text(row, cf));
                    let series = layer_series_text(&layer_name, color_value.as_deref());
                    bar_datum_aria(
                        tooltip_labels, &row_str(row, bl.x.as_deref().unwrap_or(cat_field)), Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format,
                        Some(series.as_str()), None, layer_name.as_str(), bl.axis_y.tooltip_format_or(tooltip_fmt), val, None,
                        None, &[], None,
                    )
                };
                let bw = band.bandwidth();
                let mark_h = (bw * bl.bar_mark.band_width).min(bw);
                let bar_pad = (bw - mark_h) / 2.0;
                let layer_clip = layer_clips[position];
                let bl_corner_r = if layer_clip { 0.0 } else { bl.bar_mark.border.radius.unwrap_or(0.0) };
                let bl_stroke_color = bl.bar_mark.border.color.as_deref().unwrap_or("none");
                let bl_stroke_w = bl.bar_mark.border.width.unwrap_or(0.0);
                let mut layer_bars: Vec<Node> = Vec::new();
                for m in marks {
                    let Some(band_y) = band.position(&m.cat) else { continue };
                    let fill = match &claim.fill {
                        Some(fill) => fill.clone(),
                        None => match bl.color.as_deref() {
                            Some(cf) => claim.row_color(&layer_scale, cf, m.row),
                            None => layer_scale.color_of_value(m.series.as_deref()).to_string(),
                        },
                    };
                    let (x1, x2) = (linear.scale(m.from), linear.scale(m.to));
                    let aria = describe(m.row, m.value)?;
                    let layer_href = crate::families::layers::layer_link(link.as_ref(), (bl.query_name.as_deref(), r.query_name.as_deref())).map(|link| link.href(m.row)).transpose()?;
                    layer_bars.extend(bar_passes(
                        layer_mark(1 + position, bl, m.row, m.datum), true, x1.min(x2), band_y + bar_pad, (x2 - x1).abs(), mark_h, &fill, None, bl.bar_mark.opacity, bl_stroke_color,
                        bl_stroke_w, bl_corner_r, if layer_clip { Rounded::Fall } else if bl.y_start.is_none() { far_end(m.value) } else if m.to >= m.from { Rounded::Both } else { Rounded::Fall }, true, None, aria.as_deref(),
                        r.link_open.anchor(layer_href.as_deref()),
                    )?);
                }
                let knocked = crate::knockout::knock_out(
                    layer_bars,
                    &r.canvas,
                    &format!("ko{}-layer{position}", facet.map_or(0, |f| f.panel_ordinal)),
                    &crate::contract::scoped_id(&r.id),
                    (0.0, 0.0, plot_w, plot_h),
                );
                plot.splice(under_annotations..under_annotations, clipped_if(layer_clip, &clips, (plot_w, plot_h), knocked.undercoat));
                plot.extend(clipped_if(layer_clip, &clips, (plot_w, plot_h), knocked.marks));
                if let (Some(ml), Some(label_layer)) = (bl.bar_mark.labels.as_ref(), labels) {
                    let center = horizontal_center(band.bandwidth());
                    let geom = LabelGeometry { band: &band, center: &center, linear: &linear };
                    label_layer.warn_if_crowded(&r.id, Some(position), &geom, None);
                    let points = label_layer.points(&geom, &LabelDecors::new(), &crate::selected::Selection::default(), |site| {
                        Ok(tooltip_labels.then(|| {
                            crate::contract::native_label(&[
                                (bl.x.as_deref().unwrap_or(cat_title_text.as_str()), site.cat.clone()),
                                (layer_name.as_str(), site.value.to_string()),
                            ])
                        }))
                    })?;
                    let under = ::layout::plot::annotation::DataMark::plot_marks(&plot);
                    plot.extend(mark_labels(ml, true, false, true, &points, 0, board_style, fonts, 0.0, 0.0, r.canvas.as_str(), &under, &::layout::plot::placement::strikes(&plot, r.canvas.as_str())?, &mut LayerCaptions::default(), r.link_open)?);
                }
            }
            OverlayLayer::Scatter(sl) => {
                let size = sl.size();
                let layer_name = axis_title_text(&sl.y, sl.label.as_deref(), &r.field_labels)?;
                let color_promoted = sl.color.as_deref().is_some_and(|cf| layer_color_promoted(layer_rows, cf));
                let encoded = |row: &serde_json::Map<String, Value>| {
                    claim.row_color(&layer_scale, sl.color.as_deref().expect("an encoded layer groups by color"), row)
                };
                let under = ::layout::plot::annotation::DataMark::plot_marks(&plot);
                plot.extend(crate::families::layers::scatter_layer_marks(sl,
                    layer_rows,
                    size,
                    1 + position,
                    true,
                    |row| band.position(&row_str(row, sl.x.as_deref().unwrap_or(cat_field))).map(|by| by + band.bandwidth() / 2.0),
                    None,
                    |val| crate::families::layers::clamp_unless_clipped(linear.scale(val), plot_w, layer_clips[position]),
                    |row, val| {
                        let Some(block) = &span_block else {
                            if ranged.is_some() {
                                return Ok(None);
                            }
                            let color_value = sl.color.as_deref().filter(|_| color_promoted).map(|cf| layer_color_text(row, cf));
                            let series = layer_series_text(&layer_name, color_value.as_deref());
                            return bar_datum_aria(
                                tooltip_labels, &row_str(row, sl.x.as_deref().unwrap_or(cat_field)), Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format, Some(series.as_str()), None,
                                layer_name.as_str(), sl.axis_y.tooltip_format_or(tooltip_fmt), val, None, None, &[], None,
                            );
                        };
                        let cat = row_str(row, sl.x.as_deref().unwrap_or(cat_field));
                        let header = crate::contract::tooltip_header_text(&cat, cat_axis.date(&cat), tooltip_tu, x_is_standard_date, grain_header_format)?;
                        block.label(&header, layer_series.get(&cat).map(String::as_str), row, tooltip_fmt).map(Some)
                    },
                    match &claim.fill {
                        Some(fill) => PointColor::Claimed(fill),
                        None => PointColor::Encoded(&encoded),
                    },
                    r.canvas.as_str(),
                    board_style,
                    |_, _| Ok(None),
crate::families::layers::layer_link(link.as_ref(), (sl.query_name.as_deref(), r.query_name.as_deref())), layer_clips[position].then_some(((plot_w, plot_h), &clips)),
crate::families::layers::LabelCrowd { chart_id: &r.id, layer: position, fonts }, &under)
                .map_err(|e| format!("bar: {e}"))?);
            }
            OverlayLayer::Line(l) => {
                let layer_name = claim.label.as_str();
                let band = BandScale::new(cat_domain.clone(), 0.0, plot_h, band_pi, band_po);
                let layer_link = crate::families::layers::layer_link(link.as_ref(), (l.query_name.as_deref(), r.query_name.as_deref()));
                let under = ::layout::plot::annotation::DataMark::plot_marks(&plot);
                let paint = |rows: &[serde_json::Map<String, Value>],
                             fill: &str,
                             color_value: Option<&str>|
                 -> Result<Vec<Node>, String> {
                    let series = layer_series_text(layer_name, color_value);
                    crate::families::layers::line_layer_marks(
                        1 + position,
                        l,
                        rows,
                        |row| band.position(&row_str(row, l.x.as_deref().unwrap_or(cat_field))).map(|by| by + band.bandwidth() / 2.0),
                        None,
                        |val| crate::families::layers::clamp_unless_clipped(linear.scale(val), plot_w, layer_clips[position]),
                        &AreaFrame { free_y: &|val| linear.scale(val), plot: (plot_w, plot_h), clip: layer_clips[position], domain: ax_y.authored_continuous_domain().map(|_| (linear_domain_min, linear_domain_max)), clips: &clips },
                        true,
                        fill,
                        r.canvas.as_str(),
                        |row, val| {
                            bar_datum_aria(
                                tooltip_labels, &row_str(row, l.x.as_deref().unwrap_or(cat_field)), Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format, Some(series.as_str()), None,
                                layer_name, l.axis_y.tooltip_format_or(tooltip_fmt), val, None, None, &[], None,
                            )
                        },
                        board_style,
                        |_, _| Ok(None),
                        None,
                        layer_link,
                        crate::families::layers::LabelCrowd { chart_id: &r.id, layer: position, fonts },
                        &under,
        None,
                    )
                    .map_err(|e| format!("bar: {e}"))
                };
                match l.color.as_deref() {
                    Some(cf) => {
                        let promoted = layer_color_promoted(layer_rows, cf);
                        for (value, rows_for_value) in layer_color_groups(layer_rows, cf) {
                            let text = value.clone().unwrap_or_else(|| ::bind::layers::NULL_COLOR_TEXT.to_string());
                            let color = claim.group_color(&layer_scale, cf, value.as_deref(), &rows_for_value);
                            plot.extend(paint(&rows_for_value, &color, Some(text.as_str()).filter(|_| promoted))?);
                        }
                    }
                    None => plot.extend(paint(layer_rows, claim.fill.as_deref().expect("a colorless line layer claimed its fill"), None)?),
                }
            }
        }
    }

    // Zero line, painted OVER the bars: production compiles it as its own
    // layer AFTER the bar layer (`layer[0] = {mark: bar}`, `layer[1] =
    // {mark: rule, x.datum: 0}`), so Vega's rule covers the bars' white
    // stroke instead of sitting under it. Same gates as the margin ink
    // above: hidden grid OR a hidden threshold suppresses it entirely
    // (see `zero_w_for`) — a normalize stack's 0%/100% rules are not
    // exempted from `grid.visible`.
    // Layers painted so far: the bars, then the zero rule when one is.
    let mut painted_layers = bar_layers_painted;
    if let Some(band) = hover_band.as_ref().filter(|band| !band.under_bars()) {
        plot.push(band.node(false, &linear, plot_w, r.link_open)?);
    }
    if let Some(zl) = &grid.threshold {
        if let Some(rules) = rules {
            let zc = zl.stroke();
            let zw = zl.width.unwrap_or(2.0);
            let rule_x = |on: bool, datum: f64| on.then(|| linear.scale(datum));
            let (zero_x, unity_x) = (rule_x(rules.zero, 0.0), rule_x(rules.unity, 1.0));
            // The 100% rule is a layer of its own.
            let rule_xs: Vec<f64> = [zero_x, unity_x].into_iter().flatten().collect();
            painted_layers += rule_xs.len();
            plot.extend(baseline_rule_layers(bar_layers_painted, &rule_xs, |x, aria| {
                Node::line(Role::Rule, (x, 0.0), (x, plot_h), Attrs::new().set("stroke", zc).num("stroke-width", zw).extend(aria))
            })?);
        }
    }

    if !ghost_points.is_empty() {
        let rules: Vec<crate::contract::GhostRule> = ghost_points
            .iter()
            .map(|(aria, x, y, stroke, href)| crate::contract::GhostRule { aria: aria.as_deref(), x: *x, y: *y, stroke, anchor: r.link_open.anchor(href.as_deref()) })
            .collect();
        plot.push(crate::contract::ghost_layer(&rules, crate::contract::GhostRun::ToLeftEdge)?);
    }

    let mut tail: Vec<Node> = Vec::new();

    // Authored bar value labels, then the stack-total label: one text layer
    // each, after the layers already painted (`painted_layers`).
    let center = horizontal_center(band.bandwidth());
    let geom = LabelGeometry { band: &band, center: &center, linear: &linear };
    let under = ::layout::plot::annotation::DataMark::plot_marks(&plot);
    for layer in &label_layers {
        layer.warn_if_crowded(&r.id, None, &geom, None);
        let points = layer.points(&geom, &label_decors, &r.selection, |site| {
            bar_datum_aria(
                tooltip_labels, &site.cat, Some(&cat_axis), tooltip_tu, x_is_standard_date, grain_header_format, None, None, value_title,
                tooltip_fmt, site.value, None, None, &[], None,
            )
        })?;
        tail.extend(mark_labels(&layer.spec.ml, true, layer.stacked, !layer.total, &points, painted_layers, board_style,
            fonts, plot_left, plot_top, r.canvas.as_str(), &under, &::layout::plot::placement::strikes(&plot, r.canvas.as_str())?, &mut LayerCaptions::default(), r.link_open)?);
        if !layer.total {
            painted_layers += 1;
        }
    }

    if let Some(legend) = floating_box {
        ::layout::plot::bar_labels::clear_of_floating_legend(&mut tail, legend, true, plot_bottom, r.canvas.as_str(), (&under, (plot_left, plot_top))).map_err(|e| e.to_string())?;
    }

    if let (Some(block), Some(style)) = (&block, r.effective_support_table_style.as_ref()) {
        tail.extend(block.nodes(style, plot_w, plot_h, plot_left, plot_top, &crate::families::table::numeral_paint_family(&block.numeral_family), &crate::href::linker(r.strip_linked().then_some(r.link_open)))?);
    }

    // Over the value labels; the plot origin is offset into the page frame.
    let mut occupied = ::layout::plot::annotation::DataMark::plot_marks(&plot);
    occupied.extend(::layout::plot::annotation::DataMark::labels_in(&tail, (plot_left, plot_top)));
    let annotations = ::layout::plot::annotation::AnnotationCtx { occupied, ..annotation_ctx((plot_left, plot_top), plot_w, plot_h) };
    // Built where the data marks are known, painted right after the x axis so a rule on the plot edge covers its ticks.
    let foreground_annotations = ::layout::plot::annotation::nodes(&annotations, ::layout::plot::annotation::Plane::Foreground)?;
    let (corner_x, corner_y) = crate::families::legend::overlay_corner_shift(&r.legend.position, (plot_w, plot_h), floating_box.map_or((0.0, 0.0), |b| (b.x2 - b.x1, b.y2 - b.y1)), || annotations.occupied.clone());

    // Category labels (left axis). Vega-fit path draws them the way the
    // compiled axis does: flip-aligned (anchor start at −labelPadding, the
    // whole gutter shifted by the axis offset) with the middle-baseline
    // shift Vega rounds (`round(0.30·fs)`). A facet's shared axis is the
    // composer's `row_header`, or a last-column `row_footer` copy: the panel
    // reports (or paints) the labels instead.
    let cat_color = ax_x.labels.font.color.as_deref().unwrap_or("#626366");
    let cat_weight = ax_x.labels.font.weight_str();
    let cat_fills = r.axis_label_rules().category_fills(&cat_domain, rows)?;
    let cat_attrs = |anchor: &str, cat: &str| {
        Attrs::new()
            .set("text-anchor", anchor)
            .vega("font-family", cat_family)
            .num("font-size", cat_font_size).quick_some("font-style", ax_x.labels.font.style.as_deref())
            .set("font-weight", cat_weight.as_str())
            .set("fill", cat_fills.get(cat).map_or(cat_color, String::as_str))
    };
    let two_lines_fit = gutter.holds_two(plot_h);
    // A name wider than the gutter wraps onto a second line when the row holds two, and only that
    // line is cut; a cut name keeps its full text on hover. A wrapped block centers its ink (line
    // one's cap top to the last baseline) on the band; a single line keeps Vega's `middle` shift.
    let cat_paint = |cat: &str, shown: &str, center_y: f64| -> Result<CatLabel, String> {
        let cut_lines = cat_lines(shown, two_lines_fit)?;
        let full = Some(shown).filter(|full| cut_lines.join(" ") != *full).map(str::to_string);
        let lines: Vec<String> = cut_lines.iter().flat_map(|line| line.split(measure::LINE_SEP)).map(str::to_string).collect();
        let y = if lines.len() == 1 {
            center_y + measure::baseline_shift("middle", cat_font_size)
        } else {
            center_y + CAP_HEIGHT_EM * cat_font_size / 2.0 - cat_line_height * (lines.len() - 1) as f64 / 2.0
        };
        Ok(CatLabel { cat: cat.to_string(), y, lines, full })
    };
    let cat_node = |x: f64, anchor: &str, label: &CatLabel| {
        crate::text::lines_label_node(
            Role::Axis,
            (x, label.y),
            cat_attrs(anchor, &label.cat),
            &label.lines,
            label.full.as_deref(),
            x,
            cat_line_height,
        )
    };
    let (cat_label_pad, cat_gutter) = (gutter.at(plot_h).0 + side_clear.get(), gutter.at(plot_h).1 + side_clear.get());
    let cat_edge_x = if cat_on_right { plot_right + ax_off } else { plot_left - ax_off };
    let cat_side = if cat_on_right { 1.0 } else { -1.0 };
    // Vega lists the x axis before the y axis.
    if val_axis_in_panel {
        let edge_y = |edge: crate::common::XEdge| match edge {
            crate::common::XEdge::Bottom => plot_bottom,
            crate::common::XEdge::Top => plot_top,
        };
        tail.extend(value_axis.nodes(ax_y, plot_left, plot_w, edge_y(val_edge))?);
        if let Some(mirror) = &mirror_axis {
            tail.extend(mirror.nodes(ax_y, plot_left, plot_w, edge_y(ghost_edge))?);
        }
    }
    tail.extend(foreground_annotations);
    let mut cat_items: Vec<Node> = Vec::new();
    let mut cat_labels: Vec<CatLabel> = Vec::new();
    for cat in &cat_domain {
        let Some(band_y) = band.position(cat) else { continue };
        let center_y = plot_top + band_y + band.bandwidth() / 2.0;
        // Axis groups carry Vega's +0.5 crispness translate; the band
        // axis label's encoded y bakes the −0.5 back out, so only x
        // shifts (bc0 scenegraph, flip model: label abs x = plot_left
        // − 52.974, baseline y = band center + 3 exactly).
        let mut label_x = cat_edge_x + cat_side * cat_label_pad + 0.5;
        // B6 — Vega's labelLimit: draw lines the gutter above
        // (`cat_w = max_cat_w.min(cat_limit)`) reserved, so a drawn
        // line never overhangs its own gutter.
        let label = if names_above {
            // One line over its bar, as wide as the plot: a longer name is cut and keeps its full text on hover.
            let shown = shown_cat(cat)?;
            // A category with no painted bar names itself at the plot's start.
            let bar_left = bar_left_of.get(cat).map_or(0.0, |left| left.clamp(0.0, plot_w));
            label_x += bar_left;
            let cut = crate::common::truncate_label(&shown, plot_w - bar_left, cat_family, cat_font_size, fonts, false).map_err(|e| format!("bar: {e}"))?;
            let y = plot_top + band_y + band.bandwidth() - plain_thickness(band.bandwidth()) - NAME_ABOVE_BASELINE_GAP_PX;
            CatLabel { cat: cat.clone(), y, full: Some(shown).filter(|full| *full != cut), lines: vec![cut] }
        } else {
            cat_paint(cat, &shown_cat(cat)?, center_y).map_err(|e| format!("bar: {e}"))?
        };
        if cat_axis_in_panel && !cat_labels_hidden {
            cat_items.push(cat_node(label_x, cat_anchor, &label));
        }
        cat_labels.push(label);
    }

    // Axis titles.
    if cat_axis_in_panel {
        cat_items.extend(crate::common::axis_title_rotated(
            &cat_title_paint,
            &ax_x.title,
            cat_edge_x + cat_side * cat_gutter,
            plot_top + plot_h / 2.0,
            cat_side,
            facet.is_none().then_some(crate::contract::LabelKey::X),
        ));
        tail.extend(crate::contract::axis_group(
            crate::contract::AxisChannel::Y,
            &cat_caption,
            (cat_edge_x + 0.5, plot_top),
            cat_items,
        )?);
    }
    // A facet's axis copy, on `axis_x.position`'s side. The composer's `row_header` holds a
    // left one; the last column of each row paints a right one at `row_footer`'s anchor,
    // `ceil(cell x2)`.
    let primary_copy = EdgeCopy { dx: cat_side * cat_label_pad + 0.5, anchor: cat_anchor, reach: ax_off + cat_gutter + cat_title_extra };
    let (left_copy, right_copy) = if cat_on_right { (None, Some(primary_copy)) } else { (Some(primary_copy), None) };
    let right_edge = facet.map(|f| &f.right_edge);
    if let (Some(copy), Some(edge)) = (&right_copy, right_edge.filter(|e| e.paint && !cat_axis_in_panel)) {
        let edge_x = plot_left + plot_w + edge.overhang + ax_off;
        let mut edge_items: Vec<Node> = cat_labels.iter().filter(|_| !cat_labels_hidden).map(|label| cat_node(edge_x + copy.dx, copy.anchor, label)).collect();
        if cat_on_right {
            edge_items.extend(crate::common::axis_title_rotated(&cat_title_paint, &ax_x.title, edge_x + cat_gutter, plot_top + plot_h / 2.0, 1.0, None));
        }
        tail.extend(crate::contract::axis_group(crate::contract::AxisChannel::Y, &cat_caption, (edge_x + 0.5, plot_top), edge_items)?);
    }
    let row_header_labels = if cat_axis_in_panel {
        Vec::new()
    } else {
        cat_labels.iter().filter(|_| !cat_labels_hidden).map(|label| (label.y, label.lines.join(&measure::LINE_SEP.to_string()))).collect()
    };


    let plot_group = |children: Vec<Node>| Node::group(Role::Chrome, Attrs::new(), children).translate(plot_left, plot_top);
    // A faceted panel leaves its tiles to the composite, which defines them once.
    if let Some(defs) = r.patterns.finish(facet.is_none())? {
        head.insert(0, defs);
    }
    let cuts = facet.map(|_| crate::families::facet_compose::PanelInk::new(&head, &plot_group, &plot, &tail, None));
    let svg: Node = {
        let mut body = head;
        body.push(plot_group(plot));
        body.extend(tail);
        body.extend(floating.into_iter().map(|node| if (corner_x, corner_y) == (0.0, 0.0) { node } else { node.translate(corner_x, corner_y) }));
        frame.svg(body)
    };
    let mut ink = vega_fit::Bounds::new(
        plot_left + cell_ink.x1,
        plot_top + cell_ink.y1,
        plot_left + cell_ink.x2,
        plot_top + cell_ink.y2,
    );
    // The right-edge copy reaches `reach` past the anchor `ceil(x2)`; a rows-only
    // facet folds it into its cell, a wider grid reserves it once.
    let right_reach = if cat_axis_in_panel { 0.0 } else { right_copy.as_ref().map_or(0.0, |c| right_edge.map_or(0.0, |e| e.overhang) + c.reach) };
    if right_edge.is_some_and(|e| e.fold) {
        ink.union(&vega_fit::Bounds::new(plot_left, plot_top, plot_left + plot_w + right_reach, plot_top + plot_h));
    }
    let ghost_caption = ::layout::facet::compose::GhostCaption::of(&cat_caption)?;
    let facet_panel = cuts.map(|cuts| HorizontalFacetPanel {
        // Under `pad` the panel's own margins are the canvas offsets, so `plot_left`/`plot_top` are `m.left`/`m.top`.
        geometry: PanelGeometry {
            content: cuts.content,
            ink,
            axis_w_overhang: plot_left + right_reach,
            left_mark_overhang: plot_left,
            plot_top,
            raw_right_reach: (cell_ink.x2 - plot_w).max(0.0),
            widest_val_tick_label_width: 0.0,
            val_gutter: 0.0,
            val_tick_size: 0.0,
            val_label_ys: row_header_labels.iter().map(|&(y, _)| y).collect(),
            val_ticks: row_header_labels,
            val_tick_marks: Vec::new(),
            ghost_labels: Vec::new(),
            mirror_style: Some(GhostStyle {
                caption: ghost_caption,
                val_font_size: cat_font_size,
                val_weight: cat_weight,
                val_style: ax_x.labels.font.style.clone(),
                val_color: cat_color.to_string(),
                val_family: cat_family.to_string(),
            }),
            axis: facet_compose::PanelXAxis::Value(value_axis),
            top_axis_overhang: 0.0,
            value_title_w: 0.0,
            legend: facet_legend,
            value_axis: None,
        },
        row_axis: left_copy.map(|copy| RowAxisPlacement {
            reserve: copy.reach,
            label_x: -ax_off + copy.dx,
            label_anchor: copy.anchor,
            titled: !cat_on_right,
            title_x: 0.5 - (ax_off + cat_gutter),
        }),
    });
    let drawn = Drawn {
        svg,
        canvas: Rect { x: 0.0, y: 0.0, width: canvas_w, height: canvas_h },
        data_box: Rect { x: plot_left, y: plot_top, width: plot_w, height: plot_h },
        title_pos: vega_title_pos,
    };
    Ok((drawn, facet_panel))
}
