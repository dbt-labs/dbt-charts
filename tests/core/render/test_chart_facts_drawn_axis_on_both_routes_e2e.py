"""`ctx.charts[id]` describes the axis a board was drawn with: the engine's own export."""

from __future__ import annotations

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render, renderer
from dbt_charts.core.render.warnings import WarningContext
from dbt_charts.core.render.warnings.chart_facts import ChartFacts

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_YAML = """
title: Probe
charts:
  probe:
    query: q
    x: month
    y: revenue
    color: region
{chart}
rows:
  - height: 200px
    rows:
      - probe
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: {width}
"""

_AREA = """    type: area
    style:
      stack: zero
"""
_BAR = """    type: bar
    style:
      orientation: vertical
      axis_x:
        labels:
          expr: month(datum.value)
"""


def _rows(months: tuple[int, ...]) -> list[dict[str, object]]:
    return [
        {"month": f"2024-{m:02d}-01", "region": region, "revenue": 10 * m}
        for m in months
        for region in ("a", "b")
    ]


def _facts(
    chart: str,
    months: tuple[int, ...],
    monkeypatch: pytest.MonkeyPatch,
    width: int = 800,
) -> ChartFacts:
    seen: list[dict[str, ChartFacts]] = []
    run_all = renderer.run_all

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx.charts)
        return run_all(ctx)

    monkeypatch.setattr(renderer, "run_all", spy)
    result = compile(_YAML.format(chart=chart, width=width))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_rows(months))))
    render(result.board, run.ctx, run.ledger, format="svg")
    return seen[-1]["probe"]


@pytest.mark.parametrize(
    ("chart", "months", "stacks"),
    [
        (_AREA, (1, 2, 3, 4), True),
        # A missing month: the bar's gap fill builds the scaffold row for it.
        (_BAR, (1, 2, 4, 5), False),
    ],
)
def test_the_drawn_axis_is_exported_to_the_chart_facts(
    chart: str,
    months: tuple[int, ...],
    stacks: bool,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    facts = _facts(chart, months, monkeypatch)
    assert facts.axis_x is not None
    assert facts.stacks_series == stacks


@pytest.mark.parametrize("chart", [_AREA, _BAR])
def test_the_measure_axis_pins_are_exported_to_the_chart_facts(
    chart: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    facts = _facts(chart, (1, 2, 3, 4), monkeypatch)
    assert facts.axis_y is not None
    assert facts.axis_y.continuous_scale == "linear"
