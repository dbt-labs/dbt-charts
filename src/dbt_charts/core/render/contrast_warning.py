"""The opaque canvas and ink a legacy layout reads its text contrast from.

``composite_over_canvas`` computes the background a text block actually paints on: an item's own resolved
``style.background`` composited over its parent's own painted canvas, walked from the board down. Callers thread
the result down the layout walk (``render/boards.py``) — this module has no access to the layout tree itself.
``ink_hex_over`` is an ink's effective opaque hex over such a canvas. WARN-LOW-TEXT-CONTRAST itself is the
engine's (``libs/chart-svg/layout/src/board/contrast.rs``).
"""

from __future__ import annotations

from dbt_charts.core.colors import (
    InvalidColorError,
    composite_over,
    parse_css_color,
    rgb01_to_hex,
)


def ink_hex_over(ink: str, background_hex: str) -> str | None:
    """``ink``'s effective opaque hex once painted over the fully-opaque
    ``background_hex`` — composited via ``composite_over`` when ``ink``
    carries its own alpha, passed straight through when it is already
    opaque. None when ``ink`` is unparseable or fully transparent (nothing
    painted, so there is no ink to check)."""
    try:
        r, g, b, a = parse_css_color(ink)
    except InvalidColorError:
        return None
    if a <= 0.0:
        return None
    if a >= 1.0:
        return rgb01_to_hex(r, g, b)
    bg_r, bg_g, bg_b, _bg_a = parse_css_color(background_hex)
    composited = composite_over((r, g, b, a), (bg_r, bg_g, bg_b, 1.0))
    return rgb01_to_hex(*composited[:3])


def composite_over_canvas(background: str, parent_canvas: str | None) -> str | None:
    """The opaque canvas a layer painting ``background`` leaves behind for
    whatever it contains, given ``parent_canvas`` (the same fact for
    whatever is behind this layer, or None when that is itself unknown).

    A ``background`` this engine's color parser cannot read (a pattern,
    gradient, or ``url()`` reference) makes the result unknown from this
    layer down — there is no basis to assume either its own paint or
    whatever is behind it, so this returns None rather than guessing.
    A fully opaque ``background`` fully determines the result regardless of
    ``parent_canvas``. Anything in between (transparent, or a partial alpha)
    composites over ``parent_canvas`` via ``composite_over``, and is None
    when ``parent_canvas`` is itself None.
    """
    try:
        r, g, b, a = parse_css_color(background)
    except InvalidColorError:
        return None
    if a >= 1.0:
        return rgb01_to_hex(r, g, b)
    if parent_canvas is None:
        return None
    under_r, under_g, under_b, _under_a = parse_css_color(parent_canvas)
    composited = composite_over((r, g, b, a), (under_r, under_g, under_b, 1.0))
    return rgb01_to_hex(*composited[:3])
