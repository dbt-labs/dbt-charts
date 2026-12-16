"""A board's language selects the word catalog its generated words print from."""

from __future__ import annotations

import textwrap
from typing import get_args

import pytest
from pydantic import ValidationError

from dbt_charts import _engine
from dbt_charts.core.models.primitives import LanguageCode, Regional


def _regional(**fields: object) -> Regional:
    return Regional.model_validate(fields)


def test_the_binding_formats_plural_messages() -> None:
    assert _engine.message("ru", "series.count", 3) == "3 серии"
    assert _engine.message("de", "tab.title", args={"n": "2"}) == "Tab 2"
    assert "de" in _engine.languages()
    with pytest.raises(ValueError, match="supported: en, de"):
        _engine.message("xx", "tab.title", args={"n": "2"})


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
