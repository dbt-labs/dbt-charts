"""The authored paths a board's SVG stamps (`data-authored-path`) are where an editor
clicks back into the YAML: an inline chart is stamped with its item's path, and a chart
or variable another file declares is stamped with none."""

from __future__ import annotations

import re
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run


def stamps(tmp_path: Path, yaml: str, base_dir: Path | None = None) -> list[str]:
    result = compile_board(
        yaml,
        base_dir=FilesystemProject(base_dir).directory() if base_dir else None,
    )
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    output = render(result.board, run.ctx, run.ledger, format="svg").output
    assert isinstance(output, str)
    return sorted(set(re.findall(r'data-authored-path="([^"]+)"', output)))


_GRID = """
queries:
  q:
    columns: [revenue]
    values:
      - [100]
grid:
  columns: 2
  items:
    - item:
        query: q
        type: kpi
        value: revenue
"""


def test_an_inline_chart_in_a_grid_is_stamped_with_its_items_path(
    tmp_path: Path,
) -> None:
    assert "grid.items.0" in stamps(tmp_path, _GRID)


_SHARED = """
queries:
  q:
    columns: [revenue]
    values:
      - [100]
variables:
  region:
    input: text
    label: Region
charts:
  z:
    query: q
    type: kpi
    value: revenue
"""

_REFERRING = """
title: Borrowing
variables:
  region: shared.yml.variables.region
charts:
  z: shared.yml.charts.z
rows: [z]
"""


def test_a_board_that_borrows_from_another_file_is_drawn_by_the_engine_without_a_handle_for_it(
    tmp_path: Path,
) -> None:
    (tmp_path / "shared.yml").write_text(_SHARED)
    found = stamps(tmp_path, _REFERRING, base_dir=tmp_path)
    assert not [p for p in found if p.startswith(("variables.", "charts."))], found


_NESTED_BORROWING = """
title: Parent
rows:
  - child.yml
"""

_CHILD_BORROWING = """
charts:
  z: shared.yml.charts.z
rows: [z]
"""


def test_a_nested_board_that_borrows_a_chart_is_drawn_by_the_engine(
    tmp_path: Path,
) -> None:
    (tmp_path / "shared.yml").write_text(_SHARED)
    (tmp_path / "child.yml").write_text(_CHILD_BORROWING)
    found = stamps(tmp_path, _NESTED_BORROWING, base_dir=tmp_path)
    assert not [p for p in found if p.startswith(("variables.", "charts."))], found
