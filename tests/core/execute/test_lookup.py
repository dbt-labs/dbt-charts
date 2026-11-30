"""Lookup stage: plain-data partition of planned queries into hits, misses and failures."""

from datetime import UTC, datetime, timedelta
from typing import Any
from unittest.mock import Mock

import pytest

from dbt_charts.core.column_types import TruncatedReason
from dbt_charts.core.diagnostics.execution import QueryError
from dbt_charts.core.execute.cache_backend import (
    CachedQueryFailure,
    CacheHit,
    CacheOutcome,
    QueryResultCache,
    ResultRows,
    TruncationInfo,
)
from dbt_charts.core.execute.lookup import lookup, memo_key
from dbt_charts.core.execute.plan import QueryRun
from dbt_charts.core.execute.query_plan import PlannedCache, PlannedSqlQuery

from ..._lookup import planned_query, sql_entry
from ..._results import rows_result

KEY = ("s", "q", "v")
WRITTEN = datetime(2026, 1, 1, tzinfo=UTC)
POLICY: PlannedCache = {"enabled": True, "ttl": "1h", "prefetch": False}


def FakeCache(outcome: CacheOutcome | None) -> Mock:
    cache = Mock(spec=QueryResultCache)
    cache.get.return_value = outcome
    return cache


def _query(
    incremental: str | None = None, cache: PlannedCache = POLICY
) -> PlannedSqlQuery:
    return sql_entry("SELECT 1", source="db", cache=cache, incremental=incremental)


def _probe(
    query: PlannedSqlQuery, use_store: bool = True, tailable: bool = True
) -> QueryRun:
    return planned_query("q", query, KEY, use_store, tailable=tailable)


def _hit(rows: list[dict[str, Any]]) -> CacheHit:
    result = rows_result(rows)
    return CacheHit(result.rows, result.schema, WRITTEN)


def _run(
    probe: QueryRun,
    cache: Mock | None = None,
    memo: dict[tuple[str, str, str, str], ResultRows] | None = None,
    errors: dict[str, Exception] | None = None,
    force_refresh: bool = False,
    resume_incremental: bool = True,
):
    return lookup(
        [probe],
        memo=memo or {},
        errors=errors or {},
        result_cache=cache,
        force_refresh=force_refresh,
        resume_incremental=resume_incremental,
    )


def test_store_hit_carries_written_at_and_reader_ttl() -> None:
    cache = FakeCache(_hit([{"a": 1}]))
    found = _run(_probe(_query()), cache)
    assert found.hits["q"].result.rows == [{"a": 1}]
    assert found.hits["q"].written_at == WRITTEN
    assert not found.misses and not found.failures
    cache.get.assert_called_once_with(*KEY, ttl=timedelta(hours=1))


def test_empty_store_is_a_miss() -> None:
    found = _run(_probe(_query()), FakeCache(None))
    assert [m.name for m in found.misses] == ["q"]
    assert found.misses[0].cache_key == KEY and found.misses[0].tail is None


def test_memo_hit_reads_no_store() -> None:
    query = _query()
    cache = FakeCache(None)
    memo = {memo_key(query, KEY): rows_result([{"a": 2}])}
    found = _run(_probe(query), cache, memo)
    assert found.hits["q"].written_at is None
    assert not cache.get.called


def test_no_store_reads_only_the_memo() -> None:
    cache = FakeCache(_hit([{"a": 1}]))
    found = _run(_probe(_query(), use_store=False), cache)
    assert [m.name for m in found.misses] == ["q"] and not cache.get.called
    disabled = _query(cache={"enabled": False, "ttl": None, "prefetch": False})
    assert _run(_probe(disabled), cache).misses and not cache.get.called


def test_incremental_hit_is_a_miss_carrying_its_tail() -> None:
    cache = FakeCache(_hit([{"d": 1}, {"d": 3}, {"d": 2}]))
    found = _run(_probe(_query(incremental="d")), cache)
    tail = found.misses[0].tail
    assert tail is not None and tail.watermark == 3
    assert tail.prior_rows == [{"d": 1}, {"d": 3}, {"d": 2}]
    assert tail.written_at == WRITTEN and not found.hits


def test_incremental_hit_is_a_plain_hit_when_not_resuming() -> None:
    cache = FakeCache(_hit([{"d": 1}]))
    found = _run(_probe(_query(incremental="d")), cache, resume_incremental=False)
    assert "q" in found.hits and not found.misses


def test_incremental_hit_on_file_source_is_a_plain_hit() -> None:
    cache = FakeCache(_hit([{"d": 1}]))
    found = _run(_probe(_query(incremental="d"), tailable=False), cache)
    assert "q" in found.hits and not found.misses


def test_incremental_watermark_column_missing_is_a_failure() -> None:
    cache = FakeCache(_hit([{"x": 1}]))
    found = _run(_probe(_query(incremental="d")), cache)
    assert isinstance(found.failures["q"].error, QueryError)
    assert not found.hits and not found.misses


def test_cached_failure_replays_with_its_code_and_time() -> None:
    failure = CachedQueryFailure("QueryError", "boom", None, {"k": 1}, "", WRITTEN)
    found = _run(_probe(_query()), FakeCache(failure))
    replay = found.failures["q"]
    assert replay.failed_at == WRITTEN
    assert isinstance(replay.error, QueryError)
    assert replay.error.fields == {"k": 1, "query_name": "q"}
    assert replay.error.__cause__ is failure


