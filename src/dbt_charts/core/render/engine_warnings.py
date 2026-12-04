"""The warnings a render raises, relayed from the engine's finished diagnostics.

The engine words each warning, anchors it in the board file and folds the findings that span placements
or columns (`libs/chart-svg/engine/src/finish.rs`); this turns each into a `Diagnostic` and holds the list
for the render in progress.
"""

from __future__ import annotations

import contextvars
from collections.abc import Collection, Generator, Sequence
from contextlib import contextmanager
from dataclasses import dataclass

from dbt_charts import _engine
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic, RelatedLocation
from dbt_charts.core.diagnostics.registry import REGISTRY
from dbt_charts.core.render.errors import RenderError


@dataclass
class EngineWarnings:
    """The warnings of this render; `None` until a route records them."""

    found: list[Diagnostic] | None = None


_sinks: contextvars.ContextVar[EngineWarnings | None] = contextvars.ContextVar(
    "engine_warnings_sink", default=None
)


@contextmanager
def collect_engine_warnings() -> Generator[EngineWarnings]:
    sink = EngineWarnings()
    token = _sinks.set(sink)
    try:
        yield sink
    finally:
        _sinks.reset(token)


def warning_of(wire: _engine.FinishedDiagnostic) -> Diagnostic:
    """The `Diagnostic` for one finished warning of the engine."""
    if wire["message"] is None:
        raise RenderError.from_code(
            ERR_INTERNAL,
            message=f"the engine finished {wire['code']} with no message",
        )
    return Diagnostic.from_code(
        REGISTRY.get(wire["code"]),
        message=wire["message"],
        fix=wire["fix"],
        chart=wire["chart"],
        path=wire["path"],
        field=wire["field"],
        related=tuple(
            RelatedLocation(path=related["path"], message=related["message"])
            for related in wire["related"]
        ),
    )


def record_engine_warnings(
    diagnostics: Sequence[_engine.FinishedDiagnostic], skipping: Collection[str | None]
) -> None:
    """Record the warnings among `diagnostics` for the render in progress, bar those of the
    charts `skipping` names (a chart's error is its card, published apart); a no-op outside a collecting render."""
    sink = _sinks.get()
    if sink is not None:
        sink.found = [
            warning_of(d)
            for d in diagnostics
            if d["code"].startswith("WARN-") and d["chart"] not in skipping
        ]
