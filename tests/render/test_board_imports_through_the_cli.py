"""A multi-file project rendered through `dct render`: the import forms the engine places."""

from __future__ import annotations

from pathlib import Path

import pytest
from typer.testing import CliRunner

from dbt_charts.cli.main import app


@pytest.fixture(autouse=True)
def in_project(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    (tmp_path / "dbt_charts.yml").write_text("{}\n")
    (tmp_path / "charts" / "composition").mkdir(parents=True)
    monkeypatch.chdir(tmp_path)


def _render(tmp_path: Path, board: str) -> tuple[int, str]:
    result = CliRunner().invoke(
        app,
        ["render", str(tmp_path / "charts" / board), "--format", "svg", "-o", "-"],
    )
    return result.exit_code, " ".join(result.output.split())


def test_a_templated_import_path_places_the_file_the_variable_default_names(
    tmp_path: Path,
) -> None:
    charts = tmp_path / "charts"
    (charts / "composition" / "_report-base.yml").write_text(
        "text: Base partial text\n"
    )
    (charts / "composition" / "_report-alt.yml").write_text("text: Alt partial text\n")
    (charts / "main.yml").write_text(
        "title: Main\n"
        "variables:\n"
        "  brand:\n"
        "    default: _report-base\n"
        "rows:\n"
        "  - composition/{{ brand }}.yml\n"
    )

    code, out = _render(tmp_path, "main.yml")

    assert code == 0, out
    assert "Base partial text" in out
    assert "Alt partial text" not in out


def test_a_templated_import_path_naming_no_file_is_an_unresolved_reference(
    tmp_path: Path,
) -> None:
    (tmp_path / "charts" / "main.yml").write_text(
        "title: Main\n"
        "variables:\n"
        "  brand:\n"
        "    default: gone\n"
        "rows:\n"
        "  - composition/{{ brand }}.yml\n"
    )

    code, out = _render(tmp_path, "main.yml")

    assert code != 0
    assert "ERR-UNRESOLVED-REFERENCE" in out
    assert "composition/gone.yml" in out


def test_a_markdown_page_is_placed_in_the_board_that_names_it(tmp_path: Path) -> None:
    charts = tmp_path / "charts"
    (charts / "notes.md").write_text(
        "---\nboard:\n  title: Notes\n---\n\nMarkdown page body\n"
    )
    (charts / "main.yml").write_text("title: Main\nrows:\n  - notes.md\n")

    code, out = _render(tmp_path, "main.yml")

    assert code == 0, out
    assert "Markdown page body" in out


def test_a_name_with_no_extension_is_an_unresolved_reference_not_internal(
    tmp_path: Path,
) -> None:
    (tmp_path / "charts" / "composition" / "_report-base.yml").write_text(
        "text: Base partial text\n"
    )
    (tmp_path / "charts" / "main.yml").write_text(
        "rows:\n  - composition/_report-base\n"
    )

    code, out = _render(tmp_path, "main.yml")

    assert code != 0
    assert "ERR-UNRESOLVED-REFERENCE" in out
    assert "Reference 'composition/_report-base' not found in layout item" in out
    assert "ERR-INTERNAL" not in out
