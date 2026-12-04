"""TDD tests for the band-aware ``step`` curve + ``connect`` toggle on line marks.

On a categorical (nominal/ordinal) x-axis, ``curve: step`` draws a full-band-width
plateau per x-value (a target overlay that spans the bars it compares against),
instead of VL's native centered ``step`` which anchors line points at band
centers. The render layer implements this by doubling each row to the band's two
edges via an ``xOffset`` point scale (range ``[0, bandwidth('x')]``) — VL has no
per-row ``bandPosition``, so the band-spanning lives in an ``xOffset`` channel
bound to a synthetic edge column. VL itself only ever sees a ``step-after``
interpolation over the doubled rows, so the categorical x-domain is never
expanded (the axis stays clean).

On a continuous (temporal/quantitative) x-axis, ``curve: step`` is NOT
band-aware — it falls straight through to Vega-Lite's own native ``step``
interpolate over the un-doubled rows. No row doubling, no error.

``connect: false`` (band mode only) adds a ``detail`` channel keyed on the x
field so each band is its own path — disconnected plateaus, no vertical
bridges (the bullet-chart target-marker pattern) — and insets the xOffset
range so adjacent plateaus at a similar y don't optically weld into one bar.
"""

from __future__ import annotations

import pytest

from dbt_charts.core.config import reset_config
from dbt_charts.core.diagnostics.codes_compile import (
    ERR_AREA_STACKED_STROKE_INCOMPLETE,
)
from dbt_charts.core.diagnostics.codes_render import (
    ERR_BAND_STEP_MULTI_METRIC,
    ERR_STEP_BAND_MULTI_SERIES,
)

from ..._engine_render import render_chart_result


@pytest.fixture(autouse=True)
def reset():
    reset_config()
    yield
    reset_config()


# 6 bands so plateaus + jumps are unambiguous.
BARS = [
    {"month": "Jan", "actual": 30, "target": 45},
    {"month": "Feb", "actual": 55, "target": 45},
    {"month": "Mar", "actual": 20, "target": 50},
    {"month": "Apr", "actual": 45, "target": 50},
    {"month": "May", "actual": 38, "target": 40},
    {"month": "Jun", "actual": 60, "target": 40},
]
# Numeric x → quantitative (continuous), one of the two non-band VL types.
CONTINUOUS = [
    {"day": 1, "actual": 30, "target": 45},
    {"day": 2, "actual": 55, "target": 45},
    {"day": 3, "actual": 20, "target": 50},
]
# ISO-date-shaped x (a typical monthly series), distinct from BARS's plain
# "Jan"/"Feb" labels. Regression fixture for the line/area-always-temporal
# branch colliding with step-band's band-x requirement.
MONTHLY_DATES = [
    {"month": "2024-01-01", "actual": 30, "target": 45},
    {"month": "2024-02-01", "actual": 55, "target": 45},
    {"month": "2024-03-01", "actual": 20, "target": 50},
]


# ── curve: step on a temporal/quantitative x falls through to plain VL step ───


# ── connect on a non-band curve is a no-op ────────────────────────────────────


# ── Standalone (non-layered) line/area support band-aware step ───────────────


# ── Regression: ISO-date x must still band for a step curve on line/area ──────


# ── connect: false inset vs connect: true full bandwidth ──────────────────────


# ── stroke-linecap: disconnected plateaus end flush at the band edge ──────────
#
# A disconnected band-step draws one flat sub-path per band, so a round cap
# overhangs BOTH ends of every plateau by half the stroke width — eating the
# gap the connect:false inset exists to create. Connected steps keep round:
# there the cap touches only the two outer ends of one continuous path, and
# the staircase corners are strokeJoin. Both values are theme-declared
# (marks.line.stroke.cap / marks.line.disconnected_cap); the emitter only
# selects between them.


def test_stacked_stroke_without_cap_or_join_raises():
    """The guard for the wholesale replace. A stacked recipe that omits cap or
    join would silently drop the SVG attributes; this must fail loudly at
    resolve rather than render a spiked perimeter."""
    # `cap: auto` leaves the stacked recipe without a cap, the state the guard names.
    result = render_chart_result(
        {
            "type": "area",
            "x": "month",
            "y": "target",
            "style": {
                "stack": "zero",
                "marks": {"area": {"stacked": {"stroke": {"cap": "auto"}}}},
            },
        },
        BARS,
    )
    assert ERR_AREA_STACKED_STROKE_INCOMPLETE.code in {
        d.code for d in result.chart_errors
    }


# ── band-aware step on a multi-metric (y: [...]) chart raises (no silent degrade)


@pytest.mark.parametrize("family", ["line", "area"])
def test_step_on_band_x_multi_metric_chart_raises(family):
    # Multi-metric charts do not apply the band-doubling transform. Without a
    # guard the curve→step swap would silently degrade to a plain centered step;
    # assert it is reported instead.
    result = render_chart_result(
        {
            "type": family,
            "x": "month",
            "y": ["actual", "target"],
            "style": {"marks": {family: {"curve": "step"}}},
        },
        BARS,
    )
    assert ERR_BAND_STEP_MULTI_METRIC.code in {d.code for d in result.chart_errors}


# ── band-aware step + a multi-series color encoding raises (no mis-grouped render)

MULTI_SERIES = [
    {"month": "Jan", "value": 30, "series": "A"},
    {"month": "Jan", "value": 20, "series": "B"},
    {"month": "Feb", "value": 40, "series": "A"},
    {"month": "Feb", "value": 25, "series": "B"},
]


@pytest.mark.parametrize("family", ["line", "area"])
def test_step_on_band_x_with_multi_series_color_raises(family):
    # The per-band xOffset/detail grouping assumes a single series; a data-driven
    # color split would render mis-grouped silhouettes. Fail fast instead.
    result = render_chart_result(
        {
            "type": family,
            "x": "month",
            "y": "value",
            "color": "series",
            "style": {"marks": {family: {"curve": "step"}}},
        },
        MULTI_SERIES,
    )
    assert ERR_STEP_BAND_MULTI_SERIES.code in {d.code for d in result.chart_errors}


# ── Non-band area curve emits interpolate on fill + top-edge line ────────────


# ── Standalone area halo path: fill marks must also carry the step interpolate ─


# ─────────────────────────────────────────────────────────────────────────────
# Render-v2 parity: the v2 emitter stack must produce the same band-spanning,
# bar-centering, and tooltip behavior as the direct entry point above.
# ─────────────────────────────────────────────────────────────────────────────


# ─────────────────────────────────────────────────────────────────────────────
# Per-layer-query overlay is painted in authored order: layers[0] paints
# first (behind), the base chart's own series always paints first of all —
# the authored order is the z-order, the emitter never reorders layers. See
# render/chart/AGENTS.md's "Paint order is a dbt charts contract".
# ─────────────────────────────────────────────────────────────────────────────


# ── stroke-dasharray: disconnected plateaus fit whole dashes to the band ──────
#
# Each disconnected plateau is its own path, so SVG restarts the dash phase on
# every one. The authored period is pixels but the plateau length is
# ``bandwidth('x') * disconnected_width``, so a literal dasharray leaves a stub
# at the right edge. The emitter rewrites it as a Vega expression fitted to N
# dashes + N-1 gaps: ink at both plateau edges.
