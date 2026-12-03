"""Test helpers for constructing minimal Board objects.

Board.layout, Board.resolved_style, and Board.level are required fields. Tests
that need a Board container but don't exercise rendering use make_test_board()
instead of bare Board(id=...) construction to avoid repeating the required
fields at every call site.
"""

from __future__ import annotations

from functools import cache, reduce
from typing import Any

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.merge import merge_patches
from dbt_charts.core.compile.models.board.normalized import Board, Layout
from dbt_charts.core.compile.models.chart.normalized import Chart
from dbt_charts.core.compile.models.chart.resolved import ResolvedChart
from dbt_charts.core.compile.models.style.authored import StylePatch
from dbt_charts.core.compile.models.style.context import ChartStyleContext
from dbt_charts.core.compile.models.style.resolved import ResolvedStyle


def merged_patch(*patches: StylePatch) -> StylePatch | None:
    """Several board patches as the one patch the cascade takes."""
    return reduce(merge_patches, patches) if patches else None


@cache
def _default_resolved_style() -> ResolvedStyle:
    """Return the default-theme ResolvedStyle, cached per process."""
    from dbt_charts.core.compile.resolve.style.board import resolve_style

    return resolve_style(get_theme_style())


@cache
def _default_chart_style_context() -> ChartStyleContext:
    """Return the default-theme ChartStyleContext, cached per process."""
    from dbt_charts.core.compile.resolve.style.board import resolve_chart_style_context

    return resolve_chart_style_context(get_theme_style())


def make_test_board(**kwargs: Any) -> Board:
    """Construct a minimal Board for unit tests that don't exercise rendering.

    Fills in the required layout, resolved_style, and chart_style_context
    fields with sensible defaults so callers only need to specify the fields
    their test cares about.
    """
    defaults: dict[str, Any] = {
        "id": "test",
        "layout": Layout(type="rows"),
        "resolved_style": _default_resolved_style(),
        "chart_style_context": _default_chart_style_context(),
        "level": 0,
    }
    return Board(**(defaults | kwargs))


def make_test_resolved_chart(
    chart: Chart, data: list[dict] | None = None, width: float | None = None
) -> ResolvedChart:
    """Wrap a Chart in a ResolvedChart for warning-detector unit tests."""
    from dbt_charts.core.compile.resolve import resolve

    return resolve(
        chart,
        data or [],
        chart_style_context=_default_chart_style_context(),
        width=width,
    )
