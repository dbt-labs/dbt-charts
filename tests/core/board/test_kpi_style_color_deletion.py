"""Migration coverage for kpi's ``style.color``, retired at 0.5.0 -> 0.6.0.

kpi's was the family's sole bare-string ``color`` — every other family types
``style.color`` as an object — and it is the leaf's other retired position
beside the board-level one (``test_style_root_color_deletion.py``). Both are
declared on the same bare tail; ``_live_declares_tail`` is what confines each
to the positions that lost it. The theme-level slot,
``style.charts.kpi.color``, is a different field retired in the same release
and covered here too.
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


def test_kpi_style_color_migrates_and_other_families_keep_theirs(
    catalog: YamlSchemaCatalog,
) -> None:
    raw = {
        "title": "Test",
        "queries": {"q": {"type": "values", "rows": [{"n": 1}]}},
        "charts": {
            "k": {
                "type": "kpi",
                "query": "q",
                "value": "n",
                "style": {"color": "#bf8700"},
            },
            "l": {
                "type": "line",
                "query": "q",
                "x": "n",
                "y": "n",
                "style": {"color": {"categorical": {"palette": ["#123456"]}}},
            },
        },
        "rows": ["k", "l"],
    }
    migrated = _migrate(raw, catalog)
    assert "style" not in migrated["charts"]["k"]
    assert migrated["charts"]["l"]["style"]["color"] == {
        "categorical": {"palette": ["#123456"]}
    }


def test_theme_level_kpi_color_migrates_and_says_so(catalog: YamlSchemaCatalog) -> None:
    """Not an inert key: it painted the value text, so the strip changes how
    the board looks and the author has to hear about it."""
    raw = {
        "title": "Test",
        "queries": {"q": {"type": "values", "rows": [{"n": 1}]}},
        "style": {"charts": {"kpi": {"color": "#bf8700"}}},
        "charts": {"t": {"query": "q", "type": "table"}},
        "rows": ["t"],
    }
    with pytest.warns(
        SchemaMigrationWarning, match="style.charts.kpi.value.font.color"
    ):
        migrated = migrate_mapping(raw)
    assert "style" not in migrated


def test_a_chart_id_containing_a_dot_does_not_capture_a_sibling(
    catalog: YamlSchemaCatalog,
) -> None:
    """A chart id is author-chosen and may legally contain a dot.

    Struck paths are segment tuples for this: joined on dots, the retired
    `charts.a.style.color` would also name the chart called `a.style.color`,
    and the rewriter resolved it to that sibling's key line instead.
    """
    migrated = migrate_yaml_text(
        "charts:\n  a:\n    type: kpi\n    query: q\n    value: n\n    style:\n      color: '#bf8700'\n      align: center\n  a.style.color:\n    type: table\n    query: q\nrows:\n- a\n- a.style.color\nqueries:\n  q: {type: values, rows: [{n: 1}]}\n"
    )
    assert "'#bf8700'" not in migrated
    assert "align: center" in migrated
    assert "  a.style.color:\n    type: table" in migrated
