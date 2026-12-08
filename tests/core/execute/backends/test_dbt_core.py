"""The dbt-adapter backend reads its result on the pool's worker thread."""

from __future__ import annotations

import threading
from collections.abc import Iterator
from typing import Any
from unittest.mock import MagicMock, patch

import pytest
from google.cloud.bigquery.job.base import _error_result_to_exception

from dbt_charts.core.execute.backends.dbt_core import DbtBackend, _SourcePool
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.query_result import QueryDurationExceeded, RowFetchLimit
from dbt_charts.core.sources.models import DbtTargetSourceConfig
from dbt_charts.core.text.time_zones import UTC

_LIMIT = RowFetchLimit(limit=10, ceiling_binding=False, max_bytes=10_000_000)
_POSTGRES = DbtTargetSourceConfig(
    type="postgres", host="h", dbname="db", user="u", password="p"
)


class _RecordingCursor:
    """A psycopg2-style cursor that records the thread each fetch runs on."""

    description = [("n", 23, None, None, None, None, None)]

    def __init__(self, rows: int) -> None:
        self.rows = [(n,) for n in range(rows)]
        self.fetch_threads: list[str] = []

    def fetchmany(self, size: int) -> list[tuple[int]]:
        self.fetch_threads.append(threading.current_thread().name)
        chunk, self.rows = self.rows[:size], self.rows[size:]
        return chunk


def test_the_fetch_is_finished_on_the_worker_before_execute_returns() -> None:
    cursor = _RecordingCursor(rows=5)
    adapter = MagicMock()
    adapter.connections.add_query.return_value = (None, cursor)
    limit = RowFetchLimit(limit=3, ceiling_binding=True, max_bytes=10_000_000)

    with patch(
        "dbt_charts.core.execute.backends.dbt_adapter_factory.build_adapter",
        return_value=adapter,
    ):
        typed = DbtBackend(None).execute(
            _POSTGRES,
            ResolvedQuery(
                sql="SELECT n", params=(), setup_sql=(), limit=limit, time_zone=UTC
            ),
        )

    assert typed.rows == [(0,), (1,), (2,)]
    assert typed.truncated_reason == "max_rows"
    assert cursor.fetch_threads
    assert all(name.startswith("dct-srcpool") for name in cursor.fetch_threads)


_BIGQUERY = {
    "type": "bigquery",
    "project": "my-gcp-project",
    "dataset": "my_dataset",
    "method": "oauth",
    "threads": 1,
}


class _NoRows:
    schema: list[object] = []

    def __iter__(self) -> Iterator[object]:
        return iter(())


def _bigquery_client(result: _NoRows | Exception) -> MagicMock:
    """A BigQuery client whose every query job answers ``result()`` with *result*."""
    client = MagicMock()
    client.default_query_job_config = None
    job = client.query.return_value
    job.job_id, job.project, job.location = "job-1", "my-gcp-project", "US"
    if isinstance(result, Exception):
        job.result.side_effect = result
    else:
        job.result.return_value = result
    return client


def _run_bigquery(source: dict[str, Any], client: MagicMock, timeout: int) -> None:
    """One query through a real dbt-bigquery adapter talking to *client*."""
    with patch(
        "dbt.adapters.bigquery.connections.create_bigquery_client",
        return_value=client,
    ):
        pool = _SourcePool(source, max_workers=1, timeout_seconds=timeout)
        try:
            pool.execute("SELECT 1", setup_sql=None, time_zone="UTC", limit=_LIMIT)
        finally:
            pool.close()


def test_the_bigquery_job_dbt_submits_carries_the_cap() -> None:
    client = _bigquery_client(_NoRows())

    _run_bigquery(_BIGQUERY, client, timeout=7)

    assert client.query.call_args.kwargs["job_config"].job_timeout_ms == "7000"


def test_a_stricter_bigquery_profile_timeout_is_not_loosened_to_the_ceiling() -> None:
    client = _bigquery_client(_NoRows())
    source = {**_BIGQUERY, "job_execution_timeout_seconds": 5}

    _run_bigquery(source, client, timeout=120)

    assert client.query.call_args.kwargs["job_config"].job_timeout_ms == "5000"
    assert source["job_execution_timeout_seconds"] == 5


def test_a_bigquery_job_stopped_at_the_cap_is_classified_and_not_retried() -> None:
    """BigQuery cancels a job past its jobTimeoutMs with reason ``stopped``."""
    stopped = {
        "reason": "stopped",
        "message": "Job execution was cancelled: Job timed out after 7s",
    }
    client = _bigquery_client(_error_result_to_exception(stopped, [stopped]))

    with pytest.raises(QueryDurationExceeded) as excinfo:
        _run_bigquery(_BIGQUERY, client, timeout=7)

    assert excinfo.value.seconds == 7
    assert client.query.call_count == 1
