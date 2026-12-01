"""End-to-end: WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH on both routes. Each case's warning, or silence, is the Python
detector's recorded output (layered_chart_shared_y_axis_scale_mismatch_main.json): its path, field, message, fix and related
location. The cases carry every behavior the deleted unit tests asserted, plus the boards the engine refuses."""

from __future__ import annotations

import json
from collections.abc import Iterator
from decimal import Decimal
from pathlib import Path
from typing import Any

import pytest
import yaml

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH"
_Case = tuple[dict[str, Any], list[dict[str, Any]]]
_MONTHS = ["Jan", "Feb", "Mar"]


def _chart(y: Any = "sales", *layers: dict[str, Any], **chart: Any) -> dict[str, Any]:
    return {
        "type": "bar",
        "x": "month",
        "y": y,
        "layers": [{"type": "line", **layer} for layer in layers],
        **chart,
    }


def _line(y: Any = "sales", *layers: dict[str, Any], **chart: Any) -> dict[str, Any]:
    return _chart(y, *layers, **{"type": "line", **chart})


def _rows(**series: list[Any]) -> list[dict[str, Any]]:
    return [
        {"month": month, **{name: values[i] for name, values in series.items()}}
        for i, month in enumerate(
            ["Jan", "Feb", "Mar", "Apr"][: len(next(iter(series.values())))]
        )
    ]


_SALES = [42.0, 60.0, 78.0]


def _two(second: str, values: list[float]) -> list[dict[str, Any]]:
    return _rows(sales=_SALES, **{second: values})


def _domain(*bounds: float) -> dict[str, Any]:
    return {"axis_y": {"scale": {"continuous": {"domain": list(bounds)}}}}


_REVENUE = _rows(
    revenue=[5_000_000.0, 4_800_000.0, 5_200_000.0], rate=[0.45, 0.55, 0.5]
)
_PIN = {"axis_y": {"position": "right"}}

