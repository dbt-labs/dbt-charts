"""End-to-end: WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE on both routes. Each case's warning, or silence, is the Python
detector's recorded output (normalize_percent_format_reads_raw_value_main.json): its path, field, message and fix. Where main's message
printed the format as the repr of its ResolvedFormat object (a production bug), the expected message names the quoted spec and the
file keeps main's text beside it as `main_verbatim`, not asserted."""

from __future__ import annotations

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

_CODE = "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE"
_Case = tuple[dict[str, Any], list[dict[str, Any]]]


def _bar(
    fmt: str | None = "percent_whole", stack: str = "normalize", **chart: Any
) -> dict[str, Any]:
    style: dict[str, Any] = {"stack": stack}
    if fmt:
        style["axis_y"] = {"labels": {"format": fmt}}
    return {
        "type": "bar",
        "x": "x",
        "y": "val",
        "color": "series",
        "style": style,
        **chart,
    }


def _counts() -> list[dict[str, Any]]:
    return [
        {"x": "Aug 25", "series": "bugs", "val": 20},
        {"x": "Aug 25", "series": "hackers", "val": 60},
        {"x": "Sep 25", "series": "bugs", "val": 40},
        {"x": "Sep 25", "series": "hackers", "val": 40},
    ]


def _shares() -> list[dict[str, Any]]:
    return [
        {"x": "Aug 25", "series": "bugs", "val": 0.25},
        {"x": "Aug 25", "series": "hackers", "val": 0.75},
        {"x": "Sep 25", "series": "bugs", "val": 0.5},
        {"x": "Sep 25", "series": "hackers", "val": 0.5},
    ]


def _pair(second: float, first: float = 0.25) -> list[dict[str, Any]]:
    return [
        {"x": "Aug 25", "series": "bugs", "val": first},
        {"x": "Aug 25", "series": "hackers", "val": second},
    ]


def _tiers(values: dict[str, tuple[float, float]]) -> list[dict[str, Any]]:
    """Per tier (and panel): the two series' values."""
    return [
        {"x": "Aug 25", "series": series, "tier": tier, "val": val}
        for tier, pair in values.items()
        for series, val in zip(("bugs", "hackers"), pair, strict=True)
    ]


_WIDE_ROWS = [
    {"x": "Aug 25", "bugs": 20, "hackers": 60},
    {"x": "Sep 25", "bugs": 40, "hackers": 40},
]
_WIDE_TIERS = [
    {"x": "Aug 25", "tier": tier, "bugs": 20, "hackers": 60}
    for tier in ("free", "paid")
]
_WIDE_STYLE = {"axis_y": {"labels": {"format": "percent_whole"}}, "stack": "normalize"}
_FACETS = {"multiples": {"columns": "tier"}}

