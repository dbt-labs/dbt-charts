"""The four inert ``grid:`` keys and how each one goes away.

``row_height``, ``default_width`` and ``default_height`` were schema-valid and
ignored, so they leave through the ``Deletion`` boundary declared in
``versions/v0_6_0.py`` (0.5.0 -> 0.6.0) -- authored boards migrate clean.

``gap`` was inert too, but its tail also matches the live
``style.layout.grid.gap``: it is legal only root-anchored
(``validate_declarations``'s ``retired_at_root``), with ``_live_declares_tail``
holding the firing off the layout slot. Its strip names the replacement.
"""

from __future__ import annotations

import warnings
from typing import Any

import pytest

from dbt_charts.core.migrations import SchemaMigrationWarning
from dbt_charts.core.schema_catalog import YamlSchemaCatalog, load_yaml_schema_catalog

from ._engine_migrations import migrate_mapping

DELETED_GRID_KEYS = ("row_height", "default_width", "default_height", "gap")


@pytest.fixture
def catalog() -> YamlSchemaCatalog:
    return load_yaml_schema_catalog()


def _migrate(raw: dict[str, Any], catalog: YamlSchemaCatalog) -> dict[str, Any]:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        return migrate_mapping(raw)


def _grid_board(**grid_keys: Any) -> dict[str, Any]:
    return {
        "charts": {
            "sales": {"type": "bar", "query": "revenue", "x": "month", "y": "amount"}
        },
        "grid": {"columns": 24, **grid_keys, "items": [{"item": "sales", "width": 12}]},
    }


def test_inert_grid_keys_stripped_from_authored_board(
    catalog: YamlSchemaCatalog,
) -> None:
    raw = _grid_board(row_height="120px", default_width=8, default_height=1)
    migrated = _migrate(raw, catalog)
    grid = migrated["grid"]
    assert not set(grid) & set(DELETED_GRID_KEYS)
    assert grid["columns"] == 24
    assert grid["items"] == [{"item": "sales", "width": 12}]


def test_nested_board_grid_keys_stripped(catalog: YamlSchemaCatalog) -> None:
    """A grid inside a nested board is reached by the same walk."""
    raw: dict[str, Any] = {
        "charts": {
            "sales": {"type": "bar", "query": "revenue", "x": "month", "y": "amount"}
        },
        "rows": [
            {
                "title": "Section",
                "grid": {
                    "columns": 12,
                    "row_height": "200px",
                    "items": [{"item": "sales"}],
                },
            }
        ],
    }
    migrated = _migrate(raw, catalog)
    assert "row_height" not in migrated["rows"][0]["grid"]


def test_style_layout_grid_gap_survives_the_grid_deletions(
    catalog: YamlSchemaCatalog,
) -> None:
    """The live style key must survive the root gap's own deletion -- the
    tail matches both."""
    raw = _grid_board(gap="md")
    raw["style"] = {"layout": {"grid": {"gap": 20.0, "columns": 24}}}
    migrated = _migrate(raw, catalog)
    assert migrated["style"]["layout"]["grid"] == {"gap": 20.0, "columns": 24}


def test_grid_gap_strip_names_the_style_key(catalog: YamlSchemaCatalog) -> None:
    """The removal has a working replacement, so the warning names it."""
    with pytest.warns(SchemaMigrationWarning, match="style.layout.grid.gap"):
        migrate_mapping(_grid_board(gap="md"))


AXIS_GRID_BOARDS = {
    "chart style": (
        "charts:\n  c1:\n    type: line\n    query: q1\n    x: x\n    y: x\n    style:\n      axis_x:\n        grid:\n          gap: 4\nrows:\n  - c1",
        "charts.c1.style.axis_x.grid.gap",
    ),
    "layer axis": (
        "charts:\n  c1:\n    type: line\n    query: q1\n    x: x\n    y: x\n    layers:\n      - type: line\n        y: x\n        axis_y:\n          grid:\n            gap: 4\nrows:\n  - c1",
        "charts.c1.layers.0.axis_y.grid.gap",
    ),
    "inline chart in rows": (
        "rows:\n  - type: line\n    query: q1\n    x: x\n    y: x\n    layers:\n      - type: line\n        y: x\n        axis_y:\n          grid:\n            gap: 4",
        "rows.0.layers.0.axis_y.grid.gap",
    ),
}
