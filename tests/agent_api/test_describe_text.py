"""Tests for dbt_charts.agent_api.describe_text — describe_board read from text."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest
from pydantic import ValidationError

from dbt_charts.agent_api.describe import DescribeBoardResult
from dbt_charts.cli.filesystem_project import FilesystemProject

_BOARD_YAML = """
title: Sales Dashboard
notes: Monthly revenue breakdown

queries:
  revenue:
    sql: SELECT month, SUM(amount) AS total FROM orders GROUP BY 1
    source: analytics
  product_list:
    sql: SELECT * FROM products
    source: files

charts:
  trend:
    query: revenue
    type: line
    x: month
    y: total
    title: Revenue Trend
  breakdown:
    query: revenue
    type: bar
    x: month
    y: total

variables:
  region:
    input: select
    options:
      static: [North, South, East, West]
    default: North

rows:
  - trend
  - breakdown
"""


def _write_board(tmp_path: Path) -> Path:
    f = tmp_path / "sales.yml"
    f.write_text(_BOARD_YAML)
    return f


class TestDescribeBoardOutline:
    """With neither `chart` nor `query`, describe_board outlines the board from its
    text: no SQL, no compile."""

    def test_outlines_queries_charts_and_variables(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        from dbt_charts.agent_api.describe import describe_board

        result = describe_board(_write_board(tmp_path), project=local_project(tmp_path))

        assert result.success is True
        assert result.title == "Sales Dashboard"
        assert result.notes == "Monthly revenue breakdown"
        assert result.hint is not None
        assert "query=" in result.hint and "chart=" in result.hint

        revenue, product_list = result.queries
        assert (revenue.name, revenue.sql, revenue.sql_chars) == (
            "revenue",
            None,
            len("SELECT month, SUM(amount) AS total FROM orders GROUP BY 1"),
        )
        assert revenue.used_by == ["trend", "breakdown"]
        assert revenue.source == "analytics"
        assert (product_list.name, product_list.used_by) == ("product_list", [])

        assert [(c.name, c.title, c.query) for c in result.charts] == [
            ("trend", "Revenue Trend", "revenue"),
            ("breakdown", None, "revenue"),
        ]
        (region,) = result.variables
        assert (region.name, region.type, region.default) == (
            "region",
            "select",
            "North",
        )

    def test_a_query_built_on_another_is_read_by_the_charts_of_the_first(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        from dbt_charts.agent_api.describe import describe_board

        board = tmp_path / "b.yml"
        board.write_text(
            "queries:\n  base:\n    sql: select 1 as a\n"
            "  top:\n    sql: select a from {{ queries.base }}\n"
            "charts:\n  c:\n    query: top\n"
        )
        result = describe_board(board, project=local_project(tmp_path))

        assert {q.name: q.used_by for q in result.queries} == {
            "base": ["c"],
            "top": ["c"],
        }

    def test_the_outline_is_far_smaller_than_the_sql(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        from dbt_charts.agent_api.describe import describe_board

        sql = "select '" + "x" * 50_000 + "'"
        board = tmp_path / "big.yml"
        board.write_text(
            f"queries:\n  q:\n    sql: {sql}\ncharts:\n  c:\n    query: q\n"
        )
        result = describe_board(board, project=local_project(tmp_path))

        assert len(result.model_dump_json()) < 1_000
        assert result.queries[0].sql_chars == len(sql)

    def test_a_board_that_does_not_parse_is_an_error(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        from dbt_charts.agent_api.describe import describe_board

        board = tmp_path / "broken.yml"
        board.write_text("title: x\nq: [oops\n")
        result = describe_board(board, project=local_project(tmp_path))

        assert result.success is False
        assert result.errors[0].code == "ERR-YAML-SYNTAX"


class TestDescribeBoardQuery:
    """`query=` reads one query from the board's text."""

    BOARD = (
        "title: Layers\n"
        "queries:\n"
        "  base:\n    sql: select 1 as a\n    source: wh\n"
        "  mid:\n    sql: select a from {{ queries.base }}\n"
        "  top:\n    sql: select a from {{ queries.mid }}\n"
        "  other:\n    sql: select 2\n"
        "charts:\n  c_top:\n    title: Top\n    query: top\n"
        "  c_other:\n    query: other\n"
    )

    def _describe(
        self, tmp_path: Path, query: str, board: str | None = None
    ) -> DescribeBoardResult:
        from dbt_charts.agent_api.describe import describe_board

        (tmp_path / "b.yml").write_text(board or self.BOARD)
        return describe_board(
            Path("b.yml"), project=FilesystemProject(tmp_path), query=query
        )

    def test_returns_the_sql_as_written_with_what_it_builds_on(
        self, tmp_path: Path
    ) -> None:
        result = self._describe(tmp_path, "top")

        assert result.success is True
        assert [(q.name, q.sql) for q in result.queries] == [
            ("top", "select a from {{ queries.mid }}"),
            ("mid", "select a from {{ queries.base }}"),
            ("base", "select 1 as a"),
        ]
        assert result.queries[2].source == "wh"
        assert [(c.name, c.title) for c in result.charts] == [("c_top", "Top")]

    def test_returns_a_long_query_whole(self, tmp_path: Path) -> None:
        sql = "select '" + "x" * 20_000 + "'"
        result = self._describe(tmp_path, "q", f"queries:\n  q:\n    sql: {sql}\n")

        assert result.queries[0].sql == sql

    def test_an_unknown_query_lists_the_boards_queries(self, tmp_path: Path) -> None:
        result = self._describe(tmp_path, "nope")

        assert result.success is False
        message = result.errors[0].message
        assert result.errors[0].code == "ERR-BOARD-QUERY-NOT-FOUND"
        assert "no query 'nope'" in message
        assert "base, mid, other, top" in message

    def test_the_listed_names_stop_at_thirty(self, tmp_path: Path) -> None:
        queries = "".join(f"  q{i:02d}:\n    sql: select {i}\n" for i in range(35))
        result = self._describe(tmp_path, "nope", f"queries:\n{queries}")

        message = result.errors[0].message
        assert "q29" in message and "q30" not in message
        assert message.endswith("and 5 more.")

    def test_chart_and_query_together_are_refused(self) -> None:
        from dbt_charts.agent_api.describe import DescribeBoardArgs

        with pytest.raises(ValidationError, match="not both"):
            DescribeBoardArgs(path=Path("b.yml"), chart="c", query="q")


