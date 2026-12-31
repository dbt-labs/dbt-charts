"""SVG chart text selectability — cursor and ::selection CSS rules.

All chart text must show cursor:text so users know it is selectable. Interaction,
so it ships in the host stylesheet beside the runtime, never inside a board.
"""

from dbt_charts.core.render.controls import controls_stylesheet


def test_chart_text_cursor_is_text() -> None:
    styles = controls_stylesheet()
    assert ".dbt-chart text" in styles
    assert "cursor: text" in styles
    # pointer-events: auto overrides the inherited none from the engine's <g pointer-events="none">
    assert "pointer-events: auto" in styles


def test_chart_text_selection_highlight_present() -> None:
    """Opaque, with its own ink: a tint over a dark mark shows nothing."""
    styles = controls_stylesheet()
    start = styles.index(".dbt-chart text::selection")
    body = styles[styles.index("{", start) + 1 : styles.index("}", start)]
    declarations = dict(
        line.strip().rstrip(";").split(": ", 1) for line in body.strip().splitlines()
    )

    assert declarations["background"] == "var(--dbt-system-accent, #667eea)"
    assert declarations["fill"] == "#fff"


def test_clickable_chart_text_shows_the_pointer_over_the_text_cursor() -> None:
    # `.dbt-chart text` sets cursor: text on the text element itself, so a pointer set on the
    # chart never reaches it; an armed item, the text inside an armed legend entry, and the
    # clear control each need their own rule.
    styles = controls_stylesheet()
    for selector in (
        ".dbt-chart text[data-dbt-armed]",
        ".dbt-chart [data-dbt-armed] text",
        ".dbt-chart text[data-dbt-clear-var]",
    ):
        start = styles.index(selector)
        assert "cursor: pointer" in styles[start : styles.index("}", start)], selector
