"""Detector: the engine's warnings that no other detector words.

``WarningContext.engine_relayed`` holds each warning the engine raised for a code Python's
detectors do not also report; this words each as the compile stage words an engine warning
(`wire_diagnostic`), once per distinct (code, chart, params).
"""

from __future__ import annotations

from dbt_charts import _engine
from dbt_charts.core.compile.engine import wire_diagnostic
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per distinct warning the engine raised for a relayed code."""
    seen: set[str] = set()
    warnings: list[Diagnostic] = []
    for record in ctx.engine_relayed:
        key = record.model_dump_json()
        if key in seen:
            continue
        seen.add(key)
        wire: _engine.CompileDiagnostic = {
            "code": record.code,
            "params": record.params,
            "level": "warning",
            "related": [],
        }
        if record.path is not None:
            wire["path"] = record.path
        elif "path" in record.params:
            wire["path"] = record.params["path"]
        if record.field is not None:
            wire["field"] = record.field
        found = wire_diagnostic(wire)
        warnings.append(found.model_copy(update={"chart": record.chart}))
    return warnings
