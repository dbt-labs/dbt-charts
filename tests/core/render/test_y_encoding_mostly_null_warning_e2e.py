"""End-to-end: WARN-Y-ENCODING-MOSTLY-NULL surfaces from render() on both routes exactly as main's
Python detector gave it: strictly more than half of a y column NULL, per column, a missing key counting as NULL."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-Y-ENCODING-MOSTLY-NULL"


def _regions(*values: Any) -> list[dict[str, Any]]:
    return [
        {"region": name, "revenue": value}
        for name, value in zip(["West", "East", "North", "South"], values, strict=False)
    ]


def _bar(y: str | list[str] = "revenue", kind: str = "bar") -> dict[str, Any]:
    return {"type": kind, "x": "region", "y": y}


def _pair(revenue: list[Any], profit: list[Any]) -> list[dict[str, Any]]:
    return [
        {"region": name, "revenue": r, "profit": p}
        for name, r, p in zip(["West", "East", "North"], revenue, profit, strict=True)
    ]


_TABLE: dict[str, Case] = {
    "3 of 3 null": (_bar(), _regions(None, None, None)),
    "2 of 3 null": (_bar(), _regions(None, None, 100)),
    "exactly 1 of 2 null": (_bar(), _regions(None, 200)),
    "1 of 3 null": (_bar(), _regions(None, 200, 150)),
    "no nulls": (_bar(), _regions(100, 200, 150)),
    "exactly 2 of 4 null": (_bar(), _regions(None, None, 1, 2)),
    "3 of 4 null": (_bar(), _regions(None, None, None, 2)),
    "1 of 1 null": (_bar(), _regions(None)),
    "line, 2 of 3 null": (_bar(kind="line"), _regions(None, None, 100)),
    "scatter, 2 of 3 null": (
        {"type": "scatter", "x": "revenue", "y": "profit"},
        _pair([1, 2, 3], [None, None, 5]),
    ),
    "multi-y, one column 2 of 3 null": (
        _bar(["revenue", "profit"]),
        _pair([None, None, 100], [10, 20, 30]),
    ),
    "multi-y, both columns mostly null": (
        _bar(["revenue", "profit"]),
        _pair([None, None, 100], [None, None, 30]),
    ),
    "multi-y, neither column over half": (
        _bar(["revenue", "profit"]),
        _pair([100, 200, 150], [None, 20, 30]),
    ),
    "multi-y scatter, one column 2 of 3 null": (
        {"type": "scatter", "x": "region", "y": ["revenue", "profit"]},
        _pair([None, None, 100], [10, 20, 30]),
    ),
    "a row missing the key counts as null": (
        _bar(),
        [{"region": "West"}, {"region": "East"}, {"region": "North", "revenue": 100}],
    ),
    "zero rows": (_bar(), []),
    "a kpi with null values": (
        {"type": "kpi", "value": "value"},
        [{"value": None}, {"value": None}],
    ),
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLE[case], _CODE, mode) == recorded("y_encoding_mostly_null")[case]
