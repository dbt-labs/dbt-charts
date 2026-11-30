"""The authored paths a board's SVG stamps (`data-authored-path`) are where an editor
clicks back into the YAML, so the engine's stamps must be the current renderer's: an
inline chart is stamped with its item's path, and a chart or variable another file
declares is stamped with none."""

from __future__ import annotations

import re
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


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
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = stamps(tmp_path, _REFERRING, base_dir=tmp_path)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    found = stamps(tmp_path, _REFERRING, base_dir=tmp_path)
    after = engine_router.routing_counts()
    assert not [p for p in found if p.startswith(("variables.", "charts."))], found
    assert found == legacy
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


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


def test_a_nested_board_that_borrows_a_chart_is_drawn_by_the_engine_as_the_legacy_path_draws_it(
    tmp_path: Path,
) -> None:
    (tmp_path / "shared.yml").write_text(_SHARED)
    (tmp_path / "child.yml").write_text(_CHILD_BORROWING)
    engine_router.set_engine_mode(engine_router.EngineMode.LEGACY)
    legacy = stamps(tmp_path, _NESTED_BORROWING, base_dir=tmp_path)
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    before = engine_router.routing_counts()
    found = stamps(tmp_path, _NESTED_BORROWING, base_dir=tmp_path)
    after = engine_router.routing_counts()
    assert found == legacy
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


_INLINE_ROWS = """
title: Inline
queries:
  q:
    columns: [revenue]
    values:
      - [100]
rows:
  - query: q
    type: kpi
    value: revenue
  - cols:
      - query: q
        type: kpi
        value: revenue
"""

_TABS = """
queries:
  q:
    columns: [revenue]
    values:
      - [100]
charts:
  z:
    query: q
    type: kpi
    value: revenue
tabs:
  items:
    - title: T1
      rows: [z]
"""

_VARIABLES = """
title: Regions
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
rows: [z]
"""


def contract(
    tmp_path: Path,
    yaml: str,
    mode: engine_router.EngineMode,
    files: dict[str, str] | None = None,
) -> list[str]:
    """The DOM attributes Cloud's editor and comments read from a board's SVG."""
    engine_router.set_engine_mode(mode)
    for name, text in (files or {}).items():
        (tmp_path / name).write_text(text)
    result = compile_board(
        yaml,
        base_dir=FilesystemProject(tmp_path).directory() if files else None,
    )
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    output = render(result.board, run.ctx, run.ledger, format="svg").output
    assert isinstance(output, str)
    return sorted(
        set(
            re.findall(r'data-(?:authored-path|authored-kind|chart-id)="[^"]*"', output)
        )
    )


_KPI = """query: q
type: kpi
value: revenue"""

_Q = """queries:
  q:
    columns: [revenue]
    values:
      - [100]
"""

# An inline chart in a board another file holds has no coordinates in this file.
_IMPORTED_BOARD = {
    "shared_board.yml": _Q + "rows:\n  - " + _KPI.replace("\n", "\n    ") + "\n"
}
_IMPORTING = "rows:\n  - shared_board.yml\n"

# An inline chart in a board that fills a grid cell: the cell's `item` is not a path segment.
_CELL_BOARD = (
    _Q
    + """rows:
  - text: Above
  - grid:
      columns: 2
      items:
        - item:
            query: q
            type: kpi
            value: revenue
        - item:
            rows:
              - query: q
                type: kpi
                value: revenue
"""
)

# A variable another file declares, in a board nested inline: it has no path here either.
_SHARED_VARIABLE = {
    "shared.yml": "variables:\n  region:\n    input: text\n    label: Region\n"
}
_NESTED_CROSS_FILE_VARIABLE = (
    _Q
    + """rows:
  - text: Above
  - variables:
      region: shared.yml.variables.region
    rows:
      - query: q
        type: kpi
        value: revenue
"""
)


@pytest.mark.parametrize(
    ("yaml", "files"),
    [
        (_GRID, None),
        (_INLINE_ROWS, None),
        (_TABS, None),
        (_VARIABLES, None),
        (_IMPORTING, _IMPORTED_BOARD),
        (_CELL_BOARD, None),
        (_NESTED_CROSS_FILE_VARIABLE, _SHARED_VARIABLE),
    ],
    ids=[
        "grid",
        "inline",
        "tabs",
        "variables",
        "imported-board",
        "grid-cell-board",
        "nested-cross-file-variable",
    ],
)
def test_the_engine_stamps_the_attributes_the_current_renderer_stamps(
    tmp_path: Path,
    yaml: str,
    files: dict[str, str] | None,
) -> None:
    before = engine_router.routing_counts()["engine"]
    engine = contract(tmp_path, yaml, engine_router.EngineMode.AUTO, files)
    assert engine_router.routing_counts()["engine"] == before + 1, "the engine did not"
    assert engine == contract(tmp_path, yaml, engine_router.EngineMode.LEGACY, files)
