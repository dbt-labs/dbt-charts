"""Tests for setup_sql support on queries.

setup_sql allows queries to declare non-nestable preamble statements
(e.g. CREATE TEMP FUNCTION) that run before the main query body.
"""

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import DuckDBSourceConfig

from .conftest import DbtHarness


class TestSetupSqlQueryReferences:
    """Test that {{ queries.X }} still returns only the sql body, not setup_sql."""

    def test_query_namespace_returns_sql_not_setup_sql(self):
        """{{ queries.X }} resolves to X's sql, not its setup_sql."""
        from dbt_charts.core.template._helpers import _QueryNamespace

        queries = {
            "base": SqlQuery(
                sql="SELECT add_one(1) AS result",
                source="db",
                setup_sql="CREATE TEMP FUNCTION add_one(x INT64) RETURNS INT64 AS (x + 1);",
            ),
        }
        ns = _QueryNamespace(queries)
        assert ns.base == "SELECT add_one(1) AS result"


class TestSetupSqlPropagation:
    """Test setup_sql propagation through query dependencies."""

    def test_collect_setup_sql_from_dependency(self):
        """When query B depends on query A, B's effective setup includes A's setup."""
        from dbt_charts.core.execute.setup_sql import collect_setup_sql

        queries = {
            "base": SqlQuery(
                sql="SELECT add_one(x) FROM t",
                source="db",
                setup_sql="CREATE TEMP FUNCTION add_one(x INT64) RETURNS INT64 AS (x + 1);",
            ),
            "derived": SqlQuery(
                sql="SELECT * FROM {{ queries.base }} WHERE result > 5", source="db"
            ),
        }
        setup_stmts = collect_setup_sql("derived", queries)
        assert len(setup_stmts) == 1
        assert "add_one" in setup_stmts[0]

    def test_collect_setup_sql_deduplicates(self):
        """Identical setup_sql blocks from multiple dependencies are deduplicated."""
        from dbt_charts.core.execute.setup_sql import collect_setup_sql

        shared_setup = "CREATE TEMP FUNCTION f() RETURNS INT64 AS (1);"
        queries = {
            "a": SqlQuery(sql="SELECT f()", source="db", setup_sql=shared_setup),
            "b": SqlQuery(sql="SELECT f()", source="db", setup_sql=shared_setup),
            "combined": SqlQuery(
                sql="SELECT * FROM {{ queries.a }} UNION ALL SELECT * FROM {{ queries.b }}",
                source="db",
            ),
        }
        setup_stmts = collect_setup_sql("combined", queries)
        assert len(setup_stmts) == 1

    def test_collect_setup_sql_ordering(self):
        """setup_sql from dependencies comes before the query's own setup."""
        from dbt_charts.core.execute.setup_sql import collect_setup_sql

        queries = {
            "base": SqlQuery(
                sql="SELECT base_fn(1)",
                source="db",
                setup_sql="CREATE TEMP FUNCTION base_fn(x INT64) RETURNS INT64 AS (x);",
            ),
            "derived": SqlQuery(
                sql="SELECT derived_fn(base_fn(1)) FROM {{ queries.base }}",
                source="db",
                setup_sql="CREATE TEMP FUNCTION derived_fn(x INT64) RETURNS INT64 AS (x * 2);",
            ),
        }
        setup_stmts = collect_setup_sql("derived", queries)
        assert len(setup_stmts) == 2
        assert "base_fn" in setup_stmts[0]
        assert "derived_fn" in setup_stmts[1]

    def test_collect_setup_sql_no_deps(self):
        """AuthoredQuery with setup_sql but no deps returns its own setup."""
        from dbt_charts.core.execute.setup_sql import collect_setup_sql

        queries = {
            "standalone": SqlQuery(
                sql="SELECT my_fn(1)",
                source="db",
                setup_sql="CREATE TEMP FUNCTION my_fn(x INT64) RETURNS INT64 AS (x);",
            ),
        }
        setup_stmts = collect_setup_sql("standalone", queries)
        assert len(setup_stmts) == 1
        assert "my_fn" in setup_stmts[0]

    def test_collect_setup_sql_no_setup(self):
        """AuthoredQuery without setup_sql and no deps returns empty list."""
        from dbt_charts.core.execute.setup_sql import collect_setup_sql

        queries = {
            "plain": SqlQuery(sql="SELECT 1", source="db"),
        }
        setup_stmts = collect_setup_sql("plain", queries)
        assert setup_stmts == []


