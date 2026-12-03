"""The compiled board with the data-bound pieces the engine draws from."""

from __future__ import annotations

from collections.abc import Mapping
from types import MappingProxyType

from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.template.daterange import board_clock
from dbt_charts.core.execute.chart_data_provider import ResolveDataProvider
from dbt_charts.core.execute.chart_resolution import with_bound_channels
from dbt_charts.core.render.engine_cell import note_derived_formats, note_format_errors
from dbt_charts.core.text.format_d3 import regional_scope

# No query has derived formats: a caller outside a render, which reads no dbt lineage.
_NO_DERIVED_FORMATS: Mapping[str, dict[str, str]] = MappingProxyType({})


def prepare_board(
    board: Board,
    results: ResolveDataProvider,
    variables: VariableValues,
    derived_formats: Mapping[str, dict[str, str]] = _NO_DERIVED_FORMATS,
) -> Board:
    """The compiled board with its channels bound to the collected rows, and the derived
    column formats (``dbt_column_formats``, by plan key) and their lineage failures handed to
    the engine's run."""
    with (
        regional_scope(
            board.regional.format_locale,
            board.regional.time_locale,
            board.regional.week_start,
            board.regional.zone,
            language=board.regional.resolved_language,
        ),
        board_clock(board.clock(results.rendered_at)),
    ):
        board = with_bound_channels(board, results, variables)
        note_derived_formats(derived_formats)
        note_format_errors(results.column_format_errors)
        return board
