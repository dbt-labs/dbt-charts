"""Tests for board body-text style settings (style.text.column, align).

Covers the body-text style surface — column layout and alignment live
alongside each other under ``text``.

- Render output: pure SVG columns when text layout is active (no foreignObject)
- Both interactive and non-interactive export use the same SVG path
- align maps to correct SVG text-anchor values
- Columns produce multiple translate groups with ascending x offsets
- column.divider produces a vertical SVG <line> element
- Security: script/event-handler injection absent from SVG output
- Sizing: multi-column height estimation via per-column-width measurement
"""

import re
from pathlib import Path

import pytest

from ._svg_render import render_board_file

# ---------------------------------------------------------------------------
# Render integration: pure SVG (no foreignObject)
# ---------------------------------------------------------------------------


_LONG_BODY_TEXT = """\
text: |
  Revenue is recognized when control of goods or services is transferred to the
  customer, at an amount that reflects the consideration the entity expects to
  receive in exchange, measured at the transaction price net of discounts and
  variable consideration that is not yet resolved at the reporting date.

  Revenue is recognized when control of goods or services is transferred to the
  customer, at an amount that reflects the consideration the entity expects to
  receive in exchange, measured at the transaction price net of discounts and
  variable consideration that is not yet resolved at the reporting date.

  Revenue is recognized when control of goods or services is transferred to the
  customer, at an amount that reflects the consideration the entity expects to
  receive in exchange, measured at the transaction price net of discounts and
  variable consideration that is not yet resolved at the reporting date.

  Revenue is recognized when control of goods or services is transferred to the
  customer, at an amount that reflects the consideration the entity expects to
  receive in exchange, measured at the transaction price net of discounts and
  variable consideration that is not yet resolved at the reporting date.

  Revenue is recognized when control of goods or services is transferred to the
  customer, at an amount that reflects the consideration the entity expects to
  receive in exchange, measured at the transaction price net of discounts and
  variable consideration that is not yet resolved at the reporting date.

  Revenue is recognized when control of goods or services is transferred to the
  customer, at an amount that reflects the consideration the entity expects to
  receive in exchange, measured at the transaction price net of discounts and
  variable consideration that is not yet resolved at the reporting date.

"""

_BODY_TEXT = """\
text: |
  **Revenue recognition.** Revenue is recognized when control of goods
  or services is transferred to the customer, at an amount that reflects
  the consideration the entity expects to receive.

  **Cost allocation.** Operating costs are allocated to segments based
  on direct usage, with shared costs distributed proportionally.

  **Currency.** All figures are reported in USD using period-end rates
  for balance sheet items and average rates for income statement items.
"""


def _column_x_offsets(svg: str) -> list[float]:
    """Return unique non-zero x offsets from translate(...) attributes."""
    matches = re.findall(r'transform="translate\(([^,)]+)', svg)
    offsets = {float(m) for m in matches if float(m) > 0}
    return sorted(offsets)


