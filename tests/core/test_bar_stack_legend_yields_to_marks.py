"""A stacked bar's legend yields to the marks once it would collapse them.

At a narrow card width, Vega-Lite's ``autosize:fit`` divides the card's total
height between the legend and the plot. Past some series count the legend's
demand leaves nothing for the stacked segments to draw into, and the chart
raises ERR-CHART-PAINTED-NO-MARKS instead of drawing a thin-but-honest stack.
The legend yields, the marks always survive.

In scope only for the one shape that actually collapses this way: a genuine
stack (``stack != "none"`` — a grouped bar subdivides width, not height),
rendered vertically (a horizontal stack's plot height comes from its category
count, not its series count), whose legend has actually moved to a top,
multi-column layout (a side legend costs width, not plot height).

A separate, broader measurement (``plot_height_below_floor``,
``plot_height_floor.py``) also watches narrow cartesian plots, but never
touches any chrome -- it only flags ``WARN-PLOT-HEIGHT-BELOW-MINIMUM`` when
the estimated plot height falls below a calibrated floor. It deliberately
never removes the legend either: for bar, the legend is typically a chart's
only series-naming mechanism, and hiding it with nothing to replace it would
violate the series-naming invariant (``tests/visual/
test_series_naming_invariant.py``). That measurement's own height accounting
still charges the legend's height against its floor; it just never acts on
the result. This file's assertions are unaffected by that measurement's
existence.
"""

from __future__ import annotations

from collections.abc import Iterator
from typing import Any

import pytest

from dbt_charts._engine import CompileError
from dbt_charts.core.config import reset_config

from .._run import planned
from ._engine_render import one_chart_board, render_chart_result

# Calibrated against dbt-charts/tests/visual's case-matrix corpus
# (12-series-x-width.yml) at its 300px "tiny" card width, whose default
# aspect-ratio-derived plot height is 200px (min_height/max_height/aspect_ratio
# defaults: 150/400/1.5). At the tiny tier the legend renders top/compact; the
# boundaries below were measured on a 2-column wrap. Measured with the classifier
# disabled: 18 series (9 rows) draws fine, 19 (10 rows) collapses to
# ERR-CHART-PAINTED-NO-MARKS.
_NARROW_WIDTH = 300.0

# A second, narrower tiny-tier width where aspect_ratio_height's min_height
# clamp floors the estimated plot height at 150px (any width <= 225px lands
# here). A width-only calibration (fitting constants against _NARROW_WIDTH
# alone) previously left this floor band structurally unreachable — required()
# for 13-14 series computed to 149.5, just under the 150px floor, so the
# classifier could never fire below 15 series at any width, while the real
# render already collapses at 13. Measured with the classifier disabled: 12
# series (6 rows) draws fine, 13 (7 rows) collapses.
_FLOOR_WIDTH = 200.0


@pytest.fixture(autouse=True)
def _reset() -> Iterator[None]:
    reset_config()
    yield
    reset_config()


def _stacked_data(series_count: int) -> list[dict[str, str | float]]:
    return [
        {"x_time": month, "series": f"Series {s:02d}", "value": 10 + s}
        for month in ("2024-01-01", "2024-02-01", "2024-03-01")
        for s in range(1, series_count + 1)
    ]


def _wide_measure_fields(measure_count: int) -> list[str]:
    return [f"m{n:02d}" for n in range(1, measure_count + 1)]


def _wide_stacked_data(measure_count: int) -> list[dict[str, str | float]]:
    fields = _wide_measure_fields(measure_count)
    return [
        {"x_time": month, **{field: 10 + i for i, field in enumerate(fields)}}
        for month in ("2024-01-01", "2024-02-01", "2024-03-01")
    ]


def _paints_no_marks(
    data: list[dict[str, Any]], chart: dict[str, Any], width: float
) -> bool:
    result = render_chart_result(chart, data, width=width)
    return any(e.code == "ERR-CHART-PAINTED-NO-MARKS" for e in result.chart_errors)


