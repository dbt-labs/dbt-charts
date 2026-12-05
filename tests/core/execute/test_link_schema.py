"""The link facts are gathered once per lookup, before render."""

from unittest.mock import MagicMock, patch

import pytest

from dbt_charts.core.diagnostics.execution import ExecutionError, QueryError
from dbt_charts.core.execute.link_schema import LinkProbe

_LOC = ("dw", "main", "orders")


def test_the_probe_runs_each_lookup_once() -> None:
    rows = [{"name": "id", "actual_type": "INTEGER"}]
    probe = LinkProbe(MagicMock())
    with (
        patch(
            "dbt_charts.core.execute.link_schema.run_query",
            return_value=MagicMock(error=None, data=rows),
        ) as run,
        patch(
            "dbt_charts.core.execute.link_schema.fetch_fk_edges", return_value=[]
        ) as fetch,
        patch(
            "dbt_charts.core.execute.link_schema.engine_dialect",
            return_value="duckdb",
        ),
    ):
        assert probe.columns_of(_LOC) == rows
        assert probe.columns_of(_LOC) == rows
        probe.fk_edges_of("dw", "orders")
        probe.fk_edges_of("dw", "orders")
    assert run.call_count == 1
    assert fetch.call_count == 1
    assert probe.dialect_of("dw") == "duckdb"


def test_columns_are_answered_as_board_names() -> None:
    rows = [
        {"name": "PRIORITY", "actual_type": "TEXT"},
        {"name": "Status", "actual_type": "TEXT"},
    ]
    probe = LinkProbe(MagicMock())
    with (
        patch(
            "dbt_charts.core.execute.link_schema.run_query",
            return_value=MagicMock(error=None, data=rows),
        ),
        patch(
            "dbt_charts.core.execute.link_schema.engine_dialect",
            return_value="snowflake",
        ),
    ):
        names = [row["name"] for row in probe.columns_of(("db", "SALES", "ORDERS"))]
    assert names == ["priority", "Status"]


def test_a_failed_schema_query_is_raised_not_an_empty_answer() -> None:
    missing = QueryError("Table main.orders not found")
    probe = LinkProbe(MagicMock())
    with (
        patch(
            "dbt_charts.core.execute.link_schema.run_query",
            return_value=MagicMock(error=missing, data=[]),
        ),
        pytest.raises(QueryError, match="not found"),
    ):
        probe.columns_of(_LOC)
    with pytest.raises(QueryError, match="not found"):
        probe.columns_of(_LOC)


def test_a_failed_lookup_is_recorded_and_raised_to_its_reader() -> None:
    boom = ExecutionError("corrupt manifest")
    probe = LinkProbe(MagicMock())
    with (
        patch("dbt_charts.core.execute.link_schema.fetch_fk_edges", side_effect=boom),
        patch(
            "dbt_charts.core.execute.link_schema.engine_dialect",
            return_value="duckdb",
        ),
    ):
        with pytest.raises(ExecutionError):
            probe.fk_edges_of("dw", "orders")
        with pytest.raises(ExecutionError):
            probe.fk_edges_of("dw", "orders")
    with pytest.raises(ExecutionError, match="corrupt manifest"):
        probe.fk_edges_of("dw", "orders")
