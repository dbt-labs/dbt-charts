"""Regression: attached-table column widths must reserve the table renderer's actual
cell padding, or a column ends up ~1px too narrow and wraps an atomic label like
"CONMEBOL" or "41%" that would otherwise fit."""

from __future__ import annotations

from ._engine_render import render_chart_svg


def test_rendered_attached_table_does_not_wrap_atomic_labels() -> None:
    """End-to-end regression for the reported bug: a donut small enough to
    force the attached table (tiny tier, width < 360) must not wrap "41%"
    into "41"/"%" or "CONMEBOL" into "CONMEBO"/"L".

    Wrapped cells render their lines as sibling ``<tspan>`` elements inside
    one ``<text>``, which breaks the literal label string
    across markup. An intact, unwrapped label survives as a contiguous
    substring; a wrapped one does not. Slices the SVG to the table region
    (starting at the first swatch ``rx="3"`` rect, which the donut's own
    arc marks never emit) so a "CONMEBOL"/"41%" match in the donut's own
    aria-label text doesn't mask a real wrap in the table cells.
    """
    data = [
        {"series": "CONMEBOL", "value": 41},
        {"series": "UEFA", "value": 59},
    ]
    svg = render_chart_svg(
        {"type": "pie", "theta": "value", "color": "series"}, data, width=300
    )

    table_region = svg[svg.index('rx="3"') :]
    assert "CONMEBOL" in table_region, (
        "Expected the intact 'CONMEBOL' label in the rendered attached "
        "table — a wrapped cell would split it across <tspan> elements. "
        f"Table region: {table_region[:500]!r}"
    )
    assert "41%" in table_region, (
        "Expected the intact '41%' share label in the rendered attached "
        "table — a wrapped cell would split it across <tspan> elements. "
        f"Table region: {table_region[:500]!r}"
    )
