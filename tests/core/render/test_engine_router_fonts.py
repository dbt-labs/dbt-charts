"""A board the engine draws carries the current renderer's `<style>` body: the `@font-face`
block naming the font files a host serves, and the emoji rule."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_BOARD = """\
queries:
  q:
    columns: [revenue]
    values:
      - [100]
rows:
  - query: q
    type: kpi
    value: revenue
"""


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def test_the_engine_names_the_font_files_a_host_serves(tmp_path: Path) -> None:
    result = compile_board(_BOARD)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    before = engine_router.routing_counts()["engine"]
    svg = render(result.board, run.ctx, run.ledger, format="svg").output
    assert engine_router.routing_counts()["engine"] == before + 1
    assert isinstance(svg, str)
    assert "/static/fonts/" in svg
    assert svg.count("InterVariable.woff2") == 1
    assert "font-variant-emoji: text" in svg
