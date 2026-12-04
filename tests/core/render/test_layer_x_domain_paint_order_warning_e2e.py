"""End-to-end: a layer whose own query contributes x categories the base never
returns, on an axis with no derivable order, pins a paint-order domain and
fires an advisory warning.

Proves the full seam — board text -> render() -> RenderResult.warnings.
"""

from __future__ import annotations

from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, rows_by_sql, scripted_env

_CODE = "WARN-LAYER-X-DOMAIN-PAINT-ORDER"

_BASE_ROWS = [
    {"month": "Jan", "revenue": 100.0},
    {"month": "Mar", "revenue": 120.0},
    {"month": "May", "revenue": 140.0},
]
# Month abbreviations are not dates and not numbers — nothing can order them,
# so the layer-only categories can only be appended in paint order.
_DISJOINT_LAYER_ROWS = [
    {"month": "Feb", "target": 90.0},
    {"month": "Apr", "target": 110.0},
    {"month": "Jun", "target": 130.0},
]
# Same categories as the base: the union is the base's own domain, nothing is
# appended, and there is no ambiguity to report.
_COVERED_LAYER_ROWS = [
    {"month": "Jan", "target": 90.0},
    {"month": "Mar", "target": 110.0},
    {"month": "May", "target": 130.0},
]

_BOARD = """
title: Layered months
charts:
  revenue:
    query: base
    type: bar
    x: month
    y: revenue
    layers:
      - type: line
        query: overlay
        y: target
queries:
  base:
    sql: SELECT * FROM base_t
    source: test_source
  overlay:
    sql: SELECT * FROM overlay_t
    source: test_source
rows:
  - revenue
"""


def _make_executor(board: str, layer_rows: list[dict]) -> Run:
    backend = ScriptedBackend(
        side_effect=rows_by_sql(
            {
                "SELECT * FROM base_t": _BASE_ROWS,
                "SELECT * FROM overlay_t": layer_rows,
            }
        )
    )
    return Run(board, env=scripted_env(backend))


def _render(layer_rows: list[dict]):
    executor = _make_executor(_BOARD, layer_rows)
    return render(executor.ctx, executor.ledger, format="svg")


def test_layer_only_categories_on_an_unorderable_axis_warn() -> None:
    render_result = _render(_DISJOINT_LAYER_ROWS)

    codes = {w.code for w in render_result.warnings}
    assert _CODE in codes, (
        "the overlay query contributes Feb/Apr/Jun, which the base never "
        "returns and nothing can order — the axis is paint-ordered and the "
        "warning must reach RenderResult.warnings"
    )
    warning = next(w for w in render_result.warnings if w.code == _CODE)
    assert warning.chart == "revenue"
    assert "month" in warning.message
    assert warning.fix


def test_a_layer_that_adds_no_categories_is_silent() -> None:
    render_result = _render(_COVERED_LAYER_ROWS)

    codes = {w.code for w in render_result.warnings}
    assert _CODE not in codes
