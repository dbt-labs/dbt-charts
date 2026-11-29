"""A faceted chart's drawn height is the same on both routes.

The composer shrinks a facet's panels only while its probe canvas stays under twice the card's
box, so a rows facet sits on a knife-edge: one pixel of tilted-label reach flips it between the
box and the panels' own height."""

from __future__ import annotations

import re
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_FRUITS = ("apple", "pear", "plum", "fig", "kiwi")


def _board(chart_type: str, months: int, width: int) -> str:
    rows = "\n".join(
        f"      - ['2024-{m:02d}-01', {fruit}, {float(m)}]"
        for fruit in _FRUITS
        for m in range(1, months + 1)
    )
    return f"""\
queries:
  q:
    type: values
    columns: [month, fruit, crates]
    values:
{rows}
charts:
  c:
    query: q
    type: {chart_type}
    x: month
    y: crates
    multiples:
      rows: fruit
rows:
  - c
width: {width}
"""


def _height(yaml: str, mode: engine_router.EngineMode, tmp_path: Path) -> float:
    engine_router.set_engine_mode(mode)
    try:
        result = compile_board(yaml)
        assert result.success and result.board is not None, result.errors
        run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
        svg = render(result.board, run.ctx, run.ledger, format="svg").output
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    assert isinstance(svg, str)
    match = re.search(r'<svg[^>]*height="([\d.]+)"', svg)
    assert match, svg[:300]
    return float(match.group(1))


@pytest.mark.parametrize("chart_type", ["line", "area"])
@pytest.mark.parametrize(
    ("months", "width"), [(12, 260), (12, 250), (12, 270), (6, 260)]
)
def test_a_rows_facet_over_a_tilted_time_axis_is_as_tall_on_the_engine_as_legacy(
    chart_type: str, months: int, width: int, tmp_path: Path
) -> None:
    yaml = _board(chart_type, months, width)
    assert _height(yaml, engine_router.EngineMode.ENGINE, tmp_path) == _height(
        yaml, engine_router.EngineMode.LEGACY, tmp_path
    )
