"""A chart over weekly rows draws each mark on the day its row is dated, so a Monday row that opens a
month stands on that month's gridline, unless the board's time locale states another first weekday."""

from __future__ import annotations

import re
from datetime import UTC, date, datetime, timedelta
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_FIRST = date(2024, 1, 1)
_ROWS = "".join(
    f"      - ['{_FIRST + timedelta(weeks=week)}', {30 + week % 7}]\n"
    for week in range(28)
)
_YAML = f"""
{{regional}}width: 600
queries:
  q:
    type: values
    columns: [day, price]
    values:
{_ROWS}charts:
  c:
    query: q
    type: line
    x: day
    y: price
rows: [c]
"""
# Row indexes of the Mondays that open a month: 2024-01-01, 2024-04-01, 2024-07-01.
_MONTH_OPENERS = (0, 13, 26)


@pytest.fixture(autouse=True)
def legacy_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)


def _svg(tmp_path: Path, regional: str) -> str:
    result = compile_board(_YAML.format(regional=regional))
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 11, 6, tzinfo=UTC),
    )
    return render(result.board, run.ctx, run.ledger, format="svg").output


def _gaps_to_gridline(svg: str) -> list[float]:
    """For each month-opening Monday row: its mark's x less the nearest gridline's x."""
    grid = [
        float(x)
        for x in re.findall(
            r'<line x1="([-\d.]+)" y1="0.5" x2="[-\d.]+" y2="[-\d.]+"', svg
        )
    ]
    path = re.search(r'class="mark-line role-mark[^>]*>\s*<path d="([^"]+)"', svg)
    assert path is not None
    vertices = [float(x) for x in re.findall(r"[ML]([-\d.]+),", path[1])]
    return [
        min((at - (x - 0.5) for x in grid), key=abs)
        for at in (vertices[row] for row in _MONTH_OPENERS)
    ]


def test_a_monday_row_that_opens_a_month_stands_on_its_gridline(
    tmp_path: Path,
) -> None:
    assert all(abs(gap) <= 0.6 for gap in _gaps_to_gridline(_svg(tmp_path, "")))


def test_a_board_stating_sunday_weeks_keeps_its_rows_on_the_sunday(
    tmp_path: Path,
) -> None:
    regional = "regional:\n  locale:\n    time: en-US\n"
    assert all(gap < -1 for gap in _gaps_to_gridline(_svg(tmp_path, regional)))
