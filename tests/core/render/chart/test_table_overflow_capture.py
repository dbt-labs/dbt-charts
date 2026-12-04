"""A table forced narrower than its columns need reaches the result as an overflow.

TABLE_COLUMNS_OVERFLOW is driven by what the renderer actually did, not an
estimate. These tests render real tables and assert the warning reflects the
render: a table forced narrower than its columns need overflows; a table with
room does not.
"""

from __future__ import annotations

import re
from typing import Any

from dbt_charts.core.diagnostics import Diagnostic

from ..test_engine import _warnings

_CODE = "WARN-TABLE-COLUMNS-OVERFLOW"


def _data() -> list[dict[str, Any]]:
    # A long, unbreakable id column plus several more: their honored widths sum
    # well past a narrow slot, so the table must widen past it — the screenshot.
    return [
        {
            "org_id": "act_2zGAXPCi8w3MckVTMpVT3OSQ3Ni",
            "table_name": "weekly_skip_events",
            "skips": 175000,
            "clones": 226,
            "views": 439000000,
        }
        for _ in range(5)
    ]


def _render(width: int) -> Diagnostic | None:
    table = {
        "type": "table",
        "query": "q",
        "style": {"column_layout": {"overflow": "fit"}},
    }
    return _warnings(table, _data(), width=width).get(_CODE)


def test_overflowing_table_reports_overflow() -> None:
    """Given far less width than the columns need, the table overflows its slot."""
    warning = _render(width=220)
    assert warning is not None
    found = re.search(r"needed (\d+)px but only (\d+)px available", warning.message)
    assert found is not None, warning.message
    needed, available = map(int, found.groups())
    assert needed > available
    # Given ~220px, the table needs a good deal more to fit these columns.
    assert available <= 220
    assert needed > 220


def test_roomy_table_is_silent() -> None:
    """Given ample width, the table fits its slot, so nothing is reported."""
    assert _render(width=2000) is None


def test_percentage_pinned_columns_summing_to_100_do_not_spuriously_overflow() -> None:
    """Columns pinned to percentages that sum to exactly 100% must never overflow.

    Sweep a range of slot widths so the test doesn't depend on any one budget
    happening to trigger the rounding direction that reproduces the bug.
    """
    data = [{"a": 1, "b": 2, "c": 3, "d": 4}]
    table = {
        "type": "table",
        "query": "q",
        "style": {
            "columns": {
                "a": {"width": "10%"},
                "b": {"width": "20%"},
                "c": {"width": "30%"},
                "d": {"width": "40%"},
            }
        },
    }
    for width in range(200, 1200, 7):
        warning = _warnings(table, data, width=width).get(_CODE)
        assert warning is None, (
            f"width={width} spuriously reported an overflow for columns "
            f"pinned to percentages summing to exactly 100%: {warning.message}"
        )
