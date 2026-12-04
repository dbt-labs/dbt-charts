"""Migration coverage for the built-in theme-set collapse
(dbt_charts.core.migrations.versions.v0_6_0), the identity-path
value-mapped ``theme:`` Move that renames retired built-in theme names in
memory.
"""

from __future__ import annotations

import textwrap
import warnings
from typing import Any

import pytest

from dbt_charts.core.migrations import prepare_board_mapping

from ._compile_board import compile_board


def test_current_theme_name_does_not_misreport_an_unrelated_error() -> None:
    """The identity-path Move's source path is present in every document,
    valid or not -- ``theme:`` is permanent authoring sugar and never
    disappears from any grammar. A board that already authors a *current*
    theme name plus some real, unrelated authoring mistake must report that
    mistake directly; it must not fire the Move on key presence alone and
    wrap the real error in a false "could not finish migrating" warning.
    """
    mapping: dict[str, Any] = {
        "title": "T",
        "theme": "clarity",
        "queries": {"q": {"sql": "select 1 as revenue"}},
        "charts": {"c": {"type": "bar", "query": "q", "x": "revenue", "y": "revenue"}},
        "rows": ["c"],
        "totally_unknown_field_xyz": True,
    }

    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        result = prepare_board_mapping(dict(mapping))

    assert [str(w.message) for w in caught] == []
    assert result == mapping


def test_theme_path_ref_does_not_misfire_the_move() -> None:
    """``theme: ./fragment.yaml`` desugars to ``extends: ./fragment.yaml``,
    an unambiguous board reference (`validate/dispatch.py` skips path refs
    when checking theme names) -- not a candidate for THEME_VALUE_MAP, whose
    domain is `theme:`'s bounded enum. The value gate must leave it alone
    rather than raising "has no entry in the value map".
    """
    mapping: dict[str, Any] = {"title": "T", "theme": "./_fragment.yaml"}

    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        result = prepare_board_mapping(dict(mapping))

    assert [str(w.message) for w in caught] == []
    assert result == mapping


_BODY = textwrap.dedent(
    """\
    queries:
      q:
        columns: [a, b]
        values: [[1, 2]]
    charts:
      c:
        type: bar
        query: q
        x: a
        y: b
    rows:
      - c
    """
)


def _board(header: str) -> str:
    return f"{header}\n{_BODY}"


class TestRetiredThemeNamesMigrateViaUncappedTextRewrite:
    def test_current_theme_name_is_not_rewritten(self) -> None:
        """A board already on a current theme name is returned byte-identical
        -- the writer must not touch a file with nothing to migrate."""
        from dbt_charts.core.migrations import migrate_yaml_text

        yaml_text = _board("title: t\ntheme: vivid")

        assert migrate_yaml_text(yaml_text) == yaml_text


def _notices(text: str) -> list[str]:
    result = compile_board(text)
    assert result.success, result.errors
    return [w.message for w in result.warnings if w.code == "WARN-SCHEMA-MIGRATED"]


@pytest.mark.parametrize(
    ("retired", "current"),
    [
        ("solid", "clarity"),
        ("plain", "clarity"),
        ("editorial", "clarity"),
        ("cream", "paper"),
    ],
)
def test_a_retired_theme_name_compiles_with_a_notice_naming_its_successor(
    retired: str, current: str
) -> None:
    (notice,) = _notices(_board(f"title: t\ntheme: {retired}"))

    assert f"theme: {retired} \u2192 {current}" in notice
    assert "`dct migrate` may be able to update the file" in notice


@pytest.mark.parametrize("header", ["extends: solid", "extends: [solid, stark]"])
def test_a_retired_extends_name_resolves_in_memory_and_says_dct_migrate_cannot_rewrite_it(
    header: str,
) -> None:
    (notice,) = _notices(_board(f"title: t\n{header}"))

    assert (
        "resolved retired `extends:` theme name 'solid' to 'clarity' in memory"
        in notice
    )
    assert "`dct migrate` does not rewrite this position" in notice


def test_a_retired_theme_name_in_a_nested_board_fails_loud() -> None:
    result = compile_board("title: t\nrows:\n  - theme: solid\n    text: hi\n")

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "rows.0.theme")
    assert "(got: 'solid')" in error.message


@pytest.mark.parametrize("current", ["clarity", "neon", "paper", "stark", "vivid"])
def test_a_current_theme_name_compiles_without_a_notice(current: str) -> None:
    assert _notices(_board(f"title: t\ntheme: {current}")) == []


def test_a_project_board_named_like_a_retired_theme_wins_over_the_rename() -> None:
    result = compile_board(
        _board("extends: solid"),
        file="charts/board.yaml",
        extra_files={"solid.yaml": "title: from the solid board\n"},
    )

    assert result.success, result.errors
    assert [w for w in result.warnings if w.code == "WARN-SCHEMA-MIGRATED"] == []
