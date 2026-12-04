"""Regression: horizontal bar categorical y-axis must not parity-drop labels."""

from __future__ import annotations

from ..._engine_render import render_chart_svg


def test_horizontal_bar_svg_includes_every_category_label() -> None:
    owners = ["dave", "christoph", "sr-engineer", "akankaluga"]
    data = [{"owner": o, "count": 10 - i} for i, o in enumerate(owners)]
    svg = render_chart_svg(
        {
            "type": "bar",
            "x": "owner",
            "y": "count",
            "style": {"orientation": "horizontal"},
        },
        data,
        width=400,
    )
    for owner in owners:
        assert owner in svg, f"missing y-axis label for {owner!r} in rendered SVG"
