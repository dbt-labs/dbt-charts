"""A live board's controls draw the same markup on the engine route as on the legacy one,
the option lists a runtime opens included."""

from __future__ import annotations

import re
from datetime import UTC, datetime
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

BOARD = """
title: Controls
variables:
  region:
    input: select
    default: US
    options:
      static: [US, EMEA, "A, B"]
  tier:
    input: multiselect
    options:
      static: [free, paid]
  plan:
    input: radio
    default: pro
    options:
      static: [pro, team]
  note:
    input: text
  window:
    input: daterange
    default: last_30_days
  day:
    input: date
  held:
    input: daterange
    default: last_7_days
    presets: [today, yesterday]
queries:
  totals:
    columns: [revenue]
    values:
      - [4820]
charts:
  revenue:
    query: totals
    type: kpi
    value: revenue
rows:
  - revenue
"""

OPEN_TAG = re.compile(r"<g data-dbt-variables?=[^>]*>")


def _controls(
    tmp_path: Path, mode: engine_router.EngineMode, board: str = BOARD
) -> list[str]:
    engine_router.set_engine_mode(mode)
    result = compile_board(board)
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 11, 6, tzinfo=UTC),
    )
    rendered = render(result.board, run.ctx, run.ledger, format="svg", controls=True)
    return OPEN_TAG.findall(rendered.output)


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def test_a_live_board_with_variables_draws_on_the_engine(tmp_path: Path) -> None:
    assert _controls(tmp_path, engine_router.EngineMode.ENGINE)


def test_the_engine_publishes_the_same_control_markup_as_the_legacy_route(
    tmp_path: Path,
) -> None:
    legacy = _controls(tmp_path, engine_router.EngineMode.LEGACY)
    assert any("data-dbt-options" in tag for tag in legacy)
    assert any("data-dbt-preset-off-menu" in tag for tag in legacy)
    assert _controls(tmp_path, engine_router.EngineMode.ENGINE) == legacy


@pytest.mark.parametrize("language", ["en", "fr"])
def test_the_strip_carries_the_board_language_words_a_runtime_prints(
    tmp_path: Path, language: str
) -> None:
    board = f"regional:\n  language: {language}\n" + BOARD
    legacy = _controls(tmp_path, engine_router.EngineMode.LEGACY, board)
    assert any("data-dbt-language" in tag for tag in legacy)
    assert _controls(tmp_path, engine_router.EngineMode.ENGINE, board) == legacy