_CASES: dict[str, _Case] = {
    "a bar and a line at wildly different scales": (
        _chart("revenue", {"y": "rate"}),
        _REVENUE,
    ),
    "silent: a layer pins its own axis": (
        _chart("revenue", {"y": "rate", **_PIN}),
        _REVENUE,
    ),
    "silent: both series at a million": (
        _chart("revenue", {"y": "profit"}),
        _rows(
            revenue=[1_000_000.0, 1_100_000.0, 1_050_000.0],
            profit=[900_000.0, 950_000.0, 1_000_000.0],
        ),
    ),
    "silent: no layers": (_chart("revenue"), _REVENUE),
    "two layers, the small one named": (
        _chart("revenue", {"y": "count"}, {"type": "area", "y": "profit"}),
        _rows(
            revenue=[1_000_000.0, 1_100_000.0, 950_000.0],
            count=[10.0, 12.0, 8.0],
            profit=[1_050_000.0, 950_000.0, 1_000_000.0],
        ),
    ),
    "symmetric signed data": (
        _chart("pnl", {"y": "rate"}),
        _rows(
            pnl=[-100_000.0, -50_000.0, 50_000.0, 100_000.0],
            rate=[0.5, 0.4, 0.6, 0.5],
        ),
    ),
    "twelve months with long column names": (
        _chart("revenue_annual_recurring_revenue", {"y": "arr"}),
        [
            {
                "month": f"2026-{m:02d}",
                "revenue_annual_recurring_revenue": 1_000_000.0 * m,
                "arr": 5.0 * m,
            }
            for m in range(1, 13)
        ],
    ),
    "a decimal measure beside a float": (
        _chart("revenue", {"y": "rate"}),
        _rows(
            revenue=[Decimal("5000000"), Decimal("4800000"), Decimal("5200000")],
            rate=[0.45, 0.55, 0.5],
        ),
    ),
    "the advice never suggests a dual axis": (
        _chart("revenue", {"y": "rate"}),
        _rows(revenue=[100_000.0, 180_000.0], rate=[0.02, 0.03]),
    ),
    "fires: a bar and a line fifteen to one": (
        _chart("sales", {"y": "conv"}),
        _two("conv", [2.6, 3.4, 4.6]),
    ),
    "fires: two lines fifteen to one": (
        _line("sales", {"y": "conv"}),
        _two("conv", [2.6, 3.4, 4.6]),
    ),
    "silent: a shared-scale layer": (
        _chart("sales", {"y": "margin"}),
        _two("margin", [20.0, 28.0, 35.0]),
    ),
    "silent: a constant target over bars": (
        _chart("sales", {"y": "target"}),
        _two("target", [60.0, 60.0, 60.0]),
    ),
    "silent: a steady bar under a larger line": (
        _chart("sales", {"y": "profit"}),
        _rows(sales=[4_800_000.0, 5_000_000.0], profit=[6_000_000.0, 6_100_000.0]),
    ),
    "silent: overlapping lines": (
        _line("sales", {"y": "avg"}),
        _two("avg", [50.0, 60.0, 70.0]),
    ),
    "silent: a constant target over a zoomed line": (
        _line("sales", {"y": "target"}),
        _two("target", [60.0, 60.0, 60.0]),
    ),
    "silent: an authored domain the small series fills": (
        _line("sales", {"y": "conv"}, style=_domain(0, 6)),
        _two("conv", [2.6, 3.4, 4.6]),
    ),
    "silent: a log axis": (
        _line(
            "sales",
            {"y": "conv"},
            style={"axis_y": {"scale": {"continuous": {"type": "log"}}}},
        ),
        _rows(sales=[1.0, 100.0, 1000.0], conv=[2.0, 3.0, 5.0]),
    ),
    "fires: a layer topping out at four of a hundred": (
        _chart("sales", {"y": "conv"}),
        _rows(sales=[100.0, 90.0], conv=[2.0, 4.0]),
    ),
    "silent: a layer topping out at eight of a hundred": (
        _chart("sales", {"y": "conv"}),
        _rows(sales=[100.0, 90.0], conv=[4.0, 8.0]),
    ),
    "a bar measured on the axis it renders": (
        _chart("sales", {"y": "conv"}),
        _rows(sales=[50.0, 95.0], conv=[5.5, 5.9]),
    ),
    "silent: a pinned layer beside an unpinned small one": (
        _chart("sales", {"y": "conv"}, {"y": "margin", **_PIN}),
        _rows(sales=[100.0, 90.0], conv=[2.0, 3.0], margin=[40.0, 50.0]),
    ),
    "silent: a goal line tracking its bars on an authored domain": (
        _line("change", {"y": "goal"}, style=_domain(-5, 15)),
        _rows(change=[2.9, 4.1, 5.4], goal=[4.6, 4.9, 5.1]),
    ),
    "silent: a goal line beside a zoomed line": (
        _line("sales", {"y": "goal"}),
        _two("goal", [58.0, 60.0, 62.0]),
    ),
    "silent: a target just above a zoomed line's floor": (
        _line("sales", {"y": "target"}),
        _two("target", [43.0, 43.0, 43.0]),
    ),
    "silent: a target just above a rounded tick floor": (
        _line("sales", {"y": "target"}, style=_domain(40, 80)),
        _rows(sales=[41.0, 60.0, 79.0], target=[40.5, 40.5, 40.5]),
    ),
    "a layer with its own query": (
        _chart("revenue", {"y": "rate", "query": "q2"}),
        _rows(revenue=[5_000_000.0, 4_800_000.0, 5_200_000.0]),
    ),
    "silent: a layer query at the same scale": (
        _chart("revenue", {"y": "profit", "query": "q2"}),
        _rows(revenue=[5_000_000.0, 4_800_000.0]),
    ),
    "layer queries reusing one column name": (
        _chart("value", {"y": "value", "query": "q2"}),
        _rows(value=[5_000_000.0, 5.2e6]),
    ),
    "silent: a layer query that fails": (
        _chart("revenue", {"y": "rate", "query": "q2"}),
        _rows(revenue=[5_000_000.0, 4_800_000.0], rate=[0.45, 0.55]),
    ),
    "silent: a layer query pinning its axis": (
        _chart("revenue", {"y": "rate", "query": "q2", **_PIN}),
        _rows(revenue=[5_000_000.0, 4_800_000.0]),
    ),
    "an area base": (
        _chart("revenue", {"y": "rate"}, type="area"),
        _REVENUE,
    ),
    "a scatter base": (
        {
            "type": "scatter",
            "x": "size",
            "y": "revenue",
            "layers": [{"type": "line", "y": "rate"}],
        },
        [
            {"size": s, "revenue": r, "rate": c}
            for s, r, c in ((1, 5_000_000.0, 0.45), (2, 4_800_000.0, 0.55))
        ],
    ),
    "a horizontal bar": (
        _chart("revenue", {"y": "rate"}, style={"orientation": "horizontal"}),
        _REVENUE,
    ),
    "a stacked bar over a color": (
        {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "color": "region",
            "style": {"stack": "zero"},
            "layers": [{"type": "line", "y": "rate"}],
        },
        [
            {"month": m, "region": r, "revenue": 1_000_000.0 * (i + 1), "rate": 0.5}
            for m in _MONTHS
            for i, r in enumerate(("east", "west"))
        ],
    ),
    "a normalized stack": (
        {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "color": "region",
            "style": {"stack": "normalize"},
            "layers": [{"type": "line", "y": "rate"}],
        },
        [
            {"month": m, "region": r, "revenue": 1_000_000.0 * (i + 1), "rate": 0.5}
            for m in _MONTHS
            for i, r in enumerate(("east", "west"))
        ],
    ),
    "a wide base": (
        {
            "type": "bar",
            "x": "month",
            "y": ["revenue", "cost"],
            "layers": [{"type": "line", "y": "rate"}],
        },
        _rows(revenue=[5e6, 4e6], cost=[3e6, 2e6], rate=[0.4, 0.5]),
    ),
    "a faceted bar and line": (
        {
            **_chart("revenue", {"y": "rate"}),
            "multiples": {"columns": "tier"},
        },
        [
            {"month": m, "tier": t, **{k: v for k, v in r.items() if k != "month"}}
            for t in ("free", "paid")
            for m, r in zip(_MONTHS, _REVENUE, strict=True)
        ],
    ),
    "an all-null layer column": (
        _chart("revenue", {"y": "rate"}),
        _rows(revenue=[5e6, 4e6], rate=[None, None]),
    ),
    "a constant series on a flat axis": (
        _chart("revenue", {"y": "rate"}),
        _rows(revenue=[0.0, 0.0], rate=[0.0, 0.0]),
    ),
    "a normalized area with a layer": (
        {
            "type": "area",
            "x": "month",
            "y": "revenue",
            "color": "region",
            "style": {"stack": "normalize"},
            "layers": [{"type": "line", "y": "rate"}],
        },
        [
            {"month": m, "region": r, "revenue": 1_000_000.0 * (i + 1), "rate": 0.5}
            for m in _MONTHS
            for i, r in enumerate(("east", "west"))
        ],
    ),
    "a horizontal normalized stack with a layer": (
        {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "color": "region",
            "style": {"stack": "normalize", "orientation": "horizontal"},
            "layers": [{"type": "line", "y": "rate"}],
        },
        [
            {"month": m, "region": r, "revenue": 1_000_000.0 * (i + 1), "rate": 0.5}
            for m in _MONTHS
            for i, r in enumerate(("east", "west"))
        ],
    ),
    "a y label expression": (
        _chart(
            "revenue",
            {"y": "rate"},
            style={"axis_y": {"labels": {"expr": "datum.value + 'x'"}}},
        ),
        _REVENUE,
    ),
    "an integer and a float x": (
        _chart("revenue", {"y": "rate"}),
        [
            {"month": 1, "revenue": 5e6, "rate": 0.4},
            {"month": 1.5, "revenue": 4e6, "rate": 0.5},
        ],
    ),
    "a horizontal bar with a colored area layer": (
        _chart(
            "revenue",
            {"type": "area", "y": "rate", "color": "region"},
            color="region",
            style={"orientation": "horizontal"},
        ),
        [{**row, "region": r} for row in _REVENUE for r in ("a", "b")],
    ),
    "a bar torn at an outlier": (
        _chart(
            "revenue",
            {"y": "rate"},
            style={"outliers": {"variant": "torn_with_cap"}},
        ),
        _rows(revenue=[5e6, 4e6, 1e8], rate=[0.4, 0.5, 0.6]),
    ),
    "a mirrored line axis": (
        _line("revenue", {"y": "rate"}, style={"axis_y": {"mirror": True}}),
        _REVENUE,
    ),
    "an all-negative pair": (
        _chart("revenue", {"y": "rate"}),
        _rows(revenue=[-5e6, -4e6], rate=[-0.4, -0.5]),
    ),
}

