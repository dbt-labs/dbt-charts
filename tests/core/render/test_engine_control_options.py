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
from .._svg_render import without_fold_alt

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
# The engine alone gives a strip a folded twin and the attributes a reader's fold switch reads.
FOLD_ATTRS = re.compile(r' data-dbt-(?:fold|unfold)-[a-z-]+="[^"]*"')
# Its open strip is a grid with labels on top and keeps a slot for the fold caret, so the controls sit and
# measure by the grid's own rules.
PLACE_ATTRS = re.compile(r' data-dbt-(?:x|y|width|height)="[^"]*"')


def _controls(tmp_path: Path, board: str = BOARD) -> list[str]:
    drawn = _drawn(tmp_path, board, format="svg", controls=True)
    return [
        PLACE_ATTRS.sub("", FOLD_ATTRS.sub("", tag))
        for tag in OPEN_TAG.findall(without_fold_alt(drawn))
    ]


def _drawn(tmp_path: Path, board: str, *, format: str, controls: bool) -> str:
    run = Run(
        board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 11, 6, tzinfo=UTC),
    )
    rendered = render(run.ctx, run.ledger, format=format, controls=controls)
    return rendered.output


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


@pytest.mark.parametrize(
    ("format", "controls", "live"),
    [("svg", True, True), ("svg", False, False), ("html", False, False)],
)
def test_only_a_host_with_the_controls_runtime_draws_the_filters_as_a_grid(
    tmp_path: Path, format: str, controls: bool, live: bool
) -> None:
    """A page that ships the variables runtime overlays fields on a grid and folds it; an
    export has none, so it reads every filter out in one line."""
    drawn = _drawn(tmp_path, BOARD, format=format, controls=controls)
    assert ("data-dbt-fold-start=" in drawn) is live
    assert ("data-dbt-variable=" in drawn) is live
    assert "data-dbt-strip-values" in drawn
    assert not live or "data-dbt-fold-alt" in drawn
