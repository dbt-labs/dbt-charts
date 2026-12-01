"""End-to-end: WARN-REDUNDANT-ENCODING surfaces from render() on both routes exactly as main's Python
detector gave it: one field bound to two channels of one chart, bar x==color and a facet beside a
legend channel excepted."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODE = "WARN-REDUNDANT-ENCODING"

_ROWS = [
    {
        "category": f"c{i}",
        "region": f"r{i}",
        "month": f"m{i}",
        "val": i,
        "a": i,
        "b": i + 1,
        "kind": f"k{i}",
    }
    for i in range(4)
]


def _chart(kind: str, **fields: Any) -> Case:
    return {"type": kind, **fields}, _ROWS


_TABLE: dict[str, Case] = {
    "line, x is also color": _chart("line", x="category", y="val", color="category"),
    "bar, y is also color": _chart("bar", x="category", y="val", color="val"),
    "bar, x is also color (excepted)": _chart(
        "bar", x="category", y="val", color="category"
    ),
    "bar, all channels distinct": _chart("bar", x="category", y="val", color="region"),
    "bar, one channel": _chart("bar", x="category", y="val"),
    "line, list y is multi-series": _chart("line", x="month", y=["a", "b"]),
    "heatmap, multiples.columns is also y": _chart(
        "heatmap", x="month", y="region", color="val", multiples={"columns": "region"}
    ),
    "bar, multiples.rows is also x": _chart(
        "bar", x="region", y="val", multiples={"rows": "region"}
    ),
    "bar, multiples.rows is also color (excepted)": _chart(
        "bar", x="month", y="val", color="region", multiples={"rows": "region"}
    ),
    "bar, multiples distinct": _chart(
        "bar", x="month", y="val", multiples={"rows": "region"}
    ),
    "scatter, x is also y": _chart("scatter", x="val", y="val"),
    "scatter, size is also x": _chart("scatter", x="val", y="a", size="val"),
    "scatter, shape is also color": _chart(
        "scatter", x="val", y="a", color="kind", shape="kind"
    ),
    "scatter, three channels on one field": _chart(
        "scatter", x="val", y="a", color="val", size="val"
    ),
    "pie, theta is also color": _chart("pie", theta="val", color="val"),
    "pie, theta distinct": _chart("pie", theta="val", color="kind"),
    "area, x is also color": _chart("area", x="category", y="val", color="category"),
    "bar, x is also multiples.rows and color": _chart(
        "bar", x="region", y="val", color="region", multiples={"rows": "region"}
    ),
}


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize("case", sorted(_TABLE))
def test_the_warning_is_what_the_python_detector_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLE[case], _CODE, mode) == recorded("redundant_encoding")[case]
