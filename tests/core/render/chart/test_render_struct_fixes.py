"""Structural fix: a vconcat (top_rail) horizontal bar with endpoint labels renders at
slot width."""

from __future__ import annotations

import re

from ..._engine_render import render_chart_svg


def test_horizontal_stacked_bar_endpoint_labels_renders_at_slot_width() -> None:
    """Horizontal stacked bar with endpoint_labels must fill the allocated slot width."""
    slot_width = 800.0
    data = [
        {"product": "Widget A", "revenue": 60000, "category": "Electronics"},
        {"product": "Widget A", "revenue": 15000, "category": "Tools"},
        {"product": "Widget B", "revenue": 45000, "category": "Electronics"},
        {"product": "Widget B", "revenue": 30000, "category": "Tools"},
        {"product": "Widget C", "revenue": 20000, "category": "Electronics"},
        {"product": "Widget C", "revenue": 50000, "category": "Tools"},
    ]
    svg = render_chart_svg(
        {
            "type": "bar",
            "x": "product",
            "y": "revenue",
            "color": "category",
            "style": {
                "orientation": "horizontal",
                "stack": "zero",
                "key": {"type": "direct"},
            },
        },
        data,
        width=slot_width,
    )

    m = re.search(r'<svg[^>]*\bwidth="([0-9.]+)"', svg)
    assert m, "SVG has no width attribute on root <svg>"
    rendered_width = float(m.group(1))
    # Allow ≤5px tolerance for sub-pixel rounding
    assert rendered_width <= slot_width + 5, (
        f"SVG width {rendered_width}px exceeds slot {slot_width}px by more than 5px — "
        "vconcat spec is overflowing the slot"
    )
    assert rendered_width >= slot_width * 0.85, (
        f"SVG width {rendered_width}px is only {rendered_width / slot_width:.0%} of "
        f"slot {slot_width}px"
    )
