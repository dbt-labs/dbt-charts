"""A static export's pagination line reaches the board's plain-text rendering.

The engine words the line from what the renderer actually drew, not an estimate, and the text format places
it verbatim under its chart. These tests render real tables as text and assert the line: a paginated table
states its row, page-size and page counts (capped at the pre-render limit), and a table that fits one page
states nothing.
"""

from __future__ import annotations

from ..._engine_render import one_chart_board
from ..._svg_render import render_board_to_text

_STATIC_MULTI_PAGE_MAX_PAGES = 20


def _text(n_rows: int) -> str:
    return render_board_to_text(
        one_chart_board(
            {
                "type": "table",
                "style": {
                    "pagination": {"enabled": True, "mode": "pages", "page_rows": 5}
                },
            },
            [{"name": f"row_{i}", "value": i} for i in range(1, n_rows + 1)],
        )
    )


def test_table_over_cap_records_the_capped_and_real_page_counts() -> None:
    n_rows = (_STATIC_MULTI_PAGE_MAX_PAGES + 5) * 5  # page_rows=5
    assert (
        f"{n_rows} rows, 5 a page, 25 pages; the static file carries the first 20 pages"
        in _text(n_rows)
    )


def test_table_within_cap_records_every_page_as_rendered() -> None:
    assert (  # 4 pages of 5
        "20 rows, 5 a page, 4 pages; the static file carries all 4 pages" in _text(20)
    )


def test_table_on_one_page_records_nothing() -> None:
    assert "a page" not in _text(4)
