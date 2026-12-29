"""Tests for the built-in data index view templates.

Covers source-index, schema-index, and table-index templates — expanded via
``expand_registered_view`` and validated through the normal board pipeline.

Tests drive through ``expand_registered_view`` with monkeypatched query results
where needed (table-index pre-template columns query). No fixtures shipped in
the package; all query results are constructed inline.
"""

from __future__ import annotations

import re
from contextlib import closing
from pathlib import Path
from typing import Any
from urllib.parse import parse_qsl

import pytest
import yaml
from fastapi.testclient import TestClient

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import render_dashboard
from dbt_charts.core.column_types import TypedRows
from dbt_charts.core.execute.backends.duckdb_local import DuckDBBackend
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.project import InMemoryBoard
from dbt_charts.core.registered_views.expander import render_registered_view_yaml
from dbt_charts.core.registered_views.loader import load_builtin_registry
from dbt_charts.core.registered_views.models import RegisteredView
from dbt_charts.core.registered_views.render_pipeline import (
    RenderResult,
    RenderSuccess,
    render_registered_view,
)
from dbt_charts.core.registered_views.router import RouteRouter
from dbt_charts.core.serve.server import build_serve_env, create_server
from dbt_charts.core.sources.models import ResolvedSourceConfig
from dbt_charts.core.template.query_result import QueryResult


def _router() -> RouteRouter:
    return RouteRouter(load_builtin_registry())


def _data_views() -> list[RegisteredView]:
    return [v for v in load_builtin_registry() if v.name.startswith("data_")]


def _col_rows(*cols: tuple[str, str]) -> QueryResult:
    return QueryResult("q", rows=[{"name": n, "actual_type": t} for n, t in cols])


def _board(
    path: str, *cols: tuple[str, str], dialect: str = "duckdb"
) -> dict[str, Any]:
    match = _router().match(path)
    assert match is not None
    return yaml.safe_load(
        render_registered_view_yaml(
            match, {"columns": _col_rows(*cols)}, lambda: dialect
        )
    )


SAMPLE = "FROM {{ queries.rows.cache }}"


def _profile(board: dict[str, Any]) -> dict[str, Any]:
    return board["rows"][-1]["tabs"]["Profile"]


def _profile_rows(board: dict[str, Any]) -> dict[str, tuple[str, list[str]]]:
    """Each Profile row by column name: its type line and the charts it holds,
    "" for a gap."""
    rows = {}
    for row in _profile(board)["rows"]:
        identity, *cells = row["cols"]
        rows[identity["title"].replace("\\", "")] = (
            identity["text"],
            [cell["rows"][0] if "rows" in cell else "" for cell in cells],
        )
    return rows


def _get(project_dir: Path, path: str) -> str:
    with _client(project_dir) as client:
        response = client.get(path)
    assert response.status_code == 200, response.text[:2000]
    return response.text


# ---------------------------------------------------------------------------
# Registry declarations
# ---------------------------------------------------------------------------


class TestDataViewDefinitions:
    def test_all_data_views_are_declared(self) -> None:
        names = {v.name for v in _data_views()}
        assert {
            "data_source",
            "data_schema",
            "data_table",
            "data_table_detail",
        } <= names

    def test_table_has_columns_registry_query(self) -> None:
        """data_table declares a pre-template 'columns' registry query."""
        views = {v.name: v for v in _data_views()}
        view = views["data_table"]
        assert view.queries is not None
        assert "columns" in view.queries

    def test_source_has_no_registry_queries(self) -> None:
        """data_source needs no pre-template queries — schema list is a board query."""
        views = {v.name: v for v in _data_views()}
        assert views["data_source"].queries is None

    def test_schema_has_no_registry_queries(self) -> None:
        """data_schema needs no pre-template queries — table list is a board query."""
        views = {v.name: v for v in _data_views()}
        assert views["data_schema"].queries is None


# ---------------------------------------------------------------------------
# Route matching
# ---------------------------------------------------------------------------


