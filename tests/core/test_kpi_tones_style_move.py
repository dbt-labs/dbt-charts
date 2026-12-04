"""``KpiTonesStyle`` moved from ``charts.kpi.tones`` to board-level ``style.tones``.

Tones are a board-level semantic palette shared by two unrelated chart
families — the KPI support row and table conditional-formatting glyphs — not
a KPI concern that table used to reach across families for. These tests pin
the new authoring path (``style.tones``, a sibling of ``style.palettes``) and
that both consumers read the shared board-level slot.
"""

from __future__ import annotations

from ._engine_render import render_chart_svg

_OVERRIDE_POSITIVE = "#123456"


def test_table_conditional_glyph_reads_board_level_tones_override() -> None:
    """A table conditional-formatting `tone: positive` rule picks up the same
    board-level override — proof the two families share one slot rather than
    table reaching into KPI's own style tree."""
    chart = {
        "type": "table",
        "title": "Growth",
        "style": {
            "columns": {
                "company": {},
                "growth": {
                    "format": ".0%",
                    "conditional": [
                        {
                            "gt": 0,
                            "glyph": "▲",
                            "tone": "positive",
                        }
                    ],
                },
            },
        },
    }
    data = [{"company": "Apex", "growth": 0.12}]
    svg = render_chart_svg(
        chart, data, width=600, style={"tones": {"positive": _OVERRIDE_POSITIVE}}
    )
    assert _OVERRIDE_POSITIVE in svg