class TestChartQueryForms:
    """A chart's `query:` is a name, `queries.<name>`, SQL written in place (a
    mapping or text), or another file's query."""

    def _describe(
        self, tmp_path: Path, query: str, focus: str | None = None
    ) -> DescribeBoardResult:
        from dbt_charts.agent_api.describe import describe_board

        (tmp_path / "b.yml").write_text(
            "queries:\n  q:\n    sql: select 1 as a\n"
            f"charts:\n  c:\n    type: bar\n    query: {query}\n"
        )
        return describe_board(
            Path("b.yml"), project=FilesystemProject(tmp_path), query=focus
        )

    @pytest.mark.parametrize("query", ["q", "queries.q"])
    def test_a_name_reads_the_boards_query(self, tmp_path: Path, query: str) -> None:
        result = self._describe(tmp_path, query)

        assert [(q.name, q.used_by) for q in result.queries] == [("q", ["c"])]
        assert [(c.name, c.query) for c in result.charts] == [("c", "q")]

    @pytest.mark.parametrize(
        "query",
        ["\n      sql: select 2 as b\n      source: wh", "SELECT 2 AS b"],
        ids=["mapping", "sql-text"],
    )
    def test_sql_written_in_place_is_a_query_of_its_chart(
        self, tmp_path: Path, query: str
    ) -> None:
        result = self._describe(tmp_path, query)

        inline = next(q for q in result.queries if q.name == "_inline_query_c")
        assert (inline.used_by, inline.sql_chars) == (["c"], len("select 2 as b"))
        assert [(c.name, c.query) for c in result.charts] == [("c", "_inline_query_c")]

        one = self._describe(tmp_path, query, focus="_inline_query_c")
        assert one.success is True
        assert one.queries[0].sql is not None
        assert [c.name for c in one.charts] == ["c"]

    @pytest.mark.parametrize(
        "query",
        ["other.yml#q", "other.queries.q", "\n      ref: other.yml#q"],
        ids=["file-hash-name", "file-dot-queries", "ref-mapping"],
    )
    def test_another_files_query_is_named_as_written_and_is_no_query_here(
        self, tmp_path: Path, query: str
    ) -> None:
        result = self._describe(tmp_path, query)

        assert [(q.name, q.used_by) for q in result.queries] == [("q", [])]
        (chart,) = result.charts
        assert chart.query is not None and "other" in chart.query

    def test_a_chart_reading_an_inherited_query_is_listed_with_that_name(
        self, tmp_path: Path
    ) -> None:
        from dbt_charts.agent_api.describe import describe_board

        (tmp_path / "b.yml").write_text(
            "extends: ./base.yml\nqueries:\n  q:\n    sql: select 1 as a\n"
            "charts:\n  c:\n    query: inherited\n"
        )
        result = describe_board(Path("b.yml"), project=FilesystemProject(tmp_path))

        assert [(q.name, q.used_by) for q in result.queries] == [("q", [])]
        assert [(c.name, c.query) for c in result.charts] == [("c", "inherited")]

    def test_a_cache_read_is_not_a_dependency(self, tmp_path: Path) -> None:
        from dbt_charts.agent_api.describe import describe_board

        (tmp_path / "b.yml").write_text(
            "queries:\n  base:\n    sql: select 1 as a\n"
            "  top:\n    sql: select a from {{ queries.base.cache }}\n"
        )
        result = describe_board(
            Path("b.yml"), project=FilesystemProject(tmp_path), query="top"
        )

        assert [q.name for q in result.queries] == ["top"]

    def test_a_query_built_on_one_the_board_does_not_define_is_skipped(
        self, tmp_path: Path
    ) -> None:
        from dbt_charts.agent_api.describe import describe_board

        (tmp_path / "b.yml").write_text(
            "extends: ./base.yml\nqueries:\n  top:\n"
            "    sql: select a from {{ queries.inherited }}\n"
        )
        result = describe_board(
            Path("b.yml"), project=FilesystemProject(tmp_path), query="top"
        )

        assert result.success is True
        assert [q.name for q in result.queries] == ["top"]


