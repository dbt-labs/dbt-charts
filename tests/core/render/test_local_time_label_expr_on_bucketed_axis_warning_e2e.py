"""End-to-end: WARN-LOCAL-TIME-LABEL-EXPR-ON-BUCKETED-AXIS on both routes. Each case's warning, or silence, is the Python
detector's recorded output (local_time_label_expr_on_bucketed_axis_main.json): its path, field, message and fix."""

from __future__ import annotations

import datetime as dt
import json
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest
import yaml

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-LOCAL-TIME-LABEL-EXPR-ON-BUCKETED-AXIS"
_Case = tuple[dict[str, Any], list[dict[str, Any]]]

_TIME_FORMAT = "timeFormat(datum.value, '%b %Y')"
_TO_DATE_FORMAT = "timeFormat(toDate(datum.value), '%b %Y')"


def _chart(
    type_: str,
    expr: str | None,
    time_unit: str | None = "yearmonth",
    *,
    style: dict[str, Any] | None = None,
    x: str = "month",
    y: Any = "val",
    **chart: Any,
) -> dict[str, Any]:
    axis_x: dict[str, Any] = {}
    if time_unit:
        axis_x["time_unit"] = time_unit
    if expr is not None:
        axis_x["labels"] = {"expr": expr}
    return {
        "type": type_,
        "x": x,
        "y": y,
        "style": {"axis_x": axis_x, **(style or {})},
        **chart,
    }


def _months(start: dt.date, count: int, step: int = 1) -> list[str]:
    return [
        dt.date(
            start.year + (start.month - 1 + n * step) // 12,
            (start.month - 1 + n * step) % 12 + 1,
            1,
        ).isoformat()
        for n in range(count)
    ]


_ROWS = [
    {"month": "2024-04-15 00:00:00", "val": 10},
    {"month": "2024-05-15 00:00:00", "val": 20},
    {"month": "2024-06-15 00:00:00", "val": 30},
]
_QUARTERLY = [
    {"month": "2024-02-15 00:00:00", "val": 10},
    {"month": "2024-05-15 00:00:00", "val": 20},
    {"month": "2024-08-15 00:00:00", "val": 30},
]
_COLOR_ROWS = [
    {"month": month, "seg": seg, "val": val}
    for seg, base in (("a", 10), ("b", 15))
    for month, val in zip(
        ("2024-04-15 00:00:00", "2024-05-15 00:00:00", "2024-06-15 00:00:00"),
        (base, base + 10, base + 20),
        strict=True,
    )
]
_DATE_OBJECTS = [
    {"month": dt.date(2024, m, 1), "val": v} for m, v in ((4, 10), (5, 20), (6, 30))
]
_WIDE_DATE_OBJECTS = [
    {"month": dt.date(2024, m, 1), "val_a": a, "val_b": b}
    for m, a, b in ((4, 10, 20), (5, 30, 40), (6, 50, 60))
]
_WIDE_STRINGS = [
    {"month": f"2024-0{m}-15 00:00:00", "val_a": a, "val_b": b}
    for m, a, b in ((4, 10, 20), (5, 30, 40), (6, 50, 60))
]
_YEARS = [{"year": y, "val": v} for y, v in ((2020, 10), (2021, 20), (2022, 30))]
_SPARSE_DAYS = [
    {"day": (dt.date(2023, 1, 1) + dt.timedelta(days=45 * i)).isoformat(), "val": i}
    for i in range(10)
]
_DENSE = [
    {"month": month, "val": i}
    for i, month in enumerate(_months(dt.date(2019, 1, 1), 65))
]
_DENSE_WIDE = [
    {"month": month, "val_a": i, "val_b": i * 2}
    for i, month in enumerate(_months(dt.date(2019, 1, 1), 65))
]
_SPARSE_MONTHS = [
    {"month": month, "val": i}
    for i, month in enumerate(_months(dt.date(2019, 1, 1), 38, step=2))
]
_FACET = {"multiples": {"rows": "region"}}

