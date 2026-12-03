"""SVG utility functions for rendering.

Attribute escaping (``escape_attr``/``attr_name``) is guarded by
``tests/test_svg_attribute_escaping.py``: every attribute-value or
attribute-name interpolation in ``core/render`` must route through one of
these two, on pain of a failing test.

Stage: RENDER
Purpose: Provide SVG-specific utilities for dbt charts rendering.

This module handles:
- SVG styles generation (loaded from template file)
- Title rendering (using mdsvg)
- Error message rendering (using template file)
- SVG content extraction and dimension parsing

Dependencies:
    - .template_loader (for Jinja2 template loading)
    - .themes (for theme colors)
    - mdsvg (required, for markdown rendering and text wrapping)
"""

from __future__ import annotations

import html
import re
from dataclasses import dataclass
from typing import Literal

from dbt_charts.core.colors import InvalidColorError, parse_css_color
from dbt_charts.core.diagnostics.codes_render import (
    ERR_CSS_COLOR_INVALID_AT_RENDER,
    ERR_INPUT_INVALID,
    ERR_LINK_SCHEME_UNSAFE_AT_RENDER,
)
from dbt_charts.core.links import is_safe_href, link_scheme
from dbt_charts.core.render.errors import RenderError

# ---------------------------------------------------------------------------
# Pixel snapping
# ---------------------------------------------------------------------------


# Jinja/Python identifiers permit Unicode letters (a variable named
# "région" is legal), so attr_name rejects only characters that actually
# break XML markup -- whitespace, quotes, "=", "<", ">", "/", and control
# characters -- rather than requiring pure ASCII alphanumerics.
_UNSAFE_ATTR_NAME_CHARS_RE = re.compile(r'[\s"\'=<>/\x00-\x1f\x7f]')


def escape_attr(
    value: object,  # type-state: object_annotation — callers pass str/int/float/None; narrowing to str | int | float fails pyright at 30 existing call sites
) -> str:
    """Escape ``value`` for a double-quoted XML attribute, byte-exact.

    Order matters: escape ``&<>"`` first, then replace whitespace, so the
    character references' own ``&`` isn't re-escaped.
    """
    escaped = html.escape(str(value), quote=True)
    return escaped.replace("\n", "&#10;").replace("\r", "&#13;").replace("\t", "&#9;")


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


def checked_href(href: str) -> str:
    """Return ``href`` unchanged if a browser navigating it lands on an
    allowed scheme (http, https, mailto, or a relative board path).

    Raises otherwise. This is the render-time half of the scheme check:
    compile-time validation (``compile/validate/links.py``) cannot see a
    table cell/row link built from query row data, or a chart link's
    sentinel-stripped scheme, since both only exist once the query has run
    or Vega has rendered — so every href sink re-validates here regardless
    of whether its value already passed a compile-time check.
    """
    if not is_safe_href(href):
        raise RenderError.from_code(
            ERR_LINK_SCHEME_UNSAFE_AT_RENDER, href=href, scheme=link_scheme(href)
        )
    return href


def css_color(value: str) -> str:
    """Return ``value`` unchanged if it parses as exactly one CSS color.

    Raises ``RenderError`` (``ERR-CSS-COLOR-INVALID-AT-RENDER``) otherwise —
    never silently declines and never leaves the raw ``InvalidColorError``
    to surface as a bare ``ERR-INTERNAL``. Escaping alone is not enough: a
    value like ``red; background-image:url(//evil)`` needs no quote or angle
    bracket to open a new declaration, so the value itself must be proven to
    be nothing but a color.
    """
    try:
        parse_css_color(value)
    except InvalidColorError as e:
        raise RenderError.from_code(
            ERR_CSS_COLOR_INVALID_AT_RENDER, value=value, detail=str(e)
        ) from e
    return value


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


def format_svg_numeric(value: float) -> str:
    """Render integer-valued floats without a trailing .0."""
    numeric = float(value)
    return str(int(numeric)) if numeric.is_integer() else str(numeric)


def px(v: float) -> int:
    """Snap a float coordinate to the nearest integer pixel.

    SVG transforms are applied before pixel rasterization: a sub-pixel ancestor
    translate pushes a 1px-tall rule onto fractional rows and the rasterizer
    splits it across two pixels at reduced opacity — reading visually as "thin"
    or "faded". Rounding each emitted translate keeps every cumulative transform
    on an integer boundary, so rules, rects, and other 1px structural marks stay
    crisp.

    Uses Python's built-in ``round()``, which applies banker's rounding
    (round-half-to-even): ``px(24.5) == 24``, ``px(25.5) == 26``. Values
    that fall exactly on a .5 boundary may round either direction; this is
    non-monotonic but produces the least cumulative drift over long sequences.
    """
    return int(round(v))


def authored_attrs(path: str, kind: str) -> str:
    """The ``data-authored-path``/``data-authored-kind`` pair every authoring-tagged
    *block* carries, so every emission site (chart wrapper, prose header pieces)
    stays in sync on its shape. Leaves take ``authored_kind_attr`` instead — the
    two together are where this vocabulary is built, and nowhere else."""
    return (
        f' data-authored-path="{escape_attr(path)}"'
        f' data-authored-kind="{escape_attr(kind)}"'
    )


def authored_kind_attr(kind: str) -> str:
    """The bare ``data-authored-kind`` a *leaf* text run carries — no path.

    A leaf sits inside a block that already carries the path (a chart's title
    text run inside its ``data-authored-path="charts.rev"`` group, a nested
    board's heading inside its combined ``header`` handle); repeating the path
    on the leaf would just be the same identity twice. Kind alone says which
    authored key the leaf is — see ``authored_attrs`` for the block-level pair.
    """
    return f' data-authored-kind="{escape_attr(kind)}"'


from dbt_charts.core.render.template_loader import render_template

# Compiled regex patterns for SVG parsing - avoids recompilation on each call
_SVG_CONTENT_RE = re.compile(r"<svg[^>]*>(.*)</svg>", re.DOTALL)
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


def extract_svg_inner_content(svg: str) -> str:
    """Extract inner content from an SVG string (strip the <svg> wrapper).

    Args:
        svg: Full SVG string with wrapper

    Returns:
        Inner content without <svg>...</svg> wrapper

    Raises:
        ValueError: If SVG content cannot be extracted

    TODO(mdsvg#10): Replace with structured RenderResult when available.
    See: https://github.com/davefowler/markdown-svg/issues/10
    """
    match = _SVG_CONTENT_RE.search(svg)
    if not match:
        raise ValueError(f"Failed to extract SVG content from: {svg[:100]}...")
    return match.group(1)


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
    emoji_mode: Literal["monochrome", "system-default", "disabled"],
    font_face_css: str,
) -> str:
    """Generate CSS styles for SVG charts and interactions.

    Args:
        emoji_mode: One of monochrome / system-default / disabled. Gates the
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
