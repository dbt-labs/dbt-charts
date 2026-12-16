"""Tests for shared chrome CSS variable emission."""

from __future__ import annotations

import re

from dbt_charts.core.engine.theme_chrome import theme_chrome
from dbt_charts.core.render.chrome_css import (
    chrome_css_variables,
    theme_to_css,
)
from dbt_charts.core.render.controls import controls_stylesheet, link_modal_source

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


def test_controls_stylesheet_reads_only_tokens_the_theme_emits() -> None:
    """A popover token nothing defines silently resolves to its light fallback,
    leaving light ink on a white card under a dark theme."""
    css = controls_stylesheet()
    read = set(re.findall(r"var\((--dbt-(?:popover|system)-[a-z-]+)", css))
    declared = set(re.findall(r"(--dbt-popover-[a-z-]+):", css))
    emitted = set(chrome_css_variables(theme_chrome("neon")))
    assert read - emitted - declared == set()


def test_selected_multiselect_row_reads_the_theme_ink() -> None:
    """`color: inherit` reaches the page's default black, which is unreadable on
    the dark card a dark theme paints."""
    css = controls_stylesheet()
    start = css.index(
        '[aria-multiselectable="true"] '
        '.dbt-select-option:not(.dbt-select-unset)[aria-selected="true"] {'
    )
    assert "color: var(--dbt-system-text" in css[start : css.index("}", start)]


def test_link_modal_chrome_reads_the_theme_tokens() -> None:
    """A fixed light bar and gray icons draw a white strip across the dark board
    a modal shows under a dark theme."""
    source = link_modal_source()
    for bare in (
        "background:rgba(255,255,255,.88)",
        "border-bottom:1px solid rgba(0,0,0,.12)",
        "color:#5f6368",
        "solid #1a73e8",
    ):
        assert bare not in source
    for token in (
        "--dbt-system-menu-background",
        "--dbt-system-text",
        "--dbt-system-muted",
        "--dbt-system-accent",
    ):
        assert f"var({token}" in source
