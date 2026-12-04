"""Migration coverage for the scaffold role names retired at 0.11.0
(`versions/v0_11_0.py`): `dbt-grays.muted`, `dbt-creams.border`,
`chrome.heading` and every other job name respell to the numbered stop that
holds the same color. Identity-path `Move`s with a value map, like the 0.9.0
token respell -- a retired name is still a valid string, so the current
schema never rejects it.

A numbered address (`dbt-grays.8`, `chrome[8]`) already named the step at
that index, so it is never touched.
"""

from __future__ import annotations

import copy
import textwrap
from typing import Any

from dbt_charts.core.migrations import prepare_board_mapping
from dbt_charts.core.migrations.migrations import migrate_yaml_text

OLD_GRAYS = {
    "canvas": "#FAFAFA",
    "surface-subtle": "#F7F8FA",
    "grid": "#EDEFF2",
    "border": "#DFE1E5",
    "grid-emphasis": "#D0D3D9",
    "disabled": "#B0B2B8",
    "subtitle": "#8A8C8F",
    "muted": "#626366",
    "inactive": "#494A4C",
    "heading": "#313233",
    "ink": "#222222",
    "void": "#161616",
}
OLD_CREAMS = {
    "canvas": "#FAF7F0",
    "surface-subtle": "#F5F2EB",
    "grid": "#E9E1D2",
    "border": "#DDD3C0",
    "grid-emphasis": "#CEC1AB",
    "disabled": "#B2A691",
    "subtitle": "#918878",
    "muted": "#6F685D",
    "inactive": "#56504A",
    "heading": "#403B37",
    "ink": "#2A2725",
    "void": "#1A1714",
}
_QUERIES = {"q": {"columns": ["a", "b"], "values": [[1, 2]]}}


def _board(**style: Any) -> dict[str, Any]:
    return {
        "title": "t",
        "style": style,
        "charts": {"c": {"type": "bar", "query": "q", "x": "a", "y": "b"}},
        "queries": _QUERIES,
        "rows": ["c"],
    }


def test_the_named_dotted_and_bracket_forms_land_on_numbered_stops() -> None:
    style = prepare_board_mapping(
        _board(
            background="dbt-grays.muted",
            font={"color": "chrome.ink"},
            border={"color": "dbt-creams.canvas"},
        )
    )["style"]
    assert style["background"] == "dbt-grays.8"
    assert style["font"]["color"] == "chrome[11]"
    assert style["border"]["color"] == "dbt-creams.1"


def test_a_chart_level_token_and_a_single_series_list_item_migrate() -> None:
    mapping = _board(
        charts={"color": {"categorical": {"single_series_palette": ["dbt-grays.ink"]}}}
    )
    mapping["charts"]["c"]["style"] = {"color": {"static": "chrome.muted"}}
    result = prepare_board_mapping(mapping)
    assert result["charts"]["c"]["style"]["marks"]["bar"]["color"] == "chrome[8]"
    series = result["style"]["charts"]["color"]["categorical"]["single_series_palette"]
    assert series == ["dbt-grays.11"]


def test_the_text_rewriter_respells_a_retired_name_on_disk() -> None:
    text = textwrap.dedent(
        "        title: t\n        style:\n          background: dbt-grays.muted\n        queries:\n          q:\n            columns: [a, b]\n            values: [[1, 2]]\n        rows:\n          - text: hello\n        "
    )
    migrated = migrate_yaml_text(text)
    assert "dbt-grays.8" in migrated
    assert "muted" not in migrated


def test_a_numbered_address_is_never_touched() -> None:
    mapping = _board(
        background="dbt-grays.8",
        border={"color": "chrome[8]"},
        font={"color": "dbt-creams.12"},
    )
    assert prepare_board_mapping(mapping)["style"] == {
        "background": "dbt-grays.8",
        "border": {"color": "chrome[8]"},
        "font": {"color": "dbt-creams.12"},
    }


def test_a_category_color_pin_migrates_and_compiles() -> None:
    mapping = _board(
        charts={
            "category_colors": {
                "region": {"values": {"East": "dbt-grays.muted", "West": "dbt-grays.4"}}
            }
        }
    )
    pins = prepare_board_mapping(mapping)["style"]["charts"]["category_colors"]
    assert pins["region"]["values"] == {"East": "dbt-grays.8", "West": "dbt-grays.4"}


def test_a_nested_boards_own_charts_migrate() -> None:
    """A scaffold token on a chart inside a sub-board's own `charts:` map."""
    inner = _board()
    inner["charts"]["c"]["style"] = {"color": {"static": "chrome.muted"}}
    inner["style"] = {
        "background": "dbt-grays.muted",
        "font": {"color": "dbt-grays.muted"},
    }
    mapping = _board()
    mapping["rows"] = [inner]
    result = prepare_board_mapping(mapping)["rows"][0]
    assert result["charts"]["c"]["style"]["marks"]["bar"]["color"] == "chrome[8]"
    assert result["style"] == {
        "background": "dbt-grays.8",
        "font": {"color": "dbt-grays.8"},
    }


def test_a_retired_name_in_a_role_shortcut_migrates_and_is_a_fixed_point() -> None:
    """`style.roles` values are board grammar and respell like any token."""
    mapping = _board(
        background="dbt-grays.muted",
        roles={"ink": "chrome.heading", "pin": "chrome.muted"},
    )
    once = prepare_board_mapping(copy.deepcopy(mapping))
    twice = prepare_board_mapping(copy.deepcopy(once))
    assert once["style"]["roles"] == {"ink": "chrome[10]", "pin": "chrome[8]"}
    assert once["style"]["background"] == "dbt-grays.8"
    assert once == twice


def test_a_scaffold_bound_to_another_role_is_not_respelled() -> None:
    mapping = _board(palettes={"surface": "dbt-creams"}, background="surface.canvas")
    assert prepare_board_mapping(mapping)["style"]["background"] == "surface.canvas"


_ROW_DIVIDER = "%s\nqueries:\n  q1:\n    type: values\n    columns: [month, revenue]\n    values:\n      - [a, 3]\ncharts:\n  c1:\n    type: table\n    query: q1\nrows: [c1]\n"
