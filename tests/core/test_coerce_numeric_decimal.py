"""Regression: color scales silently did nothing on decimal.Decimal columns
(BigQuery NUMERIC/BIGNUMERIC, Postgres numeric, Snowflake NUMBER).

A Decimal KPI value paints the same gradient fill as the equal float.
"""

from __future__ import annotations

from datetime import UTC, datetime
from decimal import Decimal

from dbt_charts.core.render import render

from .._run import Run
from .._scripted_env import ScriptedBackend, scripted_env

_KPI_GRADIENT_BOARD = """
queries:
  q:
    sql: SELECT v FROM t
    source: test_source
charts:
  c:
    query: q
    type: kpi
    value: v
    style:
      background:
        column: v
        scale:
          palette:
            - "#000000"
            - "#ffffff"
          domain:
            - 0
            - 1
rows:
  - c
"""


_RENDERED_AT = datetime(2026, 11, 12, 12, 0, tzinfo=UTC)


def _kpi_gradient_svg(cell: Decimal | float) -> str:
    executor = Run(
        _KPI_GRADIENT_BOARD,
        env=scripted_env(ScriptedBackend([{"v": cell}])),
        clock=lambda: _RENDERED_AT,
    )
    output = render(executor.ctx, executor.ledger, format="svg").output
    assert isinstance(output, str)
    return output


class TestKpiBackgroundScaleDecimal:
    def test_gradient_fill_for_decimal(self) -> None:
        """A Decimal value paints the same interpolated fill as the float."""
        assert _kpi_gradient_svg(Decimal("0.4583333333333333")) == _kpi_gradient_svg(
            0.4583333333333333
        )
