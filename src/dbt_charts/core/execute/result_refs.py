"""Where the result cache holds the rows a render read, so a later reader fetches them from
there instead of carrying them."""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass
from datetime import timedelta

from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.execute.plan import (
    CacheKey,
    ExecContext,
    QueryRun,
    cache_policy,
    plan,
)


@dataclass(frozen=True)
class ResultRef:
    """A stored query result: its key, and the age bound the render read it under (None:
    none)."""

    cache_key: CacheKey
    ttl: timedelta | None


def result_refs(ctx: ExecContext, names: Iterable[str]) -> dict[str, ResultRef | None]:
    """Each of *names* a render of *ctx* can have read, and the `{{ queries.X.cache }}`
    upstreams a composed one reads through, by plan key: its stored result's `ResultRef`,
    or None for a query that never uses the store (`cache: false`, or a render that does
    not store). A name the plan cannot plan failed, and has no result."""
    refs: dict[str, ResultRef | None] = {}

    def add(run: QueryRun) -> None:
        refs[run.name] = (
            ResultRef(run.cache_key, cache_policy(run.entry).ttl_timedelta)
            if run.use_store
            else None
        )
        for upstream in run.upstreams.values():
            add(upstream)

    for name in names:
        try:
            runs = plan(ctx, [name])
        except ExecutionError:
            continue
        for run in runs:
            add(run)
    return refs
