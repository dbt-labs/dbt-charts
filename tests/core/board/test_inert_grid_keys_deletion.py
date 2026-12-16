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
