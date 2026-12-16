"""``date_year`` / ``date_quarter`` / ``date_month`` / ``date_week``: engine names
for a date axis's per-grain labels, restyled by redefining the name."""

from __future__ import annotations

from dbt_charts.core.models.schema_names import FormatAlias
from dbt_charts.core.text.predefined_formats import GRAIN_NAMES


def test_every_grain_has_a_name() -> None:
    assert set(GRAIN_NAMES) == {
        "date_year",
        "date_quarter",
        "date_month",
        "date_week",
    }


def test_the_grain_names_are_not_offered_as_completions() -> None:
    assert not set(GRAIN_NAMES) & set(FormatAlias.__args__)
