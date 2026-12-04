"""Whether each cartesian chart a render drew is horizontal, by public chart id: the engine's answer, which a host
that grades a render reads. A bar whose style leaves its orientation to the rows is decided only by the draw."""

from __future__ import annotations

import contextvars
from collections.abc import Generator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass


@dataclass
class DrawnOrientations:
    """The orientations of this render; `None` until the engine draws."""

    horizontal: dict[str, bool] | None = None


_sinks: contextvars.ContextVar[DrawnOrientations | None] = contextvars.ContextVar(
    "drawn_orientations_sink", default=None
)


@contextmanager
def collect_drawn_orientations() -> Generator[DrawnOrientations]:
    sink = DrawnOrientations()
    token = _sinks.set(sink)
    try:
        yield sink
    finally:
        _sinks.reset(token)


def record_drawn_orientations(horizontal: Mapping[str, bool]) -> None:
    """The engine drew the board: record each cartesian chart's orientation for the render in progress."""
    sink = _sinks.get()
    if sink is not None:
        sink.horizontal = dict(horizontal)
