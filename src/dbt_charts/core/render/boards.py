"""Draws a compiled board through the engine under its regional and clock scopes."""

from __future__ import annotations

from collections.abc import Generator
from contextlib import contextmanager
from datetime import datetime

from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.template.daterange import board_clock
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.execute.chart_data_provider import (
    ChartDataProvider,
    ResolveDataProvider,
)
from dbt_charts.core.render.engine_router import draw_board_svg
from dbt_charts.core.text.format_d3 import regional_scope


def stalest_cache_hit(results: ChartDataProvider) -> datetime | None:
    """When the data the board draws was as of: the oldest cache hit of its queries, so a
    board never reads fresher than its stalest query; `None` when no query hit a cache."""
    hits = results.cache_hit_ats
    return min(hits) if hits else None


def engine_board_svg(
    compiled: Board,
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
    with _board_scopes(compiled, results):
        return draw_board_svg(
            compiled,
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


@contextmanager
def _board_scopes(board: Board, results: ResolveDataProvider) -> Generator[None]:
    with (
        regional_scope(
            board.regional.format_locale,
            board.regional.time_locale,
            board.regional.week_start,
            board.regional.zone,
            language=board.regional.resolved_language,
            stated_week_start=board.regional.stated_week_start,
        ),
        board_clock(board.clock(results.rendered_at)),
    ):
        yield
