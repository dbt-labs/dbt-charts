"""A standalone export carries the fonts it paints, as data URIs."""

from __future__ import annotations

import re
from datetime import UTC, datetime
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run

_FONT_FACES = re.compile(r"@font-face\s*\{[^}]*\}")

_BOARDS = {
    "kpi": """
title: Router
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
""",
    "italic prose": """
title: Prose
text: |
  Plain *emphasis* and a quote:

  > a blockquote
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
""",
    "italic in a text row": """
title: Rows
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
  - text: "Single-hue *ramp* from light to dark."
  - revenue
""",
    "italic inline code": """
title: Code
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
  - text: "plain *`code`* here"
  - revenue
""",
    "heading emphasis in another family": """
title: Heading
style:
  fonts:
    heading:
      family: Inter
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
  - text: "## A *heading* em"
  - revenue
""",
    "italic in a callout message": """
title: Callout
charts:
  note:
    type: callout
    message: "a *callout* em"
rows:
  - note
""",
    "bar": """
title: Bars
queries:
  sales:
    columns: [region, revenue]
    values:
      - [east, 10]
      - [west, 14]
charts:
  by_region:
    query: sales
    type: bar
    x: region
    y: revenue
rows:
  - by_region
""",
}


def _export(yaml: str, tmp_path: Path, format: str) -> str:
    """The standalone export of `yaml`."""
    result = compile_board(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 11, 6, tzinfo=UTC),
    )
    rendered = render(result.board, run.ctx, run.ledger, format=format, standalone=True)
    assert rendered.board_error is None
    assert isinstance(rendered.output, str)
    return rendered.output


@pytest.mark.parametrize("format", ["svg", "html"])
@pytest.mark.parametrize("name", sorted(_BOARDS))
def test_the_engine_embeds_the_fonts_it_paints(
    name: str, format: str, tmp_path: Path
) -> None:
    faces = _FONT_FACES.findall(_export(_BOARDS[name], tmp_path, format))
    assert faces and all("data:" in face for face in faces)
