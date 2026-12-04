"""A KPI is drawn only inside a board render: one KPI board through ``render()``."""

from typing import Any

import yaml

from dbt_charts.core.render.render_result import RenderResult

from ._svg_render import render_board


def render_kpi_board(
    chart: dict[str, Any],  # type-state: explicit_any — authored chart YAML
    rows: list[dict[str, Any]],  # type-state: explicit_any — query rows
) -> RenderResult:
    """Render a board of one KPI over *rows*; the chart errors are the caller's to read."""
    text = yaml.safe_dump(
        {
            "queries": {"q": {"type": "values", "rows": rows}},
            "charts": {"k": {"type": "kpi", "query": "q", **chart}},
            "rows": ["k"],
        }
    )
    return render_board(text, "svg")


def kpi_svg(
    chart: dict[str, Any],  # type-state: explicit_any — authored chart YAML
    rows: list[dict[str, Any]],  # type-state: explicit_any — query rows
) -> str:
    """The SVG of a board of one KPI, which must draw without a chart error."""
    rendered = render_kpi_board(chart, rows)
    if rendered.chart_errors:
        raise AssertionError([(e.code, e.message) for e in rendered.chart_errors])
    assert isinstance(rendered.output, str)
    return rendered.output
