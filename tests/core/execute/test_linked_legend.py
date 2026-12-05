"""`read_linked_legends`: the answer of each linked legend, and why one is refused."""

from __future__ import annotations

from dataclasses import replace

import pytest

from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.linked_legend import (
    LegendOptions,
    LegendRefusal,
    LegendRefused,
    LegendUnwrappable,
    _legend_column,
    read_linked_legends,
)
from dbt_charts.core.execute.plan import ExecContext
from dbt_charts.core.execute.query_plan import PlannedQuery, QueryPlan
from dbt_charts.core.execute.source_resolver import DefaultSourceResolver

from ..._plans import CACHE, plan_of, sql_entry
from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

BOARD = """
title: T
variables:
  pick:
    input: select
    options:
      static: ["1", "2"]
queries:
  q:
    source: mem
    sql: select n from t {% if pick %}where n = {{ pick }}{% endif %}
charts:
  c:
    query: q
    type: bar
    x: n
    y: n
    color: n
    link: "?pick={{ color }}"
rows:
  - c
"""

MEM = {"mem": {"type": "duckdb", "path": ":memory:"}}


def _env(backend: ScriptedBackend) -> ExecEnv:
    return replace(scripted_env(backend), resolver=DefaultSourceResolver())


def _ctx(plan: QueryPlan) -> ExecContext:
    return replace(Run(BOARD, _env(ScriptedBackend())).ctx, plan=plan)


_VALUES: PlannedQuery = {
    "type": "values",
    "source": None,
    "cache": CACHE,
    "formats": {},
    "depends_on": [],
    "spec": {},
    "schema": {},
}


@pytest.mark.parametrize(
    ("queries", "refusal", "detail"),
    [
        ({"q": _VALUES}, LegendRefusal.NOT_SQL, None),
        (
            {"q": sql_entry("select n from t", source="mem"), "x": _VALUES},
            LegendRefusal.SEMANTIC_LAYER,
            None,
        ),
        (
            {
                "q": sql_entry(
                    "select n from {{ queries.base.cache }}",
                    source="mem",
                    depends_on=["base"],
                ),
                "base": sql_entry("select 1 as n", source="mem"),
            },
            LegendRefusal.COMPOSES_CACHED_ROWS,
            None,
        ),
        (
            {"q": sql_entry("create table x as select 1 as n", source="mem")},
            LegendRefusal.UNWRAPPABLE,
            "it is a CREATE statement",
        ),
        (
            {"q": sql_entry("select n from t", source="nowhere")},
            LegendRefusal.SOURCE_UNREADABLE,
            "nowhere",
        ),
    ],
    ids=["not-sql", "semantic", "cache-refs", "unwrappable", "unresolved-source"],
)
def test_a_query_no_distinct_select_can_wrap_is_refused_by_kind(
    queries: dict[str, PlannedQuery], refusal: LegendRefusal, detail: str | None
) -> None:
    plan = plan_of(queries, project=MEM)
    ctx = _ctx(plan)
    ctx.memo.semantic_versions["mem"] = "|metricflow:x" if "x" in queries else ""

    with pytest.raises(LegendUnwrappable) as raised:
        _legend_column(plan, ctx, "q", "n")

    refused = raised.value.refused
    assert refused.refusal is refusal
    if detail is None:
        assert refused.detail is None
    else:
        assert refused.detail is not None
        assert detail in refused.detail


def test_a_failed_distinct_read_refuses_the_legend_with_the_query_error() -> None:
    run = Run(
        BOARD,
        _env(ScriptedBackend(error=RuntimeError("boom"))),
        variables={"pick": "1"},
    )

    answer = read_linked_legends(run.ctx, 1)["c"]

    assert isinstance(answer, LegendRefused)
    assert answer.refusal is LegendRefusal.READ_FAILED
    assert answer.detail is not None
    assert "boom" in answer.detail


def test_a_held_variable_reads_the_distinct_values_with_it_cleared() -> None:
    backend = ScriptedBackend([{"n": 1}, {"n": 2}])
    run = Run(BOARD, _env(backend), variables={"pick": "1"})

    answer = read_linked_legends(run.ctx, 1)["c"]

    assert isinstance(answer, LegendOptions)
    assert "where" not in backend.execute.call_args.args[1].sql
