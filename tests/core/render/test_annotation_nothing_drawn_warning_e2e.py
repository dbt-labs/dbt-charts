"""An annotation that draws nothing warns once, whichever route draws the board.

The expected warnings (`annotation_nothing_drawn_main.json`: path, field, message, fix and related
locations, or silence) are main's own Python detector output for each board, recorded in the main
oracle worktree. Both routes (`LEGACY` and `AUTO`) must give the same list."""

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

_CODE = "WARN-ANNOTATION-NOTHING-DRAWN"
_TREND = {"type": "trend", "fit": "linear()"}
_MONTHS = [{"month": f"2024-{m:02d}-01", "revenue": float(m)} for m in range(1, 7)]
_Case = tuple[dict[str, Any], list[dict[str, Any]]]

_CASES: dict[str, _Case] = {
    "a trend over a single-row line": (
        {"type": "line", "x": "month", "y": "revenue", "annotations": [_TREND]},
        [{"month": "2024-01-01", "revenue": 1.0}],
    ),
    "a trend over a single-point scatter": (
        {"type": "scatter", "x": "n", "y": "revenue", "annotations": [_TREND]},
        [{"n": 1.0, "revenue": 1.0}],
    ),
    "a trend over a single-bar chart": (
        {"type": "bar", "x": "month", "y": "revenue", "annotations": [_TREND]},
        [{"month": "a", "revenue": 1.0}],
    ),
    "a trend over a series of one point": (
        {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "color": "g",
            "annotations": [_TREND],
        },
        [
            {"month": "2024-01-01", "revenue": 1.0, "g": "a"},
            {"month": "2024-02-01", "revenue": 2.0, "g": "a"},
            {"month": "2024-01-01", "revenue": 3.0, "g": "b"},
        ],
    ),
    "a rule off a log axis": (
        {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "style": {"axis_y": {"scale": {"continuous": {"type": "log"}}}},
            "annotations": [{"type": "rule", "y": 1000}],
        },
        _MONTHS,
    ),
    "a rule on the plot": (
        {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "annotations": [{"type": "rule", "y": 3}],
        },
        _MONTHS,
    ),
    "a trend over enough points": (
        {"type": "line", "x": "month", "y": "revenue", "annotations": [_TREND]},
        _MONTHS,
    ),
}

_PANELS = [
    {"month": f"2024-0{m}-01", "revenue": float(m), "g": "a"} for m in range(1, 4)
] + [{"month": "2024-01-01", "revenue": 1.0, "g": "b"}]
_POINTS = [{"n": float(m), "revenue": float(m), "g": "a"} for m in range(1, 4)] + [
    {"n": 1.0, "revenue": 1.0, "g": "b"}
]


def _panels(scale: str, **chart: Any) -> dict[str, Any]:
    return {"multiples": {"rows": "g", "scale": scale}, **chart}


_LOG = {"axis_y": {"scale": {"continuous": {"type": "log"}}}}
_CASES.update(
    {
        f"a trend in a panel of one row, {scale} panels": (
            _panels(
                scale,
                type="line",
                x="month",
                y="revenue",
                annotations=[_TREND],
            ),
            _PANELS,
        )
        for scale in ("independent", "shared")
    }
    | {
        f"a rule off a log axis, {scale} panels": (
            _panels(
                scale,
                type="line",
                x="month",
                y="revenue",
                style=_LOG,
                annotations=[{"type": "rule", "y": 1000}],
            ),
            _PANELS,
        )
        for scale in ("independent", "shared")
    }
    | {
        f"a trend over a one-point scatter panel, {scale} panels": (
            _panels(scale, type="scatter", x="n", y="revenue", annotations=[_TREND]),
            _POINTS,
        )
        for scale in ("independent", "shared")
    }
)

_MAIN = json.loads(
    (Path(__file__).parent / "annotation_nothing_drawn_main.json").read_text()
)


@pytest.fixture(autouse=True)
def _auto_mode() -> Any:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    fields, rows = _CASES[case]
    board = {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {"c": {"query": "q", **fields}},
        "rows": ["c"],
        "width": 600,
    }
    engine_router.set_engine_mode(mode)
    result = compile(yaml.safe_dump(board))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    got = [
        {
            "path": w.path,
            "field": w.field,
            "message": w.message,
            "fix": w.fix,
            "fields": dict(w.fields),
            "related": [[r.path, r.message] for r in w.related],
        }
        for w in rendered.warnings
        if w.code == _CODE
    ]
    assert got == _MAIN[case]
