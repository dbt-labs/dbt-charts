"""Compile-time dimension validation and intrinsic-width combination."""

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.compile.config import (
    get_theme_style,
)
from dbt_charts.core.compile.models.board.normalized import Board
from dbt_charts.core.compile.resolve.style.board import (
    resolve_style,
)
from dbt_charts.core.compile.sizing import WidthMeasurer

_DEFAULT_STYLE = resolve_style(get_theme_style())


class TestDimensionValidation:
    """Tests for zero/negative dimension validation at compile time."""

    def test_height_zero_rejected(self):
        """height: 0 should raise a compilation error."""
        yaml_content = """
title: Zero Height
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c1:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - height: 0
    rows:
      - c1
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("height" in str(e).lower() for e in result.errors)

    def test_height_negative_rejected(self):
        """height: -10 should raise a compilation error."""
        yaml_content = """
title: Negative Height
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c1:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - height: -10
    rows:
      - c1
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("height" in str(e).lower() for e in result.errors)

    def test_width_zero_rejected(self):
        """width: 0 should raise a compilation error."""
        yaml_content = """
title: Zero Width
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c1:
    query: q
    type: bar
    x: month
    y: revenue
cols:
  - width: 0
    rows:
      - c1
"""
        result = compile(yaml_content)
        assert not result.success
        assert any("width" in str(e).lower() for e in result.errors)

    def test_positive_dimensions_accepted(self):
        """Positive heights and widths should compile successfully."""
        yaml_content = """
title: Valid Dimensions
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100}
      - {month: Feb, revenue: 150}
charts:
  c1:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - height: 200
    rows:
      - c1
"""
        result = compile(yaml_content)
        assert result.success


# ===========================================================================
# SVG render cache — populated by sizing, reused by render
# ===========================================================================


# ===========================================================================
# Render-first path honors resolved layout slot height
# ===========================================================================


# ===========================================================================
# Cols height alignment using actual rendered heights
# ===========================================================================


# ===========================================================================
# Board title/text should use the board content box directly
# ===========================================================================


# ===========================================================================
# card_gap as per-item margin (not gap between siblings)
# ===========================================================================


# =============================================================================
# compute_variable_controls_height — uses variables_style, not the global get_config()
# =============================================================================


# ===========================================================================
# SVG-family chart sizing — explicit per-renderer contracts (no shared bucket)
# ===========================================================================


class TestIntrinsicWidthCombination:
    """min/preferred combine through one fold, for the root and nested boards alike."""

    @staticmethod
    def _board(yaml: str) -> Board:
        result = compile(yaml)
        assert result.success and result.board is not None, result.errors
        return result.board

    def test_cols_sum_each_column_min_and_preferred(self) -> None:
        from dbt_charts.core.compile.sizing import (
            board_intrinsic_width,
            get_board_gap,
        )

        board = self._board(
            "cols:\n  - text: one\n  - text: two\n  - text: three\nstyle:\n  gap: 10\n"
            "  footer:\n    visible: false\n  timestamp:\n    visible: false\n"
        )
        measurer = WidthMeasurer({})
        columns = [
            measurer.board_own_width(item.board, False)
            for item in board.layout.items
            if item.board is not None
        ]
        width = board_intrinsic_width(
            board,
            True,
            max_content_width=1000.0,
            card_gap=0.0,
            measurer=measurer,
        )
        gaps = 2 * get_board_gap(board)
        assert width.min == pytest.approx(sum(c.min for c in columns) + gaps)
        assert width.preferred == pytest.approx(
            sum(c.preferred for c in columns) + gaps
        )

    def test_root_and_nested_board_report_the_same_content_width(self) -> None:
        from dbt_charts.core.compile.sizing import board_intrinsic_width

        chrome_hidden = (
            "style:\n  footer:\n    visible: false\n  timestamp:\n    visible: false\n"
        )
        root = self._board(
            "text: hello\n"
            + chrome_hidden
            + "rows:\n  - text: inner\n    "
            + chrome_hidden.replace("\n", "\n    ").rstrip(" ")
        )
        nested = root.layout.items[0].board
        assert nested is not None
        kwargs = {
            "max_content_width": 1000.0,
            "card_gap": 0.0,
            "measurer": WidthMeasurer({}),
        }
        nested_width = board_intrinsic_width(nested, True, **kwargs)
        inset = board_intrinsic_width(nested, False, **kwargs)
        assert nested_width.min > 0
        assert inset == nested_width  # no padding or margin to add
