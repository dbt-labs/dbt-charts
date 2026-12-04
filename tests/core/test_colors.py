"""Tests for the neutral CSS/SVG color-validation primitives.

sanitize_color and is_sanitizable_color validate foreign SVG/CSS strings, so they
live in dbt_charts.core.colors (a neutral leaf).
"""

from __future__ import annotations

import pytest

from dbt_charts.core.colors import (
    InvalidColorError,
    ensure_readable_ink,
    is_light_canvas,
    is_sanitizable_color,
    wcag_contrast,
)


def test_is_sanitizable_color_accepts_hex_and_keywords():
    assert is_sanitizable_color("#fff") is True
    assert is_sanitizable_color("#FFFFFF") is True
    assert is_sanitizable_color("transparent") is True
    assert is_sanitizable_color("none") is True


def test_is_sanitizable_color_rejects_invalid():
    assert is_sanitizable_color("not-a-color") is False


def test_ensure_readable_ink_returns_color_unchanged_when_already_readable():
    assert ensure_readable_ink("#000000", "#ffffff") == "#000000"


def test_ensure_readable_ink_darkens_a_light_fill_on_a_light_background():
    ink = ensure_readable_ink("#d7d7d7", "#ffffff")
    assert ink != "#d7d7d7"
    assert wcag_contrast(ink, "#ffffff") >= 4.5


def test_ensure_readable_ink_lightens_a_dark_fill_on_a_dark_background():
    ink = ensure_readable_ink("#222222", "#000000")
    assert ink != "#222222"
    assert wcag_contrast(ink, "#000000") >= 4.5


def test_ensure_readable_ink_picks_the_higher_contrast_endpoint_for_a_midtone_background():
    """HIGH regression: the black/white equal-contrast crossover is
    luminance ≈0.18, not the 0.5 midpoint -- a background between those two
    thresholds must still search toward the endpoint that actually wins.
    ``#808080`` (luminance ≈0.216) sits in exactly that band: black gives
    5.32:1, white only 3.95:1, so a 0.5-pivoted search picks the WRONG
    (lower-contrast, still-failing) direction.
    """
    for bg in ("#808080", "#949494", "#b0b0b0"):
        ink = ensure_readable_ink("#ffffff", bg)
        assert wcag_contrast(ink, bg) >= 4.5, (bg, ink)
        # The winning direction is toward black -- confirms the search moved
        # the RIGHT way, not just that it eventually stumbled onto a legal L.
        assert wcag_contrast("#000000", bg) > wcag_contrast("#ffffff", bg)
        from dbt_charts.core.colors import hex_to_oklch

        assert hex_to_oklch(ink)[0] < 0.5, (bg, ink)


def test_ensure_readable_ink_takes_the_nearer_lightness_when_both_poles_clear_the_floor():
    """On a mid blue both black and white clear 3:1; an orange there is nearer the floor
    lightening than darkening, so it lightens even though black contrasts more."""
    from dbt_charts.core.colors import hex_to_oklch

    bg = "#0073ff"
    assert wcag_contrast("#000000", bg) > wcag_contrast("#ffffff", bg) > 3.0
    ink = ensure_readable_ink("#fe6703", bg, min_ratio=3.0)
    assert wcag_contrast(ink, bg) >= 3.0
    assert hex_to_oklch(ink)[0] > hex_to_oklch("#fe6703")[0]


def test_is_light_canvas_crossover_below_0_18_luminance_is_dark():
    """#727272 sits just below the ~0.18-luminance crossover: white still
    wins the contrast race, so the canvas reads as dark (not light)."""
    assert is_light_canvas("#727272") is False
    assert wcag_contrast("#ffffff", "#727272") > wcag_contrast("#000000", "#727272")


def test_is_light_canvas_crossover_above_0_18_luminance_is_light():
    """#7a7a7a sits just above the crossover: black now wins, so the canvas
    reads as light -- one shade lighter than #727272 flips the verdict."""
    assert is_light_canvas("#7a7a7a") is True
    assert wcag_contrast("#000000", "#7a7a7a") > wcag_contrast("#ffffff", "#7a7a7a")


def test_is_light_canvas_white_and_near_black():
    assert is_light_canvas("#ffffff") is True
    assert is_light_canvas("#161616") is False


def test_is_light_canvas_agrees_with_ensure_readable_ink_direction():
    """ensure_readable_ink must move toward the SAME endpoint is_light_canvas
    picks -- a regression here means extracting the shared predicate
    silently changed which direction ensure_readable_ink searches."""
    for canvas in ("#727272", "#7a7a7a", "#ffffff", "#161616", "#faf7f0"):
        ink = ensure_readable_ink("#808080", canvas, min_ratio=4.6)
        from dbt_charts.core.colors import hex_to_oklch

        moved_dark = hex_to_oklch(ink)[0] < hex_to_oklch("#808080")[0]
        assert moved_dark == is_light_canvas(canvas), canvas


