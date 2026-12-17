"""Hoisting embedded ``@font-face`` blocks out of several inlined renders.

Stage: RENDER
Purpose: Give a page that inlines several standalone renders each embedded face once.
"""

from __future__ import annotations

from dbt_charts.core.fonts import FONT_REGISTRY, embedded_src, face_block


def hoist_embedded_font_faces(fragments: list[str]) -> tuple[str, list[str]]:
    """One stylesheet of the embedded faces *fragments* carry, and the fragments
    without them.

    For several standalone renders inlined in one page: each embeds the faces it
    paints, often the same ones, and a page needs each face once. A block is
    matched as the exact text ``face_block`` writes for each name of a face, so
    nothing is parsed and a block it did not write is left alone.
    """
    css: list[str] = []
    blocks = (
        face_block(face, family, embedded_src(face))
        for face in FONT_REGISTRY
        for family in (face.family, *face.aliases)
    )
    for block in blocks:
        if any(block in fragment for fragment in fragments):
            css.append(block)
            fragments = [fragment.replace(block, "") for fragment in fragments]
    return "".join(css), fragments
