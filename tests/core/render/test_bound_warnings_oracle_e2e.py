"""End-to-end: WARN-AXIS-POSITION-NOT-APPLIED, WARN-TREND-ON-BARS, WARN-LOW-TEXT-CONTRAST and
WARN-VARIABLE-BUTTONS-OVERFLOW surface from render() on both routes exactly as main's Python gave them."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODES = {
    "axis_position_not_applied": "WARN-AXIS-POSITION-NOT-APPLIED",
    "trend_on_bars": "WARN-TREND-ON-BARS",
    "low_text_contrast": "WARN-LOW-TEXT-CONTRAST",
    "variable_buttons_overflow": "WARN-VARIABLE-BUTTONS-OVERFLOW",
}


def _board(chart: dict[str, Any], width: int = 600, **more: Any) -> dict[str, Any]:
    return {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {"c": {"query": "q", **chart}},
        "rows": ["c"],
        "width": width,
        **more,
    }


_MONTHS = [
    {"month": m, "revenue": r} for m, r in (("Jan", 3.0), ("Feb", 5.0), ("Mar", 4.0))
]
_NUMERIC = [{"month": i, "revenue": r} for i, r in ((1, 5.0), (2, 6.0), (3, 5.5))]


def _bar(orientation: str, style: dict[str, Any] | None = None, **more: Any) -> Case:
    chart = {
        "type": "bar",
        "x": "month",
        "y": "revenue",
        "style": {"orientation": orientation, **(style or {})},
    }
    return _board(chart, **more), _MONTHS


_AXIS: dict[str, Case] = {
    "a horizontal bar, board axis_y position right": (
        _board(
            {
                "type": "bar",
                "x": "month",
                "y": "revenue",
                "style": {"orientation": "horizontal"},
            },
            style={"charts": {"axis_y": {"position": "right"}}},
        ),
        _MONTHS,
    ),
    "a horizontal bar, board axis_x position top": (
        _board(
            {
                "type": "bar",
                "x": "month",
                "y": "revenue",
                "style": {"orientation": "horizontal"},
            },
            style={"charts": {"axis_x": {"position": "top"}}},
        ),
        _MONTHS,
    ),
    "a horizontal bar, both axes positioned": (
        _board(
            {
                "type": "bar",
                "x": "month",
                "y": "revenue",
                "style": {"orientation": "horizontal"},
            },
            style={
                "charts": {
                    "axis_x": {"position": "top"},
                    "axis_y": {"position": "right"},
                }
            },
        ),
        _MONTHS,
    ),
    "a horizontal bar, axis position on the chart itself": (
        _board(
            {
                "type": "bar",
                "x": "month",
                "y": "revenue",
                "style": {"orientation": "horizontal", "axis_y": {"position": "right"}},
            }
        ),
        _MONTHS,
    ),
    "a horizontal bar, no position": _bar("horizontal"),
    "a vertical bar, board axis_y position right": (
        _board(
            {
                "type": "bar",
                "x": "month",
                "y": "revenue",
                "style": {"orientation": "vertical"},
            },
            style={"charts": {"axis_y": {"position": "right"}}},
        ),
        _MONTHS,
    ),
    "a horizontal line, board axis_y position right": (
        _board(
            {"type": "line", "x": "month", "y": "revenue"},
            style={"charts": {"axis_y": {"position": "right"}}},
        ),
        _MONTHS,
    ),
}


def _trend(
    kind: str, annotations: list[dict[str, Any]] | None = None, **more: Any
) -> Case:
    notes = (
        annotations
        if annotations is not None
        else [{"type": "trend", "fit": "linear()"}]
    )
    return {
        "type": kind,
        "x": "month",
        "y": "revenue",
        "annotations": notes,
        **more,
    }, _NUMERIC


_TREND: dict[str, Case] = {
    "a trend on a bar": _trend("bar"),
    "a trend on a line": _trend("line"),
    "a trend on an area": _trend("area"),
    "a trend on a scatter": _trend("scatter"),
    "two trends on a bar": _trend(
        "bar",
        [{"type": "trend", "fit": "linear()"}, {"type": "trend", "fit": "linear()"}],
    ),
    "a bar with a rule but no trend": _trend("bar", [{"type": "rule", "y": 5}]),
    "a bar with a rule and a trend": _trend(
        "bar", [{"type": "rule", "y": 5}, {"type": "trend", "fit": "linear()"}]
    ),
    "a bar with no annotation": _trend("bar", []),
    "a line chart with a bar layer and a trend": _trend(
        "line", layers=[{"type": "bar", "y": "revenue"}]
    ),
    "a trend on the base of a bar with a line layer": _trend(
        "bar", layers=[{"type": "line", "y": "revenue"}]
    ),
}


def _text(body: str, **style: Any) -> dict[str, Any]:
    return {"yaml": body, **style}


_NAVY = '    style:\n      background: "#0B1F3A"\n'
_WHITE_INK = '      font:\n        color: "#FFFFFF"\n      title:\n        font:\n          color: "#FFFFFF"\n'
_LOW: dict[str, Case] = {
    "a navy row with the default ink": (
        _text(
            "rows:\n  - text: |\n      # Sales overview\n      Body line here.\n"
            + _NAVY
        ),
        [],
    ),
    "a root text on a navy board": (
        _text(
            'text: |\n  # Heading\n  Body line here.\nstyle:\n  background: "#0B1F3A"\n'
        ),
        [],
    ),
    "two navy rows": (
        _text(
            "rows:\n  - text: |\n      # First section\n      Body one.\n"
            + _NAVY
            + "  - text: |\n      # Second section\n      Body two.\n"
            + _NAVY
        ),
        [],
    ),
    "a navy row with readable overrides": (
        _text(
            "rows:\n  - text: |\n      # Sales overview\n      Body line here.\n"
            + _NAVY
            + _WHITE_INK
        ),
        [],
    ),
    "the default light theme": (
        _text(
            "rows:\n  - text: |\n      # Overview\n      A perfectly ordinary paragraph.\n"
        ),
        [],
    ),
    "the dark theme": (
        _text(
            "theme: neon\nrows:\n  - text: |\n      # Overview\n      A perfectly ordinary paragraph.\n"
        ),
        [],
    ),
    "three paragraphs in one navy body": (
        _text(
            "rows:\n  - text: |\n      First paragraph.\n      Second paragraph.\n      Third paragraph.\n"
            + _NAVY
        ),
        [],
    ),
    "a raw html block on navy": (
        _text(
            'html_policy: trusted-raw\ntext: |\n  <div>Just some raw HTML, no markdown paragraph.</div>\nstyle:\n  background: "#0B1F3A"\n'
        ),
        [],
    ),
    "a white charts background does not supply the check": (
        _text(
            'style:\n  charts:\n    background: "#FFFFFF"\nrows:\n  - text: |\n      # Heading\n      Body line here.\n'
            + _NAVY
            + _WHITE_INK
        ),
        [],
    ),
    "a navy charts background under a white row": (
        _text(
            'style:\n  charts:\n    background: "#0B1F3A"\nrows:\n  - text: |\n      # Heading\n      Body line here.\n    style:\n      background: "#FFFFFF"\n'
        ),
        [],
    ),
    "a text item inherits its container's background": (
        _text("rows:\n  - cols:\n      - text: |\n          Body line here.\n" + _NAVY),
        [],
    ),
    "a light gray ink on white": (
        _text(
            'rows:\n  - text: |\n      # Heading\n      Body line here.\n    style:\n      background: "#FFFFFF"\n      font:\n        color: "#DDDDDD"\n      title:\n        font:\n          color: "#DDDDDD"\n'
        ),
        [],
    ),
}

_OPTIONS = "[Alpha segment, Bravo segment, Charlie segment, Delta segment]"


def _buttons(
    overflow: str | None, width: int = 320, count: int = 2, options: str = _OPTIONS
) -> Case:
    style = f"style:\n  variables:\n    overflow: {overflow}\n" if overflow else ""
    variables = "".join(
        f"  v{i}:\n    input: radio\n    options:\n      static: {options}\n"
        for i in range(count)
    )
    return _text(f"width: {width}\n{style}variables:\n{variables}text: Buttons.\n"), []


_BUTTONS: dict[str, Case] = {
    "two overflowing rows in menu form": _buttons("menu"),
    "wrap opts out": _buttons("wrap"),
    "the default overflow": _buttons(None),
    "one overflowing row": _buttons("menu", count=1),
    "three overflowing rows": _buttons("menu", count=3),
    "a wide board that fits": _buttons("menu", width=1200),
    "two short options that fit": _buttons("menu", options="[A, B]"),
    "a toggle input": (
        _text("width: 320\nvariables:\n  t:\n    input: checkbox\ntext: Buttons.\n"),
        [],
    ),
}

_TABLES = {
    "axis_position_not_applied": _AXIS,
    "trend_on_bars": _TREND,
    "low_text_contrast": _LOW,
    "variable_buttons_overflow": _BUTTONS,
}
_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
