"""Tick cadence on style.axis_x: ticks.time_unit/step and a bare numeric step.

Thin passthroughs to VL's own cadence properties, chosen by the axis type
the data resolves to:

  temporal     time_unit (+ optional step) -> axis.tickCount: {interval, step}
               count                       -> axis.tickCount: <int>
  quantitative count                       -> axis.tickCount: <int> (advisory)
               step                        -> axis.tickMinStep: <int> (a floor)
  ordinal      neither applies

``time_unit`` uses dbt charts' own calendar-bucketing grain vocabulary
(``year``/``yearquarter``/``yearmonth``/...) — distinct from VL's own
d3-interval vocabulary (``year``/``month``/...) that the old
``ticks.interval`` field spoke directly. The render layer derives the VL
interval name via ``_TEMPORAL_TICK_INTERVAL``.

Model-level gate (Pydantic — raised at authoring/construction time via
DimensionTicksStyle's own ``__constraints__``, no
compile pass needed):
  1. ticks.time_unit + ticks.count together -> ValidationError

Compile-time gate (fires in _bake_cartesian_axes):
  2. ticks.time_unit/step on axis_y -> compile error (measure axis is never
     temporal in dbt charts' cartesian model; DimensionTicksStyle is also
     axis_x-only at the type level, so this is belt-and-suspenders on the
     authored surface)

Render-time gates (data-dependent — vl_type is only known once data resolves
the quantitative/ordinal/temporal fork, see the engine's x-axis builder):
  3. ticks.time_unit/step on an x-axis that resolves to non-temporal
     (ordinal) -> render error, no silent no-op
  4. a bare ticks.step (no time_unit) on an x-axis that resolves to anything
     but quantitative -> render error. Formerly gate 1, enforced in the model;
     it moved here because "is this axis quantitative" is a data-dependent
     answer the model cannot see.
"""

from __future__ import annotations

import pydantic
import pytest

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.errors import CompilationError
from dbt_charts.core.compile.models.chart.normalized import (
    BarChart,
)
from dbt_charts.core.compile.models.style.authored import (
    AxisYStylePatch,
    BarChartStylePatch,
    DimensionTicksStylePatch,
)
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import resolve_style_and_context

_BOARD_STYLE, _BOARD_CTX = resolve_style_and_context(get_theme_style())


def _annual_data(start: int = 1955, end: int = 2025) -> list[dict]:
    """~70 annual points — the domain width editorial 5/10-year cadence targets."""
    return [
        {"year": f"{y}-01-01", "value": 100 + i * 3}
        for i, y in enumerate(range(start, end + 1))
    ]


class TestSchemaField:
    """time_unit/step exist on DimensionTicksStylePatch and flow through the cascade."""

    def test_axis_ticks_style_patch_accepts_time_unit_and_step(self):
        patch = DimensionTicksStylePatch(time_unit="year", step=5)
        assert patch.time_unit == "year"
        assert patch.step == 5


class TestModelValidationGates:
    """Gate 1: the one co-occurrence constraint Pydantic still owns, enforced on the
    compiled ``DimensionTicksStyle`` itself (not its all-Optional Patch —
    ``build_patch_model`` doesn't carry model_validators, so the check fires
    once at the merged theme-tier result, matching ScaleContinuousStyle's
    established convention).
    """

    def test_step_without_time_unit_is_accepted_at_construction(self):
        """A bare ``step`` is the quantitative-axis cadence lever, and whether
        this axis is quantitative is only known once data resolves — so the
        model accepts it and the render gate (TestRenderGate) decides."""
        from dbt_charts.core.compile.models.style.theme import DimensionTicksStyle

        assert DimensionTicksStyle(step=1000).step == 1000

    def test_time_unit_alone_is_valid(self):
        patch = DimensionTicksStylePatch(time_unit="year")
        assert patch.time_unit == "year"
        assert patch.step is None

    def test_time_unit_and_count_together_raises_at_construction(self):
        from dbt_charts.core.compile.models.style.theme import DimensionTicksStyle

        with pytest.raises(pydantic.ValidationError, match="ticks.time_unit"):
            DimensionTicksStyle(time_unit="year", count=8)


class TestCompileGates:
    """Gate 2: axis_y rejection (measure axis is never temporal).

    ``time_unit`` itself is structurally x-only (DimensionTicksStyle is not
    the type of ``AxisYStyle.ticks``) — Pydantic rejects it as an unknown
    field at authoring time, no compile pass needed. ``step`` alone still
    lives on the universal AxisTicksStyle base shared by axis_y, so it's the
    one field this compile-time gate still has to guard.
    """

    def test_time_unit_on_axis_y_ticks_is_rejected_at_authoring(self):
        with pytest.raises(pydantic.ValidationError, match="time_unit"):
            AxisYStylePatch(ticks={"time_unit": "year"})

    def test_step_on_axis_y_raises(self):
        style = BarChartStylePatch(axis_y=AxisYStylePatch(ticks={"step": 5}))
        chart = BarChart(id="bar", type="bar", x="year", y="value", style=style)
        with pytest.raises(CompilationError, match="axis_y"):
            resolve(chart, _annual_data(), chart_style_context=_BOARD_CTX)