class TestDataRouteMatching:
    def test_source_route_matches(self) -> None:
        match = _router().match("/data/snowflake/")
        assert match is not None
        assert match.view.name == "data_source"
        assert match.path_params == {"source": "snowflake"}

    def test_schema_route_matches(self) -> None:
        match = _router().match("/data/snowflake/analytics/")
        assert match is not None
        assert match.view.name == "data_schema"
        assert match.path_params == {"source": "snowflake", "schema": "analytics"}

    def test_table_route_matches(self) -> None:
        match = _router().match("/data/snowflake/analytics/orders/")
        assert match is not None
        assert match.view.name == "data_table"
        assert match.path_params == {
            "source": "snowflake",
            "schema": "analytics",
            "table": "orders",
        }


# ---------------------------------------------------------------------------
# root / source-index / schema-index templates
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    ("path", "up_link"),
    [
        ("/data/", None),
        ("/data/wh/", "[Sources](/data/)"),
        ("/data/wh/main/", "[wh](/data/wh/)"),
    ],
)
def test_index_board_is_page_wide_and_links_up(path: str, up_link: str | None) -> None:
    """A one-column board with no width hugs its column, and a host that scales
    boards to the page then draws it at several times its size."""
    board = _board(path)
    assert board["width"] == 1200
    if up_link is not None:
        assert up_link in board["text"]


# ---------------------------------------------------------------------------
# table-index template
# ---------------------------------------------------------------------------


