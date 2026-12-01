"""End-to-end: WARN-TOO-MANY-X-CATEGORIES surfaces from render() on both routes exactly as main's Python
detector gave it: more than 50 distinct x values on a banded axis, a vertical bar's temporal axis included."""

from __future__ import annotations

import datetime
from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-TOO-MANY-X-CATEGORIES"

_VERTICAL = {"orientation": "vertical"}


def _rows(n: int, **extra: Any) -> list[dict[str, Any]]:
    return [{"cat": f"c{i}", "val": i, **extra} for i in range(n)]


def _months(n: int) -> list[dict[str, Any]]:
    return [
        {"cat": datetime.date(2019 + i // 12, i % 12 + 1, 1), "val": i * 1.0}
        for i in range(n)
    ]


def _chart(kind: str, **fields: Any) -> dict[str, Any]:
    return {"type": kind, "x": "cat", "y": "val", **fields}


_TABLE: dict[str, Case] = {}
for _n in (49, 50, 51, 60):
    _TABLE[f"vertical bar, {_n} categories"] = (
        _chart("bar", style=_VERTICAL),
        _rows(_n),
    )
_TABLE["line, 51 categories"] = (_chart("line"), _rows(51))
_TABLE["area, 60 categories"] = (_chart("area"), _rows(60))
_TABLE["scatter, 60 categories"] = (_chart("scatter"), _rows(60))
_TABLE["a colored line, 60 categories"] = (
    _chart("line", color="grp"),
    _rows(60, grp="a"),
)
_TABLE["a horizontal bar, 60 categories"] = (
    _chart("bar", style={"orientation": "horizontal"}),
    _rows(60),
)
_TABLE["a pie has no x"] = ({"type": "pie", "theta": "val", "color": "cat"}, _rows(60))
for _n in (50, 51, 76, 200):
    _TABLE[f"vertical bar over {_n} months"] = (
        _chart("bar", style=_VERTICAL),
        _months(_n),
    )
_TABLE["line over 100 months"] = (_chart("line"), _months(100))
_TABLE["vertical bar over 60 numbers"] = (
    _chart("bar", style=_VERTICAL),
    [{"cat": i, "val": i} for i in range(60)],
)
_TABLE["vertical bar over 60 ISO date strings"] = (
    _chart("bar", style=_VERTICAL),
    [{"cat": f"2024-{i // 28 + 1:02d}-{i % 28 + 1:02d}", "val": i} for i in range(60)],
)
_TABLE["a faceted vertical bar, 60 categories"] = (
    _chart("bar", style=_VERTICAL, multiples={"columns": "panel"}),
    _rows(60, panel="p"),
)


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLE[case], _CODE, mode) == recorded("too_many_x_categories")[case]
