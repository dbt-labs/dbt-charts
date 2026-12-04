"""Migration coverage for the board-level ``style.color`` removal.

The key was inert — it never reached a renderer — so its removal is a
provable no-op and migration strips it. The tail is declared bare
(``("style", "color")``) even though every chart family's own ``style.color``
is live: ``_live_declares_tail`` fires the deletion only where the current
grammar has stopped declaring the tail. This file pins every position that
distinction decides — board root, nested board, chart — on both the in-memory
and the ``dct migrate`` text path.

``kpi.style.color`` is the same leaf retired one boundary earlier;
``test_kpi_style_color_deletion.py`` pins that half.
"""

from __future__ import annotations

import warnings
from typing import Any

import pytest

from dbt_charts.core.migrations import SchemaMigrationWarning, migrate_yaml_text
from dbt_charts.core.schema_catalog import YamlSchemaCatalog, load_yaml_schema_catalog

from ._engine_migrations import migrate_mapping


@pytest.fixture
def catalog() -> YamlSchemaCatalog:
    return load_yaml_schema_catalog()


def _migrate(raw: dict[str, Any], catalog: YamlSchemaCatalog) -> dict[str, Any]:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        return migrate_mapping(raw)


def _line_chart(color: str) -> dict[str, Any]:
    return {
        "query": "q",
        "type": "line",
        "x": "n",
        "y": "n",
        "style": {"color": {"static": color}},
    }


def test_root_style_color_migrates_cleanly(catalog: YamlSchemaCatalog) -> None:
    raw = {
        "title": "Test",
        "queries": {"q": {"type": "values", "rows": [{"n": 1}]}},
        "style": {"color": "#bf8700", "background": "#ffffff"},
        "charts": {"t": {"query": "q", "type": "table"}},
        "rows": ["t"],
    }
    migrated = _migrate(raw, catalog)
    assert "color" not in migrated["style"]
    assert migrated["style"]["background"] == "#ffffff"


def test_nested_board_style_color_migrates_cleanly(catalog: YamlSchemaCatalog) -> None:
    """A sub-board's style block is the same schema node as the root's, reached
    by a different route — the gate reads the position, not the depth."""
    raw = {
        "title": "Test",
        "queries": {"q": {"type": "values", "rows": [{"n": 1}]}},
        "charts": {"t": {"query": "q", "type": "table"}},
        "rows": [{"style": {"color": "#bf8700"}, "rows": ["t"]}],
    }
    migrated = _migrate(raw, catalog)
    assert "style" not in migrated["rows"][0]


def test_chart_style_color_survives_the_strip(catalog: YamlSchemaCatalog) -> None:
    """The gate's whole point: one leaf chain, dead on a board, live on a
    chart. Both authoring positions for a chart, since only the inline one
    shares a schema position with a nested board."""
    raw = {
        "title": "Test",
        "queries": {"q": {"type": "values", "rows": [{"n": 1}]}},
        "style": {"color": "#bf8700"},
        "charts": {"k": _line_chart("#123456")},
        "rows": ["k", _line_chart("#654321")],
    }
    migrated = _migrate(raw, catalog)
    assert "style" not in migrated
    line_stroke = ("marks", "line", "stroke", "color")

    def paint(chart: dict[str, Any]) -> Any:
        node = chart["style"]
        for step in line_stroke:
            node = node[step]
        return node

    assert paint(migrated["charts"]["k"]) == "#123456"
    assert paint(migrated["rows"][1]) == "#654321"


def test_yaml_text_rewrite_strips_only_the_board_keys(
    catalog: YamlSchemaCatalog,
) -> None:
    """The text path replays what the walk struck, so it agrees position for
    position: without that it would strike the chart's key chain too, diverge
    from the in-memory result, and `migrate_yaml_text` would refuse the file.

    Uses the uncapped `migrate_yaml_text`, not `dct migrate`'s capped
    entrypoint — this test only needs the walk, not the cap's own behavior.
    """
    migrated = migrate_yaml_text(
        "title: Test\nqueries:\n  q: {type: values, rows: [{n: 1}]}\nstyle:\n  color: '#bf8700'\n  background: '#ffffff'\ncharts:\n  k:\n    query: q\n    type: line\n    x: n\n    y: n\n    style:\n      color:\n        static: '#123456'\nrows:\n- style:\n    color: '#abcdef'\n  rows:\n  - k\n"
    )
    assert "'#bf8700'" not in migrated
    assert "'#abcdef'" not in migrated
    assert "#123456" in migrated
    assert "background: '#ffffff'" in migrated
