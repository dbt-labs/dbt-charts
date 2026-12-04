"""A pie's `style.key` decides its form: `legend` is the full attached
table (no wedge labels, no classic legend), `visible: false` is the bare wheel."""

from __future__ import annotations

import re
from typing import Any, Literal

import pytest

from ..._engine_render import render_chart_svg

_ROWS = [{"n": n, "v": v} for n, v in [("A", 40), ("B", 30), ("C", 20), ("D", 10)]]
_WEDGE_LABEL = re.compile(r'aria-roledescription="text mark"[^>]*><tspan[^>]*>([^<]*)')


def _draw(chart_type: Literal["pie", "donut"], key: dict[str, Any]) -> tuple[str, str]:
    """The pie's drawn form and its svg: ``full_table`` when an attached table keys
    it, ``hybrid`` when the unlabeled slices are tabled, else ``direct``."""
    svg = render_chart_svg(
        {"type": chart_type, "theta": "v", "color": "n", "style": {"key": key}},
        _ROWS,
        width=600,
    )
    if "Too small to label" in svg:
        return "hybrid", svg
    swatch = re.search(r'<rect[^>]*\brx="3"[^>]*\bfill="#', svg)
    return ("full_table" if swatch else "direct"), svg


@pytest.mark.parametrize("chart_type", ["pie", "donut"])
def test_key_type_legend_is_the_full_table_without_labels_or_legend(
    chart_type: Literal["pie", "donut"],
) -> None:
    mode, svg = _draw(chart_type, {"type": "legend"})
    assert mode == "full_table"
    assert _WEDGE_LABEL.findall(svg) == []
    assert "role-legend" not in svg


def test_key_not_visible_shows_neither_labels_nor_table() -> None:
    mode, svg = _draw("pie", {"visible": False})
    assert mode == "direct"
    assert _WEDGE_LABEL.findall(svg) == []
    assert "role-legend" not in svg
