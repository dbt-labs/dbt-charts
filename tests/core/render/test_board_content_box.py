"""Vertical stacking of a board's title, text, and charts, observed through the rendered height."""

from collections.abc import Callable
from pathlib import Path

from dbt_charts.core.compile import compile
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import Project
from dbt_charts.core.render import render
from dbt_charts.core.render.svg_utils import extract_svg_dimensions

from ..._run import Run


def _render_yaml(yaml: str, local_project: Callable[..., Project]) -> str:
    result = compile(yaml)
    assert result.success, result.errors
    assert result.board is not None
    executor = Run(
        result.board,
        env=build_exec_env(local_project(Path.cwd())),
    )
    output = render(result.board, executor.ctx, executor.ledger, format="svg").output
    assert isinstance(output, str)
    return output


# ---------------------------------------------------------------------------
# Characterization tests: stacking arithmetic invariants
# ---------------------------------------------------------------------------

_QUERIES_AND_CHART = """
queries:
  q:
    columns: [month, revenue]
    values:
      - [Jan, 100]
      - [Feb, 140]
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
"""

_TEXT = "A short description paragraph."


class TestBoardStackingArithmeticInvariants:
    """Relationship tests: verify stacking arithmetic invariants without pinning
    absolute pixel values (which would break on theme/default changes).

    Core invariant: title→text transition uses 0 gap because heading_margin_bottom_px
    is already baked into the measured title height.
    """

    def test_nested_adding_text_after_title_is_shorter_than_text_standalone(
        self, local_project: Callable[..., Project]
    ):
        """0-gap invariant on the nested render path (_build_board_content_items).

        Adding text after a title costs only text_height (0 gap), while adding
        text as the first element costs text_height + gap_before_layout. So the
        title+text delta must be strictly less than the standalone text contribution.
        """
        title_chart = (
            _QUERIES_AND_CHART
            + "\nrows:\n  - title: Nested Section\n    cols:\n      - c\n"
        )
        text_chart = (
            _QUERIES_AND_CHART
            + f"\nrows:\n  - text: |\n      {_TEXT}\n    cols:\n      - c\n"
        )
        title_text_chart = (
            _QUERIES_AND_CHART
            + f"\nrows:\n  - title: Nested Section\n    text: |\n      {_TEXT}\n    cols:\n      - c\n"
        )
        chart_only = _QUERIES_AND_CHART + "\nrows:\n  - c\n"

        h_chart = extract_svg_dimensions(_render_yaml(chart_only, local_project)).height
        h_title = extract_svg_dimensions(
            _render_yaml(title_chart, local_project)
        ).height
        h_text = extract_svg_dimensions(_render_yaml(text_chart, local_project)).height
        h_title_text = extract_svg_dimensions(
            _render_yaml(title_text_chart, local_project)
        ).height

        assert h_title_text > h_title, "text must add height after title"
        # 0-gap: cost of adding text after title (text_h only) <=
        # cost of text as first element (text_h + gap_before_layout)
        assert (h_title_text - h_title) <= (h_text - h_chart)

    def test_root_adding_text_after_title_is_shorter_than_text_standalone(
        self, local_project: Callable[..., Project]
    ):
        """0-gap invariant on the root render path .

        On the root path, standalone text adds text_h + gap (gap_before_layout is
        introduced). Adding text after title adds only text_h (gap_before_layout was
        already present from the title; 0 gap between title and text).
        """
        chart_only = _QUERIES_AND_CHART + "\nrows:\n  - c\n"
        title_chart = _QUERIES_AND_CHART + "\ntitle: Root Title\nrows:\n  - c\n"
        text_chart = _QUERIES_AND_CHART + f"\ntext: |\n  {_TEXT}\nrows:\n  - c\n"
        title_text_chart = (
            _QUERIES_AND_CHART
            + f"\ntitle: Root Title\ntext: |\n  {_TEXT}\nrows:\n  - c\n"
        )
        h_chart = extract_svg_dimensions(_render_yaml(chart_only, local_project)).height
        h_title = extract_svg_dimensions(
            _render_yaml(title_chart, local_project)
        ).height
        h_text = extract_svg_dimensions(_render_yaml(text_chart, local_project)).height
        h_title_text = extract_svg_dimensions(
            _render_yaml(title_text_chart, local_project)
        ).height

        assert h_title_text > h_title, "text must add height after title"
        # 0-gap: adding text after title costs less than standalone text
        # (standalone text adds text_h + gap_before_layout; title+text adds text_h)
        assert (h_title_text - h_title) < (h_text - h_chart)

    def test_title_text_taller_than_title_only_and_text_only(
        self, local_project: Callable[..., Project]
    ):
        """A board with both title and text is taller than either alone."""
        title_chart = (
            _QUERIES_AND_CHART
            + "\nrows:\n  - title: Nested Section\n    cols:\n      - c\n"
        )
        text_chart = (
            _QUERIES_AND_CHART
            + f"\nrows:\n  - text: |\n      {_TEXT}\n    cols:\n      - c\n"
        )
        title_text_chart = (
            _QUERIES_AND_CHART
            + f"\nrows:\n  - title: Nested Section\n    text: |\n      {_TEXT}\n    cols:\n      - c\n"
        )
        h_title = extract_svg_dimensions(
            _render_yaml(title_chart, local_project)
        ).height
        h_text = extract_svg_dimensions(_render_yaml(text_chart, local_project)).height
        h_title_text = extract_svg_dimensions(
            _render_yaml(title_text_chart, local_project)
        ).height

        assert h_title_text > h_title
        assert h_title_text > h_text
