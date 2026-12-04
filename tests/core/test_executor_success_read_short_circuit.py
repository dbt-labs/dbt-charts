"""Regression tests for the DuckDB success-cache short-circuit in Executor.execute_query.

Verifies that:
- A hit in the DuckDB success cache short-circuits adapter execution entirely.
- The in-memory cache is warmed on a DuckDB hit (second call skips DuckDB too).
- force_refresh=True bypasses the DuckDB success cache and calls the adapter.
"""

from dbt_charts.core.execute.duckdb_cache import compute_query_hash
from dbt_charts.core.execute.plan import plan
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache

from .._results import rows_result
from .._run import Run
from .._scripted_env import ScriptedBackend, scripted_env

BOARD_YAML = """
title: Test
queries:
  revenue:
    sql: SELECT amount FROM orders
    source: test_profile
charts:
  c:
    query: revenue
    type: kpi
    value: amount
rows:
  - c
"""

CACHED_ROWS = [{"amount": 999}]


def _make_executor(result_cache: TrivialDuckDBCache) -> tuple[Run, ScriptedBackend]:
    """Return (executor, backend) with a backend that raises if called."""
    mock_registry_backend = ScriptedBackend(
        error=AssertionError(
            "backend.execute() must not be called — should have hit result cache",
        )
    )
    executor = Run(
        BOARD_YAML,
        env=scripted_env(mock_registry_backend),
        result_cache=result_cache,
    )
    return executor, mock_registry_backend


BOARD_SLUG = "Test"


def _seed_cache(cache: TrivialDuckDBCache) -> None:
    """Seed the DuckDB cache with CACHED_ROWS for the 'revenue' query.

    Uses the planned query's cache key — the single source of truth — so the
    seeded key always matches what execute_query will look up.
    """
    run = Run(BOARD_YAML, env=scripted_env(ScriptedBackend()))
    [planned] = plan(run.ctx, ["revenue"])
    source_hash, query_hash, variables_hash = planned.cache_key

    cache.put(
        source_hash,
        query_hash,
        variables_hash,
        rows_result(CACHED_ROWS),
        board_slug=BOARD_SLUG,
        query_name="revenue",
    )


class TestDuckDBSuccessCacheShortCircuit:
    """execute_query returns cached rows without calling the adapter."""

    def test_hit_returns_cached_rows_without_adapter_call(self):
        """Canonical regression test: seeded DuckDB cache → adapter never called."""
        cache = TrivialDuckDBCache()
        try:
            _seed_cache(cache)
            executor, mock_registry_backend = _make_executor(cache)

            rows = executor.execute_query("revenue")

            assert rows == CACHED_ROWS
            assert mock_registry_backend.execute.call_count == 0
        finally:
            cache.close()

    def test_in_memory_warmed_on_duckdb_hit(self):
        """DuckDB is hit once; second call within same process is served from memory."""
        cache = TrivialDuckDBCache()
        try:
            _seed_cache(cache)
            executor, mock_registry_backend = _make_executor(cache)

            # Patch get() to count real DuckDB reads
            original_get = cache.get
            duckdb_read_count = []

            def counting_get(*args, **kwargs):
                result = original_get(*args, **kwargs)
                if result is not None:
                    duckdb_read_count.append(1)
                return result

            cache.get = counting_get  # type: ignore[method-assign]

            rows1 = executor.execute_query("revenue")
            rows2 = executor.execute_query("revenue")

            assert rows1 == CACHED_ROWS
            assert rows2 == CACHED_ROWS
            # DuckDB should have been read exactly once; second served from in-memory
            assert len(duckdb_read_count) == 1
            assert mock_registry_backend.execute.call_count == 0
        finally:
            cache.close()

    def test_force_refresh_bypasses_duckdb_and_calls_adapter(self):
        """force_refresh=True clears cache and hits the adapter, not DuckDB."""
        cache = TrivialDuckDBCache()
        try:
            _seed_cache(cache)
            fresh_rows = [{"amount": 1}]
            mock_registry_backend = ScriptedBackend(fresh_rows)
            mock_registry = scripted_env(mock_registry_backend)

            executor = Run(
                BOARD_YAML,
                env=mock_registry,
                result_cache=cache,
            )

            rows = executor.execute_query("revenue", force_refresh=True)

            assert rows == fresh_rows
            assert mock_registry_backend.execute.call_count == 1
        finally:
            cache.close()

    def test_no_result_cache_configured_hits_adapter(self):
        """When no result cache is configured, adapter is always called."""
        mock_registry_backend = ScriptedBackend([{"amount": 42}])
        mock_registry = scripted_env(mock_registry_backend)

        executor = Run(
            BOARD_YAML,
            env=mock_registry,
            result_cache=None,
        )

        rows = executor.execute_query("revenue", use_cache=False)
        assert rows == [{"amount": 42}]
        assert mock_registry_backend.execute.call_count == 1

    def test_stale_cache_entry_with_different_query_hash_misses(self):
        """A cache entry with a different query_hash is not returned (stale SQL guard).

        Simulates the scenario where board.yaml is edited to change the SQL after
        data was cached.  The short-circuit must return a miss so the adapter
        runs and produces fresh data.
        """
        cache = TrivialDuckDBCache()
        try:
            # Seed cache with a DIFFERENT query_hash (as if SQL had changed)
            stale_hash = compute_query_hash("SELECT old_column FROM old_table")
            [planned] = plan(
                Run(BOARD_YAML, env=scripted_env(ScriptedBackend())).ctx, ["revenue"]
            )
            source_hash, _, variables_hash = planned.cache_key
            cache.put(
                source_hash,
                stale_hash,
                variables_hash,
                rows_result([{"amount": 0}]),  # stale rows
                board_slug=BOARD_SLUG,
                query_name="revenue",
            )

            # Adapter returns fresh data
            fresh_rows = [{"amount": 999}]
            mock_registry_backend = ScriptedBackend(fresh_rows)
            mock_registry = scripted_env(mock_registry_backend)

            executor = Run(
                BOARD_YAML,
                env=mock_registry,
                result_cache=cache,
            )

            rows = executor.execute_query("revenue")

            # Stale cache entry must be ignored; fresh data from adapter
            assert rows == fresh_rows
            assert mock_registry_backend.execute.call_count == 1
        finally:
            cache.close()
