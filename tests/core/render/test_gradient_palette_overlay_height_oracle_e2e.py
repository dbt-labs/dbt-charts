"""End-to-end: WARN-GRADIENT-HINGE-MISMATCH, WARN-PALETTE-UNSUPPORTED, WARN-DIRECT-OVERLAY-X-UNSEEN and
WARN-PLOT-HEIGHT-BELOW-MINIMUM surface from render() on both routes exactly as main's Python detectors gave them."""

from __future__ import annotations

from datetime import date
from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODES = {
    "gradient_hinge_mismatch": "WARN-GRADIENT-HINGE-MISMATCH",
    "palette_unsupported": "WARN-PALETTE-UNSUPPORTED",
    "direct_overlay_x_unseen": "WARN-DIRECT-OVERLAY-X-UNSEEN",
    "plot_height_below_minimum": "WARN-PLOT-HEIGHT-BELOW-MINIMUM",
}


def _board(charts: dict[str, Any], width: int = 700, **more: Any) -> dict[str, Any]:
    return {
        "queries": {"q": {"sql": "SELECT * FROM t", "source": "test_source"}},
        "charts": {name: {"query": "q", **chart} for name, chart in charts.items()},
        "rows": list(charts),
        "width": width,
        **more,
    }


_DIV, _SEQ = "dbt-div-blue-red", "dbt-seq-blue"
_SIGNED, _POSITIVE = [-5.0, 0.0, 5.0, 10.0], [10.0, 20.0, 30.0, 40.0]


def _gradient(palette: Any, hinge: Any = None, **extra: Any) -> dict[str, Any]:
    scale: dict[str, Any] = {"palette": palette, **extra}
    if hinge is not None:
        scale["hinge"] = hinge
    return scale


def _heat(scale: dict[str, Any], values: list[float]) -> Case:
    rows = [{"x": f"a{i}", "y": "b", "v": v} for i, v in enumerate(values)]
    return (
        _board(
            {
                "c": {
                    "type": "heatmap",
                    "x": "x",
                    "y": "y",
                    "color": "v",
                    "style": {"color": {"gradient": scale}},
                }
            }
        ),
        rows,
    )


def _col(scale: dict[str, Any], values: list[float]) -> Case:
    rows = [{"k": f"a{i}", "v": v} for i, v in enumerate(values)]
    return (
        _board(
            {
                "c": {
                    "type": "table",
                    "style": {"columns": {"v": {"scale": {"background": scale}}}},
                }
            }
        ),
        rows,
    )


def _scatter(scale: dict[str, Any], values: list[float]) -> Case:
    rows = [{"x": float(i), "y": float(i), "v": v} for i, v in enumerate(values)]
    return (
        _board(
            {
                "c": {
                    "type": "scatter",
                    "x": "x",
                    "y": "y",
                    "color": "v",
                    "style": {"color": {"gradient": scale}},
                }
            }
        ),
        rows,
    )


_SHAPES: dict[str, tuple[Any, Any, list[float]]] = {
    "diverging, no hinge": (_DIV, None, _SIGNED),
    "diverging, hinge 0": (_DIV, 0, _SIGNED),
    "diverging, auto over signed data": (_DIV, "auto", _SIGNED),
    "diverging, auto over positive data": (_DIV, "auto", _POSITIVE),
    "sequential, no hinge": (_SEQ, None, _POSITIVE),
    "sequential, hinge 0": (_SEQ, 0, _POSITIVE),
    "sequential, auto": (_SEQ, "auto", _SIGNED),
    "inline stops, no hinge": (["#ffffff", "#0088ff"], None, _POSITIVE),
    "inline stops, auto": (["#cc0000", "#ffffff", "#0000cc"], "auto", _POSITIVE),
    "a vega diverging scheme, no hinge": ("redblue", None, _SIGNED),
    "a vega sequential scheme, hinge 0": ("viridis", 0, _POSITIVE),
    "a vega sequential scheme, no hinge": ("viridis", None, _POSITIVE),
    "a vega darkblue scheme, hinge 0": ("darkblue", 0, _POSITIVE),
    "a vega lightmulti scheme, no hinge": ("lightmulti", None, _POSITIVE),
    "a vega rainbow scheme, no hinge": ("rainbow", None, _POSITIVE),
}

_HINGE: dict[str, Case] = {
    f"{kind}: {shape}": build(_gradient(palette, hinge), values)
    for shape, (palette, hinge, values) in _SHAPES.items()
    for kind, build in (("heatmap", _heat), ("table", _col), ("scatter", _scatter))
}
_HINGE["heatmap: a pinned domain crossing zero keeps auto silent"] = _heat(
    _gradient(_DIV, "auto", min=-10, max=10), _POSITIVE
)

_BAR_ROWS = [{"x": "a", "val": 1.0}, {"x": "b", "val": 2.0}]


def _bar(palette: Any, **chart: Any) -> Case:
    style = {"color": {"categorical": {"palette": palette}}}
    return _board(
        {"c": {"type": "bar", "x": "x", "y": "val", "style": style, **chart}}
    ), _BAR_ROWS


