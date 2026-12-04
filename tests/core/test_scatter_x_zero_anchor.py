"""A percent-formatted quantitative x axis anchors at 0, the way a percent y does.

The engine anchors the axis at zero instead of fitting the data extent (the y law). A
non-percent x and an author's own ``zero``/``domain`` are untouched.
"""

from __future__ import annotations

from typing import Any

from ._engine_render import render_chart_svg

_ROWS: list[dict[str, Any]] = [
    {"x": 0.35, "y": 1.0},
    {"x": 0.9, "y": 2.0},
]


_RULE_COLOR = "#abcdef"


def _svg(chart_type: str, rows: list[dict[str, Any]]) -> str:
    return render_chart_svg(
        {
            "type": chart_type,
            "x": "x",
            "y": "y",
            "style": {
                "axis_x": {
                    "labels": {"format": ".0%"},
                    "grid": {
                        "visible": True,
                        "threshold": {"color": _RULE_COLOR, "width": 2.0},
                    },
                }
            },
        },
        rows,
    )


def test_percent_x_scatter_draws_the_zero_rule() -> None:
    """The effect, end to end: data starts at 35% yet the 0% rule is drawn."""
    assert _RULE_COLOR in _svg("scatter", _ROWS)


def test_percent_x_line_and_area_are_not_anchored() -> None:
    """Line/area read the zero flag to stretch their x domain; only scatter bakes it."""
    rows = [{"x": 0.90, "y": 1.0}, {"x": 0.92, "y": 2.0}, {"x": 0.95, "y": 3.0}]
    for chart_type in ("line", "area"):
        svg = _svg(chart_type, rows)
        assert ">90%<" in svg, chart_type
        assert ">0%<" not in svg, chart_type


def test_authored_domain_percent_x_scatter_draws_no_zero_rule() -> None:
    chart = {
        "type": "scatter",
        "x": "x",
        "y": "y",
        "style": {
            "axis_x": {
                "labels": {"format": ".0%"},
                "scale": {"continuous": {"domain": [0.2, 0.8]}},
                "grid": {
                    "visible": True,
                    "threshold": {"color": _RULE_COLOR, "width": 2.0},
                },
            }
        },
    }
    assert _RULE_COLOR not in render_chart_svg(chart, _ROWS)


def _render(
    chart_type: str, xs: list[float], axis_x: dict[str, Any] | None = None
) -> str:
    chart = {
        "type": chart_type,
        "x": "x",
        "y": "y",
        **({} if axis_x is None else {"style": {"axis_x": axis_x}}),
    }
    rows = [{"x": x, "y": 1000.0 * (i + 1)} for i, x in enumerate(xs)]
    return render_chart_svg(chart, rows)


def _tick_labels(chart_type: str, xs: list[float]) -> list[str]:
    import re

    return re.findall(r">([^<>]{1,8})</text>", _render(chart_type, xs))


def test_year_x_scatter_fits_its_data_never_zero() -> None:
    labels = _tick_labels("scatter", [2019, 2020, 2021, 2023])
    assert labels[:5] == ["2019", "2020", "2021", "2022", "2023"]


def test_far_from_zero_x_scatter_fits_its_data_like_a_line() -> None:
    """The line rule: near/far > 0.25 keeps the axis data-fitted."""
    xs = [100.0, 110.0, 130.0]
    assert "0" not in _tick_labels("scatter", xs)[:7]
    assert "0" not in _tick_labels("line", xs)[:7]


def test_close_to_zero_x_scatter_still_extends_to_zero() -> None:
    assert "0" in _tick_labels("scatter", [10.0, 50.0, 130.0])[:7]


def _x_domain(
    xs: list[float], axis_x: dict[str, Any] | None = None
) -> tuple[float, float]:
    """The drawn x domain, read from the x axis's own aria description."""
    import re

    svg = _render("scatter", xs, axis_x)
    m = re.search(r'aria-label="X-axis[^"]*values from ([^ ]+) to ([^"]+)"', svg)
    assert m is not None, svg
    lo, hi = (float(v.replace("\u2212", "-")) for v in m.groups())
    return lo, hi


def test_data_fit_x_never_puts_a_point_on_a_nonzero_edge() -> None:
    """Domain nices out to tick boundaries (15 for a min of 18)."""
    lo, hi = _x_domain([18.0, 25.0, 39.0])
    assert lo == 15.0
    assert hi > 39.0 or hi == 40.0


def test_data_min_on_a_tick_boundary_extends_one_step() -> None:
    assert _x_domain([20.0, 30.0, 40.0]) == (15.0, 45.0)


def test_zero_edge_is_not_padded() -> None:
    """Data touching zero joins it (close to zero), and that edge stays 0."""
    assert _x_domain([0.0, 10.0, 50.0])[0] == 0.0


def test_edge_extension_never_crosses_zero() -> None:
    assert _x_domain([-30.0, -20.0, -10.0])[1] <= 0.0
    assert (
        _x_domain([2.0, 3.0, 12.0], {"scale": {"continuous": {"zero": False}}})[0]
        == 0.0
    )
