"""A chart whose measure is text, or whose bar rows repeat a key, is an error card, and the warnings its rows earn still fire beside it.

The expected lists (`warnings_beside_text_measure_and_duplicate_rows_main.json`: the chart errors and every warning's
code, path, field and message) are main's own Python output for each board, recorded in the main oracle worktree. On
main only the layered-scale and legend-values warnings fire beside these errors; no other detector speaks. Both routes
(`LEGACY` and `AUTO`) must give the same list."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest
import yaml

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_Case = tuple[dict[str, Any], list[dict[str, Any]]]

_MONTHS = ["Jan", "Feb", "Mar"]
_TEXT = ["5000000", "4800000", "5200000"]
_NUMBERS = [5e6, 4.8e6, 5.2e6]
_RATE = [0.45, 0.55, 0.5]
_LAYER = [{"type": "line", "y": "rate"}]
_CATEGORIES = [f"c{i}" for i in range(60)]
_GROUPS_PQP = [{"g": "p"}, {"g": "q"}, {"g": "p"}]
_GROUPS_PPQ = [{"g": "p"}, {"g": "p"}, {"g": "q"}]
_PERCENT = {"stack": "normalize", "axis_y": {"labels": {"format": ",.0f"}}}
_LEGEND = {"legend": {"values": ["zzz"]}}


def _rows(
    months: list[str],
    revenue: list[Any],
    rate: list[float] | None = None,
    extra: list[dict[str, Any]] | None = None,
) -> list[dict[str, Any]]:
    rows = [{"month": m, "revenue": v} for m, v in zip(months, revenue, strict=True)]
    for row, more in zip(rows, rate or [], strict=False):
        row["rate"] = more
    for row, more in zip(rows, extra or [], strict=False):
        row.update(more)
    return rows


def _bar(**chart: Any) -> dict[str, Any]:
    return {"type": "bar", "x": "month", "y": "revenue", **chart}


_CASES: dict[str, _Case] = {
    "bar text y": (_bar(), _rows(_MONTHS, _TEXT)),
    "line text y": (_bar(type="line"), _rows(_MONTHS, _TEXT)),
    "layered bar text y": (_bar(layers=_LAYER), _rows(_MONTHS, _TEXT, _RATE)),
    "layered line text y": (
        _bar(type="line", layers=_LAYER),
        _rows(_MONTHS, _TEXT, _RATE),
    ),
    "colored bar text y": (
        _bar(color="g"),
        _rows(_MONTHS, _TEXT, extra=_GROUPS_PQP),
    ),
    "bar duplicate rows": (_bar(), _rows(["Jan", "Jan", "Feb"], _NUMBERS)),
    "line duplicate rows": (
        _bar(type="line"),
        _rows(["Jan", "Jan", "Feb"], _NUMBERS),
    ),
    "layered bar duplicate rows": (
        _bar(layers=_LAYER),
        _rows(["Jan", "Jan", "Feb"], _NUMBERS, _RATE),
    ),
    "bar duplicate rows with many series": (
        _bar(color="g"),
        _rows(["Jan", "Jan", "Feb"], _NUMBERS, extra=_GROUPS_PPQ),
    ),
    "bar text y with 60 categories": (
        _bar(),
        _rows(_CATEGORIES, [str(i) for i in range(60)]),
    ),
    "bar text y with 10 colors": (
        _bar(color="g"),
        _rows(
            [f"m{i}" for i in range(10)],
            [str(i) for i in range(10)],
            extra=[{"g": f"series {i}"} for i in range(10)],
        ),
    ),
    "bar text y with unresolved legend values": (
        _bar(color="g", style=_LEGEND),
        _rows(["a", "b", "c"], ["1", "2", "3"], extra=_GROUPS_PQP),
    ),
    "bar text y normalized with a number format": (
        _bar(color="g", style=_PERCENT),
        _rows(["a", "b", "c"], ["1", "2", "3"], extra=_GROUPS_PQP),
    ),
    "bar text y with repeated series words": (
        _bar(color="g"),
        _rows(
            ["a", "b", "c", "d"],
            ["1", "2", "3", "4"],
            extra=[
                {"g": "north region"},
                {"g": "south region"},
                {"g": "east region"},
                {"g": "west region"},
            ],
        ),
    ),
    "bar duplicate rows with 60 categories": (
        _bar(),
        _rows([*_CATEGORIES, "c0"], list(range(61))),
    ),
    "bar duplicate rows with unresolved legend values": (
        _bar(color="g", style=_LEGEND),
        _rows(["a", "a", "b"], [1, 2, 3], extra=_GROUPS_PPQ),
    ),
    "bar duplicate rows normalized with a number format": (
        _bar(color="g", style=_PERCENT),
        _rows(["a", "a", "b"], [1, 2, 3], extra=_GROUPS_PPQ),
    ),
    "bar duplicate rows with repeated series words": (
        _bar(color="g"),
        _rows(
            ["a", "a", "b", "c"],
            [1, 2, 3, 4],
            extra=[
                {"g": "north region"},
                {"g": "north region"},
                {"g": "south region"},
                {"g": "east region"},
            ],
        ),
    ),
}

_MAIN = json.loads(
    (
        Path(__file__).parent
        / "warnings_beside_text_measure_and_duplicate_rows_main.json"
    ).read_text()
)


@pytest.fixture(autouse=True)
def _auto_mode() -> Any:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warnings_beside_the_error_are_what_main_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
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
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    got = {
        "errors": sorted(e.code for e in rendered.chart_errors),
        "warnings": sorted(
            [w.code, w.path, w.field, w.message, dict(w.fields)]
            for w in rendered.warnings
        ),
    }
    assert got == _MAIN[case]
