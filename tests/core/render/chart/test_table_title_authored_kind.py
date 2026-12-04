"""A table's title/subtitle text runs carry the same ``data-authored-kind``
leaf marker a bar chart's title does, so the canvas's inline-edit overlay can resolve them —
before this fix a table's title only selected the chart (the block), never
opened the leaf editor, unlike a bar chart's title.
"""

from __future__ import annotations

import re

from ..._engine_render import render_chart_svg

_ROWS = [{"revenue": 128_000}]


def _render(*, title: str = "", subtitle: str = "") -> str:
    chart: dict[str, str] = {"type": "table"}
    if title:
        chart["title"] = title
    if subtitle:
        chart["subtitle"] = subtitle
    return render_chart_svg(chart, _ROWS, width=400.0)


def test_table_title_carries_authored_kind() -> None:
    svg = _render(title="Revenue")
    assert 'data-authored-kind="title"' in svg


def test_table_subtitle_carries_authored_kind() -> None:
    svg = _render(title="Revenue", subtitle="last 30 days")
    assert 'data-authored-kind="subtitle"' in svg


def test_table_without_title_has_no_title_leaf() -> None:
    svg = _render()
    assert 'data-authored-kind="title"' not in svg
    assert 'data-authored-kind="subtitle"' not in svg


def test_table_subtitle_without_a_title_is_drawn() -> None:
    svg = _render(subtitle="last 30 days")
    drawn = re.findall(r"<(?:text|tspan)\b[^>]*>last 30 days</", svg)
    assert drawn, svg
    assert 'data-authored-kind="subtitle"' in svg


def test_bar_subtitle_without_a_title_is_drawn() -> None:
    rows = [{"stage": "a", "revenue": 3}, {"stage": "b", "revenue": 5}]
    svg = render_chart_svg(
        {"type": "bar", "x": "stage", "y": "revenue", "subtitle": "last 30 days"},
        rows,
        width=400.0,
    )
    assert re.search(r"<text\b[^>]*>last 30 days</text>", svg), svg
    assert 'data-authored-kind="subtitle"' in svg
