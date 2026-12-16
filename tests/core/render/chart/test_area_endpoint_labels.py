"""Area chart endpoint labels: stacked-area anchors and the series-label truncation warning."""

from __future__ import annotations

from ..test_engine import _warnings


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
