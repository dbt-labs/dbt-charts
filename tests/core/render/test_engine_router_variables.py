"""A board whose variable is an `input: input` field or whose `enabled:` is an expression or a
query probe is the engine's draw, not a fallback."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run

_BOARD = """
variables:
  name:
    input: input
    default: x
  other:
    input: text
    default: y
    enabled: {enabled}
queries:
  gate:
    type: values
    columns: [open]
    values:
      - [true]
text: "{{{{ name }}}}"
"""


def _draw(tmp_path: Path, enabled: str) -> str:
    result = compile_board(_BOARD.format(enabled=enabled))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    rendered = render(
        result.board, run.ctx, run.ledger, format="svg", options={"controls": True}
    )
    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    return rendered.output


@pytest.mark.parametrize(
    ("enabled", "disabled_markers"),
    [
        ("false", 2),
        ("name == 'x'", 1),
        ("name == 'z'", 2),
        ("{query: gate, column: open}", 1),
    ],
    ids=["static", "expression-true", "expression-false", "probe"],
)
def test_an_input_field_and_a_computed_enabled_are_the_engines_draw(
    tmp_path: Path, enabled: str, disabled_markers: int
) -> None:
    engine = _draw(tmp_path, enabled)
    assert 'data-dbt-input="input"' in engine
    assert engine.count('data-dbt-enabled="false"') == disabled_markers
