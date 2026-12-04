"""Regression tests for the universal default table scaffold.

The design rule: a bare table (no style overrides, default theme) renders
with header rule + row stripe on, header fill off. Editorial (the shipped
default theme) sets the stripe via a single scaffold-token
(`charts.table.row.stripe.color: dbt-grays.2` in
editorial.yaml) — one step off the canvas, faint enough to read as
row-tracking texture rather than value encoding. Summary and total rules
still fire via row typing when `row_role` is configured.

Background context: cell backgrounds are reserved for value encoding
(heatmap fills). Header fills compete with that signal, so header fill
stays off by default.
"""

from __future__ import annotations

import re
from typing import Any

from ._engine_render import render_chart_svg


def _rects(svg: str) -> list[tuple[float, float, float, str]]:
    """Return (x, y, height, fill) for every rect in the SVG."""
    return [
        (
            float(m.group(1)),
            float(m.group(2)),
            float(m.group(3)),
            m.group(4).lower(),
        )
        for m in re.finditer(
            r'<rect x="([\d.]+)" y="([\d.]+)" width="[\d.]+" height="([\d.]+)" '
            r'fill="(#[0-9a-fA-F]{6,8})"',
            svg,
        )
    ]


class TestDefaultTableScaffold:
    """Bare table with no style overrides: header rule and row stripe render, header fill does not."""

    def _render_bare(
        self, data: list[dict[str, Any]] | None = None, role: str | None = None
    ) -> str:
        style: dict[str, Any] = {"columns": {"name": {}, "value": {}}}
        if role is not None:
            style["row"] = {"role": role}
        data = data or [
            {"name": "A", "value": 10},
            {"name": "B", "value": 20},
            {"name": "C", "value": 30},
            {"name": "D", "value": 40},
        ]
        return render_chart_svg({"type": "table", "style": style}, data, width=400)

    def test_no_header_background_fill(self):
        """Header region has no colored fill rect — only the page/canvas white."""
        svg = self._render_bare()
        rects = _rects(svg)
        # Header sits at y=0 with header_height (36). A full-width rect at y=0
        # with a fill other than white/transparent would be the header bg.
        # Non-scaffold fills at y≈0, h≈36 indicate a header background leak.
        header_bg_like = [
            (x, y, h, fill)
            for x, y, h, fill in rects
            if y < 5 and 30 < h < 50 and fill not in {"#ffffff", "#fafafa"}
        ]
        assert not header_bg_like, (
            f"Default table must have no header background fill; found {header_bg_like}"
        )

    def test_summary_row_rule_renders(self):
        """Summary-role rows still get their rule — row typing is unaffected."""
        svg = self._render_bare(
            data=[
                {"name": "A", "value": 10, "row_role": "value"},
                {"name": "B", "value": 20, "row_role": "value"},
                {"name": "Total", "value": 30, "row_role": "summary"},
            ],
            role="row_role",
        )
        # At least one thin rule above the summary row should render.
        # Summary rule_width default is 1.0 in TableRowRoleStyle.
        rects = _rects(svg)
        thin_rules = [(x, y, h, fill) for x, y, h, fill in rects if h <= 1.5 and y > 40]
        assert thin_rules, (
            f"Summary row must render its rule; no thin rect found below "
            f"header. Rects: {rects[:15]}"
        )
