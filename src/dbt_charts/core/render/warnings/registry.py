"""Warning detector registry.

DETECTORS is an explicit list of detector modules. Each module must expose:
  detect(ctx: WarningContext) -> list[Diagnostic]

Detector tasks append to DETECTORS as they land. Registered detectors run
sequentially; per-detector exceptions are isolated so a single bad detector
cannot abort the render pipeline.

Every detector is either GEOMETRY-dependent or DATA-dependent — pick a side
when you add one, and add it to the matching list below rather than a third
place:

  GEOMETRY-dependent: reads ``ctx.geometry_warnings`` or another WarningContext field
    a render-at-a-real-width pass populates (``table_overflows``,
    ``authored_chart_heights``). A chart that never
    laid out (an inactive tab, a collapsed `details:` section) has none of
    these, which keeps the detector silent for such a chart.
    ``renderer.py``'s ``_collect_render_warnings`` only renders a chart with a
    real layout width, so no per-detector width check is needed here.

  DATA-dependent: reads only ``ctx.chart_results`` / ``ctx.layer_results``
    (the queries' actual rows) and/or resolved chart config off
    ``ctx.board_spec``. The query executed and the result is what it is
    regardless of whether anything got painted — these must run for every
    chart whose query ran, on-screen or not. Both result maps are therefore
    built unconditionally in ``renderer.py``.
"""

from __future__ import annotations

import logging
from types import ModuleType

