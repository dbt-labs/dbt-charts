"""The geo families render in the engine."""

from __future__ import annotations

import io
import re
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

_CITIES = """
  q:
    type: values
    rows:
      - {lat: 34.05, lng: -118.25, profit: 100}
      - {lat: 40.71, lng: -74.01, profit: 0}
      - {lat: 47.61, lng: -122.33, profit: -25}
      - {lat: 9.0, lng: 168.0, profit: 50}
"""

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


_RING_STYLE = (
    "\n    style:\n      marks:\n        point:\n          filled: false\n"
    "          stroke_width: 6\n          color: '#ff0000'\n"
)


def _circles(svg: str) -> list[str]:
    return re.findall(r'<path [^>]*aria-roledescription="circle"[^>]*>', svg)


@pytest.mark.parametrize("chart_type", ["point_map", "bubble_map"])
def test_an_unfilled_map_point_is_a_ring_of_the_authored_width(
    chart_type: str,
) -> None:
    size = "    size: profit\n" if chart_type == "bubble_map" else ""
    result = _render(
        _CITIES,
        f"type: {chart_type}\n    latitude: lat\n    longitude: lng\n{size}"
        f"    projection: mercator{_RING_STYLE}",
    )

    assert not result.chart_errors
    circles = _circles(result.output)
    assert circles
    for circle in circles:
        assert 'stroke="#ff0000"' in circle
        assert 'stroke-width="6"' in circle
        assert 'fill="#ffffff"' in circle.lower()
    if chart_type == "bubble_map":
        key = [
            path
            for path in re.findall(r"<path [^>]*>", result.output)
            if "aria-roledescription" not in path and 'stroke="#ff0000"' in path
        ]
        assert key
        assert all('fill="#ffffff"' in path.lower() for path in key)


def test_a_map_color_gradient_palette_paints_the_color_channel() -> None:
    result = _render(
        _CITIES,
        "type: bubble_map\n    latitude: lat\n    longitude: lng\n"
        "    size: profit\n    color: profit\n    projection: mercator\n"
        "    style:\n      color:\n        gradient:\n          palette:\n"
        "            - '#ff0000'\n            - '#00ff00'\n",
    )

    assert not result.chart_errors
    fills = set(re.findall(r'fill="([^"]+)"', "".join(_circles(result.output))))
    assert {"rgb(255, 0, 0)", "rgb(0, 255, 0)"} <= fills


def test_a_map_gradient_palette_the_engine_discourages_warns_like_any_chart() -> None:
    result = _render(
        _CITIES,
        "type: bubble_map\n    latitude: lat\n    longitude: lng\n"
        "    size: profit\n    color: profit\n    projection: mercator\n"
        "    style:\n      color:\n        gradient:\n          palette: RdYlGn\n",
    )

    assert not result.chart_errors
    codes = {w.code for w in result.warnings}
    assert {"WARN-PALETTE-UNSUPPORTED", "WARN-GRADIENT-HINGE-MISMATCH"} <= codes


def test_a_map_gradient_over_a_text_color_column_is_refused_like_scatter() -> None:
    result = _render(
        """
  q:
    type: values
    rows:
      - {lat: 34.05, lng: -118.25, region: west}
      - {lat: 40.71, lng: -74.01, region: east}
""",
        "type: point_map\n    latitude: lat\n    longitude: lng\n"
        "    color: region\n    projection: mercator\n"
        "    style:\n      color:\n        gradient:\n          palette: blues\n",
    )

    assert result.board_error is not None
    assert result.board_error.code == "ERR-CHART-MEASURE-IS-TEXT"


def test_an_unfilled_map_size_legend_beside_a_color_channel_is_black_rings() -> None:
    result = _render(
        _CITIES,
        "type: bubble_map\n    latitude: lat\n    longitude: lng\n"
        "    size: profit\n    color: profit\n    projection: mercator\n"
        "    style:\n      marks:\n        point:\n          filled: false\n",
    )

    assert not result.chart_errors
    key = [
        path
        for path in re.findall(r"<path [^>]*>", result.output)
        if "aria-roledescription" not in path and 'stroke="black"' in path
    ]
    assert key
    assert all('fill="#ffffff"' in path.lower() for path in key)


def test_a_map_draws_a_geo_source_the_project_registers(tmp_path: Path) -> None:
    from dbt_charts.core.board import render_dashboard

    (tmp_path / "dbt_charts.yml").write_text(
        "geo_sources:\n"
        "  my-states:\n"
        "    url: bundled:us-10m.json\n"
        "    format: topojson\n"
        "    feature: states\n"
        "    projection: albersUsa\n"
        "    key: id\n"
        "    key_format: numeric\n"
        "    key_examples:\n"
        '      - "6"\n'
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "registry.yml").write_text(
        _board(
            _POPULATION,
            "type: map\n    geo_source: my-states\n    lookup: state_code\n"
            "    value: pop",
        )
    )
    project = FilesystemProject(tmp_path)
    result = render_dashboard(
        board=project.path("charts/registry.yml").read_board(),
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )

    assert not result.chart_errors, result.chart_errors
    assert result.status == "ok", result.board_error
    assert 'class="mark-shape role-mark' in str(result.data)