_CASES: dict[str, _Case] = {
    "raw counts under a percent format": (_bar(), _counts()),
    "a .0% spec": (_bar(".0%"), _counts()),
    "a normalized area": ({**_bar(), "type": "area"}, _counts()),
    "wide measures summed across the list": (
        {"type": "bar", "x": "x", "y": ["bugs", "hackers"], "style": _WIDE_STYLE},
        _WIDE_ROWS,
    ),
    "wide measures faceted on their own color column": (
        {
            "type": "bar",
            "x": "x",
            "y": ["bugs", "hackers"],
            "color": "tier",
            "style": _WIDE_STYLE,
            **_FACETS,
        },
        _WIDE_TIERS,
    ),
    "a panel whose group is not a share": (
        _bar(**_FACETS),
        _tiers({"free": (20, 20), "paid": (20, 20)}),
    ),
    "the first failing panel names its total": (
        _bar(**_FACETS),
        _tiers({"free": (0.5, 0.5), "paid": (3, 4), "zzz": (5, 6)}),
    ),
    "a row-and-column grid in first-appearance order": (
        _bar(multiples={"rows": "tier", "columns": "band"}),
        [
            {"x": "Aug 25", "series": s, "tier": t, "band": b, "val": v}
            for t, b, v in (("b", "y", 7), ("a", "x", 5), ("b", "x", 9))
            for s in ("bugs", "hackers")
        ],
    ),
    "numeric strings and a null in the measure": (
        _bar(),
        [
            {"x": "Aug 25", "series": "bugs", "val": "30"},
            {"x": "Aug 25", "series": "hackers", "val": None},
            {"x": "Aug 25", "series": "crashes", "val": 10},
        ],
    ),
    "an integer and a float x share a group": (
        _bar(),
        [
            {"x": 1, "series": "bugs", "val": 10},
            {"x": 1.0, "series": "hackers", "val": 20},
        ],
    ),
    "a signed group totaling a count": (
        _bar(),
        [
            {"x": "Aug 25", "series": "bugs", "val": 100},
            {"x": "Aug 25", "series": "hackers", "val": -99.5},
        ],
    ),
    "a per-mille measure": (_bar(), _pair(0.008, 0.0)),
    "a colorless normalized bar": (
        {"type": "bar", "x": "x", "y": "val", "style": _bar()["style"]},
        [{"x": "Aug 25", "val": 20}, {"x": "Sep 25", "val": 30}],
    ),
    "a horizontal normalized stack": (
        {**_bar(), "style": {**_bar()["style"], "orientation": "horizontal"}},
        _counts(),
    ),
    "a horizontal normalized stack with a layer": (
        {
            **_bar(),
            "style": {**_bar()["style"], "orientation": "horizontal"},
            "layers": [{"type": "line", "y": "val"}],
        },
        _counts(),
    ),
    "a normalized bar with a layer": (
        {**_bar(), "layers": [{"type": "line", "y": "val"}]},
        _counts(),
    ),
    "a normalized area with a layer": (
        {**_bar(), "type": "area", "layers": [{"type": "line", "y": "val"}]},
        _counts(),
    ),
    "a normalized area under multiples": (
        {**_bar(**_FACETS), "type": "area"},
        _tiers({"free": (20, 20), "paid": (20, 20)}),
    ),
    "a wide bar crossed with a color dimension and a null cell": (
        {
            "type": "bar",
            "x": "x",
            "y": ["bugs", "hackers"],
            "color": "tier",
            "style": _WIDE_STYLE,
        },
        [
            {"x": "Aug 25", "tier": "free", "bugs": 20, "hackers": 60},
            {"x": "Aug 25", "tier": None, "bugs": 500, "hackers": 600},
        ],
    ),
    "silent: shares summing to one": (_bar(), _shares()),
    "silent: a currency format": (_bar("currency_whole"), _counts()),
    "silent: no format": (_bar(None), _counts()),
    "silent: an absolute stack": (_bar(stack="zero"), _counts()),
    "silent: each panel sums to one": (
        _bar(**_FACETS),
        _tiers({"free": (0.25, 0.75), "paid": (0.25, 0.75)}),
    ),
    "silent: inside the rounding tolerance": (_bar(), _pair(0.79)),
    "fires: past the rounding tolerance": (_bar(), _pair(0.9)),
    "silent: a group totaling zero": (
        _bar(),
        [
            *_pair(0.75),
            {"x": "Sep 25", "series": "bugs", "val": 0},
            {"x": "Sep 25", "series": "hackers", "val": 0},
        ],
    ),
    "silent: a group cancelling to a float remainder": (
        _bar(),
        [
            {"x": "Aug 25", "series": "bugs", "val": 0.1},
            {"x": "Aug 25", "series": "hackers", "val": 0.2},
            {"x": "Aug 25", "series": "crashes", "val": -0.3},
        ],
    ),
    "silent: no group has a numeric value": (
        _bar(),
        [{"x": "Aug 25", "series": s, "val": None} for s in ("bugs", "hackers")],
    ),
}

# The format authored on the query, not the axis.
_QUERY_FORMATS: dict[str, dict[str, Any]] = {
    "the query's formats door": {"val": "percent_whole"},
    "an area under the query's formats door": {"val": "percent_whole"},
    "a wide chart under the query's formats door": {"bugs": "percent_whole"},
    "a wide chart whose measures declare the same format": {
        "bugs": "percent_whole",
        "hackers": "percent_whole",
    },
}
_CASES["the query's formats door"] = (
    {
        "type": "bar",
        "x": "x",
        "y": "val",
        "color": "series",
        "style": {"stack": "normalize"},
    },
    _counts(),
)

_CASES["a wide chart under the query's formats door"] = (
    {
        "type": "bar",
        "x": "x",
        "y": ["bugs", "hackers"],
        "style": {"stack": "normalize"},
    },
    _WIDE_ROWS,
)

_CASES["a wide chart whose measures declare the same format"] = _CASES[
    "a wide chart under the query's formats door"
]

_CASES["an area under the query's formats door"] = (
    {
        "type": "area",
        "x": "x",
        "y": "val",
        "color": "series",
        "style": {"stack": "normalize"},
    },
    _counts(),
)

_ORACLE = json.loads(
    (
        Path(__file__).parent / "normalize_percent_format_reads_raw_value_main.json"
    ).read_text()
)

# Boards the engine refuses: AUTO sends them to chart-renderer, so they pin the refused path.
_REFUSED: set[str] = {
    "an integer and a float x share a group",
    "silent: no group has a numeric value",
    "wide measures faceted on their own color column",
}


def _warnings(
    case: str, mode: engine_router.EngineMode
) -> tuple[list[Diagnostic], bool]:
    fields, rows = _CASES[case]
    board = {
        "queries": {
            "q": {
                "sql": "SELECT * FROM t",
                "source": "test_source",
                **({"formats": _QUERY_FORMATS[case]} if case in _QUERY_FORMATS else {}),
            }
        },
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
    assert rendered.board_error is None and rendered.output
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
        expected = {
            k: v for k, v in (_ORACLE[case] or {}).items() if k != "main_verbatim"
        }
        assert found == ([expected] if expected else []), mode
        if mode is engine_router.EngineMode.AUTO:
            assert refused == (case in _REFUSED)
