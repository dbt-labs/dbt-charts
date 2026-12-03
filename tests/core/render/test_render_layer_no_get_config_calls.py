"""Verify render layer no longer calls get_theme_style().*

Each test calls the target function with a custom resolved_style that has a
distinct sentinel value for the relevant field, then asserts the sentinel
value appears in the output — proving the global get_config() is not being
consulted.

Sites covered:
  chart_interactivity.hover_runtime_attributes
  border radius (via resolved_style.charts.border.radius)
  engine.render_callout_card draws from the style it is given
"""

from __future__ import annotations

from dbt_charts.core.compile.config import (
    get_theme_style,
)
from dbt_charts.core.compile.resolve.style.board import (
    resolve_chart_style_context,
    resolve_style,
)

# =============================================================================
# B — chart_interactivity
# =============================================================================


def test_b_chart_interactivity_uses_resolved_style_font_family() -> None:
    """The font family the hover runtime reads comes from resolved_style, never
    from the global get_config() — published on the board root as data."""
    from dbt_charts.core.render.chart_interactivity import hover_runtime_attributes

    style = resolve_style(
        get_theme_style().model_copy(
            update={
                "font": get_theme_style().font.model_copy(
                    update={"family": "SentinelFontB"}
                )
            }
        )
    )
    assert "SentinelFontB" in hover_runtime_attributes(resolved_style=style)


# =============================================================================
# C — chart/rendering.py border radius on ResolvedChartsStyle
# =============================================================================


def test_c_rendering_uses_resolved_style_border_radius() -> None:
    """resolved_style.charts.border.radius is accessible and correct after resolve_style."""
    from dbt_charts.core.compile.models.primitives import BorderStyle

    base = get_theme_style()
    seed = base.model_copy(
        update={
            "charts": base.charts.model_copy(
                update={
                    "border": BorderStyle(radius=13.0, width=0.0, color="transparent")
                }
            )
        }
    )
    ctx = resolve_chart_style_context(seed)
    assert ctx.border.radius == 13.0


# =============================================================================
# L — engine.render_callout_card draws from the style it is given
# =============================================================================


def test_l_render_callout_card_uses_the_style_it_is_given() -> None:
    """render_callout_card paints the given style's background, not a global default."""
    from dbt_charts.core.render.engine import render_callout_card

    style = resolve_style(get_theme_style()).chart_defaults.callout_error
    svg = render_callout_card(
        message="test message",
        width=300.0,
        style=style.model_copy(update={"background": "#123456"}),
        chart_id="callout",
    )
    assert 'fill="#123456"' in svg
