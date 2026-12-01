"""End-to-end: WARN-LEGEND-VALUES-UNRESOLVED on both routes. Each case's warning, or silence, is the Python detector's recorded
output (legend_values_unresolved_main.json): its path, field, message and fix."""

from __future__ import annotations

import datetime
import json
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest
import yaml

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-LEGEND-VALUES-UNRESOLVED"


def _legend(
    values: list[str] | None,
    *,
    hidden: bool = False,
    stack: str | None = None,
    mirror: bool = False,
    key_type: str | None = None,
    **chart: Any,
) -> dict[str, Any]:
    key: dict[str, Any] = {} if values is None else {"legend": {"values": values}}
    if hidden:
        key["visible"] = False
    if key_type:
        key["type"] = key_type
    style = {"key": key} if key else {}
    if stack:
        style["stack"] = stack
    if mirror:
        style["axis_y"] = {"mirror": True}
    return {"style": style, **chart} if style else dict(chart)


_REGIONS = [
    {"month": m, "revenue": 1 + i, "region": r}
    for i, m in enumerate(("Jan", "Feb"))
    for r in ("EMEA", "APAC")
]
_WIDE = [
    {"month": m, "revenue": 1 + i, "cost": 2 + i} for i, m in enumerate(("Jan", "Feb"))
]
_POINTS = [
    {"x": i, "y": i * 2.5, "region": r} for i in range(4) for r in ("EMEA", "APAC")
]
_CELLS = [
    {"x": x, "y": y, "tier": t}
    for x in ("a", "b")
    for y in ("c", "d")
    for t in ("gold",)
]
# name -> (chart fields beyond query, rows)
_CASES: dict[str, tuple[dict[str, Any], list[dict[str, Any]]]] = {
    "a bar entry that matches no series": (
        _legend(["Nowhere"], type="bar", x="month", y="revenue", color="region"),
        _REGIONS,
    ),
    "a bar whose entries all resolve": (
        _legend(["emea"], type="bar", x="month", y="revenue", color="region"),
        _REGIONS,
    ),
    "a line entry that matches no series": (
        _legend(
            ["Nowhere", "APAC"], type="line", x="month", y="revenue", color="region"
        ),
        _REGIONS,
    ),
    "an area entry that matches no series": (
        _legend(["Nowhere"], type="area", x="month", y="revenue", color="region"),
        _REGIONS,
    ),
    "nothing authored": (
        _legend(None, type="bar", x="month", y="revenue", color="region"),
        _REGIONS,
    ),
    "a wide chart entry that matches no measure": (
        _legend(["Nowhere"], type="bar", x="month", y=["revenue", "cost"]),
        _WIDE,
    ),
    "a wide chart whose entries resolve": (
        _legend(["Revenue", "cost"], type="line", x="month", y=["revenue", "cost"]),
        _WIDE,
    ),
    "a scatter entry that matches no series": (
        _legend(["Nowhere"], type="scatter", x="x", y="y", color="region"),
        _POINTS,
    ),
    "a heatmap entry that matches no series": (
        _legend(["Nowhere"], type="heatmap", x="x", y="y", color="tier"),
        _CELLS,
    ),
    "a layered line entry that matches no series": (
        _legend(
            ["Nowhere"],
            type="line",
            x="month",
            y="revenue",
            color="region",
            layers=[{"type": "line", "y": "cost"}],
        ),
        [{**row, "cost": 3} for row in _REGIONS],
    ),
    "a layer's label by its y column": (
        _legend(
            ["cost"],
            type="line",
            x="month",
            y="revenue",
            color="region",
            layers=[{"type": "line", "y": "cost"}],
        ),
        [{**row, "cost": 3} for row in _REGIONS],
    ),
    "a colorless layered chart": (
        _legend(
            ["Nowhere"],
            type="line",
            x="month",
            y="revenue",
            layers=[{"type": "line", "y": "cost"}],
        ),
        _WIDE,
    ),
}

