"""``style.frame.width`` leaves the grammar; a board's own width is root ``width:``.

The 0.11.0 boundary moves a root board's ``style.frame.width`` to root
``width:`` and strikes it from every inline nested board, where it never had an
effect (a nested board's ``width:`` is placement in its parent, and its frame
is ignored). Each claim is pinned at ``compile()``, where the migration, the
live schema and the sizing pass meet.
"""

from __future__ import annotations

import warnings
from typing import Any

import pytest

from dbt_charts.core.migrations import (
    SchemaMigrationWarning,
    migrate_yaml_text,
    prepare_board_mapping,
)
from dbt_charts.core.parse.parser import load_yaml_mapping

from ._compile_board import compile_board

_BODY = "\nqueries:\n  q:\n    type: values\n    rows:\n      - {k: a, v: 1}\ncharts:\n  c1: {query: q, type: bar, x: k, y: v}\n  c2: {query: q, type: bar, x: k, y: v}\ncols:\n  - c1\n  - c2\n"


def _quiet_prepare(raw: dict[str, Any]) -> dict[str, Any]:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SchemaMigrationWarning)
        return prepare_board_mapping(raw)


def test_root_frame_width_becomes_root_width_and_keeps_its_siblings() -> None:
    migrated = _quiet_prepare(
        {"style": {"frame": {"width": 1440, "margin": 12}}, "text": "hello"}
    )
    assert migrated == {
        "width": 1440,
        "style": {"frame": {"margin": 12}},
        "text": "hello",
    }


def test_a_frame_holding_only_width_leaves_no_empty_style() -> None:
    migrated = _quiet_prepare({"style": {"frame": {"width": 1440}}, "text": "hello"})
    assert migrated == {"width": 1440, "text": "hello"}


_NESTED = "\ntitle: T\nqueries:\n  q:\n    type: values\n    rows:\n      - {k: a, v: 1}\ncharts:\n  c1: {query: q, type: bar, x: k, y: v}\nrows:\n  - title: Inner\n    %s\n    rows:\n      - c1\n"


def test_inline_nested_frame_width_is_struck_not_moved() -> None:
    """It never affected the nested board; moving it to `width:` would place it."""
    raw = load_yaml_mapping(_NESTED % "style: {frame: {width: 400}}")
    inner = _quiet_prepare(raw)["rows"][0]
    assert "style" not in inner
    assert "width" not in inner


def test_inline_nested_frame_width_keeps_its_siblings() -> None:
    raw = load_yaml_mapping(_NESTED % "style: {frame: {width: 400, margin: 8}}")
    inner = _quiet_prepare(raw)["rows"][0]
    assert inner["style"] == {"frame": {"margin": 8}}


def test_inline_nested_frame_width_beside_placement_width_keeps_the_placement() -> None:
    raw = load_yaml_mapping(_NESTED % "width: '50%'\n    style: {frame: {width: 400}}")
    inner = _quiet_prepare(raw)["rows"][0]
    assert inner == {"title": "Inner", "width": "50%", "rows": ["c1"]}


def test_a_root_and_a_nested_frame_width_each_take_their_own_path() -> None:
    raw = load_yaml_mapping(
        "style: {frame: {width: 1500}}\n"
        + (_NESTED % "style: {frame: {width: 400}}").split("title: T\n", 1)[1]
    )
    migrated = _quiet_prepare(raw)
    assert migrated["width"] == 1500
    assert "style" not in migrated
    assert "style" not in migrated["rows"][0]


def test_text_rewrite_moves_the_root_key_in_place() -> None:
    text = "title: T\nstyle:\n  # keep\n  frame:\n    width: 1440\n    margin: 12\ntext: hello\n"
    migrated = migrate_yaml_text(text)
    doc = load_yaml_mapping(migrated)
    assert doc["width"] == 1440
    assert doc["style"] == {"frame": {"margin": 12}}
    assert "# keep" in migrated


def test_text_rewrite_leaves_no_empty_style_when_frame_held_only_width() -> None:
    text = "title: T\nstyle:\n  frame:\n    width: 1440\ntext: hello\n"
    migrated = migrate_yaml_text(text)
    doc = load_yaml_mapping(migrated)
    assert doc["width"] == 1440
    assert "style" not in doc


def test_text_rewrite_strikes_a_nested_key() -> None:
    text = _NESTED % "style:\n      frame:\n        width: 400"
    migrated = migrate_yaml_text(text)
    doc = load_yaml_mapping(migrated)
    assert "style" not in doc["rows"][0]


_IMPORTER = "\ntitle: T\nrows:\n  - ./inner.yml\n"
_INNER = "\ntitle: Inner\n%s\ntext: hello\n"


_WIDTH_BODY = (
    "queries:\n  q:\n    type: values\n    rows: [{k: a, v: 1}]\n"
    "charts:\n  c1: {query: q, type: bar, x: k, y: v}\nrows: [c1]\n"
)


@pytest.mark.parametrize("authored", ["900", "'900px'", "1440"])
def test_a_root_width_in_pixels_binds(authored: str) -> None:
    assert compile_board(f"title: T\nwidth: {authored}\n{_WIDTH_BODY}").success


@pytest.mark.parametrize(
    ("authored", "message"),
    [
        ("'50%'", "cannot be a percentage on the root board"),
        ("wide", '"wide" is not a valid dimension'),
        ("0", "0 must be positive"),
    ],
)
def test_a_root_width_it_cannot_bind_is_refused_naming_why(
    authored: str, message: str
) -> None:
    result = compile_board(f"title: T\nwidth: {authored}\n{_WIDTH_BODY}")

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "width")
    assert message in error.message
