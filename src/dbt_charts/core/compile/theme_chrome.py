"""A built-in theme's page-level colors and type, as `_engine.theme_chrome_json` returns them.

What a host paints its own pages with (the dev server's intro and error pages, the nav strip)
where no board is compiled. Not a class the engine builds.
"""

from __future__ import annotations

import json

# pydantic reads these on Python 3.11, which accepts only typing_extensions' TypedDict.
from typing_extensions import TypedDict

from dbt_charts import _engine
from dbt_charts.core.compile.config import get_default_theme_name


class ThemeChrome(TypedDict):
    background: str
    accent: str
    font_family: str
    font_color: str
    #: `variables.font.color`.
    muted: str
    border_color: str
    border_radius: float
    tooltip_radius: float
    #: The categorical palette's first color.
    brand: str
    #: The single-series palette's first color.
    single_series_ink: str
    input_background: str
    input_border_color: str
    input_border_dashed: bool


def theme_chrome(theme: str | None) -> ThemeChrome:
    """The built-in theme *theme* resolved alone; the default theme where a board names none."""
    return json.loads(
        _engine.theme_chrome_json(get_default_theme_name() if theme is None else theme)
    )
