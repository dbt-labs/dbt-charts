"""Tests for chart link (drill-through / variable update) interactivity.

link: supports both navigation URLs and variable-update query strings:
  link: "/detail?month={{ x }}"   # navigate to URL
  link: "?region={{ x }}"         # update variable via query string

The old `href:` field is rejected at compile time with a message directing
authors to use `link:` instead.
"""

import re

import pytest

from dbt_charts.core.engine.theme_chrome import theme_chrome
from dbt_charts.core.render.controls import controls_stylesheet

from ._chart_markup import chart_markup
from ._svg_render import render_board_to_svg
from .board._compile_board import compile_board

# The row-link band is one static class; it carries its theme link color as
# the --dbt-link custom property, which the host's hover rule reads.
_ROW_LINK_CLASS = r"dbt-table-row-link"


def _row_link_count(svg: str) -> int:
    return len(re.findall(rf'class="{_ROW_LINK_CLASS}"', svg))


def _row_link_index(svg: str) -> int:
    match = re.search(rf'class="{_ROW_LINK_CLASS}"', svg)
    assert match is not None, "no row-link rect found"
    return match.start()


# ---------------------------------------------------------------------------
# Board link resolution: chart/table links run through resolve_href
# ---------------------------------------------------------------------------


def test_kpi_link_board_resolver():
    """KPI link is run through board resolver at render time."""
    from dbt_charts.core.render.board_links import LinkContext, resolve_href

    ctx = LinkContext(root="/charts", current_board_slug="zendesk/overview")
    resolved = resolve_href("/zendesk/tickets/detail", ctx)

    assert resolved == "/charts/zendesk/tickets/detail"


def test_table_render_chart_root_link_is_row_scoped_column_link_wins() -> None:
    """A chart-root link renders as ONE row-scoped anchor per row, not per cell.

    Row-link UX contract:
    - a value row with a chart-root link emits exactly one row-band ``<a>``
      wrapping a ``dbt-table-row-link`` rect (the whole-row affordance)
    - a column with its own ``link`` still emits its own cell anchor
    - a plain column (no link of its own) is NOT wired to the chart-root link
      — no per-cell anchor, no link-colored text
    """

    # style.columns is styling-only — every query column renders regardless.
    # Only status gets a column-level link.
    yaml = """\
title: Tickets
queries:
  q1:
    type: values
    rows:
      - {ticket_id: "T1", status: "Open"}
      - {ticket_id: "T2", status: "Closed"}
charts:
  c1:
    type: table
    query: q1
    link: "/zendesk/ticket/{{ ticket_id }}"
    style:
      columns:
        ticket_id:
          label: "Ticket ID"
        status:
          link: "/zendesk/backlog/?status={{ status }}"
rows:
  - c1
"""
    svg = render_board_to_svg(yaml)

    # One row-band anchor per value row — not one anchor per non-linked cell.
    assert _row_link_count(svg) == 2
    assert 'href="/zendesk/ticket/T1"' in svg
    assert 'href="/zendesk/ticket/T2"' in svg
    # The nameless-rect anchor carries an aria-label (the row's first value) so
    # AT and keyboard focus announce something.
    assert 'aria-label="T1"' in svg
    # status keeps its own column-level cell link (rendered as a cell anchor).
    assert 'href="/zendesk/backlog/?status=Open"' in svg
    assert 'href="/zendesk/backlog/?status=Closed"' in svg
    # The row-link rect paints BEFORE the status cell anchor so the cell link
    # wins the click (SVG document order = z-order, later = on top).
    assert _row_link_index(svg) < svg.index('href="/zendesk/backlog/?status=Open"')
    # The plain ticket_id cell carries the inert-cell class; its stylesheet
    # rule is specificity-qualified (``.dbt-chart text.dbt-table-cell-inert``)
    # so it beats the board's ``.dbt-chart text { pointer-events: auto }`` and
    # the click/hover falls through to the row band. A bare presentation
    # attribute would lose that cascade, so assert the class + the rule, not an
    # attribute. The wired "Open" cell keeps events and is inked as a link.
    assert re.search(r'<text [^>]*class="dbt-table-cell-inert"[^>]*>T1</text>', svg)
    assert ".dbt-chart text.dbt-table-cell-inert" not in svg
    assert re.search(
        r"\.dbt-chart text\.dbt-table-cell-inert[^{]*\{[^}]*pointer-events:\s*none",
        controls_stylesheet(),
    )
    open_text = re.search(r"<text([^>]*)>[^<]*Open</text>", svg)
    assert open_text is not None
    assert "dbt-table-cell-inert" not in open_text.group(1)
    assert 'class="dbt-table-link-text"' in open_text.group(1)


