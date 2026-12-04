"""A board whose text writes a project image the host cannot read is drawn by the engine, with
the error marker where the image stood and the unresolved reference reported."""

from __future__ import annotations

from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.render import render

from ..._run import Run

_YAML = """
title: Logo
text: |
  ![logo](/assets/images/logo.png)
"""


def _draw_with_files(files: dict[str, str]) -> tuple[str, set[str]]:
    from dbt_charts.core.board import render_dashboard

    from ...conftest import InMemoryProject

    class Recording(InMemoryProject):
        reads: set[str] = set()

        def read_bytes(self, relpath: str) -> bytes:
            self.reads.add(relpath)
            return super().read_bytes(relpath)

    project = Recording(Path("/proj"), files)
    project.reads = set()
    result = render_dashboard(
        board=project.path("sales.yml").read_board(),
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )
    assert result.status == "ok", (result.chart_errors, result.board_error)
    assert isinstance(result.data, str)
    return result.data, project.reads


_LOGO = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="40"></svg>'
_EMBEDDED = 'href="data:image/svg+xml;base64,'


def test_a_readable_board_text_image_is_embedded_by_the_engine() -> None:
    svg, reads = _draw_with_files(
        {"sales.yml": "text: '![l](logo.svg)'\n", "logo.svg": _LOGO}
    )
    assert _EMBEDDED in svg and reads == {"logo.svg"}


def test_a_reference_two_directories_read_differently_is_left_for_the_engine_to_refuse() -> (
    None
):
    from dbt_charts.core.image_assets import image_scope
    from dbt_charts.core.render.engine_cell import board_text_images

    from ...conftest import InMemoryProject

    project = InMemoryProject(
        Path("/proj"),
        {"a/logo.svg": _LOGO, "b/logo.svg": _LOGO.replace("40", "50")},
    )
    with image_scope(project):
        both = board_text_images([("![l](logo.svg)", "a"), ("![l](logo.svg)", "b")])
        one = board_text_images([("![l](logo.svg)", "a"), ("![m](logo.svg)", "a")])
    assert both == ({}, {})
    assert list(one[0]) == ["logo.svg"] and one[1] == {}


def test_an_image_in_text_that_is_never_drawn_is_not_read() -> None:
    board = (
        "rows:\n  - text: 'shown'\n  - visible: false\n    text: '![h](hidden.svg)'\n"
    )
    svg, reads = _draw_with_files({"sales.yml": board, "hidden.svg": _LOGO})
    assert "hidden.svg" not in reads


def test_an_image_in_an_inactive_tab_is_not_read() -> None:
    """The open tab's `logo.svg` and the inactive tab's nested file's `logo.svg` are two files:
    reading both would make the reference ambiguous, so the engine would refuse the board."""
    board = (
        "tabs:\n  One:\n    text: '![l](./logo.svg)'\n"
        "  Two:\n    rows:\n      - ./sub/inner.yml\n"
    )
    svg, reads = _draw_with_files(
        {
            "sales.yml": board,
            "logo.svg": _LOGO,
            "sub/inner.yml": "text: '![l](./logo.svg)'\n",
            "sub/logo.svg": _LOGO.replace("40", "50"),
        }
    )
    assert _EMBEDDED in svg and reads == {"logo.svg"}


def test_an_unreadable_board_text_image_is_the_engines_marker_and_a_reported_error(
    tmp_path: Path,
) -> None:
    text = _YAML
    run = Run(text, build_exec_env(FilesystemProject(tmp_path)))
    rendered = render(run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert [e.code for e in rendered.chart_errors] == ["ERR-IMAGE-REF-UNRESOLVED"]
