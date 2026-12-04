"""Area chart endpoint labels: stacked-area anchors and the series-label truncation warning."""

from __future__ import annotations

from ..._engine_render import render_chart_result
from ..test_engine import _warnings


def test_area_negative_values_raise_for_stacked() -> None:
    """Negative values in a stacked area would put the cumulative domain across
    both signs and break the midpoint computation — must raise."""
    rows = [
        {"date": "2024-01-01", "value": 10, "series": "A"},
        {"date": "2024-01-01", "value": -20, "series": "B"},
        {"date": "2024-02-01", "value": 15, "series": "A"},
        {"date": "2024-02-01", "value": 5, "series": "B"},
    ]
    result = render_chart_result(
        {
            "type": "area",
            "x": "date",
            "y": "value",
            "color": "series",
            "style": {"stack": "zero", "key": {"type": "direct"}},
        },
        rows,
        width=700,
    )
    assert "ERR-ENDPOINT-LABELS-NEGATIVE-STACK" in {e.code for e in result.chart_errors}


def test_wide_area_truncation_names_the_y_key_not_the_fold_column() -> None:
    """A wide-form area has no `color:` — its rail labels are the `y:` measures.

    Regression: the truncation warning named the fold-generated column, so it read
    "from '__df_wide_measure_label'" and anchored on a `color` key the author never wrote.
    """
    long_measure = (
        "enterprise_cloud_data_integration_platform_north_america_west"
        "_extended_reporting_region_total_across_all_fiscal_quarters"
    )
    rows = [
        {"date": "2024-01-01", long_measure: 100, "costs": 80},
        {"date": "2024-02-01", long_measure: 120, "costs": 90},
    ]
    chart = {"type": "area", "query": "q", "x": "date", "y": [long_measure, "costs"]}
    message = _warnings(chart, rows, width=600, height=320)[
        "WARN-SERIES-LABEL-TRUNCATED"
    ].message
    assert "from 'y'" in message
    # Humanized (field_title), matching the rail's own rendered text
    # and the wide chart's y-axis title for the same measure -- not the raw
    # column name.
    assert "Enterprise cloud data integration platform north america west" in message
