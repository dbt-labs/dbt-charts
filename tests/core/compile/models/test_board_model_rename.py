"""Pins the compile-triple rename contract: AuthoredBoard/Board/BoardPatch import from models/board/ with their invariants intact."""

from __future__ import annotations


def test_new_board_symbols_import() -> None:
    from dbt_charts.core.compile.models.board.authored import AuthoredBoard
    from dbt_charts.core.compile.models.board.normalized import Board
    from dbt_charts.core.compile.models.board.patch import BoardPatch

    assert AuthoredBoard.model_config.get("extra") == "forbid"
    assert Board.model_config.get("extra") == "forbid"
    assert BoardPatch is not None
