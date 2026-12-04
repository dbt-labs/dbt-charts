"""A context plus its ledger: what one render of a test board shares.

Tests that read a query several times, or hand the same state to ``render``,
build one ``Run`` over the board's YAML text and call it; each read is the
one-shot ``execute`` over the shared ledger, so the per-render memo holds exactly
as it does in a render. The text is planned by the real engine.
"""

from collections.abc import Callable
from dataclasses import replace
from datetime import datetime
from typing import Any

import yaml

from dbt_charts.core.board import plan_for_board
from dbt_charts.core.config import ProjectSourcesConfig
from dbt_charts.core.execute.cache_backend import QueryResultCache, ResultRows
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.lookup import Ledger, Lookup, cache_hit_ats, lookup_names
from dbt_charts.core.execute.plan import (
    ExecContext,
    make_context,
    query_keys,
    render_with_range_filters,
    utc_now,
)
from dbt_charts.core.execute.plan_names import document_keys, plan_key
from dbt_charts.core.execute.plan_reader import env_sources
from dbt_charts.core.execute.planned import Planned
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.execute.query_results import execute
from dbt_charts.core.execute.run import Outcome, run_misses
from dbt_charts.core.project import InMemoryBoard, ProjectDirectory
from dbt_charts.core.query.queries import is_file_source_ref
from dbt_charts.core.render import render
from dbt_charts.core.render.render_result import RenderResult
from dbt_charts.core.template.variables import VariableValues
from dbt_charts.core.utils import YAML_LOADER

from ._scripted_env import ScriptedBackend, scripted_env

Rows = list[dict[str, Any]]  # type-state: explicit_any — test rows


def _named_sources(node: object) -> set[str]:
    """Every registry source name a board's text refers to."""
    if isinstance(node, dict):
        # An inline file path is no registry name: the engine reads it as a file source.
        found = {
            v
            for k, v in node.items()
            if k == "source" and isinstance(v, str) and not is_file_source_ref(v)
        }
        return found.union(*(_named_sources(v) for v in node.values()))
    if isinstance(node, list):
        return set().union(*(_named_sources(v) for v in node))
    return set()


def _sources_for(text: str, env: ExecEnv) -> ProjectSourcesConfig:
    """The env's registry, with an in-memory DuckDB for each name the text uses that
    the env lacks (the engine refuses an undeclared source, and a scripted env answers
    for any name)."""
    base = env_sources(env)
    named = _named_sources(yaml.load(text, YAML_LOADER))
    declared: dict[str, dict[str, Any]] = {
        name: {"type": "duckdb", "path": ":memory:"}
        for name in named - base.sources.keys()
    }
    return ProjectSourcesConfig(
        sources={**declared, **base.sources}, implicit_source=base.implicit_source
    )


def plan_of(
    text: str,
    env: ExecEnv,
    now: datetime,
    variables: VariableValues | None = None,
    *,
    base_dir: ProjectDirectory | None = None,
    strict: bool = False,
    active_tab_only: bool = False,
    all_queries: bool = False,
) -> Planned:
    """The engine's plan of the board *text* under *variables*."""
    return plan_for_board(
        InMemoryBoard(text, path=None if base_dir is None else base_dir / "board.yaml"),
        env.project,
        variables,
        None,
        now,
        strict,
        active_tab_only,
        all_queries=all_queries,
        sources=_sources_for(text, env),
    )


class Run:
    """Also a lazy ``ResolveDataProvider``: each read executes through the ledger."""

    def __init__(
        self,
        text: str,
        env: ExecEnv,
        use_cache: bool = True,
        result_cache: QueryResultCache | None = None,
        clock: Callable[[], datetime] = utc_now,
        board_slug: str | None = None,
        variables: VariableValues | None = None,
        base_dir: ProjectDirectory | None = None,
    ) -> None:
        self.text = text
        self.base_dir = base_dir
        self.ctx: ExecContext = make_context(
            plan_of(text, env, clock(), variables, base_dir=base_dir, all_queries=True),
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
            self.text,
            self.ctx.env,
            self.ctx.rendered_at,
            variables,
            base_dir=self.base_dir,
            all_queries=True,
        )
        return replace(self.ctx, plan=planned.plan, compiled=planned.compiled)

    def execute_query_result(
        self,
        query_name: str,
        variables: VariableValues | None = None,
        use_cache: bool | None = None,
        force_refresh: bool = False,
    ) -> ResultRows:
        ctx = self.under(variables)
        key = plan_key(ctx.plan, query_keys(ctx), query_name) or query_name
        return execute(
            ctx,
            [key],
            variables or {},
            ledger=self.ledger,
            use_cache=use_cache,
            force_refresh=force_refresh,
        ).execute_query_result(query_name, variables or {})

    def execute_query(
        self,
        query_name: str,
        variables: VariableValues | None = None,
        use_cache: bool | None = None,
        force_refresh: bool = False,
    ) -> Rows:
        return self.execute_query_result(
            query_name, variables, use_cache, force_refresh
        ).rows

    @property
    def rendered_at(self) -> datetime:
        return self.ctx.rendered_at

    @property
    def cache_hit_ats(self) -> list[datetime]:
        return cache_hit_ats(self.ledger)

    @property
    def plan(self) -> QueryPlan:
        return self.ctx.plan

    def render_with_range_filters(
        self, query_name: str, variables: VariableValues | None
    ) -> Any:  # type-state: explicit_any — the range-filter tuple a test unpacks
        ctx = self.under(variables)
        key = plan_key(ctx.plan, query_keys(ctx), query_name.removeprefix("queries."))
        return render_with_range_filters(ctx, query_name if key is None else key)

    def lookup(
        self, names: list[str], variables: VariableValues | None = None
    ) -> Lookup:
        return lookup_names(
            self.under(variables), self.ledger, names, resume_incremental=False
        )

    def run_misses(self, found: Lookup, max_workers: int) -> dict[str, Outcome]:
        return run_misses(self.ctx, self.ledger, found, max_workers)

    def render(self, **options: Any) -> RenderResult:
        return render(self.ctx, self.ledger, **options)


def planned(text: str, variables: VariableValues | None = None) -> Planned:
    """The engine's all-tabs plan of *text*, over an env no query runs on."""
    env = scripted_env(ScriptedBackend())
    return plan_of(text, env, utc_now(), variables, all_queries=True)


def read_names(text: str) -> set[str]:
    """The queries a render of *text* reads, as plan keys and as the names the board's
    document stores them under."""
    found = planned(text)
    reads = set(found.plan["reads"])
    return reads | {
        name for name, key in document_keys(found.compiled).items() if key in reads
    }
