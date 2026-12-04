"""0.9.0 -> 0.10.0: board ``auto_link`` becomes ``links.auto``
(dbt_charts.core.migrations.versions.v0_10_0).
"""

from __future__ import annotations

import warnings

import pytest

from dbt_charts.core.migrations import (
    MigrationError,
    SchemaMigrationWarning,
    migrate_yaml_text,
    prepare_board_mapping,
)
from dbt_charts.core.parse.parser import load_yaml_mapping
from dbt_charts.core.schema_catalog import (
    JsonObject,
    YamlSchemaCatalog,
    load_yaml_schema_catalog,
)

from ._engine_migrations import migrate_mapping

pytestmark = pytest.mark.filterwarnings(
    "ignore::dbt_charts.core.migrations.SchemaMigrationWarning"
)


@pytest.fixture
def catalog() -> YamlSchemaCatalog:
    return load_yaml_schema_catalog()


def _migrate(raw: JsonObject, catalog: YamlSchemaCatalog) -> JsonObject:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        return migrate_mapping(raw)


@pytest.mark.parametrize("value", [True, False])
def test_auto_link_becomes_links_auto(value: bool, catalog: YamlSchemaCatalog) -> None:
    migrated = _migrate({"title": "t", "auto_link": value, "rows": []}, catalog)
    assert migrated["links"] == {"auto": value}
    assert "auto_link" not in migrated


def test_a_nested_board_auto_link_is_refused_where_links_are_root_only(
    catalog: YamlSchemaCatalog,
) -> None:
    raw: JsonObject = {
        "title": "t",
        "rows": [{"title": "inner", "auto_link": True, "rows": []}],
    }
    with pytest.raises(MigrationError, match=r"rows\.0"):
        _migrate(raw, catalog)


def test_a_chart_named_auto_link_in_a_rows_map_keeps_its_name(
    catalog: YamlSchemaCatalog,
) -> None:
    chart: JsonObject = {"type": "bar", "query": "q", "x": "a", "y": "b"}
    raw: JsonObject = {
        "title": "t",
        "auto_link": True,
        "queries": {"q": {"sql": "select 1 as a, 2 as b"}},
        "rows": [{"auto_link": chart}],
    }
    migrated = _migrate(raw, catalog)
    assert migrated["links"] == {"auto": True}
    assert migrated["rows"] == [{"auto_link": chart}]


def test_a_current_board_is_left_alone() -> None:
    raw: JsonObject = {"title": "t", "links": {"auto": True, "open": "modal"}}
    assert prepare_board_mapping(raw) == raw


def test_text_rewrite_moves_the_key(catalog: YamlSchemaCatalog) -> None:
    text = "title: t\nauto_link: true\nrows:\n  - c\n"
    rewritten = migrate_yaml_text(text)
    mapping = load_yaml_mapping(rewritten)
    assert mapping["links"] == {"auto": True}
    assert "auto_link" not in mapping
    assert "rows:\n  - c\n" in rewritten
