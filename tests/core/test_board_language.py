"""A board's language selects the word catalog its generated words print from."""

from __future__ import annotations

import textwrap
from typing import get_args

import pytest
from pydantic import ValidationError

from dbt_charts import _engine
from dbt_charts.core.compile import compile
from dbt_charts.core.compile.models.primitives import LanguageCode, Regional


def _regional(**fields: object) -> Regional:
    return Regional.model_validate(fields)


def test_the_binding_formats_plural_messages() -> None:
    assert _engine.message("ru", "series.count", 3) == "3 серии"
    assert _engine.message("de", "tab.title", args={"n": "2"}) == "Tab 2"
    assert "de" in _engine.languages()
    with pytest.raises(ValueError, match="supported: en, de"):
        _engine.message("xx", "tab.title", args={"n": "2"})


@pytest.mark.parametrize(
    ("fields", "language"),
    [
        ({}, "en"),
        ({"locale": {"time": "de-DE"}}, "de"),
        ({"locale": {"time": "zh-TW"}}, "zh"),
        ({"locale": {"time": "nb-NO"}}, "nb"),
        ({"locale": {"time": "de-DE"}, "language": "fr"}, "fr"),
        ({"locale": {"time": "ar-EG"}, "language": "ja"}, "ja"),
    ],
)
def test_the_language_derives_from_the_time_locale_unless_authored(
    fields: dict[str, object], language: str
) -> None:
    assert _regional(**fields).resolved_language == language


def test_a_locale_without_a_catalog_or_a_custom_definition_is_english() -> None:
    assert _regional(locale={"time": "ar-EG"}).resolved_language == "en"
    custom = {
        "date_time": "%x, %X",
        "date": "%Y-%m-%d",
        "time": "%H:%M:%S",
        "periods": ["AM", "PM"],
        "days": ["a", "b", "c", "d", "e", "f", "g"],
        "short_days": ["a", "b", "c", "d", "e", "f", "g"],
        "months": [str(i) for i in range(12)],
        "short_months": [str(i) for i in range(12)],
        "week_start": "monday",
    }
    assert _regional(locale={"time": custom}).resolved_language == "en"
    assert _regional(locale={"time": custom}, language="de").resolved_language == "de"


def test_an_unknown_language_errors_with_the_supported_ones() -> None:
    with pytest.raises(ValidationError, match="Input should be 'en', 'de'"):
        _regional(language="xx")


def test_the_language_codes_are_the_engines_catalogs() -> None:
    assert list(get_args(LanguageCode)) == _engine.languages()


def _nested(root: str, nested: str) -> str:
    return f"""
title: Root
regional:
{textwrap.indent(root, "  ")}
rows:
  - title: Nested
    regional:
{textwrap.indent(nested, "      ")}
    text: Hi
"""


def test_a_nested_language_is_compared_resolved() -> None:
    same = compile(_nested("locale:\n  time: de-DE", "language: de"))
    assert same.success
    differs = compile(_nested("locale:\n  time: de-DE", "language: fr"))
    (error,) = differs.errors
    assert error.fields["authored"] == "language: fr"
    assert error.fields["root"] == "language: de"