import dbt_charts.core.render.warnings.annotation_note_moved as annotation_note_moved
import dbt_charts.core.render.warnings.annotation_nothing_drawn as annotation_nothing_drawn
import dbt_charts.core.render.warnings.annotation_rule_labels_numbered as annotation_rule_labels_numbered
import dbt_charts.core.render.warnings.area_unstacked_reads_as_stacked as area_unstacked_reads_as_stacked
import dbt_charts.core.render.warnings.axis_label_collision as axis_label_collision
import dbt_charts.core.render.warnings.axis_position_not_applied as axis_position_not_applied
import dbt_charts.core.render.warnings.axis_title_truncated as axis_title_truncated
import dbt_charts.core.render.warnings.bar_band_width_too_narrow as bar_band_width_too_narrow
import dbt_charts.core.render.warnings.bar_category_ticks as bar_category_ticks
import dbt_charts.core.render.warnings.bar_centered_no_baseline as bar_centered_no_baseline
import dbt_charts.core.render.warnings.bar_grouped_series_coincide as bar_grouped_series_coincide
import dbt_charts.core.render.warnings.callout_text_truncated as callout_text_truncated
import dbt_charts.core.render.warnings.category_color_pin_unseen as category_color_pin_unseen
import dbt_charts.core.render.warnings.chart_height_below_category_floor as chart_height_below_category_floor
import dbt_charts.core.render.warnings.chart_title_truncated as chart_title_truncated
import dbt_charts.core.render.warnings.direct_overlay_collides as direct_overlay_collides
import dbt_charts.core.render.warnings.direct_overlay_x_unseen as direct_overlay_x_unseen
import dbt_charts.core.render.warnings.dual_axis_competing_scales as dual_axis_competing_scales
import dbt_charts.core.render.warnings.endpoint_label_gap_overflow as endpoint_label_gap_overflow
import dbt_charts.core.render.warnings.engine_relayed as engine_relayed
import dbt_charts.core.render.warnings.facet_panel_width_below_minimum as facet_panel_width_below_minimum
import dbt_charts.core.render.warnings.gradient_hinge_mismatch as gradient_hinge_mismatch
import dbt_charts.core.render.warnings.kpi_align_overflow as kpi_align_overflow
import dbt_charts.core.render.warnings.kpi_inline_fallback as kpi_inline_fallback
import dbt_charts.core.render.warnings.kpi_label_truncated as kpi_label_truncated
import dbt_charts.core.render.warnings.kpi_support_truncated as kpi_support_truncated
import dbt_charts.core.render.warnings.layer_data_outside_domain as layer_data_outside_domain
import dbt_charts.core.render.warnings.layer_x_domain_paint_order as layer_x_domain_paint_order
import dbt_charts.core.render.warnings.layered_chart_shared_y_axis_scale_mismatch as layered_chart_shared_y_axis_scale_mismatch
import dbt_charts.core.render.warnings.layout_min_exceeds_height as layout_min_exceeds_height
import dbt_charts.core.render.warnings.legend_overlay_covers_marks as legend_overlay_covers_marks
import dbt_charts.core.render.warnings.legend_position_width_fallback as legend_position_width_fallback
import dbt_charts.core.render.warnings.legend_values_unresolved as legend_values_unresolved
import dbt_charts.core.render.warnings.line_joins_missing_periods as line_joins_missing_periods
import dbt_charts.core.render.warnings.local_time_label_expr_on_bucketed_axis as local_time_label_expr_on_bucketed_axis
import dbt_charts.core.render.warnings.low_text_contrast as low_text_contrast
import dbt_charts.core.render.warnings.normalize_percent_format_reads_raw_value as normalize_percent_format_reads_raw_value
import dbt_charts.core.render.warnings.outliers_torn_unsupported as outliers_torn_unsupported
import dbt_charts.core.render.warnings.palette_unsupported as palette_unsupported
import dbt_charts.core.render.warnings.pattern_fallback_flat as pattern_fallback_flat
import dbt_charts.core.render.warnings.pie_dominant_segment as pie_dominant_segment
import dbt_charts.core.render.warnings.pie_sized_mode_misses_guard as pie_sized_mode_misses_guard
import dbt_charts.core.render.warnings.pie_total_exceeds_inner_radius as pie_total_exceeds_inner_radius
import dbt_charts.core.render.warnings.plot_height_below_minimum as plot_height_below_minimum
import dbt_charts.core.render.warnings.plot_width_below_minimum as plot_width_below_minimum
import dbt_charts.core.render.warnings.point_map_negative_size_values as point_map_negative_size_values
import dbt_charts.core.render.warnings.point_map_out_of_projection as point_map_out_of_projection
import dbt_charts.core.render.warnings.query_result_truncated as query_result_truncated
import dbt_charts.core.render.warnings.query_returned_zero_rows as query_returned_zero_rows
import dbt_charts.core.render.warnings.redundant_encoding as redundant_encoding
import dbt_charts.core.render.warnings.scatter_stacked_in_columns as scatter_stacked_in_columns
import dbt_charts.core.render.warnings.series_label_truncated as series_label_truncated
import dbt_charts.core.render.warnings.series_labels_repeat_word as series_labels_repeat_word
import dbt_charts.core.render.warnings.spark_label_truncated as spark_label_truncated
import dbt_charts.core.render.warnings.support_table_cell_overflow as support_table_cell_overflow
import dbt_charts.core.render.warnings.table_align_no_visible_effect as table_align_no_visible_effect
import dbt_charts.core.render.warnings.table_columns_overflow as table_columns_overflow
import dbt_charts.core.render.warnings.table_content_taller_than_wide as table_content_taller_than_wide
import dbt_charts.core.render.warnings.table_header_extra_wrap as table_header_extra_wrap
import dbt_charts.core.render.warnings.table_numeric_align_left as table_numeric_align_left
import dbt_charts.core.render.warnings.table_page_squeezed as table_page_squeezed
import dbt_charts.core.render.warnings.table_scroll_rows_capped as table_scroll_rows_capped
import dbt_charts.core.render.warnings.table_text_truncated as table_text_truncated
import dbt_charts.core.render.warnings.temporal_single_point as temporal_single_point
import dbt_charts.core.render.warnings.title_unit_mismatch as title_unit_mismatch
import dbt_charts.core.render.warnings.too_many_color_categories as too_many_color_categories
import dbt_charts.core.render.warnings.too_many_x_categories as too_many_x_categories
import dbt_charts.core.render.warnings.trend_on_bars as trend_on_bars
import dbt_charts.core.render.warnings.value_labels_crowd_width as value_labels_crowd_width
import dbt_charts.core.render.warnings.value_labels_no_markers as value_labels_no_markers
import dbt_charts.core.render.warnings.value_labels_thinned as value_labels_thinned
import dbt_charts.core.render.warnings.variable_buttons_overflow as variable_buttons_overflow
import dbt_charts.core.render.warnings.wide_measure_label_collision as wide_measure_label_collision
import dbt_charts.core.render.warnings.y_encoding_mostly_null as y_encoding_mostly_null
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext

