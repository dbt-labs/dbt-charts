"""A board file is read as UTF-8 regardless of the process locale.

On Windows the default locale encoding is cp1252, so a bare ``read_text()`` would misread the
em-dashes, box-drawing characters and arrows of a board and garble its title and text.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.engine.compile import engine_index


@pytest.mark.windows
def test_a_board_file_with_a_non_ascii_title_is_read_as_utf8(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    (tmp_path / "test.yml").write_text(
        "title: Revenue — Q1\nrows: []\n", encoding="utf-8"
    )

    index = engine_index(local_project(tmp_path).path("test.yml"))

    assert index is not None
    assert index["title"] == "Revenue — Q1"
