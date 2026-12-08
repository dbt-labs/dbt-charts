"""End-to-end: the warnings the engine measures reach `RenderResult.warnings`
from a real chart, so deleting an emitting branch fails a test."""

from __future__ import annotations

import re
from itertools import combinations

import pytest

from dbt_charts.core.diagnostics import Diagnostic

from .._svg_render import render_board_svg_result


def _warnings(chart: str, rows: list[str]) -> list[Diagnostic]:
    board = "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
    board += "".join(f"      - {row}\n" for row in rows)
    board += f"charts:\n  c:\n    query: q\n{chart}\nrows:\n  - c\n"
    result = render_board_svg_result(board)
    assert not result.chart_errors
    return list(result.warnings)


def _warning_codes(chart: str, rows: list[str]) -> list[str]:
    return [w.code for w in _warnings(chart, rows)]


BAR_RE = re.compile(r"<(rect|path)\b[^>]*data-dct-role=\"bar\"[^>]*>")


def _overlapping_bars(chart: str, rows: list[str]) -> int:
    """How many pairs of painted bars share horizontal pixels. Each bar also has an
    invisible (`opacity="0"`) hover twin, which is not painted and not counted."""
    board = "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
    board += "".join(f"      - {row}\n" for row in rows)
    board += f"charts:\n  c:\n    query: q\n{chart}\nrows:\n  - c\n"
    svg = render_board_svg_result(board).output
    assert isinstance(svg, str)
    spans: list[tuple[float, float]] = []
    for match in BAR_RE.finditer(svg):
        tag = match.group(0)
        if 'opacity="0"' in tag:
            continue
        if match.group(1) == "rect":
            left = float(re.search(r'\bx="([-\d.]+)"', tag).group(1))
            width = float(re.search(r'\bwidth="([-\d.]+)"', tag).group(1))
            spans.append((left, left + width))
        else:
            d = re.search(r'\bd="([^"]+)"', tag).group(1)
            xs = [float(x) for x in re.findall(r"[ML]([-\d.]+),", d)]
            spans.append((min(xs), max(xs)))
    assert len(spans) == len(rows)
    return sum(
        min(a[1], b[1]) - max(a[0], b[0]) > 0.5 for a, b in combinations(spans, 2)
    )


def test_grouped_bars_on_a_continuous_time_axis_warn_that_the_series_coincide() -> None:
    rows = [
        f"{{d: '2020-{1 + i // 3:02}-{1 + (i * 7) % 27:02}', s: s{s}, v: {i + s}}}"
        for i in range(36)
        for s in range(2)
    ]
    chart = (
        "    type: bar\n    x: d\n    y: v\n    color: s\n    style:\n      stack: none"
    )
    assert "WARN-BAR-GROUPED-SERIES-COINCIDE" in _warning_codes(chart, rows)
    assert _overlapping_bars(chart, rows) > 0


def test_grouped_bars_on_a_numeric_x_dodge_and_stay_quiet() -> None:
    rows = [f"{{x: {x}, s: s{s}, v: {x + s}}}" for x in range(12) for s in range(3)]
    chart = (
        "    type: bar\n    x: x\n    y: v\n    color: s\n    style:\n      stack: none"
    )
    assert "WARN-BAR-GROUPED-SERIES-COINCIDE" not in _warning_codes(chart, rows)
    assert _overlapping_bars(chart, rows) == 0


def test_a_cut_chart_title_is_reported_once_per_chart() -> None:
    rows = [f"{{x: {x}, v: {x}}}" for x in range(6)]
    chart = (
        "    type: scatter\n    x: x\n    y: v\n    width: 200\n"
        "    title: A very long chart title that cannot fit a 200px card at all"
    )
    codes = _warning_codes(chart, rows)
    assert codes.count("WARN-CHART-TITLE-TRUNCATED") == 1
    assert "WARN-CHART-TITLE-TRUNCATED" in codes


def test_bars_wider_than_their_numeric_x_step_warn_about_the_band_width() -> None:
    rows = [f"{{x: {x}.{d}, v: {x}}}" for x in range(3) for d in range(5)]
    chart = (
        "    type: bar\n    x: x\n    y: v\n"
        "    style:\n      marks:\n        bar:\n          size: 40"
    )
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" in _warning_codes(chart, rows)


@pytest.mark.parametrize("family", ["line", "area"])
def test_crowded_value_labels_warn_on_line_and_area(family: str) -> None:
    rows = [f"{{c: cat{i:02d}, v: 7.46761}}" for i in range(40)]
    chart = (
        f"    type: {family}\n    x: c\n    y: v\n"
        "    style:\n      marks:\n        line:\n          labels:\n"
        "            visible: true\n            position: top"
    )
    assert "WARN-VALUE-LABELS-CROWD-WIDTH" in _warning_codes(chart, rows)


def test_asked_for_labels_with_no_room_are_left_out_and_the_crowd_warning_steps_aside() -> (
    None
):
    rows = [f"{{c: cat{i:02d}, v: 7.46761}}" for i in range(40)]
    chart = (
        "    type: line\n    x: c\n    y: v\n"
        "    style:\n      marks:\n        line:\n          labels:\n            visible: true"
    )
    codes = _warning_codes(chart, rows)
    assert "WARN-VALUE-LABELS-LEFT-OUT" in codes
    assert "WARN-VALUE-LABELS-CROWD-WIDTH" not in codes


