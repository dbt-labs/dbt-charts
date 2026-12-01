"""A line that joins across missing periods warns the same under every engine mode, whichever
route the board takes. The current renderer records nothing for this code: the one data
detector words it from `ctx.charts` on both routes."""

from __future__ import annotations

from collections.abc import Iterator
from datetime import date
from typing import Any

import pytest
import yaml

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_YAML = """
title: Probe
charts:
  trend:
    query: q
    type: line
    x: month
    y: revenue
rows:
  - height: 200px
    rows:
      - trend
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: 600
"""

_ROWS = [
    {"month": f"{2024 + (m - 1) // 12}-{(m - 1) % 12 + 1:02d}-01", "revenue": m}
    for m in range(1, 37)
    if m not in (4, 5)
]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _warnings(mode: engine_router.EngineMode) -> list[Diagnostic]:
    engine_router.set_engine_mode(mode)
    result = compile(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == "WARN-LINE-JOINS-MISSING-PERIODS"]


def test_a_line_joining_missing_months_warns_identically_on_both_routes() -> None:
    engine = _warnings(engine_router.EngineMode.AUTO)
    legacy = _warnings(engine_router.EngineMode.LEGACY)
    assert len(engine) == 1
    assert engine == legacy
    assert "2 missing monthly periods" in engine[0].message


def _months(*present: int, y: int | None = 1, **extra: Any) -> list[dict[str, Any]]:
    """Rows for months numbered from 1 (January 2024) through 36 (December 2026)."""
    return [
        {
            "month": date(2024 + (m - 1) // 12, (m - 1) % 12 + 1, 1).isoformat(),
            "n": y,
            **extra,
        }
        for m in present
    ]


def _three_years(*missing: int, **extra: str) -> list[dict[str, Any]]:
    return [
        {**row, **extra}
        for row in _months(*(m for m in range(1, 37) if m not in missing))
    ]


def _days(*days: int) -> list[dict[str, Any]]:
    return [{"month": date(2024, 1, d).isoformat(), "n": 1} for d in days]


_WEEKDAYS = [d for d in range(1, 29) if date(2024, 1, d).weekday() < 5]
_NULL_GAP = _months(1, 2, 3, 6, 7, 8, 9)
_NULL_GAP.insert(3, {"month": "2024-04-01", "n": None})
_NULL_GAP.insert(4, {"month": "2024-05-01", "n": None})
_ONE_NULLED = _three_years(4, 5, 9) + [
    {"month": f"2024-0{m}-01", "n": None} for m in (4, 5)
]
_REGIONS = _three_years(region="EMEA") + _three_years(4, 5, region="APAC")
# (chart fields beyond type/query/x/y, rows, text the one warning must hold; None when silent)
_Expect = tuple[str, ...] | None
_CASES: dict[str, tuple[dict[str, Any], list[dict[str, Any]], _Expect]] = {
    "monthly skips": (
        {},
        _three_years(4, 5),
        (
            "2 missing monthly periods",
            "NULL `n`",
            "every month from 2024-01-01 to 2026-12-01",
            "warnings_ignore: [WARN-LINE-JOINS-MISSING-PERIODS]",
        ),
    ),
    "area": ({"type": "area"}, _three_years(4, 5), ("2 missing monthly periods",)),
    "stacked area draws the gap as zero": (
        {"type": "area", "color": "region", "style": {"stack": "zero"}},
        _months(*range(1, 10), region="EMEA")
        + _months(1, 2, 3, 6, 7, 8, 9, region="APAC"),
        None,
    ),
    "area the engine draws": (
        {"type": "area"},
        [{**row, "n": 10 + i} for i, row in enumerate(_three_years(4, 5))],
        ("2 missing monthly periods",),
    ),
    "unstacked area, several series": (
        {"type": "area", "color": "region", "style": {"stack": "none"}},
        _REGIONS,
        ("2 missing monthly periods",),
    ),
    "complete series": ({}, _months(*range(1, 10)), None),
    "a null row marks the gap": ({}, _NULL_GAP, None),
    "a null row marks only one gap": ({}, _ONE_NULLED, ("1 missing monthly period",)),
    "irregular event dates": (
        {},
        [
            {
                "month": date.fromordinal(date(2024, 3, 1).toordinal() + o).isoformat(),
                "n": 1,
            }
            for o in (0, 2, 7, 10, 17, 18, 27, 31)
        ],
        None,
    ),
    "regular at a coarser step": ({}, _months(1, 3, 5, 7, 9, 11), None),
    "a skipped coarser step": (
        {},
        _months(*(m for m in range(1, 37, 2) if m != 15)),
        ("1 missing 2-month period",),
    ),
    "weekends in a business-day series": ({}, _days(*_WEEKDAYS), None),
    "a missing weekday": (
        {},
        _days(*(d for d in _WEEKDAYS if d != 10)),
        ("1 missing daily period",),
    ),
    "each series on its own rows": (
        {"color": "region"},
        _REGIONS,
        (
            "'APAC': 2 missing monthly periods",
            "crossed with the distinct series values",
        ),
    ),
    "series complete on their own": (
        {"color": "region"},
        _months(1, 3, 5, 7, 9, region="EMEA") + _months(2, 4, 6, 8, region="APAC"),
        None,
    ),
    "a gap the line breaks": ({}, _months(1, 2, 3, 6, 7, 8, 9), None),
    "connect joins every gap": (
        {"style": {"marks": {"line": {"connect": True}}}},
        _months(1, 2, 3, 6, 7, 8, 9),
        ("2 missing monthly periods",),
    ),
    "an area never joins a large gap": (
        {"type": "area"},
        _months(1, 2, 3, 6, 7, 8, 9),
        None,
    ),
    "a bar": ({"type": "bar"}, _months(1, 2, 3, 6, 7, 8, 9), None),
    "a scatter": ({"type": "scatter"}, _months(1, 2, 3, 6, 7, 8, 9), None),
}


def _case_warnings(
    fields: dict[str, Any], rows: list[dict[str, Any]], mode: engine_router.EngineMode
) -> list[Diagnostic]:
    board = {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {
            "c": {"type": "line", "query": "q", "x": "month", "y": "n", **fields}
        },
        "rows": ["c"],
        "width": 600,
    }
    engine_router.set_engine_mode(mode)
    result = compile(yaml.safe_dump(board))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None and rendered.output
    return [w for w in rendered.warnings if w.code == "WARN-LINE-JOINS-MISSING-PERIODS"]


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
@pytest.mark.parametrize("case", sorted(_CASES))
def test_a_line_warns_only_where_it_joins_across_missing_periods(
    case: str, mode: engine_router.EngineMode
) -> None:
    fields, rows, expected = _CASES[case]
    found = _case_warnings(fields, rows, mode)
    if expected is None:
        assert found == []
        return
    (warning,) = found
    assert (warning.chart, warning.path, warning.field) == (
        "c",
        "charts.c.query",
        "month",
    )
    for text in expected:
        assert text in warning.message + (warning.fix or "")


def test_the_engine_draws_a_constant_area_and_a_varied_one() -> None:
    """Both area cases above reach the warning through the engine's own bind."""
    for fields_rows in (_CASES["area"], _CASES["area the engine draws"]):
        fields, rows, _ = fields_rows
        before = engine_router.routing_counts()
        _case_warnings(fields, rows, engine_router.EngineMode.AUTO)
        after = engine_router.routing_counts()
        assert after["engine"] - before["engine"] == 1
