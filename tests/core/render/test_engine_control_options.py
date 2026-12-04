"""A live board's controls publish the markup a runtime opens, option lists included."""

from __future__ import annotations

import re
from datetime import UTC, datetime
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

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


def _controls(tmp_path: Path, board: str = BOARD) -> list[str]:
    run = Run(
        board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 11, 6, tzinfo=UTC),
    )
    rendered = render(run.ctx, run.ledger, format="svg", controls=True)
    return OPEN_TAG.findall(rendered.output)


def test_a_live_board_with_variables_draws_on_the_engine(tmp_path: Path) -> None:
    assert _controls(tmp_path)


def test_the_engine_publishes_the_option_lists_a_runtime_opens(
    tmp_path: Path,
) -> None:
    tags = _controls(tmp_path)
    assert any("data-dbt-options" in tag for tag in tags)
    assert any("data-dbt-preset-off-menu" in tag for tag in tags)


@pytest.mark.parametrize("language", ["en", "fr"])
def test_the_strip_carries_the_board_language_words_a_runtime_prints(
    tmp_path: Path, language: str
) -> None:
    board = f"regional:\n  language: {language}\n" + BOARD
    assert any("data-dbt-language" in tag for tag in _controls(tmp_path, board))


def test_a_text_control_publishes_the_ink_typed_text_is_painted_in(
    tmp_path: Path,
) -> None:
    # Emptied with a hint, the drawn text is in the placeholder ink, so the
    # value ink the lifted input types in has to be published on its own.
    board = (
        BOARD.replace(
            "  note:\n    input: text\n",
            "  note:\n    input: text\n    placeholder: Search\n",
        )
        + "style:\n  variables:\n    value:\n      font:\n        color: '#123456'\n"
    )
    (note,) = [
        tag for tag in _controls(tmp_path, board) if 'data-dbt-variable="note"' in tag
    ]
    assert 'data-dbt-ink="#123456"' in note
