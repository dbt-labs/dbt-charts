"""Unit tests for SQL dialect abstraction layer.

Tests cover:
- Base SQLDialect class behavior
- Each dialect implementation (PostgreSQL, DuckDB, MySQL, etc.)
- Dialect registry and get_dialect() function
- Parameter generation, temp tables, and filter macros
"""

from unittest.mock import MagicMock

import clickhouse_connect.driver.exceptions as clickhouse_http
import clickhouse_driver.errors as clickhouse_native
import psycopg2.errors
import pytest
import redshift_connector
from dbt.adapters.snowflake.connections import SnowflakeConnectionManager
from dbt_common.exceptions import DbtDatabaseError
from google.cloud.bigquery.job.base import _error_result_to_exception
from snowflake.connector.errors import ProgrammingError
from trino.exceptions import TrinoQueryError

from dbt_charts.core.dialects import (
    DIALECTS,
    AthenaDialect,
    BigQueryDialect,
    ClickHouseDialect,
    DatabricksDialect,
    DuckDBDialect,
    MySQLDialect,
    PostgresDialect,
    RedshiftDialect,
    SnowflakeDialect,
    SparkDialect,
    SQLDialect,
    SQLiteDialect,
    SQLServerDialect,
    get_dialect,
    list_dialects,
)


def _as_dbt_raises(error: Exception) -> DbtDatabaseError:
    """A driver error as a dbt adapter re-raises it: the text alone, the driver's
    error chained on."""
    try:
        raise error
    except Exception as driver_error:  # noqa: BLE001 — re-raised as dbt does
        try:
            raise DbtDatabaseError(str(driver_error)) from driver_error
        except DbtDatabaseError as wrapped:
            return wrapped


class TestSQLDialectBase:
    """Tests for the base SQLDialect abstract class."""

    def test_cannot_instantiate_base_class(self) -> None:
        """Base SQLDialect cannot be instantiated directly."""
        with pytest.raises(TypeError):
            SQLDialect()  # type: ignore

    def test_base_class_has_required_abstract_method(self) -> None:
        """Base class requires param() to be implemented."""

        class IncompleteDialect(SQLDialect):
            name = "incomplete"

        with pytest.raises(TypeError):
            IncompleteDialect()  # type: ignore


class TestPostgresDialect:
    """Tests for PostgreSQL dialect."""

    @pytest.fixture
    def dialect(self) -> PostgresDialect:
        return PostgresDialect()

    def test_name(self, dialect: PostgresDialect) -> None:
        """PostgreSQL dialect has correct name."""
        assert dialect.name == "postgres"

    def test_param_single(self, dialect: PostgresDialect) -> None:
        """Single parameter uses $N format."""
        assert dialect.param(1) == "$1"
        assert dialect.param(2) == "$2"
        assert dialect.param(10) == "$10"

    def test_params_list(self, dialect: PostgresDialect) -> None:
        """Multiple parameters generated correctly."""
        assert dialect.params(3) == ["$1", "$2", "$3"]
        assert dialect.params(1) == ["$1"]
        assert dialect.params(0) == []

    def test_statement_timeout_sql(self, dialect: PostgresDialect) -> None:
        """Postgres emits a server-side SET statement_timeout."""
        assert dialect.statement_timeout_sql(30) == "SET statement_timeout = '30s'"

    def test_timeout_error_is_recognized(self, dialect: PostgresDialect) -> None:
        exc = _as_dbt_raises(
            psycopg2.errors.QueryCanceled(
                "canceling statement due to statement timeout"
            )
        )
        assert dialect.is_statement_timeout_error(exc) is True

    @pytest.mark.parametrize(
        "error",
        [
            psycopg2.errors.UndefinedColumn('column "nope" does not exist'),
            RuntimeError("canceling statement due to statement timeout"),
        ],
    )
    def test_other_errors_are_not_timeouts(
        self, dialect: PostgresDialect, error: Exception
    ) -> None:
        exc = _as_dbt_raises(error)
        assert dialect.is_statement_timeout_error(exc) is False


