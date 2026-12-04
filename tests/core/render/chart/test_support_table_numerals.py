"""Shared-scale magnitude handling on the support_table strip.

A strip row declares its unit once, on the first cell it actually draws, and
leaves the rest bare — the ANCHOR half of ``core/text/numeral_scale.py``, which
until now only the vertical ruler used.
"""

from __future__ import annotations

import re

import pytest

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.diagnostics.codes_compile import (
    ERR_SUPPORT_TABLE_LABEL_IGNORED,
)
from dbt_charts.core.render.render_result import RenderResult

from ..._engine_render import render_chart_result, render_chart_svg
from ..test_engine import _warnings

# --- Decimal-point alignment on a plain trim-`f` column ---


# --- CRITICAL 1: format provenance gate ---


# --- Fix 1: raw d3 specs now anchor (provenance gate removed) ---


# --- Fix 2: predefined-name formats now anchor on left-oriented axes too ---
# (orientation gate removed; provenance gate -- predefined names only -- kept)


# --- Fix 3: tier_distance refusal parity with table ---


# --- SVG integration: verify the unit fires in the actual rendered output ---


def test_raw_spec_does_not_paint_anchored_unit_in_svg():
    """A raw d3 spec must NOT anchor in the actual SVG output -- repeats per-cell."""
    svg = render_chart_svg(
        {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "support_table": {
                "entries": [{"source": "revenue", "format": "$,.3s", "label": "Rev"}]
            },
            "style": {"orientation": "vertical"},
        },
        [
            {"month": "Jan", "revenue": 441e6},
            {"month": "Feb", "revenue": 448e6},
            {"month": "Mar", "revenue": 456e6},
        ],
        width=600,
    )
    # A raw spec never anchors: d3 picks its own SI tier per cell ("M"), and
    # the house "m" narrative suffix -- only ever emitted by the anchor path
    # -- must not appear anywhere.
    assert not re.search(r">[^<]*\dm<|>m<", svg), (
        "a raw d3 spec must not anchor; 'm' should never appear for a raw literal"
    )


_OVERFLOW = "WARN-SUPPORT-TABLE-CELL-OVERFLOW"


def _strip_warnings(
    shares: list[float], extra_entries: list[dict[str, str]] | None = None
) -> dict[str, Diagnostic]:
    chart = {
        "type": "bar",
        "query": "q",
        "x": "month",
        "y": "share",
        "support_table": {
            "entries": [
                *(extra_entries or []),
                {"source": "share", "format": "percent_whole"},
            ]
        },
        "style": {"orientation": "vertical"},
    }
    data = [
        {"month": f"m{i:02d}", "share": v, "big": 1000.0 + i}
        for i, v in enumerate(shares)
    ]
    return _warnings(chart, data, width=600, height=320)


def test_cells_wider_than_their_band_warn_of_an_overflow() -> None:
    """27 bands in 600px leave ~22px each; "142" plus padding needs far more."""
    assert _OVERFLOW in _strip_warnings([1.42] * 27)


def test_cells_that_fit_their_band_are_silent() -> None:
    assert _OVERFLOW not in _strip_warnings([0.03, 0.05, 0.07])


def _per_series_label_result(orientation: str, stack: str | None) -> RenderResult:
    style: dict = {"orientation": orientation}
    if stack:
        style["stack"] = stack
    return render_chart_result(
        {
            "type": "bar",
            "x": "month",
            "y": "share",
            "color": "seg",
            "support_table": {"entries": [{"per_series": "share", "label": "Mine"}]},
            "style": style,
        },
        [
            {"month": m, "seg": s, "share": 0.1}
            for m in ("a", "b", "c")
            for s in ("x", "y")
        ],
        width=600,
    )


@pytest.mark.parametrize(
    ("orientation", "stack"),
    [("vertical", None), ("vertical", "zero"), ("horizontal", "zero")],
)
def test_per_series_label_is_rejected_where_series_name_the_rows(orientation, stack):
    """A strip row or stacked-bar column is named by its series; a label is ignored."""
    error = _per_series_label_result(orientation, stack).board_error
    assert error is not None
    assert error.code == ERR_SUPPORT_TABLE_LABEL_IGNORED.code
    assert re.search(r"per_series: 'share'.*label", error.message)


def test_per_series_label_still_names_a_grouped_bar_column():
    result = _per_series_label_result("horizontal", None)
    assert not result.chart_errors
    assert "Mine" in result.output


def test_cells_that_run_together_warn_of_an_overflow() -> None:
    """40 bands leave ~13px: two-digit cells, right-aligned, no longer clear each other."""
    assert _OVERFLOW in _strip_warnings([0.55] * 40)


@pytest.mark.parametrize("orientation", ["vertical", "horizontal"])
def test_by_measure_label_is_never_rejected(orientation):
    """by_measure names its single row, so the label is always read."""
    result = render_chart_result(
        {
            "type": "bar",
            "x": "month",
            "y": "share",
            "color": "seg",
            "support_table": {
                "entries": [
                    {"per_series": "share", "by_measure": True, "label": "Mine"}
                ]
            },
            "style": {"orientation": orientation, "stack": "zero"},
        },
        [{"month": m, "seg": "x", "share": 0.1} for m in ("a", "b")],
        width=600,
    )
    assert not result.chart_errors


def test_a_wide_row_and_a_percent_anchor_in_different_rows_do_not_add_up():
    """The widest bare cell (an integer row) and the "%" anchor belong to
    different rows; each row clears its own neighbors, so nothing warns.
    """
    warnings = _strip_warnings(
        [0.03] * 13, extra_entries=[{"source": "big", "format": ",d"}]
    )
    assert _OVERFLOW not in warnings
