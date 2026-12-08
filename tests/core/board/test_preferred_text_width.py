"""Prose and board titles ask the board for width, the way charts do.

A board without an exact ``width:`` hugs what its items prefer: a prose
block or title its one-line width capped at the readable measure
(``style.text.column.max_chars`` characters).
"""

from __future__ import annotations

import re
from pathlib import Path

from .._svg_render import render_board_file


def test_a_hugged_prose_block_never_wraps_inside_its_own_width(tmp_path: Path) -> None:
    """A single long word fills the hugged width exactly and must stay on one line."""
    board = tmp_path / "charts" / "word.yml"
    board.parent.mkdir()
    board.write_text("title: Marker\ntext: MARKERFULLRENDER\n")
    svg = render_board_file(board)
    assert "MARKERFULLRENDER</text>" in svg


_WIDE_ROW = """
queries:
  q:
    type: values
    rows:
      - {k: a, v: 1}
charts:
  c1:
    query: q
    type: kpi
    value: v
    style:
      preferred_width: 400
  c2:
    query: q
    type: kpi
    value: v
    style:
      preferred_width: 400
"""


def _render(tmp_path: Path, body: str) -> str:
    board = tmp_path / "charts" / "wide.yml"
    board.parent.mkdir()
    board.write_text(f"title: Wide\n{_WIDE_ROW}{body}")
    svg = render_board_file(board)
    assert isinstance(svg, str)
    return svg


def _lines(svg: str) -> list[str]:
    """The text of each drawn ``<text>`` element, one per rendered line."""
    return [
        "".join(re.findall(r">([^<]+)", element))
        for element in re.findall(r"<text\b.*?</text>", svg, flags=re.S)
    ]


_BANNER = '<svg xmlns="http://www.w3.org/2000/svg" width="480" height="24"></svg>'


def _board_width(tmp_path: Path, board_yaml: str) -> float:
    charts = tmp_path / "charts"
    charts.mkdir()
    (charts / "banner.svg").write_text(_BANNER)
    (charts / "b.yml").write_text(board_yaml)
    svg = render_board_file(charts / "b.yml")
    match = re.search(r'<svg[^>]*\bwidth="([\d.]+)"', svg)
    assert match is not None
    return float(match.group(1))


def test_a_sentence_that_fits_the_content_width_stays_on_one_line(
    tmp_path: Path,
) -> None:
    """A wide board must not span a short paragraph into a narrow column."""
    svg = _render(
        tmp_path,
        "rows:\n"
        "  - text: This report shows performance across all product categories.\n"
        "  - cols:\n    - c1\n    - c2\n",
    )
    assert "This report shows performance across all product categories." in _lines(svg)


def test_a_prose_heading_and_nested_title_never_wrap_when_the_board_is_wider(
    tmp_path: Path,
) -> None:
    svg = _render(
        tmp_path,
        "rows:\n"
        "  - text: |\n      # First-Half Performance Report\n      Short intro.\n"
        "  - title: Quarterly Performance Overview Across Regions\n"
        "    text: Short intro.\n"
        "  - cols:\n    - c1\n    - c2\n",
    )
    lines = _lines(svg)
    assert "First-Half Performance Report" in lines
    assert "Quarterly Performance Overview Across Regions" in lines


def test_a_project_image_in_prose_asks_for_its_natural_width(tmp_path: Path) -> None:
    assert _board_width(tmp_path, "text: 'Logo ![b](banner.svg)'\n") > 480


def test_a_cased_title_measures_its_image_not_an_upper_cased_path(
    tmp_path: Path,
) -> None:
    board = (
        "title: '![b](banner.svg) sales'\n"
        "text: ' '\n"
        "style:\n  title:\n    font:\n      case: upper\n"
    )
    assert _board_width(tmp_path, board) > 480
