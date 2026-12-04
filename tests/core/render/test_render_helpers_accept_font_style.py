"""A spark_bar and a table render their text in the theme's font family."""

from __future__ import annotations

from .._engine_render import render_chart_svg


def test_spark_bar_renders_font_family() -> None:
    # x is the magnitude (numeric), y is the label — spark_bar inverts the
    # cartesian convention.
    svg = render_chart_svg(
        {"type": "spark_bar", "x": "count", "y": "label"},
        [{"label": "A", "count": 10}, {"label": "B", "count": 5}],
    )
    assert "font-family" in svg


def test_table_renders_end_to_end() -> None:
    svg = render_chart_svg(
        {"type": "table", "title": "Test"},
        [{"name": "Alice", "score": 95}, {"name": "Bob", "score": 82}],
    )
    assert "<svg" in svg
    assert "Alice" in svg
    assert "Bob" in svg
