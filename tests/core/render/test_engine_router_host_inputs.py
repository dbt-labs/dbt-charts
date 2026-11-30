"""What a host hands the engine beside the board: the variables it injects, and the project
images a callout writes."""

from __future__ import annotations

from collections import Counter
from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.agent_api import ProjectSession
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile as compile_board, compile_file
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.project import InMemoryBoard, Project
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_BOARD = """\
variables:
  siblings:
    options:
      static: [mine, other]
    default: mine
queries:
  q:
    columns: [revenue]
    values:
      - [100]
rows:
  - query: q
    type: kpi
    value: revenue
"""


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def test_a_variable_the_board_declares_is_the_boards_though_the_host_injects_its_name(
    tmp_path: Path,
) -> None:
    result = compile_board(_BOARD)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, build_exec_env(FilesystemProject(tmp_path)))
    before = engine_router.routing_counts()
    rendered = render(
        result.board,
        run.ctx,
        run.ledger,
        format="svg",
        builtin_variables={"siblings": ["a.yml"]},
    )
    assert rendered.board_error is None, rendered.board_error
    after = engine_router.routing_counts()
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


_TWO_CHARTS = """\
queries:
  q:
    columns: [month, revenue]
    values:
      - [Jan, 100]
      - [Feb, 150]
charts:
  first:
    title: First chart
    type: bar
    query: q
    x: month
    y: revenue
  second:
    title: Second chart
    type: bar
    query: q
    x: month
    y: revenue
rows:
  - cols: [first, second]
"""

_MISSING_IMAGE = """\
queries:
  q:
    columns: [revenue]
    values:
      - [100]
charts:
  ok:
    type: kpi
    query: q
    value: revenue
  note:
    type: callout
    message: "![Logo](images/missing.png)"
rows:
  - cols: [note, ok]
"""


def test_a_callout_whose_project_image_is_missing_is_its_own_error_card(
    local_project: Callable[..., Project], tmp_path: Path
) -> None:
    result = compile_board(_MISSING_IMAGE)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=build_exec_env(local_project(tmp_path)))
    before = engine_router.routing_counts()["fallback"]
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert engine_router.routing_counts()["fallback"] == before + 1
    assert [e.code for e in rendered.chart_errors] == ["ERR-IMAGE-REF-UNRESOLVED"]
    assert isinstance(rendered.output, str) and 'data-chart-id="ok"' in rendered.output


_PIE_UNKNOWN_CONDITIONAL_COLUMN = """\
queries:
  q:
    columns: [region, rev]
    values:
      - [EMEA, 5]
      - [APAC, 3]
charts:
  ok:
    type: kpi
    query: q
    value: rev
  pie:
    type: pie
    query: q
    theta: rev
    color: region
    style:
      conditional:
        nope:
          - eq: 1
            marks:
              slice:
                color: "#1f4e99"
rows:
  - cols: [pie, ok]
"""


def test_a_chart_the_host_failed_with_an_unexpected_error_is_the_engines_mirrored_error_card(
    local_project: Callable[..., Project], tmp_path: Path
) -> None:
    result = compile_board(_PIE_UNKNOWN_CONDITIONAL_COLUMN)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=build_exec_env(local_project(tmp_path)))
    before = engine_router.routing_counts()["fallback"]
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert engine_router.routing_counts()["fallback"] == before
    assert rendered.chart_errors
    assert any("nope" in error.message for error in rendered.chart_errors)
    assert isinstance(rendered.output, str) and 'data-chart-id="ok"' in rendered.output


