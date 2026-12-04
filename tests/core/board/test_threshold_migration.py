"""Migration test for the 0.6.0 -> 0.7.0 axis grid ``zero`` -> ``threshold``
rename.

The axis grid's threshold-rule sub-block, previously spelled ``zero``,
renamed to ``threshold`` (and widened onto the shared base grid class, so it
is now reachable at every axis slot, not just ``axis_y``). Declared via
``suffix_rename_moves`` in
``compile/migrations/versions/v0_7_0.py``'s ``THRESHOLD_RENAMES``, anchored
at the parent ``grid`` key
(``("grid", "threshold") -> ("grid", "zero")``) for self-documenting hygiene,
matching ``AXIS_Y_LABEL_RENAMES``'s own two-segment anchor in
``versions/v0_6_0.py`` — not
because a bare one-segment tail would incorrectly match the unrelated
``scale.continuous.zero`` boolean (it structurally can't; see that module's
docstring for why).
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


def _board_with_chart_local_grid_zero() -> dict[str, Any]:
    return {
        "charts": {
            "rev": {
                "type": "bar",
                "query": "q",
                "x": "month",
                "y": "revenue",
                "style": {
                    "axis_y": {
                        "grid": {"zero": {"color": "#ff0000", "width": 3.0}},
                        "scale": {"continuous": {"zero": False}},
                    }
                },
            }
        },
        "rows": ["rev"],
    }


def test_axis_y_grid_zero_migrates_to_threshold_at_chart_local_position(
    catalog: YamlSchemaCatalog,
) -> None:
    """A chart-local ``style.axis_y.grid.zero`` migrates to ``grid.threshold``
    and still compiles against the current schema."""
    migrated = _migrate(_board_with_chart_local_grid_zero(), catalog)
    grid = migrated["charts"]["rev"]["style"]["axis_y"]["grid"]
    assert grid["threshold"] == {"color": "#ff0000", "width": 3.0}
    assert "zero" not in grid


def test_scale_continuous_zero_boolean_is_untouched(catalog: YamlSchemaCatalog) -> None:
    """``scale.continuous.zero`` (an unrelated boolean one level over, same
    short tail) must survive the rename unrenamed and unmoved -- the
    load-bearing reason ``THRESHOLD_RENAMES`` anchors at the parent ``grid``
    key instead of a bare one-segment tail."""
    migrated = _migrate(_board_with_chart_local_grid_zero(), catalog)
    scale = migrated["charts"]["rev"]["style"]["axis_y"]["scale"]
    assert scale["continuous"]["zero"] is False
    assert "threshold" not in scale["continuous"]


def _board_with_board_level_grid_zero() -> dict[str, Any]:
    return {
        "charts": {"rev": {"type": "bar", "query": "q", "x": "month", "y": "revenue"}},
        "style": {
            "charts": {"axis_y": {"grid": {"zero": {"color": "#00ff00", "width": 1.5}}}}
        },
        "rows": ["rev"],
    }


def test_axis_y_grid_zero_migrates_to_threshold_at_board_level_position(
    catalog: YamlSchemaCatalog,
) -> None:
    """The board-level (channel-tier) ``style.charts.axis_y.grid.zero`` migrates
    to ``grid.threshold`` too -- a separate resolved position from the
    chart-local one above, both declared by the same two-segment-anchored
    move."""
    migrated = _migrate(_board_with_board_level_grid_zero(), catalog)
    grid = migrated["style"]["charts"]["axis_y"]["grid"]
    assert grid["threshold"] == {"color": "#00ff00", "width": 1.5}
    assert "zero" not in grid


EXPECTED_THRESHOLD_MOVES = (
    "charts.*.style.axis_y.grid.zero",
    "cols.*.*.style.axis_y.grid.zero",
    "cols.*.style.axis_y.grid.zero",
    "grid.items.*.item.*.style.axis_y.grid.zero",
    "grid.items.*.item.style.axis_y.grid.zero",
    "rows.*.*.style.axis_y.grid.zero",
    "rows.*.style.axis_y.grid.zero",
    "style.charts.area.axis_y.grid.zero",
    "style.charts.axis_y.grid.zero",
    "style.charts.bar.axis_y.grid.zero",
    "style.charts.heatmap.axis_y.grid.zero",
    "style.charts.histogram.axis_y.grid.zero",
    "style.charts.line.axis_y.grid.zero",
    "style.charts.scatter.axis_y.grid.zero",
    "tabs.items.*.cols.*.*.style.axis_y.grid.zero",
    "tabs.items.*.cols.*.style.axis_y.grid.zero",
    "tabs.items.*.grid.items.*.item.*.style.axis_y.grid.zero",
    "tabs.items.*.grid.items.*.item.style.axis_y.grid.zero",
    "tabs.items.*.rows.*.*.style.axis_y.grid.zero",
    "tabs.items.*.rows.*.style.axis_y.grid.zero",
    "tabs.items.*.style.charts.area.axis_y.grid.zero",
    "tabs.items.*.style.charts.axis_y.grid.zero",
    "tabs.items.*.style.charts.bar.axis_y.grid.zero",
    "tabs.items.*.style.charts.heatmap.axis_y.grid.zero",
    "tabs.items.*.style.charts.histogram.axis_y.grid.zero",
    "tabs.items.*.style.charts.line.axis_y.grid.zero",
    "tabs.items.*.style.charts.scatter.axis_y.grid.zero",
)
