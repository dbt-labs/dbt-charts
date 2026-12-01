"""The endpoint-label rail detector must map each degradation cause to the
warning that honestly names it.

`WARN-ENDPOINT-LABEL-GAP-OVERFLOW` is a height problem (more height helps); `WARN-ENDPOINT-LABEL-RAIL-TIED` is a data
problem (every series ends on one value — height cannot change it). One overloaded
code blamed height for both, telling authors to grow a chart that was already tall
enough. The engine raises the code that names the cause; the detector words each from the
engine's own params and reads no board.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_ENDPOINT_LABEL_GAP_OVERFLOW,
    WARN_ENDPOINT_LABEL_RAIL_OVERFLOW,
    WARN_ENDPOINT_LABEL_RAIL_TIED,
    WarningCode,
)
from dbt_charts.core.render.warnings import (
    WarningContext,
    endpoint_label_gap_overflow as detector,
)

from ...core._board_utils import make_test_resolved_board


def _ctx(code: WarningCode, **params: object) -> WarningContext:
    return WarningContext(
        board_spec=make_test_resolved_board(),
        chart_results={},
        geometry_warnings={
            "c1": {
                code.code: [
                    {"chart_id": "c1", "series_count": 5, "gap_px": 18.0, **params}
                ]
            }
        },
    )


def test_gap_overflow_is_the_height_code() -> None:
    diags = detector.detect(_ctx(WARN_ENDPOINT_LABEL_GAP_OVERFLOW))
    assert [(d.code, d.chart) for d in diags] == [
        (WARN_ENDPOINT_LABEL_GAP_OVERFLOW.code, "c1")
    ]
    assert diags[0].path == "charts.c1.style.key.direct"
    assert "5 endpoint labels needing 18px" in diags[0].message


def test_rail_tied_is_the_data_code() -> None:
    diags = detector.detect(_ctx(WARN_ENDPOINT_LABEL_RAIL_TIED))
    assert [d.code for d in diags] == [WARN_ENDPOINT_LABEL_RAIL_TIED.code]


def test_rail_overflow_is_the_dropped_code() -> None:
    diags = detector.detect(
        _ctx(
            WARN_ENDPOINT_LABEL_RAIL_OVERFLOW,
            dropped_count=2,
            dropped_series=["s3", "s4"],
        )
    )
    assert [d.code for d in diags] == [WARN_ENDPOINT_LABEL_RAIL_OVERFLOW.code]
    assert "2 of 5" in diags[0].message
