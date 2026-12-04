"""A table is drawn at the height it needs, not the page it could fill."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.render.svg_utils import extract_svg_dimensions

from .._engine_render import render_chart_svg


def _board_height(
    chart: dict[str, Any], row_count: int
) -> float:  # type-state: explicit_any — authored chart YAML
    rows = [{"col": i} for i in range(row_count)]
    svg = render_chart_svg({"type": "table", **chart}, rows, width=400)
    return extract_svg_dimensions(svg).height


def _paged(
    page_rows: int,
) -> dict[str, Any]:  # type-state: explicit_any — authored chart YAML
    return {"style": {"pagination": {"mode": "pages", "page_rows": page_rows}}}


class TestSinglePageTableShrinksToContent:
    """A single-page table in a pagination page sized for more rows draws at its
    content height: no dead space below the last row."""

    def test_single_row_in_a_nine_row_page_collapses_to_content(self):
        assert _board_height(_paged(9), 1) == _board_height(_paged(1), 1)

    def test_few_rows_in_a_nine_row_page_collapse_to_content(self):
        assert _board_height(_paged(9), 3) == _board_height(_paged(3), 3)


class TestTitleBlockHeightNoSubtitleFloor:
    """`title_row.height` floors the title block only when a subtitle is present:
    a title-only table does not carry the full floor as a dead gap above its
    first row."""

    @staticmethod
    def _chart(
        subtitle: str, title_row_height: float | None = None
    ) -> dict[str, Any]:  # type-state: explicit_any — authored chart YAML
        chart: dict[str, Any] = {
            "title": "My Title"
        }  # type-state: explicit_any — authored chart YAML
        if subtitle:
            chart["subtitle"] = subtitle
        if title_row_height is not None:
            chart["style"] = {"title_row": {"height": title_row_height}}
        return chart

    def test_title_only_ignores_an_inflated_floor(self):
        plain = _board_height(self._chart(""), 1)
        inflated = _board_height(self._chart("", 1000.0), 1)
        assert inflated == plain

    def test_title_with_subtitle_binds_to_an_inflated_floor(self):
        plain = _board_height(self._chart("Supporting context here"), 1)
        inflated = _board_height(self._chart("Supporting context here", 1000.0), 1)
        assert inflated >= plain + 900.0

    def test_title_only_is_shorter_than_the_same_table_with_a_subtitle(self):
        assert _board_height(self._chart(""), 1) < _board_height(
            self._chart("Supporting context here"), 1
        )
