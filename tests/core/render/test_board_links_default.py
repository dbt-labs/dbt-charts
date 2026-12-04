"""``links.open`` is the board's default link mode: a link that sets no ``open``
takes it; an explicit ``open`` wins; implied and in-page links stay a page."""

from __future__ import annotations

import re
from pathlib import Path

import pytest

from dbt_charts import _engine
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.engine.compile import refusal_diagnostics
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run

_ANCHOR_RE = re.compile(r"<a\b[^>]*>")

_BOARD = """
title: Test
{links}
queries:
  q:
    type: values
    rows:
      - {{region: North, revenue: 10, mail: a@b.c}}
      - {{region: South, revenue: 20, mail: d@e.f}}
charts:
  c:
{chart}
rows:
  - c
"""
_LINKS = "links:\n  open: modal\n"
_BAR = """    type: bar
    query: q
    x: region
    y: revenue
    link: {link}
"""
_TABLE = """    type: table
    query: q
    style:
      columns:
        region:
{column}
"""


def _svg(links: str, chart: str) -> str:
    return _svg_of(_BOARD.format(links=links, chart=chart))


def _svg_of(board_text: str) -> str:
    executor = Run(
        board_text,
        env=build_exec_env(FilesystemProject(Path.cwd())),
    )
    rendered = render(executor.ctx, executor.ledger, format="svg")
    assert not rendered.chart_errors, rendered.chart_errors
    assert isinstance(rendered.output, str)
    return rendered.output


def _anchors(svg: str, needle: str) -> list[str]:
    found = [a for a in _ANCHOR_RE.findall(svg) if needle in a]
    assert found, svg
    return found


def _bar(link: str) -> str:
    return _BAR.format(link=link)


_OBJECT_NO_OPEN = "\n      url: /d?region={{ x }}"


@pytest.mark.parametrize("link", ["/d?region={{ x }}", _OBJECT_NO_OPEN])
def test_a_chart_link_without_open_takes_the_board_default(link: str) -> None:
    anchors = _anchors(_svg(_LINKS, _bar(link)), "/d?region=")
    assert all('data-dbt-link-open="modal"' in a for a in anchors)


@pytest.mark.parametrize(
    ("explicit", "expected"), [("page", None), ("preview", "preview")]
)
def test_an_explicit_open_beats_the_board_default(
    explicit: str, expected: str | None
) -> None:
    link = f"{_OBJECT_NO_OPEN}\n      open: {explicit}"
    for anchor in _anchors(_svg(_LINKS, _bar(link)), "/d?region="):
        stamp = f'data-dbt-link-open="{expected}"'
        assert (stamp in anchor) if expected else ("data-dbt-link-open" not in anchor)


def test_a_board_without_links_keeps_every_link_a_page() -> None:
    svg = _svg("", _bar("/d?region={{ x }}"))
    assert "data-dbt-link-open" not in svg


def test_a_query_only_variable_link_stays_in_place() -> None:
    svg = _svg(_LINKS, _bar("?region={{ x }}"))
    assert "data-dbt-link-open" not in svg


def test_table_column_links_take_the_board_default() -> None:
    column = "          link: /d/{{ region }}\n          header_link: /h"
    svg = _svg(_LINKS, _TABLE.format(column=column))
    for needle in ("/d/North", "/h"):
        assert all('data-dbt-link-open="modal"' in a for a in _anchors(svg, needle)), (
            needle
        )


def test_a_table_column_explicit_open_beats_the_board_default() -> None:
    column = (
        "          link:\n            url: /d/{{ region }}\n            open: page\n"
        "          header_link:\n            url: /h\n            open: new_tab"
    )
    svg = _svg(_LINKS, _TABLE.format(column=column))
    assert "data-dbt-link-open" not in " ".join(_anchors(svg, "/d/North"))
    assert 'target="_blank"' in " ".join(_anchors(svg, "/h"))


def test_an_implied_email_link_stays_a_page() -> None:
    chart = """    type: table
    query: q
    style:
      columns:
        mail:
          format: email
"""
    svg = _svg(_LINKS, chart)
    assert "data-dbt-link-open" not in " ".join(_anchors(svg, "mailto:"))


_NESTED = """title: Test
links:
  open: modal
queries:
  q:
    type: values
    rows:
      - {region: North, revenue: 10}
charts:
  c:
    type: bar
    query: q
    x: region
    y: revenue
    link: /d?region={{ x }}
rows:
  - title: Inner
%s    rows:
      - c
"""


def test_a_nested_board_takes_its_roots_default() -> None:
    anchors = _anchors(_svg_of(_NESTED % ""), "/d?region=")
    assert all('data-dbt-link-open="modal"' in a for a in anchors)


@pytest.mark.parametrize("authored", ["open: preview", "open: modal", "auto: true"])
def test_a_nested_board_that_authors_links_is_an_error(authored: str) -> None:
    with pytest.raises(_engine.CompileError) as raised:
        Run(
            _NESTED % f"    links:\n      {authored}\n",
            env=build_exec_env(FilesystemProject(Path.cwd())),
        )
    errors = refusal_diagnostics(raised.value)
    assert [error.code for error in errors] == ["ERR-LINKS-NESTED"]
    assert "move `links:` to the root board" in errors[0].message