def test_a_markerless_line_with_several_labeled_series_warns_to_show_points() -> None:
    rows = [
        f"{{c: c{i:02d}, s: s{s}, v: {10 + i + s}}}" for i in range(6) for s in range(2)
    ]
    chart = (
        "    type: line\n    x: c\n    y: v\n    color: s\n    style:\n      marks:\n"
        "        point:\n          size: 0\n        line:\n          labels:\n            visible: true"
    )
    assert "WARN-VALUE-LABELS-NO-MARKERS" in _warning_codes(chart, rows)


def test_a_markerless_area_with_several_labeled_series_warns_to_show_points() -> None:
    rows = [
        f"{{c: c{i:02d}, s: s{s}, v: {10 + i + s}}}" for i in range(6) for s in range(2)
    ]
    chart = (
        "    type: area\n    x: c\n    y: v\n    color: s\n    style:\n      marks:\n"
        "        line:\n          labels:\n            visible: true"
    )
    assert "WARN-VALUE-LABELS-NO-MARKERS" in _warning_codes(chart, rows)


def test_a_line_layers_colliding_labels_warn_at_the_layer() -> None:
    rows = [f"{{m: c{m:02d}, v: 3, w: 165000}}" for m in range(30)]
    chart = (
        "    type: bar\n    x: m\n    y: v\n    layers:\n"
        "      - type: line\n        y: w\n        style:\n          marks:\n"
        "            line:\n              labels:\n                visible: true\n"
        "                format: ',.0f'"
    )
    crowded = [
        w for w in _warnings(chart, rows) if w.code == "WARN-VALUE-LABELS-CROWD-WIDTH"
    ]
    assert [(w.path, w.field) for w in crowded] == [
        ("charts.c.layers.0.style.marks.line.labels", "w")
    ]


@pytest.mark.parametrize(
    "layout",
    ["  - cols: [c, d, d, d]\n  - c\n", "  - c\n  - cols: [c, d, d, d]\n"],
    ids=["narrow-then-wide", "wide-then-narrow"],
)
def test_a_chart_placed_twice_is_judged_at_its_narrowest_placement(
    layout: str,
) -> None:
    rows = "".join(
        f"      - {{x: {x}.{d}, v: {x}}}\n" for x in range(3) for d in range(5)
    )
    board = (
        "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
        + rows
        + "charts:\n  c:\n    query: q\n    type: bar\n    x: x\n    y: v\n"
        "    style:\n      marks:\n        bar:\n          size: 40\n"
        "  d:\n    query: q\n    type: bar\n    x: x\n    y: v\n"
        "rows:\n" + layout
    )
    codes = [w.code for w in render_board_svg_result(board).warnings]
    assert "WARN-BAR-BAND-WIDTH-TOO-NARROW" in codes


def _narrow_patterned_bar(color: str) -> tuple[str, list[str]]:
    rows = [f"{{x: {x}, s: s{s}, v: {x + s}}}" for x in range(30) for s in range(3)]
    chart = (
        "    type: bar\n    x: x\n    y: v\n    pattern: s\n"
        f"{color}    width: 300\n    style:\n      stack: none"
    )
    return chart, rows


def test_a_colored_patterned_bar_too_narrow_for_its_tile_warns() -> None:
    chart, rows = _narrow_patterned_bar("    color: s\n")
    assert "WARN-PATTERN-FALLBACK-FLAT" in _warning_codes(chart, rows)


def test_a_single_color_patterned_bar_too_narrow_for_its_tile_is_an_error() -> None:
    chart, rows = _narrow_patterned_bar("")
    board = "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
    board += "".join(f"      - {row}\n" for row in rows)
    board += f"charts:\n  c:\n    query: q\n{chart}\nrows:\n  - c\n"
    result = render_board_svg_result(board)
    assert [e.code for e in result.chart_errors] == ["ERR-PATTERN-FALLBACK-FLAT"]


def test_a_scatter_that_leaves_labels_out_warns_on_its_point_labels() -> None:
    rows = [f"{{x: {i % 3}, y: {i % 3}, v: {1000000 + i}}}" for i in range(40)]
    chart = (
        "    type: scatter\n    x: x\n    y: y\n    style:\n      marks:\n"
        "        point:\n          labels:\n            visible: true"
    )
    (left_out,) = [
        w for w in _warnings(chart, rows) if w.code == "WARN-VALUE-LABELS-LEFT-OUT"
    ]
    assert left_out.path == "charts.c.style.marks.point.labels"


def test_an_overlay_legend_over_a_line_warns_and_the_chart_still_renders() -> None:
    levels = {
        "Enterprise": [120, 100, 90, 80],
        "Mid": [54, 62, 71, 79],
        "SMB": [31, 38, 44, 40],
    }
    rows = [
        f"{{month: m{month}, segment: {segment}, sessions: {values[month]}}}"
        for segment, values in levels.items()
        for month in range(4)
    ]
    chart = (
        "    type: line\n    x: month\n    y: sessions\n    color: segment\n"
        "    style:\n      endpoint_labels:\n        visible: false\n"
        "      legend:\n        position:\n          edge: top\n"
        "          align: start\n          overlay: true\n"
        "        title:\n          visible: true"
    )
    assert "WARN-LEGEND-OVERLAY-COVERS-MARKS" in _warning_codes(chart, rows)
