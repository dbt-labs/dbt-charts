"""Tests for the new markdown board frontmatter design.

Design:
- Board config lives exclusively under a ``board:`` key in frontmatter.
- All OTHER frontmatter keys are free-form document metadata — never cause
  compile errors.
- ``markdown_to_yaml`` extracts ``fm.get("board", {})`` as board config; the
  remaining keys are document metadata.
- When ``metadata_table=True``, the metadata is prepended as a markdown table
  text row in the generated YAML.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject


class TestDiscoveryStaysStrict:
    """Auto-discovery must NOT include plain .md files without dct keys outside charts/."""

    def test_plain_md_outside_boards_contributes_no_aliases(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """A task-style .md outside charts/ must contribute no aliases even if scanned.

        iter_boards yields .md candidates by suffix; the read_aliases_from_file gate
        (is_markdown_board_content) is where non-board markdown is filtered.
        """
        from dbt_charts.core.serve.alias_index import read_aliases_from_file

        task_md = tmp_path / "workstreams" / "my_task.md"
        task_md.parent.mkdir(parents=True)
        task_md.write_text(
            "---\nstatus: in_progress\naliases:\n  - /old-task/\n---\n# Do the thing\n"
        )
        project = local_project(tmp_path)
        pf = project.path_for_fspath(task_md)
        assert read_aliases_from_file(pf) == [], (
            "Task-style .md outside charts/ must yield no aliases"
        )

    def test_md_in_boards_dir_is_discovered(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:

        boards = tmp_path / "charts"
        boards.mkdir()
        board_md = boards / "report.md"
        board_md.write_text("---\nstatus: done\n---\n# Report\n")
        relpaths = {pf.relpath for pf in local_project(tmp_path).iter_boards()}
        assert "charts/report.md" in relpaths, "Any .md in charts/ must be discovered"


_LONG_BODY = "\n".join(f"Line {n} of prose." for n in range(20))
