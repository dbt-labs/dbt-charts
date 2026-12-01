"""A chart that fails with an error card still reports the warnings main's Python raised beside it.

Each board pairs one chart error with one spec-level warning (redundant encoding, a centered stack with no
baseline, a second y scale). The expected lists (`spec_warnings_beside_errors_main.json`:
the chart errors and every warning's code, path, field and message) are main's own Python output, recorded
in the main oracle worktree. Both routes (`LEGACY` and `AUTO`) must give the same list."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, everything, recorded_all

_EVERYTHING = True

_MONTHS = ["Jan", "Feb", "Mar"]
_BASE = {"type": "bar", "x": "month", "y": "revenue"}

_ERRORS: dict[str, tuple[dict[str, Any], list[dict[str, Any]]]] = {
    "duplicate rows": (
        {},
        [
            {"month": m, "revenue": v, "rate": 0.5, "g": "p"}
            for m, v in zip(["Jan", "Jan", "Feb"], [1.0, 2.0, 3.0], strict=True)
        ],
    ),
    "a text measure": (
        {},
        [
            {"month": m, "revenue": str(i), "rate": 0.5, "g": "p"}
            for i, m in enumerate(_MONTHS)
        ],
    ),
    "an all-null layer color": (
        {"layers": [{"type": "line", "y": "rate", "color": "blank"}]},
        [
            {"month": m, "revenue": float(i), "rate": 0.5, "g": "p", "blank": None}
            for i, m in enumerate(_MONTHS)
        ],
    ),
}

_ERRORS["a colorless normalized stack"] = (
    {"style": {"stack": "normalize", "axis_y": {"labels": {"format": ".0%"}}}},
    [
        {"month": m, "revenue": 20.0 + i, "rate": 0.5, "g": "p"}
        for i, m in enumerate(_MONTHS)
    ],
)
_ERRORS["a null color series"] = (
    {"color": "blank"},
    [
        {"month": m, "revenue": float(i), "rate": 0.5, "g": "p", "blank": None}
        for i, m in enumerate(_MONTHS)
    ],
)
_ERRORS["a y column the result lacks"] = (
    {"y": "nope"},
    [
        {"month": m, "revenue": float(i), "rate": 0.5, "g": "p"}
        for i, m in enumerate(_MONTHS)
    ],
)
_ERRORS["an x column the result lacks"] = (
    {"x": "nope"},
    [
        {"month": m, "revenue": float(i), "rate": 0.5, "g": "p"}
        for i, m in enumerate(_MONTHS)
    ],
)

_SPEC: dict[str, dict[str, Any]] = {
    "nothing": {},
    "redundant encoding": {"multiples": {"rows": "month"}},
    "a centered stack": {"style": {"stack": "center"}},
    "a second y scale": {
        "layers": [{"type": "line", "y": "rate", "axis_y": {"position": "right"}}]
    },
}

_TABLE: dict[str, Case] = {}
# On main the LEGACY route differs from AUTO on these boards (a normalized stack with no share is drawn with no
# error; a null color column is ERR-ENGINE-REFUSED): a user sees the AUTO answer, which these cases pin on that route
# alone.
_AUTO_ONLY = {
    *(f"a null color series beside {spec}" for spec in _SPEC),
    "a colorless normalized stack beside nothing",
    *(f"a colorless normalized stack beside {spec}" for spec in _SPEC),
}
for _error, (_fields, _rows) in _ERRORS.items():
    for _spec, _more in _SPEC.items():
        _merged = {**_BASE, **_fields, **_more}
        _TABLE[f"{_error} beside {_spec}"] = (_merged, _rows)

_NORMALIZED = {
    **_BASE,
    "style": {"stack": "normalize", "axis_y": {"labels": {"format": ".0%"}}},
}
_TABLE["a normalized stack with no share beside 60 categories"] = (
    _NORMALIZED,
    [{"month": f"m{i}", "revenue": 20.0 + i} for i in range(60)],
)
_TABLE[
    "a normalized stack with no share beside a legend value that matches nothing"
] = (
    {
        **_NORMALIZED,
        "color": "g",
        "style": {**_NORMALIZED["style"], "legend": {"values": ["zzz"]}},
    },
    [{"month": m, "revenue": 20.0 + i, "g": "p"} for i, m in enumerate(_MONTHS)],
)
_TABLE["a normalized stack with no share beside a y mostly null"] = (
    _NORMALIZED,
    [{"month": m, "revenue": None} for m in _MONTHS],
)
_TABLE["a normalized stack with no share beside series words"] = (
    {**_NORMALIZED, "color": "g"},
    [
        {"month": f"m{i}", "revenue": 20.0 + i, "g": f"north region {i}"}
        for i in range(3)
    ],
)

_TREND = {"x": "n", "annotations": [{"type": "trend", "fit": "linear()"}]}
_TABLE["a trend on bars, no error"] = (
    {**_BASE, **_TREND},
    [{"n": i, "revenue": float(i)} for i in range(3)],
)
_TABLE["a trend on bars beside duplicate rows"] = (
    {**_BASE, **_TREND},
    [{"n": i, "revenue": float(i)} for i in (0, 0, 1)],
)
_TABLE["a trend on bars beside a text measure"] = (
    {**_BASE, **_TREND},
    [{"n": i, "revenue": str(i)} for i in range(3)],
)


_AUTO_ONLY |= {case for case in _TABLE if "normalized stack with no share" in case}
_ROUTES = [
    (case, mode)
    for case in sorted(_TABLE)
    for mode in MODES
    if case not in _AUTO_ONLY or mode is engine_router.EngineMode.AUTO
]


@pytest.mark.parametrize(("case", "mode"), _ROUTES)
def test_the_warnings_beside_the_error_are_what_main_gave(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert (
        everything(_TABLE[case], mode)
        == recorded_all("spec_warnings_beside_errors")[case]
    )
