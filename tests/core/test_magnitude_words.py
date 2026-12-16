"""A locale names the abbreviations its magnitudes print."""

from __future__ import annotations

from typing import get_args

import pytest
from pydantic import ValidationError

from dbt_charts.core.models.primitives import NumberLocale
from dbt_charts.core.text.board_text import NumberLocaleName, magnitude_words

_FR = {
    "decimal": ",",
    "thousands": ".",
    "grouping": [3],
    "currency": ["", " €"],
}


@pytest.mark.parametrize("name", get_args(NumberLocaleName))
def test_every_named_locale_has_its_words(name: NumberLocaleName) -> None:
    analytic, narrative = magnitude_words(name)
    assert all(w.strip() for w in (*analytic, *narrative))


@pytest.mark.parametrize(
    "words",
    [
        ["k", "M", "B"],
        ["k", "M", "B", "T", "P"],
        ["k", "", "B", "T"],
        ["k", "\xa0", "B", "T"],
    ],
)
def test_words_name_exactly_four_visible_tiers(words: list[str]) -> None:
    with pytest.raises(ValidationError):
        NumberLocale.model_validate({**_FR, "analytic": words})
