"""Migration coverage for the retired ``style.charts.tooltip.max_rows``
(dbt_charts.core.compile.migrations.versions.v0_13_0): an x-unified tooltip
lists every series and folds into "+N" only the rows the viewport lacks room for,
so the key is dropped from a board and from a theme fragment it extends.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile.compiler import CompileResult, compile_file

_BODY = """\
queries:
  q:
    columns: [a, b]
    values: [[1, 2]]
charts:
  c:
    type: bar
    query: q
    x: a
    y: b
rows:
  - c
"""
_STYLE = "style:\n  charts:\n    tooltip:\n      max_rows: 3\n      group_limit: 30\n"


def _compile(
    tmp_path: Path,
    local_project: Callable[..., FilesystemProject],
    board: str,
    fragment: str | None = None,
) -> CompileResult:
    (tmp_path / "dbt_charts.yml").write_text("name: t\n", encoding="utf-8")
    charts = tmp_path / "charts"
    charts.mkdir()
    if fragment is not None:
        (charts / "_theme.yaml").write_text(fragment, encoding="utf-8")
    (charts / "board.yaml").write_text(board, encoding="utf-8")
    project = local_project(tmp_path)
    result = compile_file(project.path("charts/board.yaml").read_board())
    assert result.success, result.errors
    return result


def _migrated_max_rows(result: CompileResult) -> bool:
    """The key was struck by a migration (a current-grammar `max_rows` would have
    failed the compile as an unknown field)."""
    return any(
        d.code == "WARN-SCHEMA-MIGRATED" and "max_rows" in d.message
        for d in result.warnings
    )


def test_a_board_authoring_max_rows_compiles_without_the_key(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    result = _compile(tmp_path, local_project, f"title: t\n{_STYLE}{_BODY}")

    assert _migrated_max_rows(result)


def test_a_theme_fragment_authoring_max_rows_compiles_without_the_key(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    result = _compile(
        tmp_path,
        local_project,
        f"title: t\ntheme: ./_theme.yaml\n{_BODY}",
        fragment=_STYLE,
    )

    assert _migrated_max_rows(result)
