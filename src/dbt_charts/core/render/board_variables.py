"""Per-render variable context: the scoped values a render-time decision reads.

Stage: RENDER
Purpose: Let a render-time decision that depends on the caller's variables (daterange
preset ids, dropped names) read them without every caller threading them through.
``renderer.py`` opens the scopes at the render pass's entry point.
"""

from __future__ import annotations

from collections.abc import Mapping
from contextlib import contextmanager
from contextvars import ContextVar
from types import MappingProxyType
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from collections.abc import Generator


# Render narrows a preset to its dates, so the id a control commits rides here.
_DATERANGE_PRESETS: ContextVar[Mapping[str, str]] = ContextVar(
    "dct_daterange_presets", default=MappingProxyType({})
)


@contextmanager
def daterange_presets(presets: Mapping[str, str]) -> Generator[None]:
    """Scope the committed preset id of each preset-valued daterange variable."""
    token = _DATERANGE_PRESETS.set(presets)
    try:
        yield
    finally:
        _DATERANGE_PRESETS.reset(token)


def current_daterange_presets() -> Mapping[str, str]:
    """Variable name to committed preset id, for the render in progress."""
    return _DATERANGE_PRESETS.get()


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