class TestDuckDBDialect:
    """Tests for DuckDB dialect."""

    @pytest.fixture
    def dialect(self) -> DuckDBDialect:
        return DuckDBDialect()

    def test_name(self, dialect: DuckDBDialect) -> None:
        """DuckDB dialect has correct name."""
        assert dialect.name == "duckdb"

    def test_param(self, dialect: DuckDBDialect) -> None:
        """DuckDB uses $N parameters like PostgreSQL."""
        assert dialect.param(1) == "$1"
        assert dialect.param(2) == "$2"

    def test_statement_timeout_sql_is_noop(self, dialect: DuckDBDialect) -> None:
        """DuckDB has no server to enforce a statement timeout against."""
        assert dialect.statement_timeout_sql(30) is None


class TestSQLiteDialectTimeout:
    """SQLite's statement_timeout_sql no-op (mirrors DuckDB — no server)."""

    def test_statement_timeout_sql_is_noop(self) -> None:
        assert SQLiteDialect().statement_timeout_sql(30) is None


class TestMySQLDialect:
    """Tests for MySQL dialect."""

    @pytest.fixture
    def dialect(self) -> MySQLDialect:
        return MySQLDialect()

    def test_name(self, dialect: MySQLDialect) -> None:
        """MySQL dialect has correct name."""
        assert dialect.name == "mysql"

    def test_param_is_placeholder(self, dialect: MySQLDialect) -> None:
        """MySQL uses %s for all parameters (index ignored)."""
        assert dialect.param(1) == "%s"
        assert dialect.param(2) == "%s"
        assert dialect.param(100) == "%s"


class TestSnowflakeDialect:
    """Tests for Snowflake dialect."""

    @pytest.fixture
    def dialect(self) -> SnowflakeDialect:
        return SnowflakeDialect()

    def test_name(self, dialect: SnowflakeDialect) -> None:
        """Snowflake dialect has correct name."""
        assert dialect.name == "snowflake"

    def test_param(self, dialect: SnowflakeDialect) -> None:
        """Snowflake uses ? for parameters."""
        assert dialect.param(1) == "?"
        assert dialect.param(2) == "?"

    def test_statement_timeout_sql(self, dialect: SnowflakeDialect) -> None:
        """Snowflake emits ALTER SESSION SET STATEMENT_TIMEOUT_IN_SECONDS."""
        assert (
            dialect.statement_timeout_sql(45)
            == "ALTER SESSION SET STATEMENT_TIMEOUT_IN_SECONDS = 45"
        )

    @staticmethod
    def _snowflake_raises(errno: int, msg: str) -> DbtDatabaseError:
        """What dbt-snowflake raises for a connector error: its exception_handler
        re-raises the text alone, the connector error left on ``__context__``."""
        error = ProgrammingError(
            msg=msg, errno=errno, sqlstate="57014", send_telemetry=False
        )
        handler = SnowflakeConnectionManager.exception_handler(MagicMock(), "select 1")
        with pytest.raises(DbtDatabaseError) as excinfo, handler:
            raise error
        return excinfo.value

    def test_timeout_error_is_recognized(self, dialect: SnowflakeDialect) -> None:
        exc = self._snowflake_raises(
            630,
            "Statement reached its statement or warehouse timeout of 120 "
            "second(s) and was canceled.",
        )
        assert dialect.is_statement_timeout_error(exc) is True

    def test_other_errors_are_not_timeouts(self, dialect: SnowflakeDialect) -> None:
        """A user or session cancel shares the timeout's SQLSTATE, 57014."""
        exc = self._snowflake_raises(604, "SQL execution canceled")
        assert dialect.is_statement_timeout_error(exc) is False

    def test_text_alone_is_not_a_timeout(self, dialect: SnowflakeDialect) -> None:
        message = (
            "000630 (57014): Statement reached its statement or warehouse "
            "timeout of 120 second(s) and was canceled."
        )
        assert dialect.is_statement_timeout_error(RuntimeError(message)) is False


