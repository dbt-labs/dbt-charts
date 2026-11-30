"""A board whose variable is an `input: input` field or whose `enabled:` is an expression or a
query probe is the engine's draw, not a fallback."""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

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


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _draw(tmp_path: Path, enabled: str, mode: engine_router.EngineMode) -> str:
    engine_router.set_engine_mode(mode)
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
    "enabled",
    ["false", "name == 'x'", "name == 'z'", "{query: gate, column: open}"],
    ids=["static", "expression-true", "expression-false", "probe"],
)
def test_an_input_field_and_a_computed_enabled_are_the_engines_draw(
    tmp_path: Path, enabled: str
) -> None:
    legacy = _draw(tmp_path, enabled, engine_router.EngineMode.LEGACY)
    before = engine_router.routing_counts()
    engine = _draw(tmp_path, enabled, engine_router.EngineMode.AUTO)
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]
    assert 'data-dbt-input="input"' in engine
    assert engine.count('data-dbt-enabled="false"') == legacy.count(
        'data-dbt-enabled="false"'
    )
