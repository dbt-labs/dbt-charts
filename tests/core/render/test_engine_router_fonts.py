"""A board the engine draws carries a `<style>` body: the `@font-face`
block naming the font files a host serves, and the emoji rule."""

from __future__ import annotations

from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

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


def test_the_engine_names_the_font_files_a_host_serves(tmp_path: Path) -> None:
    run = Run(_BOARD, build_exec_env(FilesystemProject(tmp_path)))
    svg = render(run.ctx, run.ledger, format="svg").output
    assert isinstance(svg, str)
    assert "/static/fonts/" in svg
    assert svg.count("InterVariable.woff2") == 2, (
        "'Inter Variable' and its alias 'Inter'"
    )
    assert "font-variant-emoji: text" in svg
