from __future__ import annotations

import gc
import warnings
from collections.abc import Callable
from pathlib import Path, PurePosixPath

import pytest

from dbt_charts.agent_api.migrate import (
    MigratedFile,
    MigrateError,
    MigrateSummary,
    migrate_paths,
)
from dbt_charts.core.errors import ParseError
from dbt_charts.core.project import Project


def test_migrate_summary_exposes_a_machine_readable_success_flag() -> None:
    summary = MigrateSummary(
        updated=[
            MigratedFile(path=PurePosixPath("charts/new.yaml"), changes=[], diff="")
        ]
    )

    assert summary.success is True


def test_migrate_summary_is_unsuccessful_when_any_file_failed() -> None:
    summary = MigrateSummary(
        errors=[
            MigrateError(path=PurePosixPath("charts/bad.yaml"), message="manual action")
        ]
    )

    assert summary.success is False


def test_migrate_paths_does_not_leak_a_warning_for_a_pending_boundary_construct(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    """A board with a real frozen-boundary change (`style.board:`, renamed to
    `style.frame:` at the 0.4.0 -> 0.5.0 boundary) also carries a construct
    on the pending (unreleased) boundary -- `description:`, still unmigrated
    after the frozen-capped rewrite. The frozen change is what makes
    migrate_paths write the file at all (_schema_version is only stamped
    alongside a real change). The leftover `description:` must not leak a
    SchemaMigrationWarning to the default warning handler, and must not show
    up as a MigrateNote (it is not a removed-field reason, and dct migrate
    already ran)."""
    project = in_memory_project(
        tmp_path,
        {
            "charts/a.yaml": "title: T\ndescription: p\nstyle:\n  board:\n"
            "    width: 800\ncharts:\n  c:\n    query: q\n    type: line\n"
        },
    )

    # An earlier test's leaked temp file can be finalized inside the block and
    # record a ResourceWarning that migrate_paths never raised.
    gc.collect()
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        summary = migrate_paths(
            [PurePosixPath("a.yaml")], project=project, dry_run=True
        )

    assert caught == []
    assert [f.path for f in summary.updated] == [PurePosixPath("charts/a.yaml")]
    assert summary.notes == []


def test_migrate_paths_with_no_explicit_paths_touches_host_boards_only(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    """Regression: migrate's default (no explicit --paths) walk must stay
    scoped to the host charts/ root -- _migration_paths passes
    under=CHARTS_SUBDIR to iter_boards deliberately, since package boards are
    read-only (write_text on a dbt_packages/ path raises). Dropping that
    scope silently (switching to iter_boards() over every root) would send
    every migratable package board through the same write attempt."""
    migratable = (
        "title: T\ndescription: p\nstyle:\n  board:\n"
        "    width: 800\ncharts:\n  c:\n    query: q\n    type: line\n"
    )
    project = in_memory_project(
        tmp_path,
        {
            "charts/a.yaml": migratable,
            "dbt_packages/pkg_a/charts/b.yaml": migratable,
        },
    )

    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        summary = migrate_paths(None, project=project, dry_run=True)

    touched = {str(f.path) for f in summary.updated}
    touched.update(str(p) for p in summary.current)
    touched.update(str(e.path) for e in summary.errors)
    assert touched == {"charts/a.yaml"}


def test_migrates_a_project_backed_board_without_a_filesystem_path(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    project = in_memory_project(tmp_path, {"charts/remote.yaml": "title: Remote\n"})

    from dbt_charts.core import migrations

    def migrate_text(
        text: str, *, locked_schema_version: str | None, meta: bool
    ) -> migrations.TextMigration:
        return migrations.TextMigration(text=text + "# migrated\n", changes=[])

    monkeypatch.setattr(
        migrations,
        "migrate_board_yaml_text",
        migrate_text,
    )

    summary = migrate_paths(
        [PurePosixPath("remote.yaml")], project=project, dry_run=False
    )

    assert [f.path for f in summary.updated] == [PurePosixPath("charts/remote.yaml")]
    assert project.read_text("charts/remote.yaml").endswith("# migrated\n")


_BAR_FONT_BOARD = """title: T
queries:
  q:
    source: db
    sql: SELECT 1 AS m, 2 AS v
charts:
  c:
    type: bar
    query: q
    x: m
    y: v
rows:
  - c
style:
  charts:
    bar:
      font:
        size: 12
"""


def test_migrate_paths_surfaces_deletion_reason_for_a_real_board(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    """The real dct migrate file-rewrite path, end to end: the engine plans the
    rewrite, the writer strikes the retired key and stamps the file, and the
    deletion's reason reaches the summary."""
    from dbt_charts.core.migrations.migrations import package_schemas

    project = in_memory_project(tmp_path, {"charts/bar.yaml": _BAR_FONT_BOARD})

    summary = migrate_paths([PurePosixPath("bar.yaml")], project=project, dry_run=False)

    assert [f.path for f in summary.updated] == [PurePosixPath("charts/bar.yaml")]
    assert [n.path for n in summary.notes] == [PurePosixPath("charts/bar.yaml")]
    assert summary.notes[0].message.startswith(
        "`charts.bar.font` was removed: bar has no"
    )
    rewritten = project.read_text("charts/bar.yaml")
    assert "font:" not in rewritten
    # The stamp lands on the >=1-iteration path: a real structural deletion
    # fired before the walk reached the latest released grammar.
    latest = package_schemas().latest_released.version
    assert f'_schema_version: "{latest}"' in rewritten


def test_migrate_paths_dry_run_lists_each_change_and_the_diff(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    from dbt_charts.core.migrations.migrations import package_schemas

    project = in_memory_project(tmp_path, {"charts/bar.yaml": _BAR_FONT_BOARD})

    summary = migrate_paths([PurePosixPath("bar.yaml")], project=project, dry_run=True)

    latest = package_schemas().latest_released.version
    [migrated] = summary.updated
    assert migrated.path == PurePosixPath("charts/bar.yaml")
    assert migrated.changes == [
        "style.charts removed",
        "style removed",
        f"_schema_version set to {latest}",
    ]
    assert migrated.diff.startswith(
        "--- charts/bar.yaml\n+++ charts/bar.yaml (migrated)\n"
    )
    assert "\n-      font:\n-        size: 12\n" in migrated.diff
    assert project.read_text("charts/bar.yaml") == _BAR_FONT_BOARD


def test_migrate_paths_diff_marks_a_missing_final_newline(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    board = _BAR_FONT_BOARD.rstrip("\n")
    project = in_memory_project(tmp_path, {"charts/bar.yaml": board})

    summary = migrate_paths([PurePosixPath("bar.yaml")], project=project, dry_run=True)

    [migrated] = summary.updated
    assert migrated.diff.endswith("\n")
    assert "\\ No newline at end of file\n" in migrated.diff


def test_migrate_paths_names_the_file_and_line_of_an_anchored_key(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    board = (
        "title: T\ncharts:\n  a:\n    type: line\n    query: q\n"
        "    style:\n      axis_y: &axis\n        format: currency_whole\n"
        "  b:\n    type: line\n    query: q\n    style:\n      axis_y: *axis\n"
    )
    project = in_memory_project(tmp_path, {"charts/a.yaml": board})

    summary = migrate_paths([PurePosixPath("a.yaml")], project=project, dry_run=True)

    [error] = summary.errors
    assert "manual edit" in error.message
    assert (
        "charts/a.yaml:7: charts.a.style.axis_y.format → "
        "charts.a.style.axis_y.labels.format" in error.message
    )
    assert "charts/a.yaml:13: charts.b.style.axis_y.format" in error.message
    assert not summary.updated
    assert project.read_text("charts/a.yaml") == board


def test_migrate_paths_records_parse_error_as_migrate_error(
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """ParseError from migrate_board_yaml_text is recorded as MigrateError, not raised.

    A deletion that empties a board raises ParseError from load_yaml_mapping.
    Before the fix, this escaped migrate_paths' (OSError, ValueError) handler
    and aborted the rest of the migration run.
    """
    project = in_memory_project(tmp_path, {"charts/meta.yml": "style:\n  color: red\n"})

    from dbt_charts.core import migrations

    def migrate_text(
        text: str, *, locked_schema_version: str | None, meta: bool
    ) -> migrations.TextMigration:
        raise ParseError("Empty YAML document")

    monkeypatch.setattr(migrations, "migrate_board_yaml_text", migrate_text)

    summary = migrate_paths([PurePosixPath("meta.yml")], project=project, dry_run=False)

    assert summary.errors == [
        MigrateError(
            path=PurePosixPath("charts/meta.yml"), message="Empty YAML document"
        )
    ]
    assert not summary.updated


_RETIRED_STYLE = "style:\n  board:\n    width: 800\n"


@pytest.mark.parametrize("paths", [None, [PurePosixPath("charts")]])
@pytest.mark.parametrize("lint", ["", "lint:\n  ignore:\n    - WARN-X  # why\n"])
def test_migrate_sweep_rewrites_a_meta_file(
    paths: list[PurePosixPath] | None,
    lint: str,
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    """A meta fragment is swept like a board. Its meta-only `lint:` block is no
    part of the board grammar and comes through as written."""
    project = in_memory_project(
        tmp_path,
        {
            "charts/meta.yaml": lint + _RETIRED_STYLE,
            "charts/_part.yaml": _RETIRED_STYLE,
        },
    )

    summary = migrate_paths(paths, project=project, dry_run=False)

    assert summary.errors == []
    assert [f.path for f in summary.updated] == [PurePosixPath("charts/meta.yaml")]
    assert summary.current == []
    rewritten = project.read_text("charts/meta.yaml")
    assert "board:" not in rewritten
    assert "width: 800" in rewritten
    assert lint in rewritten


@pytest.mark.parametrize(
    "text",
    [
        "",
        "# defaults for this folder\n",
        "---\n# none\n",
        "lint:\n  ignore:\n    - WARN-X\n",
    ],
)
def test_migrate_sweep_leaves_a_meta_file_with_nothing_to_migrate_current(
    text: str,
    tmp_path: Path,
    in_memory_project: Callable[[Path, dict[str, str]], Project],
) -> None:
    """The comment-only `meta.yml` that `dct init` writes is a valid empty patch."""
    project = in_memory_project(tmp_path, {"charts/meta.yml": text})

    summary = migrate_paths(None, project=project, dry_run=False)

    assert summary.errors == []
    assert summary.current == [PurePosixPath("charts/meta.yml")]
    assert project.read_text("charts/meta.yml") == text