class TestTextRendering:
    def test_multi_column_renders_pure_svg(self, tmp_path: Path):
        """Multi-column text must produce pure SVG columns — no foreignObject."""
        board = tmp_path / "charts" / "cols.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _LONG_BODY_TEXT
            + """\
style:
  text:
    column:
      max_number: 3
"""
        )
        svg = render_board_file(board)
        assert "<foreignObject" not in svg
        assert "<svg" in svg
        assert "<text" in svg
        # Three-column layout: at least two groups with different positive x offsets
        x_offsets = _column_x_offsets(svg)
        assert len(x_offsets) >= 2, f"Expected ≥2 column x offsets, got {x_offsets}"

    def test_single_column_uses_mdsvg_path(self, tmp_path: Path):
        board = tmp_path / "charts" / "single.yml"
        board.parent.mkdir(parents=True)
        board.write_text("text: |\n  Simple single-column text.\n")
        svg = render_board_file(board)
        assert "<svg" in svg
        assert "<foreignObject" not in svg

    def test_column_divider_renders_as_svg_line(self, tmp_path: Path):
        """column.divider must produce a vertical <line> in the SVG, not a CSS property."""
        board = tmp_path / "charts" / "divider.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _LONG_BODY_TEXT
            + """\
width: 1000
style:
  text:
    column:
      max_number: 2
      divider:
        visible: true
        width: 1
        color: "#e5e7eb"
"""
        )
        svg = render_board_file(board)
        assert "<foreignObject" not in svg
        assert "<line" in svg
        assert 'stroke="#e5e7eb"' in svg

    def test_word_wrap_in_yaml_errors(self, tmp_path: Path):
        """word_wrap was removed from the text layout API; YAML using it must error."""
        board = tmp_path / "charts" / "wrap.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _BODY_TEXT
            + """\
style:
  text:
    word_wrap: break-word
"""
        )
        with pytest.raises(ValueError, match="word_wrap"):
            render_board_file(board)

    def test_align_center_uses_middle_anchor(self, tmp_path: Path):
        """style.text.align: center must produce SVG text-anchor=middle."""
        board = tmp_path / "charts" / "align.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _BODY_TEXT
            + """\
style:
  text:
    align: center
"""
        )
        svg = render_board_file(board)
        assert "<foreignObject" not in svg
        assert 'text-anchor="middle"' in svg

    def test_align_justify_in_yaml_errors(self, tmp_path: Path):
        """align: justify was removed; YAML using it must error."""
        board = tmp_path / "charts" / "justify.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _BODY_TEXT
            + """\
style:
  text:
    align: justify
"""
        )
        with pytest.raises(ValueError, match="justify"):
            render_board_file(board)

    def test_max_width_in_yaml_errors(self, tmp_path: Path):
        """style.text.max_width was never valid; YAML using it must error."""
        board = tmp_path / "charts" / "maxw.yml"
        board.parent.mkdir(parents=True)
        board.write_text("text: |\n  Some text.\nstyle:\n  text:\n    max_width: 600\n")
        with pytest.raises(ValueError, match="max_width"):
            render_board_file(board)

    def test_hyphens_in_yaml_errors(self, tmp_path: Path):
        """hyphens was removed from the text API; YAML using it must error."""
        board = tmp_path / "charts" / "hyphens.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _BODY_TEXT
            + """\
style:
  text:
    hyphens: auto
"""
        )
        with pytest.raises(ValueError, match="hyphens"):
            render_board_file(board)

    def test_board_text_align_falls_through_to_text_align(self, tmp_path: Path):
        """style.text.align: center → SVG text-anchor middle."""
        board = tmp_path / "charts" / "fallback.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            _BODY_TEXT
            + """\
style:
  text:
    align: center
    column:
      max_number: 2
"""
        )
        svg = render_board_file(board)
        assert "<foreignObject" not in svg
        assert 'text-anchor="middle"' in svg

    def test_svg_columned_text_path_splits_one_paragraph_across_columns(
        self, tmp_path: Path
    ):
        """A single long paragraph fills both columns, splitting at a line boundary.

        This asserted the opposite until continuous flow landed: whole-block fill
        could not divide a paragraph, so a lone block occupied column 0 and left
        column 1 empty. Flowing by line is the fix, and both columns carrying part
        of one paragraph is the observable difference.

        The slot has to be wide enough for two readable columns and the paragraph
        long enough to fill them -- two columns of 30 characters, or of one line
        each, are not a two-column layout and the renderer will decline to set
        them.
        """
        board = tmp_path / "charts" / "para.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            f"""\
width: 900
text: {"Word " * 200}
style:
  text:
    column:
      max_number: 2
"""
        )
        svg = render_board_file(board)
        assert "<text" in svg
        second_column = [x for x in _column_x_offsets(svg) if x > 100]
        assert len(second_column) == 1, (
            "the second column must receive the continuation"
        )

    def test_html_in_markdown_has_no_execution_context(self, tmp_path: Path):
        """Text layout SVG path must have no HTML execution context for injected markup.

        Without foreignObject there is no HTML parser — script tags and event
        handlers in the markdown source become escaped visible text, not code.
        """
        board = tmp_path / "charts" / "xss.yml"
        board.parent.mkdir(parents=True)
        board.write_text(
            """\
text: |
  Normal text <script>window.__xss=true</script> more text.
  <div onclick="alert(1)">Click me</div>
style:
  text:
    column:
      max_number: 2
"""
        )
        svg = render_board_file(board)
        # No HTML execution context at all
        assert "<foreignObject" not in svg
        # No unescaped script element that a browser could execute
        assert "<script>window.__xss" not in svg