class TestTableIndexTemplate:
    PATH = "/data/snowflake/analytics/orders/"
    COLUMNS = (
        ("order_id", "BIGINT"),
        ("status", "VARCHAR"),
        ("shipped_at", "TIMESTAMP"),
        ("created_date", "DATE"),
    )

    def test_titled_by_table_and_links_up_and_across(self) -> None:
        board = _board(self.PATH, *self.COLUMNS)
        assert board["title"] == "Table: orders"
        assert board["width"] == 1200
        assert "text" not in board
        breadcrumb, *values = board["rows"][0]["cols"]
        assert [cell["rows"][0] for cell in values[:-1]] == [
            "row_count",
            "column_count",
            "earliest",
            "latest",
        ]
        assert values[-1]["rows"] == ["by_month"]
        for link in (
            "(/data/)",
            "(/data/snowflake/)",
            "(/data/snowflake/analytics/)",
            "(/inspector/snowflake/analytics/orders/)",
        ):
            assert link in breadcrumb["text"]

    def test_filters_start_folded(self) -> None:
        board = _board(self.PATH, *self.COLUMNS)
        assert board["style"]["variables"]["collapsed"] is True
        assert board["style"]["variables"]["position"] == "float"
        assert set(board["variables"]) == {"status", "shipped_at", "created_date"}

    def test_warehouse_queries_share_the_filters_and_the_rest_read_the_sample(
        self,
    ) -> None:
        queries = _board(self.PATH, *self.COLUMNS)["queries"]
        warehouse = {
            name: query["sql"]
            for name, query in queries.items()
            if SAMPLE not in query["sql"]
        }
        assert set(warehouse) == {"matching", "by_month", "rows"}
        for sql in warehouse.values():
            assert "filter('status', status)" in sql
            assert "DISTINCT" not in sql
        assert "4 AS column_count" in warehouse["matching"]

    def test_profile_tab_gives_each_column_a_row_suited_to_its_kind(self) -> None:
        board = _board(
            self.PATH,
            ("id", "BIGINT"),
            ("user_id", "VARCHAR"),
            ("status", "Nullable(String)"),
            ("paid", "BOOLEAN"),
            ("amount", "DECIMAL(10,2)"),
            ("created_at", "TIMESTAMP"),
            ("opens", "TIME"),
            ("tags", "VARCHAR[]"),
            ("Owner's note", "VARCHAR"),
        )
        counts = ["distinct_{}", "nulls_{}"]
        ranged = counts + ["low_{}", "high_{}", "profile_{}"]
        valued = counts + ["", "profile_{}"]
        expected = {
            "id": ("BIGINT · key", counts),
            "user_id": ("VARCHAR · key", counts),
            "status": ("STRING · text", valued),
            "paid": ("BOOLEAN", valued),
            "amount": ("DECIMAL · number", ranged),
            "created_at": ("TIMESTAMP · date", ranged),
            "opens": ("TIME", counts),
            "tags": ("VARCHAR[]", counts),
        }
        assert _profile_rows(board) == {
            name: (text, [cell.format(index) for cell in cells])
            for index, (name, (text, cells)) in enumerate(expected.items(), 1)
        }
        charts = board["charts"]
        assert charts["profile_3"]["type"] == "table"
        assert charts["profile_3"]["style"]["columns"]["share"]["spark"] == "bar"
        assert charts["profile_5"]["type"] == "histogram"
        assert charts["profile_6"]["type"] == "bar"
        assert charts["low_6"]["label"] == "First"
        assert charts["low_5"]["label"] == "Min"

    def test_profile_values_come_from_one_query_over_the_sample(self) -> None:
        queries = _board(self.PATH, *self.COLUMNS)["queries"]
        sampled = {name for name, query in queries.items() if SAMPLE in query["sql"]}
        assert sampled == {"column_summary"} | {
            f"profile_{index}" for index in (2, 3, 4)
        }

    def test_profile_titles_escape_only_what_markdown_would_eat(self) -> None:
        dumped = yaml.safe_dump(
            _board(self.PATH, ("created_at", "DATE"), ("__idx__", "BIGINT"))
        )
        assert "created\\_at" not in dumped
        assert "\\_\\_idx\\_\\_" in dumped

    def test_a_table_with_no_profilable_column_says_so(self) -> None:
        board = _board(self.PATH, ("Owner's note", "VARCHAR"))
        assert _profile(board) == {"text": "No column of this table can be profiled."}
        assert "column_summary" not in board["queries"]

    def test_profile_rows_stop_at_twenty_and_leave_bookkeeping_last(self) -> None:
        columns = [("_synced", "TIMESTAMP")] + [(f"c{i}", "VARCHAR") for i in range(21)]
        board = _board(self.PATH, *columns)
        assert list(_profile_rows(board)) == [f"c{i}" for i in range(20)]
        assert "first 20 of 22 columns" in _profile(board)["text"]

    @pytest.mark.parametrize(
        ("columns", "month_column"),
        [
            (COLUMNS, "created_date"),
            ((("shipped_at", "TIMESTAMP"), ("due", "DATE")), "shipped_at"),
            ((("_synced", "TIMESTAMP"), ("due", "DATE")), "due"),
            ((("_synced", "TIMESTAMP"),), "_synced"),
            ((("opens_at", "TIME"), ("status", "VARCHAR")), None),
            ((("days", "DATE[]"), ("status", "VARCHAR")), None),
            ((("seen", "TIMESTAMP WITH TIME ZONE[]"),), None),
            (
                (
                    ("span", "daterange"),
                    ("spans", "datemultirange"),
                    ("trino", "array(date)"),
                    ("row", "row(x date)"),
                    ("clickhouse", "Array(Date)"),
                    ("gap", "INTERVAL"),
                    ("opens", "TIMETZ"),
                ),
                None,
            ),
            ((("at", "Nullable(DateTime64(3, 'UTC'))"),), "at"),
            ((("at", "DATETIME2(7)"),), "at"),
            ((("at", "timestamp(3) with time zone"),), "at"),
            ((("Start [UTC]", "DATE"), ("Owner's date", "DATE")), None),
            ((("created [UTC]", "DATE"), ("due", "DATE")), "due"),
        ],
    )
    def test_month_chart_names_its_column(
        self, columns: tuple[tuple[str, str], ...], month_column: str | None
    ) -> None:
        board = _board(self.PATH, *columns)
        if month_column is None:
            assert not {"by_month", "earliest", "latest"} & set(board["charts"])
            assert "by_month" not in board["queries"]
        else:
            matching = board["queries"]["matching"]["sql"]
            for chart, aggregate in (("earliest", "MIN"), ("latest", "MAX")):
                assert f'{aggregate}("{month_column}") AS {chart}' in matching
                assert board["charts"][chart]["value"] == chart
            assert board["charts"]["by_month"]["title"] == (
                f"Rows by month of {month_column}"
            )
            assert f'"{month_column}"' in board["queries"]["by_month"]["sql"]

    def test_month_chart_says_it_leaves_blank_dates_out(self) -> None:
        board = _board(self.PATH, *self.COLUMNS)
        assert board["charts"]["by_month"]["subtitle"] == (
            "Rows with no date in created_date are not counted"
        )

    def test_month_query_groups_by_the_expression(self) -> None:
        """T-SQL has no ``GROUP BY 1``."""
        sql = _board(self.PATH, ("d", "DATE"), dialect="sqlserver")["queries"][
            "by_month"
        ]["sql"]
        assert "GROUP BY DATEFROMPARTS(YEAR([d]), MONTH([d]), 1) " in sql

    @pytest.mark.parametrize(
        ("dialect", "expression"),
        [
            ("duckdb", "CAST(DATE_TRUNC('month', \"d\") AS DATE)"),
            ("bigquery", "DATE_TRUNC(CAST(`d` AS DATE), MONTH)"),
            ("sqlite", "DATE(\"d\", 'start of month')"),
            ("mysql", "DATE_SUB(CAST(`d` AS DATE), INTERVAL DAYOFMONTH(`d`) - 1 DAY)"),
            ("sqlserver", "DATEFROMPARTS(YEAR([d]), MONTH([d]), 1)"),
        ],
    )
    def test_month_bucket_is_spelled_for_the_warehouse(
        self, dialect: str, expression: str
    ) -> None:
        board = _board(self.PATH, ("d", "DATE"), dialect=dialect)
        assert expression in board["queries"]["by_month"]["sql"]


