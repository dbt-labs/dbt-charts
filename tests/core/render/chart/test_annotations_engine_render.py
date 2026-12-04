"""The engine draws an annotated cartesian chart."""

from __future__ import annotations

import pytest

from ..._engine_render import render_chart_svg

_ROWS = [{"month": f"2024-{m:02d}-01", "revenue": float(m)} for m in range(1, 7)]
_POINTS = [{"month": float(m), "revenue": float(m)} for m in range(1, 7)]
_NOTE = "Quarterly goal"


@pytest.mark.parametrize("family", ["line", "area", "bar", "scatter"])
def test_the_engine_draws_annotations(family: str) -> None:
    svg = render_chart_svg(
        {
            "type": family,
            "x": "month",
            "y": "revenue",
            "annotations": [{"type": "rule", "y": 3, "text": _NOTE}],
        },
        _POINTS if family == "scatter" else _ROWS,
        width=600,
    )
    assert _NOTE in svg


_SEGMENT_ROWS = [
    {"month": f"2024-{m:02d}-01", "revenue": float(m + i), "segment": seg}
    for m in range(1, 7)
    for i, seg in enumerate(["SMB", "Enterprise"])
]


@pytest.mark.parametrize("overlay", [None, True])
def test_trend_text_on_a_colored_line_renders_by_default_and_overlaid(
    overlay: bool | None,
) -> None:
    trend: dict[str, object] = {
        "type": "trend",
        "fit": "linear()",
        "series": "each",
        "text": "{{ series }} trend",
    }
    if overlay:
        trend["style"] = {"marks": {"text": {"position": {"overlay": True}}}}
    svg = render_chart_svg(
        {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "color": "segment",
            "annotations": [trend],
        },
        _SEGMENT_ROWS,
        width=600,
    )
    assert "SMB trend" in svg and "Enterprise trend" in svg


def test_a_trend_x_range_draws_the_trend_over_that_span() -> None:
    svg = render_chart_svg(
        {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "annotations": [
                {
                    "type": "trend",
                    "fit": "linear()",
                    "x": {"from": "2024-03-01", "to": "2024-06-01"},
                    "text": "spanned",
                }
            ],
        },
        _ROWS,
        width=600,
    )
    assert "spanned" in svg
