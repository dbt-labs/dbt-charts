"""BigQuery dialect implementation.

BigQuery uses:
- @param1, @param2 for named parameter placeholders
"""

from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from dbt_charts.core.dialects.base import SQLDialect, error_chain


class BigQueryDialect(SQLDialect):
    """BigQuery dialect with @paramN parameter style.

    BigQuery uses named parameters with @ prefix.

    Example:
        >>> dialect = BigQueryDialect()
        >>> dialect.param(1)
        '@param1'
    """

    name = "bigquery"
    time_zone_per_request = True
    # GoogleSQL quoted literals: backslashes introduce escape sequences (\', \\,
    # \n). Only the raw r'...' form exempts them, and nothing here emits one.
    # https://cloud.google.com/bigquery/docs/reference/standard-sql/lexical
    escapes_backslashes = True
    uses_named_params = True

    def resolve_timeout_seconds(
        self,
        creds: dict[str, Any],  # type-state: explicit_any — raw source_config
        seconds: int,
    ) -> int:
        """Narrow the ceiling to a profile that caps itself harder.

        dbt-bigquery reads an unset or ``0`` timeout as one day, so neither narrows.
        """
        authored = creds.get(
            "job_execution_timeout_seconds"
        )  # type-state: silent_fallback — absent means the profile sets no cap
        if not authored:
            return seconds
        if authored < 0:
            raise ValueError(
                f"job_execution_timeout_seconds must be >= 0, got {authored!r}"
            )
        return min(seconds, authored)

    def connect_credentials(
        self,
        creds: dict[str, Any],  # type-state: explicit_any — raw source_config
        seconds: int,
    ) -> dict[str, Any]:  # type-state: explicit_any — raw source_config
        """Put the resolved cap on the credentials' ``job_execution_timeout_seconds``.

        dbt-bigquery sets every job's ``job_timeout_ms`` from it, falling back
        to a day, so a cap set anywhere else on the client never reaches a job.
        """
        return {**creds, "job_execution_timeout_seconds": seconds}

    def is_statement_timeout_error(self, exc: Exception) -> bool:
        """Return True when BigQuery stopped the job at its ``job_timeout_ms``."""
        from google.api_core.exceptions import GoogleAPICallError  # noqa: PLC0415 — optional extra

        return any(
            isinstance(error, GoogleAPICallError)
            and bool(error.errors)
            and error.errors[0].get("reason") == "stopped"
            for error in error_chain(exc)
        )

    def zoned_date_expr(self, column: str, time_zone: str) -> str:
        """Read the DATETIME as UTC, then take its date in `time_zone`."""
        return f"DATE(TIMESTAMP({column}, 'UTC'), '{time_zone}')"

    def param(self, index: int) -> str:
        """Generate BigQuery parameter placeholder.

        BigQuery uses @paramN named style.

        Args:
            index: 1-based parameter index

        Returns:
            Parameter placeholder in @paramN format
        """
        return f"@param{index}"

    def bulk_schema_sql(self, scope: str = "") -> str:
        """Whole-warehouse columns from the region-wide INFORMATION_SCHEMA.

        BigQuery's INFORMATION_SCHEMA is scoped: a *region* view
        (``region-us.INFORMATION_SCHEMA.COLUMNS``) spans every dataset in one
        query, while an unqualified reference is per-dataset (the N+1 we avoid).
        ``scope`` must be the region qualifier (e.g. ``region-us``); without it we
        cannot address the whole warehouse, so raise and let the caller fall back
        to the on-demand schema tool.
        """
        if not scope:
            raise NotImplementedError("bigquery bulk_schema_sql requires a region")
        return (
            "SELECT table_schema, table_name, column_name, data_type "
            f"FROM `{scope}`.INFORMATION_SCHEMA.COLUMNS "
            "ORDER BY table_schema, table_name, ordinal_position"
        )

    def bulk_tables_sql(self, scope: str, schemas: Sequence[str]) -> str:
        """Whole-warehouse tables from the region-wide INFORMATION_SCHEMA."""
        if not scope:
            raise NotImplementedError("bigquery bulk_tables_sql requires a region")
        condition = self.schema_condition(schemas, "table_schema")
        where = f"WHERE {condition} "
        return (
            "SELECT table_schema, table_name "
            f"FROM `{scope}`.INFORMATION_SCHEMA.TABLES "
            f"{where}"
            "ORDER BY table_schema, table_name"
        )

    def quote(self, identifier: str) -> str:
        """Backtick-quote an identifier; GoogleSQL has no double-quoted form.

        A backtick inside one is escaped with a backslash, not by doubling —
        doubling is MySQL's rule, and GoogleSQL reads two backticks as the end
        of one quoted identifier and the start of another.

        https://cloud.google.com/bigquery/docs/reference/standard-sql/lexical
        """
        return "`" + identifier.replace("\\", "\\\\").replace("`", "\\`") + "`"
