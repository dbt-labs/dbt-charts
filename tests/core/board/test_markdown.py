"""Tests for markdown report file loading and transformation."""

from collections.abc import Callable
from pathlib import Path

import pytest
import yaml

from dbt_charts.cli.filesystem_project import FilesystemProject

_BAR_FENCE = """\
```charts
type: bar
query: revenue
x: month
y: total
```
"""


class TestIsMarkdownBoard:
    """Tests for detecting whether a .md file is a dbt charts markdown report,
    via the ``ProjectPath.is_markdown`` (suffix) + ``is_markdown_board_content``
    (content) twin the compiler uses."""

    def test_non_md_file(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ):
        p = tmp_path / "data.yml"
        p.write_text("---\ntitle: R\n---\n")
        project = local_project(tmp_path)
        assert project.path("data.yml").is_markdown is False

    def test_project_path_is_markdown_is_lexical_no_io(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """ProjectPath.is_markdown is a pure suffix check: relpaths that never
        exist on disk must still resolve correctly (no I/O)."""
        project = local_project(tmp_path)
        assert project.path("reports/summary.md").is_markdown is True
        assert project.path("nested/dir/notes.markdown").is_markdown is True
        assert project.path("data/table.csv").is_markdown is False
        assert project.path("README.MD").is_markdown is True


class TestCompileFileMarkdown:
    """Integration: compile_file() with .md board files."""

    def test_iter_boards_finds_md_and_yml_in_boards_dir(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:

        boards_dir = tmp_path / "charts"
        boards_dir.mkdir()
        (boards_dir / "report.md").write_text(
            "---\ntitle: R\ncharts:\n  c:\n    type: kpi\n---\n# Hi\n"
        )
        (boards_dir / "dashboard.yml").write_text(
            "queries:\n  q:\n    sql: SELECT 1\n    type: sql\nrows:\n  - q\n"
        )

        relpaths = {pf.relpath for pf in local_project(tmp_path).iter_boards()}
        assert "charts/report.md" in relpaths
        assert "charts/dashboard.yml" in relpaths


class TestBoardApiMarkdownGuard:
    """Regression: rendering a plain .md board must raise ValueError with clear message."""

    def test_plain_md_raises_clear_valueerror(self, tmp_path: Path):
        """Rendering a plain .md must raise ValueError mentioning 'not a dbt charts board file'."""

        from .._svg_render import render_board_file

        p = tmp_path / "README.md"
        p.write_text("# README\n\nNot a board.\n")

        with pytest.raises(ValueError, match="(?i)not a dbt charts board file"):
            render_board_file(p)


_JINJA_PROSE = (
    "# dbt notes\n\n"
    "Call `{{ ref('orders') }}` or `{{ source('raw', 'orders') }}`.\n\n"
    "{% if x %}block{% endif %} and {# a comment #} and {{{ three }}}.\n\n"
    "```sql\nselect * from {{ ref('orders') }}\n```\n"
)


def _text_of(yaml_str: str) -> str:
    rows = yaml.safe_load(yaml_str)["rows"]
    return "\n\n".join(row["text"] for row in rows)
