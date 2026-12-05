"""Opted-in endpoint-label rails on horizontal stacked bars refuse shapes they
cannot anchor.

Horizontal stacked bars get a single label *rail* above the top categorical
row. An author who forces the rail on over a shape it cannot anchor (a center
stack, negative values, a sort column with no numbers) gets a coded chart error
naming the authored path to fix.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.diagnostics import Diagnostic

from ..._engine_render import render_chart_result


def _two_series_two_row_data() -> list[dict[str, Any]]:
    """Two categorical rows × two series. Top-row segments yield obvious midpoints.

    First-occurrence row = "alpha" → top of the chart. In the top row:
        A = 40, B = 60.
    Value ordering (_apply_stacked_bar_z_order default: largest at baseline):
        B at left  0..60   → midpoint 30
        A on right 60..100 → midpoint 80
    Normalize: B mid = 0.30, A mid = 0.80.
    """
    return [
        {"row": "alpha", "value": 40, "series": "A"},
        {"row": "alpha", "value": 60, "series": "B"},
        {"row": "beta", "value": 10, "series": "A"},
        {"row": "beta", "value": 90, "series": "B"},
    ]


def _forced_rail_errors(
    data: list[dict[str, Any]],
    *,
    stack: str,
    sort: dict[str, str] | None = None,
) -> list[Diagnostic]:
    """Chart errors of a horizontal stacked bar whose rail the author forces on."""
    chart: dict[str, Any] = {  # type-state: explicit_any — authored chart YAML
        "type": "bar",
        "x": "row",
        "y": "value",
        "color": "series",
        "style": {
            "orientation": "horizontal",
            "stack": stack,
            "key": {"type": "direct"},
        },
    }
    if sort is not None:
        chart["sort"] = sort
    return render_chart_result(chart, data, width=700.0).chart_errors


def test_non_numeric_sort_raises_when_the_author_opts_in() -> None:
    """The engine steers the default away from a sort column with no numbers.

    An explicit opt-in reaches render, where dbt Charts does not confirm which
    category the sorted axis draws first — so it says so rather than anchoring
    every label on a row the engine may not draw on top.
    """
    [error] = _forced_rail_errors(
        _two_series_two_row_data(),
        stack="zero",
        sort={"by": "row", "order": "desc"},
    )
    assert error.code == "ERR-ENDPOINT-LABELS-UNORDERABLE-SORT"
    assert "carrying numeric values" in error.message


def test_center_stack_with_an_opted_in_rail_raises_a_registered_code() -> None:
    """An author who forces the rail on over a center stack gets a coded error
    whose fix names the full authored path, not the ERR-INTERNAL fallback."""
    [error] = _forced_rail_errors(_two_series_two_row_data(), stack="center")
    assert error.code == "ERR-ENDPOINT-LABELS-CENTER-STACK"
    assert "style.key.type" in error.message


def test_negative_values_with_an_opted_in_rail_raise_a_registered_code() -> None:
    data = [
        {"row": "a", "series": "A", "value": 10},
        {"row": "a", "series": "B", "value": -4},
    ]
    [error] = _forced_rail_errors(data, stack="zero")
    assert error.code == "ERR-ENDPOINT-LABELS-NEGATIVE-STACK"
    assert "style.key.type" in error.message
