"""Regression coverage for the chart-painted-no-marks guard.

The engine raises ERR-CHART-PAINTED-NO-MARKS when a plotting-family chart's query
returns rows, at least one measure value is genuinely non-zero, and every mark it
drew is degenerate. All-zero measure data is a faithful blank render (the engine
painting exactly what the data said) and must not error. These tests pin: a chart
with one legitimate zero-valued bar among several must not be flagged as fully
blank; an all-zero-valued chart (single- and multi-series) must render without
error; and a time series with non-zero x values but an all-zero measure must render
without error.
"""

from __future__ import annotations

from typing import Any

from ..._engine_render import render_chart_result

_NARROW_COLS_BOARD = """
width: 700
queries:
  q:
    type: values
    rows:
      - {{label: a_fairly_long_label_number_00, n: 10}}
      - {{label: a_fairly_long_label_number_01, n: 20}}
      - {{label: a_fairly_long_label_number_02, n: 30}}
      - {{label: a_fairly_long_label_number_03, n: 40}}
charts:
{charts}
cols:
{cols}
"""


def _paint_errors(
    data: list[dict[str, Any]], chart_type: str = "bar", **chart: Any
) -> list[str]:
    """The ERR-CHART-PAINTED-NO-MARKS codes a one-chart board over `data` raises."""
    result = render_chart_result({"type": chart_type, **chart}, data, width=300)
    return [
        e.code for e in result.chart_errors if e.code == "ERR-CHART-PAINTED-NO-MARKS"
    ]


def test_bar_chart_with_one_zero_valued_bar_among_several_still_renders() -> None:
    """The 'every mark degenerate' quantifier is load-bearing: a single zero bar
    among healthy ones is correct data, not a broken render.
    """
    data = [
        {"cat": "A", "val": 10},
        {"cat": "B", "val": 0},
        {"cat": "C", "val": 5},
    ]
    assert _paint_errors(data, x="cat", y="val") == []


def test_bar_chart_with_every_bar_zero_valued_renders_without_error() -> None:
    """All-zero measure data is a faithful blank render (RJ, 2026-08-05): the
    engine painted exactly what the data said, so this must not error.
    """
    data = [{"cat": "A", "val": 0}, {"cat": "B", "val": 0}]
    assert _paint_errors(data, x="cat", y="val") == []


def test_time_series_all_zero_measure_renders_without_error() -> None:
    """Non-zero x values (dates) with an all-zero measure must not false-positive
    under a crude "any numeric column" scan — the measure channel, not the date
    column, decides.
    """
    data = [
        {"day": "2026-01-01", "val": 0},
        {"day": "2026-01-02", "val": 0},
        {"day": "2026-01-03", "val": 0},
    ]
    assert _paint_errors(data, "line", x="day", y="val") == []


def test_multi_series_one_series_nonzero_still_renders() -> None:
    """One all-zero series among several with real values renders normally."""
    data = [
        {"cat": "A", "val_a": 0, "val_b": 10},
        {"cat": "B", "val_a": 0, "val_b": 5},
    ]
    assert _paint_errors(data, x="cat", y=["val_a", "val_b"]) == []


def test_multi_series_all_series_zero_renders_without_error() -> None:
    """Every series all-zero is still a faithful blank, not a defect."""
    data = [
        {"cat": "A", "val_a": 0, "val_b": 0},
        {"cat": "B", "val_a": 0, "val_b": 0},
    ]
    assert _paint_errors(data, x="cat", y=["val_a", "val_b"]) == []