def test_ensure_readable_ink_raises_when_no_ink_clears_the_floor():
    """HIGH regression: a background where NEITHER black nor white can
    clear an unreasonably high ratio must raise, not silently return ink
    that still fails -- the table surface ramp's own precedent
    for a WCAG floor that can't be met.
    """
    with pytest.raises(ValueError, match="no ink clears"):
        ensure_readable_ink("#808080", "#808080", min_ratio=21.0)


@pytest.mark.parametrize("lightness", [1.05, -0.01])
def test_oklch_to_hex_refuses_a_lightness_outside_the_unit_range(
    lightness: float,
) -> None:
    from dbt_charts.core.colors import oklch_to_hex

    with pytest.raises(ValueError, match="outside"):
        oklch_to_hex(lightness, 0.1, 90)


class TestCssNamedColorToHex:
    """css_named_color_to_hex covers the full CSS Color Module / SVG 1.1
    keyword set. 'transparent' means 'no fill', not a color, and
    has no hex, so it is excluded."""

    def test_covers_less_common_names(self):
        from dbt_charts.core.colors import css_named_color_to_hex

        assert css_named_color_to_hex("mistyrose") == "#ffe4e1"
        assert css_named_color_to_hex("aliceblue") == "#f0f8ff"

    def test_is_case_insensitive(self):
        from dbt_charts.core.colors import css_named_color_to_hex

        assert css_named_color_to_hex("White") == css_named_color_to_hex("white")
        assert css_named_color_to_hex("WHITE") == css_named_color_to_hex("white")

    def test_transparent_is_not_a_color(self):
        from dbt_charts.core.colors import css_named_color_to_hex

        assert css_named_color_to_hex("transparent") is None

    def test_unknown_name_returns_none(self):
        from dbt_charts.core.colors import css_named_color_to_hex

        assert css_named_color_to_hex("not-a-color") is None

    @pytest.mark.parametrize(
        ("name", "expected"),
        [
            ("black", "#000000"),
            ("white", "#ffffff"),
            ("red", "#ff0000"),
            ("magenta", "#ff00ff"),
            ("fuchsia", "#ff00ff"),
            ("lime", "#00ff00"),
            ("maroon", "#800000"),
            ("navy", "#000080"),
            ("olive", "#808000"),
            ("teal", "#008080"),
            ("aqua", "#00ffff"),
            ("silver", "#c0c0c0"),
        ],
    )
    def test_known_hex_values(self, name: str, expected: str):
        from dbt_charts.core.colors import css_named_color_to_hex

        assert css_named_color_to_hex(name) == expected


