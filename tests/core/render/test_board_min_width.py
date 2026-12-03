"""A board with no authored width never hugs narrower than the chrome it carries.

The table hug may shrink a board far below 800, so each element that needs a
minimum (title on one line, footer row, prose words, paginator row) lifts the
floor only when it is present; an authored ``width:`` still wins.
"""

from __future__ import annotations

import re
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path

import pytest

from dbt_charts.core.compile import compile, focus_on_chart
from dbt_charts.core.compile.models.board.normalized import Board
from dbt_charts.core.compile.sizing import board_container_width
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import Project

from ..._run import Run, render_run

_QUERY = """
queries:
  q:
    type: values
    rows:
      - {a: x, b: 1}
      - {a: y, b: 2}
"""
_TABLE = "charts:\n  t:\n    query: q\n    type: table\n"
_ROWS = "rows:\n  - t\n"
_TITLE = "title: A rather long board title that outgrows its tiny table\n"
_QUIET = "style:\n  footer:\n    visible: false\n  timestamp:\n    visible: false\n"
_TITLE_TEXT = "A rather long board title that outgrows its tiny table"


# Every render here reads this instant, so a footer row's width never depends on
# when the suite runs.
_RENDERED_AT = datetime(2026, 12, 28, 22, 22, tzinfo=UTC)


def _executor(
    board: Board, project: Project, rendered_at: datetime = _RENDERED_AT
) -> Run:
    return Run(board, env=build_exec_env(project), clock=lambda: rendered_at)


def _compiled(yaml: str) -> Board:
    result = compile(yaml)
    assert result.success and result.board is not None, result.errors
    return result.board


def _width(yaml: str, local_project: Callable[..., Project]) -> float:
    return float(
        re.search(r'<svg[^>]* width="([\d.]+)"', _svg(yaml, local_project)).group(1)
    )


def _svg(
    yaml: str,
    local_project: Callable[..., Project],
    rendered_at: datetime = _RENDERED_AT,
) -> str:
    board = _compiled(yaml)
    executor = _executor(board, local_project(Path.cwd()), rendered_at)
    out = render_run(board, executor, format="svg")
    assert out.board_error is None, out.board_error
    return out.output


def test_no_title_no_floor(local_project) -> None:
    titled = _width(_TITLE + _QUIET + _QUERY + _TABLE + _ROWS, local_project)
    bare = _width(_QUIET + _QUERY + _TABLE + _ROWS, local_project)
    assert bare < titled - 100


def test_title_longer_than_max_width_is_capped_and_wraps_at_words(
    local_project,
) -> None:
    words = ["supercalifragilistic"] * 12
    yaml = f"title: {' '.join(words)}\n" + _QUIET + _QUERY + _TABLE + _ROWS
    svg = _svg(yaml, local_project)
    pieces = re.findall(r"<tspan[^>]*>([^<]*)</tspan>", svg)
    heard = {
        w for piece in pieces for w in piece.lower().split() if w.startswith("super")
    }
    assert heard == {"supercalifragilistic"}


def test_authored_width_beats_title_floor(local_project) -> None:
    yaml = _TITLE + "width: 300\n" + _QUERY + _TABLE + _ROWS
    assert _width(yaml, local_project) == 300


def test_footer_and_timestamp_set_floor_only_when_visible(local_project) -> None:
    body = _QUERY + _TABLE + _ROWS
    hidden = _width("style:\n  footer:\n    visible: false\n" + body, local_project)
    footer_only = _width(
        "style:\n  timestamp:\n    visible: false\n" + body, local_project
    )
    both = _width(body, local_project)
    assert hidden < footer_only + 1  # table may already be wider
    assert both > footer_only


_PROSE = """\
rows:
  - text: |
      | Region | Units |
      |--------|-------|
      | West   | 812   |
"""


def test_markdown_table_header_is_never_split_mid_word(local_project) -> None:
    svg = _svg(_QUIET + _QUERY + _TABLE + _PROSE + "  - t\n", local_project)
    assert ">Region<" in svg and "Regio<" not in svg


def test_paginated_narrow_table_keeps_row_label(local_project) -> None:
    rows = "\n".join(f"      - {{a: x{i}, b: {i}}}" for i in range(30))
    yaml = (
        f"queries:\n  q:\n    type: values\n    rows:\n{rows}\n"
        + "charts:\n  t:\n    query: q\n    type: table\n"
        + "    style:\n      pagination:\n        enabled: true\n        mode: pages\n        page_rows: 10\n"
        + _QUIET
        + _ROWS
    )
    assert "1–10 / 30" in _svg(yaml, local_project)


_KPI = "charts:\n  k:\n    query: q\n    type: kpi\n    value: b\n"


