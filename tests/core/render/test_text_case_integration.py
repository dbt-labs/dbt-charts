"""Integration test: the KPI label's ``font.case`` reaches the rendered SVG.

The ``apply_case`` dispatcher is unit-tested; this pins the wiring from
``style.charts.kpi.label.font.case`` through to the emitted text. Axis labels
are covered by ``chart-renderer/tests/it/axis_label_case.rs``.
"""

from __future__ import annotations

from .._engine_render import render_chart_svg


def test_kpi_label_upper_case_reaches_rendered_svg() -> None:
    """style.charts.kpi.label.font.case: upper transforms KPI label text in SVG output."""
    svg = render_chart_svg(
        {"type": "kpi", "value": "revenue", "label": "net revenue retention"},
        [{"revenue": 1_500_000}],
        style={"charts": {"kpi": {"label": {"font": {"case": "upper"}}}}},
    )
    assert "NET REVENUE RETENTION" in svg, (
        f"Expected upper-case KPI label in SVG. SVG snippet: {svg[:500]!r}"
    )