def _authored_stack(
    legend: dict[str, Any] | None = None, **chart: Any
) -> dict[str, Any]:
    style: dict[str, Any] = {"stack": "zero"}
    if legend is not None:
        style["key"] = {"legend": legend}
    return {"type": "bar", "x": "x_time", "style": style, **chart}


def test_author_narrowed_compact_columns_is_read_by_the_classifier() -> None:
    """The classifier must judge the legend that actually renders, not the
    board-level default. An authored ``style.legend.compact_columns: 1``
    lays the top legend out in a single column — 12 rows for 12 series, not
    the board default's 6 (2 columns) — so the plot collapses at a series
    count the board-default math alone would call safe. Charging the
    classifier the board-level legend (ignoring this override) would keep
    the legend visible while the renderer it actually builds still collapses
    the marks — the exact blank-chart bug this task exists to fix, reached
    through a different authoring path.
    """
    chart = _authored_stack({"compact_columns": 1}, y="value", color="series")
    assert not _paints_no_marks(_stacked_data(12), chart, _NARROW_WIDTH)


def test_twenty_five_series_at_narrow_card_draws_marks_with_real_height() -> None:
    """End-to-end: the actual render must not hit ERR-CHART-PAINTED-NO-MARKS."""
    chart = _authored_stack({"compact_columns": 2}, y="value", color="series")
    assert not _paints_no_marks(_stacked_data(25), chart, _NARROW_WIDTH)


def test_a_fitted_legend_yields_when_every_entry_and_the_subtitle_are_charged() -> None:
    """25 entries in the default fitted wrap draw 9 rows, past limit's
    20, under a card whose subtitle takes three lines. Charging either fewer
    entries or the whole card leaves the legend up and the stack blank."""
    subtitle = (
        "Monthly cost for every series, stacked by the series that spent it, "
        "with the smallest spenders at the top of each bar and the largest "
        "at the bottom so the totals read from the axis."
    )
    chart = _authored_stack(y="value", color="series", subtitle=subtitle)
    assert not _paints_no_marks(_stacked_data(25), chart, _NARROW_WIDTH)


def test_wide_measure_stacked_bar_at_narrow_card_draws_marks_with_real_height() -> None:
    """A wide bar (``y: [m01..m25]``, no ``color:``) folds its measures into a
    color channel at render and gets a full legend — one entry per measure —
    via ``fold_wide_measures``. The classifier must charge that legend the
    same way it would a ``color:``-driven one: reading ``normalized.color``
    alone (``None`` here) and falling back to 0 entries reproduces the
    original blank-chart bug on this first-class authoring form.
    """
    measure_count = 25
    chart = _authored_stack(y=_wide_measure_fields(measure_count))
    data = _wide_stacked_data(measure_count)
    assert not _paints_no_marks(data, chart, _NARROW_WIDTH)


def test_fourteen_series_at_floor_width_draws_marks_with_real_height() -> None:
    """End-to-end regression at the floor-width tier: with the old width-only
    calibration this was an unreachable band — the classifier never yielded
    below 15 series at any width, so this chart rendered
    ERR-CHART-PAINTED-NO-MARKS with the legend still (uselessly) attached.
    """
    chart = _authored_stack({"compact_columns": 2}, y="value", color="series")
    assert not _paints_no_marks(_stacked_data(14), chart, _FLOOR_WIDTH)


def test_zero_compact_columns_fails_loudly_instead_of_dividing_by_zero() -> None:
    """The classifier divides legend entries by compact_columns
    (``ceil(entries / legend_columns)``); an authored ``compact_columns: 0``
    must be rejected at compile time, not reach that division.
    """
    board = one_chart_board(
        _authored_stack({"compact_columns": 0}, y="value", color="series"),
        _stacked_data(12),
    )
    with pytest.raises(CompileError, match="compact_columns"):
        planned(board)
