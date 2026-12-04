"""WARN-AXIS-LABEL-COLLISION reaches RenderResult.warnings, anchored on the x key.

The engine decides the collision where it lays out the x axis, after skipping
and tilting labels has run out of room; these tests render a board and read the
finished warning.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-AXIS-LABEL-COLLISION"

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  c1:
    query: q
    type: scatter
    x: segment
    y: revenue
rows:
  - c1
width: 600
"""


def _warnings(n_segments: int) -> list[Diagnostic]:
    rows = [
        {"segment": f"Segment {i:02}", "revenue": i * 10} for i in range(n_segments)
    ]
    run = Run(_BOARD, env=scripted_env(ScriptedBackend(rows)))
    return list(render(run.ctx, run.ledger, format="svg").warnings)


def test_fires_when_axis_labels_collide() -> None:
    (warning,) = [w for w in _warnings(80) if w.code == _CODE]
    assert warning.chart == "c1"
    assert warning.path == "charts.c1.x"
    assert warning.field == "segment"
    assert "segment" in warning.message
    assert warning.fix


def test_no_fire_when_the_labels_fit() -> None:
    assert _CODE not in {w.code for w in _warnings(3)}
