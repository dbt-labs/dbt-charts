"""Per-render variable context: the scoped values a render-time decision reads.

Stage: RENDER
Purpose: Let a render-time decision that depends on the caller's variables (the
dropped names) read them without every caller threading them through.
``renderer.py`` opens the scopes at the render pass's entry point.
"""

from __future__ import annotations

from contextlib import contextmanager
from contextvars import ContextVar
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from collections.abc import Generator


# A chart's legend view lives in the variable `_dct_legend_<chart-id>`; the engine
# (`legend_view.rs`) reads it, and a board's Reset clears it.
LEGEND_VIEW_PREFIX = "_dct_legend_"


# The values a live host dropped because their refreshed options no longer held
# them: the page takes them out of its URL, so a later commit does not carry
# them back.
_DROPPED_VARIABLES: ContextVar[frozenset[str]] = ContextVar(
    "dct_dropped_variables", default=frozenset()
)


@contextmanager
def dropped_variables(names: frozenset[str]) -> Generator[None]:
    """Scope the variable names the host dropped as stale."""
    token = _DROPPED_VARIABLES.set(names)
    try:
        yield
    finally:
        _DROPPED_VARIABLES.reset(token)


def current_dropped_variables() -> frozenset[str]:
    """Variable names the host dropped as stale, for the render in progress."""
    return _DROPPED_VARIABLES.get()
