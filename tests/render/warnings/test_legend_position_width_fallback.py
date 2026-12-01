"""Tests for the LEGEND_POSITION_WIDTH_FALLBACK render-warning detector.

The engine decides the fallback where it lays the legend out (a card in the tiny
width tier forces a non-top key to the top, or `key.type: direct` off the rail) and
raises one warning per placement (``WarningContext.geometry_warnings``); the detector
turns each into a Diagnostic at the chart's ``style.key``. Raising it from a real render
is covered by ``tests/core/render/test_engine.py``.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LEGEND_POSITION_WIDTH_FALLBACK
from dbt_charts.core.render.warnings import (
    WarningContext,
    legend_position_width_fallback as detector,
)

from ...core._board_utils import make_test_resolved_board


def _params(authored: str, resolved: str = "top") -> dict[str, object]:
    return {"chart_id": "c1", "authored_edge": authored, "resolved_edge": resolved}


def _ctx(*found: dict[str, object]) -> WarningContext:
    return WarningContext(
        board_spec=make_test_resolved_board(charts={}),
        chart_results={},
        geometry_warnings={
            "c1": {WARN_LEGEND_POSITION_WIDTH_FALLBACK.code: list(found)}
        },
    )


def test_an_authored_edge_the_card_cannot_hold_names_both_edges() -> None:
    (warning,) = detector.detect(_ctx(_params("key.legend.position.edge: bottom")))
    assert warning.code == WARN_LEGEND_POSITION_WIDTH_FALLBACK.code
    assert warning.chart == "c1"
    assert warning.path == "charts.c1.style.key"
    assert warning.field == "key"
    assert warning.message == (
        "Chart 'c1' authored `key.legend.position.edge: bottom`, but a card this "
        "narrow cannot hold that placement, so the legend was placed on the `top` "
        "edge instead."
    )
    assert warning.fix is not None


def test_a_direct_key_names_the_key_type() -> None:
    (warning,) = detector.detect(_ctx(_params("key.type: direct", "top")))
    assert "authored `key.type: direct`" in warning.message


def test_nothing_recorded_yields_nothing() -> None:
    ctx = WarningContext(
        board_spec=make_test_resolved_board(charts={}),
        chart_results={},
        geometry_warnings={},
        bound_diagnostics=[],
    )
    assert detector.detect(ctx) == []