def test_outline_and_query_never_compile(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    from dbt_charts import _engine
    from dbt_charts.agent_api import describe as describe_module
    from dbt_charts.agent_api.describe import describe_board

    def refuse(*_args: object, **_kwargs: object) -> None:
        raise AssertionError("describe_board compiled")

    monkeypatch.setattr(describe_module, "engine_compile", refuse)
    monkeypatch.setattr(_engine, "compile", refuse)
    board = _write_board(tmp_path)
    project = FilesystemProject(tmp_path)

    assert describe_board(board, project=project).success is True
    assert describe_board(board, project=project, query="revenue").success is True


def test_a_variable_without_an_input_has_no_type(tmp_path: Path) -> None:
    from dbt_charts.agent_api.describe import describe_board

    (tmp_path / "b.yml").write_text("variables:\n  v:\n    default: 1\n")
    result = describe_board(Path("b.yml"), project=FilesystemProject(tmp_path))

    assert [(v.name, v.type) for v in result.variables] == [("v", None)]


def test_chart_and_query_on_a_template_are_refused(tmp_path: Path) -> None:
    from dbt_charts.agent_api.describe import describe_board

    (tmp_path / "templates").mkdir()
    (tmp_path / "templates" / "t.svg.j2").write_text("{# header #}")
    project = FilesystemProject(tmp_path)

    for focus in ({"chart": "c"}, {"query": "q"}):
        result = describe_board(Path("templates/t.svg.j2"), project=project, **focus)
        assert result.success is False
        assert result.errors[0].code == "ERR-TOOL-ARGUMENTS-INVALID"
        assert "template" in result.errors[0].message
