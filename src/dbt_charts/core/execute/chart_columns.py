"""The error for a chart channel naming a column its query's result lacks.

Shared by ``dct validate --warehouse`` (columns from the warehouse's schema)
and render (columns from the rows the chart is about to draw): a channel naming
a column the query does not return plots nothing, so it is an error in both.
"""

from __future__ import annotations

from collections.abc import Collection

from dbt_charts.core.diagnostics import ERR_CHART_COLUMN_NOT_IN_RESULT
from dbt_charts.core.diagnostics.base import DbtChartsError

ChannelColumn = tuple[str, str, str]


def missing_column_error(
    chart_id: str, ref: ChannelColumn, available: Collection[str]
) -> DbtChartsError:
    """The error for a channel whose column the query's result lacks."""
    query_name, channel, column = ref
    return DbtChartsError.from_code(
        ERR_CHART_COLUMN_NOT_IN_RESULT,
        chart=chart_id,
        channel=channel,
        column=column,
        name=query_name,
        columns=sorted(available),
    )