def test_a_chart_the_host_failed_and_the_engine_drew_is_a_refusal_not_a_silent_draw(
    local_project: Callable[..., Project],
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    result = compile_board(_TWO_CHARTS)
    assert result.success and result.board is not None, result.errors
    monkeypatch.setattr(
        engine_router, "_host_internal", lambda board: {"first": "ValueError: boom"}
    )
    run = Run(result.board, env=build_exec_env(local_project(tmp_path)))
    before = engine_router.routing_counts()["fallback"]
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert engine_router.routing_counts()["fallback"] == before + 1
    engine_router.set_engine_mode(engine_router.EngineMode.ENGINE)
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is not None
    assert "'first' failed to resolve and the engine drew it" in str(
        rendered.board_error
    )


def test_a_markdown_boards_metadata_table_follows_the_flag_its_host_compiled_with(
    tmp_path: Path,
) -> None:
    page = tmp_path / "charts" / "note.md"
    page.parent.mkdir(parents=True)
    page.write_text("---\nstatus: in_progress\n---\n# Note\n")
    project = FilesystemProject(tmp_path)
    before = engine_router.routing_counts()["engine"]

    def drawn(*, markdown_metadata_table: bool) -> str:
        board = project.path("charts/note.md").read_board()
        with ProjectSession.from_project(project) as session:
            rendered = session.render_board(
                board=board,
                compile_result=compile_file(
                    board, markdown_metadata_table=markdown_metadata_table
                ),
                markdown_metadata_table=markdown_metadata_table,
                format="svg",
            )
        assert isinstance(rendered.data, str), rendered.board_error
        return rendered.data

    assert "in_progress" in drawn(markdown_metadata_table=True)
    assert "in_progress" not in drawn(markdown_metadata_table=False)
    assert engine_router.routing_counts()["engine"] == before + 2


def test_a_fence_drawn_alone_is_the_engines_draw_of_its_own_item(
    local_project: Callable[..., Project], tmp_path: Path
) -> None:
    from dbt_charts.agent_api import ProjectSession
    from dbt_charts.agent_api.markdown import render_chart_fences

    page = tmp_path / "docs" / "post.md"
    page.parent.mkdir(parents=True)
    page.write_text(
        "```charts\nqueries:\n  sales:\n    columns: [month, revenue]\n"
        "    values:\n      - [Jan, 100]\ncharts:\n  by_month:\n"
        "    title: Revenue by month\n    type: bar\n    query: sales\n"
        "    x: month\n    y: revenue\nrows:\n  - by_month\n```\n\n"
        "```charts\ntype: line\nquery: sales\nx: month\ny: revenue\n```\n"
    )
    project = local_project(tmp_path)
    before = engine_router.routing_counts()
    with ProjectSession.from_project(project) as session:
        result = render_chart_fences(
            session, project.path("docs/post.md").read_board(named=True), False
        )
    after = engine_router.routing_counts()
    assert result.errors == []
    assert "Revenue by month" in result.fences[0].svg
    assert "Revenue by month" not in result.fences[1].svg
    assert after["engine"] == before["engine"] + 2
    assert after["fallback"] == before["fallback"]


def _draw_chart(
    tmp_path: Path, text: str, chart: str
) -> tuple[str, Counter[str], Counter[str]]:
    project = FilesystemProject(tmp_path)
    before = engine_router.routing_counts()
    with ProjectSession.from_project(project) as session:
        rendered = session.render_board(
            board=InMemoryBoard(text, path=None), chart=chart, format="svg"
        )
    assert isinstance(rendered.data, str), rendered.board_error
    return rendered.data, before, engine_router.routing_counts()


def test_a_chart_drawn_alone_is_the_one_the_board_names(tmp_path: Path) -> None:
    svg, before, after = _draw_chart(tmp_path, _TWO_CHARTS, "second")
    assert "Second chart" in svg and "First chart" not in svg
    assert after["engine"] == before["engine"] + 1
    assert after["fallback"] == before["fallback"]


def test_the_chart_a_render_names_replaces_the_one_a_board_authors(
    tmp_path: Path,
) -> None:
    svg, before, after = _draw_chart(
        tmp_path, "chart_focus: first\n" + _TWO_CHARTS, "second"
    )
    assert "Second chart" in svg and "First chart" not in svg
    assert after["engine"] == before["engine"] + 1


_NESTED_CHART = """\
queries:
  q:
    columns: [month, revenue]
    values:
      - [Jan, 100]
charts:
  outer:
    title: Outer chart
    type: bar
    query: q
    x: month
    y: revenue
rows:
  - outer
  - title: Inner board
    charts:
      inner:
        title: Inner chart
        type: bar
        query: q
        x: month
        y: revenue
    rows:
      - inner
"""


def test_a_chart_a_nested_board_declares_is_drawn_by_the_current_renderer(
    tmp_path: Path,
) -> None:
    """The engine narrows only to a chart the root declares, so the render is refused."""
    svg, before, after = _draw_chart(tmp_path, _NESTED_CHART, "inner")
    assert "Inner chart" in svg and "Outer chart" not in svg
    assert after["engine"] == before["engine"]
    assert after["fallback"] == before["fallback"] + 1