def test_table_chart_root_link_does_not_ink_plain_cells() -> None:
    """Plain dimension columns under a chart-root link are text, not links.

    A table whose ONLY link is the chart-root link must not wrap any cell in a
    ``dbt-table-link`` anchor — the row band is the sole clickable affordance,
    so ``priority``/``status``-style dimensions stay plain text.
    """

    yaml = """\
title: Tickets
queries:
  q1:
    type: values
    rows:
      - {ticket_id: "T1", priority: "low", status: "new"}
      - {ticket_id: "T2", priority: "high", status: "open"}
charts:
  c1:
    type: table
    query: q1
    link: "/zendesk/ticket/{{ ticket_id }}"
rows:
  - c1
"""
    svg = render_board_to_svg(yaml)

    # Row band exists, one per value row.
    assert _row_link_count(svg) == 2
    # No per-cell link inking: no cell anchor, no inked link-text element.
    # (The static hover CSS references `.dbt-table-link-text`, so match the
    # class attribute a wired cell would carry, not the stylesheet rule.)
    assert '<g class="dbt-table-link"' not in svg
    assert 'class="dbt-table-link-text"' not in svg
    # Row-hover selection background CSS is present and distinct from link text.
    assert re.search(
        rf"\.dbt-table-row:hover \.{_ROW_LINK_CLASS}\b", controls_stylesheet()
    )
    assert (
        re.search(rf'class="{_ROW_LINK_CLASS}"[^>]*style="--dbt-link: ', svg)
        is not None
    )
    # Plain cell text carries the inert-cell class, and the stylesheet drops its
    # pointer events via a rule qualified to outrank the board's
    # ``.dbt-chart text { pointer-events: auto }`` — this is what lets a
    # click/hover on the value reach the row band in the composed page. (No
    # browser lane exists in this package; the real composed-page interaction
    # was verified manually against `dct serve`.)
    assert re.search(r'<text [^>]*class="dbt-table-cell-inert"', svg)
    assert re.search(
        r"\.dbt-chart text\.dbt-table-cell-inert[^{]*\{[^}]*pointer-events:\s*none",
        controls_stylesheet(),
    )


def test_table_row_link_skips_summary_and_total_rows() -> None:
    """Summary/total rows get no row-band link or hover affordance."""

    yaml = """\
title: Accounts
queries:
  q1:
    type: values
    rows:
      - {company: "Apex", id: 1, kind: "value"}
      - {company: "Bright", id: 2, kind: "value"}
      - {company: "Total", id: 0, kind: "total"}
charts:
  c1:
    type: table
    query: q1
    link: "/accounts/{{ id }}"
    style:
      row:
        role: kind
rows:
  - c1
"""
    svg = render_board_to_svg(yaml)

    # Two value rows get a row band; the total row does not.
    assert _row_link_count(svg) == 2
    assert 'href="/accounts/1"' in svg
    assert 'href="/accounts/2"' in svg
    assert 'href="/accounts/0"' not in svg


def test_table_row_link_skips_row_number_column() -> None:
    """The row-number gutter is excluded from the row-band link geometry.

    With the index gutter visible the band must start to the RIGHT of where it
    starts without the gutter — the row link never covers the row-number column.
    """

    def _render(row_numbers_visible: bool) -> str:
        yaml = f"""\
title: Accounts
queries:
  q1:
    type: values
    rows:
      - {{company: "Apex", id: 1}}
      - {{company: "Bright", id: 2}}
charts:
  c1:
    type: table
    query: q1
    link: "/accounts/{{{{ id }}}}"
    style:
      row_numbers:
        visible: {str(row_numbers_visible).lower()}
rows:
  - c1
"""
        return render_board_to_svg(yaml)

    def _band_x(svg: str) -> float:
        xs = re.findall(rf'<rect x="([0-9.]+)"[^>]*? class="{_ROW_LINK_CLASS}"', svg)
        assert len(xs) == 2, svg
        return float(xs[0])

    x_with_gutter = _band_x(_render(True))
    x_no_gutter = _band_x(_render(False))
    assert x_with_gutter > x_no_gutter


