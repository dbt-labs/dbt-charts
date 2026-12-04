"""A ``QueryRun`` built by hand, for tests of the stages after planning."""

from dbt_charts.core.execute.plan import CacheKey, QueryRun
from dbt_charts.core.execute.query_plan import PlannedQuery

from ._plans import sql_entry


def planned_query(
    name: str,
    entry: PlannedQuery | None = None,
    cache_key: CacheKey = ("", "", ""),
    use_store: bool = True,
    tailable: bool = True,
    upstreams: tuple[QueryRun, ...] = (),
) -> QueryRun:
    return QueryRun(
        name,
        entry or sql_entry("SELECT 1"),
        lambda: None,
        {upstream.name: upstream for upstream in upstreams},
        cache_key,
        use_store,
        tailable,
        {},
    )
