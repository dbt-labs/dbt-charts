"""Tests for board file imports.

Strings ending in .yml/.yaml load as nested boards, and imported boards see the
parent's variables. Import paths may themselves be templated; the imported
content keeps its templates for render-time resolution.
"""

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts import _engine
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.engine.compile import engine_compile, wire_diagnostic
from dbt_charts.core.engine.document import Document, parse_document
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run


def _document(project: FilesystemProject, relpath: str) -> Document:
    compiled = engine_compile(project.path(relpath), named=True)
    return parse_document(compiled.document_json())


class TestBoardFileImports:
    """Test that .yml/.yaml strings in layout load as nested boards."""

    def test_simple_board_import(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ):
        """Import a simple board file from layout."""
        (tmp_path / "child.yml").write_text(
            'title: Child Board\ntext: "This is child content"\n'
        )
        (tmp_path / "parent.yml").write_text(
            "title: Parent Board\nrows:\n  - child.yml\n"
        )

        document = _document(local_project(root=tmp_path), "parent.yml")

        (item,) = document["layout"]["items"]
        assert item["kind"] == "board"
        assert item["title"] == "Child Board"
        assert item["text"] == "This is child content"

    def test_imported_board_subtree_carries_no_authoring_path(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ):
        """An imported board file's charts are not addressable from the importer.

        Their coordinates mean something else here: `rows.0` in the importing
        file is whatever that file put at `rows.0`, not the imported subtree. The
        document therefore gives the imported board no authoring path.
        """
        (tmp_path / "partial.yml").write_text(
            """
title: Imported Board
text: Imported prose.
rows:
  - query:
      type: values
      rows:
        - month: Jan
          revenue: 100
    type: bar
    x: month
    y: revenue
"""
        )
        (tmp_path / "parent.yml").write_text(
            "title: Importing Board\nrows:\n  - partial.yml\n"
        )

        document = _document(local_project(root=tmp_path), "parent.yml")

        (imported,) = document["layout"]["items"]
        assert imported["kind"] == "board"
        assert imported["path"] is None
        assert imported["layout"]["items"], "expected the imported board to have items"

    def test_board_import_preserves_variable_templates(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ):
        """Imported board must preserve Jinja templates for interactive variables.

        Variables defined in the parent are interactive (user-facing). Their
        defaults must NOT be baked into the imported file's content at compile
        time — the templates must survive so render-time substitution works.
        """
        (tmp_path / "child.yml").write_text(
            'title: "Child for {{ model }}"\ntext: "Processing {{ column }}"\n'
        )
        parent_content = """
title: Parent Board
variables:
  model:
    input: text
    default: "my_table"
  column:
    input: text
    default: "sales"
rows:
  - child.yml
"""

        # Render-time substitution must work (default values)
        executor = Run(
            parent_content,
            env=build_exec_env(local_project(Path.cwd())),
            base_dir=local_project(root=tmp_path).directory(),
        )
        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert "Child for my_table" in svg
        assert "Processing sales" in svg

        # And with a different value
        variables = {"model": "orders", "column": "revenue"}
        svg_custom = render(
            executor.under(variables),
            executor.ledger,
            format="svg",
            variables=variables,
        ).output
        assert "Child for orders" in svg_custom
        assert "Processing revenue" in svg_custom

    @pytest.mark.parametrize(
        ("entry", "code", "why"),
        [
            (
                "nonexistent.yml",
                "ERR-UNRESOLVED-REFERENCE",
                "'charts/nonexistent.yml' does not exist",
            ),
            (
                "../../../outside.yml",
                "ERR-BOARD-IMPORT-UNRESOLVED",
                "escape above the project root",
            ),
        ],
    )
    def test_unresolvable_board_import_is_a_reference_diagnostic(
        self,
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        entry: str,
        code: str,
        why: str,
    ) -> None:
        """A missing or escaping import is a coded reference diagnostic, not a bare
        compile error that reaches the user as ERR-INTERNAL."""
        (tmp_path / "dbt_charts.yml").write_text("")
        (tmp_path / "charts").mkdir()
        (tmp_path / "charts" / "a.yml").write_text(f"title: A\nrows:\n  - {entry}\n")
        project = local_project(root=tmp_path)
        with pytest.raises(_engine.CompileError) as raised:
            engine_compile(project.path("charts/a.yml"), named=True)
        (error,) = [wire_diagnostic(d) for d in raised.value.diagnostics]
        assert error.code == code
        assert why in error.message

    def test_board_import_relative_to_base_path(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ):
        """Board imports should be relative to base_path."""
        (tmp_path / "dashboards").mkdir()
        (tmp_path / "partials").mkdir()
        (tmp_path / "partials" / "shared.yml").write_text(
            'title: Shared Partial\ntext: "Reusable content"\n'
        )
        # Dashboard that imports from sibling directory
        (tmp_path / "dashboards" / "main.yml").write_text(
            "title: Dashboard\nrows:\n  - ../partials/shared.yml\n"
        )

        document = _document(local_project(root=tmp_path), "dashboards/main.yml")

        (item,) = document["layout"]["items"]
        assert item["title"] == "Shared Partial"

    def test_two_level_import_anchors_at_each_file_dir(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ):
        """A grandchild import resolves relative to the child file's own directory.

        Pins the base_dir=nested_file.parent contract: when a.yml imports
        partials/b.yml, b.yml's own refs anchor at partials/ (not at a.yml's dir),
        so b.yml can import ../shared/c.yml -> boards/shared/c.yml.
        """
        (tmp_path / "boards" / "partials").mkdir(parents=True)
        (tmp_path / "boards" / "shared").mkdir()

        (tmp_path / "boards" / "shared" / "c.yml").write_text(
            "title: Grandchild\ntext: deep\n"
        )
        # b.yml lives in boards/partials/; its ../shared/c.yml must resolve from there.
        (tmp_path / "boards" / "partials" / "b.yml").write_text(
            "title: Child\nrows:\n  - ../shared/c.yml\n"
        )
        (tmp_path / "boards" / "a.yml").write_text(
            "title: Parent\nrows:\n  - partials/b.yml\n"
        )

        document = _document(local_project(root=tmp_path), "boards/a.yml")

        (child,) = document["layout"]["items"]
        assert child["title"] == "Child"
        (grandchild,) = child["layout"]["items"]
        assert grandchild["title"] == "Grandchild"


