"""Crowded, thinned and markerless value labels reach `RenderResult.warnings`."""

from __future__ import annotations

import pytest

from .._svg_render import render_board_svg_result

_CROWDED = [f"{{c: cat{i:02d}, v: 7.46761}}" for i in range(40)]
_SERIES = [
    f"{{c: c{i:02d}, s: s{s}, v: {10 + i + s}}}" for i in range(6) for s in range(2)
]

_CASES: dict[str, tuple[str, list[str]]] = {
    "WARN-VALUE-LABELS-CROWD-WIDTH": (
        "    type: line\n    x: c\n    y: v\n    style:\n      marks:\n        line:\n"
        "          labels:\n            visible: true\n            position: top",
        _CROWDED,
    ),
    "WARN-VALUE-LABELS-THINNED": (
        "    type: line\n    x: c\n    y: v\n    style:\n      marks:\n        line:\n"
        "          labels:\n            visible: true",
        _CROWDED,
    ),
    "WARN-VALUE-LABELS-NO-MARKERS": (
        "    type: line\n    x: c\n    y: v\n    color: s\n    style:\n      marks:\n"
        "        point:\n          size: 0\n        line:\n          labels:\n            visible: true",
        _SERIES,
    ),
}


@pytest.mark.parametrize("code", sorted(_CASES))
def test_a_value_label_warning_reaches_the_result(code: str) -> None:
    chart, rows = _CASES[code]
    board = "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
    board += "".join(f"      - {row}\n" for row in rows)
    board += f"charts:\n  c:\n    query: q\n{chart}\nrows:\n  - c\n"
    result = render_board_svg_result(board)
    assert not result.chart_errors
    assert code in {w.code for w in result.warnings}


def test_a_crowded_chart_beside_one_that_fails_to_resolve_warns_for_the_drawn_chart_only() -> (
    None
):
    labeled = _CASES["WARN-VALUE-LABELS-CROWD-WIDTH"][0]
    board = "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
    board += "".join(f"      - {row}\n" for row in _CROWDED)
    board += f"charts:\n  good:\n    query: q\n{labeled}\n"
    board += (
        f"  broken:\n    query: q\n{labeled.replace('y: v', 'y: no_such_column')}\n"
    )
    board += "rows:\n  - good\n  - broken\n"
    result = render_board_svg_result(board)
    assert result.chart_errors
    assert [
        w.chart for w in result.warnings if w.code == "WARN-VALUE-LABELS-CROWD-WIDTH"
    ] == ["good"]


def _board(code: str) -> str:
    chart, rows = _CASES[code]
    board = "title: T\nqueries:\n  q:\n    type: values\n    rows:\n"
    board += "".join(f"      - {row}\n" for row in rows)
    return board + f"charts:\n  c:\n    query: q\n{chart}\nrows:\n  - c\n"


@pytest.mark.parametrize(
    ("code", "field"),
    [
        ("WARN-VALUE-LABELS-CROWD-WIDTH", "v"),
        ("WARN-VALUE-LABELS-THINNED", None),
        ("WARN-VALUE-LABELS-NO-MARKERS", None),
    ],
)
def test_a_value_label_warning_anchors_on_the_labels_style_of_the_mark_that_paints_them(
    code: str, field: str | None
) -> None:
    (found,) = [
        w for w in render_board_svg_result(_board(code)).warnings if w.code == code
    ]
    assert (found.chart, found.path, found.field) == (
        "c",
        "charts.c.style.marks.line.labels",
        field,
    )


def test_a_layers_crowded_labels_anchor_under_the_layer_and_name_its_measure() -> None:
    layered = (
        _board("WARN-VALUE-LABELS-CROWD-WIDTH")
        .replace(
            "    type: line\n",
            "    type: line\n    layers:\n      - type: line\n        y: v\n"
            "        style:\n          marks:\n            line:\n              labels:\n"
            "                visible: true\n                position: top\n",
            1,
        )
        .replace(
            "      marks:\n        line:\n          labels:\n            visible: true\n            position: top",
            "      marks:\n        line:\n          labels:\n            visible: false",
            1,
        )
    )
    found = [
        w
        for w in render_board_svg_result(layered).warnings
        if w.code == "WARN-VALUE-LABELS-CROWD-WIDTH"
    ]
    assert [(w.path, w.field) for w in found] == [
        ("charts.c.layers.0.style.marks.line.labels", "v")
    ]


def test_a_thinned_point_map_and_a_thinned_scatter_both_warn_with_their_anchors() -> (
    None
):
    """A point map names its largest points by `style.named`; when they crowd, the warning anchors there.
    One chart's anchor never costs another chart its warning."""
    points = "".join(
        f"      - {{lat: {40 + (i % 10) * 0.05}, lng: {-100 + (i // 10) * 0.05}, size: {123456789 + i}}}\n"
        for i in range(100)
    )
    scatter = "".join(
        f"      - {{x: {i % 3}.5, y: {i % 3}.5, v: {i}.25}}\n" for i in range(40)
    )
    board = (
        "title: T\nqueries:\n  pts:\n    type: values\n    rows:\n"
        f"{points}  dots:\n    type: values\n    rows:\n{scatter}"
        "charts:\n  map:\n    query: pts\n    type: point_map\n    latitude: lat\n"
        "    longitude: lng\n    size: size\n    projection: mercator\n"
        "    style:\n      named: 100\n"
        "  dots:\n    query: dots\n    type: scatter\n    x: x\n    y: y\n"
        "    style:\n      marks:\n        point:\n          labels:\n            visible: true\n"
        "rows:\n  - map\n  - dots\n"
    )
    result = render_board_svg_result(board)
    assert not result.chart_errors
    found = {
        w.chart: (w.path, w.field)
        for w in result.warnings
        if w.code == "WARN-VALUE-LABELS-THINNED"
    }
    assert found == {
        "map": ("charts.map.style.named", None),
        "dots": ("charts.dots.style.marks.point.labels", None),
    }


def test_a_detector_that_raises_is_reported_as_an_internal_error_not_dropped(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    from dbt_charts.core.render.warnings import value_labels_thinned

    def explode(ctx: object) -> list[object]:
        raise RuntimeError("boom")

    monkeypatch.setattr(value_labels_thinned, "detect", explode)
    result = render_board_svg_result(_board("WARN-VALUE-LABELS-CROWD-WIDTH"))
    (internal,) = [w for w in result.warnings if w.code == "ERR-INTERNAL"]
    assert "value_labels_thinned" in internal.message
    assert "RuntimeError: boom" in internal.message
    assert "WARN-VALUE-LABELS-CROWD-WIDTH" in {w.code for w in result.warnings}
