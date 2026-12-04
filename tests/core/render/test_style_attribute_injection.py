"""Authored style strings render without breaking the SVG or HTML around them."""

from __future__ import annotations

import pytest


def test_attr_name_rejects_markup_breaking_characters() -> None:
    from dbt_charts.core.render.errors import RenderError
    from dbt_charts.core.render.svg_utils import attr_name

    for name in ("a b", 'a="b"', "a<b", "a/b"):
        with pytest.raises(RenderError):
            attr_name(name)