@pytest.fixture
def orders_project(tmp_path: Path) -> Path:
    import duckdb

    db = tmp_path / "wh.duckdb"
    conn = duckdb.connect(str(db))
    conn.execute(
        "CREATE TABLE orders AS SELECT i AS id, "
        "CASE WHEN i > 588 THEN 'open' ELSE 'closed' END AS status, "
        "DATE '2026-01-15' + CAST(i % 90 AS INTEGER) AS created_at "
        "FROM range(1, 602) t(i)"
    )
    conn.close()
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  wh:\n    type: duckdb\n    path: '{db}'\n"
    )
    (tmp_path / "charts").mkdir()
    return tmp_path


class TestTableIndexRealServer:
    CUT_NOTICE = "Showing the first 500 rows"

    def test_cut_rows_are_announced(self, orders_project: Path) -> None:
        html = _get(orders_project, "/data/wh/main/orders/")
        assert self.CUT_NOTICE in html
        assert ">601<" in html
        assert "Rows by month of created_at" in html

    def test_filtered_page_counts_matches_and_is_not_cut(
        self, orders_project: Path
    ) -> None:
        html = _get(orders_project, "/data/wh/main/orders/?status=open")
        assert self.CUT_NOTICE not in html
        texts = re.findall(r">([^<>]+)</(?:text|tspan)>", html)
        assert texts[texts.index("Rows matching") - 1] == "13"
        assert "detail/?id=589" in html

    def test_profile_tab_reads_the_sample_and_queries_the_warehouse_no_further(
        self, orders_project: Path, warehouse_sql: list[str]
    ) -> None:
        with _client(orders_project) as client:
            rows_tab = client.get("/data/wh/main/orders/?status=open").text
            tab = _profile_tab(rows_tab)
            warehouse_sql.clear()
            profile = client.get(f"/data/wh/main/orders/?status=open&{tab}")
        assert profile.status_code == 200, profile.text[:2000]
        assert warehouse_sql == []
        assert "Distinct" in profile.text
        assert ">open<" in profile.text
        assert ">closed<" not in profile.text

    def test_profile_tab_opened_cold_runs_only_the_page_queries(
        self, orders_project: Path, warehouse_sql: list[str]
    ) -> None:
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/orders/").text)
            warehouse_sql.clear()
            assert client.get(f"/data/wh/main/orders/?status=open&{tab}").is_success
        sample = [sql for sql in warehouse_sql if "LIMIT 500" in sql]
        assert len(sample) == 1
        assert len(warehouse_sql) == 3, warehouse_sql  # counts, months, sample

    def test_profile_tab_without_a_result_cache_says_so(
        self, orders_project: Path
    ) -> None:
        config = orders_project / "dbt_charts.yml"
        config.write_text(config.read_text() + "cache: false\n")
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/orders/").text)
            profile = client.get(f"/data/wh/main/orders/?{tab}")
        assert profile.status_code == 200, profile.text[:2000]
        assert "result caching is off" in profile.text

    @pytest.mark.parametrize("where", ["1=1", "1=0"], ids=["all-null", "empty"])
    def test_profile_tab_survives_a_column_with_nothing_to_chart(
        self, orders_project: Path, where: str
    ) -> None:
        import duckdb

        conn = duckdb.connect(str(orders_project / "wh.duckdb"))
        conn.execute(
            "CREATE TABLE gaps AS SELECT CAST(NULL AS VARCHAR) AS note, "
            "CAST(NULL AS DOUBLE) AS amount, CAST(NULL AS DATE) AS seen_at "
            f"FROM range(3) WHERE {where}"
        )
        conn.close()
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/gaps/").text)
            profile = client.get(f"/data/wh/main/gaps/?{tab}")
        assert profile.status_code == 200, profile.text[:2000]
        texts = _texts(profile.text)
        assert "Distinct" in texts
        assert ("Nulls" in texts) == (where == "1=1")
        assert not {"Min", "Max", "First", "Latest"} & set(texts)

    def test_profile_tab_leaves_out_dates_sqlite_stored_unreadably(
        self, tmp_path: Path
    ) -> None:
        import sqlite3

        db = tmp_path / "wh.sqlite"
        conn = sqlite3.connect(db)
        conn.execute(
            "CREATE TABLE visits "
            "(id INTEGER, seen_at TIMESTAMP, synced_at TIMESTAMP, fee DECIMAL)"
        )
        conn.executemany(
            "INSERT INTO visits VALUES (?, ?, ?, ?)",
            [
                (1, "2026-01-15 10:00:00", 1700000000, "$1,200"),
                (2, "", 1700000001, "N/A"),
                (3, "31/01/2024", 1700000002, ""),
            ],
        )
        conn.commit()
        conn.close()
        (tmp_path / "dbt_charts.yml").write_text(
            f"sources:\n  wh:\n    type: sqlite\n    path: '{db}'\n"
        )
        (tmp_path / "charts").mkdir()
        with _client(tmp_path) as client:
            tab = _profile_tab(client.get("/data/wh/main/visits/").text)
            profile = client.get(f"/data/wh/main/visits/?{tab}")
        assert profile.status_code == 200, profile.text[:2000]
        assert "Values that do not read as a date are left out" in profile.text
        assert "Values that do not read as a number are left out" in profile.text
        assert "ERR-" not in profile.text
        texts = _texts(profile.text)
        assert "First" in texts
        assert not {"Min", "Max"} & set(texts)  # no fee reads as a number

        page = _registered(tmp_path, "/data/wh/main/visits/", "json")
        assert isinstance(page, RenderSuccess), page
        assert '[{"month": "2026-01-01", "row_count": 1}]' in page.output

    def test_profile_tab_counts_the_sample_and_names_each_column_as_stored(
        self, orders_project: Path
    ) -> None:
        import duckdb

        conn = duckdb.connect(str(orders_project / "wh.duckdb"))
        conn.execute(
            'CREATE TABLE readings AS SELECT * AS "__index_level_0__" '
            "FROM (VALUES (3), (7), (7), (NULL))"
        )
        conn.close()
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/readings/").text)
            texts = _texts(client.get(f"/data/wh/main/readings/?{tab}").text)
        assert "2 Distinct 25 % Nulls 3 Min 7 Max" in " ".join(texts)
        assert "__index_level_0__" in "".join(texts)  # the title may wrap

    def test_profile_top_values_chart_needs_a_repeated_value(
        self, orders_project: Path
    ) -> None:
        import duckdb

        conn = duckdb.connect(str(orders_project / "wh.duckdb"))
        conn.execute(
            "CREATE TABLE people AS SELECT 'person' || i AS name, "
            "'customer' AS kind, 'team' || (i % 7) AS team FROM range(20) t(i)"
        )
        conn.close()
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/people/").text)
            profile = client.get(f"/data/wh/main/people/?{tab}").text
        assert re.findall(r'data-chart-id="(profile_\d+)"', profile) == [
            "profile_2",
            "profile_3",
        ]
        texts = re.findall(r">(team\d)</(?:text|tspan)>", profile)
        assert set(texts) == {"team0", "team1", "team2", "team3", "team4"}

    def test_profile_tab_draws_top_values_too_long_to_fit_under_a_bar(
        self, orders_project: Path
    ) -> None:
        import duckdb

        conn = duckdb.connect(str(orders_project / "wh.duckdb"))
        conn.execute(
            "CREATE TABLE notes AS SELECT ['Webhook not firing', "
            "'Document not loading', 'Signature looks wrong', "
            "'API integration help', 'Template not working'][1 + i % 5] AS subject "
            "FROM range(20) t(i)"
        )
        conn.close()
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/notes/").text)
        # The format a host embeds, where a chart that cannot draw fails the page.
        drawn = _registered(orders_project, "/data/wh/main/notes/", "svg", tab)
        assert isinstance(drawn, RenderSuccess), drawn

    def test_profile_tab_shows_the_only_value_of_a_column_that_has_one(
        self, orders_project: Path
    ) -> None:
        import duckdb

        conn = duckdb.connect(str(orders_project / "wh.duckdb"))
        conn.execute(
            "CREATE TABLE flags AS SELECT '2024-01-01 24:00:00' AS stamp, "
            "'' AS note, ['x', 'y'][1 + i % 2] AS kind, 'z' || i AS code "
            "FROM range(4) t(i)"
        )
        conn.close()
        with _client(orders_project) as client:
            tab = _profile_tab(client.get("/data/wh/main/flags/").text)
            profile = client.get(f"/data/wh/main/flags/?{tab}").text
        assert re.findall(r'data-chart-id="(profile_\d+)"', profile) == [
            "profile_1",
            "profile_2",
            "profile_3",
        ]
        texts = _texts(profile)
        assert "2024-01-01 24:00:00" in texts
        assert "(empty string)" in texts

    def test_page_with_its_profile_clones_into_a_board_that_compiles(
        self, orders_project: Path
    ) -> None:
        # A clone drops `visible:`, so no value may be true only while hidden.
        clone = _assert_clone_compiles(orders_project, "/data/wh/main/orders/")
        assert "Only value" not in clone


