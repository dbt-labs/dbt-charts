"""End-to-end: WARN-LINE-JOINS-MISSING-PERIODS and WARN-WIDE-MEASURE-LABEL-COLLISION surface from render() on
both routes exactly as main's Python detectors gave them."""

from __future__ import annotations

from datetime import date
from typing import Any

import pytest

from dbt_charts.core.render import engine_router

from ._oracle_table import MODES, Case, found, recorded

_CODES = {
    "line_joins_missing_periods": "WARN-LINE-JOINS-MISSING-PERIODS",
    "wide_measure_label_collision": "WARN-WIDE-MEASURE-LABEL-COLLISION",
}


def _months(*present: int, **extra: Any) -> list[dict[str, Any]]:
    """Rows for months numbered from 1 (January 2024) through 36 (December 2026)."""
    return [
        {
            "month": date(2024 + (m - 1) // 12, (m - 1) % 12 + 1, 1).isoformat(),
            "n": 1,
            **extra,
        }
        for m in present
    ]


def _three_years(*missing: int, **extra: str) -> list[dict[str, Any]]:
    return _months(*(m for m in range(1, 37) if m not in missing), **extra)


def _line(kind: str = "line", **fields: Any) -> dict[str, Any]:
    return {"type": kind, "x": "month", "y": "n", **fields}


def _days(skip: int | None = None, weekends: bool = False) -> list[dict[str, Any]]:
    return [
        {"month": date(2024, 1, d).isoformat(), "n": 1}
        for d in range(1, 29)
        if (weekends or date(2024, 1, d).weekday() < 5) and d != skip
    ]


_EVENTS = [0, 2, 7, 10, 17, 18, 27, 31]

_LINES: dict[str, Case] = {
    "a monthly series skips two months": (_line(), _three_years(4, 5)),
    "an area skips two months": (_line("area"), _three_years(4, 5)),
    "a stacked area draws the gap as zero": (
        _line("area", color="region", style={"stack": "zero"}),
        _months(*range(1, 10), region="EMEA")
        + _months(1, 2, 3, 7, 8, 9, region="APAC"),
    ),
    "an unstacked area with several series": (
        _line("area", color="region", style={"stack": "none"}),
        _three_years(region="EMEA") + _three_years(4, 5, region="APAC"),
    ),
    "a complete series": (_line(), _months(*range(1, 10))),
    "a null row marks the gap": (
        _line(),
        [
            *_months(1, 2, 3),
            {"month": "2024-04-01", "n": None},
            {"month": "2024-05-01", "n": None},
            *_months(6, 7, 8, 9),
        ],
    ),
    "a null row marks one of two gaps": (
        _line(),
        [
            *_three_years(4, 5, 9),
            {"month": "2024-04-01", "n": None},
            {"month": "2024-05-01", "n": None},
        ],
    ),
    "irregular event dates": (
        _line(),
        [
            {
                "month": date.fromordinal(date(2024, 3, 1).toordinal() + o).isoformat(),
                "n": 1,
            }
            for o in _EVENTS
        ],
    ),
    "regular at a coarser step": (_line(), _months(1, 3, 5, 7, 9, 11)),
    "a coarser step skips one": (
        _line(),
        _months(*(m for m in range(1, 37, 2) if m != 15)),
    ),
    "a business-day series": (_line(), _days()),
    "a business-day series misses a weekday": (_line(), _days(skip=10)),
    "a daily series with weekends": (_line(), _days(weekends=True)),
    "each series is judged on its own rows": (
        _line(color="region"),
        _three_years(region="EMEA") + _three_years(4, 5, region="APAC"),
    ),
    "a series complete on its own": (
        _line(color="region"),
        _months(1, 3, 5, 7, 9, region="EMEA") + _months(2, 4, 6, 8, region="APAC"),
    ),
    "a gap the line breaks": (_line(), _months(1, 2, 3, 6, 7, 8, 9)),
    "one missing month": (_line(), _three_years(10)),
    "three missing months": (_line(), _three_years(10, 11, 12)),
}

_PCT = [{"month": "Jan", "churn_pct": 1, "churn_percent": 2}]
_USD = [{"month": "Jan", "revenue_usd": 1, "cost_usd": 2}]


def _wide(kind: str, y: list[str], **fields: Any) -> dict[str, Any]:
    return {"type": kind, "x": "month", "y": y, **fields}


_LABELS: dict[str, Case] = {
    "two bar measures humanize identically": (
        _wide("bar", ["churn_pct", "churn_percent"]),
        _PCT,
    ),
    "distinct measures": (_wide("bar", ["revenue_usd", "cost_usd"]), _USD),
    "a non-wide chart": (
        {"type": "bar", "x": "month", "y": "revenue_usd", "color": "series"},
        [{"month": "Jan", "revenue_usd": 1, "series": "A"}],
    ),
    "two scatter measures": (_wide("scatter", ["churn_pct", "churn_percent"]), _PCT),
    "two heatmap measures": (_wide("heatmap", ["churn_pct", "churn_percent"]), _PCT),
    "an exact duplicate y entry": (
        _wide("bar", ["revenue", "revenue"]),
        [{"month": "Jan", "revenue": 1}],
    ),
    "two line measures": (_wide("line", ["churn_pct", "churn_percent"]), _PCT),
    "an authored field label separates them": (
        _wide(
            "bar",
            ["churn_pct", "churn_percent"],
            field_labels={"churn_pct": "Churn rate"},
        ),
        _PCT,
    ),
    "three measures, two colliding": (
        _wide("bar", ["churn_pct", "revenue_usd", "churn_percent"]),
        [{"month": "Jan", "churn_pct": 1, "revenue_usd": 3, "churn_percent": 2}],
    ),
}

_TABLES = {
    "line_joins_missing_periods": _LINES,
    "wide_measure_label_collision": _LABELS,
}
_CASES = [(stem, case) for stem, table in _TABLES.items() for case in sorted(table)]


@pytest.mark.parametrize("mode", MODES)
@pytest.mark.parametrize(("stem", "case"), _CASES)
def test_the_warning_is_what_the_python_detector_gave(
    stem: str, case: str, mode: engine_router.EngineMode
) -> None:
    assert found(_TABLES[stem][case], _CODES[stem], mode) == recorded(stem)[case]
