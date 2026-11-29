"""A rows facet whose layer carries value labels is as tall on the engine as on legacy.

The label ink above the top panel is part of the headroom the plot reserves, so a
panel drawn small enough for its labels to reach the card's top edge sets the card's
height from that headroom."""

from __future__ import annotations

import re
from itertools import groupby
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_ROWS = (
    ("a", 40, 30, 20),
    ("a", 55, 42, 28),
    ("a", 48, 36, 30),
    ("a", 61, 50, 33),
    ("a", 70, 58, 41),
    ("b", 62, 31, 44),
    ("b", 70, 43, 47),
    ("b", 81, 37, 52),
    ("b", 75, 52, 55),
    ("b", 90, 66, 60),
)


def _board(
    layer_type: str, width: int, *, scale: str = "shared", axis_x: str = ""
) -> str:
    values = "\n".join(
        f"      - ['2025-{month:02d}-01', {g}, {y}, {z}, {w}]"
        for g, rows in groupby(_ROWS, key=lambda row: row[0])
        for month, (_, y, z, w) in enumerate(rows, start=1)
    )
    layers = (
        ""
        if layer_type is None
        else f"""\
    layers:
      - type: {layer_type}
        y: z
        style:
          marks:
            {"point" if layer_type == "scatter" else "line"}:
              labels:
                visible: true
"""
    )
    return f"""\
queries:
  q:
    type: values
    columns: [month, g, y, z, w]
    values:
{values}
charts:
  c:
    query: q
    type: line
    x: month
    y: y
    multiples:
      rows: g
      scale: {scale}
{axis_x}{layers}rows:
  - c
width: {width}
style:
  footer:
    visible: false
  timestamp:
    visible: false
"""


def _height(yaml: str, mode: engine_router.EngineMode, tmp_path: Path) -> float:
    engine_router.set_engine_mode(mode)
    try:
        result = compile_board(yaml)
        assert result.success and result.board is not None, result.errors
        run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
        svg = render(result.board, run.ctx, run.ledger, format="svg").output
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    assert isinstance(svg, str)
    match = re.search(r'<svg[^>]*height="([\d.]+)"', svg)
    assert match, svg[:300]
    return float(match.group(1))


_TOP_AXIS = """\
    style:
      axis_x:
        position: top
"""


@pytest.mark.parametrize("layer_type", ["scatter", "line"])
@pytest.mark.parametrize(
    ("scale", "axis_x"),
    [
        ("shared", ""),
        ("shared", _TOP_AXIS),
    ],
    ids=["plain", "top-axis"],
)
def test_a_rows_facet_with_layer_value_labels_is_as_tall_on_the_engine_as_legacy(
    layer_type: str, scale: str, axis_x: str, tmp_path: Path
) -> None:
    yaml = _board(layer_type, 260, scale=scale, axis_x=axis_x)
    assert _height(yaml, engine_router.EngineMode.ENGINE, tmp_path) == _height(
        yaml, engine_router.EngineMode.LEGACY, tmp_path
    )


# The equivalence sweep's bar (`--tolerance-px 2`): two routes within it draw the same board.
_TOLERANCE_PX = 2.0


def test_a_rows_facet_with_scatter_captions_on_independent_scales_is_within_the_bar_of_legacy(
    tmp_path: Path,
) -> None:
    # The independent arm still draws 2px short of legacy (the independent-scale residual task).
    yaml = _board("scatter", 260, scale="independent")
    engine = _height(yaml, engine_router.EngineMode.ENGINE, tmp_path)
    legacy = _height(yaml, engine_router.EngineMode.LEGACY, tmp_path)
    assert abs(engine - legacy) <= _TOLERANCE_PX


def test_a_rows_facet_with_line_captions_on_independent_scales_is_refused_and_drawn_by_legacy(
    tmp_path: Path,
) -> None:
    yaml = _board("line", 260, scale="independent")
    engine_router.set_engine_mode(engine_router.EngineMode.ENGINE)
    try:
        refused = compile_board(yaml)
        assert refused.success and refused.board is not None, refused.errors
        run = Run(refused.board, build_exec_env(FilesystemProject(tmp_path)))
        out = render(refused.board, run.ctx, run.ledger, format="svg")
    finally:
        engine_router.set_engine_mode(engine_router.EngineMode.AUTO)
    assert out.board_error is not None
    assert out.board_error.code == "ERR-ENGINE-REFUSED"
    before = engine_router.routing_counts()["fallback"]
    auto = _height(yaml, engine_router.EngineMode.AUTO, tmp_path)
    assert engine_router.routing_counts()["fallback"] == before + 1
    assert auto == _height(yaml, engine_router.EngineMode.LEGACY, tmp_path)
