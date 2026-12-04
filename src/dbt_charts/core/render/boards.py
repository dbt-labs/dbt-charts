"""Draws a compiled board through the engine under its regional and clock scopes."""

from __future__ import annotations

from datetime import datetime

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.execute.chart_data_provider import (
    ChartDataProvider,
    ResolveDataProvider,
)
from dbt_charts.core.execute.plan_reader import board_clock as plan_clock
from dbt_charts.core.render.board_facts import BoardFacts
from dbt_charts.core.render.engine_cell import current_board
from dbt_charts.core.render.engine_router import draw_board_svg
from dbt_charts.core.template.daterange import board_clock
from dbt_charts.core.template.variables import VariableValues


def stalest_cache_hit(results: ChartDataProvider) -> datetime | None:
    """When the data the board draws was as of: the oldest cache hit of its queries, so a
    board never reads fresher than its stalest query; `None` when no query hit a cache."""
    hits = results.cache_hit_ats
    return min(hits) if hits else None


def engine_board_svg(
    facts: BoardFacts,
    results: ResolveDataProvider,
    variables: VariableValues,
    background: str | None,
    grid: bool,
    margins: bool,
    spacing: bool,
    embed_fonts: bool,
    error_collector: list[Diagnostic] | None,
) -> str:
    """The board as the engine draws it from the compiled model. A
    chart's data error is that chart's card in the SVG, and its diagnostic goes to
    `error_collector`."""
    with facts.regional(), board_clock(plan_clock(current_board().plan)):
        return draw_board_svg(
            facts,
            results,
            variables,
            background,
            grid,
            margins,
            spacing,
            embed_fonts,
            stalest_cache_hit(results),
            error_collector,
        )
