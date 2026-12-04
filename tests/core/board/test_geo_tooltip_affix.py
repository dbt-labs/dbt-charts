"""A FormatConfig affix reaching a geo chart's tooltip resolves whole, for the hover
card to compose (``NativeTooltipAffixFeature``)."""

from __future__ import annotations

import html
import re
from typing import Any

import pytest
import yaml

from .._svg_render import render_board_to_svg


def _geo_cards(chart: dict[str, Any]) -> list[str]:
    board = {
        "title": "t",
        "queries": {
            "q": {
                "type": "values",
                "rows": [
                    {"state_id": "06", "lat": 37.0, "lng": -120.0, "pop": 2400.0},
                    {"state_id": "36", "lat": 40.0, "lng": -75.0, "pop": 1200.0},
                ],
            }
        },
        "charts": {"c": {"query": "q", **chart}},
        "rows": ["c"],
        "style": {
            "formats": {"eur": {"spec": ",.0f", "suffix": " €"}},
            "charts": {"tooltip": {"format": "eur"}},
        },
    }
    svg = render_board_to_svg(yaml.safe_dump(board))
    labels = [html.unescape(x) for x in re.findall(r'aria-label="([^"]*)"', svg)]
    return [x for x in labels if ": " in x and "legend" not in x.lower()]


@pytest.mark.parametrize(
    "chart",
    [
        {"type": "geoshape", "geo_source": "us-states", "lookup": "state_id"}
        | {"value": "pop"},
        {
            "type": "point_map",
            "latitude": "lat",
            "longitude": "lng",
            "size": "pop",
            "projection": "albersUsa",
        },
    ],
    ids=["geoshape", "point_map"],
)
def test_a_geo_hover_card_paints_the_affix(chart: dict[str, Any]) -> None:
    cards = _geo_cards(chart)
    assert any("Pop: 1,200 €" in card for card in cards), cards
