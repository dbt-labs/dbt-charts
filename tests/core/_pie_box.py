"""A pie's layout box and the engine's sized mode in it, for tests that drive the
engine directly: the box is the card's padding around the board's pie aspect
at the card's width."""

from dbt_charts.core.compile.models.chart.resolved import ResolvedPieChart
from dbt_charts.core.compile.models.primitives import PieMode
from dbt_charts.core.compile.models.style.resolved import ResolvedStyle
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.numeric import aspect_ratio_height
from dbt_charts.core.render.engine import decide_pie_mode, render_native


def pie_box(
    chart: ResolvedPieChart, board_style: ResolvedStyle
) -> tuple[float, float, dict[str, float]]:
    """``(width, height, padding)`` of the frame a pie is drawn in."""
    card = float(board_style.frame.card_padding)
    inset = chart.layout_padding
    padding = {
        "left": card + inset.left,
        "right": card + inset.right,
        "top": card + inset.top,
        "bottom": card + inset.bottom,
    }
    defaults = board_style.chart_defaults
    width = chart.resolution_width
    if chart.height is not None:
        content = float(chart.height)
    else:
        kind = defaults.donut if chart.is_donut else defaults.pie
        aspect = float(kind.aspect_ratio or defaults.aspect_ratio)
        content = aspect_ratio_height(
            width, aspect, float(defaults.min_height), float(defaults.max_height)
        )
    return width, content + padding["top"] + padding["bottom"], padding


def sized_pie_mode(
    chart: ResolvedPieChart, rows: ResultRows, board_style: ResolvedStyle
) -> PieMode:
    width, height, padding = pie_box(chart, board_style)
    return decide_pie_mode(
        chart,
        rows,
        width=width,
        height=height,
        padding=padding,
        board_style=board_style,
    )


def render_pie_in_box(
    chart: ResolvedPieChart, rows: ResultRows, board_style: ResolvedStyle
) -> str:
    width, height, padding = pie_box(chart, board_style)
    return render_native(
        chart,
        rows,
        width=width,
        height=height,
        padding=padding,
        board_style=board_style,
        pie_mode=sized_pie_mode(chart, rows, board_style),
    )[0]