_AB = [
    {"cat": "a", "series": "A", "val": 1, "target": 5},
    {"cat": "a", "series": "B", "val": 2, "target": 5},
]
_TIERS = [{"state_code": "6", "tier": "west"}, {"state_code": "48", "tier": "south"}]
_BANDS = [
    {"lat": 19.6, "lng": -155.5, "band": "a-high"},
    {"lat": 19.7, "lng": -155.4, "band": "b-mid"},
]
_KINDS = [
    {"cat": "a", "value": 10, "target": 5, "kind": "Alpha"},
    {"cat": "b", "value": 12, "target": 6, "kind": "Beta"},
]
_LIST = [
    {"cat": "a", "list": "bugs", "messages": 1, "fixes": 2},
    {"cat": "a", "list": "chores", "messages": 3, "fixes": 4},
]
_COHORTS = [
    {"cat": "a", "cohort": "2024-Q1", "val": 1},
    {"cat": "a", "cohort": "2024-Q2", "val": 2},
]
_AB_CATS = [{"cat": "a", "val": 1, "target": 5}, {"cat": "b", "val": 2, "target": 6}]
_NAMED = [{"cat": "a", "named": 1, "non_named": 2}]
_TARGET_LINE = {"type": "line", "y": "target"}
_OVERLAY = {"type": "bar", "x": "cat", "y": "val", "layers": [_TARGET_LINE]}
_BAR_AB = {"type": "bar", "x": "cat", "y": "val", "color": "series"}
_SCATTER_AB = {"type": "scatter", "x": "cat", "y": "cat", "color": "series"}
# The cases below port what the deleted hand-built detector tests asserted (point_map,
# geoshape, hidden legends, zero rows, a layer with its own query, overlays) and add the
# shapes the engine refuses (a mirrored axis, a layered chart, a wide chart crossed with color).
_GEO = {
    "type": "geoshape",
    "geo": {"source": "us-states"},
    "lookup": "state_code",
    "value": "tier",
}
_POINT_MAP = {
    "type": "point_map",
    "latitude": "lat",
    "longitude": "lng",
    "color": "band",
    "projection": "mercator",
}
_MORE: dict[str, tuple[dict[str, Any], list[dict[str, Any]]]] = {
    "a wide chart crossed with a color dimension, a composite matches nothing": (
        _legend(
            ["bugs - messages", "nope"],
            type="bar",
            x="cat",
            y=["messages", "fixes"],
            color="list",
        ),
        _LIST,
    ),
    "a wide chart crossed with a color dimension, every composite resolves": (
        _legend(
            ["bugs - messages", "bugs - fixes", "chores - messages", "chores - fixes"],
            type="bar",
            x="cat",
            y=["messages", "fixes"],
            color="list",
        ),
        _LIST,
    ),
    "a layered colored bar entry that matches nothing": (
        _legend(["A", "B", "TOTALLY_BOGUS"], **_BAR_AB, layers=[_TARGET_LINE]),
        _AB,
    ),
    "a layer declining its legend entry cannot be named": (
        _legend(
            ["A", "B", "target"], **_BAR_AB, layers=[{**_TARGET_LINE, "key": False}]
        ),
        _AB,
    ),
    "a layer naming its own color field resolves its values": (
        _legend(
            ["A", "B", "East"], **_BAR_AB, layers=[{**_TARGET_LINE, "color": "region"}]
        ),
        [{**r, "region": g} for r, g in zip(_AB, ("East", "West"), strict=True)],
    ),
    "a layer naming its own color field never renders its label": (
        _legend(
            ["A", "B", "Target"],
            **_BAR_AB,
            layers=[{**_TARGET_LINE, "color": "region"}],
        ),
        [{**r, "region": g} for r, g in zip(_AB, ("East", "West"), strict=True)],
    ),
    "a layer with its own query reads that query's rows": (
        _legend(
            ["A", "B", "Diverging"],
            **_BAR_AB,
            layers=[{**_TARGET_LINE, "color": "region", "query": "layer_q"}],
        ),
        _AB,
    ),
    "a wide scatter entry that matches no measure": (
        _legend(["nope"], type="scatter", x="cat", y=["named", "non_named"]),
        _NAMED,
    ),
    "a wide scatter whose entries resolve": (
        _legend(
            ["non named", "named"], type="scatter", x="cat", y=["named", "non_named"]
        ),
        _NAMED,
    ),
    "a scatter overlay on a non-quantitative y": (
        _legend(["A", "B", "target"], **_SCATTER_AB, layers=[_TARGET_LINE]),
        _AB,
    ),
    "a scatter overlay on a non-quantitative y with a layer color": (
        _legend(
            ["A", "B", "X"],
            **_SCATTER_AB,
            layers=[{**_TARGET_LINE, "color": "kind"}],
        ),
        [{**r, "kind": k} for r, k in zip(_AB, ("X", "Y"), strict=True)],
    ),
    "a colorless scatter overlay on a non-quantitative y": (
        _legend(["target"], type="scatter", x="cat", y="cat", layers=[_TARGET_LINE]),
        [{"cat": "a", "target": 30}, {"cat": "b", "target": 32}],
    ),
    "a layered scatter names its series sorted": (
        _legend(
            ["Nowhere"],
            type="scatter",
            x="x",
            y="y",
            color="region",
            layers=[_TARGET_LINE],
        ),
        [
            {"x": i, "y": i * 2.5, "target": 3, "region": r}
            for i in range(2)
            for r in ("Zed", "Alpha", "Mid")
        ],
    ),
    "a layered line names its series sorted": (
        _legend(
            ["Nowhere"],
            type="line",
            x="month",
            y="revenue",
            color="region",
            layers=[{"type": "line", "y": "cost"}],
        ),
        [
            {"month": m, "revenue": 1, "cost": 2, "region": r}
            for m in ("Jan", "Feb")
            for r in ("Zed", "Alpha", "Mid")
        ],
    ),
    "an overlay's author-derived label entry that matches nothing": (
        _legend(["val", "bogus"], **_OVERLAY),
        _AB_CATS,
    ),
    "an overlay's author-derived labels all resolve": (
        _legend(["val"], **_OVERLAY),
        _AB_CATS,
    ),
    "an overlay with zero rows": (_legend(["val", "target"], **_OVERLAY), []),
    "a single-series overlay whose layer binds its own color": (
        _legend(
            ["Gamma", "value"],
            type="bar",
            x="cat",
            y="value",
            layers=[{**_TARGET_LINE, "color": "kind"}],
        ),
        _KINDS,
    ),
    "a single-series overlay whose entries resolve": (
        _legend(
            ["value", "alpha"],
            type="bar",
            x="cat",
            y="value",
            layers=[{**_TARGET_LINE, "color": "kind"}],
        ),
        _KINDS,
    ),
    "a single-series overlay whose layer color is all null": (
        _legend(
            ["Alpha", "Beta"],
            type="bar",
            x="cat",
            y="value",
            layers=[{**_TARGET_LINE, "color": "kind", "label": "Alpha"}],
        ),
        [{**r, "kind": None} for r in _KINDS],
    ),
    "a hidden stacked legend": (
        _legend(["A", "C"], hidden=True, stack="zero", **_BAR_AB),
        _AB,
    ),
    "a hidden grouped bar legend": (
        _legend(["A", "C"], hidden=True, stack="none", **_BAR_AB),
        _AB,
    ),
    "a hidden wide grouped bar legend": (
        _legend(
            ["revenue_usd", "bogus"],
            hidden=True,
            stack="none",
            type="bar",
            x="cat",
            y=["revenue_usd", "cost_usd"],
        ),
        [{"cat": "a", "revenue_usd": 1, "cost_usd": 2}],
    ),
    "a hidden histogram legend": (
        _legend(["A", "bogus"], hidden=True, type="histogram", x="val", color="series"),
        [{"val": 1, "series": "A"}, {"val": 2, "series": "B"}],
    ),
    "a hidden ordinal grouped bar legend": (
        _legend(
            ["2024-Q1", "bogus"],
            hidden=True,
            stack="none",
            type="bar",
            x="cat",
            y="val",
            color="cohort",
        ),
        _COHORTS,
    ),
    "an ordinal date-like color entry that matches nothing": (
        _legend(
            ["2024-Q1", "NOT_A_COHORT"], type="bar", x="cat", y="val", color="cohort"
        ),
        _COHORTS,
    ),
    "a quantitative gradient with an authored tick ladder": (
        _legend(
            ["0", "5000", "10000"], type="heatmap", x="cat", y="cat2", color="series"
        ),
        [
            {"cat": "a", "cat2": "x", "series": 1200.0},
            {"cat": "a", "cat2": "y", "series": 8400.0},
        ],
    ),
    "a geoshape entry that matches nothing": (
        _legend(["west", "bogus"], **_GEO),
        _TIERS,
    ),
    "a geoshape whose entries resolve": (
        _legend(["WEST", "south"], **_GEO),
        _TIERS,
    ),
    "a geoshape over date values normalizes first": (
        _legend(["2024-01-01"], **_GEO),
        [
            {"state_code": "6", "tier": datetime.date(2024, 1, 1)},
            {"state_code": "48", "tier": datetime.date(2024, 2, 1)},
        ],
    ),
    "a point map entry that matches no series": (
        _legend(["b-mid", "bogus"], **_POINT_MAP),
        _BANDS,
    ),
    "a point map whose entries resolve": (
        _legend(["b-mid", "A High"], **_POINT_MAP),
        _BANDS,
    ),
    "a refused line with a legend, an entry that matches no series": (
        _legend(
            ["Nowhere"],
            key_type="legend",
            type="line",
            x="month",
            y="revenue",
            color="region",
            mirror=True,
        ),
        _REGIONS,
    ),
    "a refused area with a legend, an entry that matches no series": (
        _legend(
            ["Nowhere"],
            key_type="legend",
            type="area",
            x="month",
            y="revenue",
            color="region",
            mirror=True,
        ),
        _REGIONS,
    ),
    "a bar layer colored by a number is named by its label": (
        _legend(
            ["A", "B", "Nowhere"],
            **_BAR_AB,
            layers=[{**_TARGET_LINE, "color": "score"}],
        ),
        [{**r, "score": n} for r, n in zip(_AB, (1.5, 2.5), strict=True)],
    ),
    "a mirrored line axis entry that matches no series": (
        _legend(
            ["Nowhere"],
            type="line",
            x="month",
            y="revenue",
            color="region",
            mirror=True,
        ),
        _REGIONS,
    ),
}
_CASES.update(_MORE)
# A layer's own query: the one case whose layer rows differ from the base's.
_LAYER_QUERIES = {
    "a layer with its own query reads that query's rows": {
        "layer_q": [{"target": 5, "region": "Diverging"}]
    }
}
# The default key puts a line's series on a rail, which a card of the tiny width tier gives up for a legend that warns.
_TINY_LINE = _legend(
    ["Nowhere"], type="line", x="month", y="revenue", color="region", mirror=True
)
_WIDTHS: dict[str, int] = {}
for _width in (600, 320, 240, 160):
    _name = f"a refused line with the default key at width {_width}"
    _CASES[_name] = (_TINY_LINE, _REGIONS)
    _WIDTHS[_name] = _width
