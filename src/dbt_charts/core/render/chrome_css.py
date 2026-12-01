"""Emit shared chrome CSS custom properties from a built-in theme's page chrome."""

from __future__ import annotations

from dbt_charts.core.compile.theme_chrome import ThemeChrome


def chrome_css_variables(theme: ThemeChrome) -> dict[str, str]:
    """Map a theme's chrome fields to canonical ``--dbt-system-*`` custom properties."""
    background = theme["background"]
    return {
        "--dbt-system-background": background,
        "--dbt-system-shell-background": (
            f"color-mix(in oklch, {background} 92%, black)"
        ),
        "--dbt-system-brand": theme["brand"],
        "--dbt-system-text": theme["font_color"],
        "--dbt-system-muted": theme["muted"],
        "--dbt-system-accent": theme["single_series_ink"],
        "--dbt-system-input-background": theme["input_background"],
        "--dbt-system-input-border": theme["input_border_color"],
        # CSS border-style can't honor an explicit dash_array — lossy mapping to
        # the dashed/solid keyword is the accepted tradeoff for this surface.
        "--dbt-system-input-border-style": (
            "dashed" if theme["input_border_dashed"] else "solid"
        ),
        "--dbt-system-menu-background": background,
        "--dbt-system-radius": f"{theme['border_radius']:g}px",
    }


def chrome_css_declarations(theme: ThemeChrome) -> str:
    """Semicolon-separated declarations for inline ``style`` on isolated chrome roots."""
    return "; ".join(
        f"{name}: {value}" for name, value in chrome_css_variables(theme).items()
    )


def theme_to_css(theme: ThemeChrome) -> str:
    """Render a ``:root { … }`` block for page-level chrome injection."""
    return f":root{{{chrome_css_declarations(theme)}}}"