def _client(project_dir: Path) -> TestClient:
    return TestClient(
        create_server(FilesystemProject(project_dir)), raise_server_exceptions=False
    )


def _texts(html: str) -> list[str]:
    return re.findall(r">([^<>]+)</(?:text|tspan)>", html)


def _profile_tab(html: str) -> str:
    """The query param that opens the Profile tab."""
    match = re.search(r"(_tab_\w+=profile)", html)
    assert match is not None, html[:2000]
    return match[1]


def _registered(
    project_dir: Path, path: str, format: str, query: str = ""
) -> RenderResult | None:
    project = FilesystemProject(project_dir)
    with closing(TrivialDuckDBCache(db_path=None, max_age=None)) as cache:
        return render_registered_view(
            path,
            project,
            build_serve_env(project, dialect="duckdb", target=None, max_workers=None),
            cache,
            request_variables=dict(parse_qsl(query)),
            format=format,
        )


def _assert_clone_compiles(project_dir: Path, path: str) -> str:
    """The cloned board, after it has been drawn."""
    project = FilesystemProject(project_dir)
    clone = _registered(project_dir, path, "yaml")
    assert isinstance(clone, RenderSuccess), clone
    compiled = render_dashboard(
        board=InMemoryBoard(clone.output, path=None),
        variables={},
        project=project,
        env=build_serve_env(project, dialect="duckdb", target=None, max_workers=None),
        format="svg",
        result_cache=None,
    )
    assert compiled.status != "failed", compiled.validation_errors
    return clone.output