_LAYERED_COST = [
    {"month": m, "revenue": 1, "cost": 2, "region": r}
    for m in ("Jan", "Feb")
    for r in ("Zed", "Alpha", "Mid")
]
for _kind in ("line", "area"):
    for _width in (600, 320, 160):
        _name = f"a layered {_kind} with a direct key at width {_width}"
        _CASES[_name] = (
            _legend(
                ["Nowhere"],
                key_type="direct",
                type=_kind,
                x="month",
                y="revenue",
                color="region",
                layers=[{"type": "line", "y": "cost"}],
            ),
            _LAYERED_COST,
        )
        _WIDTHS[_name] = _width
    for _width in (600, 320, 160):
        _name = f"a colorless layered {_kind} with a direct key at width {_width}"
        _CASES[_name] = (
            _legend(
                ["Nowhere"],
                key_type="direct",
                type=_kind,
                x="month",
                y="revenue",
                layers=[{"type": "line", "y": "cost"}],
            ),
            [{"month": m, "revenue": 1, "cost": 2} for m in ("Jan", "Feb")],
        )
        _WIDTHS[_name] = _width
    _name = f"a refused {_kind} colored by a number"
    _CASES[_name] = (
        _legend(
            ["Nowhere"],
            key_type="legend",
            type=_kind,
            x="month",
            y="revenue",
            color="score",
            mirror=True,
        ),
        [{**row, "score": 1.5 + i} for i, row in enumerate(_REGIONS)],
    )
