"""A torn bar chart over a time-scale date axis is the chart's named error, not a panic."""

from __future__ import annotations

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env

from ..._run import Run, render_run

_YAML = """
title: Torn dated bar
queries:
  q:
    columns: [day, v]
    values:
      - ['2024-01-03', 10]
      - ['2024-02-19', 12]
      - ['2024-03-30', 11]
      - ['2024-05-07', 500]
      - ['2024-06-21', 9]
      - ['2024-08-02', 13]
charts:
  c:
    query: q
    type: bar
    x: day
    y: v
    style:
      orientation: vertical
      outliers:
        median_multiplier: 5
        variant: torn_with_cap
rows:
  - c
"""


def test_a_torn_bar_over_irregular_dates_raises_the_torn_outlier_error(tmp_path):
    result = compile_board(_YAML)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    svg = render_run(result.board, run, format="svg").output
    assert isinstance(svg, str)
    assert "ERR-TORN-OUTLIER-UNSUPPORTED" in svg
