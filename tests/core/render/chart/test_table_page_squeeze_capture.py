"""A table whose layout slot is shorter than its page reaches the result as a squeeze.

`_get_table_height_from_data` reserves slot height for the rows it expects to draw,
`_largest_safe_page_rows` decides how many the slot actually fits, and when they
disagree the paginator wins in silence. These tests render real tables and assert the
warning reflects the render — a 4-row table in a slot that fits one row is squeezed, a
slot that fits every row is not, and an authored page size the slot honors is not
either.
"""

from __future__ import annotations

import re
from typing import Any

from dbt_charts.core.diagnostics import Diagnostic

from ..test_engine import _warnings

_CODE = "WARN-TABLE-PAGE-SQUEEZED"

# Fits one of the four rows once title, header and padding are taken out — the
# flowed-tile shape the render-layer gap register measured on dashboard 1328.
_SQUEEZING_HEIGHT = 100
_ROOMY_HEIGHT = 400


def _data(n: int) -> list[dict[str, Any]]:
    return [{"service": f"svc_{i}", "cost": i * 100} for i in range(1, n + 1)]


def _render(
    n_rows: int,
    height: int,
    *,
    page_rows: int | None = None,
    explicit_null: bool = False,
) -> Diagnostic | None:
    pagination: dict[str, Any] = {"enabled": True, "mode": "pages"}
    if page_rows is not None or explicit_null:
        pagination["page_rows"] = page_rows
    table = {"type": "table", "query": "q", "style": {"pagination": pagination}}
    return _warnings(table, _data(n_rows), width=600, height=height).get(_CODE)


def _counts(warning: Diagnostic) -> tuple[int, int, int]:
    found = re.search(
        r"fits (\d+) of the (\d+) rows a page holds \((\d+) rows total\)",
        warning.message,
    )
    assert found is not None, warning.message
    drawn, page, total = found.groups()
    return int(drawn), int(page), int(total)


def test_short_slot_reports_the_squeeze() -> None:
    """One row drawn where the page holds four — the warning names all three counts."""
    warning = _render(4, _SQUEEZING_HEIGHT)
    assert warning is not None
    assert _counts(warning) == (1, 4, 4)


def test_slot_that_fits_every_row_is_silent() -> None:
    """The sizer and the paginator agree — nothing to warn about."""
    assert _render(4, _ROOMY_HEIGHT) is None


def test_honored_authored_page_size_is_silent() -> None:
    """``page_rows: 2`` over 8 rows in a slot that fits 2 is pagination, not a squeeze."""
    assert _render(8, _ROOMY_HEIGHT, page_rows=2) is None


def test_page_rows_is_capped_at_the_rows_that_exist() -> None:
    """A 20-row page over 4 rows asks for 4, so the squeeze reads 1-of-4, not 1-of-20."""
    warning = _render(4, _SQUEEZING_HEIGHT, page_rows=20)
    assert warning is not None
    assert _counts(warning)[1] == 4


def test_setting_page_rows_to_drawn_rows_clears_the_squeeze() -> None:
    """The Fix line prescribes ``page_rows: <drawn_rows>``; following it clears it."""
    squeezed = _render(30, 300, page_rows=25)
    assert squeezed is not None
    drawn = _counts(squeezed)[0]
    assert 1 < drawn < 25
    assert _render(30, 300, page_rows=drawn) is None


def test_unlimited_page_rows_is_silent() -> None:
    """``page_rows: null`` is unlimited: the slot sizes the page, nothing to warn."""
    assert _render(30, 300, page_rows=None, explicit_null=True) is None