logger = logging.getLogger(__name__)

# Reads ctx.geometry_warnings or another render-at-a-real-width WarningContext
# field; silent for a chart that never laid out (see module docstring).
_GEOMETRY_DETECTORS: list[ModuleType] = [
    annotation_note_moved,
    annotation_rule_labels_numbered,
    axis_label_collision,
    axis_title_truncated,
    title_unit_mismatch,
    bar_band_width_too_narrow,
    bar_grouped_series_coincide,
    outliers_torn_unsupported,
    callout_text_truncated,
    chart_height_below_category_floor,
    chart_title_truncated,
    endpoint_label_gap_overflow,
    facet_panel_width_below_minimum,
    kpi_align_overflow,
    kpi_inline_fallback,
    kpi_label_truncated,
    kpi_support_truncated,
    direct_overlay_collides,
    layer_x_domain_paint_order,
    layout_min_exceeds_height,
    legend_overlay_covers_marks,
    legend_position_width_fallback,
    low_text_contrast,
    pattern_fallback_flat,
    pie_sized_mode_misses_guard,
    pie_total_exceeds_inner_radius,
    plot_height_below_minimum,
    plot_width_below_minimum,
    point_map_negative_size_values,
    point_map_out_of_projection,
    series_label_truncated,
    spark_label_truncated,
    support_table_cell_overflow,
    table_align_no_visible_effect,
    table_columns_overflow,
    table_content_taller_than_wide,
    table_header_extra_wrap,
    table_numeric_align_left,
    table_page_squeezed,
    table_scroll_rows_capped,
    table_text_truncated,
    value_labels_crowd_width,
    value_labels_no_markers,
    value_labels_thinned,
]

# Reads only ctx.chart_results and/or resolved chart config; runs for every
# chart whose query executed, regardless of whether it is on-screen.
_DATA_DETECTORS: list[ModuleType] = [
    annotation_nothing_drawn,
    area_unstacked_reads_as_stacked,
    axis_position_not_applied,
    bar_category_ticks,
    bar_centered_no_baseline,
    category_color_pin_unseen,
    direct_overlay_x_unseen,
    trend_on_bars,
    dual_axis_competing_scales,
    gradient_hinge_mismatch,
    layer_data_outside_domain,
    layered_chart_shared_y_axis_scale_mismatch,
    legend_values_unresolved,
    line_joins_missing_periods,
    local_time_label_expr_on_bucketed_axis,
    normalize_percent_format_reads_raw_value,
    palette_unsupported,
    pie_dominant_segment,
    query_result_truncated,
    query_returned_zero_rows,
    redundant_encoding,
    scatter_stacked_in_columns,
    series_labels_repeat_word,
    temporal_single_point,
    too_many_color_categories,
    too_many_x_categories,
    variable_buttons_overflow,
    engine_relayed,
    wide_measure_label_collision,
    y_encoding_mostly_null,
]

DETECTORS: list[ModuleType] = _GEOMETRY_DETECTORS + _DATA_DETECTORS


def run_all(ctx: WarningContext) -> list[Diagnostic]:
    """Run every registered detector and return the concatenated warnings.

    A detector that raises must not abort the render, and must not vanish: the render goes on
    and the result carries an ERR-INTERNAL diagnostic naming the detector and what it raised.
    """
    results: list[Diagnostic] = []
    for detector in DETECTORS:
        try:
            results.extend(detector.detect(ctx))
        except Exception as error:  # noqa: BLE001 — a failing detector must not break the render; it is reported as ERR-INTERNAL, never dropped
            logger.exception("Warning detector %r raised", detector)
            results.append(
                Diagnostic.from_code(
                    ERR_INTERNAL,
                    message=f"Warning detector {detector.__name__} raised {type(error).__name__}: {error}",
                )
            )
    # A detector that knows which authored key its complaint is about composes
    # its own `charts.<id>.<anchor>` path, so the squiggle lands on that field
    # rather than the whole chart block. The fallback below is for the
    # detectors that genuinely have nothing more specific to say — an
    # unreferenced chart, a table too wide for its slot — and it keeps a new
    # detector stampable with zero position wiring: stamping `.chart`, which it
    # already does, is enough.
    for d in results:
        if d.path is None and d.chart is not None:
            d.path = f"charts.{d.chart}"
    return results
