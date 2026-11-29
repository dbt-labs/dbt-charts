"""A standalone export carries the fonts it paints, the same bytes whichever route drew it."""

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


def _export(
    yaml: str, mode: engine_router.EngineMode, tmp_path: Path, format: str
) -> tuple[str, int]:
    """The standalone export of `yaml` under `mode`, and how many boards the engine drew."""
    engine_router.set_engine_mode(mode)
    result = compile_board(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(
        result.board,
        build_exec_env(FilesystemProject(tmp_path)),
        clock=lambda: datetime(2026, 11, 6, tzinfo=UTC),
    )
    before = engine_router.routing_counts()["engine"]
    rendered = render(result.board, run.ctx, run.ledger, format=format, standalone=True)
    assert rendered.board_error is None
    assert isinstance(rendered.output, str)
    return rendered.output, engine_router.routing_counts()["engine"] - before


@pytest.mark.parametrize("format", ["svg", "html"])
@pytest.mark.parametrize("name", sorted(_BOARDS))
def test_the_engine_embeds_the_fonts_legacy_embeds(
    name: str, format: str, tmp_path: Path
) -> None:
    legacy, _ = _export(
        _BOARDS[name], engine_router.EngineMode.LEGACY, tmp_path, format
    )
    engine, drawn = _export(
        _BOARDS[name], engine_router.EngineMode.AUTO, tmp_path, format
    )
    assert drawn == 1, (
        "the engine must draw this board for the comparison to mean anything"
    )
    faces = _FONT_FACES.findall(legacy)
    assert faces and all("data:" in face for face in faces)
    assert _FONT_FACES.findall(engine) == faces