class TestParseCssColor:
    """parse_css_color() -> (r, g, b, a), each 0-1 -- the general CSS color
    grammar ink_canvas() needs to composite a translucent background
    (rgba/hsla-shaped nested-section fills) over what's under it."""

    def test_hex_6_digit_has_full_alpha(self):
        from dbt_charts.core.colors import parse_css_color

        assert parse_css_color("#0073c2") == pytest.approx(
            (0x00 / 255, 0x73 / 255, 0xC2 / 255, 1.0)
        )

    def test_hex_3_digit_expands(self):
        from dbt_charts.core.colors import parse_css_color

        assert parse_css_color("#fff") == pytest.approx((1.0, 1.0, 1.0, 1.0))

    def test_hex_8_digit_carries_alpha(self):
        from dbt_charts.core.colors import parse_css_color

        r, g, b, a = parse_css_color("#80ff0080")
        assert (r, g, b) == pytest.approx((0x80 / 255, 0xFF / 255, 0x00 / 255))
        assert a == pytest.approx(0x80 / 255)

    def test_transparent_is_zero_alpha(self):
        from dbt_charts.core.colors import parse_css_color

        assert parse_css_color("transparent") == (0.0, 0.0, 0.0, 0.0)
        assert parse_css_color("none") == (0.0, 0.0, 0.0, 0.0)

    def test_css_keyword_name_has_full_alpha(self):
        from dbt_charts.core.colors import parse_css_color

        assert parse_css_color("white") == (1.0, 1.0, 1.0, 1.0)

    def test_rgba_function_comma_form(self):
        from dbt_charts.core.colors import parse_css_color

        r, g, b, a = parse_css_color("rgba(102, 126, 234, 0.1)")
        assert (r, g, b) == pytest.approx((102 / 255, 126 / 255, 234 / 255), abs=1e-6)
        assert a == pytest.approx(0.1)

    def test_rgb_function_percentage_channels(self):
        from dbt_charts.core.colors import parse_css_color

        r, g, b, a = parse_css_color("rgb(10%, 20%, 30%)")
        assert (r, g, b, a) == pytest.approx((0.10, 0.20, 0.30, 1.0))

    def test_rgb_function_space_separated_with_alpha(self):
        from dbt_charts.core.colors import parse_css_color

        r, g, b, a = parse_css_color("rgb(10 20 30 / 50%)")
        assert (r, g, b) == pytest.approx((10 / 255, 20 / 255, 30 / 255), abs=1e-6)
        assert a == pytest.approx(0.5)

    def test_hsl_function_percentage_saturation_and_lightness(self):
        from dbt_charts.core.colors import parse_css_color

        r, g, b, a = parse_css_color("hsl(220, 60%, 50%)")
        assert (r, g, b) == pytest.approx((0.2, 0.4, 0.8), abs=0.01)
        assert a == pytest.approx(1.0)

    def test_hsl_function_bare_number_saturation_is_rejected(self):
        """Browsers read a bare number here as a percentage sign the author
        forgot, not a 0-1 fraction -- "0.6" means 0.6%, not 60%. A bare
        number used to fall through to the alpha parser's 0-1-or-% parsing
        and get silently misread as a fraction."""
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("hsl(220, 0.6, 50%)")

    def test_hsl_function_bare_number_lightness_is_rejected(self):
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("hsl(220, 60%, 0.5)")

    def test_garbage_raises(self):
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("not-a-color")

    def test_oklch_is_unreadable(self):
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("oklch(0.7 0.1 250)")

    def test_rgb_function_rejects_nan_channel(self):
        """`float()` parses "nan" without raising -- min(1.0, nan) then
        silently clamps it to 1.0 (rgb(nan,0,0) would otherwise become
        pure red, not an error)."""
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("rgb(nan,0,0)")

    def test_rgb_function_rejects_infinity_channel(self):
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("rgb(inf,0,0)")
        with pytest.raises(InvalidColorError):
            parse_css_color("rgb(-infinity,0,0)")

    def test_rgb_function_rejects_nan_alpha(self):
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("rgba(10,20,30,nan)")

    def test_hsl_function_rejects_nan_hue(self):
        """A NaN hue used to survive parse_css_color entirely (no exception
        here), landing as a NaN embedded in the returned tuple -- crashing
        later, far from the authored value, wherever it hit int(x * 255)."""
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("hsl(nan, 60%, 50%)")

    def test_hsl_function_deg_suffix_is_case_insensitive(self):
        """CSS units are case-insensitive; "220DEG" is as legal as "220deg"."""
        from dbt_charts.core.colors import parse_css_color

        assert parse_css_color("hsl(220DEG, 60%, 50%)") == parse_css_color(
            "hsl(220deg, 60%, 50%)"
        )

    def test_rgb_function_rejects_a_double_comma(self):
        r"""A collapsed [\s,]+ split used to read "10,,20,30" as three
        channels (the empty one between the two commas silently vanishing)
        instead of the malformed input it is."""
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("rgb(10,,20,30)")

    def test_rgb_function_rejects_comma_syntax_mixed_with_slash_alpha(self):
        """Comma-separated channels with a slash alpha is not legal CSS in
        either syntax -- comma syntax's alpha is a 4th comma-separated
        argument, space syntax's is after a slash; the two do not mix."""
        from dbt_charts.core.colors import parse_css_color

        with pytest.raises(InvalidColorError):
            parse_css_color("rgb(10, 20, 30 / 0.5)")


class TestCompositeOver:
    def test_ten_percent_tint_over_white_matches_the_nested_layouts_hex(self):
        """Hand-computed: this is the exact rgba(...) card-tint shape
        examples/playground/charts/cards/nested-layouts.yml authors --
        pins the real value, not just "still close to white"."""
        from dbt_charts.core.colors import composite_over, parse_css_color, rgb01_to_hex

        tint = parse_css_color("rgba(102, 126, 234, 0.1)")
        white = parse_css_color("#ffffff")
        r, g, b, a = composite_over(tint, white)
        assert a == pytest.approx(1.0)
        assert rgb01_to_hex(r, g, b) == "#f0f2fd"

    def test_opaque_top_wins_outright(self):
        from dbt_charts.core.colors import composite_over, parse_css_color

        top = parse_css_color("#112233")
        under = parse_css_color("#ffffff")
        assert composite_over(top, under) == pytest.approx((*top[:3], 1.0))

    def test_transparent_top_passes_under_through(self):
        from dbt_charts.core.colors import composite_over, parse_css_color

        top = parse_css_color("transparent")
        under = parse_css_color("#112233")
        assert composite_over(top, under) == pytest.approx(under)

    def test_two_translucent_layers_stay_translucent(self):
        from dbt_charts.core.colors import composite_over, parse_css_color

        top = parse_css_color("rgba(0, 0, 0, 0.5)")
        under = parse_css_color("rgba(255, 255, 255, 0.5)")
        _, _, _, a = composite_over(top, under)
        assert a == pytest.approx(0.75)


class TestRgb01ToHex:
    def test_round_trips_through_parse_css_color(self):
        from dbt_charts.core.colors import parse_css_color, rgb01_to_hex

        for hex_value in ("#0073c2", "#ffffff", "#000000", "#e1a500"):
            r, g, b, _a = parse_css_color(hex_value)
            assert rgb01_to_hex(r, g, b) == hex_value
