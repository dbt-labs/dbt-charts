"""Table rendering reads from TableChartStyle directly."""

from __future__ import annotations

import re

from ._engine_render import render_chart_result, render_chart_svg


def _rule_ys(svg: str) -> list[float]:
    return [
        float(m.group(1))
        for m in re.finditer(r'<rect [^>]*y="([\d.]+)"[^>]*height="1(?:\.0)?"', svg)
    ]


def test_render_table_svg_uses_compiled_table_style_font_size():
    """The board's charts.table.font.size reaches the drawn cell text."""
    svg = render_chart_svg(
        {"type": "table"},
        [{"Col": "Value"}],
        width=400,
        style={"charts": {"table": {"font": {"size": 16}}}},
    )
    assert 'font-size="16"' in svg


def test_render_table_svg_uses_compiled_table_header_height():
    """The board's charts.table.header.height moves the header rule down."""
    table = {"type": "table"}
    data = [{"Col": "Value"}]
    default = _rule_ys(render_chart_svg(table, data, width=400))
    tall = _rule_ys(
        render_chart_svg(
            table,
            data,
            width=400,
            style={"charts": {"table": {"header": {"height": 99}}}},
        )
    )

    moved_from = set(default) - set(tall)
    moved_to = set(tall) - set(default)
    assert moved_from and moved_to, f"header rule did not move: {default} vs {tall}"
    assert min(moved_to) - min(moved_from) > 40


def test_render_table_svg_uses_compiled_row_stripe_color():
    """The board's charts.table.row.stripe.color reaches the drawn stripes."""
    svg = render_chart_svg(
        {"type": "table"},
        [{"Col": f"Row {i}"} for i in range(4)],
        width=400,
        style={"charts": {"table": {"row": {"stripe": {"color": "#abcdef"}}}}},
    )
    assert "#abcdef" in svg


_SWATCH_COLUMNS = {"columns": {"swatch": {"swatch": True}, "name": {}}}


def test_render_table_swatch_column_emits_rect():
    """A column configured with ``swatch: true`` renders cells as a small
    rounded SVG rect filled with the cell value (a CSS color string).

    The cell does NOT emit a ``<text>`` for the swatch column — the swatch
    rect IS the cell content. Sibling columns still render as text.
    """
    svg = render_chart_svg(
        {"type": "table", "style": _SWATCH_COLUMNS},
        [
            {"swatch": "#3164a3", "name": "Enterprise"},
            {"swatch": "#779bc9", "name": "Mid-Market"},
        ],
        width=400,
    )
    # Two swatches emitted with the row colors.
    assert 'fill="#3164a3"' in svg, (
        "swatch rect for first row missing fill='#3164a3': " + svg[:500]
    )
    assert 'fill="#779bc9"' in svg, "swatch rect for second row missing fill"
    # Locate the <rect> for the first swatch and verify rx > 0 (rounded corners).
    swatch_rect_match = re.search(
        r'<rect\b[^>]*\bfill="#3164a3"[^>]*/>', svg
    ) or re.search(r'<rect\b(?=[^>]*\brx=)(?=[^>]*\bfill="#3164a3")[^>]*/>', svg)
    assert swatch_rect_match, "expected to find swatch rect with fill=#3164a3"
    rx_match = re.search(r'\brx="([\d.]+)"', swatch_rect_match.group(0))
    assert rx_match, f"swatch rect missing rx attribute: {swatch_rect_match.group(0)}"
    assert float(rx_match.group(1)) > 0, (
        f"swatch rx must be > 0 for visible rounded corners; got {rx_match.group(1)}"
    )
    # The swatch column must NOT emit the color string as text content.
    assert ">#3164a3<" not in svg, "swatch column must not render the hex as text"


def test_swatch_column_non_color_value_is_a_chart_error():
    """A swatch column whose cell is not a CSS color fails the chart rather than
    rendering as text.

    No swatch color → no swatch. The author either pointed swatch: true at
    the wrong column or the data carries the wrong content; both are
    misconfigs worth surfacing loud.
    """
    # First row swatch is a valid color; second row swatch is the row label
    # by mistake — author wired swatch: true to the wrong column.
    result = render_chart_result(
        {"type": "table", "style": _SWATCH_COLUMNS},
        [
            {"swatch": "#3164a3", "name": "Enterprise"},
            {"swatch": "Mid-Market", "name": "Mid-Market"},
        ],
        width=400,
    )

    (error,) = result.chart_errors
    assert "swatch" in error.message.lower(), f"error must mention swatch: {error}"
    assert "Mid-Market" in error.message, f"error must surface the bad value: {error}"


def test_render_table_header_invisible_suppresses_header():
    """``style.header.visible: false`` removes the header row entirely.

    The column labels do NOT appear in the SVG and the header rule above
    the first data row is also suppressed. Useful for series-keyed tables
    (e.g. donut-attached tables) where column meanings are obvious from
    context and a header row reads as noise.
    """
    svg = render_chart_svg(
        {
            "type": "table",
            "style": {
                "header": {"visible": False},
                "columns": {"name": {"label": "Series"}, "value": {"label": "Value"}},
            },
        },
        [
            {"name": "Annual", "value": "$25,200"},
            {"name": "Monthly", "value": "$3,615"},
        ],
        width=400,
    )
    # Header labels must not appear as text.
    assert ">Series<" not in svg, "header label 'Series' should be suppressed"
    assert ">Value<" not in svg, "header label 'Value' should be suppressed"
    # Data rows still render.
    assert ">Annual<" in svg
    assert ">Monthly<" in svg