@pytest.mark.parametrize(
    "layout",
    ["rows:\n  - k\n", "cols:\n  - k\n"],
    ids=["rows", "cols"],
)
def test_focus_drops_the_board_title_width_floor(layout: str) -> None:
    """Focus renders the chart alone: the source board's title does not widen it."""
    board = _compiled(_TITLE + _QUERY + _KPI + layout)
    margin = 2 * float(board.resolved_style.frame.margin)
    view_width = board_container_width(board, board.variable_defaults)
    assert view_width > 300 + margin  # the title, not the KPI, sets the board
    focused = focus_on_chart(board, "k")
    assert focused.authored_width is None
    assert board_container_width(focused, focused.variable_defaults) < view_width


_LONG_TITLE = "A board title of sixty-two characters, long enough to wrap!!"


_TWENTY_LINES = "\n\n".join(f"  Line {n} of prose." for n in range(20))


def _columns(svg: str) -> int:
    return len(
        {0.0} | {float(m) for m in re.findall(r"translate\((\d[\d.]*), ?0\)", svg)}
    )


def test_a_twenty_line_yaml_text_block_still_flows_into_columns(local_project) -> None:
    wide = "width: 1200\n"
    yaml = wide + _QUIET + f"text: |\n{_TWENTY_LINES}\n"
    assert _columns(_svg(yaml, local_project)) >= 2


def test_a_title_word_wider_than_the_measure_widens_the_board(local_project) -> None:
    word = "Supercalifragilisticexpialidocious" * 2
    yaml = f"title: {word} and so on\n" + _QUIET + "text: x\n"
    plain = _width(_QUIET + "title: A title\ntext: x\n", local_project)
    assert _width(yaml, local_project) > plain


def _footer_texts(svg: str) -> tuple[dict[str, str], list[dict[str, str]]]:
    def attrs(tag: str) -> dict[str, str]:
        return dict(re.findall(r'([\w-]+)="([^"]*)"', tag))

    stamp = re.search(r'<text data-role="render-timestamp"[^>]*>', svg)
    assert stamp is not None, "no timestamp"
    credit = re.findall(r'<text[^>]*data-dct-role="footer-text"[^>]*>', svg)
    assert credit, "no footer credit"
    return attrs(stamp.group(0)), [attrs(t) for t in credit]


def test_a_footer_too_wide_for_an_authored_width_wraps_right_aligned(
    local_project,
) -> None:
    """An authored width still wins over the footer row's floor, so a row that
    cannot fit wraps instead: the credit takes the last line and the timestamp
    the line above it, both right-aligned."""
    narrow = _svg("width: 240\ntheme: paper\n" + _QUERY + _TABLE + _ROWS, local_project)
    wide = _svg("width: 900\ntheme: paper\n" + _QUERY + _TABLE + _ROWS, local_project)

    stamp, credit = _footer_texts(narrow)
    right = max(float(c["x"]) for c in credit)
    assert stamp["text-anchor"] == "end"
    assert abs(float(stamp["x"]) - right) < 1
    credit_y = float(credit[0]["y"])
    assert float(stamp["y"]) < credit_y - float(stamp["font-size"])

    wide_stamp, wide_credit = _footer_texts(wide)
    assert wide_stamp["y"] == wide_credit[0]["y"], "a row that fits stays one line"
    line_step = credit_y - float(stamp["y"])
    narrow_h = float(re.search(r'<svg[^>]* height="([\d.]+)"', narrow).group(1))
    table_only = _svg(
        "width: 240\ntheme: paper\nstyle:\n  timestamp:\n    visible: false\n"
        + _QUERY
        + _TABLE
        + _ROWS,
        local_project,
    )
    single_h = float(re.search(r'<svg[^>]* height="([\d.]+)"', table_only).group(1))
    assert abs(narrow_h - single_h - line_step) < 0.01


@pytest.mark.parametrize(
    ("regional", "rendered_at"),
    [
        ("", datetime(2026, 12, 28, 22, 22, tzinfo=UTC)),
        # Proportional digits: "00:09 ... 20 Nov" outmeasures "22:22 ... 28 Dec".
        ("", datetime(2026, 11, 20, 0, 9, tzinfo=UTC)),
        # The stamp shows the board's zone: "CEST" outmeasures "UTC".
        (
            "regional:\n  time_zone: Europe/Berlin\n",
            datetime(2026, 5, 19, 22, 9, tzinfo=UTC),
        ),
    ],
    ids=["dec", "nov", "berlin-summer"],
)
def test_an_unauthored_board_at_its_footer_floor_keeps_the_footer_on_one_line(
    local_project, regional: str, rendered_at: datetime
) -> None:
    """The floor is sized from the widest timestamp the format can produce in the
    board's zone, so a board hugged to it never wraps the footer row, whenever
    it renders."""
    svg = _svg(regional + _QUERY + _TABLE + _ROWS, local_project, rendered_at)
    stamp, credit = _footer_texts(svg)
    assert stamp["y"] == credit[0]["y"]
