"""Cartesian render-time warnings the engine raises reach `RenderResult.warnings` from a real board."""

from __future__ import annotations

from typing import Any

from .test_engine import _warnings

_RAIL_LINE = {
    "type": "line",
    "query": "q",
    "x": "month",
    "y": "revenue",
    "color": "region",
}


def _rail_rows(ends: tuple[int, int, int]) -> list[dict[str, Any]]:
    return [
        {"month": month, "region": region, "revenue": value}
        for month in ("Jan", "Feb")
        for region, value in zip(("EMEA", "AMER", "APAC"), ends, strict=True)
    ]


def test_rail_label_truncation_reaches_the_result() -> None:
    name = (
        "Accessories - Average order value across every region, channel "
        "and fiscal quarter reported"
    )
    rows = [
        {"month": m, "region": r, "revenue": v}
        for m in ("Jan", "Feb")
        for r, v in (("EMEA", 5), (name, 7))
    ]
    warning = _warnings(_RAIL_LINE, rows, width=600, height=320)[
        "WARN-SERIES-LABEL-TRUNCATED"
    ]
    assert "'color'" in warning.message
    assert name in warning.message
    assert "color" in warning.fix


def test_rail_on_one_value_reaches_the_result_as_tied() -> None:
    chart = {**_RAIL_LINE, "style": {"key": {"direct": {"position": "end"}}}}
    warnings = _warnings(chart, _rail_rows((50, 50, 50)), width=600, height=320)
    assert "all 3 series end on the same value" in (
        warnings["WARN-ENDPOINT-LABEL-RAIL-TIED"].message
    )


def test_scatter_category_labels_no_tilt_fits_reach_the_result() -> None:
    rows = [{"segment": f"Segment {i:02}", "revenue": i * 10} for i in range(80)]
    scatter = {"type": "scatter", "query": "q", "x": "segment", "y": "revenue"}
    warning = _warnings(scatter, rows, width=600, height=320)[
        "WARN-AXIS-LABEL-COLLISION"
    ]
    assert "'segment'" in warning.message
    assert "80 tick labels" in warning.message


def test_line_temporal_labels_no_tilt_fits_reach_the_result() -> None:
    rows = [
        {"month": f"{2015 + i // 12}-{i % 12 + 1:02}-01", "revenue": i}
        for i in range(80)
    ]
    line = {
        "type": "line",
        "query": "q",
        "x": "month",
        "y": "revenue",
        "style": {"axis_x": {"labels": {"overlap": {"skip": False, "tilt": True}}}},
    }
    warning = _warnings(line, rows, width=600, height=320)["WARN-AXIS-LABEL-COLLISION"]
    assert "'month'" in warning.message
    assert "80 tick labels" in warning.message


_STRIP_ROWS = [
    {"product": f"Product {i:02}", "revenue": 1_234_567 + i, "units": 12_345 + i}
    for i in range(12)
]


def test_support_table_cells_wider_than_their_band_reach_the_result() -> None:
    chart = {
        "type": "bar",
        "query": "q",
        "x": "product",
        "y": "revenue",
        "support_table": [
            {"source": "revenue", "format": "currency_whole", "label": "Revenue"},
            {"source": "units", "format": ",d", "label": "Units"},
        ],
        "style": {"orientation": "vertical"},
    }
    warning = _warnings(chart, _STRIP_ROWS, width=300, height=400)[
        "WARN-SUPPORT-TABLE-CELL-OVERFLOW"
    ]
    assert "px needed" in warning.message