class TestBigQueryDialect:
    """Tests for BigQuery dialect."""

    @pytest.fixture
    def dialect(self) -> BigQueryDialect:
        return BigQueryDialect()

    def test_name(self, dialect: BigQueryDialect) -> None:
        """BigQuery dialect has correct name."""
        assert dialect.name == "bigquery"

    def test_param(self, dialect: BigQueryDialect) -> None:
        """BigQuery uses @paramN format."""
        assert dialect.param(1) == "@param1"
        assert dialect.param(2) == "@param2"

    def test_statement_timeout_sql_is_noop(self, dialect: BigQueryDialect) -> None:
        """BigQuery's cap rides the credentials, not SQL."""
        assert dialect.statement_timeout_sql(60) is None

    def test_a_job_stopped_at_its_timeout_is_recognized(
        self, dialect: BigQueryDialect
    ) -> None:
        stopped = {"reason": "stopped", "message": "Job timed out after 7s"}
        error = _error_result_to_exception(stopped, [stopped])
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is True

    @pytest.mark.parametrize("reason", ["invalidQuery", "rateLimitExceeded"])
    def test_other_errors_are_not_timeouts(
        self, dialect: BigQueryDialect, reason: str
    ) -> None:
        result = {"reason": reason, "message": "no"}
        error = _error_result_to_exception(result, [result])
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is False

    @pytest.mark.parametrize("authored", [None, 0])
    def test_a_profile_without_a_cap_narrows_nothing(
        self, dialect: BigQueryDialect, authored: int | None
    ) -> None:
        creds = {"job_execution_timeout_seconds": authored}
        assert dialect.resolve_timeout_seconds(creds, 120) == 120

    def test_a_negative_profile_cap_is_refused(self, dialect: BigQueryDialect) -> None:
        with pytest.raises(ValueError, match="job_execution_timeout_seconds"):
            dialect.resolve_timeout_seconds({"job_execution_timeout_seconds": -1}, 120)


class TestRedshiftDialect:
    """Tests for Redshift dialect."""

    @pytest.fixture
    def dialect(self) -> RedshiftDialect:
        return RedshiftDialect()

    def test_name(self, dialect: RedshiftDialect) -> None:
        """Redshift dialect has correct name."""
        assert dialect.name == "redshift"

    def test_connect_credentials_outlasts_the_statement_cap(
        self, dialect: RedshiftDialect
    ) -> None:
        creds = {"type": "redshift", "connect_timeout": 5}
        assert dialect.connect_credentials(creds, 120)["connect_timeout"] > 120
        assert creds["connect_timeout"] == 5

    def test_connect_credentials_adds_headroom_when_the_key_is_absent(
        self, dialect: RedshiftDialect
    ) -> None:
        creds = {"type": "redshift"}
        assert dialect.connect_credentials(creds, 120)["connect_timeout"] == 130
        assert "connect_timeout" not in creds

    def test_connect_credentials_keeps_a_larger_authored_budget(
        self, dialect: RedshiftDialect
    ) -> None:
        creds = {"type": "redshift", "connect_timeout": 300}
        assert dialect.connect_credentials(creds, 120)["connect_timeout"] == 300

    def test_param_like_postgres(self, dialect: RedshiftDialect) -> None:
        """Redshift uses PostgreSQL-style $N parameters."""
        assert dialect.param(1) == "$1"
        assert dialect.param(2) == "$2"

    def test_statement_timeout_sql_uses_integer_milliseconds(
        self, dialect: RedshiftDialect
    ) -> None:
        assert dialect.statement_timeout_sql(30) == "SET statement_timeout TO 30000"

    def test_timeout_error_is_recognized(self, dialect: RedshiftDialect) -> None:
        """Redshift words its statement timeout as a cancel; the SQLSTATE says it."""
        error = redshift_connector.ProgrammingError(
            {"S": "ERROR", "C": "57014", "M": "Query (150) cancelled on user's request"}
        )
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is True

    @pytest.mark.parametrize(
        "error",
        [
            redshift_connector.ProgrammingError(
                {"S": "ERROR", "C": "42703", "M": 'column "nope" does not exist'}
            ),
            # The client raises some errors with text, not the server's fields.
            redshift_connector.ProgrammingError("no result set"),
        ],
    )
    def test_other_errors_are_not_timeouts(
        self, dialect: RedshiftDialect, error: Exception
    ) -> None:
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is False


