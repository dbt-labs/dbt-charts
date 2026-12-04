"""A nested layout fills the cell its parent gave it, at every depth.

Every chart in a row shares the row's height, whether it sits directly in the
row or inside a nested layout, and the items of a nested stack divide that height.
Asserted on the painted charts, since a right ``item.height`` proves nothing if the
render reads a different one.
"""

from __future__ import annotations

import json
import re
from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render.renderer import render

from ..._run import Run

_TALL_TEXT = json.dumps("# Tall card\n\n" + "line\n\n" * 18)
_MID_TEXT = json.dumps("# Mid card\n\n" + "line\n\n" * 12)
_CANVAS = re.compile(
    r'<svg(?=[^>]*\bclass="marks")(?=[^>]*(?<![-\w])height="([\d.]+)")'
)
_TITLE_BASELINE = re.compile(r'<text[^>]* y="([\d.]+)"[^>]*data-authored-kind="title"')
_CHART_BOX = re.compile(r'data-chart-id="(\w+)"[^>]*?data-chart-height="([\d.]+)"')

_PREAMBLE = """
queries:
  q:
    columns: [m, v]
    values:
      - [a, 3]
      - [b, 5]
      - [c, 4]
charts:
"""


def _board_height(svg: str) -> float:
    root = re.search(r'<svg[^>]*?(?<![-\w])height="([\d.]+)"', svg)
    assert root
    return float(root.group(1))


def _chart(chart_id: str) -> str:
    return f"""
  {chart_id}:
    title: {chart_id}
    type: bar
    query: q
    x: m
    y: v
"""


RenderBoard = Callable[[str], tuple[list[float], list[float]]]


@pytest.fixture
def render_board(
    local_project: Callable[..., FilesystemProject],
) -> RenderBoard:
    def _render(body: str) -> tuple[list[float], list[float]]:
        ids = sorted(set(re.findall(r"- (chart_\w+)", body)))
        text = _PREAMBLE + "".join(_chart(c) for c in ids) + body
        executor = Run(
            text,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)
        return (
            [float(h) for h in _CANVAS.findall(svg)],
            [float(y) for y in _TITLE_BASELINE.findall(svg)],
        )

    return _render


def test_nested_cols_titles_share_the_rows_baseline(
    render_board: RenderBoard,
) -> None:
    _, baselines = render_board(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - chart_direct
      - cols:
          - chart_nested_a
          - cols:
              - chart_nested_b
""")

    assert len(baselines) == 3
    assert baselines == pytest.approx([baselines[0]] * 3, abs=0.5)


def test_authored_height_in_a_nested_cols_stays_authored(
    render_board: RenderBoard,
) -> None:
    canvases, _ = render_board(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - cols:
          - height: 200
            rows:
              - chart_nested_a
          - height: 200
            rows:
              - chart_nested_b
""")

    assert canvases == pytest.approx([200.0, 200.0])


_MORE_CHARTS = """
  kpi_a:
    type: kpi
    query: one
    value: n
  kpi_b:
    type: kpi
    query: one
    value: n
  pie_a:
    type: pie
    query: q
    color: m
    theta: v
  fixed_a:
    type: bar
    query: q
    x: m
    y: v
    height: 200
  table_a:
    type: table
    query: long
  callout_a:
    type: callout
    message: A short note
  custom_a:
    type: custom
    query: q
    x: m
    svg: |
      {#---
      description: A rectangle.
      channels:
        x:
          description: Column.
      ---#}
      <svg viewBox="0 0 {{ width }} {{ height }}"><rect width="10" height="10"/></svg>
"""

_MORE_QUERIES = """
  one:
    columns: [n]
    values:
      - [7]
  long:
    columns: [m, v]
    values:
""" + "".join(f"      - [row{i}, {i}]\n" for i in range(30))

RenderStack = Callable[[str], dict[str, float]]


DrawStack = Callable[[str], str]


