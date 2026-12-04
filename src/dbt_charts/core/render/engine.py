"""Seam to the in-process Rust render engine (`dbt_charts._engine`).

Translates the engine's `{code, params}` error into a raised `ChartDataError`; an engine
refusal (`ERR-ENGINE-REFUSED`) is an engine gap and raises like any other error. Warnings
are `engine_warnings`'s.
"""

from __future__ import annotations

from collections.abc import Generator, Iterable, Mapping
from contextlib import contextmanager
from contextvars import ContextVar
from types import MappingProxyType

from dbt_charts import _engine
from dbt_charts.core.diagnostics import REGISTRY
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.registry import ErrorCode
from dbt_charts.core.execute.cache_backend import TruncationInfo
from dbt_charts.core.execute.rows_wire import JsonDict

_QUERY_TRUNCATIONS: ContextVar[Mapping[str, TruncationInfo]] = ContextVar(
    "dct_query_truncations", default=MappingProxyType({})
)


@contextmanager
def query_truncations(truncations: Mapping[str, TruncationInfo]) -> Generator[None]:
    """Scope the queries the row or byte limit cut, for one render: a chart drawn
    from one says so on the page. Outside a render nothing is cut."""
    token = _QUERY_TRUNCATIONS.set(MappingProxyType(dict(truncations)))
    try:
        yield
    finally:
        _QUERY_TRUNCATIONS.reset(token)


def chart_truncation(query_name: str | None) -> JsonDict | None:
    """The cut of a chart's own query, as the engine payload carries it."""
    cut = _QUERY_TRUNCATIONS.get().get(query_name) if query_name else None
    if cut is None:
        return None
    return {"reason": cut.reason}


def query_cuts(plan_keys: Iterable[str]) -> dict[str, JsonDict]:
    """Each query of the plan a limit cut, by plan key, as the engine's `QueryCut` takes it: it
    warns for the chart that reads one, and for one no chart reads."""
    cuts = _QUERY_TRUNCATIONS.get()
    return {
        key: {
            "query_name": cut.query_name,
            "reason": cut.reason,
            "kept_row_count": cut.kept_row_count,
            "upstreams": list(cut.upstreams),
        }
        for key in plan_keys
        if (cut := cuts.get(key)) is not None
    }


def chart_data_error(exc: _engine.RenderDiagnosticError) -> ChartDataError:
    registered = REGISTRY.get(exc.code)
    if not isinstance(registered, ErrorCode):
        raise TypeError(
            f"engine raised {exc.code}, which is not an error code"
        ) from exc
    if exc.cause_params is None:
        return ChartDataError.from_code(registered, **exc.params)
    # A re-keyed error (a pie's attached table) reads as its cause does, on the chart that holds it.
    error = ChartDataError.from_code(registered, **exc.cause_params)
    error.fields["chart_id"] = exc.params["chart_id"]
    return error
