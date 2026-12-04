"""Tests for ``compile_file()`` and ``render_dashboard()`` source threading.

``compile_file()`` reads sources from ``project.sources``; callers that pre-stuff
``project.__dict__["sources"]`` bypass the disk read. ``render_dashboard()`` takes
a ``project`` kwarg and routes its sources through the same cached_property, so the
as_link branch never re-reads disk when the caller supplied a pre-cached Project.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import ProjectSourcesConfig

_BOARD_YAML = (
    "source: warehouse\n"
    "charts:\n"
    "  rev:\n"
    "    type: bar\n"
    "    x: month\n"
    "    y: revenue\n"
    "    query:\n"
    "      sql: 'SELECT 1 AS month, 1 AS revenue'\n"
)


def test_render_dashboard_as_link_threads_project_sources(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    local_project: Callable[..., FilesystemProject],
) -> None:
    """as_link=True must use project.sources, not re-read disk."""
    from dbt_charts.core import board as dashboard_module, config as config_module

    board_path = tmp_path / "board.yml"
    board_path.write_text(_BOARD_YAML)

    def boom(*args: object, **kwargs: object) -> ProjectSourcesConfig:
        raise AssertionError(
            "render_dashboard(as_link=True) must use project.sources, not reload"
        )

    monkeypatch.setattr(config_module, "load_project_sources", boom)

    project = local_project(tmp_path)
    project.__dict__["sources"] = ProjectSourcesConfig(sources={})

    result = dashboard_module.render_dashboard(
        board=project.path("board.yml").read_board(),
        project=project,
        as_link=True,
        result_cache=None,
    )

    assert result.status == "ok", result.validation_errors


def test_render_dashboard_in_memory_board_resolves_boards_relative_ref(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    """In-memory content anchored at charts/ resolves cross-file refs relative to it.

    A board being previewed lives logically in charts/ (the chat-save path and
    on-disk boards both base there), so a sibling/partial ref like
    `shared.queries.q` must resolve to charts/shared.yml — not the project root,
    and not error for lack of a base. The caller anchors the BoardFile's path
    under charts/ explicitly; render_dashboard resolves refs relative to
    `board.path.parent`, whatever that is.
    """
    from dbt_charts.core import board as dashboard_module
    from dbt_charts.core.execute.env import build_exec_env
    from dbt_charts.core.project import InMemoryBoard

    db_path = tmp_path / "wh.duckdb"
    import duckdb

    conn = duckdb.connect(str(db_path))
    conn.close()
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  wh:\n    type: duckdb\n    path: '{db_path}'\n"
    )
    boards_dir = tmp_path / "charts"
    boards_dir.mkdir()
    (boards_dir / "shared.yml").write_text(
        "queries:\n  shared_q:\n    sql: SELECT 1 AS v\n    source: wh\n"
    )

    yaml_content = (
        "title: Preview\n"
        "queries:\n"
        "  imported: shared.queries.shared_q\n"
        "charts:\n"
        "  c:\n"
        "    query: imported\n"
        "    type: kpi\n"
        "    value: v\n"
        "rows:\n"
        "  - c\n"
    )

    project = local_project(tmp_path)
    env = build_exec_env(
        project,
        read_only=False,
        allow_external_access_in_readonly=False,
        duckdb_config=None,
        profile_type="duckdb",
        target="dev",
    )

    result = dashboard_module.render_dashboard(
        board=InMemoryBoard(yaml_content, path=project.path("charts/_t.yml")),
        project=project,
        env=env,
        format="json",
        result_cache=None,
    )

    assert result.status == "ok", result.validation_errors