_CASES: dict[str, _Case] = {
    "area timeFormat on a yearmonth axis": (_chart("area", _TIME_FORMAT), _ROWS),
    "area timeFormat on a yearquarter axis": (
        _chart("area", "timeFormat(datum.value, 'Q%q %Y')", "yearquarter"),
        _QUARTERLY,
    ),
    "silent: area utcFormat": (
        _chart("area", "utcFormat(toDate(datum.value), '%b %Y')"),
        _ROWS,
    ),
    "silent: area on an unbucketed axis": (_chart("area", _TIME_FORMAT, "none"), _ROWS),
    "line with a color series": (
        _chart("line", _TIME_FORMAT, color="seg"),
        _COLOR_ROWS,
    ),
    "silent: monthofyear time part": (
        _chart("area", "timeFormat(datum.value, '%b')", "monthofyear"),
        _ROWS,
    ),
    "bar timeFormat toDate": (_chart("bar", _TO_DATE_FORMAT), _ROWS),
    "area grain detected from the data": (_chart("area", _TIME_FORMAT, None), _ROWS),
    "silent: area with no authored expr": (_chart("area", None), _ROWS),
    "silent: ordinal bar timeFormat without toDate": (
        _chart("bar", _TIME_FORMAT),
        _ROWS,
    ),
    "horizontal bar with toDate": (
        _chart("bar", _TO_DATE_FORMAT, style={"orientation": "horizontal"}),
        _ROWS,
    ),
    "silent: horizontal bar without toDate": (
        _chart("bar", _TIME_FORMAT, style={"orientation": "horizontal"}),
        _ROWS,
    ),
    "line year accessor": (_chart("line", "'FY' + year(datum.value)"), _ROWS),
    "silent: single-quoted literal naming month(": (
        _chart("line", "datum.index + ' month(s) in'"),
        _ROWS,
    ),
    "silent: double-quoted literal naming month(": (
        _chart("line", 'datum.index + " month(s) in"'),
        _ROWS,
    ),
    "silent: scatter": (_chart("scatter", _TIME_FORMAT), _ROWS),
    "line month accessor": (_chart("line", "'M' + month(datum.value)"), _ROWS),
    "bar over the bucket budget on a fine grain": (
        _chart("bar", "'M' + month(datum.value)", None, x="day"),
        _SPARSE_DAYS,
    ),
    "line date accessor": (_chart("line", "'D' + date(datum.value)"), _ROWS),
    "line quarter accessor": (
        _chart("line", "'Q' + (quarter(datum.value) + 1)", "yearquarter"),
        _QUARTERLY,
    ),
    "line day accessor": (_chart("line", "day(datum.value)"), _ROWS),
    "silent: utcmonth": (_chart("line", "utcmonth(datum.value)"), _ROWS),
    "silent: utcyear": (_chart("line", "utcyear(datum.value)"), _ROWS),
    "silent: utcdate": (_chart("line", "utcdate(datum.value)"), _ROWS),
    "silent: utcquarter": (_chart("line", "utcquarter(datum.value)"), _ROWS),
    "bar python date objects with toDate": (
        _chart("bar", _TO_DATE_FORMAT),
        _DATE_OBJECTS,
    ),
    "silent: horizontal bar over the density threshold without toDate": (
        _chart("bar", _TIME_FORMAT, style={"orientation": "horizontal"}),
        _DENSE,
    ),
    "silent: non-date x with toDate": (
        _chart("bar", _TO_DATE_FORMAT),
        [
            {"month": m, "val": v}
            for m, v in (("alpha", 10), ("beta", 20), ("gamma", 30))
        ],
    ),
    "line integer year x detected": (
        _chart("line", "'FY' + year(datum.value)", None, x="year"),
        _YEARS,
    ),
    "bar integer year x authored year with toDate": (
        _chart("bar", "timeFormat(toDate(datum.value), '%Y')", "year", x="year"),
        _YEARS,
    ),
    "sparse bar after the gap fill crosses the density threshold": (
        _chart("bar", _TIME_FORMAT),
        _SPARSE_MONTHS,
    ),
    "wide bar python date objects with toDate": (
        _chart("bar", _TO_DATE_FORMAT, y=["val_a", "val_b"]),
        _WIDE_DATE_OBJECTS,
    ),
    "wide bar datetime strings with toDate": (
        _chart("bar", _TO_DATE_FORMAT, y=["val_a", "val_b"]),
        _WIDE_STRINGS,
    ),
    "wide vertical bar over the density threshold": (
        _chart("bar", _TIME_FORMAT, y=["val_a", "val_b"]),
        _DENSE_WIDE,
    ),
    "silent: step line timeFormat": (
        _chart("line", _TIME_FORMAT, style={"marks": {"line": {"curve": "step"}}}),
        _ROWS,
    ),
    "step line month accessor": (
        _chart(
            "line",
            "'M' + month(datum.value)",
            style={"marks": {"line": {"curve": "step"}}},
        ),
        _ROWS,
    ),
    "wide step line year accessor": (
        _chart(
            "line",
            "year(datum.value)",
            y=["val_a", "val_b"],
            style={"marks": {"line": {"curve": "step"}}},
        ),
        _WIDE_STRINGS,
    ),
    "silent: step area timeFormat": (
        _chart("area", _TIME_FORMAT, style={"marks": {"area": {"curve": "step"}}}),
        _ROWS,
    ),
    "wide step area year accessor": (
        _chart(
            "area",
            "year(datum.value)",
            y=["val_a", "val_b"],
            style={"marks": {"area": {"curve": "step"}}},
        ),
        _WIDE_STRINGS,
    ),
    "silent: histogram": (
        {
            "type": "histogram",
            "x": "year",
            "style": {
                "axis_x": {
                    "time_unit": "year",
                    "labels": {"expr": "timeFormat(toDate(datum.value), '%Y')"},
                }
            },
        },
        _YEARS,
    ),
    "silent: heatmap": (
        {
            "type": "heatmap",
            "x": "month",
            "y": "cat",
            "color": "val",
            "style": {
                "axis_x": {
                    "time_unit": "yearmonth",
                    "labels": {"expr": _TO_DATE_FORMAT},
                }
            },
        },
        [{"month": f"2024-0{m}-01", "cat": "A", "val": m * 10} for m in (4, 5, 6)],
    ),
    "silent: an impossible calendar day": (
        _chart("line", "year(datum.value)", None, x="x"),
        [{"x": "2024-01-01", "val": 10}, {"x": "2024-02-30", "val": 20}],
    ),
    "silent: faceted panels ordinal while pooled looks temporal": (
        _chart("bar", _TIME_FORMAT, None, **_FACET),
        [
            {"month": f"{year}-{m:02d}-01", "region": region, "val": 5}
            for region, year in (("A", 2000), ("B", 2020))
            for m in range(1, 7)
        ],
    ),
    "silent: faceted dense daily panels on a fine grain": (
        _chart("bar", _TIME_FORMAT, None, x="day", **_FACET),
        [
            {
                "day": (start + dt.timedelta(days=i)).isoformat(),
                "region": region,
                "val": 5,
            }
            for region, start in (
                ("A", dt.date(2000, 1, 1)),
                ("B", dt.date(2020, 1, 1)),
            )
            for i in range(60)
        ],
    ),
    "silent: faceted interleaved rows with a labeled x": (
        _chart("bar", _TIME_FORMAT, None, **_FACET),
        [
            {"month": f"{month} {year}", "region": region, "val": 5}
            for month in ("Jan", "Feb", "Mar", "Apr", "May", "Jun")
            for region, year in (("A", 2000), ("B", 2020))
        ],
    ),
    "faceted line on a bucketed month": (
        _chart("line", "'M' + month(datum.value)", **_FACET),
        [
            {"month": month, "region": region, "val": 5}
            for region in ("A", "B")
            for month in ("2024-04-15", "2024-05-15", "2024-06-15")
        ],
    ),
    "bar with a line layer": (
        _chart("bar", _TO_DATE_FORMAT, layers=[{"type": "line", "y": "val"}]),
        _ROWS,
    ),
    "line with a line layer": (
        _chart(
            "line", "'M' + month(datum.value)", layers=[{"type": "line", "y": "val"}]
        ),
        _ROWS,
    ),
}

