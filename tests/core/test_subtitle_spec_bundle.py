"""Tests for TitleSubtitleStyle font size propagation into the table renderer.

Behavior tests: subtitle.font.size reads directly from style.title.subtitle
(the same source every chart family reads for its subtitle) with no
computed math. Uses a distinctive override value, not the theme default.

KPI no longer has a subtitle slot — its support row replaces that role —
so only the table path is covered here.
"""

from __future__ import annotations

from ._engine_render import render_chart_svg


def test_table_subtitle_font_size_reads_directly_from_theme() -> None:
    """subtitle.font.size propagates into Table SVG verbatim — no delta/floor math."""

    distinctive_size = 17.0
    svg = render_chart_svg(
        {"type": "table", "title": "Revenue", "subtitle": "Q1"},
        [{"col": "A", "val": 1}],
        width=400,
        style={"title": {"subtitle": {"font": {"size": distinctive_size}}}},
    )

    assert f'font-size="{distinctive_size:g}"' in svg, (
        f"Expected subtitle font-size={distinctive_size} verbatim in Table SVG"
    )