def test_table_render_no_link_produces_no_anchors() -> None:
    """Table chart without link: renders no <a> wrappers."""

    yaml = """\
title: Scores
queries:
  q1:
    type: values
    rows:
      - {name: "Alice", score: 95}
charts:
  c1:
    type: table
    query: q1
rows:
  - c1
"""
    svg = render_board_to_svg(yaml)

    assert "<a " not in chart_markup(svg, "c1")


def test_row_link_band_carries_its_link_color_as_a_property():
    """One class for every theme: the band carries its theme link color as
    `--dbt-link`, which the host's single `:hover` rule reads off the rect
    itself — so two tables with different link colors on one page cannot
    collide the way a class minted per color once had to prevent. Pinned on
    the emitted shape of one table."""

    yaml = """\
title: Tickets
queries:
  q1:
    type: values
    rows:
      - {ticket_id: "T1", status: "new"}
      - {ticket_id: "T2", status: "open"}
charts:
  c1:
    type: table
    query: q1
    link: "/zendesk/ticket/{{ ticket_id }}"
rows:
  - c1
"""
    svg = render_board_to_svg(yaml)

    bands = re.findall(
        rf'<rect [^>]*class="{_ROW_LINK_CLASS}" fill="transparent" style="--dbt-link: (#[0-9A-Fa-f]{{6}})"',
        svg,
    )
    assert bands, "no row-link band carrying --dbt-link"
    assert len(set(bands)) == 1, "one table, one link color"
    assert "var(--dbt-link)" in controls_stylesheet()


def test_table_links_use_body_color_medium_weight_and_hover_underline() -> None:
    """Linked table cells stay neutral at rest and reveal underline on interaction."""
    board = """\
title: Accounts
queries:
  q1:
    type: values
    rows:
      - {company: "Cyberdyne", bookings: 2787}
charts:
  c1:
    type: table
    query: q1
    style:
      columns:
        company:
          link: "/accounts/{{ company }}"
        bookings: {}
rows:
  - c1
"""

    svg = render_board_to_svg(board)
    css = controls_stylesheet()

    assert '<a href="/accounts/Cyberdyne">' in svg
    assert ".dbt-table-link:hover .dbt-table-link-text" in css
    assert "a:focus-visible .dbt-table-link-text" in css
    assert "text-decoration-thickness: 1px" in css
    assert "text-underline-offset: 1px" in css
    assert re.search(r"\.dbt-chart a text\s*\{\s*cursor: pointer;", css)
    assert ".dbt-table-link:hover" not in svg
    assert f'fill="{theme_chrome(None)["font_color"]}"' in svg
    assert 'font-weight="500"' in svg
    assert "dbt-table-link-text" in svg


_LINK_BOARD = """\
title: Test
queries:
  q1:
    type: values
    rows:
      - {month: "2024-01", revenue: 1000, status: open, id: 1}
variables:
  region_var:
    label: Region
    default: All
charts:
  c1:
%s
rows:
  - c1
"""


@pytest.mark.parametrize(
    "chart",
    [
        '    type: bar\n    query: q1\n    x: month\n    y: revenue\n    link: "/detail?month={{ x }}"',
        '    type: bar\n    query: q1\n    x: month\n    y: revenue\n    link: "?region_var={{ x }}"',
        '    type: table\n    query: q1\n    link: "/items/detail?id={{ id }}"',
        '    type: table\n    query: q1\n    link: "/items/detail?id={{ id }}"\n    style:\n      columns:\n        status:\n          link: "/items/backlog?status={{ status }}"',
    ],
    ids=[
        "chart template",
        "variable query string",
        "table root",
        "column overrides root",
    ],
)
def test_a_link_compiles_on_a_chart_a_table_and_a_table_column(chart: str) -> None:
    result = compile_board(_LINK_BOARD % chart)

    assert result.success, result.errors
    assert result.warnings == []
