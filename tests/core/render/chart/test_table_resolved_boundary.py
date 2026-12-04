"""A transposed table renders the board's title case and named formats."""

from __future__ import annotations

from ..._engine_render import render_chart_svg


def test_transposed_table_renders_board_title_case_and_named_format() -> None:
    svg = render_chart_svg(
        {
            "type": "table",
            "title": "quarterly revenue",
            "style": {
                "transpose": True,
                "columns": {"revenue": {"format": "boundary"}},
            },
        },
        [{"revenue": 1234.5}],
        width=720,
        style={
            "title": {"font": {"case": "upper"}},
            "formats": {"boundary": "$,.2f"},
        },
    )

    assert "QUARTERLY REVENUE" in svg
    assert "$1,234.50" in svg
