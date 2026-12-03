"""A crowded or tied endpoint-label rail's warning reaches `RenderResult.warnings`."""

from __future__ import annotations

import pytest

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
  rail:
    query: q
    type: line
    x: month
    y: revenue
    color: region
    style:
      key:
        direct:
          position: end
rows:
  - height: 90px
    rows:
      - rail
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: 600
"""


def _rows(ends: list[int]) -> list[dict[str, object]]:
    return [
        {"month": month, "region": f"R{i}", "revenue": end}
        for month in ("Jan", "Feb")
        for i, end in enumerate(ends)
    ]


def _codes(ends: list[int]) -> set[str]:
    result = compile(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_rows(ends))))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return {w.code for w in rendered.warnings}


@pytest.mark.parametrize(
    ("code", "ends"),
    [
        ("WARN-ENDPOINT-LABEL-GAP-OVERFLOW", [10, 20, 30, 40, 50, 60]),
        ("WARN-ENDPOINT-LABEL-RAIL-TIED", [50, 50, 50, 50]),
    ],
)
def test_a_degraded_rail_warns(code: str, ends: list[int]) -> None:
    assert code in _codes(ends)
