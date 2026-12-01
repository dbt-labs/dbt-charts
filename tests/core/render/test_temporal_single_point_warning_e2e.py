"""End-to-end: WARN-TEMPORAL-SINGLE-POINT surfaces from render() on both routes exactly as main's
Python detector gave it: a line or area chart whose temporal x holds exactly one row."""

from __future__ import annotations

import datetime
from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-TEMPORAL-SINGLE-POINT"


def _line(kind: str = "line", x: str = "date", **fields: Any) -> dict[str, Any]:
    return {"type": kind, "x": x, "y": "value", **fields}


def _days(count: int, **extra: Any) -> list[dict[str, Any]]:
    return [
        {"date": datetime.date(2024, 1, i + 1), "value": i * 10, **extra}
        for i in range(count)
    ]


_TABLE: dict[str, Case] = {
    "line, one dated row": (_line(), _days(1)),
    "area, one dated row": (_line("area"), _days(1)),
    "line, one datetime row": (
        _line(),
        [{"date": datetime.datetime(2024, 1, 1, 9, 30), "value": 42}],
    ),
    "line, one row of ISO date text": (_line(), [{"date": "2024-01-01", "value": 42}]),
    "area, one row of ISO date text": (
        _line("area"),
        [{"date": "2024-01-01", "value": 42}],
    ),
    "line, two dated rows": (_line(), _days(2)),
    "line, ten dated rows": (_line(), _days(10)),
    "line, ten rows of ISO date text": (
        _line(),
        [{"date": f"2024-01-{i:02d}", "value": i * 10} for i in range(1, 11)],
    ),
    "line, one ordinal row": (_line(x="category"), [{"category": "A", "value": 10}]),
    "line, one numeric row": (_line(x="n"), [{"n": 3, "value": 10}]),
    "bar, one dated row": (_line("bar"), _days(1)),
    "scatter, one dated row": (_line("scatter"), _days(1)),
    "line, zero rows": (_line(), []),
    "a colored line, one row": (_line(color="grp"), _days(1, grp="a")),
    "a wide line, one row": (_line(y=["value", "other"]), _days(1, other=1)),
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLE[case], _CODE, mode) == recorded("temporal_single_point")[case]
