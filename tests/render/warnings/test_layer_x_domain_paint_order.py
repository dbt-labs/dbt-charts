"""WARN-LAYER-X-DOMAIN-PAINT-ORDER reaches RenderResult.warnings, anchored on x.

The engine declines to reorder a shared x domain whose layer-only categories the
base states no order for, and raises one warning per chart carrying the count,
the sampled values and the x field.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, rows_by_sql, scripted_env

_CODE = "WARN-LAYER-X-DOMAIN-PAINT-ORDER"

_BASE_ROWS = [
    {"month": "Jan", "revenue": 100.0},
    {"month": "Mar", "revenue": 120.0},
    {"month": "May", "revenue": 140.0},
]

_BOARD = """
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


def _warnings(layer_months: list[str]) -> list[Diagnostic]:
    layer_rows = [{"month": m, "target": 90.0} for m in layer_months]
    backend = ScriptedBackend(
        side_effect=rows_by_sql(
            {
                "SELECT * FROM base_t": _BASE_ROWS,
                "SELECT * FROM overlay_t": layer_rows,
            }
        )
    )
    run = Run(_BOARD, env=scripted_env(backend))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_layer_only_categories_name_the_count_and_the_x_field() -> None:
    (warning,) = _warnings(["Feb", "Apr"])
    assert warning.chart == "revenue"
    assert warning.field == "month"
    assert warning.path == "charts.revenue.x"
    assert "2 x categories ('Feb', 'Apr')" in warning.message


def test_one_layer_only_category_reads_singular() -> None:
    (warning,) = _warnings(["Feb"])
    assert "1 x category ('Feb')" in warning.message


def test_a_layer_that_adds_no_categories_is_silent() -> None:
    assert _warnings(["Jan", "Mar"]) == []
