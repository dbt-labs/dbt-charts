"""0.9.0 -> 0.10.0: board ``auto_link`` becomes ``links.auto``
(dbt_charts.core.migrations.versions.v0_10_0).
"""

from __future__ import annotations

import warnings

import pytest

from dbt_charts.core.migrations import (
    MigrationError,
    SchemaMigrationWarning,
)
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
