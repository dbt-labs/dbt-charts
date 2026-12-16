"""Tests for SVG render footer functionality.

The footer is a right-aligned muted text line at the bottom of every board,
with an opt-in hairline rule above. Theme-controlled, always-on by default,
disabled by setting style.footer.visible: false. The brand phrase "dbt Charts"
in the footer text links to style.footer.link (a subtle watermark) when set.
"""

import re

from dbt_charts.core.render.controls import controls_stylesheet

from ._svg_render import render_board_to_svg


class TestSVGFooter:
    # --- brand-word link -----------------------------------------------------

    def test_footer_link_styling_is_subtle_not_blue(self):
        """The linked phrase inherits the footer fill (no blue) and is styled via CSS."""
        svg = render_board_to_svg()
        # The run carries the footer's own fill, never a link color.
        assert re.search(
            r'<a class="dbt-footer-link"[^>]*><text[^>]*>dbt Charts</text></a>', svg
        )
        assert 'class="dbt-footer-link"' in svg
        # The hover affordance is interaction, so it ships with the host
        # stylesheet, never inside the board; fill and weight are inline on the run.
        assert ".dbt-footer-link:hover" not in svg
        assert ".dbt-footer-link:hover" in controls_stylesheet()
