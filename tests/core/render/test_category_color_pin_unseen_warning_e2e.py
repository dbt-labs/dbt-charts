"""End-to-end: WARN-CATEGORY-COLOR-PIN-UNSEEN surfaces from render() on both routes exactly as main's
Python detector gave it: one finding per field whose pin this render never draws, when the absence is
definite (a chart reading no board variable) or the pin is a near miss of a drawn value."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-CATEGORY-COLOR-PIN-UNSEEN"

_FREE = "SELECT * FROM t"
_FILTERED = "SELECT * FROM t {% if state %}WHERE state = '{{ state }}'{% endif %}"


def _rows(**columns: list[str]) -> list[dict[str, Any]]:
    count = max(len(values) for values in columns.values())
    return [
        {
            "x": f"x{i}",
            "y": i,
            **{name: values[i % len(values)] for name, values in columns.items()},
        }
        for i in range(count)
    ]


def _board(
    pins: dict[str, dict[str, str]], charts: dict[str, tuple[str, str]]
) -> dict[str, Any]:
    """`charts` maps a chart id to (its color field, its query's sql); `pins` is style.charts.category_colors."""
    sqls = sorted({sql for _, sql in charts.values()})
    return {
        "variables": {"state": {"default": ""}},
        "queries": {
            f"q{i}": {"sql": sql, "source": "test_source"} for i, sql in enumerate(sqls)
        },
        "charts": {
            chart_id: {
                "query": f"q{sqls.index(sql)}",
                "type": "bar",
                "x": "x",
                "y": "y",
                "color": field,
            }
            for chart_id, (field, sql) in charts.items()
        },
        "rows": list(charts),
        "width": 700,
        "style": {
            "charts": {"category_colors": {f: {"values": v} for f, v in pins.items()}}
        },
    }


def _one(pins: dict[str, str], values: list[str], sql: str = _FREE) -> Case:
    return _board({"category": pins}, {"c": ("category", sql)}), _rows(category=values)


_TABLE: dict[str, Case] = {
    "a pin no row draws": _one({"Growth": "#ff0000"}, ["Electronics"]),
    "every pin drawn": _one({"Electronics": "#ff0000"}, ["Electronics"]),
    "no pin at all": _one({}, ["Electronics"]),
    "two charts on one field fire once": (
        _board(
            {"category": {"Growth": "#ff0000"}},
            {"c1": ("category", _FREE), "c2": ("category", _FREE)},
        ),
        _rows(category=["Electronics"]),
    ),
    "two fields each get their own": (
        _board(
            {"category": {"Growth": "#ff0000"}, "region": {"Sud": "#00ff00"}},
            {"c1": ("category", _FREE), "c2": ("region", _FREE)},
        ),
        _rows(category=["Electronics"], region=["North"]),
    ),
    "a near miss names the spelling it likely meant": _one(
        {"regional office ": "#ff0000", "Zzz": "#00ff00"},
        ["Regional Office", "Headquarters"],
    ),
    "ten drawn values": _one({"nope": "#ff0000"}, [f"v{i:02d}" for i in range(10)]),
    "a variable-filtered chart with a far pin is silent": _one(
        {"Regional": "#ff0000"}, ["Airport", "Heliport"], _FILTERED
    ),
    "the same pin with no variable dependency fires": _one(
        {"Regional": "#ff0000"}, ["Airport", "Heliport"]
    ),
    "a variable-filtered chart with a near miss fires": _one(
        {"Airpor": "#ff0000"}, ["Airport", "Heliport"], _FILTERED
    ),
    "one variable-free chart makes the absence definite": (
        _board(
            {"category": {"Regional": "#ff0000"}},
            {"c1": ("category", _FILTERED), "c2": ("category", _FREE)},
        ),
        _rows(category=["Airport"]),
    ),
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert (
        found(_TABLE[case], _CODE, mode) == recorded("category_color_pin_unseen")[case]
    )
