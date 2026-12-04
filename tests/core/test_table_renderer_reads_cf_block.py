"""Table renderer reads conditional formatting from ``style.columns.<col>.conditional``.

A column's rule list is the single authored path for threshold rules on tables.
The renderer reads it off the resolved column directly.
"""

from __future__ import annotations

from ._engine_render import render_chart_svg


def test_table_renders_background_from_conditional_formatting_block() -> None:
    """A matching rule in the chart-level block paints the cell background."""
    data = [{"region": "North", "arr": 1_500_000}, {"region": "South", "arr": 500_000}]
    svg = render_chart_svg(
        {
            "type": "table",
            "style": {
                "columns": {
                    "arr": {"conditional": [{"gt": 1_000_000, "background": "#166534"}]}
                }
            },
        },
        data,
        width=500,
    )

    assert "#166534" in svg


def test_table_renders_font_color_and_weight_from_block() -> None:
    """``font.color`` and ``font.weight`` in a block rule show up in SVG."""
    data = [{"status": "Critical"}, {"status": "OK"}]
    svg = render_chart_svg(
        {
            "type": "table",
            "style": {
                "columns": {
                    "status": {
                        "conditional": [
                            {
                                "eq": "Critical",
                                "font": {"color": "#991b1b", "weight": "bold"},
                            }
                        ]
                    }
                }
            },
        },
        data,
        width=500,
    )

    assert "#991b1b" in svg
    assert 'font-weight="bold"' in svg


def test_table_renders_multiple_columns_independently() -> None:
    """Each column's rule-set evaluates independently at render time."""
    data = [
        {"arr": -100, "status": "OK"},
        {"arr": 200, "status": "Critical"},
    ]
    svg = render_chart_svg(
        {
            "type": "table",
            "style": {
                "columns": {
                    "arr": {"conditional": [{"lt": 0, "background": "#fee2e2"}]},
                    "status": {
                        "conditional": [{"eq": "Critical", "background": "#fecaca"}]
                    },
                }
            },
        },
        data,
        width=600,
    )

    assert "#fee2e2" in svg
    assert "#fecaca" in svg