@pytest.fixture
def draw_stack(
    local_project: Callable[..., FilesystemProject],
) -> DrawStack:
    def _draw(body: str) -> str:
        ids = sorted(set(re.findall(r"\b(chart_\w+)", body)))
        preamble = _PREAMBLE.replace("charts:\n", _MORE_QUERIES + "charts:\n")
        executor = Run(
            preamble + _MORE_CHARTS + "".join(_chart(c) for c in ids) + body,
            env=build_exec_env(local_project(Path.cwd())),
        )
        svg = render(executor.ctx, executor.ledger, format="svg").output
        assert isinstance(svg, str)
        return svg

    return _draw


def _boxes(svg: str) -> dict[str, float]:
    boxes: dict[str, float] = {}
    for cid, height in _CHART_BOX.findall(svg):
        boxes.setdefault(cid, float(height))
    return boxes


@pytest.fixture
def render_stack(draw_stack: DrawStack) -> RenderStack:
    return lambda body: _boxes(draw_stack(body))


def _beside_tall_text(*stack: str) -> str:
    items = "\n".join(f"          - {item}" for item in stack)
    return f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - rows:
{items}
"""


def test_stacked_charts_divide_the_cell(render_stack: RenderStack) -> None:
    boxes = render_stack(_beside_tall_text("chart_a", "chart_b"))
    alone = render_stack(_beside_tall_text("chart_a"))

    assert boxes["chart_a"] == pytest.approx(boxes["chart_b"])
    assert boxes["chart_a"] + boxes["chart_b"] == pytest.approx(alone["chart_a"])


def test_a_stack_inside_a_stack_fills_too(draw_stack: DrawStack) -> None:
    svg = draw_stack(
        _beside_tall_text(
            "chart_c",
            """rows:
              - chart_a
              - chart_b""",
        )
    )
    alone = draw_stack(_beside_tall_text("chart_a"))
    boxes, lone = _boxes(svg), _boxes(alone)

    assert boxes["chart_a"] == pytest.approx(boxes["chart_b"])
    assert boxes["chart_a"] == pytest.approx(boxes["chart_c"])
    # Three charts need more than the tall text does, so the row grows to hold them:
    # the board grows by what they draw past the lone chart's cell, no more or less.
    assert sum(boxes.values()) - lone["chart_a"] == pytest.approx(
        _board_height(svg) - _board_height(alone)
    )


def test_a_cols_row_in_a_stack_fills_its_share(render_stack: RenderStack) -> None:
    boxes = render_stack(
        _beside_tall_text(
            """cols:
              - chart_a
              - chart_b""",
            "chart_c",
        )
    )

    alone = render_stack(_beside_tall_text("chart_a"))

    assert boxes["chart_a"] == pytest.approx(boxes["chart_b"])
    assert boxes["chart_a"] == pytest.approx(boxes["chart_c"], rel=0.5)
    assert boxes["chart_a"] + boxes["chart_c"] == pytest.approx(alone["chart_a"])


def test_a_pie_keeps_its_size_and_the_chart_takes_the_rest(
    render_stack: RenderStack,
) -> None:
    # A colored pie binds a board-wide color scale, which resolves a copy of the
    # layout, so the cell's height is read off what the pie and chart paint.
    boxes = render_stack(_beside_tall_text("pie_a", "chart_a"))
    pie_alone = render_stack(_beside_tall_text("pie_a"))
    chart_alone = render_stack(_beside_tall_text("chart_a"))

    assert boxes["pie_a"] == pytest.approx(pie_alone["pie_a"])
    assert boxes["chart_a"] + boxes["pie_a"] == pytest.approx(chart_alone["chart_a"])


def test_a_pie_in_a_nested_cols_matches_a_direct_pie(
    render_stack: RenderStack,
) -> None:
    nested = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - chart_a
      - cols:
          - pie_a
""")
    direct = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - chart_a
      - pie_a
