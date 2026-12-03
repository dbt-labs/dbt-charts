"""The legend lane's warnings reach `RenderResult.warnings`."""

from __future__ import annotations

from dbt_charts.core.compile import compile
from dbt_charts.core.render import render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_LEGEND_YAML = """
title: Probe
charts:
  c:
    query: q
    type: bar
    x: cat
    y: val
    color: series
    style:
      key:
        legend:
          position:
            edge: bottom
rows:
  - c
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: 200
"""

_CONTRAST_YAML = """
style:
  background: "#FFFFFF"
rows:
  - style:
      background: "#0B1F3A50"
      font:
        color: "#FFFFFF"
    rows:
      - text: Body text here.
"""

_ROWS = [
    {"cat": "a", "series": "s1", "val": 1},
    {"cat": "a", "series": "s2", "val": 2},
]


def _codes(yaml: str) -> set[str]:
    result = compile(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return {w.code for w in rendered.warnings}


def test_a_card_too_narrow_for_its_key_edge_warns() -> None:
    assert "WARN-LEGEND-POSITION-WIDTH-FALLBACK" in _codes(_LEGEND_YAML)


def test_low_contrast_board_text_warns() -> None:
    assert "WARN-LOW-TEXT-CONTRAST" in _codes(_CONTRAST_YAML)
