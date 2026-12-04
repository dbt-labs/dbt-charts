"""Endpoint-label rail width follows the measured label text, never a fixed field.

The rail may claim only a fraction of the chart's width, so a name longer than that is cut
and reported; names that fit are not. No pixel values are pinned.
"""

from __future__ import annotations

from typing import Any

from ..test_engine import _warnings

_CODE = "WARN-SERIES-LABEL-TRUNCATED"
_POINTS = [("2024-01-01", 100), ("2024-02-01", 120), ("2024-03-01", 140)]


def _rail_warnings(series_names: list[str]) -> dict[str, Any]:
    chart = {
        "type": "line",
        "query": "q",
        "x": "date",
        "y": "value",
        "color": "series",
        "style": {"key": {"type": "direct"}},
    }
    rows = [
        {"date": date, "value": value, "series": name}
        for name in series_names
        for date, value in _POINTS
    ]
    return _warnings(chart, rows, width=600, height=300)


def test_truncating_labels_reports_the_full_series_names() -> None:
    """The engine's warning names every series the cap cut, with full text."""
    long_name = "Enterprise Cloud Data Platform " + "x" * 69
    # An unbreakable name is cut even without its value, so the values stay.
    message = _rail_warnings([long_name, "B"])[_CODE].message
    assert "'color'" in message
    assert repr(long_name) in message


def test_labels_within_the_cap_are_not_reported() -> None:
    """Series names that fit are not reported as truncated."""
    assert _CODE not in _rail_warnings(["Revenue", "Costs"])
