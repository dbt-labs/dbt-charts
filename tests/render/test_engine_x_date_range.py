"""The date range a bar's `filter_date_range` is proven to bound its x to reaches the engine, which pins a continuous time scale to it."""

from __future__ import annotations

import re
from datetime import UTC, datetime
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from .._run import Run

_BOARD = """
source: data.csv
variables:
  date_range:
    input: daterange
    default:
      - "2023-10-01"
      - "2024-09-30"
queries:
  q:
    dialect: duckdb
    sql: |
      SELECT DATE_TRUNC('month', date) AS month, SUM(revenue) AS revenue
      FROM data
      WHERE {{ filter_date_range('date', date_range) }}
      GROUP BY 1
      ORDER BY 1
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      orientation: vertical
      axis_x:
        type: temporal
rows: [c]
theme: clarity
style:
  footer:
    visible: false
  timestamp:
    visible: false
"""

_CSV = "date,revenue\n" + "\n".join(
    f"2024-0{month}-15,{month * 10}" for month in range(1, 7)
)


def _labels(mode: engine_router.EngineMode, tmp_path: Path) -> list[str]:
    (tmp_path / "data.csv").write_text(_CSV, encoding="utf-8")
    (tmp_path / "dbt_charts.yml").write_text("", encoding="utf-8")
    engine_router.set_engine_mode(mode)
    try:
        project = FilesystemProject(tmp_path)
        result = compile_board(
            _BOARD, base_dir=project.directory(), project_sources=project.sources
        )
        assert result.success and result.board is not None, result.errors
        run = Run(
            result.board,
            build_exec_env(project),
            clock=lambda: datetime(2026, 11, 11, tzinfo=UTC),
        )
        rendered = render(result.board, run.ctx, run.ledger, format="svg")
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    assert "ERR-ENGINE-REFUSED" not in rendered.output, rendered.output[:400]
    return re.findall(r'<text[^>]*fill="#626366"[^>]*>([^<]*)</text>', rendered.output)


@pytest.mark.parametrize("month", ["Oct", "Sep"])
def test_the_range_a_filter_proves_spans_the_time_axis_as_production_draws_it(
    month: str, tmp_path: Path
) -> None:
    engine = _labels(engine_router.EngineMode.ENGINE, tmp_path)
    legacy = _labels(engine_router.EngineMode.LEGACY, tmp_path)
    assert month in legacy, legacy
    assert engine == legacy, (engine, legacy)
