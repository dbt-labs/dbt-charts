"""End-to-end: the label and title warnings this branch moved from Python policy into the engine
(axis label collision, axis / chart / series / spark / KPI / callout text truncation, KPI align overflow)
surface from render() on both routes exactly as main's Python detectors gave them, with `fields`."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODES = {
    "axis_label_collision": "WARN-AXIS-LABEL-COLLISION",
    "axis_title_truncated": "WARN-AXIS-TITLE-TRUNCATED",
    "chart_title_truncated": "WARN-CHART-TITLE-TRUNCATED",
    "series_label_truncated": "WARN-SERIES-LABEL-TRUNCATED",
    "spark_label_truncated": "WARN-SPARK-LABEL-TRUNCATED",
    "callout_text_truncated": "WARN-CALLOUT-TEXT-TRUNCATED",
    "kpi_label_truncated": "WARN-KPI-LABEL-TRUNCATED",
    "kpi_support_truncated": "WARN-KPI-SUPPORT-TRUNCATED",
    "kpi_align_overflow": "WARN-KPI-ALIGN-OVERFLOW",
}


def _board(chart: dict[str, Any], width: int, **more: Any) -> dict[str, Any]:
    return {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {
            "c": chart if chart["type"] == "callout" else {"query": "q", **chart}
        },
        "rows": ["c"],
        "width": width,
        **more,
    }


def _segments(n: int) -> list[dict[str, Any]]:
    return [{"segment": f"Segment {i:02}", "revenue": i * 10} for i in range(n)]


_COLLISION: dict[str, Case] = {
    "a scatter over 80 segments": (
        _board({"type": "scatter", "x": "segment", "y": "revenue"}, 600),
        _segments(80),
    ),
    "a scatter over 10 segments": (
        _board({"type": "scatter", "x": "segment", "y": "revenue"}, 600),
        _segments(10),
    ),
    "a scatter over 80 segments on a wide board": (
        _board({"type": "scatter", "x": "segment", "y": "revenue"}, 3000),
        _segments(80),
    ),
    "a line over 80 segments": (
        _board({"type": "line", "x": "segment", "y": "revenue"}, 600),
        _segments(80),
    ),
    "a bar over 80 segments": (
        _board({"type": "bar", "x": "segment", "y": "revenue"}, 600),
        _segments(80),
    ),
    "a scatter over 30 segments": (
        _board({"type": "scatter", "x": "segment", "y": "revenue"}, 600),
        _segments(30),
    ),
}

_LONG = "Connections Timeline Count Connections Observed Across All Categories Over The Past Twelve Months"
_ONE = [{"month": "Jan", "revenue": 10}]
_AXIS_TITLE: dict[str, Case] = {
    "a long y_label on a narrow bar": (
        _board({"type": "bar", "x": "month", "y": "revenue", "y_label": _LONG}, 300),
        _ONE,
    ),
    "a long y_label on a wide bar": (
        _board({"type": "bar", "x": "month", "y": "revenue", "y_label": _LONG}, 1400),
        _ONE,
    ),
    "a long x_label on a narrow bar": (
        _board({"type": "bar", "x": "month", "y": "revenue", "x_label": _LONG}, 300),
        _ONE,
    ),
    "a short y_label": (
        _board(
            {"type": "bar", "x": "month", "y": "revenue", "y_label": "Revenue"}, 300
        ),
        _ONE,
    ),
    "a title a tiny card hides": (
        _board(
            {"type": "heatmap", "x": "region", "y": "region", "color": "revenue"}, 30
        ),
        [{"region": r, "revenue": v} for r, v in (("North", 1), ("South", 2))],
    ),
    "a long y_label on a line": (
        _board({"type": "line", "x": "month", "y": "revenue", "y_label": _LONG}, 300),
        _ONE,
    ),
}

_PANELS = [
    {"x_time": f"t{t}", "series": s, "panel": p, "value": t}
    for t in range(4)
    for s in ("a", "b")
    for p in ("P1", "P2")
]
_SUB = "No known defects - series naming, mark extent, geometry and render warnings all checked."
_CHART_TITLE: dict[str, Case] = {
    "a faceted heatmap's long subtitle": (
        _board(
            {
                "type": "heatmap",
                "title": "Heatmap",
                "subtitle": _SUB,
                "x": "x_time",
                "y": "series",
                "color": "value",
                "multiples": {"columns": "panel"},
            },
            300,
        ),
        _PANELS,
    ),
    "a long title on a narrow bar": (
        _board({"type": "bar", "title": _LONG, "x": "month", "y": "revenue"}, 200),
        _ONE,
    ),
    "a long title on a wide bar": (
        _board({"type": "bar", "title": _LONG, "x": "month", "y": "revenue"}, 1600),
        _ONE,
    ),
    "a short title": (
        _board({"type": "bar", "title": "Revenue", "x": "month", "y": "revenue"}, 200),
        _ONE,
    ),
    "a long subtitle on a narrow bar": (
        _board({"type": "bar", "subtitle": _LONG, "x": "month", "y": "revenue"}, 200),
        _ONE,
    ),
}

_MONTHS = [
    {"month": m, "revenue": v, "segment": "S"}
    for m, v in (("2024-01-01", 10), ("2024-02-01", 20))
]


def _series(segment: str, kind: str = "line", width: int = 400) -> Case:
    rows = [{**row, "segment": segment} for row in _MONTHS]
    return _board(
        {
            "type": kind,
            "x": "month",
            "y": "revenue",
            "color": "segment",
            "width": width,
        },
        1600,
    ), rows


_LONG_NAME = "Enterprise Cloud Data Integration Platform — North America West"
_SERIES: dict[str, Case] = {
    "a long color value on a line": _series(_LONG_NAME),
    "a short color value": _series("Retail"),
    "a long color value on an area": _series(_LONG_NAME, "area"),
    "a long color value on a wide board": _series(_LONG_NAME, width=1600),
    "a wide-form area": (
        _board(
            {
                "type": "area",
                "x": "month",
                "y": [
                    "revenue",
                    "units_long_measure_name_that_is_far_too_wide_to_fit_the_rail",
                ],
            },
            400,
        ),
        [
            {
                "month": m,
                "revenue": 1.0,
                "units_long_measure_name_that_is_far_too_wide_to_fit_the_rail": 2.0,
            }
            for m in ("a", "b")
        ],
    ),
}

_SPARK_ROWS = [
    {"category": "A label long enough to be cut off", "revenue": 100},
    {"category": "Another label long enough to be cut", "revenue": 50},
]
_SPARK: dict[str, Case] = {
    "long spark labels": (
        _board({"type": "spark_bar", "x": "revenue", "y": "category"}, 200),
        _SPARK_ROWS,
    ),
    "short spark labels": (
        _board({"type": "spark_bar", "x": "revenue", "y": "category"}, 200),
        [{"category": "a", "revenue": 5}, {"category": "b", "revenue": 9}],
    ),
    "long spark labels on a wide board": (
        _board({"type": "spark_bar", "x": "revenue", "y": "category"}, 1600),
        _SPARK_ROWS,
    ),
}

_CALLOUT: dict[str, Case] = {
    "a long message on a narrow card": (
        _board({"type": "callout", "message": "word " * 200}, 200),
        [],
    ),
    "a long message on a wide card": (
        _board({"type": "callout", "message": "word " * 200}, 1600),
        [],
    ),
    "a short message": (_board({"type": "callout", "message": "word"}, 200), []),
    "a long title and message": (
        _board({"type": "callout", "title": "Heads up", "message": "word " * 80}, 200),
        [],
    ),
}

_VALUE = [{"revenue": 42}]
_KPI_LABEL = "A Very Long KPI Label That Cannot Possibly Fit"
_KPI = {"type": "kpi", "value": "revenue"}
_KPI_LABELS: dict[str, Case] = {
    "a long label on a narrow card": (
        _board({**_KPI, "label": _KPI_LABEL}, 120),
        _VALUE,
    ),
    "a long label on a wide card": (
        _board({**_KPI, "label": _KPI_LABEL}, 1200),
        _VALUE,
    ),
    "a short label": (_board({**_KPI, "label": "Revenue"}, 120), _VALUE),
    "the long header label of the facts board": (
        _board(
            {**_KPI, "label": "Total Revenue This Quarter Across All Global Regions"},
            200,
        ),
        [{"val": 42, "revenue": 42}],
    ),
}
_KPI_SUPPORT: dict[str, Case] = {
    "a long support label": (
        _board(
            {
                **_KPI,
                "support": {
                    "value": "revenue",
                    "label": "an explainer far too long to fit",
                },
            },
            120,
        ),
        _VALUE,
    ),
    "a short support label": (
        _board({**_KPI, "support": {"value": "revenue", "label": "vs last"}}, 120),
        _VALUE,
    ),
    "a long support label on a wide card": (
        _board(
            {
                **_KPI,
                "support": {
                    "value": "revenue",
                    "label": "an explainer far too long to fit",
                },
            },
            1200,
        ),
        _VALUE,
    ),
}
_KPI_ALIGN: dict[str, Case] = {
    "a huge number aligned right on a tiny card": (
        _board({**_KPI, "style": {"align": "right"}}, 40),
        [{"revenue": 123_456_789_012_345}],
    ),
    "a small number aligned right": (
        _board({**_KPI, "style": {"align": "right"}}, 40),
        _VALUE,
    ),
    "a huge number aligned left": (
        _board({**_KPI, "style": {"align": "left"}}, 40),
        [{"revenue": 123_456_789_012_345}],
    ),
    "a huge number on a wide card": (
        _board({**_KPI, "style": {"align": "right"}}, 1200),
        [{"revenue": 123_456_789_012_345}],
    ),
}

_TABLES = {
    "axis_label_collision": _COLLISION,
    "axis_title_truncated": _AXIS_TITLE,
    "chart_title_truncated": _CHART_TITLE,
    "series_label_truncated": _SERIES,
    "spark_label_truncated": _SPARK,
    "callout_text_truncated": _CALLOUT,
    "kpi_label_truncated": _KPI_LABELS,
    "kpi_support_truncated": _KPI_SUPPORT,
    "kpi_align_overflow": _KPI_ALIGN,
}
_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
