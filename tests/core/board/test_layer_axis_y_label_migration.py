"""Migration test for the 0.5.0 -> 0.6.0 layer axis_y label -> labels rename.

Layer-level ``axis_y.label:`` (tick-label format patch, ``LayerAxisYLabel`` in
0.5.0) renamed to ``axis_y.labels:`` (``LayerAxisYLabels`` now) so the
layer-level ``axis_y`` grammar matches the chart-level ``AxisYStyle`` spelling
(``style.axis_y.labels``, inherited from ``BaseAxisStyle``) — the only field
name the two ``axis_y`` grammars disagreed on. Declared via
``suffix_rename_moves`` in ``compile/migrations/versions/v0_6_0.py``'s
``AXIS_Y_LABEL_RENAMES``, anchored two segments deep (``("axis_y", "labels")``
-> ``("axis_y", "label")``) — see that module's docstring for why the anchor
is hygiene, not a load-bearing guard against ``TypedLayerBase.label``, the
layer's own unrelated top-level measure-name field.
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


def _board_with_layer_axis_y_label() -> dict[str, Any]:
    return {
        "charts": {
            "combo": {
                "type": "bar",
                "query": "q",
                "x": "month",
                "y": "revenue",
                "layers": [
                    {
                        "type": "line",
                        "y": "growth_pct",
                        "axis_y": {"label": {"format": ".1%"}},
                    }
                ],
            }
        },
        "rows": ["combo"],
    }


def test_layer_axis_y_label_migrates_to_labels(catalog: YamlSchemaCatalog) -> None:
    """A board authoring the old ``layers[].axis_y.label`` shape migrates to
    ``labels`` and still compiles against the current schema."""
    migrated = _migrate(_board_with_layer_axis_y_label(), catalog)
    layer_axis_y = migrated["charts"]["combo"]["layers"][0]["axis_y"]
    assert layer_axis_y["labels"] == {"format": ".1%"}
    assert "label" not in layer_axis_y


def test_layer_axis_y_label_and_own_label_coexist_and_migrate_independently(
    catalog: YamlSchemaCatalog,
) -> None:
    """Both fields authored together: only ``axis_y.label`` renames; the
    layer's own ``label`` (measure name) passes through unchanged.

    The load-bearing regression guard for the anchoring: a board carrying
    only the layer's own top-level ``label:`` validates clean against the
    *current* schema already, so ``migrate_mapping`` short-circuits before
    any move runs and never actually exercises the anti-collision behavior.
    Pairing it with the old-grammar ``axis_y.label`` here forces a real
    migration pass while the sibling field is present."""
    raw = _board_with_layer_axis_y_label()
    raw["charts"]["combo"]["layers"][0]["label"] = "Growth"
    migrated = _migrate(raw, catalog)
    layer = migrated["charts"]["combo"]["layers"][0]
    assert layer["label"] == "Growth"
    assert layer["axis_y"]["labels"] == {"format": ".1%"}
    assert "label" not in layer["axis_y"]


EXPECTED_AXIS_Y_LABEL_MOVES = (
    "charts.*.layers.*.axis_y.label",
    "cols.*.*.layers.*.axis_y.label",
    "cols.*.layers.*.axis_y.label",
    "grid.items.*.item.layers.*.axis_y.label",
    "rows.*.*.layers.*.axis_y.label",
    "rows.*.layers.*.axis_y.label",
    "tabs.items.*.cols.*.*.layers.*.axis_y.label",
    "tabs.items.*.cols.*.layers.*.axis_y.label",
    "tabs.items.*.grid.items.*.item.layers.*.axis_y.label",
    "tabs.items.*.rows.*.*.layers.*.axis_y.label",
    "tabs.items.*.rows.*.layers.*.axis_y.label",
)