_HEAT_ROWS = [{"x": "a", "y": "b", "v": 1}, {"x": "c", "y": "b", "v": 5}]
_PALETTE: dict[str, Case] = {
    "a warned bar palette": _bar("RdYlGn"),
    "parula recommends dbt-seq-blue": _bar("parula"),
    "a reversed warned palette": _bar("parula_r"),
    "a hand-authored palette": _bar(["#aabbcc", "#112233"]),
    "a house palette": _bar("dbt-seq-blue"),
    "no palette": (_board({"c": {"type": "bar", "x": "x", "y": "val"}}), _BAR_ROWS),
    "a warned palette on a line": (
        _board(
            {
                "c": {
                    "type": "line",
                    "x": "x",
                    "y": "val",
                    "style": {"color": {"categorical": {"palette": "RdYlGn"}}},
                }
            }
        ),
        _BAR_ROWS,
    ),
    **{
        f"a heatmap gradient on {name}": (
            _board(
                {
                    "c": {
                        "type": "heatmap",
                        "x": "x",
                        "y": "y",
                        "color": "v",
                        "style": {"color": {"gradient": {"palette": name, "hinge": 3}}},
                    }
                }
            ),
            _HEAT_ROWS,
        )
        for name in ("RdYlGn", "parula_r", "viridis")
    },
    "a table column scale": (
        _board(
            {
                "c": {
                    "type": "table",
                    "style": {
                        "columns": {
                            "v": {"scale": {"background": {"palette": "parula"}}}
                        }
                    },
                }
            }
        ),
        _HEAT_ROWS,
    ),
    "a board-wide warned palette": (
        _board(
            {"c": {"type": "bar", "x": "x", "y": "val"}},
            style={"charts": {"color": {"categorical": {"palette": "RdYlGn"}}}},
        ),
        _BAR_ROWS,
    ),
    "a chart palette over a warned board palette": (
        _board(
            {
                "c": {
                    "type": "bar",
                    "x": "x",
                    "y": "val",
                    "style": {"color": {"categorical": {"palette": "dbt-seq-blue"}}},
                }
            },
            style={"charts": {"color": {"categorical": {"palette": "RdYlGn"}}}},
        ),
        _BAR_ROWS,
    ),
    "two charts on one warned board palette": (
        _board(
            {
                "c": {"type": "bar", "x": "x", "y": "val"},
                "d": {"type": "bar", "x": "x", "y": "val"},
            },
            style={"charts": {"color": {"categorical": {"palette": "RdYlGn"}}}},
        ),
        _BAR_ROWS,
    ),
    "a warned palette on a pie": (
        _board(
            {
                "c": {
                    "type": "pie",
                    "theta": "val",
                    "color": "x",
                    "style": {"color": {"categorical": {"palette": "RdYlGn"}}},
                }
            }
        ),
        _BAR_ROWS,
    ),
}

_REGIONS = [
    {"month": date(2024, m, 1), "region": region, "revenue": float(m)}
    for m in (1, 2, 3)
    for region in ("EMEA", "APAC")
]


def _overlay(at: dict[str, str], **chart: Any) -> Case:
    style = {"key": {"type": "direct", "direct": {"overlay_x": at}}}
    return (
        _board(
            {
                "c": {
                    "type": "line",
                    "x": "month",
                    "y": "revenue",
                    "color": "region",
                    "style": style,
                    **chart,
                }
            }
        ),
        _REGIONS,
    )


_OVERLAY: dict[str, Case] = {
    "an unseen series": _overlay({"Oceania": "max()"}),
    "a drawn series": _overlay({"EMEA": "max()"}),
    "a drawn and an unseen series": _overlay({"EMEA": "max()", "Oceania": "max()"}),
    "two unseen series": _overlay({"Oceania": "max()", "Antarctica": "min()"}),
    "an area chart": (
        _board(
            {
                "c": {
                    "type": "area",
                    "x": "month",
                    "y": "revenue",
                    "color": "region",
                    "style": {
                        "key": {
                            "type": "direct",
                            "direct": {"overlay_x": {"Oceania": "max()"}},
                        }
                    },
                }
            }
        ),
        _REGIONS,
    ),
}

_GROUPED = [
    {"quarter": q, "region": r, "revenue": 100.0}
    for q in ("Q1", "Q2", "Q3", "Q4")
    for r in ("NA", "EMEA", "APAC", "LATAM", "Other")
]


def _grouped(width: int, style: dict[str, Any] | None = None, **chart: Any) -> Case:
    key = {"key": {"legend": {"compact_columns": 2}}}
    return (
        _board(
            {
                "c": {
                    "type": "bar",
                    "title": "Quarterly revenue by region",
                    "subtitle": "Grouped by region across four fiscal quarters",
                    "x": "quarter",
                    "y": "revenue",
                    "color": "region",
                    "x_label": "Fiscal quarter",
                    "y_label": "Revenue (USD)",
                    "style": {**key, **(style or {})},
                    **chart,
                }
            },
            width,
        ),
        _GROUPED,
    )


_HEIGHT: dict[str, Case] = {
    "a starved flat grouped bar": _grouped(300),
    "a starved stacked bar": _grouped(300, {"stack": "zero"}),
    "a starved horizontal bar": _grouped(300, {"orientation": "horizontal"}),
    "a starved layered bar": _grouped(300, layers=[{"type": "line", "y": "revenue"}]),
    "a starved faceted bar": _grouped(300, multiples={"rows": "region"}),
    "a wide card": _grouped(640),
    "a card in between": _grouped(450),
    "a line chart on a narrow card": (
        _board(
            {"c": {"type": "line", "x": "quarter", "y": "revenue", "color": "region"}},
            300,
        ),
        _GROUPED,
    ),
}

_TABLES = {
    "gradient_hinge_mismatch": _HINGE,
    "palette_unsupported": _PALETTE,
    "direct_overlay_x_unseen": _OVERLAY,
    "plot_height_below_minimum": _HEIGHT,
}
_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