class TestSQLServerDialect:
    """Tests for SQL Server dialect."""

    @pytest.fixture
    def dialect(self) -> SQLServerDialect:
        return SQLServerDialect()

    def test_name(self, dialect: SQLServerDialect) -> None:
        """SQL Server dialect has correct name."""
        assert dialect.name == "sqlserver"

    def test_param(self, dialect: SQLServerDialect) -> None:
        """SQL Server uses @pN format."""
        assert dialect.param(1) == "@p1"
        assert dialect.param(2) == "@p2"

    def test_no_timeout_sql(self, dialect: SQLServerDialect) -> None:
        """T-SQL has no session-level SET for a per-statement cap."""
        assert dialect.statement_timeout_sql(30) is None

    def test_connect_credentials_writes_the_cap_it_is_given(
        self, dialect: SQLServerDialect
    ) -> None:
        """It does not re-decide against the profile: the enforced cap and the
        reported one stay a single number."""
        creds = dialect.connect_credentials(
            {"type": "sqlserver", "host": "h", "query_timeout": 5}, 30
        )
        assert creds["query_timeout"] == 30
        assert creds["host"] == "h"

    def test_connect_credentials_refuses_the_backend_that_ignores_the_cap(
        self, dialect: SQLServerDialect
    ) -> None:
        with pytest.raises(ValueError, match="mssql-python"):
            dialect.connect_credentials({"backend": "mssql-python"}, 30)

    def test_connect_credentials_leaves_the_source_config_alone(
        self, dialect: SQLServerDialect
    ) -> None:
        """The pool keys its connection pool on the dict it was handed."""
        source = {"type": "sqlserver", "host": "h"}
        dialect.connect_credentials(source, 30)
        assert "query_timeout" not in source

    @pytest.mark.parametrize(
        ("authored", "expected"),
        [
            # Looser than the ceiling: the ceiling stands.
            (9999, 30),
            # Stricter: the profile's own cap stands.
            (5, 5),
            ("5", 5),
            # dbt-sqlserver's "no timeout" narrows nothing.
            (0, 30),
            ("0", 30),
            (None, 30),
        ],
    )
    def test_resolve_timeout_seconds_applies_the_cap_as_a_ceiling(
        self, dialect: SQLServerDialect, authored: object, expected: int
    ) -> None:
        assert (
            dialect.resolve_timeout_seconds({"query_timeout": authored}, 30) == expected
        )

    def test_an_unauthored_query_timeout_narrows_nothing(
        self, dialect: SQLServerDialect
    ) -> None:
        assert dialect.resolve_timeout_seconds({"type": "sqlserver"}, 30) == 30

    @pytest.mark.parametrize("authored", ["soon", "", [30], 1.5, -1, True])
    def test_resolve_timeout_seconds_rejects_a_value_dbt_sqlserver_rejects(
        self, dialect: SQLServerDialect, authored: object
    ) -> None:
        """A bool is an int in Python: True must not read as a 1s cap."""
        with pytest.raises(ValueError, match="query_timeout"):
            dialect.resolve_timeout_seconds({"query_timeout": authored}, 30)

    def test_timeout_error_is_recognized(
        self, dialect: SQLServerDialect, fake_pyodbc: type[Exception]
    ) -> None:
        error = fake_pyodbc(
            "HYT00",
            "[HYT00] [Microsoft][ODBC Driver 18 for SQL Server]Query timeout "
            "expired (0) (SQLExecDirectW)",
        )
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is True

    def test_other_errors_are_not_timeouts(
        self, dialect: SQLServerDialect, fake_pyodbc: type[Exception]
    ) -> None:
        error = fake_pyodbc("42S22", "[42S22] Invalid column name 'nope'. (207)")
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is False