# A board with a chart the engine refuses sends every chart through chart-renderer (the `auto` fallback), so a drawable chart that warns
# is seen by the engine's bind and by chart-renderer both: one of them speaks. (The unlayered line is a pin: its default key rails.)
_BESIDE_REFUSED: set[str] = set()
for _kind in ("line", "area"):
    for _layered in (False, True):
        _name = f"a {'layered ' if _layered else ''}{_kind} entry that matches no series, beside a refused chart"
        _CASES[_name] = (
            _legend(
                ["Nowhere"],
                key_type="legend",
                type=_kind,
                x="month",
                y="revenue",
                color="region",
                **({"layers": [{"type": "line", "y": "cost"}]} if _layered else {}),
            ),
            [{**row, "cost": 3} for row in _REGIONS],
        )
        _BESIDE_REFUSED.add(_name)
_REFUSED_COMPANION = _legend(
    None, type="line", x="month", y="revenue", color="region", mirror=True
)
_ORACLE = json.loads(
    (Path(__file__).parent / "legend_values_unresolved_main.json").read_text()
)


def _warnings(
    fields: dict[str, Any],
    rows: list[dict[str, Any]],
    mode: engine_router.EngineMode,
    layer_queries: dict[str, list[dict[str, Any]]] | None = None,
    width: int = 600,
    beside_refused: bool = False,
) -> list[Diagnostic]:
    own = {
        name: {"type": "values", "rows": layer_rows}
        for name, layer_rows in (layer_queries or {}).items()
    }
    # A map's geometry reaches the engine only through the production env, whose `values` query carries the rows.
    geo = fields["type"] == "geoshape"
    board = {
        "queries": {
            "q": {"type": "values", "rows": rows}
            if geo
            else {"sql": "SELECT * FROM t", "source": "test_source"},
            **own,
        },
        "charts": {
            "c": {"query": "q", **fields},
            **({"d": {"query": "q", **_REFUSED_COMPANION}} if beside_refused else {}),
        },
        "rows": ["c", "d"] if beside_refused else ["c"],
        "width": width,
    }
    engine_router.set_engine_mode(mode)
    result = compile(yaml.safe_dump(board))
    assert result.success and result.board is not None, result.errors
    env = (
        build_exec_env(FilesystemProject(Path.cwd()))
        if geo
        else scripted_env(ScriptedBackend(rows))
    )
    run = Run(result.board, env=env)
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None and rendered.output
    return [w for w in rendered.warnings if w.code == _CODE]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warning_is_what_the_python_detector_gave(case: str) -> None:
    fields, rows = _CASES[case]
    for mode in (engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO):
        found = [
            {
                "path": w.path,
                "field": w.field,
                "message": w.message,
                "fix": w.fix,
                "fields": dict(w.fields),
            }
            for w in _warnings(
                fields,
                rows,
                mode,
                _LAYER_QUERIES.get(case),
                _WIDTHS.get(case, 600),
                case in _BESIDE_REFUSED,
            )
        ]
        assert found == ([_ORACLE[case]] if _ORACLE[case] else []), mode
