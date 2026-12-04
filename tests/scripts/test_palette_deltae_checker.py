from __future__ import annotations

import importlib.util
import sys

import pytest
import yaml

from .._paths import DBT_CHARTS_DIR, DBT_CHARTS_PKG_DIR

_spec = importlib.util.spec_from_file_location(
    "palette_deltae_checker", DBT_CHARTS_DIR / "scripts" / "palette_deltae_checker.py"
)
assert _spec is not None and _spec.loader is not None
_checker = importlib.util.module_from_spec(_spec)
sys.modules["palette_deltae_checker"] = _checker
_spec.loader.exec_module(_checker)

analyze_palette = _checker.analyze_palette
delta_e_ciede2000 = _checker.delta_e_ciede2000
parse_hex_color = _checker.parse_hex_color
prefix_waterfall = _checker.prefix_waterfall
simulate_vision = _checker.simulate_vision


def test_prefix_waterfall_requires_at_least_two_colors() -> None:
    output = prefix_waterfall(
        [parse_hex_color("blue=#2d74b3", fallback_label="c1")],
        threshold=11.0,
    )

    assert output == [
        "Need at least 2 colors for --prefix-waterfall.",
        "Received: 1 color (blue).",
    ]


@pytest.mark.parametrize(
    ("lab1", "lab2", "expected"),
    [
        ((50.0, 2.6772, -79.7751), (50.0, 0.0, -82.7485), 2.0425),
        ((50.0, 3.1571, -77.2803), (50.0, 0.0, -82.7485), 2.8615),
        ((50.0, 2.8361, -74.0200), (50.0, 0.0, -82.7485), 3.4412),
        ((50.0, -1.3802, -84.2814), (50.0, 0.0, -82.7485), 1.0000),
    ],
)
def test_delta_e_ciede2000_matches_sharma_reference_pairs(
    lab1: tuple[float, float, float],
    lab2: tuple[float, float, float],
    expected: float,
) -> None:
    assert delta_e_ciede2000(lab1, lab2) == pytest.approx(expected, abs=1e-4)


def test_simulate_vision_linearizes_before_applying_matrix() -> None:
    result = simulate_vision((128 / 255, 128 / 255, 0.0), "deuteranopia")

    assert result == pytest.approx((0.2650, 0.2056, 0.0067), abs=1e-4)


def test_analyze_palette_reports_failures_for_identical_colors() -> None:
    output = analyze_palette(
        [
            parse_hex_color("left=#000000", fallback_label="c1"),
            parse_hex_color("right=#000000", fallback_label="c2"),
        ],
        threshold=11.0,
    )

    assert output[0].startswith("pair")
    assert "left-right" in output[2]
    assert "0.00 FAIL" in output[2]
    assert "Failing pair/vision combinations:" in output


EDITORIAL_10_STOPS = [
    "#40639c",
    "#779bc9",
    "#608470",
    "#775770",
    "#d49656",
    "#ae6349",
    "#a0b6b7",
    "#ad9c7f",
    "#7a8895",
    "#5c6668",
]
_VISION_WEIGHTS = {
    "normal": 1.0,
    "deuteranopia": 1.0,
    "protanopia": 1.0,
    "tritanopia": 0.15,
    "achromatopsia": 0.05,
}
_EDITORIAL_10_PREFIX_CURVE = [
    100.0,
    99.479167,
    99.21875,
    99.375,
    97.083333,
    97.767857,
    97.042411,
    97.352431,
    96.354167,
]


def _delta_e_under(hex_a: str, hex_b: str, mode: str) -> float:
    lab = [
        _checker.linear_rgb_to_lab(
            _checker.simulate_vision(_checker.hex_to_rgb01(stop), mode)
        )
        for stop in (hex_a, hex_b)
    ]
    return delta_e_ciede2000(lab[0], lab[1])


def test_editorial_10_ships_its_locked_stops() -> None:
    path = DBT_CHARTS_PKG_DIR / "core/defaults/palettes/categorical/editorial-10.yml"
    shipped = yaml.safe_load(path.read_text(encoding="utf-8"))["colors"]
    assert shipped == EDITORIAL_10_STOPS


@pytest.mark.parametrize("vision", ["deuteranopia", "protanopia", "tritanopia"])
def test_editorial_10_first_five_stops_stay_discriminable_under_cvd(
    vision: str,
) -> None:
    stops = EDITORIAL_10_STOPS[:5]
    failing = [
        (a, b)
        for i, a in enumerate(stops)
        for b in stops[i + 1 :]
        if _delta_e_under(a, b, vision) < 11.0
    ]
    assert failing == []


def test_editorial_10_weighted_prefix_curve_is_locked() -> None:
    actual: list[float] = []
    for size in range(2, 11):
        passing = sum(
            weight
            for first in range(size)
            for second in range(first + 1, size)
            for vision, weight in _VISION_WEIGHTS.items()
            if _delta_e_under(
                EDITORIAL_10_STOPS[first], EDITORIAL_10_STOPS[second], vision
            )
            >= 11.0
        )
        actual.append(round(100 * passing / (3.2 * (size * (size - 1) / 2)), 6))
    assert actual == _EDITORIAL_10_PREFIX_CURVE
