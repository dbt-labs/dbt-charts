"""A board whose text writes a project image the host cannot read is drawn by the engine, with
the error marker where the image stood and the unresolved reference reported."""

from __future__ import annotations

import base64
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


def _b64(svg: str) -> str:
    return base64.b64encode(svg.encode()).decode()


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
        both = board_text_images([("![l](logo.svg)", "a"), ("![l](logo.svg)", "b")], [])
        one = board_text_images([("![l](logo.svg)", "a"), ("![m](logo.svg)", "a")], [])
    assert both == ({}, {})
    assert list(one[0]) == ["logo.svg"] and one[1] == {}


def test_an_image_in_text_that_is_never_drawn_is_not_read() -> None:
    board = (
        "rows:\n  - text: 'shown'\n  - visible: false\n    text: '![h](hidden.svg)'\n"
    )
    svg, reads = _draw_with_files({"sales.yml": board, "hidden.svg": _LOGO})
    assert "hidden.svg" not in reads


def test_an_image_in_a_closed_tab_is_read_for_the_hug() -> None:
    """A tabs board hugs its widest tab, so the engine measures a closed tab's text, images
    included, even inside a collapsed section."""
    board = (
        "tabs:\n  One:\n    text: '![a](a.svg)'\n"
        "  Two:\n    rows:\n      - details:\n          summary: More\n"
        "        text: '![b](b.svg)'\n"
    )
    svg, reads = _draw_with_files({"sales.yml": board, "a.svg": _LOGO, "b.svg": _LOGO})
    assert svg.count(_EMBEDDED) == 1 and reads == {"a.svg", "b.svg"}


def test_an_unreadable_image_in_a_closed_tab_does_not_fail_the_open_one() -> None:
    board = "tabs:\n  One:\n    text: 'one'\n  Two:\n    text: '![b](missing.svg)'\n"
    svg, _ = _draw_with_files({"sales.yml": board})
    assert "one" in svg


def test_a_closed_tabs_image_does_not_override_the_open_tabs() -> None:
    """The open tab's `logo.svg` and the closed tab's nested file's `logo.svg` are two files:
    the engine keys images by reference, so the open tab's reading wins and the board draws."""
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
    assert svg.count(_EMBEDDED) == 1 and _b64(_LOGO) in svg


def test_a_closed_tabs_image_does_not_settle_a_reference_the_drawn_texts_left_out() -> (
    None
):
    """Two drawn texts read `./logo.svg` from two directories, so the engine refuses the
    board; a closed tab writing the same reference must not draw its file in both."""
    board = (
        "text: '![l](./logo.svg)'\n"
        "tabs:\n  One:\n    rows:\n      - ./sub/inner.yml\n"
        "  Two:\n    text: '![l](./logo.svg)'\n"
    )
    from dbt_charts.core.board import render_dashboard

    from ...conftest import InMemoryProject

    project = InMemoryProject(
        Path("/proj"),
        {
            "sales.yml": board,
            "logo.svg": _LOGO,
            "sub/inner.yml": "text: '![l](./logo.svg)'\n",
            "sub/logo.svg": _LOGO.replace("40", "50"),
        },
    )
    result = render_dashboard(
        board=project.path("sales.yml").read_board(),
        project=project,
        env=build_exec_env(project, read_only=False),
        result_cache=None,
        format="svg",
    )
    assert result.status == "failed"


def test_an_unreadable_board_text_image_is_the_engines_marker_and_a_reported_error(
    tmp_path: Path,
) -> None:
    text = _YAML
    run = Run(text, build_exec_env(FilesystemProject(tmp_path)))
    rendered = render(run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert [e.code for e in rendered.chart_errors] == ["ERR-IMAGE-REF-UNRESOLVED"]


def test_a_board_card_reads_no_file_and_is_no_image_error() -> None:
    svg, reads = _draw_with_files(
        {
            "sales.yml": (
                "text: '![Spend](/finance/spend) ![l](logo.svg) "
                "{% for s in [1, 2] %}![Q{{ s }}](q{{ s }}) {% endfor %}'\n"
            ),
            "logo.svg": _LOGO,
        }
    )
    assert reads == {"logo.svg"}
    assert '<a href="/finance/spend">' in svg and '<a href="q2">' in svg
