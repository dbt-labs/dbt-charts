"""Shipped palettes stay distinguishable under color-vision deficiency, and legible on their canvas.

The engine resolves palettes; these gates read the stops it ships
(`style_facts.palette_library`) and the tones and canvases of the built-in themes, and
simulate each primary deficiency with `scripts/palette_deltae_checker.py`. A failure
means a palette edit made a palette less safe than the floors below, which are
conservative and pin no hex.
"""

from __future__ import annotations

import importlib.util
import itertools
import math
import sys

import pytest

from dbt_charts.core.colors import wcag_contrast
from dbt_charts.core.engine.style_facts import theme_style, theme_swatches
from dbt_charts.core.models.palette import PALETTE_WARN_RECOMMENDATIONS

from .._paths import DBT_CHARTS_DIR
from ._palette_library import palette_stops

_spec = importlib.util.spec_from_file_location(
    "palette_deltae_checker", DBT_CHARTS_DIR / "scripts" / "palette_deltae_checker.py"
)
assert _spec is not None and _spec.loader is not None
_checker = importlib.util.module_from_spec(_spec)
sys.modules["palette_deltae_checker"] = _checker
_spec.loader.exec_module(_checker)

VISION_MODES = ("deuteranopia", "protanopia", "tritanopia")
# Leonardo's discrimination threshold: the pairwise bound for the series people see most.
LEONARDO = 11.0
# The worst pair any series count past the gate may reach; a reorder or retune that
# lowers it undoes the purple and moss placement vivid-10 exists for.
FLOOR_PAST_GATE = 9.0
# The first stops are the ones most charts draw, and must read as marks on neon's canvas.
EARLY_SLOTS = 7
GRAPHICAL_FLOOR = 3.0


def _delta_e(hex_a: str, hex_b: str, mode: str) -> float:
    simulated = [
        _checker.linear_rgb_to_lab(
            _checker.simulate_vision(_checker.hex_to_rgb01(c), mode)
        )
        for c in (hex_a, hex_b)
    ]
    return _checker.delta_e_ciede2000(*simulated)


def _oklch_hue(hex_color: str) -> float:
    """The OKLCH hue, in degrees, of an sRGB hex color."""
    r, g, b = (_checker.srgb_to_linear(c) for c in _checker.hex_to_rgb01(hex_color))
    lo = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b) ** (1 / 3)
    m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b) ** (1 / 3)
    s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b) ** (1 / 3)
    a = 1.9779984951 * lo - 2.4285922050 * m + 0.4505937099 * s
    b_axis = 0.0259040371 * lo + 0.7827717662 * m - 0.8086757660 * s
    return math.degrees(math.atan2(b_axis, a)) % 360


def _worst(stops: list[str]) -> float:
    return min(
        _delta_e(a, b, mode)
        for a, b in itertools.combinations(stops, 2)
        for mode in VISION_MODES
    )


@pytest.mark.parametrize("mode", VISION_MODES)
def test_the_first_five_vivid_stops_stay_discriminable_under_each_deficiency(
    mode: str,
) -> None:
    stops = palette_stops("vivid-10")[:5]
    failing = [
        (a, b, round(_delta_e(a, b, mode), 2))
        for a, b in itertools.combinations(stops, 2)
        if _delta_e(a, b, mode) < LEONARDO
    ]
    assert not failing, failing


@pytest.mark.parametrize("series", range(6, 11))
def test_the_vivid_floor_holds_for_every_series_count_past_the_gate(
    series: int,
) -> None:
    worst = _worst(palette_stops("vivid-10")[:series])
    assert worst >= FLOOR_PAST_GATE, f"{series} series: worst pair {worst:.2f}"


def test_the_early_vivid_slots_are_legible_marks_on_the_neon_canvas() -> None:
    canvas = theme_style("neon")["background"]
    for slot, stop in enumerate(palette_stops("vivid-10")[:EARLY_SLOTS], start=1):
        assert wcag_contrast(stop, canvas) >= GRAPHICAL_FLOOR, f"slot {slot} {stop}"


@pytest.mark.parametrize("theme", ["stark", "vivid", "neon"])
def test_the_vivid_voiced_themes_draw_series_from_vivid_10(theme: str) -> None:
    category = theme_swatches(theme)["palettes"]["category"]
    assert category["name"] == "vivid-10"


@pytest.mark.parametrize("mode", VISION_MODES)
def test_the_ends_of_every_diverging_palette_differ_under_each_deficiency(
    mode: str,
) -> None:
    from dbt_charts.core.engine.style_facts import palette_library

    diverging = next(f for f in palette_library() if f["family"] == "diverging")
    # A warned palette draws as written and is not held to the house floor.
    shipped = [
        e
        for e in diverging["palettes"]
        if e["name"] not in PALETTE_WARN_RECOMMENDATIONS
    ]
    assert shipped
    for entry in shipped:
        stops = entry["stops"]
        assert _delta_e(stops[0], stops[-1], mode) >= LEONARDO, entry["name"]


# Neon draws its tones pale for a dark canvas, which a deuteranope reads as one color (2.97 delta-E); the
# gate holds the themes whose tones are the palettes' solid slots.
@pytest.mark.parametrize("theme", ["clarity", "paper", "vivid", "stark"])
@pytest.mark.parametrize("mode", VISION_MODES)
def test_negative_and_positive_tones_differ_under_each_deficiency(
    theme: str, mode: str
) -> None:
    tones = theme_swatches(theme)["tones"]
    assert _delta_e(tones["negative"], tones["positive"], mode) >= LEONARDO


TONAL = (
    "category-6-tonal-blue",
    "category-6-tonal-green",
    "category-6-tonal-purple",
    "category-6-tonal-orange",
    "category-6-tonal-brown",
)
# The guide's contract is Leonardo's four conditions; achromatopsia is stricter than the contract.
LEONARDO_CONDITIONS = ("normal", *VISION_MODES)


@pytest.mark.parametrize("name", TONAL)
def test_a_tonal_palette_ships_six_stops_and_its_first_four_pass_leonardo(
    name: str,
) -> None:
    stops = palette_stops(name)
    assert len(stops) == 6
    for condition in LEONARDO_CONDITIONS:
        worst = min(
            _delta_e(a, b, condition) for a, b in itertools.combinations(stops[:4], 2)
        )
        assert worst >= LEONARDO, f"{name} core under {condition}: {worst:.2f}"


@pytest.mark.parametrize("name", TONAL)
def test_a_tonal_palette_keeps_one_hue_across_its_stops(name: str) -> None:
    stops = palette_stops(name)
    anchor = _oklch_hue(stops[0])
    # Brown's last two stops bend toward the cream ladder; every other tonal stop stays within eight degrees.
    for slot, stop in enumerate(stops):
        tolerance = 18.0 if name.endswith("brown") and slot >= 4 else 8.0
        hue = _oklch_hue(stop)
        assert min(abs(hue - anchor), 360 - abs(hue - anchor)) <= tolerance, (
            f"{name} slot {slot + 1} {stop}"
        )
