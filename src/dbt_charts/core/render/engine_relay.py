"""Render-time capture of the engine's warnings no Python detector words.

The engine decides every warning it raises. A code Python's detectors also report is dropped
(`engine.REPORTED_BY_DETECTORS`); every other is relayed whole: its code, the chart it names
and its params, which `warnings/engine_relayed.py` turns into the registry's own message.
"""

from __future__ import annotations

import contextvars
from collections.abc import Generator
from contextlib import contextmanager

from pydantic import BaseModel, ConfigDict

from dbt_charts.core.execute.rows_wire import JsonDict


class RelayedWarning(BaseModel):
    """One warning the engine raised, as it raised it."""

    model_config = ConfigDict(extra="forbid", frozen=True)

    code: str
    chart: str | None  # type-state: optional — a board-level warning names no chart
    params: JsonDict
    # Where the engine anchored it in the board file, and the column it names.
    path: str | None  # type-state: optional — an unanchored warning
    field: str | None  # type-state: optional — a warning naming no column


_sinks: contextvars.ContextVar[tuple[list[RelayedWarning], ...]] = (
    contextvars.ContextVar("engine_relayed_warning_sinks", default=())
)


@contextmanager
def collect_relayed_warnings() -> Generator[list[RelayedWarning]]:
    """Open a fresh sink and yield what is collected into it."""
    collected: list[RelayedWarning] = []
    token = _sinks.set((*_sinks.get(), collected))
    try:
        yield collected
    finally:
        _sinks.reset(token)


def record_relayed_warning(record: RelayedWarning) -> None:
    """Write into the innermost open sink, if any."""
    sinks = _sinks.get()
    if sinks:
        sinks[-1].append(record)
