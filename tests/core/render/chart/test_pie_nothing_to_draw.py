"""A pie over no rows draws its empty frame."""

from __future__ import annotations

from ..._engine_render import render_chart_svg

_PIE = {"type": "pie", "theta": "v", "color": "n"}


def test_a_pie_over_no_rows_draws_its_empty_frame() -> None:
    empty = {"q": {"type": "values", "columns": ["n", "v"], "values": []}}
    svg = render_chart_svg(_PIE, [], width=500, board={"queries": empty})
    assert "arc mark" not in svg
