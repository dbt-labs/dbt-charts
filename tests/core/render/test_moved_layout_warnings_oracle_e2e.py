"""End-to-end: the pie, legend, layer and plot warnings this branch moved from Python policy into the engine
(WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS, -PIE-SIZED-MODE-MISSES-GUARD, WARN-LEGEND-POSITION-WIDTH-FALLBACK,
WARN-LAYER-X-DOMAIN-PAINT-ORDER, WARN-PLOT-WIDTH-BELOW-MINIMUM, WARN-ENDPOINT-LABEL-GAP-OVERFLOW) surface from
render() on both routes exactly as main's Python detectors gave them, with `fields`."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODES = {
    "pie_total_exceeds_inner_radius": "WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS",
    "pie_sized_mode_misses_guard": "WARN-PIE-SIZED-MODE-MISSES-GUARD",
    "legend_position_width_fallback": "WARN-LEGEND-POSITION-WIDTH-FALLBACK",
    "layer_x_domain_paint_order": "WARN-LAYER-X-DOMAIN-PAINT-ORDER",
    "plot_width_below_minimum": "WARN-PLOT-WIDTH-BELOW-MINIMUM",
    "endpoint_label_gap_overflow": "WARN-ENDPOINT-LABEL-GAP-OVERFLOW",
}

_QUERY = "queries:\n  q:\n    sql: SELECT * FROM t\n    source: test_source\n"


def _yaml(body: str) -> dict[str, Any]:
    return {"yaml": body + _QUERY}


_DONUT = """
charts:
  donut:
    query: q
    type: donut
    theta: amount
    color: category
    total:
      label: Total
    style:
      inner_radius: 0.6
      marks:
        slice:
          labels:
            where: "false"
      total:
        value:
          format: integer
          font:
            size: %d
rows:
  - donut
width: %d
"""
_SLICES = [{"category": "a", "amount": 113135}, {"category": "b", "amount": 1}]
_PIE_TOTAL: dict[str, Case] = {
    "a total too wide for the hole": (_yaml(_DONUT % (18, 200)), _SLICES),
    "a smaller total": (_yaml(_DONUT % (8, 200)), _SLICES),
    "a wide card": (_yaml(_DONUT % (18, 1200)), _SLICES),
    "a huge total font": (_yaml(_DONUT % (40, 400)), _SLICES),
    "a small total": (
        _yaml(_DONUT % (18, 200)),
        [{"category": "a", "amount": 5}, {"category": "b", "amount": 1}],
    ),
}


_HYBRID = [
    {"segment": n, "sessions": v}
    for n, v in (
        ("Enterprise", 40),
        ("Mid-Market", 30),
        ("SMB", 20),
        ("Self-serve", 8),
        ("Partner", 1.5),
        ("Other", 0.5),
    )
]
_FOUR = _HYBRID[:4]
_MANY = [{"segment": f"Region {i}", "sessions": 7} for i in range(1, 13)]


def _pie(
    rows: list[dict[str, Any]], edge: str, width: int, height: str | None = None
) -> Case:
    place = f"  - height: {height}\n    rows:\n      - p\n" if height else "  - p\n"
    body = (
        "charts:\n  p:\n    query: q\n    type: pie\n    theta: sessions\n    color: segment\n    title: pie\n"
        f"    style:\n      key:\n        legend:\n          position:\n            edge: {edge}\nrows:\n{place}width: {width}\n"
    )
    return _yaml(body), rows


_PIE_SIZED: dict[str, Case] = {
    "a hybrid pie, key on top, wide board": _pie(_HYBRID, "top", 2000),
    "a hybrid pie, key on the left, wide board": _pie(_HYBRID, "left", 2000),
    "a hybrid pie, key at the bottom, wide board": _pie(_HYBRID, "bottom", 2000),
    "a legend-only pie, key on top": _pie(_FOUR, "top", 2000),
    "a full pie, key on top": _pie(_MANY, "top", 2000),
    "a hybrid pie on a narrow board": _pie(_HYBRID, "top", 300),
    "a hybrid pie in a short slot": _pie(_HYBRID, "left", 900, "180px"),
    "a hybrid pie in a tall slot": _pie(_HYBRID, "left", 900, "800px"),
    "a hybrid pie in a 100px slot, key on top": _pie(_HYBRID, "top", 600, "100px"),
    "a hybrid pie in a 120px slot, key at the bottom": _pie(
        _HYBRID, "bottom", 400, "120px"
    ),
    "a hybrid pie in a 220px slot, key on the left": _pie(
        _HYBRID, "left", 300, "220px"
    ),
    "a full pie in a 150px slot, key on top": _pie(_MANY, "top", 500, "150px"),
}

_LEGEND = """
charts:
  c:
    query: q
    type: bar
    x: cat
    y: val
    color: series
    style:
      key:
        legend:
          position:
            edge: %s
rows:
  - c
