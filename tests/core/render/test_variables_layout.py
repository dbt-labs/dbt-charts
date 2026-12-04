"""Every variable input kind has a declared bounds trait."""

from __future__ import annotations

from dbt_charts.core.board_grammar import board_grammar
from dbt_charts.core.render.variables_layout import _INPUT_TRAITS


def test_every_variable_input_type_is_classified() -> None:
    assert set(_INPUT_TRAITS) == set(board_grammar()["variable_input_types"])
