"""A pie over no rows draws its empty frame; one over all-zero thetas refuses by
name."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.models.chart.normalized import PieChart
from dbt_charts.core.compile.models.chart.resolved import ResolvedPieChart
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import resolve_style_and_context
from dbt_charts.core.diagnostics.chart_data import ChartDataError

from ...._results import rows_result
from ..._pie_box import render_pie_in_box

Rows = list[dict[str, Any]]


def _resolved(rows: Rows) -> tuple[ResolvedPieChart, Any]:
    style, context = resolve_style_and_context(get_theme_style())
    resolved = resolve(
        PieChart(id="p", type="pie", theta="v", color="n"),
        rows,
        chart_style_context=context,
        width=500.0,
    )
    assert isinstance(resolved, ResolvedPieChart)
    return resolved, style


def test_a_pie_over_no_rows_draws_its_empty_frame() -> None:
    resolved, style = _resolved([])
    svg = render_pie_in_box(resolved, rows_result([]), style)
    assert "arc mark" not in svg


def test_a_pie_over_all_zero_thetas_refuses_by_name() -> None:
    rows = [{"n": "a", "v": 0}, {"n": "b", "v": 0}]
    resolved, style = _resolved(rows)
    with pytest.raises(ChartDataError, match="total is zero"):
        render_pie_in_box(resolved, rows_result(rows), style)


def test_a_pie_with_slices_cannot_lack_its_full_table_candidate() -> None:
    from pydantic import ValidationError

    resolved, _ = _resolved([{"n": "a", "v": 3}, {"n": "b", "v": 1}])
    broken = {**resolved.model_dump(), "full_attachment": None}
    with pytest.raises(ValidationError, match="full-table"):
        ResolvedPieChart.model_validate(broken)

    empty, _ = _resolved([])
    assert empty.full_attachment is None