class TestDatabricksDialect:
    """Tests for Databricks dialect."""

    @pytest.fixture
    def dialect(self) -> DatabricksDialect:
        return DatabricksDialect()

    def test_name(self, dialect: DatabricksDialect) -> None:
        """Databricks dialect has correct name."""
        assert dialect.name == "databricks"

    def test_param(self, dialect: DatabricksDialect) -> None:
        """Databricks uses :paramN format."""
        assert dialect.param(1) == ":param1"
        assert dialect.param(2) == ":param2"

    def test_statement_timeout_sql_is_noop(self, dialect: DatabricksDialect) -> None:
        """Databricks has no verified session-level timeout SQL across all compute types."""
        assert dialect.statement_timeout_sql(90) is None


class TestAthenaDialect:
    """Tests for Athena dialect."""

    @pytest.fixture
    def dialect(self) -> AthenaDialect:
        return AthenaDialect()

    def test_name(self, dialect: AthenaDialect) -> None:
        """Athena dialect has correct name."""
        assert dialect.name == "athena"

    def test_param(self, dialect: AthenaDialect) -> None:
        """Athena uses ? for parameters."""
        assert dialect.param(1) == "?"
        assert dialect.param(2) == "?"


class TestClickHouseDialect:
    """Tests for ClickHouse dialect."""

    @pytest.fixture
    def dialect(self) -> ClickHouseDialect:
        return ClickHouseDialect()

    def test_name(self, dialect: ClickHouseDialect) -> None:
        assert dialect.name == "clickhouse"

    def test_param(self, dialect: ClickHouseDialect) -> None:
        """ClickHouse drivers bind named %(name)s parameters."""
        assert dialect.param(1) == "%(p1)s"
        assert dialect.param(2) == "%(p2)s"
        assert dialect.uses_named_params is True

    def test_driver_limit_is_not_trusted(self, dialect: ClickHouseDialect) -> None:
        """dbt-clickhouse accepts execute(limit=) and ignores it, so the row cap
        must come from the post-fetch slice."""
        assert dialect.cursor_supports_driver_limit is False

    def test_no_timeout_sql(self, dialect: ClickHouseDialect) -> None:
        """The cap travels as a connection setting, not a SET."""
        assert dialect.statement_timeout_sql(30) is None

    def test_connect_credentials_caps_an_unset_profile(
        self, dialect: ClickHouseDialect
    ) -> None:
        creds = dialect.connect_credentials({"type": "clickhouse", "host": "h"}, 30)
        assert creds["custom_settings"] == {"max_execution_time": 30}
        assert creds["host"] == "h"

    def test_connect_credentials_writes_the_cap_it_is_given(
        self, dialect: ClickHouseDialect
    ) -> None:
        """It does not re-decide against the profile: deciding twice is how the
        enforced cap drifts from the reported one."""
        creds = dialect.connect_credentials(
            {"custom_settings": {"max_execution_time": 5}}, 30
        )
        assert creds["custom_settings"]["max_execution_time"] == 30

    def test_connect_credentials_leaves_the_source_config_alone(
        self, dialect: ClickHouseDialect
    ) -> None:
        """The pool keys its connection pool on the dict it was handed, so a
        mutation here would fork pools by cap."""
        source = {"type": "clickhouse", "custom_settings": {"max_threads": 2}}
        dialect.connect_credentials(source, 30)
        assert source["custom_settings"] == {"max_threads": 2}

    @pytest.mark.parametrize(
        ("authored", "expected"),
        [
            # Looser than the ceiling: the ceiling stands.
            (9999, 30),
            # Stricter: the profile's own cap stands, normalized to whole seconds.
            (5, 5),
            ("5", 5),
            (5.0, 5),
        ],
    )
    def test_resolve_timeout_seconds_applies_the_cap_as_a_ceiling(
        self, dialect: ClickHouseDialect, authored: object, expected: int
    ) -> None:
        resolved = dialect.resolve_timeout_seconds(
            {"custom_settings": {"max_execution_time": authored}}, 30
        )
        assert resolved == expected

    def test_the_enforced_cap_is_the_one_written_to_the_connection(
        self, dialect: ClickHouseDialect
    ) -> None:
        """What a timeout error reports is _timeout_seconds, so the resolved cap
        and the setting the warehouse enforces must be the same number."""
        source = {"custom_settings": {"max_execution_time": 5}}
        resolved = dialect.resolve_timeout_seconds(source, 120)
        creds = dialect.connect_credentials(source, resolved)
        assert resolved == 5
        assert creds["custom_settings"]["max_execution_time"] == 5

    def test_a_null_setting_is_an_unset_one(self, dialect: ClickHouseDialect) -> None:
        """YAML `max_execution_time:` with no value is absence, not a value to
        weigh against the ceiling."""
        source = {"custom_settings": {"max_execution_time": None}}
        assert dialect.resolve_timeout_seconds(source, 30) == 30

    @pytest.mark.parametrize(
        "authored",
        [
            "soon",
            "",
            [30],
            # ClickHouse types the setting UInt64 and casts with int(), so a
            # fractional cap truncates — and 0 means NO limit, so 0.5 would
            # disable the cap the feature exists to enforce.
            0.5,
            0,
            -1,
            float("nan"),
            float("inf"),
            "nan",
            # bool is an int in Python; True must not read as a 1s cap.
            True,
        ],
    )
    def test_resolve_timeout_seconds_rejects_a_cap_clickhouse_cannot_honor(
        self, dialect: ClickHouseDialect, authored: object
    ) -> None:
        """No guess is safe: keeping it may run uncapped, overwriting it may cap
        what the author did not ask to cap."""
        with pytest.raises(ValueError, match="max_execution_time"):
            dialect.resolve_timeout_seconds(
                {"custom_settings": {"max_execution_time": authored}}, 30
            )

    def test_other_dialects_carry_neither_seam(self) -> None:
        """Both base seams are no-ops: only ClickHouse's and SQL Server's caps are
        credential-shaped and only their profiles can spell a cap of their own."""
        source = {"type": "postgres", "host": "h"}
        postgres = get_dialect("postgres")
        assert postgres.connect_credentials(source, 30) is source
        assert postgres.resolve_timeout_seconds(source, 30) == 30

    @pytest.mark.parametrize(
        "error",
        [
            clickhouse_http.DatabaseError("Timeout exceeded", code=159),
            clickhouse_native.ServerException("Timeout exceeded", code=159),
        ],
        ids=["http", "native"],
    )
    def test_timeout_error_is_recognized(
        self, dialect: ClickHouseDialect, error: Exception
    ) -> None:
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is True

    @pytest.mark.parametrize(
        "error",
        [
            clickhouse_http.DatabaseError("Unknown identifier", code=47),
            clickhouse_native.ServerException("Unknown identifier", code=47),
            # Detail hidden, code unknown: nothing says it was a timeout.
            clickhouse_http.DatabaseError("The ClickHouse server returned an error"),
            RuntimeError(
                "Code: 159. DB::Exception: Timeout exceeded (TIMEOUT_EXCEEDED)"
            ),
        ],
        ids=["http", "native", "no-code", "text"],
    )
    def test_other_errors_are_not_timeouts(
        self, dialect: ClickHouseDialect, error: Exception
    ) -> None:
        assert dialect.is_statement_timeout_error(_as_dbt_raises(error)) is False


