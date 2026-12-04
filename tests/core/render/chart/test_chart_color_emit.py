"""Integration tests: chart channel syntax → Vega-Lite spec emission.

TDD: these tests were written before the implementation.
"""

from __future__ import annotations

from ..._engine_render import render_chart_result, render_chart_svg
from ..._kpi_board import kpi_svg
from ..._palette_library import palette_stops

_BAR_DATA = [
    {"category": "A", "arr": 2_000_000},
    {"category": "B", "arr": 500_000},
]


# ============================================================================
# literal chart.style.color (already works, regression guard)
# ============================================================================


def test_literal_style_color_passes_through():
    """A literal mark color paints as authored."""
    svg = render_chart_svg(
        {
            "type": "bar",
            "x": "category",
            "y": "arr",
            "style": {"marks": {"bar": {"color": "#ff0000"}}},
        },
        _BAR_DATA,
    )
    assert "#ff0000" in svg


def test_heatmap_chart_local_palette_overrides_theme_for_colorless_rect_fill():
    """``style.palette`` on a colorless heatmap reaches `the rect fill`.

    Regression for removing the assemble-time re-patch (translate.py's
    path/rect/symbol/shape/trail loop): the heatmap emitter now bakes
    `the rect fill` directly from its own already-resolved effective
    palette instead of relying on a post-merge correction.
    """
    data = [
        {"col": "A", "row": "1"},
        {"col": "B", "row": "2"},
    ]
    svg = render_chart_svg(
        {
            "type": "heatmap",
            "x": "col",
            "y": "row",
            "style": {"color": {"categorical": {"palette": "dbt-seq-rust"}}},
        },
        data,
        width=600,
    )
    expected_stop_0 = palette_stops("dbt-seq-rust")[0]
    assert svg.count(f'fill="{expected_stop_0}" opacity="1"') == len(data)


# ============================================================================
# Partial: KPI chart with color.when evaluates against data row
# ============================================================================


def test_kpi_color_when():
    """KPI chart with style.conditional evaluates a value.font.color rule against the data row."""
    svg = kpi_svg(
        {
            "value": "revenue",
            "style": {
                "conditional": {
                    "revenue": [
                        {"gt": 2_000_000, "value": {"font": {"color": "#00ff00"}}},
                        {"lte": 2_000_000, "value": {"font": {"color": "#ff0000"}}},
                    ]
                }
            },
        },
        [{"revenue": 2_500_000}],
    )
    # Revenue is 2.5M > 2M → should use #00ff00
    assert "#00ff00" in svg


# ============================================================================
# Table lowering: color.when lowers to style.columns
# ============================================================================


def test_table_conditional_formatting_flows_through_render_to_svg():
    """Table rules from ``style.columns.<col>.conditional`` apply at render time."""
    svg = render_chart_svg(
        {
            "type": "table",
            "style": {
                "columns": {
                    "arr": {
                        "conditional": [
                            {"gt": 1_000_000, "font": {"color": "#00ff00"}},
                            {"lte": 1_000_000, "font": {"color": "#ff0000"}},
                        ]
                    }
                }
            },
        },
        [
            {"region": "US", "arr": 1_200_000},
            {"region": "EU", "arr": 400_000},
        ],
        width=400,
    )
    # Both branches of the rule set must appear in the rendered SVG.
    assert "#00ff00" in svg
    assert "#ff0000" in svg


def test_table_link_does_not_override_conditional_font_color():
    """Conditional font color is explicit data styling; link affordance adds underline."""
    svg = render_chart_svg(
        {
            "type": "table",
            "link": "/detail/{{ region }}",
            "style": {
                "columns": {
                    "region": {
                        "conditional": [{"eq": "US", "font": {"color": "#ff0000"}}]
                    }
                }
            },
        },
        [{"region": "US", "arr": 1_200_000}],
        width=400,
    )

    assert "#ff0000" in svg


# ============================================================================
# KPI cascade precedence: resolved channel overrides style literal
# ============================================================================


def test_kpi_channel_overrides_style_font_color():
    """A matched style.conditional value color takes priority
    over chart.style.font.color — the whole-card fallback lever now that
    style.color is gone."""
    svg = kpi_svg(
        {
            "value": "revenue",
            "style": {
                "font": {"color": "#aaaaaa"},  # would be used as fallback
                "conditional": {
                    "revenue": [
                        # should win
                        {"gt": 2_000_000, "value": {"font": {"color": "#00ff00"}}},
                    ]
                },
            },
        },
        [{"revenue": 3_000_000}],
    )
    assert "#00ff00" in svg
    assert "#aaaaaa" not in svg


def test_kpi_style_font_color_used_as_fallback():
    """chart.style.font.color flows through the cascade and lands as the KPI
    value fill — the whole-card lever every other family already uses."""
    svg = kpi_svg(
        {"value": "revenue", "style": {"font": {"color": "#cccccc"}}},
        [{"revenue": 3_000_000}],
    )
    assert "#cccccc" in svg


# ============================================================================
# Regression: link template with color channel
# ============================================================================


def test_link_template_with_color_channel():
    """{{ color }} in link template resolves correctly when color uses channel grammar."""
    result = render_chart_result(
        {
            "type": "bar",
            "x": "category",
            "y": "arr",
            "color": "segment",
            "link": "?filter={{ color }}",
        },
        [
            {"category": "A", "segment": "S1", "arr": 100},
            {"category": "B", "segment": "S2", "arr": 200},
        ],
        width=600,
    )
    assert not result.chart_errors