def test_error_memo_replays_before_the_store() -> None:
    cache = FakeCache(_hit([{"a": 1}]))
    stored = QueryError("bad", "q")
    found = _run(_probe(_query()), cache, errors={"q": stored})
    assert found.failures["q"].error is stored
    assert found.failures["q"].failed_at is None and not cache.get.called


def test_force_refresh_misses_despite_memo_and_store() -> None:
    query = _query()
    cache = FakeCache(_hit([{"a": 1}]))
    memo = {memo_key(query, KEY): rows_result([{"a": 2}])}
    found = _run(_probe(query), cache, memo, {"q": QueryError("x")}, True)
    assert [m.name for m in found.misses] == ["q"]
    assert not found.hits and not found.failures and not cache.get.called


def test_unregistered_failure_code_reruns() -> None:
    failure = CachedQueryFailure("QueryError", "m", "ERR-GONE-XYZ", {}, "", WRITTEN)
    found = _run(_probe(_query()), FakeCache(failure))
    assert [m.name for m in found.misses] == ["q"] and not found.failures


def _stored(rows: list[dict[str, Any]], reason: TruncatedReason) -> CacheHit:
    result = rows_result(rows)
    return CacheHit(result.rows, result.schema, WRITTEN, reason)


def test_store_hit_carries_the_writes_own_truncation() -> None:
    found = _run(_probe(_query()), FakeCache(_stored([{"a": 1}], "max_rows")))
    assert found.hits["q"].truncation == TruncationInfo("q", 1, "max_rows")


def test_a_stored_byte_cut_outranks_a_row_cut_from_a_lowered_ceiling(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("dbt_charts.core.compile.config.resolve_max_rows", lambda: 1)
    stored = _stored([{"a": 1}, {"a": 2}], "max_result_bytes")
    hit = _run(_probe(_query()), FakeCache(stored)).hits["q"]
    assert hit.result.rows == [{"a": 1}]
    assert hit.truncation == TruncationInfo("q", 1, "max_result_bytes")


def test_a_byte_cut_from_a_lowered_budget_outranks_a_stored_row_cut(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(
        "dbt_charts.core.compile.config.resolve_max_result_bytes", lambda: 10
    )
    stored = _stored([{"a": 1}, {"a": 2}], "max_rows")
    hit = _run(_probe(_query()), FakeCache(stored)).hits["q"]
    assert hit.result.rows == [{"a": 1}]
    assert hit.truncation == TruncationInfo("q", 1, "max_result_bytes")


def test_a_stored_truncated_incremental_entry_refreshes_in_full() -> None:
    stored = _stored([{"ts": 1}], "max_result_bytes")
    found = _run(_probe(_query(incremental="ts")), FakeCache(stored))
    assert [(m.name, m.tail) for m in found.misses] == [("q", None)]


def test_store_hit_over_a_lowered_ceiling_carries_the_truncation(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("dbt_charts.core.compile.config.resolve_max_rows", lambda: 1)
    found = _run(_probe(_query()), FakeCache(_hit([{"a": 1}, {"a": 2}])))
    hit = found.hits["q"]
    assert hit.result.rows == [{"a": 1}]
    assert hit.truncation == TruncationInfo("q", 1, "max_rows")


def _failure(code: str, message: str) -> CachedQueryFailure:
    return CachedQueryFailure(
        error_class="QueryError",
        error_message=message,
        error_code=code,
        error_fields={},
        traceback="",
        failed_at=datetime(2026, 1, 1, tzinfo=UTC),
    )


def test_a_replayed_warehouse_error_recovers_the_warehouses_text_from_its_stored_message() -> (
    None
):
    from dbt_charts.core.diagnostics.codes_execute import ERR_BINDER_UNKNOWN_RELATION
    from dbt_charts.core.execute.lookup import _replayed_query_error

    stored = ERR_BINDER_UNKNOWN_RELATION.message_template.format(
        detail="Catalog Error: Table with name t does not exist!"
    )
    error = _replayed_query_error(_failure("ERR-BINDER-UNKNOWN-RELATION", stored), "q")
    assert error.detail == "Catalog Error: Table with name t does not exist!"
    assert str(error) == stored


def test_a_replayed_message_that_is_not_its_codes_template_recovers_no_text() -> None:
    from dbt_charts.core.execute.lookup import _replayed_query_error

    error = _replayed_query_error(
        _failure("ERR-BINDER-UNKNOWN-RELATION", "File-source execution failed: boom"),
        "q",
    )
    assert error.detail is None
    short = _replayed_query_error(_failure("ERR-BINDER-UNKNOWN-RELATION", "."), "q")
    assert short.detail is None


def test_a_memoized_coded_error_keeps_its_fields_and_the_warehouses_text() -> None:
    from dbt_charts.core.diagnostics.base import DbtChartsError
    from dbt_charts.core.diagnostics.codes_execute import ERR_BINDER_UNKNOWN_RELATION
    from dbt_charts.core.execute.lookup import _memoized_error

    stored = DbtChartsError.from_code(
        ERR_BINDER_UNKNOWN_RELATION, detail="Catalog Error: no t", source="warehouse"
    )
    error = _memoized_error(stored, "q")
    assert error.detail == "Catalog Error: no t"
    assert error.fields["source"] == "warehouse"
    assert error.fields["query_name"] == "q"
