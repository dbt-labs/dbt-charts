"""The engine draws a table at the height it needs, not the slot it is given."""

from __future__ import annotations

import re

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.models.chart.normalized import Chart, TableChart
from dbt_charts.core.compile.models.chart.resolved import ResolvedTableChart
from dbt_charts.core.compile.models.query.normalized import SqlQuery
from dbt_charts.core.compile.models.style.authored import (
    ChartStylePatch,
    TableChartStylePatch,
)
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import (
    resolve_chart_style_context,
    resolve_style,
)
from dbt_charts.core.render.engine import render_native

from ..._results import rows_result

_BASE_QUERY = SqlQuery(sql="SELECT 1", source="test")
_DEFAULT_RESOLVED = resolve_style(get_theme_style())
_DEFAULT_CONTEXT = resolve_chart_style_context(get_theme_style())


def _make_table_chart(style_patch: ChartStylePatch | None = None) -> Chart:
    table_patch: TableChartStylePatch | None = (
        style_patch.table if style_patch is not None else None
    )
    return TableChart(
        id="t1",
        query=_BASE_QUERY,
        query_name="q",
        type="table",
        style=table_patch,
    )


def _drawn_height(chart: Chart, row_count: int, slot_height: float = 0.0) -> float:
    """The height of the SVG the engine draws for `chart` in a slot `slot_height`
    tall (0: unbounded)."""
    rows = [{"col": i} for i in range(row_count)]
    resolved = resolve(chart, rows, _DEFAULT_CONTEXT)
    assert isinstance(resolved, ResolvedTableChart)
    svg, _ = render_native(
        resolved,
        rows_result(rows),
        width=400.0,
        height=slot_height,
        padding=None,
        board_style=_DEFAULT_RESOLVED,
    )
    match = re.search(r'<svg[^>]*?\sheight="([\d.]+)"', svg)
    assert match is not None
    return float(match.group(1))


class TestEngineShrinksASingleOversizedSlotToContent:
    """A single-page table in a slot sized for a full page draws at its content
    height: no dead space below the last row."""

    @staticmethod
    def _chart() -> Chart:
        return _make_table_chart(
            ChartStylePatch.model_validate(
                {"table": {"pagination": {"mode": "pages", "page_rows": 9}}}
            )
        )

    def test_single_row_oversized_slot_collapses_to_content(self):
        auto_height = _drawn_height(self._chart(), 1)
        slotted_height = _drawn_height(self._chart(), 1, 318.0)
        assert slotted_height == auto_height < 318.0

    def test_full_page_slightly_oversized_slot_collapses_to_content(self):
        auto_height = _drawn_height(self._chart(), 9)
        assert _drawn_height(self._chart(), 9, auto_height + 50.0) == auto_height

    def test_few_rows_oversized_slot_collapses_to_content(self):
        auto_height = _drawn_height(self._chart(), 3)
        slotted_height = _drawn_height(self._chart(), 3, 318.0)
        assert slotted_height == auto_height < 318.0


class TestTitleBlockHeightNoSubtitleFloor:
    """`title_row.height` floors the title block only when a subtitle is present:
    a title-only table does not carry the full floor as a dead gap above its
    first row."""

    @staticmethod
    def _chart(subtitle: str, title_row_height: float | None = None) -> Chart:
        patch = (
            None
            if title_row_height is None
            else ChartStylePatch.model_validate(
                {"table": {"title_row": {"height": title_row_height}}}
            )
        )
        base = _make_table_chart(patch)
        return base.model_copy(update={"title": "My Title", "subtitle": subtitle})

    def test_title_only_ignores_an_inflated_floor(self):
        plain = _drawn_height(self._chart(""), 1)
        inflated = _drawn_height(self._chart("", 1000.0), 1)
        assert inflated == plain

    def test_title_with_subtitle_binds_to_an_inflated_floor(self):
        plain = _drawn_height(self._chart("Supporting context here"), 1)
        inflated = _drawn_height(self._chart("Supporting context here", 1000.0), 1)
        assert inflated >= plain + 900.0

    def test_title_only_is_shorter_than_the_same_table_with_a_subtitle(self):
        assert _drawn_height(self._chart(""), 1) < _drawn_height(
            self._chart("Supporting context here"), 1
        )
