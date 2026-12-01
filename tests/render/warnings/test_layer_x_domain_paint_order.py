"""Tests for the LAYER_X_DOMAIN_PAINT_ORDER render-warning detector.

The engine declines to reorder a shared x domain whose layer-only categories the base states no
order for, and raises one warning per chart (``WarningContext.geometry_warnings``) carrying the
count, the plural, the sampled values and the x field; the detector words each as a Diagnostic.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LAYER_X_DOMAIN_PAINT_ORDER
from dbt_charts.core.render.warnings import (
    WarningContext,
    layer_x_domain_paint_order as detector,
)

from ...core._board_utils import make_test_resolved_board


def _params(chart_id: str, x_field: str, sample: str, n_new: int) -> dict[str, object]:
    return {
        "chart_id": chart_id,
        "x_field": x_field,
        "sample": sample,
        "n_new": n_new,
        "plural": "y" if n_new == 1 else "ies",
    }


def _ctx(*found: dict[str, object]) -> WarningContext:
    by_chart: dict[str, dict[str, list[dict[str, object]]]] = {}
    for params in found:
        by_chart.setdefault(str(params["chart_id"]), {}).setdefault(
            WARN_LAYER_X_DOMAIN_PAINT_ORDER.code, []
        ).append(params)
    return WarningContext(
        board_spec=make_test_resolved_board(charts={}),
        chart_results={},
        geometry_warnings=by_chart,
    )


def test_reports_the_engines_paint_order_warning() -> None:
    (diag,) = detector.detect(_ctx(_params("c1", "month", "'Feb', 'Apr'", 2)))
    assert diag.code == "WARN-LAYER-X-DOMAIN-PAINT-ORDER"
    assert diag.chart == "c1"
    assert diag.field == "month"
    assert diag.path == "charts.c1.x"
    assert "2 x categories ('Feb', 'Apr')" in diag.message


def test_one_category_reads_singular() -> None:
    (diag,) = detector.detect(_ctx(_params("c1", "region", "'EMEA'", 1)))
    assert "1 x category ('EMEA')" in diag.message


def test_long_layer_contributions_name_the_sample_the_engine_gives() -> None:
    (diag,) = detector.detect(_ctx(_params("c1", "month", "'a', 'b', 'c', …", 5)))
    assert "5 x categories ('a', 'b', 'c', …)" in diag.message


def test_each_chart_gets_its_own_diagnostic() -> None:
    ctx = _ctx(_params("c1", "month", "'Feb'", 1), _params("c2", "region", "'EMEA'", 1))
    assert [d.chart for d in detector.detect(ctx)] == ["c1", "c2"]


def test_silent_when_the_engine_raised_nothing() -> None:
    assert detector.detect(_ctx()) == []