_ORACLE = json.loads(
    (
        Path(__file__).parent / "local_time_label_expr_on_bucketed_axis_main.json"
    ).read_text()
)

# Boards the engine refuses: AUTO sends them to chart-renderer, so they pin the refused path.
_REFUSED: set[str] = {
    "silent: an impossible calendar day",
    "wide step area year accessor",
    "wide step line year accessor",
}


def _warnings(
    case: str, mode: engine_router.EngineMode
) -> tuple[list[Diagnostic], bool]:
    fields, rows = _CASES[case]
    board = {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {"c": {"query": "q", **fields}},
        "rows": ["c"],
    }
    engine_router.set_engine_mode(mode)
    result = compile(yaml.safe_dump(board))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    before = engine_router.routing_counts()["fallback"]
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    refused = engine_router.routing_counts()["fallback"] > before
    return [w for w in rendered.warnings if w.code == _CODE], refused


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warning_is_what_the_python_detector_gave(case: str) -> None:
    for mode in (engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO):
        warnings, refused = _warnings(case, mode)
        found = [
            {
                "path": w.path,
                "field": w.field,
                "message": w.message,
                "fix": w.fix,
                "fields": dict(w.fields),
            }
            for w in warnings
        ]
        assert found == ([_ORACLE[case]] if _ORACLE[case] else []), mode
        if mode is engine_router.EngineMode.AUTO:
            assert refused == (case in _REFUSED)