@pytest.fixture
def warehouse_sql(monkeypatch: pytest.MonkeyPatch) -> list[str]:
    """The SQL every DuckDB source is asked to run."""
    seen: list[str] = []
    execute = DuckDBBackend.execute

    def record(
        backend: DuckDBBackend, source: ResolvedSourceConfig, query: ResolvedQuery
    ) -> TypedRows:
        seen.append(query.sql)
        return execute(backend, source, query)

    monkeypatch.setattr(DuckDBBackend, "execute", record)
    return seen


# ---------------------------------------------------------------------------
# registry.yaml: data_source and data_schema have no pre-template queries
# (consistent with the board-query design per the decision doc)
# ---------------------------------------------------------------------------


class TestDataRegistryQueryDeclarations:
    def test_data_source_no_registry_query(self) -> None:
        """data_source has no pre-template registry query (schemas fetched in board)."""
        views = {v.name: v for v in _data_views()}
        assert (
            views["data_source"].queries is None or views["data_source"].queries == {}
        )

    def test_data_schema_no_registry_query(self) -> None:
        """data_schema has no pre-template registry query (tables fetched in board)."""
        views = {v.name: v for v in _data_views()}
        assert (
            views["data_schema"].queries is None or views["data_schema"].queries == {}
        )

    def test_data_table_has_columns_query(self) -> None:
        """data_table has exactly one pre-template query named 'columns'."""
        views = {v.name: v for v in _data_views()}
        view = views["data_table"]
        assert view.queries is not None
        assert list(view.queries.keys()) == ["columns"]


