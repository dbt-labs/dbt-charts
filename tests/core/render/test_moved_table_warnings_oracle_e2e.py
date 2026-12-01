"""End-to-end: the table warnings this branch moved from Python policy into the engine
(WARN-TABLE-COLUMNS-OVERFLOW, -PAGE-SQUEEZED, -TEXT-TRUNCATED, -NUMERIC-ALIGN-LEFT, -ALIGN-NO-VISIBLE-EFFECT
and WARN-SUPPORT-TABLE-CELL-OVERFLOW) surface from render() on both routes exactly as main's Python detectors
gave them, with `fields`."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODES = {
    "table_columns_overflow": "WARN-TABLE-COLUMNS-OVERFLOW",
    "table_page_squeezed": "WARN-TABLE-PAGE-SQUEEZED",
    "table_text_truncated": "WARN-TABLE-TEXT-TRUNCATED",
    "table_numeric_align_left": "WARN-TABLE-NUMERIC-ALIGN-LEFT",
    "table_align_no_visible_effect": "WARN-TABLE-ALIGN-NO-VISIBLE-EFFECT",
    "support_table_cell_overflow": "WARN-SUPPORT-TABLE-CELL-OVERFLOW",
}

_QUERY = "queries:\n  q:\n    sql: SELECT * FROM t\n    source: test_source\n"


def _board(body: str) -> dict[str, Any]:
    return {"yaml": body + _QUERY}


def _orgs(n: int) -> list[dict[str, Any]]:
    return [
        {
            "org_id": "act_2zGAXPCi8w3MckVTMpVT3OSQ3Ni",
            "table_name": "weekly_skip_events",
            "skips": 175000,
            "clones": 226,
            "views": 439000000,
        }
        for _ in range(n)
    ]


_NARROW = """
charts:
  orgs:
    query: q
    type: table
    style:
      column_layout: {overflow: fit}
  filler_text:
    query: q
    type: kpi
    value: skips
cols:
  - id: narrow
    width: %d
    rows:
      - orgs
  - filler_text
"""
_ROOMY = "charts:\n  orgs:\n    query: q\n    type: table\nrows:\n  - orgs\n"

_OVERFLOW: dict[str, Case] = {
    "five wide columns in a 220px tile": (_board(_NARROW % 220), _orgs(5)),
    "the same table in a 140px tile": (_board(_NARROW % 140), _orgs(5)),
    "the same table in a 600px tile": (_board(_NARROW % 600), _orgs(5)),
    "a table with a full-width row": (_board(_ROOMY), _orgs(5)),
    "one row in a 220px tile": (_board(_NARROW % 220), _orgs(1)),
}


def _squeeze(height: str, mode: str = "pages") -> dict[str, Any]:
    return _board(
        f"charts:\n  orgs:\n    query: q\n    type: table\n    style:\n      pagination:\n        enabled: true\n        mode: {mode}\n        page_rows: 20\nrows:\n  - height: {height}\n    rows:\n      - orgs\n"
    )


_NAMES = [{"name": f"row_{i}", "value": i} for i in range(1, 41)]
_SQUEEZED: dict[str, Case] = {
    "a 220px slot for a page of 20": (_squeeze("220px"), _NAMES),
    "a scrolling viewport shorter than its page": (_squeeze("300px", "scroll"), _NAMES),
    "a 900px slot that fits the page": (_squeeze("900px"), _NAMES),
    "a 400px slot": (_squeeze("400px"), _NAMES),
    "a short table in a short slot": (_squeeze("220px"), _NAMES[:5]),
    "an auto-sized table with wrapping rows": (
        _board(
            "width: 400\ncharts:\n  orgs:\n    query: q\n    type: table\nrows:\n  - orgs\n"
        ),
        [
            {"name": f"row_{i}", "note": " ".join(["word"] * (i + 1)), "value": i}
            for i in range(30)
        ],
    ),
}

_PARAGRAPH = (
    "Customer reported intermittent sync failures across three connectors and "
    "requested a full backfill before the quarter close"
)


def _notes(max_lines: str, width: int = 90, count: int = 4) -> Case:
    return (
        _board(
            "charts:\n  t:\n    query: q\n    type: table\n    style:\n"
            f"      max_lines: {max_lines}\n      columns:\n        notes:\n          width: {width}\n"
            "rows:\n  - t\n"
        ),
        [{"ticket": f"T-{i:03d}", "notes": _PARAGRAPH} for i in range(count)],
    )


_TRUNCATED: dict[str, Case] = {
    "a line count that cuts a cell": _notes("3"),
    "a line count of one": _notes("1"),
    "every line shown": _notes("all"),
    "a wide column": _notes("3", width=900),
    "one truncated row": _notes("3", count=1),
}


def _align(columns: str, rows: list[dict[str, Any]]) -> Case:
    return (
        _board(
            f"charts:\n  t:\n    query: q\n    type: table\n    style:\n      columns:\n{columns}rows:\n  - t\n"
        ),
        rows,
    )


_RAGGED = [{"month": "Oct", "docs": 7}, {"month": "Nov", "docs": 1234567}]
_EQUAL = [{"month": "Oct", "docs": 10}, {"month": "Nov", "docs": 20}]
_LEFT = "        month: {}\n        docs:\n          align: left\n"
_ALIGN: dict[str, Case] = {
    "ragged widths aligned left": _align(_LEFT, _RAGGED),
    "equal widths aligned left": _align(_LEFT, _EQUAL),
    "equal widths pinned below their digits": _align(
        "        month: {}\n        docs:\n          align: left\n          width: 20\n",
        _EQUAL,
    ),
    "no align key": _align("        month: {}\n        docs: {}\n", _RAGGED),
    "a text column aligned left": _align(
        "        month:\n          align: left\n        docs: {}\n", _RAGGED
    ),
    "ragged widths aligned right": _align(
        "        month: {}\n        docs:\n          align: right\n", _RAGGED
    ),
    "ragged widths aligned center": _align(
        "        month: {}\n        docs:\n          align: center\n", _RAGGED
    ),
}

_STRIP = [
    {"product": f"Product {i:02}", "revenue": 1_234_567 + i, "units": 12_345 + i}
    for i in range(12)
]


def _strip(width: int) -> Case:
    chart = (
        "charts:\n  c:\n    query: q\n    type: bar\n    x: product\n    y: revenue\n    support_table:\n"
        "      - {source: revenue, format: currency_whole, label: Revenue}\n"
        "      - {source: units, format: ',d', label: Units}\n    style:\n      orientation: vertical\n"
        f"rows:\n  - c\nwidth: {width}\n"
    )
    return _board(chart), _STRIP


_SUPPORT: dict[str, Case] = {
    "cells that fit at 1400": _strip(1400),
    "cells at 300": _strip(300),
    "cells at 450": _strip(450),
    "cells at 700": _strip(700),
}

_TABLES = {
    "table_columns_overflow": _OVERFLOW,
    "table_page_squeezed": _SQUEEZED,
    "table_text_truncated": _TRUNCATED,
    "table_numeric_align_left": _ALIGN,
    "table_align_no_visible_effect": _ALIGN,
    "support_table_cell_overflow": _SUPPORT,
}
_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
