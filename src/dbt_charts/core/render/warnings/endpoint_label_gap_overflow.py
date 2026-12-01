"""Detector: WARN_ENDPOINT_LABEL_GAP_OVERFLOW, WARN_ENDPOINT_LABEL_RAIL_TIED,
and WARN_ENDPOINT_LABEL_RAIL_OVERFLOW — see their `doc` entries in
`core/diagnostics/codes_render.py`.

Detection rule:
  The engine raises one of the three when the rail's final layout could not
  honor the intended pixel gap, and the code picks the remedy: the gap did not
  fit (fixable with height or fewer series), the series tie (a property of the
  data; height cannot touch it), or labels were dropped from the rail entirely.
  Emitting one code for all three told authors to grow a chart that was already
  tall enough, or hid a dropped label behind "labels are cramped."
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_ENDPOINT_LABEL_GAP_OVERFLOW,
    WARN_ENDPOINT_LABEL_RAIL_OVERFLOW,
    WARN_ENDPOINT_LABEL_RAIL_TIED,
    Diagnostic,
)
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose endpoint-label rail was degraded."""
    return [
        Diagnostic.from_code(
            code,
            chart=chart_id,
            path=f"charts.{chart_id}.style.key.direct",
            message=code.message_template.format(**params),
            fix=code.fix_template,
        )
        for code in (
            WARN_ENDPOINT_LABEL_GAP_OVERFLOW,
            WARN_ENDPOINT_LABEL_RAIL_TIED,
            WARN_ENDPOINT_LABEL_RAIL_OVERFLOW,
        )
        for chart_id, params in engine_warnings(ctx, code)
    ]
