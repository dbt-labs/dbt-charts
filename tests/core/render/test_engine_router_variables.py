"""A board whose variable is an `input: input` field or whose `enabled:` is an expression or a
query probe is the engine's draw, not a fallback."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run
from .._svg_render import without_fold_alt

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
    board_text = _BOARD.format(enabled=enabled)
    run = Run(board_text, build_exec_env(FilesystemProject(tmp_path)))
    rendered = render(run.ctx, run.ledger, format="svg", controls=True)
    assert rendered.board_error is None, rendered.board_error
    assert isinstance(rendered.output, str)
    return rendered.output


@pytest.mark.parametrize(
    ("enabled", "disabled_markers"),
    [
        ("false", 1),
        ("name == 'x'", 0),
        ("name == 'z'", 1),
        ("{query: gate, column: open}", 0),
    ],
    ids=["static", "expression-true", "expression-false", "probe"],
)
def test_an_input_field_and_a_computed_enabled_are_the_engines_draw(
    tmp_path: Path, enabled: str, disabled_markers: int
) -> None:
    engine = _draw(tmp_path, enabled)
    assert 'data-dbt-input="input"' in engine
    # Only the control itself carries the marker: Reset all is a runtime link and no longer a drawn,
    # disabled group of its own.
    assert (
        without_fold_alt(engine).count('data-dbt-enabled="false"') == disabled_markers
    )