# A layer's own query: the rows the board's `type: values` query returns.
_LAYER_QUERIES: dict[str, list[dict[str, Any]]] = {
    "a layer with its own query": _rows(rate=[0.45, 0.55, 0.5]),
    "silent: a layer query at the same scale": _rows(profit=[4_500_000.0, 4_900_000.0]),
    "layer queries reusing one column name": _rows(value=[0.45, 0.55]),
    "silent: a layer query pinning its axis": _rows(rate=[0.45, 0.55]),
}

_ORACLE = json.loads(
    (
        Path(__file__).parent / "layered_chart_shared_y_axis_scale_mismatch_main.json"
    ).read_text()
)

# Boards the engine refuses: AUTO sends them to chart-renderer, so they pin the refused path.
_REFUSED: set[str] = {
    "an all-null layer column",
}


_FAILING = {"silent: a layer query that fails"}


def _answer(_source: Any, query: Any) -> list[dict[str, Any]]:
    if "FAILS" in str(query):
        raise RuntimeError("no such table")
    return _CASES["silent: a layer query that fails"][1]


def _warnings(
    case: str, mode: engine_router.EngineMode
) -> tuple[list[Diagnostic], bool]:
    fields, rows = _CASES[case]
    own: dict[str, Any] = {}
    if case in _LAYER_QUERIES:
        own = {"q2": {"type": "values", "rows": _LAYER_QUERIES[case]}}
    elif case in _FAILING:
        own = {"q2": {"sql": "SELECT FAILS", "source": "test_source"}}
    board = {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}, **own},
        "charts": {"c": {"query": "q", **fields}},
        "rows": ["c"],
    }
    engine_router.set_engine_mode(mode)
    result = compile(yaml.safe_dump(board))
    assert result.success and result.board is not None, result.errors
    backend = (
        ScriptedBackend(side_effect=_answer)
        if case in _FAILING
        else ScriptedBackend(rows)
    )
    run = Run(result.board, env=scripted_env(backend))
    before = engine_router.routing_counts()["fallback"]
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    refused = engine_router.routing_counts()["fallback"] > before
    assert rendered.board_error is None and rendered.output
    return [w for w in rendered.warnings if w.code == _CODE], refused


def _wire(warning: Diagnostic) -> dict[str, Any]:
    return {
        "path": warning.path,
        "field": warning.field,
        "message": warning.message,
        "fix": warning.fix,
        "fields": dict(warning.fields),
        "related": [[r.path, r.message] for r in warning.related],
    }


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warning_is_what_the_python_detector_gave(case: str) -> None:
    for mode in (engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO):
        warnings, refused = _warnings(case, mode)
        assert [_wire(w) for w in warnings] == (
            [_ORACLE[case]] if _ORACLE[case] else []
        ), mode
        if mode is engine_router.EngineMode.AUTO:
            assert refused == (case in _REFUSED)
