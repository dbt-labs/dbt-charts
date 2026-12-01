"""End-to-end: the chart-shape warnings (scatter columns of dots, a dominant pie slice, a second y scale,
a tick under every bar, a centered stack) surface from render() on both routes exactly as main's Python
detectors gave them. One table per code; each value is that code's findings for the board."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_MONTHS = ["Jan", "Feb", "Mar"]
_CODES = {
    "scatter_stacked_in_columns": "WARN-SCATTER-STACKED-IN-COLUMNS",
    "pie_dominant_segment": "WARN-PIE-DOMINANT-SEGMENT",
    "dual_axis_competing_scales": "WARN-DUAL-AXIS-COMPETING-SCALES",
    "bar_category_ticks": "WARN-BAR-CATEGORY-TICKS",
    "bar_centered_no_baseline": "WARN-BAR-CENTERED-NO-BASELINE",
}


def _xy(kind: str = "scatter", **fields: Any) -> dict[str, Any]:
    return {"type": kind, "x": "x", "y": "y", **fields}


def _pairs(count: int, x: Any, y: Any) -> list[dict[str, Any]]:
    return [{"x": x(i), "y": y(i)} for i in range(count)]


def _slices(*amounts: float) -> list[dict[str, Any]]:
    return [{"category": c, "amount": a} for c, a in zip("ABCD", amounts, strict=False)]


def _headcount() -> list[dict[str, Any]]:
    return [
        {"month": m, "revenue": 5.0 + i, "headcount": 40 + i}
        for i, m in enumerate(_MONTHS)
    ]


_PIN = {"axis_y": {"position": "right"}}
_BAR = {"type": "bar", "x": "month", "y": "revenue"}
_TICKS_ON = {"orientation": "vertical", "axis_x": {"ticks": {"visible": True}}}
_CATS = [{"cat": c, "val": i} for i, c in enumerate("abc")]

_TABLES: dict[str, dict[str, Case]] = {
    "scatter_stacked_in_columns": {
        "two columns of sixty points": (
            _xy(),
            _pairs(60, lambda i: i % 2, lambda i: i * 1.5),
        ),
        "two hundred rows over four tiers": (
            _xy(),
            _pairs(200, lambda i: i, lambda i: (i % 4) * 100),
        ),
        "few deliberate points": (_xy(), _pairs(9, lambda i: i % 3, lambda i: i * 1.5)),
        "a continuous scatter": (
            _xy(),
            _pairs(60, lambda i: i * 0.37, lambda i: i * 1.5),
        ),
        "a text channel": (_xy(), _pairs(60, lambda i: "ab"[i % 2], lambda i: i * 1.5)),
        "a boolean channel": (
            _xy(),
            _pairs(60, lambda i: bool(i % 2), lambda i: i * 1.5),
        ),
        "six distinct values": (_xy(), _pairs(120, lambda i: i % 6, lambda i: i * 1.5)),
        "five distinct values, four points each": (
            _xy(),
            _pairs(20, lambda i: i % 5, lambda i: i * 1.5),
        ),
        "five distinct values, three points each": (
            _xy(),
            _pairs(15, lambda i: i % 5, lambda i: i * 1.5),
        ),
    },
    "pie_dominant_segment": {
        "one segment dominates": (
            {"type": "pie", "theta": "amount", "color": "category"},
            _slices(980, 12, 8),
        ),
        "balanced slices": (
            {"type": "pie", "theta": "amount", "color": "category"},
            _slices(50, 30, 20),
        ),
        "a single positive slice": (
            {"type": "pie", "theta": "amount", "color": "category"},
            _slices(100, 0),
        ),
        "exactly the dominant share": (
            {"type": "pie", "theta": "amount", "color": "category"},
            _slices(80, 10, 10),
        ),
        "just under the dominant share": (
            {"type": "pie", "theta": "amount", "color": "category"},
            _slices(79, 11, 10),
        ),
        "a negative slice": (
            {"type": "pie", "theta": "amount", "color": "category"},
            _slices(90, -5, 10),
        ),
        "a bar over the same rows": (
            {"type": "bar", "x": "category", "y": "amount"},
            _slices(980, 12, 8),
        ),
    },
    "dual_axis_competing_scales": {
        "a pinned layer": (
            {**_BAR, "layers": [{"type": "line", "y": "headcount", **_PIN}]},
            _headcount(),
        ),
        "two pinned layers": (
            {
                **_BAR,
                "layers": [
                    {"type": "line", "y": "headcount", **_PIN},
                    {"type": "line", "y": "revenue", **_PIN},
                ],
            },
            _headcount(),
        ),
        "the pinned layer is the second": (
            {
                **_BAR,
                "layers": [
                    {"type": "line", "y": "revenue"},
                    {"type": "line", "y": "headcount", **_PIN},
                ],
            },
            _headcount(),
        ),
        "a pinned layer with no y beside one with a y": (
            {
                **_BAR,
                "layers": [dict(_PIN, type="line"), {"type": "line", "y": "headcount"}],
            },
            _headcount(),
        ),
        "a pinned layer with no y alone": (
            {**_BAR, "layers": [dict(_PIN, type="line")]},
            _headcount(),
        ),
        "no pinned layer": (
            {**_BAR, "layers": [{"type": "line", "y": "headcount"}]},
            _headcount(),
        ),
        "a line base with a pinned layer": (
            {
                "type": "line",
                "x": "month",
                "y": "revenue",
                "layers": [{"type": "line", "y": "headcount", **_PIN}],
            },
            _headcount(),
        ),
    },
    "bar_category_ticks": {
        "ticks on over a band bar": (
            {"type": "bar", "x": "cat", "y": "val", "style": _TICKS_ON},
            _CATS,
        ),
        "the theme default": (
            {
                "type": "bar",
                "x": "cat",
                "y": "val",
                "style": {"orientation": "vertical"},
            },
            _CATS,
        ),
        "ticks on over a line": (
            {
                "type": "line",
                "x": "cat",
                "y": "val",
                "style": {"axis_x": {"ticks": {"visible": True}}},
            },
            _CATS,
        ),
        "ticks on over a horizontal bar": (
            {
                "type": "bar",
                "x": "cat",
                "y": "val",
                "style": {**_TICKS_ON, "orientation": "horizontal"},
            },
            _CATS,
        ),
        "ticks on over a numeric x": (
            {"type": "bar", "x": "cat", "y": "val", "style": _TICKS_ON},
            [{"cat": float(i), "val": i} for i in range(6)],
        ),
        "ticks on over a histogram": (
            {
                "type": "histogram",
                "x": "val",
                "style": {"axis_x": {"ticks": {"visible": True}}},
            },
            [{"val": float(i)} for i in range(20)],
        ),
        "ticks on over date text": (
            {"type": "bar", "x": "cat", "y": "val", "style": _TICKS_ON},
            [{"cat": f"2024-01-{d:02d}", "val": d} for d in (1, 8, 15, 22)],
        ),
    },
    "bar_centered_no_baseline": {
        **{
            f"a centered {orient} bar{' with color' if color else ''}": (
                {
                    "type": "bar",
                    "x": "month",
                    "y": "revenue",
                    **({"color": "kind"} if color else {}),
                    "style": {"orientation": orient, "stack": "center"},
                },
                [
                    {"month": m, "revenue": 5.0 + i, "kind": "k"}
                    for i, m in enumerate(_MONTHS)
                ],
            )
            for orient in ("vertical", "horizontal")
            for color in (False, True)
        },
        "a funnel": ({"type": "funnel", "x": "month", "y": "revenue"}, _headcount()),
        **{
            f"stack {stack}": (
                {
                    "type": "bar",
                    "x": "month",
                    "y": "revenue",
                    "color": "kind",
                    "style": {"stack": stack},
                },
                [
                    {"month": m, "revenue": 5.0 + i, "kind": k}
                    for i, m in enumerate(_MONTHS)
                    for k in "pq"
                ],
            )
            for stack in ("zero", "normalize", "none")
        },
    },
}

_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
