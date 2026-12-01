"""End-to-end: WARN-LAYER-DATA-OUTSIDE-DOMAIN surfaces from render() for a
layer whose authored y domain cuts off some of its own data."""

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

_CODE = "WARN-LAYER-DATA-OUTSIDE-DOMAIN"

_ROWS = [
    {"month": "2026-01", "revenue": 5.0, "temp": 250},
    {"month": "2026-02", "revenue": 6.0, "temp": 167},
    {"month": "2026-03", "revenue": 5.5, "temp": 280},
]

_YAML = """
title: Probe
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    layers:
      - type: line
        y: temp
        axis_y:
          {position}
          scale:
            domain: {domain}
            clip: {clip}
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - c
"""


def _codes(domain: str, clip: str, position: str = "position: right") -> list:
    return _warnings(_YAML.format(domain=domain, clip=clip, position=position))


def _warnings(board_yaml: str) -> list:
    result = compile(board_yaml)
    assert result.success and result.board is not None, result.errors
    registry = scripted_env(ScriptedBackend(_ROWS))
    executor = Run(result.board, env=registry)
    rendered = render(result.board, executor.ctx, executor.ledger, format="svg")
    assert rendered.board_error is None and rendered.output
    return [w for w in rendered.warnings if w.code == _CODE]


def test_fires_when_domain_excludes_data() -> None:
    (w,) = _codes("[230, 290]", "true")
    assert w.chart == "c"
    assert w.path == "charts.c.layers.0.axis_y.scale.domain"


@pytest.mark.parametrize(
    ("domain", "clip"), [("[230, 290]", "false"), ("[100, 300]", "true")]
)
def test_silent_when_unclipped_or_in_range(domain: str, clip: str) -> None:
    assert _codes(domain, clip) == []


def test_silent_on_shared_scale_layer() -> None:
    """No `position` means the layer shares the base y scale; its domain is never honored."""
    assert (
        _codes("[230, 290]", "true", position="grid:\n            visible: true") == []
    )


def test_fires_on_unpinned_layer_when_a_sibling_pins_a_side() -> None:
    """One layer pinning a side makes every layer independent, so the unpinned
    layer's domain is honored (and clipped) too."""
    board_yaml = _YAML.replace(
        "    layers:\n",
        "    layers:\n      - type: line\n        y: revenue\n"
        "        axis_y:\n          position: right\n",
    ).format(domain="[230, 290]", clip="true", position="title: Temp")
    (w,) = _warnings(board_yaml)
    assert w.path == "charts.c.layers.1.axis_y.scale.domain"


@pytest.mark.parametrize("domain", ["[]", "[230]", "[1, 2, 3]"])
def test_domain_must_be_a_pair(domain: str) -> None:
    result = compile(
        _YAML.format(domain=domain, clip="true", position="position: right")
    )
    assert not result.success
    assert any("domain" in str(e) for e in result.errors)


# The table below holds main's own Python detector output for each board (path, field, message, fix),
# recorded in the main oracle worktree; both routes must give it.
_TABLE_ROWS = [
    {"month": "2026-01", "revenue": 5.0, "temp": 250, "g": "a"},
    {"month": "2026-02", "revenue": 6.0, "temp": 167, "g": "a"},
    {"month": "2026-03", "revenue": 5.5, "temp": 280, "g": "a"},
]


def _axis(domain, position="right", clip=True):
    axis = {"scale": {"domain": domain, "clip": clip}}
    if position:
        axis["position"] = position
    return axis


def _layered(base="line", layers=None, **chart):
    return {
        "type": base,
        "x": "month",
        "y": "revenue",
        "layers": layers if layers is not None else [],
        **chart,
    }


_CASES: dict[str, tuple[dict[str, Any], list[dict[str, Any]]]] = {
    "a clipped line layer cut by its domain": (
        _layered(layers=[{"type": "line", "y": "temp", "axis_y": _axis([230, 290])}]),
        _TABLE_ROWS,
    ),
    "silent: an unclipped layer": (
        _layered(
            layers=[
                {"type": "line", "y": "temp", "axis_y": _axis([230, 290], clip=False)}
            ]
        ),
        _TABLE_ROWS,
    ),
    "silent: data inside the domain": (
        _layered(layers=[{"type": "line", "y": "temp", "axis_y": _axis([100, 300])}]),
        _TABLE_ROWS,
    ),
    "silent: a layer on the shared scale": (
        _layered(
            layers=[
                {
                    "type": "line",
                    "y": "temp",
                    "axis_y": _axis([230, 290], position=None),
                }
            ]
        ),
        _TABLE_ROWS,
    ),
    "an unpinned layer beside a pinned sibling": (
        _layered(
            layers=[
                {"type": "line", "y": "revenue", "axis_y": {"position": "right"}},
                {
                    "type": "line",
                    "y": "temp",
                    "axis_y": _axis([230, 290], position=None),
                },
            ]
        ),
        _TABLE_ROWS,
    ),
    "a bar base with a clipped line layer": (
        _layered(
            "bar", layers=[{"type": "line", "y": "temp", "axis_y": _axis([230, 290])}]
        ),
        _TABLE_ROWS,
    ),
    "a line base with a clipped scatter layer": (
        _layered(
            layers=[{"type": "scatter", "y": "temp", "axis_y": _axis([230, 290])}]
        ),
        _TABLE_ROWS,
    ),
    "a line base with a clipped bar layer": (
        _layered(layers=[{"type": "bar", "y": "temp", "axis_y": _axis([230, 290])}]),
        _TABLE_ROWS,
    ),
    "an area base with a clipped line layer": (
        _layered(
            "area", layers=[{"type": "line", "y": "temp", "axis_y": _axis([230, 290])}]
        ),
        _TABLE_ROWS,
    ),
    "a scatter base with a clipped line layer": (
        _layered(
            "scatter",
            layers=[{"type": "line", "y": "temp", "axis_y": _axis([230, 290])}],
        ),
        _TABLE_ROWS,
    ),
    "two layers on one column under two domains": (
        _layered(
            layers=[
                {"type": "line", "y": "temp", "axis_y": _axis([230, 290], "right")},
                {"type": "line", "y": "temp", "axis_y": _axis([200, 270], "left")},
            ]
        ),
        _TABLE_ROWS,
    ),
    "a layer left by its own domain on the left": (
        _layered(
            layers=[{"type": "line", "y": "temp", "axis_y": _axis([230, 290], "left")}]
        ),
        _TABLE_ROWS,
    ),
    "the base's own pinned domain cutting its data": (
        _layered(
            layers=[{"type": "line", "y": "revenue"}],
            style={"axis_y": {"scale": {"continuous": {"domain": [5.2, 5.8]}}}},
        ),
        _TABLE_ROWS,
    ),
    "a colored line with a clipped layer": (
        _layered(
            color="g",
            layers=[{"type": "line", "y": "temp", "axis_y": _axis([230, 290])}],
        ),
        _TABLE_ROWS,
    ),
    "a descending domain": (
        _layered(layers=[{"type": "line", "y": "temp", "axis_y": _axis([290, 230])}]),
        _TABLE_ROWS,
    ),
}


_MAIN = json.loads(
    (Path(__file__).parent / "layer_data_outside_domain_main.json").read_text()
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
        "width": 700,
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
        }
        for w in rendered.warnings
        if w.code == _CODE
    ]
    assert got == _MAIN[case]
