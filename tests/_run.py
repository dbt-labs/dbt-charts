"""A context plus its ledger: what one render of a test board shares.

Tests that read a query several times, or hand the same state to ``render``,
build one ``Run`` and call it; each read is the one-shot ``execute`` over the
shared ledger, so the per-render memo holds exactly as it does in a render.
"""

from collections.abc import Callable
from dataclasses import replace
from datetime import datetime
from typing import Any

from dbt_charts.core.compile.host_facts import HostFacts
from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.models.chart.normalized import Chart
from dbt_charts.core.compile.template.listings import ListingCall, TextListings
from dbt_charts.core.dbt_manifest import RawTableFormats
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.execute.cache_backend import QueryResultCache, ResultRows
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.link_schema import LinkSchema, UnplannedLinkSchemaError
from dbt_charts.core.execute.lookup import Ledger, Lookup, cache_hit_ats, lookup_names
from dbt_charts.core.execute.plan import (
    ExecContext,
    base_column_formats,
    host_facts,
    make_context,
    query_keys,
    render_with_range_filters,
    text_listings,
    utc_now,
)
from dbt_charts.core.execute.plan_names import document_keys, plan_key
from dbt_charts.core.execute.planned import Planned
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.execute.query_results import QueryResults, execute
from dbt_charts.core.execute.run import Outcome, run_misses
from dbt_charts.core.render import render
from dbt_charts.core.render.render_result import RenderResult

from ._compile import plan_of  # noqa: E402
from ._scripted_env import ScriptedBackend, scripted_env  # noqa: E402


class Run:
    """Also a lazy ``ResolveDataProvider``: each read executes through the ledger."""

    def __init__(
        self,
        board: Board,
        env: ExecEnv,
        use_cache: bool = True,
        result_cache: QueryResultCache | None = None,
        clock: Callable[[], datetime] = utc_now,
        board_slug: str | None = None,
        variables: VariableValues | None = None,
    ) -> None:
        self.board = board
        self.ctx: ExecContext = make_context(
            plan_of(board, env, clock(), variables, all_queries=True),
            env,
            use_cache,
            result_cache,
            clock,
            board_slug,
        )
        self.ledger = Ledger()

    def under(self, variables: VariableValues | None) -> ExecContext:
        """The context planned under *variables*, sharing this run's memos."""
        if not variables:
            return self.ctx
        planned = plan_of(
            self.board,
            self.ctx.env,
            self.ctx.rendered_at,
            variables,
            all_queries=True,
        )
        return replace(self.ctx, plan=planned.plan, compiled=planned.compiled)

    def results(
        self,
        names: list[str],
        variables: VariableValues | None = None,
        use_cache: bool | None = None,
        force_refresh: bool = False,
    ) -> QueryResults:
        ctx = self.under(variables)
        # Chart and variable query names are Python's; a plan holds each under its own key.
        keys = [plan_key(ctx.plan, query_keys(ctx), name) or name for name in names]
        return execute(
            ctx,
            keys,
            variables or {},
            ledger=self.ledger,
            use_cache=use_cache,
            force_refresh=force_refresh,
        )

    def execute_query_result(
        self,
        query_name: str,
        variables: VariableValues | None = None,
        use_cache: bool | None = None,
        force_refresh: bool = False,
    ) -> ResultRows:
        return self.results(
            [query_name], variables, use_cache, force_refresh
        ).execute_query_result(query_name, variables or {})

    def execute_query(
        self,
        query_name: str,
        variables: VariableValues | None = None,
        use_cache: bool | None = None,
        force_refresh: bool = False,
    ) -> list[dict[str, Any]]:
        return self.execute_query_result(
            query_name, variables, use_cache, force_refresh
        ).rows

    def execute_chart(
        self,
        chart: Chart | str,
        variables: VariableValues | None = None,
        use_cache: bool | None = None,
    ) -> list[dict[str, Any]]:
        if isinstance(chart, str):
            if chart not in self.board.charts:
                raise ExecutionError(f"Chart '{chart}' not found")
            chart = self.board.charts[chart]
        if chart.query_name is None:
            return []
        return self.execute_query(chart.query_name, variables, use_cache)

    @property
    def rendered_at(self) -> datetime:
        return self.ctx.rendered_at

    @property
    def cache_hit_ats(self) -> list[datetime]:
        return cache_hit_ats(self.ledger)

    @property
    def link_schema(self) -> LinkSchema:
        raise UnplannedLinkSchemaError(
            "Run reads lazily and plans no automatic links; render with_link_schema "
            "results instead."
        )

    @property
    def plan(self) -> QueryPlan:
        return self.ctx.plan

    @property
    def facts(self) -> HostFacts:
        return host_facts(self.ctx)

    @property
    def links_auto(self) -> bool:
        return self.facts["links_auto"]

    @property
    def column_format_errors(self) -> dict[str, DbtChartsError]:
        return self.ledger.column_format_errors

    def render_with_range_filters(
        self, query_name: str, variables: VariableValues | None
    ) -> Any:
        ctx = self.under(variables)
        key = plan_key(ctx.plan, query_keys(ctx), query_name.removeprefix("queries."))
        return render_with_range_filters(ctx, query_name if key is None else key)

    def key_of(self, query_name: str) -> str:
        key = plan_key(self.ctx.plan, query_keys(self.ctx), query_name)
        return query_name if key is None else key

    def base_column_formats(self, source: str | None) -> RawTableFormats:
        return base_column_formats(self.ctx, source)

    def text_listings(
        self, base_dir: str, calls: frozenset[ListingCall]
    ) -> TextListings:
        return text_listings(self.ctx, base_dir, calls)

    def lookup(
        self, names: list[str], variables: VariableValues | None = None
    ) -> Lookup:
        return lookup_names(
            self.under(variables), self.ledger, names, resume_incremental=False
        )

    def run_misses(self, found: Lookup, max_workers: int) -> dict[str, Outcome]:
        return run_misses(self.ctx, self.ledger, found, max_workers)


def planned(board: Board, variables: VariableValues | None = None) -> Planned:
    """The engine's all-tabs plan of *board*, over an env no query runs on."""
    return plan_of(
        board, scripted_env(ScriptedBackend()), utc_now(), variables, all_queries=True
    )


def read_names(board: Board) -> set[str]:
    """The queries a render of *board* reads, as plan keys and as the names the board's
    document stores them under."""
    found = planned(board)
    reads = set(found.plan["reads"])
    return reads | {
        name for name, key in document_keys(found.compiled).items() if key in reads
    }


def render_run(board: Board, run: Run, **options: Any) -> RenderResult:
    return render(board, run.ctx, run.ledger, **options)
