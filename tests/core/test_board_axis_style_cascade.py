"""TDD: board-level `style.charts.axis*` must cascade to rendered charts.

Two independent drops used to swallow a board-authored axis leaf on a
quantitative channel:

- M1 (slot precedence): board-authored `charts.axis_y`/`axis_x` merges into
  the same cascade slot the theme owns, and the theme's `axis_quantitative`
  (Layer 3) unconditionally overwrites it afterward.
- M2 (provenance loss): even when a value survives M1, the non-compacting
  tick-label bake rewrites an SI-spec format to plain digits unless the
  layer that set it is tracked as "authored" -- which no board-level layer
  used to do.

`test_board_level_axis_y_si_format_matches_chart_level_render` is the
acceptance test: it covers both bugs together, end to end, through a real
SVG render. The family tests check that a more specific board key beats a general one.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from dbt_charts.core.config import reset_config

from ._engine_render import render_chart_svg

_DATA = [
    {"date": "2024-01-01", "revenue": 0},
    {"date": "2024-01-02", "revenue": 10000},
    {"date": "2024-01-03", "revenue": 20000},
    {"date": "2024-01-04", "revenue": 30000},
]


@pytest.fixture(autouse=True)
def _reset():
    reset_config()
    yield
    reset_config()


def _line_chart(**kwargs: Any) -> dict[str, Any]:
    return {"type": "line", "x": "date", "y": "revenue", **kwargs}


def _dollar_labels(svg: str) -> set[str]:
    return set(re.findall(r">\$[0-9][^<]*<", svg))


def test_board_level_axis_y_si_format_matches_chart_level_render():
    """Acceptance test: board-level `charts.axis_y.labels.format: "$,.3~s"`
    renders the same $-formatted y-axis tick labels as the identical
    per-chart declaration. Covers M1 and M2 together."""
    board_svg = render_chart_svg(
        _line_chart(),
        _DATA,
        width=400,
        style={"charts": {"axis_y": {"labels": {"format": "$,.3~s"}}}},
    )

    chart_local = _line_chart(style={"axis_y": {"labels": {"format": "$,.3~s"}}})
    chart_svg = render_chart_svg(chart_local, _DATA, width=400)

    board_labels = _dollar_labels(board_svg)
    chart_labels = _dollar_labels(chart_svg)
    assert chart_labels, (
        f"expected $-formatted labels from chart-level; got {chart_svg}"
    )
    assert board_labels == chart_labels, (
        f"board-level axis_y.labels.format did not match chart-level: "
        f"board={board_labels} chart={chart_labels}"
    )


def test_board_family_axis_y_beats_board_axis_y():
    """board charts.<family>.axis_y wins over board charts.axis_y.

    Routed through a render: only a real render proves the family layer reaches
    the emitted axis, so a dropped wiring cannot hide behind a unit-level
    cascade call.
    """
    style = {
        "charts": {
            "axis_y": {"labels": {"format": "$,.0f"}},
            "line": {"axis_y": {"labels": {"format": ",.2f"}}},
        }
    }
    svg = render_chart_svg(_line_chart(), _DATA, width=400, style=style)

    assert not _dollar_labels(svg), (
        f"board-global $ format leaked past the more-specific family key: "
        f"{_dollar_labels(svg)}"
    )
    assert re.search(r">[0-9,]+\.00<", svg), (
        f"expected the family's ,.2f labels in the render; got {svg[:400]}"
    )


def test_board_family_axis_x_beats_board_axis_x():
    """board charts.<family>.axis_x wins over board charts.axis_x on a
    quantitative x-axis (scatter, whose x channel is a measure).

    The axis_x mirror of test_board_family_axis_y_beats_board_axis_y.
    """
    scatter_data = [
        {"xval": 0, "revenue": 0},
        {"xval": 10000, "revenue": 10000},
        {"xval": 20000, "revenue": 20000},
        {"xval": 30000, "revenue": 30000},
    ]
    style = {
        "charts": {
            "axis_x": {"labels": {"format": "$,.0f"}},
            "scatter": {"axis_x": {"labels": {"format": ",.2f"}}},
        }
    }
    chart = {"type": "scatter", "x": "xval", "y": "revenue"}
    svg = render_chart_svg(chart, scatter_data, width=400, style=style)

    assert not _dollar_labels(svg), (
        "board-global $ format leaked past the more-specific family key onto "
        f"the scatter's quantitative x-axis: {_dollar_labels(svg)}"
    )
    assert re.search(r">[0-9,]+\.00<", svg), (
        f"expected the family's ,.2f labels on the x-axis; got {svg[:400]}"
    )
