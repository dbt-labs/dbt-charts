"""What the Python compiler refused and the engine must refuse too, seen as a user sees it.

Each case is a board written to a file and validated, or rendered, through the agent API; the
engine owns the decision, so these pin its codes and messages, not its internals.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Literal

from dbt_charts.agent_api import ProjectSession
from dbt_charts.agent_api.validate import validate_paths
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.board import BoardRenderResult
from dbt_charts.core.project import InMemoryBoard

LocalProject = Callable[..., FilesystemProject]

_QUERY = """
queries:
  q:
    type: values
    rows:
      - {month: Jan, revenue: 100, region: east}
      - {month: Feb, revenue: 120, region: west}
"""

_BAR = """
charts:
  c:
    type: bar
    query: q
    x: month
    y: revenue
rows:
  - c
"""


def _validate(
    tmp_path: Path, local_project: LocalProject, board: str, **files: str
) -> list[tuple[str, str]]:
    charts = tmp_path / "charts"
    charts.mkdir(exist_ok=True)
    for name, text in {"b.yml": board, **files}.items():
        (charts / name).write_text(text)
    [result] = validate_paths([charts / "b.yml"], project=local_project(tmp_path))
    return [(e.code, e.message) for e in result.errors]


def _render(
    tmp_path: Path,
    local_project: LocalProject,
    board: str,
    format: Literal["json", "svg"] = "json",
) -> BoardRenderResult:
    project = local_project(tmp_path)
    with ProjectSession.from_project(project) as session:
        return session.render_board(
            board=InMemoryBoard(board, path=project.path("charts/b.yml")),
            variables=None,
            format=format,
            strict_variables=True,
        )


def test_a_chart_placed_twice_paints_one_ink_in_both_placements(
    tmp_path: Path, local_project: LocalProject
) -> None:
    pair = (
        "theme: paper\n"
        + _QUERY
        + "charts:\n"
        + "".join(
            f"  {name}:\n    type: bar\n    query: q\n    x: month\n    y: revenue\n"
            for name in "ab"
        )
    )
    twice = _render(
        tmp_path, local_project, pair + "rows:\n  - a\n  - b\n  - a\n", "svg"
    )
    assert twice.chart_errors == []
    bar_fills = [
        part.split('"')[0]
        for part in str(twice.data).split('fill="')[1:]
        if 'roledescription="bar"' in part.split(">")[0]
    ]
    assert len(bar_fills) == 6
    assert len(set(bar_fills)) == 2
    assert bar_fills[0] == bar_fills[1] == bar_fills[4] == bar_fills[5]
    assert bar_fills[2] == bar_fills[3] != bar_fills[0]


def test_a_chart_two_placed_files_declare_names_both_files(
    tmp_path: Path, local_project: LocalProject
) -> None:
    child = _QUERY + _BAR
    board = "rows:\n  - ./c1.yml\n  - ./c2.yml\n"
    [(code, message)] = _validate(
        tmp_path, local_project, board, **{"c1.yml": child, "c2.yml": child}
    )
    assert code == "ERR-DUPLICATE-CHART-NAME"
    assert "declared in charts/c1.yml and charts/c2.yml" in message
