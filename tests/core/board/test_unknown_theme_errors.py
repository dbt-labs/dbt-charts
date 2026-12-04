"""An unresolvable theme name fails compile; it never falls back to a default theme.

`theme:` is authoring sugar for `extends:`, and `extends:` also carries board names and paths.
`theme:` takes the built-in names only, so a bad one is a wrong value on the field; a plain
`extends:` name is refused as unresolvable once no board of that name exists.
"""

from __future__ import annotations

import textwrap

import pytest

from ._compile_board import CompileOutcome, compile_board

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
_AUTHOR_FACING = ["clarity", "neon", "paper", "stark", "vivid"]


def _board(header: str) -> str:
    return f"{header}\n{_BODY}"


def _codes(result: CompileOutcome) -> list[str]:
    return [e.code for e in result.errors]


@pytest.mark.parametrize("theme", _AUTHOR_FACING)
def test_every_built_in_theme_compiles(theme: str) -> None:
    result = compile_board(_board(f"title: t\ntheme: {theme}"))

    assert result.success, result.errors


def test_theme_sugar_with_an_unknown_name_is_a_wrong_value_that_lists_the_built_ins() -> (
    None
):
    result = compile_board(_board("title: t\ntheme: totally-fake-theme"))

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "theme")
    assert "totally-fake-theme" in error.message
    for name in _AUTHOR_FACING:
        assert name in error.message
    assert "_base" not in error.message
    assert "diagnostics-" not in error.message


def test_a_close_theme_name_gets_a_did_you_mean_hint() -> None:
    (error,) = compile_board(_board("title: t\ntheme: papr")).errors

    assert error.hint == "Did you mean 'paper'? Write `theme: paper`."


def test_a_nested_board_theme_is_judged_at_its_own_position() -> None:
    result = compile_board(
        textwrap.dedent(
            """\
            title: t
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
              - theme: totally-fake-theme
                rows:
                  - c
            """
        )
    )

    (error,) = result.errors
    assert (error.code, error.path) == ("ERR-VALIDATION-FIELD", "rows.0.theme")


@pytest.mark.parametrize(
    "header",
    [
        "extends: totally-fake-theme",
        "extends: [clarity, editorial-cream]",
    ],
)
def test_an_extends_name_that_is_no_theme_and_no_board_is_unresolvable(
    header: str,
) -> None:
    (error,) = compile_board(_board(f"title: t\n{header}")).errors

    assert error.code == "ERR-EXTENDS-UNRESOLVED"
    assert "no board by that name at the project root" in error.message
    for name in _AUTHOR_FACING:
        assert name in error.message
    assert "_base" not in error.message
    assert "diagnostics-" not in error.message


@pytest.mark.parametrize("header", ["extends: _base", "extends: [clarity, _base]"])
def test_the_private_base_fragment_is_not_a_theme(header: str) -> None:
    result = compile_board(_board(f"title: t\n{header}"))

    assert _codes(result) == ["ERR-UNKNOWN-THEME"]
    assert "_base" not in result.errors[0].message.split("Available")[1]


def test_a_nested_board_extending_a_board_name_is_refused_as_an_unknown_theme() -> None:
    result = compile_board(
        _board("title: t").replace(
            "rows:\n  - c\n", "rows:\n  - extends: base\n    rows:\n      - c\n"
        )
    )

    assert _codes(result) == ["ERR-UNKNOWN-THEME"]
    assert "'base'" in result.errors[0].message


def test_a_diagnostics_only_theme_is_taken_through_extends_and_through_theme() -> None:
    assert compile_board(_board("title: t\nextends: diagnostics-title-left")).success
    assert compile_board(_board("title: t\ntheme: diagnostics-title-left")).success


def test_a_path_reference_is_never_read_as_a_theme_name() -> None:
    result = compile_board(_board("title: t\nextends: ./base.yaml"))

    assert _codes(result) == ["ERR-UNRESOLVED-REFERENCE"]
    assert "base.yaml" in result.errors[0].message


def test_a_project_root_board_name_extends_that_board() -> None:
    result = compile_board(
        _board("extends: base"),
        file="charts/board.yaml",
        extra_files={"base.yaml": "title: inherited title\n"},
    )

    assert result.success, result.errors


def test_a_board_import_carrying_a_bad_theme_is_refused_at_the_import() -> None:
    board = textwrap.dedent(
        """\
        title: t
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
          - _partial.yml
        """
    )
    result = compile_board(
        board,
        file="charts/board.yaml",
        extra_files={
            "charts/_partial.yml": "title: part\ntheme: totally-fake-theme\nrows:\n  - c\n"
        },
    )

    assert _codes(result) == ["ERR-BOARD-IMPORT-UNRESOLVED"]
    assert "theme" in result.errors[0].message


def test_theme_beside_extends_is_an_error_naming_both() -> None:
    result = compile_board("title: t\ntheme: neon\nextends: stark\ntext: hi\n")

    assert _codes(result) == ["ERR-THEME-AND-EXTENDS"]