class TestSetupSqlExecution:
    """Test that setup_sql is executed before the main query."""

    def test_duckdb_executes_setup_sql_before_main_query(self):
        """setup_sql statements run before the main query on DuckDB."""
        from .._backend_runner import DuckDBRunner

        adapter = DuckDBRunner(
            source_config=DuckDBSourceConfig(type="duckdb"),
        )
        query = SqlQuery(
            sql="SELECT add_ten(5) AS result",
            setup_sql="CREATE OR REPLACE MACRO add_ten(x) AS x + 10;",
            source="db",
        )
        result = adapter.execute(query, {})
        assert result.is_success, f"AuthoredQuery failed: {result.error}"
        assert result.data[0]["result"] == 15

    def test_duckdb_setup_sql_with_variables(self):
        """setup_sql can contain Jinja variables that get resolved."""
        from .._backend_runner import DuckDBRunner

        adapter = DuckDBRunner(
            source_config=DuckDBSourceConfig(type="duckdb"),
        )
        query = SqlQuery(
            sql="SELECT add_n(5) AS result",
            setup_sql="CREATE OR REPLACE MACRO add_n(x) AS x + {{ n }};",
            source="db",
        )
        result = adapter.execute(query, {"n": 20})
        assert result.is_success, f"AuthoredQuery failed: {result.error}"
        assert result.data[0]["result"] == 25


class TestSetupSqlConnectionSharing:
    """setup_sql and the main query must execute in a single adapter call.

    BigQuery rejects standalone CREATE TEMP FUNCTION ("must be followed by an
    actual query in the same script"). Two separate adapter.execute() calls
    also drop session-scoped TEMP entities before the main query runs. The
    adapter concatenates setup_sql and the main inlined SQL into one
    multi-statement script and sends it as a single execute() call.
    """

    def test_non_duckdb_setup_and_main_send_one_combined_execute(
        self, local_project: Callable[..., FilesystemProject]
    ):
        """adapter.execute is called once with setup_sql + main SQL concatenated."""
        from unittest.mock import MagicMock, patch

        from dbt_charts.core.sources.models import PostgresSourceConfig

        source_config = PostgresSourceConfig(
            type="postgres", host="localhost", dbname="db", user="u", password="p"
        )
        query = SqlQuery(
            sql="SELECT my_fn(1) AS val",
            setup_sql="CREATE TEMP FUNCTION my_fn(x INT64) RETURNS INT64 AS (x + 1);",
            source="db",
        )

        sent: list[str] = []
        cursor = MagicMock()
        cursor.description = None

        def add_query(sql: str, auto_begin: bool = True) -> tuple[None, MagicMock]:
            sent.append(sql)
            return None, cursor

        mock_adapter = MagicMock()
        mock_ctx = MagicMock()
        mock_ctx.__enter__ = MagicMock(return_value=mock_ctx)
        mock_ctx.__exit__ = MagicMock(return_value=False)
        mock_adapter.connection_named.return_value = mock_ctx
        mock_adapter.connections.add_query.side_effect = add_query
        mock_adapter.connections._add_query_comment.side_effect = lambda sql: sql
        mock_adapter.connections.get_thread_connection.return_value.state = "open"

        with patch(
            "dbt_charts.core.execute.backends.dbt_adapter_factory.build_adapter",
            return_value=mock_adapter,
        ):
            adapter = DbtHarness(local_project(Path("/tmp")), profile_type="postgres")
            result = adapter.execute(query, {}, source_config=source_config)

        assert result.error is None, result.error
        assert mock_adapter.connection_named.call_count == 1
        # Pool names the connection by thread id; assert it starts with the pool prefix.
        conn_name = mock_adapter.connection_named.call_args[0][0]
        assert conn_name.startswith("dbt_charts_pool_"), conn_name
        # The setup statement and the main SELECT leave in one script, setup
        # first (BigQuery rejects a standalone CREATE TEMP FUNCTION).
        [sql] = sent
        assert "CREATE TEMP FUNCTION my_fn" in sql
        assert "SELECT my_fn(1) AS val" in sql
        assert sql.index("CREATE TEMP FUNCTION") < sql.index("SELECT")


