"""``width:`` binds a board's exact width from anywhere in the cascade (the board, an
``extends`` fragment, ``charts/meta.yml``); ``style.frame.max_width`` only caps how far a
board hugs its content, and a built-in theme supplies nothing but that cap."""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run

_QUERY = "queries:\n  q:\n    type: values\n    rows:\n      - {k: a, v: 1}\n"
_TWO_BARS = (
    "charts:\n  c1: {query: q, type: bar, x: k, y: v}\n"
    "  c2: {query: q, type: bar, x: k, y: v}\ncols:\n  - c1\n  - c2\n"
)
_ONE_KPI = "charts:\n  c1: {query: q, type: kpi, value: v}\nrows:\n  - c1\n"
_META_MAX = "style:\n  frame:\n    max_width: 1100\n"
_HUG_LIMIT = 600.0


def _svg_width(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    board: str,
    *,
    meta: str | None = None,
    fragment: str | None = None,
) -> float:
    charts = tmp_path / "charts"
    charts.mkdir(parents=True)
    if meta is not None:
        (charts / "meta.yml").write_text(meta, encoding="utf-8")
    if fragment is not None:
        (charts / "frag.yaml").write_text(fragment, encoding="utf-8")
    (charts / "board.yaml").write_text(f"title: T\n{_QUERY}{board}", encoding="utf-8")
    project = local_project(tmp_path)
    board_file = project.path("charts/board.yaml").read_board()
    executor = Run(
        board_file.content,
        env=build_exec_env(project),
        base_dir=board_file.path.parent,
    )
    output = render(executor.ctx, executor.ledger, format="svg").output
    assert isinstance(output, str)
    match = re.search(r'<svg[^>]*\swidth="([\d.]+)"', output)
    assert match is not None, output[:300]
    return float(match.group(1))


def test_a_meta_max_width_caps_wide_content_and_does_not_bind_narrow_content(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    capped = _svg_width(tmp_path / "wide", local_project, _TWO_BARS, meta=_META_MAX)
    hugged = _svg_width(tmp_path / "narrow", local_project, _ONE_KPI, meta=_META_MAX)
    assert capped == 1100.0
    assert hugged < _HUG_LIMIT


def test_a_meta_width_binds_every_board(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    assert _svg_width(tmp_path, local_project, _ONE_KPI, meta="width: 1100\n") == 1100.0


def test_the_boards_own_width_binds_over_the_meta_max_width(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    board = f"width: 1500\n{_ONE_KPI}"
    assert _svg_width(tmp_path, local_project, board, meta=_META_MAX) == 1500.0


def test_an_extended_fragments_width_binds_like_the_boards_own(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    board = f"extends: ./frag.yaml\n{_ONE_KPI}"
    assert _svg_width(tmp_path, local_project, board, fragment="width: 900\n") == 900.0


def test_a_built_in_theme_supplies_only_the_cap(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    wide = _svg_width(
        tmp_path / "wide", local_project, f"extends: clarity\n{_TWO_BARS}"
    )
    narrow = _svg_width(
        tmp_path / "narrow", local_project, f"extends: clarity\n{_ONE_KPI}"
    )
    assert wide > _HUG_LIMIT
    assert wide > narrow
    assert narrow < _HUG_LIMIT
