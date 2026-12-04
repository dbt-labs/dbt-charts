"""A board's or built-in theme's cascaded style, as the engine's `style_facts` returns it.

`style` is the dump a custom template reads (`bind::style_tree`): the resolved cascade with every
token, named font and inherited leaf decided. Hosts read it by path; no style model is rebuilt.
"""

from __future__ import annotations

import json
from typing import Any

# pydantic reads these on Python 3.11, which accepts only typing_extensions' TypedDict.
from typing_extensions import TypedDict

from dbt_charts import _engine
from dbt_charts.core.config import get_default_theme_name


class Tones(TypedDict):
    positive: str
    negative: str
    warning: str
    info: str


class RolePalette(TypedDict):
    name: str
    family: str
    #: Empty for a tone, pattern or line palette, which names no list of stops.
    stops: list[str]


class Swatches(TypedDict):
    #: Each role alias (`ink`) as its hex.
    roles: dict[str, str]
    tones: Tones
    #: Each palette role's bound palette.
    palettes: dict[str, RolePalette]


class LibraryPalette(TypedDict):
    name: str
    stops: list[str]


class LibraryFamily(TypedDict):
    family: str
    palettes: list[LibraryPalette]


def theme_style(
    theme: str | None,
) -> dict[str, Any]:  # type-state: explicit_any — the engine's style dump, read by path
    """The built-in theme *theme* resolved alone, as the style dump; the default theme where None."""
    return json.loads(_engine.theme_style_json(_theme_name(theme)))


def theme_swatches(theme: str | None) -> Swatches:
    """The colors of the built-in theme *theme* resolved alone."""
    return json.loads(_engine.theme_swatches_json(_theme_name(theme)))


def palette_library() -> list[LibraryFamily]:
    """Every shipped categorical, sequential and diverging palette, a categorical one followed by its tiers."""
    return json.loads(_engine.palette_library_json())


def _theme_name(theme: str | None) -> str:
    return get_default_theme_name() if theme is None else theme
