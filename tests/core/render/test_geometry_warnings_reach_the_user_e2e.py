"""End-to-end: a geometry warning the engine decides reaches the user through render() on both routes.

One board per code, with a silent twin where one is cheap, recorded from main's render (message, path, field and
`fields`) in `geometry_warnings_reach_the_user_main.json`. Main's two routes agree on every case here."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_QUERY = "queries:\n  q:\n    sql: SELECT * FROM t\n    source: test_source\n"
_STEM = "geometry_warnings_reach_the_user"


def _board(chart: str, extra: str = "") -> dict[str, Any]:
    return {
        "yaml": f"charts:\n  c:\n    query: q\n{chart}rows:\n  - c\n{extra}{_QUERY}"
    }


_MONTHS = [f"2024-{m:02d}-01" for m in range(1, 7)]
_LINE = [{"month": m, "revenue": 100 + 10 * i} for i, m in enumerate(_MONTHS, 1)]
_CROSSING = [
    {"month": m, "region": f"Region {i}", "revenue": 100 + ((n * (i + 3)) % 7) * 10}
    for i in range(12)
    for n, m in enumerate(_MONTHS, 1)
]
_X_RULES = "".join(
    f'      - type: rule\n        x: "2024-0{i}-01"\n        text: Launch number {i} of the new plan\n'
    for i in range(1, 6)
)
_NOTES = "".join(
    f'      - type: note\n        x: "2024-0{i}-01"\n        y: {100 + 10 * i}\n        text: Note {i} sits right on the line here\n'
    for i in range(1, 7)
)
_CITIES = [
    {"lat": 34.05, "lng": -118.25, "profit": 100},
    {"lat": 40.71, "lng": -74.01, "profit": 0},
    {"lat": 47.61, "lng": -122.33, "profit": -25},
    {"lat": 9.0, "lng": 168.0, "profit": 50},
]
_QUARTERS = [{"q": f"Q{i}", "v": v} for i, v in enumerate([212000, 388000, 412000])]
_RAIL_NAMES = [f"Connectors blocked this month {k}" for k in "ABC"]
_RAIL = [
    {"month": m, "region": name, "revenue": 100 + 6 * i + n}
    for i, name in enumerate(_RAIL_NAMES)
    for n, m in enumerate(_MONTHS, 1)
]


def _line(width: int, annotations: str) -> dict[str, Any]:
    return _board(
        f"    type: line\n    x: month\n    y: revenue\n    width: {width}\n    annotations:\n{annotations}"
    )


def _title(unit: str) -> dict[str, Any]:
    return _board(
        f"    type: line\n    x: q\n    y: v\n    title: Pipeline by quarter, {unit}\n"
        "    style:\n      axis_y:\n        labels:\n          format: currency_compact\n"
    )


def _geo(chart: str) -> dict[str, Any]:
    rows = "".join(
        f"      - {{lat: {c['lat']}, lng: {c['lng']}, profit: {c['profit']}}}\n"
        for c in _CITIES
    )
    return {
        "yaml": f"queries:\n  q:\n    type: values\n    rows:\n{rows}charts:\n  c:\n    query: q\n    {chart}\nrows:\n  - c\n"
    }


def _rail(width: int) -> dict[str, Any]:
    return {
        "yaml": "charts:\n  rail:\n    query: q\n    type: line\n    x: month\n    y: revenue\n    color: region\n"
        "    style:\n      key:\n        direct:\n          position: end\n"
        f"rows:\n  - height: 180px\n    rows:\n      - rail\nwidth: {width}\n{_QUERY}"
    }


def _table(rows: int) -> Case:
    body = [
        {"account_metric_0": 1000 * r, "account_metric_1": 1000 * r + 1}
        for r in range(rows)
    ]
    return _board("    type: table\n"), body


_SIGNUPS = [
    {"region": r, "signups": v}
    for r, v in (
        ("North", 84),
        ("South", 92),
        ("East", 95),
        ("West", 528),
        ("Central", 75),
        ("Coast", 60),
    )
]
_STACKED_SIGNUPS = [{**row, "grp": g} for row in _SIGNUPS for g in ("a", "b")]


def _torn(orientation: str, stack: str = "") -> dict[str, Any]:
    color = "    color: grp\n" if stack else ""
    return _board(
        f"    type: bar\n    x: region\n    y: signups\n{color}    style:\n{stack}"
        f"      orientation: {orientation}\n      axis_y:\n        scale:\n          continuous:\n            domain: [0, 120]\n"
        "      outliers:\n        variant: torn\n"
    )


# Main's own routes disagree on the horizontal bar: its AUTO warns on a torn bar the chart shape cannot draw and its
# LEGACY is silent, so each route is pinned to what main gave on that route. (Both warn on the stacked bar; neither
# does on the vertical one.)
_ROUTE_SPLIT: dict[str, Case] = {
    "a torn horizontal bar past the pinned max": (_torn("horizontal"), _SIGNUPS),
    "a torn stacked bar past the pinned max": (
        _torn("vertical", "      stack: zero\n"),
        _STACKED_SIGNUPS,
    ),
    "a torn vertical bar past the pinned max": (_torn("vertical"), _SIGNUPS),
}

_CASES: dict[str, tuple[str, Case]] = {
    "series names crowd the overlay": (
        "WARN-DIRECT-OVERLAY-COLLIDES",
        (
            _board(
                "    type: line\n    x: month\n    y: revenue\n    color: region\n    width: 420\n    height: 200\n"
                "    style:\n      marks:\n        point:\n          size: 0\n      key:\n        type: direct\n        direct:\n          position: overlay\n"
            ),
            _CROSSING,
        ),
    ),
    "five crowded vertical rules": (
        "WARN-ANNOTATION-RULE-LABELS-NUMBERED",
        (_line(600, _X_RULES), _LINE),
    ),
    "six notes on one line": (
        "WARN-ANNOTATION-NOTE-MOVED",
        (_line(600, _NOTES), _LINE),
    ),
    "a negative bubble size": (
        "WARN-POINT-MAP-NEGATIVE-SIZE-VALUES",
        (
            _geo(
                "type: bubble_map\n    latitude: lat\n    longitude: lng\n    size: profit\n    projection: mercator"
            ),
            [],
        ),
    ),
    "a point outside albersUsa": (
        "WARN-POINT-MAP-OUT-OF-PROJECTION",
        (
            _geo(
                "type: point_map\n    latitude: lat\n    longitude: lng\n    projection: albersUsa"
            ),
            [],
        ),
    ),
    "a table of 1001 rows": ("WARN-TABLE-SCROLL-ROWS-CAPPED", _table(1001)),
    "a table of 3 rows": ("WARN-TABLE-SCROLL-ROWS-CAPPED", _table(3)),
    "a title naming $M over a $K axis": (
        "WARN-TITLE-UNIT-MISMATCH",
        (_title("$M"), _QUARTERS),
    ),
    "a title naming $K over a $K axis": (
        "WARN-TITLE-UNIT-MISMATCH",
        (_title("$K"), _QUARTERS),
    ),
    "long names on a 640px rail": ("WARN-RAIL-VALUE-DROPPED", (_rail(640), _RAIL)),
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_CASES))
def test_the_warning_reaches_the_user_as_main_gave_it(
    case: str, mode: engine_router.EngineMode
) -> None:
    code, board = _CASES[case]
    assert found(board, code, mode) == recorded(_STEM)[case]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_ROUTE_SPLIT))
def test_main_s_route_split_on_an_undrawable_torn_bar_is_kept(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert (
        found(_ROUTE_SPLIT[case], "WARN-OUTLIERS-TORN-UNSUPPORTED", mode)
        == recorded(f"{_STEM}_routes")[case][mode.name]
    )
