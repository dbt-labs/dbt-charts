"""Render-time capture of the lines the engine adds to a board's plain-text rendering.

The engine decides them (a static multi-page table's pagination line) and hands them over finished; the text
format places each verbatim under its chart. The sink is a ``ContextVar`` set around the draw, as the other
render captures are; recording is a no-op when none is open (formats that never draw a table).
"""

from __future__ import annotations

import contextvars
from collections.abc import Generator, Sequence
from contextlib import contextmanager

# Stack of active collection sinks (innermost last); a stack so nested renders each collect their own.
_sinks: contextvars.ContextVar[tuple[dict[str, list[str]], ...]] = (
    contextvars.ContextVar("table_text_line_sinks", default=())
)


@contextmanager
def collect_table_text_lines() -> Generator[dict[str, list[str]]]:
    """Open a fresh sink for the duration of a render; yield the collected map (chart id to lines)."""
    collected: dict[str, list[str]] = {}
    token = _sinks.set((*_sinks.get(), collected))
    try:
        yield collected
    finally:
        _sinks.reset(token)


def record_table_text_lines(chart_id: str, lines: Sequence[str]) -> None:
    """Record a chart's lines into the innermost open sink, replacing an earlier draw's; a chart with none is absent."""
    sinks = _sinks.get()
    if sinks and lines:
        sinks[-1][chart_id] = list(lines)
