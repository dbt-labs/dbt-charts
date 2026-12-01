"""WARN-BAR-BAND-WIDTH-TOO-NARROW on bars over dates: what main's Python gave for each x shape at a narrow
and a wide card (`bar_band_width_warning_main.json`: path, field, message, fix and `fields`, or silence).
Both routes must give the same list."""

from __future__ import annotations

from datetime import date, timedelta
from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-BAR-BAND-WIDTH-TOO-NARROW"
_DAYS = [date(2026, 1, 1) + timedelta(days=i) for i in range(100)]
_ISO = [d.isoformat() for d in _DAYS]
_MONTHS = [date(2022 + i // 12, i % 12 + 1, 1) for i in range(48)]
_QUERY = "queries:\n  q:\n    sql: SELECT * FROM t\n    source: test_source\n"


def _board(chart: str, card: int) -> dict[str, Any]:
    """`c` drawn at `card` px: in a column of that width beside a filler, or alone on a wide board."""
    body = f"charts:\n  c:\n    query: q\n{chart}"
    if card < 600:
        body += (
            "  filler:\n    query: q\n    type: bar\n    x: day\n    y: val\n"
            f"cols:\n  - id: narrow\n    width: {card}\n    rows:\n      - c\n  - filler\n"
        )
    else:
        body += f"rows:\n  - c\nwidth: {card}\n"
    return {"yaml": body + _QUERY}


def _rows(days: list[Any]) -> list[dict[str, Any]]:
    return [
        {"day": day, "val": i, "g": "a" if i % 2 else "b"} for i, day in enumerate(days)
    ]


_SHAPES: dict[str, tuple[str, list[dict[str, Any]]]] = {
    "date objects": ("    type: bar\n    x: day\n    y: val\n", _rows(_DAYS)),
    "iso date strings": ("    type: bar\n    x: day\n    y: val\n", _rows(_ISO)),
    "a time scale": (
        "    type: bar\n    x: day\n    y: val\n    style:\n      axis_x:\n        scale:\n          continuous:\n            type: temporal\n",
        _rows(_DAYS),
    ),
    "an ordinal temporal x": (
        "    type: bar\n    x: day\n    y: val\n    style:\n      axis_x:\n        type: ordinal\n",
        _rows(_DAYS),
    ),
    "a yearmonth bucket": (
        "    type: bar\n    x: day\n    y: val\n    style:\n      axis_x:\n        time_unit: yearmonth\n",
        _rows(_DAYS),
    ),
    # At 60 distinct values or fewer a bucketed x is ordinal: a band, which is judged.
    "a yearmonth bucket of 48 months": (
        "    type: bar\n    x: day\n    y: val\n    style:\n      axis_x:\n        time_unit: yearmonth\n",
        _rows(_MONTHS),
    ),
    "faceted dates": (
        "    type: bar\n    x: day\n    y: val\n    multiples:\n      rows: g\n",
        _rows(_DAYS),
    ),
    "colored dates": (
        "    type: bar\n    x: day\n    y: val\n    color: g\n",
        _rows(_DAYS),
    ),
    "horizontal dates": (
        "    type: bar\n    x: day\n    y: val\n    style:\n      orientation: horizontal\n",
        _rows(_DAYS),
    ),
}
_CARDS = {"narrow": 150, "wide": 1400}
_CASES: dict[str, Case] = {
    f"{shape}, {name} card": (_board(chart, card), rows)
    for shape, (chart, rows) in _SHAPES.items()
    for name, card in _CARDS.items()
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_CASES[case], _CODE, mode) == recorded("bar_band_width_warning")[case]
