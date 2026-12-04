"""A table's ``style.wrap`` of ``false`` or ``true`` becomes ``max_lines: 1`` or ``all`` at 0.13.0."""

from __future__ import annotations

import warnings

import pytest

from dbt_charts.core.migrations import (
    SchemaMigrationWarning,
    migrate_yaml_text,
)


@pytest.mark.parametrize(("wrap", "mode"), [("false", "1"), ("true", "all")])
def test_the_text_migration_respells_a_tab_pane_wrap(wrap: str, mode: str) -> None:
    text = (
        "title: T\ntabs:\n  items:\n    - title: a\n      style:\n"
        f"        charts:\n          table:\n            wrap: {wrap}\n"
        "      rows:\n        - text: hi\n"
    )
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        migrated = migrate_yaml_text(text)
    assert f"max_lines: {mode}" in migrated
    assert "wrap:" not in migrated


_TABLE = "\nqueries:\n  q:\n    type: values\n    rows:\n      - {a: x}\n%(board_style)s\ncharts:\n  t:\n    type: table\n    query: q\n%(chart_style)s\nrows:\n  - t\n"

_UNSET = ""