""")

    assert nested["pie_a"] == pytest.approx(direct["pie_a"])


def test_a_custom_chart_takes_its_share_of_a_stack(
    render_stack: RenderStack,
) -> None:
    boxes = render_stack(_beside_tall_text("custom_a", "chart_a"))
    alone = render_stack(_beside_tall_text("chart_a"))

    assert boxes["custom_a"] > 300
    assert boxes["custom_a"] + boxes["chart_a"] == pytest.approx(alone["chart_a"])


def test_a_chart_with_an_authored_height_keeps_it(render_stack: RenderStack) -> None:
    boxes = render_stack(_beside_tall_text("fixed_a", "chart_a"))
    alone = render_stack("""
rows:
  - fixed_a
""")

    cell = render_stack(_beside_tall_text("chart_a"))

    assert boxes["fixed_a"] == pytest.approx(alone["fixed_a"])
    assert boxes["fixed_a"] + boxes["chart_a"] == pytest.approx(cell["chart_a"])


def test_a_tile_height_stays_a_ceiling(render_stack: RenderStack) -> None:
    boxes = render_stack(
        _beside_tall_text(
            """height: 200
            rows:
              - chart_a""",
            "chart_b",
        )
    )

    assert boxes["chart_a"] <= 200.0


def test_a_nested_grid_fills_the_cell(render_stack: RenderStack) -> None:
    boxes = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - grid:
          columns: 2
          items:
            - item: chart_a
              width: 1
            - item: chart_b
              width: 1
            - item: chart_c
              width: 1
            - item: chart_d
              width: 1
""")

    assert boxes["chart_a"] == pytest.approx(boxes["chart_d"])


def test_nested_tabs_fill_the_cell(render_stack: RenderStack) -> None:
    boxes = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - chart_direct
      - tabs:
          One:
            rows:
              - chart_a
          Two:
            rows:
              - chart_b
""")

    assert boxes["chart_a"] > boxes["chart_direct"] * 0.8


def test_a_pinned_table_cell_does_not_stretch_a_direct_chart(
    render_stack: RenderStack,
) -> None:
    boxes = render_stack("""
rows:
  - cols:
      - chart_a
      - height: 2000
        rows:
          - table_a
""")
    drawn = render_stack("""
rows:
  - table_a
""")

    assert boxes["chart_a"] == pytest.approx(drawn["table_a"], abs=1.0)


def test_a_pinned_grid_row_stays_pinned(render_stack: RenderStack) -> None:
    boxes = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - grid:
          columns: 2
          items:
            - item:
                height: 240
                rows:
                  - chart_a
              width: 1
            - item: chart_c
              width: 1
            - item: chart_b
              width: 2
""")

    assert boxes["chart_a"] <= 240.0
    assert boxes["chart_b"] > 400.0


def test_a_kpi_grid_row_stays_compact_beside_a_growing_chart_row(
    render_stack: RenderStack,
) -> None:
    boxes = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - grid:
          columns: 2
          items:
            - item: kpi_a
              width: 1
            - item: kpi_b
              width: 1
            - item: chart_a
              width: 2
""")

    assert boxes["kpi_a"] < 150.0
    assert boxes["chart_a"] > 500.0


def test_a_collapsed_details_section_takes_no_spare_height(
    render_stack: RenderStack,
) -> None:
    boxes = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - rows:
          - details:
              summary: More
            rows:
              - chart_a
          - chart_b
""")

    assert boxes["chart_b"] > 500.0


def test_a_pie_reused_in_two_rows_keeps_each_rows_height(
    render_stack: RenderStack,
) -> None:
    reused = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - pie_a
  - cols:
      - text: {_MID_TEXT}
      - pie_a
""")
    alone = render_stack(f"""
rows:
  - cols:
      - text: {_TALL_TEXT}
      - pie_a
""")

    assert reused["pie_a"] == pytest.approx(alone["pie_a"])
