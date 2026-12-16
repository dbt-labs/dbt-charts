"""d3's number and time locales come from the engine's vendored folder."""

from __future__ import annotations

from typing import get_args

import pytest

from dbt_charts import _engine
from dbt_charts.core.text.board_text import NumberLocaleName, TimeLocaleName


def test_the_locale_names_are_the_engines_folder() -> None:
    assert list(get_args(NumberLocaleName)) == _engine.number_locales()
    assert list(get_args(TimeLocaleName)) == _engine.time_locales()


def test_an_unknown_locale_raises() -> None:
    with pytest.raises(ValueError, match="unknown time locale 'pt-PT'"):
        _engine.time_locale("pt-PT")


def test_message_forms_come_in_category_order() -> None:
    forms = _engine.message_forms("ru", "duration.week")
    assert list(forms) == sorted(forms)
    assert len(forms) > 2