class TestDialectRegistry:
    """Tests for the dialect registry and get_dialect() function."""

    def test_get_postgres_dialect(self) -> None:
        """Get PostgreSQL dialect."""
        dialect = get_dialect("postgres")
        assert isinstance(dialect, PostgresDialect)
        assert dialect.name == "postgres"

    def test_get_postgresql_alias(self) -> None:
        """postgresql is an alias for postgres."""
        dialect = get_dialect("postgresql")
        assert isinstance(dialect, PostgresDialect)

    def test_get_duckdb_dialect(self) -> None:
        """Get DuckDB dialect."""
        dialect = get_dialect("duckdb")
        assert isinstance(dialect, DuckDBDialect)

    def test_get_mysql_dialect(self) -> None:
        """Get MySQL dialect."""
        dialect = get_dialect("mysql")
        assert isinstance(dialect, MySQLDialect)

    def test_get_mariadb_alias(self) -> None:
        """mariadb is an alias for mysql."""
        dialect = get_dialect("mariadb")
        assert isinstance(dialect, MySQLDialect)

    def test_get_snowflake_dialect(self) -> None:
        """Get Snowflake dialect."""
        dialect = get_dialect("snowflake")
        assert isinstance(dialect, SnowflakeDialect)

    def test_get_bigquery_dialect(self) -> None:
        """Get BigQuery dialect."""
        dialect = get_dialect("bigquery")
        assert isinstance(dialect, BigQueryDialect)

    def test_get_redshift_dialect(self) -> None:
        """Get Redshift dialect."""
        dialect = get_dialect("redshift")
        assert isinstance(dialect, RedshiftDialect)

    def test_get_sqlserver_dialect(self) -> None:
        """Get SQL Server dialect."""
        dialect = get_dialect("sqlserver")
        assert isinstance(dialect, SQLServerDialect)

    def test_get_mssql_alias(self) -> None:
        """mssql is an alias for sqlserver."""
        dialect = get_dialect("mssql")
        assert isinstance(dialect, SQLServerDialect)

    def test_get_databricks_dialect(self) -> None:
        """Get Databricks dialect."""
        dialect = get_dialect("databricks")
        assert isinstance(dialect, DatabricksDialect)

    def test_get_spark_alias(self) -> None:
        """spark shares Databricks' SQL grammar (SparkDialect subclasses
        DatabricksDialect) but is its own dialect, not a shared instance —
        dbt-spark's cursor lacks fetchmany, unlike dbt-databricks'."""
        dialect = get_dialect("spark")
        assert isinstance(dialect, SparkDialect)
        assert isinstance(dialect, DatabricksDialect)
        assert dialect is not get_dialect("databricks")

    def test_databricks_and_spark_differ_on_driver_limit_support(self) -> None:
        """The one behavioral difference this split exists for: dbt-databricks'
        cursor implements fetchmany, dbt-spark's (Hive/ODBC wrappers) does not."""
        assert get_dialect("databricks").cursor_supports_driver_limit is True
        assert get_dialect("spark").cursor_supports_driver_limit is False

    def test_get_athena_dialect(self) -> None:
        """Get Athena dialect."""
        dialect = get_dialect("athena")
        assert isinstance(dialect, AthenaDialect)

    def test_get_presto_alias(self) -> None:
        """presto is an alias for athena."""
        dialect = get_dialect("presto")
        assert isinstance(dialect, AthenaDialect)

    def test_get_trino_alias(self) -> None:
        """trino renders Athena's SQL under its own name."""
        dialect = get_dialect("trino")
        assert isinstance(dialect, AthenaDialect)
        assert dialect.name == "trino"

    @pytest.mark.parametrize(
        ("authored", "expected"),
        [(None, 120), ("90s", 90), ("1.5m", 90), ("1h", 120), ("500ms", 1)],
    )
    def test_trino_keeps_the_stricter_query_cap(
        self, authored: str | None, expected: int
    ) -> None:
        properties = {} if authored is None else {"query_max_run_time": authored}
        creds = {"type": "trino", "session_properties": properties}
        assert get_dialect("trino").resolve_timeout_seconds(creds, 120) == expected

    def test_trino_refuses_a_cap_it_cannot_compare(self) -> None:
        creds = {"type": "trino", "session_properties": {"query_max_run_time": "soon"}}
        with pytest.raises(ValueError, match="Trino duration"):
            get_dialect("trino").resolve_timeout_seconds(creds, 120)

    def test_trino_recognizes_its_own_time_limit_error(self) -> None:
        trino = get_dialect("trino")
        error = TrinoQueryError(
            {"errorName": "EXCEEDED_TIME_LIMIT", "errorType": "INSUFFICIENT_RESOURCES"}
        )
        assert trino.is_statement_timeout_error(error)
        assert not trino.is_statement_timeout_error(
            TrinoQueryError({"errorName": "USER_CANCELED", "errorType": "USER_ERROR"})
        )
        assert not trino.is_statement_timeout_error(RuntimeError("EXCEEDED_TIME_LIMIT"))

    def test_get_clickhouse_dialect(self) -> None:
        """Get ClickHouse dialect."""
        dialect = get_dialect("clickhouse")
        assert isinstance(dialect, ClickHouseDialect)

    def test_unknown_dialect_raises_naming_type_and_registered(self) -> None:
        """An unregistered type is a bug or typo; guessing Postgres hides it."""
        with pytest.raises(ValueError, match="unknown_db") as exc:
            get_dialect("unknown_db")
        assert "postgres" in str(exc.value)
        assert "lakecompute" in str(exc.value)

    def test_case_insensitive(self) -> None:
        """Dialect lookup is case-insensitive."""
        dialect = get_dialect("POSTGRES")
        assert isinstance(dialect, PostgresDialect)

        dialect = get_dialect("MySQL")
        assert isinstance(dialect, MySQLDialect)

    def test_singleton_instances(self) -> None:
        """Same dialect instance is returned for repeated calls."""
        dialect1 = get_dialect("postgres")
        dialect2 = get_dialect("postgres")
        assert dialect1 is dialect2

        dialect3 = get_dialect("postgresql")
        assert dialect1 is dialect3

    def test_dialects_dict_contains_all(self) -> None:
        """DIALECTS dict contains all expected entries."""
        expected_keys = [
            "postgres",
            "postgresql",
            "duckdb",
            "mysql",
            "mariadb",
            "snowflake",
            "bigquery",
            "redshift",
            "sqlserver",
            "mssql",
            "fabric",
            "databricks",
            "spark",
            "athena",
            "presto",
            "trino",
            "clickhouse",
        ]
        for key in expected_keys:
            assert key in DIALECTS, f"Missing dialect: {key}"

    def test_list_dialects(self) -> None:
        """list_dialects() returns all supported profile types."""
        dialects = list_dialects()
        assert "postgres" in dialects
        assert "mysql" in dialects
        assert "duckdb" in dialects
        assert len(dialects) >= 15  # At least all the expected keys


class TestDialectEdgeCases:
    """Tests for edge cases and boundary conditions."""

    def test_param_index_zero(self) -> None:
        """Param index 0 (unusual but valid)."""
        dialect = PostgresDialect()
        assert dialect.param(0) == "$0"

    def test_param_large_index(self) -> None:
        """Large param index."""
        dialect = PostgresDialect()
        assert dialect.param(999) == "$999"

    def test_params_generates_correct_count(self) -> None:
        """params() generates exactly the requested count."""
        dialect = BigQueryDialect()
        params = dialect.params(5)
        assert len(params) == 5
        assert params == ["@param1", "@param2", "@param3", "@param4", "@param5"]
