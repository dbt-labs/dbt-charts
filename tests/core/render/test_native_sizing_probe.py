"""A measuring render returns the box it drew."""

from __future__ import annotations

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.models.chart.normalized import BarChart
from dbt_charts.core.compile.models.chart.resolved import ResolvedBarChart
from dbt_charts.core.compile.models.style.resolved import ResolvedStyle
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import resolve_style_and_context
from dbt_charts.core.render.engine import render_native
from dbt_charts.core.render.svg_utils import extract_svg_dimensions

from ..._results import rows_result

_ROWS = [{"cat": f"c{i}", "val": i + 1} for i in range(5)]


def _bar() -> tuple[ResolvedBarChart, ResolvedStyle]:
    board_style, context = resolve_style_and_context(get_theme_style())
    chart = resolve(
        BarChart(id="c", type="bar", query_name="q", x="cat", y="val"),
        _ROWS,
        chart_style_context=context,
        width=600,
    )
    assert isinstance(chart, ResolvedBarChart)
    return chart, board_style


def test_a_measuring_render_reports_the_height_it_drew() -> None:
    chart, board_style = _bar()
    svg, natural_height = render_native(
        chart,
        rows_result(_ROWS),
        width=600,
        height=300,
        padding=None,
        board_style=board_style,
        measuring=True,
    )
    assert natural_height == extract_svg_dimensions(svg).height


def test_a_render_at_the_settled_slot_reports_no_natural_height() -> None:
    chart, board_style = _bar()
    _, natural_height = render_native(
        chart,
        rows_result(_ROWS),
        width=600,
        height=300,
        padding=None,
        board_style=board_style,
    )
    assert natural_height is None
