"""A donut's sizing warnings reach `RenderResult.warnings`."""

from __future__ import annotations

from dbt_charts.core.compile import compile
from dbt_charts.core.render import render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_YAML = """
title: Probe
charts:
  donut:
    query: q
    type: donut
    theta: amount
    color: category
    total:
      label: Total
    style:
      inner_radius: 0.6
      marks:
        slice:
          labels:
            where: "false"
      total:
        value:
          format: integer
          font:
            size: 18
rows:
  - donut
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: 200
"""

_ROWS = [{"category": "a", "amount": 113135}, {"category": "b", "amount": 1}]


def _codes() -> set[str]:
    result = compile(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return {w.code for w in rendered.warnings}


def test_a_total_wider_than_its_hole_warns() -> None:
    assert "WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS" in _codes()
