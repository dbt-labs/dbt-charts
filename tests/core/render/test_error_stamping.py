"""Ratchet: raw raise ValueError/TypeError/KeyError/RuntimeError in render/ must be
stamped with an ERR-* code (RenderError.from_code(...)) or explicitly allowlisted.

Unstamped raises surface to users as ERR-INTERNAL (see rendering.py's catch-all
wrap), losing the structured code/fields the error registry exists to provide. This
test doesn't require every raise to be migrated today — it prevents NEW ones from
landing unstamped, and forces the allowlist to shrink as raises are migrated (see
test_allowlist_has_no_stale_entries).

Walker implementation lives in tests/core/_raise_ratchet.py, shared with
tests/core/execute/test_error_stamping.py — one AST walker, two roots.
"""

from __future__ import annotations

from ..._paths import DBT_CHARTS_PKG_DIR
from .._raise_ratchet import (
    assert_allowlist_has_no_stale_entries,
    assert_no_new_unstamped_raises,
)

_RENDER_ROOT = DBT_CHARTS_PKG_DIR / "core" / "render"

# Keyed by (path relative to render/, dotted qualname of enclosing function/method,
# or "<module>" for module-level raises). One entry covers every raise in that
# function — lineno-independent, so refactoring the function body doesn't require
# touching this list. WHY is uniform: none of these are migrated to a render-domain
# code yet, so they still fall back to ERR-INTERNAL. Shrinks only.
ALLOWLIST: frozenset[tuple[str, str]] = frozenset(
    {
        # warnings/legend_position_width_fallback.py: sizing records a mode on
        # every placed pie, so a pie without one is a sizing bug, not a finding.
        ("warnings/legend_position_width_fallback.py", "detect"),
        # sizing.py: same theme-cascade guarantee (layout.tabs.font is
        # inherited from style.font, so a resolved style always carries it).
        ("sizing.py", "tab_font"),
        # terminal_layouts.py: the wire schema leaves a grid's `columns` optional,
        # so a document that omits it is an engine bug, not a finding.
        ("terminal_layouts.py", "render_layout"),
        # chart/table_support.py
        ("chart/table_support.py", "resolve_palette_stops"),
        ("chart/table_support.py", "interpolate_scale_color"),
        # chart/time_unit_detect.py
        ("chart/time_unit_detect.py", "detect_time_unit"),
        ("chart/time_unit_detect.py", "_week_to_iso"),
        ("chart/time_unit_detect.py", "_bucket_to_iso"),
        ("chart/time_unit_detect.py", "normalize_labeled_temporal"),
        ("chart/time_unit_detect.py", "_next_bucket"),
        ("chart/time_unit_detect.py", "_floor_to_bucket_start"),
        ("chart/time_unit_detect.py", "next_coarser_label_unit"),
        ("chart/time_unit_detect.py", "cadence_label_text"),
        ("chart/time_unit_detect.py", "_cadence_token_width"),
        # chart/type_inference.py
        ("chart/type_inference.py", "<module>"),
        # chart/emitters/bar.py
        # chart/features/endpoint_labels.py
        # chart/vega_lite.py
        # converters/chart.py
        ("converters/chart.py", "render_svg_content"),
        ("converters/chart.py", "render_chart_artifact"),
        # layouts.py
        ("layouts.py", "render_details_summary"),
        # svg_utils.py
        ("svg_utils.py", "extract_svg_inner_content"),
        # terminal_charts.py
        ("terminal_charts.py", "_color_field"),
        # variables_resolve.py
        ("variables_resolve.py", "format_variable_display_value"),
        # boards.py: a render path that resolves board text without scoping a
        # data provider is a programming error, never author input.
        ("boards.py", "resolve_display_text_via"),
        # engine.py: the engine emitting a non-error code as an error, or a
        # warning with no sink, is an engine/registry contract break, never
        # author input.
        ("engine.py", "chart_data_error"),
        ("engine.py", "record_engine_warnings"),
        # engine_cell.py: an execute error with no code is a host bug, never author input.
        ("engine_cell.py", "failure_wire"),
        ("engine_cell.py", "_template_params"),
        # conditions.py
        ("conditions.py", "eval_bool_condition"),
    }
)


def test_no_new_unstamped_raises_in_render() -> None:
    """Every raw raise ValueError/TypeError/KeyError/RuntimeError in render/ must be
    either migrated to RenderError.from_code(...) or explicitly allowlisted."""
    assert_no_new_unstamped_raises(_RENDER_ROOT, ALLOWLIST, "render")


def test_allowlist_has_no_stale_entries() -> None:
    """Allowlist entries must correspond to a real raise — forces cleanup on migration."""
    assert_allowlist_has_no_stale_entries(_RENDER_ROOT, ALLOWLIST)
