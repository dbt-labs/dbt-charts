"""Detector: WARN_TABLE_TEXT_TRUNCATED — fires when table cell text was cut to fit
its column.

The engine counts the cut cells of each column where it lays the table out; this
detector folds a table's columns into one Diagnostic that points at each.
"""

from __future__ import annotations

from collections import Counter

from dbt_charts.core.diagnostics import (
    WARN_TABLE_TEXT_TRUNCATED,
    Diagnostic,
    RelatedLocation,
)
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per table with truncated text."""
    cut: dict[str, Counter[str]] = {}
    for chart_id, params in engine_warnings(ctx, WARN_TABLE_TEXT_TRUNCATED):
        cut.setdefault(chart_id, Counter())[params["authored_field"]] += params[
            "truncation_count"
        ]
    return [
        Diagnostic.from_code(
            WARN_TABLE_TEXT_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}",
            related=tuple(
                RelatedLocation(
                    path=f"charts.{chart_id}.style.columns.{col}",
                    message=f"{col}: {count} value(s) cut",
                )
                for col, count in counts.items()
            ),
            message=WARN_TABLE_TEXT_TRUNCATED.message_template.format(
                chart_id=chart_id,
                authored_field=", ".join(counts),
                truncation_count=counts.total(),
            ),
            fix=WARN_TABLE_TEXT_TRUNCATED.fix_template,
        )
        for chart_id, counts in cut.items()
    ]