class TestSetupSqlMutatingGuard:
    """setup_sql is validated by `validate_setup_sql` immediately before each
    setup statement reaches the warehouse driver. The TEMP carve-out (CREATE
    TEMP FUNCTION / TABLE / VIEW and DuckDB MACRO) is allowed; anything else
    (DROP, INSERT, non-TEMP CREATE) is refused.
    """

    def test_setup_sql_drop_rejected_duckdb(self) -> None:
        from unittest.mock import patch

        from dbt_charts.core.query.normalized import SqlQuery

        from .._backend_runner import DuckDBRunner

        adapter = DuckDBRunner(
            source_config=DuckDBSourceConfig(type="duckdb"),
        )
        query = SqlQuery(sql="SELECT 1 AS a", setup_sql="DROP TABLE x", source="db")
        with patch.object(adapter.backend, "execute") as backend_execute:
            result = adapter.execute(query)
        assert result.error is not None
        assert "outside the setup_sql allowlist" in str(result.error)
        # The backend never sees mutating SQL.
        backend_execute.assert_not_called()

    def test_setup_sql_drop_rejected_dbt_adapter(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """setup_sql DROP routed via the dbt-adapter path is rejected before
        adapter.execute() — no warehouse contact for mutating setup."""
        from unittest.mock import MagicMock, patch

        from dbt_charts.core.query.normalized import SqlQuery
        from dbt_charts.core.sources.models import PostgresSourceConfig

        adapter = DbtHarness(local_project(Path("/tmp")), profile_type="postgres")
        query = SqlQuery(sql="SELECT 1 AS a", setup_sql="DROP TABLE x", source="db")
        source_config = PostgresSourceConfig(
            type="postgres", host="h", dbname="d", user="u", password="p"
        )
        mock_dbt_adapter = MagicMock()
        with patch(
            "dbt_charts.core.execute.backends.dbt_adapter_factory.build_adapter",
            return_value=mock_dbt_adapter,
        ):
            result = adapter.execute(query, source_config=source_config)
        assert result.error is not None
        assert "setup_sql" in str(result.error)
        mock_dbt_adapter.execute.assert_not_called()

    def test_non_duckdb_setup_and_main_send_one_combined_execute(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """The dbt adapter's connection is sent setup_sql + main SQL as one script."""
        from unittest.mock import MagicMock, patch

        from dbt_charts.core.query.normalized import SqlQuery
        from dbt_charts.core.sources.models import PostgresSourceConfig

        source_config = PostgresSourceConfig(
            type="postgres", host="localhost", dbname="db", user="u", password="p"
        )
        query = SqlQuery(
            sql="SELECT my_fn(1) AS val",
            setup_sql="CREATE TEMP FUNCTION my_fn(x INT64) RETURNS INT64 AS (x + 1);",
            source="db",
        )
        cursor = MagicMock()
        cursor.description = None
        mock_adapter = MagicMock()
        mock_ctx = MagicMock()
        mock_ctx.__enter__ = MagicMock(return_value=mock_ctx)
        mock_ctx.__exit__ = MagicMock(return_value=False)
        mock_adapter.connection_named.return_value = mock_ctx
        mock_adapter.connections.add_query.return_value = (None, cursor)
        mock_adapter.connections._add_query_comment.side_effect = lambda sql: sql
        mock_adapter.connections.get_thread_connection.return_value.state = "open"
        with patch(
            "dbt_charts.core.execute.backends.dbt_adapter_factory.build_adapter",
            return_value=mock_adapter,
        ):
            adapter = DbtHarness(local_project(Path("/tmp")), profile_type="postgres")
            result = adapter.execute(query, {}, source_config=source_config)

        assert result.error is None, result.error
        assert mock_adapter.connection_named.call_count == 1
        conn_name = mock_adapter.connection_named.call_args[0][0]
        assert conn_name.startswith("dbt_charts_pool_"), conn_name
        sent = [
            call[0][0] for call in mock_adapter.connections.add_query.call_args_list
        ]
        (sent_sql,) = sent
        assert "SELECT my_fn(1) AS val" in sent_sql
        assert sent_sql.index("CREATE TEMP FUNCTION") < sent_sql.index("SELECT")

    def test_setup_sql_valid_temp_function_still_works(self) -> None:
        """CREATE [OR REPLACE] MACRO is allowed for DuckDB end-to-end."""
        from dbt_charts.core.query.normalized import SqlQuery

        from .._backend_runner import DuckDBRunner

        adapter = DuckDBRunner(
            source_config=DuckDBSourceConfig(type="duckdb"),
        )
        query = SqlQuery(
            sql="SELECT add_ten(5) AS result",
            setup_sql="CREATE OR REPLACE MACRO add_ten(x) AS x + 10;",
            source="db",
        )
        result = adapter.execute(query)
        assert result.error is None, result.error
        assert result.data[0]["result"] == 15


class TestRefusalCodes:
    """User-facing refusals carry registered codes, not ERR-INTERNAL."""

    def test_a_reserved_word_query_name_has_its_own_code(self):
        from dbt_charts.core.template.jinja import _validate_query_ref_name

        with pytest.raises(CompilationError) as raised:
            _validate_query_ref_name("select")
        assert raised.value.code.code == "ERR-QUERY-NAME-RESERVED-WORD"
