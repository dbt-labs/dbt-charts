"""Tests for shared chrome CSS variable emission."""

from __future__ import annotations

from dbt_charts.core.compile.theme_chrome import theme_chrome
from dbt_charts.core.render.chrome_css import (
    chrome_css_variables,
    theme_to_css,
)

_EXPECTED_SYSTEM_VARS = frozenset(
    {
        "--dbt-system-background",
        "--dbt-system-shell-background",
        "--dbt-system-brand",
        "--dbt-system-text",
        "--dbt-system-muted",
        "--dbt-system-accent",
        "--dbt-system-input-background",
        "--dbt-system-input-border",
        "--dbt-system-input-border-style",
        "--dbt-system-menu-background",
        "--dbt-system-radius",
    }
)


def test_theme_to_css_emits_system_vars_for_dark_theme() -> None:
    dark = theme_chrome("neon")
    editorial = theme_chrome("clarity")
    css = theme_to_css(dark)

    assert css.startswith(":root{")
    assert css.endswith("}")
    assert f"--dbt-system-background: {dark['background']}" in css
    assert f"--dbt-system-brand: {dark['brand']}" in css
    assert (
        f"--dbt-system-shell-background: color-mix(in oklch, {dark['background']}"
        in css
    )
    assert ", black)" in css
    assert f"--dbt-system-text: {dark['font_color']}" in css
    assert dark["background"] != editorial["background"]
    assert dark["font_color"] != editorial["font_color"]


def test_chrome_css_variables_cover_contract_slots() -> None:
    chrome = theme_chrome("clarity")
    variables = chrome_css_variables(chrome)
    assert set(variables) == _EXPECTED_SYSTEM_VARS
    assert variables["--dbt-system-muted"] == chrome["muted"]
    assert variables["--dbt-system-menu-background"] == chrome["background"]
    assert variables["--dbt-system-radius"] == f"{chrome['border_radius']:g}px"
    assert variables["--dbt-system-accent"] == chrome["single_series_ink"]
    assert variables["--dbt-system-brand"] == chrome["brand"]


def test_chrome_css_variables_input_border_style_follows_the_dash_array() -> None:
    chrome = theme_chrome("clarity")
    assert not chrome["input_border_dashed"]
    assert chrome_css_variables(chrome)["--dbt-system-input-border-style"] == "solid"
    dashed = {**chrome, "input_border_dashed": True}
    assert chrome_css_variables(dashed)["--dbt-system-input-border-style"] == "dashed"
