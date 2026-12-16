"""Core-owned chart hover interactivity runtime."""

from __future__ import annotations

import json
from functools import cache
from importlib.resources import files

from dbt_charts.core.render.comment_stripping import strip_js_comments
from dbt_charts.core.text.board_text import NULL_DISPLAY


@cache
def hover_runtime_source() -> str:
    """The chart hover runtime, as JS for a host to ship in its page.

    One static script for every board: the theme values it needs ride on the
    board root as data attributes the engine writes, read at mount.
    ``NULL_DISPLAY`` is a package constant, not a theme value, so it is the one
    substitution left — made once and cached, like the controls runtime.
    """
    script = (
        files("dbt_charts.core.render")
        / "templates"
        / "scripts"
        / "chart_interactivity.js"
    ).read_text(encoding="utf-8")
    return strip_js_comments(
        script.replace('"__DCT_NULL_DISPLAY__"', json.dumps(NULL_DISPLAY))
    )
