"""0.9.0 -> 0.10.0: ``legend.position`` scalar becomes ``{edge, align, overlay}``
(dbt_charts.core.migrations.versions.v0_10_0).
"""

from __future__ import annotations

import warnings
from typing import Any

import pytest

from dbt_charts.core.migrations import (
    SchemaMigrationWarning,
    collect_migration_notices,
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


def _bar(position: Any) -> dict[str, Any]:
    return {
        "title": "t",
        "charts": {
            "c": {
                "type": "bar",
                "query": "q",
                "x": "a",
                "y": "b",
                "style": {"legend": {"position": position}},
            }
        },
        "rows": ["c"],
    }


def _pie(position: Any) -> dict[str, Any]:
    return {
        "title": "t",
        "charts": {
            "p": {
                "type": "pie",
                "query": "q",
                "theta": "b",
                "style": {"legend": {"position": position}},
            }
        },
        "rows": ["p"],
    }


def _chart(position: Any, kind: str = "bar") -> dict[str, Any]:
    chart: dict[str, Any] = {
        "type": kind,
        "query": "q",
        "style": {"legend": {"position": position}},
    }
    chart.update({"theta": "b"} if kind == "pie" else {"x": "a", "y": "b"})
    return chart


def test_a_current_mapping_is_left_alone() -> None:
    raw = _bar(None)
    raw["charts"]["c"]["style"] = {
        "key": {
            "legend": {"position": {"edge": "top", "align": "end", "overlay": True}}
        }
    }
    assert prepare_board_mapping(raw) == raw


def test_prepare_board_mapping_migrates_an_old_board_without_dct_migrate() -> None:
    migrated = prepare_board_mapping(_bar("top-left"))
    assert migrated["charts"]["c"]["style"]["key"]["legend"]["position"] == {
        "edge": "top",
        "align": "start",
        "overlay": True,
    }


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


def test_family_theme_slot_migrates_per_family(catalog: YamlSchemaCatalog) -> None:
    raw: dict[str, Any] = {
        "title": "t",
        "style": {
            "charts": {
                "legend": {"position": "bottom"},
                "bar": {"legend": {"position": "top-right"}},
                "pie": {"legend": {"position": "top-right"}},
            }
        },
        "rows": ["c"],
    }
    legends = _migrate(raw, catalog)["style"]["charts"]
    assert legends["key"]["legend"]["position"] == {"edge": "bottom", "overlay": False}
    assert legends["bar"]["key"]["legend"]["position"] == {
        "edge": "top",
        "align": "end",
        "overlay": True,
    }
    assert legends["pie"]["key"]["legend"]["position"] == {
        "edge": "top",
        "align": "end",
    }


def test_dropping_a_pie_corner_overlay_is_reported(catalog: YamlSchemaCatalog) -> None:
    with collect_migration_notices() as notices:
        migrate_mapping(_pie("top-left"))
    assert any("overlay was dropped" in notice.message for notice in notices)


def test_a_pie_cardinal_drops_its_pinned_defaults_silently(
    catalog: YamlSchemaCatalog,
) -> None:
    with collect_migration_notices() as notices:
        migrate_mapping(_pie("bottom"))
    assert not any("overlay was dropped" in notice.message for notice in notices)


def test_text_rewrite_expands_the_scalar_in_place(catalog: YamlSchemaCatalog) -> None:
    text = "title: t\ncharts:\n  c:\n    type: bar\n    query: q\n    x: a\n    y: b\n    style:\n      legend:\n        position: bottom-right\n        direction: horizontal\nrows:\n  - c\n"
    rewritten = migrate_yaml_text(text)
    legend = load_yaml_mapping(rewritten)["charts"]["c"]["style"]["key"]["legend"]
    assert legend["position"] == {"edge": "bottom", "align": "end", "overlay": True}
    assert legend["direction"] == "horizontal"
    assert "rows:\n  - c\n" in rewritten


def test_text_rewrite_of_a_pie_corner_writes_edge_and_align(
    catalog: YamlSchemaCatalog,
) -> None:
    text = "title: t\ncharts:\n  p:\n    type: pie\n    query: q\n    theta: b\n    style:\n      legend:\n        position: top-left\nrows:\n  - p\n"
    rewritten = migrate_yaml_text(text)
    assert load_yaml_mapping(rewritten)["charts"]["p"]["style"]["key"]["legend"] == {
        "position": {"edge": "top", "align": "start"}
    }


@pytest.mark.parametrize("nesting", ["rows", "cols"])
def test_a_chart_inside_a_sub_board_migrates(
    nesting: str, catalog: YamlSchemaCatalog
) -> None:
    raw: dict[str, Any] = {
        "title": "t",
        nesting: [{"title": "sub", nesting: [_chart("left")]}],
    }
    migrated = _migrate(raw, catalog)
    legend = migrated[nesting][0][nesting][0]["style"]["key"]["legend"]
    assert legend["position"] == {"edge": "left", "overlay": False}


def test_a_sub_boards_own_charts_map_migrates(catalog: YamlSchemaCatalog) -> None:
    raw: dict[str, Any] = {
        "title": "t",
        "rows": [
            {"title": "sub", "charts": {"c": _chart("bottom-right")}, "rows": ["c"]}
        ],
    }
    migrated = _migrate(raw, catalog)
    position = migrated["rows"][0]["charts"]["c"]["style"]["key"]["legend"]["position"]
    assert position == {"edge": "bottom", "align": "end", "overlay": True}


def test_a_sub_boards_theme_slot_migrates_once_per_family(
    catalog: YamlSchemaCatalog,
) -> None:
    raw: dict[str, Any] = {
        "title": "t",
        "rows": [
            {
                "title": "sub",
                "style": {"charts": {"legend": {"position": "top"}}},
                "rows": [_chart("right", "pie")],
            }
        ],
    }
    migrated = _migrate(raw, catalog)
    sub = migrated["rows"][0]
    assert sub["style"]["charts"]["key"]["legend"]["position"]["edge"] == "top"
    assert sub["rows"][0]["style"]["key"]["legend"]["position"] == {"edge": "right"}


def test_text_rewrite_reaches_a_sub_board(catalog: YamlSchemaCatalog) -> None:
    text = "title: t\nrows:\n  - title: sub\n    rows:\n      - type: bar\n        query: q\n        x: a\n        y: b\n        style:\n          legend:\n            position: top-left\n"
    rewritten = migrate_yaml_text(text)
    legend = load_yaml_mapping(rewritten)["rows"][0]["rows"][0]["style"]["key"][
        "legend"
    ]
    assert legend["position"] == {"edge": "top", "align": "start", "overlay": True}
