"""A vertical bar whose `axis_x.position` is `top` draws its category labels above the plot on the engine,
where the current renderer (forced `legacy`) draws them: the same labels, in the same places."""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from collections.abc import Iterator

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  c:
    query: q
    type: bar
    x: x
    y: y
    style:
      orientation: vertical
      axis_x:
        position: top
rows:
  - c
width: 700
"""

_ROWS = [{"x": "a", "y": 10}, {"x": "b", "y": 20}]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _drawn(
    node: ET.Element, at: tuple[float, float], found: list[tuple[str, float, float]]
) -> None:
    """The category labels and the bars' tops, at their page coordinates (each group's `translate` added)."""
    moved = re.match(r"translate\(([-\d.]+)[ ,]+([-\d.]+)\)", node.get("transform", ""))
    at = (at[0] + float(moved[1]), at[1] + float(moved[2])) if moved else at
    if node.tag.endswith("text") and node.text in ("a", "b"):
        found.append(
            (
                node.text,
                float(node.get("x", "")) + at[0],
                float(node.get("y", "")) + at[1],
            )
        )
    if node.get("data-dct-role") == "bar":
        top = min(
            float(y) for y in re.findall(r"[ML][\d.]+,([\d.]+)", node.get("d", ""))
        )
        found.append(("bar", at[0], at[1] + top))
    for child in node:
        _drawn(child, at, found)


def _labels(mode: engine_router.EngineMode) -> list[tuple[str, float, float]]:
    engine_router.set_engine_mode(mode)
    result = compile(_BOARD)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.chart_errors == [] and isinstance(rendered.output, str)
    found: list[tuple[str, float, float]] = []
    _drawn(ET.fromstring(rendered.output), (0.0, 0.0), found)
    return found


def test_a_top_band_axis_is_drawn_by_the_engine_where_the_current_renderer_draws_it() -> (
    None
):
    legacy = _labels(engine_router.EngineMode.LEGACY)
    assert [t for t, _, _ in legacy] == ["bar", "bar", "a", "b"]
    before = engine_router.routing_counts()
    drawn = _labels(engine_router.EngineMode.AUTO)
    after = engine_router.routing_counts()
    assert after["fallback"] == before["fallback"]
    assert after["engine"] == before["engine"] + 1
    assert [t for t, _, _ in drawn] == [t for t, _, _ in legacy]
    for (name, x, y), (_, expected_x, expected_y) in zip(drawn, legacy, strict=True):
        assert (x, y) == (
            pytest.approx(expected_x, abs=2),
            pytest.approx(expected_y, abs=2),
        ), name
