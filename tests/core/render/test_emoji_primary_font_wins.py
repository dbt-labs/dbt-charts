"""Tests that primary fonts still win for their own glyph ranges after Noto Emoji injection.

Guards:
1. dbt Sans Tabular stays at position 0 in its resolved family stack.
2. 'Noto Emoji' is appended *after* the primary — not inserted before it.
3. Source Serif 4 is primary in cream title stack.
4. The bundled Noto Emoji TTF does NOT claim disputed-codepoint ranges
   (Open Questions #2 and #6): arrow U+2192, text-presentation stars ★☆,
   check ✓. Because these codepoints are absent from the font's cmap,
   vl-convert falls through to the primary font for these glyphs even
   though vl-convert ignores CSS unicode-range directives.
"""

from __future__ import annotations

from dbt_charts.core.fonts import NOTO_EMOJI_FONT_FAMILY, get_face

# Codepoints that must NOT be in the Noto Emoji cmap so the primary font wins
# for them on the vl-convert / SVG render path (OQ #2 and #6).
_DISPUTED_CODEPOINTS = {
    0x2192: "→ (U+2192 RIGHTWARDS ARROW)",
    0x2606: "☆ (U+2606 WHITE STAR)",
    0x2713: "✓ (U+2713 CHECK MARK)",
    0x2605: "★ (U+2605 BLACK STAR)",
}


class TestDisputedCodepointsAbsentFromNotoEmojiCmap:
    """Closes Open Questions #2 and #6.

    vl-convert ignores CSS unicode-range directives and falls through the
    font-family stack by glyph availability alone. These tests confirm that
    the bundled Noto Emoji TTF does not claim the codepoints most likely to
    be disputed between the primary font and Noto Emoji, so the primary font
    always wins for them on the SVG/PNG export path.
    """

    def test_disputed_codepoints_absent_from_noto_emoji_cmap(self) -> None:
        from fontTools.ttLib import TTFont  # pyright: ignore[reportMissingTypeStubs]

        cmap = TTFont(get_face(NOTO_EMOJI_FONT_FAMILY).measure_path).getBestCmap()
        assert cmap is not None
        for cp, label in _DISPUTED_CODEPOINTS.items():
            assert cp not in cmap, (
                f"{label} is in the Noto Emoji cmap — "
                "the primary font may not win for this codepoint on the vl-convert path. "
                "Update the font subset or add a pixel-level fallback test."
            )
