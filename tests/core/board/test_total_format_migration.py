"""Migration test for the 0.6.0 -> 0.7.0 pie ``total.format`` -> ``style.total.value.format``
move.

Pie/donut ``total.format`` moved from chart-root copy to style paint -- it
never belonged beside ``total.label`` (author intent, chart-local copy) when
every other format field in the schema lives in style. Declared via
``suffix_rename_moves`` in
``compile/migrations/versions/v0_7_0.py``'s ``TOTAL_FORMAT_RENAMES``, same
mechanism as ``THRESHOLD_RENAMES``
(``tests/core/compile/test_threshold_migration.py``) despite the differing
tail depth -- ``suffix_rename_moves`` preserves the shared prefix regardless.
"""

from __future__ import annotations

import warnings
from typing import Any

import pytest

from dbt_charts.core.migrations import SchemaMigrationWarning
from dbt_charts.core.schema_catalog import YamlSchemaCatalog, load_yaml_schema_catalog

from ._engine_migrations import migrate_mapping


@pytest.fixture
def catalog() -> YamlSchemaCatalog:
    return load_yaml_schema_catalog()


def _migrate(raw: dict[str, Any], catalog: YamlSchemaCatalog) -> dict[str, Any]:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        return migrate_mapping(raw)


def _board_with_chart_root_total_format() -> dict[str, Any]:
    return {
        "charts": {
            "donut": {
                "type": "pie",
                "query": "q",
                "theta": "val",
                "color": "cat",
                "total": {"label": "Sessions", "format": "$,.0f"},
            }
        },
        "rows": ["donut"],
    }


def test_total_format_migrates_to_style_total_value_format(
    catalog: YamlSchemaCatalog,
) -> None:
    """A chart-root ``total.format`` migrates to ``style.total.value.format``
    and still compiles against the current schema; ``total.label`` (copy)
    is untouched, staying at chart root."""
    migrated = _migrate(_board_with_chart_root_total_format(), catalog)
    chart = migrated["charts"]["donut"]
    assert chart["total"] == {"label": "Sessions"}
    assert chart["style"]["total"]["value"]["format"] == "$,.0f"


EXPECTED_TOTAL_FORMAT_MOVES = (
    "charts.*.total.format",
    "cols.*.*.total.format",
    "cols.*.total.format",
    "grid.items.*.item.*.total.format",
    "grid.items.*.item.total.format",
    "rows.*.*.total.format",
    "rows.*.total.format",
    "tabs.items.*.cols.*.*.total.format",
    "tabs.items.*.cols.*.total.format",
    "tabs.items.*.grid.items.*.item.*.total.format",
    "tabs.items.*.grid.items.*.item.total.format",
    "tabs.items.*.rows.*.*.total.format",
    "tabs.items.*.rows.*.total.format",
)
