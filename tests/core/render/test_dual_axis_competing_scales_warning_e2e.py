"""End-to-end: WARN-DUAL-AXIS-COMPETING-SCALES surfaces from render() for a
layer pinned to its own y-axis side.

Proves the full seam — board text -> render() -> RenderResult.warnings — from a
real board, with the engine raising and wording the warning.
"""

from __future__ import annotations

from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-DUAL-AXIS-COMPETING-SCALES"

_ROWS = [
    {"month": "2026-01", "revenue": 5.0, "headcount": 40},
    {"month": "2026-02", "revenue": 6.0, "headcount": 44},
    {"month": "2026-03", "revenue": 5.5, "headcount": 47},
]

_YAML = """
title: Probe
charts:
  dual:
    query: q
    type: bar
    x: month
    y: revenue
    layers:
      - type: line
        y: headcount
        axis_y:
          position: right
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
rows:
  - dual
"""


def test_fires_for_layer_pinned_to_its_own_axis() -> None:
    mock_registry = scripted_env(ScriptedBackend(_ROWS))
    executor = Run(
        _YAML,
        env=mock_registry,
    )

    rendered = render(executor.ctx, executor.ledger, format="svg")

    assert rendered.board_error is None and rendered.output
    (w,) = [w for w in rendered.warnings if w.code == _CODE]
    assert w.chart == "dual"
    assert w.path == "charts.dual.layers.0.axis_y.position"
