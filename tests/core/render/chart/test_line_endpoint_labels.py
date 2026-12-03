"""Line endpoint-label pane invariants (D-053): the label gap rule and the theme corpus."""

from __future__ import annotations


def test_label_pane_min_pixel_gap_at_least_font_size():
    """Min pixel gap between adjacent labels must be >= font size.

    Regression: ``_LABEL_LINE_HEIGHT_MULTIPLIER`` was once 0.7, which let
    14pt labels nudge to 9.8px apart — narrower than the labels themselves,
    so the collision-avoidance algorithm produced overlapping bounding
    rects. The contract is that the multiplier is >= 1.0 so labels'
    bounding rects can never overlap on the y-axis. We assert the *rule*,
    not the literal value, so tuning the multiplier upward stays free.

    A unit test of the pixel<->data conversion formula in isolation cannot
    see whether the *delivered* pixel gap actually meets this floor — see
    ``test_endpoint_label_gap.py``, which measures it from rendered SVG.
    This test only pins the typographic rule the engine constant must satisfy.
    """
    from dbt_charts.core.constants.marks import ENDPOINT_LABEL_LINE_HEIGHT_MULTIPLIER

    multiplier = ENDPOINT_LABEL_LINE_HEIGHT_MULTIPLIER
    assert multiplier >= 1.0, (
        f"line_height_multiplier ({multiplier}) must be >= 1.0 "
        f"or adjacent label bounding rects can overlap"
    )


# ---------------------------------------------------------------------------
# 7. Theme corpus smoke test
# ---------------------------------------------------------------------------


def test_all_themes_compile_with_endpoint_labels_field(compiled_themes):
    """Every production theme must compile and resolve with the endpoint_labels field."""
    from dbt_charts.core.compile.resolve.style.board import resolve_style

    for _, style in compiled_themes.items():
        resolve_style(style)  # must not raise