_CHILD_BOARD = """\
title: Child
queries:
  child_rows:
    columns: [k, v]
    values:
      - [a, 3]
      - [b, 5]
charts:
  child_bars:
    type: bar
    query: child_rows
    x: k
    y: v
rows:
  - child_bars
"""


class TestImportedBoardContent:
    """An imported file brings its own charts and queries."""

    def _document(
        self,
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        files: dict[str, str],
        entry: str,
    ) -> Document:
        """The document of *entry*, which must compile."""
        project = self._project(tmp_path, local_project, files)
        return _document(project, f"charts/{entry}")

    def _errors(
        self,
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        files: dict[str, str],
        entry: str,
        config: str = "",
    ) -> list[Diagnostic]:
        """The errors the engine refuses *entry* with."""
        project = self._project(tmp_path, local_project, files, config)
        with pytest.raises(_engine.CompileError) as raised:
            engine_compile(project.path(f"charts/{entry}"), named=True)
        return [wire_diagnostic(d) for d in raised.value.diagnostics]

    @staticmethod
    def _project(
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        files: dict[str, str],
        config: str = "",
    ) -> FilesystemProject:
        (tmp_path / "dbt_charts.yml").write_text(config)
        for name, text in files.items():
            path = tmp_path / "charts" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        return local_project(root=tmp_path)

    def test_an_imported_board_brings_its_own_charts(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        document = self._document(
            tmp_path,
            local_project,
            {"child.yml": _CHILD_BOARD, "parent.yml": "rows:\n  - ./child.yml\n"},
            "parent.yml",
        )
        (item,) = document["layout"]["items"]
        assert item["kind"] == "board"
        assert [i["id"] for i in item["layout"]["items"]] == ["child_bars"]
        assert "child_bars" in [c["id"] for c in document["charts"]]

    def test_a_name_both_files_declare_is_a_duplicate(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        parent = _CHILD_BOARD.replace("title: Child", "title: Parent").replace(
            "rows:\n  - child_bars\n", "rows:\n  - child_bars\n  - ./child.yml\n"
        )
        errors = self._errors(
            tmp_path,
            local_project,
            {"child.yml": _CHILD_BOARD, "parent.yml": parent},
            "parent.yml",
        )
        assert [e.code for e in errors] == ["ERR-DUPLICATE-CHART-NAME"]

    def test_two_tabs_placing_one_file_is_its_own_error(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        parent = """\
tabs:
  One:
    rows:
      - ./child.yml
  Two:
    rows:
      - ./child.yml
"""
        errors = self._errors(
            tmp_path,
            local_project,
            {"child.yml": _CHILD_BOARD, "parent.yml": parent},
            "parent.yml",
        )
        (error,) = errors
        assert error.code == "ERR-BOARD-FILE-PLACED-TWICE"
        assert "'charts/child.yml'" in error.message
        assert "charts/parent.yml at tabs.One.rows.0" in error.message
        assert "charts/parent.yml at tabs.Two.rows.0" in error.message

    def test_a_file_of_queries_placed_twice_is_its_own_error(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        queries = "queries:\n  shared:\n    columns: [k]\n    values:\n      - [a]\n"
        errors = self._errors(
            tmp_path,
            local_project,
            {
                "q.yml": queries + "text: Note.\n",
                "parent.yml": "cols:\n  - ./q.yml\n  - ./q.yml\n",
            },
            "parent.yml",
        )
        (error,) = errors
        assert error.code == "ERR-BOARD-FILE-PLACED-TWICE"
        assert "charts/parent.yml at cols.0 " in error.message
        assert "charts/parent.yml at cols.1." in error.message

    def test_a_diamond_is_its_own_error(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        errors = self._errors(
            tmp_path,
            local_project,
            {
                "a.yml": "rows:\n  - ./b.yml\n  - ./c.yml\n",
                "b.yml": "rows:\n  - ./d.yml\n",
                "c.yml": "rows:\n  - ./d.yml\n",
                "d.yml": _CHILD_BOARD,
            },
            "a.yml",
        )
        (error,) = errors
        assert error.code == "ERR-BOARD-FILE-PLACED-TWICE"
        assert "'charts/d.yml'" in error.message
        assert "charts/b.yml" in error.message
        assert "charts/c.yml" in error.message

    def test_a_file_with_no_names_of_its_own_is_placed_twice(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        self._document(
            tmp_path,
            local_project,
            {
                "note.yml": "text: Shared note.\n",
                "parent.yml": "rows:\n  - ./note.yml\n  - ./note.yml\n",
            },
            "parent.yml",
        )

    @pytest.mark.parametrize(
        ("files", "entry"),
        [
            ({"a.yml": "rows:\n  - ./a.yml\n"}, "a.yml"),
            (
                {"a.yml": "rows:\n  - ./b.yml\n", "b.yml": "rows:\n  - ./a.yml\n"},
                "a.yml",
            ),
        ],
        ids=["self", "pair"],
    )
    def test_a_cycle_is_an_error(
        self,
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        files: dict[str, str],
        entry: str,
    ) -> None:
        errors = self._errors(tmp_path, local_project, files, entry)
        (error,) = errors
        assert error.code == "ERR-BOARD-IMPORT-CYCLE"
        assert f"charts/{entry}" in error.message

    def test_a_query_cycle_in_an_imported_file_stops_the_compile(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        child = """\
queries:
  first:
    sql: select * from ({{ queries.second }})
    source: mem
  second:
    sql: select * from ({{ queries.first }})
    source: mem
text: The child.
"""
        (error,) = self._errors(
            tmp_path,
            local_project,
            {"child.yml": child, "parent.yml": "rows:\n  - ./child.yml\n"},
            "parent.yml",
            config="sources:\n  mem:\n    type: duckdb\n    path: ':memory:'\n",
        )
        assert "Circular query dependency detected: first -> second" in error.message
