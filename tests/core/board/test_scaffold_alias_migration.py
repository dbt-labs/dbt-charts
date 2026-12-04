"""Migration coverage for the retired scaffold aliases
(dbt_charts.core.migrations.versions.v0_11_0): `separator`,
`fill-muted`, `spark-empty`, `placeholder` and `accent` on `dbt-grays` and
`dbt-creams` respell to a numbered step or `info.solid-hover`.
"""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.migrations import prepare_board_mapping
from dbt_charts.core.migrations.migrations import (
    migrate_yaml_text,
)

_CASES = [
    ("dbt-grays.separator", "dbt-grays.4"),
    ("dbt-grays.fill-muted", "dbt-grays.3"),
    ("dbt-grays.spark-empty", "dbt-grays.5"),
    ("dbt-grays.placeholder", "dbt-grays.8"),
    ("dbt-grays.accent", "info.solid-hover"),
    ("dbt-creams.separator", "dbt-creams.4"),
    ("dbt-creams.fill-muted", "dbt-creams.3"),
    ("dbt-creams.spark-empty", "dbt-creams.5"),
    ("dbt-creams.placeholder", "dbt-creams.8"),
    ("dbt-creams.accent", "info.solid-hover"),
]

_QUERIES = {"q": {"columns": ["a", "b"], "values": [[1, 2]]}}


def _chart(color: str) -> dict[str, Any]:
    return {
        "type": "bar",
        "query": "q",
        "x": "a",
        "y": "b",
        "style": {"color": {"static": color}},
    }


def _board(color: str) -> dict[str, Any]:
    return {
        "title": "t",
        "style": {
            "charts": {"category_colors": {"region": {"values": {"A": color}}}},
        },
        "charts": {"c": _chart(color)},
        "queries": _QUERIES,
        "rows": ["c"],
    }


@pytest.mark.parametrize(("old", "new"), _CASES)
def test_a_retired_alias_respells_wherever_a_color_is_authored(
    old: str, new: str
) -> None:
    result = prepare_board_mapping(_board(old))

    assert result["charts"]["c"]["style"]["marks"]["bar"]["color"] == new
    assert result["style"]["charts"]["category_colors"]["region"]["values"]["A"] == new


@pytest.mark.parametrize(("old", "new"), _CASES)
def test_a_retired_alias_in_a_nested_boards_chart_respells(old: str, new: str) -> None:
    mapping = _board("category[1]")
    mapping["rows"] = [{"charts": {"n": _chart(old)}, "rows": ["n"]}, "c"]

    result = prepare_board_mapping(mapping)

    assert result["rows"][0]["charts"]["n"]["style"]["marks"]["bar"]["color"] == new


def test_a_ladder_step_is_left_alone() -> None:
    mapping = _board("dbt-grays.4")
    mapping["charts"]["c"]["style"] = {"marks": {"bar": {"color": "dbt-grays.4"}}}

    assert prepare_board_mapping(mapping) == mapping


def test_migrate_yaml_text_rewrites_the_authored_text_to_the_dev_boundary() -> None:
    text = (
        "title: t\n"
        "style:\n  charts:\n    category_colors:\n      region:\n"
        "        values:\n          A: dbt-grays.separator\n"
        "rows:\n  - text: hello\n"
    )

    migrated = migrate_yaml_text(text)

    assert "dbt-grays.4" in migrated
    assert "separator" not in migrated
