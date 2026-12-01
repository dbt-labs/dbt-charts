"""The finished diagnostics the engine's bind raises about a board, relayed once per render.

The engine's whole-board draw returns them with its warnings; a board it does not draw (the `legacy`
mode, a refusal) gets them from `_engine.bind_diagnostics`, so every route reports the same ones.
`WarningContext.bound_diagnostics` carries the result to the detectors, which only relay them.
"""

from __future__ import annotations

import contextvars
from collections.abc import Generator
from contextlib import contextmanager
from dataclasses import dataclass
from typing import Any

from dbt_charts import _engine

# The codes the bind decides and the host relays from `WarningContext.bound_diagnostics`.
BOUND_CODES = frozenset(
    {
        "WARN-ANNOTATION-NOTHING-DRAWN",
        "WARN-AXIS-POSITION-NOT-APPLIED",
        "WARN-BAR-CATEGORY-TICKS",
        "WARN-BAR-CENTERED-NO-BASELINE",
        "WARN-CATEGORY-COLOR-PIN-UNSEEN",
        "WARN-DIRECT-OVERLAY-X-UNSEEN",
        "WARN-DUAL-AXIS-COMPETING-SCALES",
        "WARN-GRADIENT-HINGE-MISMATCH",
        "WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH",
        "WARN-LAYER-DATA-OUTSIDE-DOMAIN",
        "WARN-LEGEND-VALUES-UNRESOLVED",
        "WARN-LOCAL-TIME-LABEL-EXPR-ON-BUCKETED-AXIS",
        "WARN-LOW-TEXT-CONTRAST",
        "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE",
        "WARN-PALETTE-UNSUPPORTED",
        "WARN-PIE-DOMINANT-SEGMENT",
        "WARN-PLOT-HEIGHT-BELOW-MINIMUM",
        "WARN-QUERY-RESULT-TRUNCATED",
        "WARN-REDUNDANT-ENCODING",
        "WARN-SCATTER-STACKED-IN-COLUMNS",
        "WARN-SERIES-LABELS-REPEAT-WORD",
        "WARN-TREND-ON-BARS",
        "WARN-VARIABLE-BUTTONS-OVERFLOW",
        "WARN-Y-ENCODING-MOSTLY-NULL",
        "WARN-QUERY-RETURNED-ZERO-ROWS",
        "WARN-TEMPORAL-SINGLE-POINT",
        "WARN-TOO-MANY-COLOR-CATEGORIES",
        "WARN-TOO-MANY-X-CATEGORIES",
        "WARN-WIDE-MEASURE-LABEL-COLLISION",
    }
)


@dataclass(frozen=True)
class BoundRelated:
    path: str | None
    message: str


@dataclass(frozen=True)
class BoundDiagnostic:
    """One finished diagnostic as the engine raised it (`_engine.CellDiagnostic`). A dataclass, not a
    TypedDict: pydantic refuses `typing.TypedDict` on Python 3.11, and `WarningContext` holds these."""

    code: str
    params: dict[str, Any]  # type-state: explicit_any — engine warning params
    chart: str | None
    path: str | None
    related: tuple[BoundRelated, ...]
    field: str | None


@dataclass
class BoundDiagnostics:
    """The bind's diagnostics for this render; `None` until a route records them."""

    found: list[BoundDiagnostic] | None = None


_sinks: contextvars.ContextVar[BoundDiagnostics | None] = contextvars.ContextVar(
    "bound_diagnostics_sink", default=None
)


@contextmanager
def collect_bound_diagnostics() -> Generator[BoundDiagnostics]:
    sink = BoundDiagnostics()
    token = _sinks.set(sink)
    try:
        yield sink
    finally:
        _sinks.reset(token)


def record_bound_diagnostics(found: list[_engine.CellDiagnostic]) -> None:
    """Record the bind's diagnostics for the render in progress; a no-op outside a collecting render."""
    sink = _sinks.get()
    if sink is not None:
        sink.found = [
            BoundDiagnostic(
                code=d["code"],
                params=d["params"],
                chart=d["chart"],
                path=d["path"],
                related=tuple(
                    BoundRelated(path=r["path"], message=r["message"])
                    for r in d["related"]
                ),
                field=d["field"],
            )
            for d in found
            if d["code"] in BOUND_CODES
        ]


def bound_diagnostics_wanted() -> bool:
    """Whether the render in progress collects the bind's diagnostics and no route has recorded them yet."""
    sink = _sinks.get()
    return sink is not None and sink.found is None
