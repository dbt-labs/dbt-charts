"""An authored YAML syntax error has its own code, never ERR-INTERNAL."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.agent_api.import_closure import board_import_closure
from dbt_charts.agent_api.project_session import ProjectSession
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics.codes_compile import ERR_YAML_SYNTAX
from dbt_charts.core.errors import CompilationError

from ._compile_board import compile_board

COLON_TYPO = "title: Ten largest occupations in 1950: rank and workers in 2000"


def _project(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> FilesystemProject:
    (tmp_path / "dbt_charts.yml").write_text("")
    (tmp_path / "charts").mkdir(exist_ok=True)
    return local_project(tmp_path)


def test_import_closure_of_a_file_with_unquoted_colon_reports_the_code(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    project = _project(tmp_path, local_project)
    (tmp_path / "charts" / "b.yml").write_text(f"{COLON_TYPO}\n")

    with pytest.raises(CompilationError) as exc_info:
        board_import_closure(project.path("charts/b.yml"))

    assert exc_info.value.code is ERR_YAML_SYNTAX
    assert "charts/b.yml at line 1" in exc_info.value.message
    assert COLON_TYPO in exc_info.value.message


def test_render_of_a_board_with_the_typo_still_fails(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    project = _project(tmp_path, local_project)
    (tmp_path / "charts" / "b.yml").write_text(f"{COLON_TYPO}\nrows:\n  - text: hi\n")

    result = ProjectSession(project=project).render_board(
        board=project.path("charts/b.yml").read_board(), format="svg"
    )

    assert result.status == "failed"
    assert [e.code for e in result.validation_errors] == ["ERR-YAML-SYNTAX"]
    assert (tmp_path / "charts" / "b.yml").read_text().startswith(COLON_TYPO)


def test_two_colon_typos_report_two_syntax_errors_each_naming_its_line() -> None:
    text = f"{COLON_TYPO}\nbogus_key: 1\nrows:\n  - text: Note to self: check the 2000 census\n"

    result = compile_board(text)

    syntax = [e for e in result.errors if e.code == "ERR-YAML-SYNTAX"]
    assert len(syntax) == 2
    assert [e.code for e in result.errors if e.code != "ERR-YAML-SYNTAX"] == [
        "ERR-EXTRA-FIELD"
    ]
    assert sorted(e.range.start_line for e in syntax if e.range) == [1, 4]
    messages = "\n".join(e.message for e in syntax)
    assert (
        'Write: title: "Ten largest occupations in 1950: rank and workers in 2000"'
        in messages
    )
    assert 'Write: - text: "Note to self: check the 2000 census"' in messages


def test_a_quoted_copy_survives_quotes_and_backslashes_in_the_value() -> None:
    result = compile_board('title: Say "hi": a C:\\path\\n note\nrows:\n  - text: hi\n')

    (error,) = result.errors
    assert error.code == "ERR-YAML-SYNTAX"
    assert 'Write: title: "Say \\"hi\\": a C:\\\\path\\\\n note"' in error.message


def test_a_line_that_is_not_key_value_reports_only_the_plain_syntax_error() -> None:
    result = compile_board("title: t\nrows:\n  - text: hi\n   bad: x: y\n")

    (error,) = result.errors
    assert error.code == "ERR-YAML-SYNTAX"
    assert "Write:" not in error.message


def test_more_than_four_colon_typos_report_only_the_plain_syntax_error() -> None:
    lines = "\n".join(f"k{i}: a: b" for i in range(5))

    result = compile_board(f"{lines}\n")

    assert [e.code for e in result.errors] == ["ERR-YAML-SYNTAX"]
    assert "Write:" not in result.errors[0].message


def test_a_control_character_reports_the_syntax_error_without_raising() -> None:
    result = compile_board("title: hi\x07\ncharts: {}\n")

    assert [e.code for e in result.errors] == ["ERR-YAML-SYNTAX"]


def test_a_crlf_board_with_two_typos_reports_each_on_its_own_line() -> None:
    result = compile_board("title: a: b\r\nbogus_key: 1\r\nrows:\r\n  - text: c: d")

    syntax = [e for e in result.errors if e.code == "ERR-YAML-SYNTAX"]
    assert len(syntax) == 2
    assert sorted(e.range.start_line for e in syntax if e.range) == [1, 4]


def test_a_line_separator_counts_as_a_line_break_for_the_repair() -> None:
    result = compile_board('description: "a\u2028b"\ntitle: x: y')

    assert result.errors[0].code == "ERR-YAML-SYNTAX"
    assert result.errors[0].range is not None
    assert result.errors[0].range.start_line == 3


@pytest.mark.parametrize(
    ("file", "extra", "named"),
    [
        pytest.param(
            "charts/b.yml",
            {"charts/_frag.yml": COLON_TYPO + "\n"},
            "charts/_frag.yml",
            id="extends fragment",
        ),
        pytest.param(
            "charts/b.yml",
            {"charts/meta.yml": "description: Top 10: rank\n"},
            "charts/meta.yml",
            id="meta.yml",
        ),
        pytest.param(
            "charts/b.yml",
            {"charts/part.yml": COLON_TYPO + "\ntext: hi\n"},
            "charts/part.yml",
            id="rows import",
        ),
        pytest.param(
            "charts/b.yml",
            {
                "charts/other.yml": COLON_TYPO
                + "\nqueries:\n  q:\n    type: values\n    rows: [{a: 1}]\n"
            },
            "charts/other.yml",
            id="cross-file ref",
        ),
    ],
)
def test_a_colon_typo_in_a_file_the_board_reads_names_that_file(
    file: str, extra: dict[str, str], named: str
) -> None:
    layouts = {
        "charts/_frag.yml": "title: t\nextends: ./_frag.yml\ntext: hi\n",
        "charts/meta.yml": "title: t\ntext: hi\n",
        "charts/part.yml": "title: t\nrows:\n  - part.yml\n",
        "charts/other.yml": "title: t\nqueries:\n  q: other.queries.q\nrows: []\n",
    }

    result = compile_board(layouts[named], file=file, extra_files=extra)

    (error,) = result.errors
    assert error.code == "ERR-YAML-SYNTAX"
    assert f"{named}" in error.message
    assert "at line 1" in error.message
