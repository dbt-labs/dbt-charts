"""The geo families render in the engine."""

from __future__ import annotations

import io
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics.codes import (
    ERR_GEO_SOURCE_UNAVAILABLE,
)
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render
from dbt_charts.core.render.geo.loader import geometry_fetcher_scope
from dbt_charts.core.render.render_result import RenderResult

from ..._run import Run
from .._svg_render import render_board_svg_result

_POPULATION = """
  q:
    type: values
    rows:
      - {state_code: "9", pop: 742}
      - {state_code: "23", pop: 44}
      - {state_code: "25", pop: 901}
"""


def _board(queries: str, chart: str) -> str:
    return (
        f"title: T\nqueries:{queries}"
        f"charts:\n  c:\n    query: q\n    {chart}\nrows:\n  - c\n"
    )


def _render(queries: str, chart: str) -> RenderResult:
    return render_board_svg_result(_board(queries, chart))


def test_an_unreachable_geo_source_fails_the_chart() -> None:
    def unreachable(url: str) -> bytes:
        raise OSError("connection refused")

    with geometry_fetcher_scope(unreachable):
        result = _render(
            _POPULATION,
            "type: map\n    geo:\n      source: https://example.test/none.json\n"
            "    projection: mercator\n    lookup: state_code\n    value: pop",
        )

    (error,) = result.chart_errors
    assert error.code == ERR_GEO_SOURCE_UNAVAILABLE.code
    assert "https://example.test/none.json" in error.message
    assert "connection refused" in error.message


_BIG_ISLAND = """
  q:
    type: values
    rows:
      - {lat: 19.7, lng: -155.1}
      - {lat: 19.6, lng: -155.9}
      - {lat: 19.9, lng: -155.6}
  bars:
    type: values
    rows:
      - {k: a, n: 1}
      - {k: b, n: 2}
"""

_ZOOMED = (
    "    projection:\n      type: mercator\n"
    "      center: [-155.5, 19.6]\n      scale: 18000\n"
)


# resvg drops a clipped layer whose geometry spans more than about 10,000 px once a
# `cols:` row nests it a viewport deeper, so these zooms leave far-off states and a
# far-off point well past that span.


@pytest.mark.parametrize(
    ("queries", "chart", "min_inked_share"),
    [
        # The island fills much of the plot; three points alone ink a few dozen pixels.
        pytest.param(
            _BIG_ISLAND,
            "type: point_map\n    latitude: lat\n    longitude: lng\n"
            f"{_ZOOMED}    geo_source: us-states\n",
            0.1,
            id="placed-basemap",
        ),
        pytest.param(
            _BIG_ISLAND.replace(
                "{lat: 19.9, lng: -155.6}",
                "{lat: 19.9, lng: -155.6}\n      - {lat: 44.0, lng: -70.0}",
            ),
            f"type: point_map\n    latitude: lat\n    longitude: lng\n{_ZOOMED}",
            0.0,
            id="off-view-point",
        ),
    ],
)
def test_a_point_map_beside_a_chart_in_a_cols_row_paints_in_the_png(
    queries: str, chart: str, min_inked_share: float
) -> None:
    Image = pytest.importorskip("PIL.Image")
    board = (
        f"title: T\nqueries:{queries}"
        f"charts:\n  m:\n    query: q\n    {chart}"
        "  b:\n    query: bars\n    type: bar\n    x: k\n    y: n\n"
        "rows:\n  - cols: [b, m]\n"
    )
    executor = Run(board, env=build_exec_env(FilesystemProject(Path.cwd())))
    result = render(executor.ctx, executor.ledger, format="png")
    assert isinstance(result.output, bytes)

    image = Image.open(io.BytesIO(result.output)).convert("RGB")
    width, height = image.size
    map_half = image.crop((width // 2, height // 5, width, height * 4 // 5))
    pixels = list(map_half.getdata())
    inked = sum(pixel != (255, 255, 255) for pixel in pixels)
    assert inked > min_inked_share * len(pixels)
