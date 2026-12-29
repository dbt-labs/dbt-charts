"""SQL Server dialect implementation.

SQL Server uses:
- @p1, @p2, ... for parameter placeholders
"""

from __future__ import annotations

import sys
from datetime import date, datetime, time
from typing import Any

from dbt_charts.core.dialects.base import SQLDialect, error_chain


def _profile_cap_seconds(
    value: Any,  # type-state: explicit_any — raw profile value
) -> int:
    """A profile's ``query_timeout`` as whole seconds, where 0 means no cap.

    Accepts what dbt-sqlserver itself accepts: an int or an integer-like
    string, never a bool (an ``int`` in Python that would read ``true`` as one
    second) and never a negative.
    """
    if isinstance(value, bool) or not isinstance(value, (int, str)):
        raise ValueError(f"query_timeout must be whole seconds, got {value!r}")
    try:
        seconds = int(value)
    except ValueError as exc:
        raise ValueError(f"query_timeout must be whole seconds, got {value!r}") from exc
    if seconds < 0:
        raise ValueError(f"query_timeout must be >= 0 seconds, got {value!r}")
    return seconds


class SQLServerDialect(SQLDialect):
    """SQL Server dialect with @pN parameter style.

    SQL Server uses named parameters with @ prefix.

    statement_timeout_sql() is not overridden: T-SQL has no session-level
    ``SET`` for a per-statement cap. See :meth:`connect_credentials`.

    Example:
        >>> dialect = SQLServerDialect()
        >>> dialect.param(1)
        '@p1'
    """

    name = "sqlserver"
    # T-SQL character constants have one escape: an embedded quote is written as
    # two single quotation marks. Backslash carries no meaning.
    # https://learn.microsoft.com/en-us/sql/t-sql/data-types/constants-transact-sql
    escapes_backslashes = False
    uses_named_params = True

    def param(self, index: int) -> str:
        """Generate SQL Server parameter placeholder.

        SQL Server uses @pN named style.

        Args:
            index: 1-based parameter index

        Returns:
            Parameter placeholder in @pN format
        """
        return f"@p{index}"

    # T-SQL has no typed literals (`DATE '...'`) and no boolean literals.
    # https://learn.microsoft.com/en-us/sql/t-sql/data-types/constants-transact-sql
    def boolean_literal(self, value: bool) -> str:
        return "1" if value else "0"

    def date_literal(self, value: date) -> str:
        return f"CAST('{value.isoformat()}' AS DATE)"

    def timestamp_literal(self, value: datetime) -> str:
        return f"CAST('{value.isoformat()}' AS DATETIME2)"

    def time_literal(self, value: time) -> str:
        return f"CAST('{value.isoformat()}' AS TIME)"

    def resolve_timeout_seconds(
        self,
        creds: dict[str, Any],  # type-state: explicit_any — raw source_config
        seconds: int,
    ) -> int:
        """Narrow the ceiling to a profile that caps itself harder.

        ``query_timeout`` is a dbt profile key, so a value there is the author's
        own setting; the stricter of the two wins. ``0`` is dbt-sqlserver's "no
        timeout", which narrows nothing.
        """
        authored = creds.get(
            "query_timeout"
        )  # type-state: silent_fallback — an unauthored query_timeout narrows nothing, the documented dbt-sqlserver default
        if authored is None:
            return seconds
        cap = _profile_cap_seconds(authored)
        return min(seconds, cap) if cap else seconds

    def connect_credentials(
        self,
        creds: dict[str, Any],  # type-state: explicit_any — raw source_config
        seconds: int,
    ) -> dict[str, Any]:  # type-state: explicit_any — raw source_config
        """Put the resolved cap on the credentials' ``query_timeout``.

        dbt-sqlserver sets it as the pyodbc connection's ``timeout`` (the ODBC
        query timeout) when it opens the connection, so it holds for every
        statement on a pooled connection.

        Raises:
            ValueError: the ``mssql-python`` backend ignores the credential, so
                the cap would silently not hold.
        """
        if creds.get("backend") == "mssql-python":
            raise ValueError(
                "max_query_duration_seconds cannot be enforced on the "
                "mssql-python backend, which ignores query_timeout; use the "
                "default pyodbc backend"
            )
        return {**creds, "query_timeout": seconds}

    def is_statement_timeout_error(self, exc: Exception) -> bool:
        """Return True when the ODBC driver cancelled the statement at ``query_timeout``.

        pyodbc's ``args`` lead with the SQLSTATE: HYT00, timeout expired. A login
        timeout reports HYT00 too, but the connection is open before any
        statement runs, so a statement's HYT00 is its own timeout. pyodbc is read
        from ``sys.modules``, not imported: it needs the system's unixODBC to
        import, and a pyodbc error exists only once dbt-sqlserver has loaded it.
        """
        pyodbc = sys.modules.get("pyodbc")
        return pyodbc is not None and any(
            isinstance(error, pyodbc.Error) and error.args[0] == "HYT00"
            for error in error_chain(exc)
        )

    def month_expr(self, column: str) -> str:
        return f"DATEFROMPARTS(YEAR({column}), MONTH({column}), 1)"

    def quote(self, identifier: str) -> str:
        """Bracket-quote an identifier. T-SQL accepts double quotes only while
        QUOTED_IDENTIFIER is ON, which the connection does not control.

        https://learn.microsoft.com/en-us/sql/relational-databases/databases/database-identifiers
        """
        return "[" + identifier.replace("]", "]]") + "]"