# ---------------------------------------------------------------------------
# Real server: dotted and non-ASCII table names must stay browsable
#
# Regression coverage for the round-3 review finding — an ASCII-only
# identifier allowlist 500'd table pages the /data/ index itself links to.
# The denylist that replaced it must not reject legal quoted-identifier
# characters (dots, non-ASCII letters).
# ---------------------------------------------------------------------------


@pytest.fixture
def duckdb_project_with_dotted_and_nonascii_tables(tmp_path: Path) -> Path:
    import duckdb

    db = tmp_path / "wh.duckdb"
    conn = duckdb.connect(str(db))
    conn.execute("CREATE SCHEMA analytics")
    conn.execute('CREATE TABLE analytics."orders.v2" (id INTEGER, status VARCHAR)')
    conn.execute('CREATE TABLE analytics."ventas_señor" (id INTEGER, monto INTEGER)')
    conn.execute(
        """INSERT INTO analytics."orders.v2" VALUES (1, 'open'), (2, 'closed')"""
    )
    conn.execute("""INSERT INTO analytics."ventas_señor" VALUES (1, 100)""")
    conn.close()
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  wh:\n    type: duckdb\n    path: '{db}'\n"
    )
    (tmp_path / "charts").mkdir()
    return tmp_path


class TestTableIndexRealServerDottedAndNonAsciiNames:
    def test_dotted_table_name_returns_200_with_rows(
        self, duckdb_project_with_dotted_and_nonascii_tables: Path
    ) -> None:
        from fastapi.testclient import TestClient

        from dbt_charts.cli.filesystem_project import FilesystemProject
        from dbt_charts.core.serve.server import create_server

        app = create_server(
            FilesystemProject(duckdb_project_with_dotted_and_nonascii_tables)
        )
        with TestClient(app, raise_server_exceptions=False) as client:
            response = client.get("/data/wh/analytics/orders.v2/")
        assert response.status_code == 200
        assert "status" in response.text

    def test_non_ascii_table_name_returns_200_with_rows(
        self, duckdb_project_with_dotted_and_nonascii_tables: Path
    ) -> None:
        from fastapi.testclient import TestClient

        from dbt_charts.cli.filesystem_project import FilesystemProject
        from dbt_charts.core.serve.server import create_server

        app = create_server(
            FilesystemProject(duckdb_project_with_dotted_and_nonascii_tables)
        )
        with TestClient(app, raise_server_exceptions=False) as client:
            response = client.get("/data/wh/analytics/ventas_señor/")
        assert response.status_code == 200
        assert "ventas_señor" in response.text
        assert "id" in response.text
