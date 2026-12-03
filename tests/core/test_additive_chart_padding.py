"""Tests for additive chart padding semantics.

Per-chart padding (style.charts.padding) stacks ON TOP of card_padding
rather than replacing it. Theme default is {0,0,0,0} so existing boards
render identically (0 + card_pad = card_pad on all sides).
"""

from __future__ import annotations

import pytest

from dbt_charts.core.compile.config import get_theme_style


def test_compiled_padding_style_all_fields_required():
    """PaddingStyle requires all 4 sides — no defaults."""
    from pydantic import ValidationError

    from dbt_charts.core.compile.models.style.theme import PaddingStyle

    with pytest.raises(ValidationError):
        PaddingStyle(left=0, right=0, top=0)  # missing bottom


def test_compiled_charts_style_padding_field_exists():
    """ChartsStyle.padding is a PaddingStyle."""
    from dbt_charts.core.compile.models.style.theme import PaddingStyle

    kpi = get_theme_style("clarity")
    assert isinstance(kpi.charts.padding, PaddingStyle)


def test_theme_corpus_padding_field_compiles(compiled_themes):
    """All production themes compile with the required PaddingStyle field."""
    from dbt_charts.core.compile.models.style.theme import PaddingStyle

    for name, t in compiled_themes.items():
        assert isinstance(t.charts.padding, PaddingStyle), (
            f"Theme {name}: charts.padding is not PaddingStyle"
        )
