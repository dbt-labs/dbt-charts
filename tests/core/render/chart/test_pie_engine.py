"""Pie renders in the Rust engine: routing and the paint contracts it keeps."""

from __future__ import annotations

import re

import pytest

from ..._engine_render import render_chart_svg
from ..test_engine import _warnings

_ROWS = [{"cat": "A", "v": 30}, {"cat": "B", "v": 70}]
_ARC_RADIUS = re.compile(r"A([\d.]+),\1,")


def _wedges(svg: str) -> list[str]:
    return re.findall(
        r'<path d="([^"]+)" fill="[^"]+"[^>]*aria-roledescription="arc mark"', svg
    )


def _wedge_fills(svg: str) -> list[str]:
    return re.findall(
        r'<path d="[^"]+" fill="([^"]+)"[^>]*aria-roledescription="arc mark"', svg
    )


def test_donut_hole_is_inner_radius_of_the_wheel() -> None:
    """The hole radius is `inner_radius` of the outer radius, the same law
    WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS measures the hole with."""
    chart = {"type": "donut", "theta": "v", "style": {"inner_radius": 0.6}}
    wedges = _wedges(render_chart_svg(chart, _ROWS, width=400))
    assert len(wedges) == len(_ROWS)
    for wedge in wedges:
        radii = sorted({float(r) for r in _ARC_RADIUS.findall(wedge)}, reverse=True)
        outer, inner = radii[0], radii[1]
        assert inner / outer == pytest.approx(0.6, abs=1e-3), wedge


def test_solid_pie_wedges_reach_the_center() -> None:
    svg = render_chart_svg({"type": "pie", "theta": "v"}, _ROWS, width=400)
    wedges = _wedges(svg)
    assert len(wedges) == 2
    assert all(w.endswith("L0,0Z") for w in wedges), wedges


def test_no_color_pie_fills_one_color_and_inks_labels_apart_from_it() -> None:
    svg = render_chart_svg({"type": "pie", "theta": "v"}, _ROWS, width=400)
    [fill] = set(_wedge_fills(svg))
    label_fills = re.findall(
        r'<text [^>]*fill="([^"]+)"[^>]*aria-roledescription="text mark"', svg
    )
    assert label_fills
    assert fill not in label_fills


def test_total_value_font_style_reaches_the_total_text() -> None:
    chart = {
        "type": "donut",
        "theta": "v",
        "total": {"visible": True},
        "style": {"total": {"value": {"font": {"style": "italic"}}}},
    }
    svg = render_chart_svg(chart, _ROWS, width=400)
    assert re.search(r'<text [^>]*font-style="italic"[^>]*>100</text>', svg), svg


def test_slice_label_font_style_reaches_the_label_text() -> None:
    chart = {
        "type": "pie",
        "theta": "v",
        "style": {"marks": {"slice": {"labels": {"font": {"style": "italic"}}}}},
    }
    svg = render_chart_svg(chart, _ROWS, width=400)
    labels = re.findall(r'<text [^>]*aria-roledescription="text mark"', svg)
    assert labels
    assert all('font-style="italic"' in label for label in labels), labels


def test_a_cut_title_warns_of_a_chart_title_truncation() -> None:
    # The default wrap-two overflow cuts a third line.
    title = "A pie chart title far too long to fit inside this narrow card " * 3
    chart = {
        "type": "pie",
        "query": "q",
        "theta": "v",
        "title": title,
        "style": {"title": {"font": {"case": "upper"}}},
    }
    warning = _warnings(chart, _ROWS, width=200)["WARN-CHART-TITLE-TRUNCATED"]
    assert warning.path == "charts.c1.title"
    assert "'title'" in warning.message
    # Reported as painted: with the title's case applied.
    assert repr(title.upper()) in warning.message