width: %d
"""
_SERIES = [
    {"cat": "a", "series": "s1", "val": 1},
    {"cat": "a", "series": "s2", "val": 2},
]
_LEGEND_CASES: dict[str, Case] = {
    "a bottom key on a narrow card": (_yaml(_LEGEND % ("bottom", 200)), _SERIES),
    "a bottom key on a wide card": (_yaml(_LEGEND % ("bottom", 1200)), _SERIES),
    "a right key on a narrow card": (_yaml(_LEGEND % ("right", 200)), _SERIES),
    "a top key on a narrow card": (_yaml(_LEGEND % ("top", 200)), _SERIES),
    "a left key on a narrow card": (_yaml(_LEGEND % ("left", 200)), _SERIES),
    "a right key on a wide card": (_yaml(_LEGEND % ("right", 1200)), _SERIES),
}

_PAINT = """
charts:
  revenue:
    query: base
    type: bar
    x: month
    y: revenue
    layers:
      - type: line
        query: overlay
        y: target
queries:
  base:
    sql: SELECT * FROM base_t
    source: test_source
  overlay:
    sql: SELECT * FROM overlay_t
    source: test_source
rows:
  - revenue
"""
_BASE_ROWS = [
    {"month": m, "revenue": v}
    for m, v in (("Jan", 100.0), ("Mar", 120.0), ("May", 140.0))
]
_DISJOINT = [
    {"month": m, "target": v}
    for m, v in (("Feb", 90.0), ("Apr", 110.0), ("Jun", 130.0))
]
_COVERED = [
    {"month": m, "target": v}
    for m, v in (("Jan", 90.0), ("Mar", 110.0), ("May", 130.0))
]
_DATES = [
    {"month": m, "revenue": v} for m, v in (("2024-01-01", 1.0), ("2024-03-01", 2.0))
]
_DATE_LAYER = [
    {"month": m, "target": v} for m, v in (("2024-02-01", 1.0), ("2024-04-01", 2.0))
]


def _paint(
    base: list[dict[str, Any]], layer: list[dict[str, Any]], board: str = _PAINT
) -> Case:
    return {"yaml": board, "by_sql": {"base_t": base, "overlay_t": layer}}, []


_PAINT_CASES: dict[str, Case] = {
    "layer-only categories appended in paint order": _paint(_BASE_ROWS, _DISJOINT),
    "the layer covers the base's categories": _paint(_BASE_ROWS, _COVERED),
    "dates in the layer order themselves": _paint(_DATES, _DATE_LAYER),
    "a layer with partial overlap": _paint(
        _BASE_ROWS, [{"month": m, "target": 1.0} for m in ("Jan", "Feb")]
    ),
    "a line base with a layer": _paint(
        _BASE_ROWS, _DISJOINT, _PAINT.replace("type: bar", "type: line", 1)
    ),
}

_STACKED = """
charts:
  w:
    query: q
    type: bar
    title: w
    width: %d
    x: category
    y: value
    color: series
    support_table:
      - per_series: value
        format: ","
      - aggregate: sum
        source: value
        label: Total
        format: ","
    style:
      orientation: horizontal
      stack: zero
rows:
  - w
"""
_STEPS = [
    {"category": c, "series": s, "value": v}
    for c, base in (("Step 01", 100000), ("Step 04", 220000))
    for s, v in (("S1", base), ("S2", base + 40000), ("S3", base + 80000))
]
_PLOT_WIDTH: dict[str, Case] = {
    "a card at 600": (_yaml(_STACKED % 600), _STEPS),
    "a card at 1125": (_yaml(_STACKED % 1125), _STEPS),
    "a card at 400": (_yaml(_STACKED % 400), _STEPS),
    "a card at 300": (_yaml(_STACKED % 300), _STEPS),
    "a card at 800": (_yaml(_STACKED % 800), _STEPS),
}

_RAIL = """
charts:
  rail:
    query: q
    type: line
    x: month
    y: revenue
    color: region
    style:
      key:
        direct:
          position: end
rows:
  - height: %s
    rows:
      - rail
width: 600
"""


def _ends(ends: list[int]) -> list[dict[str, Any]]:
    return [
        {"month": m, "region": f"R{i}", "revenue": e}
        for m in ("Jan", "Feb")
        for i, e in enumerate(ends)
    ]


_ENDPOINT: dict[str, Case] = {
    "six spread ends in 600px": (
        _yaml(_RAIL % "600px"),
        _ends([10, 20, 30, 40, 50, 60]),
    ),
    "six spread ends in 90px": (_yaml(_RAIL % "90px"), _ends([10, 20, 30, 40, 50, 60])),
    "four tied ends in 90px": (_yaml(_RAIL % "90px"), _ends([50, 50, 50, 50])),
    "two ends in 90px": (_yaml(_RAIL % "90px"), _ends([10, 90])),
    "twelve ends in 200px": (_yaml(_RAIL % "200px"), _ends(list(range(10, 130, 10)))),
}

_TABLES = {
    "pie_total_exceeds_inner_radius": _PIE_TOTAL,
    "pie_sized_mode_misses_guard": _PIE_SIZED,
    "legend_position_width_fallback": _LEGEND_CASES,
    "layer_x_domain_paint_order": _PAINT_CASES,
    "plot_width_below_minimum": _PLOT_WIDTH,
    "endpoint_label_gap_overflow": _ENDPOINT,
}
_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
