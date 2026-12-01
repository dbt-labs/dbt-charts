"""End-to-end: WARN-TOO-MANY-COLOR-CATEGORIES surfaces from render() on the whole-board engine and on the
current renderer, for each cartesian family that colors by a category, wide folds included."""

from __future__ import annotations

import datetime
from collections.abc import Iterator
from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ._oracle_table import MODES, Case, found, recorded
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_CODE = "WARN-TOO-MANY-COLOR-CATEGORIES"
_MODES = [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]


def _rows(series: int) -> list[dict[str, Any]]:
    return [
        {"cat": f"c{i % 3}", "month": f"c{i % 3}", "s": f"s{i}", "val": float(i)}
        for i in range(series)
    ]


def _board(chart_type: str) -> str:
    x = "cat" if chart_type != "scatter" else "val"
    extra = "    style:\n      orientation: vertical\n" if chart_type == "bar" else ""
    y = "month" if chart_type == "heatmap" else "val"
    return f"""
width: 1200
charts:
  c1:
    query: q
    type: {chart_type}
    x: {x}
    y: {y}
    color: s
{extra}
rows:
  - c1
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _found(mode: engine_router.EngineMode, board: str, rows: list[dict[str, Any]]):
    engine_router.set_engine_mode(mode)
    result = compile(board)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


@pytest.mark.parametrize("mode", _MODES)
@pytest.mark.parametrize("chart_type", ["bar", "line", "area", "scatter"])
def test_more_series_than_the_palette_reads_warns_once(
    mode: engine_router.EngineMode, chart_type: str
) -> None:
    [found] = _found(mode, _board(chart_type), _rows(20))
    assert (found.chart, found.path, found.field) == ("c1", "charts.c1.color", "s")
    assert "20" in found.message


@pytest.mark.parametrize("mode", _MODES)
@pytest.mark.parametrize("chart_type", ["bar", "line"])
def test_few_series_do_not_warn(
    mode: engine_router.EngineMode, chart_type: str
) -> None:
    assert _found(mode, _board(chart_type), _rows(6)) == []


_FOUR = ["#1f77b4", "#ff7f0e", "#2ca02c", "#d62728"]
_TWELVE = [f"#{i:02x}{i:02x}{i:02x}" for i in range(16, 28)]


def _line(palette: str | list[str] | None = None, **fields: Any) -> dict[str, Any]:
    style = (
        {"color": {"categorical": {"palette": palette}}} if palette is not None else {}
    )
    return {
        "type": "line",
        "x": "x",
        "y": "val",
        "color": "series",
        **({"style": style} if style else {}),
        **fields,
    }


def _series(n: int) -> list[dict[str, Any]]:
    return [{"x": i, "val": i, "series": f"s{i}"} for i in range(n)]


def _wide(lists: int) -> list[dict[str, Any]]:
    return [
        {"x": i, "list": f"l{j}", "a": i, "b": i, "c": i}
        for i in range(3)
        for j in range(lists)
    ]


def _measures(n: int) -> tuple[list[str], list[dict[str, Any]]]:
    names = [f"m{i:02d}" for i in range(n)]
    return names, [{"x": i, **dict.fromkeys(names, i)} for i in range(3)]


_TABLE: dict[str, Case] = {}
for _n in (7, 8, 9, 10, 11, 12, 13, 16):
    _TABLE[f"default palette, {_n} series"] = (_line(), _series(_n))
for _n in (6, 8, 9, 13):
    _TABLE[f"four-color palette, {_n} series"] = (_line(_FOUR), _series(_n))
for _n in (12, 13):
    _TABLE[f"twelve-color palette, {_n} series"] = (_line(_TWELVE), _series(_n))
for _n in (8, 9):
    _TABLE[f"hero-6 palette, {_n} series"] = (_line("hero-6"), _series(_n))
for _n in (2, 20):
    _TABLE[f"empty palette, {_n} series"] = (_line([]), _series(_n))
_TABLE["stacked bar, 9 regions on hero-6"] = (
    {
        "type": "bar",
        "x": "month",
        "y": "v",
        "color": "region",
        "style": {"stack": "zero", "color": {"categorical": {"palette": "hero-6"}}},
    },
    [{"month": "Jan", "region": f"R{i}", "v": 5} for i in range(1, 10)],
)
_TABLE["scatter colored by a number"] = (
    {"type": "scatter", "x": "x", "y": "val", "color": "series"},
    [{"x": i, "val": i, "series": float(i)} for i in range(40)],
)
_TABLE["line colored by a number"] = (
    {"type": "line", "x": "month", "y": "v", "color": "yr"},
    [{"month": "Jan", "yr": 2000 + i, "v": 5} for i in range(20)],
)
_TABLE["line colored by a date"] = (
    _line(color="when"),
    [
        {"x": i, "val": i, "when": datetime.date(2024, i % 12 + 1, i // 12 + 1)}
        for i in range(40)
    ],
)
_TABLE["line colored by ISO date text"] = (
    _line(color="when"),
    [
        {"x": i, "val": i, "when": f"2024-{(i % 12) + 1:02d}-{(i // 12) + 1:02d}"}
        for i in range(40)
    ],
)
_TABLE["bar without color, 40 rows"] = (
    {"type": "bar", "x": "x", "y": "val"},
    _series(40),
)
for _lists in (3, 5):
    _TABLE[f"wide bar by a dimension, {_lists} lists"] = (
        {"type": "bar", "x": "x", "y": ["a", "b", "c"], "color": "list"},
        _wide(_lists),
    )
for _kind in ("bar", "scatter"):
    for _n in (8, 9, 10, 11, 12):
        _names, _rows_ = _measures(_n)
        _TABLE[f"wide {_kind}, {_n} measures"] = (
            {"type": _kind, "x": "x", "y": _names},
            _rows_,
        )
_TABLE["pie, 20 slices"] = (
    {"type": "pie", "theta": "val", "color": "series"},
    _series(20),
)
_TABLE["pie, 6 slices"] = (
    {"type": "pie", "theta": "val", "color": "series"},
    _series(6),
)


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert (
        found(_TABLE[case], _CODE, mode) == recorded("too_many_color_categories")[case]
    )
