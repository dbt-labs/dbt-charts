"""A table renders its content when every side of its padding is zero."""

import pytest

from dbt_charts.core.config import reset_config

from ._engine_render import render_chart_svg


@pytest.fixture(autouse=True)
def _reset():
    reset_config()
    yield
    reset_config()


# ==========================================================================
# table — no duplicate padding locals
# ==========================================================================


class TestTableRendererNoDuplicatePaddingLocals:
    def test_table_renders_with_zero_padding(self):
        """Regression: table renders correctly when padding=0."""
        svg = render_chart_svg(
            {
                "type": "table",
                "style": {"padding": {"left": 0, "right": 0, "top": 0, "bottom": 0}},
            },
            [{"a": "hello"}],
            width=400,
        )
        assert "hello" in svg
