"""SVG utility functions for rendering.

Stage: RENDER
Purpose: Provide SVG-specific utilities for dbt charts rendering.

This module handles:
- SVG styles generation (loaded from template file)
- Title rendering (using mdsvg)
- Error message rendering (using template file)
- SVG dimension parsing

Dependencies:
    - .template_loader (for Jinja2 template loading)
    - .themes (for theme colors)
    - mdsvg (required, for markdown rendering and text wrapping)
"""

from __future__ import annotations

import re
from dataclasses import dataclass
from typing import Literal

from dbt_charts.core.diagnostics.codes_render import (
    ERR_INPUT_INVALID,
)
from dbt_charts.core.render.errors import RenderError

_CSS_STRING_SAFE_RE = re.compile(r"[A-Za-z0-9 _-]")


def escape_css_string(value: str) -> str:
    """Render ``value`` as a double-quoted CSS ``<string>`` token, byte-exact.

    Every character outside a plain alphanumeric/space/hyphen/underscore set
    is replaced with a CSS hex escape (``\\HH `` — a backslash, the code
    point in hex, and a trailing space terminator), so the result can never
    end the string, close the enclosing rule, or open a new element. Includes
    the surrounding quotes.
    """
    escaped = "".join(
        ch if _CSS_STRING_SAFE_RE.fullmatch(ch) else f"\\{ord(ch):x} " for ch in value
    )
    return f'"{escaped}"'


# Jinja/Python identifiers permit Unicode letters (a variable named
# "région" is legal), so attr_name rejects only characters that actually
# break XML markup -- whitespace, quotes, "=", "<", ">", "/", and control
# characters -- rather than requiring pure ASCII alphanumerics.
_UNSAFE_ATTR_NAME_CHARS_RE = re.compile(r'[\s"\'=<>/\x00-\x1f\x7f]')


def attr_name(name: str) -> str:
    """Return ``name`` unchanged if it is a legal bare SVG attribute name.

    Raises otherwise — an invalid name (spaces, quotes, `=`, `<`, `>`, `/`)
    can split into two attributes or close the enclosing one, so there is no
    safe rewrite to fall back to; the caller's data is wrong, not the markup.
    """
    if not name or _UNSAFE_ATTR_NAME_CHARS_RE.search(name):
        raise RenderError.from_code(
            ERR_INPUT_INVALID, message=f"not a valid SVG attribute name: {name!r}"
        )
    return name


from dbt_charts.core.render.template_loader import render_template

_SVG_WIDTH_RE = re.compile(r'width=["\'](\d+(?:\.\d+)?)["\']')
_SVG_HEIGHT_RE = re.compile(r'height=["\'](\d+(?:\.\d+)?)["\']')
_SVG_VIEWBOX_RE = re.compile(
    r'viewBox=["\']0\s+0\s+(\d+(?:\.\d+)?)\s+(\d+(?:\.\d+)?)["\']'
)


@dataclass
class SVGDimensions:
    """Dimensions extracted from an SVG string."""

    width: float
    height: float


def extract_svg_dimensions(
    svg: str, default_width: float = 0.0, default_height: float = 0.0
) -> SVGDimensions:
    """Extract width and height from an SVG string.

    Checks viewBox first (more reliable for Vega-Lite output), then falls back
    to width/height attributes.

    Args:
        svg: SVG string to parse
        default_width: Default width if not found
        default_height: Default height if not found

    Returns:
        SVGDimensions with extracted or default values
    """
    # Prefer viewBox dimensions (more reliable for Vega-Lite output)
    viewbox_match = _SVG_VIEWBOX_RE.search(svg)
    if viewbox_match:
        return SVGDimensions(
            width=float(viewbox_match.group(1)),
            height=float(viewbox_match.group(2)),
        )

    # Fall back to explicit width/height attributes
    width = default_width
    height = default_height

    width_match = _SVG_WIDTH_RE.search(svg)
    if width_match:
        width = float(width_match.group(1))

    height_match = _SVG_HEIGHT_RE.search(svg)
    if height_match:
        height = float(height_match.group(1))

    return SVGDimensions(width=width, height=height)


def generate_svg_styles(
    emoji_mode: Literal["monochrome", "system_default", "disabled"],
    font_face_css: str,
) -> str:
    """Generate CSS styles for SVG charts and interactions.

    Args:
        emoji_mode: One of monochrome / system_default / disabled. Gates the
            font-variant-emoji rule that holds a monochrome face to text
            presentation.
        font_face_css: The board's @font-face declarations, already rendered —
            see render/font_selection.py. Passed in rather than generated here
            because which faces a board needs is only known once its text is
            painted.

    Returns:
        SVG <style> element with CSS rules
    """
    return render_template(
        "svg/styles.css", emoji_mode=emoji_mode, font_face_css=font_face_css
    )


_PAGINATOR_GROUP_RE = re.compile(r'<g class="dbt-paginator".*?</g>', re.DOTALL)


def strip_pagination_chrome(svg: str) -> str:
    """Remove pagination controls from a rendered board SVG.

    For a surface that can never run ``table_pagination.js`` — a raster
    (PNG/PDF) or an SVG referenced via ``<img src>`` — the static-export
    paginator would draw as pixels that look clickable but do nothing.
    Rather than shipping that, the host strips the control before
    rasterizing; the visible page's rows are untouched, so a table simply
    shows its first page with no chrome — honest, not broken-looking.
    """
    return _PAGINATOR_GROUP_RE.sub("", svg)
