"""Detector: WARN_TABLE_COLUMNS_OVERFLOW — fires when a table is wider than the slot it was given.

The engine measures it where it lays the table out and raises the warning; this
detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_TABLE_COLUMNS_OVERFLOW, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one warning per table that could not fit the width it was given."""
    warnings: list[Diagnostic] = []
    for chart_id, params in engine_warnings(ctx, WARN_TABLE_COLUMNS_OVERFLOW):
        message = WARN_TABLE_COLUMNS_OVERFLOW.message_template.format(**params)
        cause = params["cause"]
        if cause is not None:
            word = (
                f"the word {cause['header_word']!r} in its header"
                if cause["header_word"] is not None
                else "a word in its cells"
            )
            message += (
                f" The {cause['column']!r} column cannot go below "
                f"{cause['word_width']:.0f}px: {word} cannot be broken."
            )
        warnings.append(
            Diagnostic.from_code(
                WARN_TABLE_COLUMNS_OVERFLOW,
                chart=chart_id,
                message=message,
                fix=WARN_TABLE_COLUMNS_OVERFLOW.fix_template,
            )
        )
    return warnings
