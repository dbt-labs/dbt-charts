"""Hoisting embedded ``@font-face`` blocks out of several inlined renders.

Stage: RENDER
Purpose: Give a page that inlines several standalone renders each embedded face once.
"""

from __future__ import annotations

from dbt_charts.core.fonts import FONT_REGISTRY, render_embedded_font_face_css


def hoist_embedded_font_faces(fragments: list[str]) -> tuple[str, list[str]]:
    """One stylesheet of the embedded faces *fragments* carry, and the fragments
    without them.

    For several standalone renders inlined in one page: each embeds the faces it
    paints, often the same ones, and a page needs each face once. A block is
    matched as the exact text ``render_embedded_font_face_css`` writes for its
    face, so nothing is parsed and a block it did not write is left alone.
    """
    css: list[str] = []
    for face in FONT_REGISTRY:
        block = render_embedded_font_face_css([face])
        if any(block in fragment for fragment in fragments):
            css.append(block)
            fragments = [fragment.replace(block, "") for fragment in fragments]
    return "".join(css), fragments
